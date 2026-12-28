// Orthographic software renderer matching the web viewer's ZYX transform
// and (4, 3, 7) camera. Two vertical samples per terminal cell.
use serde_json::Value;
use std::fmt::Write;
type V = [f64; 3];
type Color = [u8; 3];
type Triangle = ([V; 3], Color);

fn vec3(v: &Value) -> Option<V> {
    let a = [v[0].as_f64()?, v[1].as_f64()?, v[2].as_f64()?];
    a.iter().all(|n| n.abs() <= 1000.).then_some(a)
}
#[derive(Clone, Copy)]
pub struct Camera {
    pub light: f64,
    pub gloss: bool,
    pub mode: Mode,
    pub yaw: f64,
    pub pitch: f64,
    pub zoom: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Shaded,
    Solid,
    Wireframe,
}
impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Shaded => Self::Solid,
            Self::Solid => Self::Wireframe,
            Self::Wireframe => Self::Shaded,
        }
    }
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            light: 0.,
            gloss: false,
            mode: Mode::Shaded,
            yaw: 4f64.atan2(7.),
            pitch: 3f64.atan2(65f64.sqrt()),
            zoom: 1.,
        }
    }
}
#[derive(Clone)]
pub struct Model(pub(crate) Vec<Triangle>, pub(crate) Vec<usize>);
impl Model {
    pub fn new(objects: &[Value]) -> Option<Self> {
        let mut tris = vec![];
        let mut parts = vec![];
        for obj in objects.iter().take(96) {
            let n = tris.len();
            geometry(obj, &mut tris)?;
            if n < tris.len() {
                parts.push(n)
            }
        }
        (!tris.is_empty()).then_some(Self(tris, parts))
    }
}
fn geometry(o: &Value, out: &mut Vec<Triangle>) -> Option<()> {
    let hex = o["color"].as_str()?.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    let mut add = |points: [V; 3]| out.push((points, [r, g, b]));
    let kind = o["type"].as_str()?;
    if kind == "mesh" {
        let verts = o["vertices"].as_array()?;
        for f in o["faces"].as_array()?.iter().take(2048) {
            let vertex = |i: usize| vec3(verts.get(usize::try_from(f[i].as_u64()?).ok()?)?);
            add([vertex(0)?, vertex(1)?, vertex(2)?]);
        }
        return Some(());
    }
    let pos = vec3(&o["position"])?;
    let size = vec3(&o["size"])?;
    let angles = vec3(&o["rotation"])
        .unwrap_or_default()
        .map(|a| a.to_radians().sin_cos());
    let point = |p: V| {
        let mut q: V = std::array::from_fn(|i| p[i] * size[i]);
        for (i, (s, c)) in angles.into_iter().enumerate() {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            (q[j], q[k]) = (q[j] * c - q[k] * s, q[j] * s + q[k] * c);
        }
        std::array::from_fn(|i| q[i] + pos[i])
    };
    // Sweep horizontal rings. Zero-radius endpoints close the caps.
    let (steps, levels) = match kind {
        "box" => (4, 3),
        "sphere" => (24, 12),
        "cone" => (24, 2),
        "cylinder" => (24, 3),
        _ => return None,
    };
    let sample = |i: usize, j: usize| {
        let phi = std::f64::consts::PI * (j as f64 / levels as f64 - 0.5);
        let (y, r) = match kind {
            "sphere" if j == 0 || j == levels => (phi.sin() / 2., 0.),
            "sphere" => (phi.sin() / 2., phi.cos() / 2.),
            _ => (
                if j <= 1 { -0.5 } else { 0.5 },
                if j == 0 || j == levels {
                    0.
                } else if kind == "box" {
                    0.5f64.sqrt()
                } else {
                    0.5
                },
            ),
        };
        let theta = std::f64::consts::TAU
            * ((i % steps) as f64 + if kind == "box" { 0.5 } else { 0. })
            / steps as f64;
        point([r * theta.cos(), y, r * theta.sin()])
    };
    for i in 0..steps {
        for j in 0..levels {
            let (a, b, c, d) = (
                sample(i, j),
                sample(i + 1, j),
                sample(i + 1, j + 1),
                sample(i, j + 1),
            );
            add([a, c, b]);
            add([a, d, c]);
        }
    }
    Some(())
}

