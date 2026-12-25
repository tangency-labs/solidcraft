//! Ids that a design has from builds that made a refined projection anew (#40082).
//!
//! A spline projected from another sketch is one curve, whatever number of points its source has.
//! Builds up to 0.72.0 made it anew when that number changed, with a new id (`s2` where the saved
//! sketch has `s1`), each time the design was evaluated. A feature made after that names the new
//! id, and so do the names of the faces it made (`F3:side:s2`), so the projection must have it for
//! the design to build. The saved sketch doesn't say so. [`mark`] finds, as a design is read, the ids
//! the rest of it names in such a sketch and the sketch doesn't have
//! ([`solidcraft_sketch::NamedOutside`]). A projection that would get one of them when made anew is
//! made anew, as it was. In any other design it keeps its curve.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_sketch::{CurveKind, LinkSource, Sketch};

use crate::{Document, FeatureKind};

/// What a design's features name, by the id of the sketch or feature it is in.
#[derive(Default)]
struct Named {
    /// Sketch -> ids of splines and points beside its id.
    in_sketches: BTreeMap<u64, BTreeSet<String>>,
    /// Feature -> ids in the names of the faces it made.
    in_faces: BTreeMap<u64, BTreeSet<String>>,
}

/// Have each sketch of `doc`, just read, that a spline of another sketch is projected into list the
/// ids that the rest of the design names in it and it doesn't have.
pub(crate) fn mark(doc: &mut Document) {
    if !doc.features.iter().any(|f| matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if projects_a_spline(sketch))) {
        return;
    }
    let mut named = Named::default();
    // Feature -> the sketches it is made from.
    let mut takes: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for f in &doc.features {
        // An import names nothing, and its file can be large.
        if matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) {
            continue;
        }
        let Ok(v) = serde_json::to_value(f) else { continue };
        find(&v, None, &mut named, takes.entry(f.id).or_default());
    }
    let mut elsewhere = BTreeSet::new();
    let others = std::iter::once(serde_json::to_value(&doc.assembly)).chain(doc.drawings.iter().map(|d| serde_json::to_value(&**d)));
    for v in others.flatten() {
        find(&v, None, &mut named, &mut elsewhere);
    }
    // A face's name says its feature but not the sketch, which matters where the feature takes
    // several: the id is another sketch's where that one has it.
    let has = |sketch: u64, id: &str| doc.sketch(sketch).is_ok_and(|sk| sk.curve_index(id).is_some() || sk.point_index(id).is_some());
    for (feature, ids) in std::mem::take(&mut named.in_faces) {
        let Some(sketches) = takes.get(&feature) else { continue };
        for id in ids.into_iter().filter(|id| !sketches.iter().any(|sketch| has(*sketch, id))) {
            for sketch in sketches {
                named.in_sketches.entry(*sketch).or_default().insert(id.clone());
            }
        }
    }
    for f in &mut doc.features {
        let id = f.id;
        if let FeatureKind::Sketch { sketch, .. } = &mut f.kind
            && projects_a_spline(sketch)
            && let Some(ids) = named.in_sketches.remove(&id)
        {
            sketch.named_outside.0 = ids.into_iter().filter(|id| sketch.curve_index(id).is_none() && sketch.point_index(id).is_none()).collect();
        }
    }
}

impl FeatureKind {
    /// What a sketch read from JSON again within a session doesn't have: the ids found in the design
    /// when it was opened. They are taken from `before`, the same sketch before.
    pub fn keep_named_outside(&mut self, before: &FeatureKind) {
        if let (FeatureKind::Sketch { sketch, .. }, FeatureKind::Sketch { sketch: old, .. }) = (self, before) {
            sketch.named_outside.clone_from(&old.named_outside);
        }
    }
}

/// Whether `sketch` holds a spline projected from a curve of another sketch.
fn projects_a_spline(sketch: &Sketch) -> bool {
    let links: BTreeSet<&str> = sketch.links.iter().filter(|l| matches!(l.source, LinkSource::SketchCurve { .. })).map(|l| l.id.as_str()).collect();
    !links.is_empty()
        && sketch.curves.iter().any(|c| matches!(c.kind, CurveKind::Spline { .. }) && c.link.as_deref().is_some_and(|link| links.contains(link)))
}

