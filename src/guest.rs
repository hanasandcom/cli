use anyhow::{ensure, Context, Result};
use std::{
    cell::Cell,
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
        Mutex,
    },
    time::Duration,
};
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LANE: Mutex<()> = Mutex::new(());
thread_local! {static PRINTED:Cell<bool>=const{Cell::new(false)};}
pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}
pub fn printed() -> bool {
    PRINTED.get()
}
pub fn acquire() -> Result<File> {
    let path = crate::auth::session_path()?.with_file_name("guest.lock");
    std::fs::create_dir_all(path.parent().unwrap())?;
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock()
        .context("A guest chat is already open. Return to it or sign in with hanasand login.")?;
    ACTIVE.store(true, Ordering::Release);
    Ok(file)
}
pub fn read(input: impl Read, stream: &Sender<String>) -> Result<String> {
    let mut message = String::new();
    let mut visible = None;
    for line in BufReader::new(input.take(4 * 1048576)).lines() {
        let Some(chunk) = serde_json::from_str::<Option<String>>(&line?)? else {
            return Ok(message);
        };
        if visible == Some(false) {
            stream.send(String::new())?;
        }
        message.push_str(&chunk);
        ensure!(message.len() <= 1048576, "AI response too large");
        if visible.is_none() && !message.trim().is_empty() {
            visible = Some(!message.trim_start().starts_with(['{', '`']));
            if visible == Some(true) {
                stream.send(message.clone())?;
            }
        } else if visible == Some(true) {
            stream.send(chunk)?;
        }
    }
    anyhow::bail!("Guest reply interrupted")
}
pub fn wait<T: Send + 'static>(
    work: impl FnOnce(Sender<String>) -> Result<T> + Send + 'static,
) -> Result<T> {
    PRINTED.set(false);
    let (tx, rx) = mpsc::channel::<String>();

    let foreground = std::thread::current().name() == Some("main");
    let watch = crate::interrupt::Watch::start();
    let (done, result) = mpsc::channel();
    let (alive, stop) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        let _guard = active().then(|| LANE.lock().unwrap_or_else(|e| e.into_inner()));
        if stop.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
            return;
        }
        let _ = done.send(work(tx));
    });
    let start = std::time::Instant::now();
    let mut tick = 0;
    loop {
        let elapsed = start.elapsed().as_secs();
        if foreground && !PRINTED.get() && tick < elapsed {
            tick = elapsed;
            print!(
                "\r\x1b[2K{} Waiting for response · {}s   Esc to cancel",
                ["⠋", "⠹", "⠼", "⠦", "⠇", "⠏"][tick as usize % 6],
                tick
            );
            std::io::stdout().flush()?;
        }
        ensure!(!watch.stopped(), "Cancelled");
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(s) if foreground && !s.is_empty() => {
                if let Some(progress) = s.strip_prefix('\0') {
                    print!(
                        "\r\x1b[2K{}",
                        crate::printable(progress).replace('\n', "\r\n")
                    );
                    std::io::stdout().flush()?;
                    continue;
                }
                if !PRINTED.replace(true) {
                    print!("\r\x1b[2K")
                }
                print!("{}", crate::printable(&s).replace('\n', "\r\n"));
                std::io::stdout().flush()?;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
    }
    drop(alive);
    if PRINTED.get() {
        print!("\r\n");
        std::io::stdout().flush()?;
    }
    result.recv().context("Guest request stopped")?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_frames_only() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        assert_eq!(read(b"\"hei\"\n\"!\"\nnull\n".as_slice(), &tx)?, "hei!");
        assert_eq!(rx.try_iter().collect::<String>(), "hei!");
        assert!(read(b"\"partial\"\n".as_slice(), &tx).is_err());
        let (tx, rx) = mpsc::channel();
        assert_eq!(read(b"\"{}\"\nnull\n".as_slice(), &tx)?, "{}");
        assert!(rx.try_recv().is_err());
        Ok(())
    }
}
