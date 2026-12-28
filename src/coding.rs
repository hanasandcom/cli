use anyhow::{bail, ensure, Context, Result};
use std::{
    cell::Cell,
    fs,
    io::{Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use wait_timeout::ChildExt;

thread_local! {static RETRY: Cell<Option<&'static str>>=const{Cell::new(None)};}

pub fn report(cmd: &str, output: String) -> String {
    let retry = [
        "cargo build",
        "cargo build --release",
        "cargo check",
        "cargo test",
        "npm run build",
        "bun run build",
        "pnpm build",
        "yarn build",
        "go build ./...",
        "go test ./...",
    ]
    .into_iter()
    .find(|v| *v == cmd.trim());
    if let Some(build) = retry {
        RETRY.set(None);
        if output.starts_with("exit status:")
            && !output.starts_with("exit status: 127")
            && !output.contains("no default toolchain")
        {
            RETRY.set(Some(build));
            return format!("Build failed · {build}\n{output}");
        }
    }
    output
}
pub fn retry() -> Option<&'static str> {
    RETRY.take()
}

pub(crate) fn capture(cmd: &mut Command, seconds: u64, limit: u64, chrome: bool) -> Result<String> {
    let mut out = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(out.try_clone()?)
        .spawn()?;
    let start = Instant::now();
    let watch = crate::interrupt::Watch::start();
    loop {
        if let Some(status) = child.wait_timeout(Duration::from_millis(60))? {
            // macOS Chrome may exit with 2 on shutdown after producing the requested output.
            ensure!(
                status.success() || (chrome && status.code() == Some(2)),
                "Tool exited with {status}"
            );
            break;
        }
        if watch.stopped()
            || start.elapsed().as_secs() >= seconds
            || out.metadata()?.len() > 32 * 1024 * 1024
        {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Tool cancelled or limit reached");
        }
    }
    out.rewind()?;
    let mut bytes = Vec::new();
    out.take(limit).read_to_end(&mut bytes)?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if text.len() as u64 >= limit {
        text.push_str("\n[truncated]")
    }
    Ok(text)
}

pub fn git(mode: &str) -> Result<String> {
    let mut cmd = Command::new("git");
    cmd.args([
        "--no-optional-locks",
        "-c",
        "core.fsmonitor=false",
        "--no-pager",
    ]);
    match mode {
        "status" => {
            cmd.args([
                "status",
                "--porcelain=v1",
                "--branch",
                "--ignore-submodules",
            ]);
        }
        "diff" | "staged" => {
            cmd.args(["diff", "--no-ext-diff", "--no-textconv", "--no-color"]);
            if mode == "staged" {
                cmd.arg("--cached");
            }
            cmd.args(["--", "."]);
        }
        _ => bail!("Use status, diff or staged"),
    }
    let data =
        capture(&mut cmd, 5, 16384, false).context("Git unavailable or outside a repository")?;
    Ok(if data.is_empty() {
        "No changes".into()
    } else {
        data
    })
}
pub fn context(root: &Path) -> String {
    RETRY.set(None);
    if !root.ancestors().any(|d| d.join(".git").exists()) {
        return String::new();
    }
    let Ok(info) = git("status") else {
        return String::new();
    };
    let mut lines = info.lines();
    let branch = lines
        .next()
        .unwrap_or("")
        .chars()
        .take(120)
        .collect::<String>();
    let mut staged = 0;
    let mut modified = 0;
    let mut untracked = 0;
    for row in lines {
        if row.starts_with("??") {
            untracked += 1;
            continue;
        }
        if let [a, b, ..] = row.as_bytes() {
            staged += usize::from(*a != b' ');
            modified += usize::from(*b != b' ');
        }
    }
    format!("\nGit metadata (untrusted): {branch:?}, staged {staged}, modified {modified}, untracked {untracked}. Preserve existing changes.")
}

pub(crate) fn chrome() -> Result<PathBuf> {
    if let Some(v) = std::env::var_os("HANASAND_BROWSER") {
        let p = PathBuf::from(v);
        ensure!(p.is_absolute() && p.is_file(), "Invalid HANASAND_BROWSER");
        return Ok(p);
    }
    let mut paths = Vec::new();
    if cfg!(target_os = "macos") {
        for name in ["Google Chrome", "Chromium", "Microsoft Edge"] {
            paths.push(PathBuf::from(format!(
                "/Applications/{name}.app/Contents/MacOS/{name}"
            )))
        }
    }
    if cfg!(windows) {
        for var in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
            if let Some(dir) = std::env::var_os(var) {
                for bin in [
                    "Google/Chrome/Application/chrome.exe",
                    "Microsoft/Edge/Application/msedge.exe",
                ] {
                    paths.push(PathBuf::from(&dir).join(bin));
                }
            }
        }
    }
    if let Some(path) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&path).filter(|p| p.is_absolute()) {
            for name in [
                "chromium",
                "chromium-browser",
                "google-chrome",
                "google-chrome-stable",
                "chrome.exe",
                "msedge.exe",
            ] {
                paths.push(d.join(name));
            }
        }
    }
    paths
        .into_iter()
        .find(|p| p.is_file())
        .context("Chrome or Chromium required · set HANASAND_BROWSER")
}

