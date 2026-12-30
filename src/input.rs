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
use std::time::{Duration, Instant};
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
    restored: bool,
    live: Option<Live>,
    picker: Option<Box<Line>>,
    history_draft: Option<(String, bool)>,
}

struct Live {
    editor: crate::drafts::Editor,
    status: String,
    next_poll: Instant,
    next_notice: Instant,
}

const TICK: Duration = Duration::from_millis(150);
const NOTICE_INTERVAL: Duration = Duration::from_secs(2);

impl Drop for Line {
    fn drop(&mut self) {
        self.flush(false);
    }
}

impl Line {
    fn chat(account: &str) -> Self {
        let mut line = Self::default();
        line.insert(&crate::productivity::draft());
        let editor = crate::drafts::Editor::new(account, &line.value());
        let now = Instant::now();
        line.live = Some(Live {
            editor,
            status: String::new(),
            next_poll: now,
            next_notice: now + NOTICE_INTERVAL,
        });
        line.poll();
        line
    }

    fn value(&self) -> String {
        self.text.iter().collect()
    }

    fn clear(&mut self) {
        self.text.clear();
        self.restored = false;
        self.cursor = 0;
        self.selected = 0;
    }

    fn flush(&mut self, submitted: bool) {
        if let Some(mut live) = self.live.take() {
            // Scrolling history must never publish previous prompts as drafts.
            if let Some((saved, _)) = self.history_draft.take() {
                live.editor.flush(&saved, false);
            } else {
                live.editor.flush(&self.value(), submitted);
            }
        }
    }

