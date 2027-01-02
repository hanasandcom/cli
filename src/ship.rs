use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf, time::Duration};
#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Profile {
    build: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    test: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    examples: Vec<Example>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    probes: Vec<Probe>,
    deploy: String,
    verify: String,
    rollback: String,
}
#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Probe {
    url: String,
    pointer: String,
    expected: serde_json::Value,
    rollback: serde_json::Value,
}
impl Probe {
    fn valid(&self) -> bool {
        let scalar = |v: &serde_json::Value| {
            v.is_boolean() || v.is_number() || v.as_str().is_some_and(|s| !s.trim().is_empty())
        };
        scalar(&self.expected)
            && scalar(&self.rollback)
            && self.pointer.starts_with('/')
            && reqwest::Url::parse(&self.url).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.username().is_empty()
                    && u.password().is_none()
                    && u.fragment().is_none()
                    && u.query().is_none()
            })
    }
    fn matches(&self, body: &[u8], rollback: bool) -> bool {
        if body.len() > 1_048_576 {
            return false;
        }
        let target = if rollback {
            &self.rollback
        } else {
            &self.expected
        };
        serde_json::from_slice::<serde_json::Value>(body)
            .is_ok_and(|json| json.pointer(&self.pointer) == Some(target))
    }
    fn check(&self, rollback: bool) -> Result<bool> {
        use std::io::Read;
        let response = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()?
            .get(&self.url)
            .header("Cache-Control", "no-cache")
            .send()
            .map_err(|e| e.without_url())?;
        if !response.status().is_success() {
            return Ok(false);
        }
        let mut bytes = Vec::new();
        response.take(1_048_577).read_to_end(&mut bytes)?;
        Ok(self.matches(&bytes, rollback))
    }
}
#[derive(serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Example {
    command: String,
    expected: String,
}
fn exact_output(report: &str, expected: &str) -> bool {
    report.strip_prefix("Success\n").is_some_and(|s| {
        let s = s
            .strip_suffix("\r\n")
            .or_else(|| s.strip_suffix('\n'))
            .unwrap_or(s);
        s == expected && !s.contains("[output still open]")
    })
}
fn dir() -> Result<PathBuf> {
    let root = std::env::current_dir()?.canonicalize()?;
    Ok(crate::auth::session_path()?
        .with_file_name("releases")
        .join(format!(
            "{:x}",
            Sha256::digest(root.as_os_str().as_encoded_bytes())
        )))
}
fn file(name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
        "Invalid profile"
    );
    Ok(dir()?.join(format!("{name}.json")))
}
fn profile(raw: &str) -> Result<Profile> {
    ensure!(raw.len() <= 32768, "Profile too long");
    let p: Profile = serde_json::from_str(raw)?;
    ensure!(
        [&p.build, &p.deploy, &p.verify, &p.rollback]
            .into_iter()
            .chain(p.test.iter())
            .chain(p.review.iter())
            .all(|s| !s.trim().is_empty() && !s.contains('\0')),
        "Release commands must be non-empty and contain no NUL bytes"
    );
    ensure!(
        p.examples.len() <= 12
            && p.examples.iter().all(|e| !e.command.trim().is_empty()
                && !e.command.contains(char::from(0))
                && !e.expected.trim().is_empty()
                && e.expected.len() <= 4096),
        "Invalid behavior examples"
    );
    ensure!(p.probes.len()<=4 && p.probes.iter().all(Probe::valid),"Use up to four credential-free HTTPS JSON probes with scalar deployment and rollback expectations");
    Ok(p)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Preflight,
    Publish,
}
fn pipeline(
    p: &Profile,
    mode: Mode,
    mut step: impl FnMut(&str, &str) -> Result<bool>,
) -> Result<String> {
    ensure!(step("Build", &p.build)?, "Build failed");
    if let Some(test) = &p.test {
        ensure!(step("Test", test)?, "Tests failed before deployment");
    }
    for (i, example) in p.examples.iter().enumerate() {
        ensure!(
            step("Example", &example.command)?,
            "Behavior example {} failed before deployment",
            i + 1
        );
    }
    if let Some(review) = &p.review {
        ensure!(step("Review", review)?, "Review failed before deployment");
    }
    if mode == Mode::Preflight {
        return Ok("Configured checks passed · deployment skipped".into());
    }
    let launch = step("Deploy", &p.deploy)?;
    if launch {
        for _ in 0..3 {
            if step("Verify", &p.verify)? {
                let mut healthy = true;
                for _ in 0..3 {
                    if !step("Monitor", &p.verify)? {
                        healthy = false;
                        break;
                    }
                }
                if healthy {
                    return Ok("Deployment verified · 3 health checks passed".into());
                }
                break;
            }
        }
    }
    ensure!(
        step("Rollback", &p.rollback)?,
        "Rollback failed · inspect deployment"
    );
    ensure!(
        step("Verify rollback", &p.verify)?,
        "Rollback health check failed"
    );
    bail!("Deployment failed · rollback verified")
}
pub const DELIVERY: &str = r#"Implement the requested project using the local tools. Check requirements and verify changes. The CLI owns deployment. Never run deployment or rollback commands, delegate deployment or invoke ship. Once the requested work is complete and the plan finished, reply only {"action":"ready"}. If blocked explain the blocker instead."#;
// Keep trusted commands out of the model transcript. Bind a delivery to the
// checkout and profile the user selected before any model action was executed.
pub struct Delivery {
    name: String,
    path: PathBuf,
    selected: Profile,
}
impl Delivery {
    fn load(name: &str) -> Result<Self> {
        ensure!(!crate::remote::active(), "Switch to local first");
        ensure!(
            crate::policy::direct() || crate::policy::mode() == "phone",
            "Release commands disabled in restricted mode"
        );
        let path = file(name)?;
        let selected = profile(&fs::read_to_string(&path).context("Unknown deployment profile")?)?;
        Ok(Self {
            name: name.into(),
            path,
            selected,
        })
    }

