use super::{scoped, Files, Target, MAX};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::Path,
    process::Command,
};
type Data = BTreeMap<String, Vec<u8>>;
type Index = BTreeMap<String, String>;
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn allowed(name: &str) -> bool {
    name.split('/').all(|part| {
        let p = part.to_ascii_lowercase();
        !matches!(
            p.as_str(),
            "credentials"
                | "credentials.json"
                | "session.json"
                | "secrets"
                | "auth.json"
                | "extensions.json"
                | "preferences.json"
                | "kubeconfig"
                | "netrc"
                | "passwd"
        ) && ![
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "id_dsa",
            "secret.",
            "secrets.",
            "credentials.",
        ]
        .iter()
        .any(|a| p.starts_with(a))
            && ![
                ".pem",
                ".key",
                ".pfx",
                ".p12",
                ".kdbx",
                ".jks",
                ".env",
                ".keystore",
                ".token",
                ".crt",
                ".der",
            ]
            .iter()
            .any(|a| p.ends_with(a))
    })
}
fn within(scope: &Path, name: &str) -> Result<std::path::PathBuf> {
    let p = scoped(name)?;
    ensure!(
        allowed(name)
            && (scope == Path::new(".") || p.starts_with(scope))
            && p != Path::new(".")
            && p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/") == name,
        "Unexpected sync path"
    );
    Ok(p)
}
fn local(scope: &Path) -> Result<Data> {
    ensure!(
        Path::new(".git").exists()
            && std::env::current_dir()?.parent().is_some()
            && Some(std::env::current_dir()?) != dirs::home_dir(),
        "Launch in a Git project root"
    );
    let ls = Command::new("git")
        .args([
            "--literal-pathspecs",
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
        ])
        .arg(scope)
        .output()?;
    ensure!(ls.status.success(), "Could not list Git files");
    let mut data = Data::new();
    let mut bytes = 0;
    for name in std::str::from_utf8(&ls.stdout)?
        .split('\0')
        .filter(|s| !s.is_empty())
    {
        let Ok(p) = within(scope, name) else { continue };
        if !p.is_file() {
            continue;
        }
        ensure!(
            data.len() < 500 && p.metadata()?.len() <= MAX as u64,
            "Max 500 files / 16 MiB"
        );
        crate::actions::check_target(
            &std::path::absolute(&p)?,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        let raw = fs::read(p)?;
        bytes += raw.len();
        ensure!(bytes <= MAX, "Max 16 MiB");
        data.insert(name.into(), raw);
    }
    Ok(data)
}
#[derive(Debug, PartialEq)]
enum Plan {
    Skip,
    Push,
    Pull,
    Conflict,
}
fn plan(l: Option<&String>, r: Option<&String>, base: Option<&String>) -> Plan {
    if l == r {
        return Plan::Skip;
    }
    if l.is_some() && r == base {
        return Plan::Push;
    }
    if r.is_some() && l == base {
        return Plan::Pull;
    }
    Plan::Conflict
}
pub(super) fn run(t: &Target, arg: &str) -> Result<String> {
    let (mode, path) = arg.split_once(' ').context("workspace status|sync PATH")?;
    ensure!(
        matches!(mode, "sync" | "status"),
        "workspace status|sync PATH"
    );
    let apply = mode == "sync";
    let scope = scoped(path)?;
    let local = local(&scope)?;
    let dir = crate::history::root()?.join(".workspaces");
    fs::create_dir_all(&dir)?;
    let key = hash(&serde_json::to_vec(&(
        std::env::current_dir()?.canonicalize()?,
        &t.alias,
        &t.root,
    ))?);
    let index = dir.join(&key);
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(index.with_extension("lock"))?;
    lock.try_lock().context("Sync already running")?;
    let mut base: Index = if index.try_exists()? {
        serde_json::from_reader(fs::File::open(&index)?)?
    } else {
        Index::new()
    };
    let files: Files = serde_json::from_value(t.request(json!({"op":"workspace","path":path}))?)?;
    ensure!(files.len() <= 500, "Too many files");
    let mut remote = Data::new();
    let mut size = 0;
    for (name, b64) in files {
        within(&scope, &name)?;
        let data = STANDARD.decode(b64)?;
        size += data.len();
        ensure!(
            size <= MAX && remote.insert(name, data).is_none(),
            "Invalid sync response"
        );
    }
    let mut push = Vec::new();
    let mut pull = Vec::new();
    let mut output = Vec::new();
    for name in local.keys().chain(remote.keys()).collect::<BTreeSet<_>>() {
        let l = local.get(name).map(|b| hash(b));
        let r = remote.get(name).map(|b| hash(b));
        let common = match plan(l.as_ref(), r.as_ref(), base.get(name)) {
            Plan::Skip => l,
            Plan::Conflict => {
                output.push(format!("Conflict  {name}"));
                continue;
            }
            Plan::Push => {
                output.push(format!("Push  {name}"));
                push.push((name, STANDARD.encode(&local[name]), r));
                l
            }
            Plan::Pull => {
                let p = within(&scope, name)?;
                let ignored = Command::new("git")
                    .args(["check-ignore", "-q", "--", name])
                    .status()?
                    .code()
                    != Some(1);
                if ignored || p.try_exists()? != l.is_some() {
                    output.push(format!("Conflict  {name}"));
                    continue;
                }
                let path = std::path::absolute(p)?;
                crate::actions::check_target(
                    &path,
                    &crate::auth::session_path()?,
                    &crate::history::root()?,
                )?;
                output.push(format!("Pull  {name}"));
                pull.push((name, path));
                r
            }
        };
        if let Some(hash) = common {
            base.insert(name.clone(), hash);
        }
    }
    if apply {
        if !push.is_empty() {
            t.text(json!({"op":"workspace-push","path":path,"files":push}))?;
        }
        for (name, path) in pull {
            within(&scope, name)?;
            fs::create_dir_all(path.parent().context("Missing parent")?)?;
            crate::checkpoints::change(
                &path,
                local.get(name).map(Vec::as_slice),
                Some(&remote[name]),
            )?;
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(&mut tmp, &base)?;
        tmp.flush()?;
        tmp.persist(index)?;
    }
    Ok(if output.is_empty() {
        "Up to date".into()
    } else {
        output.join("\n")
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes() {
        let a = String::from("a");
        let b = String::from("b");
        let x = Some(&a);
        let y = Some(&b);
        assert_eq!(plan(x, x, None), Plan::Skip);
        assert_eq!(plan(x, y, None), Plan::Conflict);
        assert_eq!(plan(x, None, None), Plan::Push);
        assert_eq!(plan(None, x, None), Plan::Pull);
        assert_eq!(plan(x, None, x), Plan::Conflict);
        assert_eq!(plan(x, y, x), Plan::Pull);
        assert_eq!(plan(y, x, x), Plan::Push);
    }
    #[test]
    fn credentials() {
        for bad in [
            "../id",
            "src/.env",
            "src/id_rsa",
            "src/credentials.json",
            "src/foo.PEM",
            "src/session.json",
            "src/a.key",
            "src2/a",
        ] {
            assert!(within(Path::new("src"), bad).is_err())
        }
        assert!(within(Path::new("src"), "src/lib.rs").is_ok());
    }
}
