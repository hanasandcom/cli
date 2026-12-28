use super::*;
fn git(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").current_dir(root).args(args).output()?;
    ensure!(
        out.status.success(),
        "{}",
        printable(&String::from_utf8_lossy(&out.stderr))
    );
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
fn merge(root: &Path, tree: &Path, base: &str) -> Result<()> {
    ensure!(git(root, &["rev-parse", "HEAD"])? == base, "Branch moved");
    let tmp = tempfile::tempdir()?;
    let patch = tmp.path().join("changes");
    let index = tmp.path().join("index");
    for args in [
        vec!["read-tree", base],
        vec!["add", "-A", "--", "."],
        vec![
            "diff",
            "--cached",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            base,
        ],
    ] {
        let mut cmd = Command::new("git");
        cmd.current_dir(tree)
            .env("GIT_INDEX_FILE", &index)
            .args(&args);
        if args[0] == "diff" {
            cmd.stdout(File::create(&patch)?);
        }
        ensure!(cmd.status()?.success(), "Patch failed");
    }
    if patch.metadata()?.len() > 0 {
        let shadow = tmp.path().join("shadow");
        let run = |args: &[&str]| -> Result<Vec<u8>> {
            let out = Command::new("git")
                .current_dir(root)
                .env("GIT_INDEX_FILE", &shadow)
                .args(args)
                .output()?;
            ensure!(out.status.success(), "Conflict");
            Ok(out.stdout)
        };
        run(&["read-tree", base])?;
        run(&["add", "-A", "--", "."])?;
        let current = String::from_utf8(run(&["write-tree"])?)?;
        if run(&[
            "apply",
            "--cached",
            "--3way",
            "--whitespace=nowarn",
            patch.to_str().context("Path")?,
        ])
        .is_err()
        {
            resolve_index(root, &shadow, &run)?;
        }
        let delta = run(&[
            "diff",
            "--cached",
            "--binary",
            "--no-ext-diff",
            "--no-textconv",
            current.trim(),
        ])?;
        if !delta.is_empty() {
            fs::write(&patch, delta)?;
            ensure!(
                Command::new("git")
                    .current_dir(root)
                    .args(["apply", "--whitespace=nowarn"])
                    .arg(&patch)
                    .status()?
                    .success(),
                "Conflict"
            )
        }
    }
    Ok(())
}
pub(super) fn run(account: &str, root: &Path, args: &str) -> Result<()> {
    ensure!(!crate::remote::active(), "Switch to local first");
    execute(account, root, args).map(|_| ())
}
pub(crate) fn auto(account: &str, tasks: &[String]) -> Option<Result<crate::agents::Report>> {
    if !crate::policy::direct()
        || account.is_empty()
        || crate::remote::active()
        || !(2..=4).contains(&tasks.len())
        || tasks.iter().any(|t| t.contains('|'))
    {
        return None;
    }
    let root = env::current_dir().ok()?;
    if !root.join(".git").exists()
        || !git(&root, &["status", "--porcelain"]).ok()?.is_empty()
        || git(&root, &["rev-parse", "HEAD"]).is_err()
    {
        return None;
    }
    Some(
        execute(account, &root, &tasks.join("|")).map(|text| crate::agents::Report {
            replies: text.clone(),
            #[cfg(test)]
            transcript: text,
        }),
    )
}
fn execute(account: &str, root: &Path, args: &str) -> Result<String> {
    let mut report = String::new();
    let tasks = args.split('|').map(str::trim).collect::<Vec<_>>();
    ensure!(
        (2..=4).contains(&tasks.len()) && tasks.iter().all(|s| !s.is_empty()),
        "parallel TASK | TASK"
    );
    let parent = root_in(account, root)?;
    ensure!(
        git(root, &["rev-parse", "--show-prefix"])?.is_empty(),
        "Open the repository root"
    );
    let base = git(root, &["rev-parse", "HEAD"])?;
    let mut jobs = vec![];
    for task in tasks {
        let full=crate::goal::active().map(|goal|format!("Original request for context only: {goal:?}. Complete only this assignment: {task}"));
        let task = full.as_deref().unwrap_or(task);
        let tree = parent.join(format!("tree-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&parent)?;
        git(
            root,
            &[
                "worktree",
                "add",
                "--detach",
                tree.to_str().context("Invalid path")?,
                &base,
            ],
        )?;
        let dir = root_in(account, &tree)?;
        let id = submit_id(
            &dir,
            task,
            "Use this isolated worktree. Leave changes uncommitted.",
            &tree,
        )?;
        jobs.push((tree, dir.join(&id), id));
    }
    use std::io::IsTerminal;
    let mut last = String::new();
    while jobs.iter().any(|(_, d, _)| state(d) == ACTIVE) {
        if std::io::stdout().is_terminal() {
            let next = jobs
                .iter()
                .enumerate()
                .map(|(i, (_, d, _))| {
                    format!(
                        "{} {} {}",
                        ["◆", "●", "▲", "✦"][i],
                        read(d, "progress"),
                        dashboard::summary(d)
                    )
                })
                .collect::<Vec<_>>()
                .join("  ");
            if next != last {
                let width = crossterm::terminal::size().map_or(80, |s| s.0 as usize);
                print!(
                    "\r\x1b[2K{}",
                    crate::nav::clip(&printable(&next), width.saturating_sub(1).max(1))
                );
                std::io::stdout().flush()?;
                last = next;
            }
        }
        if crate::interrupt::cancelled() {
            for (_, d, _) in &jobs {
                write(d, "cancel", "1")?;
            }
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    if !last.is_empty() {
        print!("\r\x1b[2K")
    }
    for (tree, dir, id) in jobs {
        let status = state(&dir);
        if status == "done" && !crate::interrupt::cancelled() {
            match merge(root, &tree, &base) {
                Ok(()) => {
                    println!("{id}  merged");
                    let log = read(&dir, "log");
                    report.push_str(&format!(
                        "{id} merged\n{}\n",
                        &log[log.ceil_char_boundary(log.len().saturating_sub(2400))..]
                    ));
                    if git(&tree, &["rev-parse", "HEAD"])? == base
                        && git(&tree, &["status", "--porcelain", "--ignored"])?.is_empty()
                    {
                        git(root, &["worktree", "remove", tree.to_str().unwrap()])?;
                    } else {
                        println!("Worktree  {}", tree.display())
                    }
                    continue;
                }
                Err(e) => eprintln!("{id}  {e}"),
            }
        }
        report.push_str(&format!(
            "Failed: {id} {status} unmerged at {}\n",
            tree.display()
        ));
        println!("{id}  {status}  {}", tree.display())
    }
    Ok(report)
}
#[test]
fn merge_or_keep() -> Result<()> {
    let d = tempfile::tempdir()?;
    let root = d.path();
    git(root, &["init", "-q"])?;
    fs::write(root.join("a"), "old\n")?;
    fs::write(root.join("b"), "1\n2\n3\n4\n")?;
    git(root, &["add", "a", "b"])?;
    git(
        root,
        &[
            "-c",
            "user.email=test@example.org",
            "-c",
            "user.name=test",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "base",
        ],
    )?;
    let base = git(root, &["rev-parse", "HEAD"])?;
    let t = tempfile::tempdir()?;
    let tree = t.path().join("work");
    git(
        root,
        &["worktree", "add", "--detach", tree.to_str().unwrap(), &base],
    )?;
    fs::write(tree.join("a"), "first\n")?;
    fs::write(root.join("b"), "one\n2\n3\n4\n")?;
    fs::write(tree.join("b"), "1\n2\n3\nfour\n")?;
    merge(root, &tree, &base)?;
    assert_eq!(fs::read_to_string(root.join("b"))?, "one\n2\n3\nfour\n");
    fs::write(tree.join("b"), "1\ntwo\n3\nfour\n")?;
    merge(root, &tree, &base)?;
    assert_eq!(fs::read_to_string(root.join("b"))?, "one\ntwo\n3\nfour\n");
    fs::write(tree.join("a"), "second\n")?;
    assert!(merge(root, &tree, &base).is_err());
    assert_eq!(fs::read_to_string(root.join("a"))?, "first\n");
    Ok(())
}

// Local in-process workers use the same conflict-aware merge as detached workers.
// Keep worktrees containing failed or conflicting work for manual recovery.
pub(crate) struct Trees {
    root: PathBuf,
    base: String,
    paths: Vec<PathBuf>,
}
impl Trees {
    pub fn create(count: usize) -> Result<Option<Self>> {
        if count < 2 || !crate::policy::direct() || crate::remote::active() {
            return Ok(None);
        }
        let root = env::current_dir()?;
        if !root.join(".git").exists()
            || git(&root, &["status", "--porcelain"]).map_or(true, |value| !value.is_empty())
        {
            return Ok(None);
        }
        let Ok(base) = git(&root, &["rev-parse", "HEAD"]) else {
            return Ok(None);
        };
        let mut trees = Self {
            root,
            base,
            paths: Vec::new(),
        };
        for _ in 0..count {
            let tree = env::temp_dir()
                .canonicalize()?
                .join(format!("hanasand-worker-{}", uuid::Uuid::new_v4()));
            git(
                &trees.root,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--detach",
                    tree.to_str().context("Invalid path")?,
                    &trees.base,
                ],
            )?;
            trees.paths.push(tree)
        }
        Ok(Some(trees))
    }
    pub fn path(&self, i: usize) -> &Path {
        &self.paths[i]
    }
    pub fn finish(&self, i: usize) -> Result<()> {
        let tree = self.path(i);
        ensure!(!crate::interrupt::cancelled(), "Cancelled");
        ensure!(
            git(tree, &["rev-parse", "HEAD"])? == self.base,
            "Worker changed HEAD"
        );
        merge(&self.root, tree, &self.base)?;
        // Remove only our disposable tree after applying its complete tracked/untracked patch.
        if git(
            tree,
            &["ls-files", "--others", "--ignored", "--exclude-standard"],
        )?
        .is_empty()
        {
            git(
                &self.root,
                &[
                    "worktree",
                    "remove",
                    "--force",
                    tree.to_str().context("Invalid path")?,
                ],
            )?;
        } else {
            println!("Worktree {}", tree.display())
        }
        Ok(())
    }
}
impl Drop for Trees {
    fn drop(&mut self) {
        for tree in self.paths.iter().filter(|p| p.exists()) {
            if git(tree, &["status", "--porcelain", "--ignored"]).is_ok_and(|x| x.is_empty())
                && git(tree, &["rev-parse", "HEAD"]).is_ok_and(|x| x == self.base)
            {
                let _ = git(&self.root, &["worktree", "remove", &tree.to_string_lossy()]);
            } else {
                eprintln!("Retained {}", tree.display())
            }
        }
    }
}
// Git reports adjacent line edits as one conflict. Resolve only when line
// positions are stable and every changed line has a single agreed value.
fn reconcile(base: &str, ours: &str, theirs: &str) -> Result<String> {
    let lines = |s: &str| {
        s.split_inclusive('\n')
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let (b, o, t) = (lines(base), lines(ours), lines(theirs));
    ensure!(
        o.len() == b.len() && t.len() == b.len(),
        "Structural conflict"
    );
    let mut merged = String::new();
    for ((b, o), t) in b.iter().zip(&o).zip(&t) {
        ensure!(o == b || t == b || t == o, "Conflicting edits");
        merged.push_str(if o == b { t } else { o });
    }
    Ok(merged)
}

fn resolve_index(
    root: &Path,
    index: &Path,
    run: &impl Fn(&[&str]) -> Result<Vec<u8>>,
) -> Result<()> {
    let paths = String::from_utf8(run(&["diff", "--name-only", "--diff-filter=U", "-z"])?)?;
    ensure!(!paths.is_empty(), "Patch rejected");
    for path in paths.split_terminator('\0') {
        let mut files = vec![];
        let mut mode = String::new();
        let literal = format!(":(literal){path}");
        let entries = String::from_utf8(run(&["ls-files", "-u", "-z", "--", &literal])?)?;
        for row in entries.split_terminator('\0') {
            let fields = row
                .split_once('\t')
                .context("Bad entry")?
                .0
                .split_whitespace()
                .collect::<Vec<_>>();
            ensure!(
                fields.len() == 3
                    && fields[2] == (files.len() + 1).to_string()
                    && matches!(fields[0], "100644" | "100755"),
                "Structural conflict"
            );
            ensure!(mode.is_empty() || mode == fields[0], "Mode conflict");
            mode = fields[0].into();
            let data = run(&["cat-file", "blob", fields[1]])?;
            ensure!(
                data.len() <= 1048576 && !data.contains(&0),
                "Binary conflict"
            );
            files.push(String::from_utf8(data)?);
        }
        ensure!(files.len() == 3, "Missing side");
        let merged = reconcile(&files[0], &files[1], &files[2])?;
        let file = index.with_extension("resolution");
        fs::write(&file, merged)?;
        let hash = git(
            root,
            &["hash-object", "-w", "--", file.to_str().context("Path")?],
        )?;
        run(&["update-index", "--add", "--cacheinfo", &mode, &hash, path])?;
    }
    run(&["write-tree"])?;
    Ok(())
}
#[test]
fn adjacent_edits() {
    assert_eq!(reconcile("a\nb\n", "A\nb\n", "a\nB\n").unwrap(), "A\nB\n");
    assert!(reconcile("a", "b", "c").is_err());
    assert!(reconcile("a", "b\nc", "a").is_err());
}
