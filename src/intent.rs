use serde_json::Value;

pub const NO_SOURCE: &str = "No public source was retrieved for this request.";
pub const SOURCE_HELP: &str = "I couldn't verify this from public sources. For a private server, give the SSH alias and what to check. For public information, share a URL or try the search again.";

pub fn source_error(messages: &Value) -> &'static str {
    let Some(text) = turn(messages).next() else {
        return SOURCE_HELP;
    };
    let norwegian = includes(
        &words(text),
        &[
            "jeg", "du", "søk", "kan", "hvilken", "hva", "serveren", "nett", "kilder", "finn",
            "på", "om",
        ],
    );
    if about_client(text) && !public(text) {
        return if norwegian {
            "Jeg fikk ikke bekreftet versjonen. Skriv /version for å se klientversjonen lokalt."
        } else {
            "I couldn't confirm the running version. Type /version to see it locally."
        };
    }
    match (norwegian,local(messages),public(text)){
 (true,true,_)=>"Jeg kunne ikke bekrefte tilgangen fra denne økten. Oppgi SSH-aliaset og hvilken sjekk du ønsker. Ikke del passord eller nøkler.",
 (true,false,true)=>"Jeg fikk ikke hentet en offentlig kilde. Send en direkte lenke eller prøv søket på nytt.",
 (true,false,false)=>"Jeg kunne ikke bekrefte dette. Oppgi en lenke for et offentlig søk eller et SSH-alias for en privat server.",
 (false,true,_)=>"I couldn't verify access from this session. Specify the SSH alias and the check you want. Don't share passwords or keys.",
 (false,false,true)=>"The public lookup returned no usable sources. Share a direct URL or retry the search.",
 _=>SOURCE_HELP
 }
}
#[test]
fn scoped_errors() {
    let error = |s: &str| source_error(&serde_json::json!([{"role":"user","content":s}]));
    assert!(error("search the web for it").contains("URL"));
    assert!(error("ser du inspur serveren?").contains("SSH-aliaset"));
    assert!(!error("søk på nettet").contains("SSH"));
}
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn includes(tokens: &[String], terms: &[&str]) -> bool {
    tokens.iter().any(|t| terms.contains(&t.as_str()))
}
fn is_public(text: &str, tokens: &[String]) -> bool {
    if text.contains("://") {
        return true;
    }
    if tokens.windows(2).any(|w| {
        matches!(
            (w[0].as_str(), w[1].as_str()),
            ("no" | "without", "web" | "browsing") | ("ikke", "søk") | ("uten", "nettsøk")
        )
    }) {
        return false;
    }
    includes(
        tokens,
        &[
            "web",
            "google",
            "browse",
            "internet",
            "public",
            "news",
            "nett",
            "nettet",
            "nettsøk",
            "kilder",
            "sources",
            "documentation",
            "docs",
            "online",
            "wikipedia",
        ],
    ) || (includes(tokens, &["search", "søk"])
        && !includes(
            tokens,
            &["local", "files", "repo", "logs", "my", "lokalt", "mine"],
        ))
}
pub fn public(text: &str) -> bool {
    is_public(text, &words(text))
}
fn host_question(text: &str) -> bool {
    let tokens = words(text);
    let access = includes(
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
            "kontakt",
            "tilkoblet",
            "synlig",
        ],
    );
    let host = includes(
        &tokens,
        &[
            "server", "servers", "host", "ssh", "vm", "serveren", "tjeneren", "maskinen", "verten",
            "serverne",
        ],
    );
    let private = includes(&tokens, &["ssh", "our", "my", "min", "vår", "mine"]);
    // "Is my server online?" asks about reachability, unlike "look it up online".
    host && access
        && (!is_public(text, &tokens)
            || (private
                && tokens.iter().any(|w| w == "online")
                && !text.contains("://")
                && !includes(&tokens, &["search", "browse", "google", "web", "søk"])))
}
fn follow_up(text: &str) -> bool {
    let terms = words(text);
    let Some(first) = terms.first() else {
        return false;
    };
    if terms.len() > 18 || text.contains("://") {
        return false;
    }
    if matches!(
        first.as_str(),
        "yes" | "yeah" | "yep" | "ja" | "ok" | "nei" | "no" | "nah"
    ) && terms.len() <= 3
    {
        return true;
    }
    if let Some(second) = terms.get(1) {
        if matches!(
            (first.as_str(), second.as_str()),
            ("what", "about")
                | ("how", "about")
                | ("hva", "med")
                | ("i", "meant")
                | ("jeg", "mente")
                | ("do", "so")
                | ("try", "again")
        ) {
            return true;
        }
    }
    includes(
        &terms,
        &[
            "it", "that", "this", "those", "same", "there", "den", "det", "denne", "der", "samme",
            "igjen", "instead", "heller",
        ],
    )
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
fn turn(messages: &Value) -> impl Iterator<Item = &str> {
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
        if host_question(text) || (!public(text) && about_client(text)) {
            return true;
        }
        if public(text) || !follow_up(text) {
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
    if host_question(text) || (!public(text) && about_client(text)) {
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
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "my" | "the"
                        | "you"
                        | "can"
                        | "see"
                        | "do"
                        | "server"
                        | "host"
                        | "ssh"
                        | "min"
                        | "ser"
                        | "du"
                        | "serveren"
                )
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
    if text.len() > 512
        || text.starts_with("Local result")
        || crate::remote::active()
        || !host_question(text)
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
    format!("\nCurrent SSH workspace: {:?} (None means no active remote workspace). A named server in an access question is a private target unless the user asks for public information. Distinguish a configured alias, a selected workspace, and verified reachability. For visibility questions answer from available facts first. Never assume a connection or inspect unrelated hosts. If a live check is requested, use only a scoped read-only check for that target. Do not search the web for private identifiers. Read the latest request in context, including shorthand, corrections and language changes. Separate a question about what you can see from an instruction to act. Answer the question first. Keep prior constraints unless explicitly changed. Do not treat a message about an earlier failure as permission to repeat the action.",scope)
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

#[test]
fn follow_up_or_new_task() {
    for follow in [
        "ja",
        "yes please",
        "what about the second one",
        "jeg mente den andre",
        "do it",
        "sjekk den igjen",
    ] {
        assert!(follow_up(follow), "{follow}")
    }
    for independent in [
        "what is pi?",
        "check the docs",
        "write a poem",
        "hva er klokka?",
    ] {
        assert!(!follow_up(independent), "{independent}")
    }
    for q in [
        "is my server online?",
        "ser du serveren min",
        "can u see the atlas host without browsing?",
    ] {
        assert!(host_question(q), "{q}")
    }
    for q in [
        "search the web for my server",
        "browse https://example.com",
        "google my server hardware online",
    ] {
        assert!(!host_question(q), "{q}")
    }
}
