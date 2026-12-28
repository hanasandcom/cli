use super::*;
fn assignments(raw: &str) -> Result<Vec<(String, String)>> {
    let mut tasks = vec![];
    let mut targets = std::collections::BTreeSet::new();
    for piece in raw.split(" | ") {
        let (scope, text) = piece
            .split_once(" :: ")
            .context("fleet local :: TASK | ALIAS /root :: TASK")?;
        let text = text.trim();
        ensure!(
            !text.is_empty() && text.len() <= 32000,
            "Empty or long assignment"
        );
        let dest = if scope.trim() == "local" {
            String::new()
        } else {
            let (alias, root) = scope
                .trim()
                .split_once(' ')
                .context("Expected SSH alias and absolute path")?;
            ensure!(
                crate::remote::valid(alias)
                    && root.starts_with('/')
                    && !root.chars().any(char::is_control)
                    && !root.split('/').any(|s| matches!(s, ".." | ".")),
                "Invalid SSH workspace"
            );
            let normalized = root.trim_end_matches('/');
            format!(
                "remote {alias} {}",
                if normalized.is_empty() {
                    "/"
                } else {
                    normalized
                }
            )
        };
        ensure!(targets.insert(dest.clone()), "Use one worker per workspace");
        tasks.push((dest, text.into()));
    }
    ensure!((2..=4).contains(&tasks.len()), "Use 2–4 workspaces");
    Ok(tasks)
}
pub(super) fn run(account: &str, root: &Path, raw: &str) -> Result<()> {
    ensure!(
        !crate::remote::active(),
        "Run fleet from the local workspace"
    );
    let base = root_in(account, root)?;
    let tasks = assignments(raw)?;
    let mut jobs = Vec::new();
    for (dest, text) in tasks {
        let id = launch(&base, &text, "", root, &dest)?;
        let label = dest.strip_prefix("remote ").unwrap_or("local");
        println!("{}  {id}", printable(label));
        jobs.push((id, label.to_string()));
    }
    let mut last = String::new();
    while jobs.iter().any(|(id, _)| state(&base.join(id)) == ACTIVE) {
        let next = jobs
            .iter()
            .map(|(id, label)| format!("{label}  {}", status(&base.join(id))))
            .collect::<Vec<_>>()
            .join("  ·  ");
        if next != last {
            print!(
                "\r\x1b[2K{}",
                crate::nav::clip(&printable(&next), crate::ui::width().saturating_sub(1))
            );
            std::io::stdout().flush()?;
            last = next;
        }
        let watch = crate::interrupt::Watch::start();
        thread::sleep(Duration::from_millis(350));
        if watch.stopped() {
            crate::interrupt::take();
            println!("\r\x1b[2KDetached · dashboard");
            return Ok(());
        }
    }
    print!("\r\x1b[2K");
    for (id, label) in jobs {
        let d = base.join(id);
        println!(
            "{}  {}  {}",
            printable(&label),
            state(&d),
            dashboard::summary(&d)
        );
        let log = read(&d, "log");
        let tail = read(&d, "error");
        let text = if tail.is_empty() {
            log.lines().next_back().unwrap_or("")
        } else {
            &tail
        };
        println!(
            "{}",
            crate::nav::clip(&printable(text), crate::ui::width().saturating_sub(1))
        );
    }
    Ok(())
}
#[test]
fn boundaries() {
    let a = assignments("local :: check | vm /work :: build").unwrap();
    assert_eq!(a[1].0, "remote vm /work");
    assert!(assignments("local :: a | local :: b").is_err());
    assert!(assignments("local :: a | -oBad /tmp :: b").is_err());
    assert!(assignments("local :: a | vm /../x :: b").is_err())
}
