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
struct Screen(bool);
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
pub fn open(m: &Message) -> Result<()> {
    if cfg!(test) || !has_scene(m) || !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return Ok(());
    }
    let models: Vec<_> = sections(m)
        .take(6)
        .filter_map(|s| Model::new(s["objects"].as_array()?))
        .collect();
    if models.is_empty() {
        return Ok(());
    }
    let raw = !terminal::is_raw_mode_enabled()?;
    if raw {
        terminal::enable_raw_mode()?;
    }
    let _guard = Screen(raw);
    let mut out = io::BufWriter::with_capacity(128 * 1024, io::stdout());
    execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture)?;
    let mut cam = Camera::default();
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
            let label = format!(
                "3D  {}/{}   Zoom {:.0}%   {}",
                index + 1,
                models.len(),
                cam.zoom * 100.,
                if models.len() > 1 { "Tab next" } else { "" }
            );
            write!(out, "{}", label.chars().take(w - 1).collect::<String>())?;
            let img = frame(
                &models[index],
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
            write!(
                out,
                "{}",
                "Drag / arrows rotate   Wheel / +/- zoom   R reset   Esc back"
                    .chars()
                    .take(w - 1)
                    .collect::<String>()
            )?;
        }
        out.flush()?;
        loop {
            if crate::interrupt::cancelled() {
                return Ok(());
            }
            if !event::poll(std::time::Duration::from_millis(120))? {
                continue;
            }
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if crate::input::cancel_key(k) {
                        return Ok(());
                    }
                    match k.code {
                        KeyCode::Char('q' | 'Q') | KeyCode::Enter => return Ok(()),
                        KeyCode::Left => cam.yaw -= 0.15,
                        KeyCode::Right => cam.yaw += 0.15,
                        KeyCode::Up => cam.pitch += 0.12,
                        KeyCode::Down => cam.pitch -= 0.12,
                        KeyCode::Char('+' | '=') => cam.zoom *= 1.2,
                        KeyCode::Char('-' | '_') => cam.zoom /= 1.2,
                        KeyCode::Char('r' | 'R' | '0') => cam = Camera::default(),
                        KeyCode::Tab => {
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
