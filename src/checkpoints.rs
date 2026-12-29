//! Per-account, per-working-directory journal. Only structured file operations
//! pass through this code. Shell commands and remote tools are not reversible.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};
use tempfile::{NamedTempFile, TempDir};

static ROOT: OnceLock<PathBuf> = OnceLock::new();
static TEMP_ROOT: OnceLock<PathBuf> = OnceLock::new();

fn journal_root() -> Option<&'static PathBuf> {
    ROOT.get().or_else(|| TEMP_ROOT.get())
}

pub fn init(account: &str) -> Result<Option<TempDir>> {
    let guest = if account.is_empty() {
        let dir = crate::history::root()?.join(".checkpoints");
        fs::create_dir_all(&dir)?;
        Some(tempfile::tempdir_in(dir)?)
    } else {
        None
    };
    let dir = match &guest {
        Some(tmp) => tmp.path().to_owned(),
        None => {
            let scope = serde_json::to_vec(&(account, std::env::current_dir()?.canonicalize()?))?;
            crate::history::root()?
                .join(".checkpoints")
                .join(format!("{:x}", Sha256::digest(scope)))
        }
    };
    let root = if guest.is_some() { &TEMP_ROOT } else { &ROOT };
    root.set(dir)
        .map_err(|_| anyhow::anyhow!("Checkpoints already initialized"))?;
    Ok(guest)
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct Fingerprint {
    hash: String,
    mode: u32,
}

struct State {
    bytes: Vec<u8>,
    stamp: Fingerprint,
}

fn state(bytes: Vec<u8>, mode: u32) -> State {
    let hash = format!("{:x}", Sha256::digest(&bytes));
    State {
        bytes,
        stamp: Fingerprint { hash, mode },
    }
}

fn stamp(s: &Option<State>) -> Option<Fingerprint> {
    s.as_ref().map(|s| s.stamp.clone())
}

fn read(path: &Path) -> Result<Option<State>> {
    let info = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    ensure!(info.is_file(), "Expected a regular file");
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)?.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= LIMIT,
        "Checkpoint exceeds 64 MiB. File unchanged."
    );
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        info.permissions().mode() & 0o777
    };
    #[cfg(not(unix))]
    let mode = u32::from(info.permissions().readonly());
    Ok(Some(state(bytes, mode)))
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: u64,
    file: PathBuf,
    before: Option<Fingerprint>,
    after: Option<Fingerprint>,
    undo: Option<u64>,
    kind: String,
}

struct Journal {
    dir: PathBuf,
    entries: Vec<Entry>,
    _lock: File,
}

fn store(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut f = NamedTempFile::new_in(dir)?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    f.persist(dir.join(name))?;
    Ok(())
}

impl Drop for Journal {
    fn drop(&mut self) {
        // Concurrent test runners can fork while this descriptor is open.
        // Release explicitly even if a child still holds a duplicate.
        let _ = self._lock.unlock();
    }
}

