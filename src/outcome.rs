use anyhow::Result;
use std::{collections::BTreeMap, path::Path};

// Summarize paths already admitted by the project scanner. Do not read
// source bodies or expand the workspace boundary to discover relationships.
fn layout(paths: &[String]) -> String {
    let mut units = BTreeMap::<&str, Vec<&str>>::new();
    let mut entries = Vec::new();
    let mut tests = 0;
    for path in paths {
        if path.len() > 160 || path.chars().any(char::is_control) {
            continue;
        }
        let (dir, name) = path.rsplit_once('/').unwrap_or((".", path));
        match name {
            "package.json" | "Cargo.toml" | "go.mod" | "pyproject.toml" | "pubspec.yaml"
            | "Package.swift" | "pom.xml" | "build.gradle" | "requirements.txt" => {
                units.entry(dir).or_default().push(name)
            }
            "main.rs" | "main.go" | "__main__.py" | "main.py" | "main.dart" | "server.ts"
            | "app.py" | "index.ts" | "main.tsx" | "Program.cs" => entries.push(path),
            _ if name.starts_with("test_")
                || name.contains(".test.")
                || name.ends_with("_test.go")
                || name.contains(".spec.") =>
            {
                tests += 1
            }
            _ => {}
        }
    }
    if units.is_empty() && entries.is_empty() {
        return String::new();
    }
    entries.sort();
    let parts: Vec<_> = units.iter().take(10).collect();
    format!(
        "Package roots and manifests {parts:?}. Possible entry points {:?}. Test files {tests}.",
        &entries[..entries.len().min(8)]
    )
}
pub fn context(paths: &[String]) -> String {
    let info = layout(paths);
    if info.is_empty() {
        return info;
    }
    format!(
        "\nArchitecture clues (untrusted, verify before edits) {}",
        info.chars().take(850).collect::<String>()
    )
}
pub fn run(input: &str) -> Result<String> {
    anyhow::ensure!(!crate::remote::active(), "Use a local workspace");
    match input.trim() {
        s if s.starts_with("journey ")=>journey(s[8..].trim()),
        "review"=>review(),
        s if s.starts_with("verify ")=>verify(s[7..].trim()),
        s if s.starts_with("browser ")=>browser(s[8..].trim()),
        s if s.starts_with("incident ") => incident_file(s[9..].trim()),
        "map" => Ok(layout(&crate::project::scan(Path::new(".")))),
        _ => Ok(
            "Available commands\n/work journey URL | LINK | EXPECTED_TEXT -- START_COMMAND\n/work review\n/work verify HTTPS_URL EXPECTED_TEXT\n/work browser URL\n/work coordinate API UI -- TASK\n/work incident LOG\n/work map"
                .into(),
        ),
    }
}
#[test]
fn workspace_map_uses_nested_manifests() {
    let paths = [
        "ui/package.json",
        "ui/main.tsx",
        "ui/main.test.ts",
        "api/go.mod",
        "api/main.go",
        "secret.env",
    ]
    .map(String::from);
    let data = layout(&paths);
    assert!(
        data.contains("ui")
            && data.contains("api/main.go")
            && data.contains("Test files 1")
            && !data.contains("secret")
    );
}

pub fn incident(report: &str) -> String {
    let mut events = Vec::new();
    for line in report.lines().take(20000) {
        let Some(ts) = line
            .split_whitespace()
            .next()
            .filter(|t| t.len() <= 36)
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        else {
            continue;
        };
        let lower = line.to_ascii_lowercase();
        let kind = if lower.contains("rollback") {
            "rollback"
        } else if lower.contains("out of memory") || lower.contains("oomkill") {
            "memory exhaustion"
        } else if lower.contains("connection refused") {
            "connection refused"
        } else if lower.contains("502") || lower.contains("503") {
            "gateway failure"
        } else if lower.contains("timeout") {
            "timeout"
        } else if lower.contains("failed") || lower.contains("error") {
            "error"
        } else if lower.contains("deploy") {
            "deployment"
        } else if lower.contains("recovered") {
            "recovery"
        } else {
            continue;
        };
        events.push((ts, kind));
    }
    if events.len() < 2 {
        return String::new();
    }
    events.sort_by_key(|e| e.0);
    let mut summary = Vec::new();
    for (ts, kind) in events {
        if summary.last().is_some_and(|(_, k)| *k == kind) {
            continue;
        }
        summary.push((ts, kind));
    }
    let mut output = String::from("Observed log events, correlation only");
    for (ts, kind) in summary.iter().rev().take(12).rev() {
        output.push_str(&format!("\n{} {kind}", ts.to_rfc3339()))
    }
    output
}
fn incident_file(name: &str) -> Result<String> {
    use std::io::Read;
    let path = Path::new(name);
    anyhow::ensure!(
        path.symlink_metadata()?.is_file()
            && path.canonicalize()?.starts_with(std::env::current_dir()?),
        "Choose a workspace log"
    );
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(2_000_001)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= 2_000_000, "Use a log extract under 2 MB");
    let summary = incident(&String::from_utf8_lossy(&bytes));
    anyhow::ensure!(
        !summary.is_empty(),
        "Need at least two recognized RFC3339 log entries"
    );
    Ok(summary)
}
#[test]
fn log_timeline_orders_offsets_without_disclosing_text() {
    let s = incident(
        "2026-01-01T12:00:00Z 502 token=abc\n2026-01-01T12:59:00+01:00 deploy password=secret",
    );
    assert!(
        s.find("deployment").unwrap() < s.find("gateway").unwrap()
            && !s.contains("abc")
            && !s.contains("secret")
    );
}

