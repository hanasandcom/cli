use anyhow::Result;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};
fn muted() -> Result<PathBuf> {
    Ok(crate::auth::session_path()?.with_file_name("notifications.off"))
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.trim_start_matches('/');
    if !matches!(
        raw,
        "notifications" | "notifications on" | "notifications off"
    ) {
        return Ok(false);
    }
    let path = muted()?;
    if raw == "notifications off" {
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, b"off")?;
    } else if raw == "notifications on" && path.try_exists()? {
        fs::remove_file(&path)?;
    }
    println!(
        "Notifications {}",
        if path.try_exists()? { "off" } else { "on" }
    );
    Ok(true)
}
fn text(id: &str, status: &str) -> Option<String> {
    if id.len() != 12 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let label = match status {
        "done" => "Completed",
        "failed" => "Needs attention",
        _ => return None,
    };
    Some(format!("{label} · {id}"))
}
pub fn finished(id: &str, status: &str) {
    let Some(body) = text(id, status) else { return };
    if muted().map_or(true, |p| p.exists()) {
        return;
    }
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/osascript");
        c.args([
            "-e",
            &format!("display notification \"{body}\" with title \"Hanasand\""),
        ]);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("powershell.exe");
        c.env("HANASAND_ALERT",&body).args(["-NoProfile","-NonInteractive","-Command",r#"Add-Type -AssemblyName System.Windows.Forms; $n=New-Object System.Windows.Forms.NotifyIcon; $n.Icon=[Drawing.SystemIcons]::Information; $n.Visible=$true; $n.ShowBalloonTip(4000,'Hanasand',$env:HANASAND_ALERT,1); Start-Sleep 5; $n.Dispose()"#]);
        c
    } else {
        let mut c = Command::new("notify-send");
        c.args(["Hanasand", &body]);
        c
    };
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}
#[test]
fn private() {
    assert_eq!(
        text("abcd12345678", "done").unwrap(),
        "Completed · abcd12345678"
    );
    assert!(text("abcd12345678", "cancelled").is_none());
    assert!(text("secret", "failed").is_none());
}
