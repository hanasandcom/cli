use crate::{actions::Action, sync::Cloud};
use anyhow::{ensure, Result};
use std::{cell::RefCell, time::Instant};
use uuid::Uuid;
struct Channel {
    cloud: Cloud,
    id: String,
    account: String,
}
thread_local! {static CHANNEL:RefCell<Option<Channel>>=const{RefCell::new(None)};}
pub fn command(prompt: &str, cloud: Cloud, signed: bool, account: &str) -> Result<bool> {
    match prompt.trim() {
        "/approvals phone" => {
            ensure!(
                signed && CHANNEL.with_borrow(Option::is_some),
                "Start /monitor on first"
            );
            ensure!(crate::yes("Share exact commands, file edits and deployment profiles in the monitor chat for approval? Do not use with secrets"),"Cancelled");
            crate::policy::phone();
        }
        "/monitor off" => {
            CHANNEL.set(None);
            println!("Terminal sharing stopped");
        }
        "/monitor on" => {
            ensure!(signed, "Sign in first");
            let id = Uuid::new_v4().to_string();
            cloud.create_channel(&id, "CLI terminal progress")?;
            let c = Channel {
                cloud,
                id,
                account: account.into(),
            };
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

fn decision(m: &serde_json::Value, owner: &str, code: &str) -> Option<bool> {
    if m["role"] != "user" || m["authorId"] != owner || m["pending"] != false || m["error"] != false
    {
        return None;
    }
    let text = m["content"].as_str()?.trim();
    if text == format!("Approve {code}") {
        Some(true)
    } else if text == format!("Deny {code}") {
        Some(false)
    } else {
        None
    }
}
fn private_chat(chat: &serde_json::Value, id: &str, owner: &str) -> bool {
    chat["id"] == id
        && chat["ownerId"] == owner
        && chat["isGroup"] == false
        && chat["collaboration"]["role"] == "owner"
        && chat["collaboration"]["seatCount"] == 0
        && chat["archivedAt"].is_null()
}
#[test]
fn reject_shared_or_archived() {
    let mut chat = serde_json::json!({"id":"one","ownerId":"owner","isGroup":false,"collaboration":{"role":"owner","seatCount":0}});
    assert!(private_chat(&chat, "one", "owner"));
    assert!(!private_chat(&chat, "one", "other"));
    chat["isGroup"] = true.into();
    assert!(!private_chat(&chat, "one", "owner"));
    chat["isGroup"] = false.into();
    chat["archivedAt"] = "now".into();
    assert!(!private_chat(&chat, "one", "owner"));
}
pub fn review(details: &str) -> Result<()> {
    ensure!(
        !crate::headless::active() && !crate::remote::active() && !crate::offline::active(),
        "Phone review requires a local interactive session"
    );
    ensure!(details.len() <= 6000, "Action too large to review remotely");
    let code = Uuid::new_v4().simple().to_string()[..12].to_string();
    CHANNEL.with_borrow(|slot| -> Result<()> {
 let c=slot.as_ref().ok_or_else(||anyhow::anyhow!("Monitor disconnected"))?;
 let path=std::env::current_dir()?;
 let request=format!("Requested in {path:?}\n{details}\nSend exactly Approve {code} or Deny {code} within 120 seconds.");
 ensure!(request==crate::printable(&request),"Unsafe display characters");
 ensure!(private_chat(&c.cloud.review_chat(&c.id)?,&c.id,&c.account),"Approval requires a private, active owner chat");
 c.cloud.event(&c.id,&request)?;
 println!("Waiting for owner · https://hanasand.com/ai/{}",c.id);
 let start=Instant::now();
 loop{
 ensure!(!crate::interrupt::cancelled()&&start.elapsed().as_secs()<120,"Approval expired or cancelled");
 let chat=c.cloud.review_chat(&c.id)?;
 ensure!(private_chat(&chat,&c.id,&c.account),"Monitor ownership changed");
 let latest=chat["messages"].as_array().and_then(|a|a.iter().rev().find(|m|m["role"]=="user"));
 if let Some(answer)=latest.and_then(|m|decision(m,&c.account,&code)){
 ensure!(answer&&!crate::interrupt::cancelled()&&start.elapsed().as_secs()<120&&std::env::current_dir()?==path,"Approval declined, expired or workspace changed");
 return Ok(())
 }
 std::thread::sleep(std::time::Duration::from_secs(2));
 }
 })
}
#[test]
fn require_owner_and_exact_reply() {
    let mut m = serde_json::json!({"role":"user","authorId":"me","pending":false,"error":false,"content":"Approve abc"});
    assert_eq!(decision(&m, "me", "abc"), Some(true));
    assert_eq!(decision(&m, "other", "abc"), None);
    assert_eq!(decision(&m, "me", "old"), None);
    m["role"] = "assistant".into();
    assert_eq!(decision(&m, "me", "abc"), None);
}
