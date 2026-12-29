//! The names of the faces of a contour flange's panels in designs from before their faces had the
//! model's names (#20235).
//!
//! 0.44 and older saved the sheet's own name, `sheet:<body>:<panel>:<side>`, and counted the panels
//! along the profile: `base` is its first line, and `#<i>` the line after its bend `i`, from 0, where
//! every arc and every corner of two lines is a bend. The profile's order is the one 0.44 read, from
//! the free end of the first picked curve that has one ([`SolvedSketch::chain_order`]). The model's
//! name of `bottom`, the face the profile was drawn on, is `F<f>:top:<line>`, and that of `top`, a
//! thickness into the material, `F<f>:bottom:<line>`.
//!
//! A design 0.44 itself saved gets those names as it is read
//! (`format/pending/contour-flange-face-names.rs`). Later versions kept the old names, but the profile
//! may have been changed since the panels were counted. The features of such a design list the old
//! names they have ([`crate::Feature::old_cap_names`]), and once it is evaluated [`renamed`] gives each
//! the name of the face at its saved place: facing as saved or, where the metal now lies on the
//! profile's other side, the other way. The count decides only where the place is on no face of the
//! sheet.

use std::collections::{BTreeSet, HashMap};

use cad_values::{Plane, Vec3};
use serde_json::Value;
use solidcraft_sketch::{CurveKind, Sketch};

use crate::{DocError, Document, Feature, FeatureKind, Model, Result, SolvedSketch};

/// Maximum JSON recursion depth when looking for face names.
const MAX_DEPTH: usize = 128;

/// Whether `name`, listed by a feature as one it has from before, is a sheet's own name for a face.
pub(crate) fn is_panel_name(name: &str) -> bool {
    crate::sheet::split_sheet_face_name(name).is_some()
}

/// A contour flange's panels by their old names, each with the id of the line it was drawn on.
pub(crate) struct Contour {
    feature: u64,
    panels: HashMap<String, String>,
}

impl Contour {
    /// `None` where the profile lies elsewhere in the sheet's thickness, or is no open chain of lines and arcs.
    pub(crate) fn read(feature: u64, orientation: Option<&str>, sketch: &Sketch, curves: &[String]) -> Option<Self> {
        if !matches!(orientation, None | Some("side1")) {
            return None;
        }
        let (mut panels, mut bends, mut after_line) = (HashMap::new(), 0usize, false);
        for id in SolvedSketch::chain_order_in(sketch, curves).ok()? {
            let curve = sketch.curves.get(sketch.curve_index(&id)?)?;
            let line = matches!(curve.kind, CurveKind::Line { .. });
            if !line && !matches!(curve.kind, CurveKind::Arc { .. }) {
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

/// What a feature means for the bodies whose names it keeps.
pub(crate) enum Keeps<F> {
    /// It is a contour flange.
    Contour(F),
    /// It converts this body.
    Converts(String),
    Other,
}

/// The one contour flange that keeps each body's name: none for a body another feature keeps the
/// name of too, or converts.
pub(crate) fn keepers<F: Copy>(features: impl Iterator<Item = (Vec<String>, Keeps<F>)>) -> HashMap<String, F> {
    let mut kept: HashMap<String, Option<F>> = HashMap::new();
    for (names, keeps) in features {
        let contour = match keeps {
            Keeps::Contour(f) => Some(f),
            Keeps::Converts(body) => {
                kept.insert(body, None);
                None
            }
            Keeps::Other => None,
        };
        for name in names {
            kept.entry(name).and_modify(|kept| *kept = None).or_insert(contour);
        }
    }
    kept.into_iter().filter_map(|(body, f)| Some((body, f?))).collect()
}

/// A panel of a contour flange that a sheet's own name names a face of.
pub(crate) struct Panel<'a> {
    contour: &'a Contour,
    side: &'static str,
    /// `None` where the profile has no such line now.
    line: Option<&'a String>,
}

impl<'a> Panel<'a> {
    pub(crate) fn of(contours: &'a HashMap<String, Contour>, name: &str) -> Option<Self> {
        let (body, panel) = crate::sheet::split_sheet_face_name(name)?;
        let (panel, side) = panel.rsplit_once(':')?;
        let side = match side {
            "bottom" => "top",
            "top" => "bottom",
            _ => return None,
        };
        let contour = contours.get(body)?;
        let line = contour.panels.get(panel);
        (line.is_some() || panel.starts_with('#')).then_some(Self { contour, side, line })
    }

    /// The model's name for the face, the panels counted along the profile as it is.
    pub(crate) fn counted(&self) -> Option<String> {
        Some(format!("F{}:{}:{}", self.contour.feature, self.side, self.line?))
    }
}

/// Give each name of a face in `v` the one `to` says: a feature's `face_names`, and the `name` of
/// every face reference (tagged `"type": "face"`, picked `at` a point), which `to` gets with it.
/// Whether one changed.
pub(crate) fn rename_faces(v: &mut Value, depth: usize, to: &mut dyn FnMut(&str, Option<&Value>) -> Option<String>) -> Result<bool> {
    if depth > MAX_DEPTH {
        return Err(DocError::Invalid("damaged design: nested too deeply".into()));
    }
    let mut changed = false;
    if v.get("type").and_then(Value::as_str) == Some("face")
        && v.get("at").is_some()
        && let Some(new) = v.get("name").and_then(Value::as_str).and_then(|name| to(name, Some(v)))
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
                            if let Some(new) = name.as_str().and_then(|name| to(name, None)) {
                                *name = Value::String(new);
                                changed = true;
                            }
                        }
                    }
                    _ => changed |= rename_faces(x, depth + 1, to)?,
                }
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                changed |= rename_faces(x, depth + 1, to)?;
            }
        }
        _ => {}
    }
    Ok(changed)
}

