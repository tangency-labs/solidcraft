//! Infinite lines (#1359): a line type through two points, construction geometry that reaches
//! across the whole view, a boundary along its whole line, never trimmed, filleted or in a
//! profile.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_sketch::{ConstraintKind, CurveKind, Sketch};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn sketch(s: &Session) -> Sketch {
    s.doc.sketch(s.active_sketch.unwrap()).unwrap().clone()
}

fn curve<'a>(sk: &'a Sketch, id: &str) -> &'a solidcraft_sketch::Curve {
    sk.curves.get(sk.curve_index(id).unwrap()).unwrap()
}

fn new_sketch() -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

#[test]
fn a_short_horizontal_reference_holds_through_dimension_edits_drag_and_reopen() {
    let mut s = new_sketch();
    let id = s.active_sketch.unwrap();
    // A saved infinite line may have very close defining points (#11001).
    let sk = s.doc_mut().sketch_mut(id).unwrap();
    let end = sk.add_point(Vec2::new(6.36e-8, 0.0), Some("axis.end")).unwrap();
    let arm_end = sk.add_point(Vec2::new(12.0, 10.0), Some("arm.end")).unwrap();
    let axis = sk.add_line_pts(0, end, Some("axis")).unwrap();
    sk.curves[axis].infinite = true;
    sk.curves[axis].construction = true;
    sk.add_line_pts(0, arm_end, Some("arm")).unwrap();
    sk.add_constraint(solidcraft_sketch::ConstraintKind::Horizontal { l: axis }, None).unwrap();
    s.refresh();

    let check = |s: &Session, degrees: f64| {
        let state = s.model.state();
        let solved = state.sketch(id).unwrap();
        assert!(solved.report.ok(), "{:?}", solved.report);
        let axis = solved.sketch.points[end].pos.normalized().unwrap();
        let arm = solved.sketch.points[arm_end].pos.normalized().unwrap();
        assert!(axis.dist(Vec2::X) < 1e-6, "the horizontal reference rotated: {axis:?}");
        assert!((arm.y.det_atan2(arm.x) - degrees.to_radians()).abs() < 1e-6, "the free line has the wrong angle: {arm:?}");
    };
    let out = run(&mut s, "sketch.dimension", json!({"entities": ["axis", "arm"], "type": "angle", "value": "30 deg"}));
    check(&s, 30.0);
    run(&mut s, "parameters.change", json!({"name": out["param"], "expression": "15 deg"}));
    check(&s, 15.0);
    let at = sketch(&s).points[arm_end].pos;
    run(&mut s, "sketch.drag", json!({"entity": "arm.end", "from": [at.x, at.y], "to": [14, 10]}));
    run(&mut s, "sketch.drag_end", json!({}));
    check(&s, 15.0);
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    *s.doc_mut() = doc;
    s.refresh();
    check(&s, 15.0);
}

fn profiles(s: &Session) -> usize {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().profiles.len()
}

#[test]
fn construction_line_methods_make_infinite_lines_with_direction_constraints() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [3, 4]], "ids": ["reference"], "infer": false}));
    for (mode, expected) in [
        ("horizontal", Vec2::new(1.0, 0.0)),
        ("vertical", Vec2::new(0.0, 1.0)),
        ("angle", Vec2::new(0.5, 3.0_f64.sqrt() / 2.0)),
        ("parallel", Vec2::new(0.6, 0.8)),
        ("perpendicular", Vec2::new(-0.8, 0.6)),
    ] {
        let out = run(&mut s, "sketch.construction_line", json!({"mode": mode, "at": [10, 10], "curve": "reference", "angle": 60}));
        let sk = sketch(&s);
        let id = out["curves"][0].as_str().unwrap();
        let c = curve(&sk, id);
        assert!(c.infinite && c.construction);
        let CurveKind::Line { a, b } = c.kind else { panic!("expected a line") };
        let direction = (sk.point(b).unwrap() - sk.point(a).unwrap()).normalized().unwrap();
        assert!(direction.cross(expected).abs() < 1e-6, "{mode}: {direction:?}");
        assert_eq!(out["constraints"].as_array().unwrap().len(), 1);
    }
    assert!(s.execute("sketch.construction_line", &json!({"mode": "parallel", "at": [0, 0], "curve": "missing"})).is_err());
}

fn line_anchor(s: &Session, id: &str) -> Vec2 {
    let sk = sketch(s);
    let CurveKind::Line { a, .. } = curve(&sk, id).kind else { panic!("line") };
    sk.point(a).unwrap()
}

#[test]
fn construction_offset_is_a_driving_constraint_on_the_chosen_side() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"gap","expression":"5 mm"}));
    run(&mut s, "sketch.line", json!({"points":[[0, 0],[20, 0]],"ids":["a"],"infer":false}));
    let through = run(&mut s, "sketch.construction_line.parallel", json!({"curve":"a","at":[4, 1]}));
    assert!((line_anchor(&s, through["curves"][0].as_str().unwrap()).y - 1.0).abs() < 1e-6);
    assert!(sketch(&s).constraints.iter().all(|c| !matches!(c.kind, ConstraintKind::PointLineDistance { .. })));

    let parallel = run(&mut s, "sketch.construction_line.parallel", json!({"curve":"a","at":[4, 1],"offset":"gap"}));
    let id = parallel["curves"][0].as_str().unwrap();
    assert!(curve(&sketch(&s), id).infinite, "an offset stays infinite");
    assert!((line_anchor(&s, id).y - 5.0).abs() < 1e-6);
    let distance = sketch(&s).constraints.iter().find(|c| matches!(c.kind, ConstraintKind::PointLineDistance { .. })).unwrap().clone();
    assert!((distance.kind.value().unwrap() - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.param(distance.param.as_deref().unwrap()).unwrap().expr, "gap");
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Parallel { .. })));
    run(&mut s, "parameters.change", json!({"name":"gap","expression":"9 mm"}));
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, id).kind else { panic!("line") };
    let (pa, pb) = (sk.point(a).unwrap(), sk.point(b).unwrap());
    assert!((pa.y - 9.0).abs() < 1e-6 && (pb.y - 9.0).abs() < 1e-6, "the distance follows the parameter: {pa:?} -> {pb:?}");
    let CurveKind::Line { a, b } = curve(&sk, "a").kind else { panic!("reference") };
    let (ra, rb) = (sk.point(a).unwrap(), sk.point(b).unwrap());
    assert!(ra.dist(Vec2::new(0.0, 0.0)) < 1e-6 && rb.dist(Vec2::new(20.0, 0.0)) < 1e-6, "the reference stays: {ra:?} -> {rb:?}");

    let below = run(&mut s, "sketch.construction_line.parallel", json!({"curve":"a","at":[4, -2],"offset":3}));
    assert!((line_anchor(&s, below["curves"][0].as_str().unwrap()).y + 3.0).abs() < 1e-6);

    let horizontal = run(&mut s, "sketch.construction_line.horizontal", json!({"at":[2, -4],"offset":6}));
    let hid = horizontal["curves"][0].as_str().unwrap();
    assert!(curve(&sketch(&s), hid).infinite && curve(&sketch(&s), hid).construction, "a horizontal offset stays an infinite construction line");
    assert!((line_anchor(&s, hid).y + 6.0).abs() < 1e-6);
    assert!((line_anchor(&s, hid).x - 2.0).abs() < 1e-6);
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::DistanceY { value, .. } if (value - 6.0).abs() < 1e-6)));

    let vertical = run(&mut s, "sketch.construction_line.vertical", json!({"at":[-1, 3],"offset":"span = 4"}));
    let vid = vertical["curves"][0].as_str().unwrap();
    assert!(curve(&sketch(&s), vid).infinite, "a vertical offset stays infinite");
    assert!((line_anchor(&s, vid).x + 4.0).abs() < 1e-6);
    assert!(s.doc.param("span").is_some());
    assert!(sketch(&s).constraints.iter().any(|c| matches!(c.kind, ConstraintKind::DistanceX { value, .. } if (value - 4.0).abs() < 1e-6)));
    run(&mut s, "parameters.change", json!({"name":"span","expression":"7 mm"}));
    assert!((line_anchor(&s, vid).x + 7.0).abs() < 1e-6);

    let through_null = run(&mut s, "sketch.construction_line.horizontal", json!({"at":[3, 5], "offset": null}));
    let nid = through_null["curves"][0].as_str().unwrap();
    assert!(curve(&sketch(&s), nid).infinite);
    assert!((line_anchor(&s, nid).y - 5.0).abs() < 1e-6, "a null offset is through the click");
    run(&mut s, "sketch.construction_line.perpendicular", json!({"curve":"a","at":[4, 1],"offset":null}));

    let before = s.doc.to_json();
    for p in [
        json!({"mode":"parallel","curve":"a","at":[4, 1],"offset":0}),
        json!({"mode":"parallel","curve":"a","at":[4, 1],"offset":-2}),
        json!({"mode":"horizontal","at":[1, 1],"offset":"not a length"}),
        json!({"mode":"perpendicular","curve":"a","at":[4, 1],"offset":2}),
    ] {
        assert!(s.execute("sketch.construction_line", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

#[test]
fn an_offset_and_a_length_shift_a_segment_off_the_click() {
    let mut s = new_sketch();
    let out = run(&mut s, "sketch.construction_line.horizontal", json!({"at":[2, -4], "offset": 6, "length": 10, "near": [12, -4]}));
    let sk = sketch(&s);
    let c = curve(&sk, out["curves"][0].as_str().unwrap());
    assert!(c.construction && !c.infinite, "length still makes a segment");
    let CurveKind::Line { a, b } = c.kind else { panic!("a line") };
    let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
    assert!((a.y + 6.0).abs() < 1e-6 && (b.y + 6.0).abs() < 1e-6, "the offset shifts it: {a:?} {b:?}");
    assert!((a.dist(b) - 10.0).abs() < 1e-6, "{a:?} {b:?}");
    assert!(a.dist(Vec2::new(2.0, -4.0)) > 1.0, "the click is not the segment start: {a:?}");
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::DistanceY { .. })));
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Length { .. })));
}

