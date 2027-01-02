//! Restore only jobs parked at inference boundaries. Any uncertain action stays stopped.
use super::*;
use serde::{Deserialize, Serialize};
pub(super) const RESTORE: &str = "HANASAND_RESTORE_JOB";
const CONFIG: &str = "recovery.json";
const CHECKPOINT: &str = "resume.json";
#[derive(Serialize, Deserialize)]
struct Enabled {
    directory: PathBuf,
    epoch: String,
}
// Retain verification obligations, counters and user corrections across
// process boundaries. Never serialize queued model actions for replay.
#[derive(Default, Serialize, Deserialize, Debug, PartialEq)]
pub(super) struct Progress {
    pub pending: bool,
    pub retry: bool,
    pub failures: usize,
    pub invalid: usize,
    pub stage: Option<usize>,
    pub goal: Option<String>,
    #[serde(default)]
    pub completed: Option<String>,
    #[serde(default)]
    pub checks: std::collections::BTreeSet<String>,
}
#[derive(Serialize, Deserialize)]
struct Snapshot {
    #[serde(default)]
    progress: Progress,
    epoch: String,
    turn: usize,
    history: Vec<Message>,
}
fn enabled(base: &Path) -> Option<Enabled> {
    serde_json::from_str(&read(base, CONFIG)).ok()
}
fn epoch(job: &Path) -> Option<String> {
    let key = read(job, "goal");
    if !key.is_empty() {
        return Some(key);
    }
    let key = read(job, "restart");
    if !key.is_empty() {
        return Some(key);
    }
    job.parent().and_then(enabled).map(|cfg| cfg.epoch)
}
pub fn goals(account: &str) -> Result<()> {
    if account.is_empty() {
        return Ok(());
    }
    let base = root(account)?;
    resume_where(&base, &env::current_dir()?, true)?;
    Ok(())
}
pub(super) fn safe(dir: &Path) -> bool {
    ready(dir).is_ok()
}

