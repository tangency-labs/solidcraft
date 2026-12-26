//! Ids that a design has from builds that made a refined projection anew (#40082).
//!
//! A spline projected from another sketch is one curve, whatever number of points its source has.
//! Builds up to 0.73.0 made it anew when that number changed, with a new id (`s2` where the saved
//! sketch has `s1`), each time the design was evaluated. A feature made after that names the new
//! id, and so do the names of the faces it made (`F3:side:s2`), so the projection must have it for
//! the design to build. The saved sketch doesn't say so. When such a projection is updated,
//! [`Document::named_outside`] finds the ids the rest of the design names in its sketch and the
//! sketch doesn't have. A projection that would get one of them when made anew is made anew, as it
//! was. In any other design it keeps its curve.
//!
//! The ids are read from the design as it is each time, and kept nowhere: an edit that writes a
//! feature anew, a paste, or a script that adds the features one by one needs to do nothing for
//! them, and a design builds the same before it is saved and after.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_sketch::{CurveKind, LinkSource, NamedOutside, Sketch};

use crate::{Document, Expr, Feature, FeatureKind};

/// What a design names, by the id of the sketch or feature it is in.
#[derive(Default)]
struct Named {
    /// Sketch -> ids of splines and points of it.
    in_sketches: BTreeMap<u64, BTreeSet<String>>,
    /// Feature -> ids of splines and points of one of the sketches it is made from: those in the
    /// names of its faces, and those it names with no sketch beside them.
    in_features: BTreeMap<u64, BTreeSet<String>>,
    /// Feature -> the sketches it is made from.
    takes: BTreeMap<u64, BTreeSet<u64>>,
}

/// What an id is of, from what is around it.
#[derive(Clone, Copy)]
enum Of {
    Sketch(u64),
    /// One of the sketches this feature is made from.
    Feature(u64),
    Unknown,
}

impl Document {
    /// The ids of splines and points that the rest of the design names in sketch `sketch` and the
    /// sketch doesn't have, for an update of a link of it ([`Sketch::named_outside`]). It reads the
    /// whole design.
    pub fn named_outside(&self, sketch: u64) -> NamedOutside {
        NamedOutside(Named::of(self).missing(self, sketch))
    }

    /// [`Document::named_outside`] for each sketch with a projection that may be made anew
    /// ([`out_of_step`]) and has any. The design is read only where there is such a sketch.
    pub(crate) fn named_in_projections(&self) -> BTreeMap<u64, BTreeSet<String>> {
        let sketches: Vec<u64> = self
            .features
            .iter()
            .filter(|f| matches!(&f.kind, FeatureKind::Sketch { sketch, .. } if out_of_step(self, sketch)))
            .map(|f| f.id)
            .collect();
        if sketches.is_empty() {
            return BTreeMap::new();
        }
        let named = Named::of(self);
        sketches.into_iter().map(|id| (id, named.missing(self, id))).filter(|(_, ids)| !ids.is_empty()).collect()
    }
}

/// A spline's number of points, and whether they are control points and it is closed.
type Shape = (usize, bool, bool);

fn shape(kind: &CurveKind) -> Option<Shape> {
    match kind {
        CurveKind::Spline { pts, control, periodic, .. } => Some((pts.len(), *control, *periodic)),
        _ => None,
    }
}

/// Whether a spline projected into `sketch` is stored with other points than its source has now, so
/// that evaluating the sketch makes another spline of it; also where that can't be told from the
/// stored sketches.
fn out_of_step(doc: &Document, sketch: &Sketch) -> bool {
    sketch.links.iter().any(|l| {
        let LinkSource::SketchCurve { sketch: from, curve } = &l.source else { return false };
        let held: Vec<Shape> = sketch.link_curves(&l.id).into_iter().filter_map(|i| shape(&sketch.curves.get(i)?.kind)).collect();
        !held.is_empty() && {
            let now = source_shape(doc, *from, curve);
            held.iter().any(|held| now != Some(*held))
        }
    })
}

