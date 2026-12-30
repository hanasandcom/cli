use crate::printable;
use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    cell::RefCell,
    io::{self, IsTerminal, Write},
    time::Instant,
};
use unicode_width::UnicodeWidthStr;

pub(crate) fn paint(code: &str, text: &str) -> String {
    if !crate::productivity::color()
        || std::env::var_os("NO_COLOR").is_some()
        || !io::stdout().is_terminal()
    {
        text.into()
    } else {
        format!("\x1b[{code}m{text}\x1b[0m")
    }
}
fn syntax(mut s: &str) -> String {
    let mut out = String::new();
    while let Some(c) = s.chars().next() {
        if s.starts_with("//") || c == '#' {
            out += &paint("90", s);
            break;
        }
        let (n, color) = if c == '"' || c == '\'' {
            let mut escaped = false;
            let mut n = s.len();
            for (i, k) in s.char_indices().skip(1) {
                if !escaped && k == c {
                    n = i + 1;
                    break;
                }
                escaped = !escaped && k == '\\';
            }
            (n, "32")
        } else if c.is_alphanumeric() || c == '_' {
            let n = s
                .find(|v: char| !v.is_alphanumeric() && v != '_')
                .unwrap_or(s.len());
            let color = match &s[..n] {
                "let" | "mut" | "fn" | "impl" | "struct" | "pub" | "use" | "def" | "import"
                | "from" | "const" | "var" | "function" | "if" | "else" | "for" | "while"
                | "in" | "class" | "return" | "async" | "await" | "true" | "false" | "null"
                | "match" | "export" => "35",
                _ if c.is_numeric() => "33",
                _ if s[n..].starts_with('(') => "36",
                _ => "",
            };
            (n, color)
        } else {
            (c.len_utf8(), "")
        };
        if color.is_empty() {
            out += &s[..n]
        } else {
            out += &paint(color, &s[..n])
        }
        s = &s[n..];
    }
    out
}
pub(crate) fn line(s: &str, code: bool) -> String {
    if let Some(lang) = s.trim_start().strip_prefix("```") {
        return paint("90", &format!("─ {}", lang.trim()));
    }
    if code {
        return syntax(s);
    }
    let title = s.trim_start_matches('#');
    if title.len() != s.len() && title.starts_with(' ') {
        return paint("1;36", title.trim_start());
    }
    let mut out = String::new();
    let mut rest = s;
    if let Some(v) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
        out += "• ";
        rest = v
    }
    while !rest.is_empty() {
        let (tag, color) = if rest.starts_with("**") {
            ("**", "1")
        } else if rest.starts_with('`') {
            ("`", "36")
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        let tail = &rest[tag.len()..];
        if let Some((v, r)) = tail.split_once(tag) {
            out += &paint(color, v);
            rest = r
        } else {
            out += tag;
            rest = tail
        }
    }
    out
}
pub fn markdown(text: &str) {
    let mut code = false;
    for row in printable(text).lines() {
        println!("{}", line(row, code));
        if row.trim_start().starts_with("```") {
            code = !code
        }
    }
}
#[derive(Default)]
pub struct Renderer {
    pub measured: Option<f64>,
    pending: String,
    code: bool,
    rows: usize,
    chars: usize,
    first: Option<Instant>,
}
impl Renderer {
    pub fn push(&mut self, text: &str, start: Instant) {
        self.first.get_or_insert_with(Instant::now);
        self.chars += text.chars().count();
        let width = crossterm::terminal::size()
            .map(|s| s.0 as usize)
            .unwrap_or(80)
            .max(2);
        if self.rows > 0 {
            print!("\x1b[{}A", self.rows)
        }
        print!("\r\x1b[J");
        self.rows = 0;
        for piece in printable(text).replace('\t', "    ").split_inclusive('\n') {
            self.pending.push_str(piece.trim_end_matches('\n'));
            if piece.ends_with('\n') || self.pending.len() > 2048 {
                print!("{}\r\n", line(&self.pending, self.code));
                if self.pending.trim_start().starts_with("```") {
                    self.code = !self.code
                }
                self.pending.clear();
            }
        }
        let rendered = line(&self.pending, self.code);
        let plain = strip_ansi(&rendered);
        let count = self.chars.div_ceil(4);
        let rate = count as f64 / self.first.unwrap().elapsed().as_secs_f64().max(0.25);
        let speed = self
            .measured
            .map_or_else(|| format!("~{rate:.0}"), |v| format!("{v:.0}"));
        let status = format!("({speed} tok/s | {:.1}s)", start.elapsed().as_secs_f64());
        print!("{rendered}  {}", paint("90", &status));
        self.rows = plain
            .width()
            .saturating_add(2 + status.width())
            .saturating_sub(1)
            / width
            + 1;
    }
}
fn strip_ansi(s: &str) -> String {
    let mut skip = false;
    s.chars()
        .filter(|c| {
            if *c == '\x1b' {
                skip = true
            }
            if skip {
                if *c == 'm' {
                    skip = false
                }
                false
            } else {
                true
            }
        })
        .collect()
}
thread_local! {static LOG:RefCell<std::collections::VecDeque<String>>=RefCell::default();}
fn record(s: String) {
    LOG.with_borrow_mut(|log| {
        if log.len() == 20 {
            log.pop_front();
        }
        log.push_back(s)
    })
}
pub fn diff(old: Option<&str>, new: Option<&str>) {
    let mut rows = Vec::new();
    if let (Some(a), Some(b)) = (old, new) {
        let x = a.split_inclusive('\n').collect::<Vec<_>>();
        let y = b.split_inclusive('\n').collect::<Vec<_>>();
        let start = x.iter().zip(&y).take_while(|(a, b)| a == b).count();
        let tail = x[start..]
            .iter()
            .rev()
            .zip(y[start..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let x = &x[start..x.len() - tail];
        let y = &y[start..y.len() - tail];
        let mut count = 0;
        for i in 0..x.len().max(y.len()) {
            if x.get(i) == y.get(i) {
                continue;
            }
            if count >= 1000 {
                rows.push("…".into());
                break;
            }
            count += 1;
            let a = x.get(i).copied().unwrap_or("");
            let b = y.get(i).copied().unwrap_or("");
            let left = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
            let right = a
                .chars()
                .rev()
                .zip(b.chars().rev())
                .take(a.chars().count().min(b.chars().count()) - left)
                .take_while(|(a, b)| a == b)
                .count();
            for (s, sign, col, bold) in [(a, "-", "31", "1;31"), (b, "+", "32", "1;32")] {
                if s.is_empty() {
                    continue;
                }
                let l = s.chars().take(left).map(char::len_utf8).sum::<usize>();
                let r = s.len()
                    - s.chars()
                        .rev()
                        .take(right)
                        .map(char::len_utf8)
                        .sum::<usize>();
                let part = |s: &str| printable(s.trim_end_matches('\n'));
                rows.push(format!(
                    "{}{}{}{}",
                    paint(col, &format!("{:>4} {sign} ", start + i + 1)),
                    paint(col, &part(&s[..l])),
                    paint(bold, &part(&s[l..r])),
                    paint(col, &part(&s[r..]))
                ));
            }
        }
        if !rows.is_empty() {
            println!(
                "{}",
                paint(
                    "90",
                    &format!("  L{} · +{} −{}", start + 1, y.len(), x.len())
                )
            );
            compact(rows.join("\n"))
        }
        return;
    }
    for (side, sign, color) in [(old, "-", "31"), (new, "+", "32")] {
        if let Some(text) = side {
            for row in text.split_terminator('\n').take(2000) {
                let row = printable(row);
                rows.push(paint(color, &format!("{sign} {row}")))
            }
        }
    }
    if !rows.is_empty() {
        compact(rows.join("\n"))
    }
}
fn compact(text: String) {
    let width = crate::ui::width().saturating_sub(1).max(1);
    for row in text.lines().take(4) {
        let plain = strip_ansi(row);
        if unicode_width::UnicodeWidthStr::width(plain.as_str()) > width {
            println!("{}", crate::nav::clip(&plain, width))
        } else {
            println!("{row}")
        }
    }
    if text.lines().count() > 4 {
        println!(
            "{}",
            paint(
                "90",
                &format!("+{} lines  /output", text.lines().count() - 4)
            )
        )
    }
    record(text)
}
pub fn completed(text: &str) {
    let safe = printable(text);
    if safe.lines().count() > 2 {
        let first = safe.lines().next().unwrap_or("");
        println!(
            "{}  {}",
            crate::nav::clip(first, 64),
            paint("90", "/output")
        );
        record(safe)
    } else {
        compact(safe)
    }
}
pub fn result(text: &str) {
    compact(printable(text))
}
pub fn entry(n: usize) -> anyhow::Result<()> {
    let row = LOG
        .with_borrow(|items| items.iter().rev().nth(n.wrapping_sub(1)).cloned())
        .ok_or_else(|| anyhow::anyhow!("No output {n}"))?;
    panel(&row)
}
pub fn output() -> anyhow::Result<()> {
    let text = LOG.with_borrow(|log| log.iter().cloned().collect::<Vec<_>>().join("\n────────\n"));
    panel(&text)
}
pub fn panel(text: &str) -> anyhow::Result<()> {
    if text.is_empty() {
        println!("No tool output yet.");
        return Ok(());
    }
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
            let _ = terminal::disable_raw_mode();
        }
    }
    terminal::enable_raw_mode()?;
    let _restore = Restore;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut rows = Vec::new();
    let mut width = 0;
    let mut pos = 0usize;
    loop {
        let (w, h) = terminal::size()?;
        if w.max(3) != width {
            width = w.max(3);
            rows.clear();
            for row in text.lines() {
                let plain = strip_ansi(row).replace('\t', "    ");
                if plain.width() < width as usize && !row.contains('\t') {
                    rows.push(row.to_string());
                    continue;
                }
                let mut part = String::new();
                let mut cells = 0;
                for ch in plain.chars() {
                    let n = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                    if cells + n >= width as usize {
                        rows.push(std::mem::take(&mut part));
                        cells = 0;
                    }
                    cells += n;
                    part.push(ch);
                }
                rows.push(part);
            }
        }
        let page = (h as usize).saturating_sub(2).max(1);
        pos = pos.min(rows.len().saturating_sub(page));
        print!("\x1b[H\x1b[2J");
        for row in rows.iter().skip(pos).take(page) {
            print!("{row}\r\n");
        }
        print!("↑↓ scroll · Esc collapse  {}/{}", pos + 1, rows.len());
        io::stdout().flush()?;
        if let Event::Key(k) = event::read()? {
            if k.kind == KeyEventKind::Release {
                continue;
            }
            match k.code {
                KeyCode::Up => pos = pos.saturating_sub(1),
                KeyCode::Down => pos += 1,
                KeyCode::PageUp => pos = pos.saturating_sub(page),
                KeyCode::PageDown => pos += page,
                KeyCode::Home => pos = 0,
                KeyCode::End => pos = rows.len(),
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q' | 'c') => break,
                _ => {}
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renders() {
        assert_eq!(strip_ansi(&line("- **Hi** `ok`", false)), "• Hi ok");
        assert_eq!(strip_ansi(&syntax("let κόσμος = 12;")), "let κόσμος = 12;")
    }
}