#[test]
fn construction_lines_with_a_length_are_segments_held_by_a_dimension() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [3, 4]], "ids": ["reference"], "infer": false}));
    for (mode, near, expected) in [
        ("horizontal", json!([20, 10]), Vec2::new(1.0, 0.0)),
        ("horizontal", json!([0, 10]), Vec2::new(-1.0, 0.0)),
        ("vertical", json!([10, 0]), Vec2::new(0.0, -1.0)),
        ("angle", json!([20, 20]), Vec2::new(0.5, 3.0_f64.sqrt() / 2.0)),
        ("parallel", json!([20, 20]), Vec2::new(0.6, 0.8)),
        ("perpendicular", json!([0, 20]), Vec2::new(-0.8, 0.6)),
    ] {
        let p = json!({"mode": mode, "at": [10, 10], "curve": "reference", "angle": 60, "length": 25, "near": near});
        let out = run(&mut s, "sketch.construction_line", p);
        let sk = sketch(&s);
        let c = curve(&sk, out["curves"][0].as_str().unwrap());
        assert!(c.construction && !c.infinite, "{mode}: a construction segment");
        let CurveKind::Line { a, b } = c.kind else { panic!("expected a line") };
        let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!(a.dist(Vec2::new(10.0, 10.0)) < 1e-6, "{mode}: starts at `at`");
        assert!(((b - a).len() - 25.0).abs() < 1e-6, "{mode}: {:?}", b - a);
        assert!((b - a).normalized().unwrap().dist(expected) < 1e-6, "{mode} towards {near}: {:?}", b - a);
        assert_eq!(out["constraints"].as_array().unwrap().len(), 2, "{mode}: direction and length");
        assert!(
            sk.constraints.iter().any(|k| matches!(k.kind, solidcraft_sketch::ConstraintKind::Length { value, .. } if (value - 25.0).abs() < 1e-9))
        );
    }
    // The length is a dimension: it follows its parameter, and the line keeps its direction.
    run(&mut s, "parameters.add", json!({"name": "rib", "expression": "40 mm"}));
    let out = run(&mut s, "sketch.construction_line.parallel", json!({"at": [0, 10], "curve": "reference", "length": "rib"}));
    let id = out["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": "rib", "expression": "15 mm"}));
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, &id).kind else { panic!("line") };
    let v = sk.point(b).unwrap() - sk.point(a).unwrap();
    assert!((v.len() - 15.0).abs() < 1e-6 && v.cross(Vec2::new(0.6, 0.8)).abs() < 1e-6, "{v:?}");
    // It is saved as a finite construction line.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let c = curve(back.sketch(s.active_sketch.unwrap()).unwrap(), &id);
    assert!(c.construction && !c.infinite);
    // Refused, leaving the design as it was: bad lengths, and the methods without a start and
    // direction of their own.
    run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5, "id": "c"}));
    for p in [
        json!({"mode": "horizontal", "at": [0, 0], "length": 0}),
        json!({"mode": "horizontal", "at": [0, 0], "length": -3}),
        json!({"mode": "horizontal", "at": [0, 0], "length": "nonsense +"}),
        json!({"mode": "horizontal", "at": [0, 0], "length": true}),
        json!({"at": [0, 0], "through": [5, 5], "length": 10}),
        json!({"mode": "tangent_external", "at": [70, 0], "curve": "c", "length": 10}),
    ] {
        let before = s.doc.to_json();
        assert!(s.execute("sketch.construction_line", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

/// #33769: in an inch design a calculated length or offset is drawn as its dimension reads it, in
/// inches, so the line starts at the point given and the solve has nothing to move. A length with
/// its own unit, and any in a millimetre design, read as before.
#[test]
fn a_calculated_length_in_an_inch_design_starts_at_the_point_given() {
    let ends = |units: &str, p: Value| {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": units}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        let out = run(&mut s, "sketch.construction_line", p);
        let sk = sketch(&s);
        let (a, b) = curve(&sk, out["curves"][0].as_str().unwrap()).kind.ends().unwrap();
        [sk.points[a].pos, sk.points[b].pos].map(|q| [q.x, q.y])
    };
    let near = |got: [[f64; 2]; 2], want: [[f64; 2]; 2], what: &str| {
        let off = got.iter().flatten().zip(want.iter().flatten()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(off < 1e-6, "{what}: {got:?}, not {want:?}");
    };
    // 6 in is 152.4 mm, and 3 mm stays 3 mm.
    for (units, length, mm) in [
        ("in", "6", 152.4),
        ("in", "2 * 3", 152.4),
        ("in", "(1 + 2) * 2", 152.4),
        ("in", "2 * 3 mm", 6.0),
        ("in", "1 in + 1", 50.8),
        ("mm", "2 * 3", 6.0),
    ] {
        let what = format!("{length} in a design in {units}");
        near(ends(units, json!({"mode": "horizontal", "at": [4, 5], "length": length})), [[4.0, 5.0], [4.0 + mm, 5.0]], &what);
        near(ends(units, json!({"mode": "vertical", "at": [4, 5], "length": length})), [[4.0, 5.0], [4.0, 5.0 + mm]], &what);
        let offset = json!({"mode": "horizontal", "at": [4, 5], "offset": length, "length": 10, "near": [900, 5]});
        let ten = if units == "in" { 254.0 } else { 10.0 };
        near(ends(units, offset), [[4.0, mm], [4.0 + ten, mm]], &format!("offset {what}"));
    }
    // A named offset is drawn as the parameter it makes reads.
    let named = json!({"mode": "horizontal", "at": [4, 5], "offset": "gap = 2 * 3", "length": 1, "near": [900, 5]});
    near(ends("in", named), [[4.0, 152.4], [29.4, 152.4]], "a named offset");
}

#[test]
fn a_construction_line_with_a_length_can_be_a_normal_line() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    let p = json!({"at": [20, -10], "length": 40, "near": [20, 30]});
    let guide = run(&mut s, "sketch.construction_line.vertical", p.clone());
    assert!(curve(&sketch(&s), guide["curves"][0].as_str().unwrap()).construction);
    assert_eq!(profiles(&s), 1, "by default it is construction geometry: no profile");
    let mut p = p;
    p["construction"] = json!(false);
    let out = run(&mut s, "sketch.construction_line.vertical", p);
    let sk = sketch(&s);
    let c = curve(&sk, out["curves"][0].as_str().unwrap());
    assert!(!c.construction && !c.infinite);
    assert_eq!(profiles(&s), 2, "a normal line cuts the rectangle in two");
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(!curve(back.sketch(s.active_sketch.unwrap()).unwrap(), out["curves"][0].as_str().unwrap()).construction);
    for p in [json!({"at": [0, 0], "construction": false}), json!({"at": [0, 0], "length": 5, "construction": "no"})] {
        let before = s.doc.to_json();
        assert!(s.execute("sketch.construction_line.horizontal", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

#[test]
fn construction_angle_keeps_its_parameter_expression() {
    let mut s = new_sketch();
    run(&mut s, "parameters.add", json!({"name":"inclination","expression":"30 deg"}));
    let r = run(&mut s, "sketch.construction_line.angle", json!({"at":[5,5],"angle":"inclination"}));
    let id = r["curves"][0].as_str().unwrap();
    let angle = |s: &Session| {
        let sk = sketch(s);
        let CurveKind::Line { a, b } = curve(&sk, id).kind else { panic!("line") };
        (sk.point(b).unwrap() - sk.point(a).unwrap()).angle().to_degrees()
    };
    assert!((angle(&s) - 30.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name":"inclination","expression":"60 deg"}));
    assert!((angle(&s) - 60.0).abs() < 1e-6);
}

#[test]
fn construction_common_tangent_exposes_all_four_solutions() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5,"id":"a"}));
    run(&mut s, "sketch.circle.center", json!({"center":[20,0],"radius":3,"id":"b"}));
    let p = json!({"at":[10,10],"curve":"a","curve2":"b"});
    let lines = super::super::sketch_construction::construction_line_solutions(&sketch(&s), &p, "tangent_two").unwrap();
    assert_eq!(lines.len(), 4);
    for (i, expected) in lines.iter().enumerate() {
        let mut p = p.clone();
        p["solution"] = json!(i);
        let r = run(&mut s, "sketch.construction_line.tangent_two", p);
        let sk = sketch(&s);
        let CurveKind::Line { a, b } = curve(&sk, r["curves"][0].as_str().unwrap()).kind else { panic!("line") };
        let start = sk.point(a).unwrap();
        let direction = (sk.point(b).unwrap() - start).normalized().unwrap();
        assert!(direction.cross(expected.direction).abs() < 1e-6);
        assert!((start - expected.start).cross(direction).abs() < 1e-6);
        for id in ["a", "b"] {
            let c = sk.curve_index(id).unwrap();
            assert!(((sk.center(c).unwrap() - start).cross(direction).abs() - sk.radius(c).unwrap()).abs() < 1e-6);
        }
    }
}

/// Two circles of 5 and 3 mm, 20 mm apart, whose places and sizes are all held.
fn two_held_circles() -> (Session, [String; 2]) {
    let mut s = new_sketch();
    let mut params = Vec::new();
    for (id, x, r) in [("a", 0, 5), ("b", 20, 3)] {
        run(&mut s, "sketch.circle.center", json!({"center":[x,0],"radius":r,"id":id}));
        run(&mut s, "sketch.constraint.fix", json!({"entity":format!("{id}.center")}));
        let out = run(&mut s, "sketch.dimension", json!({"entities":[id],"type":"radius","value":r}));
        params.push(out["param"].as_str().unwrap().to_string());
    }
    let [a, b] = params.try_into().unwrap();
    (s, [a, b])
}

/// The segment ends at `ends`, worked out by hand for [`two_held_circles`]: with n = (r1 -+ r2) / 20
/// and m = sqrt(1 - n²), a common tangent touches the circles at (r1 n, r1 m) and
/// (20 +- r2 n, +- r2 m), and the other one of its kind at their mirror images in the x axis. The
/// upper signs are for the two that pass on one side of both circles.
fn check_bounded_tangent(s: &Session, line: &str, ends: [[f64; 2]; 2], mirrored: bool) {
    let sk = sketch(s);
    let CurveKind::Line { a, b } = curve(&sk, line).kind else { panic!("line") };
    for (at, [x, y]) in [a, b].map(|end| sk.point(end).unwrap()).into_iter().zip(ends) {
        let y = if mirrored { -y } else { y };
        assert!((at.x - x).abs() < 1e-5 && (at.y - y).abs() < 1e-5, "{at:?} instead of {x}, {y}");
    }
}

/// A `bounded` common tangent ends where it touches the two curves (#11053), adds no degrees of
/// freedom, and follows the curves.
#[test]
fn a_bounded_common_tangent_ends_at_its_two_touching_points() {
    for solution in 0..4 {
        let (mut s, [first, second]) = two_held_circles();
        let before = run(&mut s, "sketch.solve", json!({}))["dof"].clone();
        let p = json!({"at":[10,10],"curve":"a","curve2":"b","solution":solution,"bounded":true});
        let made = run(&mut s, "sketch.construction_line.tangent_two", p);
        let line = made["curves"][0].as_str().unwrap().to_string();
        let sk = sketch(&s);
        let c = curve(&sk, &line);
        assert!(!c.infinite && c.construction, "{c:?}");
        // For radii 5 and 3, then 8 and 3, then 8 and 6.
        let [start, wider, both] = if solution < 2 {
            [
                [[0.5, 4.974_937_186], [20.3, 2.984_962_311]],
                [[2.0, 7.745_966_692], [20.75, 2.904_737_510]],
                [[0.8, 7.959_899_497], [20.6, 5.969_924_623]],
            ]
        } else {
            [
                [[2.0, 4.582_575_695], [18.8, -2.749_545_417]],
                [[4.4, 6.681_317_235], [18.35, -2.505_493_963]],
                [[5.6, 5.713_142_743], [15.8, -4.284_857_057]],
            ]
        };
        let mirrored = solution % 2 == 1;
        check_bounded_tangent(&s, &line, start, mirrored);
        assert_eq!(run(&mut s, "sketch.solve", json!({}))["dof"], before, "solution {solution}: the tangent can still move");
        run(&mut s, "parameters.change", json!({"name":first,"expression":"8 mm"}));
        check_bounded_tangent(&s, &line, wider, mirrored);
        run(&mut s, "parameters.change", json!({"name":second,"expression":"6 mm"}));
        check_bounded_tangent(&s, &line, both, mirrored);
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        *s.doc_mut() = doc;
        s.refresh();
        check_bounded_tangent(&s, &line, both, mirrored);
    }
}

/// Two normal bounded tangents close the space between two circles, ready to extrude.
#[test]
fn normal_bounded_common_tangents_close_a_profile() {
    let (mut s, _) = two_held_circles();
    for solution in 0..2 {
        let p = json!({"at":[10,10],"curve":"a","curve2":"b","solution":solution,"bounded":true,"construction":false});
        let made = run(&mut s, "sketch.construction_line.tangent_two", p);
        let sk = sketch(&s);
        let c = curve(&sk, made["curves"][0].as_str().unwrap());
        assert!(!c.infinite && !c.construction, "{c:?}");
    }
    // The two circles, and the space between them that the two tangents close.
    assert_eq!(profiles(&s), 3);
}

#[test]
fn a_bounded_line_that_has_no_two_touching_points_is_refused() {
    let (mut s, _) = two_held_circles();
    run(&mut s, "sketch.circle.center", json!({"center":[8,0],"radius":3,"id":"touching"}));
    let count = sketch(&s).curves.len();
    for (id, p, says) in [
        ("sketch.construction_line.horizontal", json!({"at":[0,10],"bounded":true}), "common tangent"),
        ("sketch.construction_line.tangent_external", json!({"at":[10,10],"curve":"a","bounded":true}), "common tangent"),
        ("sketch.construction_line.tangent_two", json!({"at":[10,10],"curve":"a","curve2":"b","construction":false}), "`bounded`"),
        // The two circles touch at (5, 0): the tangent there has no length.
        ("sketch.construction_line.tangent_two", json!({"at":[5,0],"curve":"a","curve2":"touching","solution":2,"bounded":true}), "touch each other"),
    ] {
        let error = s.execute(id, &p).unwrap_err().to_string();
        assert!(error.contains(says), "{id} {p}: {error}");
        assert_eq!(sketch(&s).curves.len(), count, "{id} {p}: nothing is added");
    }
}

/// Where two circles touch, the tangent between them has no length: a click beside the touching
/// point makes the nearest tangent that has one, while the infinite line there can still be picked.
#[test]
fn a_click_where_two_circles_touch_picks_a_tangent_with_a_length() {
    let (mut s, _) = two_held_circles();
    run(&mut s, "sketch.circle.center", json!({"center":[8,0],"radius":3,"id":"touching"}));
    for (near, above) in [([5.0, 0.5], true), ([5.0, -0.5], false)] {
        let p = json!({"at":near,"near":near,"curve":"a","curve2":"touching","bounded":true});
        let made = run(&mut s, "sketch.construction_line.tangent_two", p);
        let sk = sketch(&s);
        let CurveKind::Line { a, b } = curve(&sk, made["curves"][0].as_str().unwrap()).kind else { panic!("line") };
        assert_eq!([a, b].map(|end| sk.point(end).unwrap().y > 1.0), [above; 2], "{near:?}");
    }
    let p = json!({"at":[5,0.5],"near":[5,0.5],"curve":"a","curve2":"touching"});
    let made = run(&mut s, "sketch.construction_line.tangent_two", p);
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, made["curves"][0].as_str().unwrap()).kind else { panic!("line") };
    assert!([a, b].iter().all(|end| (sk.point(*end).unwrap().x - 5.0).abs() < 1e-6), "the infinite line at the touching point");
}

#[test]
fn construction_tangent_at_an_open_curve_endpoint_reuses_the_point() {
    for (command, params, expected) in [
        ("sketch.spline.control_point", json!({"points":[[0,0],[0,10],[20,10],[20,0]]}), Vec2::Y),
        ("sketch.conic", json!({"start":[0,0],"end":[20,0],"apex":[10,20],"rho":0.5}), Vec2::new(1.0, 2.0)),
    ] {
        let mut s = new_sketch();
        let source = run(&mut s, command, params)["curves"][0].as_str().unwrap().to_string();
        let start = format!("{source}.start");
        let r = run(&mut s, "sketch.construction_line.tangent_at", json!({"curve":source,"at":start}));
        let sk = sketch(&s);
        let CurveKind::Line { a, b } = curve(&sk, r["curves"][0].as_str().unwrap()).kind else { panic!("line") };
        assert_eq!(a, sk.resolve_point(&start).unwrap());
        assert!(sk.point(a).unwrap().dist(Vec2::ZERO) < 1e-7);
        let direction = (sk.point(b).unwrap() - sk.point(a).unwrap()).normalized().unwrap();
        assert!(direction.cross(expected.normalized().unwrap()).abs() < 1e-7, "{command}: {direction:?}");
        assert_eq!(r["constraints"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn construction_line_tangents_touch_the_circle() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "circle"}));
    for (mode, at, alternate) in [("tangent_external", [13, 0], false), ("tangent_external", [13, 0], true), ("tangent_at", [5, 0], false)] {
        let out = run(&mut s, "sketch.construction_line", json!({"mode": mode, "at": at, "curve": "circle", "alternate": alternate}));
        let sk = sketch(&s);
        let id = out["curves"][0].as_str().unwrap();
        let CurveKind::Line { a, b } = curve(&sk, id).kind else { panic!("expected a line") };
        let p = sk.point(a).unwrap();
        let d = (sk.point(b).unwrap() - p).normalized().unwrap();
        let ci = sk.curve_index("circle").unwrap();
        let center = sk.center(ci).unwrap();
        let radius = sk.radius(ci).unwrap();
        assert!(((center - p).cross(d).abs() - radius).abs() < 1e-5);
    }
    assert!(s.execute("sketch.construction_line", &json!({"mode":"tangent_external", "at":[0,0], "curve":"circle"})).is_err());
}

#[test]
fn construction_common_tangent_and_bisector() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5, "id": "c1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 3, "id": "c2"}));
    let out = run(&mut s, "sketch.construction_line", json!({"mode":"tangent_two", "curve":"c1", "curve2":"c2", "at":[10, 8]}));
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, out["curves"][0].as_str().unwrap()).kind else { panic!("expected a line") };
    let start = sk.point(a).unwrap();
    let direction = (sk.point(b).unwrap() - start).normalized().unwrap();
    for id in ["c1", "c2"] {
        let c = sk.curve_index(id).unwrap();
        assert!(((sk.center(c).unwrap() - start).cross(direction).abs() - sk.radius(c).unwrap()).abs() < 1e-5);
    }
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]],"ids":["a"],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,10]],"ids":["b"],"infer":false,"connect":false}));
    let out = run(&mut s, "sketch.construction_line", json!({"mode":"bisector", "curve":"a", "curve2":"b", "at":[5,5]}));
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, out["curves"][0].as_str().unwrap()).kind else { panic!("expected a line") };
    let direction = (sk.point(b).unwrap() - sk.point(a).unwrap()).normalized().unwrap();
    assert!((direction.x.abs() - direction.y.abs()).abs() < 1e-5);
}

