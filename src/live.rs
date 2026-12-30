mod pool;
use crate::{chat::Message, guest, printable};
use anyhow::{bail, ensure, Result};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};
use tungstenite::{client_tls, stream::MaybeTlsStream, Message as Frame};
use uuid::Uuid;

thread_local! {
 static LAST:RefCell<Option<(Message,crate::viewer::Resume)>>=const{RefCell::new(None)};
 static CHAT:RefCell<String>=RefCell::new(Uuid::new_v4().to_string());
}
pub fn conversation(id: &str) {
    CHAT.with(|c| {
        *c.borrow_mut() = if id.is_empty() {
            Uuid::new_v4().to_string()
        } else {
            id.into()
        }
    });
}
pub fn remember((reply, resume): (Option<Message>, crate::viewer::Resume)) -> Option<String> {
    LAST.with(|last| {
        *last.borrow_mut() = reply.map(|m| (m, resume));
        last.borrow().as_ref().map(|(m, _)| m.content.clone())
    })
}
pub fn finish(text: String) -> (Message, crate::viewer::Resume) {
    LAST.take()
        .filter(|(m, _)| m.content == text)
        .unwrap_or_else(|| {
            (
                Message::new("assistant", text),
                crate::viewer::Resume::Fresh,
            )
        })
}
pub fn chat_id() -> String {
    CHAT.with(|c| c.borrow().clone())
}
pub fn request(
    id: String,
    messages: Value,
    scene: bool,
    stream: &guest::Stream,
) -> Result<Option<Message>> {
    for attempt in 0..=1 {
        let mut fence = ReplayFence::default();
        ensure!(!crate::interrupt::cancelled(), "Cancelled");
        let response = exchange(
            id.clone(),
            &messages,
            scene,
            stream,
            attempt == 0,
            None,
            &mut fence,
        );
        let Err(error) = &response else {
            return response;
        };
        if fence.blocked {
            // Preserve the cause, but never let a continuation failure restart
            // the original request via either WebSocket or HTTP fallback.
            return response.map_err(|e| Interrupted(printable(&e.to_string())).into());
        }
        let reason = error.to_string();
        let unavailable = matches!(error.downcast_ref::<tungstenite::Error>(),Some(tungstenite::Error::Http(res)) if res.status().is_server_error());
        let limited = reason.contains("one-minute chat limit") && reason.contains("not sent");
        let safe_disconnect = error.is::<EarlyClose>() || refused_before_start(&reason);
        // Only retry failures known to precede output or side effects.
        if attempt == 1
            || crate::interrupt::cancelled()
            || !(unavailable || limited || safe_disconnect)
        {
            return response;
        }
        if limited && crate::headless::active() {
            return response;
        }
        let delay = if limited { 61 } else { 1 };
        stream.send(format!("\0Retrying in {delay}s"))?;
        for _ in 0..delay * 4 {
            ensure!(!crate::interrupt::cancelled(), "Cancelled");
            std::thread::sleep(Duration::from_millis(250));
            stream.send(String::new())?;
        }
    }
    unreachable!()
}
#[derive(Debug)]
pub(crate) struct Interrupted(String);
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} Automatic replay stopped. Check progress before using recover.",
            self.0
        )
    }
}
impl std::error::Error for Interrupted {}

