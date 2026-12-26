//! Sketch Dimension to the edge of a circle or arc (#4064): `sketch.dimension` with a point and a
//! circle or arc measures the distance from the point to its edge, with two circles or arcs the
//! gap between their edges (how far they overlap when they cross, the narrowest gap when one is
//! inside the other); it drives that distance, follows its parameter, and survives undo and
//! reopening. With `far`, a circle is measured to its far edge, the side that faces away from
//! the other entity (#26202).

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn sketch(s: &Session) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}

fn point(s: &Session, id: &str) -> Vec2 {
    let sk = sketch(s);
    sk.resolve_point(id).and_then(|p| sk.point(p)).unwrap()
}

/// A new sketch with a circle of radius `r` at `centre` (its diameter dimensioned), its centre
/// fixed when `fixed`.
fn add_circle(s: &mut Session, centre: [f64; 2], r: f64, fixed: bool) -> String {
    let id = run(s, "sketch.circle.center", json!({"center": centre, "radius": r}))["created"]["curves"][0].as_str().unwrap().to_string();
    if fixed {
        run(s, "sketch.constraint.fix", json!({"entities": [format!("{id}.center")]}));
    }
    run(s, "sketch.dimension", json!({"entities": [id], "type": "diameter", "value": 2.0 * r}));
    id
}

/// A circle of radius 5 with its centre fixed at (20, 15) (`c1`) and a point `pt` at `at`, kept
/// level with the centre.
fn circle_and_point(at: [f64; 2]) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    add_circle(&mut s, [20.0, 15.0], 5.0, true);
    run(&mut s, "sketch.point", json!({"point": at, "id": "pt"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["c1.center", "pt"], "mode": "horizontal"}));
    s
}

/// A circle of radius `ra` with its centre fixed at (10, 10) (`c1`) and a circle of radius `rb`
/// (`c2`) `x` to its right, kept level with it.
fn two_circles(ra: f64, x: f64, rb: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    add_circle(&mut s, [10.0, 10.0], ra, true);
    add_circle(&mut s, [10.0 + x, 10.0], rb, false);
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["c1.center", "c2.center"], "mode": "horizontal"}));
    s
}

fn near(s: &Session, id: &str, want: [f64; 2]) {
    let at = point(s, id);
    assert!(at.dist(Vec2::new(want[0], want[1])) < 1e-7, "{id} at {at:?}, want {want:?}");
}

#[test]
fn a_point_and_a_circle_dimension_to_its_edge() {
    let mut s = circle_and_point([32.0, 15.0]);
    // 12 from the centre, radius 5: 7 from the edge.
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["pt", "c1"]}));
    assert_eq!(r["type"], "LinearDimension", "{r}");
    assert_eq!(r["measured"], 7.0, "{r}");
    assert_eq!(r["expression"], "7 mm", "{r}");
    let param = r["param"].as_str().unwrap().to_string();
    // The parameter drives the gap: 3 puts the point 5 + 3 from the centre.
    run(&mut s, "parameters.change", json!({"name": param, "expression": "3 mm"}));
    near(&s, "pt", [28.0, 15.0]);
    // The circle and the point in the other order, with a value.
    let mut s = circle_and_point([32.0, 15.0]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "pt"], "value": 4}));
    assert_eq!(r["measured"], 4.0, "{r}");
    near(&s, "pt", [29.0, 15.0]);
}

#[test]
fn a_point_inside_the_circle_dimensions_how_far_within_the_edge_it_lies() {
    // 2 from the centre, radius 5: 3 within the edge.
    let mut s = circle_and_point([22.0, 15.0]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["pt", "c1"]}));
    assert_eq!(r["measured"], 3.0, "{r}");
    let param = r["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "1"}));
    // 1 within the edge is 4 from the centre: the point stays inside.
    near(&s, "pt", [24.0, 15.0]);
}

#[test]
fn the_circles_own_centre_is_refused() {
    let mut s = circle_and_point([32.0, 15.0]);
    for entities in [["c1.center", "c1"], ["c1", "c1.center"]] {
        let err = s.execute("sketch.dimension", &json!({"entities": entities})).unwrap_err().to_string();
        assert!(err.contains("own centre"), "{err}");
    }
}

