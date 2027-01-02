use anyhow::{ensure, Context, Result};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::Read,
    path::PathBuf,
    process::{Child, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
#[derive(Default)]
struct Session {
    projects: BTreeMap<String, PathBuf>,
    servers: BTreeMap<u32, Server>,
    next: u32,
}
thread_local! {static SESSION:RefCell<Session>=RefCell::default();}
struct Server {
    announced: bool,
    cmd: String,
    path: PathBuf,
    child: Child,
    log: Arc<Mutex<Vec<u8>>>,
}
impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        #[cfg(unix)]
        {
            extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            // This process owns a new process group, including dev-server children.
            unsafe {
                kill(-(self.child.id() as i32), 15);
            }
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("taskkill")
                .args(["/T", "/F", "/PID", &self.child.id().to_string()])
                .output();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Server {
    fn start(path: PathBuf, cmd: &str) -> Result<Self> {
        ensure!(!cmd.is_empty(), "server start COMMAND");
        #[cfg(unix)]
        let mut c = {
            use std::os::unix::process::CommandExt;
            let mut c = crate::isolation::shell()?;
            c.process_group(0).arg("-c");
            c
        };
        #[cfg(windows)]
        let mut c = {
            let mut c = std::process::Command::new("powershell");
            c.args(["-NoProfile", "-Command"]);
            c
        };
        let (mut reader, writer) = std::io::pipe()?;
        let child = c
            .current_dir(&path)
            .arg(cmd)
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer)
            .spawn()?;
        let log = Arc::new(Mutex::new(Vec::new()));
        let out = log.clone();
        thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut log = out.lock().unwrap();
                log.extend_from_slice(&buf[..n]);
                let skip = log.len().saturating_sub(16384);
                log.drain(..skip);
            }
        });
        Ok(Self {
            announced: false,
            cmd: cmd.into(),
            path,
            child,
            log,
        })
    }
    fn status(&mut self, id: u32, verbose: bool) -> Result<String> {
        let state = match self.child.try_wait()? {
            None => "running".into(),
            Some(s) => s.to_string(),
        };
        let mut line = format!("{id}  {state}  {}", self.cmd);
        if verbose {
            let bytes = self.log.lock().unwrap();
            let log = String::from_utf8_lossy(&bytes);
            if !log.is_empty() {
                line.push('\n');
                line.push_str(log.trim_end());
            }
        }
        Ok(crate::printable(&line))
    }
}
fn split(s: &str) -> (&str, &str) {
    s.split_once(' ')
        .map(|(a, b)| (a, b.trim()))
        .unwrap_or((s, ""))
}
impl Session {
    fn project(&self, name: &str) -> Result<PathBuf> {
        self.projects.get(name).cloned().context("Unknown project")
    }
    fn manage(&mut self, args: &str) -> Result<String> {
        let (op, arg) = split(args);
        if op.is_empty() {
            let mut rows = Vec::new();
            for (&id, s) in &mut self.servers {
                rows.push(s.status(id, false)?)
            }
            return Ok(if rows.is_empty() {
                "No servers.".into()
            } else {
                rows.join("\n")
            });
        }
        let id = if op == "start" {
            let (path, cmd) = if let Some(a) = arg.strip_prefix('@') {
                let (name, cmd) = split(a);
                (self.project(name)?, cmd)
            } else {
                (std::env::current_dir()?, arg)
            };
            let srv = Server::start(path, cmd)?;
            self.next += 1;
            self.servers.insert(self.next, srv);
            self.next
        } else {
            let id = arg.parse::<u32>().context("server logs|stop|restart ID")?;
            let s = self.servers.get_mut(&id).context("Unknown server")?;
            match op {
                "logs" => return s.status(id, true),
                "stop" => {
                    self.servers.remove(&id);
                    return Ok(format!("Stopped {id}"));
                }
                "restart" => {
                    let (path, cmd) = (s.path.clone(), s.cmd.clone());
                    self.servers.remove(&id);
                    self.servers.insert(id, Server::start(path, &cmd)?);
                }
                _ => anyhow::bail!("server start|logs|stop|restart"),
            }
            id
        };
        thread::sleep(Duration::from_millis(500));
        self.servers.get_mut(&id).unwrap().status(id, true)
    }
}
pub fn server(args: &str) -> Result<String> {
    SESSION.with_borrow_mut(|s| s.manage(args))
}
pub fn notices() -> Vec<String> {
    SESSION.with_borrow_mut(|session| {
        session
            .servers
            .iter_mut()
            .filter_map(|(id, s)| {
                if s.announced {
                    return None;
                }
                let status = s.child.try_wait().ok()??;
                s.announced = true;
                Some(format!("Command {id} · {status} · server logs {id}"))
            })
            .collect()
    })
}
pub fn evidence() -> String {
    let Ok(root) = std::env::current_dir() else {
        return String::new();
    };
    SESSION.with_borrow_mut(|session| {
        let mut lines = Vec::new();
        for (id, s) in session
            .servers
            .iter_mut()
            .filter(|(_, s)| s.path == root)
            .take(4)
        {
            let state = match s.child.try_wait() {
                Ok(Some(status)) => status.to_string(),
                Ok(None) => "running".into(),
                Err(_) => continue,
            };
            let log = s.log.lock().unwrap();
            let log = String::from_utf8_lossy(&log);
            let detail = crate::chat::diagnostics(
                &log[log.ceil_char_boundary(log.len().saturating_sub(4096))..],
            );
            lines.push(format!(
                "Server {id} · PID {} · {state}\n{detail}",
                s.child.id()
            ));
        }
        lines.join("\n")
    })
}
pub fn shutdown() {
    SESSION.with_borrow_mut(|s| *s = Session::default())
}
pub fn command(prompt: &str, account: &str) -> Result<bool> {
    let (op, arg) = split(prompt.strip_prefix('/').unwrap_or(prompt));
    match op {
        "project" if arg.contains(' ') => {
            let (name, path) = split(arg);
            let path = PathBuf::from(path).canonicalize()?;
            ensure!(path.is_dir(), "Expected directory");
            SESSION.with_borrow_mut(|s| s.projects.insert(name.into(), path));
            println!("{}", crate::printable(name));
        }
        "projects" if arg.is_empty() => SESSION.with_borrow(|s| {
            if s.projects.is_empty() {
                println!("project NAME PATH")
            }
            for (k, v) in &s.projects {
                println!("{}  {v:?}", crate::printable(k))
            }
        }),
        "in" if arg.contains(' ') => {
            let (name, task) = split(arg);
            let Ok(dir) = SESSION.with_borrow(|s| s.project(name)) else {
                if prompt.starts_with('/') {
                    anyhow::bail!("Unknown project")
                }
                return Ok(false);
            };
            if !crate::tasks::in_dir(task, account, &dir)? {
                crate::tasks::in_dir(&format!("background {task}"), account, &dir)?;
            }
        }
        "servers" if arg.is_empty() => println!("{}", server("")?),
        "server"
            if arg.is_empty() || matches!(split(arg).0, "start" | "logs" | "stop" | "restart") =>
        {
            println!("{}", server(arg)?)
        }
        "visual" if arg.starts_with("http") => {
            let (url, expect) = split(arg);
            println!(
                "{}",
                crate::printable(&crate::coding::visual(
                    url,
                    (!expect.is_empty()).then_some(expect)
                )?)
            );
        }
        _ => return Ok(false),
    }
    Ok(true)
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn lifecycle() {
        let mut s = Session::default();
        assert!(s
            .manage("start echo ready; sleep 5")
            .unwrap()
            .contains("ready"));
        assert!(s.manage("restart 1").unwrap().contains("running"));
        s.manage("stop 1").unwrap();
        assert!(s.manage("logs 1").is_err());
        assert!(s.manage("start exit 3").unwrap().contains("status: 3"));
    }
}

pub(crate) fn with_server<T>(
    addr: std::net::SocketAddr,
    cmd: &str,
    check: impl FnOnce() -> Result<T>,
) -> Result<T> {
    ensure!(
        addr.ip().is_loopback() && addr.port() != 0 && !cmd.is_empty(),
        "Use a loopback address and start command"
    );
    drop(std::net::TcpListener::bind(addr).context("Local port unavailable")?);
    let mut server = Server::start(std::env::current_dir()?, cmd)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        ensure!(!crate::interrupt::cancelled(), "Journey cancelled");
        ensure!(
            server.child.try_wait()?.is_none(),
            "Application exited before readiness"
        );
        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
            break;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "Application did not become ready"
        );
        thread::sleep(Duration::from_millis(120));
    }
    let result = check()?;
    ensure!(
        server.child.try_wait()?.is_none(),
        "Application exited during journey"
    );
    Ok(result)
}
