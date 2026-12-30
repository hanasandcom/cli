use crate::actions::Action;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    fs,
    io::{Read, Seek, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;
#[path = "mirror.rs"]
mod mirror;
const MAX: usize = 16 * 1024 * 1024;
const HELPER: &str = include_str!("workspace.py");
#[derive(Clone)]
struct Target {
    alias: String,
    root: String,
}
thread_local! {static VM:RefCell<Option<Target>>=const{RefCell::new(None)};}
fn target() -> Option<Target> {
    VM.with_borrow(Clone::clone)
}
pub fn scope() -> Option<String> {
    target().map(|t| format!("{}:{}", t.alias, t.root))
}
pub fn active() -> bool {
    target().is_some()
}
pub fn destination() -> String {
    target()
        .map(|t| format!("remote {} {}", t.alias, t.root))
        .unwrap_or_default()
}
pub fn reconnect(destination: &str) -> Result<()> {
    if destination.is_empty() {
        return Ok(());
    }
    ensure!(
        destination.starts_with("remote ") && command(destination, false)? && active(),
        "Remote unavailable"
    );
    ensure!(
        self::destination() == destination,
        "Remote directory changed"
    );
    Ok(())
}
pub fn prompt() -> String {
    target().map_or_else(|| "› ".into(), |v| format!("{} › ", v.alias))
}
pub fn context(local: &str, task: &str) -> String {
    if let Some(vm) = target() {
        format!("{}\nOnly work on the selected POSIX SSH VM {:?}, directory {:?}. All run, file and Git actions execute there. Use relative file paths. Never assume a prior local result describes this VM. Use the inspect action with command resources, services, service NAME, logs NAME or health PORT /path for requested read-only diagnostics. Browser tools unavailable.",crate::actions::INSTRUCTIONS,vm.alias,vm.root)
    } else {
        format!("{}{}", local, crate::project::context(task))
    }
}
pub(crate) fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() < 150
        && !s.starts_with('-')
        && s.split('@').count() <= 2
        && s.split('@').all(|x| {
            !x.is_empty()
                && !x.starts_with('-')
                && x.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}
impl Target {
    fn request(&self, mut req: Value) -> Result<Value> {
        req["root"] = json!(self.root);
        let mut input = tempfile::tempfile()?;
        serde_json::to_writer(&mut input, &req)?;
        input.flush()?;
        input.rewind()?;
        let mut out = tempfile::tempfile()?;
        let helper = format!("python3 -c '{}'", HELPER.replace('\'', "'\"'\"'"));
        let mut child = Command::new("ssh")
            .args([
                "-T",
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                "-oForwardAgent=no",
                "-oClearAllForwardings=yes",
                "-oConnectTimeout=10",
                "--",
                &self.alias,
                &helper,
            ])
            .stdin(input)
            .stdout(out.try_clone()?)
            .stderr(Stdio::inherit())
            .spawn()
            .context("OpenSSH required")?;
        crate::latency::mark("ssh_process");
        let watch = crate::interrupt::Watch::start();
        let start = Instant::now();
        loop {
            if let Some(code) = child.wait_timeout(Duration::from_millis(80))? {
                ensure!(
                    code.success(),
                    "SSH failed · check alias, host key and Python 3"
                );
                break;
            }
            if watch.stopped()
                || start.elapsed().as_secs() > req["timeout"].as_u64().map_or(180, |s| s + 20)
                || out.metadata()?.len() > 24 * 1024 * 1024
            {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Disconnected · check remote state")
            }
        }
        out.rewind()?;
        let reply: Value = serde_json::from_reader(out.take(24 * 1024 * 1024))
            .context("Invalid workspace response")?;
        if let Some(msg) = reply["error"].as_str() {
            bail!("{}", crate::printable(msg))
        }
        Ok(reply["result"].clone())
    }
    fn text(&self, q: Value) -> Result<String> {
        Ok(self
            .request(q)?
            .as_str()
            .context("Invalid response")?
            .to_owned())
    }
    fn execute(&self, a: &Action) -> Result<String> {
        let q = match a {
            Action::Inspect { command } => json!({"op":"inspect","query":command}),
            Action::Run {
                command, timeout, ..
            } => {
                json!({"op":"run","cmd":command,"timeout":timeout.unwrap_or(300).clamp(1,3600)})
            }
            Action::Read {
                path,
                offset,
                limit,
            } => json!({"op":"read","path":path,"offset":offset,"limit":limit}),
            Action::Create { path, content } => {
                json!({"op":"create","path":path,"content":content})
            }
            Action::Edit { path, old, content } => {
                json!({"op":"edit","path":path,"old":old,"content":content})
            }
            Action::Delete { path } => json!({"op":"delete","path":path}),
            Action::Git { mode } => {
                let cmd = match mode.as_str() {
                    "status" => "git status -sb",
                    "diff" => "git diff --no-ext-diff",
                    "staged" => "git diff --no-ext-diff --cached",
                    _ => bail!("Unknown Git mode"),
                };
                json!({"op":"run","cmd":cmd})
            }
            _ => bail!("Unavailable remotely"),
        };
        println!(
            "{} · {} {}",
            self.alias,
            q["op"].as_str().unwrap_or(""),
            crate::printable(q["path"].as_str().or(q["cmd"].as_str()).unwrap_or(""))
        );
        self.text(q)
    }
}
pub fn execute(a: &Action) -> Option<Result<String>> {
    target().map(|t| t.execute(a))
}

type Files = Vec<(String, String)>;
fn scoped(s: &str) -> Result<PathBuf> {
    ensure!(
        !s.is_empty() && !s.contains(['\\', ':']) && !s.chars().any(char::is_control),
        "Use a relative path"
    );
    let mut path = PathBuf::new();
    for c in Path::new(s).components() {
        if c == Component::CurDir {
            continue;
        }
        let Component::Normal(n) = c else {
            bail!("Outside project")
        };
        let name = n.to_string_lossy();
        ensure!(
            !name.starts_with('.')
                && !matches!(
                    name.as_ref(),
                    "target" | "node_modules" | "vendor" | "dist" | "build" | "__pycache__"
                ),
            "Excluded path"
        );
        path.push(n);
        ensure!(!path.is_symlink(), "Symlink refused");
    }
    if path.as_os_str().is_empty() {
        path.push(".")
    }
    Ok(path)
}
fn collect(p: &Path, files: &mut Files, size: &mut usize) -> Result<()> {
    if p.is_dir() {
        for e in fs::read_dir(p)? {
            let name = e?.path();
            if let Ok(child) = scoped(
                &name
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/"),
            ) {
                collect(&child, files, size)?
            }
        }
    } else {
        ensure!(
            p.is_file() && files.len() < 500,
            "Expected up to 500 regular files"
        );
        crate::actions::check_target(
            &std::path::absolute(p)?,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        let mut data = Vec::new();
        fs::File::open(p)?
            .take((MAX + 1) as u64)
            .read_to_end(&mut data)?;
        *size += data.len();
        ensure!(*size <= MAX, "Max 16 MiB");
        files.push((
            p.to_str()
                .context("UTF-8 paths required")?
                .replace(std::path::MAIN_SEPARATOR, "/"),
            STANDARD.encode(data),
        ));
    }
    Ok(())
}
fn sync(t: &Target, op: &str, arg: &str) -> Result<String> {
    let replace = arg.starts_with("--replace ");
    let raw = arg.strip_prefix("--replace ").unwrap_or(arg).trim();
    let p = scoped(raw)?;
    if op == "push" {
        let mut files = Vec::new();
        collect(&p, &mut files, &mut 0)?;
        return t.text(json!({"op":"push","files":files,"replace":replace}));
    }
    let files: Files = serde_json::from_value(t.request(json!({"op":"pull","path":raw}))?)?;
    ensure!(files.len() <= 500, "Too many files");
    let (mut changed, mut conflicts, mut size) = (0, 0, 0);
    for (name, b64) in files {
        let path = scoped(&name)?;
        ensure!(
            p == Path::new(".") || path.starts_with(&p),
            "Unexpected sync path"
        );
        let path = std::path::absolute(path)?;
        crate::actions::check_target(
            &path,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        let data = STANDARD.decode(b64)?;
        size += data.len();
        ensure!(size <= MAX, "Max 16 MiB");
        let old = if path.try_exists()? {
            ensure!(
                path.is_file() && path.metadata()?.len() <= MAX as u64,
                "Invalid destination"
            );
            Some(fs::read(&path)?)
        } else {
            None
        };
        if let Some(v) = &old {
            if *v == data {
                continue;
            }
            if !replace {
                conflicts += 1;
                continue;
            }
        }
        fs::create_dir_all(path.parent().context("Missing parent")?)?;
        crate::checkpoints::change(&path, old.as_deref(), Some(&data))?;
        changed += 1;
    }
    Ok(format!("{changed} copied · {conflicts} conflicts skipped"))
}
pub fn command(prompt: &str, guest: bool) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let (cmd, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    if raw == "local" {
        VM.set(None);
        println!("Local");
        return Ok(true);
    }
    if cmd == "remote" {
        ensure!(!guest, "Sign in first");
        if arg.is_empty() {
            if let Some(t) = target() {
                println!("{} · {}", t.alias, crate::printable(&t.root))
            } else {
                println!("remote ALIAS [/path]")
            }
            return Ok(true);
        }
        let (alias, path) = arg.split_once(' ').unwrap_or((arg, ""));
        ensure!(
            valid(alias)
                && (path.is_empty() || path.starts_with('/'))
                && !path.chars().any(char::is_control),
            "remote ALIAS [/absolute/path]"
        );
        let mut t = Target {
            alias: alias.into(),
            root: path.into(),
        };
        t.root = t.text(json!({"op":"open"}))?;
        ensure!(t.root.starts_with('/'), "Invalid directory");
        println!("{} · {}", t.alias, crate::printable(&t.root));
        VM.set(Some(t));
        return Ok(true);
    }
    if cmd == "workspace"
        && (prompt.starts_with('/') || arg.starts_with("sync ") || arg.starts_with("status "))
    {
        ensure!(!guest, "Sign in first");
        let t = target().context("Use remote ALIAS /project first")?;
        crate::display::result(&mirror::run(&t, arg)?);
        return Ok(true);
    }
    let Some(t) = target() else { return Ok(false) };
    let result = match cmd {
        "inspect"
            if matches!(
                arg.split_whitespace().next(),
                Some("resources" | "services" | "service" | "logs" | "health")
            ) =>
        {
            t.text(json!({"op":"inspect","query":arg}))?
        }
        "push" | "pull" if prompt.starts_with('/') => sync(&t, cmd, arg)?,
        "run" if prompt.starts_with('/') => t.text(json!({"op":"run","cmd":arg}))?,
        "git"
            if matches!(
                arg,
                "status" | "" | "diff" | "diff --cached" | "diff --staged"
            ) =>
        {
            t.execute(&Action::Git {
                mode: match arg {
                    "diff" => "diff",
                    "" | "status" => "status",
                    _ => "staged",
                }
                .into(),
            })?
        }
        "workers" | "pause" | "unpause" | "undo" | "restore" | "checkpoints" | "index"
        | "remember" | "memory" | "forget" | "autotest" | "resume-task" | "screenshot"
        | "browser" | "image" | "export" | "import" | "model" | "project" | "projects" | "in"
        | "server" | "servers" | "visual" => {
            bail!("Switch to local first")
        }
        _ => return Ok(false),
    };
    crate::display::result(&result);
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn destinations() {
        assert!(reconnect("local").is_err());
        assert!(reconnect("").is_ok());
        assert!(destination().is_empty());
    }
    #[test]
    fn scope() {
        assert!(valid("user@build-vm"));
        for x in ["-x", "host;cmd", "-oOption", "user@-option", "bad name"] {
            assert!(!valid(x))
        }
        for x in ["/tmp", "../x", "a/../x", ".git/config", ".env", "C:/x"] {
            assert!(scoped(x).is_err())
        }
        assert_eq!(scoped("src/main.rs").unwrap(), Path::new("src/main.rs"));
        assert!(command("/remote demo", true).is_err());
    }
}