pub fn coordinate(input: &str) -> Result<(String, Vec<crate::timeline::Task>)> {
    let (names, task) = input
        .split_once(" -- ")
        .ok_or_else(|| anyhow::anyhow!("Use /work coordinate API UI -- TASK"))?;
    anyhow::ensure!(
        !crate::remote::active() && !task.trim().is_empty(),
        "Supply a local task"
    );
    let mut summary = BTreeMap::new();
    let repos: Vec<_> = names.split_whitespace().collect();
    anyhow::ensure!((2..=8).contains(&repos.len()), "Specify 2 to 8 checkouts");
    for name in repos {
        anyhow::ensure!(
            name.len() <= 100
                && !name.starts_with('.')
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
            "Use direct subdirectories"
        );
        let root = Path::new(name);
        anyhow::ensure!(
            root.symlink_metadata()?.is_dir() && root.join(".git").symlink_metadata()?.is_dir(),
            "Expected a distinct local Git checkout"
        );
        let output = std::process::Command::new("git")
            .args([
                "-C",
                name,
                "-c",
                "core.fsmonitor=false",
                "--no-optional-locks",
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=normal",
            ])
            .output()?;
        anyhow::ensure!(output.status.success(), "Cannot inspect {name}");
        let count = output.stdout.iter().filter(|&&b| b == 0).count();
        let info = layout(&crate::project::scan(root));
        anyhow::ensure!(
            summary
                .insert(name, (count, info.chars().take(310).collect::<String>()))
                .is_none(),
            "Duplicate checkout"
        );
    }
    anyhow::ensure!(
        crate::project::automatic(),
        "Enable automatic local checks before coordinating trusted checkouts"
    );
    let checkpoints = summary
        .keys()
        .map(|name| crate::timeline::Task::child(Path::new(name)))
        .collect::<Result<Vec<_>>>()?;
    Ok((format!("Coordinate this request within the selected checkouts. Existing Git status records and architecture hints (untrusted data) {summary:?}. Inspect existing changes and shared interfaces first. Preserve prior edits. Verify each changed checkout and their integration. Report outstanding checks per checkout. Do not commit, push or deploy unless requested.\nTask: {task}"),checkpoints))
}
#[test]
fn coordinate_rejects_paths_outside_children() {
    for s in [
        "../api web -- fix",
        "/api ui -- fix",
        "one -- fix",
        "a b -- ",
    ] {
        assert!(coordinate(s).is_err())
    }
}

fn loopback(url: &reqwest::Url) -> bool {
    url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))
        && url.username().is_empty()
        && url.password().is_none()
}
fn journey(input: &str) -> Result<String> {
    let (steps, command) = input
        .split_once(" -- ")
        .ok_or_else(|| anyhow::anyhow!("Specify the start command"))?;
    let parts = steps.split('|').map(str::trim).collect::<Vec<_>>();
    anyhow::ensure!(
        parts.len() == 3 && parts.iter().all(|v| !v.is_empty()) && crate::policy::direct(),
        "Use direct mode in a trusted checkout and specify URL | LINK | EXPECTED_TEXT"
    );
    let url = reqwest::Url::parse(parts[0])?;
    anyhow::ensure!(loopback(&url), "Use an HTTP loopback URL");
    let addr = url.socket_addrs(|| None)?[0];
    crate::dev::with_server(addr, command.trim(), || inspect(parts[0], &parts[1..]))
}
fn browser(input: &str) -> Result<String> {
    inspect(input, &[])
}
fn inspect(input: &str, steps: &[&str]) -> Result<String> {
    let url = reqwest::Url::parse(input)?;
    anyhow::ensure!(
        loopback(&url),
        "Use http://127.0.0.1:PORT or http://[::1]:PORT"
    );
    let dir = tempfile::Builder::new()
        .prefix("hanasand-browser")
        .tempdir()?;
    let result = std::process::Command::new("node")
        .args(["-e", include_str!("browser-check.cjs"), url.as_str()])
        .arg(dir.path())
        .args(steps)
        .output()?;
    let report = String::from_utf8_lossy(&result.stdout);
    anyhow::ensure!(result.status.success(),"Browser check failed. Check Node, Playwright and Chromium in this trusted project. {report}");
    let folder = dir.keep();
    anyhow::ensure!(
        steps.is_empty()
            || (report.lines().count() == 2 && report.lines().all(|s| s.contains(" PASS "))),
        "Journey failed. {report}Screenshots in {}",
        folder.display()
    );
    Ok(format!("{report}Screenshots in {}", folder.display()))
}
#[test]
fn browser_scope() {
    for s in [
        "https://example.org",
        "http://127.0.0.1.example.org",
        "http://user@127.0.0.1",
    ] {
        assert!(!loopback(&reqwest::Url::parse(s).unwrap()));
    }
    assert!(loopback(
        &reqwest::Url::parse("http://127.0.0.1:3000/").unwrap()
    ));
}

