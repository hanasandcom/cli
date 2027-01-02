use crate::chat::Message;
use anyhow::{ensure, Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{stdout, Write},
};
pub fn snapshot() -> Result<String> {
    STATE.with_borrow(|s| Ok(serde_json::to_string(s)?))
}
pub fn restore(data: &str) -> Result<()> {
    let s: State = serde_json::from_str(data)?;
    ensure!(!s.busy && s.done <= s.steps.len(), "Invalid plan handoff");
    STATE.with_borrow_mut(|current| *current = s);
    Ok(())
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct State {
    busy: bool,
    steer: Option<String>,
    queue: VecDeque<String>,
    drain: bool,
    steps: Vec<String>,
    done: usize,
    actions: usize,
    verified: bool,
    scope: Option<String>,
    interrupted: bool,
}
thread_local! {static STATE:RefCell<State>=RefCell::default();}
// A task checkpoint carries only plan labels and observed progress. Never
// persist queued prompts, tool permissions, drain state or verification flags.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Progress {
    steps: Vec<String>,
    done: usize,
}
pub fn checkpoint() -> Option<Progress> {
    STATE.with_borrow(|s| {
        (!s.steps.is_empty() && (s.busy || s.interrupted)).then(|| Progress {
            steps: s.steps.clone(),
            done: s.done,
        })
    })
}
pub fn resume_progress(progress: Option<Progress>) {
    let valid = progress.filter(|p| {
        (1..=12).contains(&p.steps.len())
            && p.done <= p.steps.len()
            && p.steps
                .iter()
                .all(|v| !v.is_empty() && v.len() <= 240 && !v.chars().any(char::is_control))
    });
    STATE.with_borrow_mut(|s| {
        s.steps.clear();
        s.done = 0;
        s.actions = 0;
        s.verified = false;
        s.interrupted = false;
        s.drain = false;
        if let Some(p) = valid {
            s.steps = p.steps;
            s.done = p.done;
            s.interrupted = true;
        }
    })
}
pub struct Turn;
pub fn begin() -> Turn {
    STATE.with_borrow_mut(|s| {
        s.busy = true;
        s.actions = if s.interrupted { s.done } else { 0 };
        s.steer = None;
        if !s.interrupted {
            s.steps.clear();
            s.done = 0;
            s.verified = false;
        }
        s.interrupted = false;
    });
    Turn
}
impl Drop for Turn {
    fn drop(&mut self) {
        STATE.with_borrow_mut(|s| {
            s.busy = false;
            s.drain = false;
            s.interrupted = crate::interrupt::cancelled();
            if s.interrupted {
                s.drain = false;
                if let Some(t) = s.steer.take() {
                    s.queue.push_front(t)
                }
            }
        })
    }
}
pub fn pending() -> bool {
    STATE.with_borrow(|s| s.busy && s.steer.is_some())
}
pub fn take() -> Option<Message> {
    STATE.with_borrow_mut(|s| s.steer.take().map(|v| Message::new("user", v)))
}
pub fn clear() {
    STATE.set(State::default())
}
fn enqueue(s: &mut State, text: &str) -> Result<()> {
    ensure!(
        !text.is_empty() && text.len() <= 8192 && s.queue.len() < 32,
        "Queue limit · 32 items, 8 KiB each"
    );
    s.queue.push_back(text.to_owned());
    Ok(())
}
fn show(s: &State) {
    for (i, line) in s.steps.iter().enumerate() {
        println!(
            "{} {}",
            if i < s.done {
                "✓"
            } else if i == s.done {
                "›"
            } else {
                "·"
            },
            line
        )
    }
    if s.steps.is_empty() {
        println!("{} actions", s.actions)
    }
}
fn manage(s: &mut State, args: &str) -> Result<()> {
    let (cmd, rest) = args.split_once(' ').unwrap_or((args, ""));
    match cmd {
        "" => {}
        "add" => enqueue(s, rest.trim())?,
        "clear" => {
            s.queue.clear();
            s.drain = false;
        }
        "edit" | "drop" => {
            let (n, text) = rest.split_once(' ').unwrap_or((rest, ""));
            let i = n
                .parse::<usize>()?
                .checked_sub(1)
                .filter(|&i| i < s.queue.len())
                .context("Unknown item")?;
            if cmd == "drop" {
                s.queue.remove(i);
            } else {
                ensure!(
                    !text.trim().is_empty() && text.len() <= 8192,
                    "queue edit N TEXT"
                );
                s.queue[i] = text.trim().into()
            }
        }
        _ => anyhow::bail!("queue add TEXT · edit N TEXT · drop N · clear · run"),
    }
    if s.queue.is_empty() {
        println!("Queue empty")
    }
    for (i, line) in s.queue.iter().enumerate() {
        println!("{:2}  {}", i + 1, crate::printable(line))
    }
    Ok(())
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    STATE.with_borrow_mut(|s| {
        let scope = crate::remote::scope();
        if s.scope != scope {
            *s = State {
                scope,
                ..State::default()
            }
        }
        if raw == "plan" {
            show(s);
            return Ok(true);
        }
        if raw == "queue run" {
            ensure!(!s.queue.is_empty(), "Queue empty");
            s.drain = true;
            return Ok(false);
        }
        if raw == "queue" || raw.starts_with("queue ") {
            manage(s, raw.strip_prefix("queue").unwrap().trim())?;
            return Ok(true);
        }
        Ok(false)
    })
}
pub fn next() -> Option<String> {
    STATE.with_borrow_mut(|s| {
        if !s.drain {
            return None;
        }
        let v = s.queue.pop_front();
        if s.queue.is_empty() {
            s.drain = false
        }
        v
    })
}
pub fn revise() {
    STATE.with_borrow_mut(|s| {
        s.steps.truncate(s.done);
        s.verified = false;
    })
}
pub fn unfinished() -> bool {
    STATE.with_borrow(|s| s.done < s.steps.len())
}
pub fn handoff() -> String {
    STATE.with_borrow(|s| {
        let mut result = String::new();
        for (i, step) in s.steps.iter().enumerate() {
            result.push_str(&format!(
                "\n{} {}",
                if i < s.done { "✓" } else { "○" },
                step
            ));
        }
        if !s.queue.is_empty() {
            result.push_str(&format!("\n{} pending locally", s.queue.len()));
        }
        result
    })
}
pub fn progress(label: &str) -> String {
    STATE.with_borrow(|s| {
        if !s.busy {
            return label.to_owned();
        }
        let mut title = match s.steps.get(s.done) {
            Some(step) => format!("{}/{}  {step}", s.done + 1, s.steps.len()),
            None if s.actions > 0 => format!("{} · {label}", s.actions),
            _ => label.to_owned(),
        };
        if !s.queue.is_empty() {
            title.push_str(&format!(" · {} queued", s.queue.len()))
        }
        title
    })
}
fn verification_step(step: &str) -> bool {
    step.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "test"
                    | "tests"
                    | "verify"
                    | "verification"
                    | "check"
                    | "checks"
                    | "build"
                    | "compile"
                    | "lint"
                    | "validate"
                    | "validation"
            )
        })
}

