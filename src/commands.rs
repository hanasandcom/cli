// Match whole phrases before parsing arguments. Never lowercase a title, task,
// or ordinary prompt, and never guess a command from a substring.
pub fn route(text: &str) -> String {
    let input = text.trim();
    if input.contains(['\n', '\r']) {
        return text.to_owned();
    }
    let explicit = input.starts_with('/');
    let raw = input.strip_prefix('/').unwrap_or(input);
    let normalized = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let phrase = normalized.trim_end_matches(['?', '!', '.']);
    let phrase = ["please ", "can you ", "could you ", "kan du "]
        .iter()
        .find_map(|p| phrase.strip_prefix(p))
        .unwrap_or(phrase);
    let command = match phrase {
        "restart" | "restart cli" | "start på nytt" => "/restart",
        "3d" => "/3d",
        "preview" | "show preview" | "forhåndsvisning" => "/preview",
        "menu" | "meny" | "show menu" | "vis meny" => "/menu",
        "help" | "--help" | "-h" | "hjelp" | "commands" | "kommandoer" | "show commands"
        | "vis kommandoer" => "/help",
        "versions" | "--versions" | "versjoner" | "show versions" | "vis versjoner" => "/versions",
        "version"
        | "--version"
        | "-v"
        | "versjon"
        | "show version"
        | "vis versjon"
        | "hvilken versjon er dette"
        | "hvilken versjon er du"
        | "hvilken versjon har jeg"
        | "hvilken versjon kjører jeg"
        | "hvilken versjon bruker jeg"
        | "hvilken cli-versjon har jeg"
        | "hvilken versjon av hanasand cli er dette"
        | "hva er versjonen"
        | "hva er versjonen din"
        | "what version is this"
        | "what version are you"
        | "what version am i running"
        | "what version am i using"
        | "which version is this"
        | "what version of hanasand cli am i running"
        | "what is your version"
        | "what's your version"
        | "cli version"
        | "hanasand version" => "/version",
        "update"
        | "oppdater"
        | "update cli"
        | "update hanasand"
        | "oppdater hanasand"
        | "check for updates"
        | "se etter oppdateringer" => "/update",
        "sync" | "synk" | "sync chats" | "synkroniser" | "synkroniser samtaler" => "/sync",
        "history"
        | "historikk"
        | "transcript"
        | "show history"
        | "vis historikk"
        | "show this conversation" => "/history",
        "clear" | "clear screen" | "cls" | "tøm skjermen" => "/clear",
        "new"
        | "new chat"
        | "start a new chat"
        | "create new chat"
        | "start new chat"
        | "ny chat"
        | "ny samtale"
        | "start en ny samtale" => "/new",
        "resume" | "--resume" | "switch" | "resume chat" | "switch chat" | "open chat"
        | "gjenoppta" | "bytt chat" | "bytt samtale" => "/resume",
        "continue"
        | "--continue"
        | "-c"
        | "continue last chat"
        | "fortsett"
        | "fortsett siste samtale" => "/continue",
        "previous" | "prev" | "previous chat" | "forrige" | "forrige chat" | "forrige samtale" => {
            "/prev"
        }
        "next" | "next chat" | "neste" | "neste chat" | "neste samtale" => "/next",
        "rename" | "rename chat" | "endre navn" => "/rename",
        "delete"
        | "delete chat"
        | "delete this chat"
        | "delete current chat"
        | "delete this conversation"
        | "slett"
        | "slett chatten"
        | "slett denne chatten"
        | "slett denne samtalen" => "/delete",
        "agents" | "agent" | "team" | "agenter" | "vis agenter" | "show agents" | "subagents" => {
            "/agents"
        }
        "approvals" | "godkjenninger" => "/approvals",
        "approvals on" | "godkjenninger på" => "/approvals on",
        "approvals off" | "godkjenninger av" => "/approvals off",
        "desktop"
        | "install desktop"
        | "install hanasand desktop"
        | "installer desktop"
        | "installer hanasand desktop" => "/desktop",
        "login" | "hanasand login" | "sign in" | "logg inn" => "login",
        "logout" | "log out" | "sign out" | "logg ut" => "/logout",
        "quit" | "exit" | "avslutt" => "/exit",
        _ if list_request(phrase) => "/chats",
        _ => return with_arguments(raw, explicit).unwrap_or_else(|| text.to_owned()),
    };
    command.into()
}

fn list_request(phrase: &str) -> bool {
    let noun = [
        "show me ",
        "show ",
        "list ",
        "see ",
        "vis meg ",
        "vis ",
        "vise meg ",
        "vise ",
        "list opp ",
    ]
    .iter()
    .find_map(|p| phrase.strip_prefix(p))
    .unwrap_or(phrase);
    matches!(
        noun,
        "chats"
            | "my chats"
            | "all chats"
            | "all my chats"
            | "saved chats"
            | "my saved chats"
            | "recent chats"
            | "conversations"
            | "my conversations"
            | "chat history"
            | "my chat history"
            | "samtaler"
            | "samtalene"
            | "samtalene mine"
            | "mine samtaler"
            | "chatter"
            | "chattene"
            | "chattene mine"
            | "mine chatter"
            | "alle chattene mine"
            | "alle samtalene mine"
            | "chatlogg"
    )
}