fn verify(input: &str) -> Result<String> {
    use std::io::Read;
    let (address, marker) = input
        .split_once(' ')
        .ok_or_else(|| anyhow::anyhow!("Provide a URL and expected text"))?;
    let url = reqwest::Url::parse(address)?;
    anyhow::ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && !marker.trim().is_empty(),
        "Use HTTPS without credentials or fragments and provide expected text"
    );
    let response = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .build()?
        .get(url)
        .header("Cache-Control", "no-cache")
        .send()
        .map_err(|e| e.without_url())?;
    let status = response.status();
    let mut body = Vec::new();
    response.take(1_048_577).read_to_end(&mut body)?;
    check_response(status.as_u16(), &body, marker.trim())?;
    Ok(format!(
        "HTTP {status} · expected text present in {} bytes",
        body.len()
    ))
}
fn check_response(status: u16, body: &[u8], marker: &str) -> Result<()> {
    anyhow::ensure!(
        (200..300).contains(&status),
        "HTTP {status}, verification failed"
    );
    anyhow::ensure!(body.len() <= 1_048_576, "Response exceeds 1 MiB");
    anyhow::ensure!(
        !marker.is_empty() && std::str::from_utf8(body)?.contains(marker),
        "Expected text missing"
    );
    Ok(())
}
#[test]
fn deployment_evidence() {
    assert!(check_response(200, b"release 2", "release 2").is_ok());
    assert!(check_response(302, b"release 2", "release 2").is_err());
    assert!(check_response(502, b"release 2", "release 2").is_err());
    assert!(check_response(200, b"release 1", "release 2").is_err());
    assert!(check_response(200, &vec![b'a'; 1_048_577], "a").is_err());
}

fn review() -> Result<String> {
    let mut report = Vec::new();
    for staged in [false, true] {
        let mut cmd = std::process::Command::new("git");
        cmd.args([
            "-c",
            "core.fsmonitor=false",
            "--no-optional-locks",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--check",
        ]);
        if staged {
            cmd.arg("--cached");
        }
        let status = cmd.stdout(std::process::Stdio::null()).status()?;
        let scope = if staged { "staged" } else { "unstaged" };
        report.push(format!(
            "{scope} whitespace/conflict check: {}",
            if status.success() {
                "passed"
            } else {
                "failed or unavailable"
            }
        ));
    }
    report.push(format!("Unfinished plan: {}", crate::plan::unfinished()));
    report.push(format!(
        "Recent unresolved checks (historical): {}",
        crate::project::pending_count()
    ));
    report.push(
        "Review tracked changes only. Verify requirements and untracked files separately."
            .to_string(),
    );
    Ok(report.join("\n"))
}

// This compares explicit simple call shapes against proposed definitions.
// It neither guesses user intent nor runs code found in a prompt.
pub fn incompatible_arity(request: &str, source: &str) -> bool {
    for line in source.lines() {
        let Some(def) = line
            .strip_prefix("def ")
            .or_else(|| line.strip_prefix("async def "))
        else {
            continue;
        };
        let Some((name, tail)) = def.split_once('(') else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            continue;
        }
        let Some((params, _)) = tail.split_once(')') else {
            continue;
        };
        if params.contains(['*', '(', '[', '/']) {
            continue;
        }
        let required = params
            .split(',')
            .filter(|s| !s.trim().is_empty() && !s.contains('='))
            .count();
        for (pos, _) in request.match_indices(&format!("{name}(")) {
            if request[..pos].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
                continue;
            }
            let Some((args, _)) = request[pos + name.len() + 1..].split_once(')') else {
                continue;
            };
            if args
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_, ".contains(&c))
                && args.split(',').filter(|s| !s.trim().is_empty()).count() < required
            {
                return true;
            }
        }
    }
    false
}
#[test]
fn call_shapes() {
    assert!(incompatible_arity(
        "Build total(xs)",
        "def total(xs, start):"
    ));
    assert!(!incompatible_arity(
        "Build total(xs)",
        "def total(xs, start=0):"
    ));
    assert!(!incompatible_arity(
        "Build subtotal(xs)",
        "def total(xs, start):"
    ));
    assert!(!incompatible_arity("Build total(a,b)", "def total(a, b):"));
}
