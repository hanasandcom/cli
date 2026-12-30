mod native;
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
pub fn signed_in(lock: File) {
    ACTIVE.store(false, Ordering::Release);
    drop(lock);
}
pub fn printed() -> bool {
    PRINTED.get()
}
// Only the guest transport uses this application-specific pseudonym. Never
// persist or transmit the OS identifier. Missing IDs share the server IP limit.
pub fn device_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| {
        machine_identity()
            .as_deref()
            .and_then(fingerprint)
            .unwrap_or_else(|| "unavailable".into())
    })
}

fn fingerprint(raw: &str) -> Option<String> {
    use ring::hmac;
    let id = uuid::Uuid::parse_str(raw.trim()).ok()?;
    if id.is_nil() || id.as_bytes().iter().all(|b| *b == 255) {
        return None;
    }
    let key = hmac::Key::new(hmac::HMAC_SHA256, b"com.hanasand.cli/guest-device/v2");
    let tag = hmac::sign(&key, id.as_bytes());
    let mut result = String::from("v2.");
    for byte in tag.as_ref() {
        use std::fmt::Write;
        write!(&mut result, "{byte:02x}").ok()?;
    }
    Some(result)
}

#[cfg(target_os = "macos")]
fn machine_identity() -> Option<String> {
    let output = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()?
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == "\"IOPlatformUUID\"").then(|| value.trim().trim_matches('"').to_owned())
        })
}

#[cfg(target_os = "linux")]
fn machine_identity() -> Option<String> {
    [
        "/etc/machine-id",
        "/var/lib/dbus/machine-id",
        "/sys/class/dmi/id/product_uuid",
    ]
    .iter()
    .filter_map(|path| std::fs::read_to_string(path).ok())
    .find(|id| fingerprint(id).is_some())
}

#[cfg(windows)]
fn machine_identity() -> Option<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut buf = [0u16; 64];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: the two inputs are static NUL-terminated wide strings. RegGetValueW
    // writes at most the supplied byte count to the aligned UTF-16 buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            windows_sys::w!("SOFTWARE\\Microsoft\\Cryptography"),
            windows_sys::w!("MachineGuid"),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    if status != 0 {
        return None;
    }
    String::from_utf16(&buf[..buf.iter().position(|c| *c == 0)?]).ok()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn machine_identity() -> Option<String> {
    None
}

#[test]
fn guest_fingerprint_is_independent_of_profile_and_uuid_format() {
    let raw = "197a3fb0-4ec5-4392-a652-ebe303cc7c14";
    let first = fingerprint(raw).unwrap();
    assert_eq!(first.len(), 67);
    assert!(first.starts_with("v2."));
    assert!(!first.contains(raw));
    assert_eq!(
        Some(first.clone()),
        fingerprint("197A3FB04EC54392A652EBE303CC7C14\n")
    );
    assert_ne!(
        Some(first),
        fingerprint("197a3fb0-4ec5-4392-a652-ebe303cc7c15")
    );
    for bad in [
        "",
        "uninitialized",
        "00000000000000000000000000000000",
        "ffffffffffffffffffffffffffffffff",
    ] {
        assert!(fingerprint(bad).is_none());
    }
}

// Per-process key. A signed server challenge binds one request to this socket.
// This proves possession of the session key, not hardware attestation.
pub struct Proof(ring::signature::Ed25519KeyPair);
impl Proof {
    pub fn current() -> Result<&'static Self> {
        static KEY: std::sync::OnceLock<Option<Proof>> = std::sync::OnceLock::new();
        KEY.get_or_init(|| {
            let data =
                ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new())
                    .ok()?;
            ring::signature::Ed25519KeyPair::from_pkcs8(data.as_ref())
                .ok()
                .map(Proof)
        })
        .as_ref()
        .context("Could not start guest session.")
    }
    pub fn public(&self) -> String {
        use ring::signature::KeyPair;
        hex(self.0.public_key().as_ref())
    }
    pub fn envelope(&self, token: &str, body: &str) -> Result<String> {
        ensure!(
            token.len() == 76
                && token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
            "Invalid guest session."
        );
        let signature = self
            .0
            .sign(format!("hanasand-guest-v1\n{token}\n{body}").as_bytes());
        let mut envelope = serde_json::json!({"body":body,"signature":hex(signature.as_ref())});
        if let Some(tool) = std::env::var_os("HANASAND_GUEST_PIV_TOOL") {
            envelope["attestation"] =
                attest_piv(std::path::Path::new(&tool), token).map_err(|_| {
                    anyhow::anyhow!("Check your YubiKey or unset HANASAND_GUEST_PIV_TOOL.")
                })?;
        }
        if let Some(native) = native::proof(token) {
            envelope["native"] = native;
        }
        Ok(envelope.to_string())
    }
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

