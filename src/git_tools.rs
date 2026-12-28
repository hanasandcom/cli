use anyhow::{ensure, Context, Result};
use std::process::Command;

fn invoke(program: &str, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new(program);
    cmd.env("GIT_TERMINAL_PROMPT", "0")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_EDITOR", "false")
        .args(args);
    let out = crate::coding::capture(&mut cmd, 120, 65536, false)
        .with_context(|| format!("{program} {} failed", args[0]))?;
    Ok(if out.trim().is_empty() {
        "Done".into()
    } else {
        out
    })
}
fn git(args: &[&str]) -> Result<String> {
    invoke("git", args)
}
fn branch(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && !name.starts_with('-')
            && !name.contains(char::is_whitespace)
            && !name.chars().any(char::is_control),
        "Invalid branch"
    );
    git(&["check-ref-format", "--branch", name])?;
    Ok(())
}
fn selected(text: &str, side: &str) -> Result<String> {
    ensure!(
        matches!(side, "ours" | "theirs" | "both"),
        "git resolve ours|theirs|both PATH"
    );
    let mut state = 0;
    let mut result = String::new();
    let mut blocks = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with("<<<<<<< ") {
            ensure!(state == 0, "Nested conflict");
            state = 1;
        } else if line.starts_with("||||||| ") {
            ensure!(state == 1, "Invalid base");
            state = 2;
        } else if line.trim_end_matches(['\r', '\n']) == "=======" && state != 0 {
            ensure!(matches!(state, 1 | 2), "Invalid conflict");
            state = 3;
        } else if line.starts_with(">>>>>>> ") {
            ensure!(state == 3, "Invalid conflict");
            state = 0;
            blocks += 1;
        } else if state == 0 || state == 1 && side != "theirs" || state == 3 && side != "ours" {
            result.push_str(line)
        }
    }
    ensure!(
        state == 0 && blocks > 0,
        "Expected complete conflict markers"
    );
    Ok(result)
}
fn resolve(arg: &str) -> Result<String> {
    let (side, raw) = arg
        .split_once(' ')
        .context("git resolve ours|theirs|both PATH")?;
    ensure!(
        !raw.is_empty() && !raw.starts_with(':') && !raw.contains(['*', '?', '[']),
        "Expected one file"
    );
    let path = std::path::absolute(raw)?;
    ensure!(
        path.symlink_metadata()?.is_file(),
        "Expected a regular file"
    );
    crate::actions::check_target(
        &path,
        &crate::auth::session_path()?,
        &crate::history::root()?,
    )?;
    ensure!(
        !git(&["ls-files", "--unmerged", "--", raw])?.is_empty(),
        "No conflict for that file"
    );
    let before = crate::actions::read_text(&path)?;
    let after = selected(&before, side)?;
    crate::checkpoints::change(&path, Some(before.as_bytes()), Some(after.as_bytes()))?;
    crate::actions::verify_write(&path, Some(after.as_bytes()))?;
    crate::display::diff(Some(&before), Some(&after));
    Ok(format!("Review and stage {raw:?}"))
}
fn create(title: &str) -> Result<String> {
    ensure!(!title.trim().is_empty(), "git pr create TITLE");
    let head = git(&["branch", "--show-current"])?;
    let head = head.trim();
    branch(head)?;
    let upstream =
        git(&["rev-parse", "--verify", "@{upstream}"]).context("Push your branch first")?;
    ensure!(
        upstream.trim() == git(&["rev-parse", "HEAD"])?.trim(),
        "Push your latest commit first"
    );
    invoke(
        "gh",
        &[
            "pr", "create", "--head", head, "--title", title, "--body", "",
        ],
    )
}
pub fn command(prompt: &str) -> Result<bool> {
    let Some(raw) = prompt
        .strip_prefix('/')
        .unwrap_or(prompt)
        .strip_prefix("git ")
    else {
        return Ok(false);
    };
    let (op, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    if !matches!(
        op,
        "branches"
            | "branch"
            | "switch"
            | "stage"
            | "commit"
            | "publish"
            | "pr"
            | "conflicts"
            | "resolve"
    ) {
        return Ok(false);
    }
    ensure!(!crate::remote::active(), "Switch to local first");
    let result = match op {
        "branches" | "branch" if arg.is_empty() => git(&["branch", "--list", "--no-color"])?,
        "branch" | "switch" => {
            branch(arg)?;
            if op == "branch" {
                git(&["switch", "-c", arg])?
            } else {
                git(&["switch", arg])?
            }
        }
        "stage" => {
            ensure!(
                !arg.is_empty() && std::path::Path::new(arg).is_file(),
                "git stage PATH"
            );
            git(&["--literal-pathspecs", "add", "--", arg])?
        }
        "commit" => {
            ensure!(!arg.trim().is_empty(), "git commit MESSAGE");
            git(&["commit", "-m", arg])?
        }
        "publish" if arg.is_empty() => {
            let name = git(&["branch", "--show-current"])?;
            let name = name.trim();
            branch(name)?;
            git(&["push", "--set-upstream", "origin", name])?
        }
        "pr" if arg.is_empty() || arg == "list" => invoke("gh", &["pr", "list"])?,
        "pr" if arg.starts_with("create ") => create(&arg[7..])?,
        "pr" if arg.parse::<u64>().is_ok() => invoke("gh", &["pr", "view", arg])?,
        "conflicts" if arg.is_empty() => {
            let files = git(&["diff", "--name-only", "--diff-filter=U"])?;
            if files == "Done" {
                "No conflicts.".into()
            } else {
                files
            }
        }
        "resolve" => resolve(arg)?,
        _ => anyhow::bail!("Use git pr [NUMBER|create TITLE], git publish or git conflicts"),
    };
    crate::display::result(&result);
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conflict_sides() {
        let s = "a\n<<<<<<< HEAD\nours\n||||||| base\nold\n=======\ntheirs\n>>>>>>> other\nend\n";
        assert_eq!(selected(s, "ours").unwrap(), "a\nours\nend\n");
        assert_eq!(selected(s, "theirs").unwrap(), "a\ntheirs\nend\n");
        assert_eq!(selected(s, "both").unwrap(), "a\nours\ntheirs\nend\n");
        assert!(selected("<<<<<<< HEAD\nx", "ours").is_err());
        assert!(selected("x", "ours").is_err());
    }
    #[test]
    fn reject_options() {
        assert!(branch("--detach").is_err());
        assert!(branch("foo bar").is_err());
    }
}