#[test]
fn construction_tools_keep_profiles_and_undo_and_save_as_one_edit() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,10]}));
    let before = s.doc.to_json();
    let depth = s.undo.len();
    let r = run(&mut s, "sketch.construction_line", json!({"at":[-5,5],"through":[30,5]}));
    assert_eq!(s.undo.len(), depth + 1);
    assert_eq!(profiles(&s), 1);
    let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let id = r["curves"][0].as_str().unwrap();
    let c = curve(doc.sketch(s.active_sketch.unwrap()).unwrap(), id);
    assert!(c.construction && c.infinite);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn construction_tangents_respect_arc_sweeps_and_invalid_inputs_are_atomic() {
    let mut s = new_sketch();
    run(&mut s, "sketch.arc.center_point", json!({"center":[0,0],"start":[5,0],"end":[0,5],"id":"arc"}));
    let sk = sketch(&s);
    let p = json!({"at":[13,0],"curve":"arc"});
    let lines = super::super::sketch_construction::construction_line_solutions(&sk, &p, "tangent_external").unwrap();
    assert_eq!(lines.len(), 1, "the lower-circle tangent is outside the quarter arc");
    assert!(lines[0].direction.y > 0.0);
    let r = run(&mut s, "sketch.construction_line.tangent_external", p);
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, r["curves"][0].as_str().unwrap()).kind else { panic!("line") };
    let actual = (sk.point(b).unwrap() - sk.point(a).unwrap()).normalized().unwrap();
    assert!(actual.cross(lines[0].direction).abs() < 1e-7);
    for p in [
        json!({}),
        json!({"at":[0,0],"curve":"arc","mode":"tangent_external"}),
        json!({"at":[10,10],"mode":"angle","angle":"bad"}),
        json!({"at":[10,10],"mode":"horizontal","solution":99}),
        json!({"at":[10,10],"mode":"horizontal","alternate":"false"}),
        json!({"at":[1,1],"through":[1,1]}),
    ] {
        let before = s.doc.to_json();
        assert!(s.execute("sketch.construction_line", &p).is_err(), "{p}");
        assert_eq!(s.doc.to_json(), before, "{p}");
    }
}