fn scene(objects: &[Value], w: usize, h: usize, color: bool) -> String {
    Model::new(objects)
        .map(|model| frame(&model, Camera::default(), w, h, color, false))
        .unwrap_or_default()
}
pub fn frame(model: &Model, cam: Camera, w: usize, h: usize, color: bool, full: bool) -> String {
    let (sy, cy) = cam.yaw.sin_cos();
    let (sp, cp) = cam.pitch.sin_cos();
    let project = |[x, y, z]: V| {
        let depth = sy * x + cy * z;
        [cy * x - sy * z, sp * depth - cp * y, cp * depth + sp * y]
    };
    let tris: Vec<_> = model
        .0
        .iter()
        .map(|(tri, c)| (tri.map(project), *c))
        .collect();
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for (face, _) in &tris {
        for v in face {
            for i in 0..2 {
                lo[i] = lo[i].min(v[i]);
                hi[i] = hi[i].max(v[i]);
            }
        }
    }
    let scale = cam.zoom
        * ((w - 2) as f64 / (hi[0] - lo[0]).max(1e-8))
            .min((h - 2) as f64 / (hi[1] - lo[1]).max(1e-8));
    let mut pixels = vec![(f64::NEG_INFINITY, None); w * h];
    for (face, rgb) in tris {
        let [a, b, c] = face.map(|[x, y, z]| {
            [
                (x - (lo[0] + hi[0]) / 2.) * scale + w as f64 / 2.,
                (y - (lo[1] + hi[1]) / 2.) * scale + h as f64 / 2.,
                z * scale,
            ]
        });
        let edge =
            |p: V, q: V, x: f64, y: f64| (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0]);
        let area = edge(a, b, c[0], c[1]);
        if area.abs() < 1e-9 {
            continue;
        }
        let normal =
            |i: usize| ((b[i] - a[i]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[i] - a[i])) / area;
        let (nx, ny) = (normal(1), -normal(0));
        let (s, co) = cam.light.sin_cos();
        let d = ((0.55 - (0.42 * co - 0.72 * s) * nx - (0.72 * co + 0.42 * s) * ny)
            / (1. + nx * nx + ny * ny).sqrt())
        .max(0.);
        let spec = if cam.gloss { 150. * d.powi(14) } else { 0. };
        let shade = rgb.map(|v| ((v as f64 + 14.) * (0.4 + 0.65 * d) + spec) as u8);
        let distance = |p: V, q: V| area.abs() / (p[0] - q[0]).hypot(p[1] - q[1]).max(1e-9);
        let altitudes = [distance(b, c), distance(c, a), distance(a, b)];
        let span =
            |i: usize| a[i].min(b[i]).min(c[i]) as usize..a[i].max(b[i]).max(c[i]).ceil() as usize;
        for y in span(1).start..span(1).end.min(h) {
            for x in span(0).start..span(0).end.min(w) {
                let weight = |p, q| edge(p, q, x as f64 + 0.5, y as f64 + 0.5) / area;
                let (u, v, t) = (weight(b, c), weight(c, a), weight(a, b));
                if u.min(v).min(t) < -1e-8 {
                    continue;
                }
                let z = u * a[2] + v * b[2] + t * c[2];
                let pixel = &mut pixels[y * w + x];
                if z > pixel.0 {
                    let ink = match cam.mode {
                        Mode::Solid => Some(rgb),
                        Mode::Shaded => Some(shade),
                        Mode::Wireframe => [u, v, t]
                            .into_iter()
                            .zip(altitudes)
                            .any(|(w, d)| w * d <= 0.65)
                            .then_some(rgb.map(|n| n.max(96))),
                    };
                    *pixel = (z, ink);
                }
            }
        }
    }
    cells(&pixels, w, color, full)
}
pub(crate) fn cells(pixels: &[(f64, Option<Color>)], w: usize, color: bool, full: bool) -> String {
    let mut out = String::new();
    for line in pixels.chunks_exact(2 * w) {
        if !full && line.iter().all(|p| p.1.is_none()) {
            continue;
        }
        let mut last = (None, None);
        for i in 0..w {
            let pair = (line[i].1, line[i + w].1);
            if color && pair != last {
                out.push_str("\x1b[0m");
                for (mode, c) in [(38, pair.0), (48, pair.1)] {
                    if let Some([r, g, b]) = c {
                        let _ = write!(out, "\x1b[{mode};2;{r};{g};{b}m");
                    }
                }
                last = pair;
            }
            out.push(match pair {
                (None, None) => ' ',
                (None, Some(_)) if color => ' ',
                (None, Some(_)) => '▄',
                (Some(_), None) => '▀',
                (Some(_), Some(_)) if color => '▀',
                (Some([r, g, b]), _) => {
                    ['░', '▒', '▓', '█'][((r as usize + g as usize + b as usize) / 150).min(3)]
                }
            });
        }
        if color {
            out.push_str("\x1b[0m");
        }
        out.push('\n');
    }
    out
}

