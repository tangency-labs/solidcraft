//! Whether Convert Mesh may unite the overlapping parts of a mesh in a design from an older build.
//!
//! Builds before 0.72.0 left such parts as shells of their own and named the faces by the mesh's
//! facets; 0.72.0 did so where parts meet along an edge alone. United, a face the design uses can be
//! cut in two, become part of a cylinder or be gone, and what was made on it is lost. So a conversion
//! read from such a design keeps its parts apart (`parts_unsettled`) until the design is open. There it
//! is evaluated with the parts united ([`united`]), and stays so where every name still finds its face
//! ([`holds`]) and every step leaves the bodies it did (the engine's `cmd/mesh_parts.rs`); else it
//! keeps the body it was saved with ([`UnitedFaces::Apart`]). The answer is stored, so no later edit
//! changes the body.

use std::collections::BTreeSet;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_geom::prelude::*;

use crate::document::UnitedFaces;
use crate::eval::{PARTS_KEPT_APART, PARTS_UNITED_SINCE};
use crate::name_lookup::body_has_face_named;
use crate::{Document, Feature, FeatureKind, FeatureResult, Model};

/// Whether `f` converts a mesh whose parts nobody has tried to unite in this design.
pub(crate) fn is_unsettled(f: &Feature) -> bool {
    matches!(f.kind, FeatureKind::MeshConvert { parts_unsettled: true, .. })
}

/// `doc`, evaluated as `model`, with every conversion settled as it is now: one that has no overlapping
/// parts, or none that could be united, is as this build makes it, and one whose parts are kept apart, or
/// that did not build, keeps them so. No result changes. Also the conversions whose parts are kept apart
/// and could be united. `None` where there is nothing to settle.
pub fn settled(doc: &Document, model: &Model) -> Option<(Document, Vec<u64>)> {
    if !doc.features.iter().any(is_unsettled) {
        return None;
    }
    let mut out = doc.clone();
    let mut kept = Vec::new();
    for f in &mut out.features {
        if let FeatureKind::MeshConvert { united_faces, parts_unsettled: parts_unsettled @ true, .. } = &mut f.kind {
            *parts_unsettled = false;
            let built = built(model, f.id);
            let overlap = built.is_some_and(|r| says(r, PARTS_KEPT_APART));
            if overlap {
                kept.push(f.id);
            }
            if overlap || built.is_none() {
                *united_faces = Some(UnitedFaces::Apart);
            }
        }
    }
    Some((out, kept))
}

/// `doc` with the parts of the conversions `kept` united, their faces named by the mesh's facets still.
pub fn united(doc: &Document, kept: &[u64]) -> Document {
    let mut out = doc.clone();
    for f in out.features.iter_mut().filter(|f| kept.contains(&f.id)) {
        if let FeatureKind::MeshConvert { united_faces, .. } = &mut f.kind {
            *united_faces = Some(UnitedFaces::Facets);
        }
    }
    out
}

/// `doc`, not settled yet, as it may have been settled where `model` is its evaluation since: the conversions
/// `model` has united named by the mesh's facets, or as `doc` says, as those are that never were apart. Which it
/// was, the fingerprints of `model` tell. Empty where there is nothing to settle.
pub fn settled_as(doc: &Document, model: &Model) -> Vec<Document> {
    let Some((out, _)) = settled(doc, model) else { return Vec::new() };
    let unsettled = doc.features.iter().filter(|f| is_unsettled(f)).map(|f| f.id);
    let since: Vec<u64> = unsettled.filter(|id| built(model, *id).is_some_and(|r| says(r, PARTS_UNITED_SINCE))).collect();
    let by_facets = united(&out, &since);
    if by_facets.features == out.features { vec![out] } else { vec![by_facets, out] }
}

/// Whether the design is whole with the parts of the conversions `kept` united: `now` is it evaluated so,
/// `was` with the parts apart. Each conversion unites them; every name of their faces the design has is a
/// face's; and each step says and fails at what it did before, its sketch where it was. A step that did not
/// build before, and uses such a face, can't tell: then not.
pub fn holds(doc: &Document, kept: &[u64], was: &Model, now: &Model) -> bool {
    let Ok(mut rest) = serde_json::to_value(doc) else { return false };
    let found = |v: &Value| {
        let mut names = BTreeSet::new();
        face_names(v, kept, &mut names);
        let all = names.iter().all(|name| {
            let id = name.split(':').next().and_then(|f| f.strip_prefix('F')).and_then(|id| id.parse().ok());
            let state = id.and_then(|id| built(now, id)).map(|r| &r.state);
            state.is_some_and(|state| state.bodies.iter().any(|b| body_has_face_named(b, name)))
        });
        (all, !names.is_empty())
    };
    let Some(Value::Array(features)) = rest.as_object_mut().and_then(|fields| fields.remove("features")) else { return false };
    if !found(&rest).0 || features.len() != doc.features.len() {
        return false;
    }
    doc.features.iter().zip(&features).all(|(f, saved)| {
        let (Some(before), Some(after)) = (was.result(f.id), now.result(f.id)) else { return false };
        if kept.contains(&f.id) {
            return !after.skipped && after.error.is_none() && says(after, PARTS_UNITED_SINCE);
        }
        let (all, uses) = found(saved);
        if before.skipped || before.error.is_some() {
            return !uses;
        }
        let same_words = after.warning.is_none() || after.warning == before.warning;
        all && !after.skipped && after.error.is_none() && same_words && in_place(f.id, before, after)
    })
}