    pub fn publish(&self) -> Result<String> {
        self.execute(Mode::Publish)
    }

    fn execute(&self, mode: Mode) -> Result<String> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.path.with_file_name("active.lock"))?;
        lock.try_lock().context("Deployment already running")?;
        let current = Self::load(&self.name)?;
        self.check_selection(&current)?;
        if crate::policy::mode() == "phone" {
            crate::monitor::review(&format!(
                "Release profile {:?} ({}) {}",
                self.name,
                if matches!(mode, Mode::Publish) {
                    "publish"
                } else {
                    "preflight"
                },
                serde_json::to_string(&self.selected)?
            ))?;
            self.check_selection(&Self::load(&self.name)?)?;
        }
        let mut examples = self.selected.examples.iter();
        pipeline(&self.selected, mode, |label, cmd| {
            if label == "Example" {
                self.check_selection(&Self::load(&self.name)?)?;
                ensure!(!crate::interrupt::cancelled(), "Cancelled");
                let example = examples.next().context("Missing behavior check")?;
                ensure!(example.command == cmd, "Unexpected behavior check");
                let output = crate::actions::run(cmd, Duration::from_secs(60))?;
                return Ok(exact_output(&output, &example.expected));
            }
            if label == "Deploy" {
                // A long preflight may span an edit to the selected profile.
                self.check_selection(&Self::load(&self.name)?)?;
            }
            if !execute_step(label, cmd)? {
                return Ok(false);
            }
            if matches!(label, "Verify" | "Monitor" | "Verify rollback") {
                for (index, probe) in self.selected.probes.iter().enumerate() {
                    if !probe.check(label == "Verify rollback").unwrap_or(false) {
                        eprintln!("Live JSON probe {} failed during {label}", index + 1);
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        })
    }

    fn check_selection(&self, current: &Self) -> Result<()> {
        ensure!(
            self.path == current.path && self.selected == current.selected,
            "Project or release profile changed during delivery. Review the profile before starting again."
        );
        Ok(())
    }
}
pub fn delivery(prompt: &str) -> Result<Option<Delivery>> {
    let Some(args) = prompt.trim_start_matches('/').strip_prefix("deliver ") else {
        return Ok(None);
    };
    let Some((target, task)) = args.split_once(" | ") else {
        return Ok(None);
    };
    ensure!(
        !crate::remote::active() && !task.trim().is_empty(),
        "Use deliver PROFILE | TASK from the local project"
    );
    Ok(Some(Delivery::load(target.trim())?))
}
pub fn run(name: &str) -> Result<String> {
    Delivery::load(name)?.publish()
}

fn execute_step(label: &str, cmd: &str) -> Result<bool> {
    ensure!(
        !crate::interrupt::cancelled(),
        "Cancelled · inspect deployment"
    );
    println!("{label}");
    if label == "Monitor" {
        std::thread::sleep(Duration::from_secs(2))
    }
    if label.starts_with("Verify") {
        std::thread::sleep(Duration::from_secs(1))
    }
    let result = crate::actions::run(
        cmd,
        Duration::from_secs(if label == "Monitor" || label.starts_with("Verify") {
            60
        } else {
            900
        }),
    )?;
    let result = if label == "Test" {
        crate::project::verified_report(cmd, result)
    } else {
        result
    };
    let success = result.starts_with("Success\n");
    if !success {
        crate::display::completed(&result)
    }
    Ok(success)
}
pub fn command(prompt: &str) -> Result<bool> {
    let raw = prompt.trim_start_matches('/');
    if raw == "ship" {
        let mut names = vec![];
        if let Ok(entries) = fs::read_dir(dir()?) {
            for e in entries.flatten() {
                if let Some(s) = e.file_name().to_string_lossy().strip_suffix(".json") {
                    names.push(crate::printable(s))
                }
            }
        }
        names.sort();
        println!(
            "{}",
            if names.is_empty() {
                "ship add NAME JSON".into()
            } else {
                names.join("\n")
            }
        );
        return Ok(true);
    }
    let Some(arg) = raw.strip_prefix("ship ") else {
        return Ok(false);
    };
    if let Some(name) = arg.strip_prefix("check ") {
        println!("{}", Delivery::load(name.trim())?.execute(Mode::Preflight)?);
    } else if let Some(spec) = arg.strip_prefix("add ") {
        ensure!(!crate::remote::active(), "Switch to local first");
        let (name, raw) = spec.split_once(' ').context("ship add NAME JSON")?;
        let p = profile(raw)?;
        let path = file(name)?;
        fs::create_dir_all(dir()?)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir()?)?;
        tmp.write_all(&serde_json::to_vec_pretty(&p)?)?;
        tmp.persist_noclobber(path)
            .context("Profile already exists")?;
        println!("Saved {name}");
    } else {
        if !prompt.starts_with('/') && !file(arg).is_ok_and(|p| p.is_file()) {
            return Ok(false);
        }
        println!("{}", run(arg)?);
    }
    Ok(true)
}
#[test]
fn rollback() {
    let p = profile(r#"{"build":"b","deploy":"d","verify":"v","rollback":"r"}"#).unwrap();
    let mut probes = 0;
    let monitor = pipeline(&p, Mode::Publish, |label, _| {
        if label == "Monitor" {
            probes += 1
        }
        Ok(label != "Monitor" || probes < 2)
    });
    assert!(monitor
        .unwrap_err()
        .to_string()
        .contains("rollback verified"));
    let good = pipeline(&p, Mode::Publish, |_, _| Ok(true)).unwrap();
    assert!(good.contains("3 health checks passed"));
    let mut seen = String::new();
    let r = pipeline(&p, Mode::Publish, |_, s| {
        seen.push_str(s);
        Ok(s != "v" || seen.contains('r'))
    });
    assert_eq!(seen, "bdvvvrv");
    assert!(r.unwrap_err().to_string().contains("rollback verified"));
    seen.clear();
    assert!(pipeline(&p, Mode::Publish, |_, s| {
        seen.push_str(s);
        Ok(false)
    })
    .is_err());
    assert_eq!(seen, "b");
}

#[test]
fn preflight_never_deploys_or_rolls_back() {
    let p = profile(
        r#"{"build":"b","test":"t","review":"c","deploy":"d","verify":"v","rollback":"r"}"#,
    )
    .unwrap();
    let mut seen = String::new();
    let result = pipeline(&p, Mode::Preflight, |_, cmd| {
        seen.push_str(cmd);
        Ok(true)
    })
    .unwrap();
    assert_eq!(seen, "btc");
    assert!(result.contains("deployment skipped"));
    for (fail, expected) in [("t", "bt"), ("c", "btc")] {
        seen.clear();
        let result = pipeline(&p, Mode::Publish, |_, cmd| {
            seen.push_str(cmd);
            Ok(cmd != fail)
        });
        assert!(result.is_err());
        assert_eq!(seen, expected);
    }
    seen.clear();
    pipeline(&p, Mode::Publish, |_, cmd| {
        seen.push_str(cmd);
        Ok(true)
    })
    .unwrap();
    assert_eq!(seen, "btcdvvvv");
}
#[test]
fn profile_must_stay_bound_to_checkout() {
    let p = || Delivery {
        name: "stage".into(),
        path: PathBuf::from("original/stage.json"),
        selected: profile(r#"{"build":"b","deploy":"d","verify":"v","rollback":"r"}"#).unwrap(),
    };
    let original = p();
    assert!(original.check_selection(&p()).is_ok());
    let mut changed = p();
    changed.selected.deploy = "different".into();
    assert!(original.check_selection(&changed).is_err());
    let mut moved = p();
    moved.path = "elsewhere/stage.json".into();
    assert!(original.check_selection(&moved).is_err());
    assert!(
        profile(r#"{"build":"b","test":"  ","deploy":"d","verify":"v","rollback":"r"}"#).is_err()
    );
}

#[test]
fn independent_examples_gate_deployment() -> Result<()> {
    assert!(exact_output("Success\n42\r\n", "42"));
    for s in ["Success\n142", "Success\n42\nextra", "Exit 1\n42"] {
        assert!(!exact_output(s, "42"))
    }
    let p = profile(
        r#"{"build":"build","examples":[{"command":"sample","expected":"42"}],"deploy":"publish","verify":"status","rollback":"undo"}"#,
    )?;
    let mut steps = Vec::new();
    assert!(pipeline(&p, Mode::Publish, |label, _| {
        steps.push(label.to_string());
        Ok(label != "Example")
    })
    .is_err());
    assert_eq!(steps, ["Build", "Example"]);
    Ok(())
}

#[test]
fn live_probes_require_the_right_field_and_type() -> Result<()> {
    let mut p: Probe = serde_json::from_str(
        r#"{"url":"https://example.org/version","pointer":"/release/id","expected":2,"rollback":1}"#,
    )?;
    assert!(p.valid());
    assert!(p.matches(br#"{"release":{"id":2}}"#, false));
    assert!(!p.matches(br#"{"release":{"id":"2"}}"#, false));
    assert!(!p.matches(br#"{"id":2}"#, false));
    assert!(!p.matches(br#"{"release":{"id":2}}"#, true));
    assert!(p.matches(br#"{"release":{"id":1}}"#, true));
    p.url = "https://user@example.org/version".into();
    assert!(!p.valid());
    Ok(())
}
