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
//! thickness into the material, is `F<f>:bottom:<line>`. Left are a rim, named by its place in the
//! outline, the unfolded sheet (`flat`), a body two features keep the name of or a conversion
//! converts, and a flange whose profile now lies elsewhere in its thickness (`orientation`). The
//! last release warns about the newer format number, opens the design and reads these names.
//!
//! Designs that newer versions saved again kept the old names, but their profile may have been
//! changed since the panels were counted. In them each feature lists the old names it has with a
//! saved place (`old_cap_names`, as for the caps of `v102/old-cap-names.rs`), and once the design is
//! evaluated each gets the name of the face at its place ([`crate::old_panel_names::renamed`]).
//! Nothing is worked out here. A name saved with no place is left.
//!
//! The order needs the profile's sketch, another feature, so the step takes the design's text. It
//! holds only the parts that have such a name as JSON values, one at a time.
use crate::Result;
use crate::old_panel_names::{Contour, Keeps, Panel, keepers, place, rename_faces};
use serde_json::{Value, value::RawValue};
use solidcraft_sketch::Sketch;
use std::collections::{BTreeSet, HashMap};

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

/// The contour flanges whose sheets' faces the design may name, by the body each one makes.
fn contours(features: &[&RawValue]) -> HashMap<String, Contour> {
    let features: Vec<Fields> = features.iter().filter_map(|f| serde_json::from_str(f.get()).ok()).collect();
    let mut sketches: HashMap<u64, &RawValue> = HashMap::new();
    let kept = keepers(features.iter().map(|f| {
        let keeps = match field::<String>(f.kind).as_deref() {
            Some("sketch") => {
                if let (Some(id), Some(sketch)) = (field(f.id), f.sketch) {
                    sketches.entry(id).or_insert(sketch);
                }
                Keeps::Other
            }
            Some("sheet_contour") => Keeps::Contour(f),
            Some("sheet_convert") => field(f.body).map_or(Keeps::Other, Keeps::Converts),
            _ => Keeps::Other,
        };
        (field(f.body_names).unwrap_or_default(), keeps)
    }));
    let read = |f: &Fields| {
        let sketch: Sketch = field(sketches.get(&field(f.sketch)?).copied())?;
        Contour::read(field(f.id)?, field::<String>(f.orientation).as_deref(), &sketch, &field::<Vec<String>>(f.curves)?)
    };
    kept.into_iter().filter_map(|(body, f)| Some((body, read(f)?))).collect()
}

