//! Read manifest names without executing project code. Only explicit setup runs installers.
use anyhow::{bail, ensure, Result};
use std::{env, path::Path, process::Command, time::Duration};
#[derive(Debug)]
struct Plan {
    kind: &'static str,
    manifest: &'static str,
    tool: &'static str,
    steps: Vec<&'static str>,
}
fn detect(root: &Path) -> Vec<Plan> {
    let has = |s: &str| root.join(s).symlink_metadata().is_ok_and(|m| m.is_file());
    let mut out = Vec::new();
    let mut add = |kind, manifest, tool, steps| {
        out.push(Plan {
            kind,
            manifest,
            tool,
            steps,
        })
    };
    if has("package.json") {
        let choices = [
            ("pnpm-lock.yaml", "pnpm", "pnpm install --frozen-lockfile"),
            ("bun.lock", "bun", "bun install --frozen-lockfile"),
            ("bun.lockb", "bun", "bun install --frozen-lockfile"),
            ("yarn.lock", "yarn", "yarn install --frozen-lockfile"),
            ("package-lock.json", "npm", "npm ci"),
            ("npm-shrinkwrap.json", "npm", "npm ci"),
        ];
        let mut locks = choices.iter().filter(|(path, _, _)| has(path));
        if let Some(&(file, tool, step)) = locks.next() {
            if locks.any(|(_, other, _)| tool != *other) {
                add("node", "package.json", "multiple lockfiles", vec![])
            } else {
                add("node", file, tool, vec![step])
            }
        } else {
            add("node", "package.json", "npm", vec!["npm install"])
        }
    }
    if has("Cargo.toml") {
        add(
            "rust",
            "Cargo.toml",
            "cargo",
            vec![if has("Cargo.lock") {
                "cargo fetch --locked"
            } else {
                "cargo fetch"
            }],
        )
    }
    if has("go.mod") {
        add("go", "go.mod", "go", vec!["go mod download"])
    }
    if has("pyproject.toml") && has("uv.lock") {
        add("python", "uv.lock", "uv", vec!["uv sync --frozen"])
    } else if has("pyproject.toml") && has("poetry.lock") {
        add("python", "poetry.lock", "poetry", vec!["poetry install"])
    } else if has("requirements.txt") || has("pyproject.toml") {
        let req = has("requirements.txt");
        let venv = if cfg!(windows) {
            "python -m venv .venv"
        } else {
            "python3 -m venv .venv"
        };
        let pip = match (cfg!(windows), req) {
            (true, true) => r".\.venv\Scripts\python.exe -m pip install -r requirements.txt",
            (true, false) => r".\.venv\Scripts\python.exe -m pip install .",
            (false, true) => ".venv/bin/python -m pip install -r requirements.txt",
            (false, false) => ".venv/bin/python -m pip install .",
        };
        let mut steps = Vec::new();
        if !has(".venv/pyvenv.cfg") {
            steps.push(venv)
        }
        steps.push(pip);
        add(
            "python",
            if req {
                "requirements.txt"
            } else {
                "pyproject.toml"
            },
            if cfg!(windows) { "python" } else { "python3" },
            steps,
        );
    }
    if has("Gemfile") {
        add(
            "ruby",
            "Gemfile",
            "bundle",
            vec!["bundle install --path vendor/bundle"],
        )
    }
    if has("composer.json") {
        add(
            "php",
            "composer.json",
            "composer",
            vec!["composer install --no-interaction"],
        )
    }
    if has("flake.nix") {
        add(
            "nix",
            "flake.nix",
            "nix",
            vec!["nix develop --command true"],
        )
    } else if has("shell.nix") {
        add(
            "nix",
            "shell.nix",
            "nix-shell",
            vec!["nix-shell --run true"],
        )
    }
    out
}
fn available(tool: &str) -> bool {
    let Some(paths) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&paths).any(|dir| {
        let p = dir.join(tool);
        p.is_file()
            || cfg!(windows)
                && ["exe", "cmd", "bat"]
                    .iter()
                    .any(|ext| p.with_extension(ext).is_file())
    })
}
pub fn context(root: &Path) -> String {
    let list = detect(root)
        .into_iter()
        .map(|p| format!("{} ({})", p.kind, p.tool))
        .collect::<Vec<_>>()
        .join(", ");
    if list.is_empty() {
        return String::new();
    }
    format!(
        "\nDetected project tools: {list}. Only install dependencies when explicitly requested."
    )
}
pub fn apply(cmd: &mut Command, root: &Path) -> Result<()> {
    let mut paths = Vec::new();
    let venv = root.join(".venv");
    if venv.join("pyvenv.cfg").is_file() && !venv.is_symlink() {
        cmd.env("VIRTUAL_ENV", &venv).env_remove("PYTHONHOME");
        paths.push(venv.join(if cfg!(windows) { "Scripts" } else { "bin" }));
    }
    let bin = root.join("node_modules").join(".bin");
    if bin.is_dir() {
        paths.push(bin)
    }
    if !paths.is_empty() {
        if let Some(path) = env::var_os("PATH") {
            paths.extend(env::split_paths(&path))
        }
        cmd.env("PATH", env::join_paths(paths)?);
    }
    Ok(())
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    if !matches!(raw, "env" | "env setup")
        && !raw.starts_with("env setup ")
        && !raw.starts_with("env run ")
    {
        return Ok(false);
    }
    ensure!(!crate::remote::active(), "Switch to local first");
    let root = env::current_dir()?;
    if let Some(command) = raw.strip_prefix("env run ") {
        ensure!(!command.trim().is_empty(), "env run COMMAND");
        crate::display::result(&crate::actions::run_env(
            command,
            Duration::from_secs(600),
            Some(&root),
        )?);
        return Ok(true);
    }
    let plans = detect(&root);
    if raw == "env" {
        if plans.is_empty() {
            println!("No manifests.")
        }
        for plan in plans {
            let status = if plan.steps.is_empty() {
                "choose one package manager"
            } else if available(plan.tool) {
                "found"
            } else {
                "missing"
            };
            println!(
                "{:<8} {:<22} {}  ·  {status}",
                plan.kind, plan.manifest, plan.tool
            );
        }
        return Ok(true);
    }
    let selection = raw.strip_prefix("env setup").unwrap().trim();
    let selected = plans
        .iter()
        .filter(|p| selection.is_empty() || selection == p.kind)
        .collect::<Vec<_>>();
    ensure!(!selected.is_empty(), "No matching manifest");
    ensure!(selected.len() == 1, "Choose one with env setup NAME");
    let plan = selected[0];
    ensure!(!plan.steps.is_empty(), "Conflicting lockfiles");
    ensure!(available(plan.tool), "Missing {}", plan.tool);
    if plan.kind == "python" {
        ensure!(!root.join(".venv").is_symlink(), "Refusing linked .venv")
    }
    for step in &plan.steps {
        println!("{step}");
        let result = crate::actions::run(step, Duration::from_secs(600))?;
        if !result.starts_with("Success\n") {
            crate::display::result(&result);
            bail!("Setup stopped")
        }
    }
    println!("{} ready", plan.kind);
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tools() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path();
        for name in [
            "Cargo.toml",
            "Cargo.lock",
            "package.json",
            "bun.lock",
            "requirements.txt",
        ] {
            std::fs::write(root.join(name), "")?
        }
        let p = detect(root);
        assert_eq!(p[0].tool, "bun");
        assert_eq!(p[1].steps[0], "cargo fetch --locked");
        assert_eq!(p[2].kind, "python");
        std::fs::write(root.join("yarn.lock"), "")?;
        assert!(detect(root)[0].steps.is_empty());
        Ok(())
    }
    #[test]
    fn isolated() -> Result<()> {
        let t = tempfile::tempdir()?;
        let dir = t.path().join(".venv");
        std::fs::create_dir(&dir)?;
        std::fs::write(dir.join("pyvenv.cfg"), "")?;
        let mut cmd = Command::new("noop");
        apply(&mut cmd, t.path())?;
        assert!(cmd
            .get_envs()
            .any(|(k, v)| k == "VIRTUAL_ENV" && v == Some(dir.as_os_str())));
        Ok(())
    }
}
