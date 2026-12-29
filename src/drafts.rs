// Only the interactive, authenticated composer participates in shared drafts.
// The HTTP worker owns an immutable snapshot. A late response must never
// replace text typed since that snapshot.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use uuid::Uuid;
const CHUNK: usize = 393216;
#[derive(Clone)]
pub struct Config {
    client: Client,
    url: String,
    path: PathBuf,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Body {
    text: String,
    files: Vec<File>,
}
#[derive(Clone, Serialize, Deserialize)]
struct File {
    id: String,
    name: String,
    #[serde(rename = "type")]
    mime: String,
    parts: usize,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct State {
    base: String,
    revision: String,
    body: Body,
    external: bool,
    // Unsaved chunks stay on disk until the server has accepted the manifest.
    uploads: std::collections::BTreeMap<String, String>,
}
#[derive(Deserialize)]
struct Reply {
    revision: String,
    body: Option<Body>,
}
enum Outcome {
    Remote(Reply),
    Saved,
    Conflict(String),
}
fn valid(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
impl Config {
    pub fn new(id: &str, root: &Path, client: Client) -> Option<Self> {
        let id = if id.is_empty() { "new" } else { id };
        valid(id).then(|| Self {
            client,
            url: format!("https://api.hanasand.com/api/ai/conversations/{id}/draft"),
            path: root.join(format!("composer-{id}.json")),
        })
    }
    fn save(&self, state: &State) -> Result<()> {
        let mut f = tempfile::NamedTempFile::new_in(self.path.parent().unwrap())?;
        serde_json::to_writer(&mut f, state)?;
        f.as_file().sync_all()?;
        f.persist(&self.path)?;
        Ok(())
    }
    fn request(&self) -> reqwest::blocking::RequestBuilder {
        self.client.get(&self.url).timeout(Duration::from_secs(5))
    }
    fn put(&self) -> reqwest::blocking::RequestBuilder {
        self.client.put(&self.url).timeout(Duration::from_secs(8))
    }
    fn sync(&self, s: &State) -> Result<Outcome> {
        let remote: Reply = self
            .request()
            .query(&[("since", &s.base)])
            .send()?
            .error_for_status()?
            .json()?;
        if s.base == s.revision {
            return Ok(Outcome::Remote(remote));
        }
        if remote.revision == s.revision {
            return Ok(Outcome::Saved);
        }
        if remote.revision != s.base {
            return Ok(Outcome::Conflict(remote.revision));
        }
        for (id, data) in &s.uploads {
            for (i, chunk) in data.as_bytes().chunks(CHUNK).enumerate() {
                self.put()
                    .query(&[("file", id.as_str()), ("part", &i.to_string())])
                    .json(&json!({"data":std::str::from_utf8(chunk)?}))
                    .send()?
                    .error_for_status()?;
            }
        }
        let accepted:Reply=self.put().json(&json!({"base":s.base,"revision":s.revision,"text":s.body.text,"files":s.body.files})).send()?.error_for_status()?.json()?;
        ensure!(accepted.revision == s.revision, "Draft revision mismatch");
        Ok(Outcome::Saved)
    }
    fn download(&self, f: &File) -> Result<Vec<u8>> {
        ensure!(
            valid(&f.id) && (1..=11).contains(&f.parts),
            "File too large for CLI inference. Draft preserved."
        );
        let mut bytes = Vec::new();
        for i in 0..f.parts {
            let v: Value = self
                .request()
                .query(&[("file", f.id.as_str()), ("part", &i.to_string())])
                .send()?
                .error_for_status()?
                .json()?;
            let chunk = v["data"].as_str().context("Missing draft attachment")?;
            ensure!(chunk.len() <= CHUNK, "Invalid attachment");
            STANDARD.decode_vec(chunk, &mut bytes)?;
        }
        ensure!(bytes.len() <= 3 * 1024 * 1024, "File too large");
        Ok(bytes)
    }
}
thread_local! {
 static CONFIG:RefCell<Option<Config>>=const{RefCell::new(None)};
 static STALE:RefCell<bool>=const{RefCell::new(false)};
 static EXTERNAL:RefCell<bool>=const{RefCell::new(false)};
 static SUBMIT:RefCell<Option<State>>=const{RefCell::new(None)};
}
pub fn configure(config: Option<Config>) {
    STALE.set(false);
    EXTERNAL.set(false);
    CONFIG.set(config);
    SUBMIT.set(None)
}
fn config() -> Option<Config> {
    CONFIG.with_borrow(Clone::clone)
}
fn load(c: &Config) -> Result<State> {
    match std::fs::File::open(&c.path) {
        Ok(f) => Ok(serde_json::from_reader(f)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e.into()),
    }
}
fn rendered(text: &str) -> String {
    crate::printable(&text.replace("\r\n", "\n").replace('\r', "\n")).replace('\t', "    ")
}
fn eligible(text: &str) -> bool {
    let t = text.trim_start();
    !t.starts_with('/')
        && !t.starts_with('!')
        && !crate::commands::route(t).starts_with('/')
        && !matches!(
            t.split_whitespace().next(),
            Some("attach" | "paste" | "analyze" | "login" | "ssh" | "run" | "shell")
        )
}
pub struct Editor {
    cfg: Option<Config>,
    state: State,
    seen: String,
    initial: bool,
    next: Instant,
    job: Option<(String, JoinHandle<Result<Outcome>>)>,
    conflict: Option<String>,
    notice: String,
}
impl Editor {
    pub fn new(_account: &str, initial: &str) -> Self {
        let mut cfg = config();
        let mut notice = String::new();
        let state = cfg
            .as_ref()
            .map(load)
            .transpose()
            .unwrap_or_else(|_| {
                cfg = None;
                notice = "Cannot read draft. Sync paused.".into();
                None
            })
            .unwrap_or_default();
        Self {
            cfg,
            state,
            seen: initial.into(),
            initial: initial.is_empty(),
            next: Instant::now(),
            job: None,
            conflict: None,
            notice,
        }
    }
    fn persist(&mut self) {
        if self
            .cfg
            .as_ref()
            .is_some_and(|c| c.save(&self.state).is_err())
        {
            self.notice = "Draft save failed".into();
        }
    }
    fn edited(&mut self) {
        if let Some(base) = self.conflict.take() {
            self.state.base = base;
        }
        self.state.revision = Uuid::new_v4().to_string();
        self.notice = "Saving draft…".into();
        self.next = Instant::now() + Duration::from_millis(500);
        self.persist()
    }
    pub fn add_file(&mut self, path: &str) {
        if self.cfg.is_none() {
            self.notice = "Sign in to sync files".into();
            return;
        }
        match crate::productivity::draft_bytes(Path::new(path)) {
            Ok((name, data)) if !data.is_empty() && self.state.body.files.len() < 6 => {
                let mime = match image::guess_format(&data).ok() {
                    Some(image::ImageFormat::Png) => "image/png",
                    Some(image::ImageFormat::Jpeg) => "image/jpeg",
                    _ => match name.rsplit('.').next() {
                        Some("pdf") => "application/pdf",
                        Some("txt" | "md") => "text/plain",
                        _ => "application/octet-stream",
                    },
                };
                let id = Uuid::new_v4().to_string();
                let encoded = STANDARD.encode(data);
                self.state.body.files.push(File {
                    id: id.clone(),
                    name,
                    mime: mime.into(),
                    parts: encoded.len().div_ceil(CHUNK),
                });
                self.state.uploads.insert(id, encoded);
                self.edited();
            }
            _ => {
                self.notice = "Cannot add file. Select up to six nonempty files, 3 MiB each.".into()
            }
        }
    }
    fn update(&mut self, text: &str) {
        if self.seen != text {
            self.initial = false;
            self.seen = text.into();
            if eligible(text) && self.state.body.text != text {
                self.state.body.text = text.into();
                self.edited()
            }
        }
    }
    fn finish(&mut self) -> Option<String> {
        let (version, job) = self.job.take()?;
        match job.join().ok().and_then(Result::ok) {
            Some(Outcome::Saved) => {
                self.state.base = version;
                if self.state.base == self.state.revision {
                    self.state.uploads.clear();
                    self.notice.clear();
                }
                self.persist()
            }
            Some(Outcome::Remote(reply)) if self.state.revision == version => {
                self.notice.clear();
                if let Some(body) = reply.body {
                    self.state = State {
                        base: reply.revision.clone(),
                        revision: reply.revision,
                        external: !body.text.is_empty() || !body.files.is_empty(),
                        body,
                        ..Default::default()
                    };
                    self.persist();
                    if eligible(&self.seen) {
                        self.seen = rendered(&self.state.body.text);
                        return Some(self.seen.clone());
                    }
                }
            }
            Some(Outcome::Conflict(base)) => {
                self.conflict = Some(base);
                self.notice = "Draft changed elsewhere. Edit again to replace it.".into()
            }
            None => {
                self.notice = "Draft sync unavailable · retrying".into();
                self.next = Instant::now() + Duration::from_secs(10)
            }
            _ => {}
        }
        None
    }
    pub fn poll(&mut self, local: &str) -> Option<String> {
        let cfg = self.cfg.clone()?;
        if self.initial && local.is_empty() && !self.state.body.text.is_empty() {
            self.initial = false;
            self.seen = rendered(&self.state.body.text);
            return Some(self.seen.clone());
        }
        self.initial = false;
        self.update(local);
        if self.job.as_ref().is_some_and(|(_, h)| h.is_finished()) {
            return self.finish();
        }
        if self.job.is_none() && self.conflict.is_none() && Instant::now() >= self.next {
            let s = self.state.clone();
            self.job = Some((s.revision.clone(), std::thread::spawn(move || cfg.sync(&s))));
            self.next = Instant::now() + Duration::from_secs(2)
        }
        None
    }
    pub fn status(&self) -> String {
        let mut parts = self
            .state
            .body
            .files
            .iter()
            .map(|f| format!("[{}]", crate::printable(&f.name)))
            .collect::<Vec<_>>();
        if !self.notice.is_empty() {
            parts.push(self.notice.clone())
        }
        parts.join(" ")
    }
    pub fn flush(&mut self, local: &str, submitted: bool) {
        let Some(c) = self.cfg.clone() else { return };
        let external = self.state.external;
        let shown = self.state.revision.clone();
        self.update(local);
        if submitted {
            EXTERNAL.set(external);
        }
        if self.finish().is_some() && submitted && shown != self.state.revision && eligible(local) {
            STALE.set(true);
            return;
        }
        if self.conflict.is_none() && self.state.base != self.state.revision {
            let s = self.state.clone();
            self.job = Some((s.revision.clone(), std::thread::spawn(move || c.sync(&s))));
            self.finish();
        }
        if submitted && rendered(&self.state.body.text).trim() == local.trim() {
            if self.conflict.is_some() {
                STALE.set(true);
                return;
            }
            SUBMIT.set(Some(self.state.clone()))
        }
    }
}
impl Editor {
    pub fn enabled(&self) -> bool {
        self.cfg.is_some()
    }
}
pub fn confirm(_text: &str) -> bool {
    if STALE.take() {
        eprintln!("Draft changed elsewhere. Review the updated draft before sending.");
        return false;
    }
    !EXTERNAL.take() || crate::yes("This draft came from another device. Submit it here?")
}
pub fn attachments(prompt: &str) -> Result<Option<(String, Value)>> {
    let Some(s) = SUBMIT.with_borrow(Clone::clone) else {
        return Ok(None);
    };
    if s.body.files.is_empty() || rendered(&s.body.text).trim() != prompt.trim() {
        return Ok(None);
    }
    ensure!(
        s.body.files.len() <= 6,
        "CLI inference accepts six files. Draft preserved."
    );
    let cfg = config().context("No draft session")?;
    let mut parts = vec![];
    for f in s.body.files {
        let bytes = if let Some(encoded) = s.uploads.get(&f.id) {
            STANDARD.decode(encoded)?
        } else {
            cfg.download(&f)?
        };
        parts.push(crate::productivity::draft_payload(f.name, bytes)?)
    }
    Ok(Some(crate::productivity::combine(parts, prompt)?))
}
fn remove(c: &Config, old: &State) -> Result<()> {
    let s = State {
        base: old.base.clone(),
        revision: Uuid::new_v4().to_string(),
        ..Default::default()
    };
    ensure!(
        matches!(c.sync(&s)?, Outcome::Saved),
        "The draft changed on another device"
    );
    c.save(&State {
        base: s.revision.clone(),
        revision: s.revision,
        ..Default::default()
    })
}
pub fn clear() {
    if let Some(c) = config() {
        if load(&c).and_then(|s| remove(&c, &s)).is_err() {
            eprintln!("Cannot clear this draft. Check sync and retry.")
        }
    }
}
pub fn sent() {
    if let (Some(c), Some(s)) = (config(), SUBMIT.take()) {
        if remove(&c, &s).is_err() {
            eprintln!("Message saved, but the shared draft could not be cleared. Check before sending again.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_commands_and_invalid_scopes() {
        for s in [
            "/attach secrets.txt",
            "  /paste",
            "login user",
            "ssh target",
            "!echo hi",
            "/run anything",
        ] {
            assert!(!eligible(s))
        }
        assert!(eligible("continue this chat"));
        assert!(!valid("../unsafe"));
    }
    #[test]
    fn handoff() -> Result<()> {
        use std::io::BufRead;
        struct Server(std::process::Child);
        impl Drop for Server {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut server = Server(
            std::process::Command::new(if cfg!(windows) { "python" } else { "python3" })
                .args(["scripts/draft_fixture.py"])
                .stdout(std::process::Stdio::piped())
                .spawn()?,
        );
        let url = std::io::BufReader::new(server.0.stdout.take().unwrap())
            .lines()
            .next()
            .context("No draft fixture")??;
        ensure!(url.starts_with("http://127.0.0.1:"), "Loopback only");
        let dir = tempfile::tempdir()?;
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("Authorization", "Bearer fixture-user".parse()?);
        let client = Client::builder().default_headers(headers).build()?;
        let mut c = Config::new("", dir.path(), client).unwrap();
        c.url = format!("{url}/ai/conversations/new/draft");
        configure(Some(c.clone()));
        let file = dir.path().join("sample.txt");
        let bytes = vec![b'x'; 300000];
        std::fs::write(&file, &bytes)?;
        let mut editor = Editor::new("fixture-user", "");
        editor.add_file(file.to_str().unwrap());
        editor.flush("hello from terminal", false);
        let submitted = load(&c)?;
        assert!(!submitted.base.is_empty());
        assert!(submitted.uploads.is_empty());
        assert_eq!(submitted.body.files[0].parts, 2);
        assert_eq!(c.download(&submitted.body.files[0])?, bytes);
        let web = State {
            base: submitted.base.clone(),
            revision: "web".into(),
            body: Body {
                text: "updated by browser".into(),
                files: submitted.body.files.clone(),
            },
            ..Default::default()
        };
        assert!(matches!(c.sync(&web)?, Outcome::Saved));
        assert!(remove(&c, &submitted).is_err());
        let mut next = Editor::new("fixture-user", "");
        assert_eq!(next.poll("").as_deref(), Some("hello from terminal"));
        next.poll("hello from terminal");
        assert_eq!(next.finish().as_deref(), Some("updated by browser"));
        assert!(next.state.external);
        assert_eq!(next.state.body.files.len(), 1);
        remove(&c, &next.state)?;
        assert!(load(&c)?.body.files.is_empty());
        configure(None);
        Ok(())
    }
}
