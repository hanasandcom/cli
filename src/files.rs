use crate::{display::paint, nav, printable};
use anyhow::{ensure, Result};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode as K, KeyEventKind, KeyModifiers as M},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    process::Command,
};
use unicode_width::UnicodeWidthStr;
fn check(path: &Path) -> Result<()> {
    ensure!(
        path.canonicalize()?
            .starts_with(std::env::current_dir()?.canonicalize()?),
        "Outside project"
    );
    crate::actions::check_target(
        path,
        &crate::auth::session_path()?,
        &crate::history::root()?,
    )
}
fn browser(dir: &Path) -> Result<()> {
    let root = std::env::current_dir()?.canonicalize()?;
    let mut dir = dir.canonicalize()?;
    loop {
        check(&dir)?;
        let mut entries = Vec::new();
        for e in fs::read_dir(&dir)?.flatten().take(8000) {
            let kind = e.file_type()?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name == ".git" || !(kind.is_dir() || kind.is_file()) {
                continue;
            }
            entries.push((kind.is_file(), name, e.path()));
        }
        entries.sort();
        let mut items = vec![if dir == root {
            "Close".into()
        } else {
            "↑  ..".into()
        }];
        items.extend(
            entries
                .iter()
                .map(|(file, name, _)| format!("{}  {name}", if *file { " " } else { "▸" })),
        );
        match nav::pick(
            &format!("Files  {}", dir.strip_prefix(&root)?.display()),
            &items,
            false,
        )? {
            nav::Pick::Index(0) | nav::Pick::Back => {
                if dir == root {
                    break;
                }
                dir.pop();
            }
            nav::Pick::Index(i) => {
                let (is_file, _, p) = &entries[i - 1];
                if *is_file {
                    editor(p)?
                } else {
                    dir = p.clone()
                }
            }
            _ => break,
        }
    }
    Ok(())
}
struct Screen;
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            cursor::Show,
            event::DisableBracketedPaste,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}
