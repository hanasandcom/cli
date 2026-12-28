use crate::{display::paint, printable};
use serde_json::Value;
use std::cell::RefCell;
use unicode_width::UnicodeWidthStr;

type Row = [String; 6];
#[derive(Default)]
struct Table {
    rows: Vec<Row>,
    next: usize,
}
thread_local! {static LAST: RefCell<Table>=RefCell::default();}

fn field(row: &Value, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|k| match &row[*k] {
            Value::String(s) if !s.trim().is_empty() => Some(
                printable(s)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}
fn parse(v: &Value) -> Row {
    let mut os = field(v, &["os", "config_image_os", "operatingSystem"]);
    let ver = field(v, &["config_image_version"]);
    if !os.is_empty() && !os.contains(&ver) {
        os += &format!(" {ver}")
    }
    let mut kind = field(v, &["type"]);
    if kind.is_empty() && v.get("hostname").is_some() {
        kind = "host".into()
    }
    [
        field(v, &["name", "id", "hostname"]),
        field(v, &["state", "status"]).to_ascii_lowercase(),
        os,
        field(v, &["cpu", "limits_cpu"]),
        field(v, &["memory", "limits_memory"]),
        if kind == "virtual-machine" {
            "vm".into()
        } else {
            kind
        },
    ]
}
fn fit(s: &str, w: usize, right: bool) -> String {
    let mut text = if s.is_empty() { "—" } else { s }.to_owned();
    if text.width() > w {
        let mut n = 0;
        for g in unicode_width_prefix(&text) {
            if g.width() >= w {
                break;
            }
            n = g.len()
        }
        text.truncate(n);
        text.push('…');
    }
    let pad = " ".repeat(w.saturating_sub(text.width()));
    if right {
        pad + &text
    } else {
        text + &pad
    }
}
fn unicode_width_prefix(s: &str) -> impl Iterator<Item = &str> {
    s.char_indices().map(|(i, c)| &s[..i + c.len_utf8()])
}
fn status(s: &str) -> (&'static str, &'static str) {
    match s {
        "running" | "online" | "active" | "ready" => ("●", "32"),
        "stopped" | "offline" => ("○", "90"),
        "error" | "failed" => ("×", "31"),
        "unknown" | "" => ("·", "90"),
        _ => ("◐", "33"),
    }
}
impl Table {
    fn new(values: &[Value]) -> Self {
        let mut rows = values
            .iter()
            .map(parse)
            .filter(|r| r.iter().any(|s| !s.is_empty()))
            .collect::<Vec<_>>();
        rows.sort_by_key(|r| match status(&r[1]).1 {
            "32" => 0,
            "31" => 1,
            "33" => 2,
            _ => 3,
        });
        Self { rows, next: 0 }
    }
    fn render(&mut self, width: usize, height: usize, all: bool) -> String {
        if self.rows.is_empty() {
            return "No results.\n".into();
        }
        if all || self.next >= self.rows.len() {
            self.next = 0
        }
        let start = self.next;
        self.next = if all {
            self.rows.len()
        } else {
            self.rows
                .len()
                .min(start + height.saturating_sub(11).clamp(4, 12))
        };
        let end = self.next;
        let kind = &self.rows[0][5];
        let same = self.rows.iter().all(|r| &r[5] == kind);
        let title = match (same, kind.as_str()) {
            (true, "vm") => "VM",
            (true, "host") => "HOST",
            _ => "NAME",
        };
        let headers = [title, "STATUS", "OS", "CPU", "RAM", "TYPE"];
        let mut cols = vec![0];
        for i in [5, 1, 2, 3, 4] {
            if (i != 5 || !same) && self.rows.iter().any(|r| !r[i].is_empty()) {
                cols.push(i)
            }
        }
        let max = [44, 15, if title == "HOST" { 48 } else { 21 }, 19, 12, 10];
        let mut sizes = [0; 6];
        for &i in &cols {
            sizes[i] = self
                .rows
                .iter()
                .map(|r| r[i].width() + if i == 1 { 2 } else { 0 })
                .max()
                .unwrap_or(0)
                .max(headers[i].len())
                .min(max[i]);
        }
        let width = width.saturating_sub(1);
        let total = |cols: &[usize], sizes: &[usize; 6]| {
            cols.iter().map(|i| sizes[*i]).sum::<usize>() + 2 * (cols.len() - 1)
        };
        let preferred = sizes[0];
        let mut hidden = false;
        for i in [0, 2, 3, 5, 4, 1] {
            let excess = total(&cols, &sizes).saturating_sub(width);
            if excess == 0 {
                break;
            }
            if i == 0 {
                sizes[0] = sizes[0].saturating_sub(excess).max(sizes[0].min(17))
            } else if cols.contains(&i) {
                cols.retain(|c| *c != i);
                hidden = true;
            }
        }
        sizes[0] = (sizes[0] + width.saturating_sub(total(&cols, &sizes)))
            .min(preferred)
            .min(width.max(1));
        let narrow = width < 24;
        let cells = |r: Option<&Row>| {
            cols.iter()
                .map(|&i| match r {
                    None => fit(headers[i], sizes[i], i == 3 || i == 4),
                    Some(row) if i == 1 => {
                        let (dot, color) = status(&row[1]);
                        paint(
                            color,
                            &fit(
                                &format!("{dot} {}", if row[1].is_empty() { "—" } else { &row[1] }),
                                sizes[i],
                                false,
                            ),
                        )
                    }
                    Some(row) => fit(&row[i], sizes[i], i == 3 || i == 4),
                })
                .collect::<Vec<_>>()
                .join("  ")
        };
        let mut out = format!(
            "\n{}\n{}\n",
            paint("1;36", cells(None).trim_end()),
            paint("90", &"─".repeat(total(&cols, &sizes)))
        );
        let mut clipped = false;
        for r in &self.rows[start..end] {
            let cut = hidden
                || cols
                    .iter()
                    .any(|&i| r[i].width() + if i == 1 { 2 } else { 0 } > sizes[i]);
            clipped |= cut;
            if (all && cut) || narrow {
                out += &format!("{}\n", paint("1", &r[0]));
                for i in [5, 1, 2, 3, 4] {
                    if !r[i].is_empty() && (i != 5 || !same) {
                        out += &format!("  {}  {}\n", headers[i], r[i])
                    }
                }
            } else {
                out += cells(Some(r)).trim_end();
                out.push('\n');
            }
        }
        if !all && (start > 0 || end < self.rows.len() || clipped) {
            let mut footer = format!("{}–{} of {}", start + 1, end, self.rows.len());
            if end < self.rows.len() {
                footer += "   /more"
            }
            footer += "   /all";
            out += &format!("{}\n", paint("90", &footer));
        }
        out.push('\n');
        out
    }
}
pub fn show(rows: &[Value]) {
    LAST.with_borrow_mut(|t| *t = Table::new(rows));
    page(false)
}
pub fn available() -> bool {
    LAST.with_borrow(|t| !t.rows.is_empty())
}
pub fn clear() {
    LAST.with_borrow_mut(|t| *t = Table::default());
}
pub fn page(all: bool) {
    let (w, h) = crossterm::terminal::size().unwrap_or((80, 24));
    LAST.with_borrow_mut(|t| {
        print!(
            "{}",
            t.render(
                if w == 0 { 80 } else { w.into() },
                if h == 0 { 24 } else { h.into() },
                all
            )
        )
    })
}
pub fn browse(title: &str, rows: &[Value]) -> anyhow::Result<()> {
    if rows.is_empty() || !crate::nav::interactive() {
        show(rows);
        return Ok(());
    }
    let t = Table::new(rows);
    let labels = t
        .rows
        .iter()
        .map(|r| {
            format!(
                "{} {:<11} {:<30} {}  {}  {}",
                status(&r[1]).0,
                r[1],
                r[0],
                r[2],
                r[3],
                r[4]
            )
        })
        .collect::<Vec<_>>();
    let choice = crate::nav::pick(title, &labels, false)?;
    if let crate::nav::Pick::Index(i) = choice {
        let mut detail = Table {
            rows: vec![t.rows[i].clone()],
            next: 0,
        };
        let w = crossterm::terminal::size()?.0;
        print!(
            "{}",
            detail.render(if w < 10 { 80 } else { w.into() }, 24, true)
        );
    }
    LAST.with_borrow_mut(|last| *last = t);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn inventory_pages() {
        let mut values=(0..59).map(|i|json!({"type":"vm","name":format!("node-{i}"),"state":"stopped","os":"Ubuntu 24.04","cpu":1,"memory":"2GiB"})).collect::<Vec<_>>();
        values.push(json!({"name":"build-runner","type":"vm","state":"running","cpu":"32-47,80-95","memory":"128GiB"}));
        let mut t = Table::new(&values);
        let page = t.render(86, 40, false);
        assert!(page.contains("1–12 of 60") && page.contains("128GiB"));
        assert!(page.find("build-runner") < page.find("node-0"));
        assert!(t.render(86, 40, false).contains("13–24"));
        let all = t.render(86, 40, true);
        assert_eq!(all.matches("node-").count(), 59);
    }
    #[test]
    fn compact() {
        let v =
            json!({"name":"長い名前".repeat(12),"state":"unknown","cpu":2,"os":"\u{1b}[2JLinux"});
        let mut t = Table::new(&[v]);
        let text = t.render(40, 15, false);
        assert!(text.contains('…') && !text.contains('\x1b'));
        assert!(text.lines().all(|s| s.width() < 40));
        assert!(t.render(40, 15, true).contains("Linux"))
    }
}
