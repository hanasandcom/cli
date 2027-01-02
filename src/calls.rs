use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::VecDeque;

fn normalize(mut value: Value) -> Result<String> {
    if value.get("action").is_none() {
        let name = value["tool"]
            .as_str()
            .or_else(|| value["name"].as_str())
            .context("Missing tool name")?;
        let action = match name {
            "file_write" | "write_file" => "create",
            "file_read" | "read_file" => "read",
            "file_edit" | "edit_file" => "edit",
            "run_command" => "run",
            other => other,
        }
        .to_owned();
        let mut args = value
            .get("arguments")
            .or_else(|| value.get("input"))
            .context("Missing tool arguments")?
            .clone();
        if let Some(s) = args.as_str() {
            args = serde_json::from_str(s)?;
        }
        ensure!(
            args.is_object() && args.get("action").is_none(),
            "Expected argument object"
        );
        args["action"] = Value::String(action);
        value = args;
    }
    match value["action"].as_str() {
        Some("plan" | "delegate" | "wait" | "share") => (),
        _ => {
            serde_json::from_value::<crate::actions::Action>(value.clone())?;
        }
    }
    Ok(value.to_string())
}

// A delta is provisional. Validate a small native read ahead of completion,
// without touching the filesystem. Later bytes, a replacement reply or a
// different envelope must go through the regular decoder.
#[derive(Clone)]
pub(crate) struct PreparedRead {
    source: String,
    normalized: String,
}

impl PreparedRead {
    pub(crate) fn prepare(text: &str) -> Option<Self> {
        if text.len() > 8192 || !text.trim_start().starts_with('{') {
            return None;
        }
        use crate::actions::Action;
        match serde_json::from_str::<Action>(text).ok()? {
            Action::Read { .. } | Action::Search { .. } | Action::Symbols { .. } => {}
            _ => return None,
        }
        let mut decoded = decode(text).ok()?;
        let normalized = decoded.pop_front()?;
        decoded.is_empty().then(|| Self {
            source: text.to_owned(),
            normalized,
        })
    }

    pub(crate) fn confirm(self, authoritative: &str) -> Option<String> {
        (self.source == authoritative).then_some(self.normalized)
    }
}

#[test]
fn streamed_read_requires_identical_final_content() {
    let read = r#"{"action":"read","path":"f}ø"}"#;
    for (index, _) in read.char_indices() {
        assert!(PreparedRead::prepare(&read[..index]).is_none());
    }
    for invalid in [
        r#"{"action":"delete","path":"x"}"#,
        r#"{"action":"read","path":"a","path":"b"}"#,
        r#"{"action":"read"}"#,
        &format!("{read}{read}"),
        &format!("{read} sample"),
    ] {
        assert!(PreparedRead::prepare(invalid).is_none());
        assert!(PreparedRead::prepare(read)
            .unwrap()
            .confirm(invalid)
            .is_none());
    }
    for valid in [
        read,
        r#"{"action":"search","query":"ok"}"#,
        r#"{"action":"symbols","query":"load"}"#,
    ] {
        assert_eq!(
            PreparedRead::prepare(valid)
                .unwrap()
                .confirm(valid)
                .unwrap(),
            decode(valid).unwrap()[0]
        );
    }
}

