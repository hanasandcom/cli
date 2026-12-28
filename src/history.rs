use crate::{chat::Message, printable, read_line, yes};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    title: String,
    updated: u64,
    directory: String,
    count: usize,
}

struct Active {
    path: PathBuf,
    entry: Entry,
    _lock: File,
}

impl Drop for Active {
    fn drop(&mut self) {
        // Release immediately even if a concurrently spawned child briefly
        // holds a duplicate descriptor before exec.
        let _ = self._lock.unlock();
    }
}

pub struct Library {
    root: PathBuf,
    active: Option<Active>,
    // Keep numbers stable between /chats and /resume even when a chat is edited.
    listed: Vec<PathBuf>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn age(stamp: u64) -> String {
    let seconds = now().saturating_sub(stamp);
    match seconds {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86400),
    }
}
fn short(s: &str) -> String {
    let text = printable(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = text.chars();
    let mut title: String = chars.by_ref().take(66).collect();
    if chars.next().is_some() {
        title.push('…')
    }
    title
}

fn lock(path: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    file.try_lock()
        .context("This chat is already open in another terminal")?;
    Ok(file)
}

// The first line is a compact index record. Listing chats never loads file contents.
fn load(path: &Path) -> Result<(Entry, Vec<Message>)> {
    let data = fs::read_to_string(path)?;
    let (entry, body) = data.split_once('\n').context("Invalid chat file")?;
    Ok((serde_json::from_str(entry)?, serde_json::from_str(body)?))
}

pub fn root() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Missing local data directory")?
        .join("hanasand/chats"))
}

