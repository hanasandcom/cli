use anyhow::{ensure, Context, Result};
use reqwest::{blocking::Client, redirect::Policy};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tempfile::NamedTempFile;

const BASE: &str = "https://hanasand.com/cli-releases";
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    history: Option<serde_json::Value>,
    version: String,
    assets: HashMap<String, Asset>,
}
#[derive(Deserialize)]
struct Asset {
    size: u64,
    sha256: String,
}

fn version(s: &str) -> Result<[u32; 3]> {
    let parts = s
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        parts.len() == 3 && format!("{}.{}.{}", parts[0], parts[1], parts[2]) == s,
        "Invalid release version"
    );
    Ok([parts[0], parts[1], parts[2]])
}

fn release_client() -> Result<Client> {
    anyhow::ensure!(!crate::offline::active(), "Offline");
    let client = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .timeout(Duration::from_secs(120))
        .build()?;
    Ok(client)
}

fn verify(bytes: &[u8], public: &[u8]) -> Result<Manifest> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let text = std::str::from_utf8(bytes)?.trim_end();
    let (doc, suffix) = text
        .rsplit_once(",\"signature\":\"")
        .context("Unsigned release")?;
    let sig = STANDARD.decode(
        suffix
            .strip_suffix("\"}")
            .context("Invalid signature field")?,
    )?;
    let data = format!("Hanasand CLI release v1\n{doc}}}");
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, public)
        .verify(data.as_bytes(), &sig)
        .map_err(|_| anyhow::anyhow!("Invalid release signature"))?;
    let manifest: Manifest = serde_json::from_str(text)?;
    version(&manifest.version)?;
    Ok(manifest)
}

#[test]
fn signature_required() -> Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let doc = r#"{"assets":{},"version":"0.1.106"}"#;
    let sig = key.sign(format!("Hanasand CLI release v1\n{doc}").as_bytes());
    let signed = format!(
        "{},\"signature\":\"{}\"}}",
        &doc[..doc.len() - 1],
        STANDARD.encode(sig)
    );
    let public = key.public_key().as_ref();
    assert!(verify(signed.as_bytes(), public).is_ok());
    assert!(verify(doc.as_bytes(), public).is_err());
    assert!(verify(signed.replace("106", "107").as_bytes(), public).is_err());
    assert!(verify(signed.as_bytes(), &[0; 32]).is_err());
    Ok(())
}

fn latest(client: &Client) -> Result<Manifest> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let mut bytes = Vec::new();
    client
        .get(format!("{BASE}/latest.json"))
        .timeout(Duration::from_secs(15))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(crate::sync::network_error)?
        .take(524289)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 524288, "Manifest too large");
    verify(
        &bytes,
        &STANDARD.decode(include_str!("../release.pub").trim())?,
    )
}

type History = Vec<(String, String)>;

fn valid_history(rows: &History, latest: &str) -> bool {
    rows.first().is_some_and(|r| r.0 == latest)
        && rows.iter().all(|(v, text)| {
            version(v).is_ok() && !text.trim().is_empty() && !text.chars().any(char::is_control)
        })
        && rows
            .windows(2)
            .all(|pair| version(&pair[0].0).ok() > version(&pair[1].0).ok())
}

fn bundled() -> History {
    serde_json::from_str(include_str!("../releases.json")).expect("invalid bundled releases")
}

pub fn versions() {
    let mut history = bundled();
    println!("Hanasand CLI  {}", crate::VERSION);
    match release_client().and_then(|client| latest(&client)) {
        Ok(m) => {
            let status = match version(&m.version)
                .unwrap()
                .cmp(&version(crate::VERSION).unwrap())
            {
                std::cmp::Ordering::Greater => "Run hanasand update",
                std::cmp::Ordering::Equal => "Up to date",
                std::cmp::Ordering::Less => "Local build is newer",
            };
            if let Some(rows) = m
                .history
                .and_then(|v| serde_json::from_value::<History>(v).ok())
            {
                if valid_history(&rows, &m.version) && rows.ends_with(&history) {
                    history = rows;
                }
            }
            println!("Latest release  {}  ·  {status}", m.version);
        }
        Err(_) => println!("Latest release unavailable. Try again later."),
    }
    println!("\nRelease history");
    for (v, notes) in history {
        println!("  {v:<8}  {notes}");
    }
}

