//! Local timers share the existing account- and directory-scoped worker queue.
use super::{root, state, submit_id, write, ACTIVE};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, File},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime},
};
const TIMER: &str = "HANASAND_SCHEDULER";
const QUEUE: &str = "schedule.json";
#[derive(Serialize, Deserialize, Debug)]
struct Job {
    id: String,
    prompt: String,
    next: u64,
    interval: u64,
    last: Option<String>,
}
impl Job {
    fn advance(&mut self, now: u64) -> bool {
        if self.interval == 0 {
            return false;
        }
        self.next += ((now - self.next) / self.interval + 1) * self.interval;
        true
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn duration(spec: &str) -> Result<u64> {
    let (n, unit) = spec.split_at(spec.char_indices().last().context("Use 5m, 2h or 1d")?.0);
    let mult = match unit {
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        "w" => 604800,
        _ => bail!("Use 5m, 2h or 1d"),
    };
    let secs = n
        .parse::<u64>()?
        .checked_mul(mult)
        .context("Duration too long")?;
    ensure!((60..=31536000).contains(&secs), "Use 1 minute to 365 days");
    Ok(secs)
}
fn lock(base: &Path, name: &str) -> Result<File> {
    Ok(File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(base.join(name))?)
}
fn load(base: &Path) -> Result<Vec<Job>> {
    if !base.join(QUEUE).try_exists()? {
        return Ok(Vec::new());
    }
    let jobs: Vec<Job> = serde_json::from_reader(File::open(base.join(QUEUE))?)?;
    ensure!(
        jobs.iter()
            .all(|j| j.interval <= 31536000 && j.last.as_deref().is_none_or(super::validated)),
        "Invalid schedule"
    );
    Ok(jobs)
}
fn save(base: &Path, jobs: &[Job]) -> Result<()> {
    write(base, QUEUE, &serde_json::to_string(jobs)?)
}
pub fn resume(account: &str) -> Result<()> {
    if account.is_empty() {
        return Ok(());
    }
    let base = root(account)?;
    if !base.join(QUEUE).try_exists()? || load(&base)?.is_empty() {
        return Ok(());
    }
    let guard = lock(&base, "scheduler")?;
    if guard.try_lock().is_err() {
        return Ok(());
    }
    drop(guard);
    let mut cmd = Command::new(env::current_exe()?);
    cmd.env(TIMER, account)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                extern "C" {
                    fn setsid() -> i32;
                }
                if setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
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
    Ok(())
}
fn tick(base: &Path) -> Result<bool> {
    let guard = lock(base, "queue.lock")?;
    guard.lock()?;
    let mut jobs = load(base)?;
    if jobs.is_empty() {
        return Ok(false);
    }
    let t = now();
    if let Some(i) = jobs.iter().position(|j| j.next <= t) {
        let j = &mut jobs[i];
        if j.last
            .as_ref()
            .is_none_or(|id| state(&base.join(id)) != ACTIVE)
        {
            let id = submit_id(base, &j.prompt, "", &env::current_dir()?)?;
            j.last = Some(id);
        }
        if !j.advance(t) {
            jobs.remove(i);
        }
        save(base, &jobs)?;
    }
    Ok(true)
}
pub fn worker() -> Result<bool> {
    let Ok(account) = env::var(TIMER) else {
        return Ok(false);
    };
    env::remove_var(TIMER);
    let base = root(&account)?;
    let singleton = lock(&base, "scheduler")?;
    if singleton.try_lock().is_err() {
        return Ok(true);
    }
    let session = crate::auth::session_path()?;
    let mut stamp = None;
    loop {
        let modified = fs::metadata(&session)?.modified()?;
        if stamp != Some(modified) {
            let (_, current) = crate::auth::background_client()?;
            if current != account {
                break;
            }
            stamp = Some(modified);
        }
        if !tick(&base)? {
            drop(singleton);
            resume(&account)?;
            break;
        }
        thread::sleep(Duration::from_secs(2));
    }
    Ok(true)
}
pub fn command(prompt: &str, account: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let (cmd, args) = raw.split_once(' ').unwrap_or((raw, ""));
    if !matches!(cmd, "schedule" | "schedules" | "unschedule") {
        return Ok(false);
    }
    if !(prompt.starts_with('/')
        || args.is_empty()
        || args.starts_with("in ")
        || args.starts_with("every ")
        || cmd == "unschedule")
    {
        return Ok(false);
    }
    ensure!(!crate::remote::active(), "Switch to local first");
    let base = root(account)?;
    fs::create_dir_all(&base)?;
    let guard = lock(&base, "queue.lock")?;
    guard.lock()?;
    let mut jobs = load(&base)?;
    if cmd == "unschedule" {
        let i = jobs
            .iter()
            .position(|j| j.id == args)
            .context("Unknown schedule")?;
        jobs.remove(i);
        save(&base, &jobs)?;
        println!("Removed {args}");
    } else if args.is_empty() {
        if jobs.is_empty() {
            println!("No schedules.")
        }
        for j in &jobs {
            let left = j.next.saturating_sub(now()).div_ceil(60);
            let rate = if j.interval == 0 {
                "once".into()
            } else {
                format!("every {}m", j.interval / 60)
            };
            println!(
                "{}  in {left}m  {rate}  {}",
                j.id,
                crate::printable(&j.prompt)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(64)
                    .collect::<String>()
            );
        }
    } else {
        let usage = "schedule in|every 5m TASK";
        let (mode, tail) = args.split_once(' ').context(usage)?;
        let (spec, text) = tail.split_once(' ').context(usage)?;
        ensure!(
            matches!(mode, "in" | "every") && !text.trim().is_empty() && text.len() <= 32000,
            usage
        );
        ensure!(jobs.len() < 100, "Schedule limit reached");
        let seconds = duration(spec)?;
        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        jobs.push(Job {
            id: id.clone(),
            prompt: text.into(),
            next: now() + seconds,
            interval: if mode == "every" { seconds } else { 0 },
            last: None,
        });
        save(&base, &jobs)?;
        println!("{id}  in {spec}");
    }
    drop(guard);
    resume(account)?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse() {
        assert_eq!(duration("3h").unwrap(), 10800);
        for bad in ["1", "0m", "x", "🍏", "3650d", "18446744073709551615w"] {
            assert!(duration(bad).is_err())
        }
    }
    #[test]
    fn recovery() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let mut j = Job {
            id: "abc".into(),
            prompt: "test".into(),
            next: 10,
            interval: 60,
            last: None,
        };
        assert!(j.advance(190));
        assert_eq!(j.next, 250);
        j.interval = 0;
        assert!(!j.advance(250));
        save(base, &[j])?;
        assert_eq!(load(base)?[0].prompt, "test");
        save(base, &[])?;
        assert!(!tick(base)?);
        Ok(())
    }
}
