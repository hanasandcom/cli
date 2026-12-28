use anyhow::{ensure, Result};
use std::{env, hint::black_box, process::Command, time::Instant};
pub fn command(raw: &str) -> Result<bool> {
    match raw.strip_prefix('/').unwrap_or(raw) {
        "doctor" => {
            println!(
                "Hanasand {}  {} {}",
                crate::VERSION,
                env::consts::OS,
                env::consts::ARCH
            );
            #[cfg(target_os = "linux")]
            println!(
                "Runtime  {}",
                if cfg!(target_env = "musl") {
                    "musl"
                } else {
                    "system"
                }
            );
            let paths = env::var_os("PATH").unwrap_or_default();
            for name in [
                if cfg!(windows) { "cmd" } else { "sh" },
                "git",
                "ssh",
                "gh",
                "pdftotext",
                "rust-analyzer",
                "clangd",
            ] {
                let installed = env::split_paths(&paths).any(|p| {
                    p.join(format!("{name}{}", env::consts::EXE_SUFFIX))
                        .is_file()
                });
                println!("{name:14} {}", if installed { "found" } else { "—" });
            }
            println!(
                "{:14} {}",
                "browser",
                if crate::coding::chrome().is_ok() {
                    "found"
                } else {
                    "—"
                }
            );
        }
        "benchmark" => {
            let exe = env::current_exe()?;
            let mut elapsed = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                let output = Command::new(&exe).arg("--version").output()?;
                ensure!(
                    output.status.success()
                        && String::from_utf8_lossy(&output.stdout).trim() == crate::VERSION,
                    "Startup check failed"
                );
                elapsed.push(start.elapsed());
            }
            elapsed.sort();
            println!(
                "Startup    {:.2} ms  ·  --version median",
                elapsed[3].as_secs_f64() * 1000.
            );
            let turns = (0..101)
                .map(|i| {
                    crate::chat::Message::new(
                        if i == 0 {
                            "system"
                        } else if i % 2 == 1 {
                            "user"
                        } else {
                            "assistant"
                        },
                        "a".repeat(1024),
                    )
                })
                .collect::<Vec<_>>();
            let start = Instant::now();
            for _ in 0..100 {
                black_box(crate::context::compact(black_box(&turns)));
            }
            println!(
                "Context    {:.2} µs  ·  100 turns",
                start.elapsed().as_secs_f64() * 1e4
            );
            let start = Instant::now();
            let files = crate::project::scan(&env::current_dir()?);
            println!(
                "Index      {:.2} ms  ·  {} files",
                start.elapsed().as_secs_f64() * 1000.,
                files.len()
            );
        }
        _ => return Ok(false),
    }
    Ok(true)
}
