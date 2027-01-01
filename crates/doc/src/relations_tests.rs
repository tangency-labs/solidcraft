use std::collections::BTreeSet;

use serde_json::json;

use super::*;
use crate::{FeatureId, PlaneTrim};

fn add(doc: &mut Document, kind: serde_json::Value, name: &str) -> u64 {
    let kind: FeatureKind = serde_json::from_value(kind).unwrap_or_else(|e| panic!("{name}: {e}"));
    doc.add_feature(kind, Some(name)).unwrap()
}

fn block(doc: &mut Document, name: &str, x: f64) -> u64 {
    add(doc, json!({"type": "box", "corner": [x, 0, 0], "length": "10", "width": "10", "height": "10"}), name)
}

fn kinds(set: &[RelationKind]) -> BTreeSet<RelationKind> {
    set.iter().copied().collect()
}

fn parents(r: &Relations, id: u64) -> Vec<(u64, BTreeSet<RelationKind>)> {
    r.parents(id).map(|(p, k)| (p, k.clone())).collect()
}

fn children(r: &Relations, id: u64) -> Vec<(u64, BTreeSet<RelationKind>)> {
    r.children(id).map(|(c, k)| (c, k.clone())).collect()
}

/// A face picked on one box and an edge between two boxes: each names the features that made
/// them, as a face and as an edge, and each box lists what is built on it.
#[test]
fn picked_faces_and_edges_name_the_features_that_made_them() {
    let mut doc = Document::new("picks");
    let a = block(&mut doc, "A", 0.0);
    let b = block(&mut doc, "B", 20.0);
    let pick = block(&mut doc, "Pick", 40.0);
    doc.feature_mut(pick).unwrap().face_names = vec![format!("F{a}:top")];
    doc.feature_mut(pick).unwrap().edge_names = vec![format!("F{a}:side:c1|F{b}:top")];
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, pick), vec![(a, kinds(&[RelationKind::Face, RelationKind::Edge])), (b, kinds(&[RelationKind::Edge]))]);
    assert_eq!(children(&r, a), vec![(pick, kinds(&[RelationKind::Face, RelationKind::Edge]))]);
    assert_eq!(children(&r, b), vec![(pick, kinds(&[RelationKind::Edge]))]);
    assert!(parents(&r, a).is_empty(), "nothing comes before the first box");
}

/// A shell names the body it hollows: its parent is the feature that made that body.
#[test]
fn a_shell_is_a_child_of_the_feature_that_made_its_body() {
    let mut doc = Document::new("shell");
    let base = block(&mut doc, "Case", 0.0);
    doc.feature_mut(base).unwrap().body_names = vec!["Case".into()];
    let shell = add(
        &mut doc,
        json!({"type": "shell", "faces": [[5.0, 5.0, 10.0]], "thickness": "1", "body": "Case", "direction": "inside", "tangent_chain": false}),
        "Shell",
    );
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, shell), vec![(base, kinds(&[RelationKind::Body]))]);
}

/// A sketch's helix wound on a body's face is a projection of that body: the sketch is a child
/// of the feature that made it, as with every other link that reads a body.
#[test]
fn a_helix_link_names_the_feature_that_made_its_body() {
    use crate::sketch::{HelixSpec, Link, LinkKind, LinkSource, Sketch};
    let mut doc = Document::new("helix");
    let base = block(&mut doc, "Spring", 0.0);
    doc.feature_mut(base).unwrap().body_names = vec!["Spring".into()];
    let mut sketch = Sketch::default();
    let source = LinkSource::Helix { body: "Spring".into(), at: cad_values::Vec3::new(5.0, 5.0, 10.0), helix: Box::new(HelixSpec::default()) };
    sketch.links.push(Link::new("j1".into(), LinkKind::Project, source));
    let wound = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Wound")).unwrap();
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, wound), vec![(base, kinds(&[RelationKind::Projection]))]);
}

/// A construction plane built on another one, and a plane on the origin: the first names the
/// plane under it as construction, and the origin plane is listed by name.
#[test]
fn planes_name_the_plane_they_are_built_on_and_the_origin() {
    let mut doc = Document::new("planes");
    let base = add(
        &mut doc,
        json!({"type": "construction_plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "5"}}),
        "P1",
    );
    let on = add(
        &mut doc,
        json!({"type": "construction_plane", "plane": {"type": "offset", "base": {"type": "construction", "feature": base}, "distance": "5"}}),
        "P2",
    );
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, on), vec![(base, kinds(&[RelationKind::Construction]))]);
    assert_eq!(r.origin_parents(base).collect::<Vec<_>>(), vec!["XY"]);
    assert_eq!(r.origin_parents(on).count(), 0, "the second plane is on the first, not on the origin");
}

