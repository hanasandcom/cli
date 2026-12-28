use crate::{actions, agents, auth, chat, checkpoints, offline, project, Message};
use anyhow::{ensure, Context, Result};
use std::{
    env,
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::OnceLock,
};
static ACTIVE: OnceLock<()> = OnceLock::new();
pub fn active() -> bool {
    ACTIVE.get().is_some()
}
const CHILD: &str = "HANASAND_PRINT_CHILD";
pub fn run(prompt: &str) -> Result<()> {
    ensure!(!prompt.trim().is_empty(), "Missing prompt");
    if env::var_os(CHILD).is_none() {
        let mut child = Command::new(env::current_exe()?)
            .args(offline::args().unwrap_or_default())
            .args(["-p", prompt])
            .env(CHILD, "1")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut last = Vec::new();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).split(b'\n');
        for line in &mut lines {
            last = line?;
        }
        ensure!(child.wait()?.success(), "Run failed");
        println!(
            "{}",
            serde_json::from_slice::<String>(&last).context("No final answer")?
        );
        return Ok(());
    }
    env::remove_var(CHILD);
    let _ = ACTIVE.set(());
    let (client, account) = if offline::active() {
        (offline::client()?, String::new())
    } else {
        auth::background_client()?
    };
    let _guard = checkpoints::init(&account)?;
    project::open(&env::current_dir()?, &account)?;
    let mut h = vec![
        Message::new(
            "system",
            format!(
                "{}\n{}\n{}",
                actions::INSTRUCTIONS,
                crate::DELEGATE,
                project::context(prompt)
            ),
        ),
        Message::new("user", prompt.into()),
    ];
    chat::respond(
        &mut h,
        |h| chat::request(&client, h)?.context("Sign in required"),
        |_| Ok(()),
        |reply| {
            if let Some(tasks) = crate::delegation(reply) {
                return Some(agents::dispatch(&account, &client, tasks).map(|r| r.transcript));
            }
            actions::execute(reply)
        },
    )?;
    let last = h.last().context("Empty response")?;
    ensure!(last.role == "assistant", "Run interrupted");
    println!("\n{}", serde_json::to_string(&last.content)?);
    Ok(())
}