pub(crate) fn verification_command(command: &str) -> bool {
    let command = command.to_ascii_lowercase();
    let segments = command.split("&&").map(str::trim).collect::<Vec<_>>();
    if segments.iter().all(|segment| {
        matches!(
            segment.split_whitespace().next().unwrap_or(""),
            "" | "cd" | "echo" | "printf" | "true"
        )
    }) {
        return false;
    }
    let words = command
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    words.iter().any(|word| {
        matches!(
            *word,
            "test"
                | "tests"
                | "pytest"
                | "unittest"
                | "ctest"
                | "check"
                | "verify"
                | "assert"
                | "build"
                | "compile"
                | "lint"
                | "clippy"
                | "mypy"
                | "ruff"
                | "tox"
                | "nox"
        )
    }) || [
        "cargo test",
        "go test",
        "npm test",
        "npm run test",
        "pnpm test",
        "yarn test",
        "make test",
        "bun test",
    ]
    .iter()
    .any(|pattern| command.contains(pattern))
}

pub fn record(action: &str, command: &str) {
    STATE.with_borrow_mut(|s| {
        s.actions += 1;
        if matches!(action, "create" | "edit" | "delete" | "batch") {
            s.verified = false;
            if let Some(i) = s.steps.iter().position(|step| verification_step(step)) {
                s.done = s.done.min(i);
            }
        }
        if action == "run" && verification_command(command) {
            s.verified = true;
        }
    })
}
fn plan_json() -> String {
    STATE.with_borrow(|s| {
        serde_json::json!({"action":"plan","steps":s.steps,"done":s.done}).to_string()
    })
}
pub fn shared_handoff() -> Option<String> {
    crate::sync::milestone(&Message::new("assistant", plan_json()))
}
// Persist the progress actually accepted by the local verifier. The model
// can propose an arbitrarily high cursor, which must never reach other clients.
pub fn accept(message: &mut Message) -> Option<Result<String>> {
    let result = update(&message.content)?;
    if result.is_ok() {
        message.content = plan_json();
    }
    Some(result)
}
pub fn update(reply: &str) -> Option<Result<String>> {
    let v: serde_json::Value = serde_json::from_str(
        reply
            .trim()
            .trim_start_matches("```json")
            .trim_end_matches("```")
            .trim(),
    )
    .ok()?;
    if v["action"] != "plan" {
        return None;
    }
    Some(STATE.with_borrow_mut(|s| {
        let items = v["steps"].as_array().context("Missing steps")?;
        ensure!((1..=12).contains(&items.len()), "Use 1–12 steps");
        let steps = items
            .iter()
            .map(|v| {
                let text = crate::printable(v.as_str().context("Invalid step")?)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                ensure!(!text.is_empty() && text.len() <= 240, "Invalid step");
                Ok(text)
            })
            .collect::<Result<Vec<_>>>()?;
        let reported = v["done"].as_u64().unwrap_or(0) as usize;
        ensure!(reported <= steps.len(), "Invalid progress");
        let changed = s.steps != steps;
        if changed {
            // A model cannot mark a new plan complete before local work exists.
            s.steps = steps;
            s.done = 0;
            s.actions = 0;
            s.verified = false;
        } else {
            // File edits cannot satisfy an explicit test, build or verification step.
            let limit = s
                .steps
                .iter()
                .position(|step| verification_step(step))
                .filter(|_| !s.verified)
                .unwrap_or(s.steps.len());
            s.done = s
                .done
                .max(reported.min(s.actions).min(limit))
                .min(s.steps.len());
        }
        if changed {
            show(s)
        } else {
            println!("✓ {}/{}", s.done, s.steps.len())
        }
        Ok(format!("Plan · {}/{}", s.done, s.steps.len()))
    }))
}
// Pause terminal rendering while the user edits. The network thread can still finish.
pub fn key(first: Event) -> std::io::Result<()> {
    if !STATE.with_borrow(|s| s.busy) {
        return Ok(());
    }
    let mut e = first;
    let mut text = String::new();
    loop {
        match e {
            Event::Key(k) if crate::input::cancel_key(k) => {
                STATE.with_borrow_mut(|s| {
                    if !text.trim().is_empty() {
                        if s.queue.len() < 32 {
                            s.queue.push_front(text.trim().to_owned())
                        } else {
                            println!("Queue full")
                        }
                    }
                });
                crate::interrupt::cancel();
                break;
            }
            Event::Key(k) if k.kind != KeyEventKind::Release => match k.code {
                KeyCode::Char(c)
                    if !k.modifiers.intersects(
                        KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER,
                    ) && !c.is_control()
                        && text.len() < 8188 =>
                {
                    text.push(c)
                }
                KeyCode::Backspace => {
                    text.pop();
                    if text.is_empty() {
                        break;
                    }
                }
                KeyCode::Enter | KeyCode::Tab => {
                    let t = text.trim();
                    if !t.is_empty() {
                        STATE.with_borrow_mut(|s| {
                            if k.code == KeyCode::Tab {
                                if enqueue(s, t).is_ok() {
                                    s.drain = true
                                } else {
                                    println!("\r\nQueue full\r")
                                }
                            } else {
                                s.steer = Some(t.to_owned())
                            }
                        })
                    }
                    break;
                }
                _ => {}
            },
            Event::Paste(p) => {
                for c in p.chars().filter(|c| !c.is_control()) {
                    if text.len() >= 8188 {
                        break;
                    }
                    text.push(c)
                }
            }
            _ => {}
        }
        if text.is_empty() {
            return Ok(());
        }
        let w = crossterm::terminal::size().map(|v| v.0).unwrap_or(80) as usize;
        let title = format!("Enter steer · Tab queue  › {text}");
        let mut suffix = String::new();
        let mut n = 0;
        for c in title.chars().rev() {
            n += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
            if n >= w {
                break;
            }
            suffix.insert(0, c)
        }
        print!("\r\x1b[2K{suffix}");
        stdout().flush()?;
        e = event::read()?;
    }
    print!("\r\x1b[2K");
    stdout().flush()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_cannot_complete_a_new_plan_without_successful_actions() -> Result<()> {
        clear();
        let _turn = begin();
        let plan = r#"{"action":"plan","steps":["write README","run tests"],"done":2}"#;
        assert_eq!(update(plan).unwrap()?, "Plan · 0/2");
        assert!(unfinished());
        record("create", "README.md");
        assert_eq!(update(plan).unwrap()?, "Plan · 1/2");
        assert!(unfinished());
        record("run", "python -m unittest");
        assert_eq!(update(plan).unwrap()?, "Plan · 2/2");
        assert!(!unfinished());
        Ok(())
    }

    #[test]
    fn file_writes_cannot_satisfy_a_test_step() -> Result<()> {
        clear();
        let _turn = begin();
        let plan = r#"{"action":"plan","steps":["scaffold package","implement cache","write README and tests","run tests"],"done":4}"#;
        assert_eq!(update(plan).unwrap()?, "Plan · 0/4");
        for path in [
            "cachekit/__init__.py",
            "cachekit/cache.py",
            "README.md",
            "tests/test_cache.py",
        ] {
            record("create", path);
        }
        assert_eq!(update(plan).unwrap()?, "Plan · 2/4");
        assert!(unfinished());
        record("run", "echo tests passed");
        assert_eq!(update(plan).unwrap()?, "Plan · 2/4");
        assert!(unfinished());
        record("run", "python -m unittest discover -s tests");
        assert_eq!(update(plan).unwrap()?, "Plan · 4/4");
        assert!(!unfinished());
        Ok(())
    }
    #[test]
    fn edits() -> Result<()> {
        clear();
        command("/queue add one")?;
        command("queue add two")?;
        command("queue edit 2 changed")?;
        command("queue drop 1")?;
        command("queue run")?;
        assert_eq!(next().as_deref(), Some("changed"));
        assert_eq!(next(), None);
        Ok(())
    }
    #[test]
    fn steering() -> Result<()> {
        clear();
        let mut h = vec![Message::new("user", "initial".into())];
        let mut n = 0;
        crate::chat::respond(
            &mut h,
            |history| {
                n += 1;
                if n == 1 {
                    STATE.with_borrow_mut(|s| s.steer = Some("changed".into()));
                    return Ok("stale".into());
                }
                assert_eq!(history.last().unwrap().content, "changed");
                Ok("done".into())
            },
            |_| Ok(()),
            |r| {
                assert_ne!(r, "stale");
                None
            },
        )?;
        assert_eq!(n, 2);
        Ok(())
    }
}
