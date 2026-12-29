use super::*;
const MARK: &str = "HANASAND_FOLLOW_PENDING";
pub(super) fn independent(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Create a new session before exec so terminal hangup cannot kill the worker.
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
}
pub struct Lease {
    dir: PathBuf,
    _lock: File,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.dir.join("pending"));
    }
}
impl Lease {
    pub fn new(account: &str) -> Result<Self> {
        let base = root(account)?;
        fs::create_dir_all(&base)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let dir = base.join(format!(".pending-{id}"));
        fs::create_dir(&dir)?;
        let lock = File::create(dir.join("lease"))?;
        lock.lock()?;
        let mut cmd = Command::new(env::current_exe()?);
        cmd.env(MARK, id)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        independent(&mut cmd);
        let mut child = cmd.spawn()?;
        thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(Self { dir, _lock: lock })
    }
    pub fn request<T>(
        &self,
        task: &str,
        turns: &[Message],
        send: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let context = serde_json::to_string(
            &turns[turns.len().saturating_sub(12).max(1).min(turns.len())..],
        )?;
        let start = context.ceil_char_boundary(context.len().saturating_sub(24000));
        write(
            &self.dir,
            "pending",
            &serde_json::to_string(&(task, &context[start..]))?,
        )?;
        let reply = send();
        fs::remove_file(self.dir.join("pending"))?;
        reply
    }
}
pub fn worker() -> Result<bool> {
    let Ok(id) = env::var(MARK) else {
        return Ok(false);
    };
    env::remove_var(MARK);
    ensure!(
        id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid lease"
    );
    let (_, account) = crate::auth::background_client()?;
    let base = root(&account)?;
    let dir = base.join(format!(".pending-{id}"));
    let guard = File::options().write(true).open(dir.join("lease"))?;
    guard.lock()?;
    if let Ok((task, context)) = serde_json::from_str::<(String, String)>(&read(&dir, "pending")) {
        let job = launch(&base, &task, &context, &env::current_dir()?, "")?;
        write(&base, &format!("reconnect-{id}"), &job)?;
    }
    drop(guard);
    let _ = fs::remove_file(dir.join("pending"));
    let _ = fs::remove_file(dir.join("lease"));
    let _ = fs::remove_dir(dir);
    Ok(true)
}
pub fn reconnect(account: &str) -> Result<()> {
    let base = root(account)?;
    for entry in fs::read_dir(&base)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("reconnect-") && entry.file_type()?.is_file() {
            let job = read(&base, &name);
            if validated(&job) && base.join(&job).is_dir() {
                watch(&base.join(job))?;
                let _ = fs::remove_file(entry.path());
                return Ok(());
            }
        }
    }
    let id = read(&base, "reconnect");
    if validated(&id) && base.join(&id).is_dir() {
        watch(&base.join(id))?;
        let _ = fs::remove_file(base.join("reconnect"));
    } else if let Some(job) = entries(&base)?
        .into_iter()
        .find(|d| state(d) == ACTIVE && !d.join("pause").exists())
    {
        watch(&job)?;
    }
    Ok(())
}
#[test]
fn no_replay_after_return() -> Result<()> {
    let d = tempfile::tempdir()?;
    let lease = Lease {
        dir: d.path().into(),
        _lock: File::create(d.path().join("lock"))?,
    };
    lease.request("test", &[], || {
        assert!(d.path().join("pending").exists());
        Ok(())
    })?;
    assert!(!d.path().join("pending").exists());
    Ok(())
}