#[test]
fn a_second_point_next_to_the_first_is_refused() {
    // #11001: a through-point 0.0000001 mm from the start made an infinite line whose direction
    // Horizontal no longer held, and a line that short collapsed onto the origin.
    let mut s = new_sketch();
    for (id, p) in [
        ("sketch.construction_line", json!({"at":[0,0],"through":[0.0000001,0]})),
        ("sketch.construction_line", json!({"at":[5,5],"through":[5,5.0000005]})),
        ("sketch.line", json!({"points":[[0,0],[0.0000001,0]]})),
        ("sketch.line", json!({"points":[[5,5],[10,5],[10,5.0000005]]})),
    ] {
        let before = s.doc.to_json();
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
        assert_eq!(s.doc.to_json(), before, "{id} {p}");
    }
    run(&mut s, "sketch.construction_line", json!({"at":[0,0],"through":[0.00001,0]}));
    run(&mut s, "sketch.line", json!({"points":[[5,5],[5.00001,5]]}));
}

#[test]
fn construction_relations_follow_source_edits_without_an_auxiliary_dimension() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0]],"ids":["a"],"infer":false}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[0,20]],"ids":["b"],"infer":false}));
    let parallel = run(&mut s, "sketch.construction_line.parallel", json!({"curve":"a","at":[5,5]}));
    let bisector = run(&mut s, "sketch.construction_line.bisector", json!({"curve":"a","curve2":"b","at":[10,10]}));
    assert!(sketch(&s).constraints.iter().all(|c| !matches!(c.kind, solidcraft_sketch::ConstraintKind::Distance { .. })));
    run(&mut s, "sketch.drag", json!({"entity":"a.end","from":[20,0],"to":[20,10]}));
    let sk = sketch(&s);
    let direction = |id: &str| {
        let CurveKind::Line { a, b } = curve(&sk, id).kind else { panic!("line") };
        (sk.point(b).unwrap() - sk.point(a).unwrap()).normalized().unwrap()
    };
    let a = direction("a");
    let b = direction("b");
    let p = direction(parallel["curves"][0].as_str().unwrap());
    let d = direction(bisector["curves"][0].as_str().unwrap());
    assert!(a.cross(p).abs() < 1e-5);
    assert!((a.dot(d).abs() - b.dot(d).abs()).abs() < 1e-5);
}