#[test]
fn two_circles_dimension_the_gap_between_their_edges() {
    // Centres 20 apart, radii 5 and 3: a gap of 12.
    let mut s = two_circles(5.0, 20.0, 3.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"]}));
    assert_eq!(r["type"], "LinearDimension", "{r}");
    assert_eq!(r["measured"], 12.0, "{r}");
    let param = r["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "4 mm"}));
    near(&s, "c2.center", [22.0, 10.0]);
}

#[test]
fn crossing_and_nested_circles_dimension_their_overlap_and_their_narrowest_gap() {
    // Centres 6 apart, radii 5 and 3: they overlap by 2; overlapping by 1 puts them 7 apart.
    let mut s = two_circles(5.0, 6.0, 3.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c2", "c1"]}));
    assert_eq!(r["measured"], 2.0, "{r}");
    run(&mut s, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "1"}));
    near(&s, "c2.center", [17.0, 10.0]);
    // A radius 3 circle 4 off the centre of a radius 10 one: 3 at the narrowest; 1 there puts
    // it 6 off.
    let mut s = two_circles(10.0, 4.0, 3.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"]}));
    assert_eq!(r["measured"], 3.0, "{r}");
    run(&mut s, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "1"}));
    near(&s, "c2.center", [16.0, 10.0]);
}

/// #6764: enlarging the bore beyond the old outside radius must enlarge the outside too,
/// keeping the selected annulus through recompute, undo/redo and reopening.
#[test]
fn a_tube_keeps_its_bore_when_its_inner_diameter_changes() {
    fn check(s: &mut Session, inner: f64) {
        {
            let state = s.model.state();
            let ss = state.sketch(1).unwrap();
            let radius = |id| ss.sketch.radius(ss.sketch.curve_index(id).unwrap()).unwrap();
            assert!((radius("outside") - inner - 10.0).abs() < 1e-6);
            assert!((radius("bore") - inner).abs() < 1e-6);
            let annulus = ss.profiles.iter().find(|p| p.outer_curves == ["outside"]).unwrap();
            assert_eq!(annulus.hole_curves, [vec!["bore"]]);
        }
        let area = std::f64::consts::PI * ((inner + 10.0).det_powi(2) - inner.det_powi(2));
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{m}");
        let volume = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((volume / (100.0 * area) - 1.0).abs() < 0.001, "{m}");
        let body = &s.model.state().bodies[0].body;
        assert_eq!(
            body.classify_point(solidcraft_kernel::api::record::Vec3::new(0.0, 0.0, 50.0)).unwrap(),
            solidcraft_kernel::PointClass::Outside,
            "the bore stays empty"
        );
        assert_eq!(
            body.classify_point(solidcraft_kernel::api::record::Vec3::new(inner + 5.0, 0.0, 50.0)).unwrap(),
            solidcraft_kernel::PointClass::Inside,
            "the wall stays solid"
        );
    }
    for dimension_first in [false, true] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": "origin", "radius": 20, "id": "outside"}));
        run(&mut s, "sketch.circle.center", json!({"center": "origin", "radius": 10, "id": "bore"}));
        let diameter = json!({"entities": ["bore"], "type": "diameter", "value": 20});
        let wall = json!({"entities": ["bore", "outside"], "value": 10});
        let params = if dimension_first { [diameter, wall] } else { [wall, diameter] };
        let dimensions = params.map(|p| run(&mut s, "sketch.dimension", p));
        let name = dimensions[usize::from(!dimension_first)]["param"].as_str().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 100, "profiles": [{"curves": ["outside"]}]}));
        check(&mut s, 10.0);
        run(&mut s, "parameters.change", json!({"name": name, "expression": "50 mm"}));
        check(&mut s, 25.0);
        run(&mut s, "edit.undo", json!({}));
        check(&mut s, 10.0);
        run(&mut s, "edit.redo", json!({}));
        check(&mut s, 25.0);
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        check(&mut reopened, 25.0);
        run(&mut reopened, "parameters.change", json!({"name": name, "expression": "6 mm"}));
        check(&mut reopened, 3.0);
    }
}

