//! A face of a contour flange's sheet is saved by the model's name for it (#20235), as a base
//! flange's is since `v62/sheet-face-names.rs`. 0.44 and older saved the sheet's own name for the
//! face a sketch or a plane is attached to, `sheet:<body>:<panel>:<side>`, and counted the panels
//! along the profile: `base` is its first line, and `#<i>` the line after its bend `i`, from 0,
//! where every arc and every corner of two lines is a bend. `v62` left these names, so the first
//! edit that moved the panel lost the attachment. The profile's order is the one 0.44 read, from
//! the free end of the first picked curve that has one ([`SolvedSketch::chain_order`]).
//!
//! As a design opens, each such name of a contour flange `F<f>`'s panel on line `<line>` is the
//! model's: `bottom`, the face the profile was drawn on, is `F<f>:top:<line>`, and `top`, a
//! thickness into the material, is `F<f>:bottom:<line>`. Designs that newer versions saved again
//! kept the old names, and take the new ones too. Left are a rim, named by its place in the
//! outline, the unfolded sheet (`flat`), a body two features keep the name of or a conversion
//! converts, and a flange whose profile now lies elsewhere in its thickness (`orientation`). The
//! last release warns about the newer format number, opens the design and reads these names.
//!
//! The order needs the profile's sketch, another feature, so the step takes the design's text. It
//! holds only the parts that have such a name as JSON values, one at a time.
use crate::{DocError, Result, SolvedSketch};
use serde_json::{Value, value::RawValue};
use solidcraft_sketch::Sketch;
use std::collections::HashMap;

/// Maximum JSON recursion depth when rewriting face names.
const MAX_DEPTH: usize = 128;

/// What the step reads of every feature.
#[derive(serde::Deserialize)]
struct Fields<'a> {
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow, rename = "type")]
    kind: Option<&'a RawValue>,
    #[serde(borrow)]
    sketch: Option<&'a RawValue>,
    #[serde(borrow)]
    curves: Option<&'a RawValue>,
    #[serde(borrow)]
    orientation: Option<&'a RawValue>,
    #[serde(borrow)]
    body: Option<&'a RawValue>,
    #[serde(borrow)]
    body_names: Option<&'a RawValue>,
}

/// A field of a feature as a `T`: `None` where it isn't there or is something else.
fn field<'a, T: serde::Deserialize<'a>>(value: Option<&'a RawValue>) -> Option<T> {
    serde_json::from_str(value?.get()).ok()
}

/// A contour flange's panels by their old names, each with the id of the line it was drawn on.
struct Contour {
    feature: u64,
    panels: HashMap<String, String>,
}

impl Contour {
    /// `None` where the saved profile is no open chain of lines and arcs.
    fn read(feature: u64, sketch: &Sketch, curves: &[String]) -> Option<Self> {
        let (mut panels, mut bends, mut after_line) = (HashMap::new(), 0usize, false);
        for id in SolvedSketch::chain_order_in(sketch, curves).ok()? {
            let curve = sketch.curves.get(sketch.curve_index(&id)?)?;
            let line = matches!(curve.kind, solidcraft_sketch::CurveKind::Line { .. });
            if !line && !matches!(curve.kind, solidcraft_sketch::CurveKind::Arc { .. }) {
                return None;
            }
            // An arc is a bend itself, and so is the corner between two lines.
            bends += usize::from(!line || after_line);
            if line {
                panels.insert(bends.checked_sub(1).map_or_else(|| "base".into(), |bend| format!("#{bend}")), id);
            }
            after_line = line;
        }
        Some(Self { feature, panels })
    }
}

/// The contour flanges whose sheets' faces the design may name, by the body each one makes.
fn contours(features: &[&RawValue]) -> HashMap<String, Contour> {
    let features: Vec<Fields> = features.iter().filter_map(|f| serde_json::from_str(f.get()).ok()).collect();
    // The one contour flange that keeps each body's name: `None` once another feature keeps it too, or converts it.
    let mut keepers: HashMap<String, Option<&Fields>> = HashMap::new();
    let mut sketches: HashMap<u64, &RawValue> = HashMap::new();
    for f in &features {
        let kind: Option<String> = field(f.kind);
        match kind.as_deref() {
            Some("sketch") => {
                if let (Some(id), Some(sketch)) = (field(f.id), f.sketch) {
                    sketches.entry(id).or_insert(sketch);
                }
            }
            Some("sheet_convert") => {
                if let Some(body) = field(f.body) {
                    keepers.insert(body, None);
                }
            }
            _ => {}
        }
        let contour = kind.as_deref() == Some("sheet_contour");
        for name in field::<Vec<String>>(f.body_names).unwrap_or_default() {
            keepers.entry(name).and_modify(|kept| *kept = None).or_insert(contour.then_some(f));
        }
    }
    let read = |f: &Fields| {
        if !matches!(field::<String>(f.orientation).as_deref(), None | Some("side1")) {
            return None;
        }
        let sketch: Sketch = field(sketches.get(&field(f.sketch)?).copied())?;
        Contour::read(field(f.id)?, &sketch, &field::<Vec<String>>(f.curves)?)
    };
    keepers.into_iter().filter_map(|(body, kept)| Some((body, read(kept?)?))).collect()
}