#[test]
fn the_line_type_switches_on_and_off_and_stays_out_of_profiles() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]}));
    run(&mut s, "sketch.line", json!({"points": [[20, -10], [20, 30]], "ids": ["axis"]}));
    assert_eq!(profiles(&s), 2, "a normal line cuts the rectangle in two");
    run(&mut s, "sketch.infinite", json!({"curves": ["axis"]}));
    let sk = sketch(&s);
    assert!(curve(&sk, "axis").infinite && curve(&sk, "axis").construction && !curve(&sk, "axis").centerline);
    assert_eq!(profiles(&s), 1, "an infinite line is construction: no profile");
    // Back to a normal line, by toggling or by Normal/Construction.
    run(&mut s, "sketch.infinite", json!({"curves": ["axis"]}));
    let sk = sketch(&s);
    assert!(!curve(&sk, "axis").infinite && !curve(&sk, "axis").construction);
    run(&mut s, "sketch.infinite", json!({"curves": ["axis"], "value": true}));
    run(&mut s, "sketch.construction", json!({"curves": ["axis"], "value": false}));
    assert!(!curve(&sketch(&s), "axis").infinite, "a normal line is a finite one");
    // A centerline is not an infinite line.
    run(&mut s, "sketch.infinite", json!({"curves": ["axis"], "value": true}));
    run(&mut s, "sketch.centerline", json!({"curves": ["axis"], "value": true}));
    let sk = sketch(&s);
    assert!(curve(&sk, "axis").centerline && !curve(&sk, "axis").infinite);
    // Only lines.
    run(&mut s, "sketch.circle.center", json!({"center": [60, 0], "radius": 5, "id": "c"}));
    assert!(s.execute("sketch.infinite", &json!({"curves": ["c"]})).is_err());
}

#[test]
fn the_line_type_reply_counts_only_the_lines_it_changed() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [10, 10]], "ids": ["b"]}));
    for cmd in ["sketch.centerline", "sketch.infinite"] {
        let on = |sk: &Sketch, id: &str| if cmd == "sketch.centerline" { curve(sk, id).centerline } else { curve(sk, id).infinite };
        let first = run(&mut s, cmd, json!({"curves": ["a"], "value": true}));
        assert_eq!(first["changed"], 1, "{cmd}: {first}");
        // `a` already is one: only `b` changes.
        let second = run(&mut s, cmd, json!({"curves": ["a", "b"], "value": true}));
        assert_eq!(second["changed"], 1, "{cmd}: {second}");
        let again = run(&mut s, cmd, json!({"curves": ["a", "b"], "value": true}));
        assert_eq!(again["changed"], 0, "{cmd}: nothing to change: {again}");
        // A line listed twice switches once, and is counted once.
        let twice = run(&mut s, cmd, json!({"curves": ["a", "a"]}));
        let sk = sketch(&s);
        assert!(!on(&sk, "a") && on(&sk, "b"), "{cmd}: `a` listed twice switches off once");
        assert_eq!(twice["changed"], 1, "{cmd}: {twice}");
    }
}

#[test]
fn it_is_saved_and_a_line_without_it_reads_finite() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 5]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [10, 15]], "ids": ["b"]}));
    run(&mut s, "sketch.infinite", json!({"curves": ["a"]}));
    let text = s.doc.to_json();
    let back = solidcraft_doc::Document::from_json(&text).unwrap();
    let sk = back.sketch(s.active_sketch.unwrap()).unwrap();
    assert!(curve(sk, "a").infinite);
    assert!(!curve(sk, "b").infinite);
    assert_eq!(text.matches("\"infinite\"").count(), 1, "saved only where it is set");
}

