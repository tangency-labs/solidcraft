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
//! changed since the panels were counted. In them the face's saved place decides first: these
//! versions find the face there ([`crate::sheet::recover_face_plane`]), so the design is worked out
//! up to the features with such names, and the face there gives its name: facing as saved or, where
//! the metal now lies on the profile's other side, the other way. The count decides only where the
//! place is on no face of the sheet. A name saved with no place, or whose sheet isn't there, is left.
//!
//! The order needs the profile's sketch, another feature, so the step takes the design's text. It
//! holds only the parts that have such a name as JSON values, one at a time.
use crate::{DocError, Result, SolvedSketch};
use cad_values::{Plane, Vec3};
use serde_json::{Value, value::RawValue};
use solidcraft_sketch::Sketch;
use std::cell::OnceCell;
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

/// A design a version since 0.44 saved, worked out up to the last feature that may have an old name
/// once the first such name is met.
struct Places<'a> {
    text: &'a str,
    upto: usize,
    worked: OnceCell<Option<(crate::Document, crate::Model)>>,
}

/// What is at the place a design saved for a face.
enum Place {
    /// The face of this name.
    Face(String),
    /// No face of the sheet, or not one alone.
    NoFace,
    /// The design doesn't say the place, or has no such sheet there.
    Unknown,
}

impl Places<'_> {
    /// What feature `feature` finds at the place saved in the face reference `face`, whose old name is `name`.
    fn look(&self, feature: Option<u64>, face: Option<&Value>, name: &str) -> Place {
        self.find(feature, face, name).unwrap_or(Place::Unknown)
    }

    fn find(&self, feature: Option<u64>, face: Option<&Value>, name: &str) -> Option<Place> {
        let (feature, face) = (feature?, face?);
        let plane: Plane = serde_json::from_value(face.get("plane")?.clone()).ok()?;
        let at: Vec3 = serde_json::from_value(face.get("at")?.clone()).ok()?;
        let worked = self.worked.get_or_init(|| {
            let mut doc = crate::format::typed(self.text).ok()?;
            doc.marker = Some(self.upto);
            let mut model = crate::Model::new();
            model.evaluate(&doc);
            Some((doc, model))
        });
        let (doc, model) = worked.as_ref()?;
        let state = model.state_before(feature);
        let state = crate::eval::state_in_frame(doc, &state, doc.feature(feature)?.component).ok()?;
        let body = crate::sheet::named_sheet_body(&state, name)?;
        let at_place = |plane: &Plane| crate::sheet::face_at_saved_plane(body, plane, at);
        // Counted from the profile's other end, the metal lies on its other side: the face drawn on is there, facing the other way.
        let turned = || at_place(&Plane { y: -plane.y, ..plane });
        let Some(index) = at_place(&plane).or_else(turned) else { return Some(Place::NoFace) };
        crate::naming::face_names(body).get(index).cloned().map(Place::Face)
    }
}

/// What gives the old names of one part of a design the model's.
struct Renamer<'a> {
    contours: &'a HashMap<String, Contour>,
    /// `None` for a design 0.44 or older saved: the panels were counted along the profile as it is.
    places: Option<&'a Places<'a>>,
    /// The feature the part is, if it is one.
    feature: Option<u64>,
}