    fn poll(&mut self) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        let now = Instant::now();
        if now < live.next_poll || self.history_draft.is_some() {
            return false;
        }
        if !live.editor.enabled() {
            live.status = live.editor.status();
            return false;
        }
        live.next_poll = now + TICK;
        let next = live.editor.poll(&self.text.iter().collect::<String>());
        let status = live.editor.status();
        let changed = live.status != status;
        live.status = status;
        next.is_some_and(|text| self.apply_remote(&text)) || changed
    }

    fn notices_due(&mut self) -> bool {
        let Some(live) = &mut self.live else {
            return false;
        };
        let now = Instant::now();
        if now < live.next_notice {
            return false;
        }
        live.next_notice = now + NOTICE_INTERVAL;
        true
    }

    fn apply_remote(&mut self, text: &str) -> bool {
        self.restored = !text.is_empty();
        let mut updated = Self::default();
        updated.insert(text);
        if self.text == updated.text {
            return false;
        }
        // Anchor the caret to unchanged text, even across multibyte edits.
        let prefix = self
            .text
            .iter()
            .zip(&updated.text)
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = self.text[prefix..]
            .iter()
            .rev()
            .zip(updated.text[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        if self.cursor >= prefix {
            self.cursor = updated.text.len() - suffix.min(self.text.len() - self.cursor);
        }
        std::mem::swap(&mut self.text, &mut updated.text);
        self.selected = 0;
        true
    }

    // A shared slash must never become the first local palette command on Enter.
    fn palette(&self) -> bool {
        !self.restored && self.picker.is_none() && self.text.first() == Some(&'/')
    }

    fn sync_enabled(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.editor.enabled())
    }

    fn local_draft(&self) -> bool {
        !self.restored
            && self.picker.is_none()
            && self.history_draft.is_none()
            && (3..=2048).contains(&self.text.len())
            && !self.palette()
    }

    fn wait(&self) -> Duration {
        if self.sync_enabled() {
            TICK
        } else {
            NOTICE_INTERVAL
        }
    }

    fn status(&self) -> &str {
        if self.picker.is_some() {
            "Enter upload file   Esc cancel"
        } else if self.history_draft.is_some() {
            "Browsing history"
        } else {
            self.live.as_ref().map_or("", |live| live.status.as_str())
        }
    }

    fn attachment_event(&mut self, event: &Event) -> bool {
        if !self.sync_enabled() {
            return false;
        }
        if let Some(path) = &mut self.picker {
            match event {
                Event::Key(k) if k.kind == KeyEventKind::Release => {}
                Event::Key(k) if cancel_key(*k) => self.picker = None,
                Event::Key(k) if k.code == KeyCode::Enter => {
                    let value = path.value();
                    if !value.trim().is_empty() {
                        let live = self.live.as_mut().unwrap();
                        live.editor.add_file(value.trim());
                        live.status = live.editor.status();
                        self.picker = None;
                    }
                }
                Event::Key(k) => path.edit(*k),
                Event::Paste(s) if !s.chars().any(char::is_control) => path.insert(s),
                _ => {}
            }
            return true;
        }
        if matches!(event, Event::Key(k) if k.kind == KeyEventKind::Press && k.modifiers == KeyModifiers::CONTROL && matches!(k.code, KeyCode::Char('g' | 'G')))
            && self.history_draft.is_none()
        {
            self.picker = Some(Box::default());
            return true;
        }
        false
    }

    fn paste(&mut self, text: &str) {
        if let Some(next) = crate::productivity::combine_drop(&self.value(), text) {
            self.clear();
            self.insert(&next);
        } else {
            self.insert(text);
        }
    }

    fn clipboard(&mut self) {
        let next = crate::productivity::with_clipboard(&self.value());
        self.clear();
        self.insert(&next);
    }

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
        if self.text.is_empty() {
            self.restored = false;
        }
    }

    fn layout(&self, prompt: &str, width: usize) -> (Vec<String>, usize, usize) {
        if let Some(path) = &self.picker {
            return path.layout("Local file › ", width);
        }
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
        if palette && !self.status().is_empty() && visible.len() < height {
            let status =
                crate::nav::clip(self.status(), if cols < 2 { 79 } else { cols as usize - 1 });
            write!(out, "\r\n{}", crate::display::paint("90", &status))?;
            extra += 1;
        }
        if palette && self.palette() {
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
    read_prompt(prompt, None)
}
#[path = "screen.rs"]
pub mod screen;
pub fn chat(account: &str) -> Result<String> {
    read_prompt(&crate::remote::prompt(), Some(account))
}
fn read_prompt(prompt: &str, account: Option<&str>) -> Result<String> {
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
    let recall = account.is_some();
    let mut at = PAST.with_borrow(Vec::len);
    let mut line = account.map(Line::chat).unwrap_or_default();
    let mut row = line.render(prompt, 0, recall)?;
    let mut typing = false;
    loop {
        if let Some(account) = account {
            if !event::poll(if typing { TICK } else { line.wait() })? {
                let changed = line.poll();
                if std::mem::take(&mut typing) && line.local_draft() && !crate::remote::active() {
                    crate::project::prepare_paths(&line.value());
                }
                let mut messages = Vec::new();
                if line.notices_due() {
                    messages = crate::dev::notices();
                    if !account.is_empty() {
                        messages.extend(crate::tasks::notices(account));
                    }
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
                } else if changed {
                    row = line.render(prompt, row, recall)?;
                }
                continue;
            }
        }
        let event = event::read()?;
        if line.attachment_event(&event) {
            row = line.render(prompt, row, recall)?;
            continue;
        }
        let opts = if recall && line.palette() {
            crate::ui::commands(&line.text.iter().collect::<String>())
        } else {
            vec![]
        };
        match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => {}
            Event::Key(key) if !opts.is_empty() && key.code == KeyCode::Esc => line.clear(),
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
                line.clear();
                line.insert(&value);
                if key.code == KeyCode::Enter && !value.ends_with(' ') {
                    break;
                }
            }
            Event::Key(key) if recall && crate::productivity::shortcut(key).is_some() => {
                let cmd = crate::productivity::shortcut(key).unwrap();
                if cmd == "paste" {
                    line.clipboard();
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
                line.flush(false);
                line.clear();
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
                        line.history_draft = Some((line.value(), line.restored))
                    }
                    at = if key.code == KeyCode::Up {
                        at.saturating_sub(1)
                    } else {
                        (at + 1).min(items.len())
                    };
                    line.clear();
                    if let Some(item) = items.get(at) {
                        line.insert(item);
                    } else if let Some((saved, restored)) = line.history_draft.take() {
                        line.insert(&saved);
                        line.restored = restored;
                    }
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
            Event::Paste(text) if recall => line.paste(&text),
            Event::Paste(text) => line.insert(&text),
            Event::Resize(..) => {}
            _ => {}
        }
        typing = recall && line.local_draft();
        // Batch ordinary key bursts on terminals without bracketed paste.
        if !event::poll(Duration::ZERO)? {
            line.poll();
            row = line.render(prompt, row, recall)?;
        }
    }
    line.cursor = line.text.len();
    line.render(prompt, row, false)?;
    io::stdout().write_all(b"\r\n")?;
    let answer = line.text.iter().collect::<String>().trim().to_owned();
    line.flush(!answer.is_empty());
    // Remote confirmation runs after this function. Never make unconfirmed
    // contents available to the ordinary local history shortcut.
    if recall && !line.restored && !answer.is_empty() {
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
    fn live_updates_preserve_multiline_cursor_and_normalize_controls() {
        let mut line = Line::default();
        line.insert("a猫z");
        line.edit(KeyCode::Left.into());
        assert!(line.apply_remote("ø\r\na猫z"));
        assert_eq!(line.layout("› ", 10).1, 1);
        line.insert("!");
        assert_eq!(line.value(), "ø\na猫!z");
        assert!(!line.apply_remote("ø\na猫!z"));
        assert!(line.apply_remote("\x1b[2J"));
        assert!(!line.value().contains('\x1b'));
        assert!(line.apply_remote(""));
        assert_eq!(line.cursor, 0);
    }

    #[test]
    fn only_local_draft_text_is_eligible_for_path_ranking() {
        let mut line = Line::default();
        line.insert("which module?");
        assert!(line.local_draft());
        line.history_draft = Some((String::new(), false));
        assert!(!line.local_draft());
        line.history_draft = None;
        line.picker = Some(Box::default());
        assert!(!line.local_draft());
        line.picker = None;
        line.apply_remote("remote");
        assert!(!line.local_draft());
        line.clear();
        line.insert("/login");
        assert!(!line.local_draft());
    }

    #[test]
    fn shared_commands_do_not_auto_complete() {
        let mut line = Line::default();
        line.apply_remote("/");
        assert!(!line.palette());
        line.clear();
        line.insert("/");
        assert!(line.palette());
    }

    #[test]
    fn live_updates_leave_local_path_private() {
        let mut line = Line::default();
        line.insert("prompt");
        let mut path = Line::default();
        path.insert("private.txt");
        line.picker = Some(Box::new(path));
        assert_eq!(line.value(), "prompt");
        line.apply_remote("updated");
        assert_eq!(line.layout("", 80).0, ["Local file › private.txt"]);
        line.picker = None;
        assert_eq!(line.value(), "updated");
    }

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
