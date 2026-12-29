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
    if let Some(cmd) = prompt.strip_prefix("/monitor run ") {
        ensure!(
            signed && !crate::remote::active() && !crate::headless::active(),
            "Use a local signed-in interactive session"
        );
        stream_command(cmd)?;
        return Ok(true);
    }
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
pub(crate) fn private_chat(chat: &serde_json::Value, id: &str, owner: &str) -> bool {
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

fn stream_command(cmd: &str) -> Result<()> {
    use std::{sync::mpsc, time::Duration};
    ensure!(
        !cmd.is_empty() && cmd.len() <= 2048 && crate::printable(cmd) == cmd,
        "Invalid terminal command"
    );
    let (client, id, owner) = CHANNEL
        .with_borrow(|slot| {
            slot.as_ref()
                .map(|c| (c.cloud.0.borrow().clone(), c.id.clone(), c.account.clone()))
        })
        .ok_or_else(|| anyhow::anyhow!("Use /monitor on first"))?;
    ensure!(crate::yes(&format!("Run {cmd:?} and share the command and up to 8 KiB of unredacted output in your monitor chat?")), "Cancelled");
    crate::policy::check(&Action::Run {
        command: cmd.into(),
        timeout: Some(300),
        background: false,
    })?;
    let (sender, reader) = mpsc::sync_channel::<Vec<u8>>(32);
    let (ready, started) = mpsc::channel();
    let title = format!("Terminal started · {cmd:?}");
    let worker = std::thread::spawn(move || -> Result<()> {
        let cloud = Cloud(std::rc::Rc::new(RefCell::new(client)));
        let post = |msg: &str| -> Result<()> {
            ensure!(
                private_chat(&cloud.review_chat(&id)?, &id, &owner),
                "Monitor chat is no longer private"
            );
            cloud.event(&id, msg)
        };
        post(&title)?;
        ready.send(())?;
        let mut remaining = 8;
        while let Ok(mut data) = reader.recv() {
            if data.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(350));
            let mut done = false;
            while let Ok(chunk) = reader.try_recv() {
                if chunk.is_empty() {
                    done = true;
                    break;
                }
                data.extend(chunk)
            }
            let output = crate::printable(&String::from_utf8_lossy(&data));
            post(&format!("Terminal output (untrusted)\n{output}"))?;
            remaining -= 1;
            if done || remaining == 0 {
                break;
            }
        }
        Ok(())
    });
    started
        .recv()
        .map_err(|_| anyhow::anyhow!("Cannot start private stream. No command ran."))?;
    let result = crate::actions::run_stream(
        cmd,
        Duration::from_secs(300),
        None,
        None,
        Some(sender.clone()),
    );
    let _ = sender.send(Vec::new());
    if !matches!(worker.join(), Ok(Ok(()))) {
        eprintln!("Output sharing interrupted. Check local output.")
    }
    publish(if result.is_ok() {
        "Terminal finished"
    } else {
        "Terminal failed"
    });
    println!("{}", crate::printable(&result?));
    Ok(())
}