/// The model's name for the face the sheet's own name `name` names, on a panel of one of `contours`.
fn renamed(name: &str, contours: &HashMap<String, Contour>) -> Option<String> {
    let (body, face) = crate::sheet::split_sheet_face_name(name)?;
    let (panel, side) = face.rsplit_once(':')?;
    let side = match side {
        "bottom" => "top",
        "top" => "bottom",
        _ => return None,
    };
    let contour = contours.get(body)?;
    Some(format!("F{}:{side}:{}", contour.feature, contour.panels.get(panel)?))
}

/// Each name of a face in `v` through [`renamed`]: a feature's `face_names`, and the `name` of
/// every face reference (tagged `"type": "face"`, picked `at` a point). Whether one changed.
fn rename_faces(v: &mut Value, contours: &HashMap<String, Contour>, depth: usize) -> Result<bool> {
    if depth > MAX_DEPTH {
        return Err(DocError::Invalid("damaged design: nested too deeply".into()));
    }
    let rename = |n: &mut Value| {
        let new = n.as_str().and_then(|name| renamed(name, contours));
        new.map(|new| *n = Value::String(new)).is_some()
    };
    let mut changed = false;
    match v {
        Value::Object(o) => {
            let reference = o.get("type").and_then(Value::as_str) == Some("face") && o.contains_key("at");
            for (key, x) in o.iter_mut() {
                changed |= match x {
                    Value::Array(names) if key == "face_names" => names.iter_mut().fold(false, |any, n| rename(n) | any),
                    Value::String(_) if reference && key == "name" => rename(x),
                    _ => rename_faces(x, contours, depth + 1)?,
                };
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                changed |= rename_faces(x, contours, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

pub const TEXT_WORDS: &[&str] = &["sheet_contour"];

pub fn text_step(text: &str, _applied: Option<&[String]>) -> Result<Option<String>> {
    // With an escape, a name may be spelled another way.
    let mentions = |part: &str| part.contains("\"sheet:") || part.contains("\\u");
    if !mentions(text) {
        return Ok(None);
    }
    // Anything but a design with a list of features is refused by its reader, which says so.
    let Ok(fields) = serde_json::from_str::<HashMap<String, &RawValue>>(text) else { return Ok(None) };
    let Some(features) = fields.get("features").and_then(|list| serde_json::from_str::<Vec<&RawValue>>(list.get()).ok()) else {
        return Ok(None);
    };
    let contours = contours(&features);
    if contours.is_empty() {
        return Ok(None);
    }
    let rest = fields.iter().filter(|(key, _)| key.as_str() != "features").map(|(_, value)| *value);
    // Each part is a slice of the design's text: where it starts is how far into it it is.
    let start = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize;
    let mut parts: Vec<&str> = features.iter().copied().chain(rest).map(RawValue::get).filter(|part| mentions(part)).collect();
    parts.sort_by_key(|part| start(part));
    let (mut out, mut copied) = (String::new(), 0);
    for part in parts {
        let mut value = crate::format::value_to_upgrade(part, crate::format::feature_budget(part.len()))?;
        if rename_faces(&mut value, &contours, 0)? {
            out.push_str(&text[copied..start(part)]);
            out.push_str(&value.to_string());
            copied = start(part) + part.len();
        }
    }
    if copied == 0 {
        return Ok(None);
    }
    out.push_str(&text[copied..]);
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use serde_json::{Value, json};

    fn face(name: &str) -> Value {
        json!({"type": "face", "plane": {}, "at": [0, 0, 0], "name": name})
    }

    /// A U of lines l1 (up), l2 (across), l3 (down); then l4, the arc a1 and l5, a hook.
    fn sketch() -> Value {
        let point = |id: &str, x: f64, y: f64| json!({"id": id, "pos": [x, y], "fixed": false});
        let line = |id: &str, a: u32, b: u32| json!({"id": id, "type": "line", "a": a, "b": b, "construction": false});
        json!({
            "points": [
                point("origin", 0.0, 0.0), point("p1", 0.0, 20.0), point("p2", 40.0, 20.0), point("p3", 40.0, 0.0),
                point("p4", 100.0, 0.0), point("p5", 120.0, 0.0), point("p6", 120.0, 20.0), point("p7", 100.0, 20.0), point("c", 120.0, 10.0),
            ],
            "curves": [
                line("l1", 0, 1), line("l2", 1, 2), line("l3", 2, 3), line("l4", 4, 5),
                {"id": "a1", "type": "arc", "c": 8, "a": 5, "b": 6, "construction": false},
                line("l5", 6, 7),
            ],
            "constraints": [], "counters": {},
        })
    }

    fn design(features: Vec<Value>) -> String {
        let mut all = vec![json!({"id": 1, "name": "Sketch1", "type": "sketch", "plane": {"type": "origin", "name": "XZ"}, "sketch": sketch()})];
        all.extend(features);
        json!({"features": all, "joints": [{"on": face("sheet:U:#1:top")}]}).to_string()
    }

    fn contour(id: u64, body: &str, curves: Value) -> Value {
        json!({"id": id, "name": "Contour", "type": "sheet_contour", "sketch": 1, "curves": curves, "distance": "50", "body_names": [body]})
    }

    fn upgraded(text: &str) -> Option<Value> {
        super::text_step(text, None).unwrap().map(|text| serde_json::from_str(&text).unwrap())
    }

    /// #20235: the names 0.44.1 gave the panels of the issue's flange, and those after an arc.
    #[test]
    fn the_faces_of_a_contour_flanges_panels_take_the_models_names() {
        let v = upgraded(&design(vec![
            contour(2, "U", json!(["l1", "l2", "l3"])),
            // Picked from the other end: that one is the base.
            contour(3, "Turned", json!(["l3", "l2", "l1"])),
            contour(4, "Hook", json!(["l4", "a1", "l5"])),
            json!({"id": 5, "name": "sheet:U:base:top", "type": "sketch", "plane": face("sheet:U:base:bottom")}),
            json!({"id": 6, "type": "sketch", "plane": {"type": "offset", "base": face("sheet:U:#0:top"), "distance": "5"}}),
            json!({"id": 7, "type": "hole", "face_names": [
                "sheet:U:#1:bottom", "sheet:Turned:base:bottom", "sheet:Turned:#1:bottom", "sheet:Hook:base:top", "sheet:Hook:#0:bottom",
            ]}),
            // Left: a panel the profile has not, a rim, the flat, another feature's panel.
            json!({"id": 8, "type": "hole", "face_names": ["sheet:U:#2:top", "sheet:U:base:rim.edge0", "sheet:U:flat:top", "sheet:U:F9.0:top", ""]}),
        ]))
        .unwrap();
        let f = &v["features"];
        assert_eq!(f[4]["plane"]["name"], "F2:top:l1");
        assert_eq!(f[4]["name"], "sheet:U:base:top", "a feature's own name is no face's");
        assert_eq!(f[5]["plane"]["base"]["name"], "F2:bottom:l2");
        assert_eq!(f[6]["face_names"], json!(["F2:top:l3", "F3:top:l3", "F3:top:l1", "F4:bottom:l4", "F4:top:l5"]));
        assert_eq!(f[7]["face_names"], json!(["sheet:U:#2:top", "sheet:U:base:rim.edge0", "sheet:U:flat:top", "sheet:U:F9.0:top", ""]));
        assert_eq!(v["joints"][0]["on"]["name"], "F2:bottom:l3", "outside the timeline too");
    }

    #[test]
    fn a_panel_the_design_does_not_say_the_line_of_keeps_its_name() {
        let on = json!({"id": 9, "type": "sketch", "plane": face("sheet:U:base:bottom")});
        let u = || contour(2, "U", json!(["l1", "l2", "l3"]));
        assert!(upgraded(&design(vec![u(), on.clone()])).is_some());
        let mut center = u();
        center["orientation"] = json!("center");
        for features in [
            vec![u(), contour(3, "U", json!(["l4"]))],
            vec![u(), json!({"id": 3, "type": "join", "body_names": ["U"]})],
            vec![json!({"id": 3, "type": "sheet_convert", "body": "U"}), u()],
            vec![center],
            // Two lines that don't meet, a curve that is gone, no curves, and a sketch that is gone.
            vec![contour(2, "U", json!(["l1", "l3"]))],
            vec![contour(2, "U", json!(["l1", "l9"]))],
            vec![contour(2, "U", json!([]))],
            vec![json!({"id": 2, "type": "sheet_contour", "sketch": 7, "curves": ["l1"], "body_names": ["U"]})],
        ] {
            assert_eq!(upgraded(&design(features.into_iter().chain([on.clone()]).collect())), None);
        }
        for damaged in ["[]", "{\"features\": 3, \"x\": \"sheet:\"}", "sheet_contour \"sheet:"] {
            assert_eq!(super::text_step(damaged, None).unwrap(), None);
        }
    }

    /// #20235: the issue's flange with a hole's sketch on its third panel, as 0.44.1 saved it, and as
    /// a later version that kept the old name did. It opens with today's name, and the sketch goes
    /// along when the profile gets wider.
    #[test]
    fn a_sketch_on_a_contour_flange_saved_by_0_44_follows_its_panel() {
        let point = |id: &str, x: f64, y: f64, fixed: bool| json!({"id": id, "pos": [x, y], "fixed": fixed});
        let line = |id: &str, a: u32| json!({"id": id, "type": "line", "a": a, "b": a + 1, "construction": false});
        let saved = |format: &str, width: f64| {
            json!({
                "format": format, "name": "U", "units": "mm", "params": [], "next_id": 4,
                "features": [
                    {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch", "plane": {"type": "origin", "name": "XZ"}, "sketch": {
                        "points": [point("origin", 0.0, 0.0, true), point("p1", 0.0, 0.0, false), point("p2", 0.0, 20.0, false), point("p3", width, 20.0, false), point("p4", width, 0.0, false)],
                        "curves": [line("l1", 1), line("l2", 2), line("l3", 3)], "constraints": [], "counters": {"l": 3, "p": 4},
                    }},
                    {"id": 2, "name": "ContourFlange1", "suppressed": false, "type": "sheet_contour", "sketch": 1, "curves": ["l1", "l2", "l3"], "distance": "50", "body_names": ["Body1"]},
                    {"id": 3, "name": "Sketch2", "suppressed": false, "type": "sketch", "plane": {
                        "type": "face", "name": "sheet:Body1:#1:bottom", "at": [40.0, 25.0, -10.0],
                        "plane": {"origin": [40.0, 0.0, 0.0], "x_dir": [0.0, 0.0, 1.0], "y_dir": [0.0, -1.0, 0.0]},
                    }, "sketch": {"points": [point("origin", 0.0, 0.0, true)], "curves": [], "constraints": []}},
                ],
            })
            .to_string()
        };
        for format in ["solidcraft/61", "solidcraft/99"] {
            for width in [40.0, 50.0] {
                let doc = crate::format::read(&saved(format, width)).unwrap();
                let crate::FeatureKind::Sketch { plane: crate::PlaneRef::Face { name, .. }, .. } = &doc.features[2].kind else { panic!("{:?}", doc.features[2]) };
                assert_eq!(name.as_deref(), Some("F2:top:l3"), "{format}");
                let mut model = crate::Model::new();
                model.evaluate(&doc);
                assert!(model.results.iter().all(|r| r.error.is_none()), "{format}, {width} wide: {:?}", model.results);
                let x = model.state().sketch(3).unwrap().plane.origin.x;
                assert!((x - width).abs() < 1e-9, "{format}, {width} wide: the sketch lies at {x}");
            }
        }
    }

    /// Such a design opens however large it is: a crafted one of many contour flanges' sketches takes
    /// more memory as JSON values than an older design may.
    #[test]
    fn a_large_design_with_a_contour_flange_opens() {
        const LINES: usize = 5_000;
        let mut large = json!({"points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}], "curves": [], "constraints": []});
        for i in 0..LINES {
            let (x, y) = ((i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0);
            for (k, end) in [[x, y], [x + 1.234567, y + 0.5]].into_iter().enumerate() {
                large["points"].as_array_mut().unwrap().push(json!({"id": format!("p{}", 2 * i + k + 1), "pos": end, "fixed": false}));
            }
            large["curves"].as_array_mut().unwrap().push(json!({"id": format!("l{}", i + 1), "type": "line", "a": 2 * i + 1, "b": 2 * i + 2, "construction": false}));
        }
        let large = large.to_string();
        let small = design(vec![contour(2, "U", json!(["l1", "l2", "l3"])), json!({"id": 3, "type": "sketch", "plane": face("sheet:U:base:bottom")})]);
        let sketches: String = (100..118).map(|id| format!(r#",{{"id":{id},"type":"sketch","sketch":{large}}}"#)).collect();
        let end = small.rfind("],\"joints\"").unwrap();
        let text = format!("{}{sketches}{}", &small[..end], &small[end..]);
        assert!(crate::json_budget::from_str_bounded(&text, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "larger than an older design may be");
        let out = super::text_step(&text, None).unwrap().unwrap();
        assert!(out.contains(r#""name":"F2:top:l1""#) && !out.contains("sheet:U:base:bottom"));
        assert!(out.contains(&sketches), "every other part is as it was");
    }
}
