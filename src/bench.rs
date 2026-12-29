use anyhow::{ensure, Result};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    time::{Duration, Instant},
};
thread_local! {
 static LATENCIES:RefCell<BTreeMap<String,Vec<Duration>>>=RefCell::default();
 static PREVIOUS:RefCell<BTreeMap<(std::path::PathBuf,String),f64>>=RefCell::default();
 static TIMES:RefCell<BTreeMap<String,(u32,Duration)>>=RefCell::default();
}
pub fn begin() {
    LATENCIES.with_borrow_mut(|m| m.clear());
    TIMES.with_borrow_mut(|t| t.clear())
}
pub fn record(name: &str, elapsed: Duration) {
    LATENCIES.with_borrow_mut(|m| {
        let samples = m.entry(crate::printable(name)).or_default();
        if samples.len() < 256 {
            samples.push(elapsed)
        }
    });
    TIMES.with_borrow_mut(|t| {
        let row = t.entry(crate::printable(name)).or_default();
        row.0 += 1;
        row.1 += elapsed;
    })
}
fn calculate(mut ms: [f64; 5], prev: Option<f64>) -> (f64, String) {
    ms.sort_by(f64::total_cmp);
    let mid = ms[2];
    let mut text = format!("Median {mid:.2} ms · {:.2}–{:.2} ms", ms[0], ms[4]);
    if let Some(old) = prev.filter(|v| *v > 0.) {
        text.push_str(&format!(" · {:+.1}% vs last", (mid / old - 1.) * 100.))
    }
    (mid, text)
}
pub fn measure(cmd: &str) -> Result<String> {
    ensure!(
        !crate::remote::active() && !cmd.trim().is_empty() && cmd.len() <= 2048,
        "Use bench COMMAND locally"
    );
    let key = (std::env::current_dir()?, cmd.trim().to_string());
    let mut samples = [0.; 5];
    for v in &mut samples {
        ensure!(!crate::interrupt::cancelled(), "Cancelled");
        let start = Instant::now();
        let report = crate::actions::run(cmd, Duration::from_secs(60))?;
        *v = start.elapsed().as_secs_f64() * 1000.;
        ensure!(
            report.starts_with("Success\n"),
            "Benchmark failed · {}",
            report.chars().take(600).collect::<String>()
        );
    }
    Ok(PREVIOUS.with_borrow_mut(|m| {
        let (n, text) = calculate(samples, m.get(&key).copied());
        if m.len() >= 64 {
            m.pop_first();
        }
        m.insert(key, n);
        text
    }))
}
fn tail_latency(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    samples
        .get((samples.len() * 95).div_ceil(100).saturating_sub(1))
        .copied()
        .unwrap_or_default()
}
#[test]
fn percentiles() {
    let mut values = (1..=20)
        .rev()
        .map(Duration::from_millis)
        .collect::<Vec<_>>();
    assert_eq!(tail_latency(&mut values), Duration::from_millis(19));
    assert_eq!(tail_latency(&mut []), Duration::ZERO);
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.trim_start_matches('/');
    if raw == "timings" {
        TIMES.with_borrow(|m| {
            let mut rows = m.iter().collect::<Vec<_>>();
            rows.sort_by_key(|(_, v)| std::cmp::Reverse(v.1));
            if rows.is_empty() {
                println!("No timings")
            }
            for (name, (n, time)) in rows.into_iter().take(10) {
                let p95 = LATENCIES.with_borrow_mut(|m| {
                    m.get_mut(name)
                        .map(|samples| tail_latency(samples))
                        .unwrap_or_default()
                });
                println!(
                    "{:>8.2}s  {n:>3}×  {name} · p95 {:.0}ms",
                    time.as_secs_f64(),
                    p95.as_secs_f64() * 1000.
                )
            }
        });
    } else if let Some(cmd) = raw.strip_prefix("bench ") {
        println!("{}", measure(cmd)?)
    } else {
        return Ok(false);
    }
    Ok(true)
}
#[test]
fn median() {
    let (v, t) = calculate([200., 1., 5., 4., 2.], Some(8.));
    assert_eq!(v, 4.);
    assert!(t.contains("-50.0%"));
}