/// The ids of splines (`s2`) and points (`p7`) in `text`, on their own or as part of it (`s2.end`,
/// `s2:3`).
fn ids(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.strip_prefix(['s', 'p']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

/// Add what `v`, a part of a feature, names. `sketch` is the sketch that ids in it are of: the
/// nearest `sketch` around it, or `path_sketch` for `path`. Each such sketch is added to `takes`.
fn find(v: &Value, sketch: Option<u64>, named: &mut Named, takes: &mut BTreeSet<u64>) {
    match v {
        Value::String(text) => {
            let in_a_name = in_faces(text, named);
            if let Some(sketch) = sketch
                && !in_a_name
            {
                named.in_sketches.entry(sketch).or_default().extend(ids(text).map(str::to_string));
            }
        }
        Value::Array(list) => list.iter().for_each(|v| find(v, sketch, named, takes)),
        Value::Object(fields) => {
            let of = |key: &str| fields.get(key).and_then(Value::as_u64);
            let sketch = of("sketch").or(sketch);
            takes.extend(fields.iter().filter(|(key, _)| *key == "sketch" || key.ends_with("_sketch")).filter_map(|(_, v)| v.as_u64()));
            for (key, v) in fields {
                find(v, of(&format!("{key}_sketch")).or(sketch), named, takes);
            }
        }
        _ => {}
    }
}

/// Add the ids in `text` where it is the name of a face or an edge (`F3:side:s2|F3:top`): each is
/// of the feature named last before it. `false` when `text` is no such name.
fn in_faces(text: &str, named: &mut Named) -> bool {
    let mut feature = None;
    for part in text.split([':', '|', ',', '(', ')', '[', ']', '#', '@', '~']) {
        match part.strip_prefix('F').and_then(|n| n.parse::<u64>().ok()) {
            Some(id) => feature = Some(id),
            None => {
                if let Some(feature) = feature {
                    named.in_faces.entry(feature).or_default().extend(ids(part).map(str::to_string));
                }
            }
        }
    }
    feature.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(v: &Value) -> (Named, BTreeSet<u64>) {
        let (mut named, mut takes) = (Named::default(), BTreeSet::new());
        find(v, None, &mut named, &mut takes);
        (named, takes)
    }

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn ids_are_found_beside_the_sketch_they_are_of() {
        let (named, takes) = found(&json!({
            "name": "s9", "sketch": 2, "curves": ["s2", "l4"], "path_sketch": 3, "path": ["s5", {"sketch": 4, "curve": "s6"}],
            "at": {"type": "sketch_point", "sketch": 7, "point": "p7"}, "end": "s2.end",
        }));
        assert_eq!(takes, BTreeSet::from([2, 3, 4, 7]));
        assert_eq!(named.in_sketches[&3], set(&["s5"]));
        assert_eq!(named.in_sketches[&4], set(&["s6"]));
        assert_eq!(named.in_sketches[&7], set(&["p7"]));
        assert!(named.in_sketches[&2].contains("s2") && !named.in_sketches[&2].contains("s5"));
    }

    #[test]
    fn ids_in_a_faces_name_are_of_the_feature_that_made_it() {
        let (named, _) = found(&json!({"sketch": 9, "edge_names": ["F3:side:s2|F3:top", "F5:blend(F4:side:s0.s3|F6:side:l2)#[F7:side:s8]"]}));
        assert!(named.in_sketches.is_empty(), "a name is not of the sketch beside it");
        assert_eq!(named.in_faces[&3], set(&["s2"]));
        assert_eq!(named.in_faces[&4], set(&["s0", "s3"]));
        assert_eq!(named.in_faces[&7], set(&["s8"]));
        assert!(!named.in_faces.get(&6).is_some_and(|ids| !ids.is_empty()));
    }
}