impl Journal {
    fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))?;
        lock.try_lock().context("Checkpoint journal is busy")?;
        let entries = match fs::read(dir.join("index.json")) {
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            other => serde_json::from_slice(&other?)?,
        };
        Ok(Self {
            dir: dir.to_owned(),
            entries,
            _lock: lock,
        })
    }

    fn next_undo(&self) -> Option<u64> {
        let undone = self
            .entries
            .iter()
            .filter_map(|e| e.undo)
            .collect::<HashSet<_>>();
        self.entries
            .iter()
            .rev()
            .find(|e| e.undo.is_none() && !undone.contains(&e.id))
            .map(|e| e.id)
    }

    fn write(
        &mut self,
        path: &Path,
        before: Option<State>,
        after: Option<State>,
        undo: Option<u64>,
        kind: &str,
    ) -> Result<()> {
        let id = self.entries.last().map_or(1, |e| e.id + 1);
        let original = stamp(&before);
        let target = stamp(&after);
        let parent = path.parent().context("Missing parent")?;
        let mut prepared = None;
        if let Some(s) = &after {
            let mut f = NamedTempFile::new_in(parent)?;
            f.write_all(&s.bytes)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                f.as_file()
                    .set_permissions(fs::Permissions::from_mode(s.stamp.mode & 0o777))?;
            }
            #[cfg(not(unix))]
            if s.stamp.mode != 0 {
                let mut p = f.as_file().metadata()?.permissions();
                p.set_readonly(true);
                f.as_file().set_permissions(p)?;
            }
            f.as_file().sync_all()?;
            prepared = Some(f);
        }
        if let Some(s) = before {
            store(&self.dir, &format!("{id}.bin"), &s.bytes)?;
        }
        let old = serde_json::to_vec(&self.entries)?;
        self.entries.push(Entry {
            id,
            file: path.to_owned(),
            before: original.clone(),
            after: target,
            undo,
            kind: kind.to_string(),
        });
        store(&self.dir, "index.json", &serde_json::to_vec(&self.entries)?)?;
        let result = (|| -> Result<()> {
            ensure!(
                stamp(&read(path)?) == original,
                "File changed during operation"
            );
            match prepared {
                Some(f) if original.is_none() => {
                    f.persist_noclobber(path)?;
                }
                Some(f) => {
                    f.persist(path)?;
                }
                None => fs::remove_file(path)?,
            }
            Ok(())
        })();
        if let Err(err) = result {
            self.entries.pop();
            store(&self.dir, "index.json", &old)?;
            return Err(err);
        }
        println!("Checkpoint #{id}");
        Ok(())
    }

    fn restore(&mut self, id: u64, undo: bool) -> Result<()> {
        let row = self
            .entries
            .iter()
            .find(|e| e.id == id)
            .context("Unknown checkpoint")?;
        let path = row.file.clone();
        crate::actions::check_target(
            &path,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        ensure!(
            crate::actions::resolved(&path)? == path,
            "File path changed since checkpoint"
        );
        let current = read(&path)?;
        let last = self.entries.iter().rev().find(|e| e.file == path).unwrap();
        ensure!(
            stamp(&current) == last.after && (!undo || last.after == row.after),
            "File changed outside the CLI. Refusing to overwrite {path:?}"
        );
        let wanted = if let Some(before) = &row.before {
            let s = state(fs::read(self.dir.join(format!("{id}.bin")))?, before.mode);
            ensure!(&s.stamp == before, "Checkpoint failed integrity check");
            Some(s)
        } else {
            None
        };
        if stamp(&current) == stamp(&wanted) {
            println!("Already restored {path:?}");
            return Ok(());
        }
        self.write(
            &path,
            current,
            wanted,
            undo.then_some(id),
            if undo { "Undo" } else { "Restore" },
        )?;
        println!("Restored #{id} · {path:?}");
        Ok(())
    }
}

fn journal() -> Result<Journal> {
    #[cfg(test)]
    if journal_root().is_none() {
        // Unit tests exercise actions without running interactive setup.
        thread_local! { static TMP:TempDir=tempfile::tempdir().unwrap(); }
        return TMP.with(|d| Journal::open(d.path()));
    }
    Journal::open(journal_root().context("Checkpoints unavailable")?)
}

pub fn change(path: &Path, expected: Option<&[u8]>, new: Option<&[u8]>) -> Result<()> {
    let mut journal = journal()?;
    let before = read(path)?;
    ensure!(
        before.as_ref().map(|s| s.bytes.as_slice()) == expected,
        "File changed or already exists"
    );
    if expected == new {
        return Ok(());
    }
    let mode = before
        .as_ref()
        .map_or(if cfg!(unix) { 0o600 } else { 0 }, |s| s.stamp.mode);
    ensure!(
        new.is_some_and(|b| b.len() <= 64 * 1024 * 1024),
        "Checkpoint exceeds 64 MiB"
    );
    let after = new.map(|bytes| state(bytes.to_vec(), mode));
    journal.write(
        &crate::actions::resolved(path)?,
        before,
        after,
        None,
        if expected.is_some() { "Edit" } else { "Create" },
    )
}

