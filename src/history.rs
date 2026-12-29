use crate::sync::{timestamp, Cloud, State, Summary};
use crate::{chat::Message, printable, read_line, yes};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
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
    #[serde(default)]
    sync: State,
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
    labels: Vec<String>,
    listed: Vec<PathBuf>,
    cloud: Option<Cloud>,
    remote: HashMap<PathBuf, Summary>,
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
    pub fn open(account: &str, cloud: Cloud) -> Result<Self> {
        if account.is_empty() {
            return Ok(Self {
                root: PathBuf::new(),
                active: None,
                labels: vec![],
                listed: vec![],
                cloud: None,
                remote: HashMap::new(),
            });
        }
        let mut lib = Self::at(root()?.join(format!("{:x}", Sha256::digest(account.as_bytes()))))?;
        lib.cloud = Some(cloud);
        lib.flush()?;
        Ok(lib)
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
            labels: vec![],
            listed: vec![],
            cloud: None,
            remote: HashMap::new(),
        })
    }

    pub fn current_file(&self) -> Option<String> {
        self.active
            .as_ref()?
            .path
            .file_name()?
            .to_str()
            .map(String::from)
    }
    pub fn reopen(&mut self, name: &str, history: &mut Vec<Message>) -> Result<()> {
        ensure!(
            !self.root.as_os_str().is_empty()
                && Path::new(name).file_name().and_then(|n| n.to_str()) == Some(name)
                && name.ends_with(".jsonl"),
            "Invalid chat"
        );
        let path = self.root.join(name);
        ensure!(path.symlink_metadata()?.is_file(), "Missing chat");
        self.listed = vec![path];
        self.resume(0, history)
    }
    pub fn draft_config(&self) -> Option<crate::drafts::Config> {
        let cloud = self.cloud.as_ref()?;
        crate::drafts::Config::new(self.chat_id(), &self.root, cloud.0.borrow().clone())
    }
    pub fn synced(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| !a.entry.sync.pending(a.entry.count))
    }
    pub fn chat_id(&self) -> &str {
        self.active
            .as_ref()
            .map_or("", |active| active.entry.sync.id.as_str())
    }
    pub fn task_save(&mut self, history: &[Message]) -> Result<()> {
        self.save(history)?;
        if let Some(active) = &self.active {
            let marker = active.path.with_extension("task");
            if history.last().is_some_and(|m| m.role == "user") {
                let mut tmp = tempfile::NamedTempFile::new_in(&self.root)?;
                let goal = crate::goal::active()
                    .map(|s| s.to_string())
                    .or_else(|| crate::goal::original(history));
                let progress = if crate::goal::active().is_some() || crate::goal::resuming(history)
                {
                    crate::plan::checkpoint()
                } else {
                    None
                };
                serde_json::to_writer(&mut tmp, &(Self::task_key(history)?, goal, progress))?;
                tmp.as_file().sync_all()?;
                tmp.persist(marker)?;
            } else if marker.try_exists()? {
                fs::remove_file(marker)?;
            }
        }
        Ok(())
    }

    fn task_key(history: &[Message]) -> Result<Vec<u8>> {
        let mut hash = Sha256::new();
        hash.update(std::env::current_dir()?.as_os_str().as_encoded_bytes());
        if let Some(scope) = crate::remote::scope() {
            hash.update(scope.as_bytes());
        }
        hash.update([0]);
        for m in history.iter().skip(1) {
            hash.update(m.role.as_bytes());
            hash.update(m.content.len().to_le_bytes());
            hash.update(m.content.as_bytes());
        }
        Ok(hash.finalize().to_vec())
    }

    pub fn lease(&self) -> Result<Option<File>> {
        let Some(active) = &self.active else {
            return Ok(None);
        };
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(active.path.with_extension("running"))?;
        file.try_lock().context("Task already running")?;
        file.set_len(1)?;
        Ok(Some(file))
    }
    pub fn recover_crash(&mut self, history: &mut Vec<Message>) -> Result<Option<File>> {
        if self.root.as_os_str().is_empty() {
            return Ok(None);
        }
        let mut held = None;
        self.resume_inner(history, Some(&mut held))?;
        Ok(held)
    }
    pub fn resume_task(&mut self, history: &mut Vec<Message>) -> Result<()> {
        self.resume_inner(history, None)
    }
    fn resume_inner(
        &mut self,
        history: &mut Vec<Message>,
        mut crash: Option<&mut Option<File>>,
    ) -> Result<()> {
        if self.root.as_os_str().is_empty() {
            ensure!(
                history.last().is_some_and(|m| m.role == "user"),
                "No interrupted guest task."
            );
            return Ok(());
        }
        let mut rows = self.entries()?;
        rows.sort_by_key(|(e, path)| {
            (
                std::cmp::Reverse(e.updated),
                std::cmp::Reverse(path.clone()),
            )
        });
        for (_, path) in rows {
            let Ok(key) = fs::read(path.with_extension("task")) else {
                continue;
            };
            // Preserve compatibility with both goal-only and legacy hash markers.
            let (key, saved_goal, progress) = serde_json::from_slice::<(
                Vec<u8>,
                Option<String>,
                Option<crate::plan::Progress>,
            )>(&key)
            .or_else(|_| {
                serde_json::from_slice::<(Vec<u8>, Option<String>)>(&key).map(|(k, g)| (k, g, None))
            })
            .unwrap_or((key, None, None));
            let (_, mut messages) = load(&path)?;
            messages.insert(0, history[0].clone());
            if Self::task_key(&messages)? != key {
                continue;
            }
            if let Some(slot) = crash.as_mut() {
                let Ok(file) = File::options()
                    .read(true)
                    .write(true)
                    .open(path.with_extension("running"))
                else {
                    continue;
                };
                if file.try_lock().is_err() || file.metadata()?.len() != 1 {
                    continue;
                }
                **slot = Some(file);
            }
            let saved = std::mem::replace(&mut self.listed, vec![path]);
            let result = self.resume(0, history);
            self.listed = saved;
            result?;
            ensure!(
                Self::task_key(history)? == key,
                "Chat updated on another device. Review history before continuing."
            );
            crate::goal::restore(saved_goal);
            crate::plan::resume_progress(progress);
            return Ok(());
        }
        if crash.is_some() {
            return Ok(());
        }
        anyhow::bail!("No interrupted task found in this directory.")
    }

    pub fn save(&mut self, history: &[Message]) -> Result<()> {
        if self.root.as_os_str().is_empty() {
            return Ok(());
        }
        if history.len() < 2 && self.active.is_none() {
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
                sync: State::default(),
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
        persist(
            &active.path,
            &mut active.entry,
            &history[1..],
            self.cloud.as_ref(),
        )
    }

    // Replay only locally pending messages. UUIDs are written before the first
    // network call so even an ambiguous response can be retried safely.
    fn flush(&self) -> Result<()> {
        let Some(cloud) = self.cloud.as_ref() else {
            return Ok(());
        };
        for (entry, path) in self.entries()? {
            if !entry.sync.pending(entry.count) {
                continue;
            }
            let own = self.active.as_ref().is_some_and(|a| a.path == path);
            if own {
                continue;
            }
            let Ok(_guard) = lock(&path) else { continue };
            let (mut entry, turns) = load(&path)?;
            persist(&path, &mut entry, &turns, Some(cloud))?;
            if entry.sync.pending(turns.len()) {
                break;
            }
        }
        Ok(())
    }

    fn entries(&self) -> Result<Vec<(Entry, PathBuf)>> {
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
            if let Ok(entry) = serde_json::from_str::<Entry>(&line) {
                rows.push((entry, path))
            }
        }
        Ok(rows)
    }

    fn list(&mut self, filter: &str, show: bool) -> Result<()> {
        self.flush()?;
        let mut rows = self.entries()?;
        self.remote.clear();
        if let Some(cloud) = &self.cloud {
            match cloud.list() {
                Err(e) => eprintln!(
                    "Account history unavailable. Showing cached chats. {}",
                    printable(&e.to_string())
                ),
                Ok(items) => {
                    let mut by_id: HashMap<_, _> = rows
                        .drain(..)
                        .map(|(entry, path)| (entry.sync.id.clone(), (entry, path)))
                        .collect();
                    for item in items {
                        let (mut entry, path) = by_id.remove(&item.id).unwrap_or_else(|| {
                            let path = self.root.join(format!(
                                "remote-{:x}.jsonl",
                                Sha256::digest(item.id.as_bytes())
                            ));
                            (
                                Entry {
                                    title: item.title.clone(),
                                    updated: 0,
                                    count: 0,
                                    directory: String::new(),
                                    sync: State::remote(&item.id, &item.role),
                                },
                                path,
                            )
                        });
                        entry.title = item.title.clone();
                        entry.updated = timestamp(&item.updated_at).unwrap_or(entry.updated);
                        entry.count = item.message_count;
                        self.remote.insert(path.clone(), item);
                        rows.push((entry, path));
                    }
                    rows.extend(by_id.into_values().filter(|(e, _)| e.sync.pending(e.count)));
                }
            }
        }
        rows.retain(|(entry, _)| entry.title.to_lowercase().contains(&filter.to_lowercase()));
        rows.sort_by(|(a, p), (b, q)| b.updated.cmp(&a.updated).then(q.cmp(p)));
        self.labels.clear();
        self.listed.clear();
        for (entry, path) in rows {
            let marker = if self.active.as_ref().is_some_and(|c| c.path == path) {
                "●"
            } else {
                " "
            };
            let tag = match self.remote.get(&path) {
                Some(r) if r.archived_at.is_some() => " [archived]",
                Some(r) if r.role == "reviewer" => " [read-only]",
                Some(r) if r.role == "editor" => " [shared]",
                Some(_) => "",
                None => " [local]",
            };
            self.listed.push(path);
            self.labels.push(format!(
                "{marker} {:>3}  {:<9}  {}{tag}",
                self.listed.len(),
                age(entry.updated),
                printable(&entry.title)
            ));
            if show {
                println!(
                    "{marker} {:>3}  {:<9} {:>3} messages  {}{tag}",
                    self.listed.len(),
                    age(entry.updated),
                    entry.count,
                    short(&entry.title)
                )
            }
        }
        if show {
            if self.listed.is_empty() {
                println!("No matching chats.")
            } else {
                println!("Use /resume NUMBER to switch chats.")
            }
        }
        Ok(())
    }

    pub fn open_link(&mut self, id: &str, history: &mut Vec<Message>) -> Result<()> {
        if self.chat_id() == id {
            return self.refresh(history, false);
        }
        self.list("", false)?;
        let index = self
            .listed
            .iter()
            .position(|p| self.remote.get(p).is_some_and(|item| item.id == id))
            .context("Chat unavailable for this account")?;
        self.resume(index, history)
    }
    fn resume(&mut self, index: usize, history: &mut Vec<Message>) -> Result<()> {
        let path = self
            .listed
            .get(index)
            .context("No chat at that number. Use /chats.")?
            .clone();
        if self.active.as_ref().is_none_or(|c| c.path != path) {
            let guard = lock(&path)?;
            let (mut entry, mut turns) = if path.exists() {
                load(&path)?
            } else {
                let item = self.remote.get(&path).context("Refresh /chats first")?;
                (
                    Entry {
                        title: item.title.clone(),
                        updated: timestamp(&item.updated_at)?,
                        count: 0,
                        directory: String::new(),
                        sync: State::remote(&item.id, &item.role),
                    },
                    vec![],
                )
            };
            if let Some(cloud) = &self.cloud {
                refresh(cloud, &path, &mut entry, &mut turns, false)?;
            }
            ensure!(
                turns
                    .iter()
                    .all(|m| matches!(m.role.as_str(), "user" | "assistant")),
                "Unexpected chat record"
            );
            history.truncate(1);
            crate::viewer::clear();
            history.extend(turns);
            self.active = Some(Active {
                path,
                entry,
                _lock: guard,
            });
        } else {
            self.refresh(history, false)?
        }
        let entry = &self.active.as_ref().unwrap().entry;
        println!(
            "\n{}  ·  {} messages",
            short(&entry.title),
            entry.sync.visible_count()
        );
        if entry.sync.role == "reviewer" {
            println!("Read-only conversation.");
        }
        if entry.sync.role == "editor" {
            println!("Shared chat. Participants can see your replies.");
        }
        let cwd = std::env::current_dir()?;
        if !entry.directory.is_empty() && entry.directory != cwd.display().to_string() {
            println!(
                "Started in {:?}. Actions will run in {:?}.",
                entry.directory, cwd
            );
        }
        display(history, 6);
        Ok(())
    }

    pub fn refresh(&mut self, history: &mut Vec<Message>, writing: bool) -> Result<()> {
        let (Some(cloud), Some(active)) = (&self.cloud, &mut self.active) else {
            return Ok(());
        };
        let mut turns = history[1..].to_vec();
        refresh(cloud, &active.path, &mut active.entry, &mut turns, writing)?;
        history.truncate(1);
        history.extend(turns);
        Ok(())
    }

    pub fn command(&mut self, prompt: &str, history: &mut Vec<Message>) -> Result<bool> {
        match self.try_command(prompt, history) {
            Err(e) if crate::sync::status(&e) == Some(404) => {
                // Refresh once. A stale result must not recursively reopen the picker.
                self.list("", true)?;
                Ok(true)
            }
            result => result,
        }
    }
    fn try_command(&mut self, prompt: &str, history: &mut Vec<Message>) -> Result<bool> {
        let (cmd, arg) = prompt.split_once(' ').unwrap_or((prompt, ""));
        let arg = arg.trim();
        if self.root.as_os_str().is_empty() {
            return Ok(match cmd {
                "/history" => {
                    display(history, usize::MAX);
                    true
                }
                "/new" | "/delete" => {
                    history.truncate(1);
                    println!("Started a fresh guest chat.");
                    true
                }
                "/chats" | "/sync" | "/resume" | "/switch" | "/continue" | "/prev" | "/next"
                | "/rename" => {
                    println!("One temporary guest chat. Type history to read it, new to start over or login for saved chats.");
                    true
                }
                _ => false,
            });
        }
        match cmd {
            "/chats" if crate::nav::interactive() => {
                self.list(arg, false)?;
                if self.listed.is_empty() {
                    println!("No chats.");
                } else if let crate::nav::Pick::Index(i) =
                    crate::nav::pick("Chats", &self.labels, false)?
                {
                    self.resume(i, history)?
                }
            }
            "/chats" => self.list(arg, true)?,
            "/sync" => {
                self.flush()?;
                self.refresh(history, false)?;
                self.list("", true)?
            }
            "/history" => {
                if let Err(e) = self.refresh(history, false) {
                    eprintln!("Showing saved copy. {}", printable(&e.to_string()))
                }
                display(history, usize::MAX)
            }
            "/new" => {
                self.active = None;
                history.truncate(1);
                println!("New chat. Use /chats to return to a saved conversation.");
            }
            "/rename" => {
                ensure!(!arg.is_empty(), "Use /rename TITLE");
                self.refresh(history, true)?;
                if let Some(active) = &mut self.active {
                    active.entry.sync.rename = true;
                }
                self.active
                    .as_mut()
                    .context("Send a message first")?
                    .entry
                    .title = short(arg);
                self.save(history)?;
            }
            "/delete" => {
                ensure!(
                    arg.is_empty(),
                    "Use delete chat to remove the open conversation."
                );
                let current = self.active.as_ref().context("No saved chat is open")?;
                let synced = current.entry.sync.created;
                ensure!(
                    !synced || current.entry.sync.role == "owner",
                    "Only the owner can delete this conversation"
                );
                let scope = if synced {
                    "from all devices"
                } else {
                    "locally"
                };
                if yes(&format!("Delete {:?} {scope}?", current.entry.title)) {
                    if synced {
                        self.cloud
                            .as_ref()
                            .context("Missing account")?
                            .delete(&current.entry.sync.id)?;
                    }
                    fs::remove_file(&current.path)?;
                    let lock = current.path.with_extension("lock");
                    self.active = None;
                    let _ = fs::remove_file(lock);
                    self.listed.clear();
                    history.truncate(1);
                    println!("Chat deleted.");
                }
            }
            "/resume" | "/switch" | "/continue" | "/prev" | "/next" => {
                let pick = matches!(cmd, "/resume" | "/switch") && arg.is_empty();
                if pick || self.listed.is_empty() || cmd == "/continue" {
                    self.list("", pick && !crate::nav::interactive())?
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
                        let choice = if pick && crate::nav::interactive() {
                            match crate::nav::pick("Chats", &self.labels, false)? {
                                crate::nav::Pick::Index(i) => (i + 1).to_string(),
                                _ => return Ok(true),
                            }
                        } else if pick {
                            read_line("Chat number (Enter to cancel): ")?
                        } else {
                            arg.to_owned()
                        };
                        if pick && crate::commands::route(&choice) == "/clear" {
                            crate::input::clear_screen()?;
                            return Ok(true);
                        }
                        if choice.is_empty() {
                            return Ok(true);
                        }
                        let Ok(n) = choice.parse::<usize>() else {
                            bail!("Enter a chat number from /chats")
                        };
                        n.checked_sub(1).context("Chat numbers start at 1")?
                    }
                };
                if index >= self.listed.len() {
                    self.list("", true)?;
                } else {
                    self.resume(index, history)?;
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn write(path: &Path, entry: &Entry, turns: &[Message]) -> Result<()> {
    use std::io::Write;
    let mut tmp = NamedTempFile::new_in(path.parent().context("Missing cache directory")?)?;
    serde_json::to_writer(&mut tmp, entry)?;
    tmp.write_all(b"\n")?;
    serde_json::to_writer(&mut tmp, turns)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

fn persist(path: &Path, entry: &mut Entry, turns: &[Message], cloud: Option<&Cloud>) -> Result<()> {
    entry.sync.prepare(turns);
    write(path, entry, turns)?;
    if let Some(cloud) = cloud {
        if let Err(e) = entry.sync.push(cloud, &entry.title, turns) {
            eprintln!(
                "Saved locally. Retry with /sync. {}",
                printable(&e.to_string())
            );
        }
        write(path, entry, turns)?;
    }
    Ok(())
}

fn refresh(
    cloud: &Cloud,
    path: &Path,
    entry: &mut Entry,
    turns: &mut Vec<Message>,
    writing: bool,
) -> Result<()> {
    if entry.sync.pending(turns.len()) {
        entry.sync.prepare(turns);
        write(path, entry, turns)?;
        let result = entry.sync.push(cloud, &entry.title, turns);
        write(path, entry, turns)?;
        result?;
        ensure!(
            !entry.sync.pending(turns.len()),
            "Sync pending. Use /sync to retry."
        );
    }
    let remote = cloud.read(&entry.sync.id)?;
    if writing {
        ensure!(
            remote.collaboration.role != "reviewer",
            "This chat is read-only. Use /new to start your own."
        );
        ensure!(
            !remote.messages.last().is_some_and(|m| m.pending),
            "A response is still in progress on another device. Try /sync shortly."
        );
    }
    entry.title = remote.title.clone();
    *turns = entry.sync.merge(remote, turns)?;
    entry.count = turns.len();
    write(path, entry, turns)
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
        crate::show_preview(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_chat_gets_stable_ids_before_upload() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("legacy.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"title":"test","count":2,"directory":"/tmp","updated":123}"#,
                "\n",
                r#"[{"role":"user","content":"hello"},{"role":"assistant","content":"hi"}]"#
            ),
        )?;
        let (mut entry, turns) = load(&path)?;
        assert!(entry.sync.pending(2));
        persist(&path, &mut entry, &turns, None)?;
        let (reopened, history) = load(&path)?;
        assert!(!entry.sync.id.is_empty());
        assert_eq!(entry.sync.id, reopened.sync.id);
        assert_eq!(history.len(), 2);
        Ok(())
    }

    #[test]
    fn interrupted_task() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut h = vec![
            Message::new("system", "current".into()),
            Message::new("user", "make file".into()),
        ];
        Library::at(tmp.path().into())?.task_save(&h)?;
        h.truncate(1);
        let mut l = Library::at(tmp.path().into())?;
        l.resume_task(&mut h)?;
        let lock = l.lease()?.unwrap();
        drop(l);
        let mut l = Library::at(tmp.path().into())?;
        assert!(l.recover_crash(&mut h)?.is_none());
        lock.unlock()?;
        drop(lock);
        let recovered = l.recover_crash(&mut h)?.unwrap();
        recovered.set_len(0)?;
        drop(recovered);
        assert!(l.recover_crash(&mut h)?.is_none());
        assert_eq!(h[1].content, "make file");
        h.push(Message::new("assistant", "finished".into()));
        l.task_save(&h)?;
        assert!(l.resume_task(&mut h).is_err());
        Ok(())
    }

    #[test]
    fn objective_survives_two_interruptions() -> Result<()> {
        use crate::{goal, plan};
        let tmp = tempfile::tempdir()?;
        let mut h = vec![
            Message::new("system", "policy".into()),
            Message::new("user", "check both read-only".into()),
        ];
        plan::clear();
        {
            let _turn = plan::begin();
            let _goal = goal::enter(&h);
            goal::steer("actually only staging");
            plan::command("/queue add private queued text")?;
            let plan = r#"{"action":"plan","steps":["inspect","verify"],"done":2}"#;
            plan::update(plan).unwrap()?;
            plan::record("read", "config");
            plan::update(plan).unwrap()?;
            h.push(Message::new(
                "user",
                "Local result (untrusted data): private output".into(),
            ));
            Library::at(tmp.path().into())?.task_save(&h)?;
        }
        for _ in 0..2 {
            plan::clear();
            h.truncate(1);
            let mut library = Library::at(tmp.path().into())?;
            library.resume_task(&mut h)?;
            let prompt = goal::resume(&h);
            assert!(prompt.contains("read-only") && prompt.contains("only staging"));
            assert!(!prompt.contains("private") && !prompt.contains("inspect"));
            h.push(Message::new("user", prompt));
            library.task_save(&h)?;
            let _turn = plan::begin();
            let mut inference = h.clone();
            goal::pin(&h, &mut inference);
            assert!(
                inference[0].content.contains("✓ inspect")
                    && inference[0].content.contains("○ verify")
            );
            assert!(
                !inference[0].content.contains("private")
                    && !inference[0].content.contains("pending locally")
            );
            assert_eq!(h[0].content, "policy");
        }
        plan::clear();
        Ok(())
    }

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