#[test]
fn arcs_dimension_to_their_circles() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [20, 20], "start": [26, 20], "end": [14, 20]}));
    run(&mut s, "sketch.circle.center", json!({"center": [40, 20], "radius": 4}));
    run(&mut s, "sketch.point", json!({"point": [20, 0], "id": "pt"}));
    // Centres 20 apart, radii 6 and 4.
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["a1", "c1"]}));
    assert_eq!(r["measured"], 10.0, "{r}");
    // 20 below the arc's centre, radius 6.
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["pt", "a1"]}));
    assert_eq!(r["measured"], 14.0, "{r}");
}

#[test]
fn the_dimensions_undo_and_reopen() {
    let mut s = two_circles(5.0, 20.0, 3.0);
    run(&mut s, "sketch.point", json!({"point": [10, 30], "id": "pt"}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["c1.center", "pt"], "mode": "vertical"}));
    let before = sketch(&s).constraints.len();
    run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "value": 6}));
    run(&mut s, "sketch.dimension", json!({"entities": ["pt", "c1"], "value": 9}));
    let saved = s.doc.to_json();
    assert!(saved.contains("\"point_circle_distance\"") && saved.contains("\"circle_circle_distance\""), "not saved");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch": "Sketch1"}));
    near(&reopened, "c2.center", [24.0, 10.0]);
    near(&reopened, "pt", [10.0, 24.0]);
    let kinds = |s: &Session| sketch(s).constraints.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&reopened), kinds(&s));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).constraints.len(), before);
}

#[test]
fn a_gap_the_sketch_already_has_is_refused_or_driven() {
    // Tangent circles already have a gap of zero.
    let mut s = two_circles(5.0, 8.0, 3.0);
    run(&mut s, "sketch.constraint.tangent", json!({"a": "c1", "b": "c2"}));
    let err = s.execute("sketch.dimension", &json!({"entities": ["c1", "c2"]})).unwrap_err().to_string();
    assert!(err.contains("already determined"), "{err}");
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "if_redundant": "driven"}));
    assert_eq!(r["driven"], true, "{r}");
    assert!(r["measured"].as_f64().unwrap().abs() < 1e-7, "{r}");
}

#[test]
fn the_same_circle_twice_and_an_ellipse_are_refused() {
    let mut s = circle_and_point([32.0, 15.0]);
    let err = s.execute("sketch.dimension", &json!({"entities": ["c1", "c1"]})).unwrap_err().to_string();
    assert!(err.contains("two different"), "{err}");
    run(&mut s, "sketch.ellipse", json!({"center": [60, 20], "major": [70, 20], "minor_radius": 4}));
    let err = s.execute("sketch.dimension", &json!({"entities": ["pt", "e1"]})).unwrap_err().to_string();
    assert!(err.contains("cannot dimension that combination"), "{err}");
}

/// A fixed line along x from (0, 0) to (40, 0) (`l1`) and a circle of radius 5 (`c1`) with its
/// centre at (20, `y`), kept above the middle of the line.
fn line_and_circle(y: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]]}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["l1.start", "l1.end"]}));
    add_circle(&mut s, [20.0, y], 5.0, false);
    run(&mut s, "sketch.point", json!({"point": [20, -10], "id": "pt"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["pt"]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"points": ["pt", "c1.center"], "mode": "vertical"}));
    s
}

#[test]
fn two_circles_dimension_to_their_far_edges() {
    // Centres 20 apart, radii 5 and 3: both far edges are 20 + 5 + 3 = 28 apart.
    let mut s = two_circles(5.0, 20.0, 3.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "far": ["c1", "c2"]}));
    assert_eq!(r["type"], "LinearDimension", "{r}");
    assert_eq!(r["measured"], 28.0, "{r}");
    // An overall 30 puts the centres 30 − 5 − 3 = 22 apart.
    run(&mut s, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "30 mm"}));
    near(&s, "c2.center", [32.0, 10.0]);
    // Far edge of the first (x = 5) to the near edge of the second (x = 29): 24; and the near
    // edge of the first (x = 15) to the far edge of the second (x = 35): 20.
    for (far, want) in [("c1", 24.0), ("c2", 20.0)] {
        let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "far": [far], "driven": true}));
        assert!((r["measured"].as_f64().unwrap() - want).abs() < 1e-7, "{far}: {r}");
    }
}

