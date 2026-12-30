use anyhow::{ensure, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{LazyLock, Mutex},
};
#[derive(Default)]
struct Stats {
    requests: usize,
    measured: usize,
    rates: Vec<f64>,
    input: u64,
    output: u64,
    estimated: bool,
    amount: f64,
    priced: usize,
    calculated: bool,
}
#[derive(Default)]
struct Session {
    selected: String,
    busy: BTreeMap<String, usize>,
    availability: BTreeMap<String, (u64, std::time::Instant)>,
    cooldown: BTreeMap<String, std::time::Instant>,
    models: BTreeSet<String>,
    rows: BTreeMap<String, Stats>,
    rates: BTreeMap<String, (f64, f64)>,
    warm: [Option<(String, std::time::Instant)>; 2],
    latency: BTreeMap<String, [Option<u64>; 2]>,
}
static SESSION: LazyLock<Mutex<Session>> = LazyLock::new(|| Mutex::new(Session::default()));
fn name(v: &Value) -> Option<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128 && !s.chars().any(char::is_control))
}
pub fn discover(event: &Value) {
    let mut state = SESSION.lock().unwrap();
    for item in event["clients"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(std::iter::once(&event["client"]))
    {
        if let Some(s) = name(&item["name"]) {
            state.models.insert(s.into());
            if let Some(free) = item["availableRequests"].as_u64() {
                state
                    .availability
                    .insert(s.into(), (free, std::time::Instant::now()));
            }
        }
    }
}
// Bound only inference. A worker waiting for a peer must never own a permit.
static WORKERS: Mutex<usize> = Mutex::new(0);
static READY: std::sync::Condvar = std::sync::Condvar::new();
fn free_slots(state: &Session, model: &str) -> Option<u64> {
    state
        .availability
        .get(model)
        .filter(|(_, seen)| seen.elapsed().as_secs() < 5)
        .map(|(free, _)| *free)
}
#[test]
fn prefer_live_capacity() {
    let mut s = Session::default();
    s.models.extend(["a".into(), "b".into()]);
    s.availability
        .insert("a".into(), (0, std::time::Instant::now()));
    assert_eq!(choose(&s, "auto".into(), false), "b");
    assert_eq!(capacity(&s), 2);
    assert_eq!(choose(&s, "a".into(), false), "a");
    s.availability.get_mut("a").unwrap().1 -= std::time::Duration::from_secs(7);
    assert_eq!(capacity(&s), 4);
}
fn capacity(state: &Session) -> usize {
    let available = state
        .models
        .iter()
        .filter(|m| {
            state
                .cooldown
                .get(*m)
                .is_none_or(|t| t.elapsed().as_secs() >= 30)
        })
        .map(|model| {
            let slow = state.latency.get(model).is_some_and(|v| {
                v[0].is_some_and(|ms| ms >= 2000) || v[1].is_some_and(|ms| ms > 30000)
            });
            let limit = if slow { 1usize } else { 2 };
            free_slots(state, model).map_or(limit, |n| limit.min(n as usize))
        })
        .sum::<usize>();
    if state.models.is_empty() {
        2
    } else {
        available.clamp(1, 8)
    }
}
pub(crate) fn worker_capacity() -> usize {
    capacity(&SESSION.lock().unwrap())
}
pub fn worker_request<T>(ask: impl FnOnce() -> Result<T>) -> Result<T> {
    struct Permit;
    impl Drop for Permit {
        fn drop(&mut self) {
            *WORKERS.lock().unwrap() -= 1;
            READY.notify_one();
        }
    }
    let mut active = WORKERS.lock().unwrap();
    while *active >= worker_capacity() {
        ensure!(!crate::interrupt::cancelled(), "Cancelled");
        active = READY
            .wait_timeout(active, std::time::Duration::from_millis(200))
            .unwrap()
            .0;
    }
    *active += 1;
    drop(active);
    let _permit = Permit;
    ask()
}
#[test]
fn pressure() {
    let mut s = Session::default();
    s.models.extend(["a".into(), "b".into()]);
    assert_eq!(capacity(&s), 4);
    s.latency.insert("a".into(), [Some(2000), None]);
    assert_eq!(capacity(&s), 3);
    for k in ["a", "b"] {
        s.cooldown.insert(k.into(), std::time::Instant::now());
    }
    assert_eq!(capacity(&s), 1);
}
// Pending work is weighted by estimated prompt processing cost. A long
// task occupies the equivalent of two short turns until its guard drops.
pub struct Slot(pub String, usize);
fn weight(complex: bool) -> usize {
    1 + usize::from(complex)
}
#[test]
fn prefer_the_lighter_queue() {
    let mut state = Session::default();
    state.models.extend(["a".into(), "b".into()]);
    state.busy.insert("a".into(), weight(true));
    state.busy.insert("b".into(), weight(false));
    state.latency.insert("a".into(), [Some(50), None]);
    state.latency.insert("b".into(), [Some(400), None]);
    assert_eq!(choose(&state, "auto".into(), false), "b");
    assert_eq!(choose(&state, "a".into(), false), "a");
}
impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut state) = SESSION.lock() {
            if let Some(n) = state.busy.get_mut(&self.0) {
                *n = n.saturating_sub(self.1);
            }
        }
    }
}
pub fn reserve(preferred: String, failed: Option<&str>, complex: bool, conversation: &str) -> Slot {
    let mut state = SESSION.lock().unwrap();
    if let Some(model) = failed.filter(|s| !s.is_empty()) {
        state
            .cooldown
            .insert(model.into(), std::time::Instant::now());
    }
    let model = select_peer(&state, preferred, complex, conversation);
    let cost = weight(complex);
    *state.busy.entry(model.clone()).or_default() += cost;
    Slot(model, cost)
}
// A repeated question following a reply or a repeated broken proposal merits
// a stronger model. Do not replay a tool, or promote quoted assistant text.
fn unresolved(messages: &Value) -> bool {
    let Some(turns) = messages.as_array() else {
        return false;
    };
    let [.., previous, reply, current] = turns.as_slice() else {
        return false;
    };
    if previous["role"] != "user" || reply["role"] != "assistant" || current["role"] != "user" {
        return false;
    }
    let (Some(first), Some(last), Some(answer)) = (
        previous["content"].as_str(),
        current["content"].as_str(),
        reply["content"].as_str(),
    ) else {
        return false;
    };
    if answer.trim().is_empty()
        || last.len() > 2048
        || first.len() > 2048
        || first.starts_with("Local result")
    {
        return false;
    }
    let normalize = |s: &str| {
        s.trim()
            .trim_end_matches(['?', '!', '.'])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let words = last.split_whitespace().count();
    (words >= 3
        || (words == 2 && (first.trim_end().ends_with('?') || last.trim_end().ends_with('?'))))
        && normalize(first) == normalize(last)
}
#[test]
fn repeat_after_reply_promotes_reasoning_only() {
    let m = |question: &str| serde_json::json!([{"role":"user","content":"Hva betyr dette?"},{"role":"assistant","content":"Uklart."},{"role":"user","content":question}]);
    assert!(needs_reasoning(&m("hva betyr dette"), 34));
    assert!(unresolved(&m("Hva  betyr\ndette?!")));
    assert!(!unresolved(&m("ja")));
    assert!(!unresolved(&m("Hva betyr det andre?")));
    assert_eq!(reasoning_budget(&m("Hva betyr dette?"), 32), 2048);
}
pub fn reasoning_budget(messages: &Value, input: u64) -> u64 {
    let Some(text) = messages
        .as_array()
        .and_then(|a| a.last())
        .and_then(|m| m["content"].as_str())
    else {
        return 2048;
    };
    if unresolved(messages)
        || crate::intent::deep_request(text)
        || text.contains("```")
        || text.len() > 1600
    {
        return 2048;
    }
    if input >= 4096 || text.len() > 420 {
        return 768;
    }
    if text.starts_with("Local result") && !crate::chat::diagnostics(text).is_empty() {
        return 512;
    }
    0
}
#[test]
fn bounded_reasoning() {
    let m = |s: &str| serde_json::json!([{"role":"user","content":s}]);
    assert_eq!(reasoning_budget(&m("hello"), 20), 0);
    assert_eq!(reasoning_budget(&m("explain this"), 5000), 768);
    assert_eq!(reasoning_budget(&m("debug a race condition"), 100), 2048);
}
pub fn needs_reasoning(messages: &Value, input: u64) -> bool {
    if unresolved(messages) {
        return true;
    }
    if !complex(messages, input) {
        return false;
    }
    let Some(turns) = messages.as_array() else {
        return true;
    };
    let Some(receipt) = turns
        .last()
        .and_then(|m| m["content"].as_str())
        .filter(|s| s.starts_with("Local result"))
    else {
        return true;
    };
    input >= 4096
        || receipt.len() > 420
        || receipt.contains("```")
        || !crate::chat::diagnostics(receipt).is_empty()
        || turns
            .iter()
            .rev()
            .find(|m| {
                m["role"] == "user"
                    && m["content"]
                        .as_str()
                        .is_some_and(|s| !s.starts_with("Local result"))
            })
            .and_then(|m| m["content"].as_str())
            .is_none_or(|s| s.len() > 420 || s.contains("```") || crate::intent::deep_request(s))
}
#[test]
fn receipt_budget_tracks_user() {
    let m = serde_json::json!([{"role":"user","content":"list files"},{"role":"user","content":"Local result: ok"}]);
    assert!(!needs_reasoning(&m, 100));
    assert!(needs_reasoning(&m, 5000));
}
// Distilled from verified synthetic work traces. This estimates reservation
// pressure only. Never derive permission, a command or an answer from it.
fn heavy_workload(s: &str) -> bool {
    if s.len() < 48 || !s.is_ascii() {
        return false;
    }
    static COEFFICIENTS: LazyLock<[f64; 11]> = LazyLock::new(|| {
        serde_json::from_str(include_str!("workload.json")).expect("workload coefficients")
    });
    let count = |pattern: &str| s.matches(pattern).count();
    let features = [
        1,
        s.len(),
        s.split_whitespace().count(),
        count("."),
        count(","),
        count("("),
        count("_"),
        count("/"),
        count("\n"),
        s.bytes().filter(u8::is_ascii_digit).count(),
        count(" and "),
    ];
    // logit(0.70) rounded up for conservative escalation
    features
        .into_iter()
        .zip(COEFFICIENTS.iter())
        .map(|(x, w)| x as f64 * w)
        .sum::<f64>()
        >= 0.848
}
#[test]
fn workload_is_advisory() {
    assert!(!heavy_workload("hello"));
    assert!(!heavy_workload(
        "Please explain why leaves change colour during autumn."
    ));
    assert!(heavy_workload(
        "Update src/a.rs, src/b.rs, src/c.rs, tests/a.rs and tests/b.rs and run CI"
    ));
}
pub fn complex(messages: &Value, input: u64) -> bool {
    let latest = messages
        .as_array()
        .and_then(|a| a.last())
        .and_then(|m| m["content"].as_str());
    // Long evidence still needs a larger prefill slot even if the final
    // question is short. Tool-free questions do not need investigation mode.
    if messages
        .as_array()
        .and_then(|m| m.first())
        .is_some_and(|m| {
            m["role"] == "system"
                && m["content"]
                    .as_str()
                    .is_some_and(|s| s.starts_with(crate::dialogue::DIRECT))
        })
    {
        return reasoning_budget(messages, input) > 0;
    }
    input >= 4096
        || latest.is_none_or(|s| {
            crate::intent::deep_request(s)
                || heavy_workload(s)
                || s.len() > 420
                || s.starts_with("Local result")
                || s.contains("```")
        })
}
// Interactive users see streamed output. Batch work depends on completion.
pub fn routing_cost(
    complex: bool,
    first: Option<std::time::Duration>,
    elapsed: std::time::Duration,
) -> std::time::Duration {
    if complex {
        elapsed
    } else {
        first.unwrap_or(elapsed).min(elapsed)
    }
}
#[test]
fn measured_stream_latency() {
    use std::time::Duration;
    let short = Duration::from_millis(100);
    let total = Duration::from_secs(3);
    assert_eq!(routing_cost(false, Some(short), total), short);
    assert_eq!(routing_cost(false, None, total), total);
    assert_eq!(routing_cost(true, Some(short), total), total);
}
fn latency_sample(previous: u64, ms: u64, complex: bool) -> u64 {
    if !complex && (1000..2000).contains(&ms) && previous < 1000 {
        // Favor a healthy peer on the next turn, before a two-second stall.
        (previous + ms * 3) / 4
    } else if !complex && ms >= 2000 && previous < 2000 {
        ms
    } else if !complex && ms < 2000 && previous >= 2000 {
        (previous + ms * 3) / 4
    } else {
        (previous * 3 + ms) / 4
    }
}
#[test]
fn slow_interactive_peer_loses_priority() {
    assert_eq!(latency_sample(200, 1400, false), 1100);
    assert_eq!(latency_sample(200, 1400, true), 500);
    assert_eq!(latency_sample(300, 3000, false), 3000);
    assert!(latency_sample(3000, 300, false) < 2000);
    assert_eq!(latency_sample(300, 3000, true), 975);
}
pub fn observe(client: &str, complex: bool, elapsed: std::time::Duration) {
    let mut state = SESSION.lock().unwrap();
    if !state.models.contains(client) {
        return;
    }
    state.warm[usize::from(complex)] = Some((client.into(), std::time::Instant::now()));
    let slot = &mut state.latency.entry(client.into()).or_default()[usize::from(complex)];
    let ms = elapsed.as_millis().clamp(1, 120000) as u64;
    *slot = Some(slot.map_or(ms, |previous| latency_sample(previous, ms, complex)));
}
#[cfg(test)]
fn choose(state: &Session, preferred: String, complex: bool) -> String {
    select_peer(state, preferred, complex, "")
}
// Rendezvous hashing keeps the same worker on ties across turns and restarts.
// The authoritative KV cache stays in llama.cpp. No private text is persisted.
fn affinity(id: &str, model: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    if id.is_empty() {
        return 0;
    }
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (id, model).hash(&mut hash);
    hash.finish()
}
#[test]
fn affinity_never_overrides_capacity() {
    let mut s = Session::default();
    s.models.extend(["a".into(), "b".into()]);
    let pick = |s: &Session| select_peer(s, String::new(), false, "example");
    let first = pick(&s);
    assert_eq!(first, pick(&s));
    s.busy.insert(first.clone(), 1);
    assert_ne!(pick(&s), first);
}
fn select_peer(state: &Session, preferred: String, complex: bool, conversation: &str) -> String {
    if preferred.is_empty() || preferred == "auto" {
        state
            .models
            .iter()
            .filter(|m| {
                m.as_str() != "auto"
                    && state
                        .cooldown
                        .get(*m)
                        .is_none_or(|t| t.elapsed().as_secs() >= 30)
            })
            .min_by_key(|m| {
                let pending = state.busy.get(*m).copied().unwrap_or(0)
                    + usize::from(free_slots(state, m) == Some(0)) * 8;
                // Try unmeasured peers once, then compare like-sized requests.
                let latency = state
                    .latency
                    .get(*m)
                    .and_then(|v| v[usize::from(complex)])
                    .unwrap_or_default();
                // A recent peer may retain the shared system prefix. Never wait
                // behind another request or override a large latency difference.
                let warm = state.warm[usize::from(complex)]
                    .as_ref()
                    .is_some_and(|(peer, at)| peer == *m && at.elapsed().as_secs() < 30);
                // Bound the cache preference to half of measured latency.
                // A warmed fast peer should not tie an unsampled one.
                let credit = if warm && (complex || latency < 2000) {
                    (latency / 2).min(250)
                } else {
                    0
                };
                (
                    pending,
                    latency.saturating_sub(credit) / 50,
                    affinity(conversation, m),
                )
            })
            .cloned()
            .unwrap_or_default()
    } else {
        preferred
    }
}
#[test]
fn allocation() {
    let mut s = Session::default();
    s.models.extend(["a".into(), "b".into()]);
    s.busy.insert("a".into(), 1);
    assert_eq!(choose(&s, String::new(), false), "b");
    s.cooldown.insert("b".into(), std::time::Instant::now());
    assert_eq!(choose(&s, "auto".into(), false), "a");
    assert_eq!(choose(&s, "b".into(), false), "b");
    s.cooldown.insert("a".into(), std::time::Instant::now());
    assert_eq!(choose(&s, String::new(), false), "");
}
#[test]
fn different_request_costs() {
    let mut s = Session::default();
    s.models.extend(["fast".into(), "deep".into()]);
    s.latency.insert("fast".into(), [Some(200), Some(5000)]);
    s.latency.insert("deep".into(), [Some(900), Some(1200)]);
    assert_eq!(choose(&s, "auto".into(), false), "fast");
    assert_eq!(choose(&s, "auto".into(), true), "deep");
    assert_eq!(choose(&s, "fast".into(), true), "fast");
    s.latency.get_mut("deep").unwrap()[0] = Some(350);
    s.warm[0] = Some(("deep".into(), std::time::Instant::now()));
    assert_eq!(choose(&s, "auto".into(), false), "deep");
    s.busy.insert("deep".into(), 1);
    assert_eq!(choose(&s, "auto".into(), false), "fast");
    assert!(complex(&serde_json::json!([{"content":"hi"}]), 5000));
}
pub fn choices() -> Vec<String> {
    let mut items = vec!["auto".to_string()];
    items.extend(SESSION.lock().unwrap().models.iter().cloned());
    items
}
pub fn restore_model(model: String) {
    SESSION.lock().unwrap().selected = model;
}
pub fn selected() -> String {
    SESSION.lock().unwrap().selected.clone()
}
pub fn decode_rate(event: &Value) -> Option<f64> {
    let m = &event["metrics"];
    if m["generatedTokens"].as_u64()? < 2 {
        return None;
    }
    m["decodeTps"].as_f64().filter(|n| n.is_finite() && *n > 0.)
}
#[test]
fn measured_rate_excludes_single_decisions() {
    let m = |n| serde_json::json!({"metrics":{"generatedTokens":n,"decodeTps":155.5}});
    assert_eq!(decode_rate(&m(1)), None);
    assert_eq!(decode_rate(&m(100)), Some(155.5));
    assert_eq!(decode_rate(&Value::Null), None);
}
fn tokens(v: &Value, key: &str, alt: &str, estimate: u64) -> (u64, bool) {
    for parent in [&v["usage"], v] {
        for k in [key, alt] {
            if let Some(n) = parent[k].as_u64() {
                return (n, false);
            }
        }
    }
    (estimate, true)
}
impl Session {
    fn add(&mut self, event: &Value, chosen: &str, input: u64, answer: &str) {
        let model = name(&event["metrics"]["servedModel"])
            .or_else(|| name(&event["clientName"]))
            .or_else(|| name(&event["modelName"]))
            .or_else(|| name(&event["model"]))
            .unwrap_or(if chosen.is_empty() { "auto" } else { chosen });
        let (i, a) = tokens(event, "inputTokens", "prompt_tokens", input);
        let (o, b) = tokens(
            event,
            "outputTokens",
            "completion_tokens",
            answer.chars().count().div_ceil(4) as u64,
        );
        let row = self.rows.entry(model.into()).or_default();
        row.input = row.input.saturating_add(i);
        row.output = row.output.saturating_add(o);
        row.requests += 1;
        if let Some(speed) = decode_rate(event) {
            row.measured += 1;
            if row.rates.len() < 128 {
                row.rates.push(speed);
            } else {
                row.rates[(row.measured - 1) % 128] = speed;
            }
        }
        row.estimated |= a || b;
        if let Some(cost) = event["usage"]["costUsd"]
            .as_f64()
            .or_else(|| event["costUsd"].as_f64())
            .filter(|n| *n >= 0.0)
        {
            row.amount += cost;
            row.priced += 1;
        } else if let Some((x, y)) = self.rates.get(model).or_else(|| self.rates.get(chosen)) {
            row.amount += (i as f64 * x + o as f64 * y) / 1e6;
            row.priced += 1;
            row.calculated = true;
        }
    }
}
pub fn record(event: &Value, chosen: &str, input: u64, answer: &str) {
    SESSION.lock().unwrap().add(event, chosen, input, answer)
}
pub fn estimate(messages: &Value) -> u64 {
    messages
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let c = &m["content"];
            c.as_str().map(|s| s.chars().count()).unwrap_or_else(|| {
                c.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["text"].as_str())
                    .map(|t| t.chars().count())
                    .sum()
            })
        })
        .sum::<usize>()
        .div_ceil(4) as u64
}
fn speed_summary(stats: &Stats) -> String {
    let mut samples = stats.rates.clone();
    if samples.is_empty() {
        return String::new();
    }
    samples.sort_by(f64::total_cmp);
    let mid = samples.len() / 2;
    let median = (samples[mid] + samples[(samples.len() - 1) / 2]) / 2.;
    format!("  ·  {median:.1} tok/s median ({} measured)", samples.len())
}
#[test]
fn median_excludes_unmeasured_and_singletons() {
    let mut s = Session::default();
    for (tokens, rate) in [(8, 10.), (40, 120.), (1, 900.), (5, 0.)] {
        s.add(&serde_json::json!({"metrics":{"servedModel":"compact","generatedTokens":tokens,"decodeTps":rate}}),"auto",10,"ok");
    }
    assert!(speed_summary(&s.rows["compact"]).contains("65.0 tok/s median (2 measured)"));
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let mut state = SESSION.lock().unwrap();
    if raw == "usage" {
        if state.rows.is_empty() {
            println!("No completed turns.");
        }
        for (model, r) in &state.rows {
            let mark = if r.estimated { "~" } else { "" };
            let price = if r.priced == 0 {
                "—".into()
            } else {
                format!(
                    "{}USD {:.5}{}",
                    if r.calculated { "~" } else { "" },
                    r.amount,
                    if r.priced < r.requests {
                        " partial"
                    } else {
                        ""
                    }
                )
            };
            println!(
                "{model}  {} {}  {mark}{} in  {mark}{} out  {price}{}",
                r.requests,
                if r.requests == 1 { "call" } else { "calls" },
                r.input,
                r.output,
                speed_summary(r)
            );
        }
    } else if raw == "models" {
        println!(
            "{}  ·  selected",
            if state.selected.is_empty() {
                "auto"
            } else {
                &state.selected
            }
        );
        for m in &state.models {
            println!("{m}")
        }
    } else if let Some(value) = raw.strip_prefix("models ") {
        ensure!(
            value == "auto" || state.models.contains(value) || prompt.starts_with("/models "),
            "Use models or /models NAME"
        );
        ensure!(
            !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control),
            "Invalid model"
        );
        state.selected = if value == "auto" {
            String::new()
        } else {
            value.into()
        };
        println!("{value}");
    } else if let Some(value) = raw.strip_prefix("rates ") {
        let mut numbers = value.split_whitespace().map(str::parse::<f64>);
        let (Some(Ok(x)), Some(Ok(y)), None) = (numbers.next(), numbers.next(), numbers.next())
        else {
            anyhow::bail!("rates INPUT OUTPUT · USD per million")
        };
        ensure!(
            (0.0..=1e6).contains(&x) && (0.0..=1e6).contains(&y),
            "Invalid price"
        );
        let key = state.selected.clone();
        state.rates.insert(key, (x, y));
        println!("USD {x} in  ·  {y} out  / 1M");
    } else {
        return Ok(false);
    }
    Ok(true)
}
#[test]
fn usage() {
    let mut s = Session::default();
    s.rates.insert("a".into(), (2., 3.));
    s.add(
        &serde_json::json!({"usage":{"inputTokens":1000,"outputTokens":2000}}),
        "a",
        12,
        "a",
    );
    assert_eq!(s.rows["a"].amount, 0.008);
    assert!(!s.rows["a"].estimated);
    s.add(&Value::Null, "b", 50, "hello");
    assert!(s.rows["b"].estimated);
    assert_eq!(s.rows["b"].priced, 0);
}

#[test]
fn warm_peer_does_not_hide_unmeasured_capacity() {
    let mut state = Session::default();
    state.models.extend(["a".into(), "b".into()]);
    state.warm[0] = Some(("a".into(), std::time::Instant::now()));
    state.latency.insert("a".into(), [Some(200), None]);
    assert_eq!(choose(&state, "auto".into(), false), "b");
    state.latency.insert("b".into(), [Some(170), None]);
    assert_eq!(choose(&state, "auto".into(), false), "a");
    state.latency.insert("b".into(), [Some(90), None]);
    assert_eq!(choose(&state, "auto".into(), false), "b");
}

#[test]
fn escalate_short_unresolved_questions() {
    let again = |s: &str| serde_json::json!([{"role":"user","content":s},{"role":"assistant","content":"Could you clarify?"},{"role":"user","content":s}]);
    assert!(unresolved(&again("Og nord?")));
    assert!(!unresolved(&again("do it")));
    assert!(!unresolved(&again("ok")));
}
