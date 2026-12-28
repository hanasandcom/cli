use anyhow::{bail, ensure, Result};
use crossterm::{
    cursor::{MoveToColumn, MoveUp},
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute, queue,
    terminal::{self, Clear, ClearType},
};
use std::io::{self, IsTerminal, Write};
use unicode_width::UnicodeWidthChar;

pub fn cancel_key(key: KeyEvent) -> bool {
    key.kind != KeyEventKind::Release
        && (key.code == KeyCode::Esc
            || (matches!(key.code, KeyCode::Char('c' | 'C'))
                && key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER)))
}

// Avoid capability and cursor queries. Their replies can race with user input
// and a plain PTY may never send a reply.
struct Terminal {
    restore_raw: bool,
    enhanced: bool,
}

impl Terminal {
    fn enter() -> io::Result<Self> {
        let restore_raw = !terminal::is_raw_mode_enabled()?;
        if restore_raw {
            terminal::enable_raw_mode()?;
        }
        let mut guard = Self {
            restore_raw,
            enhanced: false,
        };
        if cfg!(unix) {
            execute!(io::stdout(), EnableBracketedPaste)?;
            if matches!(
                std::env::var("TERM").as_deref(),
                Ok("xterm-kitty" | "xterm-ghostty")
            ) || matches!(
                std::env::var("TERM_PROGRAM").as_deref(),
                Ok("WezTerm" | "ghostty")
            ) {
                guard.enhanced = true;
                execute!(
                    io::stdout(),
                    PushKeyboardEnhancementFlags(
                        KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    )
                )?;
            }
        }
        Ok(guard)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if self.enhanced {
            let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
        }
        if cfg!(unix) {
            let _ = execute!(io::stdout(), DisableBracketedPaste);
        }
        if self.restore_raw {
            let _ = terminal::disable_raw_mode();
        }
    }
}

thread_local! {static PAST:std::cell::RefCell<Vec<String>>=const{std::cell::RefCell::new(Vec::new())};}
#[derive(Default)]
struct Line {
    text: Vec<char>,
    cursor: usize,
    selected: usize,
}

impl Line {
    fn insert(&mut self, text: &str) {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let clean = crate::printable(&normalized).replace('\t', "    ");
        self.text.splice(self.cursor..self.cursor, clean.chars());
        self.cursor += clean.chars().count();
    }

    fn edit(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.text.len()),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::Backspace if self.cursor > 0 => {
                self.cursor -= 1;
                self.text.remove(self.cursor);
            }
            KeyCode::Delete if self.cursor < self.text.len() => {
                self.text.remove(self.cursor);
            }
            KeyCode::Char('a') if control => self.cursor = 0,
            KeyCode::Char('e') if control => self.cursor = self.text.len(),
            KeyCode::Char('u') if control => {
                self.text.drain(..self.cursor);
                self.cursor = 0;
            }
            KeyCode::Char(c)
                if !c.is_control()
                    && !key.modifiers.contains(KeyModifiers::SUPER)
                    && (!control || key.modifiers.contains(KeyModifiers::ALT)) =>
            {
                self.text.insert(self.cursor, c);
                self.cursor += 1;
            }
            _ => {}
        }
    }

    fn layout(&self, prompt: &str, width: usize) -> (Vec<String>, usize, usize) {
        let mut rows = vec![String::new()];
        let mut column = 0;
        let mut caret = (0, 0);
        let index = prompt.chars().count() + self.cursor;
        for (i, c) in prompt.chars().chain(self.text.iter().copied()).enumerate() {
            let cells = c.width().unwrap_or(0);
            if cells > 0 && column + cells > width {
                rows.push(String::new());
                column = 0;
            }
            if i == index {
                caret = (rows.len() - 1, column.min(width - 1));
            }
            if c == '\n' {
                rows.push(String::new());
                column = 0;
            } else {
                rows.last_mut().unwrap().push(c);
                column += cells;
            }
        }
        if self.cursor == self.text.len() {
            if column >= width {
                rows.push(String::new());
                column = 0;
            }
            caret = (rows.len() - 1, column);
        }
        (rows, caret.0, caret.1)
    }

    fn render(&self, prompt: &str, previous: usize, palette: bool) -> io::Result<usize> {
        let (cols, lines) = terminal::size().unwrap_or((80, 24));
        let height = if lines == 0 { 24 } else { lines as usize };
        let (rows, row, column) = self.layout(prompt, if cols < 2 { 80 } else { cols as usize });
        let start = (row + 1).saturating_sub(height);
        let visible = &rows[start..rows.len().min(start + height)];
        let mut out = io::stdout().lock();
        if previous > 0 {
            queue!(out, MoveUp(previous as u16))?;
        }
        queue!(out, MoveToColumn(0), Clear(ClearType::FromCursorDown))?;
        write!(out, "{}", visible.join("\r\n"))?;
        let mut extra = 0;
        if palette && self.text.first() == Some(&'/') {
            let choices = crate::ui::commands(&self.text.iter().collect::<String>());
            let count = height.saturating_sub(visible.len() + 1).min(6);
            let pos = self.selected.min(choices.len().saturating_sub(1));
            let skip = (pos + 1).saturating_sub(count);
            for (i, item) in choices.iter().enumerate().skip(skip).take(count) {
                let width = if cols < 6 { 76 } else { cols as usize - 5 };
                let text = crate::nav::clip(item, width);
                let item = if i == pos {
                    crate::display::paint("1;36", &format!("❯ {text}"))
                } else {
                    crate::display::paint("90", &format!("  {text}"))
                };
                write!(out, "\r\n  {item}")?;
                extra += 1;
            }
        }
        let below = extra + visible.len() - 1 - (row - start);
        if below > 0 {
            queue!(out, MoveUp(below as u16))?;
        }
        execute!(out, MoveToColumn(column as u16))?;
        Ok(row - start)
    }
}