#[test]
fn trim_and_extend_use_the_whole_line_but_never_trim_it() {
    // An infinite vertical line at x = 25 whose two points lie far above the other line.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[25, 50], [25, 60]], "ids": ["inf"]}));
    run(&mut s, "sketch.infinite", json!({"curves": ["inf"]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0]], "ids": ["l"]}));
    // Trimming the line's right part stops at the infinite line's crossing, x = 25.
    run(&mut s, "sketch.trim", json!({"curve": "l", "at": [35, 0]}));
    let sk = sketch(&s);
    let CurveKind::Line { a, b } = curve(&sk, "l").kind else { panic!("a line") };
    let xs = [sk.point(a).unwrap().x, sk.point(b).unwrap().x];
    assert!(xs.iter().any(|x| (x - 25.0).abs() < 1e-6) && xs.iter().all(|x| *x <= 25.0 + 1e-6), "{xs:?}");
    // The infinite line itself is not trimmed.
    let e = s.execute("sketch.trim", &json!({"curve": "inf", "at": [25, 55]})).unwrap_err().to_string();
    assert!(e.contains("infinite"), "{e}");
    // A short line extends to it, beyond its two points.
    run(&mut s, "sketch.line", json!({"points": [[0, 10], [10, 10]], "ids": ["short"]}));
    run(&mut s, "sketch.extend", json!({"curve": "short", "at": [10, 10]}));
    let sk = sketch(&s);
    let CurveKind::Line { b, .. } = curve(&sk, "short").kind else { panic!("a line") };
    assert!(sk.point(b).unwrap().dist(Vec2::new(25.0, 10.0)) < 1e-6, "{:?}", sk.point(b));
}

#[test]
fn extend_refuses_it_instead_of_moving_it() {
    // An infinite line has no end to grow from: moving one of its two points would move the whole
    // line, so the command says why and leaves it alone.
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[25, 50], [25, 60]], "ids": ["inf"]}));
    run(&mut s, "sketch.infinite", json!({"curves": ["inf"]}));
    let before = s.doc.to_json();
    let e = s.execute("sketch.extend", &json!({"curve": "inf", "at": [25, 50]})).unwrap_err().to_string();
    assert!(e.contains("infinite"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let sk = sketch(&s);
    let ci = sk.curve_index("inf").expect("the infinite line");
    assert!(crate::cmd::extend_preview(&sk, ci, Vec2::new(25.0, 50.0)).is_none(), "no preview to offer");
}

#[test]
fn fillets_and_chamfers_refuse_it_and_mirrors_copy_it() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 20]], "ids": ["a", "b"]}));
    run(&mut s, "sketch.infinite", json!({"curves": ["a"]}));
    let before = s.doc.to_json();
    for (cmd, p) in [
        ("sketch.fillet", json!({"point": "a.end", "radius": 2})),
        ("sketch.fillet", json!({"a": "a", "b": "b", "radius": 2})),
        ("sketch.chamfer.equal_distance", json!({"point": "a.end", "distance": 2})),
    ] {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("infinite"), "{cmd}: {e}");
    }
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.line", json!({"points": [[-10, -5], [-10, 5]], "ids": ["m"]}));
    let r = run(&mut s, "sketch.mirror", json!({"entities": ["a"], "line": "m"}));
    let made = r["curves"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let sk = sketch(&s);
    assert!(made.iter().any(|id| curve(&sk, id).infinite), "{r}");
}

/// #23688: an infinite construction line anchored at a corner is not one of that corner's sides, so
/// the point form rounds the two ordinary lines that meet there, as naming them as `a` and `b` does.
/// The guide keeps its start on the virtual sharp corner (#1026).
#[test]
fn a_corner_an_infinite_construction_line_starts_at_is_rounded_either_way() {
    let mut centres = Vec::new();
    for how in ["point", "lines"] {
        let mut s = new_sketch();
        let guide = run(&mut s, "sketch.construction_line", json!({"at": [0, 0], "through": [0, 200]}));
        let guide = guide["curves"][0].as_str().unwrap().to_string();
        let made = run(&mut s, "sketch.line", json!({"points": [[200, 200], format!("{guide}.start"), [300, 0]]}));
        let made: Vec<String> = made["curves"].as_array().unwrap().iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
        let mut p = if how == "point" { json!({"point": format!("{guide}.start")}) } else { json!({"a": made[0], "b": made[1]}) };
        p["radius"] = json!(100);
        let f = run(&mut s, "sketch.fillet", p);
        let sk = sketch(&s);
        let arc = sk.curve_index(f["curves"][0].as_str().unwrap()).unwrap();
        assert!((sk.radius(arc).unwrap() - 100.0).abs() < 1e-7, "{how}: {f}");
        centres.push(sk.center(arc).unwrap());
        let gi = sk.curve_index(&guide).unwrap();
        assert!(sk.curves[gi].infinite, "{how}: the guide stays infinite");
        let CurveKind::Line { a, .. } = sk.curves[gi].kind else { panic!("{how}: the guide is a line") };
        assert!(sk.point(a).unwrap().dist(Vec2::ZERO) < 1e-9, "{how}: the guide's start moved to {:?}", sk.point(a));
        assert_eq!(run(&mut s, "sketch.inspect", json!({}))["status"], "solved", "{how}");
    }
    let want = Vec2::new(100.0 * (1.0 + 2.0_f64.sqrt()), 100.0);
    assert!(centres.iter().all(|c| c.dist(want) < 1e-6), "{centres:?} vs {want:?}");
}

/// A corner still refuses an infinite line that is one of its sides, however many other curves meet
/// there: rounding it would round a line with no end there (#1359). A saved sketch may hold a line
/// marked infinite and not construction, and only a construction guide is left out of the sides
/// (#23688).
#[test]
fn a_corner_refuses_an_infinite_side_among_other_curves() {
    let mut s = new_sketch();
    let id = s.active_sketch.unwrap();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.line", json!({"points": ["a.start", [0, 20]], "ids": ["b"]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 20], "end": "a.start", "through": [15, 5]}));
    let sk = s.doc_mut().sketch_mut(id).unwrap();
    let a = sk.curve_index("a").unwrap();
    sk.curves[a].infinite = true;
    s.refresh();
    for (cmd, p) in
        [("sketch.fillet", json!({"point": "a.start", "radius": 2})), ("sketch.chamfer.equal_distance", json!({"point": "a.start", "distance": 2}))]
    {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("infinite"), "{cmd}: {e}");
    }
}

#[test]
fn an_offset_of_it_is_infinite_too() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["inf"]}));
    run(&mut s, "sketch.infinite", json!({"curves": ["inf"]}));
    let r = run(&mut s, "sketch.offset", json!({"curves": ["inf"], "distance": 5, "side": [5, 5]}));
    let made = r["curves"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>();
    let sk = sketch(&s);
    assert!(!made.is_empty() && made.iter().all(|id| curve(&sk, id).infinite), "{r}");
    // It stays infinite when the offset follows a new distance.
    let param = r["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": param, "expression": "8 mm"}));
    let sk = sketch(&s);
    assert!(made.iter().all(|id| curve(&sk, id).infinite));
}