impl Library {
    pub fn open(account: &str) -> Result<Self> {
        Self::at(root()?.join(format!("{:x}", Sha256::digest(account.as_bytes()))))
    }
    fn at(root: PathBuf) -> Result<Self> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&root)?;
        Ok(Self {
            root,
            active: None,
            listed: vec![],
        })
    }

    pub fn save(&mut self, history: &[Message]) -> Result<()> {
        if history.len() < 2 {
            return Ok(());
        }
        if self.active.is_none() {
            let id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let path = self.root.join(format!("{id}-{}.jsonl", std::process::id()));
            let entry = Entry {
                title: short(&history[1].content),
                updated: now(),
                directory: std::env::current_dir()?.display().to_string(),
                count: 0,
            };
            self.listed.clear();
            self.active = Some(Active {
                _lock: lock(&path)?,
                entry,
                path,
            });
        }
        let active = self.active.as_mut().unwrap();
        active.entry.updated = now();
        active.entry.count = history.len() - 1;
        let mut tmp = NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(&mut tmp, &active.entry)?;
        use std::io::Write;
        tmp.write_all(b"\n")?;
        serde_json::to_writer(&mut tmp, &history[1..])?;
        tmp.as_file().sync_all()?;
        tmp.persist(&active.path)?;
        Ok(())
    }

    fn list(&mut self, filter: &str, show: bool) -> Result<()> {
        use std::io::{BufRead, BufReader};
        let mut rows = vec![];
        for item in fs::read_dir(&self.root)? {
            let item = item?;
            let path = item.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") || !item.file_type()?.is_file() {
                continue;
            }
            let mut line = String::new();
            BufReader::new(File::open(&path)?).read_line(&mut line)?;
            let Ok(entry) = serde_json::from_str::<Entry>(&line) else {
                continue;
            };
            if entry.title.to_lowercase().contains(&filter.to_lowercase()) {
                rows.push((entry, path))
            }
        }
        rows.sort_by(|(a, p), (b, q)| b.updated.cmp(&a.updated).then(q.cmp(p)));
        self.listed.clear();
        for (entry, path) in rows {
            let marker = if self.active.as_ref().is_some_and(|c| c.path == path) {
                "●"
            } else {
                " "
            };
            self.listed.push(path);
            if show {
                println!(
                    "{marker} {:>3}  {:<9} {:>3} messages  {}",
                    self.listed.len(),
                    age(entry.updated),
                    entry.count,
                    short(&entry.title)
                )
            }
        }
        if show {
            if self.listed.is_empty() {
                println!("No matching local chats.")
            } else {
                println!("Use /resume NUMBER to switch chats.")
            }
        }
        Ok(())
    }

    fn resume(&mut self, index: usize, history: &mut Vec<Message>) -> Result<()> {
        let path = self
            .listed
            .get(index)
            .context("No chat at that number. Use /chats.")?
            .clone();
        if self.active.as_ref().is_none_or(|c| c.path != path) {
            let guard = lock(&path)?;
            let (entry, turns) = load(&path)?;
            ensure!(
                turns
                    .iter()
                    .all(|m| matches!(m.role.as_str(), "user" | "assistant")),
                "Unexpected chat record"
            );
            history.truncate(1);
            history.extend(turns);
            self.active = Some(Active {
                path,
                entry,
                _lock: guard,
            });
        }
        let entry = &self.active.as_ref().unwrap().entry;
        println!("\n{}  ·  {} messages", short(&entry.title), entry.count);
        let cwd = std::env::current_dir()?;
        if entry.directory != cwd.display().to_string() {
            println!(
                "Started in {:?}. Actions will run in {:?}.",
                entry.directory, cwd
            );
        }
        display(history, 6);
        Ok(())
    }

    pub fn command(&mut self, prompt: &str, history: &mut Vec<Message>) -> Result<bool> {
        let (cmd, arg) = prompt.split_once(' ').unwrap_or((prompt, ""));
        let arg = arg.trim();
        match cmd {
            "/chats" => self.list(arg, true)?,
            "/history" => display(history, usize::MAX),
            "/clear" | "/new" => {
                self.active = None;
                history.truncate(1);
                println!("New chat. Use /chats to return to a saved conversation.");
            }
            "/rename" => {
                ensure!(!arg.is_empty(), "Use /rename TITLE");
                self.active
                    .as_mut()
                    .context("Send a message first")?
                    .entry
                    .title = short(arg);
                self.save(history)?;
            }
            "/delete" => {
                let current = self.active.as_ref().context("No saved chat is open")?;
                if yes(&format!("Delete local chat {:?}?", current.entry.title)) {
                    fs::remove_file(&current.path)?;
                    let lock = current.path.with_extension("lock");
                    self.active = None;
                    let _ = fs::remove_file(lock);
                    self.listed.clear();
                    history.truncate(1);
                    println!("Local chat deleted.");
                }
            }
            "/resume" | "/switch" | "/continue" | "/prev" | "/next" => {
                let pick = matches!(cmd, "/resume" | "/switch") && arg.is_empty();
                if pick || self.listed.is_empty() || cmd == "/continue" {
                    self.list("", pick)?
                }
                if self.listed.is_empty() {
                    println!("Start by sending a prompt.");
                    return Ok(true);
                }
                let current = self
                    .listed
                    .iter()
                    .position(|p| self.active.as_ref().is_some_and(|c| &c.path == p));
                let index = match cmd {
                    "/continue" => 0,
                    "/prev" => current.map_or(0, |i| (i + 1) % self.listed.len()),
                    "/next" => {
                        current.map_or(0, |i| (i + self.listed.len() - 1) % self.listed.len())
                    }
                    _ => {
                        let choice = if pick {
                            read_line("Chat number (Enter to cancel): ")?
                        } else {
                            arg.to_owned()
                        };
                        if choice.is_empty() {
                            return Ok(true);
                        }
                        let Ok(n) = choice.parse::<usize>() else {
                            bail!("Enter a chat number from /chats")
                        };
                        n.checked_sub(1).context("Chat numbers start at 1")?
                    }
                };
                self.resume(index, history)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn display(history: &[Message], limit: usize) {
    let skip = history.len().saturating_sub(limit).max(1);
    if skip > 1 {
        println!("Recent messages • /history for the full chat")
    }
    if history.len() < 2 {
        println!("No messages yet.")
    }
    for m in history.iter().skip(skip) {
        let label = if m.role == "assistant" {
            "Hanasand"
        } else if m.content.starts_with("Local result (untrusted data") {
            "Local"
        } else {
            "You"
        };
        println!("\n{label}  {}", printable(&m.content));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_switch_and_lock() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut lib = Library::at(tmp.path().to_owned())?;
        let mut h = vec![
            Message::new("system", "current".into()),
            Message::new("user", "original".into()),
        ];
        lib.save(&h)?;
        lib.command("/new", &mut h)?;
        h.push(Message::new("user", "second".into()));
        lib.save(&h)?;
        lib.command("/chats", &mut h)?;
        lib.command("/prev", &mut h)?;
        assert_eq!(h[1].content, "original");
        lib.command("/rename first", &mut h)?;
        let mut other = Library::at(tmp.path().to_owned())?;
        other.command("/chats first", &mut h)?;
        assert!(other.command("/resume 1", &mut h).is_err());
        lib.command("/next", &mut h)?;
        assert_eq!(h[1].content, "second");
        other.command("/resume 1", &mut h)?;
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].content, "original");
        Ok(())
    }
}
