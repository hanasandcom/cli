use crate::printable;
use anyhow::{ensure, Result};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    time::SystemTime,
};
const GUIDE: &str = include_str!("../README.md");
const DIM: usize = 128;
type Vector = [f32; DIM];
type Stamp = Vec<(String, u64, Option<SystemTime>)>;
#[derive(Default)]
struct Index {
    root: PathBuf,
    stamp: Stamp,
    chunks: Vec<Chunk>,
    terms: HashMap<String, (usize, Vector)>,
    limited: bool,
}
struct Chunk {
    file: String,
    line: usize,
    text: String,
    terms: BTreeSet<String>,
    vector: Vector,
}
thread_local! {static INDEX:RefCell<Option<Index>>=const{RefCell::new(None)};}
fn words(text: &str) -> BTreeSet<String> {
    let mut words = BTreeSet::new();
    for identifier in text.split(|c: char| !c.is_alphanumeric()) {
        if identifier.len() > 80 {
            continue;
        }
        let mut word = String::new();
        for ch in identifier.chars().chain(std::iter::once(' ')) {
            if ch == ' ' || ch.is_uppercase() && word.chars().last().is_some_and(char::is_lowercase)
            {
                if word.len() > 2
                    && !matches!(
                        word.as_str(),
                        "the"
                            | "and"
                            | "for"
                            | "let"
                            | "pub"
                            | "self"
                            | "use"
                            | "return"
                            | "function"
                            | "const"
                            | "this"
                            | "with"
                            | "from"
                            | "str"
                            | "string"
                            | "true"
                            | "false"
                    )
                {
                    let canonical = match word.as_str() {
                        "authentication" | "login" | "signin" | "authenticate" => "auth",
                        "remove" | "deletion" | "erase" => "delete",
                        "persist" | "saving" | "write" => "save",
                        "configuration" | "settings" | "preferences" => "config",
                        "diagnostic" | "errors" | "failed" | "failure" => "error",
                        "render" | "display" | "print" => "show",
                        "fetch" | "load" | "reading" => "read",
                        _ => &word,
                    };
                    words.insert(canonical.to_owned());
                }
                word.clear()
            }
            word.extend(ch.to_lowercase())
        }
        if words.len() >= 96 {
            break;
        }
    }
    words
}
fn normalize(v: &mut Vector) {
    let norm = v.iter().map(|n| n * n).sum::<f32>().sqrt();
    if norm > 0. {
        for n in v {
            *n /= norm
        }
    }
}
fn add(v: &mut Vector, d: &Vector, scale: f32) {
    for (x, y) in v.iter_mut().zip(d) {
        *x += y * scale
    }
}
// Random indexing. Each chunk contributes a sparse signed context to the terms it contains.
fn context(n: usize) -> [(usize, f32); 8] {
    let mut seed = (n as u64 + 1).wrapping_mul(0x9e3779b97f4a7c15);
    std::array::from_fn(|_| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (
            (seed as usize) % DIM,
            if seed & 256 != 0 { 1. } else { -1. },
        )
    })
}
impl Index {
    fn push(&mut self, file: &str, line: usize, text: String) {
        let terms = words(&text);
        self.insert(Chunk {
            file: file.into(),
            line,
            text,
            terms,
            vector: [0.; DIM],
        })
    }
    fn insert(&mut self, mut chunk: Chunk) {
        chunk.vector = [0.; DIM];
        let basis = context(self.chunks.len());
        for t in &chunk.terms {
            if self.terms.len() >= 32000 && !self.terms.contains_key(t) {
                continue;
            }
            let (count, v) = self.terms.entry(t.clone()).or_insert((0, [0.; DIM]));
            *count += 1;
            for (i, sign) in basis {
                v[i] += sign
            }
        }
        self.chunks.push(chunk)
    }
    fn finish(&mut self) {
        let total = self.chunks.len() as f32;
        for (count, v) in self.terms.values_mut() {
            normalize(v);
            let weight = ((total + 1.) / (*count as f32 + 1.)).ln() + 0.2;
            for n in v {
                *n *= weight
            }
        }
        for chunk in &mut self.chunks {
            for t in &chunk.terms {
                if let Some((_, v)) = self.terms.get(t) {
                    add(&mut chunk.vector, v, 1.)
                }
            }
            normalize(&mut chunk.vector);
        }
    }
    fn rank(&self, q: &str) -> String {
        self.results(q, false)
    }
    fn results(&self, q: &str, locations: bool) -> String {
        let tokens = words(q);
        let mut query = [0.; DIM];
        for t in &tokens {
            if let Some((_, v)) = self.terms.get(t) {
                add(&mut query, v, 1.)
            }
        }
        normalize(&mut query);
        let literal = q.to_lowercase();
        let mut ranked = Vec::new();
        for c in &self.chunks {
            let exact = c.text.to_lowercase().contains(&literal)
                || c.file.to_lowercase().contains(&literal);
            let hits = c.terms.intersection(&tokens).count();
            let cosine = query.iter().zip(c.vector).map(|(a, b)| a * b).sum::<f32>();
            if exact || hits > 0 || cosine > 0.42 {
                ranked.push((cosine + hits as f32 + if exact { 2. } else { 0. }, c));
            }
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut rows = Vec::new();
        for (_, c) in ranked.into_iter().take(12) {
            let (n, s) = c
                .text
                .lines()
                .enumerate()
                .filter(|(_, l)| !l.trim().is_empty())
                .max_by_key(|(i, l)| {
                    (
                        l.to_lowercase().contains(&literal),
                        words(l).intersection(&tokens).count(),
                        std::cmp::Reverse(*i),
                    )
                })
                .unwrap_or((0, ""));
            if locations {
                let mut row = format!("{}:{}", c.file, c.line + n);
                let line = s
                    .trim_start()
                    .trim_start_matches("pub ")
                    .trim_start_matches("async ");
                if [
                    "fn ",
                    "def ",
                    "class ",
                    "function ",
                    "struct ",
                    "interface ",
                ]
                .iter()
                .any(|v| line.starts_with(v))
                {
                    let name = line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .take(64)
                        .collect::<String>();
                    if !name.is_empty() {
                        row.push_str(&format!(" ({name})"))
                    }
                }
                if !rows.contains(&row) {
                    rows.push(row)
                }
                if rows.len() == 6 {
                    break;
                }
                continue;
            }
            rows.push(format!(
                "{}:{}  {}",
                c.file,
                c.line + n,
                s.trim().chars().take(160).collect::<String>()
            ));
        }
        if locations {
            return rows.join(", ");
        }
        if rows.is_empty() {
            rows.push("No matches.".into())
        }
        if self.limited {
            rows.push("Partial index.".into())
        }
        rows.join("\n")
    }
}
pub fn query(q: &str) -> Result<String> {
    lookup(q, false)
}
pub fn relevant(q: &str) -> String {
    if q.trim().len() < 4 || q == "--refresh" {
        return String::new();
    }
    let terms = q.chars().take(240).collect::<String>();
    lookup(&terms, true).unwrap_or_default()
}
fn lookup(q: &str, locations: bool) -> Result<String> {
    ensure!(!crate::remote::active(), "Switch to local first");
    let q = q.trim();
    ensure!(!q.is_empty() && q.len() <= 1000, "search QUERY");
    let root = std::env::current_dir()?.canonicalize()?;
    let session = crate::auth::session_path()?;
    let chats = crate::history::root()?;
    let mut stamp = Vec::new();
    if !locations {
        crate::latency::mark("search");
    }
    for file in crate::project::scan(&root) {
        let path = root.join(&file);
        let Ok(meta) = path.symlink_metadata() else {
            continue;
        };
        if !meta.is_file()
            || meta.len() > 1024 * 1024
            || crate::actions::check_target(&path, &session, &chats).is_err()
        {
            continue;
        }
        stamp.push((file, meta.len(), meta.modified().ok()))
    }
    if stamp.len() > 512 {
        let mut paths: Vec<_> = stamp.iter().map(|s| s.0.clone()).collect();
        prioritize(&mut paths, q);
        let ranks: HashMap<_, _> = paths.iter().enumerate().map(|(i, p)| (p, i)).collect();
        stamp.sort_by_key(|f| ranks[&f.0]);
    }
    INDEX.with_borrow_mut(|store| {
        if q == "--refresh"
            || store
                .as_ref()
                .is_none_or(|i| i.root != root || i.stamp != stamp)
        {
            let mut reuse: HashMap<String, Vec<Chunk>> = HashMap::new();
            if let Some(old) = store.take().filter(|i| q != "--refresh" && i.root == root) {
                let incomplete = old
                    .limited
                    .then(|| old.chunks.last().map(|c| c.file.clone()))
                    .flatten();
                let before = old
                    .stamp
                    .into_iter()
                    .map(|(path, size, time)| (path, (size, time)))
                    .collect::<HashMap<_, _>>();
                let unchanged = stamp
                    .iter()
                    .filter(|(f, n, t)| t.is_some() && before.get(f) == Some(&(*n, *t)))
                    .map(|(f, _, _)| f.as_str())
                    .collect::<BTreeSet<_>>();
                for c in old.chunks {
                    if incomplete.as_ref() != Some(&c.file) && unchanged.contains(c.file.as_str()) {
                        reuse.entry(c.file.clone()).or_default().push(c)
                    }
                }
            }
            let mut idx = Index {
                root,
                ..Index::default()
            };
            let mut total = 0;
            'files: for (file, size, _) in &stamp {
                total += size;
                if total > 32 * 1024 * 1024 {
                    idx.limited = true;
                    break;
                }
                if let Some(chunks) = reuse.remove(file) {
                    // The final indexed file may have been truncated by the chunk budget.
                    for c in chunks {
                        if idx.chunks.len() >= 4096 {
                            idx.limited = true;
                            break 'files;
                        }
                        idx.insert(c);
                    }
                    continue;
                }
                let Ok(text) = crate::actions::read_text(&idx.root.join(file)) else {
                    continue;
                };
                let mut lines = text.lines().enumerate().peekable();
                while let Some(&(n, _)) = lines.peek() {
                    if idx.chunks.len() >= 4096 {
                        idx.limited = true;
                        break 'files;
                    }
                    let chunk = lines
                        .by_ref()
                        .take(28)
                        .map(|(_, s)| s.chars().take(300).collect::<String>())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !chunk.trim().is_empty() {
                        idx.push(file, n + 1, chunk)
                    }
                }
            }
            idx.stamp = stamp;
            idx.finish();
            *store = Some(idx);
        }
        let index = store.as_ref().unwrap();
        Ok(if q == "--refresh" {
            format!("{} chunks", index.chunks.len())
        } else if locations {
            index.results(q, true)
        } else {
            index.rank(q)
        })
    })
}
fn docs(topic: &str) -> String {
    if topic.is_empty() {
        return GUIDE.to_string();
    }
    let q = topic.to_lowercase();
    let mut rows = Vec::new();
    let mut title = "";
    for s in GUIDE.split("\n\n") {
        if s.starts_with('#') {
            title = s
        }
        if s.to_lowercase().contains(&q) || title.to_lowercase().contains(&q) {
            rows.push(s)
        }
    }
    if rows.is_empty() {
        "No matching documentation.".into()
    } else {
        rows.join("\n\n")
    }
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let (op, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    match op {
        "docs" => {
            let text = printable(&docs(arg));
            if crate::nav::interactive() {
                crate::display::panel(&text)?
            } else {
                println!("{text}")
            }
        }
        "search" if prompt.starts_with('/') || arg.starts_with("code ") => {
            crate::display::result(&query(arg.strip_prefix("code ").unwrap_or(arg))?)
        }
        _ => return Ok(false),
    }
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reused_vectors() {
        let mut original = Index::default();
        original.push("lib.rs", 1, "fn check_session() {}".into());
        original.finish();
        let mut fresh = Index::default();
        fresh.insert(original.chunks.pop().unwrap());
        fresh.finish();
        assert!(fresh.rank("check_session").starts_with("lib.rs:1"));
    }
    #[test]
    fn rank() {
        let mut i = Index::default();
        i.push("a.rs", 1, "fn loginUser() { validate_session(); }".into());
        i.push("b.rs", 2, "fn removeUser() { erase(); }".into());
        i.finish();
        assert!(i.rank("authentication").starts_with("a.rs:1"));
        assert!(i.rank("delete").starts_with("b.rs:2"));
        assert_eq!(
            i.results("removeUser", true).split(", ").next(),
            Some("b.rs:2 (removeUser)")
        );
        assert!(i.rank("fn remove").starts_with("b.rs:2"));
    }
    #[test]
    fn guide() {
        assert!(docs("nixos").contains("NixOS"));
    }
}

fn prioritize(paths: &mut [String], query: &str) {
    let terms = words(query);
    paths.sort_by_cached_key(|path| {
        let tokens = words(path);
        std::cmp::Reverse(tokens.intersection(&terms).filter(|t| t.len() > 2).count())
    })
}
#[test]
fn deep_matches_first() {
    let mut paths: Vec<_> = (0..5000).map(|i| format!("lib/file{i}.rs")).collect();
    paths.push("src/payments/refunds.rs".into());
    prioritize(&mut paths, "inspect refunds in payments");
    assert_eq!(paths[0], "src/payments/refunds.rs");
}