pub fn render(value: &Value) -> String {
    let card = if value["kind"] == "visualization" {
        &value["data"]
    } else {
        value
    };
    if card["version"] != 1 {
        return String::new();
    }
    let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 30));
    let w = usize::from(cols).saturating_sub(3).clamp(10, 100);
    let h = usize::from(rows).saturating_sub(8).clamp(6, 30) * 2;
    let color = std::env::var_os("NO_COLOR").is_none()
        && std::io::IsTerminal::is_terminal(&std::io::stdout());
    let text = |v: &Value| {
        crate::printable(v.as_str().unwrap_or(""))
            .chars()
            .take(240)
            .collect::<String>()
    };
    let mut out = String::new();
    for header in [&value["title"], &card["subtitle"]] {
        if header.is_string() {
            let _ = writeln!(out, "{}", text(header));
        }
    }
    for part in card["sections"].as_array().into_iter().flatten().take(6) {
        if part["title"].is_string() {
            let _ = writeln!(out, "{}", text(&part["title"]));
        }
        if part["type"] == "scene3d" {
            if let Some(objects) = part["objects"].as_array() {
                out.push_str(&scene(objects, w, h, color));
            }
        } else if let Some(items) = part["items"].as_array() {
            let max = items
                .iter()
                .take(24)
                .filter_map(|i| i["value"].as_f64())
                .map(f64::abs)
                .fold(0., f64::max);
            for item in items.iter().take(24) {
                let _ = write!(out, "  {}", text(&item["label"]));
                if let Some(n) = item["value"].as_f64() {
                    let _ = write!(out, "  {n} {}", text(&part["unit"]));
                    if max > 0. && (part["type"] == "bars" || part["type"] == "line") {
                        out.push_str(&"━".repeat((n.abs() / max * 20.).round() as usize));
                    }
                }
                if item["detail"].is_string() {
                    let _ = write!(out, "  {}", text(&item["detail"]));
                }
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn orbit_zoom_and_clip() {
        let obj = json!({"type":"box","size":[4,2,1],"position":[7,-4,3],"color":"#2399CC"});
        let model = Model::new(&[obj]).unwrap();
        let render = |cam| frame(&model, cam, 64, 32, false, true);
        let mut cam = Camera::default();
        let start = render(cam);
        cam.mode = Mode::Wireframe;
        assert_ne!(start, render(cam));
        cam.mode = Mode::Solid;
        assert_ne!(start, render(cam));
        cam.mode = Mode::Shaded;
        cam.yaw += 1.;
        assert_ne!(start, render(cam));
        cam = Camera::default();
        cam.pitch -= 0.7;
        assert_ne!(start, render(cam));
        cam.zoom = 8.;
        let zoom = render(cam);
        assert_eq!(zoom.lines().count(), 16);
        assert!(zoom.lines().all(|line| line.chars().count() == 64));
        cam.zoom = 0.25;
        assert_ne!(zoom, render(cam));
    }
    #[test]
    fn projects_web_solids() {
        for kind in ["box", "sphere", "cone", "cylinder"] {
            let obj = json!({"type":kind,"size":[4,2,1],"position":[0,0,0],"rotation":[0,45,0],"color":"#0088ff"});
            let pixels = scene(&[obj], 40, 20, true);
            assert!(pixels.contains("38;2;"));
            assert!(pixels.lines().count() <= 10);
        }
    }
    #[test]
    fn valid_mesh_and_bad_index() {
        let mut mesh = json!({"type":"mesh","vertices":[[0,0,0],[1,0,0],[0,1,0]],"faces":[[0,1,2]],"color":"#ff0000"});
        assert!(!scene(&[mesh.clone()], 40, 20, false).is_empty());
        mesh["faces"][0][2] = json!(9);
        assert!(scene(&[mesh], 40, 20, true).is_empty());
    }
}