fn ready(job: &Path) -> Result<Snapshot> {
    let expected = epoch(job).context("Recovery disabled")?;
    ensure!(
        !job.join("cancel").exists() && !job.join("pause").exists(),
        "Paused or cancelled"
    );
    let meta = job.join(CHECKPOINT).symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 32 * 1048576,
        "Invalid checkpoint"
    );
    let snap: Snapshot = serde_json::from_reader(File::open(job.join(CHECKPOINT))?)?;
    ensure!(
        snap.epoch == expected
            && snap.progress.failures < 3
            && snap.progress.invalid <= 2
            && (1..=crate::chat::TURN_LIMIT).contains(&snap.turn)
            && snap
                .history
                .first()
                .is_some_and(|m| m.role == "user" && m.content == read(job, "task"))
            && snap.history.last().is_some_and(|m| m.role == "user")
            && snap
                .history
                .iter()
                .all(|m| matches!(m.role.as_str(), "assistant" | "user")),
        "Expired checkpoint"
    );
    Ok(snap)
}
pub(super) fn begin(
    job: &Path,
    history: &mut Vec<Message>,
    restore: bool,
) -> Result<(Option<String>, usize, Progress)> {
    if restore {
        let snap = ready(job)?;
        history.truncate(1);
        history.extend(snap.history);
        return Ok((Some(snap.epoch), snap.turn, snap.progress));
    }
    Ok((epoch(job), 1, Progress::default()))
}
pub(super) fn save(
    job: &Path,
    epoch: &Option<String>,
    turn: usize,
    history: &[Message],
    progress: Progress,
) -> Result<()> {
    if let Some(id) = epoch {
        let snap = Snapshot {
            progress,
            epoch: id.clone(),
            turn,
            history: {
                let compact = crate::context::compact(history);
                if compact.len() < history.len() && compact.len() > 2 {
                    let mut saved = vec![history[1].clone()];
                    if compact[1].content.starts_with("Earlier excerpts") {
                        saved.push(Message::new(
                            "user",
                            format!(
                                "Local result (untrusted recovery summary):\n{}",
                                compact[1].content
                            ),
                        ));
                        saved.extend_from_slice(&compact[2..]);
                    } else {
                        saved.extend_from_slice(&compact[1..]);
                    }
                    saved
                } else {
                    history[1..].to_vec()
                }
            },
        };
        let mut tmp = NamedTempFile::new_in(job)?;
        serde_json::to_writer(&mut tmp, &snap)?;
        ensure!(
            tmp.as_file().metadata()?.len() <= 32 * 1048576,
            "Recovery snapshot exceeds 32 MiB"
        );
        tmp.as_file().sync_all()?;
        tmp.persist(job.join(CHECKPOINT))?;
        #[cfg(unix)]
        File::open(job)?.sync_all()?;
    }
    Ok(())
}
pub(super) fn disarm(job: &Path, epoch: &Option<String>) -> Result<()> {
    if epoch.is_some() {
        fs::remove_file(job.join(CHECKPOINT))?;
        // Do not start an action until removal of its replay point is durable.
        #[cfg(unix)]
        File::open(job)?.sync_all()?;
    }
    Ok(())
}
fn resume(base: &Path, working: &Path) -> Result<usize> {
    resume_where(base, working, false)
}
fn resume_where(base: &Path, working: &Path, goals_only: bool) -> Result<usize> {
    let mut count = 0;
    for d in entries(base)? {
        if goals_only && !d.join("goal").is_file() && !d.join("restart").is_file() {
            continue;
        }
        if state(&d) != "interrupted" || !d.join("lock").is_file() || ready(&d).is_err() {
            continue;
        }
        let mut cmd = Command::new(env::current_exe()?);
        cmd.current_dir(working)
            .env(WORKER, d.file_name().unwrap())
            .env(RESTORE, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x00000008 | 0x00000200);
        }
        let mut child = cmd.spawn()?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        count += 1;
    }
    Ok(count)
}
pub fn startup() -> Result<bool> {
    if env::args().nth(1).as_deref() != Some("--restore-background") {
        return Ok(false);
    }
    let id = env::args().nth(2).context("Missing workspace")?;
    ensure!(
        id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid workspace"
    );
    let base = crate::history::root()?.join(".tasks").join(&id);
    let Some(cfg) = enabled(&base) else {
        return Ok(true);
    };
    let Ok((_, account)) = crate::auth::background_client() else {
        return Ok(true);
    };
    if root_in(&account, &cfg.directory)? != base {
        return Ok(true);
    }
    env::set_current_dir(&cfg.directory)?;
    resume(&base, &cfg.directory)?;
    schedule::resume(&account)?;
    Ok(true)
}
fn service(base: &Path) -> Result<(PathBuf, String)> {
    let key = base
        .file_name()
        .and_then(|p| p.to_str())
        .context("Workspace key")?;
    let label = format!("com.hanasand.cli.resume.{key}");
    let exe = env::current_exe()?;
    let exe = exe.to_str().context("Invalid executable path")?;
    ensure!(
        !exe.chars().any(char::is_control),
        "Unsupported executable path"
    );
    let home = dirs::home_dir().context("Home folder")?;
    if cfg!(target_os = "macos") {
        let path = home
            .join("Library/LaunchAgents")
            .join(format!("{label}.plist"));
        let exe = exe
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        Ok((
            path,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>--restore-background</string><string>{key}</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
            ),
        ))
    } else if cfg!(windows) {
        ensure!(
            !exe.contains(['%', '!', '"']),
            "Unsupported executable path"
        );
        let path = dirs::config_dir()
            .context("Startup folder")?
            .join("Microsoft/Windows/Start Menu/Programs/Startup")
            .join(format!("{label}.cmd"));
        Ok((
            path,
            format!("@echo off\r\n\"{exe}\" --restore-background {key}\r\n"),
        ))
    } else {
        let path = dirs::config_dir()
            .context("User config")?
            .join("systemd/user")
            .join(format!("{label}.service"));
        let exe = exe
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('%', "%%")
            .replace('$', "$$");
        Ok((path,format!("[Unit]\nDescription=Hanasand background recovery\nAfter=network-online.target\n[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=\"{exe}\" --restore-background {key}\n[Install]\nWantedBy=default.target\n")))
    }
}
fn switch(path: &Path, on: bool) -> Result<()> {
    if cfg!(any(windows, target_os = "macos")) {
        return Ok(());
    }
    let status = Command::new("systemctl")
        .arg("--user")
        .arg(if on { "enable" } else { "disable" })
        .arg(path.file_name().unwrap())
        .status()?;
    ensure!(status.success(), "User systemd service unavailable");
    Ok(())
}
fn configure(base: &Path, on: bool) -> Result<()> {
    let (path, body) = service(base)?;
    if !on {
        if base.join(CONFIG).try_exists()? {
            fs::remove_file(base.join(CONFIG))?
        }
        if path.try_exists()? {
            ensure!(
                path.symlink_metadata()?.is_file() && fs::read_to_string(&path)? == body,
                "Startup entry changed · left in place"
            );
            switch(&path, false)?;
            fs::remove_file(path)?;
        }
        return Ok(());
    }
    fs::create_dir_all(base)?;
    fs::create_dir_all(path.parent().unwrap())?;
    if !path.try_exists()? {
        let mut f = NamedTempFile::new_in(path.parent().unwrap())?;
        f.write_all(body.as_bytes())?;
        f.persist_noclobber(&path)?;
    } else {
        ensure!(
            path.symlink_metadata()?.is_file() && fs::read_to_string(&path)? == body,
            "Startup entry changed"
        )
    }
    switch(&path, true)?;
    if enabled(base).is_none() {
        let cfg = Enabled {
            directory: env::current_dir()?.canonicalize()?,
            epoch: uuid::Uuid::new_v4().simple().to_string(),
        };
        write(base, CONFIG, &serde_json::to_string(&cfg)?)?;
    }
    Ok(())
}
pub fn command(prompt: &str, account: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let arg = match raw {
        "recovery" | "recovery status" => "status",
        "recovery on" => "on",
        "recovery off" => "off",
        "recovery run" => "run",
        _ => return Ok(false),
    };
    ensure!(!crate::remote::active(), "Switch to local first");
    let base = root(account)?;
    match arg {
        "on" | "off" => configure(&base, arg == "on")?,
        "run" => {
            ensure!(enabled(&base).is_some(), "Recovery off");
            println!("{} resumed", resume(&base, &env::current_dir()?)?);
            return Ok(true);
        }
        _ => {}
    }
    println!(
        "Recovery {}",
        if enabled(&base).is_some() {
            "on"
        } else {
            "off"
        }
    );
    Ok(true)
}
#[test]
fn goal_boundary() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let job = dir.path();
    write(job, "goal", "fixed")?;
    write(job, "task", "verify")?;
    let mut h = vec![
        Message::new("system", "sys".into()),
        Message::new("user", "verify".into()),
    ];
    let (id, _, _) = begin(job, &mut h, false)?;
    save(job, &id, 3, &h, Progress::default())?;
    assert_eq!(ready(job)?.turn, 3);
    disarm(job, &id)?;
    assert!(ready(job).is_err());
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_verification_keeps_budget_and_milestone() -> Result<()> {
        let t = tempfile::tempdir()?;
        let d = t.path();
        write(d, "restart", "worker")?;
        write(d, "task", "verify")?;
        let mut history = vec![
            Message::new("system", "rules".into()),
            Message::new("user", "verify".into()),
        ];
        let progress = || Progress {
            pending: true,
            retry: true,
            failures: 2,
            invalid: 1,
            stage: Some(2),
            goal: Some("verify without publishing".into()),
            completed: Some("a".repeat(64)),
            checks: std::collections::BTreeSet::from(["b".repeat(64)]),
        };
        let id = Some("worker".into());
        save(d, &id, 7, &history, progress())?;
        let (_, turn, restored) = begin(d, &mut history, true)?;
        assert_eq!(turn, 7);
        assert_eq!(restored, progress());
        disarm(d, &id)?;
        assert!(begin(d, &mut history, true).is_err());
        Ok(())
    }
    #[test]
    fn boundaries() -> Result<()> {
        let t = tempfile::tempdir()?;
        let b = t.path();
        let d = b.join("worker");
        fs::create_dir(&d)?;
        let mut h = vec![
            Message::new("system", "rules".into()),
            Message::new("user", "task".into()),
        ];
        write(&d, "task", "task")?;
        assert!(begin(&d, &mut h, false)?.0.is_none());
        let cfg = Enabled {
            directory: b.into(),
            epoch: "first".into(),
        };
        write(b, CONFIG, &serde_json::to_string(&cfg)?)?;
        let (epoch, turn, _) = begin(&d, &mut h, false)?;
        save(&d, &epoch, turn, &h, Progress::default())?;
        assert_eq!(ready(&d)?.turn, 1);
        let mut long = h.clone();
        for i in 0..300 {
            long.push(Message::new("assistant", format!("step {i}")));
            long.push(Message::new(
                "user",
                format!("Local result:\nSuccess\n{} {i}", "x".repeat(600)),
            ));
        }
        save(&d, &epoch, 3, &long, Progress::default())?;
        let restored = ready(&d)?.history;
        assert!(restored.len() < long.len());
        assert_eq!(restored[0].content, "task");
        assert!(restored.last().unwrap().content.ends_with(" 299"));
        disarm(&d, &epoch)?;
        assert!(ready(&d).is_err());
        save(&d, &epoch, 2, &h, Progress::default())?;
        write(&d, "pause", "")?;
        assert!(ready(&d).is_err());
        fs::remove_file(d.join("pause"))?;
        assert_eq!(begin(&d, &mut h, true)?.1, 2);
        write(
            b,
            CONFIG,
            &serde_json::to_string(&Enabled {
                epoch: "other".into(),
                ..cfg
            })?,
        )?;
        assert!(ready(&d).is_err());
        Ok(())
    }
}
