use super::*;
use crossterm::{
    cursor,
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{self, Clear, ClearType},
};
use std::io::{stdout, IsTerminal, Read, Seek, SeekFrom};
pub(super) fn gate(dir: &Path) -> Result<()> {
    while dir.join("pause").exists() {
        ensure!(
            !crate::interrupt::cancelled() && !dir.join("cancel").exists(),
            "Cancelled"
        );
        write(dir, "progress", "Paused").ok();
        while dir.join("pause").exists()
            && !dir.join("cancel").exists()
            && !crate::interrupt::cancelled()
        {
            thread::sleep(Duration::from_millis(150));
        }
    }
    ensure!(
        !crate::interrupt::cancelled() && !dir.join("cancel").exists(),
        "Cancelled"
    );
    Ok(())
}
pub(super) fn control(dir: &Path, op: &str) -> Result<()> {
    ensure!(state(dir) == ACTIVE, "Task is not running");
    if op == "pause" {
        write(dir, "pause", "1")
    } else if op == "unpause" {
        match fs::remove_file(dir.join("pause")) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    } else {
        write(dir, "cancel", "1")
    }
}
struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = execute!(stdout(), cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}
fn tail(dir: &Path) -> Result<String> {
    let mut f = File::open(dir.join("log"))?;
    let start = f.metadata()?.len().saturating_sub(8192);
    f.seek(SeekFrom::Start(start))?;
    let mut b = Vec::new();
    f.take(8192).read_to_end(&mut b)?;
    Ok(printable(&String::from_utf8_lossy(&b)))
}
fn split(input: &str) -> Result<Vec<&str>> {
    let tasks = input.split('|').map(str::trim).collect::<Vec<_>>();
    ensure!(
        tasks.len() <= 4 && tasks.iter().all(|t| !t.is_empty() && t.len() <= 32000),
        "workers TASK | TASK · up to four"
    );
    Ok(tasks)
}
pub(super) fn summary(dir: &Path) -> String {
    let raw = read(dir, "steps");
    let mut names = std::collections::BTreeSet::new();
    for row in raw.lines() {
        let Some((file, "returned")) = row.rsplit_once(" · ") else {
            continue;
        };
        if let Some(("edit" | "create" | "delete", path)) = file.split_once(' ') {
            names.insert(path);
        }
    }
    let count = raw.lines().count();
    let mut text = format!("{count} steps");
    if !names.is_empty() {
        text.push_str(&format!(
            " · {} {} · {}",
            names.len(),
            if names.len() == 1 { "file" } else { "files" },
            names.into_iter().take(4).collect::<Vec<_>>().join(", ")
        ))
    }
    text
}
#[test]
fn activity_summary() -> Result<()> {
    let dir = tempfile::tempdir()?;
    write(
        dir.path(),
        "steps",
        "edit a · returned\nedit a · returned\nedit b · failed\nread c · returned\n",
    )?;
    assert_eq!(summary(dir.path()), "4 steps · 1 file · a");
    Ok(())
}
pub(super) fn run(base: &Path, working: &Path, input: &str) -> Result<()> {
    if !input.is_empty() {
        for task in split(input)? {
            submit(base, task, "", working)?;
        }
    }
    if entries(base)?.is_empty() {
        println!("workers TASK | TASK");
        return Ok(());
    }
    if !stdout().is_terminal() || !std::io::stdin().is_terminal() {
        for d in entries(base)? {
            println!(
                "{}  {}",
                d.file_name().unwrap().to_string_lossy(),
                printable(&status(&d))
            );
        }
        return Ok(());
    }
    terminal::enable_raw_mode()?;
    let _guard = Guard;
    let mut out = stdout();
    execute!(out, terminal::EnterAlternateScreen, cursor::Hide)?;
    let mut index = 0usize;
    let mut selected = None;
    let mut note = String::new();
    let mut detail = false;
    let mut offset = 0usize;
    loop {
        let dirs = entries(base)?;
        if dirs.is_empty() {
            break;
        }
        if let Some(prev) = selected.take() {
            index = dirs.iter().position(|d| d == &prev).unwrap_or(0)
        }
        let d = &dirs[index];
        selected = Some(d.clone());
        let (w, h) = terminal::size()?;
        let width = w.saturating_sub(1) as usize;
        let rows = (h.saturating_sub(4) as usize / 2).max(1).min(dirs.len());
        let start = index.saturating_sub(rows - 1);
        let clip = |s: &str| {
            crate::nav::clip(&printable(s).replace(['\r', '\n', '\t'], " "), width.max(1))
        };
        let mut lines = vec![crate::display::paint(
            "1;36",
            &clip("Workers  ↑↓ select  Enter chat  P pause  C cancel  Esc back"),
        )];
        for (i, dir) in dirs.iter().enumerate().skip(start).take(rows) {
            let line = clip(&format!(
                "{} {}  {:20}  {}",
                if i == index { "›" } else { " " },
                dir.file_name().unwrap().to_string_lossy(),
                status(dir),
                read(dir, "task")
            ));
            lines.push(if i == index {
                crate::display::paint("36", &line)
            } else {
                line
            })
        }
        lines.push(clip(&summary(d)));
        if !note.is_empty() || d.join("error").exists() {
            lines.push(clip(&format!("{} {}", read(d, "error"), note)));
        }
        let log = if detail {
            lines.clear();
            lines.push(crate::display::paint(
                "1;36",
                &clip(&format!(
                    "{}  ·  {}  ·  Esc back",
                    d.file_name().unwrap().to_string_lossy(),
                    status(d)
                )),
            ));
            format!(
                "› {}\\n{}",
                read(d, "task"),
                format_args!("{}\n{}", read(d, "steps"), read(d, "log"))
            )
        } else {
            tail(d).unwrap_or_default()
        };
        let n = (h as usize).saturating_sub(lines.len() + 1);
        offset = offset.min(log.lines().count().saturating_sub(n));
        lines.extend(
            log.lines()
                .rev()
                .skip(offset)
                .take(n)
                .map(clip)
                .collect::<Vec<_>>()
                .into_iter()
                .rev(),
        );
        execute!(out, cursor::MoveTo(0, 0), Clear(ClearType::All))?;
        write!(out, "{}", lines.join("\r\n"))?;
        out.flush()?;
        if !event::poll(Duration::from_millis(400))? {
            continue;
        }
        if let Event::Key(k) = event::read()? {
            if k.kind == KeyEventKind::Release {
                continue;
            }
            if crate::input::cancel_key(k) {
                if detail {
                    detail = false;
                    offset = 0;
                    continue;
                }
                break;
            }
            note.clear();
            match k.code {
                KeyCode::Enter => {
                    detail = !detail;
                    offset = 0;
                }
                KeyCode::Up if detail => offset += 1,
                KeyCode::Down if detail => offset = offset.saturating_sub(1),
                KeyCode::Up => {
                    index = index.saturating_sub(1);
                    selected = None
                }
                KeyCode::Down => {
                    index = (index + 1).min(dirs.len() - 1);
                    selected = None
                }
                KeyCode::Char('p' | 'c') => {
                    let op = if k.code == KeyCode::Char('c') {
                        "cancel"
                    } else if d.join("pause").exists() {
                        "unpause"
                    } else {
                        "pause"
                    };
                    if let Err(e) = control(d, op) {
                        note = e.to_string()
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue() {
        assert!(split("one | two").is_ok());
        assert!(split("one | ").is_err());
        assert!(split("1|2|3|4|5").is_err());
    }
    #[test]
    fn pause_resume_cancel() -> Result<()> {
        let t = tempfile::tempdir()?;
        let d = t.path();
        write(d, "state", ACTIVE)?;
        control(d, "pause")?;
        thread::scope(|s| -> Result<()> {
            let j = s.spawn(|| gate(d));
            for _ in 0..100 {
                if read(d, "progress") == "Paused" {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            control(d, "unpause")?;
            j.join().unwrap()
        })?;
        control(d, "cancel")?;
        assert!(gate(d).is_err());
        Ok(())
    }
}
