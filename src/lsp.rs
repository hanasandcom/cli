use anyhow::{bail, ensure, Context, Result};
use reqwest::Url;
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn send(out: &mut impl Write, v: Value) -> Result<()> {
    let b = serde_json::to_vec(&v)?;
    write!(out, "Content-Length: {}\r\n\r\n", b.len())?;
    out.write_all(&b)?;
    out.flush()?;
    Ok(())
}
fn read(input: &mut impl BufRead) -> Result<Value> {
    let mut len = None;
    let mut headers = input.take(8192);
    loop {
        let mut line = String::new();
        ensure!(headers.read_line(&mut line)? > 0, "Language server closed");
        if line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = Some(v.trim().parse::<usize>()?)
            }
        }
    }
    let n = len.context("Missing response length")?;
    ensure!(n <= 8 * 1024 * 1024, "Response too large");
    let mut b = vec![0; n];
    input.read_exact(&mut b)?;
    Ok(serde_json::from_slice(&b)?)
}
struct Rpc<R, W> {
    input: R,
    out: W,
    uri: String,
    diagnostics: Option<Value>,
}
impl<R: BufRead, W: Write> Rpc<R, W> {
    fn receive(&mut self, id: i32) -> Result<Value> {
        loop {
            if id == 0 {
                if let Some(v) = self.diagnostics.take() {
                    return Ok(v);
                }
            }
            let v = read(&mut self.input)?;
            if let Some(method) = v["method"].as_str() {
                let p = &v["params"];
                if method == "textDocument/publishDiagnostics" && p["uri"] == self.uri {
                    self.diagnostics = Some(p["diagnostics"].clone());
                }
                if let Some(token) = v.get("id") {
                    let answer = match method {
                        "workspace/configuration" => {
                            json!(vec![Value::Null; p["items"].as_array().map_or(0, Vec::len)])
                        }
                        "workspace/applyEdit" => json!({"applied":false}),
                        _ => Value::Null,
                    };
                    send(
                        &mut self.out,
                        json!({"jsonrpc":"2.0","id":token,"result":answer}),
                    )?;
                }
            } else if v["id"] == id {
                if let Some(error) = v.get("error") {
                    bail!("{}", error["message"])
                }
                return Ok(v["result"].clone());
            }
        }
    }
    fn query(
        mut self,
        root: &str,
        lang: &str,
        text: &str,
        op: &str,
        pos: (u32, u32),
        name: &str,
    ) -> Result<Value> {
        let (line, column) = pos;
        send(
            &mut self.out,
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":std::process::id(),"rootUri":root,"workspaceFolders":[{"uri":root,"name":"workspace"}],"capabilities":{"general":{"positionEncodings":["utf-16"]},"textDocument":{"diagnostic":{},"publishDiagnostics":{}}}}}),
        )?;
        let init = self.receive(1)?;
        let caps = &init["capabilities"];
        ensure!(
            caps["positionEncoding"].as_str().unwrap_or("utf-16") == "utf-16",
            "Unsupported position encoding"
        );
        send(
            &mut self.out,
            json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        )?;
        send(
            &mut self.out,
            json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":self.uri,"languageId":lang,"version":1,"text":text}}}),
        )?;
        let mut p = json!({"textDocument":{"uri":self.uri}});
        if op == "diagnostic" {
            if caps["diagnosticProvider"].is_null() || caps["diagnosticProvider"] == false {
                return self.receive(0);
            }
        } else {
            p["position"] = json!({"line":line,"character":column});
            if op == "references" {
                p["context"] = json!({"includeDeclaration":true});
            }
            if op == "rename" {
                p["newName"] = json!(name);
            }
        }
        send(
            &mut self.out,
            json!({"jsonrpc":"2.0","id":2,"method":format!("textDocument/{op}"),"params":p}),
        )?;
        let v = self.receive(2)?;
        if op == "diagnostic" {
            return Ok(v["items"].clone());
        }
        Ok(v)
    }
}
fn number(v: &Value) -> Result<usize> {
    usize::try_from(v.as_u64().context("Invalid position")?).map_err(Into::into)
}
fn offset(s: &str, p: &Value) -> Result<usize> {
    let line = number(&p["line"])?;
    let col = number(&p["character"])?;
    let mut index = 0;
    for l in s.split_inclusive('\n').take(line) {
        index += l.len()
    }
    ensure!(
        s[..index].bytes().filter(|&b| b == b'\n').count() == line,
        "Invalid line"
    );
    let mut units = 0;
    for c in s[index..].chars().take_while(|&c| c != '\n' && c != '\r') {
        if units >= col {
            break;
        }
        units += c.len_utf16();
        index += c.len_utf8()
    }
    ensure!(units == col, "Invalid UTF-16 column");
    Ok(index)
}
fn apply(s: &str, edits: &Value, name: &str) -> Result<String> {
    let mut changes = Vec::new();
    for e in edits.as_array().context("Expected text edits")? {
        ensure!(e["newText"] == name, "Unexpected replacement");
        let r = &e["range"];
        changes.push((offset(s, &r["start"])?, offset(s, &r["end"])?));
    }
    changes.sort_unstable();
    let mut result = s.to_owned();
    let mut limit = s.len();
    for (start, end) in changes.into_iter().rev() {
        ensure!(start < end && end <= limit, "Overlapping edits");
        result.replace_range(start..end, name);
        limit = start;
    }
    Ok(result)
}
fn file(uri: &str) -> Result<PathBuf> {
    Url::parse(uri)?
        .to_file_path()
        .map_err(|_| anyhow::anyhow!("Expected file URI"))
}
fn source(root: &Path, p: &Path) -> Result<String> {
    ensure!(
        p.symlink_metadata()?.is_file() && p.canonicalize()?.starts_with(root),
        "Expected project file"
    );
    crate::actions::check_target(p, &crate::auth::session_path()?, &crate::history::root()?)?;
    crate::actions::read_text(p)
}
fn rename(root: &Path, doc: &Path, original: &str, v: &Value, name: &str) -> Result<String> {
    let mut changes = v["changes"].as_object().cloned().unwrap_or_default();
    if let Some(list) = v["documentChanges"].as_array() {
        for change in list {
            let d = &change["textDocument"];
            let uri = d["uri"].as_str().context("File operations unsupported")?;
            ensure!(
                d["version"].is_null() || d["version"] == 1,
                "Stale document"
            );
            ensure!(
                changes
                    .insert(uri.to_string(), change["edits"].clone())
                    .is_none(),
                "Duplicate file"
            );
        }
    }
    ensure!(
        (1..=16).contains(&changes.len()),
        "Expected edits to 1–16 files"
    );
    let mut batch = Vec::new();
    for (uri, edits) in changes {
        let path = file(&uri)?;
        let old = source(root, &path)?;
        ensure!(
            path.canonicalize()? != doc || old == original,
            "Source changed"
        );
        let content = apply(&old, &edits, name)?;
        batch.push(crate::editing::Replacement::whole(
            path.to_str().context("Invalid file path")?.into(),
            old,
            content,
        ))
    }
    crate::editing::batch(&batch)
}
fn server(path: &Path) -> (&'static str, &'static str, &'static [&'static str]) {
    match path.extension().and_then(|s| s.to_str()).unwrap_or("") {
        "rs" => ("rust", "rust-analyzer", &[]),
        "go" => ("go", "gopls", &[]),
        "py" => ("python", "pyright-langserver", &["--stdio"]),
        "js" => ("javascript", "typescript-language-server", &["--stdio"]),
        "jsx" => (
            "javascriptreact",
            "typescript-language-server",
            &["--stdio"],
        ),
        "ts" => ("typescript", "typescript-language-server", &["--stdio"]),
        "tsx" => (
            "typescriptreact",
            "typescript-language-server",
            &["--stdio"],
        ),
        "c" => ("c", "clangd", &[]),
        "cpp" | "cxx" | "cc" | "h" | "hpp" => ("cpp", "clangd", &[]),
        _ => ("plaintext", "", &[]),
    }
}
pub fn run(args: &str) -> Result<String> {
    ensure!(!crate::remote::active(), "Switch to local first");
    let (op, arg) = args
        .split_once(' ')
        .context("lsp diagnostics|refs|definition|rename FILE[:LINE:COLUMN]")?;
    if matches!(op, "impact" | "graph") {
        return crate::graph::run(arg);
    }
    let op = match op {
        "refs" | "references" => "references",
        "definition" => "definition",
        "diagnostics" => "diagnostic",
        "rename" => "rename",
        _ => bail!("Unknown LSP command"),
    };
    let (arg, name) = if op == "rename" {
        let (a, n) = arg.rsplit_once(' ').context("Expected new name")?;
        ensure!(
            !n.is_empty() && n.len() <= 256 && n.chars().all(|c| c == '_' || c.is_alphanumeric()),
            "Invalid identifier"
        );
        (a, n)
    } else {
        (arg, "")
    };
    let (path, line, column) = if op == "diagnostic" {
        (arg, 0, 0)
    } else {
        let (path, c) = arg.rsplit_once(':').context("Use FILE:LINE:COLUMN")?;
        let (path, l) = path.rsplit_once(':').context("Use FILE:LINE:COLUMN")?;
        (
            path,
            l.parse::<u32>()?
                .checked_sub(1)
                .context("Lines start at 1")?,
            c.parse::<u32>()?
                .checked_sub(1)
                .context("Columns start at 1")?,
        )
    };
    let root = std::env::current_dir()?.canonicalize()?;
    let path = root.join(path.trim_matches('"'));
    let text = source(&root, &path)?;
    let path = path.canonicalize()?;
    offset(&text, &json!({"line":line,"character":column}))?;
    let (lang, program, flags) = server(&path);
    let mut cmd = if let Some(exe) = std::env::var_os("HANASAND_LSP") {
        ensure!(
            Path::new(&exe).is_absolute(),
            "Use absolute HANASAND_LSP path"
        );
        Command::new(exe)
    } else {
        ensure!(!program.is_empty(), "Set HANASAND_LSP to an LSP executable");
        let mut c = Command::new(program);
        c.args(flags);
        c
    };
    let uri = Url::from_file_path(&path)
        .ok()
        .context("Invalid path")?
        .to_string();
    let root_uri = Url::from_directory_path(&root)
        .ok()
        .context("Invalid directory")?
        .to_string();
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("Cannot start {program}"))?;
    let rpc = Rpc {
        input: BufReader::new(child.stdout.take().unwrap()),
        out: child.stdin.take().unwrap(),
        uri,
        diagnostics: None,
    };
    let (tx, rx) = mpsc::channel();
    let copy = text.clone();
    let new = name.to_owned();
    thread::spawn(move || {
        let _ = tx.send(rpc.query(&root_uri, lang, &copy, op, (line, column), &new));
    });
    let watch = crate::interrupt::Watch::start();
    let start = Instant::now();
    let result = loop {
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(reply) => break reply,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err(anyhow::anyhow!("LSP disconnected"))
            }
            _ => {}
        }
        if watch.stopped() || start.elapsed().as_secs() >= 40 {
            break Err(anyhow::anyhow!("LSP cancelled or timed out"));
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    drop(watch);
    let v = result?;
    if op == "rename" {
        return rename(&root, &path, &text, &v, name);
    }
    let rows = v
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&v));
    let mut out = Vec::new();
    for row in rows.iter().filter(|v| !v.is_null()).take(100) {
        let target = row["uri"]
            .as_str()
            .or(row["targetUri"].as_str())
            .and_then(|s| file(s).ok())
            .unwrap_or_else(|| path.clone());
        let pos = if row["range"].is_null() {
            &row["targetSelectionRange"]["start"]
        } else {
            &row["range"]["start"]
        };
        out.push(format!(
            "{}:{}:{}  {}",
            target.strip_prefix(&root).unwrap_or(&target).display(),
            number(&pos["line"])?.saturating_add(1),
            number(&pos["character"])?.saturating_add(1),
            row["message"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(400)
                .collect::<String>()
        ));
    }
    Ok(if out.is_empty() {
        "No results.".into()
    } else {
        out.join("\n")
    })
}
pub fn command(prompt: &str) -> Result<bool> {
    let Some(s) = prompt
        .strip_prefix('/')
        .unwrap_or(prompt)
        .strip_prefix("lsp ")
    else {
        return Ok(false);
    };
    crate::display::result(&run(s)?);
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positions() {
        let s = "a\r\n🙂xy";
        let e = json!({"range":{"start":{"line":1,"character":2},"end":{"line":1,"character":3}},"newText":"ok"});
        assert_eq!(apply(s, &json!([e]), "ok").unwrap(), "a\r\n🙂oky");
        assert!(apply(s, &json!([e, e]), "ok").is_err());
        assert!(offset(s, &json!({"line":1,"character":1})).is_err());
    }
    #[test]
    fn framing() {
        let mut data = Vec::new();
        let m = json!({"note":"🙂"});
        send(&mut data, m.clone()).unwrap();
        assert_eq!(read(&mut data.as_slice()).unwrap(), m);
    }
}
