use anyhow::{ensure, Context, Result};
use crossterm::{
    event::{self, Event, KeyCode, KeyModifiers},
    terminal,
};
use std::{
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
const KEY: &str = "HANASAND_TERMINAL";
fn valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
fn base(account: &str) -> Result<PathBuf> {
    Ok(crate::tasks::root(account)?.join("terminals"))
}
fn running(dir: &Path) -> bool {
    File::options()
        .write(true)
        .open(dir.join("running"))
        .is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}
fn send(dir: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(running(dir), "Terminal stopped");
    let f = File::options()
        .read(true)
        .append(true)
        .open(dir.join("input"))?;
    f.lock()?;
    (&f).write_all(bytes)?;
    Ok(())
}
fn start(dir: &Path, name: &str) -> Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    ensure!(!running(dir), "Already running");
    let mut c = Command::new(env::current_exe()?);
    c.env(KEY, name)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            c.pre_exec(|| {
                if libc::setsid() < 0 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x208);
    }
    let mut child = c.spawn()?;
    for _ in 0..100 {
        if running(dir) && dir.join("ready").exists() {
            thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
        ensure!(child.try_wait()?.is_none(), "Terminal failed to start");
        thread::sleep(Duration::from_millis(40));
    }
    let _ = child.kill();
    let _ = child.wait();
    anyhow::bail!("Terminal startup timed out")
}
pub fn worker() -> Result<bool> {
    let Ok(name) = env::var(KEY) else {
        return Ok(false);
    };
    env::remove_var(KEY);
    ensure!(valid(&name), "Invalid name");
    let (_, account) = crate::auth::background_client()?;
    let path = crate::auth::session_path()?;
    let stamp = fs::metadata(&path)?.modified()?;
    let dir = base(&account)?.join(name);
    supervise(&dir, || {
        fs::metadata(&path).and_then(|m| m.modified()).ok() == Some(stamp)
    })?;
    Ok(true)
}
#[cfg(unix)]
fn shell() -> Result<(std::process::Child, File, File)> {
    use std::os::{fd::FromRawFd, unix::process::CommandExt};
    let (mut master, mut slave) = (0, 0);
    // Each child has its own controlling terminal and foreground process group.
    unsafe {
        let mut size = libc::winsize {
            ws_row: 30,
            ws_col: 100,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        ensure!(
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::addr_of_mut!(size)
            ) == 0,
            "PTY unavailable"
        );
        let input = File::from_raw_fd(master);
        let tty = File::from_raw_fd(slave);
        ensure!(
            libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) >= 0
                && libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC) >= 0,
            "PTY setup failed"
        );
        let child = Command::new("sh")
            .arg("-i")
            .env("TERM", "dumb")
            .env("PS1", "")
            .env_remove("ENV")
            .stdin(tty.try_clone()?)
            .stdout(tty.try_clone()?)
            .stderr(tty)
            .pre_exec(|| {
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            })
            .spawn()?;
        Ok((child, input.try_clone()?, input))
    }
}
#[cfg(windows)]
fn shell() -> Result<(
    std::process::Child,
    std::process::ChildStdin,
    std::io::PipeReader,
)> {
    let (out, write) = std::io::pipe()?;
    let mut child = Command::new("cmd.exe")
        .args(["/D", "/Q"])
        .stdin(Stdio::piped())
        .stdout(write.try_clone()?)
        .stderr(write)
        .spawn()?;
    let input = child.stdin.take().context("Missing stdin")?;
    Ok((child, input, out))
}
fn supervise(dir: &Path, keep: impl Fn() -> bool) -> Result<()> {
    let guard = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("running"))?;
    guard.try_lock()?;
    for n in ["stop", "ready"] {
        let _ = fs::remove_file(dir.join(n));
    }
    File::create(dir.join("input"))?;
    let mut input = File::open(dir.join("input"))?;
    fs::write(dir.join("output"), [])?;
    let (mut child, mut writer, mut reader) = shell()?;
    let logs = dir.to_path_buf();
    thread::spawn(move || {
        let mut tail = Vec::new();
        let mut buf = [0; 8192];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            tail.extend_from_slice(&buf[..n]);
            let cut = tail.len().saturating_sub(65536);
            tail.drain(..cut);
            if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&logs) {
                if tmp.write_all(&tail).is_ok() {
                    let _ = tmp.persist(logs.join("output"));
                }
            }
        }
    });
    let result = (|| -> Result<()> {
        fs::write(dir.join("ready"), [])?;
        let mut buf = [0; 4096];
        while keep() && !dir.join("stop").exists() && child.try_wait()?.is_none() {
            let n = input.read(&mut buf)?;
            if n > 0 {
                writer.write_all(&buf[..n])?;
            } else {
                thread::sleep(Duration::from_millis(60));
            }
        }
        Ok(())
    })();
    let _ = fs::remove_file(dir.join("ready"));
    drop(input);
    let _ = fs::remove_file(dir.join("input"));
    drop(writer);
    #[cfg(windows)]
    if matches!(child.try_wait(), Ok(None)) {
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .output();
    }
    #[cfg(unix)]
    if matches!(child.try_wait(), Ok(None)) {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGHUP);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    result
}
fn logs(dir: &Path) -> Result<String> {
    Ok(crate::printable(
        &String::from_utf8_lossy(&fs::read(dir.join("output"))?).replace('\r', ""),
    ))
}
fn attach(dir: &Path, share: bool) -> Result<()> {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = terminal::disable_raw_mode();
            let _ = crossterm::execute!(std::io::stdout(), terminal::LeaveAlternateScreen);
        }
    }
    let mut live = share.then(crate::relay::Live::start).transpose()?;
    let label = live
        .as_ref()
        .map_or_else(|| "Esc detach".to_string(), crate::relay::Live::label);
    terminal::enable_raw_mode()?;
    let _guard = Guard;
    crossterm::execute!(std::io::stdout(), terminal::EnterAlternateScreen)?;
    let mut old = None;
    while running(dir) {
        let s = logs(dir)?;
        if let Some(relay) = &mut live {
            relay.update(old.as_deref(), &s)?;
        }
        let (w, h) = terminal::size()?;
        if old.as_ref() != Some(&s) {
            let mut lines = s
                .lines()
                .rev()
                .take(h.saturating_sub(2) as usize)
                .collect::<Vec<_>>();
            lines.reverse();
            print!("\x1b[H\x1b[2J{label}\r\n");
            for l in lines {
                print!("{}\r\n", crate::nav::clip(l, w.saturating_sub(1) as usize));
            }
            std::io::stdout().flush()?;
            old = Some(s);
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        if let Event::Key(k) = event::read()? {
            if k.kind == event::KeyEventKind::Release {
                continue;
            }
            let bytes = match k.code {
                KeyCode::Esc => break,
                KeyCode::Char(c)
                    if k.modifiers.contains(KeyModifiers::CONTROL) && c.is_ascii_alphabetic() =>
                {
                    vec![c as u8 & 31]
                }
                KeyCode::Char(c) => c.to_string().into_bytes(),
                KeyCode::Enter => {
                    if cfg!(windows) {
                        b"\r\n".to_vec()
                    } else {
                        vec![13]
                    }
                }
                KeyCode::Backspace => vec![127],
                KeyCode::Tab => vec![9],
                _ => continue,
            };
            send(dir, &bytes)?;
        }
    }
    Ok(())
}
pub fn command(prompt: &str, account: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let mut args = raw.splitn(4, ' ');
    if args.next() != Some("shell") {
        return Ok(false);
    }
    let op = args.next().unwrap_or("list");
    if !matches!(
        op,
        "start" | "send" | "share" | "attach" | "stop" | "logs" | "list"
    ) {
        return Ok(false);
    }
    ensure!(!crate::remote::active(), "Switch to local first");
    let base = base(account)?;
    if op == "list" {
        let mut count = 0;
        if base.is_dir() {
            for e in fs::read_dir(base)?.flatten() {
                if e.path().is_dir() {
                    count += 1;
                    println!(
                        "{}  {}",
                        crate::printable(&e.file_name().to_string_lossy()),
                        if running(&e.path()) {
                            "running"
                        } else {
                            "stopped"
                        }
                    )
                }
            }
        }
        if count == 0 {
            println!("shell start NAME")
        }
        return Ok(true);
    }
    let name = args
        .next()
        .filter(|s| valid(s))
        .context("Expected terminal name")?;
    let dir = base.join(name);
    match op {
        "start" => {
            start(&dir, name)?;
            println!("{name}  running")
        }
        "send" => {
            let line = args.next().context("shell send NAME COMMAND")?;
            send(&dir, format!("{line}\n").as_bytes())?;
            println!("{name}  sent")
        }
        "stop" => {
            ensure!(running(&dir), "Terminal stopped");
            fs::write(dir.join("stop"), [])?;
            println!("{name}  stopping")
        }
        "logs" => {
            let text = logs(&dir)?;
            let skip = text.lines().count().saturating_sub(16);
            println!("{}", text.lines().skip(skip).collect::<Vec<_>>().join("\n"));
        }
        _ => {
            ensure!(running(&dir), "Terminal stopped");
            attach(&dir, op == "share")?
        }
    }
    Ok(true)
}
#[cfg(all(test, unix))]
#[test]
fn persistent_shell() {
    let d = tempfile::tempdir().unwrap();
    thread::scope(|scope| {
        let t = scope.spawn(|| supervise(d.path(), || true));
        let mut ok = false;
        for _ in 0..100 {
            if d.path().join("ready").exists() {
                send(
                    d.path(),
                    b"export HCLI_TEST=held\nprintf 'value=%s\\n' \"$HCLI_TEST\"\n",
                )
                .unwrap();
                break;
            }
            thread::sleep(Duration::from_millis(25))
        }
        for _ in 0..100 {
            if logs(d.path()).unwrap_or_default().contains("value=held") {
                ok = true;
                break;
            }
            thread::sleep(Duration::from_millis(25))
        }
        fs::write(d.path().join("stop"), []).unwrap();
        t.join().unwrap().unwrap();
        assert!(ok)
    })
}
