use crate::chat::Message;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
pub fn prompt(text: &str) -> Value {
    json!({"action":"complete","maxTokens":650,"prompt":format!("{}{}",r##"Design a small recognizable 3D model for the following request. Output ONLY one JSON object {"title":"short title","parts":[["box","#336699",0,0,0,4,1,2,0,0,0]]}. Each row has exactly 11 entries: shape (box, cylinder, cone or sphere), #RRGGBB, center X Y Z, full size X Y Z before rotation, rotations X Y Z degrees. Y is up. Camera at 4,3,7. A wheel facing viewer uses cylinder size 1,0.25,1 and rotation 90,0,0. Align parts so they touch. Use 5 to 9 parts. No tools. Request: "##,text)})
}
pub fn parse(raw: &str) -> Result<Message> {
    let raw = raw
        .trim()
        .trim_start_matches("```json")
        .trim_matches('`')
        .trim();
    let data: Value = serde_json::from_str(raw).context("Model returned an invalid 3D scene")?;
    let parts = data["parts"].as_array().context("No 3D parts returned")?;
    ensure!((1..=96).contains(&parts.len()), "Invalid 3D object count");
    let mut objects = Vec::new();
    for row in parts {
        let v = row.as_array().context("Invalid 3D part")?;
        ensure!(
            matches!(v.len(), 8 | 11)
                && matches!(v[0].as_str(), Some("box" | "cylinder" | "sphere" | "cone")),
            "Unsupported part"
        );
        ensure!(
            v[1].as_str().is_some_and(|c| c.len() == 7
                && c.starts_with('#')
                && c[1..].bytes().all(|b| b.is_ascii_hexdigit())),
            "Invalid color"
        );
        ensure!(
            v[2..]
                .iter()
                .all(|n| n.as_f64().is_some_and(|x| x.abs() <= 1000.))
                && v[5..8].iter().all(|n| n.as_f64().unwrap() > 0.),
            "Invalid dimensions"
        );
        let mut obj = json!({"type":v[0],"color":v[1],"position":v[2..5],"size":v[5..8]});
        if v.len() == 11 {
            obj["rotation"] = json!(v[8..11]);
        }
        objects.push(obj);
    }
    let title = data["title"]
        .as_str()
        .unwrap_or("Model")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut message = Message::new(
        "assistant",
        format!(
            "3D preview · {}",
            title.chars().take(100).collect::<String>()
        ),
    );
    message.preview = Some(json!({"version":1,"sections":[{"type":"scene3d","objects":objects}]}));
    Ok(message)
}
#[test]
fn safe_geometry() {
    let sample = r##"{"parts":[["box","#336699",0,0,0,4,1,2,0,0,0]]}"##;
    assert!(parse(sample).unwrap().preview.is_some());
    assert!(parse(&sample.replace("4,1", "4,-1")).is_err());
    assert!(parse(&sample.replace("box", "run")).is_err());
}