/// Whether the sketch of step `id`, if it is one, lies where it did.
fn in_place(id: u64, before: &FeatureResult, after: &FeatureResult) -> bool {
    match (before.state.sketch(id), after.state.sketch(id)) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let (a, b) = (&a.plane, &b.plane);
            let near = |a: Vec3, b: Vec3, by: f64| (a - b).len() <= by;
            near(a.origin, b.origin, 1e-6) && near(a.x, b.x, 1e-9) && near(a.y, b.y, 1e-9)
        }
        _ => false,
    }
}

fn says(r: &FeatureResult, words: &str) -> bool {
    r.warning.as_ref().is_some_and(|warning| warning.contains(words))
}

fn built(model: &Model, id: u64) -> Option<&FeatureResult> {
    model.result(id).filter(|r| !r.skipped && r.error.is_none())
}

/// The names in `v` of faces the conversions `kept` made, without what tells their pieces apart:
/// `F4:mesh:<digest>:face:12`, or `F4:mesh:<digest>:from:<inputs>:face:12` where the mesh was reduced or
/// repaired first ([`crate::lineage::MeshInputs`]), wherever it stands in a name.
fn face_names(v: &Value, kept: &[u64], out: &mut BTreeSet<String>) {
    match v {
        Value::String(text) => {
            for id in kept {
                let stem = format!("F{id}:mesh:");
                for (at, _) in text.match_indices(&stem) {
                    let Some(name) = text.get(at..) else { continue };
                    let Some((digest, tail)) = name.get(stem.len()..).and_then(|rest| rest.split_once(":face:")) else { continue };
                    // Another name can come first where this one is no face's.
                    let (mesh, inputs) = digest.split_once(":from:").unwrap_or((digest, "0"));
                    if [mesh, inputs].iter().any(|d| d.is_empty() || !d.chars().all(|c| c.is_ascii_alphanumeric())) {
                        continue;
                    }
                    let digits = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
                    if let Some(number) = tail.get(..digits).filter(|number| !number.is_empty()) {
                        out.insert(format!("{stem}{digest}:face:{number}"));
                    }
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| face_names(v, kept, out)),
        Value::Object(fields) => {
            for (key, v) in fields {
                face_names(v, kept, out);
                if kept.iter().any(|id| key.contains(&format!("F{id}:mesh:"))) {
                    face_names(&Value::String(key.clone()), kept, out);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    #[test]
    fn the_names_of_a_conversions_faces_are_found_wherever_they_stand() {
        let v = json!({
            "face": "F4:mesh:ab12:face:7#[F4:mesh:ab12:face:1,F9:top]",
            "edge": ["F2:side:l1|F4:mesh:ab12:face:12", "F14:mesh:ab12:face:3", "F4:mesh:ab12:edge:3"],
            "F4:mesh:ab12:face:20": 1,
            "no face, then one": "F4:mesh:ab12:edge:3|F2:mesh:cd:face:9",
        });
        let mut names = BTreeSet::new();
        super::face_names(&v, &[4], &mut names);
        let expected = ["1", "12", "20", "7"].map(|n| format!("F4:mesh:ab12:face:{n}"));
        assert_eq!(names, expected.into_iter().collect());
    }

    /// The faces of a mesh that was reduced or repaired first are named with a digest of the inputs too.
    #[test]
    fn the_names_with_a_digest_of_the_inputs_are_found_too() {
        let v = json!({"edge": "F4:mesh:ab12:from:0f3e:face:7#[F4:mesh:ab12:from:0f3e:face:1]|F14:mesh:ab12:from:0f3e:face:3"});
        let mut names = BTreeSet::new();
        super::face_names(&v, &[4], &mut names);
        let expected = ["1", "7"].map(|n| format!("F4:mesh:ab12:from:0f3e:face:{n}"));
        assert_eq!(names, expected.into_iter().collect());
    }
}
