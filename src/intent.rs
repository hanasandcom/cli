use serde_json::Value;

pub const NO_SOURCE: &str = "No public source was retrieved for this request.";
pub const SOURCE_HELP: &str = "I couldn't verify this from public sources. For a private server, give the SSH alias and what to check. For public information, share a URL or try the search again.";

fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn includes(tokens: &[String], terms: &[&str]) -> bool {
    tokens.iter().any(|t| terms.contains(&t.as_str()))
}
pub fn public(text: &str) -> bool {
    text.contains("://")
        || includes(
            &words(text),
            &[
                "web",
                "google",
                "browse",
                "internet",
                "public",
                "news",
                "search",
                "nett",
                "nettet",
                "søk",
                "kilder",
                "sources",
                "documentation",
                "docs",
            ],
        )
}
fn host_question(text: &str) -> bool {
    let tokens = words(text);
    !public(text)
        && includes(
            &tokens,
            &[
                "server", "servers", "host", "ssh", "vm", "serveren", "tjeneren", "maskinen",
            ],
        )
        && includes(
            &tokens,
            &[
                "see",
                "access",
                "connected",
                "reach",
                "reachable",
                "my",
                "our",
                "ser",
                "tilgang",
                "koblet",
                "min",
                "vår",
                "ssh",
                "ping",
            ],
        )
}
fn follow_up(text: &str) -> bool {
    let terms = words(text);
    terms.len() <= 14
        && (terms.first().is_some_and(|s| {
            matches!(
                s.as_str(),
                "yes"
                    | "no"
                    | "yeah"
                    | "yep"
                    | "nah"
                    | "ja"
                    | "nei"
                    | "ok"
                    | "also"
                    | "and"
                    | "what"
                    | "og"
                    | "hva"
                    | "check"
                    | "sjekk"
                    | "actually"
                    | "mente"
                    | "instead"
            )
        }) || includes(
            &terms,
            &[
                "it", "that", "this", "those", "same", "there", "den", "det", "denne", "der",
                "samme", "igjen",
            ],
        ))
}
fn about_client(text: &str) -> bool {
    let terms = words(text);
    terms.len() <= 14
        && includes(&terms, &["version", "versjon", "versjonen"])
        && includes(
            &terms,
            &[
                "this", "you", "cli", "hanasand", "du", "dette", "denne", "running", "kjører",
            ],
        )
        && !includes(
            &terms,
            &[
                "of", "av", "python", "node", "linux", "macos", "latest", "newest", "nyeste",
                "update",
            ],
        )
}
fn turn<'a>(messages: &'a Value) -> impl Iterator<Item = &'a str> {
    messages
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|m| m["role"] == "user")
        .filter_map(|m| m["content"].as_str())
        .filter(|s| {
            !s.starts_with("Local result") && !s.starts_with("Earlier excerpts (context only")
        })
}
pub fn local(messages: &Value) -> bool {
    let mut turns = turn(messages);
    for text in turns.by_ref().take(4) {
        if public(text) {
            return false;
        }
        if host_question(text) || about_client(text) {
            return true;
        }
        if !follow_up(text) {
            return false;
        }
    }
    false
}
pub fn response_mode(messages: &[crate::chat::Message]) -> &'static str {
    let Some(last) = messages.last().filter(|m| m.role == "user") else {
        return "";
    };
    let text = last.content.trim();
    if text.starts_with("Local result") {
        return "";
    }
    if host_question(text) || about_client(text) {
        return "\nFor a question about current visibility or client identity, answer directly in plain text from verified session facts. A configured SSH alias does not prove connectivity. Avoid tool calls, planning and delegation for facts already available.";
    }
    if follow_up(text) && messages.len() > 2 {
        return "\nResolve this possible follow-up against the last relevant user request and the assistant's actual reply. Corrections override earlier assumptions. A short yes confirms only the specific proposed next step, never broader access. If the referent is genuinely ambiguous, ask one precise question. Respect changes of topic and language.";
    }
    ""
}
#[test]
fn conversation_scope() {
    use serde_json::json;
    let mut h = json!([{"role":"user","content":"u see the inspur server"},{"role":"assistant","content":"Which check?"},{"role":"user","content":"ja, sjekk den"}]);
    assert!(local(&h));
    h[2]["content"] = json!("search the web for it");
    assert!(!local(&h));
    h[2]["content"] = json!("explain recursion");
    assert!(!local(&h));
    assert!(about_client("hvilken versjon er dette"));
    assert!(!about_client("what version of python am I running?"));
}
fn alias_in_prompt<'a>(text: &'a str, config: &str) -> Option<&'a str> {
    let candidates = text
        .split_whitespace()
        .map(|s| s.trim_matches(['?', ',', '!', '"', '\x60']))
        .filter(|s| {
            s.len() >= 2
                && s.len() <= 120
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
        .collect::<Vec<_>>();
    for line in config.lines() {
        let mut fields = line.split('#').next()?.split_whitespace();
        if fields
            .next()
            .is_some_and(|k| k.eq_ignore_ascii_case("host"))
        {
            for name in fields {
                if let Some(found) = candidates.iter().find(|c| c.eq_ignore_ascii_case(name)) {
                    return Some(found);
                }
            }
        }
    }
    None
}
pub fn alias_evidence(text: &str) -> Option<String> {
    use std::io::Read;
    if !host_question(text)
        || crate::remote::active()
        || text.starts_with("Local result")
        || text.len() > 512
    {
        return None;
    }
    let path = dirs::home_dir()?.join(".ssh/config");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 262144 {
        return None;
    }
    let mut config = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(262144)
        .read_to_string(&mut config)
        .ok()?;
    let name = alias_in_prompt(text, &config)?;
    Some(format!("\nThe user's exact term {name:?} matches a literal Host alias in this client's SSH config. This confirms configuration only. No network connection, login or uptime check has occurred. Answer the visibility question directly. Do not request credentials."))
}
#[test]
fn only_explicit_alias() {
    let config = "Host other Inspur\n HostName hidden.example.org\n User private\nHost *\n";
    assert_eq!(
        alias_in_prompt("u see the inspur server?", config),
        Some("inspur")
    );
    for prompt in ["see hidden.example.org", "see private", "see beta"] {
        assert_eq!(alias_in_prompt(prompt, config), None)
    }
}
pub fn guidance() -> String {
    let scope = crate::remote::scope();
    format!("\nCurrent SSH workspace: {:?} (None means no active remote workspace). A named server in an access question is a private target unless the user asks for public information. Distinguish a configured alias, a selected workspace, and verified reachability. For visibility questions answer from available facts first. Never assume a connection or inspect unrelated hosts. If a live check is requested, use only a scoped read-only check for that target. Do not search the web for private identifiers. Interpret informal language and follow-ups in the language of the user.",scope)
}
#[test]
fn private_and_public() {
    for s in [
        "u see the inspur server",
        "ser du serveren min?",
        "can you reach our host",
    ] {
        assert!(host_question(s))
    }
    for s in [
        "search the web for my server model",
        "browse https://example.org",
        "what is a server?",
    ] {
        assert!(!host_question(s))
    }
}
