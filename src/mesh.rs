use crate::preview::Model;
use anyhow::{bail, ensure, Context, Result};
use std::{fs, io::Read, path::Path};
type Point = [f64; 3];
const LIMIT: usize = 100_000;
const BYTES: usize = 32 << 20;
const GREY: [u8; 3] = [153, 190, 212];

impl Model {
    fn start(&mut self) -> Result<()> {
        if self.1.last() != Some(&self.0.len()) {
            ensure!(self.1.len() < 4096, "Too many parts");
            self.1.push(self.0.len())
        }
        Ok(())
    }
    fn triangle(&mut self, points: [Point; 3], color: [u8; 3]) -> Result<()> {
        ensure!(self.0.len() < LIMIT, "100k triangle limit");
        ensure!(
            points.iter().flatten().all(|v| v.abs() <= 1e12),
            "Invalid coordinate"
        );
        self.0.push((points, color));
        Ok(())
    }
    fn part(&self, i: usize) -> std::ops::Range<usize> {
        if i == 0 {
            return 0..self.0.len();
        }
        self.1[i - 1]..self.1.get(i).copied().unwrap_or(self.0.len())
    }
    fn bounds(&self, i: usize) -> (Point, Point) {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for (points, _) in &self.0[self.part(i)] {
            for p in points {
                for a in 0..3 {
                    lo[a] = lo[a].min(p[a]);
                    hi[a] = hi[a].max(p[a]);
                }
            }
        }
        (lo, hi)
    }
    pub fn info(&self, i: usize) -> String {
        let (lo, hi) = self.bounds(i);
        let dims: Point = std::array::from_fn(|k| hi[k] - lo[k]);
        let label = if i == 0 {
            format!("All · {} parts", self.1.len())
        } else {
            format!("Part {i}/{}", self.1.len())
        };
        let [x, y, z] = dims;
        let [r, g, b] = self.0[self.part(i).start].1;
        format!(
            "{label}  XYZ {x:.3} × {y:.3} × {z:.3}  #{r:02X}{g:02X}{b:02X}  {} tris",
            self.part(i).len()
        )
    }
    pub fn modify(&mut self, i: usize, c: char) {
        let range = self.part(i);
        let (lo, hi) = self.bounds(i);
        let center: Point = std::array::from_fn(|k| (hi[k] + lo[k]) / 2.);
        let palette = [
            [202, 91, 74],
            [61, 167, 152],
            [244, 187, 68],
            [122, 116, 240],
            [220, 230, 240],
            GREY,
        ];
        let color = palette
            .iter()
            .position(|v| *v == self.0[range.start].1)
            .map_or(0, |n| (n + 1) % palette.len());
        let step = (0..3).map(|j| hi[j] - lo[j]).fold(0.0, f64::max) * 0.1;
        let old = self.0[range.clone()].to_vec();
        for (points, rgb) in &mut self.0[range.clone()] {
            if c == 'c' {
                *rgb = palette[color];
                continue;
            }
            for v in points {
                if let Some(k) = "xyz".find(c.to_ascii_lowercase()) {
                    v[k] += if c.is_uppercase() { -step } else { step };
                } else if c == 't' {
                    let (s, a) = 15f64.to_radians().sin_cos();
                    let (x, z) = (v[0] - center[0], v[2] - center[2]);
                    v[0] = center[0] + a * x + s * z;
                    v[2] = center[2] + a * z - s * x;
                } else {
                    for k in 0..3 {
                        v[k] =
                            center[k] + (v[k] - center[k]) * if c == '>' { 1.1 } else { 1. / 1.1 }
                    }
                }
            }
        }
        if self.0[range.clone()]
            .iter()
            .flat_map(|v| v.0.iter().flatten())
            .any(|v| v.abs() > 1e12)
        {
            self.0[range].copy_from_slice(&old)
        }
    }
    pub fn focus(&self, i: usize) -> Self {
        let mut m = self.clone();
        let r = self.part(i);
        for (k, (_, rgb)) in m.0.iter_mut().enumerate() {
            if !r.contains(&k) {
                *rgb = rgb.map(|n| n / 4);
            }
        }
        m
    }
}
fn xyz<'a>(mut words: impl Iterator<Item = &'a str>) -> Result<Point> {
    let mut num = || -> Result<f64> { Ok(words.next().context("Missing coordinate")?.parse()?) };
    Ok([num()?, num()?, num()?])
}
fn obj(m: &mut Model, data: &str) -> Result<()> {
    let mut vertices = vec![];
    for row in data.lines() {
        let mut words = row.split('#').next().unwrap().split_whitespace();
        match words.next() {
            Some("o" | "g") => m.start()?,
            Some("v") => {
                ensure!(vertices.len() < 3 * LIMIT, "Too many vertices");
                vertices.push(xyz(words)?)
            }
            Some("f") => {
                let mut corners = words.map(|s| -> Result<Point> {
                    let id = s.split('/').next().unwrap().parse::<i64>()?;
                    ensure!(id != 0, "Invalid OBJ index");
                    let id = if id > 0 {
                        id - 1
                    } else {
                        vertices.len() as i64 + id
                    };
                    vertices
                        .get(usize::try_from(id)?)
                        .copied()
                        .context("Missing OBJ vertex")
                });
                let a = corners.next().context("Missing face")??;
                let mut b = corners.next().context("Missing face")??;
                let mut added = false;
                for c in corners {
                    let c = c?;
                    m.triangle([a, b, c], GREY)?;
                    b = c;
                    added = true
                }
                ensure!(added, "Invalid OBJ face");
            }
            _ => {}
        }
    }
    Ok(())
}
fn stl(m: &mut Model, data: &[u8]) -> Result<()> {
    if data.len() >= 84
        && u32::from_le_bytes(data[80..84].try_into()?) as u64 * 50 + 84 == data.len() as u64
    {
        for face in data[84..].chunks_exact(50) {
            let points = std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let a = 12 + i * 12 + j * 4;
                    f32::from_le_bytes(face[a..a + 4].try_into().unwrap()) as f64
                })
            });
            m.triangle(points, GREY)?;
        }
    } else {
        let mut points = Vec::new();
        for row in std::str::from_utf8(data)?.lines() {
            let mut words = row.split_whitespace();
            match words.next() {
                Some("solid") => m.start()?,
                Some("vertex") => {
                    points.push(xyz(words)?);
                    if points.len() == 3 {
                        m.triangle([points[0], points[1], points[2]], GREY)?;
                        points.clear();
                    }
                }
                _ => {}
            }
        }
        ensure!(points.is_empty(), "Incomplete STL");
    }
    Ok(())
}
type Mat = [[f32; 4]; 4];
fn transform(m: Mat, v: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|i| (0..4).map(|j| m[j][i] * v[j]).sum())
}
fn gltf(m: &mut Model, data: &[u8], dir: &Path) -> Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use gltf::buffer::Source;
    let doc = gltf::Gltf::from_slice(data)?;
    let mut buffers = Vec::new();
    let mut left = BYTES;
    for b in doc.buffers() {
        let bytes = match b.source() {
            Source::Bin => doc.blob.clone().context("Missing GLB buffer")?,
            Source::Uri(uri) if uri.starts_with("data:") => STANDARD.decode(
                uri.split_once(";base64,")
                    .context("Expected base64 buffer")?
                    .1,
            )?,
            Source::Uri(uri) => {
                ensure!(
                    uri.ends_with(".bin")
                        && !uri.contains(['/', '\\', ':'])
                        && !uri.starts_with('.'),
                    "Use sibling .bin files"
                );
                let path = dir.join(uri);
                ensure!(path.symlink_metadata()?.is_file(), "Invalid buffer");
                crate::actions::check_target(
                    &path,
                    &crate::auth::session_path()?,
                    &crate::history::root()?,
                )?;
                read(&path)?
            }
        };
        left = left
            .checked_sub(bytes.len())
            .context("Buffers exceed 32 MiB")?;
        ensure!(b.length() <= bytes.len(), "Short buffer");
        buffers.push(bytes);
    }
    for view in doc.views() {
        ensure!(
            view.offset()
                .checked_add(view.length())
                .is_some_and(|end| end <= view.buffer().length()),
            "Invalid view"
        );
    }
    for a in doc.accessors() {
        ensure!(
            a.sparse().is_none() && a.count() > 0 && a.count() <= LIMIT * 3,
            "Unsupported accessor"
        );
        let view = a.view().context("Missing view")?;
        let stride = view.stride().unwrap_or(a.size());
        ensure!(
            stride >= a.size()
                && stride <= 252
                && a.offset()
                    .checked_add((a.count() - 1) * stride + a.size())
                    .is_some_and(|n| n <= view.length()),
            "Short accessor"
        );
    }
    let scene = doc
        .default_scene()
        .or_else(|| doc.scenes().next())
        .context("No scene")?;
    let identity: Mat =
        std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1. } else { 0. }));
    let mut stack: Vec<_> = scene.nodes().map(|n| (n, identity)).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((node, mat)) = stack.pop() {
        ensure!(
            seen.len() < 16384 && seen.insert(node.index()),
            "Invalid node graph"
        );
        let world = node.transform().matrix().map(|v| transform(mat, v));
        stack.extend(node.children().map(|n| (n, world)));
        let Some(mesh) = node.mesh() else { continue };
        m.start()?;
        for p in mesh.primitives() {
            ensure!(
                p.mode() == gltf::mesh::Mode::Triangles,
                "Expected triangle mesh"
            );
            let reader = p.reader(|b| Some(&buffers[b.index()]));
            let positions: Vec<_> = reader
                .read_positions()
                .context("Missing positions")?
                .collect();
            let base = p.material().pbr_metallic_roughness().base_color_factor();
            let colors = reader
                .read_colors(0)
                .map(|c| c.into_rgb_f32().collect::<Vec<_>>());
            let indices: Vec<_> = reader
                .read_indices()
                .map(|r| r.into_u32().collect())
                .unwrap_or_else(|| (0..positions.len() as u32).collect());
            ensure!(indices.len().is_multiple_of(3), "Incomplete face");
            for face in indices.chunks_exact(3) {
                let mut points = [[0.; 3]; 3];
                for (i, id) in face.iter().enumerate() {
                    let [x, y, z] = positions
                        .get(*id as usize)
                        .copied()
                        .context("Invalid index")?;
                    let v = transform(world, [x, y, z, 1.]);
                    points[i] = [v[0] as f64, v[1] as f64, v[2] as f64];
                }
                let tint = colors
                    .as_ref()
                    .and_then(|v| v.get(face[0] as usize))
                    .copied()
                    .unwrap_or([1.; 3]);
                let color = std::array::from_fn(|i| {
                    let c = (base[i] * tint[i]).clamp(0., 1.);
                    let srgb = if c <= 0.0031308 {
                        12.92 * c
                    } else {
                        1.055 * c.powf(1. / 2.4) - 0.055
                    };
                    (srgb * 255.).round() as u8
                });
                m.triangle(points, color)?;
            }
        }
    }
    Ok(())
}
fn read(path: &Path) -> Result<Vec<u8>> {
    let mut buf = vec![];
    ensure!(path.is_file(), "Expected regular file");
    fs::File::open(path)?
        .take(BYTES as u64 + 1)
        .read_to_end(&mut buf)?;
    ensure!(buf.len() <= BYTES, "File exceeds 32 MiB");
    Ok(buf)
}
pub fn load(path: &Path) -> Result<Model> {
    let bytes = read(path)?;
    let mut m = Model(vec![], vec![0]);
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "obj" => obj(&mut m, std::str::from_utf8(&bytes)?)?,
        "stl" => stl(&mut m, &bytes)?,
        "gltf" | "glb" => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            gltf(&mut m, &bytes, path.parent().unwrap())
        }))
        .map_err(|_| anyhow::anyhow!("Invalid glTF"))??,
        _ => bail!("Use OBJ, STL, glTF or GLB"),
    }
    ensure!(!m.0.is_empty(), "No triangles");
    if m.1.last() == Some(&m.0.len()) {
        m.1.pop();
    }
    Ok(m)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups() -> Result<()> {
        let mut m = Model(vec![], vec![0]);
        obj(
            &mut m,
            "v 0 0 0\nv 1 0 0\nv 0 1 0\nf -3 -2 -1\ng second\nf 1 2 3",
        )?;
        m.modify(1, 'x');
        assert_eq!(m.0[0].0[0][0], 0.1);
        assert_eq!(m.0[1].0[0][0], 0.);
        assert!(obj(&mut m, "f 1 2 8").is_err());
        Ok(())
    }
    #[test]
    fn roundtrip() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut m = Model(vec![], vec![0]);
        stl(
            &mut m,
            b"solid\n vertex 0 0 0\n vertex 1 0 0\n vertex 0 1 0\nendsolid",
        )?;
        for ext in ["gltf", "obj", "stl"] {
            let p = d.path().join(format!("face.{ext}"));
            fs::write(&p, crate::model_export::bytes(&m, ext)?)?;
            let other = load(&p)?;
            assert_eq!(m.0[0].0, other.0[0].0);
        }
        Ok(())
    }
}
