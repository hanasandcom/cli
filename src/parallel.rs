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
        ensure!(
            Command::new("git")
                .current_dir(root)
                .args(["apply", "--whitespace=nowarn"])
                .arg(patch)
                .status()?
                .success(),
            "Conflict"
        );
    }
    Ok(())
}
pub(super) fn run(account: &str, root: &Path, args: &str) -> Result<()> {
    ensure!(!crate::remote::active(), "Switch to local first");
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
    while jobs.iter().any(|(_, d, _)| state(d) == ACTIVE) {
        if crate::interrupt::cancelled() {
            for (_, d, _) in &jobs {
                write(d, "cancel", "1")?;
            }
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    for (tree, dir, id) in jobs {
        let status = state(&dir);
        if status == "done" && !crate::interrupt::cancelled() {
            match merge(root, &tree, &base) {
                Ok(()) => {
                    println!("{id}  merged");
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
        println!("{id}  {status}  {}", tree.display())
    }
    Ok(())
}
#[test]
fn merge_or_keep() -> Result<()> {
    let d = tempfile::tempdir()?;
    let root = d.path();
    git(root, &["init", "-q"])?;
    fs::write(root.join("a"), "old\n")?;
    git(root, &["add", "a"])?;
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
    merge(root, &tree, &base)?;
    fs::write(tree.join("a"), "second\n")?;
    assert!(merge(root, &tree, &base).is_err());
    assert_eq!(fs::read_to_string(root.join("a"))?, "first\n");
    Ok(())
}
