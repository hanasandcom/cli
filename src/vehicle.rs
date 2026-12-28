// Build connected body panels from transverse sections, with separate glass,
// wheel, light and trim geometry. All dimensions are in metres, Y up.
use crate::chat::Message;
use serde_json::{json, Value};
fn shell(rows: &[[f64; 5]], color: &str) -> Value {
    let mut vertices = vec![];
    let mut faces = vec![];
    for (n, &[x, base, waist, top, width]) in rows.iter().enumerate() {
        let i = n * 6;
        vertices.extend([
            [x, base, width * 0.9],
            [x, waist, width],
            [x, top, width * 0.82],
            [x, top, -width * 0.82],
            [x, waist, -width],
            [x, base, -width * 0.9],
        ]);
        if n > 0 {
            for k in 0..6 {
                let a = i + k;
                let b = i + (k + 1) % 6;
                faces.extend([[a - 6, b - 6, b], [a - 6, b, a]]);
            }
        }
    }
    let end = vertices.len() - 6;
    for i in 1..5 {
        faces.extend([[0, i + 1, i], [end, end + i, end + i + 1]]);
    }
    json!({"type":"mesh","vertices":vertices,"faces":faces,"color":color})
}
pub fn build(subject: &str) -> Option<Message> {
    let lower = subject.to_lowercase();
    let words: Vec<_> = lower.split(|c: char| !c.is_alphanumeric()).collect();
    let has = |names: &[&str]| names.iter().any(|s| words.contains(s));
    if !has(&[
        "car",
        "coupe",
        "coupé",
        "sportsbil",
        "bil",
        "bilen",
        "sedan",
        "suv",
        "hatchback",
    ]) {
        return None;
    }
    let paint = [
        (["blue", "blå"], "#197AE8"),
        (["white", "hvit"], "#E8EAF2"),
        (["green", "grønn"], "#1AAC70"),
        (["yellow", "gul"], "#FFCF19"),
        (["orange", "oransje"], "#FF690B"),
        (["black", "svart"], "#242634"),
        (["silver", "sølv"], "#AABBCC"),
        (["purple", "lilla"], "#9657FF"),
    ]
    .into_iter()
    .find(|(names, _)| has(names))
    .map_or("#E33339", |(_, c)| c);
    let tall = has(&["suv", "hatchback"]);
    let roof = if tall {
        1.63
    } else if has(&["sedan"]) {
        1.46
    } else {
        1.22
    };
    let rear = if tall { -1.84 } else { -1.05 };
    let mut objects = vec![
        shell(
            &[
                [-2.2, 0.29, 0.67, 0.78, 0.82],
                [-1.42, 0.2, 0.74, 0.91, 0.96],
                [-0.2, 0.2, 0.69, 0.8, 0.89],
                [1.38, 0.2, 0.69, 0.83, 0.97],
                [2.23, 0.26, 0.49, 0.62, 0.84],
            ],
            paint,
        ),
        shell(
            &[
                [-2.02, 0.72, 0.8, 0.83, 0.77],
                [rear, 0.7, 0.84, roof - 0.04, 0.81],
                [0.09, 0.69, 0.8, roof, 0.81],
                [1.14, 0.68, 0.77, 0.8, 0.8],
            ],
            "#28526C",
        ),
        json!({"type":"box","size":[0.16-rear,0.055,1.32],"position":[(rear+0.1)/2.,roof,0],"color":paint}),
        json!({"type":"box","size":[0.05,0.18,1.12],"position":[2.22,0.37,0],"color":"#161923"}),
    ];
    for side in [-1., 1.] {
        for x in [-1.44, 1.42] {
            for (d, depth, z, c) in [
                (0.76, 0.26, 0.92, "#171B20"),
                (0.53, 0.045, 1.05, "#D0D8E1"),
                (0.39, 0.05, 1.055, "#343D48"),
                (0.14, 0.05, 1.065, paint),
            ] {
                objects.push(json!({"type":"cylinder","position":[x,0.38,side*z],"size":[d,depth,d],"rotation":[90,0,0],"color":c}));
            }
            for a in [0, 60, 120] {
                objects.push(json!({"type":"box","position":[x,0.38,side*1.083],"size":[0.46,0.044,0.014],"rotation":[0,0,a],"color":"#B0BECB"}));
            }
        }
        for (x, y, z, l, h, w, c) in [
            (2.15, 0.54, 0.64, 0.2, 0.08, 0.34, "#FEF4DA"),
            (-2.16, 0.67, 0.67, 0.12, 0.1, 0.32, "#FF3427"),
            (0., 0.23, 0.88, 2.18, 0.09, 0.11, "#242936"),
            (-0.49, 0.86, 0.83, 0.19, 0.04, 0.045, "#CAD9DB"),
            (0.65, 0.88, 0.92, 0.18, 0.1, 0.28, paint),
        ] {
            objects.push(json!({"type":"box","position":[x,y,z*side],"size":[l,h,w],"color":c}));
        }
    }
    let mut m = Message::new("assistant", "3D preview · Locally generated vehicle".into());
    m.preview = Some(json!({"version":1,"sections":[{"type":"scene3d","objects":objects}]}));
    Some(m)
}
#[test]
fn car_card() {
    let card = build("a blue sports car").unwrap().preview.unwrap();
    assert_eq!(card["sections"][0]["objects"][0]["color"], "#197AE8");
    assert!(crate::preview::render(&card).len() > 40);
    assert!(build("cart").is_none());
}
