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
        "map" => Ok(layout(&crate::project::scan(Path::new(".")))),
        _ => Ok("Available commands\n/work map".into()),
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
