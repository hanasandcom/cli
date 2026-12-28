use anyhow::{bail, ensure, Context, Result};
use reqwest::{blocking::Client, redirect::Policy, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env::consts::{ARCH, OS},
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::Path,
    process::Command,
    time::Duration,
};

const API: &str = "https://api.hanasand.com/api/app";

#[derive(Deserialize)]
struct Release {
    app: String,
    platform: String,
    latest_version: String,
    download_url: String,
    package_size: u64,
    sha256: String,
}

impl Release {
    fn filename(&self, platform: &str) -> Result<String> {
        let version = &self.latest_version;
        let name = match platform {
            "macos" => format!("Hanasand-{version}-macos.zip"),
            "windows" => "Hanasand-Desktop-x64.exe".to_owned(),
            "linux" => "hanasand-desktop_amd64.deb".to_owned(),
            _ => bail!("Unsupported Desktop platform"),
        };
        ensure!(
            self.app == "hanasand-desktop"
                && self.platform == platform
                && version.split('.').count() == 3
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                && self.download_url == format!("{API}/download/{name}")
                && (1..=1 << 30).contains(&self.package_size)
                && self.sha256.len() == 64
                && self
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "Invalid Desktop release metadata"
        );
        Ok(name)
    }

    fn verify(&self, source: impl Read, mut destination: impl Write) -> Result<()> {
        let mut reader = source.take(self.package_size + 1);
        let mut hash = Sha256::new();
        let mut buffer = [0; 65536];
        loop {
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            destination.write_all(&buffer[..n])?;
        }
        ensure!(
            reader.limit() == 1 && format!("{:x}", hash.finalize()) == self.sha256,
            "Desktop package failed verification"
        );
        destination.flush()?;
        Ok(())
    }
}

pub fn install() -> Result<()> {
    if OS == "linux" {
        ensure!(
            ARCH == "x86_64" && Path::new("/usr/bin/apt-get").is_file(),
            "Desktop requires x86-64 Debian or Ubuntu on Linux"
        );
    }
    let client = Client::builder()
        .timeout(Duration::from_secs(300))
        .redirect(Policy::none())
        .build()?;
    let response = client
        .get(format!("{API}?platform={OS}&version=0.0.0"))
        .send()?;
    ensure!(
        response.status() == StatusCode::OK,
        "Desktop release unavailable"
    );
    let release: Release =
        serde_json::from_reader(response.take(65536)).context("Desktop release unavailable")?;
    let name = release.filename(OS)?;
    println!("Downloading Hanasand Desktop {}", release.latest_version);
    let directory = tempfile::tempdir()?;
    let path = directory.path().join(name);
    let download = client.get(&release.download_url).send()?;
    ensure!(
        download.status() == StatusCode::OK,
        "Desktop download failed (HTTP {})",
        download.status()
    );
    release.verify(download, File::create(&path)?)?;
    match OS {
        "macos" => install_mac(&path),
        "windows" => run(&mut Command::new(path)),
        "linux" => run(Command::new("sudo")
            .args(["/usr/bin/apt-get", "install"])
            .arg(path)),
        _ => bail!("Unsupported Desktop platform"),
    }
}

fn run(command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("Could not start {:?}", command.get_program()))?;
    ensure!(
        status.success(),
        "{:?} failed ({status})",
        command.get_program()
    );
    Ok(())
}

fn install_mac(package: &Path) -> Result<()> {
    let apps = dirs::home_dir()
        .context("Home directory unavailable")?
        .join("Applications");
    let destination = apps.join("Hanasand.app");
    for target in [
        Path::new("/Applications/Hanasand.app"),
        destination.as_path(),
    ] {
        match target.symlink_metadata() {
            Ok(_) => bail!(
                "Already installed at {}. Use its updater.",
                target.display()
            ),
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    fs::create_dir_all(&apps)?;
    let stage = tempfile::tempdir_in(apps)?;
    run(Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(package)
        .arg(stage.path()))?;
    let app = stage.path().join("Hanasand.app");
    ensure!(
        app.symlink_metadata()?.is_dir(),
        "Invalid Desktop app bundle"
    );
    run(Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&app))?;
    fs::rename(app, &destination)?;
    println!("Installed {}", destination.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        Release {
            app: "hanasand-desktop".into(),
            platform: "linux".into(),
            latest_version: "1.0.0".into(),
            download_url: format!("{API}/download/hanasand-desktop_amd64.deb"),
            package_size: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
        }
    }

    #[test]
    fn verifies_integrity_and_length() {
        let release = release();
        let mut output = Vec::new();
        release.verify(&b"abc"[..], &mut output).unwrap();
        assert_eq!(output, b"abc");
        for bad in ["xyz", "ab", "abcd"] {
            assert!(release.verify(bad.as_bytes(), std::io::sink()).is_err());
        }
    }

    #[test]
    fn validates_release_before_downloading() {
        let mut release = release();
        assert!(release.filename("linux").is_ok());
        assert!(release.filename("windows").is_err());
        release.download_url = "https://example.org".into();
        assert!(release.filename("linux").is_err());
        release.platform = "macos".into();
        release.latest_version = "../1.2.3".into();
        release.download_url = format!("{API}/download/Hanasand-../1.2.3-macos.zip");
        assert!(release.filename("macos").is_err());
    }
}