pub fn clear_screen() -> io::Result<()> {
    execute!(
        io::stdout(),
        Clear(ClearType::All),
        crossterm::cursor::MoveTo(0, 0)
    )
}
pub fn read_line(prompt: &str) -> Result<String> {
    read_prompt(prompt, "")
}
#[path = "screen.rs"]
pub mod screen;
pub fn chat(account: &str) -> Result<String> {
    read_prompt(&crate::remote::prompt(), account)
}
fn read_prompt(prompt: &str, account: &str) -> Result<String> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        print!("{prompt}");
        io::stdout().flush()?;
        let mut input = String::new();
        ensure!(io::stdin().read_line(&mut input)? > 0, "Input closed");
        return Ok(input.trim().to_owned());
    }
    let _guard = Terminal::enter()?;
    let prompt = if let Some((prefix, tail)) = prompt.rsplit_once('\n') {
        write!(io::stdout(), "{}\r\n", prefix.replace('\n', "\r\n"))?;
        tail
    } else {
        prompt
    };
    let recall = prompt.ends_with("› ");
    let mut at = PAST.with_borrow(Vec::len);
    let mut draft = String::new();
    let mut line = Line::default();
    if recall {
        line.insert(&crate::productivity::draft());
    }
    let mut row = line.render(prompt, 0, recall)?;
    loop {
        if recall && !event::poll(std::time::Duration::from_secs(2))? {
            let mut messages = crate::dev::notices();
            if !account.is_empty() {
                messages.extend(crate::tasks::notices(account));
            }
            if !messages.is_empty() {
                if row > 0 {
                    execute!(io::stdout(), MoveUp(row as u16))?;
                }
                execute!(
                    io::stdout(),
                    MoveToColumn(0),
                    Clear(ClearType::FromCursorDown)
                )?;
                for message in messages {
                    print!("{}\r\n", crate::display::paint("36", &message));
                }
                row = line.render(prompt, 0, recall)?;
            }
            continue;
        }
        let opts = if recall && line.text.first() == Some(&'/') {
            crate::ui::commands(&line.text.iter().collect::<String>())
        } else {
            vec![]
        };
        match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Release => {}
            Event::Key(key) if !opts.is_empty() && key.code == KeyCode::Esc => {
                line = Line::default()
            }
            Event::Key(key)
                if !opts.is_empty() && matches!(key.code, KeyCode::Down | KeyCode::Up) =>
            {
                line.selected = if key.code == KeyCode::Down {
                    (line.selected + 1) % opts.len()
                } else {
                    line.selected.checked_sub(1).unwrap_or(opts.len() - 1)
                };
            }
            Event::Key(key)
                if !opts.is_empty()
                    && (key.code == KeyCode::Tab
                        || (key.code == KeyCode::Enter
                            && (line.selected > 0 || line.text.len() == 1))) =>
            {
                let value = crate::ui::completion(opts[line.selected.min(opts.len() - 1)]);
                line = Line::default();
                line.insert(&value);
                if key.code == KeyCode::Enter && !value.ends_with(' ') {
                    break;
                }
            }
            Event::Key(key)
                if recall
                    && key.code == KeyCode::Char('v')
                    && key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
            {
                let before = line.text.iter().collect::<String>();
                line = Line::default();
                line.insert(&crate::productivity::with_clipboard(&before));
            }
            Event::Key(key) if recall && crate::productivity::shortcut(key).is_some() => {
                let cmd = crate::productivity::shortcut(key).unwrap();
                if cmd == "paste" {
                    let before = line.text.iter().collect::<String>();
                    line = Line::default();
                    line.insert(&crate::productivity::with_clipboard(&before));
                } else if line.text.is_empty() {
                    line.insert(&format!("/{cmd}"));
                    if cmd == "attach" {
                        line.insert(" ")
                    } else {
                        break;
                    }
                }
            }
            Event::Key(key) if cancel_key(key) => {
                crate::interrupt::cancel();
                line = Line::default();
                break;
            }
            Event::Key(key) if recall && key.code == KeyCode::Tab => {
                let before = line.text[..line.cursor].iter().collect::<String>();
                if let Some(new) = crate::nav::complete(&before)? {
                    line.text.drain(..line.cursor);
                    line.cursor = 0;
                    line.insert(&new);
                }
            }
            Event::Key(key) if recall && matches!(key.code, KeyCode::Up | KeyCode::Down) => {
                PAST.with_borrow(|items| {
                    if at == items.len() {
                        draft = line.text.iter().collect()
                    }
                    at = if key.code == KeyCode::Up {
                        at.saturating_sub(1)
                    } else {
                        (at + 1).min(items.len())
                    };
                    line = Line::default();
                    line.insert(items.get(at).unwrap_or(&draft));
                });
            }
            Event::Key(key)
                if recall
                    && key.code == KeyCode::Enter
                    && key
                        .modifiers
                        .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) =>
            {
                line.insert("\n")
            }
            Event::Key(key)
                if recall
                    && key.code == KeyCode::Char('j')
                    && key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                line.insert("\n")
            }
            Event::Key(key) if key.code == KeyCode::Enter => break,
            Event::Key(key)
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('d' | 'D')) =>
            {
                if line.text.is_empty() {
                    io::stdout().write_all(b"\r\n")?;
                    bail!("Input closed");
                }
                line.edit(KeyEvent::from(KeyCode::Delete));
            }
            Event::Key(key)
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('l' | 'L')) =>
            {
                clear_screen()?;
                row = 0;
            }
            Event::Key(key) => {
                line.selected = 0;
                line.edit(key)
            }
            Event::Paste(text) if recall => {
                let before = line.text.iter().collect::<String>();
                if let Some(next) = crate::productivity::combine_drop(&before, &text) {
                    line = Line::default();
                    line.insert(&next)
                } else {
                    line.insert(&text)
                }
            }
            Event::Paste(text) => line.insert(&text),
            Event::Resize(..) => {}
            _ => {}
        }
        // Batch ordinary key bursts on terminals without bracketed paste.
        if !event::poll(std::time::Duration::ZERO)? {
            row = line.render(prompt, row, recall)?;
        }
    }
    line.cursor = line.text.len();
    line.render(prompt, row, false)?;
    io::stdout().write_all(b"\r\n")?;
    let answer = line.text.iter().collect::<String>().trim().to_owned();
    if recall && !answer.is_empty() {
        PAST.with_borrow_mut(|items| {
            if items.last() != Some(&answer) {
                if items.len() >= 100 {
                    items.remove(0);
                }
                items.push(answer.clone());
            }
        });
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_shortcuts() {
        assert!(cancel_key(KeyCode::Esc.into()));
        for modifier in [KeyModifiers::SUPER, KeyModifiers::CONTROL] {
            let mut key = KeyEvent::new(KeyCode::Char('c'), modifier);
            assert!(cancel_key(key));
            key.kind = KeyEventKind::Release;
            assert!(!cancel_key(key));
        }
        assert!(!cancel_key(KeyCode::Char('c').into()));
    }

    #[test]
    fn edits_wrapped_and_pasted_input() {
        let mut line = Line::default();
        line.insert("a猫z");
        assert_eq!(
            line.layout("› ", 5),
            (vec!["› a猫".into(), "z".into()], 1, 1)
        );
        line.edit(KeyCode::Left.into());
        line.edit(KeyCode::Backspace.into());
        line.insert("ø\nx");
        assert_eq!(line.text.iter().collect::<String>(), "aø\nxz");
        assert_eq!(line.layout("› ", 5).2, 1);
    }
}
