mod actions;
mod auth;
mod chat;
mod desktop;
mod update;

use anyhow::{ensure, Result};
use chat::Message;
use std::{
    env,
    io::{self, IsTerminal, Write},
};

fn read_line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush()?;
    let mut s = String::new();
    ensure!(io::stdin().read_line(&mut s)? > 0, "Input closed");
    Ok(s.trim().to_owned())
}

fn yes(question: &str) -> bool {
    read_line(&format!("{question} [y/N] "))
        .is_ok_and(|s| matches!(s.to_ascii_lowercase().as_str(), "y" | "yes"))
}

fn printable(s: &str) -> String {
    s.chars()
        .map(|c| {
            if (c.is_control() && !matches!(c, '\n' | '\t'))
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            {
                '�'
            } else {
                c
            }
        })
        .collect()
}

fn offer_desktop() {
    if let Err(e) = desktop::install() {
        eprintln!(
            "{}\nSee https://hanasand.com/download",
            printable(&e.to_string())
        )
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");
fn run() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>().join(" ");
    let mut initial = None;
    match args.as_str() {
        "--version" | "-v" => {
            println!("{VERSION}");
            return Ok(());
        }
        "--help" | "-h" | "help" => {
            println!("hanasand [prompt]    Start a chat in the current directory\nhanasand login       Sign in and start chatting\nhanasand logout      Remove saved login\nhanasand desktop     Install Hanasand Desktop\nhanasand update      Check for CLI updates now\nchat                 Start Hanasand AI");
            return Ok(());
        }
        "update" => return update::manual(),
        "desktop" => return desktop::install(),
        "logout" => return auth::logout(),
        "setup" | "login" | "" => {}
        _ => initial = Some(args.clone()),
    }
    ensure!(
        io::stdin().is_terminal(),
        "Use an interactive terminal to review actions"
    );
    update::background();
    let cwd = env::current_dir()?;
    println!("Hanasand AI  {VERSION}  •  {:?}", cwd);
    let (mut client, first) = auth::login()?;
    if (first || args == "setup") && yes("Install Hanasand Desktop too?") {
        offer_desktop()
    }
    println!("Ask a question or describe a change. /help for commands.");
    let mut history = vec![Message::new(
        "system",
        format!(
            "{}\nPlatform {}/{}. Working directory {:?}.",
            actions::INSTRUCTIONS,
            env::consts::OS,
            env::consts::ARCH,
            cwd
        ),
    )];
    loop {
        let prompt = match initial.take() {
            Some(s) => s,
            None => read_line("\n› ")?,
        };
        match prompt.as_str() {
            "" => continue,
            "/exit" | "/quit" => return Ok(()),
            "/clear" => {
                history.truncate(1);
                continue;
            }
            "/logout" => return auth::logout(),
            "/desktop" => {
                offer_desktop();
                continue;
            }
            "/help" => {
                println!("/clear   Start a new conversation\n/desktop Install Desktop\n/logout  Remove saved login and exit\n/exit    Quit\nApproved file contents and command output are sent to Hanasand AI.");
                continue;
            }
            _ => {}
        }
        history.push(Message::new("user", prompt));
        if let Err(e) = chat::respond(&mut history, |turns| match chat::request(&client, turns)? {
            Some(reply) => Ok(reply),
            None => {
                auth::logout()?;
                println!("Session expired. Sign in again.");
                client = auth::login()?.0;
                chat::request(&client, turns)?.ok_or_else(|| anyhow::anyhow!("Sign-in required"))
            }
        }) {
            eprintln!("{}", printable(&e.to_string()))
        }
    }
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{}", printable(&e.to_string()));
        std::process::exit(1)
    }
}
