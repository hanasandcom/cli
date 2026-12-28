use crate::{chat::Message, display::paint, printable};
use std::cell::RefCell;
use std::time::Duration;
pub const LIMIT: usize = 48000;
#[derive(Default)]
struct Activity {
    model: String,
    events: Vec<String>,
}
thread_local! {static TURN:RefCell<Activity>=RefCell::default();}
pub fn begin() {
    TURN.with_borrow_mut(|v| *v = Activity::default())
}
pub fn event(note: &str) {
    let note = printable(note)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(360)
        .collect::<String>();
    TURN.with_borrow_mut(|v| {
        if !note.is_empty() && v.events.last() != Some(&note) && v.events.len() < 64 {
            v.events.push(note)
        }
    });
}
pub fn info(model: &str, summary: &str) {
    if !model.is_empty() {
        TURN.with_borrow_mut(|v| {
            v.model = printable(model)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(48)
                .collect()
        })
    }
    event(summary)
}
pub fn usage(history: &[Message]) -> String {
    let bytes: usize = history.iter().skip(1).map(|m| m.content.len()).sum();
    let model = TURN.with_borrow(|v| {
        if v.model.is_empty() {
            "Hanasand AI".to_owned()
        } else {
            v.model.clone()
        }
    });
    format!("{model}  ·  context {}%", bytes.min(LIMIT) * 100 / LIMIT)
}
pub fn width() -> usize {
    crossterm::terminal::size()
        .map(|v| usize::from(v.0))
        .ok()
        .filter(|v| *v > 0)
        .unwrap_or(80)
}
pub fn status(history: &[Message]) -> String {
    let count = history
        .iter()
        .rev()
        .take_while(|m| m.role != "user" || m.content.starts_with("Local result"))
        .filter(|m| m.role == "user")
        .count();
    let mut label = usage(history);
    if count > 0 {
        label.push_str(&format!(
            "  ·  {count} tool{}",
            if count == 1 { "" } else { "s" }
        ))
    }
    crate::nav::clip(&format!("─  {label}"), width().saturating_sub(1))
}
#[test]
fn status_line() {
    assert!(status(&[Message::new("user", "Local result: OK".into())]).contains("1 tool"));
}
pub fn summary() -> anyhow::Result<()> {
    let text = TURN.with_borrow(|turn| {
        turn.events
            .iter()
            .enumerate()
            .map(|(i, n)| format!("{:>2}  {n}", i + 1))
            .collect::<Vec<_>>()
            .join("\n")
    });
    if text.is_empty() {
        println!("No steps recorded.");
        return Ok(());
    }
    crate::display::panel(&text)
}
pub fn pulse(time: Duration, label: &str) -> String {
    let dots = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let i = (time.as_millis() / 110) as usize % dots.len();
    let w = crossterm::terminal::size().map(|v| v.0).unwrap_or(80);
    let s = crate::nav::clip(label, if w < 14 { 54 } else { (w - 13) as usize });
    format!(
        "{} {}  {}",
        paint("36", dots[i]),
        s,
        paint("90", &format!("{:.1}s", time.as_secs_f32()))
    )
}
pub fn commands(q: &str) -> Vec<&'static str> {
    if !q.starts_with('/') || q.contains(char::is_whitespace) || q.contains("//") {
        return vec![];
    }
    let key = q.to_lowercase();
    let mut rows = crate::HELP
        .lines()
        .filter(|s| {
            s.starts_with('/') && s.split_whitespace().next().unwrap_or("").starts_with(&key)
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|s| s.split_whitespace().next() != Some(key.as_str()));
    rows
}
pub fn completion(row: &str) -> String {
    let spec = row.split("  ").next().unwrap().trim();
    let mut parts = spec.split_whitespace();
    let cmd = parts.next().unwrap_or("");
    let arg = parts.next().unwrap_or("");
    if cmd == "/git" || cmd == "/server" {
        return format!(
            "/{}",
            spec.trim_start_matches('/')
                .split_whitespace()
                .take_while(|v| !v.chars().any(char::is_uppercase))
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
    if !arg.is_empty() && !arg.starts_with('[') {
        format!("{cmd} ")
    } else {
        cmd.into()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn palette() {
        assert_eq!(completion(commands("/restar")[0]), "/restart");
        assert_eq!(completion(commands("/remember")[0]), "/remember ");
        assert!(commands("/tmp/x").is_empty());
        assert!(commands("/run x").is_empty());
    }
    #[test]
    fn bounded() {
        begin();
        info("test", "summary");
        event("summary");
        assert_eq!(TURN.with_borrow(|v| v.events.len()), 1);
        assert_eq!(
            usage(&[
                Message::new("system", "ignored".into()),
                Message::new("user", "A".repeat(24000))
            ]),
            "test  ·  context 50%"
        );
        begin();
    }
}
