// Inference runs on a different worker for every exchange. Transfer exclusive
// ownership of one idle socket across workers, never a pending request.
use sha2::{Digest, Sha256};
use std::{
    net::TcpStream,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tungstenite::{stream::MaybeTlsStream, WebSocket};

pub(super) type Socket = WebSocket<MaybeTlsStream<TcpStream>>;
const TTL: Duration = Duration::from_secs(20);
static IDLE: Mutex<Option<Idle<Socket>>> = Mutex::new(None);

#[derive(PartialEq)]
pub(super) struct Scope {
    chat: String,
    credentials: [u8; 32],
}

impl Scope {
    pub(super) fn new(chat: &str, auth: &str) -> Self {
        Self {
            chat: chat.to_owned(),
            credentials: Sha256::digest(auth.as_bytes()).into(),
        }
    }
}

struct Idle<T> {
    scope: Scope,
    since: Instant,
    socket: T,
}

impl<T> Idle<T> {
    fn checkout(self, requested: &Scope) -> Option<T> {
        (self.scope == *requested && self.since.elapsed() < TTL).then_some(self.socket)
    }
}

pub(super) fn take(scope: &Scope) -> Option<Socket> {
    IDLE.lock().ok()?.take()?.checkout(scope)
}

pub(super) fn park(scope: Scope, socket: Socket) {
    // Bound the lifetime even if the user never submits another request.
    static CLEANUP: OnceLock<bool> = OnceLock::new();
    if !CLEANUP.get_or_init(|| {
        std::thread::Builder::new()
            .name("socket-expiry".into())
            .spawn(|| loop {
                std::thread::sleep(TTL);
                if let Ok(mut slot) = IDLE.lock() {
                    if slot.as_ref().is_some_and(|s| s.since.elapsed() >= TTL) {
                        *slot = None;
                    }
                }
            })
            .is_ok()
    }) {
        return;
    }
    if let Ok(mut slot) = IDLE.lock() {
        *slot = Some(Idle {
            scope,
            since: Instant::now(),
            socket,
        });
    }
}

#[test]
fn only_reuse_the_same_chat_and_credentials_while_fresh() {
    let entry = |age| Idle {
        scope: Scope::new("a", "first"),
        since: Instant::now() - age,
        socket: 1,
    };
    let owner = Scope::new("a", "first");
    assert_eq!(entry(Duration::ZERO).checkout(&owner), Some(1));
    assert_eq!(entry(TTL).checkout(&owner), None);
    assert_eq!(
        entry(Duration::ZERO).checkout(&Scope::new("a", "rotated")),
        None
    );
    assert_eq!(
        entry(Duration::ZERO).checkout(&Scope::new("b", "first")),
        None
    );
}

pub(super) fn connect<T>(
    cached: Option<T>,
    open: impl FnOnce() -> anyhow::Result<T>,
    authenticate: impl Fn(&mut T) -> anyhow::Result<()>,
) -> anyhow::Result<(T, bool)> {
    if let Some(mut socket) = cached {
        if authenticate(&mut socket).is_ok() {
            return Ok((socket, true));
        }
    }
    let mut socket = open()?;
    authenticate(&mut socket)?;
    Ok((socket, false))
}

#[test]
fn authenticate_before_use_and_reopen_on_stale_auth_write() {
    let warm = connect(
        Some(1),
        || unreachable!(),
        |peer| {
            *peer += 1;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(warm, (2, true));
    let fresh = connect(
        Some(1),
        || Ok(2),
        |peer| {
            anyhow::ensure!(*peer != 1, "closed");
            *peer += 1;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fresh, (3, false));
    assert!(connect(None, || Ok(1), |_| anyhow::bail!("closed")).is_err());
}