#[derive(Default)]
struct ReplayFence {
    blocked: bool,
    started: bool,
}
impl ReplayFence {
    fn observe(&mut self, kind: &str, delta: &str) -> bool {
        self.started |= kind == "prompt_started";
        let effect = matches!(kind, "prompt_tool" | "prompt_scene" | "prompt_browser");
        self.blocked |= effect || (kind == "prompt_delta" && !delta.is_empty());
        effect
    }
}
// Only retry explicit pre-dispatch refusals. An ambiguous failure may
// originate after a mutation, even when no text has reached the client.
fn refused_before_start(reason: &str) -> bool {
    matches!(
        reason,
        "The AI tool service disconnected before this request started."
            | "No model client is connected."
            | "The model queue is full. This request did not start."
            | "All operation slots are busy. This request did not start."
    )
}
fn unavailable(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    [
        "model unavailable",
        "model is unavailable",
        "provider unavailable",
        "no available model",
        "model offline",
        "model overloaded",
        "no available client",
        "service unavailable",
    ]
    .iter()
    .any(|p| s.contains(p))
}
#[derive(Debug)]
struct EarlyClose;
impl std::fmt::Display for EarlyClose {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Connection lost. Try again.")
    }
}
impl std::error::Error for EarlyClose {}
fn recoverable_close(code: tungstenite::protocol::frame::coding::CloseCode) -> bool {
    use tungstenite::protocol::frame::coding::CloseCode::*;
    matches!(code, Normal | Away | Error | Restart | Again)
}
#[test]
fn restart_scope() {
    use tungstenite::protocol::frame::coding::CloseCode::*;
    for code in [Restart, Again, Away] {
        assert!(recoverable_close(code))
    }
    for code in [Policy, Protocol, Unsupported] {
        assert!(!recoverable_close(code))
    }
    assert!(refused_before_start(
        "The AI tool service disconnected before this request started."
    ));
    assert!(!refused_before_start(
        "The service did not confirm whether the operation finished."
    ));
}
#[test]
fn replay_fence_survives_nested_failures() {
    for kind in [
        "prompt_tool",
        "prompt_scene",
        "prompt_browser",
        "prompt_delta",
    ] {
        let mut fence = ReplayFence::default();
        assert!(!fence.observe("prompt_started", ""));
        assert!(fence.started);
        assert!(!fence.blocked);
        assert_eq!(fence.observe(kind, "partial"), kind != "prompt_delta");
        fence.observe("prompt_error", "");
        assert!(fence.blocked);
    }
}
fn can_retry_close(content: &str, effects: bool) -> bool {
    content.is_empty() && !effects
}
#[test]
fn failover_scope() {
    assert!(unavailable("Model unavailable. Try again shortly."));
    assert!(!unavailable("Invalid session"));
    assert!(!unavailable("Quota exceeded"));
}
#[test]
fn health_request_is_not_local_recall() {
    let h = serde_json::json!([{"role":"user","content":"hei"},{"role":"assistant","content":"Hei!"},{"role":"user","content":"hvordan går det med inspur"}]);
    assert!(!direct_inference(&h));
}
#[test]
fn only_clean_live_disconnects_are_retried() {
    assert!(can_retry_close("", false));
    assert!(!can_retry_close("", true));
    assert!(!can_retry_close("{", false));
    assert!(!anyhow::anyhow!("Connection lost. Try again.").is::<EarlyClose>());
}
fn continuation(messages: &mut Value, prefix: &str, visible: Option<bool>, effects: bool) -> bool {
    if visible != Some(true) || effects || prefix.trim().is_empty() || prefix.len() > 64000 {
        return false;
    }
    let Some(items) = messages.as_array_mut() else {
        return false;
    };
    items.push(json!({"role":"assistant","content":prefix}));
    items.push(json!({"role":"user","content":"Continue the interrupted answer exactly where it stopped. Only send remaining text. Do not repeat prior text, call tools or take any action."}));
    true
}
#[derive(Clone, Copy)]
struct InferenceRoute<'a> {
    worker: &'a str,
    explicit: bool,
    advanced: bool,
}
fn prompt_frame(
    messages: &Value,
    id: &str,
    turn: &str,
    scene: bool,
    local: bool,
    recovery: bool,
    route: InferenceRoute<'_>,
) -> Result<String> {
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Prompt<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        scene3d: bool,
        messages: &'a Value,
        conversation_id: &'a str,
        assistant_message_id: &'a str,
        priority: &'static str,
        temperature: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        local_actions: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recover_response: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_name: Option<&'a str>,
        inference_tier: &'static str,
        explicit_client: bool,
    }
    Ok(serde_json::to_string(&Prompt {
        kind: "prompt_request",
        scene3d: scene,
        messages,
        conversation_id: id,
        assistant_message_id: turn,
        priority: "normal",
        temperature: 0.25,
        local_actions: local.then_some(true),
        recover_response: recovery.then_some(true),
        client_name: (!route.worker.is_empty()).then_some(route.worker),
        inference_tier: if route.advanced { "advanced" } else { "auto" },
        explicit_client: route.explicit && !route.worker.is_empty(),
    })?)
}
#[test]
fn wire_fields() {
    let h = json!([{"role":"user","content":"u see the inspur server"}]);
    let frame = |local, name| {
        serde_json::from_str::<Value>(
            &prompt_frame(
                &h,
                "chat",
                "turn",
                false,
                local,
                false,
                InferenceRoute {
                    worker: name,
                    explicit: false,
                    advanced: false,
                },
            )
            .unwrap(),
        )
        .unwrap()
    };
    let regular = frame(false, "");
    assert!(regular.get("localActions").is_none() && regular.get("clientName").is_none());
    assert!(regular.get("recoverResponse").is_none());
    let recovery: Value = serde_json::from_str(
        &prompt_frame(
            &h,
            "chat",
            "turn",
            false,
            true,
            true,
            InferenceRoute {
                worker: "target",
                explicit: true,
                advanced: true,
            },
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(recovery["recoverResponse"], true);
    assert_eq!(recovery["inferenceTier"], "advanced");
    assert_eq!(recovery["explicitClient"], true);
    assert_eq!(regular["inferenceTier"], "auto");
    assert_eq!(regular["explicitClient"], false);
    let terminal = frame(crate::intent::local(&h), "target");
    assert_eq!(terminal["messages"], h);
    assert_eq!(terminal["localActions"], true);
    assert_eq!(terminal["assistantMessageId"], "turn");
    assert_eq!(terminal["clientName"], "target");
}
fn direct_inference(messages: &Value) -> bool {
    crate::intent::local(messages)
        || (crate::headless::active() && std::env::var("HANASAND_COMPACT").as_deref() == Ok("1"))
}
fn request_can_recover(messages: &Value) -> bool {
    messages.as_array().and_then(|m| m.last()).is_some_and(|m| {
        m["role"] == "user"
            && m["content"].as_str().is_some_and(|s| {
                !s.trim().is_empty() && !s.starts_with("Local result") && !crate::intent::public(s)
            })
    }) && !direct_inference(messages)
}
#[test]
fn source_recovery_only_for_misclassified_turns() {
    let request = |text| json!([{"role":"user","content":text}]);
    assert!(request_can_recover(&request(
        "can you help me with my workspace?"
    )));
    for text in [
        "u see the inspur server",
        "search the web for it",
        "Local result: something",
        "https://example.org",
        "",
    ] {
        assert!(!request_can_recover(&request(text)))
    }
    assert!(!request_can_recover(
        &json!([{"role":"assistant","content":"Yes"}])
    ));
}
#[derive(Debug)]
pub(crate) struct TerminalFallback;
impl std::fmt::Display for TerminalFallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::intent::SOURCE_HELP)
    }
}
impl std::error::Error for TerminalFallback {}
enum Route {
    Local,
    Retry(String),
    Resume(String),
}
fn exchange(
    id: String,
    messages: &Value,
    scene: bool,
    stream: &guest::Stream,
    reconnect: bool,
    alternate: Option<Route>,
    fence: &mut ReplayFence,
) -> Result<Option<Message>> {
    let mut effects = scene;
    let anonymous = guest::active();
    let url = if anonymous {
        "wss://api.hanasand.com/api/client/ws/gpt?guest=1&cli=1"
    } else {
        "wss://api.hanasand.com/api/client/ws/gpt"
    };
    let device = anonymous.then(guest::device_id);
    let proof = anonymous.then(guest::Proof::current).transpose()?;
    let identity = (!anonymous).then(crate::auth::socket_auth).transpose()?;
    let auth = identity.as_ref().map(Value::to_string);
    let scope = auth
        .as_deref()
        .filter(|_| !scene && reconnect && alternate.is_none() && !id.is_empty())
        .map(|a| pool::Scope::new(&id, a));
    let fresh = || -> Result<pool::Socket> {
        stream.send(String::new())?;
        let mut ws = connect_retry(
            || {
                use std::net::{TcpStream, ToSocketAddrs};
                let mut addresses: Vec<_> = ("api.hanasand.com", 443).to_socket_addrs()?.collect();
                addresses.sort_by_key(|addr| addr.is_ipv6());
                let tcp = addresses
                    .into_iter()
                    .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(3)).ok())
                    .ok_or_else(|| anyhow::anyhow!("Could not reach the AI service"))?;
                tcp.set_nodelay(true)?;
                tcp.set_read_timeout(Some(Duration::from_secs(10)))?;
                tcp.set_write_timeout(Some(Duration::from_secs(10)))?;
                use tungstenite::client::IntoClientRequest;
                let mut request = url.into_client_request()?;
                if let Some(id) = &device {
                    request
                        .headers_mut()
                        .insert("x-hanasand-device", id.parse()?);
                }
                if let Some(key) = proof {
                    request
                        .headers_mut()
                        .insert("x-hanasand-guest-key", key.public().parse()?);
                }
                let (ws, _) = client_tls(request, tcp).map_err(|e| match e {
                    tungstenite::HandshakeError::Failure(e) => anyhow::Error::new(e),
                    _ => anyhow::anyhow!("WebSocket handshake interrupted"),
                })?;
                Ok(ws)
            },
            || stream.send(String::new()),
        )?;
        let socket = match ws.get_mut() {
            MaybeTlsStream::Rustls(t) => t.get_mut(),
            MaybeTlsStream::Plain(t) => t,
            _ => bail!("Unsupported connection"),
        };
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        Ok(ws)
    };
    // Authenticate again even on a warm transport. No prompt leaves the
    // client before a new auth_ok. Only the auth write can fall back here.
    let (mut ws, reused) = pool::connect(scope.as_ref().and_then(pool::take), fresh, |ws| {
        stream.send(String::new())?;
        if let Some(a) = &auth {
            ws.send(Frame::text(a.clone()))?;
        }
        Ok(())
    })?;
    let turn = Uuid::new_v4().to_string();
    let mut sent = false;
    let retry = alternate.is_none() && reconnect;
    let preferred = if let Some(Route::Resume(model)) = &alternate {
        model.clone()
    } else if alternate.is_some() {
        String::new()
    } else {
        std::env::var("HANASAND_MODEL")
            .ok()
            .filter(|model| {
                crate::headless::active() && !scene && !model.trim().is_empty() && model != "auto"
            })
            .unwrap_or_else(crate::usage::selected)
    };
    let estimate = crate::usage::estimate(messages);
    let complex = crate::usage::complex(messages, estimate);
    let explicit = !preferred.is_empty() && preferred != "auto" && alternate.is_none();
    let slot = crate::usage::reserve(
        preferred,
        match &alternate {
            Some(Route::Retry(model)) => Some(model.as_str()),
            _ => None,
        },
        complex,
        &id,
    );
    let chosen = slot.0.clone();

    let mut output = Message::new("assistant", String::new());
    let mut prepared_read = None;
    let mut visible = None;
    let mut last = Instant::now();
    let mut first_token = None;
    let mut first_delta = None;
    let mut progress = std::collections::BTreeMap::new();
    loop {
        stream.send(String::new())?;
        if !sent && last.elapsed() >= Duration::from_secs(12) {
            return Err(EarlyClose.into());
        }
        ensure!(
            last.elapsed() < Duration::from_secs(240),
            "Model connection timed out"
        );
        if first_token.is_some_and(|start: Instant| start.elapsed() >= Duration::from_secs(90))
            && output.content.is_empty()
            && !effects
            && !scene
        {
            let _ = ws.close(None);
            bail!("No model output after 90s. Check service capacity before retrying.");
        }
        let data = match ws.read() {
            Ok(Frame::Text(data)) => data,
            Ok(Frame::Close(Some(close))) if !recoverable_close(close.code) => {
                bail!("Service closed the connection ({}).", u16::from(close.code))
            }
            Ok(Frame::Close(_))
            | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                break
            }
            Ok(_) => continue,
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::UnexpectedEof
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                ) =>
            {
                break
            }
            Err(tungstenite::Error::Protocol(
                tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
            )) => break,
            Err(e) => return Err(e.into()),
        };
        let e: Value = serde_json::from_str(&data)?;
        let kind = e["type"].as_str().unwrap_or("");
        if matches!(kind, "snapshot" | "update") {
            crate::usage::discover(&e);
        }
        if kind == "auth_error" {
            if e["error"]
                .as_str()
                .is_some_and(|s| s.contains("identity service could not verify"))
            {
                bail!("Sign-in service unavailable. Try again shortly.");
            }
            return Ok(None);
        }
        if !sent {
            if (anonymous && kind == "guest_ready" && matches!(e["tps"].as_u64(), Some(15 | 30)))
                || (!anonymous && kind == "auth_ok")
            {
                stream.send(String::new())?;
                crate::latency::mark("ready");
                let local = !anonymous
                    && !scene
                    && (matches!(alternate, Some(Route::Local | Route::Resume(_)))
                        || direct_inference(messages));
                // Request the server's read-only recovery mode even if a
                // dedicated local inference worker is unavailable.
                let body = prompt_frame(
                    messages,
                    &id,
                    &turn,
                    scene,
                    local,
                    matches!(alternate, Some(Route::Resume(_))),
                    InferenceRoute {
                        worker: &chosen,
                        explicit,
                        advanced: crate::usage::needs_reasoning(messages, estimate),
                    },
                )?;
                let frame = if let Some(key) = proof {
                    key.envelope(
                        e["session"].as_str().ok_or_else(|| {
                            anyhow::anyhow!("Guest session unavailable. Try again shortly.")
                        })?,
                        &body,
                    )?
                } else {
                    body
                };
                ensure!(!crate::interrupt::cancelled(), "Cancelled");
                if let Some(expected) = &identity {
                    ensure!(
                        crate::auth::socket_auth()? == *expected,
                        "Session changed. Retry."
                    );
                }
                if let Err(e) = ws.send(Frame::text(frame)) {
                    fence.blocked |= reused;
                    return Err(e.into());
                }
                // A warm connection can disappear after an ambiguous send.
                // Do not retry that turn merely because no output arrived.
                fence.started |= reused;
                crate::latency::mark("sent");
                sent = true;
                first_token = Some(Instant::now());
                last = Instant::now();
            }
            continue;
        }
        if e["conversationId"] != id || e["assistantMessageId"] != turn {
            continue;
        }
        last = Instant::now();
        crate::latency::mark("event");
        effects |= fence.observe(kind, e["delta"].as_str().unwrap_or_default());
        match kind {
            "prompt_error"
                if retry
                    && !explicit
                    && !effects
                    && output.content.is_empty()
                    && unavailable(e["error"].as_str().unwrap_or_default())
                    && !crate::interrupt::cancelled() =>
            {
                let failed = e["clientName"].as_str().unwrap_or(&chosen);
                let next = Route::Retry(failed.to_owned());
                let _ = ws.close(None);
                stream.send(String::new())?;
                return exchange(id, messages, scene, stream, false, Some(next), fence);
            }
            "prompt_error" | "prompt_complete"
                if (if kind == "prompt_error" {
                    &e["error"]
                } else {
                    &e["content"]
                })
                .as_str()
                .is_some_and(|s| s.trim() == crate::intent::NO_SOURCE) =>
            {
                if retry
                    && !effects
                    && !anonymous
                    && output.content.is_empty()
                    && !crate::interrupt::cancelled()
                    && request_can_recover(messages)
                {
                    let _ = ws.close(None);
                    return exchange(
                        id,
                        messages,
                        false,
                        stream,
                        false,
                        Some(Route::Local),
                        fence,
                    );
                }
                if retry
                    && !effects
                    && output.content.is_empty()
                    && !crate::interrupt::cancelled()
                    && crate::intent::local(messages)
                {
                    let _ = ws.close(None);
                    return Err(TerminalFallback.into());
                }
                bail!("{}", crate::intent::source_error(messages))
            }
            "prompt_error" => bail!(
                "{}",
                printable(e["error"].as_str().unwrap_or("Model error"))
            ),
            "prompt_scene"
                if e["artifact"]["kind"] == "visualization"
                    && e["artifact"]["data"]["version"] == 1 =>
            {
                stream.draft(
                    e["artifact"]["data"].clone(),
                    e["attempt"].as_u64().unwrap_or(1),
                )?;
            }
            "prompt_tool" => {
                if e["toolExecutionStarted"] == true {
                    crate::latency::mark("remote_start_received");
                }
                let label = e["toolProgressLabel"]
                    .as_str()
                    .or(e["toolId"].as_str())
                    .unwrap_or("Tool");
                let state = e["toolState"].as_str().unwrap_or("running");
                let inventory = label.starts_with("inventory-");
                let label = match label {
                    "inventory-vms" => "List virtual machines",
                    "inventory-hosts" => "List hosts",
                    "inventory-both" => "List hosts and virtual machines",
                    "forgejo-repositories" => "List repositories",
                    name if name.starts_with("hanasand_host_tool_") => "Host tool",
                    name if name.starts_with("hanasand_vm_tool_") => "VM tool",
                    other => other,
                };
                let name = e["toolTargetName"].as_str().unwrap_or("");
                let line = format!("◇ {label} {name} · {state}");
                let id = e["toolId"].as_str().unwrap_or("");
                if !(inventory && state == "completed") && new_progress(&mut progress, id, &line) {
                    if inventory {
                        stream.send(format!("\0{label}…"))?;
                    } else {
                        stream.send(format!("\0{line}\n"))?;
                    }
                }
                if let Some(rows) = e["toolTargets"].as_array() {
                    let all = output
                        .targets
                        .get_or_insert(json!([]))
                        .as_array_mut()
                        .unwrap();
                    for row in rows {
                        if let Some(old) = all
                            .iter_mut()
                            .find(|x| x["id"] == row["id"] && x["type"] == row["type"])
                        {
                            *old = row.clone()
                        } else if all.len() < 2000 {
                            all.push(row.clone())
                        }
                    }
                }
            }
            "prompt_delta" => {
                let delta = e["delta"].as_str().unwrap_or("");
                if first_delta.is_none() && !delta.trim().is_empty() {
                    crate::latency::mark("content");
                    first_delta = first_token.map(|sent| sent.elapsed());
                }
                output.content.push_str(delta);
                ensure!(output.content.len() <= 1048576, "Reply too large");
                if !effects && prepared_read.is_none() && delta.trim_end().ends_with('}') {
                    prepared_read = crate::calls::PreparedRead::prepare(&output.content);
                    if prepared_read.is_some() {
                        crate::latency::mark("decision");
                    }
                }
                if visible.is_none() && !output.content.trim().is_empty() {
                    let start = output.content.trim_start();
                    if ["```json", "```\n{", "<tool_call>"]
                        .iter()
                        .any(|prefix| prefix.starts_with(start))
                    {
                        continue;
                    }
                    visible = Some(
                        !start.starts_with('{')
                            && !start.starts_with("```json")
                            && !start.starts_with("```\n{")
                            && !start.starts_with("<tool_call>"),
                    );
                    if visible == Some(true) {
                        stream.send(output.content.clone())?;
                    }
                } else if visible == Some(true) {
                    stream.send(delta.into())?;
                }
            }
            "prompt_complete" => {
                crate::latency::mark("complete");
                stream.usage(&e);
                stream.meta(
                    e["metrics"]["servedModel"]
                        .as_str()
                        .or_else(|| e["modelName"].as_str())
                        .or(e["model"].as_str())
                        .or(e["clientName"].as_str())
                        .unwrap_or(&chosen),
                    e["reasoningSummary"].as_str().unwrap_or(""),
                );
                output.preview = e["artifacts"]
                    .as_array()
                    .and_then(|items| {
                        items
                            .iter()
                            .find(|a| {
                                a["kind"] == "visualization"
                                    && a["data"]["sections"].as_array().is_some_and(|parts| {
                                        parts.iter().any(|p| p["type"] == "scene3d")
                                    })
                            })
                            .or_else(|| items.iter().find(|a| a["kind"] == "visualization"))
                    })
                    .map(|a| a["data"].clone());
                if let Some(text) = e["content"].as_str().filter(|s| !s.is_empty()) {
                    if visible == Some(true) && output.content != text {
                        if let Some(rest) = text.strip_prefix(&output.content) {
                            stream.send(rest.into())?;
                        } else if text.trim() != output.content.trim() {
                            stream.send(format!("\n{text}"))?;
                        }
                    }
                    output.content = text.into();
                }
                if output.content.trim().is_empty() && output.preview.is_some() {
                    output.content = "3D / visualization preview".into();
                }
                ensure!(
                    !output.content.trim().is_empty(),
                    "The model returned no answer."
                );
                if let Some(start) = first_token {
                    crate::usage::observe(
                        e["clientName"].as_str().unwrap_or(&chosen),
                        complex,
                        crate::usage::routing_cost(complex, first_delta, start.elapsed()),
                    );
                }
                if !effects && output.preview.is_none() {
                    output.prepared_read = prepared_read.map(Box::new);
                }
                crate::usage::record(&e, &chosen, estimate, &output.content);
                if let Some(scope) = scope.filter(|_| !crate::interrupt::cancelled()) {
                    pool::park(scope, ws);
                } else {
                    let _ = ws.close(None);
                }
                return Ok(Some(output));
            }
            _ => {}
        }
    }
    ensure!(
        reconnect && !crate::interrupt::cancelled(),
        "Disconnected · recover"
    );
    if can_retry_close(&output.content, effects) && !fence.started {
        return Err(EarlyClose.into());
    }
    let mut messages = messages.clone();
    ensure!(
        continuation(&mut messages, &output.content, visible, effects),
        "Disconnected · recover"
    );
    stream.send("\0Reconnecting".into())?;
    let Some(next) = exchange(
        id,
        &messages,
        false,
        stream,
        false,
        Some(Route::Resume(chosen)),
        fence,
    )?
    else {
        bail!("Disconnected · recover")
    };
    ensure!(
        next.preview.is_none()
            && next.targets.is_none()
            && output.content.len() + next.content.len() <= 1048576,
        "Interrupted · recover"
    );
    output.content.push_str(&next.content);
    Ok(Some(output))
}
#[test]
fn only_resume_visible_text() {
    let mut m = json!([]);
    assert!(!continuation(&mut m, "partial", Some(true), true));
    assert!(!continuation(&mut m, "{", Some(false), false));
    assert!(continuation(&mut m, "partial", Some(true), false));
    assert_eq!(m[0]["content"], "partial");
    assert_eq!(m.as_array().unwrap().len(), 2)
}