/// The spline that curve `curve` of sketch `from` is, or is projected from through other sketches.
/// `None` where it is no spline, or one that evaluating its sketch can give other points: read from
/// the model, or an offset.
fn source_shape<'a>(doc: &'a Document, mut from: u64, mut curve: &'a str) -> Option<Shape> {
    for _ in 0..=doc.features.len() {
        let sketch = doc.sketch(from).ok()?;
        let c = sketch.curves.get(sketch.curve_index(curve)?)?;
        let Some(link) = &c.link else {
            let drawn = sketch.offsets.is_empty() && sketch.freeform_offsets.is_empty() && sketch.freeform_chain_offsets.is_empty();
            return shape(&c.kind).filter(|_| drawn);
        };
        let LinkSource::SketchCurve { sketch: next, curve: of } = &sketch.link(link)?.source else { return None };
        (from, curve) = (*next, of);
    }
    None
}

impl Named {
    /// Everything `doc` names: in its features, and in whatever else it has (joints, drawings,
    /// annotations, the looks of faces, named selections).
    fn of(doc: &Document) -> Named {
        let mut named = Named::default();
        let mut rest = doc.clone();
        for f in std::mem::take(&mut rest.features) {
            // An import names nothing, and its file can be large.
            if !matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) {
                named.feature(f);
            }
        }
        // The rest of the design, whatever it has now or gets later, but for the two parts that
        // can be large and name nothing.
        rest.point_clouds.clear();
        rest.render = Default::default();
        if let Ok(v) = serde_json::to_value(&rest) {
            named.find(&v, "", Of::Unknown, None);
        }
        named
    }

    fn feature(&mut self, mut f: Feature) {
        // A connector's point names a curve of the section at its place in the list.
        if let Some((connectors, sections)) = crate::eval::loft_shape::connector_sections(&f.kind) {
            for (point, sketch) in connectors.iter().flat_map(|c| c.points.iter().zip(&sections)) {
                if let Some(sketch) = sketch {
                    self.in_sketches.entry(*sketch).or_default().extend(ids(&point.curve));
                }
            }
        }
        if let FeatureKind::Loft { connectors, .. } | FeatureKind::SurfaceLoft { connectors, .. } = &mut f.kind {
            connectors.clear();
        }
        // A parameter can be called `p2`.
        crate::walk::Walk::walk_exprs_mut(&mut f.kind, &mut |(_, e, ..)| *e = Expr::default());
        if let Ok(v) = serde_json::to_value(&f) {
            self.find(&v, "", Of::Feature(f.id), Some(f.id));
        }
    }

    /// The ids named in sketch `sketch` that it doesn't have.
    fn missing(&self, doc: &Document, sketch: u64) -> BTreeSet<String> {
        let has = |sketch: u64, id: &str| doc.sketch(sketch).is_ok_and(|sk| sk.curve_index(id).is_some() || sk.point_index(id).is_some());
        let mut missing: BTreeSet<String> = self.in_sketches.get(&sketch).cloned().unwrap_or_default();
        missing.retain(|id| !has(sketch, id));
        // An id that is only known to be of one of a feature's sketches is another's where that
        // one has it.
        for (feature, ids) in &self.in_features {
            if let Some(sketches) = self.takes.get(feature).filter(|sketches| sketches.contains(&sketch)) {
                missing.extend(ids.iter().filter(|id| !sketches.iter().any(|sketch| has(*sketch, id))).cloned());
            }
        }
        missing
    }

    /// Add what `v`, the value of `key` in a part of the design, names. `of` is what ids in it are
    /// of: the nearest `sketch` or `feature` around it, or `path_sketch` for `path`. The sketches
    /// in it are those that feature `taker` is made from.
    fn find(&mut self, v: &Value, key: &str, of: Of, taker: Option<u64>) {
        match v {
            Value::String(text) => {
                if self.in_name(text) || is_label(key) {
                    return;
                }
                match of {
                    Of::Sketch(sketch) => self.in_sketches.entry(sketch).or_default().extend(ids(text)),
                    Of::Feature(feature) => self.in_features.entry(feature).or_default().extend(ids(text)),
                    Of::Unknown => {}
                }
            }
            Value::Array(list) => list.iter().for_each(|v| self.find(v, key, of, taker)),
            Value::Object(fields) => {
                let id = |key: &str| fields.get(key).and_then(Value::as_u64);
                // A sketch's own curves and points have their ids in it too.
                let own = ["points", "curves", "constraints"].iter().all(|key| fields.contains_key(*key));
                let of = id("sketch").map(Of::Sketch).or_else(|| id("feature").map(Of::Feature)).unwrap_or(if own { Of::Unknown } else { of });
                if let Some(taker) = taker {
                    let sketches = fields.iter().filter(|(key, _)| *key == "sketch" || key.ends_with("_sketch"));
                    self.takes.entry(taker).or_default().extend(sketches.filter_map(|(_, v)| v.as_u64()));
                }
                for (key, v) in fields {
                    // Some lists are kept by the name of a face.
                    self.in_name(key);
                    self.find(v, key, id(&format!("{key}_sketch")).map_or(of, Of::Sketch), taker);
                }
            }
            _ => {}
        }
    }

    /// Add the ids in `text` where it is the name of a face or an edge (`F3:side:s2|F3:top`): each
    /// is of the feature named last before it. `false` when `text` is no such name.
    fn in_name(&mut self, text: &str) -> bool {
        let mut feature = None;
        for part in text.split([':', '|', ',', '(', ')', '[', ']', '#', '@', '~']) {
            match part.strip_prefix('F').and_then(|n| n.parse::<u64>().ok()) {
                Some(id) => feature = Some(id),
                None => {
                    if let Some(feature) = feature {
                        self.in_features.entry(feature).or_default().extend(ids(part));
                    }
                }
            }
        }
        feature.is_some()
    }
}