#[test]
fn a_far_edge_of_one_circle_drives_the_distance_from_the_other() {
    // Far edge of c1 to the near edge of c2: 20 + 5 − 3 = 22; 26 puts the centres 24 apart.
    let mut s = two_circles(5.0, 20.0, 3.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "far": ["c1"]}));
    assert_eq!(r["measured"], 22.0, "{r}");
    run(&mut s, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "26 mm"}));
    near(&s, "c2.center", [34.0, 10.0]);
}

#[test]
fn a_line_and_the_far_side_of_a_circle_dimension_to_its_far_edge() {
    // The centre 15 above the line, radius 5: the far edge is 20 from the line.
    let mut s = line_and_circle(15.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["l1", "c1"], "far": ["c1"]}));
    assert_eq!(r["type"], "LinearDimension", "{r}");
    assert_eq!(r["measured"], 20.0, "{r}");
    // 30 to the far edge puts the centre 25 above the line, on the side it was drawn on.
    run(&mut s, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "30 mm"}));
    near(&s, "c1.center", [20.0, 25.0]);
    // A line through the circle measures to its far edge as well.
    let mut s = line_and_circle(2.0);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "l1"], "far": ["c1"], "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - 7.0).abs() < 1e-7, "{r}");
}

#[test]
fn far_edges_save_reopen_and_undo() {
    let mut s = two_circles(5.0, 20.0, 3.0);
    let before = sketch(&s).constraints.len();
    run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "far": ["c1", "c2"], "value": 30}));
    let saved = s.doc.to_json();
    assert!(saved.contains("\"overall\""), "not saved");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch": "Sketch1"}));
    near(&reopened, "c2.center", [32.0, 10.0]);
    let kinds = |s: &Session| sketch(s).constraints.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&reopened), kinds(&s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).constraints.len(), before);
    // The line's far flag too.
    let mut s = line_and_circle(15.0);
    run(&mut s, "sketch.dimension", json!({"entities": ["l1", "c1"], "far": ["c1"], "value": 30}));
    let saved = s.doc.to_json();
    assert!(saved.contains("\"far\":true") || saved.contains("\"far\": true"), "not saved");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch": "Sketch1"}));
    near(&reopened, "c1.center", [20.0, 25.0]);
}

#[test]
fn far_is_refused_where_it_means_nothing() {
    let mut s = two_circles(5.0, 20.0, 3.0);
    let err = s.execute("sketch.dimension", &json!({"entities": ["c1", "c2"], "far": ["c3"]})).unwrap_err().to_string();
    assert!(err.contains("not one of the `entities`"), "{err}");
    let err = s.execute("sketch.dimension", &json!({"entities": ["c1", "c2"], "far": "c1"})).unwrap_err().to_string();
    assert!(err.contains("`far` must list"), "{err}");
    // An arc and its own end point give the arc's length, which has no far edge.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}));
    let err = s.execute("sketch.dimension", &json!({"entities": ["a1.start", "a1"], "far": ["a1"]})).unwrap_err().to_string();
    assert!(err.contains("`far` takes a circle or arc"), "{err}");
    // A line has no far edge, even beside a circle that does.
    let mut s = line_and_circle(15.0);
    let err = s.execute("sketch.dimension", &json!({"entities": ["l1", "c1"], "far": ["l1", "c1"]})).unwrap_err().to_string();
    assert!(err.contains("`far` names `l1`, which is not a circle or arc"), "{err}");
    // One circle inside the other (radii 1 and 10, centres 2 apart): no far edge.
    let mut s = two_circles(1.0, 2.0, 10.0);
    for far in [json!(["c1"]), json!(["c2"]), json!(["c1", "c2"])] {
        let err = s.execute("sketch.dimension", &json!({"entities": ["c1", "c2"], "far": far})).unwrap_err().to_string();
        assert!(err.contains("do not lie one inside the other"), "{err}");
    }
}