fn connect_retry<T>(
    mut open: impl FnMut() -> Result<T>,
    mut check: impl FnMut() -> Result<()>,
) -> Result<T> {
    for delay in [250, 750] {
        match open() {
            Ok(v) => return Ok(v),
            Err(e)
                if e.is::<std::io::Error>()
                    || matches!(
                        e.downcast_ref::<tungstenite::Error>(),
                        Some(tungstenite::Error::Io(_))
                    )
                    || e.to_string() == "Could not reach the AI service" => {}
            Err(e) => return Err(e),
        }
        for _ in 0..delay / 50 {
            check()?;
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    check()?;
    open()
}
#[test]
fn retry_stops_on_cancel_or_auth() {
    let mut tries = 0;
    let r: Result<()> = connect_retry(
        || {
            tries += 1;
            Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into())
        },
        || bail!("cancel"),
    );
    assert!(r.is_err());
    assert_eq!(tries, 1);
    let r: Result<()> = connect_retry(
        || {
            tries += 1;
            bail!("auth")
        },
        || Ok(()),
    );
    assert!(r.is_err());
    assert_eq!(tries, 2);
}

// Parallel reads may interleave identical labels. Deduplicate per call without
// retaining an unbounded progress log for a long session.
fn new_progress(
    seen: &mut std::collections::BTreeMap<String, String>,
    id: &str,
    line: &str,
) -> bool {
    if seen.get(id).is_some_and(|last| last == line) {
        return false;
    }
    if id.len() <= 256 && line.len() <= 1024 && (seen.len() < 128 || seen.contains_key(id)) {
        seen.insert(id.to_owned(), line.to_owned());
    }
    true
}
#[test]
fn parallel_tool_receipts_are_independent() {
    let mut seen = std::collections::BTreeMap::new();
    assert!(new_progress(&mut seen, "a", "running"));
    assert!(new_progress(&mut seen, "b", "running"));
    assert!(!new_progress(&mut seen, "a", "running"));
    assert!(new_progress(&mut seen, "a", "completed"));
    assert!(new_progress(&mut seen, "b", "failed"));
    assert!(!new_progress(&mut seen, "a", "completed"));
}
