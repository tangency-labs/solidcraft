use cad_values::{Vec2, Vec3};
use solidcraft_sketch::{ConstraintKind, CurveKind, Sketch};

use super::*;
use crate::drawing::dimension::{BodyPoint, ModelEdge, ModelFace, ModelPoint, Silhouette};
use crate::drawing::measure::{LinearDirection, Reading, SilhouetteSide};
use crate::{FeatureKind, Operation, PlaneRef, ProfileSel, SketchId, point_expr};

/// A design of four boxes, F1 to F4, with F4 moved before F3 in the timeline.
fn design() -> Document {
    let mut doc = Document::new("coverage");
    for i in 0..4 {
        let kind = FeatureKind::Box {
            corner: point_expr(Vec3::new(20.0 * i as f64, 0.0, 0.0)),
            length: "10".into(),
            width: "10".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        assert_eq!(doc.add_feature(kind, None).unwrap(), i + 1);
    }
    doc.features.swap(2, 3);
    doc
}

fn edge(name: &str) -> ModelEdge {
    ModelEdge { body: "Body1".into(), origin_feature: 1, name: name.into(), path: Vec::new() }
}

fn face(name: &str) -> ModelFace {
    ModelFace { body: "Body1".into(), origin_feature: 1, name: name.into(), path: Vec::new() }
}

fn corner(edges: &[&str]) -> BodyPoint {
    BodyPoint {
        body: "Body1".into(),
        origin_feature: 1,
        edges: edges.iter().map(|e| e.to_string()).collect(),
        centre: false,
        end_of_first: None,
        extreme: None,
        extreme_along: None,
        path: Vec::new(),
    }
}

/// The feature an edge, a face or a corner by these names covers.
fn covers_edge(t: &Timeline, name: &str) -> Option<u64> {
    t.covers(Reference::Edge(&edge(name)))
}

fn covers_face(t: &Timeline, name: &str) -> Option<u64> {
    t.covers(Reference::Face(&face(name)))
}

/// An edge covers the latest feature in the timeline among its faces, not the highest id; a
/// corner the latest among all its edges' faces; a face its own feature.
#[test]
fn a_reference_covers_the_latest_feature_that_made_its_faces() {
    let t = Timeline::of(&design());
    assert_eq!(covers_edge(&t, "F1:+z|F2:top"), Some(2));
    assert_eq!(covers_edge(&t, "F3:side|F4:top"), Some(3), "F3 comes after F4");
    assert_eq!(covers_edge(&t, "F1:+x|F1:-y"), Some(1));
    assert_eq!(t.covers(Reference::Point(&corner(&["F1:+x|F1:-y", "F1:-y|F4:top"]))), Some(4));
    assert_eq!(covers_face(&t, "F2:top"), Some(2));
}

/// A pattern copy's face is the pattern's, a split piece's neighbours don't count, and a face of
/// no feature adds nothing.
#[test]
fn copies_pieces_and_faces_of_no_feature() {
    let t = Timeline::of(&design());
    assert_eq!(covers_face(&t, "F1:side:l1@F2.1"), Some(2));
    assert_eq!(covers_face(&t, "F1:top#[F3:side:l2,F4:side:l2]"), Some(1));
    assert_eq!(covers_edge(&t, "Body1:face:3|F2:top"), Some(2));
    assert_eq!(covers_edge(&t, "Body1:face:3|Body1:face:4"), None);
    assert_eq!(covers_face(&t, "Plate:rim.end"), None);
}

/// A reference that names a feature the timeline doesn't have covers nothing, and names that
/// don't read cover nothing.
#[test]
fn a_gone_feature_or_a_bad_name_covers_nothing() {
    let t = Timeline::of(&design());
    assert_eq!(covers_edge(&t, "F1:+x|F9:top"), None);
    for bad in ["", "|", "F1:blend:", "F1:top#[", &"F1:inner:".repeat(64), &"x".repeat(1 << 21)] {
        assert_eq!(covers_edge(&t, bad), None, "{}", bad.len());
        assert_eq!(covers_face(&t, bad), None, "{}", bad.len());
    }
    assert_eq!(t.covers(Reference::Point(&corner(&[]))), None);
}

/// A dimension's references are one list: its paths and what it covers are both read from it, each
/// reference's path and names from the same record.
#[test]
fn a_dimensions_paths_and_coverage_read_one_list() {
    let t = Timeline::of(&design());
    let on = |name: &str, path: &[u64]| Silhouette { face: ModelFace { path: path.to_vec(), ..face(name) }, side: SilhouetteSide::Near };
    let kind = DimensionKind::Silhouettes { a: on("F2:top", &[7]), b: on("F3:side", &[8, 9]), direction: LinearDirection::Aligned };
    assert_eq!(kind.paths(), [&[7][..], &[8, 9][..]]);
    assert_eq!(kind.references().into_iter().map(|r| t.covers(r)).collect::<Vec<_>>(), [Some(2), Some(3)]);
}

/// The feature a face's name says made it: its own, a copy's pattern, none for a face of no
/// feature or a name that doesn't read.
#[test]
fn a_face_is_made_by_the_feature_its_name_says() {
    assert_eq!(made_by("F2:top"), Some(2));
    assert_eq!(made_by("F1:side:l1@F2.1"), Some(2));
    assert_eq!(made_by("F1:top#[F3:side:l2,F4:side:l2]"), Some(1));
    for none in ["Body1:face:3", "Plate:rim.end", "", "F1:blend:"] {
        assert_eq!(made_by(none), None, "{none}");
    }
}

/// A cap is a whole face of the feature at its start, its end, or its sketch plane's top or bottom:
/// not a side, a copy, a piece, or another feature's.
#[test]
fn a_cap_is_a_whole_start_end_top_or_bottom_face_of_the_feature() {
    for cap in ["F3:start", "F3:end", "F3:top", "F3:bottom"] {
        assert!(is_cap(cap, 3), "{cap}");
        assert!(!is_cap(cap, 2), "{cap} isn't F2's");
    }
    for not in ["F3:side:l1", "F3:+z", "F3:top@F4.1", "F3:top#[F1:side:l2]", "F3:face:2", "", "F3:"] {
        assert!(!is_cap(not, 3), "{not}");
    }
}

/// Sketch F1 of a circle `hole` round (30, 20) and a line `side` from (0, 40), extruded as F2, and the
/// ids of the sketch's dimensions: the circle's diameter, and how far across its centre is from the
/// sketch's origin and from the line's start.
fn sketched() -> (Document, [String; 3]) {
    let mut sketch = Sketch::new();
    let hole = sketch.add_circle(Vec2::new(30.0, 20.0), 10.0, None, Some("hole")).unwrap();
    let side = sketch.add_line(Vec2::new(0.0, 40.0), Vec2::new(60.0, 40.0), None, None, Some("side")).unwrap();
    let CurveKind::Circle { c: centre, .. } = sketch.curves[hole].kind else { panic!("not a circle") };
    let CurveKind::Line { a: start, .. } = sketch.curves[side].kind else { panic!("not a line") };
    let dimensions = [
        ConstraintKind::Diameter { c: hole, value: 20.0 },
        ConstraintKind::DistanceX { p: 0, q: centre, value: 30.0 },
        ConstraintKind::DistanceX { p: start, q: centre, value: 30.0 },
    ]
    .map(|kind| sketch.add_constraint(kind, None).unwrap());
    let mut doc = Document::new("sketched");
    let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
    let extrude = FeatureKind::Extrude {
        thin: None,
        sketch: SketchId(sketch),
        profiles: ProfileSel::All,
        extent: serde_json::from_value(serde_json::json!({"distance": "5"})).unwrap(),
        operation: Operation::NewBody,
        targets: Vec::new(),
        target_features: Vec::new(),
    };
    assert_eq!((sketch, doc.add_feature(extrude, None).unwrap()), (1, 2));
    (doc, dimensions)
}

/// What a sketch made is told by the names alone (#39134): a face swept from it, as it is, copied, in a
/// shell's inner wall or in the round along one of its edges. Not a cap, which another feature's hole may
/// go through, a round across a corner of the profile, whose size is its own, nor another feature's face.
#[test]
fn a_reference_is_a_sketchs_by_the_faces_it_names() {
    let (doc, _) = sketched();
    let made = [
        "F2:side:hole|F2:start",
        "F2:start|F5:blend(F2:side:hole|F2:start)",
        "F2:side:hole|F5:blend(F2:side:hole|F2:start)",
        "F2:top|F5:inner(F2:side:hole)",
        "F2:side:hole@F5.1|F2:top@F5.1",
        "F2:side:hole|F4:+z",
    ];
    let other = [
        "F2:top|F5:side",
        "F2:start|F5:blend(F2:side:side|F2:side:hole)",
        "F2:top|F6:blend(F2:top|F5:side)",
        "F4:+x|F4:-y",
        "Body1:face:3|F2:top",
        "F9:side:hole|F9:start",
        "",
    ];
    for (names, from_it) in [(&made[..], true), (&other[..], false)] {
        for &name in names {
            assert_eq!(made_from_sketch(&doc, Reference::Edge(&edge(name)), 1), from_it, "{name}");
            assert_eq!(made_from_sketch(&doc, Reference::Point(&corner(&["F4:+x|F4:-y", name])), 1), from_it, "a corner on {name}");
        }
    }
    assert!(!made_from_sketch(&doc, Reference::Edge(&edge(made[0])), 7), "of another sketch");
    assert!(made_from_sketch(&doc, Reference::Face(&face("F2:side:hole")), 1));
    assert!(!made_from_sketch(&doc, Reference::Face(&face("F2:top")), 1));
}

/// A dimension measures what one of the sketch's defines when its ends are the sketch's. An end the
/// sketch only refers to, its origin or a construction line, may be another feature's.
#[test]
fn a_dimension_measures_a_sketchs_where_the_sketch_drew_its_ends() {
    let (mut doc, [diameter, from_origin, from_side]) = sketched();
    let round = |name: &str| DimensionKind::Radial { edge: edge(name), diameter: true, linear: None };
    let across = |a: &str, b: &str| {
        let [a, b] = [a, b].map(|name| ModelPoint::Body(corner(&[name])));
        DimensionKind::Linear { a, b, direction: LinearDirection::Horizontal, reading: Reading::Projected }
    };
    let (own, other) = ("F2:side:hole|F2:start", "F4:+x|F4:-y");
    assert!(measures_sketched(&doc, &round(own), 1, &diameter));
    assert!(!measures_sketched(&doc, &round("F2:top|F5:side"), 1, &diameter));
    for (constraint, a, b, measures) in [
        (&from_origin, own, own, true),
        (&from_origin, other, own, true),
        (&from_origin, own, other, false),
        (&from_origin, other, other, false),
        (&from_side, own, own, true),
        (&from_side, other, own, false),
    ] {
        assert_eq!(measures_sketched(&doc, &across(a, b), 1, constraint), measures, "{constraint} from {a} to {b}");
    }
    let sketch = doc.sketch_mut(1).unwrap();
    sketch.curves.iter_mut().filter(|curve| curve.id == "side").for_each(|curve| curve.construction = true);
    assert!(measures_sketched(&doc, &across(other, own), 1, &from_side), "from a construction line");
    assert!(!measures_sketched(&doc, &round(own), 1, "gone") && !measures_sketched(&doc, &round(own), 2, &diameter));
}

/// Each feature's state, by the module's order of rules: suppressed and rolled back first, then
/// covered, then by how the views draw it. An annotation that names one feature twice covers it
/// once; one that covers two features is listed by each.
#[test]
fn each_state_comes_from_its_rule_in_order() {
    let mut doc = design();
    let order: Vec<u64> = doc.features.iter().map(|f| f.id).collect();
    assert_eq!(order, [1, 2, 4, 3]);
    let (top, side) = (edge("F1:+z|F2:top"), edge("F1:+x|F1:-y"));
    let annotations =
        || vec![("d1", vec![Reference::Edge(&top), Reference::Edge(&top)]), ("d2", vec![Reference::Edge(&top), Reference::Edge(&side)])];
    let mut drawn = Drawn::default();
    drawn.exact.extend([1, 2, 4]);
    drawn.inexact.extend([3, 4]);
    let states =
        |doc: &Document, drawn: &Drawn| of(doc, annotations(), drawn).into_iter().map(|f| (f.feature, f.state, f.by, f.why)).collect::<Vec<_>>();
    assert_eq!(
        states(&doc, &drawn),
        [
            (1, State::Covered, vec!["d2"], None),
            (2, State::Covered, vec!["d1", "d2"], None),
            (4, State::NotCovered, vec![], None),
            (3, State::Unknown, vec![], Some("the faces a view draws of it aren't named from exact history, so what it made can't be told")),
        ]
    );
    // Only reference parts draw F3, and nothing draws F4.
    let drawn = Drawn { reference: [3].into(), ..Drawn::default() };
    let left: Vec<_> = states(&doc, &drawn).into_iter().skip(2).map(|(_, state, _, why)| (state, why)).collect();
    assert_eq!(left, [(State::NotApplicable, Some("no view draws a face it made")), (State::NotApplicable, Some("only reference parts draw it"))]);
    // Suppressed F2 and rolled-back F3 are not applicable, covered or not.
    doc.features[1].suppressed = true;
    doc.marker = Some(3);
    let all = states(&doc, &drawn);
    assert_eq!((all[1].1, all[1].3), (State::NotApplicable, Some("it is suppressed")));
    assert_eq!((all[3].1, all[3].3), (State::NotApplicable, Some("it is rolled back")));
    assert_eq!(all[0].1, State::Covered);
}
