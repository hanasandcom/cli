use anyhow::Result;
use std::{cell::RefCell, collections::VecDeque, time::Instant};
type Events = VecDeque<(String, String)>;
thread_local! {static LOG:RefCell<Events>=RefCell::default();}
fn label(reply: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(
        reply
            .trim()
            .trim_matches('\x60')
            .trim_start_matches("json")
            .trim(),
    )
    .ok()?;
    let action = v["action"].as_str()?;
    let path = v["path"].as_str().unwrap_or_default();
    Some(crate::nav::clip(
        &crate::printable(&format!("{action} {path}")).replace(['\n', '\t'], " "),
        64,
    ))
}
pub fn track(reply: &str, run: impl FnOnce() -> Option<Result<String>>) -> Option<Result<String>> {
    let Some(title) = label(reply) else {
        return run();
    };
    println!("{}", crate::display::paint("90", title.trim()));
    let start = Instant::now();
    let result = run()?;
    let detail = match &result {
        Ok(s) => s.clone(),
        Err(e) => e.to_string(),
    };
    let row = format!("{}  {} ms", title.trim(), start.elapsed().as_millis());
    LOG.with_borrow_mut(|log| {
        if log.len() >= 48 {
            log.pop_front();
        }
        log.push_back((row, crate::printable(&detail).chars().take(32768).collect()))
    });
    Some(result)
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.trim_start_matches('/');
    let (key, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    if key != "activity" {
        return Ok(false);
    }
    LOG.with_borrow_mut(|log| -> Result<()> {
        if arg == "clear" {
            log.clear()
        } else if arg.is_empty() {
            if log.is_empty() {
                println!("No activity")
            }
            for (i, (s, _)) in log.iter().enumerate() {
                println!("{:>2}  {s}", i + 1)
            }
        } else {
            let n = arg.parse::<usize>()?;
            let (title, text) = log
                .get(n.wrapping_sub(1))
                .ok_or_else(|| anyhow::anyhow!("Unknown entry"))?;
            crate::display::panel(&format!("{title}\n{text}"))?;
        }
        Ok(())
    })?;
    Ok(true)
}
#[test]
fn private_commands() {
    let s = label(r#"{"action":"run","command":"hidden"}"#).unwrap();
    assert_eq!(s.trim(), "run");
    assert!(label("plain text").is_none());
}