/// A circle of radius 5 with its centre fixed at (10, 10) (`c1`) and a circle of radius 3 at
/// (30, 22) (`c2`), its centre held 12 above the first one's.
fn two_circles_off_level() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    add_circle(&mut s, [10.0, 10.0], 5.0, true);
    add_circle(&mut s, [30.0, 22.0], 3.0, false);
    run(&mut s, "sketch.dimension", json!({"entities": ["c1.center", "c2.center"], "type": "vertical", "value": 12}));
    s
}

/// The kind of the sketch's last constraint.
fn last(s: &Session) -> solidcraft_sketch::ConstraintKind {
    sketch(s).constraints.last().unwrap().kind.clone()
}

/// As for two points, where the text of a dimension between two circles is chooses how it
/// measures: across from the circles the gap along the line through their centres; pulled past
/// one, up or down from it the gap along x, sideways the gap along y. Centres 20 apart along x
/// and 12 along y, radii 5 and 3: the gap is 12 along x and 4 along y.
#[test]
fn the_text_of_a_dimension_between_circles_chooses_aligned_horizontal_or_vertical() {
    use solidcraft_sketch::{ConstraintKind as K, LinearAxis as A};
    let aligned = cad_geom::det::hypot(20.0, 12.0) - 8.0;
    for (at, axis, want) in [
        ([14.0, 26.0], A::Aligned, aligned),
        ([40.0, 40.0], A::Horizontal, 12.0),
        ([50.0, 20.0], A::Vertical, 4.0),
        ([0.0, -2.0], A::Horizontal, 12.0),
    ] {
        let mut s = two_circles_off_level();
        let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "text_at": at, "driven": true}));
        assert!((r["measured"].as_f64().unwrap() - want).abs() < 1e-5, "{at:?}: {r}");
        assert!(matches!(last(&s), K::CircleCircleDistance { axis: a, .. } if a == axis), "{at:?}: {:?}", last(&s));
    }
    // Driving along x, a gap of 10 moves the second circle along x only.
    let mut s = two_circles_off_level();
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "text_at": [40, 40]}));
    run(&mut s, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "10 mm"}));
    near(&s, "c2.center", [28.0, 22.0]);
}

/// `type` (or `orientation`) horizontal or vertical measures along x or y wherever the text is,
/// to the near or far edges `far` names: both far edges are 28 apart along x.
#[test]
fn a_dimension_between_circles_takes_horizontal_or_vertical_by_type() {
    use solidcraft_sketch::{ConstraintKind as K, LinearAxis as A, TwoCircles};
    let mut s = two_circles_off_level();
    for (p, axis, want) in [
        (json!({"type": "horizontal"}), A::Horizontal, 12.0),
        (json!({"type": "distance_y", "text_at": [40, 40]}), A::Vertical, 4.0),
        (json!({"orientation": "horizontal", "text_at": [50, 20]}), A::Horizontal, 12.0),
        (json!({"orientation": "aligned", "text_at": [40, 40]}), A::Aligned, cad_geom::det::hypot(20.0, 12.0) - 8.0),
    ] {
        let mut p = p;
        p["entities"] = json!(["c1", "c2"]);
        p["driven"] = json!(true);
        let r = run(&mut s, "sketch.dimension", p.clone());
        assert!((r["measured"].as_f64().unwrap() - want).abs() < 1e-5, "{p}: {r}");
        assert!(matches!(last(&s), K::CircleCircleDistance { axis: a, .. } if a == axis), "{p}: {:?}", last(&s));
    }
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "far": ["c1", "c2"], "text_at": [40, 40], "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - 28.0).abs() < 1e-7, "{r}");
    assert!(matches!(last(&s), K::CircleCircleDistance { circles: TwoCircles::Overall, axis: A::Horizontal, .. }), "{:?}", last(&s));
}