fn installation() -> Result<PathBuf> {
    let path = if cfg!(windows) {
        dirs::data_local_dir()
            .context("Missing local app directory")?
            .join("Hanasand/bin/hanasand.exe")
    } else {
        dirs::home_dir()
            .context("Missing home directory")?
            .join(".local/bin/hanasand")
    };
    ensure!(
        path.symlink_metadata()?.is_file()
            && path.canonicalize()? == env::current_exe()?.canonicalize()?,
        "Updates are available for installer-managed copies only"
    );
    Ok(path)
}

fn asset_name() -> Result<String> {
    let os = match env::consts::OS {
        "macos" => "darwin",
        "linux" => "linux",
        "windows" => "windows",
        _ => anyhow::bail!("Unsupported operating system"),
    };
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        _ => anyhow::bail!("Unsupported architecture"),
    };
    Ok(format!("hanasand-{os}-{arch}{}", env::consts::EXE_SUFFIX))
}

fn stage(dir: &Path, asset: &Asset, source: impl Read) -> Result<NamedTempFile> {
    ensure!(
        (1..=64 * 1024 * 1024).contains(&asset.size),
        "Invalid CLI download size"
    );
    let mut file = NamedTempFile::new_in(dir)?;
    let mut reader = source.take(asset.size + 1);
    let mut hash = Sha256::new();
    let mut buf = [0; 32768];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    ensure!(
        reader.limit() == 1 && format!("{:x}", hash.finalize()) == asset.sha256,
        "CLI download failed verification"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    file.as_file().sync_all()?;
    Ok(file)
}

fn replace(file: NamedTempFile, path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        // Windows may lock a running executable until every session exits.
        let old = path.with_extension("exe.previous");
        fs::rename(path, &old)?;
        if let Err(err) = file.persist_noclobber(path) {
            fs::rename(&old, path)?;
            return Err(err.into());
        }
    }
    #[cfg(not(windows))]
    file.persist(path)?;
    Ok(())
}

fn check(path: &Path, started: Option<&same_file::Handle>) -> Result<Option<String>> {
    let dir = path.parent().context("Missing installation directory")?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join(".hanasand-update.lock"))?;
    lock.try_lock().context("Another update is in progress")?;
    #[cfg(windows)]
    let _ = fs::remove_file(path.with_extension("exe.previous"));
    if let Some(handle) = started {
        ensure!(
            &same_file::Handle::from_path(path)? == handle,
            "Installation already changed"
        );
    }
    let original = fs::read(path)?;
    let client = release_client()?;
    let manifest = latest(&client)?;
    if version(&manifest.version)? <= version(crate::VERSION)? {
        return Ok(None);
    }
    let name = asset_name()?;
    let asset = manifest
        .assets
        .get(&name)
        .context("Missing platform build")?;
    let response = client
        .get(format!("{BASE}/{}/{name}", manifest.version))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(crate::sync::network_error)?;
    let file = stage(dir, asset, response)?;
    ensure!(fs::read(path)? == original, "CLI changed during download");
    replace(file, path)?;
    *READY.lock().unwrap() = Some((path.to_owned(), asset.sha256.clone()));
    Ok(Some(manifest.version))
}

