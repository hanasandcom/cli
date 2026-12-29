use super::{cancel_key, Line, Terminal};
use crate::{chat::Message, display::paint, nav::clip};
use anyhow::Result;
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        MouseButton, MouseEventKind,
    },
    execute, queue,
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::io::{self, Write};
use unicode_width::UnicodeWidthChar;
struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            Show,
            DisableMouseCapture,
            LeaveAlternateScreen
        );
    }
}
fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut rows = vec![String::new()];
    let mut col = 0;
    for ch in crate::printable(s).replace('\t', "    ").chars() {
        let n = ch.width().unwrap_or(0);
        if ch == '\n' || col + n > width {
            rows.push(String::new());
            col = 0;
            if ch == '\n' {
                continue;
            }
        }
        rows.last_mut().unwrap().push(ch);
        col += n;
    }
    rows
}
fn offset(index: usize, count: usize, rows: usize) -> usize {
    index
        .saturating_sub(rows / 2)
        .min(count.saturating_sub(rows))
}
fn title(msg: &Message) -> &'static str {
    match msg.role.as_str() {
        "assistant" if msg.content.trim_start().starts_with("{\"action\"") => "Action",
        "assistant" => "AI",
        "user" if msg.content.starts_with("Local result") => "Result",
        _ => "You",
    }
}
fn draw(
    out: &mut impl Write,
    x: usize,
    y: usize,
    width: usize,
    tone: &str,
    s: &str,
) -> io::Result<()> {
    queue!(out, MoveTo(x as u16, y as u16))?;
    write!(out, "{}", paint(tone, &clip(s, width)))
}
pub fn open(history: &[Message], account: &str, label: &str) -> Result<String> {
    let _raw = Terminal::enter()?;
    let _restore = Restore;
    let mut out = io::stdout();
    execute!(out, EnterAlternateScreen, EnableMouseCapture, Hide)?;
    let messages: Vec<_> = history.iter().filter(|m| m.role != "system").collect();
    let count = messages.len();
    let last = count.saturating_sub(1);
    let mut selected = last;
    let mut scroll = 0usize;
    let mut line = Line::chat(account);
    let mut key = (usize::MAX, 0);
    let mut rows = Vec::new();
    let mut notice = String::new();
    let mut focus = false;
    'draw: loop {
        line.poll();
        let (width, height) = terminal::size()?;
        let (w, h) = (width as usize, height as usize);
        if w < 38 || h < 9 {
            anyhow::bail!("Fullscreen needs 38 × 9")
        }
        let side = if w >= 68 { (w / 3).min(38) } else { 0 };
        let page = h - 6;
        let width = w - side - 3;
        let top = offset(selected, count, page);
        let msg = messages.get(selected);
        if key != (selected, width) {
            rows = msg.map(|m| wrap(&m.content, width)).unwrap_or_default();
            key = (selected, width);
            scroll = 0;
        }
        let end = rows.len().saturating_sub(page);
        scroll = scroll.min(end);
        let mut buf = Vec::new();
        queue!(buf, Hide, Clear(ClearType::All))?;
        let header = format!("{}  {}", label, crate::ui::status(history));
        draw(&mut buf, 1, 0, w - 2, "1;36", &header)?;
        if side > 0 {
            draw(
                &mut buf,
                1,
                1,
                side - 2,
                if focus { "1;36" } else { "90" },
                "Messages",
            )?;
            for (i, m) in messages.iter().enumerate().skip(top).take(page) {
                let text = format!(
                    "{} {}  {}",
                    if i == selected { "›" } else { " " },
                    title(m),
                    m.content.chars().take(side).collect::<String>()
                );
                draw(
                    &mut buf,
                    0,
                    i - top + 2,
                    side - 1,
                    if i == selected { "1;36" } else { "90" },
                    &text,
                )?;
            }
            for y in 1..h - 4 {
                draw(&mut buf, side - 1, y, 1, "90", "│")?;
            }
        }
        let heading = msg.map_or("New chat".into(), |m| {
            format!(
                "{}  {}/{}    {}–{}/{}",
                title(m),
                selected + 1,
                count,
                scroll + 1,
                (scroll + page).min(rows.len()),
                rows.len()
            )
        });
        draw(&mut buf, side + 1, 1, width, "1", &heading)?;
        for (i, s) in rows.iter().skip(scroll).take(page).enumerate() {
            draw(&mut buf, side + 1, i + 2, width, "0", s)?;
        }
        let hint = if !line.status().is_empty() {
            line.status()
        } else if focus {
            "↑↓ select   Enter write   Esc close"
        } else if line.sync_enabled() {
            "↑↓ messages   PgUp/Dn scroll   Ctrl+G file   Esc close"
        } else {
            "↑↓ messages   PgUp/Dn scroll   Esc close"
        };
        draw(
            &mut buf,
            1,
            h - 4,
            w - 2,
            "90",
            if notice.is_empty() { hint } else { &notice },
        )?;
        let (input, r, c) = line.layout(&crate::remote::prompt(), w - 2);
        let start = r.saturating_sub(2);
        for (i, s) in input.iter().skip(start).take(3).enumerate() {
            draw(&mut buf, 1, h - 3 + i, w - 2, "1", s)?;
        }
        if !focus {
            queue!(
                buf,
                MoveTo((c + 1) as u16, (h - 3 + r - start) as u16),
                Show
            )?;
        }
        out.write_all(&buf)?;
        out.flush()?;
        while !event::poll(line.wait())? {
            if line.notices_due() && !account.is_empty() {
                let notes = crate::tasks::notices(account);
                if !notes.is_empty() {
                    notice = notes.join("  ·  ");
                    continue 'draw;
                }
            }
            if line.poll() {
                continue 'draw;
            }
        }
        let event = event::read()?;
        if line.attachment_event(&event) {
            notice.clear();
            focus = false;
            continue;
        }
        match event {
            Event::Key(k) if k.kind == KeyEventKind::Release => {}
            Event::Key(k) if cancel_key(k) => return Ok(String::new()),
            Event::Key(k) => {
                notice.clear();
                match k.code {
                    KeyCode::Tab | KeyCode::BackTab => focus = !focus,
                    KeyCode::Up => selected = selected.saturating_sub(1),
                    KeyCode::Down => selected = (selected + 1).min(last),
                    KeyCode::PageUp => scroll = scroll.saturating_sub(page),
                    KeyCode::PageDown => scroll = (scroll + page).min(end),
                    KeyCode::Home if focus => selected = 0,
                    KeyCode::End if focus => selected = last,
                    KeyCode::Char('j') if k.modifiers == KeyModifiers::CONTROL => {
                        focus = false;
                        line.insert("\n");
                    }
                    _ if crate::productivity::shortcut(k).as_deref() == Some("paste") => {
                        focus = false;
                        line.clipboard();
                    }
                    KeyCode::Enter if focus => focus = false,
                    KeyCode::Enter
                        if k.modifiers
                            .intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) =>
                    {
                        line.insert("\n")
                    }
                    KeyCode::Enter => {
                        let s = line.text.iter().collect::<String>();
                        if !s.trim().is_empty() {
                            line.flush(true);
                            return Ok(s.trim().to_owned());
                        }
                    }
                    _ => {
                        focus = false;
                        line.edit(k)
                    }
                }
            }
            Event::Mouse(m) => {
                let left = (m.column as usize) < side;
                let y = m.row as usize;
                match m.kind {
                    MouseEventKind::Down(MouseButton::Left) if left && (2..h - 4).contains(&y) => {
                        selected = (top + y - 2).min(last);
                        focus = true;
                    }
                    MouseEventKind::Down(MouseButton::Left) => focus = false,
                    MouseEventKind::ScrollUp if left => selected = selected.saturating_sub(1),
                    MouseEventKind::ScrollDown if left => selected = (selected + 1).min(last),
                    MouseEventKind::ScrollUp => scroll = scroll.saturating_sub(3),
                    MouseEventKind::ScrollDown => scroll = (scroll + 3).min(end),
                    _ => {}
                }
            }
            Event::Paste(s) => {
                focus = false;
                line.paste(&s)
            }
            _ => {}
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wide() {
        assert_eq!(wrap("a界b\ncd", 3), ["a界", "b", "cd"]);
    }
    #[test]
    fn scroll() {
        assert_eq!(offset(0, 0, 3), 0);
        assert_eq!(offset(8, 10, 5), 5);
        assert_eq!(offset(4, 10, 5), 2);
    }
}