/// A horizontal dimension between circles saves its axis, reopens with it and undoes in one step.
#[test]
fn a_horizontal_dimension_between_circles_saves_reopens_and_undoes() {
    let mut s = two_circles_off_level();
    let before = sketch(&s).constraints.len();
    run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "type": "horizontal", "value": 10}));
    near(&s, "c2.center", [28.0, 22.0]);
    let saved = s.doc.to_json();
    assert!(saved.contains("\"axis\":\"horizontal\"") || saved.contains("\"axis\": \"horizontal\""), "not saved");
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch": "Sketch1"}));
    near(&reopened, "c2.center", [28.0, 22.0]);
    let kinds = |s: &Session| sketch(s).constraints.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&reopened), kinds(&s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).constraints.len(), before);
    near(&s, "c2.center", [30.0, 22.0]);
}

/// A slot's two caps measure their centre-to-centre distance, and both far edges its overall
/// length, along x or y too. Caps of radius 5 centred at (−16, −12) and (16, 12): 32 apart
/// along x, and 24 + 10 = 34 overall along y.
#[test]
fn a_slots_caps_dimension_along_x_or_y() {
    use solidcraft_sketch::{ConstraintKind as K, LinearAxis as A, TwoCircles};
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let sl = run(&mut s, "sketch.slot.center_point", json!({"center": [0, 0], "end": [16, 12], "width": 10}));
    let cap = |i: usize| sl["curves"][i].as_str().unwrap().to_string();
    let (right, left) = (cap(1), cap(3));
    let r = run(&mut s, "sketch.dimension", json!({"entities": [right, left], "type": "horizontal", "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - 32.0).abs() < 1e-7, "{r}");
    assert!(matches!(last(&s), K::DistanceX { .. }), "{:?}", last(&s));
    let r = run(&mut s, "sketch.dimension", json!({"entities": [right, left], "far": [right, left], "type": "vertical", "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - 34.0).abs() < 1e-7, "{r}");
    assert!(matches!(last(&s), K::CircleCircleDistance { circles: TwoCircles::Overall, axis: A::Vertical, .. }), "{:?}", last(&s));
}

/// A circle of radius 1 at (12, 40) lies apart from one of radius 10 at (10, 10), but inside its
/// reach along x. Its far edge measured from the other along x means nothing: the type is
/// refused, and text pulled up past it keeps the aligned distance, 30.07 − 10 + 1.
#[test]
fn a_far_edge_inside_the_other_circles_reach_along_an_axis_stays_aligned() {
    use solidcraft_sketch::{ConstraintKind as K, LinearAxis as A};
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    add_circle(&mut s, [10.0, 10.0], 10.0, true);
    add_circle(&mut s, [12.0, 40.0], 1.0, false);
    let err = s
        .execute("sketch.dimension", &json!({"entities": ["c1", "c2"], "far": ["c2"], "type": "horizontal", "driven": true}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("along the dimension"), "{err}");
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "far": ["c2"], "text_at": [13, 60], "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - (cad_geom::det::hypot(2.0, 30.0) - 10.0 + 1.0)).abs() < 1e-5, "{r}");
    assert!(matches!(last(&s), K::CircleCircleDistance { axis: A::Aligned, .. }), "{:?}", last(&s));
}

/// Near edges that overlap along the axis: circles of radii 5 and 3 at (0, 0) and (4, 20) lie
/// apart, but along x they cross. Text pulled up past them keeps the gap between them, aligned
/// (20.396 − 8); an explicit horizontal measures how far they overlap along x, 5 + 3 − 4 = 4.
#[test]
fn near_edges_that_overlap_along_an_axis_stay_aligned_unless_asked() {
    use solidcraft_sketch::{ConstraintKind as K, LinearAxis as A, TwoCircles};
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    add_circle(&mut s, [0.0, 0.0], 5.0, true);
    add_circle(&mut s, [4.0, 20.0], 3.0, false);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "text_at": [6, 32], "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - (cad_geom::det::hypot(4.0, 20.0) - 8.0)).abs() < 1e-5, "{r}");
    assert!(matches!(last(&s), K::CircleCircleDistance { circles: TwoCircles::Apart, axis: A::Aligned, .. }), "{:?}", last(&s));
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["c1", "c2"], "type": "horizontal", "driven": true}));
    assert!((r["measured"].as_f64().unwrap() - 4.0).abs() < 1e-5, "{r}");
    assert!(matches!(last(&s), K::CircleCircleDistance { circles: TwoCircles::Crossing, axis: A::Horizontal, .. }), "{:?}", last(&s));
}

/// A circle of radius 5 with its centre fixed at (20, 15) (`c1`) and a free point `pt` at `at`.
fn circle_and_free_point(at: [f64; 2]) -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    add_circle(&mut s, [20.0, 15.0], 5.0, true);
    run(&mut s, "sketch.point", json!({"point": at, "id": "pt"}));
    s
}

/// A point and a circle measure to the near edge or, named by `far`, the far one, and aligned or
/// along x or y as `type` or the place of the text says. The point is 12 right of the centre and
/// 9 above it, 15 from it; the radius is 5. Either pick order gives the same.
#[test]
fn a_point_dimensions_to_either_edge_of_a_circle_aligned_or_along_an_axis() {
    use solidcraft_sketch::{ConstraintKind as K, LinearAxis as A};
    let mut s = circle_and_free_point([32.0, 24.0]);
    for (p, is_far, axis, want) in [
        (json!({}), false, A::Aligned, 10.0),
        (json!({"far": ["c1"]}), true, A::Aligned, 20.0),
        (json!({"type": "horizontal"}), false, A::Horizontal, 7.0),
        (json!({"type": "horizontal", "far": ["c1"]}), true, A::Horizontal, 17.0),
        (json!({"orientation": "vertical"}), false, A::Vertical, 4.0),
        (json!({"type": "distance_y", "far": ["c1"]}), true, A::Vertical, 14.0),
        (json!({"text_at": [20, 30]}), false, A::Aligned, 10.0),
        (json!({"text_at": [36, 40]}), false, A::Horizontal, 7.0),
        (json!({"text_at": [50, 24], "far": ["c1"]}), true, A::Vertical, 14.0),
        (json!({"text_at": [36, 40], "orientation": "aligned"}), false, A::Aligned, 10.0),
    ] {
        for entities in [json!(["pt", "c1"]), json!(["c1", "pt"])] {
            let mut p = p.clone();
            p["entities"] = entities;
            p["driven"] = json!(true);
            let r = run(&mut s, "sketch.dimension", p.clone());
            assert!((r["measured"].as_f64().unwrap() - want).abs() < 1e-5, "{p}: {r}");
            assert!(matches!(last(&s), K::PointCircleDistance { axis: a, far, .. } if a == axis && far == is_far), "{p}: {:?}", last(&s));
        }
    }
}

/// Along x from the far edge, x = 15, a value of 30 puts the point at x = 45 and leaves its
/// height; its parameter then moves it to x = 35. It saves, reopens the same, and undoes.
#[test]
fn a_horizontal_distance_to_a_circles_far_edge_drives_saves_reopens_and_undoes() {
    let mut s = circle_and_free_point([32.0, 24.0]);
    let before = sketch(&s).constraints.len();
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["pt", "c1"], "far": ["c1"], "type": "horizontal", "value": 30}));
    near(&s, "pt", [45.0, 24.0]);
    let saved = s.doc.to_json();
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    run(&mut reopened, "sketch.edit", json!({"sketch": "Sketch1"}));
    let kinds = |s: &Session| sketch(s).constraints.iter().map(|c| c.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&reopened), kinds(&s));
    near(&reopened, "pt", [45.0, 24.0]);
    run(&mut reopened, "parameters.change", json!({"name": r["param"].as_str().unwrap(), "expression": "20 mm"}));
    near(&reopened, "pt", [35.0, 24.0]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).constraints.len(), before);
    near(&s, "pt", [32.0, 24.0]);
}

