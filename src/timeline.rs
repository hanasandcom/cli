use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{path::Path, process::Command};
struct Tree<'a>(&'a Path);
impl Tree<'_> {
    fn git(&self, args: &[&str]) -> Result<String> {
        let out = Command::new("git")
            .current_dir(self.0)
            .args(args)
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            crate::printable(&String::from_utf8_lossy(&out.stderr))
        );
        Ok(String::from_utf8(out.stdout)?.trim().to_string())
    }
    fn prefix(&self) -> String {
        format!(
            "refs/hanasand/{:x}/",
            Sha256::digest(self.0.as_os_str().as_encoded_bytes())
        )
    }
    fn list(&self) -> Result<Vec<String>> {
        Ok(self
            .git(&["for-each-ref", "--format=%(refname)", &self.prefix()])?
            .lines()
            .map(String::from)
            .collect())
    }
    fn save(&self) -> Result<String> {
        let tmp = tempfile::tempdir()?;
        let mut tree = String::new();
        for args in [
            &["read-tree", "HEAD"][..],
            &["add", "-A", "--", "."],
            &["write-tree"],
        ] {
            let output = Command::new("git")
                .current_dir(self.0)
                .env("GIT_INDEX_FILE", tmp.path().join("idx"))
                .args(args)
                .output()?;
            ensure!(
                output.status.success(),
                "Snapshot failed · check Git status"
            );
            tree = String::from_utf8(output.stdout)?.trim().into();
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        self.git(&[
            "update-ref",
            &format!("{}{stamp:032}", self.prefix()),
            &tree,
        ])?;
        Ok(tree)
    }
    fn restore(&self, target: &str) -> Result<()> {
        let before = self.save()?;
        let patch = tempfile::NamedTempFile::new()?;
        let diff = Command::new("git")
            .current_dir(self.0)
            .args([
                "diff",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                &before,
                target,
            ])
            .stdout(patch.reopen()?)
            .status()?;
        ensure!(diff.success(), "Cannot compare snapshots");
        if patch.as_file().metadata()?.len() > 0 {
            let result = Command::new("git")
                .current_dir(self.0)
                .args(["apply", "--whitespace=nowarn"])
                .arg(patch.path())
                .status()?;
            ensure!(result.success(), "Restore conflict");
        }
        Ok(())
    }
}
pub fn capture() {
    if crate::remote::active() {
        return;
    }
    if let Ok(root) = std::env::current_dir() {
        if !root.join(".git").exists() {
            return;
        }
        let tree = Tree(&root);
        if tree
            .git(&["config", "--local", "--bool", "hanasand.timeline"])
            .as_deref()
            .is_ok_and(|v| v == "true")
        {
            if let Err(e) = tree.save() {
                eprintln!("{e}")
            }
        }
    }
}
pub fn command(input: &str) -> Result<bool> {
    let (op, arg) = input
        .trim_start_matches('/')
        .split_once(' ')
        .unwrap_or((input.trim_start_matches('/'), ""));
    if !matches!(op, "timeline" | "rewind") {
        return Ok(false);
    }
    let root = std::env::current_dir()?;
    ensure!(
        !crate::remote::active() && root.join(".git").exists(),
        "Open a local Git root"
    );
    let tree = Tree(&root);
    match (op, arg) {
        ("timeline", "on" | "off") => {
            tree.git(&[
                "config",
                "--local",
                "hanasand.timeline",
                if arg == "on" { "true" } else { "false" },
            ])?;
            println!("Timeline {arg}")
        }
        ("timeline", "") => {
            let entries = tree.list()?;
            if entries.is_empty() {
                println!("No snapshots")
            }
            for (i, id) in entries.iter().enumerate() {
                let time =
                    id.rsplit('/').next().unwrap_or_default().parse::<u128>()? / 1_000_000_000;
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs();
                println!("{}  {}s ago", i + 1, now.saturating_sub(time as u64))
            }
        }
        ("rewind", n) => {
            let entries = tree.list()?;
            let target = entries
                .get(n.parse::<usize>()?.wrapping_sub(1))
                .context("Unknown snapshot")?;
            tree.restore(target)?;
            println!("Restored {n} · undo with rewind {}", entries.len() + 1)
        }
        _ => anyhow::bail!("timeline on | off · rewind N"),
    }
    Ok(true)
}
#[test]
fn reversible() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let t = Tree(tmp.path());
    t.git(&["init", "-q"])?;
    t.git(&[
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.org",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-qm",
        "start",
    ])?;
    let file = tmp.path().join("a");
    std::fs::write(&file, "a")?;
    let first = t.save()?;
    std::fs::write(&file, "b")?;
    t.restore(&first)?;
    assert_eq!(std::fs::read_to_string(&file)?, "a");
    t.restore(&t.list()?[1])?;
    assert_eq!(std::fs::read_to_string(file)?, "b");
    assert!(t.git(&["ls-files"])?.is_empty());
    Ok(())
}