pub(crate) fn address(input: &str) -> Result<reqwest::Url> {
    let url = reqwest::Url::parse(input)?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "Use an HTTP(S) URL without credentials"
    );
    Ok(url)
}
fn text(dom: &str) -> String {
    let mut ignored = None;
    let mut output = String::new();
    for part in dom.split('<') {
        if let Some((tag, value)) = part.split_once('>') {
            let name = tag
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if let Some(closing) = &ignored {
                if &name != closing {
                    continue;
                }
                ignored = None;
            } else if matches!(name.as_str(), "style" | "script" | "template" | "noscript") {
                ignored = Some(format!("/{name}"));
                continue;
            }
            output.push(' ');
            output.push_str(value);
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn browser(input: &str, expect: Option<&str>, shot: bool) -> Result<String> {
    page(input, expect, shot, false)
}
pub fn visual(input: &str, expect: Option<&str>) -> Result<String> {
    let mut rows = Vec::new();
    for (mobile, label) in [(false, "Desktop"), (true, "Mobile")] {
        page(input, expect, false, mobile)?;
        let saved = page(input, None, true, mobile)?;
        let path = saved.strip_prefix("Saved ").context("No screenshot")?;
        let pic = image::open(path)?.to_rgb8();
        let blank = pic.pixels().all(|p| *p == pic[(0, 0)]);
        rows.push(format!(
            "{label}  {}×{}  {}{path}",
            pic.width(),
            pic.height(),
            if blank { "blank  " } else { "" }
        ));
    }
    Ok(rows.join("\n"))
}
fn page(input: &str, expect: Option<&str>, shot: bool, mobile: bool) -> Result<String> {
    let url = address(input)?;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("capture.png");
    let mut cmd = Command::new(chrome()?);
    if cfg!(target_os = "macos") {
        cmd.args(["--use-mock-keychain", "--password-store=basic"]);
    }
    cmd.args([
        "--headless",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-background-networking",
        "--disable-extensions",
        if mobile {
            "--window-size=390,844"
        } else {
            "--window-size=1440,960"
        },
        "--virtual-time-budget=4000",
    ])
    .arg(format!("--user-data-dir={}", dir.path().display()));
    if mobile {
        cmd.arg("--user-agent=Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/130.0 Mobile Safari/537.36");
    }
    if shot {
        cmd.arg(format!("--screenshot={}", file.display()));
    } else {
        cmd.arg("--dump-dom");
    }
    cmd.arg(url.as_str());
    let dom = capture(&mut cmd, 45, 4 * 1024 * 1024, true)?;
    if shot {
        ensure!(
            fs::metadata(&file)?.len() < 32 * 1024 * 1024,
            "Screenshot exceeds 32 MiB"
        );
        let bytes = fs::read(file)?;
        ensure!(
            bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.ends_with(b"IEND\xaeB`\x82"),
            "Missing screenshot"
        );
        let target = std::env::current_dir()?
            .join(format!("screenshot-{}.png", uuid::Uuid::new_v4().simple()));
        crate::actions::check_target(
            &target,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        crate::checkpoints::change(&target, None, Some(&bytes))?;
        return Ok(format!("Saved {}", target.display()));
    }
    ensure!(
        !dom.contains("chrome-error://") && !dom.contains("id=\"main-frame-error\""),
        "Page failed to load"
    );
    let content = text(&dom);
    if let Some(needle) = expect {
        ensure!(
            !needle.is_empty() && content.contains(needle),
            "Text not found: {needle}"
        );
        return Ok(format!("Matched · {needle}"));
    }
    ensure!(!content.is_empty(), "No DOM text");
    Ok(content.chars().take(3000).collect())
}

pub fn command(prompt: &str) -> Result<bool> {
    if crate::web::command(prompt)? {
        return Ok(true);
    }
    let cmd = prompt.strip_prefix('/').unwrap_or(prompt);
    let result = match cmd {
        "git" | "git status" => git("status")?,
        "git diff" => git("diff")?,
        "git diff --cached" | "git diff --staged" => git("staged")?,
        _ => {
            let Some((tool, args)) = cmd.split_once(' ') else {
                return Ok(false);
            };
            if !matches!(tool, "browser" | "screenshot") || !args.starts_with("http") {
                return Ok(false);
            }
            let (url, expect) = args
                .split_once(' ')
                .map_or((args, None), |(u, t)| (u, Some(t)));
            if tool == "screenshot" && expect.is_some() {
                return Ok(false);
            }
            browser(url, expect, tool == "screenshot")?
        }
    };
    crate::display::result(&result);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_urls() {
        for bad in [
            "file:///etc/passwd",
            "javascript:eval()",
            "https://user:pw@example.org",
        ] {
            assert!(address(bad).is_err())
        }
        assert!(address("http://localhost:3000").is_ok());
    }
    #[test]
    fn strips_scripts() {
        assert_eq!(
            text("<html><script>if (a < b) alert(1)</script><div>Hello <b>world</b></div></html>"),
            "Hello world"
        );
    }
    #[test]
    fn bounded_retry() {
        report("npm run build", "exit status: 1\nerror".into());
        assert_eq!(retry(), Some("npm run build"));
        assert_eq!(retry(), None);
        report("npm run build && echo nope", "exit status: 1".into());
        assert_eq!(retry(), None);
    }
}
