use crate::actions::Action;
use anyhow::{ensure, Result};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Mutex,
};
static MODE: AtomicU8 = AtomicU8::new(0);
static ALLOW: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub fn phone() {
    MODE.store(3, Ordering::Relaxed);
}
pub fn mode() -> &'static str {
    ["off", "on", "readonly", "phone"][MODE.load(Ordering::Relaxed) as usize]
}
pub fn direct() -> bool {
    MODE.load(Ordering::Relaxed) == 0
}
pub fn configure(input: &str) -> bool {
    let Some(arg) = input.trim_start_matches('/').strip_prefix("approvals") else {
        return false;
    };
    let mode = match arg.trim() {
        "" => MODE.load(Ordering::Relaxed),
        "on" | "ask" => 1,
        "read only" | "readonly" | "read-only" => 2,
        "off" | "auto" => 0,
        "clear" => {
            ALLOW.lock().unwrap().clear();
            println!("Allowlist cleared");
            return true;
        }
        "list" => {
            for item in ALLOW.lock().unwrap().iter() {
                println!("{item:?}")
            }
            return true;
        }
        cmd if cmd.starts_with("allow ") => {
            let command = cmd[6..].trim();
            if !command.is_empty() {
                ALLOW.lock().unwrap().push(command.into());
                println!("Allowed this session: {command:?}")
            }
            return true;
        }
        _ => return false,
    };
    MODE.store(mode, Ordering::Relaxed);
    println!(
        "{}",
        ["Autonomous", "Review actions", "Read only"][mode as usize]
    );
    true
}
pub fn init() {
    if let Ok(mode) = std::env::var("HANASAND_APPROVALS") {
        if !matches!(
            mode.as_str(),
            "on" | "ask" | "readonly" | "read-only" | "auto" | "off"
        ) {
            MODE.store(2, Ordering::Relaxed);
            return;
        }
        configure(&format!("approvals {mode}"));
    }
}
pub fn check(a: &Action) -> Result<()> {
    if direct() {
        return Ok(());
    }
    match a {
        Action::Read { .. } | Action::Search { .. } | Action::Symbols { .. } => return Ok(()),
        _ => (),
    }
    ensure!(MODE.load(Ordering::Relaxed) != 2, "Read-only mode");
    if mode() == "phone" {
        let details = match a {
            Action::Run {
                command,
                background,
                timeout,
            } => format!("Run {command:?} background={background} timeout={timeout:?}"),
            Action::Create { path, content } => format!("Create {path:?} with {content:?}"),
            Action::Edit { path, old, content } => {
                format!("Edit {path:?} replace {old:?} with {content:?}")
            }
            Action::Delete { path } => format!("Delete {path:?}"),
            Action::Ship { .. } => return Ok(()),
            _ => anyhow::bail!("Tool unavailable in phone review"),
        };
        return crate::monitor::review(&details);
    }
    let label = match a {
        Action::Run { command, .. } => {
            if ALLOW.lock().unwrap().contains(command) {
                return Ok(());
            }
            format!("Run {command:?}")
        }
        Action::Create { path, .. } => format!("Create {path:?}"),
        Action::Delete { path } => format!("Delete {path:?}"),
        Action::Edit { path, .. } => format!("Edit {path:?}"),
        _ => anyhow::bail!("This tool requires autonomous mode"),
    };
    ensure!(
        !crate::headless::active()
            && std::thread::current().name() == Some("main")
            && crate::yes(&format!("{label}?")),
        "Action declined"
    );
    Ok(())
}
