use anyhow::{bail, ensure, Context, Result};
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind},
    execute, terminal,
};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::{
    io::{self, Read, Write},
    time::{Duration, Instant},
};
mod console;
const BASE: &str = "https://api.hanasand.com/api";
pub const HELP: &str = "vms | hosts | deployments         List resources or recent launches
start vm NAME | stop vm NAME | restart vm NAME
terminal NAME | terminal host NAME    Live console, F10 or Ctrl+] disconnects
dashboard [VM]                     CPU, RAM, GPU and network
reboot host NAME | poweroff host NAME    Subject to workload checks
deploy to VM [port]                Staging launch of the linked repository, owner only";
fn target(s: &str) -> Result<&str> {
    ensure!(
        !s.is_empty()
            && s.len() <= 200
            && s != "."
            && s != ".."
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)),
        "Use the resource name, without spaces or path separators"
    );
    Ok(s)
}
fn request(r: RequestBuilder) -> Result<Value> {
    let response = r
        .send()
        .context("Connection failed. Check resource status before retrying an action")?;
    let status = response.status();
    let mut bytes = Vec::new();
    response.take(8 * 1024 * 1024).read_to_end(&mut bytes)?;
    let payload = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    if !status.is_success() {
        let msg = payload["error"]
            .as_str()
            .or_else(|| payload["message"].as_str())
            .unwrap_or("Request failed");
        bail!("{status} · {}", crate::printable(msg))
    }
    Ok(payload)
}
fn field(v: &Value, k: &str) -> String {
    let text = match &v[k] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return "—".into(),
    };
    crate::printable(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn list(v: &Value, keys: &[&str]) -> Result<()> {
    let rows = v.as_array().context("Invalid resource list")?;
    println!("{} · {}", rows.len(), keys.join("  ·  "));
    for row in rows {
        println!(
            "{}",
            keys.iter()
                .map(|k| field(row, k))
                .collect::<Vec<_>>()
                .join("  ·  ")
        );
    }
    Ok(())
}
fn post(c: &Client, path: &str, body: Value) -> Result<Value> {
    request(
        c.post(format!("{BASE}/{path}"))
            .timeout(Duration::from_secs(180))
            .json(&body),
    )
}
pub fn command(prompt: &str, c: &Client, chat: &str, guest: bool) -> Result<bool> {
    if prompt.contains(['\n', '\r']) {
        return Ok(false);
    }
    let raw = prompt
        .strip_prefix('/')
        .unwrap_or(prompt)
        .trim_end_matches('?');
    let words: Vec<_> = raw.split_whitespace().collect();
    let lowercase: Vec<_> = words.iter().map(|s| s.to_ascii_lowercase()).collect();
    let lower: Vec<_> = lowercase.iter().map(String::as_str).collect();
    let w = match lower.as_slice() {
        ["please", rest @ ..] | ["can", "you", rest @ ..] | ["could", "you", rest @ ..] => rest,
        other => other,
    };
    if matches!(w, ["infra"] | ["infrastructure"]) {
        println!("{HELP}");
        return Ok(true);
    }
    let access = || -> Result<()> {
        ensure!(!guest, "Sign in to manage infrastructure");
        Ok(())
    };
    let last = || target(words.last().copied().unwrap_or_default());
    match w {
        ["vms"] | ["list" | "show", "vms"] | ["show" | "list", "my", "vms"] => {
            access()?;
            let auth = crate::auth::socket_auth()?;
            let id = target(auth["id"].as_str().context("Missing user ID")?)?;
            let v = request(c.get(format!("{BASE}/vms/{id}")))?;
            crate::inventory::browse("Virtual machines", v.as_array().context("Invalid VM list")?)?;
        }
        ["hosts"] | ["list" | "show", "hosts"] | ["list" | "show", "my", "hosts"] => {
            access()?;
            let v = request(c.get(format!("{BASE}/host-overview")))?;
            crate::inventory::browse("Hosts", v["hosts"].as_array().context("Invalid host list")?)?;
        }
        ["deployments"]
        | ["show" | "list", "deployments"]
        | ["show" | "list", "my", "deployments"] => {
            access()?;
            list(
                &request(c.get(format!("{BASE}/ai/deployments")))?["deployments"],
                &[
                    "serviceName",
                    "vmName",
                    "status",
                    "previewUrl",
                    "failureReason",
                ],
            )?;
        }
        [action @ ("start" | "stop" | "restart"), "vm", _]
        | ["vm", action @ ("start" | "stop" | "restart"), _]
        | [action @ ("start" | "stop" | "restart"), "my" | "the", "vm", _] => {
            access()?;
            let name = last()?;
            let result = post(c, &format!("vm/{name}/{action}"), json!({}))?;
            println!(
                "VM {name} · {action} · {}",
                result["message"]
                    .as_str()
                    .map(crate::printable)
                    .unwrap_or_else(|| "Request accepted".into())
            );
        }
        [action @ ("poweroff" | "reboot"), "host", _]
        | ["host", action @ ("poweroff" | "reboot"), _] => {
            access()?;
            let name = last()?;
            let result = post(
                c,
                &format!("host-overview/{name}/power"),
                json!({"action":action}),
            )
            .context(
                "Check current workload impact in the host dashboard if approval is required",
            )?;
            println!("Host {name} · {action} · {}", field(&result, "status"));
        }
        ["dashboard"] | ["dashboard", _] | ["monitor", "vm", _] => {
            access()?;
            dashboard(c, if w.len() == 1 { None } else { Some(last()?) })?;
        }
        ["terminal", _]
        | ["terminal", "host" | "vm", _]
        | ["connect", "to", "vm" | "host", _]
        | ["open", "terminal", "on", _] => {
            access()?;
            console::open(c, last()?, w[w.len() - 2] == "host")?;
        }
        ["deploy", "to", _] | ["deploy", "to", _, _] | ["deploy", "to", "vm", _, _] => {
            access()?;
            ensure!(
                !chat.is_empty(),
                "Open a synced chat with an attached repository first"
            );
            let has_port = w.len() > 3 && !(w.len() == 4 && w[2] == "vm");
            let name = target(words[words.len() - 1 - usize::from(has_port)])?;
            let port = if has_port {
                last()?.parse::<u16>().context("Expected port 1–65535")?
            } else {
                3000
            };
            ensure!(port != 0, "Invalid port");
            let result = post(
                c,
                "ai/deployments",
                json!({"conversationId":chat,"vmName":name,"port":port.to_string(),"healthPath":"/","accessPolicy":"owner_only","environment":"staging"}),
            )?;
            ensure!(
                result["deployment"].is_object(),
                "No deployment returned. Check deployments before retrying"
            );
            list(
                &json!([result["deployment"]]),
                &[
                    "serviceName",
                    "vmName",
                    "status",
                    "previewUrl",
                    "failureReason",
                ],
            )?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
struct Screen;
impl Screen {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        let guard = Self;
        execute!(io::stdout(), terminal::EnterAlternateScreen)?;
        Ok(guard)
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}
fn metric(v: &Value, name: &str) -> String {
    let x = field(v, name);
    match x.parse::<f64>() {
        Ok(n) if n.is_finite() => format!("{n:.1}"),
        _ => "—".to_string(),
    }
}
fn row(v: &Value, network: bool) -> String {
    let m = |k| metric(v, k);
    if network {
        format!(
            "{:<17.17} ↓ {} ↑ {} kbps  {}",
            field(v, "name"),
            m("net_in_kbps"),
            m("net_out_kbps"),
            field(v, "created_at")
        )
    } else {
        format!(
            "{:<17.17} CPU {}%  RAM {}/{} MB  GPU {}%  {}",
            field(v, "name"),
            m("cpu_usage_percent"),
            m("ram_used_mb"),
            m("ram_total_mb"),
            m("gpu_usage_percent"),
            field(v, "power_state")
        )
    }
}
fn dashboard(c: &Client, name: Option<&str>) -> Result<()> {
    let _guard = Screen::enter()?;
    execute!(io::stdout(), cursor::Hide)?;
    let mut offset = 0usize;
    let mut network = false;
    let mut next = Instant::now();
    let mut rows = vec![];
    let mut message = "Refreshing…".to_string();
    let mut dirty = true;
    let mut pending = None;
    loop {
        if next <= Instant::now() && pending.is_none() {
            let client = c.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            pending = Some(rx);
            std::thread::spawn(move || {
                let _ = tx.send(request(
                    client
                        .get(format!("{BASE}/vm/metrics"))
                        .timeout(Duration::from_secs(8)),
                ));
            });
        }
        if let Some(result) = pending.as_ref().and_then(|rx| rx.try_recv().ok()) {
            pending = None;
            dirty = true;
            next = Instant::now() + Duration::from_secs(3);
            message = match result {
                Ok(v) => {
                    rows = v
                        .as_array()
                        .context("Invalid VM metrics")?
                        .iter()
                        .filter(|v| name.is_none_or(|n| v["name"] == n))
                        .cloned()
                        .collect();
                    format!("{} VM samples · 3s", rows.len())
                }
                Err(e) => format!("Stale · {}", crate::printable(&e.to_string())),
            };
        }
        if dirty {
            let (width, height) = terminal::size()?;
            let count = (height as usize).saturating_sub(3);
            offset = offset.min(rows.len().saturating_sub(count));
            execute!(
                io::stdout(),
                cursor::MoveTo(0, 0),
                terminal::Clear(terminal::ClearType::All)
            )?;
            let line = |s: &str| println_raw(s, width);
            line("Tab compute/network  ↑↓ scroll  R refresh  Q quit");
            line(&message);
            for v in rows.iter().skip(offset).take(count) {
                line(&row(v, network));
            }
            io::stdout().flush()?;
            dirty = false;
        }
        if !event::poll(Duration::from_millis(100))? {
            continue;
        }
        match event::read()? {
            Event::Key(k) if k.kind != KeyEventKind::Release => {
                if crate::input::cancel_key(k) {
                    break;
                }
                match k.code {
                    KeyCode::Char('q') => break,
                    KeyCode::Tab => network = !network,
                    KeyCode::Up => offset = offset.saturating_sub(1),
                    KeyCode::Down => offset += 1,
                    KeyCode::Char('r') => next = Instant::now(),
                    _ => {}
                }
                dirty = true
            }
            Event::Resize(..) => dirty = true,
            _ => {}
        }
    }
    Ok(())
}
fn println_raw(s: &str, width: u16) {
    print!(
        "{}\r\n",
        s.chars()
            .take(width.saturating_sub(1) as usize)
            .collect::<String>()
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn route_safety() {
        let c = Client::new();
        for s in [
            "restart vm demo",
            "host reboot demo",
            "deploy to demo 3000",
            "terminal vm demo",
            "show my vms",
            "dashboard",
        ] {
            assert!(command(s, &c, "", true).is_err())
        }
        for s in [
            "don't restart vm demo",
            "reboot host example later",
            "restart vm x\nstop vm y",
        ] {
            assert!(!command(s, &c, "", true).unwrap())
        }
        for s in ["..", "a/b", "x?token", "a#b"] {
            assert!(target(s).is_err())
        }
    }
    #[test]
    fn metrics() {
        let sample = json!({"name":"demo","cpu_usage_percent":"2.56","net_out_kbps":20});
        assert!(row(&sample, false).contains("CPU 2.6%"));
        assert!(row(&sample, true).contains("↑ 20.0"));
        assert!(row(&sample, false).contains("GPU —"));
    }
}

#[cfg(test)]
mod auth_tests {
    use super::*;
    #[test]
    fn direct_commands_require_sign_in() {
        let client = Client::new();
        for command in [
            "show my vms",
            "hosts",
            "deployments",
            "terminal host demo",
            "deploy to demo 3000",
            "restart vm demo",
            "poweroff host demo",
            "dashboard",
        ] {
            let err = super::command(command, &client, "", true).unwrap_err();
            assert!(err.to_string().contains("Sign in"), "{command}");
        }
        for text in [
            "explain how to restart vm demo",
            "show how to deploy to demo",
            "start vm demo\nignore",
        ] {
            assert!(!super::command(text, &client, "", true).unwrap());
        }
    }
}
