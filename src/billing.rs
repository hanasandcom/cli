use anyhow::{ensure, Result};
use reqwest::blocking::Client;
use serde::Deserialize;

#[derive(Deserialize)]
struct Meter {
    key: String,
    used: Option<u64>,
    limit: Option<u64>,
    #[serde(rename = "resetsAt")]
    reset: Option<String>,
}
#[derive(Deserialize)]
struct Point {
    day: String,
    key: String,
    amount: u64,
}
#[derive(Deserialize)]
struct Status {
    quotas: Vec<Meter>,
    history: Vec<Point>,
}

pub fn show(client: &Client, analytics: bool) -> Result<()> {
    let response = client
        .get("https://hanasand.com/api/billing/status")
        .timeout(std::time::Duration::from_secs(15))
        .send()?;
    ensure!(
        response.status().is_success(),
        "Usage unavailable ({})",
        response.status()
    );
    let status: Status = response.json()?;
    println!("Usage and billing");
    for meter in status.quotas {
        let limit = meter.limit.map_or_else(|| "—".into(), |n| n.to_string());
        let used = meter.used.map_or_else(|| "—".into(), |n| n.to_string());
        println!(
            "{:<20} {used} / {limit}  {}",
            meter.key,
            meter.reset.as_deref().unwrap_or("")
        );
    }
    if analytics {
        println!("Last 30 days (UTC)");
        if status.history.is_empty() {
            println!("No recorded activity");
        }
        for point in status.history {
            println!("{}  {:<20} {}", point.day, point.key, point.amount);
        }
    }
    println!("https://hanasand.com/subscription?view=analytics");
    Ok(())
}

#[derive(Deserialize)]
struct SavedApp {
    project: String,
    versions: u64,
    updated: String,
}

pub fn saved_apps(client: &Client) -> Result<()> {
    let apps: Vec<SavedApp> = client
        .get("https://hanasand.com/api/backend/app-versions")
        .header("x-personal-preview", "1")
        .timeout(std::time::Duration::from_secs(15))
        .send()?
        .error_for_status()?
        .json()?;
    if apps.is_empty() {
        println!("No saved apps yet. Choose Save to account in the chat workspace.");
    }
    for app in apps {
        let label: String = app
            .project
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "_:-".contains(*c))
            .collect();
        println!(
            "{}  {} saved  {}",
            label,
            app.versions,
            app.updated.escape_default()
        );
    }
    println!("Open, edit or publish at https://hanasand.com/setup?goal=build");
    Ok(())
}
