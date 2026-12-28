use anyhow::{ensure, Result};
use crossterm::{
    cursor::{Hide, MoveTo},
    event::{self, Event, KeyCode},
    execute,
    terminal::{self, Clear, ClearType, EnterAlternateScreen},
};
use std::{
    io::{self, Write},
    time::Duration,
};
pub fn command(prompt: &str) -> Option<Result<()>> {
    let arg = prompt.trim_start_matches('/').strip_prefix("preview ")?;
    Some(show(arg.trim().trim_matches('"')))
}
fn diagram(s: &str) -> String {
    s.lines()
        .filter(|s| s.contains("-->"))
        .map(|s| {
            s.trim_end_matches(';')
                .split("-->")
                .map(|part| format!("[ {} ]", part.trim()))
                .collect::<Vec<_>>()
                .join(" ──▶ ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn show(arg: &str) -> Result<()> {
    ensure!(
        crate::nav::interactive() && !crate::remote::active(),
        "Local terminal required"
    );
    let web = arg.starts_with("http://") || arg.starts_with("https://");
    let path = std::path::absolute(arg)?;
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if web {
        crate::web::execute(&format!("open {arg}"))?;
    } else {
        crate::actions::check_target(
            &path,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        if matches!(ext.as_str(), "obj" | "stl" | "glb" | "gltf") {
            return crate::viewer::watch(&path);
        }
        ensure!(
            matches!(ext.as_str(), "md" | "markdown" | "mmd" | "mermaid"),
            "Use Markdown, Mermaid, a model or URL"
        );
    }
    let raw = !terminal::is_raw_mode_enabled()?;
    if raw {
        terminal::enable_raw_mode()?
    }
    let _guard = crate::viewer::Screen(raw);
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, Hide)?;
    let mut offset = 0usize;
    let mut previous = String::new();
    loop {
        let (w, h) = terminal::size()?;
        let w = usize::from(w.saturating_sub(1)).max(1);
        let h = usize::from(h.saturating_sub(2)).max(1);
        let body = if web {
            crate::picture::screenshot(&crate::web::frame()?, w, h)?
        } else {
            let mut text = crate::printable(&crate::actions::read_text(&path)?);
            if matches!(ext.as_str(), "mmd" | "mermaid") {
                text = diagram(&text)
            }
            offset = offset.min(text.lines().count().saturating_sub(h));
            let mut code = false;
            text.lines()
                .map(|row| {
                    let line = crate::display::line(&crate::nav::clip(row, w), code);
                    if row.trim_start().starts_with("\x60\x60\x60") {
                        code = !code
                    }
                    line
                })
                .skip(offset)
                .take(h)
                .collect::<Vec<_>>()
                .join("\n")
        };
        if body != previous {
            execute!(out, MoveTo(0, 0), Clear(ClearType::All))?;
            write!(
                out,
                "{}\r\n{}",
                crate::nav::clip("Live  ·  Esc back", w),
                body.replace('\n', "\r\n")
            )?;
            out.flush()?;
            previous = body;
        }
        if event::poll(Duration::from_millis(400))? {
            if let Event::Key(k) = event::read()? {
                if crate::input::cancel_key(k) || k.code == KeyCode::Char('q') {
                    break;
                }
                match k.code {
                    KeyCode::Down => offset += 1,
                    KeyCode::Up => offset = offset.saturating_sub(1),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}
#[test]
fn arrows() {
    assert_eq!(diagram("flowchart LR\nA --> B"), "[ A ] ──▶ [ B ]")
}
