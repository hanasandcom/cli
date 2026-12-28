use anyhow::{ensure, Context, Result};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
};
thread_local! {static BREAKS:RefCell<BTreeSet<(PathBuf,u32)>>=const{RefCell::new(BTreeSet::new())};}
fn local(file: &str) -> Result<PathBuf> {
    let path = Path::new(file.trim_matches('"')).canonicalize()?;
    ensure!(
        path.is_file() && path.starts_with(std::env::current_dir()?.canonicalize()?),
        "Select a project file"
    );
    crate::actions::check_target(
        &path,
        &crate::auth::session_path()?,
        &crate::history::root()?,
    )?;
    Ok(path)
}
fn location(arg: &str) -> Result<(PathBuf, u32)> {
    let (file, line) = arg.rsplit_once(':').context("debug break FILE:LINE")?;
    let line = line.parse::<u32>()?;
    ensure!(line > 0, "Lines start at 1");
    let path = local(file)?;
    let raw = path.to_str().context("Invalid filename")?;
    ensure!(
        !raw.chars().any(char::is_control) && !raw.contains(['"', '\'', ';', '\x60', '$']),
        "Unsupported debugger path"
    );
    Ok((path, line))
}
fn make(lldb: bool, batch: bool) -> Command {
    let mut c = Command::new(if lldb { "lldb" } else { "gdb" });
    if lldb {
        c.arg("--no-lldbinit");
        if batch {
            c.arg("--batch");
        }
    } else {
        c.args([
            "-nx",
            "-q",
            "-iex",
            "set auto-load off",
            "-ex",
            "set pagination off",
        ]);
        if batch {
            c.arg("--batch");
        }
    }
    let option = if lldb { "-o" } else { "-ex" };
    BREAKS.with_borrow(|points| {
        for (file, line) in points {
            let f = file.to_string_lossy().replace('\\', "/");
            let code = if lldb {
                format!("breakpoint set --file \"{f}\" --line {line}")
            } else {
                format!("break \"{f}:{line}\"")
            };
            c.args([option, &code]);
        }
        if points.is_empty() {
            c.args([
                option,
                if lldb {
                    "breakpoint set --name main"
                } else {
                    "break main"
                },
            ]);
        }
    });
    c.args([option, "run"]);
    if batch {
        for code in if lldb {
            &["thread backtrace", "frame variable"][..]
        } else {
            &["backtrace", "info args", "info locals"][..]
        } {
            c.args([option, code]);
        }
    }
    c.arg(if lldb { "--" } else { "--args" });
    c
}
fn launch(raw: &str, batch: bool) -> Result<()> {
    let (file, args) = raw.split_once(" -- ").unwrap_or((raw, ""));
    let exe = local(file)?;
    let selection = std::env::var("HANASAND_DEBUGGER").unwrap_or_default();
    ensure!(
        matches!(selection.as_str(), "" | "lldb" | "gdb"),
        "HANASAND_DEBUGGER must be lldb or gdb"
    );
    let tool = ["lldb", "gdb"]
        .into_iter()
        .find(|t| {
            (selection.is_empty() || selection == *t)
                && Command::new(t)
                    .arg("--version")
                    .output()
                    .is_ok_and(|s| s.status.success())
        })
        .context("Install LLDB or GDB")?;
    let mut c = make(tool == "lldb", batch);
    c.arg(exe).args(args.split_whitespace());
    if batch {
        let report = crate::coding::capture(&mut c, 60, 65536, false)
            .context("Inspection failed · check debug symbols and launch permissions")?;
        crate::display::result(&report);
    } else {
        ensure!(crate::nav::interactive(), "Interactive terminal required");
        ensure!(c.status()?.success(), "Debugger exited with an error");
    }
    Ok(())
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let Some(args) = raw.strip_prefix("debug ") else {
        return Ok(false);
    };
    let (op, arg) = args.split_once(' ').unwrap_or((args, ""));
    if !matches!(op, "break" | "breaks" | "clear" | "run" | "inspect") {
        return Ok(false);
    }
    ensure!(!crate::remote::active(), "Switch to local first");
    match op {
        "break" => {
            let point = location(arg)?;
            let added = BREAKS.with_borrow_mut(|set| -> Result<bool> {
                if set.remove(&point) {
                    return Ok(false);
                }
                ensure!(set.len() < 64, "Maximum 64 breakpoints");
                Ok(set.insert(point))
            })?;
            println!(
                "{} {}",
                if added { "+" } else { "−" },
                crate::printable(arg)
            );
        }
        "breaks" => BREAKS.with_borrow(|set| {
            if set.is_empty() {
                println!("main")
            }
            for (path, line) in set {
                println!("{}:{line}", crate::printable(&path.to_string_lossy()))
            }
        }),
        "clear" => {
            BREAKS.with_borrow_mut(BTreeSet::clear);
            println!("Cleared.")
        }
        _ => launch(arg, op == "inspect")?,
    }
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modes() {
        let c = make(true, true);
        let args = c.get_args().collect::<Vec<_>>();
        assert!(args.contains(&std::ffi::OsStr::new("frame variable")));
        assert_eq!(args.last().unwrap(), &"--");
        let c = make(false, false);
        assert_eq!(c.get_args().last().unwrap(), "--args");
        assert!(location("abc:0").is_err());
    }
}
