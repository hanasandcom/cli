use anyhow::{bail, ensure, Context, Result};
use reqwest::{
    blocking::{Client, Response},
    header::{HeaderMap, HeaderValue, AUTHORIZATION},
    redirect::Policy,
    StatusCode, Url,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

static CURRENT: std::sync::Mutex<Option<serde_json::Value>> = std::sync::Mutex::new(None);
pub fn socket_auth() -> Result<serde_json::Value> {
    CURRENT
        .lock()
        .unwrap()
        .clone()
        .context("Sign in to use account tools")
}
const IDENTITY: &str = "https://identity.hanasand.com/api/auth/";
const AUTH_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Session {
    id: String,
    token: String,
    #[serde(default)]
    username: Option<String>,
}

impl Session {
    fn headers(&self) -> Result<HeaderMap> {
        ensure!(
            !self.id.trim().is_empty() && !self.token.trim().is_empty(),
            "Incomplete Hanasand session"
        );
        let mut headers = HeaderMap::new();
        let mut bearer = HeaderValue::from_str(&format!("Bearer {}", self.token))?;
        bearer.set_sensitive(true);
        headers.insert(AUTHORIZATION, bearer);
        headers.insert("id", HeaderValue::from_str(&self.id)?);
        Ok(headers)
    }

    fn endpoint(&self, action: &str) -> Result<Url> {
        ensure!(
            matches!(action, "token" | "logout"),
            "Invalid Identity action"
        );
        ensure!(
            !matches!(self.id.as_str(), "" | "." | ".."),
            "Invalid account ID"
        );
        let mut url = Url::parse(IDENTITY)?;
        url.path_segments_mut()
            .expect("HTTPS URL")
            .pop_if_empty()
            .extend([action, &self.id]);
        Ok(url)
    }

    fn request(&self, action: &str) -> Result<Response> {
        Ok(client(Some(self))?
            .get(self.endpoint(action)?)
            .timeout(AUTH_TIMEOUT)
            .send()
            .map_err(crate::sync::network_error)?)
    }
}

// The authenticated client is for the fixed AI and Identity endpoints only.
// Never share this client with release downloads or user-supplied URLs.
fn client(session: Option<&Session>) -> Result<Client> {
    let mut builder = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .user_agent("Hanasand CLI")
        .timeout(Duration::from_secs(300));
    if let Some(s) = session {
        builder = builder.default_headers(s.headers()?);
    }
    Ok(builder.build()?)
}

pub fn session_path() -> Result<PathBuf> {
    Ok(dirs::config_dir()
        .context("Cannot locate your configuration directory")?
        .join("hanasand")
        .join("session.json"))
}

fn load(path: &Path) -> Result<Option<Session>> {
    match fs::read(path) {
        Ok(bytes) => {
            #[cfg(windows)]
            let bytes = crate::win_session::get(bytes)?;
            Ok(Some(
                serde_json::from_slice(&bytes)
                    .context("Invalid saved session. Run hanasand logout.")?,
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn save(path: &Path, session: &Session) -> Result<()> {
    let dir = path.parent().context("Missing session directory")?;
    let mut directory = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.recursive(true).create(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    #[cfg(windows)]
    let old = crate::win_session::previous(path);
    #[cfg(windows)]
    {
        let id = crate::win_session::put(&mut serde_json::to_vec(session)?)?;
        serde_json::to_writer(&mut file, &id.to_string())?;
    }
    #[cfg(not(windows))]
    serde_json::to_writer(&mut file, session)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    #[cfg(windows)]
    crate::win_session::forget(old);
    Ok(())
}

fn prompt_login(allow_guest: bool) -> Result<Option<Session>> {
    let name = crate::read_line(if allow_guest {
        "Hanasand username or email (Enter to try as guest): "
    } else {
        "Hanasand username or email: "
    })?;
    if allow_guest && name.trim().is_empty() {
        return Ok(None);
    }
    ensure!(!name.trim().is_empty(), "Enter a username or email");
    let password = rpassword::prompt_password("Password: ")?;
    let response = client(None)?
        .post(format!("{IDENTITY}login"))
        .timeout(AUTH_TIMEOUT)
        .json(&serde_json::json!({"username":name.trim(),"password":password}))
        .send()
        .map_err(crate::sync::network_error)?;
    let status = response.status();
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND) {
        bail!("Incorrect username or password");
    }
    if !status.is_success() {
        return Err(crate::sync::service_error("Identity", status));
    }
    Ok(Some(response.json()?))
}

fn refresh(session: &Session) -> Result<Option<Session>> {
    let response = session.request("token")?;
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(crate::sync::service_error("Identity", status));
    }
    let refreshed: Session = response.json()?;
    ensure!(
        refreshed.id == session.id,
        "Unexpected account in session response"
    );
    Ok(Some(refreshed))
}

// Keep the original account boundary even if another terminal has logged in.
pub fn renew() -> Result<Client> {
    let current = socket_auth()?;
    let expected = current["id"].as_str().context("Missing account")?;
    let path = session_path()?;
    let saved = load(&path)?.context(crate::sync::EXPIRED)?;
    ensure!(saved.id == expected, "Account changed. Restart Hanasand.");
    let session = refresh(&saved)?.context(crate::sync::EXPIRED)?;
    ensure!(
        session.id == expected,
        "Sign in with the original account to continue."
    );
    let renewed = client(Some(&session))?;
    if session != saved {
        ensure!(
            load(&path)?.as_ref() == Some(&saved),
            "Session changed. Retry."
        );
        save(&path, &session)?;
    }
    *CURRENT.lock().unwrap() =
        Some(serde_json::json!({"type":"auth","id":session.id,"token":session.token}));
    Ok(renewed)
}

#[cfg(test)]
pub fn login() -> Result<(Client, bool, String)> {
    let (client, fresh, id, _) = start(false)?;
    Ok((client, fresh, id))
}

pub fn guest() -> Result<(Client, bool, String, String)> {
    Ok((client(None)?, true, String::new(), "Guest".into()))
}

pub fn start(allow_guest: bool) -> Result<(Client, bool, String, String)> {
    let path = session_path()?;
    let saved = load(&path)?;
    let valid = saved.as_ref().map(refresh).transpose()?.flatten();
    let fresh = valid.is_none();
    let session = match valid {
        Some(s) => s,
        None => match prompt_login(allow_guest)? {
            Some(s) => s,
            None => return guest(),
        },
    };
    activate(session, saved.as_ref(), &path, fresh)
}

pub fn in_chat(account: &str) -> Result<(Client, bool, String, String)> {
    let path = session_path()?;
    let session = prompt_login(false)?.context("Sign in required")?;
    check_account(account, &session.id)?;
    activate(session, None, &path, true)
}

fn check_account(current: &str, next: &str) -> Result<()> {
    ensure!(
        !next.is_empty() && (current.is_empty() || current == next),
        "Sign in with the same account to keep this chat."
    );
    Ok(())
}

#[test]
fn login_preserves_account_boundary() {
    assert!(check_account("", "alice").is_ok());
    assert!(check_account("alice", "alice").is_ok());
    assert!(check_account("alice", "bob").is_err());
    assert!(check_account("", "").is_err());
}

fn activate(
    session: Session,
    saved: Option<&Session>,
    path: &Path,
    fresh: bool,
) -> Result<(Client, bool, String, String)> {
    let authenticated = client(Some(&session))?;
    #[cfg(windows)]
    let migrate = crate::win_session::previous(path).is_none();
    #[cfg(not(windows))]
    let migrate = false;
    if migrate || saved != Some(&session) {
        save(path, &session)?;
    }
    *CURRENT.lock().unwrap() =
        Some(serde_json::json!({"type":"auth","id":session.id,"token":session.token}));
    let name = session
        .username
        .as_deref()
        .filter(|x| !x.trim().is_empty())
        .unwrap_or(&session.id)
        .trim()
        .trim_start_matches('@');
    let label = format!(
        "@{}",
        crate::printable(name)
            .split_whitespace()
            .collect::<String>()
    );
    Ok((authenticated, fresh, session.id, label))
}

pub fn background_client() -> Result<(Client, String)> {
    let path = session_path()?;
    let saved = load(&path)?.context("Sign in first")?;
    let session = if crate::headless::active() {
        let valid = refresh(&saved)?.context(crate::sync::EXPIRED)?;
        if valid != saved && load(&path)?.as_ref() == Some(&saved) {
            save(&path, &valid)?;
        }
        valid
    } else {
        saved
    };
    let authenticated = client(Some(&session))?;
    *CURRENT.lock().unwrap() =
        Some(serde_json::json!({"type":"auth","id":session.id,"token":session.token}));
    Ok((authenticated, session.id))
}

pub fn logout() -> Result<()> {
    let path = session_path()?;
    let result = match load(&path) {
        Ok(None) => return Ok(()),
        Ok(Some(s)) => s.request("logout").and_then(|response| {
            let status = response.status();
            if !status.is_success() && status != StatusCode::UNAUTHORIZED {
                return Err(crate::sync::service_error("Identity", status));
            }
            Ok(())
        }),
        Err(e) => Err(e),
    };
    #[cfg(windows)]
    crate::win_session::forget(crate::win_session::previous(&path));
    fs::remove_file(path)?;
    result.context("Local session removed, remote logout unconfirmed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_headers_and_origin() -> Result<()> {
        let mut s = Session {
            id: "//example.com/?#".into(),
            token: "sample".into(),
            username: None,
        };
        let headers = s.headers()?;
        assert_eq!(headers["id"], s.id);
        assert_eq!(headers[AUTHORIZATION], "Bearer sample");
        assert!(headers[AUTHORIZATION].is_sensitive());
        let url = s.endpoint("token")?;
        assert_eq!(
            url.as_str(),
            "https://identity.hanasand.com/api/auth/token/%2F%2Fexample.com%2F%3F%23"
        );
        assert!(client(Some(&s))?.get("http://localhost/").send().is_err());
        s.token.push('\n');
        assert!(s.headers().is_err());
        Ok(())
    }

    #[test]
    fn private_session_round_trip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.json");
        assert!(load(&path)?.is_none());
        let mut s = Session {
            id: "user".into(),
            token: "sample".into(),
            username: None,
        };
        save(&path, &s)?;
        s.token = "refreshed".into();
        save(&path, &s)?;
        assert!(load(&path)? == Some(s));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        }
        Ok(())
    }
}
