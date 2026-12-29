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
pub fn local(messages: &Value) -> bool {
    messages
        .as_array()
        .and_then(|a| a.last())
        .is_some_and(|m| m["role"] == "user" && m["content"].as_str().is_some_and(host_question))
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
