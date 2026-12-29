use crate::{actions::Action, sync::Cloud};
use anyhow::{ensure, Result};
use std::{cell::RefCell, time::Instant};
use uuid::Uuid;
struct Channel {
    cloud: Cloud,
    id: String,
}
thread_local! {static CHANNEL:RefCell<Option<Channel>>=const{RefCell::new(None)};}
pub fn command(prompt: &str, cloud: Cloud, signed: bool) -> Result<bool> {
    match prompt.trim() {
        "/monitor off" => {
            CHANNEL.set(None);
            println!("Terminal sharing stopped");
        }
        "/monitor on" => {
            ensure!(signed, "Sign in first");
            let id = Uuid::new_v4().to_string();
            cloud.start_monitor(&id)?;
            let c = Channel { cloud, id };
            c.cloud.event(
                &c.id,
                "Terminal connected. Only action categories, status and duration are shared.",
            )?;
            println!("Terminal progress · https://hanasand.com/ai/{}", c.id);
            CHANNEL.set(Some(c));
        }
        _ => return Ok(false),
    }
    Ok(true)
}
fn publish(text: &str) {
    CHANNEL.with_borrow(|slot| {
        if let Some(c) = slot {
            if c.cloud.event(&c.id, text).is_err() {
                eprintln!("Terminal progress could not sync");
            }
        }
    })
}
fn kind(action: &Action) -> &'static str {
    match action {
        Action::Create { .. } => "Create file",
        Action::Edit { .. } | Action::Batch { .. } => "Edit files",
        Action::Delete { .. } => "Delete file",
        Action::Ship { .. } => "Deploy",
        Action::Run { .. } => "Run command",
        Action::Read { .. } | Action::Search { .. } | Action::Symbols { .. } => "Inspect workspace",
        _ => "Tool",
    }
}
pub fn track(action: Action, execute: impl FnOnce(Action) -> Result<String>) -> Result<String> {
    if CHANNEL.with_borrow(Option::is_none) {
        return execute(action);
    }
    let name = kind(&action);
    publish(&format!("{name} · started"));
    let start = Instant::now();
    let result = execute(action);
    let status = if result.is_ok() { "finished" } else { "failed" };
    publish(&format!(
        "{name} · {status} · {:.1}s",
        start.elapsed().as_secs_f64()
    ));
    result
}
#[test]
fn no_command_contents() {
    let a = Action::Run {
        command: "private".into(),
        timeout: None,
        background: false,
    };
    assert_eq!(kind(&a), "Run command");
}
