use crate::preview::Model;
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;
use std::{io::Write, path::Path};

fn normal([a, b, c]: [[f64; 3]; 3]) -> Option<[f64; 3]> {
    let mut n = std::array::from_fn(|i| {
        let j = (i + 1) % 3;
        let k = (i + 2) % 3;
        (b[j] - a[j]) * (c[k] - a[k]) - (b[k] - a[k]) * (c[j] - a[j])
    });
    let len = n.iter().map(|v| v * v).sum::<f64>().sqrt();
    if len == 0. {
        return None;
    }
    for x in &mut n {
        *x /= len;
    }
    Some(n)
}

pub(crate) fn bytes(model: &Model, ext: &str) -> Result<Vec<u8>> {
    ensure!(
        matches!(ext, "obj" | "stl" | "gltf"),
        "Use .obj, .stl or .gltf"
    );
    let mut out = Vec::new();
    if ext == "stl" {
        out.resize(84, 0);
    }
    let mut count = 0u32;
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for &(tri, rgb) in &model.0 {
        let Some(n) = normal(tri) else { continue };
        if ext == "stl" {
            for x in n.into_iter().chain(tri.into_iter().flatten()) {
                out.extend((x as f32).to_le_bytes());
            }
            out.extend([0; 2]);
        } else if ext == "obj" {
            for [x, y, z] in tri {
                writeln!(out, "v {x} {y} {z}")?;
            }
            let i = count * 3 + 1;
            writeln!(out, "f {i} {} {}", i + 1, i + 2)?;
        } else {
            for p in tri {
                for (i, v) in p.into_iter().enumerate() {
                    let v = v as f32;
                    min[i] = min[i].min(v);
                    max[i] = max[i].max(v);
                    out.extend(v.to_le_bytes());
                }
                for c in rgb {
                    let c = c as f32 / 255.;
                    let linear = if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    };
                    out.extend(linear.to_le_bytes());
                }
            }
        }
        count += 1;
    }
    ensure!(count != 0, "No drawable faces");
    if ext == "stl" {
        out[80..84].copy_from_slice(&count.to_le_bytes());
    }
    if ext == "gltf" {
        let uri = format!(
            "data:application/octet-stream;base64,{}",
            STANDARD.encode(&out)
        );
        return Ok(serde_json::to_vec(&json!({
            "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"mesh":0}],
            "materials":[{"doubleSided":true,"pbrMetallicRoughness":{"metallicFactor":0}}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0,"COLOR_0":1},"material":0}]}],
            "buffers":[{"byteLength":out.len(),"uri":uri}],
            "bufferViews":[{"buffer":0,"byteLength":out.len(),"byteStride":24,"target":34962}],
            "accessors":[
              {"bufferView":0,"componentType":5126,"count":count*3,"type":"VEC3","min":min,"max":max},
              {"bufferView":0,"byteOffset":12,"componentType":5126,"count":count*3,"type":"VEC3"}
            ]
        }))?);
    }
    Ok(out)
}

pub fn save(model: &Model, path: &Path) -> Result<()> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    ensure!(!path.try_exists()?, "File exists");
    let data = bytes(model, &ext)?;
    crate::checkpoints::change(path, None, Some(&data))?;
    println!("Saved {path:?}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn box_roundtrip() -> Result<()> {
        let model = Model::new(&[
            json!({"type":"box","size":[2,4,6],"position":[1,0,0],"color":"#cc3300"}),
        ])
        .unwrap();
        let stl = bytes(&model, "stl")?;
        assert_eq!(stl.len(), 84 + 16 * 50);
        assert_eq!(&stl[80..84], &16u32.to_le_bytes());
        let obj = String::from_utf8(bytes(&model, "obj")?)?;
        assert_eq!(obj.lines().filter(|s| s.starts_with("f ")).count(), 16);
        let gltf: serde_json::Value = serde_json::from_slice(&bytes(&model, "gltf")?)?;
        let data = STANDARD.decode(
            gltf["buffers"][0]["uri"]
                .as_str()
                .unwrap()
                .split_once(',')
                .unwrap()
                .1,
        )?;
        assert_eq!(data.len(), 48 * 24);
        assert_eq!(gltf["accessors"][0]["max"], json!([2.0, 2.0, 3.0]));
        assert!(bytes(&model, "exe").is_err());
        Ok(())
    }
}