/// A point within the circle's reach along x, 3 right of the centre and 25 above it: along x the
/// rightmost point is 2 past it and the leftmost 8 before it, whether the type or the text asks.
/// Inside the circle, 2 from the centre, the far edge is 5 + 2 away. An arc is measured to its
/// whole circle.
#[test]
fn a_point_over_or_inside_a_circle_dimensions_to_the_edge_named() {
    let measure = |s: &mut Session, p: Value| run(s, "sketch.dimension", p)["measured"].as_f64().unwrap();
    let mut s = circle_and_free_point([23.0, 40.0]);
    for place in [json!({"type": "horizontal"}), json!({"text_at": [22, 60]})] {
        for (far, want) in [(json!([]), 2.0), (json!(["c1"]), 8.0)] {
            let mut p = place.clone();
            (p["entities"], p["far"], p["driven"]) = (json!(["pt", "c1"]), far, json!(true));
            assert!((measure(&mut s, p.clone()) - want).abs() < 1e-5, "{p}");
        }
    }
    let mut s = circle_and_free_point([22.0, 15.0]);
    assert!((measure(&mut s, json!({"entities": ["pt", "c1"], "far": ["c1"], "driven": true})) - 7.0).abs() < 1e-5);
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}));
    run(&mut s, "sketch.point", json!({"point": [20, 30], "id": "pt"}));
    assert!((measure(&mut s, json!({"entities": ["pt", "a1"], "far": ["a1"], "type": "horizontal", "driven": true})) - 30.0).abs() < 1e-5);
}