/// A feature that cuts the bodies of features picked as features has each of them as a parent,
/// as it would the feature that made a body picked by name.
#[test]
fn bodies_picked_as_features_name_those_features() {
    let mut doc = Document::new("participants");
    let base = block(&mut doc, "Base", 0.0);
    let other = block(&mut doc, "Other", 20.0);
    let cut = block(&mut doc, "Cut", 10.0);
    doc.feature_mut(cut).unwrap().participant_features = vec![FeatureId(base), FeatureId(other)];
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, cut), vec![(base, kinds(&[RelationKind::Body])), (other, kinds(&[RelationKind::Body]))]);
}

/// A tangent plane placed at a construction point has that point as a parent, beside the feature
/// that made the face it touches.
#[test]
fn a_tangent_plane_at_a_point_names_the_point() {
    let mut doc = Document::new("tangent");
    let base = block(&mut doc, "Base", 0.0);
    let point = add(&mut doc, json!({"type": "construction_point", "def": {"type": "at", "point": {"type": "point", "p": [5, 5, 10]}}}), "Pt");
    let face = json!({"type": "face", "at": [5, 5, 10], "name": format!("F{base}:top")});
    let plane = json!({"type": "tangent", "face": face, "at": [5, 5, 10], "point": {"type": "construct_point", "feature": point}});
    let tangent = add(&mut doc, json!({"type": "construction_plane", "plane": plane}), "Tangent");
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, tangent), vec![(base, kinds(&[RelationKind::Face])), (point, kinds(&[RelationKind::Construction]))]);
}

/// A sketch that projects the bodies of a feature, picked as a feature, has that feature as a
/// parent, whatever its bodies are called.
#[test]
fn a_link_to_a_features_bodies_names_that_feature() {
    use crate::sketch::{Link, LinkKind, LinkSource, Sketch};
    let mut doc = Document::new("feature bodies");
    let base = block(&mut doc, "Base", 0.0);
    block(&mut doc, "Other", 20.0);
    let mut sketch = Sketch::default();
    sketch.links.push(Link::new("j1".into(), LinkKind::Project, LinkSource::FeatureBodies { feature: base }));
    let outline = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Outline")).unwrap();
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, outline), vec![(base, kinds(&[RelationKind::Projection]))]);
}

