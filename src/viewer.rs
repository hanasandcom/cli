use crate::{
    chat::Message,
    preview::{frame, Camera, Model},
};
use anyhow::Result;
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, MouseButton,
        MouseEventKind,
    },
    execute, queue,
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use serde_json::Value;
use std::io::{self, IsTerminal, Write};
fn sections(m: &Message) -> impl Iterator<Item = &Value> {
    m.preview
        .iter()
        .flat_map(|c| c["sections"].as_array())
        .flatten()
        .filter(|s| {
            s["type"] == "scene3d" && s["objects"].as_array().is_some_and(|a| !a.is_empty())
        })
}
pub fn has_scene(m: &Message) -> bool {
    sections(m).next().is_some()
}
pub(crate) struct Screen(pub(crate) bool);
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            DisableMouseCapture,
            Show,
            LeaveAlternateScreen
        );
        if self.0 {
            let _ = terminal::disable_raw_mode();
        }
    }
}
use crate::guest::Update;
use std::sync::mpsc::{Receiver, TryRecvError};

pub enum Resume {
    Fresh,
    Hidden,
    Orbit(Camera),
}
pub fn open(m: &Message) -> Result<()> {
    completed(m, Resume::Fresh)
}
pub fn completed(m: &Message, resume: Resume) -> Result<()> {
    let cam = match resume {
        Resume::Hidden => {
            if has_scene(m) {
                CURRENT.with_borrow_mut(|old| *old = models_for(m))
            }
            return Ok(());
        }
        Resume::Fresh => Camera::default(),
        Resume::Orbit(c) => c,
    };
    show(m, cam, None, 0)?;
    Ok(())
}
pub fn building(m: &Message, attempt: u64, rx: &Receiver<Update>) -> Result<Resume> {
    show(m, Camera::default(), Some(rx), attempt)
}
fn models_for(m: &Message) -> Vec<Model> {
    sections(m)
        .take(6)
        .filter_map(|s| Model::new(s["objects"].as_array()?))
        .collect()
}
thread_local! {static CURRENT:std::cell::RefCell<Vec<Model>>=const{std::cell::RefCell::new(Vec::new())};}
pub fn clear() {
    CURRENT.with_borrow_mut(Vec::clear);
}
fn local(models: Vec<Model>) -> Result<()> {
    if !models.is_empty() {
        CURRENT.with_borrow_mut(|old| *old = models);
    }
    CURRENT.with_borrow_mut(|list| {
        anyhow::ensure!(!list.is_empty(), "No model");
        view(list, Camera::default(), None, 0, 0, None).map(|_| ())
    })
}
pub fn command(prompt: &str, history: &[Message]) -> Option<Result<()>> {
    let raw = prompt.strip_prefix('/').unwrap_or(prompt);
    let (cmd, arg) = raw.split_once(' ').unwrap_or((raw, ""));
    let (number, arg) = match cmd {
        "model" if arg.is_empty() => return Some(local(Vec::new())),
        "import"
            if prompt.starts_with('/')
                || matches!(
                    std::path::Path::new(arg.trim_matches('"'))
                        .extension()
                        .and_then(|v| v.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "obj" | "stl" | "gltf" | "glb"
                ) =>
        {
            (1, arg)
        }
        "image" => (1, arg),
        "export" => {
            let numbered = arg
                .split_once(' ')
                .and_then(|(s, path)| s.parse::<usize>().ok().map(|n| (n, path)));
            let pair = numbered.unwrap_or((1, arg));
            if !prompt.starts_with('/')
                && !matches!(
                    pair.1.trim_end_matches('"').rsplit('.').next(),
                    Some("obj" | "gltf" | "stl")
                )
            {
                return None;
            }
            pair
        }
        _ => return None,
    };
    Some((|| {
        let arg = arg.trim().trim_matches('"');
        anyhow::ensure!(!arg.is_empty(), "Missing path");
        let path = std::path::absolute(arg)?;
        crate::actions::check_target(
            &path,
            &crate::auth::session_path()?,
            &crate::history::root()?,
        )?;
        if cmd == "import" {
            return local(vec![crate::mesh::load(&path)?]);
        }
        if cmd == "image" {
            return crate::picture::show(&path);
        }
        if let Some(result) = CURRENT.with_borrow(|models| {
            if models.is_empty() {
                return None;
            }
            Some(
                number
                    .checked_sub(1)
                    .and_then(|n| models.get(n))
                    .ok_or_else(|| anyhow::anyhow!("Unknown scene"))
                    .and_then(|m| crate::model_export::save(m, &path)),
            )
        }) {
            return result;
        }
        let scene = history
            .iter()
            .rev()
            .find(|m| has_scene(m))
            .ok_or_else(|| anyhow::anyhow!("No scene"))?;
        let models = models_for(scene);
        let model = number
            .checked_sub(1)
            .and_then(|n| models.get(n))
            .ok_or_else(|| anyhow::anyhow!("Unknown scene"))?;
        crate::model_export::save(model, &path)
    })())
}
fn count(m: &Message) -> usize {
    sections(m)
        .filter_map(|s| s["objects"].as_array())
        .map(Vec::len)
        .sum()
}
fn show(
    m: &Message,
    cam: Camera,
    updates: Option<&Receiver<Update>>,
    attempt: u64,
) -> Result<Resume> {
    if cfg!(test) || !has_scene(m) || !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return Ok(Resume::Fresh);
    }
    let mut models = models_for(m);
    if updates.is_none() {
        let result = view(&mut models, cam, None, attempt, count(m), None);
        CURRENT.with_borrow_mut(|old| *old = models);
        return result;
    }
    view(&mut models, cam, updates, attempt, count(m), None)
}
pub fn watch(path: &std::path::Path) -> Result<()> {
    let mut models = vec![crate::mesh::load(path)?];
    view(&mut models, Camera::default(), None, 0, 0, Some(path))?;
    Ok(())
}
fn view(
    models: &mut Vec<Model>,
    mut cam: Camera,
    updates: Option<&Receiver<Update>>,
    mut attempt: u64,
    mut parts: usize,
    source: Option<&std::path::Path>,
) -> Result<Resume> {
    let modified = || source.and_then(|p| p.metadata().ok()?.modified().ok());
    let mut stamp = modified();
    let mut selected = 0;
    let mut inspect = false;
    let mut original = if updates.is_some() {
        vec![]
    } else {
        models.clone()
    };

    if models.is_empty() {
        return Ok(Resume::Fresh);
    }
    let raw = !terminal::is_raw_mode_enabled()?;
    if raw {
        terminal::enable_raw_mode()?;
    }
    let _guard = Screen(raw);
    let mut out = io::BufWriter::with_capacity(128 * 1024, io::stdout());
    execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture)?;

    let mut index = 0;
    let mut drag = None;
    loop {
        let (cols, rows) = terminal::size().unwrap_or((80, 24));
        let w = if cols == 0 { 80 } else { cols as usize };
        let h = if rows == 0 { 24 } else { rows as usize };
        queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;
        if w < 16 || h < 6 {
            write!(out, "Resize or Esc")?;
        } else {
            let width = (w - 1).min(280);
            let height = (h - 3).min(100);
            let label = if updates.is_some() {
                let phase = if attempt > 1 { "Refining" } else { "Building" };
                format!(
                    "3D  {phase} · {parts} {}   Zoom {:.0}%",
                    if parts == 1 { "part" } else { "parts" },
                    cam.zoom * 100.
                )
            } else {
                format!(
                    "3D  {}/{}   Zoom {:.0}%   {}",
                    index + 1,
                    models.len(),
                    cam.zoom * 100.,
                    if models.len() > 1 { "Tab next" } else { "" }
                )
            };
            let label = if inspect {
                models[index].info(selected)
            } else {
                format!(
                    "{:?}  {label}  Light {:.0}°  {}",
                    cam.mode,
                    cam.light.to_degrees().rem_euclid(360.),
                    if cam.gloss { "Gloss" } else { "Matte" }
                )
            };
            write!(out, "{}", label.chars().take(w - 1).collect::<String>())?;
            let focused;
            let active = if selected > 0 {
                focused = models[index].focus(selected);
                &focused
            } else {
                &models[index]
            };
            let img = frame(
                active,
                cam,
                width,
                height * 2,
                std::env::var_os("NO_COLOR").is_none(),
                true,
            );
            for (i, line) in img.lines().enumerate() {
                queue!(
                    out,
                    MoveTo(((w - width) / 2) as u16, ((h - height) / 2 + i) as u16)
                )?;
                write!(out, "{line}")?;
            }
            queue!(out, MoveTo(0, (h - 1) as u16))?;
            let keys = if updates.is_some() {
                "M mode   Drag orbit   +/- zoom   Esc hide   Ctrl+C cancel"
            } else {
                if inspect {
                    "[ ] part  XYZ move (Shift −)  T turn  <> size  C color  U reset  I close"
                } else {
                    "M mode  L light  G gloss  I inspect  [ ] select  Drag orbit  Esc back"
                }
            };
            write!(out, "{}", keys.chars().take(w - 1).collect::<String>())?;
        }
        out.flush()?;
        loop {
            if crate::interrupt::cancelled() {
                return Ok(Resume::Fresh);
            }
            if let Some(path) = source {
                let next = modified();
                if next.is_some() && next != stamp {
                    if let Ok(m) = crate::mesh::load(path) {
                        *models = vec![m];
                        original = models.clone();
                        index = 0;
                        selected = 0;
                        stamp = next;
                        break;
                    }
                }
            }
            if let Some(rx) = updates {
                let mut changed = false;
                // Never consume final model output as an action. Once the worker
                // closes its channel the caller saves the authoritative reply.
                for _ in 0..32 {
                    match rx.try_recv() {
                        Ok(Update::Draft(next, revision)) if revision >= attempt => {
                            let next_models = models_for(&next);
                            if !next_models.is_empty() {
                                *models = next_models;
                                index = index.min(models.len() - 1);
                                attempt = revision;
                                parts = count(&next);
                                changed = true;
                            }
                        }
                        Ok(_) => {}
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) if changed => break,
                        Err(TryRecvError::Disconnected) => return Ok(Resume::Orbit(cam)),
                    }
                }
                if changed {
                    break;
                }
            }
            if !event::poll(std::time::Duration::from_millis(if updates.is_some() {
                32
            } else {
                120
            }))? {
                continue;
            }
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if crate::input::cancel_key(k) {
                        if updates.is_some() && k.code != KeyCode::Esc {
                            crate::interrupt::cancel();
                        }
                        return Ok(Resume::Hidden);
                    }
                    match k.code {
                        KeyCode::Char('q' | 'Q') | KeyCode::Enter => return Ok(Resume::Hidden),
                        KeyCode::Char('l' | 'L') => cam.light += std::f64::consts::FRAC_PI_4,
                        KeyCode::Char('g' | 'G') => cam.gloss = !cam.gloss,
                        KeyCode::Char('i' | 'I') if updates.is_none() => {
                            inspect = !inspect;
                            if !inspect {
                                selected = 0;
                            }
                        }
                        KeyCode::Char(c @ ('[' | ']')) if updates.is_none() => {
                            inspect = true;
                            let n = models[index].1.len() + 1;
                            selected = if c == ']' {
                                (selected + 1) % n
                            } else {
                                (selected + n - 1) % n
                            };
                        }
                        KeyCode::Char('u' | 'U') if inspect => {
                            models[index] = original[index].clone()
                        }
                        KeyCode::Char(
                            c @ ('x' | 'X' | 'y' | 'Y' | 'z' | 'Z' | 'c' | 't' | '<' | '>'),
                        ) if inspect => models[index].modify(selected, c),
                        KeyCode::Char('m' | 'M') => cam.mode = cam.mode.next(),
                        KeyCode::Left => cam.yaw -= 0.15,
                        KeyCode::Right => cam.yaw += 0.15,
                        KeyCode::Up => cam.pitch += 0.12,
                        KeyCode::Down => cam.pitch -= 0.12,
                        KeyCode::Char('+' | '=') => cam.zoom *= 1.2,
                        KeyCode::Char('-' | '_') => cam.zoom /= 1.2,
                        KeyCode::Char('r' | 'R' | '0') => cam = Camera::default(),
                        KeyCode::Tab => {
                            selected = 0;
                            inspect = false;
                            index = (index + 1) % models.len();
                            cam = Camera::default();
                        }
                        _ => continue,
                    }
                }
                Event::Mouse(mouse) => {
                    let pos = (mouse.column as f64, mouse.row as f64);
                    match mouse.kind {
                        MouseEventKind::ScrollUp => cam.zoom *= 1.12,
                        MouseEventKind::ScrollDown => cam.zoom /= 1.12,
                        MouseEventKind::Down(MouseButton::Left) => {
                            drag = Some(pos);
                            continue;
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            if let Some((x, y)) = drag.replace(pos) {
                                cam.yaw -= (pos.0 - x) * 5. / w as f64;
                                cam.pitch += (pos.1 - y) * 3. / h as f64;
                            }
                        }
                        MouseEventKind::Up(_) => {
                            drag = None;
                            continue;
                        }
                        _ => continue,
                    }
                }
                Event::Resize(..) => {}
                _ => continue,
            }
            cam.pitch = cam.pitch.clamp(-1.56, 1.56);
            cam.zoom = cam.zoom.clamp(0.2, 10.);
            if !event::poll(std::time::Duration::ZERO)? {
                break;
            }
        }
    }
}
