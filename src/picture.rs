use anyhow::{ensure, Result};
use crossterm::{
    cursor::{Hide, MoveTo},
    event::{self, EnableMouseCapture, Event, KeyCode, KeyEventKind, MouseButton, MouseEventKind},
    execute,
    terminal::{self, Clear, ClearType, EnterAlternateScreen},
};
use image::{ImageReader, Limits, RgbaImage};
use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};

#[derive(Default)]
struct View {
    x: f64,
    y: f64,
    steps: i32,
}
impl View {
    fn frame(&mut self, img: &RgbaImage, w: usize, h: usize, color: bool) -> String {
        let iw = img.width() as f64;
        let ih = img.height() as f64;
        let scale = (w as f64 / iw).min(h as f64 / ih) * 1.25f64.powi(self.steps);
        let dx = (iw * scale - w as f64).max(0.) * 0.5;
        let dy = (ih * scale - h as f64).max(0.) * 0.5;
        self.x = self.x.clamp(-dx, dx);
        self.y = self.y.clamp(-dy, dy);
        let mut pixels = vec![(0., None); w * h];
        for (index, p) in pixels.iter_mut().enumerate() {
            let x = ((index % w) as f64 + 0.5 - w as f64 * 0.5 - self.x) / scale + iw * 0.5;
            let y = ((index / w) as f64 + 0.5 - h as f64 * 0.5 - self.y) / scale + ih * 0.5;
            if x >= 0. && y >= 0. && x < iw && y < ih {
                let [r, g, b, a] = img.get_pixel(x as u32, y as u32).0;
                let bg = if (index / w / 4 + index % w / 4).is_multiple_of(2) {
                    36
                } else {
                    52
                };
                p.1 = Some([r, g, b].map(|v| {
                    ((u16::from(v) * u16::from(a) + bg * u16::from(255 - a)) / 255) as u8
                }));
            }
        }
        crate::preview::cells(&pixels, w, color, true)
    }
}
pub fn show(path: &Path) -> Result<()> {
    ensure!(
        io::stdout().is_terminal() && io::stdin().is_terminal(),
        "Terminal required"
    );
    ensure!(
        path.is_file() && path.metadata()?.len() <= 64 << 20,
        "Expected a PNG or JPEG up to 64 MiB"
    );
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 << 20);
    reader.limits(limits);
    let img = reader.decode()?.into_rgba8();
    let raw = !terminal::is_raw_mode_enabled()?;
    if raw {
        terminal::enable_raw_mode()?;
    }
    let _guard = crate::viewer::Screen(raw);
    let mut out = io::BufWriter::new(io::stdout());
    execute!(out, EnterAlternateScreen, Hide, EnableMouseCapture)?;
    let mut view = View::default();
    let mut drag = None;
    loop {
        let (cols, rows) = terminal::size()?;
        let w = usize::from(cols.saturating_sub(1)).clamp(1, 320);
        let h = usize::from(rows.saturating_sub(2)).clamp(1, 140);
        let label = format!(
            "{}×{}   {:.0}%   Drag pan   +/- zoom   R fit   Esc back",
            img.width(),
            img.height(),
            100. * 1.25f64.powi(view.steps)
        );
        let frame = view.frame(&img, w, h * 2, std::env::var_os("NO_COLOR").is_none());
        execute!(out, MoveTo(0, 0), Clear(ClearType::All))?;
        write!(
            out,
            "{}\r\n{}",
            label.chars().take(w).collect::<String>(),
            frame.replace('\n', "\r\n")
        )?;
        out.flush()?;
        loop {
            let mut zoom = 0;
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if crate::input::cancel_key(k) {
                        return Ok(());
                    }
                    match k.code {
                        KeyCode::Enter | KeyCode::Char('q') => return Ok(()),
                        KeyCode::Char('+' | '=') => zoom = 1,
                        KeyCode::Char('-' | '_') => zoom = -1,
                        KeyCode::Left => view.x += 4.,
                        KeyCode::Right => view.x -= 4.,
                        KeyCode::Up => view.y += 4.,
                        KeyCode::Down => view.y -= 4.,
                        KeyCode::Char('r' | 'R' | '0') => view = View::default(),
                        _ => continue,
                    }
                }
                Event::Mouse(m) => {
                    let pt = (f64::from(m.column), 2. * f64::from(m.row));
                    match m.kind {
                        MouseEventKind::ScrollUp => zoom = 1,
                        MouseEventKind::ScrollDown => zoom = -1,
                        MouseEventKind::Down(MouseButton::Left) => {
                            drag = Some(pt);
                            continue;
                        }
                        MouseEventKind::Drag(MouseButton::Left) => {
                            if let Some((x, y)) = drag.replace(pt) {
                                view.x += pt.0 - x;
                                view.y += pt.1 - y;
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
            let next = (view.steps + zoom).clamp(-6, 22);
            let factor = 1.25f64.powi(next - view.steps);
            view.x *= factor;
            view.y *= factor;
            view.steps = next;
            if !event::poll(std::time::Duration::ZERO)? {
                break;
            }
        }
    }
}
pub fn screenshot(data: &[u8], w: usize, h: usize) -> Result<String> {
    let image = image::load_from_memory_with_format(data, image::ImageFormat::Png)?.into_rgba8();
    Ok(View::default().frame(
        &image,
        w.min(320),
        h.min(140) * 2,
        std::env::var_os("NO_COLOR").is_none(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colors_and_zoom() {
        let mut img = RgbaImage::new(4, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let mut view = View::default();
        let start = view.frame(&img, 4, 2, true);
        assert!(start.contains("38;2;255;0;0"));
        view.steps = 4;
        assert_ne!(view.frame(&img, 4, 2, true), start);
    }
}
