use anyhow::{ensure, Result};
use crossterm::{
    event::{self, Event},
    terminal,
};
use std::{
    io::{self, IsTerminal},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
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
                    Ok(e) => {
                        if crate::plan::key(e).is_err() {
                            cancel();
                            break;
                        }
                        if crate::plan::pending() || cancelled() {
                            break;
                        }
                    }
                    Err(_) => break,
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
pub fn receive<T>(rx: &Receiver<T>, mut progress: impl FnMut()) -> Result<Option<T>> {
    let watch = Watch::start();
    loop {
        ensure!(!watch.stopped(), "Cancelled");
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(value) => {
                ensure!(!watch.stopped(), "Cancelled");
                return Ok(Some(value));
            }
            Err(RecvTimeoutError::Timeout) => progress(),
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
        }
    }
}