// Consume the complete envelope. Never search quoted examples or file contents for nested actions.
#[test]
fn dangling_delimiter_is_not_a_completed_answer() {
    assert!(decode(r#"</think>{"action":"run","command":"echo broken"}"#).is_err());
    assert!(decode("An example of </think> in prose")
        .unwrap()
        .is_empty());
}
pub fn decode(text: &str) -> Result<VecDeque<String>> {
    // Route malformed envelopes to the existing bounded format correction.
    // Do not strip the delimiter and execute the embedded command.
    if text
        .trim_start()
        .strip_prefix("</think>")
        .is_some_and(|rest| {
            let rest = rest.trim_start();
            rest.starts_with('{') && rest.contains("\"action\"")
        })
    {
        anyhow::bail!("Unexpected reasoning delimiter before tool action");
    }

    let mut s = text.trim();
    if let Some((lead, rest)) = s.split_once('\n') {
        let lead = lead.trim().to_ascii_lowercase();
        if lead.len() < 160
            && ["i'll ", "i’ll ", "let me ", "i will "]
                .iter()
                .any(|x| lead.starts_with(x))
            && !lead.contains("example")
            && !lead.contains('{')
        {
            s = rest.trim_start();
        }
    }
    if let Some((intro, body)) = s.split_once("\n\n") {
        let intro = intro.trim().to_ascii_lowercase();
        if intro.len() < 400
            && !intro.contains(['{', '`'])
            && !intro.contains("example")
            && (intro.starts_with("**plan")
                || intro.starts_with("plan:")
                || intro.starts_with("plan ·"))
        {
            s = body.trim_start();
        }
    }
    if let Some(inner) = s.strip_prefix("<delegate>") {
        let body = inner
            .strip_suffix("</delegate>")
            .context("Unclosed delegation")?
            .trim();
        let raw = body
            .strip_prefix("<tasks>")
            .and_then(|v| v.strip_suffix("</tasks>"))
            .context("Expected tasks array")?;
        let tasks: Vec<String> = serde_json::from_str(raw)?;
        ensure!(
            (1..=4).contains(&tasks.len()) && tasks.iter().all(|v| !v.trim().is_empty()),
            "Invalid task list"
        );
        return Ok(VecDeque::from([
            serde_json::json!({"action":"delegate","tasks":tasks}).to_string(),
        ]));
    }
    let tagged = ["<tool_use>", "<tool_call>", "<tools>", "<tools/>"]
        .iter()
        .any(|t| s.starts_with(t));
    let candidate = s
        .strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .unwrap_or(s)
        .trim_start();
    let json = candidate.starts_with(['{', '[']);
    let markers = ["\"action\"", "\"tool\"", "\"tool_calls\"", "\"tool_use\""];
    let protocol = json
        && (markers.iter().any(|k| candidate.contains(k))
            || candidate.contains("\"name\"")
                && (candidate.contains("\"arguments\"") || candidate.contains("\"input\"")));
    if !tagged && !protocol {
        // Never execute a JSON example embedded in prose. Ask for an unambiguous call.
        if let Some((lead, tail)) = s.rsplit_once("\n\n") {
            let lead = lead.to_lowercase();
            if tail.trim_start().starts_with("{\"action\"")
                && !lead.contains("example")
                && !lead.contains("do not")
                && !lead.contains("don't")
                && (lead.contains("let me ")
                    || lead.contains("i'll ")
                    || lead.contains("i will ")
                    || lead.contains("i’ll "))
            {
                anyhow::bail!("Separate commentary from actions")
            }
        }
        if s.starts_with("<tool_") || s.starts_with("<tools") || s.starts_with("<function=") {
            anyhow::bail!("Use local JSON actions")
        }
        return Ok(VecDeque::new());
    }
    let mut calls = VecDeque::new();
    while !s.is_empty() {
        let end = [
            ("```json", "```"),
            ("```", "```"),
            ("<tools/>", ""),
            ("<tools>", "</tools>"),
            ("<tool_use>", "</tool_use>"),
            ("<tool_call>", "</tool_call>"),
        ]
        .into_iter()
        .find_map(|(open, close)| {
            s.strip_prefix(open).map(|rest| {
                s = rest.trim_start();
                close
            })
        })
        .unwrap_or("");
        let mut stream = serde_json::Deserializer::from_str(s).into_iter::<Value>();
        let v = stream.next().context("Missing JSON action")??;
        let values = match v {
            Value::Array(items) => items,
            one => vec![one],
        };
        for item in values {
            ensure!(calls.len() < 16, "Too many actions");
            calls.push_back(normalize(item)?)
        }
        s = s[stream.byte_offset()..]
            .trim_start()
            .strip_prefix(end)
            .context("Missing closing tag")?
            .trim_start();
    }
    ensure!(!calls.is_empty(), "Missing action");
    ensure!(
        calls.len() == 1
            || calls.iter().all(|s| !matches!(
                serde_json::from_str::<Value>(s).unwrap()["action"].as_str(),
                Some("ship" | "delegate" | "wait" | "share")
            )),
        "Send this action separately"
    );
    Ok(calls)
}

#[test]
fn envelopes() {
    let read = r#"{"action":"read","path":"x"}"#;
    assert_eq!(
        decode(&format!("I'll read first.\n{read}\n{read}"))
            .unwrap()
            .len(),
        2
    );
    assert!(decode(&format!("Example:\n{read}")).unwrap().is_empty());
    assert!(decode(&format!("{read}\n{{\"action\":\"edit\"}}")).is_err());
    assert!(decode(
        r#"<tool_use>{"tool":"file_write","arguments":{"path":"a","content":"{}"}}</tool_use>"#
    )
    .unwrap()[0]
        .contains("create"));
    assert!(decode("<tools/>").is_err());
}

#[test]
fn tagged_delegation() {
    let call = r#"<delegate>
<tasks>["First :: Inspect", "Second :: Verify"]</tasks>
</delegate>"#;
    let actions = decode(&format!("I'll delegate.\n\n{call}")).unwrap();
    assert_eq!(actions.len(), 1);
    let action: Value = serde_json::from_str(&actions[0]).unwrap();
    assert_eq!(action["action"], "delegate");
    assert_eq!(action["tasks"][1], "Second :: Verify");
    assert!(decode(&format!("{call} and more")).is_err());
    assert!(decode(&format!("Example:\n{call}")).unwrap().is_empty());
}

#[test]
fn plan_before_action() {
    let task = r#"{"action":"delegate","tasks":["A :: Read","B :: Inspect"]}"#;
    assert_eq!(
        decode(&format!(
            "I'll delegate.\n\n**Plan:** two assignments\n\n{task}"
        ))
        .unwrap()
        .len(),
        1
    );
    assert!(decode(&format!(
        "The result was unexpected. Let me check:\n\n{task}"
    ))
    .is_err());
    assert!(decode(&format!("Example:\n\n{task}")).unwrap().is_empty());
}
