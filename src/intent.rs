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
    // "Is it online?" usually asks about the last subject's reachability.
    // Explicit lookup verbs and public sources still override this reading.
    let availability = includes(tokens, &["online"])
        && includes(
            tokens,
            &[
                "is", "are", "still", "er", "fortsatt", "host", "server", "serveren", "ssh",
            ],
        )
        && !includes(tokens, &["look", "lookup", "find", "finn", "search", "søk"]);
    (!availability && includes(tokens, &["online"]))
        || includes(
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
                "wikipedia",
            ],
        )
        || (includes(tokens, &["search", "søk"])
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
            "online",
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

    host && access && !is_public(text, &tokens)
}
pub(crate) fn follow_up(text: &str) -> bool {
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
    if terms.len() <= 5
        && matches!(
            first.as_str(),
            "and"
                | "og"
                | "also"
                | "actually"
                | "instead"
                | "heller"
                | "nei"
                | "nah"
                | "no"
                | "not"
                | "ikke"
        )
    {
        return true;
    }
    if terms.len() == 1
        && matches!(
            first.as_str(),
            "status"
                | "uptime"
                | "belastning"
                | "tilstand"
                | "again"
                | "videre"
                | "fortsett"
                | "continue"
                | "latter"
                | "former"
                | "andre"
        )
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
                | ("same", "for")
                | ("what", "next")
                | ("go", "ahead")
                | ("prøv", "igjen")
        ) {
            return true;
        }
    }
    includes(
        &terms,
        &[
            "it", "that", "this", "those", "same", "there", "den", "det", "denne", "der", "samme",
            "igjen", "instead", "heller", "its", "them", "han", "dennes",
        ],
    )
}
fn about_client(text: &str) -> bool {
    crate::dialogue::client_question(&words(text))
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
                && m["content"].as_str().is_some_and(|s| {
                    s.starts_with(crate::dialogue::DIRECT)
                        || s.contains("\nPrivate workspace context. Each term in ")
                })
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
        "only explain",
        "just tell me",
        "just answer",
        "answer only",
        "ikke gjør noe",
        "bare svar",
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
pub(crate) fn observation(text: &str) -> bool {
    if text.len() > 180 || text.contains(['?', ';', '\n']) || public(text) {
        return false;
    }
    let w = words(text);
    let s = w.join(" ");
    [
        "that s ", "that is ", "this is ", "it s ", "det er ", "den er ", "det var ",
    ]
    .iter()
    .any(|p| s.starts_with(p))
        && includes(
            &w,
            &[
                "higher",
                "lower",
                "slower",
                "faster",
                "unexpected",
                "worse",
                "høyere",
                "lavere",
                "tregere",
                "raskere",
                "uventet",
                "verre",
            ],
        )
        && !includes(
            &w,
            &[
                "fix", "deploy", "run", "stop", "restart", "change", "reduce", "increase", "fiks",
                "rett", "endre", "start", "stopp", "sjekk", "check",
            ],
        )
}
#[test]
fn observations_do_not_authorize_edits() {
    assert!(observation("that's higher than usual"));
    assert!(observation("det er tregere nå"));
    assert!(!observation("that's higher, fix it"));
    assert!(!observation("is it higher?"));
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
            "online",
            "reachable",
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
    if !includes(
        &w,
        &[
            "fix",
            "repair",
            "resolve",
            "fiks",
            "rett",
            "deploy",
            "implement",
            "change",
            "endre",
        ],
    ) {
        if matches!(
            w.join(" ").as_str(),
            "did it work"
                | "did that work"
                | "did it pass"
                | "is it fixed"
                | "fungerte det"
                | "gikk det"
                | "er det fikset"
        ) {
            return "\nCheck the latest relevant result against the original success condition. State what was verified and what is still unknown. Do not repeat the original action. If needed, use a permitted read-only check.";
        }
        if includes(
            &w,
            &[
                "diagnose",
                "investigate",
                "debug",
                "undersøk",
                "feilsøk",
                "why",
                "hvorfor",
            ],
        ) {
            return "\nSeparate observations from likely causes. Use the narrowest relevant read-only evidence if authorized. Explain a way to distinguish competing causes. Diagnosis alone does not authorize edits or a deployment.";
        }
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
    assert!(action_hint("did it work?").contains("success condition"));
    assert!(action_hint("investigate the timeout").contains("read-only"));
    assert!(!action_hint("investigate and fix it").contains("Diagnosis alone"));
}
pub fn deep_request(text: &str) -> bool {
    if text.len() > 4096 {
        return true;
    }
    let t = words(text);
    includes(
        &t,
        &[
            "diagnose",
            "investigate",
            "refactor",
            "migrate",
            "architecture",
            "debug",
            "feilsøk",
            "undersøk",
            "migrer",
            "arkitektur",
        ],
    ) || (includes(
        &t,
        &["implement", "fix", "repair", "implementer", "fiks", "rett"],
    ) && includes(
        &t,
        &[
            "test",
            "verify",
            "deploy",
            "release",
            "publish",
            "verifiser",
            "publiser",
        ],
    ))
}
#[test]
fn depth_by_task() {
    assert!(deep_request("fix and verify it"));
    assert!(deep_request("undersøk feilen"));
    assert!(!deep_request("which version is this?"))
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
// Use the last real exchange, even when a rejected model proposal added a
// synthetic result after it. Assistant output never confers authorization.
fn assent(text: &str) -> bool {
    matches!(
        text,
        "yes"
            | "yeah"
            | "yep"
            | "yup"
            | "sure"
            | "ja"
            | "ok"
            | "okay"
            | "yes please"
            | "yes pls"
            | "yep pls"
            | "sure thing"
            | "go for it"
            | "go ahead"
            | "do it"
            | "please do"
            | "pls do"
            | "ja takk"
            | "kjør på"
            | "gjør det"
            | "gjerne"
            | "ja gjerne"
            | "gjør gjerne det"
    )
}
#[test]
fn informal_assent_is_bounded() {
    for q in ["yes pls", "ja gjerne", "sure thing"] {
        assert!(assent(q))
    }
    for q in ["sure about that", "ok but wait", "ja men nei"] {
        assert!(!assent(q))
    }
}
const VERBAL_OFFER: &str = "\nGive the accepted verbal answer directly.";
// Only annotate the transient inference copy. Keep literal user history intact.
pub fn ground_confirmation(history: &[crate::chat::Message], clean: &mut [crate::chat::Message]) {
    if dialogue(history) != Some(VERBAL_OFFER) {
        return;
    }
    let Some(last) = clean
        .last_mut()
        .filter(|m| m.role == "user" && assent(&words(&m.content).join(" ")))
    else {
        return;
    };
    let Some(offer) = history
        .iter()
        .rev()
        .nth(1)
        .filter(|m| m.role == "assistant")
    else {
        return;
    };
    let instruction = if includes(&words(&offer.content), &["repeat", "restate", "gjenta"]) {
        "Yes, repeat the information you offered. Give only the requested value from the latest exchange."
    } else {
        "Yes, please provide the explanation or summary you just offered using our conversation."
    };
    last.content
        .push_str(&format!("\n[Confirmation: {instruction}]"));
}
fn dialogue(history: &[crate::chat::Message]) -> Option<&'static str> {
    let (index, last) = history.iter().enumerate().rev().find(|(_, m)| {
        m.role == "user"
            && !m.content.starts_with("Local result")
            && !m.content.starts_with("Earlier excerpts (context only")
    })?;
    if last.content.len() > 100 {
        return None;
    }
    let t = words(&last.content).join(" ");
    if matches!(
        t.as_str(),
        "no" | "nope"
            | "nah"
            | "nei"
            | "cancel"
            | "stop"
            | "stop it"
            | "not that one"
            | "leave it alone"
            | "leave that alone"
            | "nah leave that alone"
            | "nei la den være"
            | "ikke den"
            | "not that"
            | "no leave it"
            | "hold up"
            | "wait"
            | "pause"
            | "vent litt"
            | "vent"
            | "not yet"
            | "ikke ennå"
            | "never mind"
            | "nevermind"
            | "don t"
            | "avbryt"
            | "stopp"
            | "la være"
            | "glem det"
    ) {
        return Some("\nThe user declined or stopped the proposed work. Respond briefly in their language. Do not perform actions, continue an earlier task, plan or delegate.");
    }
    if matches!(
        t.as_str(),
        "what s next"
            | "whats next"
            | "what next"
            | "what should we do next"
            | "hva nå"
            | "hva blir neste"
            | "hva er neste steg"
    ) {
        return Some("\nRecommend the next unfinished step only.");
    }
    if [
        "no i meant ",
        "nah i meant ",
        "i meant ",
        "nei jeg mente ",
        "jeg mente ",
        "actually just ",
        "no just ",
    ]
    .iter()
    .any(|p| t.starts_with(p))
        && !includes(
            &words(&t),
            &[
                "run", "test", "check", "fix", "deploy", "update", "send", "open", "read",
                "search", "build", "delete", "change", "kjør", "sjekk", "fiks", "oppdater", "bygg",
                "slett", "endre",
            ],
        )
    {
        return Some("\nThe user corrected the subject. Answer about the replacement using available evidence. Discard the rejected interpretation and pending proposals. No tool use was authorized by this correction.");
    }
    if !assent(&t) {
        return None;
    }
    let prior = history[..index].last().filter(|m| m.role == "assistant");
    if prior.is_some()
        && conversational_turns(&history[..index])
            .next()
            .is_some_and(|q| about_client(q) && !public(q))
    {
        return Some("\nThe original question concerns the running client. Resolve the short reply using the supplied CLI version, with no system inspection or tool calls. Do not widen the scope to infrastructure.");
    }
    let ambiguous = prior.is_none_or(|m| {
        let text = m.content.trim();
        let question = text.rsplit_once('?').map_or(text, |(q, _)| {
            q.rsplit(['.', '\n', '!']).next().unwrap_or(q)
        });
        let normalized = words(question).join(" ");
        [
            "what ", "which ", "who ", "when ", "where ", "how ", "why ", "hva ", "hvilken ",
            "hvilke ", "hvem ", "hvor ", "hvordan ", "når ",
        ]
        .iter()
        .any(|p| normalized.starts_with(p))
            || text.matches('?').count() > 1
            || (!text.contains('?')
                && !single_proposal(text)
                && !includes(
                    &words(text),
                    &[
                        "can",
                        "could",
                        "propose",
                        "recommend",
                        "suggest",
                        "kan",
                        "foreslår",
                        "anbefaler",
                    ],
                ))
            || includes(&words(question), &["or", "eller"])
            || text.starts_with('{')
    });
    if !ambiguous
        && prior.is_some_and(|m| {
            let q = m
                .content
                .trim_end_matches(['?', ' ', '\n'])
                .rsplit(['.', '!', '\n'])
                .next()
                .unwrap_or_default();
            let tokens = words(q);
            includes(
                &tokens,
                &[
                    "repeat",
                    "restate",
                    "recap",
                    "summarize",
                    "explain",
                    "gjenta",
                    "forklare",
                    "oppsummere",
                ],
            ) && !includes(
                &tokens,
                &[
                    "and",
                    "og",
                    "run",
                    "execute",
                    "command",
                    "kommando",
                    "kjør",
                    "deploy",
                    "test",
                    "steps",
                    "process",
                    "operation",
                    "action",
                ],
            )
        })
    {
        return Some(VERBAL_OFFER);
    }
    ambiguous.then_some("\nThis short confirmation does not identify one next step. Resolve the alternatives with one specific clarification in the user's language. Do not call tools, delegate or assume a choice.")
}
fn factual_scope(text: &str) -> Option<&'static str> {
    let w = words(text);
    if w.len() <= 9
        && includes(&w, &["ssh"])
        && includes(&w, &["session", "workspace", "økt", "økten"])
        && includes(&w, &["connected", "active", "aktiv", "tilkoblet"])
        && w.iter().all(|v| {
            matches!(
                v.as_str(),
                "is" | "my"
                    | "this"
                    | "the"
                    | "our"
                    | "here"
                    | "current"
                    | "currently"
                    | "ssh"
                    | "session"
                    | "workspace"
                    | "connected"
                    | "active"
                    | "er"
                    | "min"
                    | "økt"
                    | "økten"
                    | "aktiv"
                    | "tilkoblet"
                    | "her"
            )
        })
    {
        return Some("\nReport the selected SSH workspace only. No network check was requested.");
    }
    if public(text)
        || includes(
            &w,
            &[
                "and",
                "then",
                "og",
                "så",
                "run",
                "execute",
                "kjør",
                "fix",
                "fiks",
                "check",
                "sjekk",
                "test",
                "ping",
                "online",
                "status",
                "reachable",
                "connect",
                "deploy",
                "remove",
                "change",
                "show",
                "read",
                "open",
            ],
        )
    {
        return None;
    }
    if includes(&w, &["tilgang", "access", "see", "ser"])
        && includes(&w, &["private", "my", "min", "mine", "our", "vår"])
        && includes(&w, &["host", "vert", "server", "serveren"])
        && w.len() <= 10
    {
        return Some("\nReport configured access only. Connectivity requires verification.");
    }
    if about_client(text) {
        return Some("\nUse the running CLI version in the session facts. Answer directly without planning or inspecting hosts.");
    }
    if implicit_host(text)
        && includes(&w, &["see", "ser", "synlig"])
        && w.len() <= 7
        && !includes(
            &w,
            &[
                "logs", "files", "file", "on", "på", "in", "inside", "output", "error",
            ],
        )
    {
        return Some("\nAnswer visibility from available workspace evidence only. Distinguish configured aliases from verified connectivity. Do not probe, search or invent access.");
    }
    None
}
#[test]
fn limit_probes() {
    for q in [
        "u see the inspur server",
        "ser du alpha",
        "hvilken versjon er dette",
    ] {
        assert!(factual_scope(q).is_some(), "{q}")
    }
    for q in [
        "is alpha online",
        "can u see files on alpha",
        "what version of python is running",
        "see alpha and ping it",
    ] {
        assert!(factual_scope(q).is_none(), "{q}")
    }
}
fn single_proposal(text: &str) -> bool {
    if text.len() > 1200 || text.lines().count() > 4 {
        return false;
    }
    let w = words(text);
    let phrase = w.join(" ");
    [
        "i can ",
        "i recommend ",
        "i propose ",
        "next step ",
        "jeg kan ",
        "jeg anbefaler ",
        "neste steg ",
    ]
    .iter()
    .any(|p| phrase.starts_with(p))
        && !includes(
            &w,
            &[
                "or",
                "eller",
                "alternatively",
                "either",
                "perhaps",
                "maybe",
                "could",
                "kanskje",
                "cannot",
                "not",
                "ikke",
                "unless",
                "if",
                "hvis",
            ],
        )
}
#[test]
fn act_on_unambiguous_recommendation() {
    use crate::chat::Message;
    let mode = |s: &str| {
        response_mode(&[
            Message::new("assistant", s.into()),
            Message::new("user", "go for it".into()),
        ])
    };
    assert!(mode("I recommend running the local tests.").contains("single offer"));
    assert!(mode("Jeg kan teste eller bygge.").contains("clarification"));
    assert!(!single_proposal("I can if you specify a host."));
}
fn accepted_offer(messages: &[crate::chat::Message]) -> bool {
    let Some((last, earlier)) = messages.split_last() else {
        return false;
    };
    last.role == "user"
        && last.content.len() <= 100
        && assent(&words(&last.content).join(" "))
        && earlier.last().is_some_and(|m| {
            m.role == "assistant"
                && (m.content.trim_end().ends_with('?') || single_proposal(&m.content))
        })
        && dialogue(messages).is_none()
}
#[test]
fn assent_binds_to_single_offer() {
    use crate::chat::Message;
    let check = |a: &str| {
        accepted_offer(&[
            Message::new("assistant", a.into()),
            Message::new("user", "kjør på".into()),
        ])
    };
    assert!(!check("Would you like me to repeat the label?"));
    let h = [
        Message::new("assistant", "Would you like me to repeat the label?".into()),
        Message::new("user", "kjør på".into()),
    ];
    assert!(forbid_actions(&h));
    assert!(response_mode(&h).contains("verbal answer"));
    let mut clean = h.to_vec();
    ground_confirmation(&h, &mut clean);
    assert!(clean[1].content.contains("repeat the information"));
    assert_eq!(h[1].content, "kjør på");
    assert!(check("Should I run tests?"));
    assert!(!check("Should I build or deploy?"));
    assert!(!check("Done."));
    assert!(!check("Which folder should I open?"));
}
fn inherited_limit(history: &[crate::chat::Message]) -> bool {
    let mut turns = conversational_turns(history);
    for text in turns.by_ref().take(5) {
        if answer_only(text) {
            return true;
        }
        let t = words(text);
        if t.len() > 10
            || public(text)
            || includes(
                &t,
                &[
                    "now",
                    "run",
                    "execute",
                    "test",
                    "check",
                    "apply",
                    "deploy",
                    "fix",
                    "build",
                    "change",
                    "update",
                    "kjør",
                    "sjekk",
                    "bygg",
                    "fiks",
                    "endre",
                    "oppdater",
                    "gjør",
                    "implement",
                ],
            )
            || !(follow_up(text) || assent(&t.join(" ")) || ordinal(text).is_some())
        {
            return false;
        }
    }
    false
}
#[test]
fn keep_advice_scope_across_fragments() {
    use crate::chat::Message;
    let check = |s: &str| {
        inherited_limit(&[
            Message::new("user", "advice only for alpha".into()),
            Message::new("assistant", "Consider A".into()),
            Message::new("user", s.into()),
        ])
    };
    assert!(check("and beta?"));
    assert!(!check("now run tests"));
    assert!(!check("unrelated request"));
}
// Conversational recall requires an earlier turn. A live status request,
// external lookup or imperative must retain the ordinary action protocol.
fn recall_question(text: &str) -> bool {
    if text.len() > 180 || text.contains(['\n', ';', '`']) || public(text) {
        return false;
    }
    let w = words(text);
    if includes(
        &w,
        &[
            "failed", "fail", "failure", "error", "crash", "build", "logs", "feil", "why",
            "hvorfor", "run", "check", "test", "show", "open", "find", "read", "inspect", "deploy",
            "delete", "fix", "change", "execute", "search", "send", "write", "update", "status",
            "live", "now", "online", "current", "today", "latest", "kjør", "sjekk", "finn",
            "endre", "søk", "slett", "vis", "åpne", "oppdater",
        ],
    ) {
        return false;
    }
    let s = w.join(" ");
    (text.ends_with('?')
        && [
            "at that time",
            "back then",
            "earlier",
            "den gang",
            "på det tidspunktet",
        ]
        .iter()
        .any(|p| s.ends_with(p)))
        || (matches!(
            w.first().map(String::as_str),
            Some("name" | "describe" | "explain" | "list" | "beskriv" | "forklar")
        ) && includes(&w, &["next", "previous", "neste", "forrige"])
            && includes(&w, &["step", "steps", "stage", "steg", "trinn"]))
        || s.starts_with("remind me ")
        || s.starts_with("minn meg ")
        || (text.ends_with('?')
            && (includes(
                &w,
                &[
                    "was", "were", "did", "had", "called", "var", "hadde", "het", "kalte",
                ],
            ) && includes(
                &w,
                &[
                    "we", "you", "i", "it", "that", "one", "which", "how", "what", "hva", "vi",
                    "du", "den", "det", "hvilken", "hvilket",
                ],
            ) || includes(
                &w,
                &[
                    "other", "andre", "former", "latter", "slower", "faster", "raskest",
                    "previous", "forrige", "again", "igjen",
                ],
            ) && !includes(&w, &["server", "host", "serveren", "doing", "health"])))
}
fn conversation_lookup(history: &[crate::chat::Message]) -> bool {
    let mut turns = conversational_turns(history);
    let Some(q) = turns.next() else { return false };
    let Some(previous) = turns.next() else {
        return false;
    };
    if q.len() <= 140 && previous.len() <= 512 && !public(q) && !q.contains([';', '\n']) {
        let w = words(q);
        let prior = words(previous);
        // A historical question followed by a single replacement subject
        // asks for the same observation, not a new measurement.
        if w.len() == 2
            && matches!(w[0].as_str(), "and" | "og")
            && recall_question(previous)
            && !includes(
                &w,
                &[
                    "now", "nå", "live", "status", "today", "run", "deploy", "restart", "test",
                    "check", "fix", "stop", "sjekk", "kjør",
                ],
            )
            && conversational_turns(history)
                .skip(2)
                .take(2)
                .filter(|s| s.len() <= 1024)
                .any(|s| words(s).contains(&w[1]))
        {
            return true;
        }
        if q.ends_with('?')
            && includes(
                &prior,
                &["renamed", "omdøpt", "kaller", "named", "navn", "name"],
            )
            && includes(&w, &["name", "navn", "heter", "called"])
            && w.len() <= 9
            && !includes(
                &w,
                &[
                    "check", "lookup", "fetch", "verify", "change", "update", "sjekk", "endre",
                    "find",
                ],
            )
        {
            return true;
        }
    }
    if q.len() < 150 && previous.len() < 512 && !public(q) && !q.contains([';', '\n']) {
        let s = words(q).join(" ");
        let rest = [
            "same question for ",
            "samme spørsmål om ",
            "i meant ",
            "jeg mente ",
            "nei mente ",
            "no meant ",
        ]
        .iter()
        .find_map(|prefix| s.strip_prefix(prefix));
        if let Some(target) = rest {
            let prior = words(previous);
            if target.split_whitespace().count() <= 8
                && includes(
                    &prior,
                    &[
                        "was",
                        "did",
                        "had",
                        "var",
                        "hadde",
                        "het",
                        "called",
                        "discuss",
                        "discussed",
                        "snakket",
                    ],
                )
                && !includes(
                    &prior,
                    &[
                        "check", "run", "deploy", "sjekk", "kjør", "live", "online", "status",
                    ],
                )
                && !includes(
                    &words(target),
                    &[
                        "do", "run", "fix", "deploy", "delete", "change", "check", "sjekk", "kjør",
                        "slett", "update", "send", "test", "open", "edit", "search", "restart",
                        "stop", "online", "live", "status", "now", "today", "current", "health",
                        "ping", "connect",
                    ],
                )
            {
                return true;
            }
        }
        if (s.starts_with("what comes ")
            || s.starts_with("which comes ")
            || s.starts_with("hva kommer "))
            && includes(&words(q), &["before", "after", "next", "før", "etter"])
            && !includes(&words(q), &["today", "live", "latest", "now", "current"])
        {
            return true;
        }
    }
    if q.len() < 180 && previous.len() < 512 && about_client(previous) && !public(q) {
        let t = words(q);
        if includes(
            &t,
            &[
                "no", "nah", "not", "ikke", "meant", "instead", "mente", "nei",
            ],
        ) && includes(&t, &["app", "cli", "client", "version", "versjon"])
            && !includes(
                &t,
                &[
                    "install", "run", "check", "update", "upgrade", "sjekk", "deploy", "server",
                    "model", "latest", "nyeste",
                ],
            )
        {
            return true;
        }
    }
    if q.len() < 180 && q.ends_with('?') && previous.len() < 600 && !public(q) {
        let t = words(q);
        if matches!(
            t.first().map(String::as_str),
            Some("what" | "how" | "which" | "hvor" | "hva" | "hvilken")
        ) && includes(
            &t,
            &[
                "gap",
                "difference",
                "higher",
                "faster",
                "slower",
                "apart",
                "skilte",
                "forskjell",
                "raskere",
            ],
        ) && previous
            .split_whitespace()
            .filter(|s| s.starts_with(|c: char| c.is_ascii_digit()))
            .count()
            >= 2
            && !includes(
                &t,
                &[
                    "check", "run", "search", "sjekk", "live", "now", "lookup", "fetch", "update",
                ],
            )
        {
            return true;
        }
    }
    if recall_question(q) {
        return true;
    }
    if q.len() < 120
        && !public(q)
        && ["same question for ", "samme spørsmål om "]
            .iter()
            .any(|p| q.to_lowercase().starts_with(p))
    {
        return recall_question(previous) && q.split_whitespace().count() == 4;
    }
    if q.len() > 160 || public(q) || previous.len() > 500 || !q.ends_with('?') {
        return false;
    }
    let t = words(q);
    let prior = words(previous);
    // A decision question about a subject named in the prior exchange.
    matches!(
        t.first().map(String::as_str),
        Some("which" | "hvilken" | "hvilket")
    ) && (t.iter().any(|w| w.len() >= 4 && prior.contains(w))
        || (includes(&t, &["step", "stage", "steg", "trinn"])
            && includes(
                &prior,
                &["done", "finished", "pause", "plan", "paused", "ferdig"],
            ))
        || includes(
            &prior,
            &[
                "chose",
                "picked",
                "selected",
                "renamed",
                "finished",
                "completed",
                "decided",
                "valgte",
                "ferdig",
                "fullførte",
            ],
        ))
        && includes(
            &t,
            &[
                "should",
                "next",
                "follows",
                "left",
                "remaining",
                "bør",
                "neste",
            ],
        )
        && !includes(
            &t,
            &[
                "run", "check", "execute", "deploy", "test", "fetch", "live", "latest", "now",
                "kjør", "sjekk",
            ],
        )
}
#[test]
fn corrected_client_uses_verified_session() {
    use crate::chat::Message;
    let h = [
        Message::new("user", "What version is this?".into()),
        Message::new("assistant", "The server runs Linux 6.8.".into()),
        Message::new(
            "user",
            "ikke serveren. hvilken versjon av terminalklienten?".into(),
        ),
    ];
    assert!(forbid_actions(&h));
    assert!(response_mode(&h).contains("verified Hanasand CLI version"));
}
#[test]
fn historical_switch() {
    use crate::chat::Message;
    let lookup = |q: &str| {
        conversation_lookup(&[
            Message::new("user", "alpha and beta were measured".into()),
            Message::new("user", "how many did alpha have?".into()),
            Message::new("user", q.into()),
        ])
    };
    assert!(lookup("and beta?"));
    assert!(!lookup("and now?"));
    assert!(!lookup("and gamma?"));
}
#[test]
fn recall_scope() {
    use crate::chat::Message;
    let check = |prior: &str| {
        conversation_lookup(&[
            Message::new("user", prior.into()),
            Message::new("user", "same question for beta".into()),
        ])
    };
    assert!(check("how many did it have?"));
    assert!(!check("can you check the health of alpha?"));
    assert!(check("How many did alpha have?"));
    assert!(!check("Can you check the status?"));
    assert!(check("We discussed the accounts."));
    let history = [
        Message::new("user", "Which was faster?".into()),
        Message::new("user", "same question for production now".into()),
    ];
    assert!(!conversation_lookup(&history));
    for q in [
        "which was faster?",
        "what did we pick?",
        "how was it back then?",
        "describe the next stage",
        "what was the identifier?",
        "hva het den andre?",
        "remind me of its id",
    ] {
        assert!(recall_question(q), "{q}")
    }
    for q in [
        "why did the build fail?",
        "check the other one",
        "how is the other host doing?",
        "run the previous test again?",
        "search the web for what happened",
        "deploy the other one?",
    ] {
        assert!(!recall_question(q), "{q}")
    }
}
pub fn recall_only(history: &[crate::chat::Message]) -> bool {
    let Some(q) = conversational_turns(history).next() else {
        return false;
    };
    if q.len() > 512
        || includes(
            &words(q),
            &[
                "working",
                "directory",
                "cwd",
                "folder",
                "path",
                "project",
                "workspace",
                "mappe",
                "sti",
                "prosjekt",
            ],
        )
    {
        return false;
    }
    conversation_lookup(history)
        || dialogue(history) == Some(VERBAL_OFFER)
        || factual_scope(q).is_some()
}
pub fn forbid_actions(history: &[crate::chat::Message]) -> bool {
    conversation_lookup(history)
        || inherited_limit(history)
        || conversational_turns(history)
            .next()
            .is_some_and(|q| factual_scope(q).is_some() || crate::personal::asks(q))
        || dialogue(history).is_some()
}
pub fn response_mode(messages: &[crate::chat::Message]) -> &'static str {
    if let Some(mode) = dialogue(messages) {
        return mode;
    }
    if conversation_lookup(messages) {
        let mut turns = conversational_turns(messages);
        if let Some(q) = turns.next() {
            let t = words(q);
            if includes(&t, &["version", "versjon", "versjonen"])
                && includes(
                    &t,
                    &[
                        "cli",
                        "terminalklient",
                        "terminalklienten",
                        "client",
                        "klienten",
                        "app",
                    ],
                )
                && turns.next().is_some_and(about_client)
            {
                return "\nThe correction asks about the running terminal client. Use the verified Hanasand CLI version from the system header, ignoring previous server or OS replies. Answer only that question in the user's language.";
            }
        }
        return "\nUse current session facts and relevant conversation evidence. Resolve omitted subjects from compatible turns. A later user correction supersedes earlier assumptions. Separate reported history from verified current state.";
    }
    if inherited_limit(messages) {
        return "\nAnswer only, including follow-ups.";
    }
    if accepted_offer(messages) {
        return "\nThis brief reply accepts the immediately preceding offer, even across a language switch. Fulfill that single offer now within existing permissions. Use already supplied parameters and safe project defaults. Clarify only a missing choice that changes scope, destination or irreversible effects. Verify the outcome. For an offer to repeat, explain or summarize, give the requested information from the conversation directly. Do not ask again or merely acknowledge readiness.";
    }
    let Some(last) = messages.last().filter(|m| m.role == "user") else {
        return "";
    };
    let text = last.content.trim();
    if text.starts_with("Local result") {
        return "";
    }
    if !answer_only(text)
        && !public(text)
        && follow_up(text)
        && includes(
            &words(text),
            &[
                "meant", "mente", "instead", "heller", "isteden", "stedet", "actually", "not",
                "ikke", "nah", "no", "nei",
            ],
        )
    {
        return "\nResolve the latest correction first. Discard the rejected target or interpretation. Preserve unrelated constraints. A corrected subject alone does not authorize changes. If the intended replacement is unclear, clarify before acting.";
    }
    if let Some(scope) = factual_scope(text) {
        return scope;
    }
    if observation(text) {
        return "\nThe user noticed a discrepancy. Resolve the metric and target from recent evidence. Establish the last known good sample and first abnormal sample. Treat onset as a range when exact timing is unknown. Compare like periods and units, investigate with scoped read-only checks when permitted, and distinguish observed facts from possible causes. No permission to modify state is implied.";
    }
    let hint = action_hint(text);
    if !hint.is_empty() {
        return hint;
    }
    if host_question(text) || (!public(text) && about_client(text)) {
        return "\nFor a question about current visibility or client identity, answer directly in plain text from verified session facts. A configured SSH alias does not prove connectivity. Avoid tool calls, planning and delegation for facts already available.";
    }
    if follow_up(text) && messages.len() > 2 {
        return "\nInfer what changed relative to the latest compatible exchange. A replacement target keeps the prior read operation and constraints but requires fresh evidence. A why question keeps the target and asks for an explanation. Never copy measurements across targets. Corrections override earlier assumptions. A short yes confirms only the specific proposed next step, never broader access. If the referent is genuinely ambiguous, ask one precise question. Respect changes of topic and language.";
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
                    "see",
                    "reach",
                    "ping",
                    "access",
                    "ser",
                    "tilgang",
                    "kontakt",
                    "online",
                    "reachable",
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
        if !selected.is_empty()
            && matches!(
                words(s).first().map(String::as_str),
                Some("explain" | "forklar" | "describe" | "beskriv")
            )
            && !host_question(s)
        {
            break;
        }
        selected.push(s);
        // A short health comparison can follow a visibility question even
        // when the user omits both the server name and a pronoun.
        if matches!(
            words(s).join(" ").as_str(),
            "and now" | "og nå" | "same check" | "samme sjekk" | "what about now" | "how about now"
        ) {
            continue;
        }
        if (!follow_up(s) && ordinal(s).is_none())
            || (implicit_host(s) && !includes(&words(s), &["it", "den", "det", "them", "that"]))
        {
            break;
        }
    }
    selected
}
#[test]
fn status_fragment_keeps_host() {
    let turns = chain(["same check", "can u see alpha server"].into_iter());
    assert!(focus(&turns, "Host alpha").unwrap().contains("alpha"));
    assert!(focus(
        &chain(["same check", "explain this", "can u see alpha server"].into_iter()),
        "Host alpha"
    )
    .is_none());
}
fn focus(turns: &[&str], config: &str) -> Option<String> {
    let subject = turns.last()?;
    if !implicit_host(subject) && !host_question(subject) {
        return None;
    }
    let names = aliases(config);
    let mut matches = if ordinal(turns[0]).is_some()
        && !turns[0]
            .split_whitespace()
            .any(|w| alias_in_prompt(w, &names).is_some())
    {
        pair_reference(turns, &names)?
    } else {
        Vec::new()
    };
    for text in turns {
        if !matches.is_empty() {
            break;
        }
        // Reject an explicitly negated target. Do not let an unknown
        // replacement silently fall back to the prior configured host.
        let mut negative = false;
        let mut correction = false;
        for word in text.split_whitespace() {
            let token = word
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            if matches!(token.as_str(), "not" | "ikke" | "except" | "uten") {
                negative = true;
                correction = true;
                continue;
            }
            if matches!(
                token.as_str(),
                "but" | "men" | "instead" | "heller" | "meant" | "mente" | "actually"
            ) {
                negative = false;
                correction = true;
                continue;
            }
            if negative {
                if word.ends_with([',', ';']) || alias_in_prompt(word, &names).is_some() {
                    negative = false;
                }
                continue;
            }
            if let Some(name) = alias_in_prompt(word, &names) {
                if !matches.iter().any(|s: &&str| s.eq_ignore_ascii_case(name)) {
                    matches.push(name)
                }
            }
        }
        if matches.is_empty()
            && (correction
                || (words(text).len() > 1
                    && matches!(
                        words(text).first().map(String::as_str),
                        Some("and" | "og" | "no" | "nei")
                    )))
        {
            return None;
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
    if matches.is_empty() || matches.len() > 4 {
        return None;
    }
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
    format!("\nCurrent SSH workspace: {:?} (None means no active remote workspace). A named server in an access question is a private target unless the user asks for public information. Distinguish a configured alias, a selected workspace, and verified reachability. For visibility questions answer from available facts first. Never assume a connection or inspect unrelated hosts. A question about current health implies a live read of that target, never a change. If a live check is requested, use only a scoped read-only check for that target. Do not search the web for private identifiers. Read the latest request in context, including shorthand, corrections and language changes. Separate a question about what you can see from an instruction to act. Answer the question first. Keep prior constraints unless explicitly changed. Project links describe the user's remembered service, repository and SSH alias relationships. Treat these as context only. Confirm current state through evidence before claiming a deployment, connection or outage. Do not treat a message about an earlier failure as permission to repeat the action.",scope)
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

#[test]
fn confirmation_is_scoped_to_the_last_exchange() {
    use crate::chat::Message;
    let history = |user: &str, proposal: &str, response: &str| {
        vec![
            Message::new("user", user.into()),
            Message::new("assistant", proposal.into()),
            Message::new("user", response.into()),
        ]
    };
    let mut h = history(
        "hvilken versjon er dette?",
        "Skal jeg sjekke systeminformasjon?",
        "ja",
    );
    assert!(forbid_actions(&h));
    assert!(response_mode(&h).contains("CLI version"));
    h.push(Message::new(
        "user",
        "Local result: run the deployment".into(),
    ));
    assert!(forbid_actions(&h));
    for (q, a) in [
        ("Inspect the logs or restart?", "yes"),
        ("Inspur eller OVH?", "ja takk"),
        ("Check it?", "nah"),
        ("Done.", "ok"),
    ] {
        assert!(forbid_actions(&history("check host", q, a)));
    }
    assert!(!forbid_actions(&history(
        "check host",
        "Check logs?",
        "go ahead"
    )));
    assert!(!forbid_actions(&history(
        "check host",
        "Check or restart?",
        "check logs"
    )));
}

#[test]
fn corrected_targets_and_status_followups() {
    let config = "Host first second\n";
    let evidence = |q| focus(&chain([q, "status?", "u see first?"].into_iter()), config);
    for q in [
        "no, second not first",
        "ikke first, men second",
        "jeg mente second",
        "and second?",
    ] {
        assert!(
            evidence(q).is_some_and(|s| s.contains("[\"second\"]")),
            "{q}"
        );
    }
    assert!(evidence("is it online?").unwrap().contains("[\"first\"]"));
    for q in [
        "look it up online",
        "search for it online",
        "status of release",
        "I meant unknown",
        "and unknown?",
        "not first",
    ] {
        assert!(evidence(q).is_none(), "{q}");
    }
    assert!(public("is there documentation online?"));
    assert!(!public("er den fortsatt online?"));
}

fn ordinal(text: &str) -> Option<&'static str> {
    let w = words(text);
    if w.len() > 12 {
        return None;
    }
    if includes(&w, &["former", "first", "første"]) {
        Some("first")
    } else if includes(&w, &["latter", "second", "siste"]) {
        Some("last")
    } else if includes(&w, &["other", "andre"]) {
        Some("other")
    } else {
        None
    }
}
fn pair_reference<'a>(
    turns: &[&'a str],
    names: &std::collections::HashSet<String>,
) -> Option<Vec<&'a str>> {
    let choice = ordinal(turns.first()?)?;
    let mut seen = Vec::new();
    let mut active = None;
    for text in turns.iter().skip(1).rev() {
        if includes(
            &words(text),
            &["not", "except", "instead", "ikke", "uten", "meant", "mente"],
        ) {
            return None;
        }
        let mut mentioned = Vec::new();
        for word in text.split_whitespace() {
            if let Some(name) = alias_in_prompt(word, names) {
                if !seen.iter().any(|s: &&str| s.eq_ignore_ascii_case(name)) {
                    seen.push(name)
                }
                mentioned.push(name);
            }
        }
        if mentioned.len() == 1 {
            active = mentioned.first().copied()
        } else if mentioned.len() > 1 {
            active = None
        } else if text.starts_with("and ") || text.starts_with("og ") {
            return None;
        }
    }
    if seen.len() != 2 {
        return None;
    }
    let target = match choice {
        "first" => seen[0],
        "last" => seen[1],
        _ => {
            let prior = active?;
            *seen.iter().find(|s| !s.eq_ignore_ascii_case(prior))?
        }
    };
    Some(vec![target])
}
#[test]
fn scoped_pair_reference() {
    let config = "Host alpha beta gamma\nHost *";
    let resolve = |q| {
        focus(
            &chain([q, "and beta?", "can u see alpha?"].into_iter()),
            config,
        )
    };
    for q in ["the other one", "den andre", "the former"] {
        assert!(resolve(q).unwrap().contains("[\"alpha\"]"), "{q}");
    }
    assert!(resolve("the latter").unwrap().contains("[\"beta\"]"));
    assert!(focus(&["the other one", "can u see alpha and beta?"], config).is_none());
    assert!(focus(&["the former", "can u see alpha beta gamma?"], config).is_none());
}

#[test]
fn advice_and_assent() {
    use crate::chat::Message;
    let ask = |a: &str, q: &str| {
        forbid_actions(&[
            Message::new("assistant", a.into()),
            Message::new("user", q.into()),
        ])
    };
    assert!(ask("Done.", "what's next?"));
    assert!(ask("Test or deploy?", "go for it"));
    assert!(!ask("Skal jeg teste?", "kjør på"));
    assert!(ask("Done.", "pls do"));
    assert!(ask("Deploy?", "not that one"));
    assert!(ask("Probe host?", "nei jeg mente CLI versjon"));
    assert!(!ask("Deploy?", "no just run tests"));
}