static READY: std::sync::Mutex<Option<(PathBuf, String)>> = std::sync::Mutex::new(None);
const HANDOFF: &str = "HANASAND_UPDATE_CHANNEL";
#[derive(serde::Serialize, Deserialize)]
pub struct Resume {
    pub account: String,
    pub file: Option<String>,
    pub turns: Vec<crate::chat::Message>,
    pub destination: String,
    pub model: String,
    pub plan: String,
}
pub fn receive() -> Result<Option<Resume>> {
    let Ok(channel) = env::var(HANDOFF) else {
        return Ok(None);
    };
    env::remove_var(HANDOFF);
    let (port, key) = channel.split_once(':').context("Invalid update channel")?;
    let mut stream =
        std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port.parse::<u16>()?))?;
    stream.set_read_timeout(Some(Duration::from_secs(20)))?;
    stream.write_all(key.as_bytes())?;
    let resume: Resume = serde_json::from_reader(std::io::BufReader::new(stream))?;
    ensure!(
        resume
            .turns
            .iter()
            .all(|m| matches!(m.role.as_str(), "user" | "assistant")),
        "Unexpected chat role"
    );
    Ok(Some(resume))
}
pub fn switch(
    account: &str,
    library: &crate::history::Library,
    history: &[crate::chat::Message],
) -> Result<Option<(std::process::Child, std::net::TcpStream)>> {
    let Some((path, hash)) = READY.lock().unwrap().take() else {
        return Ok(None);
    };
    ensure!(
        format!("{:x}", Sha256::digest(fs::read(&path)?)) == hash,
        "Updated executable changed"
    );
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let key = uuid::Uuid::new_v4().simple().to_string();
    let mut cmd = std::process::Command::new(path);
    if account.is_empty() {
        cmd.arg("guest");
    }
    let mut child = cmd
        .env(HANDOFF, format!("{}:{key}", listener.local_addr()?.port()))
        .env("HANASAND_APPROVALS", crate::policy::mode())
        .spawn()?;
    let start = std::time::Instant::now();
    loop {
        ensure!(child.try_wait()?.is_none(), "Updated CLI exited");
        if start.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Update handoff timed out")
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                stream.set_write_timeout(Some(Duration::from_secs(15)))?;
                let mut proof = [0; 32];
                if stream.read_exact(&mut proof).is_err() || proof != key.as_bytes() {
                    continue;
                }
                let data = serde_json::to_vec(&Resume {
                    account: account.into(),
                    file: library.current_file(),
                    turns: if account.is_empty() {
                        history[1..].to_vec()
                    } else {
                        vec![]
                    },
                    plan: crate::plan::snapshot()?,
                    model: crate::usage::selected(),
                    destination: crate::remote::destination(),
                })?;
                stream.write_all(&data)?;
                return Ok(Some((child, stream)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(30))
            }
            Err(e) => return Err(e.into()),
        }
    }
}
pub fn manual() -> Result<()> {
    match check(&installation()?, None)? {
        Some(v) => println!("Installed Hanasand CLI {v}."),
        None => println!("Hanasand CLI {} is up to date.", crate::VERSION),
    }
    Ok(())
}

pub fn background() {
    if env::var("HANASAND_AUTO_UPDATE").as_deref() == Ok("0") {
        return;
    }
    let Ok(path) = installation() else { return };
    // Pin this session to the file it started with. An older session must
    // never replace a newer executable installed by another process.
    let Ok(started) = same_file::Handle::from_path(&path) else {
        return;
    };
    let _ = thread::Builder::new()
        .name("hanasand-update".into())
        .spawn(move || loop {
            if same_file::Handle::from_path(&path).ok().as_ref() != Some(&started) {
                break;
            }
            if matches!(check(&path, Some(&started)), Ok(Some(_))) {
                break;
            }
            thread::sleep(INTERVAL)
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn release_history_is_current_and_ordered() {
        let mut rows = bundled();
        assert!(valid_history(&rows, crate::VERSION));
        assert_eq!(rows.last().unwrap().0, "0.1.0");
        rows[1].1.push('\x1b');
        assert!(!valid_history(&rows, crate::VERSION));
        rows[1] = rows[0].clone();
        assert!(!valid_history(&rows, crate::VERSION));
    }
    use super::*;
    #[test]
    fn releases_are_numeric() {
        assert!(version("0.1.10").unwrap() > version("0.1.9").unwrap());
        for v in ["0.1.2/..", "1.0", "1.02.1", "1.0.1-beta", "1.0.1.2"] {
            assert!(version(v).is_err())
        }
    }
    #[test]
    fn failed_downloads_preserve_installation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("hanasand");
        fs::write(&path, b"old")?;
        let asset = Asset {
            size: 3,
            sha256: format!("{:x}", Sha256::digest(b"new")),
        };
        for bytes in [b"no".as_slice(), b"bad", b"new!"] {
            assert!(stage(dir.path(), &asset, bytes).is_err());
            assert_eq!(fs::read(&path)?, b"old");
        }
        replace(stage(dir.path(), &asset, b"new".as_slice())?, &path)?;
        assert_eq!(fs::read(&path)?, b"new");
        Ok(())
    }
}
