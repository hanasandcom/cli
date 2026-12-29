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
            "igjen", "instead", "heller", "its", "that one", "han", "dennes",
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
    if messages
        .as_array()
        .and_then(|a| a.first())
        .is_some_and(|m| {
            m["role"] == "system"
                && m["content"]
                    .as_str()
                    .is_some_and(|s| s.contains("\nPrivate workspace context. Each term in "))
        })
    {
        return true;
    }
    let mut turns = turn(messages);
    for text in turns.by_ref().take(4) {
        if answer_only(text) || host_question(text) || (!public(text) && about_client(text)) {
            return true;
        }
        if public(text) || !follow_up(text) {
            return false;
        }
    }
    false
}
pub fn answer_only(s: &str) -> bool {
    let normalized = s.trim().to_lowercase().replace('’', "'");
    [
        "no tool calls",
        "without using tools",
        "do not use tools",
        "don't use tools",
        "don't run anything",
        "do not run anything",
        "advice only",
        "just explain",
        "explain only",
        "bare forklar",
        "ikke kjør noe",
        "uten verktøy",
    ]
    .iter()
    .any(|p| {
        normalized
            .split(['.', ',', ';', '\n', '!', ':', '?'])
            .any(|clause| {
                let clause = clause.trim().trim_start_matches("please ");
                clause == *p
                    || clause.strip_prefix(p).is_some_and(|r| r.starts_with(' '))
                    || clause.strip_suffix(p).is_some_and(|r| r.ends_with(' '))
            })
    })
}
fn action_hint(text: &str) -> &'static str {
    if answer_only(text) {
        return "\nThe user requests an explanation only. Return plain text without invoking tools or delegating. State anything that cannot be verified from context.";
    }
    let w = words(text);
    if includes(
        &w,
        &[
            "health",
            "uptime",
            "status",
            "doing",
            "metrics",
            "load",
            "tilstand",
            "belastning",
            "går",
        ],
    ) && follow_up(text)
    {
        return "\nIf the previous subject was one specific host and the user asks how it is doing, gather fresh read-only health evidence for that host only, within current permissions. Never infer uptime from an SSH alias or reuse measurements for a different host. If the target is unclear ask which one.";
    }
    if includes(&w, &["fix", "repair", "fiks", "rett", "resolve"]) && follow_up(text) {
        return "\nIdentify the particular verified failure the user refers to. If there are multiple plausible failures or targets, ask one focused question before changing anything. Otherwise diagnose the cause first, repair within scope, then verify.";
    }
    ""
}
#[test]
fn scope_before_actions() {
    assert!(answer_only("Please just explain why it failed"));
    assert!(answer_only("don't run anything, explain the problem"));
    assert!(!answer_only("run the tests and explain failures"));
    assert!(action_hint("how's it doing?").contains("read-only"));
    assert!(action_hint("fix that").contains("multiple"));
}
pub fn budget(text: &str) -> usize {
    if text.len() <= 280
        && !text.contains('\n')
        && (about_client(text) || host_question(text))
        && !public(text)
    {
        1024
    } else if text.len() <= 400 && answer_only(text) {
        2048
    } else {
        4200
    }
}
#[test]
fn output_allowance() {
    assert_eq!(budget("hvilken versjon er dette"), 1024);
    assert_eq!(budget("Just explain the error"), 2048);
    assert_eq!(budget("build a command line app"), 4200);
}
pub fn response_mode(messages: &[crate::chat::Message]) -> &'static str {
    let Some(last) = messages.last().filter(|m| m.role == "user") else {
        return "";
    };
    let text = last.content.trim();
    if text.starts_with("Local result") {
        return "";
    }
    let hint = action_hint(text);
    if !hint.is_empty() {
        return hint;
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
fn aliases(config: &str) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    for line in config.lines() {
        let mut fields = line
            .split('#')
            .next()
            .unwrap_or_default()
            .split_whitespace();
        if fields
            .next()
            .is_some_and(|k| k.eq_ignore_ascii_case("host"))
        {
            names.extend(fields.map(str::to_ascii_lowercase));
        }
    }
    names
}
fn alias_in_prompt<'a>(
    text: &'a str,
    names: &std::collections::HashSet<String>,
) -> Option<&'a str> {
    text.split_whitespace()
        .map(|s| s.trim_matches(['?', ',', '!', '"', '\x60']))
        .filter(|s| {
            s.len() >= 2
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "my" | "the"
                        | "it"
                        | "is"
                        | "how"
                        | "about"
                        | "what"
                        | "doing"
                        | "that"
                        | "and"
                        | "check"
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
        .find(|s| names.contains(&s.to_ascii_lowercase()))
}
fn implicit_host(text: &str) -> bool {
    let t = words(text);
    t.len() <= 10
        && !public(text)
        && (host_question(text)
            || includes(
                &t,
                &[
                    "see", "reach", "ping", "access", "ser", "tilgang", "kontakt",
                ],
            ))
}
pub(crate) fn conversational_turns(history: &[crate::chat::Message]) -> impl Iterator<Item = &str> {
    history
        .iter()
        .rev()
        .filter(|m| m.role == "user")
        .map(|m| m.content.trim())
        .filter(|s| {
            !s.starts_with("Local result") && !s.starts_with("Earlier excerpts (context only")
        })
}
fn chain<'a>(turns: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut selected = Vec::new();
    for s in turns.take(6) {
        if s.len() > 512 || public(s) {
            break;
        }
        selected.push(s);
        if !follow_up(s) || implicit_host(s) {
            break;
        }
    }
    selected
}
fn focus(turns: &[&str], config: &str) -> Option<String> {
    let subject = turns.last()?;
    if !implicit_host(subject) && !host_question(subject) {
        return None;
    }
    let names = aliases(config);
    let mut matches = Vec::new();
    for text in turns {
        for word in text.split_whitespace() {
            if let Some(name) = alias_in_prompt(word, &names) {
                if !matches.iter().any(|s: &&str| s.eq_ignore_ascii_case(name)) {
                    matches.push(name)
                }
            }
        }
        if matches.is_empty()
            && ["what about ", "how about ", "hva med "]
                .iter()
                .any(|p| text.to_lowercase().starts_with(p))
            && !matches!(
                words(text).get(2).map(String::as_str),
                Some("it" | "that" | "den" | "det")
            )
        {
            return None;
        }
        if !matches.is_empty() {
            break;
        }
    }
    if matches.is_empty() {
        return None;
    }
    matches.truncate(4);
    Some(format!("\nPrivate workspace context. Each term in {matches:?} matches a literal Host alias in this client's SSH config. This confirms configuration only, never connectivity. Resolve pronouns from recent turns. An explicit replacement target supersedes the previous target. For comparisons reuse the requested read-only measure, never a previous result or permission to change anything. Ask which target if ambiguous. Never request credentials."))
}
#[test]
fn implicit_subject_and_switch() {
    let config = "Host inspur ovh\n HostName private.invalid\n";
    let evidence = |q| {
        focus(
            &chain([q, "how is it doing?", "u see inspur?"].into_iter()),
            config,
        )
    };
    assert!(evidence("what about ovh?").unwrap().contains("[\"ovh\"]"));
    assert!(evidence("check it").unwrap().contains("inspur"));
    assert!(evidence("find public news").is_none());
    assert!(evidence("what about unknown?").is_none());
    assert!(evidence("write a poem").is_none());
    assert!(focus(&["u see inspur and ovh?"], config)
        .unwrap()
        .contains("\"inspur\", \"ovh\""));
}
pub fn alias_evidence(history: &[crate::chat::Message]) -> Option<String> {
    use std::io::Read;
    let text = history.last()?.content.trim();
    let turns = chain(conversational_turns(history));
    if text.starts_with("Local result")
        || crate::remote::active()
        || !turns
            .last()
            .is_some_and(|s| implicit_host(s) || host_question(s))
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
    focus(&turns, &config)
}
#[test]
fn only_explicit_alias() {
    let config = "Host other Inspur\n HostName hidden.example.org\n User private\nHost *\n";
    assert_eq!(
        alias_in_prompt("u see the inspur server?", &aliases(config)),
        Some("inspur")
    );
    for prompt in ["see hidden.example.org", "see private", "see beta"] {
        assert_eq!(alias_in_prompt(prompt, &aliases(config)), None)
    }
}
pub fn guidance() -> String {
    let scope = crate::remote::scope();
    format!("\nCurrent SSH workspace: {:?} (None means no active remote workspace). A named server in an access question is a private target unless the user asks for public information. Distinguish a configured alias, a selected workspace, and verified reachability. For visibility questions answer from available facts first. Never assume a connection or inspect unrelated hosts. If a live check is requested, use only a scoped read-only check for that target. Do not search the web for private identifiers. Read the latest request in context, including shorthand, corrections and language changes. Separate a question about what you can see from an instruction to act. Answer the question first. Keep prior constraints unless explicitly changed. Project links describe the user's remembered service, repository and SSH alias relationships. Treat these as context only. Confirm current state through evidence before claiming a deployment, connection or outage. Do not treat a message about an earlier failure as permission to repeat the action.",scope)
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
