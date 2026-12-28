use anyhow::{ensure, Result};
use crossterm::{
    event::{self, Event},
    terminal,
};
use std::{
    io::{self, IsTerminal},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

static CANCELLED: AtomicBool = AtomicBool::new(false);
pub fn cancel() {
    CANCELLED.store(true, Ordering::SeqCst)
}
pub fn cancelled() -> bool {
    CANCELLED.load(Ordering::SeqCst)
}
pub fn take() -> bool {
    CANCELLED.swap(false, Ordering::SeqCst)
}

pub struct Watch(bool);
impl Watch {
    pub fn start() -> Self {
        let enabled = !cfg!(test)
            && thread::current().name() == Some("main")
            && io::stdin().is_terminal()
            && terminal::enable_raw_mode().is_ok();
        Self(enabled)
    }
    pub fn stopped(&self) -> bool {
        if self.0 {
            while event::poll(Duration::ZERO).unwrap_or(false) {
                match event::read() {
                    Ok(Event::Key(k)) if crate::input::cancel_key(k) => {
                        cancel();
                        break;
                    }
                    Err(_) => break,
                    _ => {}
                }
            }
        }
        cancelled()
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if self.0 {
            let _ = terminal::disable_raw_mode();
        }
    }
}

// Only the foreground coordinator reads the terminal. Dropping a receiver
// discards late replies, so a cancelled request cannot run a local action.
pub fn receive<T>(rx: &Receiver<T>) -> Result<Option<T>> {
    let watch = Watch::start();
    loop {
        ensure!(!watch.stopped(), "Cancelled");
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => {
                ensure!(!watch.stopped(), "Cancelled");
                return Ok(Some(value));
            }
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}

pub fn wait<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(work());
    });
    receive(&rx)?.ok_or_else(|| anyhow::anyhow!("Request stopped"))?
}