impl Renamer<'_> {
    /// The model's name for the face the sheet's own name `name` names, on a panel of a contour
    /// flange. `face` is the face reference it is the name in, if it is in one.
    fn renamed(&self, name: &str, face: Option<&Value>) -> Option<String> {
        let (body, panel) = crate::sheet::split_sheet_face_name(name)?;
        let (panel, side) = panel.rsplit_once(':')?;
        let side = match side {
            "bottom" => "top",
            "top" => "bottom",
            _ => return None,
        };
        let contour = self.contours.get(body)?;
        let line = contour.panels.get(panel);
        if line.is_none() && !panel.starts_with('#') {
            return None;
        }
        match self.places.map_or(Place::NoFace, |places| places.look(self.feature, face, name)) {
            Place::Face(found) => found.starts_with(&format!("F{}:", contour.feature)).then_some(found),
            Place::NoFace => Some(format!("F{}:{side}:{}", contour.feature, line?)),
            Place::Unknown => None,
        }
    }

    /// Each name of a face in `v` through [`Self::renamed`]: a feature's `face_names`, and the
    /// `name` of every face reference (tagged `"type": "face"`, picked `at` a point). Whether one changed.
    fn rename_faces(&self, v: &mut Value, depth: usize) -> Result<bool> {
        if depth > MAX_DEPTH {
            return Err(DocError::Invalid("damaged design: nested too deeply".into()));
        }
        let mut changed = false;
        if v.get("type").and_then(Value::as_str) == Some("face")
            && v.get("at").is_some()
            && let Some(new) = v.get("name").and_then(Value::as_str).and_then(|name| self.renamed(name, Some(v)))
            && let Some(name) = v.get_mut("name")
        {
            *name = Value::String(new);
            changed = true;
        }
        match v {
            Value::Object(o) => {
                for (key, x) in o.iter_mut() {
                    match x {
                        Value::Array(names) if key == "face_names" => {
                            for name in names {
                                if let Some(new) = name.as_str().and_then(|name| self.renamed(name, None)) {
                                    *name = Value::String(new);
                                    changed = true;
                                }
                            }
                        }
                        _ => changed |= self.rename_faces(x, depth + 1)?,
                    }
                }
            }
            Value::Array(a) => {
                for x in a.iter_mut() {
                    changed |= self.rename_faces(x, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(changed)
    }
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
    let rest = fields.iter().filter(|(key, _)| key.as_str() != "features").map(|(_, value)| *value);
    // Each part is a slice of the design's text: where it starts is how far into it it is.
    let start = |part: &str| part.as_ptr() as usize - text.as_ptr() as usize;
    let mut parts: Vec<&str> = features.iter().copied().chain(rest).map(RawValue::get).filter(|part| mentions(part)).collect();
    let upto = features.iter().rposition(|f| mentions(f.get())).map_or(0, |last| last + 1);
    let places = Places { text, upto, worked: OnceCell::new() };
    let places = (!counted_as_saved(&fields, applied)).then_some(&places);
    let ids: HashMap<usize, u64> = match places {
        Some(_) => features.iter().filter_map(|f| Some((start(f.get()), field(serde_json::from_str::<Fields>(f.get()).ok()?.id)?))).collect(),
        None => HashMap::new(),
    };
    parts.sort_by_key(|part| start(part));
    let (mut out, mut copied) = (String::new(), 0);
    for part in parts {
        let mut value = crate::format::value_to_upgrade(part, crate::format::feature_budget(part.len()))?;
        let renamer = Renamer { contours: &contours, places, feature: ids.get(&start(part)).copied() };
        if renamer.rename_faces(&mut value, 0)? {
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

    /// `design` as it opens, where its sketch is attached to `face`.
    fn opened(design: &Value, face: &str) -> crate::Document {
        let doc = crate::format::read(&design.to_string()).unwrap();
        let crate::FeatureKind::Sketch { plane: crate::PlaneRef::Face { name, .. }, .. } = &doc.features[2].kind else { panic!("{:?}", doc.features[2]) };
        assert_eq!(name.as_deref(), Some(face), "{design}");
        doc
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

    /// Where a later version's design doesn't say the place of a face, or has no sheet there, its name is left.
    #[test]
    fn a_name_with_no_place_is_left_in_a_design_saved_again() {
        let mut hidden = issue("solidcraft/99", 40.0, &["l1", "l2", "l3"]);
        hidden["features"][1]["suppressed"] = json!(true);
        let mut picked = issue("solidcraft/99", 40.0, &["l1", "l2", "l3"]);
        picked["features"][2] = json!({"id": 3, "name": "Hole1", "type": "hole", "face_names": ["sheet:Body1:#1:bottom"]});
        for design in [hidden, picked] {
            assert_eq!(upgraded(&design.to_string()), None);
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
        let small = issue("solidcraft/99", 40.0, &["l1", "l2", "l3", "l0"]);
        let features: String = small["features"].as_array().unwrap().iter().map(|f| format!("{f},")).collect();
        let sketches: Vec<String> = (100..118)
            .map(|id| format!(r#"{{"id":{id},"name":"Large{id}","suppressed":false,"type":"sketch","plane":{{"type":"origin","name":"XY"}},"sketch":{large}}}"#))
            .collect();
        let sketches = sketches.join(",");
        let text = format!(r#"{{"format":"solidcraft/99","name":"Large","units":"mm","params":[],"next_id":200,"features":[{features}{sketches}]}}"#);
        assert!(crate::json_budget::from_str_bounded(&text, crate::json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "larger than an older design may be");
        let out = super::text_step(&text, None).unwrap().unwrap();
        assert!(out.contains(r#""name":"F2:top:l3""#) && !out.contains("sheet:Body1"));
        assert!(out.contains(&sketches), "every other part is as it was");
    }
}
