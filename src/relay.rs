use anyhow::{ensure, Context, Result};
use std::{
    net::TcpStream,
    time::{Duration, Instant},
};
use tungstenite::{connect, stream::MaybeTlsStream, Message, WebSocket};

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
pub struct Live {
    socket: Socket,
    code: String,
    started: Instant,
    last: Instant,
    pending: String,
}
impl Live {
    pub fn start() -> Result<Self> {
        let auth = crate::auth::socket_auth()?;
        let (mut socket, _) = connect("wss://api.hanasand.com/api/ws/terminal-live")?;
        let stream = match socket.get_mut() {
            MaybeTlsStream::Rustls(r) => r.get_mut(),
            _ => anyhow::bail!("Expected secure connection"),
        };
        stream.set_read_timeout(Some(Duration::from_secs(12)))?;
        stream.set_write_timeout(Some(Duration::from_secs(3)))?;
        socket.send(Message::text(auth.to_string()))?;
        let value: serde_json::Value = serde_json::from_str(socket.read()?.to_text()?)?;
        let code =
            uuid::Uuid::parse_str(value["id"].as_str().context("Stream unavailable")?)?.to_string();
        let started = Instant::now();
        Ok(Self {
            socket,
            code,
            started,
            last: started,
            pending: String::new(),
        })
    }
    pub fn label(&self) -> String {
        format!("Read only · watch {} · Esc stop", self.code)
    }
    pub fn update(&mut self, before: Option<&str>, after: &str) -> Result<()> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(1800),
            "Share expired"
        );
        if let Some(old) = before {
            self.pending.push_str(delta(old, after));
        }
        if self.last.elapsed() >= Duration::from_millis(200) {
            if !self.pending.is_empty() {
                let cut = self.pending.len().saturating_sub(24576);
                let tail = self.pending[self.pending.ceil_char_boundary(cut)..].to_string();
                self.socket.send(Message::text(tail))?;
                self.pending.clear();
                self.last = Instant::now();
            } else if self.last.elapsed() > Duration::from_secs(15) {
                self.socket.send(Message::Ping(Vec::new().into()))?;
                self.last = Instant::now();
            }
        }
        Ok(())
    }
}
impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.socket.close(None);
    }
}
fn delta<'a>(old: &str, new: &'a str) -> &'a str {
    if let Some(extra) = new.strip_prefix(old) {
        return extra;
    }
    // After log rotation, avoid replaying text that predates the share.
    let index = old.ceil_char_boundary(old.len().saturating_sub(128));
    let anchor = &old[index..];
    if anchor.len() < 32 {
        return "";
    }
    new.rsplit_once(anchor).map_or("", |(_, tail)| tail)
}
#[test]
fn only_new_output() {
    assert_eq!(delta("private", "privatenew"), "new");
    assert_eq!(delta("private", "different"), "");
    let long = "ø".repeat(512);
    assert_eq!(delta(&long, &format!("{}next", &long[60..])), "next");
}
