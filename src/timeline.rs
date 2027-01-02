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
    fn snapshot(&self) -> Result<String> {
        let tmp = tempfile::tempdir()?;
        let mut tree = String::new();
        let initial = if self.git(&["rev-parse", "--verify", "HEAD"]).is_ok() {
            "HEAD"
        } else {
            "--empty"
        };
        for args in [
            &["read-tree", initial][..],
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
        Ok(tree)
    }
    fn save(&self) -> Result<String> {
        let tree = self.snapshot()?;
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
        self.apply(&before, target)
    }
    fn apply(&self, before: &str, target: &str) -> Result<()> {
        let patch = tempfile::NamedTempFile::new()?;
        let diff = Command::new("git")
            .current_dir(self.0)
            .args([
                "diff",
                "--binary",
                "--no-ext-diff",
                "--no-textconv",
                before,
                target,
            ])
            .stdout(patch.reopen()?)
            .status()?;
        ensure!(diff.success(), "Cannot compare snapshots");
        if patch.as_file().metadata()?.len() > 0 {
            let now = self.snapshot()?;
            if now != before {
                let paths = |a: &str, b: &str| -> Result<std::collections::HashSet<Vec<u8>>> {
                    let output = Command::new("git")
                        .current_dir(self.0)
                        .args(["diff", "--no-renames", "--name-only", "-z", a, b])
                        .output()?;
                    ensure!(output.status.success(), "Cannot compare paths");
                    Ok(output
                        .stdout
                        .split(|b| *b == 0)
                        .filter(|p| !p.is_empty())
                        .map(|p| p.to_vec())
                        .collect())
                };
                ensure!(
                    paths(before, target)?.is_disjoint(&paths(before, &now)?),
                    "Restore conflict: edited task files"
                );
            }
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
#[derive(Default)]
struct Stack {
    undo: Vec<(String, String)>,
    redo: Vec<(String, String)>,
}
impl Stack {
    fn step(&mut self, t: &Tree<'_>, redo: bool) -> Result<()> {
        let (src, dst) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let (before, after) = src.last().context("No task checkpoint")?;
        if redo {
            t.apply(before, after)?
        } else {
            t.apply(after, before)?
        }
        dst.push(src.pop().unwrap());
        Ok(())
    }
}
thread_local! {
 static TASKS:std::cell::RefCell<std::collections::HashMap<std::path::PathBuf,Stack>>=std::cell::RefCell::default();
}
pub struct Task(std::path::PathBuf, String);
impl Task {
    pub(crate) fn patch_for_review(&self) -> Result<String> {
        let current = Tree(&self.0).snapshot()?;
        if current == self.1 {
            return Ok(String::new());
        }
        let paths = [
            "*.rs", "*.py", "*.go", "*.ts", "*.js", "*.jsx", "*.tsx", "*.css", "*.html", "*.swift",
            "*.c", "*.cpp", "*.cs", "*.java", "*.kt", "*.sh", "*.sql", "*.rb", "*.vue", "*.svelte",
            "*.md", "*.dart", "*.mjs", "*.cjs",
        ];
        let output = Command::new("git")
            .current_dir(&self.0)
            .args([
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--unified=2",
                &self.1,
                &current,
                "--",
            ])
            .args(paths)
            .output()?;
        ensure!(output.status.success(), "Review diff unavailable");
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
    pub fn child(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let t = Tree(&root);
        ensure!(
            !t.git(&["config", "--local", "--bool", "hanasand.timeline"])
                .is_ok_and(|v| v == "false"),
            "Checkpoints disabled in selected checkout"
        );
        let before = t.save()?;
        Ok(Self(root, before))
    }
    pub fn check_child(&self, verified: &mut Option<String>) -> Result<()> {
        ensure!(
            self.0.canonicalize()? == self.0 && self.0.join(".git").symlink_metadata()?.is_dir(),
            "Selected checkout changed"
        );
        let current = Tree(&self.0).snapshot()?;
        if verified.as_ref() == Some(&current) {
            return Ok(());
        }
        *verified = None;
        self.verify_tree(&current)
            .with_context(|| format!("Checkout {:?} failed verification", self.0.file_name()))?;
        ensure!(
            current == Tree(&self.0).snapshot()?,
            "Checkout changed during checks. Inspect the diff."
        );
        *verified = Some(current);
        Ok(())
    }
    pub fn verify(&self) -> Result<()> {
        let current = Tree(&self.0).snapshot()?;
        self.verify_tree(&current)
    }
    fn verify_tree(&self, current: &str) -> Result<()> {
        if self.1 == current {
            return Ok(());
        }
        let diff = |flag: &str| {
            Command::new("git")
                .current_dir(&self.0)
                .args([
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    flag,
                    &self.1,
                    current,
                    "--",
                ])
                .output()
        };
        let check = diff("--check")?;
        ensure!(
            check.status.success(),
            "Patch check failed: {}",
            crate::printable(&String::from_utf8_lossy(&check.stdout))
                .chars()
                .take(1500)
                .collect::<String>()
        );
        let paths = diff("--name-only")?;
        ensure!(paths.status.success(), "Cannot list changes");
        let checks = String::from_utf8_lossy(&paths.stdout)
            .lines()
            .filter_map(|s| crate::project::test_command(&self.0, Path::new(s)))
            .collect::<std::collections::BTreeSet<_>>();
        for cmd in checks {
            ensure!(!crate::interrupt::cancelled(), "Cancelled");
            let timeout = std::time::Duration::from_secs(120);
            let output = if self.0 == std::env::current_dir()? {
                crate::coding::recover(cmd, crate::actions::run(cmd, timeout)?)
            } else {
                println!("Checking {:?} · {cmd}", self.0.file_name());
                crate::actions::run_stream(cmd, timeout, None, Some(&self.0), None)?
            };
            let output = crate::project::verified_report(cmd, output);
            ensure!(
                output.starts_with("Success\n"),
                "{cmd}\n{}",
                output.chars().take(3000).collect::<String>()
            );
        }
        Ok(())
    }
}
impl Drop for Task {
    fn drop(&mut self) {
        let Ok(after) = Tree(&self.0).save() else {
            return;
        };
        if after == self.1 {
            return;
        }
        TASKS.with_borrow_mut(|all| {
            let stack = all.entry(self.0.clone()).or_default();
            stack.undo.push((self.1.clone(), after));
            stack.redo.clear();
        })
    }
}
pub fn capture() -> Option<Task> {
    if crate::remote::active() {
        return None;
    }
    let root = std::env::current_dir().ok()?;
    if !root.join(".git").exists() {
        return None;
    }
    let t = Tree(&root);
    if t.git(&["config", "--local", "--bool", "hanasand.timeline"])
        .is_ok_and(|s| s == "false")
    {
        return None;
    }
    let before = t.save().ok()?;
    Some(Task(root, before))
}
pub fn command(input: &str) -> Result<bool> {
    let (op, arg) = input
        .trim_start_matches('/')
        .split_once(' ')
        .unwrap_or((input.trim_start_matches('/'), ""));
    if matches!(op, "undo" | "redo") && arg.is_empty() && !crate::remote::active() {
        let path = std::env::current_dir()?;
        return TASKS.with_borrow_mut(|all| {
            let Some(stack) = all.get_mut(&path) else {
                if op == "redo" {
                    println!("Nothing to redo");
                    return Ok(true);
                }
                return Ok(false);
            };
            stack.step(&Tree(&path), op == "redo")?;
            println!("{}", if op == "undo" { "Undone" } else { "Redone" });
            Ok(true)
        });
    }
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
    let mut stack = Stack::default();
    stack.undo.push((first, t.save()?));
    let extra = tmp.path().join("other");
    std::fs::write(&extra, "keep")?;
    stack.step(&t, false)?;
    assert_eq!(std::fs::read_to_string(tmp.path().join("a"))?, "a");
    stack.step(&t, true)?;
    assert_eq!(std::fs::read_to_string(tmp.path().join("a"))?, "b");
    assert_eq!(std::fs::read_to_string(extra)?, "keep");
    let guard = Task(tmp.path().to_owned(), t.snapshot()?);
    std::fs::write(tmp.path().join("a"), "bad  \n")?;
    assert!(guard.verify().is_err());
    std::fs::write(tmp.path().join("a"), "clean\n")?;
    guard.verify()?;
    Ok(())
}

#[test]
fn unborn_conflict() -> Result<()> {
    let d = tempfile::tempdir()?;
    let tree = Tree(d.path());
    tree.git(&["init", "-q"])?;
    let start = tree.save()?;
    let file = d.path().join("file");
    std::fs::write(&file, "first")?;
    let end = tree.save()?;
    std::fs::write(&file, "later")?;
    assert!(tree.apply(&end, &start).is_err());
    assert_eq!(std::fs::read_to_string(file)?, "later");
    Ok(())
}

#[test]
fn coordinated_check_preserves_index() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let t = Tree(tmp.path());
    t.git(&["init", "-q"])?;
    std::fs::write(tmp.path().join("a.txt"), "original\n")?;
    t.git(&["add", "a.txt"])?;
    let before = t.git(&["write-tree"])?;
    let task = Task::child(tmp.path())?;
    std::fs::write(tmp.path().join("a.txt"), "edited  \n")?;
    let mut verified = None;
    assert!(task.check_child(&mut verified).is_err());
    assert!(verified.is_none());
    std::fs::write(tmp.path().join("a.txt"), "edited\n")?;
    task.check_child(&mut verified)?;
    assert!(verified.is_some());
    task.check_child(&mut verified)?;
    std::fs::write(tmp.path().join("a.txt"), "broken  \n")?;
    assert!(task.check_child(&mut verified).is_err());
    assert!(verified.is_none());
    assert_eq!(before, t.git(&["write-tree"])?);
    Ok(())
}
