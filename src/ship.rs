use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf, time::Duration};
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    build: String,
    deploy: String,
    verify: String,
    rollback: String,
}
fn dir() -> Result<PathBuf> {
    let root = std::env::current_dir()?.canonicalize()?;
    Ok(crate::auth::session_path()?
        .with_file_name("releases")
        .join(format!(
            "{:x}",
            Sha256::digest(root.as_os_str().as_encoded_bytes())
        )))
}
fn file(name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "Invalid profile"
    );
    Ok(dir()?.join(format!("{name}.json")))
}
fn profile(raw: &str) -> Result<Profile> {
    ensure!(raw.len() <= 32768, "Profile too long");
    let p: Profile = serde_json::from_str(raw)?;
    ensure!(
        [&p.build, &p.deploy, &p.verify, &p.rollback]
            .iter()
            .all(|s| !s.trim().is_empty()),
        "Empty command"
    );
    Ok(p)
}
fn pipeline(p: &Profile, mut step: impl FnMut(&str, &str) -> Result<bool>) -> Result<String> {
    ensure!(step("Build", &p.build)?, "Build failed");
    let launch = step("Deploy", &p.deploy)?;
    if launch {
        for _ in 0..3 {
            if step("Verify", &p.verify)? {
                return Ok("Deployment verified".into());
            }
        }
    }
    ensure!(
        step("Rollback", &p.rollback)?,
        "Rollback failed · inspect deployment"
    );
    ensure!(
        step("Verify rollback", &p.verify)?,
        "Rollback health check failed"
    );
    bail!("Deployment failed · rollback verified")
}
pub fn run(name: &str) -> Result<String> {
    ensure!(!crate::remote::active(), "Switch to local first");
    let p = profile(&fs::read_to_string(file(name)?).context("Unknown deployment profile")?)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir()?.join("active.lock"))?;
    lock.try_lock().context("Deployment already running")?;
    pipeline(&p, |label, cmd| {
        ensure!(
            !crate::interrupt::cancelled(),
            "Cancelled · inspect deployment"
        );
        println!("{label}");
        if label.starts_with("Verify") {
            std::thread::sleep(Duration::from_secs(1))
        }
        let result = crate::actions::run(
            cmd,
            Duration::from_secs(if label.starts_with("Verify") { 60 } else { 900 }),
        )?;
        let success = result.starts_with("Success\n");
        if !success {
            crate::display::completed(&result)
        }
        Ok(success)
    })
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.trim_start_matches('/');
    if raw == "ship" {
        let mut names = vec![];
        if let Ok(entries) = fs::read_dir(dir()?) {
            for e in entries.flatten() {
                if let Some(s) = e.file_name().to_string_lossy().strip_suffix(".json") {
                    names.push(crate::printable(s))
                }
            }
        }
        names.sort();
        println!(
            "{}",
            if names.is_empty() {
                "ship add NAME JSON".into()
            } else {
                names.join("\n")
            }
        );
        return Ok(true);
    }
    let Some(arg) = raw.strip_prefix("ship ") else {
        return Ok(false);
    };
    if let Some(spec) = arg.strip_prefix("add ") {
        ensure!(!crate::remote::active(), "Switch to local first");
        let (name, raw) = spec.split_once(' ').context("ship add NAME JSON")?;
        let p = profile(raw)?;
        let path = file(name)?;
        fs::create_dir_all(dir()?)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir()?)?;
        tmp.write_all(&serde_json::to_vec_pretty(&p)?)?;
        tmp.persist_noclobber(path)
            .context("Profile already exists")?;
        println!("Saved {name}");
    } else {
        if !prompt.starts_with('/') && !file(arg).is_ok_and(|p| p.is_file()) {
            return Ok(false);
        }
        println!("{}", run(arg)?);
    }
    Ok(true)
}
#[test]
fn rollback() {
    let p = profile(r#"{"build":"b","deploy":"d","verify":"v","rollback":"r"}"#).unwrap();
    let mut seen = String::new();
    let r = pipeline(&p, |_, s| {
        seen.push_str(s);
        Ok(s != "v" || seen.contains('r'))
    });
    assert_eq!(seen, "bdvvvrv");
    assert!(r.unwrap_err().to_string().contains("rollback verified"));
    seen.clear();
    assert!(pipeline(&p, |_, s| {
        seen.push_str(s);
        Ok(false)
    })
    .is_err());
    assert_eq!(seen, "b");
}
