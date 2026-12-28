use crate::{display::paint, input, printable};
use anyhow::Result;
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::io::{self, IsTerminal, Write};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn interactive() -> bool {
    !cfg!(test) && io::stdin().is_terminal() && io::stdout().is_terminal()
}
struct Panel(bool);
impl Drop for Panel {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), cursor::Show, LeaveAlternateScreen);
        if self.0 {
            let _ = terminal::disable_raw_mode();
        }
    }
}
pub fn clip(s: &str, width: usize) -> String {
    let s = printable(s).replace(['\t', '\n'], " ");
    if s.width() <= width {
        return s;
    }
    let mut w = 0;
    let mut t = String::new();
    for c in s.chars() {
        w += c.width().unwrap_or(0);
        if w >= width {
            break;
        }
        t.push(c)
    }
    t.push('…');
    t
}
pub enum Pick {
    Index(usize),
    Command(String),
    Back,
}
fn matching(items: &[String], q: &str) -> Vec<usize> {
    let needle = q.to_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(_, s)| s.to_lowercase().contains(&needle))
        .map(|(i, _)| i)
        .collect()
}
pub fn pick(title: &str, items: &[String], menu: bool) -> Result<Pick> {
    let _panel = Panel(!terminal::is_raw_mode_enabled()?);
    terminal::enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen, cursor::Hide)?;
    let mut q = String::new();
    let mut pos = 0usize;
    loop {
        let (w, h) = terminal::size()?;
        let w = if w < 6 { 80 } else { w as usize - 4 };
        let height = if h < 6 {
            12
        } else {
            (h as usize - 6).clamp(1, 18)
        };
        let found = matching(items, &q);
        let visible = found.len();
        pos = pos.min(visible.saturating_sub(1));
        let start = pos
            .saturating_sub(height / 2)
            .min(visible.saturating_sub(height));
        let mut out = String::from("\x1b[H\x1b[2J\r\n");
        out += &format!("  {}\r\n", paint("1;36", &clip(title, w)));
        let hint = if menu { "Type a command" } else { "Search" };
        let search = if q.is_empty() {
            paint("90", hint)
        } else {
            clip(&q, w.saturating_sub(2))
        };
        out += &format!("  › {search}\r\n\r\n");
        for (n, i) in found.iter().enumerate().skip(start).take(height) {
            let label = clip(&items[*i], w.saturating_sub(2));
            if pos == n {
                out += &format!("  {}\r\n", paint("1;36", &format!("❯ {label}")))
            } else {
                out += &format!("    {label}\r\n")
            }
        }
        if visible == 0 {
            out += if menu {
                "    Enter to run\r\n"
            } else {
                "    No matches\r\n"
            }
        }
        let footer = format!(
            "↑↓  Enter  Esc {}{}",
            if menu { "quit" } else { "back" },
            if visible > height {
                format!("   {}/{}", pos + 1, visible)
            } else {
                String::new()
            }
        );
        out += &format!("\r\n  {}", paint("90", &clip(&footer, w)));
        print!("{out}");
        io::stdout().flush()?;
        let k = match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => k,
            Event::Paste(s) => {
                q.push_str(&printable(&s).replace(['\t', '\n'], " "));
                pos = 0;
                continue;
            }
            _ => continue,
        };
        if input::cancel_key(k) {
            return Ok(Pick::Back);
        }
        match k.code {
            KeyCode::Up => pos = pos.checked_sub(1).unwrap_or(visible.saturating_sub(1)),
            KeyCode::Down => pos = (pos + 1) % visible.max(1),
            KeyCode::PageDown => pos += height,
            KeyCode::PageUp => pos = pos.saturating_sub(height),
            KeyCode::Home => pos = 0,
            KeyCode::End => pos = visible.saturating_sub(1),
            KeyCode::Enter => {
                if let Ok(n) = q.parse::<usize>() {
                    if (1..=items.len()).contains(&n) {
                        return Ok(Pick::Index(n - 1));
                    }
                }
                if menu && !q.is_empty() && found.is_empty() {
                    return Ok(Pick::Command(q));
                }
                if let Some(i) = found.get(pos) {
                    return Ok(Pick::Index(*i));
                }
            }
            KeyCode::Backspace => {
                q.pop();
                pos = 0
            }
            KeyCode::Char(c) if !c.is_control() => {
                q.push(c);
                pos = 0
            }
            _ => {}
        }
    }
}
pub fn complete(text: &str) -> Result<Option<String>> {
    let start = text
        .rfind(char::is_whitespace)
        .map_or(0, |i| i + text[i..].chars().next().unwrap().len_utf8());
    let token = &text[start..];
    let mut opts = Vec::new();
    if start == 0 {
        for word in crate::HELP
            .lines()
            .filter(|s| s.starts_with('/'))
            .filter_map(|s| s.split_whitespace().next())
            .chain([
                "/vms",
                "/hosts",
                "/deployments",
                "/dashboard",
                "/terminal",
                "/all",
            ])
        {
            let name = if token.starts_with('/') {
                word
            } else {
                &word[1..]
            };
            if name.starts_with(token) {
                opts.push(name.to_owned())
            }
        }
    }
    let cmd = text[..start].trim().trim_start_matches('/');
    if cmd == "models" || cmd == "agent" {
        let choices = if cmd == "models" {
            crate::usage::choices()
        } else {
            crate::agents::ROSTER
                .split("   ")
                .filter_map(|s| s.split_whitespace().last())
                .map(|n| format!("@{n} "))
                .collect()
        };
        opts.extend(
            choices
                .into_iter()
                .filter(|s| s.to_lowercase().starts_with(&token.to_lowercase())),
        );
    } else if !token.is_empty() || start != 0 {
        let (dir, prefix) =
            token.split_at(token.rfind(std::path::is_separator).map_or(0, |i| i + 1));
        let path = if dir.is_empty() {
            ".".into()
        } else if let Some(rest) = dir.strip_prefix("~/") {
            dirs::home_dir().unwrap_or_default().join(rest)
        } else {
            dir.into()
        };
        if let Ok(entries) = std::fs::read_dir(path) {
            for e in entries.flatten() {
                let Ok(name) = e.file_name().into_string() else {
                    continue;
                };
                if !name.starts_with(prefix)
                    || name.chars().any(char::is_control)
                    || (name.starts_with('.') && !prefix.starts_with('.'))
                {
                    continue;
                }
                let suffix = if e.path().is_dir() { "/" } else { "" };
                opts.push(format!("{dir}{name}{suffix}"));
                if opts.len() >= 1000 {
                    break;
                }
            }
        }
    }
    opts.sort();
    opts.dedup();
    let i = match opts.len() {
        0 => return Ok(None),
        1 => 0,
        _ => match pick("Complete", &opts, false)? {
            Pick::Index(i) => i,
            _ => return Ok(None),
        },
    };
    Ok(Some(format!("{}{}", &text[..start], opts[i])))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search() {
        assert_eq!(matching(&["A".into(), "Build runner".into()], "RUN"), [1]);
        assert_eq!(clip("多文字", 3), "多…");
    }
    #[test]
    fn names() {
        assert_eq!(complete("agent @La").unwrap().unwrap(), "agent @Lars ");
        assert_eq!(complete("/models au").unwrap().unwrap(), "/models auto");
    }
    #[test]
    fn tab() {
        assert_eq!(complete("/restar").unwrap().as_deref(), Some("/restart"));
        assert_eq!(
            complete("open src/inventor").unwrap().as_deref(),
            Some("open src/inventory.rs")
        );
    }
}