pub fn delete(path: &Path) -> Result<()> {
    let mut journal = journal()?;
    let before = read(path)?.context("Missing file")?;
    journal.write(
        &crate::actions::resolved(path)?,
        Some(before),
        None,
        None,
        "Delete",
    )
}

pub fn command(prompt: &str) -> Result<bool> {
    let lower = prompt.to_ascii_lowercase();
    let input = lower.strip_prefix('/').unwrap_or(&lower);
    let id = input
        .strip_prefix("restore ")
        .or_else(|| input.strip_prefix("undo "))
        .and_then(|s| s.trim().parse::<u64>().ok());
    if id.is_none() && !matches!(input, "undo" | "checkpoints" | "restore") {
        return Ok(false);
    }
    let mut j = journal()?;
    if let Some(id) = id {
        let undo = input.starts_with("undo ");
        if undo {
            anyhow::ensure!(
                j.entries.iter().any(|r| r.id == id && r.undo.is_none())
                    && !j.entries.iter().any(|r| r.undo == Some(id)),
                "No pending change #{id}"
            );
        }
        j.restore(id, undo)?;
    } else if input == "undo" {
        let Some(id) = j.next_undo() else {
            println!("Nothing to undo.");
            return Ok(true);
        };
        j.restore(id, true)?;
    } else {
        println!("restore NUMBER · direct files only");
        if j.entries.is_empty() {
            println!("No checkpoints yet.");
        }
        for e in j.entries.iter().rev() {
            println!("#{}  {}  {:?}", e.id, e.kind, e.file);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_undo_and_restore_survive_reopen() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let file = root.join("a");
        let journal_dir = root.join("log");
        let mut j = Journal::open(&journal_dir)?;
        let mode = if cfg!(unix) { 0o700 } else { 0 };
        j.write(&file, None, Some(state(vec![0, 255], mode)), None, "Create")?;
        j.write(
            &file,
            read(&file)?,
            Some(state(vec![2], mode)),
            None,
            "Edit",
        )?;
        j.write(&file, read(&file)?, None, None, "Delete")?;
        assert!(Journal::open(&journal_dir).is_err());
        drop(j);
        let mut j = Journal::open(&journal_dir)?;
        for n in [3, 2, 1] {
            assert_eq!(j.next_undo(), Some(n));
            j.restore(n, true)?;
        }
        assert!(!file.exists());
        assert!(j.next_undo().is_none());
        j.restore(2, false)?;
        assert_eq!(fs::read(&file)?, [0, 255]);
        assert_eq!(read(&file)?.unwrap().stamp.mode, mode);
        j.restore(j.next_undo().unwrap(), true)?;
        assert!(!file.exists());
        Ok(())
    }

    #[test]
    fn repeated_undo_stops_at_external_edit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let p = root.join("x");
        let mut j = Journal::open(&root.join("log"))?;
        j.write(
            &p,
            None,
            Some(state(vec![1], if cfg!(unix) { 0o600 } else { 0 })),
            None,
            "Create",
        )?;
        fs::write(&p, "external")?;
        j.write(&p, read(&p)?, None, None, "Delete")?;
        j.restore(2, true)?;
        assert!(j.restore(1, true).is_err());
        assert_eq!(fs::read_to_string(&p)?, "external");
        Ok(())
    }
    #[test]
    fn reject_external_modification_or_corrupt_backup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let p = root.join("x");
        let mut j = Journal::open(&root.join("log"))?;
        fs::write(&p, "original")?;
        j.write(&p, read(&p)?, None, None, "Delete")?;
        fs::write(&p, "someone else")?;
        assert!(j.restore(1, true).is_err());
        assert_eq!(fs::read_to_string(&p)?, "someone else");
        fs::remove_file(&p)?;
        fs::write(j.dir.join("1.bin"), "bad")?;
        assert!(j.restore(1, false).is_err());
        assert!(!p.exists());
        Ok(())
    }
}
