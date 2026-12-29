use anyhow::{ensure, Context, Result};
use std::collections::BTreeSet;
fn imports(source: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for line in source.lines().map(str::trim) {
        let line = line.strip_prefix("pub ").unwrap_or(line);
        if line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        let dep = if let Some(v) = line
            .strip_prefix("use ")
            .or_else(|| line.strip_prefix("mod "))
        {
            v.split([';', '{', ' ']).next()
        } else if let Some((_, s)) = line
            .split_once("require(")
            .or_else(|| line.split_once("import("))
        {
            s.trim().split(['\'', '"']).nth(1)
        } else if line.starts_with("import ")
            || line.starts_with("export ")
            || line.starts_with("from ")
        {
            line.split(['\'', '"']).nth(1).or_else(|| {
                if line.starts_with("export ") {
                    None
                } else {
                    line.split_whitespace().nth(1)
                }
            })
        } else {
            None
        };
        if let Some(name) = dep {
            let name = name.trim_end_matches([':', ',', ';']);
            if !name.is_empty() && name.len() < 256 {
                found.insert(name.to_owned());
            }
        }
        if found.len() >= 128 {
            break;
        }
    }
    found
}
fn refers(dep: &str, stem: &str) -> bool {
    let dep = dep.rsplit('/').next().unwrap_or(dep);
    dep.split("::")
        .flat_map(|s| s.split('.'))
        .any(|s| s == stem)
}
fn impact(stem: &str, files: &[(String, BTreeSet<String>)]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut frontier = BTreeSet::from([stem.to_string()]);
    let mut rows = Vec::new();
    for depth in 1..=4 {
        let mut next = BTreeSet::new();
        for (file, imports) in files {
            if seen.contains(file)
                || !imports
                    .iter()
                    .any(|d| frontier.iter().any(|s| refers(d, s)))
            {
                continue;
            }
            seen.insert(file);
            if let Some(name) = std::path::Path::new(file)
                .file_stem()
                .and_then(|s| s.to_str())
            {
                next.insert(name.to_string());
            }
            rows.push(if depth == 1 {
                format!("  ← {file}")
            } else {
                format!("  ←{depth} {file}")
            });
            if rows.len() == 48 {
                return rows;
            }
        }
        if next.is_empty() {
            break;
        }
        frontier = next;
    }
    rows
}
#[test]
fn transitive() {
    let deps = [
        ("view.ts".into(), imports("import './state'")),
        ("state.ts".into(), imports("import './db'")),
        ("other.ts".into(), imports("import './unused'")),
    ];
    assert_eq!(impact("db", &deps), ["  ← state.ts", "  ←2 view.ts"]);
}
fn symbols(code: &str) -> BTreeSet<&str> {
    code.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace().skip_while(|s| {
                matches!(
                    *s,
                    "pub" | "export" | "async" | "default" | "public" | "static" | "pub(crate)"
                )
            });
            if !matches!(
                parts.next()?,
                "fn" | "def"
                    | "function"
                    | "class"
                    | "enum"
                    | "struct"
                    | "interface"
                    | "type"
                    | "const"
                    | "func"
            ) {
                return None;
            }
            parts
                .next()?
                .split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .filter(|v| v.len() > 2)
        })
        .take(256)
        .collect()
}
fn uses<'a>(code: &str, known: &BTreeSet<&'a str>) -> BTreeSet<&'a str> {
    code.split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter_map(|s| known.get(s).copied())
        .take(1000)
        .collect()
}
#[test]
fn symbol_boundaries() {
    let names = symbols("pub async fn load_user() {}\nexport class Model {}");
    assert_eq!(
        uses("load_user(); ModelExtra", &names),
        BTreeSet::from(["load_user"])
    );
}
pub fn run(arg: &str) -> Result<String> {
    let root = std::env::current_dir()?.canonicalize()?;
    let path = root.join(arg.trim_matches('"')).canonicalize()?;
    ensure!(
        path.starts_with(&root) && path.is_file(),
        "Select a project file"
    );
    let session = crate::auth::session_path()?;
    let chats = crate::history::root()?;
    crate::actions::check_target(&path, &session, &chats)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Invalid filename")?;
    let mut out = vec![format!("{}", path.strip_prefix(&root)?.display())];
    let source = crate::actions::read_text(&path)?;
    let known = symbols(&source);
    let mut refs = Vec::new();
    for dep in imports(&source) {
        out.push(format!("  → {dep}"))
    }
    let mut deps = Vec::new();
    let mut remaining = 16 * 1024 * 1024;
    for file in crate::project::scan(&root) {
        let p = root.join(&file);
        if p == path
            || !matches!(
                p.extension().and_then(|v| v.to_str()),
                Some("js" | "jsx" | "ts" | "tsx" | "rs" | "py" | "mjs")
            )
        {
            continue;
        }
        let Ok(meta) = p.symlink_metadata() else {
            continue;
        };
        if !meta.is_file()
            || meta.len() > 1048576
            || crate::actions::check_target(&p, &session, &chats).is_err()
        {
            continue;
        }
        if meta.len() > remaining {
            out.push("Partial scan".into());
            break;
        }
        remaining -= meta.len();
        if let Ok(s) = crate::actions::read_text(&p) {
            let imported = imports(&s);
            if refs.len() < 24 && imported.iter().any(|d| refers(d, stem)) {
                let used = uses(&s, &known).into_iter().take(8).collect::<Vec<_>>();
                if !used.is_empty() {
                    refs.push(format!("  {file} uses {}", used.join(", ")))
                }
            }
            deps.push((file, imported));
        }
    }
    out.extend(refs);
    out.extend(impact(stem, &deps));
    Ok(out.join("\n"))
}
#[test]
fn dependencies() {
    let list=imports("import {bar} from './lib.ts';\nfrom app.model import user\npub mod store;\nuse crate::graph::run;\n// mod ignored;");
    assert_eq!(list.len(), 4);
    for key in ["lib", "model", "store", "graph"] {
        assert!(list.iter().any(|d| refers(d, key)))
    }
    assert!(!refers("library.ts", "lib"));
}