/// Whether the text under `key` is what the user calls something (the feature itself, a body it
/// makes or changes) or wrote, not an id: a body can be called `s2`. Names of faces and edges are
/// under such keys too, and are read before this.
fn is_label(key: &str) -> bool {
    matches!(key, "name" | "names" | "text" | "label" | "title" | "description" | "participants")
        || ["_name", "_names", "body", "bodies"].iter().any(|end| key.ends_with(end))
}

/// The ids of splines (`s2`) and points (`p7`) in `text`, on their own or as part of it (`s2.end`,
/// `s2:3`).
fn ids(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| word.strip_prefix(['s', 'p']).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(v: &Value) -> Named {
        let mut named = Named::default();
        named.find(v, "", Of::Feature(1), Some(1));
        named
    }

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    #[test]
    fn ids_are_found_beside_the_sketch_they_are_of() {
        let named = found(&json!({
            "sketch": 2, "curves": ["s2", "l4"], "path_sketch": 3, "path": ["s5", {"sketch": 4, "curve": "s6"}],
            "at": {"type": "sketch_point", "sketch": 7, "point": "p7"}, "end": "s2.end",
        }));
        assert_eq!(named.takes[&1], BTreeSet::from([2, 3, 4, 7]));
        assert_eq!(named.in_sketches, BTreeMap::from([(2, set(&["s2"])), (3, set(&["s5"])), (4, set(&["s6"])), (7, set(&["p7"]))]));
        assert!(named.in_features.is_empty());
    }

    #[test]
    fn an_id_with_no_sketch_beside_it_is_of_one_the_feature_is_made_from() {
        let named = found(&json!({"path_sketch": 3, "lines": ["s2"], "members": [{"feature": 5, "line": "s4"}]}));
        assert!(named.in_sketches.is_empty());
        assert_eq!(named.in_features, BTreeMap::from([(1, set(&["s2"])), (5, set(&["s4"]))]));
        // The curves and points of a sketch itself name nothing, but the sources of its links do.
        let sketch = json!({"sketch": {"points": [{"id": "p1"}], "constraints": [], "curves": [{"id": "s1", "link": "k1"}],
            "links": [{"id": "k1", "source": {"sketch_curve": {"sketch": 6, "curve": "s3"}}}]}});
        let named = found(&sketch);
        assert_eq!((named.in_sketches, named.in_features), (BTreeMap::from([(6, set(&["s3"]))]), BTreeMap::new()));
    }

    #[test]
    fn ids_in_a_faces_name_are_of_the_feature_that_made_it() {
        let named = found(&json!({"sketch": 9, "name": "F2:side:s1", "kept": {"F8:side:s7": 1},
            "edge_names": ["F3:side:s2|F3:top", "F5:blend(F4:side:s0.s3|F6:side:l2)#[F7:side:s8]"]}));
        assert!(named.in_sketches.is_empty(), "a name is not of the sketch beside it");
        for (feature, ids) in [(2, set(&["s1"])), (3, set(&["s2"])), (4, set(&["s0", "s3"])), (7, set(&["s8"])), (8, set(&["s7"]))] {
            assert_eq!(named.in_features[&feature], ids, "{feature}");
        }
        assert!(!named.in_features.get(&6).is_some_and(|ids| !ids.is_empty()));
    }

    #[test]
    fn what_the_user_calls_something_is_no_id() {
        let named = found(
            &json!({"sketch": 9, "name": "s2", "body_names": ["s3"], "participants": ["p4"], "body": "s5", "cut_bodies": ["s6"], "text": "s7"}),
        );
        assert!(named.in_sketches.is_empty() && named.in_features.is_empty());
    }

    /// A closed spline `s1` of sketch 1, projected into sketch 2, which feature 3 extrudes by its
    /// profiles. `points` more fit points in sketch 1 than sketch 2 has stored.
    fn projected(points: usize) -> Document {
        // A closed spline's first point stands again at its end.
        let fit = |n: usize| solidcraft_sketch::LinkGeom::Spline {
            pts: [(20.0, 0.0), (0.0, 10.0), (-20.0, 0.0), (0.0, -10.0), (14.0, -7.0)][..n]
                .iter()
                .chain([&(20.0, 0.0)])
                .map(|(x, y)| cad_values::Vec2::new(*x, *y))
                .collect(),
            control: false,
            degree: 3,
            periodic: true,
            nurbs: None,
        };
        let source = |sketch| LinkSource::SketchCurve { sketch, curve: "s1".into() };
        let (mut ring, mut lower) = (Sketch::new(), Sketch::new());
        let link = ring.add_link(solidcraft_sketch::LinkKind::Project, source(0), &[fit(4 + points)]).unwrap();
        ring.break_link(&link).unwrap();
        lower.add_link(solidcraft_sketch::LinkKind::Project, source(1), &[fit(4)]).unwrap();
        let mut doc = Document::new("named");
        for sketch in [ring, lower] {
            doc.add_feature(FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        }
        let extrude = json!({"type": "extrude", "sketch": 2, "profiles": {"type": "all"}, "extent": {"distance": "s2"}});
        doc.add_feature(serde_json::from_value(extrude).unwrap(), Some("s2")).unwrap();
        doc
    }

    /// Whatever part of the design names the side `F3:side:s2` or the curve itself, it is found,
    /// and only that: not the feature called `s2`, nor its distance `s2`.
    #[test]
    fn a_name_is_found_in_any_part_of_the_design() {
        type Name = fn(&mut Document);
        let names: [(&str, Name); 3] = [
            ("the look of a face", |doc| {
                let look = json!({"body": "Body1", "point": [20, 0, 1], "look": {"name": "Red", "color": [255, 0, 0]}, "name": "F3:side:s2"});
                doc.appearances.faces.push(serde_json::from_value(look).unwrap());
            }),
            ("an annotation plane", |doc| {
                let face = json!({"body": "Body1", "origin_feature": 3, "name": "F3:side:s2"});
                let on = json!({"face": {"face": face, "plane": cad_values::Plane::XY}});
                doc.annotations.planes.push(serde_json::from_value(json!({"id": 9, "name": "Side", "on": on})).unwrap());
            }),
            ("a named selection", |doc| {
                let items = vec![json!({"type": "sketch_curve", "sketch": 2, "curve": "s2"})];
                doc.named_selections.push(crate::NamedSelection { name: "Rim".into(), items, generated: false });
            }),
        ];
        let doc = projected(1);
        assert_eq!(doc.named_outside(2).0, BTreeSet::new());
        for (what, name) in names {
            let mut doc = doc.clone();
            name(&mut doc);
            assert_eq!(doc.named_outside(2).0, set(&["s2"]), "{what}");
            assert_eq!(doc.named_in_projections(), BTreeMap::from([(2, set(&["s2"]))]), "{what}");
            // With as many points as its source has, the projection is never made anew.
            doc.features[0] = projected(0).features[0].clone();
            assert_eq!(doc.named_in_projections(), BTreeMap::new(), "{what}");
        }
    }
}