/// A reference dimension from a point 12 right of the centre, 7 outside the radius of 5. The
/// point then moves to 3 from the centre, 2 within the edge. Made driving, the dimension holds
/// it there instead of moving it out to 7 from the centre.
#[test]
fn a_reference_distance_whose_point_crossed_the_edge_drives_it_where_it_is() {
    let mut s = circle_and_point([32.0, 15.0]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["pt", "c1"], "driven": true}));
    let id = r["created"]["dimensions"][0].clone();
    run(&mut s, "sketch.move", json!({"entities": ["pt"], "translate": [-9, 0]}));
    near(&s, "pt", [23.0, 15.0]);
    run(&mut s, "sketch.toggle_driven", json!({"constraint": id, "driven": false}));
    near(&s, "pt", [23.0, 15.0]);
    assert!(
        matches!(last(&s), solidcraft_sketch::ConstraintKind::PointCircleDistance { value, inside: true, .. } if (value - 2.0).abs() < 1e-6),
        "{:?}",
        last(&s)
    );
}

/// `far` names a body's circular edge as `entities` does. The rim has radius 5 about (20, 15), 25
/// from a free point at (0, 0): 20 to its near edge and 30 to its far one, 25 to its rightmost point. The
/// dimension drives the free point and adds one projection, and undo takes both away.
#[test]
fn far_names_a_bodys_round_edge_as_entities_does() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "pt", "connect": false}));
    let before = s.doc.to_json();
    let rim = json!({"edge": [25, 15, 10]});
    for (far, ty, want) in [(json!([]), "auto", 20.0), (json!([rim]), "auto", 30.0), (json!([rim]), "horizontal", 25.0)] {
        for entities in [json!(["pt", rim]), json!([rim, "pt"])] {
            run(&mut s, "sketch.dimension", json!({"entities": entities, "far": far, "type": ty}));
            let solidcraft_sketch::ConstraintKind::PointCircleDistance { value, .. } = last(&s) else { panic!("{:?}", last(&s)) };
            assert!((value - want).abs() < 1e-6, "{entities} {far} {ty}: {value}");
            assert_eq!(sketch(&s).links.len(), 1);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc.to_json(), before);
        }
    }
    let other = json!({"edge": [25, 15, 0]});
    let refused = s.execute("sketch.dimension", &json!({"entities": ["pt", rim], "far": [other]})).unwrap_err().to_string();
    assert!(refused.contains("not one of the `entities`"), "{refused}");
    assert_eq!(s.doc.to_json(), before);
    // Held at the origin, the point leaves nothing to drive: a reference dimension, to the far
    // edge all the same.
    run(&mut s, "sketch.constraint.coincident", json!({"a": "pt", "b": "origin"}));
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["pt", rim], "far": [rim], "if_redundant": "driven"}));
    assert_eq!(r["redundant"], json!(true), "{r}");
    let measured = solidcraft_sketch::measure_dimension(&sketch(&s), &last(&s)).unwrap();
    assert!((measured - 30.0).abs() < 1e-6, "{measured}");
}