/// Two infinite lines joined at (0, 0), each defined by points 50 apart, offset into the corner
/// (#36431): their offsets meet at (d, d) at any distance, 50 and past it too, when they are made
/// and when the distance changes later. The far end of each stays straight across from its source's,
/// 50 along, until the corner reaches it; from there on it is 50 past the corner.
#[test]
fn joined_infinite_lines_offset_at_any_distance() {
    let corner_at = |s: &Session, made: &[String], d: f64| {
        let sk = sketch(s);
        let ends = |id: &str| {
            let CurveKind::Line { a, b } = curve(&sk, id).kind else { panic!("{id} is a line") };
            (sk.point(a).unwrap(), sk.point(b).unwrap())
        };
        assert_eq!(made.len(), 2);
        let far = if d < 50.0 { 50.0 } else { d + 50.0 };
        for (id, end) in made.iter().zip([Vec2::new(far, d), Vec2::new(d, far)]) {
            let (a, b) = ends(id);
            assert!(curve(&sk, id).infinite, "{id} stays infinite");
            let corner = Vec2::new(d, d);
            let (off, off_turned) = (a.dist(corner).max(b.dist(end)), b.dist(corner).max(a.dist(end)));
            assert!(off.min(off_turned) < 1e-6, "{id} at {d}: {a:?} to {b:?}");
        }
        let ((a, b), (e, f)) = (ends(&made[0]), ends(&made[1]));
        assert!((b - a).dot(f - e).abs() < 1e-6, "still square at {d}");
    };
    for d in [10.0, 49.0, 50.0, 95.3, 400.0] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[50, 0], [0, 0], [0, 50]], "ids": ["x", "y"], "infer": false}));
        run(&mut s, "sketch.infinite", json!({"curves": ["x", "y"]}));
        let r = run(&mut s, "sketch.offset", json!({"curves": ["y"], "distance": d, "side": [5, 25]}));
        let made: Vec<String> = r["curves"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect();
        corner_at(&s, &made, d);
        let param = r["param"].as_str().unwrap().to_string();
        for next in [20.0, 50.0, 95.3, 10.0] {
            run(&mut s, "parameters.change", json!({"name": param, "expression": format!("{next} mm")}));
            corner_at(&s, &made, next);
        }
    }
}

/// A sketch saved before #36431 stays as it was: infinite lines through (50, 0), (0, 0) and (0, 50),
/// fixed, offset 10 into the corner, and an ordinary line from (50, 40) to the offset's end at
/// (50, 10). An edit elsewhere in the sketch, and another distance, leave that line upright.
#[test]
fn a_line_on_the_end_of_a_saved_infinite_offset_stays_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offset.sc");
    std::fs::write(&path, include_bytes!("../tests/fixtures/offset-infinite-lines-end-0.70.0.sc")).unwrap();
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let id = s.doc.features.first().unwrap().id;
    let plain = |s: &Session, d: f64, when: &str| {
        let state = s.model.state();
        let sk = &state.sketch(id).unwrap().sketch;
        let CurveKind::Line { a, b } = curve(sk, "plain").kind else { panic!("a line") };
        let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        assert!(a.dist(Vec2::new(50.0, 40.0)) < 1e-6 && b.dist(Vec2::new(50.0, d)) < 1e-6, "{when}: {a:?} to {b:?}");
    };
    plain(&s, 10.0, "opened");
    run(&mut s, "sketch.edit", json!({"sketch": id}));
    run(&mut s, "sketch.circle.center", json!({"center": [-60, -60], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    plain(&s, 10.0, "after a circle elsewhere");
    run(&mut s, "parameters.change", json!({"name": "d1", "expression": "12 mm"}));
    plain(&s, 12.0, "at 12 mm");
}

/// A staircase of three joined infinite lines, x = 0, y = 0 and x = 30 (#36431): to the left of the
/// walk down, along and up, the middle line's offset runs from (d, d) to (30 - d, d). Past 15 its
/// two corners have changed places; at 15 they are one point and the offset is refused.
#[test]
fn a_joined_infinite_line_between_two_others_only_needs_two_corners() {
    for (d, fits) in [(10.0, true), (15.0, false), (40.0, true)] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0], [30, 0], [30, 20]], "ids": ["l", "m", "r"], "infer": false}));
        run(&mut s, "sketch.infinite", json!({"curves": ["l", "m", "r"]}));
        let made = s.execute("sketch.offset", &json!({"curves": ["m"], "distance": d, "side": [15, 5]}));
        assert_eq!(made.is_ok(), fits, "{d}: {made:?}");
        let Ok(made) = made else { continue };
        let sk = sketch(&s);
        let corners = [Vec2::new(d, d), Vec2::new(30.0 - d, d)];
        let found = made["curves"].as_array().unwrap().iter().filter_map(Value::as_str).any(|id| {
            let CurveKind::Line { a, b } = curve(&sk, id).kind else { return false };
            let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
            corners.iter().all(|c| a.dist(*c).min(b.dist(*c)) < 1e-6)
        });
        assert!(found, "{d}: the middle line joins its two corners");
    }
}

/// Each further instance follows the one before it. Once an instance's middle line has turned round
/// (#36431), the next would turn back onto the lines it came from: it is refused, when it is made
/// and when a changed distance asks for it, and nothing is changed.
#[test]
fn instances_of_joined_infinite_lines_never_turn_back() {
    let staircase = || {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 20], [0, 0], [30, 0], [30, 20]], "ids": ["l", "m", "r"], "infer": false}));
        run(&mut s, "sketch.infinite", json!({"curves": ["l", "m", "r"]}));
        s
    };
    let offset = |d: f64, n: usize| json!({"curves": ["m"], "distance": d, "side": [15, 5], "instances": n});
    let mut s = staircase();
    let before = s.doc.to_json();
    let error = s.execute("sketch.offset", &offset(40.0, 2)).unwrap_err().to_string();
    assert!(error.contains("instance 2 of 2") && error.contains("fewer instances"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // At 10 the second instance turns round, and only a third would follow it.
    assert!(staircase().execute("sketch.offset", &offset(10.0, 3)).is_err());
    let made = run(&mut s, "sketch.offset", offset(10.0, 2));
    let heights = |s: &Session| {
        let sk = sketch(s);
        let mut y: Vec<f64> = made["curves"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|id| {
                let CurveKind::Line { a, b } = curve(&sk, id).kind else { return None };
                let (a, b) = (sk.point(a).unwrap(), sk.point(b).unwrap());
                ((a.y - b.y).abs() < 1e-6).then_some(a.y)
            })
            .collect();
        y.sort_by(f64::total_cmp);
        y
    };
    let near = |y: &[f64], want: [f64; 2]| y.len() == 2 && y.iter().zip(want).all(|(y, w)| (y - w).abs() < 1e-6);
    assert!(near(&heights(&s), [10.0, 20.0]), "{:?}", heights(&s));
    let param = made["param"].as_str().unwrap().to_string();
    let changed = s.execute("parameters.change", &json!({"name": param, "expression": "40 mm"}));
    assert!(changed.is_err() || near(&heights(&s), [10.0, 20.0]), "{changed:?} {:?}", heights(&s));
}

/// A short side that the first instances use up is left out, and the next instances go on without
/// it, as they do for ordinary lines: the two lines beside it meet at their own corner.
#[test]
fn instances_of_joined_infinite_lines_go_on_without_a_used_up_side() {
    let outline = |points: Value, ids: &[&str]| {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": points, "ids": ids, "infer": false}));
        run(&mut s, "sketch.infinite", json!({"curves": ids}));
        s
    };
    let has_line = |s: &Session, made: &[String], want: [Vec2; 2]| {
        let sk = sketch(s);
        made.iter().any(|id| {
            let CurveKind::Line { a, b } = curve(&sk, id).kind else { return false };
            let ends = [sk.point(a).unwrap(), sk.point(b).unwrap()];
            want.iter().all(|w| ends.iter().any(|e| e.dist(*w) < 0.01))
        })
    };
    let made = |r: &Value| -> Vec<String> { r["curves"].as_array().unwrap().iter().filter_map(Value::as_str).map(str::to_string).collect() };

    // A house 60 wide with a 6 mm ridge: the ridge is used up in the second instance.
    let mut s = outline(json!([[0, 0], [60, 0], [60, 40], [33, 60], [27, 60], [0, 40], [0, 0]]), &["a", "b", "c", "d", "e", "f"]);
    let r = run(&mut s, "sketch.offset", json!({"curves": ["a"], "distance": 5, "side": [30, 5], "instances": 3}));
    let lines = made(&r);
    assert_eq!(lines.len(), 16, "{r}");
    let corners = [Vec2::new(15.0, 15.0), Vec2::new(45.0, 15.0), Vec2::new(45.0, 32.44), Vec2::new(30.0, 43.56), Vec2::new(15.0, 32.44)];
    for (k, a) in corners.iter().enumerate() {
        assert!(has_line(&s, &lines, [*a, corners[(k + 1) % corners.len()]]), "side {k} of the third instance");
    }
    // They follow the distance.
    run(&mut s, "parameters.change", json!({"name": r["param"], "expression": "5.5 mm"}));
    assert!(has_line(&s, &lines, [Vec2::new(16.5, 16.5), Vec2::new(43.5, 16.5)]), "at 5.5 mm");

    // A plate 80 x 46 with one 6 mm cut corner.
    let mut s = outline(json!([[0, 0], [80, 0], [80, 40], [74, 46], [0, 46], [0, 0]]), &["a", "b", "c", "d", "e"]);
    let r = run(&mut s, "sketch.offset", json!({"curves": ["a"], "distance": 5, "side": [40, 5], "instances": 4}));
    let lines = made(&r);
    assert!(has_line(&s, &lines, [Vec2::new(20.0, 20.0), Vec2::new(60.0, 20.0)]), "{r}");
    assert!(has_line(&s, &lines, [Vec2::new(60.0, 26.0), Vec2::new(20.0, 26.0)]), "the last instance has a square corner: {r}");
}

/// A distance that would put a corner past the largest sketch is refused and changes nothing.
#[test]
fn joined_infinite_lines_stay_within_the_largest_sketch() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[9e8, 0], [0, 0], [0, 9e8]], "ids": ["x", "y"], "infer": false}));
    run(&mut s, "sketch.infinite", json!({"curves": ["x", "y"]}));
    let r = run(&mut s, "sketch.offset", json!({"curves": ["y"], "distance": 1e7, "side": [5, 25]}));
    let param = r["param"].as_str().unwrap().to_string();
    let _ = s.execute("parameters.change", &json!({"name": param, "expression": "200000000 mm"}));
    let sk = sketch(&s);
    for id in r["curves"].as_array().unwrap().iter().filter_map(Value::as_str) {
        let CurveKind::Line { a, b } = curve(&sk, id).kind else { panic!("{id} is a line") };
        for p in [sk.point(a).unwrap(), sk.point(b).unwrap()] {
            assert!(p.x.abs() < 1e9 && p.y.abs() < 1e9, "{id}: {p:?}");
        }
    }
}

