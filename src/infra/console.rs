use super::*;
use crossterm::event::{KeyEvent, KeyModifiers};
use std::net::{TcpStream, ToSocketAddrs};
use tungstenite::{client_tls, stream::MaybeTlsStream, Message as Frame};

fn ticket(client: &Client, name: &str) -> Result<Value> {
    let result = request(
        client
            .get(format!("https://hanasand.com/api/vm-console-ticket/{name}"))
            .timeout(Duration::from_secs(8)),
    )?;
    ensure!(result["ticket"].is_string(), "Workspace ticket unavailable");
    Ok(result["ticket"].clone())
}
fn input(k: KeyEvent) -> Option<String> {
    let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
    Some(match k.code {
        KeyCode::Char(c) if ctrl && c.is_ascii_alphabetic() => ((c as u8 & 31) as char).to_string(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter => "\r".into(),
        KeyCode::Backspace => "\x7f".into(),
        KeyCode::Esc => "\x1b".into(),
        KeyCode::Tab => "\t".into(),
        KeyCode::Up => "\x1b[A".into(),
        KeyCode::Down => "\x1b[B".into(),
        KeyCode::Right => "\x1b[C".into(),
        KeyCode::Left => "\x1b[D".into(),
        KeyCode::Home => "\x1b[H".into(),
        KeyCode::End => "\x1b[F".into(),
        KeyCode::Delete => "\x1b[3~".into(),
        _ => return None,
    })
}
// Permit ordinary cursor motion and color, never clipboard commands or terminal queries.
#[derive(Default)]
struct Filter(String);
impl Filter {
    fn render(&mut self, text: &str) -> String {
        let mut out = String::new();
        for c in text.chars() {
            if c == '\x1b' {
                self.0.clear();
                self.0.push(c);
                continue;
            }
            if self.0.is_empty() {
                if !c.is_control() || matches!(c, '\n' | '\r' | '\t' | '\x08') {
                    out.push(c)
                }
            } else if self.0.len() == 1 {
                if c == '[' {
                    self.0.push(c)
                } else {
                    self.0.clear()
                }
            } else if (c.is_ascii_digit() || c == ';') && self.0.len() < 48 {
                self.0.push(c)
            } else {
                if "ABCDEFGHJKdfm".contains(c) {
                    out.push_str(&self.0);
                    out.push(c)
                }
                self.0.clear()
            }
        }
        out
    }
}
pub(super) fn open(c: &Client, name: &str, host: bool) -> Result<()> {
    let mut auth = crate::auth::socket_auth()?;
    let kind = if host { "host" } else { "vm" };
    if !host {
        auth["workspaceTicket"] = ticket(c, name)?;
    }
    let addr = ("api.hanasand.com", 443)
        .to_socket_addrs()?
        .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(3)).ok())
        .context("Console service unavailable")?;
    addr.set_read_timeout(Some(Duration::from_secs(10)))?;
    addr.set_write_timeout(Some(Duration::from_secs(10)))?;
    let url = format!("wss://api.hanasand.com/api/ws/{kind}/{name}/console");
    let (mut ws, _) =
        client_tls(url.as_str(), addr).map_err(|_| anyhow::anyhow!("Console connection failed"))?;
    match ws.get_mut() {
        MaybeTlsStream::Rustls(t) => t
            .get_mut()
            .set_read_timeout(Some(Duration::from_millis(35)))?,
        _ => bail!("Encrypted console connection required"),
    }
    ws.send(Frame::text(auth.to_string()))?;
    let _guard = Screen::enter()?;
    execute!(
        io::stdout(),
        cursor::MoveTo(0, 0),
        terminal::Clear(terminal::ClearType::All)
    )?;
    print!("{kind} {name} · Connecting · Ctrl+] or F10 disconnects\r\n");
    io::stdout().flush()?;
    let mut ready = false;
    let start = Instant::now();
    let mut filter = Filter::default();
    'connection: loop {
        ensure!(
            ready || start.elapsed() < Duration::from_secs(40),
            "Console startup timed out"
        );
        match ws.read() {
            Ok(Frame::Text(s)) => {
                let v: Value = serde_json::from_str(&s)?;
                match v["type"].as_str() {
                    Some("desktop") => bail!("Graphical VM · open in Desktop or web."),
                    Some("status") => {
                        ready = false;
                        print!("{}\r\n", field(&v, "message"));
                        io::stdout().flush()?;
                    }
                    Some("ready") => {
                        ready = true;
                        let (cols, rows) = terminal::size()?;
                        ws.send(Frame::text(
                            json!({"type":"resize","cols":cols,"rows":rows}).to_string(),
                        ))?;
                    }
                    Some("output") => {
                        print!("{}", filter.render(v["data"].as_str().unwrap_or_default()));
                        io::stdout().flush()?;
                    }
                    Some("error") => bail!("{}", field(&v, "message")),
                    Some("renew-workspace") if !host => {
                        ws.send(Frame::text(
                            json!({"type":"workspace-auth","ticket":ticket(c,name)?}).to_string(),
                        ))?;
                    }
                    _ => {}
                }
            }
            Ok(Frame::Close(_)) => break,
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(e) => return Err(e.into()),
            _ => {}
        }
        let mut chunk = String::new();
        for _ in 0..256 {
            if !event::poll(Duration::ZERO)? {
                break;
            }
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if k.code == KeyCode::F(10)
                        || (k.modifiers.contains(KeyModifiers::CONTROL)
                            && k.code == KeyCode::Char(']'))
                        || (!ready && crate::input::cancel_key(k))
                    {
                        break 'connection;
                    }
                    if ready {
                        if let Some(data) = input(k) {
                            chunk.push_str(&data)
                        }
                    }
                }
                Event::Resize(cols, rows) if ready => ws.send(Frame::text(
                    json!({"type":"resize","cols":cols,"rows":rows}).to_string(),
                ))?,
                _ => {}
            }
        }
        if !chunk.is_empty() {
            ws.send(Frame::text(
                json!({"type":"input","data":chunk}).to_string(),
            ))?;
        }
    }
    let _ = ws.close(None);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters() {
        let mut f = Filter::default();
        assert_eq!(f.render("\x1b[3"), "");
        assert_eq!(f.render("1mred\x1b[0m"), "\x1b[31mred\x1b[0m");
        assert!(!f.render("\x1b]52;c;secret\x07\x1b[6n").contains('\x1b'));
        assert_eq!(
            input(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap(),
            "\x03"
        );
    }
}