/// A plane attached to its support by a picked origin and direction has the support and what both
/// picks are on as parents: here a curve of a sketch, by its centre, and a construction point.
#[test]
fn an_attached_plane_names_its_support_and_what_it_is_snapped_to() {
    use crate::construct::{AttachmentDirection, PlaneAttachment, SnapAt};
    use crate::sketch::Sketch;
    let mut doc = Document::new("attached");
    let base = block(&mut doc, "Base", 0.0);
    let sketch =
        doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: Sketch::default() }, Some("S1")).unwrap();
    let point = add(&mut doc, json!({"type": "construction_point", "def": {"type": "at", "point": {"type": "point", "p": [5, 5, 10]}}}), "Pt");
    let support: PlaneRef = serde_json::from_value(json!({"type": "face", "plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "at": [5, 5, 10], "name": format!("F{base}:top")})).unwrap();
    let origin = GeoRef::Snap {
        of: Box::new(GeoRef::SketchCurve { sketch, curve: "c1".into() }),
        kind: SnapAt::Centre,
        at: cad_values::Vec3::ZERO,
        end: None,
    };
    let attachment = PlaneAttachment {
        origin: Some(origin),
        direction: Some(AttachmentDirection::Toward(GeoRef::ConstructPoint { feature: FeatureId(point) })),
        align_y: false,
        offset: None,
        rotation: None,
    };
    let plane = PlaneRef::Attached { base: Box::new(support), attachment: Box::new(attachment) };
    let attached = doc.add_feature(FeatureKind::ConstructionPlane { plane }, Some("Attached")).unwrap();
    let r = Relations::of(&doc);
    assert_eq!(
        parents(&r, attached),
        vec![(base, kinds(&[RelationKind::Face])), (sketch, kinds(&[RelationKind::Sketch])), (point, kinds(&[RelationKind::Construction]))]
    );
}

/// A best-fit plane has the feature under each of its points as a parent.
#[test]
fn a_best_fit_plane_names_what_its_points_are_on() {
    let mut doc = Document::new("best fit");
    let at = |p: [i32; 3]| json!({"type": "construction_point", "def": {"type": "at", "point": {"type": "point", "p": p}}});
    let points: Vec<u64> = [("P1", [0, 0, 0]), ("P2", [10, 0, 0]), ("P3", [0, 10, 0])].map(|(name, p)| add(&mut doc, at(p), name)).to_vec();
    let picks: Vec<_> = points.iter().map(|id| json!({"type": "construct_point", "feature": id})).collect();
    let plane = add(&mut doc, json!({"type": "construction_plane", "plane": {"type": "best_fit", "points": picks}}), "Fit");
    let r = Relations::of(&doc);
    let construction = kinds(&[RelationKind::Construction]);
    assert_eq!(parents(&r, plane), points.iter().map(|id| (*id, construction.clone())).collect::<Vec<_>>());
}

/// A body trimmed by planes has each of its planes as a parent, as a split by one plane has its
/// plane.
#[test]
fn a_trim_by_planes_is_a_child_of_each_of_its_planes() {
    let mut doc = Document::new("trim");
    let body = block(&mut doc, "Body1", 0.0);
    doc.feature_mut(body).unwrap().body_names = vec!["Body1".into()];
    let plane = |doc: &mut Document, name: &str, distance: &str| {
        add(
            doc,
            json!({"type": "construction_plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": distance}}),
            name,
        )
    };
    let (low, high) = (plane(&mut doc, "Low", "3"), plane(&mut doc, "High", "7"));
    let on = |id: u64| PlaneRef::Construction { feature: FeatureId(id), placement: None };
    let split = doc
        .add_feature(
            FeatureKind::Split {
                body: "Body1".into(),
                plane: on(low),
                keep_name_at: None,
                plane_trim: Some(PlaneTrim { planes: vec![on(low), on(high)], keep_piece: None }),
                tool: None,
                tool_plane: false,
                tool_sheet: Default::default(),
                tool_faces: Vec::new(),
                tool_bodies: Vec::new(),
                tool_body_features: Vec::new(),
                sketch: None,
                line: None,
                curves: Vec::new(),
                extend: true,
                whole_curves: false,
                passed_by_once: true,
            },
            Some("Trim"),
        )
        .unwrap();
    let r = Relations::of(&doc);
    let ids: Vec<u64> = parents(&r, split).into_iter().map(|(p, _)| p).collect();
    assert_eq!(ids, vec![body, low, high], "{:?}", parents(&r, split));
}

/// A plane that names itself is not its own parent, and a feature that is not in the design is
/// nobody's parent.
#[test]
fn a_feature_is_never_its_own_parent() {
    let mut doc = Document::new("self");
    let plane = add(
        &mut doc,
        json!({"type": "construction_plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "5"}}),
        "P1",
    );
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &mut doc.feature_mut(plane).unwrap().kind else {
        panic!("not an offset construction plane")
    };
    **base = PlaneRef::Construction { feature: FeatureId(plane), placement: None };
    let pick = block(&mut doc, "Pick", 0.0);
    doc.feature_mut(pick).unwrap().face_names = vec!["F9999:top".into()];
    let r = Relations::of(&doc);
    assert!(parents(&r, plane).is_empty());
    assert!(children(&r, plane).is_empty());
    assert!(parents(&r, pick).is_empty(), "F9999 is not in the design");
}

/// A chain a → b → c: one level up from c is b; any depth is b and a; down from a likewise.
#[test]
fn ancestors_and_descendants_follow_the_chain_to_the_depth_asked() {
    let mut doc = Document::new("chain");
    let a = block(&mut doc, "A", 0.0);
    let b = block(&mut doc, "B", 20.0);
    let c = block(&mut doc, "C", 40.0);
    doc.feature_mut(b).unwrap().face_names = vec![format!("F{a}:top")];
    doc.feature_mut(c).unwrap().face_names = vec![format!("F{b}:top")];
    let r = Relations::of(&doc);
    assert_eq!(r.ancestors(c, Some(1)), BTreeSet::from([b]));
    assert_eq!(r.ancestors(c, None), BTreeSet::from([a, b]));
    assert_eq!(r.descendants(a, Some(1)), BTreeSet::from([b]));
    assert_eq!(r.descendants(a, None), BTreeSet::from([b, c]));
    assert!(r.ancestors(a, None).is_empty());
}

/// A join with no bodies given comes after each feature that made a body of its component,
/// as an order rule rather than a reference.
#[test]
fn a_join_without_bodies_keeps_its_order_after_what_made_a_body() {
    let mut doc = Document::new("join");
    let a = block(&mut doc, "A", 0.0);
    let join =
        add(&mut doc, json!({"type": "box", "corner": [0, 0, 10], "length": "10", "width": "10", "height": "10", "operation": "join"}), "Join");
    let r = Relations::of(&doc);
    assert_eq!(parents(&r, join), vec![(a, kinds(&[RelationKind::Order]))]);
}