#[test]
fn signed_prompt_binds_token_and_body() -> Result<()> {
    let proof = Proof::current()?;
    let value: serde_json::Value = serde_json::from_str(&proof.envelope(&"x".repeat(76), "hei")?)?;
    assert_eq!(value["body"], "hei");
    assert_eq!(proof.public().len(), 64);
    assert_eq!(value["signature"].as_str().unwrap().len(), 128);
    assert!(proof.envelope("bad", "hei").is_err());
    Ok(())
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
pub enum Update {
    Usage(u64, u64, Option<f64>),
    Text(String),
    Meta(String, String),
    Draft(crate::chat::Message, u64),
}
pub struct Stream(Sender<Update>);
fn redraw_window(bytes: usize) -> Duration {
    Duration::from_millis(if bytes > 4096 {
        4
    } else if bytes > 512 {
        8
    } else {
        12
    })
}
#[test]
fn large_stream_chunks_do_not_stall() {
    assert!(redraw_window(5000) < redraw_window(16));
    assert!(!redraw_window(0).is_zero());
}
impl Stream {
    pub fn send(&self, text: String) -> Result<()> {
        self.0
            .send(Update::Text(text))
            .map_err(|_| anyhow::anyhow!("Cancelled"))
    }
    pub fn usage(&self, event: &serde_json::Value) {
        let _ = self.0.send(Update::Usage(
            event["contextTokens"].as_u64().unwrap_or_default(),
            event["contextMaxTokens"].as_u64().unwrap_or_default(),
            crate::usage::decode_rate(event),
        ));
    }
    pub fn meta(&self, model: &str, summary: &str) {
        let _ = self.0.send(Update::Meta(model.into(), summary.into()));
    }
    pub fn draft(&self, card: serde_json::Value, attempt: u64) -> Result<()> {
        let mut m = crate::chat::Message::new("assistant", String::new());
        m.preview = Some(card);
        self.0
            .send(Update::Draft(m, attempt))
            .map_err(|_| anyhow::anyhow!("Cancelled"))
    }
}
pub fn read(input: impl Read, stream: &Stream) -> Result<String> {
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
    work: impl FnOnce(Stream) -> Result<T> + Send + 'static,
) -> Result<(T, crate::viewer::Resume)> {
    PRINTED.set(false);
    let (tx, rx) = mpsc::channel::<Update>();
    let mut resume = crate::viewer::Resume::Fresh;

    let foreground = std::thread::current().name() == Some("main");
    let watch = crate::interrupt::Watch::start();
    let (done, result) = mpsc::channel();
    let timing = crate::latency::current();
    let (alive, stop) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        crate::latency::install(timing);
        let _guard = active().then(|| LANE.lock().unwrap_or_else(|e| e.into_inner()));
        if stop.try_recv() == Err(mpsc::TryRecvError::Disconnected) {
            return;
        }
        let _ = done.send(work(Stream(tx)));
    });
    let start = std::time::Instant::now();
    let mut tick = 0;
    let mut label = String::from("Hanasand AI");
    let mut renderer = crate::display::Renderer::default();
    let mut pending = String::new();
    let mut last_draw = std::time::Instant::now();
    loop {
        let frame = start.elapsed().as_millis() / 110;
        if foreground && !PRINTED.get() && tick < frame && !crate::headless::active() {
            tick = frame;
            print!(
                "\r\x1b[2K{}",
                crate::ui::pulse(start.elapsed(), &crate::plan::progress(&label))
            );
            std::io::stdout().flush()?;
        }
        ensure!(!watch.stopped(), "Cancelled");
        ensure!(!crate::plan::pending(), "Redirected");
        let timeout = if pending.is_empty() {
            Duration::from_millis(50)
        } else {
            redraw_window(pending.len()).saturating_sub(last_draw.elapsed())
        };
        if !pending.is_empty() && (timeout.is_zero() || pending.len() >= 8192) {
            renderer.push(&pending, start);
            pending.clear();
            std::io::stdout().flush()?;
            last_draw = std::time::Instant::now();
        }
        match rx.recv_timeout(timeout) {
            Ok(Update::Usage(used, limit, rate)) if foreground => {
                crate::ui::context(used, limit);
                renderer.measured = rate;
            }
            Ok(Update::Meta(model, summary)) if foreground => crate::ui::info(&model, &summary),
            Ok(Update::Draft(m, attempt))
                if foreground && matches!(resume, crate::viewer::Resume::Fresh) =>
            {
                resume = crate::viewer::building(&m, attempt, &rx)?;
                if matches!(resume, crate::viewer::Resume::Orbit(_)) {
                    break;
                }
            }
            Ok(Update::Text(s)) if foreground && !s.is_empty() => {
                if let Some(progress) = s.strip_prefix('\0') {
                    label = crate::printable(progress)
                        .replace(['\n', '\t'], " ")
                        .trim()
                        .to_string();
                    crate::ui::event(&label);
                    continue;
                }
                if !PRINTED.replace(true) {
                    crate::bench::record("first visible text", start.elapsed());
                    print!("\r\x1b[2K");
                    renderer.push(&s, start);
                    std::io::stdout().flush()?;
                    last_draw = std::time::Instant::now();
                } else {
                    pending.push_str(&s)
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            _ => {}
        }
    }
    if !pending.is_empty() || (PRINTED.get() && renderer.measured.is_some()) {
        renderer.push(&pending, start);
    }
    drop(alive);
    if PRINTED.get() {
        print!("\r\n");
        std::io::stdout().flush()?;
    }
    if foreground && !PRINTED.get() && tick > 0 {
        print!("\r\x1b[2K");
        std::io::stdout().flush()?;
    }
    Ok((result.recv().context("Guest request stopped")??, resume))
}

// Opt in with an absolute executable path. Never provision a card or request a PIN.
fn attest_piv(tool: &std::path::Path, token: &str) -> Result<serde_json::Value> {
    use std::process::{Command, Stdio};
    use wait_timeout::ChildExt;
    ensure!(tool.is_absolute(), "Invalid PIV tool path.");
    let dir = tempfile::tempdir()?;
    let run = |args: &[&str]| -> Result<()> {
        let mut child = Command::new(tool)
            .args(args)
            .current_dir(dir.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let Some(status) = child.wait_timeout(std::time::Duration::from_secs(12))? else {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("YubiKey timed out.");
        };
        ensure!(status.success(), "YubiKey unavailable.");
        Ok(())
    };
    std::fs::write(
        dir.path().join("challenge"),
        format!("hanasand-guest-hardware-v1\n{token}"),
    )?;
    run(&["-a", "read-certificate", "-s", "f9", "-o", "factory.pem"])?;
    run(&["-a", "attest", "-s", "9e", "-o", "leaf.pem"])?;
    run(&[
        "--sign",
        "-s",
        "9e",
        "-H",
        "SHA256",
        "-A",
        "ECCP256",
        "-i",
        "challenge",
        "-o",
        "signature",
    ])?;
    Ok(serde_json::json!({
        "factory":std::fs::read_to_string(dir.path().join("factory.pem"))?,
        "leaf":std::fs::read_to_string(dir.path().join("leaf.pem"))?,
        "signature":hex(&std::fs::read(dir.path().join("signature"))?)
    }))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drafts_are_not_assistant_text() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let stream = Stream(tx);
        let card = serde_json::json!({"version":1,"sections":[{"type":"scene3d","objects":[{"type":"sphere","size":[1,1,1],"position":[0,0,0],"color":"#AA44FF"}]}]});
        stream.draft(card.clone(), 2)?;
        let Update::Draft(m, 2) = rx.recv()? else {
            panic!("expected a geometry update")
        };
        assert!(m.content.is_empty());
        assert!(crate::viewer::has_scene(&m));
        drop(rx);
        assert!(stream.draft(card, 3).is_err());
        Ok(())
    }
    #[test]
    fn complete_frames_only() -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let tx = Stream(tx);
        assert_eq!(read(b"\"hei\"\n\"!\"\nnull\n".as_slice(), &tx)?, "hei!");
        assert_eq!(
            rx.try_iter()
                .map(|event| match event {
                    Update::Text(s) => s,
                    _ => panic!(),
                })
                .collect::<String>(),
            "hei!"
        );
        assert!(read(b"\"partial\"\n".as_slice(), &tx).is_err());
        let (tx, rx) = mpsc::channel();
        let tx = Stream(tx);
        assert_eq!(read(b"\"{}\"\nnull\n".as_slice(), &tx)?, "{}");
        assert!(rx.try_recv().is_err());
        Ok(())
    }
}