fn bounds(s: &str, i: usize) -> (usize, usize) {
    let a = s[..i].rfind('\n').map_or(0, |n| n + 1);
    let b = s[i..].find('\n').map_or(s.len(), |n| i + n);
    (a, b)
}
fn vertical(s: &str, i: usize, down: bool) -> usize {
    let (a, b) = bounds(s, i);
    let col = s[a..i].chars().count();
    let n = if down {
        if b == s.len() {
            return i;
        }
        b + 1
    } else {
        if a == 0 {
            return i;
        }
        bounds(s, a - 1).0
    };
    n + s[n..]
        .chars()
        .take_while(|&c| c != '\n')
        .take(col)
        .map(char::len_utf8)
        .sum::<usize>()
}
fn preview(before: &str, after: &str) -> Vec<String> {
    let mut rows = Vec::new();
    let mut a = before.split('\n');
    let mut b = after.split('\n');
    for i in 1.. {
        let (x, y) = (a.next(), b.next());
        if x.is_none() && y.is_none() {
            break;
        }
        if x == y {
            continue;
        }
        for (line, sign) in [(x, "-"), (y, "+")] {
            if let Some(line) = line {
                rows.push(format!("{sign}{i:5}  {line}"))
            }
        }
    }
    if rows.is_empty() {
        rows.push("No changes.".into())
    }
    rows
}
fn editor(path: &Path) -> Result<()> {
    check(path)?;
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Expected a regular file"
    );
    let mut original = crate::actions::read_text(path)?;
    let crlf = original.contains("\r\n");
    ensure!(
        !crlf || !original.replace("\r\n", "").contains('\n'),
        "Mixed line endings"
    );
    let mut base = original.replace("\r\n", "\n");
    let mut text = base.clone();
    let mut i = 0usize;
    let mut diff = None::<Vec<String>>;
    let mut scroll = 0usize;
    let mut warning = false;
    let mut status = String::new();
    terminal::enable_raw_mode()?;
    let _restore = Screen;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, event::EnableBracketedPaste)?;
    loop {
        let (w, h) = terminal::size()?;
        let w = usize::from(w.max(15) - 1);
        let h = usize::from(h.max(4) - 2);
        let (a, b) = bounds(&text, i);
        let row = text[..a].bytes().filter(|c| *c == b'\n').count();
        let line = printable(&text[a..i]).replace('\t', "    ");
        let mut left = 0;
        let mut width = line.width();
        while width > w - 9 && left < line.len() {
            let c = line[left..].chars().next().unwrap();
            left += c.len_utf8();
            width = width.saturating_sub(unicode_width::UnicodeWidthChar::width(c).unwrap_or(0));
        }
        let top = row.saturating_sub(h / 2);
        let label = format!(
            "{}{}  {}:{}",
            if text != base { "● " } else { "" },
            path.display(),
            row + 1,
            text[a..i].chars().count() + 1
        );
        let mut screen = format!(
            "\x1b[?25l\x1b[H\x1b[2J{}\r\n",
            paint("1;36", &nav::clip(&label, w))
        );
        if let Some(rows) = &diff {
            for r in rows.iter().skip(scroll).take(h) {
                screen += &paint(
                    if r.starts_with('-') { "31" } else { "32" },
                    &nav::clip(r, w),
                );
                screen += "\r\n"
            }
        } else {
            for (n, s) in text.split('\n').enumerate().skip(top).take(h) {
                let s = printable(s).replace('\t', "    ");
                let s = if n == row {
                    &s[left.min(s.len())..]
                } else {
                    &s
                };
                screen += &format!(
                    "{} {}\r\n",
                    paint("90", &format!("{:6}", n + 1)),
                    nav::clip(s, w - 8)
                );
            }
        }
        let hint = if warning {
            "Esc again to discard"
        } else if diff.is_some() {
            "Diff  ↑ ↓ scroll  Esc back"
        } else if !status.is_empty() {
            &status
        } else {
            "Ctrl+S save   Ctrl+D diff   Esc close"
        };
        screen += &format!("\x1b[{};1H{}", h + 2, paint("90", &nav::clip(hint, w)));
        if diff.is_none() {
            screen += &format!("\x1b[{};{}H\x1b[?25h", row - top + 2, width + 8)
        }
        out.write_all(screen.as_bytes())?;
        out.flush()?;
        let evt = event::read()?;
        let mut insert = String::new();
        if let Event::Key(k) = evt {
            if k.kind == KeyEventKind::Release {
                continue;
            }
            if let Some(rows) = &diff {
                match k.code {
                    K::Up => scroll = scroll.saturating_sub(1),
                    K::Down => scroll = (scroll + 1).min(rows.len().saturating_sub(1)),
                    K::PageDown => scroll = (scroll + h).min(rows.len().saturating_sub(1)),
                    K::PageUp => scroll = scroll.saturating_sub(h),
                    _ => diff = None,
                }
                continue;
            }
            if crate::input::cancel_key(k) {
                if text == base || warning {
                    break;
                }
                warning = true;
                continue;
            }
            warning = false;
            status.clear();
            match k.code {
                K::Char('s') if k.modifiers.contains(M::CONTROL) => {
                    if base == text {
                        continue;
                    }
                    let saved = if crlf {
                        text.replace('\n', "\r\n")
                    } else {
                        text.clone()
                    };
                    if let Err(e) = check(path)
                        .and_then(|_| {
                            crate::checkpoints::change(
                                path,
                                Some(original.as_bytes()),
                                Some(saved.as_bytes()),
                            )
                        })
                        .and_then(|_| crate::actions::verify_write(path, Some(saved.as_bytes())))
                    {
                        status = e.to_string();
                        continue;
                    }
                    original = saved;
                    base = text.clone();
                    status = "Saved".into();
                }
                K::Char('d') if k.modifiers.contains(M::CONTROL) => {
                    diff = Some(preview(&base, &text));
                    scroll = 0
                }
                K::Left => i -= text[..i].chars().next_back().map_or(0, char::len_utf8),
                K::Right => i += text[i..].chars().next().map_or(0, char::len_utf8),
                K::Up | K::Down => i = vertical(&text, i, k.code == K::Down),
                K::Home => i = a,
                K::End => i = b,
                K::Backspace if i > 0 => {
                    i -= text[..i].chars().next_back().unwrap().len_utf8();
                    text.remove(i);
                }
                K::Delete if i < text.len() => {
                    text.remove(i);
                }
                K::Enter => insert.push('\n'),
                K::Tab => insert.push('\t'),
                K::Char(c) if !k.modifiers.intersects(M::CONTROL | M::ALT) && !c.is_control() => {
                    insert.push(c)
                }
                _ => {}
            }
        } else if let Event::Paste(s) = evt {
            if diff.is_none() {
                warning = false;
                insert = s.replace("\r\n", "\n").replace('\r', "\n")
            }
        }
        if !insert.is_empty() && text.len() + insert.len() <= 1024 * 1024 && !insert.contains('\0')
        {
            text.insert_str(i, &insert);
            i += insert.len()
        }
    }
    Ok(())
}
pub fn command(prompt: &str) -> Result<bool> {
    let (cmd, arg) = prompt
        .trim_start_matches('/')
        .split_once(' ')
        .unwrap_or((prompt.trim_start_matches('/'), ""));
    if !matches!(cmd, "files" | "edit" | "diff") {
        return Ok(false);
    }
    let p = Path::new(if arg.is_empty() {
        "."
    } else {
        arg.trim_matches('"')
    });
    if !prompt.starts_with('/') && !arg.is_empty() && !p.exists() {
        return Ok(false);
    }
    ensure!(!crate::remote::active(), "Switch to local first");
    ensure!(nav::interactive(), "Interactive terminal required");
    match cmd {
        "files" => browser(p)?,
        "edit" => editor(p)?,
        _ => {
            let mut c = Command::new("git");
            c.args([
                "--literal-pathspecs",
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--",
            ])
            .arg(p);
            let output = crate::coding::capture(&mut c, 10, 512 * 1024, false)?;
            if output.is_empty() {
                println!("No changes.")
            } else {
                let rows = printable(&output)
                    .lines()
                    .map(|s| match s.chars().next() {
                        Some('+') => paint("32", s),
                        Some('-') => paint("31", s),
                        Some('@') => paint("36", s),
                        _ => s.into(),
                    })
                    .collect::<Vec<_>>();
                crate::display::panel(&rows.join("\n"))?
            }
        }
    }
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn movement() {
        assert_eq!(vertical("🙂\nxy", 4, true), 6);
        assert_eq!(vertical("🙂\nxy", 6, false), 4);
        assert_eq!(vertical("\nx", 0, true), 1);
    }
    #[test]
    fn changes() {
        assert_eq!(preview("a\nb", "a\nc"), ["-    2  b", "+    2  c"]);
    }
}