/// Coordinate Crosshairs (#22234): one command adds an infinite horizontal and vertical
/// construction line through the sketch's origin, both fixed, so the sketch keeps no degrees of
/// freedom; one Undo takes both away. Outside a sketch it is refused.
#[test]
fn coordinate_crosshairs_add_two_fixed_construction_lines_through_the_origin() {
    let mut s = new_sketch();
    let before = sketch(&s).curves.len();
    let out = run(&mut s, "sketch.crosshairs", json!({}));
    let made: Vec<String> = out["curves"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    assert_eq!(made.len(), 2, "{out}");
    let sk = sketch(&s);
    let origin = sk.point_index("origin").unwrap();
    let mut directions = Vec::new();
    for id in &made {
        let c = curve(&sk, id);
        assert!(c.infinite && c.construction && c.fixed, "{id}: infinite, construction and fixed");
        let CurveKind::Line { a, b } = c.kind else { panic!("{id} is a line") };
        assert_eq!(a, origin, "{id} starts on the origin");
        let (p, q) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        directions.push((q - p).normalized().unwrap());
    }
    assert!(directions.iter().any(|d| (d.y).abs() < 1e-9) && directions.iter().any(|d| (d.x).abs() < 1e-9), "{directions:?}");
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 0, "the crosshairs add no degrees of freedom");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sketch(&s).curves.len(), before, "one Undo takes both away");
    let mut outside = Session::default();
    assert!(outside.execute("sketch.crosshairs", &json!({})).is_err(), "refused outside a sketch");
}

/// #28843: an infinite line's two defining points sit anywhere along it, so their sliding is no
/// freedom of the sketch. The report's sketch, a vertical infinite line through the origin, is
/// fully constrained, as is a horizontal construction line placed at an offset (its start is
/// tied only across the line, by the offset). A point of the line can still be dimensioned: the
/// dimension removes a freedom (that of where the point sits), and the point moves to it.
#[test]
fn an_infinite_line_through_the_origin_is_fully_constrained_and_its_point_can_still_be_tied() {
    let mut s = new_sketch();
    let id = s.active_sketch.unwrap();
    {
        let sk = s.doc_mut().sketch_mut(id).unwrap();
        let a = sk.add_point(Vec2::new(0.0, 20.65), Some("l1.start")).unwrap();
        let b = sk.add_point(Vec2::new(0.0, -20.0), Some("l1.end")).unwrap();
        let l = sk.add_line_pts(a, b, Some("l1")).unwrap();
        sk.curves[l].infinite = true;
        sk.curves[l].construction = true;
        sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
        sk.add_constraint(ConstraintKind::PointOnCurve { p: 0, c: l }, None).unwrap();
    }
    let solved = run(&mut s, "sketch.solve", json!({}));
    assert_eq!(solved["dof"], 0, "{solved}");
    let tied = run(&mut s, "sketch.dimension", json!({"entities": ["origin", "l1.start"], "type": "vertical", "value": 10}));
    assert!(tied.get("redundant").is_none_or(|r| r == false), "{tied}");
    let sk = sketch(&s);
    let start = sk.point(sk.point_index("l1.start").unwrap()).unwrap();
    assert!(start.dist(Vec2::new(0.0, 10.0)) < 1e-6, "{start:?}");
    assert_eq!(run(&mut s, "sketch.solve", json!({}))["dof"], 0);

    let mut s = new_sketch();
    run(&mut s, "sketch.construction_line.horizontal", json!({"at": [2, -4], "offset": 6}));
    let solved = run(&mut s, "sketch.solve", json!({}));
    assert_eq!(solved["dof"], 0, "{solved}");

    // A slanted one: parallel to a fixed slanted line at an offset (its start held across the
    // line, by the offset), wherever along the line the click put it.
    for at in [[4.0, 6.0], [-30.0, -9.0], [150.0, 95.0]] {
        let mut s = new_sketch();
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 11]], "ids": ["a"], "infer": false}));
        run(&mut s, "sketch.constraint.fix", json!({"entities": ["a"], "fixed": true}));
        run(&mut s, "sketch.construction_line.parallel", json!({"curve": "a", "at": at, "offset": 3}));
        let solved = run(&mut s, "sketch.solve", json!({}));
        assert_eq!(solved["dof"], 0, "{at:?}: {solved}");
    }
}

#[test]
fn elliptical_arc_endpoint_has_a_construction_tangent() {
    let mut sk = Sketch::new();
    let c = sk.add_point(Vec2::ZERO, None).unwrap();
    let m = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    let a = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
    let b = sk.add_point(Vec2::new(0.0, 5.0), None).unwrap();
    let arc = sk.add_curve(CurveKind::EllipticalArc { c, m, r: 5.0, a, b }, None).unwrap();
    // The CCW quarter leaves its start downwards and its end to the left.
    let start = crate::cmd::sketch_create::leaving_dir(&sk, arc, a).unwrap();
    let end = crate::cmd::sketch_create::leaving_dir(&sk, arc, b).unwrap();
    assert!((start - Vec2::new(0.0, -1.0)).len() < 1e-12);
    assert!((end - Vec2::new(-1.0, 0.0)).len() < 1e-12);
}
