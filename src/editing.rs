use anyhow::{ensure, Result};
use serde::Deserialize;
use std::{fs, path::Path};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Replacement {
    path: String,
    old: String,
    content: String,
}
impl Replacement {
    pub(crate) fn whole(path: String, old: String, content: String) -> Self {
        Self { path, old, content }
    }
}
fn replace(text: &str, old: &str, new: &str) -> Result<String> {
    ensure!(
        (text.is_empty() || !old.is_empty())
            && text.contains(old)
            && text.find(old) == text.rfind(old),
        "Expected one unique match"
    );
    ensure!(old != new, "No change");
    Ok(text.replacen(old, new, 1))
}
pub fn batch(edits: &[Replacement]) -> Result<String> {
    ensure!((1..=16).contains(&edits.len()), "Use 1–16 replacements");
    let session = crate::auth::session_path()?;
    let chats = crate::history::root()?;
    let mut plans = std::collections::BTreeMap::new();
    for e in edits {
        let p = std::path::absolute(&e.path)?;
        ensure!(p.symlink_metadata()?.is_file(), "Expected a file");
        crate::actions::check_target(&p, &session, &chats)?;
        let p = p.canonicalize()?;
        let (original, current) = match plans.entry(p.clone()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                let data = crate::actions::read_text(&p)?;
                entry.insert((data.clone(), data))
            }
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        *current =
            replace(current, &e.old, &e.content).map_err(|err| anyhow::anyhow!("{p:?} · {err}"))?;
        ensure!(current.len() <= 1024 * 1024, "File too large");
        ensure!(current != original, "Edits cancelled out");
    }
    for (i, (p, (before, after))) in plans.iter().enumerate() {
        crate::actions::check_target(p, &session, &chats)
            .and_then(|_| {
                crate::checkpoints::change(p, Some(before.as_bytes()), Some(after.as_bytes()))
            })
            .and_then(|_| crate::actions::verify_write(p, Some(after.as_bytes())))
            .map_err(|err| anyhow::anyhow!("{i} files saved, stopped at {p:?} · {err}"))?;
        println!("Edit {p:?}");
        crate::display::diff(Some(before), Some(after));
    }
    let mut result = format!("Edited {} files", plans.len());
    for p in plans.keys() {
        result = crate::project::after_change(p, result);
    }
    Ok(result)
}
fn declaration(line: &str, query: &str) -> bool {
    let mut words = line
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty());
    while let Some(word) = words.next() {
        if matches!(
            word,
            "fn" | "def"
                | "class"
                | "struct"
                | "function"
                | "const"
                | "type"
                | "enum"
                | "trait"
                | "interface"
                | "impl"
                | "func"
                | "fun"
                | "mod"
                | "let"
                | "var"
                | "record"
                | "namespace"
        ) {
            return words
                .next()
                .is_some_and(|w| w.to_lowercase().contains(query));
        }
        if word.to_lowercase().contains(query)
            && line
                .split_once(word)
                .is_some_and(|(_, s)| s.trim_start().starts_with('('))
            && line.contains('{')
        {
            return true;
        }
    }
    false
}
pub fn symbols(q: &str) -> Result<String> {
    let q = q.trim().to_lowercase();
    ensure!(!q.is_empty(), "symbols NAME");
    let root = std::env::current_dir()?;
    let session = crate::auth::session_path()?;
    let chats = crate::history::root()?;
    let mut rows = Vec::new();
    let mut total = 0;
    crate::latency::mark("symbols");
    'files: for file in crate::project::scan(&root) {
        let path = root.join(&file);
        if crate::actions::check_target(&path, &session, &chats).is_err()
            || !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024)
        {
            continue;
        }
        let Ok(text) = crate::actions::read_text(&path) else {
            continue;
        };
        total += text.len();
        if total > 64 * 1024 * 1024 {
            rows.push("Search limit reached".into());
            break;
        }
        for (i, line) in text.lines().enumerate() {
            if line.len() <= 2048 && declaration(line, &q) {
                rows.push(format!(
                    "{}:{}  {}",
                    Path::new(&file).display(),
                    i + 1,
                    line.trim().chars().take(140).collect::<String>()
                ));
                if rows.len() == 60 {
                    rows.push("First 60 matches".into());
                    break 'files;
                }
            }
        }
    }
    Ok(if rows.is_empty() {
        "No symbols.".into()
    } else {
        rows.join("\n")
    })
}
pub fn command(prompt: &str) -> Result<bool> {
    let Some(q) = prompt
        .strip_prefix('/')
        .unwrap_or(prompt)
        .strip_prefix("symbols ")
    else {
        return Ok(false);
    };
    ensure!(!crate::remote::active(), "Switch to local first");
    crate::display::result(&symbols(q)?);
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replace_once() {
        assert_eq!(replace("one two", "two", "three").unwrap(), "one three");
        assert!(replace("aaa", "aa", "x").is_err());
        assert!(replace("a", "z", "x").is_err());
        assert_eq!(replace("", "", "initial").unwrap(), "initial");
        assert!(replace("data", "", "initial").is_err());
    }
    #[test]
    fn definitions() {
        assert!(declaration("pub async fn load_file()", "load"));
        assert!(declaration("export class Widget", "widget"));
        assert!(!declaration("load_file();", "load"));
    }
}
