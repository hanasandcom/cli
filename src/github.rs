use anyhow::{ensure, Context, Result};
use std::process::Command;
fn arguments(s: &str) -> Result<Vec<&str>> {
    let (key, id) = s.trim().split_once(' ').unwrap_or((s.trim(), ""));
    if !id.is_empty() {
        ensure!(
            id.parse::<u64>().is_ok_and(|v| v > 0) && id.bytes().all(|c| c.is_ascii_digit()),
            "Expected GitHub number"
        )
    }
    Ok(match (key, id.is_empty()) {
        ("issues", true) => vec!["issue", "list", "--limit", "30"],
        ("prs", true) => vec!["pr", "list", "--limit", "30"],
        ("runs", true) => vec!["run", "list", "--limit", "20"],
        ("pr" | "issue", false) => vec![
            key,
            "view",
            id,
            "--json",
            "number,title,state,author,body,url",
            "--template",
            "{{.number}}  {{.title}}  ·  {{.state}}\n{{.url}}\n{{.body}}\n",
        ],
        ("reviews", false) => vec![
            "pr",
            "view",
            id,
            "--json",
            "reviews",
            "--template",
            "{{range .reviews}}{{.author.login}}  ·  {{.state}}\n{{.body}}\n{{end}}",
        ],
        ("diff", false) => vec!["pr", "diff", id],
        ("checks", false) => vec!["pr", "view", id, "--json", "statusCheckRollup"],
        ("logs", false) => vec!["run", "view", id, "--log"],
        _ => anyhow::bail!(
            "issues · issue N · prs · pr N · reviews N · diff N · checks N · runs · logs ID"
        ),
    })
}
pub fn run(s: &str) -> Result<String> {
    ensure!(!crate::remote::active(), "Switch to local first");
    let mut cmd = Command::new("gh");
    cmd.args(arguments(s)?)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_PAGER", "cat")
        .env("NO_COLOR", "1");
    let text = crate::coding::capture(&mut cmd, 45, 131072, false)
        .context("Check gh auth status and repository access")?;
    Ok(if text.trim().is_empty() {
        "No results".into()
    } else {
        text
    })
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.trim_start_matches('/');
    if raw == "github" {
        println!("issues · issue N · prs · pr N · reviews N · diff N · checks N · runs · logs ID");
        return Ok(true);
    }
    let Some(query) = raw.strip_prefix("github ") else {
        return Ok(false);
    };
    if !prompt.starts_with('/') && arguments(query).is_err() {
        return Ok(false);
    }
    crate::display::result(&run(query)?);
    Ok(true)
}
#[test]
fn reads() {
    assert_eq!(
        arguments("logs 123").unwrap(),
        ["run", "view", "123", "--log"]
    );
    assert!(arguments("pr --help").is_err());
    assert!(arguments("reviews 1 --repo x").is_err());
    assert!(arguments("pr merge").is_err());
}