/// The place a design saved for the face of the reference `face`.
pub(crate) fn place(face: &Value) -> Option<(Plane, Vec3)> {
    Some((serde_json::from_value(face.get("plane")?.clone()).ok()?, serde_json::from_value(face.get("at")?.clone()).ok()?))
}

/// The contour flanges of `doc`, by the body each one makes.
fn contours(doc: &Document) -> HashMap<String, Contour> {
    let kept = keepers(doc.features.iter().map(|f| {
        let keeps = match &f.kind {
            FeatureKind::SheetContour { .. } => Keeps::Contour(f),
            FeatureKind::SheetConvert { body, .. } => Keeps::Converts(body.to_string()),
            _ => Keeps::Other,
        };
        (f.body_names.clone(), keeps)
    }));
    let read = |f: &Feature| {
        let FeatureKind::SheetContour { sketch, curves, orientation, .. } = &f.kind else { return None };
        let FeatureKind::Sketch { sketch, .. } = &doc.feature(**sketch)?.kind else { return None };
        Contour::read(f.id, orientation.as_deref(), sketch, curves)
    };
    kept.into_iter().filter_map(|(body, f)| Some((body, read(f)?))).collect()
}

/// `doc` with the old names its features list of contour flanges' panels given as today, each by its
/// saved place in `model`, its evaluation, on the sheet the feature was made on. One whose sheet is not
/// there, or whose place is another feature's face, stays as it is and listed. `None` when that
/// changes nothing.
pub fn renamed(doc: &Document, model: &Model) -> Option<Document> {
    if !doc.features.iter().any(|f| f.old_cap_names.iter().any(|name| is_panel_name(name))) {
        return None;
    }
    let contours = contours(doc);
    let mut out = doc.clone();
    let mut changed = false;
    for f in out.features.iter_mut().filter(|f| f.old_cap_names.iter().any(|name| is_panel_name(name))) {
        if let Some(new) = feature_renamed(doc, model, &contours, f) {
            *f = new;
            changed = true;
        }
    }
    changed.then_some(out)
}

fn feature_renamed(doc: &Document, model: &Model, contours: &HashMap<String, Contour>, f: &Feature) -> Option<Feature> {
    let before = model.state_before(f.id);
    let state = crate::eval::state_in_frame(doc, &before, f.component).ok()?;
    let mut settled = BTreeSet::new();
    let mut left = BTreeSet::new();
    let mut to = |name: &str, face: Option<&Value>| {
        if !f.old_cap_names.iter().any(|old| old == name) {
            return None;
        }
        let new = face.and_then(place).and_then(|(plane, at)| {
            let panel = Panel::of(contours, name)?;
            let body = crate::sheet::named_sheet_body(&state, name)?;
            let at_place = |plane: &Plane| crate::sheet::face_at_saved_plane(body, plane, at);
            // Counted from the profile's other end, the metal lies on its other side: the face drawn on is there, facing the other way.
            match at_place(&plane).or_else(|| at_place(&Plane { y: -plane.y, ..plane })) {
                Some(index) => {
                    crate::naming::face_names(body).get(index).filter(|found| found.starts_with(&format!("F{}:", panel.contour.feature))).cloned()
                }
                None => panel.counted(),
            }
        });
        if new.is_some() { &mut settled } else { &mut left }.insert(name.to_owned());
        new
    };
    let mut v = serde_json::to_value(f).ok()?;
    if !rename_faces(&mut v, 0, &mut to).ok()? {
        return None;
    }
    let mut new: Feature = serde_json::from_value(v).ok()?;
    new.old_cap_names.retain(|name| left.contains(name) || !settled.contains(name));
    Some(new)
}