fn with_arguments(raw: &str, explicit: bool) -> Option<String> {
    let (verb, rest) = raw.split_once(char::is_whitespace)?;
    let arg = rest.trim();
    if arg.is_empty() {
        return None;
    }
    let verb = verb.to_lowercase();
    match verb.as_str() {
        "3d" => Some(format!("/3d {arg}")),
        "agent" => Some(format!("/agent {arg}")),
        "agents" | "team" | "agenter" => Some(format!("/agents {arg}")),
        "chats" | "samtaler" | "chatter" => Some(format!("/chats {arg}")),
        "resume" | "--resume" | "switch" | "open" | "gjenoppta" | "åpne" | "bytt" => {
            let lower = arg.to_lowercase();
            let number = [
                "chat ",
                "to chat ",
                "conversation ",
                "samtale ",
                "til samtale ",
                "til chat ",
            ]
            .iter()
            .find_map(|p| lower.strip_prefix(p))
            .unwrap_or(&lower)
            .trim_end_matches(['?', '!', '.']);
            if number.bytes().all(|c| c.is_ascii_digit()) && !number.is_empty() {
                Some(format!("/resume {number}"))
            } else {
                None
            }
        }
        "rename" | "omdøp" => {
            let lower = arg.to_lowercase();
            for prefix in [
                "this chat to ",
                "chat to ",
                "this conversation to ",
                "chatten til ",
                "samtalen til ",
            ] {
                if !explicit && lower.starts_with(prefix) {
                    return Some(format!("/rename {}", arg.get(prefix.len()..)?));
                }
            }
            // File operations stay prompts. An explicit /rename always takes
            // the rest of the line literally, including paths and punctuation.
            let first = lower.split_whitespace().next()?;
            if !explicit
                && (matches!(
                    first,
                    "file"
                        | "files"
                        | "folder"
                        | "directory"
                        | "the"
                        | "this"
                        | "my"
                        | "fil"
                        | "filen"
                        | "mappe"
                        | "mappen"
                ) || first.contains(['.', '/', '\\'])
                    || first.contains('_')
                    || lower.ends_with(" everywhere")
                    || lower.contains(" to ")
                    || lower.contains(" til "))
            {
                None
            } else {
                Some(format!("/rename {arg}"))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_and_aliases() {
        for (text, want) in [
            ("hanasand login", "login"),
            ("/login", "login"),
            ("login", "login"),
            ("explain hanasand login", "explain hanasand login"),
            ("chats", "/chats"),
            ("Show me my chats!", "/chats"),
            ("Can you list all my chats?", "/chats"),
            ("Vis meg chattene mine", "/chats"),
            ("Kan du vise meg chattene mine?", "/chats"),
            ("chats Project X", "/chats Project X"),
            ("resume 2", "/resume 2"),
            ("switch 3", "/resume 3"),
            ("open chat 5", "/resume 5"),
            ("åpne samtale 12", "/resume 12"),
            ("rename New Title", "/rename New Title"),
            ("rename this chat to New Title", "/rename New Title"),
            ("/rename file.txt", "/rename file.txt"),
            ("team One | Two", "/agents One | Two"),
            ("agent Use Go", "/agent Use Go"),
            ("approvals off", "/approvals off"),
            ("godkjenninger på", "/approvals on"),
            ("delete this chat", "/delete"),
            ("slett denne samtalen", "/delete"),
            ("--continue", "/continue"),
            ("quit", "/exit"),
            ("3d", "/3d"),
            ("3d An Object", "/3d An Object"),
            ("restart", "/restart"),
            ("restart vm demo", "restart vm demo"),
            ("clear", "/clear"),
            ("/clear", "/clear"),
            ("new", "/new"),
            ("meny", "/menu"),
            ("versions", "/versions"),
            ("/versions", "/versions"),
            ("versjoner", "/versions"),
            ("versjon", "/version"),
            ("Hvilken versjon er dette?", "/version"),
            ("What version is this?", "/version"),
            (
                "hvilken versjon av python bruker jeg?",
                "hvilken versjon av python bruker jeg?",
            ),
        ] {
            assert_eq!(route(text), want, "{text}")
        }
    }
    #[test]
    fn preserve_prompts() {
        for text in [
            "delete foo.txt",
            "slett denne filen",
            "rename file",
            "delete\nchat",
            "rename foo.txt to bar.txt",
            "rename the folder",
            "update code",
            "create new chat app",
            "show me my chats in this screenshot",
            "switch branches",
            "open notes.md",
            "continue writing",
            "/tmp/demo",
            "my chats need work",
            "  keep  Spacing  ",
        ] {
            assert_eq!(route(text), text)
        }
    }
}