/// Have the feature `v` list the old names of panels it has with their places. Whether it has one.
fn mark(v: &mut Value, contours: &HashMap<String, Contour>) -> Result<bool> {
    let mut found = BTreeSet::new();
    rename_faces(v, 0, &mut |name, face| {
        if face.and_then(place).is_some() && Panel::of(contours, name).is_some() {
            found.insert(name.to_owned());
        }
        None
    })?;
    let Some(fields) = v.as_object_mut().filter(|_| !found.is_empty()) else { return Ok(false) };
    if let Some(listed) = fields.get("old_cap_names").and_then(Value::as_array) {
        found.extend(listed.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    fields.insert("old_cap_names".into(), found.into_iter().collect());
    Ok(true)
}

/// Whether 0.44 or older saved the design, before a sheet's faces took the model's names.
fn counted_as_saved(fields: &HashMap<String, &RawValue>, applied: Option<&[String]>) -> bool {
    let version = field::<String>(fields.get("format").copied()).and_then(|format| crate::format::DESIGN.version_of(&format));
    version.is_some_and(|version| crate::format::DESIGN.predates_change(version, applied, "sheet-face-names"))
}

pub const TEXT_WORDS: &[&str] = &["sheet_contour"];

pub fn text_step(text: &str, applied: Option<&[String]>) -> Result<Option<String>> {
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
    // Each part is a slice of the design's text: where it starts is how far into it it is.
    let start = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize;
    let counted = counted_as_saved(&fields, applied);
    let rest = fields.iter().filter(|(key, _)| counted && key.as_str() != "features").map(|(_, value)| *value);
    let mut parts: Vec<&str> = features.iter().copied().chain(rest).map(RawValue::get).filter(|part| mentions(part)).collect();
    parts.sort_by_key(|part| start(part));
    let (mut out, mut copied) = (String::new(), 0);
    for part in parts {
        let mut value = crate::format::value_to_upgrade(part, crate::format::feature_budget(part.len()))?;
        let changed =
            if counted { rename_faces(&mut value, 0, &mut |name, _| Panel::of(&contours, name)?.counted())? } else { mark(&mut value, &contours)? };
        if changed {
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
        json!({"format": "solidcraft/61", "features": all, "joints": [{"on": face("sheet:U:#1:top")}]}).to_string()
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

    /// The issue's flange, `width` wide, with a hole's sketch on its third panel, as 0.44.1 saved it.
    /// Its profile's curves are `curves`: `l0` ends where `l1` starts, and `l4` starts where `l3` ends.
    fn issue(format: &str, width: f64, curves: &[&str]) -> Value {
        let point = |id: &str, x: f64, y: f64, fixed: bool| json!({"id": id, "pos": [x, y], "fixed": fixed});
        let line = |id: &str, a: u32, b: u32| json!({"id": id, "type": "line", "a": a, "b": b, "construction": false});
        let lines = [("l1", 1, 2), ("l2", 2, 3), ("l3", 3, 4), ("l0", 5, 1), ("l4", 4, 6)];
        json!({
            "format": format, "name": "U", "units": "mm", "params": [], "next_id": 4,
            "features": [
                {"id": 1, "name": "Sketch1", "suppressed": false, "type": "sketch", "plane": {"type": "origin", "name": "XZ"}, "sketch": {
                    "points": [
                        point("origin", 0.0, 0.0, true), point("p1", 0.0, 0.0, false), point("p2", 0.0, 20.0, false), point("p3", width, 20.0, false),
                        point("p4", width, 0.0, false), point("p5", -20.0, 0.0, false), point("p6", width + 20.0, 0.0, false),
                    ],
                    "curves": lines.iter().filter(|(id, ..)| curves.contains(id)).map(|(id, a, b)| line(id, *a, *b)).collect::<Vec<_>>(),
                    "constraints": [], "counters": {"l": 4, "p": 6},
                }},
                {"id": 2, "name": "ContourFlange1", "suppressed": false, "type": "sheet_contour", "sketch": 1, "curves": curves, "distance": "50", "body_names": ["Body1"]},
                {"id": 3, "name": "Sketch2", "suppressed": false, "type": "sketch", "plane": {
                    "type": "face", "name": "sheet:Body1:#1:bottom", "at": [40.0, 25.0, -10.0],
                    "plane": {"origin": [40.0, 0.0, 0.0], "x_dir": [0.0, 0.0, 1.0], "y_dir": [0.0, -1.0, 0.0]},
                }, "sketch": {"points": [point("origin", 0.0, 0.0, true)], "curves": [], "constraints": []}},
            ],
        })
    }

    const OLD: &str = "sheet:Body1:#1:bottom";

    /// The face the sketch of `doc` is attached to.
    fn attached(doc: &crate::Document) -> &str {
        let crate::FeatureKind::Sketch { plane: crate::PlaneRef::Face { name, .. }, .. } = &doc.features[2].kind else {
            panic!("{:?}", doc.features[2])
        };
        name.as_deref().unwrap()
    }

    /// `design` as it opens, once it is evaluated, where its sketch is then attached to `face`. Read
    /// alone, one a version since 0.44 saved has the old name still, and lists it.
    fn opened(design: &Value, face: &str) -> crate::Document {
        let read = crate::format::read(&design.to_string()).unwrap();
        let counted = design["format"] == "solidcraft/61";
        let listed: &[&str] = if counted { &[] } else { &[OLD] };
        assert_eq!((attached(&read), read.features[2].old_cap_names.as_slice() == listed), (if counted { face } else { OLD }, true), "{design}");
        let doc = settled(&read).unwrap_or(read);
        assert_eq!((attached(&doc), doc.features[2].old_cap_names.len()), (face, 0), "{design}");
        assert!(settled(&doc).is_none(), "settled once");
        doc
    }

    /// `doc` with the names its evaluation settles.
    fn settled(doc: &crate::Document) -> Option<crate::Document> {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        crate::old_cap_names::renamed(doc, &model)
    }

    /// Where the sketch lies along x, or why it doesn't.
    fn sketch_at(doc: &crate::Document) -> Result<f64, String> {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        match model.results.iter().find_map(|r| r.error.clone()) {
            Some(error) => Err(error),
            None => Ok(model.state().sketch(3).unwrap().plane.origin.x),
        }
    }

    /// #20235: the issue's flange as 0.44.1 saved it, and as a later version that kept the old name
    /// did. It opens with today's name, and the sketch goes along when the profile gets wider.
    #[test]
    fn a_sketch_on_a_contour_flange_saved_by_0_44_follows_its_panel() {
        for format in ["solidcraft/61", "solidcraft/99"] {
            for width in [40.0, 50.0] {
                let doc = opened(&issue(format, width, &["l1", "l2", "l3"]), "F2:top:l3");
                let x = sketch_at(&doc).unwrap();
                assert!((x - width).abs() < 1e-9, "{format}, {width} wide: the sketch lies at {x}");
            }
        }
    }

    /// A line added to the profile in a later version that kept the old name, before its first or
    /// behind its last, moves no sketch to another panel. With one before the first the panels are
    /// counted from the other end, and the metal lies on the profile's other side: the sketch is
    /// reported, as one attached by today's name is, until the flange is flipped.
    #[test]
    fn a_sketch_stays_on_its_panel_when_the_profile_got_a_line_since() {
        for (added, flip) in [("l0", false), ("l0", true), ("l4", false)] {
            let mut design = issue("solidcraft/99", 40.0, &["l1", "l2", "l3", added]);
            design["features"][1]["flip"] = json!(flip);
            let mut doc = opened(&design, "F2:top:l3");
            if added == "l0" && !flip {
                assert!(sketch_at(&doc).unwrap_err().contains("`F2:top:l3` no longer exists as it was picked"));
                let crate::FeatureKind::SheetContour { flip, .. } = &mut doc.features[1].kind else { panic!("{:?}", doc.features[1]) };
                *flip = true;
            }
            let x = sketch_at(&doc).unwrap();
            assert!((x - 40.0).abs() < 1e-9, "{added}, flipped {flip}: the sketch lies at {x}");
        }
    }

    /// Where a later version's design doesn't say the place of a face, its name is left. So is one
    /// whose sheet isn't there: it stays listed, also when saved, until the sheet is.
    #[test]
    fn a_name_with_no_place_is_left_in_a_design_saved_again() {
        let mut picked = issue("solidcraft/99", 40.0, &["l1", "l2", "l3"]);
        picked["features"][2] = json!({"id": 3, "name": "Hole1", "type": "hole", "face_names": [OLD]});
        assert_eq!(upgraded(&picked.to_string()), None);

        let mut hidden = issue("solidcraft/99", 40.0, &["l1", "l2", "l3"]);
        hidden["features"][1]["suppressed"] = json!(true);
        let doc = crate::format::read(&hidden.to_string()).unwrap();
        assert!(settled(&doc).is_none());
        let mut doc = crate::format::read(&doc.to_json()).unwrap();
        assert_eq!((attached(&doc), doc.features[2].old_cap_names.as_slice()), (OLD, [OLD.to_string()].as_slice()));
        doc.features[1].suppressed = false;
        let doc = settled(&doc).unwrap();
        assert_eq!((attached(&doc), doc.features[2].old_cap_names.len()), ("F2:top:l3", 0));
    }

    /// A design is not worked out as it is read, before all of it is checked: the old names in it are
    /// only listed, whether their places are on a face or not.
    #[test]
    fn reading_a_design_saved_again_only_lists_its_old_names() {
        let mut design = issue("solidcraft/99", 40.0, &["l1", "l2", "l3"]);
        let v = upgraded(&design.to_string()).unwrap();
        assert_eq!((&v["features"][2]["plane"]["name"], &v["features"][2]["old_cap_names"]), (&json!(OLD), &json!([OLD])));
        design["features"][2]["plane"]["at"] = json!([900.0, 25.0, -10.0]);
        assert_eq!(upgraded(&design.to_string()).unwrap()["features"][2]["plane"]["name"], OLD, "with its place on nothing too");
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
            large["curves"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": format!("l{}", i + 1), "type": "line", "a": 2 * i + 1, "b": 2 * i + 2, "construction": false}));
        }
        let large = large.to_string();
        let small = issue("solidcraft/99", 40.0, &["l1", "l2", "l3", "l0"]);
        let features: String = small["features"].as_array().unwrap().iter().map(|f| format!("{f},")).collect();
        let sketches: Vec<String> = (100..118)
            .map(|id| {
                format!(
                    r#"{{"id":{id},"name":"Large{id}","suppressed":false,"type":"sketch","plane":{{"type":"origin","name":"XY"}},"sketch":{large}}}"#
                )
            })
            .collect();
        let sketches = sketches.join(",");
        let text = format!(r#"{{"format":"solidcraft/99","name":"Large","units":"mm","params":[],"next_id":200,"features":[{features}{sketches}]}}"#);
        assert!(
            crate::json_budget::from_str_bounded(&text, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(),
            "larger than an older design may be"
        );
        let out = super::text_step(&text, None).unwrap().unwrap();
        assert!(out.contains(r#""old_cap_names":["sheet:Body1:#1:bottom"]"#));
        assert!(out.contains(&sketches), "every other part is as it was");
    }
}
