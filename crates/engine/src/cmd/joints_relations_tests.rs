//! Relations (parallel, perpendicular, angle, point on plane, point on line, line on plane): each
//! ties only part of a placement, several between two parts add up, they start from where the
//! parts are, and they keep holding as the parts change size.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::tests::{occ, place, run};
use crate::Session;

/// A 2 mm panel `W` x 300 (W = 400) in component Panel and a 20 x 10 x 6 bracket in component
/// Bracket off to the side, with named origins on both made where they are; then the bracket is
/// lifted, turned and tilted, as a part dropped in anywhere.
fn panel() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "400 mm"}));
    run(&mut s, "component.create", json!({"name": "Panel"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 300, "height": 2, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [0, 500, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let panel = occ(&s, "Panel");
    run(&mut s, "occurrence.ground", json!({"occurrence": panel, "grounded": true}));
    for (name, o, k, at) in [
        ("Top", "Panel", "face", [100.0, 100.0, 2.0]),
        ("Front", "Panel", "face", [100.0, 0.0, 1.0]),
        ("Right", "Panel", "face", [400.0, 100.0, 1.0]),
        ("Bottom", "Bracket", "face", [10.0, 505.0, 0.0]),
        ("Face", "Bracket", "face", [10.0, 500.0, 3.0]),
        ("Corner", "Bracket", "point", [20.0, 500.0, 0.0]),
    ] {
        run(&mut s, "joint.origin", json!({"name": name, "occurrence": o, k: at}));
    }
    let b = occ(&s, "Bracket");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [30, -120, 50]}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "axis": [0, 0, 1], "angle": "25 deg", "origin": [40, 385, 50]}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "axis": [1, 0, 0], "angle": "10 deg", "origin": [40, 385, 50]}));
    s
}

fn relation(s: &mut Session, kind: &str, a: &str, b: &str, extra: Value) -> Value {
    let mut p = json!({"type": kind, "a": a, "b": b, "name": format!("{kind} {a}-{b}")});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    run(s, "joint.create", p)
}

fn dof(r: &Value, s: &Session) -> Option<u64> {
    let b = occ(s, "Bracket");
    r["dof"].as_array()?.iter().find(|d| d["occurrence"] == json!(b))?["dof"].as_u64()
}

fn near(a: Vec3, b: Vec3, tol: f64) -> bool {
    a.dist(b) < tol
}

fn clean(r: &Value) -> bool {
    r["conflicts"] == json!([]) && r["errors"] == json!([])
}

#[test]
fn closing_planar_joint_starts_from_the_current_placement() {
    let mut s = Session::default();
    for name in ["Base", "Part"] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 6}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "planar", "name": "First", "flip": true, "angle": 0,
            "a": {"occurrence": "Base", "point": [0, 0, 0], "x": [1, 0, 0]},
            "b": {"occurrence": "Part", "point": [0, 0, 0], "x": [1, 0, 0]}, "values": [50, 30, 120]}),
    );
    assert!(clean(&r), "{r}");
    // Check a frame, so a turn as well as a translation is observable.
    let points = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
    let before = points.map(|p| place(&s, "Part", p));
    let at = before[0];
    let x = before[1] - at;
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "planar", "name": "Closing", "flip": true, "angle": 0,
            "a": {"occurrence": "Base", "point": [0, 0, 0], "x": [1, 0, 0]},
            "b": {"occurrence": "Part", "point": [at.x, at.y, at.z], "x": [x.x, x.y, x.z]}}),
    );
    assert!(clean(&r), "{r}");
    for (p, want) in points.into_iter().zip(before) {
        let got = place(&s, "Part", p);
        assert!(near(got, want, 1e-6), "{p:?}: {got:?}, expected {want:?}");
    }
}

#[test]
fn stacked_relations_place_a_part_and_follow_the_panel() {
    let mut s = panel();
    // Flat on the top (parallel, and a corner on it), its face along the panel's front edge, the
    // corner 40 mm in from the front and the right end.
    let r = relation(&mut s, "parallel", "Top", "Bottom", json!({}));
    assert_eq!(dof(&r, &s), Some(4), "{r}");
    let r = relation(&mut s, "point_on_plane", "Top", "Corner", json!({}));
    assert_eq!(dof(&r, &s), Some(3), "{r}");
    let r = relation(&mut s, "parallel", "Front", "Face", json!({"flip": true}));
    assert_eq!(dof(&r, &s), Some(2), "{r}");
    let r = relation(&mut s, "point_on_plane", "Front", "Corner", json!({"offset": -40}));
    assert_eq!(dof(&r, &s), Some(1), "{r}");
    let r = relation(&mut s, "point_on_plane", "Right", "Corner", json!({"offset": -40}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof(&r, &s), Some(0), "{r}");
    for w in [400.0, 650.0, 250.0, 1000.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
        let r = run(&mut s, "joint.solve", json!({}));
        assert!(clean(&r), "W {w}: {r}");
        // The corner, the bracket's other bottom corner along its face, and its top: flat, square
        // and 40 mm in.
        assert!(near(place(&s, "Bracket", Vec3::new(20.0, 500.0, 0.0)), Vec3::new(w - 40.0, 40.0, 2.0), 1e-6), "W {w}");
        assert!(near(place(&s, "Bracket", Vec3::new(0.0, 500.0, 0.0)), Vec3::new(w - 60.0, 40.0, 2.0), 1e-6), "W {w}");
        assert!(near(place(&s, "Bracket", Vec3::new(20.0, 510.0, 6.0)), Vec3::new(w - 40.0, 50.0, 8.0), 1e-6), "W {w}");
    }
}

#[test]
fn a_relation_moves_the_part_no_further_than_it_must() {
    let mut s = panel();
    let corner = |s: &Session| place(s, "Bracket", Vec3::new(20.0, 500.0, 0.0));
    let along = |s: &Session| place(s, "Bracket", Vec3::new(0.0, 510.0, 6.0)) - corner(s);
    let (before, turn) = (corner(&s), along(&s));
    let r = relation(&mut s, "point_on_plane", "Top", "Corner", json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof(&r, &s), Some(5), "{r}");
    // Straight down onto the top, turned as it was.
    assert!(near(corner(&s), Vec3::new(before.x, before.y, 2.0), 1e-6), "{:?} from {before:?}", corner(&s));
    assert!(near(along(&s), turn, 1e-6), "{:?} from {turn:?}", along(&s));
    // Parallel to the top: it only turns level, about the corner it keeps.
    let r = relation(&mut s, "parallel", "Top", "Bottom", json!({}));
    assert!(clean(&r), "{r}");
    let up = place(&s, "Bracket", Vec3::new(20.0, 500.0, 6.0)) - corner(&s);
    assert!(near(up, Vec3::new(0.0, 0.0, 6.0), 1e-6), "{up:?}");
    assert!((corner(&s).z - 2.0).abs() < 1e-6, "{:?}", corner(&s));
}

#[test]
fn an_angle_relation_holds_its_tilt_and_follows_an_edit() {
    let mut s = panel();
    relation(&mut s, "point_on_plane", "Top", "Corner", json!({}));
    let tilt = |s: &Session| {
        let n = place(s, "Bracket", Vec3::new(10.0, 505.0, 0.0)) - place(s, "Bracket", Vec3::new(10.0, 505.0, 1.0));
        n.normalized().map_or(f64::NAN, |n| n.dot(Vec3::Z).det_acos().to_degrees())
    };
    // 0 deg is mated: the bracket's bottom against the top, its outward normal straight down.
    let r = relation(&mut s, "angle", "Top", "Bottom", json!({"angle": "30 deg"}));
    assert!(clean(&r), "{r}");
    assert!((tilt(&s) - 150.0).abs() < 1e-6, "{}", tilt(&s));
    run(&mut s, "joint.edit", json!({"joint": "angle Top-Bottom", "angle": "60 deg"}));
    assert!((tilt(&s) - 120.0).abs() < 1e-6, "{}", tilt(&s));
    run(&mut s, "joint.edit", json!({"joint": "angle Top-Bottom", "type": "perpendicular"}));
    assert!((tilt(&s) - 90.0).abs() < 1e-6, "{}", tilt(&s));
    // The corner stayed on the top through every change.
    assert!((place(&s, "Bracket", Vec3::new(20.0, 500.0, 0.0)).z - 2.0).abs() < 1e-6);
}

#[test]
fn a_rod_lies_tangent_on_the_panel_and_rolls_along_it() {
    let mut s = panel();
    run(&mut s, "component.create", json!({"name": "Rod"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 700, 40], "axis": [1, 0, 0], "radius": 5, "height": 80, "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "joint.origin", json!({"name": "Axis", "occurrence": "Rod", "circle": [0, 700, 40]}));
    let r = relation(&mut s, "line_on_plane", "Top", "Axis", json!({"offset": 5}));
    assert!(clean(&r), "{r}");
    let rod = occ(&s, "Rod");
    let d = r["dof"].as_array().and_then(|a| a.iter().find(|d| d["occurrence"] == json!(rod))).and_then(|d| d["dof"].as_u64());
    assert_eq!(d, Some(4), "{r}");
    // Its axis level, 5 mm over the top: it touches it along a line.
    let (a, b) = (place(&s, "Rod", Vec3::new(0.0, 700.0, 40.0)), place(&s, "Rod", Vec3::new(80.0, 700.0, 40.0)));
    assert!((a.z - 7.0).abs() < 1e-6 && (b.z - 7.0).abs() < 1e-6, "{a:?} {b:?}");
    // Rolled along: still tangent.
    run(&mut s, "joint.drive", json!({"joint": "line_on_plane Top-Axis", "values": [100, 50, "30 deg", "90 deg"]}));
    let (a, b) = (place(&s, "Rod", Vec3::new(0.0, 700.0, 40.0)), place(&s, "Rod", Vec3::new(80.0, 700.0, 40.0)));
    assert!((a.z - 7.0).abs() < 1e-6 && (b.z - 7.0).abs() < 1e-6, "{a:?} {b:?}");
}

#[test]
fn relations_that_disagree_are_reported_not_forced() {
    let mut s = panel();
    relation(&mut s, "point_on_plane", "Right", "Corner", json!({"offset": -40}));
    let r = relation(&mut s, "point_on_plane", "Right", "Corner", json!({"offset": -60}));
    assert_eq!(r["conflicts"].as_array().map(Vec::len), Some(1), "{r}");
    // A point on the panel's front plane's line: still placed, every number finite.
    let r = relation(&mut s, "point_on_line", "Front", "Corner", json!({}));
    assert!(r["dof"].is_array(), "{r}");
    let p = place(&s, "Bracket", Vec3::new(20.0, 500.0, 0.0));
    assert!(p.is_finite(), "{p:?}");
    // Saved and read back, the relations are the same.
    let saved = serde_json::to_string(&s.doc.assembly.joints).unwrap_or_default();
    let back: Vec<solidcraft_doc::joints::Joint> = serde_json::from_str(&saved).unwrap_or_default();
    assert_eq!(back, s.doc.assembly.joints);
    assert!(saved.contains("\"point_on_plane\"") && saved.contains("\"point_on_line\""), "{saved}");
}

/// More parts placed by relations than one group of loops may hold (each relation after a part's
/// first closes a loop): every group is small, so every part is placed.
#[test]
fn a_panel_full_of_parts_placed_by_relations_stays_solved() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "1500 mm"}));
    run(&mut s, "component.create", json!({"name": "Panel"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 300, "height": 2, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let panel = occ(&s, "Panel");
    run(&mut s, "occurrence.ground", json!({"occurrence": panel, "grounded": true}));
    for (name, at) in [("Top", [100.0, 100.0, 2.0]), ("Front", [100.0, 0.0, 1.0]), ("Right", [1500.0, 100.0, 1.0])] {
        run(&mut s, "joint.origin", json!({"name": name, "occurrence": "Panel", "face": at}));
    }
    // 30 brackets, 5 relations each: 120 loops, more than the 100 one group may hold. The joints
    // go straight into the design and are solved once (made one by one, each would solve all).
    let n = 30usize;
    for k in 0..n {
        let (c, y) = (format!("B{k}"), 500.0 + 30.0 * k as f64);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": c}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [0, y, 0]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        for (o, k2, at) in [("b", "face", [10.0, y + 5.0, 0.0]), ("f", "face", [10.0, y, 3.0]), ("c", "point", [20.0, y, 0.0])] {
            run(&mut s, "joint.origin", json!({"name": format!("{c}{o}"), "occurrence": c, k2: at}));
        }
        let x = 40.0 * (k + 1) as f64;
        for (kind, a, b, flip, offset) in [
            ("parallel", "Top", "b", false, 0.0),
            ("point_on_plane", "Top", "c", false, 0.0),
            ("parallel", "Front", "f", true, 0.0),
            ("point_on_plane", "Front", "c", false, -40.0),
            ("point_on_plane", "Right", "c", false, -x),
        ] {
            let origin = |n: &str| s.doc.assembly.origins.iter().find(|o| o.name == n).map(|o| o.origin.clone());
            let (Some(a), Some(b)) = (origin(a), origin(&format!("{c}{b}"))) else { panic!("origins") };
            let id = s.doc.assembly.joints.iter().map(|j| j.id).max().unwrap_or(0) + 1;
            let kind = solidcraft_doc::joints::JointKind::parse(kind).unwrap_or(solidcraft_doc::joints::JointKind::Rigid);
            let mut j = solidcraft_doc::joints::Joint {
                id,
                name: format!("R{id}"),
                kind,
                a,
                b,
                values: vec![0.0; kind.dofs().len()],
                limits: vec![None; kind.dofs().len()],
                flip,
                offset,
                angle: 0.0,
                suppressed: false,
                exprs: Default::default(),
                offset_xy: [0.0; 2],
                captured: None,
                base_values: None,
                base_exprs: Vec::new(),
                starts_at: None,
                constraint: None,
                center_faces: false,
                dynamics: Vec::new(),
                reverse: false,
            };
            if let Some(q) = solidcraft_doc::joints::relation_values(&s.doc, &s.model.state(), &j) {
                j.values = q;
            }
            s.doc_mut().assembly.joints.push(j);
        }
    }
    for w in [1500.0, 1800.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
        let r = run(&mut s, "joint.solve", json!({}));
        assert!(clean(&r), "W {w}: {r}");
        for k in [0, n / 2, n - 1] {
            let (c, y) = (format!("B{k}"), 500.0 + 30.0 * k as f64);
            let at = place(&s, &c, Vec3::new(20.0, y, 0.0));
            assert!(near(at, Vec3::new(w - 40.0 * (k + 1) as f64, 40.0, 2.0), 1e-6), "W {w} {c}: {at:?}");
        }
    }
}

/// A leaf standing on a grounded base, on a hinge along x through its bottom edge, and an angle
/// relation between the base's top and the leaf's side (made at 120 degrees: the leaf turned 30
/// degrees on the hinge). The relation's angle is the leaf's turn plus 90 degrees.
fn hinged_leaf() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Leaf"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": 60, "corner": [0, 45, 10]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    run(&mut s, "joint.origin", json!({"name": "Top", "occurrence": "Base", "face": [50.0, 20.0, 10.0]}));
    run(&mut s, "joint.origin", json!({"name": "Side", "occurrence": "Leaf", "face": [50.0, 55.0, 40.0]}));
    run(
        &mut s,
        "joint.as_built",
        json!({"type": "revolute", "name": "Hinge", "a": "Base", "b": "Leaf", "at": {"occurrence": 0, "point": [0, 50, 10], "z": [1, 0, 0]}}),
    );
    let r = relation(&mut s, "angle", "Top", "Side", json!({"angle": "120 deg"}));
    assert!(clean(&r), "{r}");
    s
}

/// How far the leaf is turned on the hinge, in degrees: its side's normal about x.
fn leaf_turn(s: &Session) -> f64 {
    let n = place(s, "Leaf", Vec3::new(50.0, 56.0, 40.0)) - place(s, "Leaf", Vec3::new(50.0, 55.0, 40.0));
    n.z.det_atan2(n.y).to_degrees()
}

/// An angle relation on a hinged part: as its angle changes the part keeps to its side of the
/// hinge, and past 180 degrees it carries on round instead of coming back the way it went. So it
/// does edit after edit, and from one start as the Edit Joint dialog previews each value, also
/// from straight up, where either side is as near (#12426).
#[test]
fn an_angle_relation_on_a_hinge_keeps_its_side_and_carries_on_past_180() {
    let mut s = hinged_leaf();
    assert!((leaf_turn(&s) - 30.0).abs() < 1e-4, "{}", leaf_turn(&s));
    let edit = |s: &mut Session, angle: i32| {
        let r = run(s, "joint.edit", json!({"joint": "angle Top-Side", "angle": format!("{angle} deg")}));
        assert!(clean(&r), "{angle} deg: {r}");
    };
    // From 120 degrees each time, as the dialog previews: no value comes back the other way.
    let start = s.scratch();
    for angle in [140, 170, 190, 200, 260] {
        let mut t = start.scratch();
        edit(&mut t, angle);
        let want = f64::from(angle - 90);
        assert!((leaf_turn(&t) - want).abs() < 1e-4, "from 120 to {angle} deg: turned {}, not {want}", leaf_turn(&t));
    }
    // Edit after edit, through straight up (180) and on.
    for angle in [130, 140, 150, 160, 170, 180, 190, 200, 260] {
        edit(&mut s, angle);
        let want = f64::from(angle - 90);
        assert!((leaf_turn(&s) - want).abs() < 1e-4, "{angle} deg: turned {}, not {want}", leaf_turn(&s));
    }
    // From straight up each time: every value on the same side.
    edit(&mut s, 180);
    let straight = s.scratch();
    let angles = [140, 150, 160, 170];
    let sides: Vec<f64> = angles
        .into_iter()
        .map(|angle| {
            let mut t = straight.scratch();
            edit(&mut t, angle);
            leaf_turn(&t) - 90.0
        })
        .collect();
    for (d, angle) in sides.iter().zip(angles) {
        assert!((d.abs() - f64::from(180 - angle)).abs() < 1e-4, "{angle} deg from straight up: {sides:?}");
    }
    assert!(sides.iter().all(|d| d.signum() == sides[0].signum()), "one side from straight up: {sides:?}");
}

/// A suppressed Angle relation whose part was moved meanwhile starts again from where the part is
/// when its angle is edited, so turning it back on doesn't carry the part back to where it was:
/// with the angle edited first and the joint unsuppressed after, or both in one edit.
#[test]
fn an_angle_edit_while_the_joint_is_suppressed_starts_from_where_the_part_is() {
    let side = |s: &Session| place(s, "Leaf", Vec3::new(50.0, 55.0, 40.0));
    for together in [false, true] {
        let mut s = hinged_leaf();
        run(&mut s, "joint.delete", json!({"joint": "Hinge"}));
        run(&mut s, "joint.edit", json!({"joint": "angle Top-Side", "suppressed": true}));
        let leaf = occ(&s, "Leaf");
        run(&mut s, "occurrence.move", json!({"occurrence": leaf, "translate": [0, 0, 50]}));
        let moved = side(&s);
        if together {
            run(&mut s, "joint.edit", json!({"joint": "angle Top-Side", "angle": "130 deg", "suppressed": false}));
        } else {
            run(&mut s, "joint.edit", json!({"joint": "angle Top-Side", "angle": "130 deg"}));
            run(&mut s, "joint.edit", json!({"joint": "angle Top-Side", "suppressed": false}));
        }
        assert!(near(side(&s), moved, 1e-6), "together {together}: {:?}, moved to {moved:?}", side(&s));
    }
}

// Assembly constraints (`assembly.constraint.create`): the rules in the Constrain dialog's words,
// kept as joints of the kinds they need and tagged with the rule.

fn constrain(s: &mut Session, kind: &str, a: Value, b: Value, extra: Value) -> Value {
    let mut p = json!({"type": kind, "a": a, "b": b});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    run(s, "assembly.constraint.create", p)
}

fn dof_of(r: &Value, s: &Session, component: &str) -> Option<u64> {
    let o = occ(s, component);
    r["dof"].as_array()?.iter().find(|d| d["occurrence"] == json!(o))?["dof"].as_u64()
}

/// Mate, flush and a distance place the bracket fully, in the panel's words, and it follows the
/// panel as it changes size: its bottom on the top, its front flush with the panel's front, its
/// right end 40 mm in from the panel's.
#[test]
fn mate_flush_and_distance_place_a_part_and_follow_the_panel() {
    let mut s = panel();
    let r = constrain(&mut s, "mate", json!("Top"), json!("Bottom"), json!({}));
    assert_eq!(dof(&r, &s), Some(3), "{r}");
    assert_eq!(r["name"], "Mate1");
    let r = constrain(&mut s, "flush", json!("Front"), json!("Face"), json!({}));
    assert_eq!(dof(&r, &s), Some(1), "{r}");
    let r = constrain(&mut s, "distance", json!("Right"), json!("Corner"), json!({"offset": -40}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof(&r, &s), Some(0), "{r}");
    for w in [400.0, 650.0, 250.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
        let r = run(&mut s, "joint.solve", json!({}));
        assert!(clean(&r), "W {w}: {r}");
        assert!(near(place(&s, "Bracket", Vec3::new(20.0, 500.0, 0.0)), Vec3::new(w - 40.0, 0.0, 2.0), 1e-6), "W {w}");
        assert!(near(place(&s, "Bracket", Vec3::new(0.0, 500.0, 0.0)), Vec3::new(w - 60.0, 0.0, 2.0), 1e-6), "W {w}");
        assert!(near(place(&s, "Bracket", Vec3::new(20.0, 510.0, 6.0)), Vec3::new(w - 40.0, 10.0, 8.0), 1e-6), "W {w}");
    }
    // Each is a joint of the kind its rule needs, tagged with the rule.
    let list = run(&mut s, "joint.list", json!({}));
    let kinds: Vec<(String, String)> = list["joints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| (j["type"].as_str().unwrap().to_string(), j["constraint"].as_str().unwrap_or("").to_string()))
        .collect();
    assert_eq!(kinds, [("planar".into(), "mate".into()), ("planar".into(), "flush".into()), ("point_on_plane".into(), "distance".into())]);
    let inspect = run(&mut s, "joint.inspect", json!({"joint": "Flush1"}));
    assert_eq!(inspect["joints"][0]["constraint"], "flush", "{inspect}");
    // Saved and reopened, the rules stay; a joint made as a joint has none.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let rules: Vec<_> = back.assembly.joints.iter().map(|j| j.constraint).collect();
    use solidcraft_doc::joints::Constraint;
    assert_eq!(rules, [Some(Constraint::Mate), Some(Constraint::Flush), Some(Constraint::Distance)]);
    relation(&mut s, "parallel", "Top", "Bottom", json!({}));
    assert!(!s.doc.to_json().contains("\"constraint\":null"));
    assert_eq!(s.doc.assembly.joints.last().unwrap().constraint, None);
}

/// A mate moves the part only across the gap: a bracket flat above the panel drops straight onto
/// it, not turned and not slid.
#[test]
fn a_mate_moves_the_part_only_across_the_gap() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    let corners = [Vec3::new(30.0, 40.0, 50.0), Vec3::new(50.0, 40.0, 50.0), Vec3::new(30.0, 60.0, 70.0)];
    let r = constrain(
        &mut s,
        "mate",
        json!({"occurrence": "Plate", "face": [5, 5, 10]}),
        json!({"occurrence": "Block", "face": [31, 41, 50]}),
        json!({}),
    );
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Block"), Some(3), "{r}");
    for c in corners {
        let got = place(&s, "Block", c);
        assert!(near(got, c - Vec3::new(0.0, 0.0, 40.0), 1e-6), "{c:?}: {got:?}");
    }
    // A gap: 5 mm above the plate.
    let r = run(&mut s, "joint.edit", json!({"joint": "Mate1", "offset": 5}));
    assert!(clean(&r), "{r}");
    assert!(near(place(&s, "Block", corners[0]), Vec3::new(30.0, 40.0, 15.0), 1e-6));
}

/// A 100 x 100 x 10 plate and a 20 mm block standing 30 mm beyond the plate's edge in x and
/// 40 mm above the plate's top face: two parts whose faces do not overlap, so a mate between
/// them shows what it does with the gap and with the part's place in the plane.
fn plate_and_block_beside() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [130, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    s
}

/// A new mate between two planar faces closes the gap along the faces' normal and keeps the
/// part's in-plane position: the block drops straight down onto the plate's level, it is not
/// slid sideways to line the two faces' centres up (#14939).
#[test]
fn a_new_mate_closes_the_gap_and_keeps_the_parts_in_plane_position() {
    let mut s = plate_and_block_beside();
    let corners = [Vec3::new(130.0, 40.0, 50.0), Vec3::new(150.0, 40.0, 50.0), Vec3::new(130.0, 60.0, 70.0)];
    let r = constrain(
        &mut s,
        "mate",
        json!({"occurrence": "Plate", "face": [50, 50, 10]}),
        json!({"occurrence": "Block", "face": [140, 50, 50]}),
        json!({}),
    );
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Block"), Some(3), "{r}");
    for c in corners {
        let got = place(&s, "Block", c);
        assert!(near(got, c - Vec3::new(0.0, 0.0, 40.0), 1e-6), "{c:?}: {got:?}");
    }
}

/// A JSON null means the same as an omitted coordinate list. An actual list still sets
/// the initial coordinates, even when every entry is zero.
#[test]
fn matched_planar_null_values_preserve_in_plane_position() {
    let create = |values: Option<Value>| {
        let mut s = plate_and_block_beside();
        let mut p = json!({"type":"planar", "match_planar_faces":true,
            "a":{"occurrence":"Plate","face":[50,50,10]}, "b":{"occurrence":"Block","face":[140,50,50]}});
        if let Some(values) = values {
            p["values"] = values;
        }
        let r = run(&mut s, "joint.create", p);
        assert!(clean(&r), "{r}");
        place(&s, "Block", Vec3::new(140.0, 50.0, 50.0))
    };
    let omitted = create(None);
    assert!(near(omitted, Vec3::new(140.0, 50.0, 10.0), 1e-6), "{omitted:?}");
    assert!(near(create(Some(Value::Null)), omitted, 1e-6));
    let centred = create(Some(json!([0, 0, 0])));
    assert!(near(centred, Vec3::new(50.0, 50.0, 10.0), 1e-6), "{centred:?}");
}

#[test]
fn matched_round_null_values_preserve_axial_position() {
    let create = |values: Option<Value>| {
        let mut s = Session::default();
        for (name, base, height) in [("Shaft", [0, 0, 0], 20), ("Collar", [50, 10, 30], 10)] {
            run(&mut s, "component.create", json!({"name":name}));
            run(&mut s, "solid.cylinder", json!({"base":base,"axis":[0,0,1],"radius":5,"height":height,"operation":"new"}));
            run(&mut s, "component.activate", json!({"component":"root"}));
        }
        let shaft = occ(&s, "Shaft");
        run(&mut s, "occurrence.ground", json!({"occurrence":shaft,"grounded":true}));
        let mut p = json!({"type":"cylindrical", "match_round_faces":true,
            "a":{"occurrence":"Shaft","circle":[5,0,10]}, "b":{"occurrence":"Collar","circle":[55,10,35]}});
        if let Some(values) = values {
            p["values"] = values;
        }
        let r = run(&mut s, "joint.create", p);
        assert!(clean(&r), "{r}");
        place(&s, "Collar", Vec3::new(50.0, 10.0, 30.0))
    };
    let omitted = create(None);
    assert!(near(omitted, Vec3::new(0.0, 0.0, 30.0), 1e-6), "{omitted:?}");
    assert!(near(create(Some(Value::Null)), omitted, 1e-6));
    assert!(!near(create(Some(json!([0, 0]))), omitted, 1e-6));
}

/// The Mate's centre-to-centre option centres the two faces: the block's bottom face centre
/// lands on the plate's top face centre, so the block moves sideways as well as down (#14939).
#[test]
fn the_mates_centre_option_centres_the_two_faces() {
    let mut s = plate_and_block_beside();
    let corners = [Vec3::new(130.0, 40.0, 50.0), Vec3::new(150.0, 40.0, 50.0), Vec3::new(130.0, 60.0, 70.0)];
    let r = constrain(
        &mut s,
        "mate",
        json!({"occurrence": "Plate", "face": [50, 50, 10]}),
        json!({"occurrence": "Block", "face": [140, 50, 50]}),
        json!({"center_faces": true}),
    );
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Block"), Some(3), "{r}");
    // The faces' centres are 90 mm apart in x and 40 mm in z.
    for c in corners {
        let got = place(&s, "Block", c);
        assert!(near(got, c - Vec3::new(90.0, 0.0, 40.0), 1e-6), "{c:?}: {got:?}");
    }
}

/// The centre option belongs to the Mate: another rule is refused rather than quietly ignoring it.
#[test]
fn the_centre_option_is_refused_for_another_rule() {
    let mut s = plate_and_block_beside();
    let p = json!({
        "type": "flush",
        "a": {"occurrence": "Plate", "face": [50, 50, 10]},
        "b": {"occurrence": "Block", "face": [140, 50, 50]},
        "center_faces": true,
    });
    let e = s.execute("assembly.constraint.create", &p).expect_err(&p.to_string()).to_string();
    assert!(e.contains("takes a mate"), "{e}");
    assert!(s.doc.assembly.joints.is_empty(), "nothing was made");
}

/// The centre option takes a mate between two planar faces and nothing else: a mate to a datum
/// plane has no second face centre to meet, so it is refused rather than saved to do nothing, in
/// create and in edit (#14939).
#[test]
fn the_centre_option_is_refused_unless_both_sides_are_planar_faces() {
    let mut s = plate_and_block_beside();
    let plane = json!({"occurrence": "Plate", "plane": "XY"});
    let bottom = json!({"occurrence": "Block", "face": [140, 50, 50]});
    for given in [true, false] {
        let p = json!({"type": "mate", "a": plane.clone(), "b": bottom.clone(), "center_faces": given});
        let e = s.execute("assembly.constraint.create", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains("takes a mate between two planar faces"), "{p}: {e}");
    }
    assert!(s.doc.assembly.joints.is_empty(), "nothing was made");
    // The same mate without the option, then the option asked for it: refused again, and the mate
    // keeps no option.
    let r = constrain(&mut s, "mate", plane.clone(), bottom.clone(), json!({}));
    assert!(clean(&r), "{r}");
    let p = json!({"constraint": "Mate1", "center_faces": true});
    let e = s.execute("assembly.constraint.edit", &p).expect_err(&p.to_string()).to_string();
    assert!(e.contains("takes a mate between two planar faces"), "{p}: {e}");
    assert!(!s.doc.assembly.joints[0].center_faces, "the mate has no option");
}

/// The design of `plate_and_block_beside` with a mate, saved as an older build saved it: the
/// format number before this change and no list of the changes it has, so the format steps that
/// are pending run as it opens.
fn saved_by_an_older_build(s: &Session) -> solidcraft_doc::Document {
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!(solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT - 1));
    old.as_object_mut().unwrap().remove("format_pending");
    solidcraft_doc::Document::from_json(&old.to_string()).unwrap()
}

/// A design saved before the change opens with its parts where they were: the mate's own values
/// keep the placement it was saved with. Turning the centre option on afterwards is a new choice
/// for that mate, and centres the two faces (#14939).
#[test]
fn a_design_saved_before_the_change_opens_with_its_parts_where_they_were() {
    let mut s = plate_and_block_beside();
    let r = constrain(
        &mut s,
        "mate",
        json!({"occurrence": "Plate", "face": [50, 50, 10]}),
        json!({"occurrence": "Block", "face": [140, 50, 50]}),
        json!({}),
    );
    assert!(clean(&r), "{r}");
    let corner = Vec3::new(130.0, 40.0, 50.0);
    let saved = place(&s, "Block", corner);
    let mut opened = Session::new(saved_by_an_older_build(&s));
    let r = run(&mut opened, "joint.solve", json!({}));
    assert!(clean(&r), "{r}");
    let now = place(&opened, "Block", corner);
    assert!(near(now, saved, 1e-6), "the block is where it was: {now:?} against {saved:?}");
    let r = run(&mut opened, "assembly.constraint.edit", json!({"constraint": "Mate1", "center_faces": true}));
    assert!(clean(&r), "{r}");
    let centred = place(&opened, "Block", corner);
    assert!(near(centred, corner - Vec3::new(90.0, 0.0, 40.0), 1e-6), "the faces' centres meet: {centred:?}");
}

/// A part's own datum plane and axis are references too: a block mated onto the plate's XY plane
/// drops onto it, and a point on the plate's Z axis brings its corner onto that axis. Insert and
/// tangent need a rim or a radius, which an axis has not.
#[test]
fn datum_planes_and_axes_take_constraints() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    let xy = json!({"occurrence": "Plate", "plane": "XY"});
    let z = json!({"occurrence": "Plate", "axis": "Z"});
    let bottom = json!({"occurrence": "Block", "face": [31, 41, 50]});
    let corner = json!({"occurrence": "Block", "point": [30, 40, 50]});
    let r = constrain(&mut s, "mate", xy.clone(), bottom.clone(), json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Block"), Some(3), "{r}");
    assert!(near(place(&s, "Block", Vec3::new(30.0, 40.0, 50.0)), Vec3::new(30.0, 40.0, 0.0), 1e-6));
    assert!(near(place(&s, "Block", Vec3::new(50.0, 60.0, 70.0)), Vec3::new(50.0, 60.0, 20.0), 1e-6));
    let r = constrain(&mut s, "point_on_axis", z.clone(), corner.clone(), json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Block"), Some(1), "{r}");
    assert!(near(place(&s, "Block", Vec3::new(30.0, 40.0, 50.0)), Vec3::ZERO, 1e-6));
    for (kind, a, b, says) in [
        ("insert", z.clone(), z.clone(), "two round edges"),
        ("tangent", xy.clone(), z.clone(), "a planar face and a round face"),
        ("distance", xy.clone(), z.clone(), "a planar face and a point"),
    ] {
        let p = json!({"type": kind, "a": a, "b": b, "offset": 1});
        let e = s.execute("assembly.constraint.create", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    assert_eq!(s.doc.assembly.joints.len(), 2);
}

/// A shaft and a collar: two round faces. Concentric leaves a slide and a turn; Insert only the
/// turn, with the collar's end on the shaft's.
#[test]
fn concentric_and_insert_leave_a_slide_and_a_turn_or_a_turn() {
    let shaft = || {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Shaft"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 5, "height": 20, "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Collar"}));
        run(&mut s, "solid.cylinder", json!({"base": [50, 10, 30], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let o = occ(&s, "Shaft");
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
        s
    };
    let top = json!({"occurrence": "Shaft", "circle": [5, 0, 20]});
    let bottom = json!({"occurrence": "Collar", "circle": [55, 10, 30]});
    let mut s = shaft();
    let r = constrain(&mut s, "concentric", top.clone(), bottom.clone(), json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Collar"), Some(2), "{r}");
    let c = place(&s, "Collar", Vec3::new(50.0, 10.0, 30.0));
    assert!(c.x.abs() < 1e-6 && c.y.abs() < 1e-6, "on the shaft's axis: {c:?}");
    let mut s = shaft();
    let r = constrain(&mut s, "insert", top, bottom, json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Collar"), Some(1), "{r}");
    assert!(near(place(&s, "Collar", Vec3::new(50.0, 10.0, 30.0)), Vec3::new(0.0, 0.0, 20.0), 1e-6));
    assert!(near(place(&s, "Collar", Vec3::new(50.0, 10.0, 40.0)), Vec3::new(0.0, 0.0, 30.0), 1e-6), "standing on the shaft, not through it");
}

/// A round face given as a `face` (a point on its wall, or its name) resolves as a round origin
/// (its axis): concentric takes the shaft's and the collar's walls, a planar cap is refused for
/// concentric, mate refuses a round wall, and orientation rules (parallel) keep its cylinder axis.
#[test]
fn a_round_face_given_as_a_face_is_its_axis_where_the_rule_needs_one() {
    let shaft = || {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Shaft"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 5, "height": 20, "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Collar"}));
        run(&mut s, "solid.cylinder", json!({"base": [50, 10, 30], "axis": [0, 0, 1], "radius": 5, "height": 10, "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let o = occ(&s, "Shaft");
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
        s
    };
    let shaft_wall = json!({"occurrence": "Shaft", "face": [5, 0, 10]});
    let collar_wall = json!({"occurrence": "Collar", "face": [55, 10, 35]});
    let mut s = shaft();
    let r = constrain(&mut s, "concentric", shaft_wall.clone(), collar_wall.clone(), json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Collar"), Some(2), "{r}");
    let c = place(&s, "Collar", Vec3::new(50.0, 10.0, 30.0));
    assert!(c.x.abs() < 1e-6 && c.y.abs() < 1e-6, "on the shaft's axis: {c:?}");
    // Each side keeps the face the roundness check saw, as a round origin.
    let st = s.model.state();
    let wall =
        |s: &Session, part: &str, p: Vec3| solidcraft_doc::joints::face_name_at(&s.doc, &st, s.doc.find_component(part).unwrap(), p, false).unwrap();
    let (shaft_name, collar_name) = (wall(&s, "Shaft", Vec3::new(5.0, 0.0, 10.0)), wall(&s, "Collar", Vec3::new(55.0, 10.0, 35.0)));
    let j = s.doc.assembly.joints.first().unwrap();
    let kept: Vec<_> = [&j.a, &j.b]
        .iter()
        .map(|o| match &o.snap {
            solidcraft_doc::joints::Snap::CircleCenter { face, .. } => face.clone(),
            other => panic!("a round origin, not {other:?}"),
        })
        .collect();
    assert_eq!(kept, vec![Some(shaft_name), Some(collar_name.clone())], "{r}");
    // The wall by its name, as `model.faces` lists it.
    let mut s = shaft();
    let name = collar_name;
    let r = constrain(&mut s, "concentric", shaft_wall.clone(), json!({"occurrence": "Collar", "face": name}), json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(dof_of(&r, &s, "Collar"), Some(2), "{r}");
    // A cylinder's end cap is planar: still refused, and nothing is added.
    let mut s = shaft();
    let cap = json!({"occurrence": "Collar", "face": [52, 10, 40]});
    let e =
        s.execute("assembly.constraint.create", &json!({"type": "concentric", "a": shaft_wall.clone(), "b": cap})).expect_err("a cap").to_string();
    assert!(e.contains("two round faces"), "{e}");
    assert!(s.doc.assembly.joints.is_empty());
    // A mate takes two planar faces: a cylinder's wall given as a `face` is round, so mate refuses
    // it instead of falling back to an unrelated planar face, while parallel keeps its axis.
    let mut s = shaft();
    let top = json!({"occurrence": "Shaft", "face": [2, 0, 20]});
    let e = s
        .execute("assembly.constraint.create", &json!({"type": "mate", "a": top.clone(), "b": collar_wall.clone()}))
        .expect_err("a round wall")
        .to_string();
    assert!(e.contains("two planar faces"), "{e}");
    assert!(s.doc.assembly.joints.is_empty());
    let r = constrain(&mut s, "parallel", top, collar_wall, json!({}));
    assert!(clean(&r), "{r}");
    assert_eq!(s.doc.assembly.joints.first().map(|j| j.kind), Some(solidcraft_doc::joints::JointKind::Parallel), "{r}");
    assert!(matches!(s.doc.assembly.joints.first().map(|j| &j.b.snap), Some(solidcraft_doc::joints::Snap::CircleCenter { .. })), "{r}");
}

/// The rules' remaining freedoms: parallel 4, perpendicular and angle 5, point on axis 4, tangent
/// 4 (a roller on the panel: it rolls, slides and turns), each made where the parts are.
#[test]
fn each_rule_leaves_the_freedom_it_should() {
    let roller = |s: &mut Session| {
        run(s, "component.create", json!({"name": "Roller"}));
        run(s, "solid.cylinder", json!({"base": [0, 600, 50], "axis": [1, 0, 0], "radius": 4, "height": 30, "operation": "new"}));
        run(s, "component.activate", json!({"component": "root"}));
    };
    for (kind, a, b, extra, part, want) in [
        ("parallel", json!("Top"), json!("Bottom"), json!({}), "Bracket", 4),
        ("perpendicular", json!("Top"), json!("Face"), json!({}), "Bracket", 5),
        ("angle", json!("Top"), json!("Bottom"), json!({"angle": 30}), "Bracket", 5),
        ("distance", json!("Top"), json!("Bottom"), json!({"offset": 12}), "Bracket", 3),
        ("tangent", json!("Top"), json!({"occurrence": "Roller", "circle": [0, 604, 50]}), json!({}), "Roller", 4),
        ("point_on_axis", json!({"occurrence": "Roller", "circle": [0, 604, 50]}), json!("Corner"), json!({}), "Bracket", 4),
    ] {
        let mut s = panel();
        roller(&mut s);
        if kind == "point_on_axis" {
            let o = occ(&s, "Roller");
            run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
        }
        let r = constrain(&mut s, kind, a, b, extra);
        assert!(clean(&r), "{kind}: {r}");
        assert_eq!(dof_of(&r, &s, part), Some(want), "{kind}: {r}");
        if kind == "tangent" {
            // Its axis a radius above the panel's top.
            let p = place(&s, "Roller", Vec3::new(0.0, 600.0, 50.0));
            assert!((p.z - 6.0).abs() < 1e-6, "tangent: {p:?}");
        }
    }
}

/// A rule given the wrong kind of reference, or without the number it needs, is refused with what
/// it needs, and nothing is added.
#[test]
fn a_rule_with_the_wrong_references_is_refused() {
    let mut s = panel();
    let cases = [
        (json!({"type": "mate", "a": "Top", "b": "Corner"}), "two planar faces"),
        (json!({"type": "insert", "a": "Top", "b": "Bottom"}), "two round edges"),
        (json!({"type": "distance", "a": "Top", "b": "Bottom"}), "offset"),
        (json!({"type": "angle", "a": "Top", "b": "Bottom"}), "angle"),
        (json!({"type": "weld", "a": "Top", "b": "Bottom"}), "`type` must be"),
        (json!({"type": "mate", "a": "Top", "b": "Bottom", "offset": "1e999"}), ""),
    ];
    // An orientation rule needs a direction on both sides: a point has only a position (its z is a
    // default), with another point or with a face.
    let point = json!({"occurrence": "Panel", "point": [0, 0, 2]});
    let mut cases = cases.to_vec();
    for kind in ["parallel", "perpendicular", "angle"] {
        for b in [json!("Corner"), json!("Bottom")] {
            cases.push((json!({"type": kind, "a": point.clone(), "b": b, "angle": 30}), "a point has no direction"));
        }
    }
    for (p, says) in cases {
        let e = s.execute("assembly.constraint.create", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    assert!(s.doc.assembly.joints.is_empty());
    // Two edges have the directions of their faces: they make a parallel (a plate's top front edge
    // and a block's, both where the boxes were made).
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = constrain(
        &mut s,
        "parallel",
        json!({"occurrence": "Plate", "edge": [50, 0, 10]}),
        json!({"occurrence": "Block", "edge": [40, 40, 70]}),
        json!({}),
    );
    assert!(clean(&r), "{r}");
    assert_eq!(s.doc.assembly.joints.first().and_then(|j| j.constraint), Some(solidcraft_doc::joints::Constraint::Parallel));
}

/// A roller tangent on the panel keeps resting on it as its radius changes, and a gap edited in as
/// a number stays a gap above the face, not the axis's height.
/// A constraint given a blank or `null` name is named after its rule, as one given no name is. A
/// joint.edit to another kind of joint makes it a plain joint: the tag goes, and a former tangent's
/// offset no longer follows its face's radius.
#[test]
fn a_constraint_edited_to_another_joint_type_is_a_plain_joint() {
    let mut s = panel();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "4 mm"}));
    run(&mut s, "component.create", json!({"name": "Roller"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 600, 50], "axis": [1, 0, 0], "radius": "R", "height": 30, "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = constrain(&mut s, "tangent", json!("Top"), json!({"occurrence": "Roller", "circle": [0, 604, 50]}), json!({"name": null}));
    assert!(clean(&r), "{r}");
    let r = constrain(&mut s, "parallel", json!("Top"), json!("Bottom"), json!({"name": "  "}));
    assert!(clean(&r), "{r}");
    let names: Vec<&str> = s.doc.assembly.joints.iter().map(|j| j.name.as_str()).collect();
    assert_eq!(names, ["Tangent1", "Parallel1"]);
    run(&mut s, "joint.edit", json!({"joint": "Tangent1", "type": "revolute"}));
    let j = s.doc.assembly.joints.iter().find(|j| j.name == "Tangent1").cloned().unwrap();
    assert_eq!((j.kind, j.constraint, j.exprs.offset.clone()), (solidcraft_doc::joints::JointKind::Revolute, None, None));
    let list = run(&mut s, "joint.list", json!({}));
    let listed = list["joints"].as_array().and_then(|js| js.iter().find(|x| x["name"] == "Tangent1")).cloned().unwrap_or_default();
    assert!(listed.get("constraint").is_none(), "{listed}");
    // The radius no longer moves it.
    run(&mut s, "parameters.change", json!({"name": "R", "expression": "7 mm"}));
    run(&mut s, "joint.solve", json!({}));
    let after = s.doc.assembly.joints.iter().find(|j| j.name == "Tangent1").map(|j| j.offset);
    assert_eq!(after, Some(j.offset));
}

#[test]
fn a_tangent_constraint_follows_its_faces_radius() {
    let mut s = panel();
    run(&mut s, "parameters.add", json!({"name": "R", "expression": "4 mm"}));
    run(&mut s, "component.create", json!({"name": "Roller"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 600, 50], "axis": [1, 0, 0], "radius": "R", "height": 30, "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = constrain(&mut s, "tangent", json!("Top"), json!({"occurrence": "Roller", "circle": [0, 604, 50]}), json!({}));
    assert!(clean(&r), "{r}");
    let axis = |s: &Session| place(s, "Roller", Vec3::new(0.0, 600.0, 50.0)).z;
    assert!((axis(&s) - 6.0).abs() < 1e-6, "{}", axis(&s));
    for (radius, gap, want) in [(7.0, None, 9.0), (2.5, None, 4.5), (2.5, Some(1.0), 5.5), (6.0, None, 9.0)] {
        run(&mut s, "parameters.change", json!({"name": "R", "expression": format!("{radius} mm")}));
        if let Some(g) = gap {
            run(&mut s, "joint.edit", json!({"joint": "Tangent1", "offset": g}));
        }
        let r = run(&mut s, "joint.solve", json!({}));
        assert!(clean(&r), "R {radius}: {r}");
        assert!((axis(&s) - want).abs() < 1e-6, "R {radius}, gap {gap:?}: axis at {}, expected {want}", axis(&s));
    }
}

// assembly.constraint.edit: a constraint's rule, gap, angle, facing or suppression changed in place.

/// A plate (100 x 100 x 10) and a 20 mm block above it at (30, 40, 50), the plate grounded; the
/// block's bottom mated to the plate's top as `Mate1`.
fn plate_and_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 40, 50]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    let r = constrain(
        &mut s,
        "mate",
        json!({"occurrence": "Plate", "face": [5, 5, 10]}),
        json!({"occurrence": "Block", "face": [31, 41, 50]}),
        json!({}),
    );
    assert!(clean(&r), "{r}");
    s
}

/// The block's lowest and highest z, from its eight corners.
fn block_z(s: &Session) -> (f64, f64) {
    let mut zs = Vec::new();
    for x in [30.0, 50.0] {
        for y in [40.0, 60.0] {
            for z in [50.0, 70.0] {
                zs.push(place(s, "Block", Vec3::new(x, y, z)).z);
            }
        }
    }
    (zs.iter().copied().fold(f64::INFINITY, f64::min), zs.iter().copied().fold(f64::NEG_INFINITY, f64::max))
}

fn near_z(got: (f64, f64), want: (f64, f64)) -> bool {
    (got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6
}

fn edit_rule(s: &mut Session, p: Value) -> Value {
    run(s, "assembly.constraint.edit", p)
}

/// A constraint's new name over 128 characters is refused by the constraint command, in its own
/// name, and changes nothing.
#[test]
fn a_constraints_new_long_name_is_refused_in_the_commands_name() {
    let mut s = plate_and_block();
    let doc = s.doc.clone();
    let error = s.execute("assembly.constraint.edit", &json!({"constraint": "Mate1", "name": "ł".repeat(129)})).unwrap_err().to_string();
    assert!(error.contains("assembly.constraint.edit") && error.contains("at most 128 characters"), "{error}");
    assert_eq!(s.doc, doc);
    // With a new rule and a turn over in the same edit, the joint keeps its sides, rule and name.
    let before = s.doc.assembly.joints.iter().find(|j| j.name == "Mate1").cloned();
    let p = json!({"constraint": "Mate1", "type": "flush", "flip": true, "name": "ł".repeat(129)});
    assert!(s.execute("assembly.constraint.edit", &p).is_err());
    assert_eq!(s.doc.assembly.joints.iter().find(|j| j.name == "Mate1").cloned(), before);
    assert_eq!(s.doc, doc);
}

/// One constraint changed from Mate to Distance to Flush: each rule places the block where its
/// numbers say, the gap carries over to the next rule, and the joint is the kind its rule needs.
#[test]
fn a_constraints_rule_changes_in_place() {
    let mut s = plate_and_block();
    assert!(near_z(block_z(&s), (10.0, 30.0)), "mate: {:?}", block_z(&s));
    // Distance 15: the bottom 15 mm above the top, still facing it.
    let r = edit_rule(&mut s, json!({"constraint": "Mate1", "type": "distance", "offset": 15}));
    assert!(clean(&r) && dof_of(&r, &s, "Block") == Some(3), "{r}");
    assert!(near_z(block_z(&s), (25.0, 45.0)), "distance: {:?}", block_z(&s));
    // Flush keeps the 15 mm gap: the bottom turned to face up, 15 mm above the top.
    let r = edit_rule(&mut s, json!({"constraint": "Mate1", "type": "flush"}));
    assert!(clean(&r) && dof_of(&r, &s, "Block") == Some(3), "{r}");
    assert!(near_z(block_z(&s), (5.0, 25.0)), "flush, 15 mm: {:?}", block_z(&s));
    // Flush at 0: the bottom in the top's plane, the block below it.
    edit_rule(&mut s, json!({"constraint": "Mate1", "offset": 0}));
    assert!(near_z(block_z(&s), (-10.0, 10.0)), "flush, 0: {:?}", block_z(&s));
    let j = s.doc.assembly.joints.iter().find(|j| j.name == "Mate1").unwrap();
    use solidcraft_doc::joints::{Constraint, JointKind};
    assert_eq!((j.kind, j.flip, j.constraint), (JointKind::Planar, true, Some(Constraint::Flush)));
    // Saved and reopened, the new rule stays.
    let back = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(back.assembly.joints.iter().find(|j| j.name == "Mate1").and_then(|j| j.constraint), Some(Constraint::Flush));
    // Turned over again without a type: back to facing the top, 0 mm off it.
    edit_rule(&mut s, json!({"constraint": "Mate1", "flip": true}));
    assert!(near_z(block_z(&s), (10.0, 30.0)), "turned over: {:?}", block_z(&s));
}

/// A new gap moves the block straight across it: not turned, not slid.
#[test]
fn an_offset_edit_moves_the_part_only_across_the_gap() {
    let mut s = plate_and_block();
    let corners = [Vec3::new(30.0, 40.0, 50.0), Vec3::new(50.0, 40.0, 50.0), Vec3::new(30.0, 60.0, 70.0)];
    let before = corners.map(|c| place(&s, "Block", c));
    let r = edit_rule(&mut s, json!({"constraint": "Mate1", "offset": 5}));
    assert!(clean(&r), "{r}");
    for (c, was) in corners.into_iter().zip(before) {
        let got = place(&s, "Block", c);
        assert!(near(got, was + Vec3::new(0.0, 0.0, 5.0), 1e-6), "{c:?}: {got:?}, was {was:?}");
    }
}

/// A rule the references don't fit, a plain joint, a missing angle: refused with why, the joint
/// as it was.
#[test]
fn an_edit_that_does_not_fit_is_refused_and_changes_nothing() {
    let mut s = plate_and_block();
    run(
        &mut s,
        "joint.create",
        json!({"type": "parallel", "name": "parallel Top-Bottom", "a": {"occurrence": "Plate", "face": [5, 5, 10]}, "b": {"occurrence": "Block", "face": [31, 41, 10]}}),
    );
    let joints = s.doc.assembly.joints.clone();
    let z = block_z(&s);
    for (p, says) in [
        (json!({"constraint": "Mate1", "type": "insert"}), "insert needs two round edges"),
        (json!({"constraint": "Mate1", "type": "tangent"}), "tangent needs a planar face and a round face"),
        (json!({"constraint": "Mate1", "type": "angle"}), "angle needs `angle`"),
        (json!({"constraint": "Mate1", "type": "weld"}), "`type` must be"),
        (json!({"constraint": "parallel Top-Bottom", "offset": 1}), "was made as a joint"),
        (json!({"constraint": "Nothing"}), "no joint"),
    ] {
        let e = s.execute("assembly.constraint.edit", &p).expect_err(&p.to_string()).to_string();
        assert!(e.contains(says), "{p}: {e}");
        assert_eq!(s.doc.assembly.joints, joints, "{p}");
        assert!(near_z(block_z(&s), z), "{p}");
    }
}

/// Suppressed, the constraint places nothing and the block is free; brought back, it sits on the
/// plate again.
#[test]
fn a_constraint_suppressed_and_brought_back() {
    let mut s = plate_and_block();
    let block = occ(&s, "Block");
    run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": [0, 0, 40]}));
    let r = edit_rule(&mut s, json!({"constraint": "Mate1", "suppressed": true}));
    assert!(s.doc.assembly.joints.iter().all(|j| j.suppressed), "{r}");
    assert_eq!(dof_of(&r, &s, "Block"), Some(6), "{r}");
    let r = edit_rule(&mut s, json!({"constraint": "Mate1", "suppressed": false}));
    assert!(clean(&r) && dof_of(&r, &s, "Block") == Some(3), "{r}");
    assert!(near_z(block_z(&s), (10.0, 30.0)), "back: {:?}", block_z(&s));
}

/// A tangent's gap carries over its radius: changed to 2 mm, then the rule mapped again, the
/// roller's axis stays a radius and 2 mm above the panel.
#[test]
fn a_tangent_keeps_its_gap_through_an_edit() {
    let mut s = panel();
    run(&mut s, "component.create", json!({"name": "Roller"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 600, 50], "axis": [1, 0, 0], "radius": 4, "height": 30, "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    constrain(&mut s, "tangent", json!("Top"), json!({"occurrence": "Roller", "circle": [0, 604, 50]}), json!({}));
    let axis = |s: &Session| place(s, "Roller", Vec3::new(0.0, 600.0, 50.0)).z;
    edit_rule(&mut s, json!({"constraint": "Tangent1", "offset": 2}));
    assert!((axis(&s) - 8.0).abs() < 1e-6, "{}", axis(&s));
    let r = edit_rule(&mut s, json!({"constraint": "Tangent1", "type": "tangent"}));
    assert!(clean(&r), "{r}");
    assert!((axis(&s) - 8.0).abs() < 1e-6, "{}", axis(&s));
}

/// A matched wall starts on the underside of a plate at z = 6, either by its
/// initial placement or by flipping from above. Its radius is 4 and its gap is 1.
fn matched_tangent_on_far_side(flipped: bool) -> (Session, Vec3) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    run(&mut s, "component.create", json!({"name": "Rod"}));
    let z = if flipped { 20.0 } else { -10.0 };
    run(&mut s, "solid.cylinder", json!({"base": [0, 10, z], "axis": [1, 0, 0], "radius": 4, "height": 10, "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let r = run(
        &mut s,
        "joint.create",
        json!({"name": "WallMate", "type": "line_on_plane", "match_tangent_faces": true,
            "a": {"occurrence": "Plate", "face": [10, 10, 6]},
            "b": {"occurrence": "Rod", "face": [5, 14, z]}, "offset": 1, "flip": flipped}),
    );
    assert!(clean(&r), "{r}");
    let local_axis = Vec3::new(5.0, 10.0, z);
    assert_matched_tangent_side(&s, local_axis, 1.0, true);
    (s, local_axis)
}

fn assert_matched_tangent_side(s: &Session, axis: Vec3, expected_z: f64, flip: bool) {
    use solidcraft_doc::joints::{Constraint, JointKind};
    let joint = s.doc.assembly.joints.iter().find(|j| j.name == "WallMate").unwrap();
    assert_eq!((joint.kind, joint.constraint, joint.flip), (JointKind::LineOnPlane, Some(Constraint::Tangent), flip));
    assert!(super::is_model_round_wall_axis(&joint.b.snap));
    let center = place(s, "Rod", axis);
    assert!((center.z - expected_z).abs() < 1e-6, "axis: {center:?}, expected z = {expected_z}");
    let other = place(s, "Rod", Vec3::new(axis.x + 2.0, axis.y, axis.z));
    assert!((other.z - expected_z).abs() < 1e-6, "axis is no longer parallel: {other:?}");
}

/// The wing already has a cylindrical edge joint to the grounded base. A second tangent can
/// meet both side planes by sliding the rod along its first plane, without turning the wing.
#[test]
fn second_matched_tangent_closes_an_edge_hinge_loop_without_moving_the_reference() {
    let mut s = Session::default();
    for (name, corner) in [("Base", [0, 0, 0]), ("Wing", [-40, -40, 0])] {
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 6, "corner": corner}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    run(&mut s, "component.create", json!({"name": "Rod"}));
    run(&mut s, "solid.cylinder", json!({"base": [-7.5, 12, 0], "axis": [0, 0, 1], "radius": 7.5, "height": 10, "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "cylindrical", "name": "Hinge", "flip": true, "values": ["30 deg", "0 mm"],
        "a": {"occurrence": "Base:1", "edge": [0, 0, 3], "z": [0, 0, 1]},
        "b": {"occurrence": "Wing:1", "edge": [0, 0, 3], "z": [0, 0, 1]}}),
    );
    assert!(clean(&r), "{r}");
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "line_on_plane", "name": "FirstTangent", "match_tangent_faces": true,
        "a": {"occurrence": "Base:1", "face": [0, 15, 3]}, "b": {"occurrence": "Rod:1", "circle": [-15, 12, 5]}}),
    );
    assert!(clean(&r), "{r}");
    let frame = |s: &Session| [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z].map(|p| place(s, "Wing", p));
    let before = frame(&s);
    let face = place(&s, "Wing", Vec3::new(-20.0, 0.0, 3.0));
    let wall = place(&s, "Rod", Vec3::new(-15.0, 12.0, 5.0));
    let r = run(
        &mut s,
        "joint.create",
        json!({"type": "line_on_plane", "name": "SecondTangent", "match_tangent_faces": true,
        "a": {"occurrence": "Wing:1", "face": [face.x, face.y, face.z]},
        "b": {"occurrence": "Rod:1", "circle": [wall.x, wall.y, wall.z]}, "offset": 0}),
    );
    assert!(clean(&r), "{r}");
    for (got, want) in frame(&s).into_iter().zip(before) {
        assert!(near(got, want, 1e-8), "the reference moved: {got:?} instead of {want:?}");
    }
    let center = place(&s, "Rod", Vec3::new(-7.5, 12.0, 5.0));
    let expected_y = (7.5 - 7.5 * 0.5) / (3.0_f64.sqrt() / 2.0);
    assert!((center.x + 7.5).abs() < 1e-6 && (center.y - expected_y).abs() < 1e-6, "{center:?}");
    let along = place(&s, "Rod", Vec3::new(-7.5, 12.0, 6.0)) - center;
    assert!(along.cross(Vec3::Z).len() < 1e-6, "{along:?}");
    let wing = occ(&s, "Wing");
    let rod = occ(&s, "Rod");
    assert!(s.doc.occurrences.iter().filter(|o| o.id == wing || o.id == rod).all(|o| !o.grounded));
    assert!(dof_of(&r, &s, "Wing").is_some_and(|dof| dof > 0), "temporary placement hold must not reduce the real freedoms: {r}");
}

#[test]
fn a_matched_tangent_keeps_its_far_side_when_the_wall_is_picked_again() {
    for flipped in [false, true] {
        let (mut s, axis) = matched_tangent_on_far_side(flipped);
        let pick = place(&s, "Rod", Vec3::new(axis.x, axis.y + 4.0, axis.z));
        let r = run(&mut s, "joint.edit", json!({"joint": "WallMate", "b": {"occurrence": "Rod", "face": [pick.x, pick.y, pick.z]}}));
        assert!(clean(&r), "{r}");
        assert_matched_tangent_side(&s, axis, 1.0, true);
    }
}

#[test]
fn a_matched_tangent_keeps_its_far_side_when_the_rule_is_set_again() {
    for flipped in [false, true] {
        let (mut s, axis) = matched_tangent_on_far_side(flipped);
        let r = edit_rule(&mut s, json!({"constraint": "WallMate", "type": "tangent"}));
        assert!(clean(&r), "{r}");
        assert_matched_tangent_side(&s, axis, 1.0, true);
        let r = edit_rule(&mut s, json!({"constraint": "WallMate", "type": "tangent", "flip": true}));
        assert!(clean(&r), "{r}");
        assert_matched_tangent_side(&s, axis, 11.0, false);
    }
}

#[test]
fn a_matched_tangent_keeps_its_current_side_after_changing_to_parallel_and_back() {
    for flipped in [false, true] {
        let (mut s, axis) = matched_tangent_on_far_side(flipped);
        let r = edit_rule(&mut s, json!({"constraint": "WallMate", "type": "parallel"}));
        assert!(clean(&r), "{r}");
        let r = edit_rule(&mut s, json!({"constraint": "WallMate", "type": "tangent"}));
        assert!(clean(&r), "{r}");
        assert_matched_tangent_side(&s, axis, 1.0, true);
    }
}

/// A rule changed to one kept as another kind of joint (a mate is planar, a parallel rule is not)
/// keeps a tag, with the new rule; the same change through joint.edit makes it a plain joint.
#[test]
fn a_rule_change_keeps_the_tag_where_joint_edit_drops_it() {
    use solidcraft_doc::joints::{Constraint, JointKind};
    let mut s = plate_and_block();
    let r = edit_rule(&mut s, json!({"constraint": "Mate1", "type": "parallel"}));
    assert!(clean(&r), "{r}");
    let rule = |s: &Session| s.doc.assembly.joints.iter().find(|j| j.name == "Mate1").map(|j| (j.kind, j.constraint));
    assert_eq!(rule(&s), Some((JointKind::Parallel, Some(Constraint::Parallel))));
    // Started where its parts are: the block didn't move.
    assert!(near_z(block_z(&s), (10.0, 30.0)), "{:?}", block_z(&s));
    run(&mut s, "joint.edit", json!({"joint": "Mate1", "type": "planar"}));
    assert_eq!(rule(&s), Some((JointKind::Planar, None)));
}

/// Joint-only lateral parameters must not move the references kept by an assembly constraint.
#[test]
fn assembly_constraints_keep_their_reference_axes_when_given_lateral_offsets() {
    for kind in ["concentric", "insert", "point_on_axis"] {
        let mut s = Session::default();
        for (name, base, height) in [("Shaft", [0, 0, 0], 20), ("Collar", [50, 10, 30], 10)] {
            run(&mut s, "component.activate", json!({"component":"root"}));
            run(&mut s, "component.create", json!({"name":name}));
            run(&mut s, "solid.cylinder", json!({"base":base,"axis":[0,0,1],"radius":5,"height":height}));
        }
        let shaft = occ(&s, "Shaft");
        run(&mut s, "occurrence.ground", json!({"occurrence":shaft,"grounded":true}));
        let a = json!({"occurrence":"Shaft","circle":[5,0,20]});
        let b = if kind == "point_on_axis" {
            json!({"occurrence":"Collar","point":[50,10,30]})
        } else {
            json!({"occurrence":"Collar","circle":[55,10,30]})
        };
        // Default parameter checking is off. Unknown keys must keep their previous inert meaning.
        let reply = constrain(&mut s, kind, a, b, json!({"name":"Seat","offset_x":12,"offset_y":-8}));
        assert!(clean(&reply), "{reply}");
        assert_eq!(s.doc.assembly.joints[0].offset_xy, [0.0; 2]);
        let z = if kind == "insert" { 20.0 } else { 30.0 };
        assert!(near(place(&s, "Collar", Vec3::new(50.0, 10.0, 30.0)), Vec3::new(0.0, 0.0, z), 1e-6));
        let before = s.doc.to_json();
        let joint_type = serde_json::to_value(s.doc.assembly.joints[0].kind).unwrap();
        run(&mut s, "joint.edit", json!({"joint":"Seat","type":joint_type,"offset_x":0,"offset_y":0}));
        assert_eq!(s.doc.to_json(), before, "unchanged dialog fields preserve the constraint");
        for key in ["offset_x", "offset_y"] {
            let mut edit = json!({"joint":"Seat","name":"Wrong"});
            edit[key] = json!(1);
            assert!(s.execute("joint.edit", &edit).is_err());
            assert_eq!(s.doc.to_json(), before, "a refused lateral edit is atomic");
        }
        run(&mut s, "joint.edit", json!({"joint":"Seat","type":"rigid","offset_x":2,"offset_y":3}));
        assert_eq!(s.doc.assembly.joints[0].constraint, None);
        assert_eq!(s.doc.assembly.joints[0].offset_xy, [2.0, 3.0]);
    }
}

/// Many fasteners carrying `concentric` + `flush` across two plates form a merged loop group
/// larger than `MAX_LOOP_VALUES` (64). Adding `flush` to a `concentric` fastener must reduce its
/// DOF (never fall back to `dof = 6`), both on fixed plates and on moving plates.
#[test]
fn concentric_and_flush_on_fasteners_in_large_loop_group_do_not_jump_to_six_dof() {
    for fixed_plate_a in [true, false] {
        let mut s = Session::default();
        for (name, z) in [("Base", 0.0), ("PlateA", 10.0), ("PlateB", 20.0)] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10, "corner": [0, 0, z]}));
            if name == "Base" {
                run(&mut s, "solid.hole", json!({"position": [50, 30, 10], "diameter": 10}));
            } else if name == "PlateA" {
                run(&mut s, "solid.hole", json!({"position": [50, 30, 20], "diameter": 6}));
            }
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        let base = occ(&s, "Base");
        run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));

        if fixed_plate_a {
            constrain(
                &mut s,
                "mate",
                json!({"occurrence": "Base", "face": [10, 10, 10]}),
                json!({"occurrence": "PlateA", "face": [10, 10, 10]}),
                json!({"name": "PlateAMate"}),
            );
            constrain(
                &mut s,
                "flush",
                json!({"occurrence": "Base", "face": [50, 0, 5]}),
                json!({"occurrence": "PlateA", "face": [50, 0, 15]}),
                json!({"name": "PlateAFront"}),
            );
            constrain(
                &mut s,
                "flush",
                json!({"occurrence": "Base", "face": [0, 30, 5]}),
                json!({"occurrence": "PlateA", "face": [0, 30, 15]}),
                json!({"name": "PlateALeft"}),
            );
        } else {
            // PlateA floats on Base's XY plane (3 DOF: tx, ty, rz). With only a concentric
            // joint (2 DOF) on an open branch, tree DOF sums parent + cylindrical (3 + 2 = 5);
            // closing the loop with a flush to PlateB resolves the exact loop DOF (3).
            constrain(
                &mut s,
                "mate",
                json!({"occurrence": "Base", "face": [10, 10, 10]}),
                json!({"occurrence": "PlateA", "face": [10, 10, 10]}),
                json!({"name": "PlateAMate"}),
            );
        }

        // Lock PlateB onto PlateA (3 planar constraints = 9 values).
        constrain(
            &mut s,
            "mate",
            json!({"occurrence": "PlateA", "face": [10, 10, 20]}),
            json!({"occurrence": "PlateB", "face": [10, 10, 20]}),
            json!({"name": "PlateBMate"}),
        );
        constrain(
            &mut s,
            "flush",
            json!({"occurrence": "PlateA", "face": [50, 0, 15]}),
            json!({"occurrence": "PlateB", "face": [50, 0, 25]}),
            json!({"name": "PlateBFront"}),
        );
        constrain(
            &mut s,
            "flush",
            json!({"occurrence": "PlateA", "face": [0, 30, 15]}),
            json!({"occurrence": "PlateB", "face": [0, 30, 25]}),
            json!({"name": "PlateBLeft"}),
        );

        // 15 fasteners * (2 concentric + 3 flush = 5 values) + 9 = 84 values > MAX_LOOP_VALUES (64).
        for k in 1..=15 {
            let name = format!("Fastener{k}");
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.cylinder", json!({"base": [50, 30, 10], "axis": [0, 0, 1], "radius": 3, "height": 20}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            constrain(
                &mut s,
                "concentric",
                json!({"occurrence": "PlateA", "circle": [53, 30, 20]}),
                json!({"occurrence": name, "circle": [53, 30, 30]}),
                json!({"name": format!("Concentric{name}")}),
            );
            constrain(
                &mut s,
                "flush",
                json!({"occurrence": "PlateB", "face": [10, 10, 30]}),
                json!({"occurrence": name, "face": [50, 30, 30]}),
                json!({"name": format!("Flush{name}")}),
            );
        }

        let want_plate = if fixed_plate_a { 0 } else { 3 };
        let want_both = if fixed_plate_a { 1 } else { 3 };
        // Open-chain tree DOF sums parent + cylindrical (0+2=2 when fixed, 3+2=5 when planar).
        let want_concentric_only = if fixed_plate_a { 2 } else { 5 };

        let list = run(&mut s, "joint.list", json!({}));
        assert!(clean(&list), "fixed={fixed_plate_a}: {list}");
        assert_eq!(dof_of(&list, &s, "PlateA"), Some(want_plate), "fixed={fixed_plate_a}: {list}");
        assert_eq!(dof_of(&list, &s, "PlateB"), Some(want_plate), "fixed={fixed_plate_a}: {list}");
        assert_eq!(dof_of(&list, &s, "Fastener15"), Some(want_both), "fixed={fixed_plate_a}: {list}");

        // Delete Flush on Fastener15: open-chain DOF increases to concentric-only (`2` or `5`).
        run(&mut s, "joint.delete", json!({"joint": "FlushFastener15"}));
        let list = run(&mut s, "joint.list", json!({}));
        assert!(clean(&list), "fixed={fixed_plate_a}: {list}");
        assert_eq!(dof_of(&list, &s, "Fastener15"), Some(want_concentric_only), "fixed={fixed_plate_a}: {list}");

        // Re-add Flush on Fastener15: DOF must drop back (`1` or `3`), never jump to `6`.
        let added = constrain(
            &mut s,
            "flush",
            json!({"occurrence": "PlateB", "face": [10, 10, 30]}),
            json!({"occurrence": "Fastener15", "face": [50, 30, 30]}),
            json!({"name": "FlushFastener15"}),
        );
        assert!(clean(&added), "fixed={fixed_plate_a}: {added}");
        let list = run(&mut s, "joint.list", json!({}));
        assert_eq!(dof_of(&list, &s, "Fastener15"), Some(want_both), "fixed={fixed_plate_a}: {list}");
    }
}

/// Concentric (and Insert) between a round hole on one component and a 180° semicircular slot /
/// keyhole end on another (#30846): through slot, blind-slot floor rim (flat face normal opposite
/// cylinder end axis), stepped / counterbored slot rim (two coaxial half-cylinders meeting at the
/// step), filleted outer rim (across a coaxial torus bevel), small slot on a large plate, and an
/// exact circular arc edge on a non-cylindrical (torus) face.
#[test]
fn concentric_accepts_semicircular_slot_arc_and_half_cylinder() {
    let pegboard_and_slot = |blind: bool, stepped: bool, filleted: bool, plate_size: f64, r_slot: f64| {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Pegboard"}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [0, 0, 20]}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 30, 19], "axis": [0, 0, 1], "radius": 4, "height": 7, "operation": "cut"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let peg = occ(&s, "Pegboard");
        run(&mut s, "occurrence.ground", json!({"occurrence": peg, "grounded": true}));

        run(&mut s, "component.create", json!({"name": "Lower"}));
        let h = 10.0;
        run(&mut s, "solid.box", json!({"length": plate_size, "width": plate_size, "height": h, "corner": [50, 20, 0], "body_name": "Lower"}));
        let cx = 50.0 + plate_size * 0.5;
        let cy = 20.0 + plate_size * 0.5;

        if stepped {
            // Outer wider recessed slot cut first from z=10 down to z=6 (depth 4).
            run(&mut s, "sketch.create", json!({"plane": {"face": [51, 21, h]}}));
            run(&mut s, "sketch.slot.center_to_center", json!({"p0": [cx, cy - 10.0], "p1": [cx, cy], "width": (r_slot + 2.5) * 2.0}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 4, "direction": "negative", "operation": "cut"}));
            // Inner narrower through slot cut second from z=6 down to z=0.
            run(&mut s, "sketch.create", json!({"plane": {"face": [cx, cy - 5.0, 6]}}));
            run(&mut s, "sketch.slot.center_to_center", json!({"p0": [cx, cy - 10.0], "p1": [cx, cy], "width": r_slot * 2.0}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 7, "direction": "negative", "operation": "cut"}));
        } else {
            run(&mut s, "sketch.create", json!({"plane": {"face": [51, 21, h]}}));
            run(&mut s, "sketch.slot.center_to_center", json!({"p0": [cx, cy - 10.0], "p1": [cx, cy], "width": r_slot * 2.0}));
            run(&mut s, "sketch.finish", json!({}));
            let depth = if blind { 4.0 } else { h + 1.0 };
            run(&mut s, "solid.extrude", json!({"distance": depth, "direction": "negative", "operation": "cut"}));
            if filleted {
                run(&mut s, "solid.fillet", json!({"edges": [[cx, cy + r_slot, h]], "radius": 1.0, "body": "Lower"}));
            }
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        (s, cx, cy)
    };

    let peg_hole = json!({"occurrence": "Pegboard", "circle": [30, 30, 25], "z": [0, 0, 1]});
    for (label, blind, stepped, filleted, plate_size, r_slot, pick_offset, z_dir) in [
        ("through_top_rim", false, false, false, 60.0, 4.0, [0.0, 0.0, 10.0], Some([0.0, 0.0, 1.0])),
        ("through_bottom_rim", false, false, false, 60.0, 4.0, [0.0, 0.0, 0.0], Some([0.0, 0.0, -1.0])),
        ("through_wall", false, false, false, 60.0, 4.0, [0.0, 4.0, 5.0], None),
        ("blind_floor_rim", true, false, false, 60.0, 4.0, [0.0, 0.0, 6.0], Some([0.0, 0.0, 1.0])),
        ("stepped_step_rim", false, true, false, 60.0, 4.0, [0.0, 0.0, 6.0], Some([0.0, 0.0, 1.0])),
        ("filleted_outer_rim", false, false, true, 60.0, 4.0, [0.0, 0.0, 10.0], Some([0.0, 0.0, 1.0])),
        ("small_slot_large_plate", false, false, false, 400.0, 1.5, [0.0, 0.0, 10.0], Some([0.0, 0.0, 1.0])),
    ] {
        let (mut s, cx, cy) = pegboard_and_slot(blind, stepped, filleted, plate_size, r_slot);
        let p = [cx + pick_offset[0], cy + pick_offset[1], pick_offset[2]];
        let pick = match z_dir {
            Some(z) => json!({"occurrence": "Lower", "circle": p, "z": z}),
            None => json!({"occurrence": "Lower", "circle": p}),
        };
        let r = constrain(&mut s, "concentric", peg_hole.clone(), pick.clone(), json!({}));
        assert!(clean(&r), "{label}: {r}");
        assert_eq!(dof_of(&r, &s, "Lower"), Some(2), "{label}: {r}");
        // The slot arc centre aligns to the pegboard hole axis (30, 30), and Lower stays upright.
        let moved_bot = place(&s, "Lower", Vec3::new(cx, cy, 0.0));
        let moved_top = place(&s, "Lower", Vec3::new(cx, cy, 10.0));
        assert!((moved_bot.x - 30.0).abs() < 1e-5 && (moved_bot.y - 30.0).abs() < 1e-5, "{label}: {moved_bot:?}");
        assert!((moved_top.x - 30.0).abs() < 1e-5 && (moved_top.y - 30.0).abs() < 1e-5, "{label}: {moved_top:?}");
        assert!(moved_top.z > moved_bot.z + 9.9, "{label}: Lower must stay upright: {moved_bot:?} -> {moved_top:?}");
        let j = s.doc.assembly.joints.first().unwrap();
        assert!(
            matches!(&j.b.snap, solidcraft_doc::joints::Snap::CircleCenter { face: Some(_), end: Some(_), .. }),
            "{label}: expected persistent CircleCenter with face and end, got {:?}",
            j.b.snap
        );

        // Insert also accepts the same 180° slot arc pick and seats the rim at z = 25.
        let (mut s_ins, cx, cy) = pegboard_and_slot(blind, stepped, filleted, plate_size, r_slot);
        let r_ins = constrain(&mut s_ins, "insert", peg_hole.clone(), pick, json!({}));
        assert!(clean(&r_ins), "{label} insert: {r_ins}");
        assert_eq!(dof_of(&r_ins, &s_ins, "Lower"), Some(1), "{label} insert: {r_ins}");
        let seated = place(&s_ins, "Lower", Vec3::new(cx, cy, if z_dir.is_some() { pick_offset[2] } else { 10.0 }));
        if z_dir.is_some() {
            assert!(near(seated, Vec3::new(30.0, 30.0, 25.0), 1e-5), "{label} insert: {seated:?}");
        }
    }

    // A planar face paired with a slot arc is still refused by Concentric.
    let (mut s, cx, cy) = pegboard_and_slot(true, false, false, 60.0, 4.0);
    let e = s
        .execute(
            "assembly.constraint.create",
            &json!({
                "type": "concentric",
                "a": {"occurrence": "Pegboard", "face": [5, 5, 25]},
                "b": {"occurrence": "Lower", "circle": [cx, cy, 6], "z": [0, 0, 1]},
            }),
        )
        .expect_err("planar face must still be refused")
        .to_string();
    assert!(e.contains("two round faces"), "{e}");
    assert!(s.doc.assembly.joints.is_empty());

    // Exact circular arc edge on a standalone torus (no adjacent cylinder/cone): Concentric keeps
    // a persistent exact-edge Axis origin instead of degrading to a static Point, preserves explicit
    // `x`, and Insert accepts it while still rejecting datum axes.
    let make_ring_assembly = || {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Pegboard"}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 5, "corner": [0, 0, 20]}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 30, 19], "axis": [0, 0, 1], "radius": 4, "height": 7, "operation": "cut"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let peg = occ(&s, "Pegboard");
        run(&mut s, "occurrence.ground", json!({"occurrence": peg, "grounded": true}));
        run(&mut s, "component.create", json!({"name": "Ring"}));
        run(&mut s, "solid.torus", json!({"center": [80, 50, 0], "axis": [0, 0, 1], "major": 10, "minor": 3, "operation": "new"}));
        // Cut the torus in half at z = 0 so it has an exact circular edge on the plane z = 0
        // bounded only by the torus and the planar cut face (no cylinder or cone).
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [60, 30, -10], "operation": "cut"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        s
    };

    let mut s = make_ring_assembly();
    let r = constrain(
        &mut s,
        "concentric",
        peg_hole.clone(),
        json!({"occurrence": "Ring", "circle": [80, 50, 0], "z": [0, 0, -1], "x": [0, 1, 0]}),
        json!({}),
    );
    assert!(clean(&r), "torus circular edge: {r}");
    assert_eq!(dof_of(&r, &s, "Ring"), Some(2), "{r}");
    let moved = place(&s, "Ring", Vec3::new(80.0, 50.0, 0.0));
    assert!((moved.x - 30.0).abs() < 1e-5 && (moved.y - 30.0).abs() < 1e-5, "torus axis aligned: {moved:?}");
    assert!(matches!(s.doc.assembly.joints[0].b.snap, solidcraft_doc::joints::Snap::Axis { .. }), "{:?}", s.doc.assembly.joints[0].b.snap);
    let b_frame = solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &s.doc.assembly.joints[0].b).unwrap();
    let bx = Vec3::new(b_frame[0][0], b_frame[0][1], b_frame[0][2]);
    assert!(bx.x.abs() < 1e-6 && (bx.y - 1.0).abs() < 1e-6 && bx.z.abs() < 1e-6, "explicit x kept: {bx:?}");

    // Insert accepts the standalone circular edge (carrying its rim centre), and still rejects a datum axis.
    let mut s = make_ring_assembly();
    let r = constrain(&mut s, "insert", peg_hole.clone(), json!({"occurrence": "Ring", "circle": [80, 50, 0], "z": [0, 0, -1]}), json!({}));
    assert!(clean(&r), "insert on torus circular edge: {r}");
    assert_eq!(dof_of(&r, &s, "Ring"), Some(1), "{r}");
    let moved = place(&s, "Ring", Vec3::new(80.0, 50.0, 0.0));
    assert!((moved.x - 30.0).abs() < 1e-5 && (moved.y - 30.0).abs() < 1e-5 && (moved.z - 25.0).abs() < 1e-5, "insert seated: {moved:?}");
    let e = s
        .execute("assembly.constraint.create", &json!({"type": "insert", "a": peg_hole, "b": {"occurrence": "Ring", "axis": "Z"}}))
        .expect_err("datum axis must still be refused by Insert")
        .to_string();
    assert!(e.contains("two round edges"), "{e}");

    // Combine placement rejects a rim-derived edge axis on a third body while allowing one on the
    // tool/target or a body-independent datum axis.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Target"}));
    run(&mut s, "solid.cylinder", json!({"base": [15, 15, -1], "axis": [0, 0, 1], "radius": 4, "height": 12, "operation": "cut"}));
    run(&mut s, "solid.torus", json!({"center": [60, 15, 0], "axis": [0, 0, 1], "major": 6, "minor": 2, "operation": "new", "body_name": "Tool"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [50, 5, -5], "operation": "cut"}));
    run(&mut s, "solid.torus", json!({"center": [120, 15, 0], "axis": [0, 0, 1], "major": 6, "minor": 2, "operation": "new", "body_name": "Third"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [110, 5, -5], "operation": "cut"}));
    let third_err = s
        .execute(
            "solid.combine",
            &json!({
                "target": "Target",
                "tools": ["Tool"],
                "operation": "join",
                "placement": [{
                    "type": "concentric",
                    "target": {"circle": [15, 15, 10], "z": [0, 0, 1]},
                    "tool": {"circle": [120, 15, 0], "z": [0, 0, -1]},
                }],
            }),
        )
        .expect_err("third body edge axis must be rejected")
        .to_string();
    assert!(third_err.contains("Third") && third_err.contains("not on the tool body"), "{third_err}");
    let ok_datum = s.execute(
        "solid.combine",
        &json!({
            "target": "Target",
            "tools": ["Tool"],
            "operation": "join",
            "placement": [{
                "type": "concentric",
                "target": {"axis": "Z"},
                "tool": {"circle": [60, 15, 0], "z": [0, 0, -1]},
            }],
        }),
    );
    assert!(ok_datum.is_ok(), "datum axis + tool edge axis should succeed: {ok_datum:?}");

    // Stored non-identity body offset: circular edge fallback still maps into component coordinates.
    let mut s = make_ring_assembly();
    let ring_comp = s.doc.components.iter().find(|c| c.name == "Ring").unwrap().id;
    let ring_body = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == ring_comp).unwrap().name.clone();
    let shift = solidcraft_doc::rigid(Vec3::new(20.0, -10.0, 5.0), Vec3::ZERO, Vec3::Z, 0.0);
    s.doc_mut().body_offsets.insert(ring_body, shift);
    s.refresh();
    let r = constrain(&mut s, "concentric", peg_hole, json!({"occurrence": "Ring", "circle": [100, 40, 5], "z": [0, 0, -1]}), json!({}));
    assert!(clean(&r), "offset torus circular edge: {r}");
    let moved = place(&s, "Ring", Vec3::new(100.0, 40.0, 5.0));
    assert!((moved.x - 30.0).abs() < 1e-5 && (moved.y - 30.0).abs() < 1e-5, "offset torus aligned: {moved:?}");
}

/// A block made at the plate's own origin, so the two components' datums start on each other.
fn plate_and_block_at_one_origin() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [50, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let plate = occ(&s, "Plate");
    run(&mut s, "occurrence.ground", json!({"occurrence": plate, "grounded": true}));
    s
}

/// An axis given by a point on an edge, in the part's own coordinates, is the edge of that part,
/// also where an edge of another part runs through the same coordinates: the plate's long edge has
/// its middle where the block's upright edge has its own.
#[test]
fn an_axis_from_an_edge_is_found_on_its_own_part() {
    let mut s = plate_and_block_at_one_origin();
    let block = occ(&s, "Block");
    run(&mut s, "occurrence.move", json!({"occurrence": block, "translate": [200, 0, 0], "capture": true}));
    let upright = json!({"occurrence": "Block", "axis": {"type": "geo", "geo": {"type": "edge", "at": [50, 0, 10]}}});
    let r = constrain(&mut s, "parallel", json!({"occurrence": "Plate", "axis": "Z"}), upright, json!({}));
    assert!(clean(&r), "{r}");
    let up = place(&s, "Block", Vec3::Z) - place(&s, "Block", Vec3::ZERO);
    assert!(up.z.abs() > 1.0 - 1e-9, "the block's upright edge stays upright: {up:?}");
}

/// A rule that fixes no facing keeps the way the part faces between two datums (an axis or a plane
/// on each side) too, whether the block stands upright or upside down, and `flip` turns it over.
#[test]
fn a_rule_between_two_datums_turns_the_part_over_only_when_flipped() {
    let on = |component: &str, datum: &Value| {
        let mut side = datum.clone();
        side["occurrence"] = json!(component);
        side
    };
    let (axis, plane) = (json!({"axis": "Z"}), json!({"plane": "XY"}));
    for (kind, a, b, extra) in [
        ("concentric", &axis, &axis, json!({})),
        ("parallel", &axis, &axis, json!({})),
        ("parallel", &plane, &plane, json!({})),
        ("parallel", &plane, &axis, json!({})),
        ("distance", &plane, &plane, json!({"offset": 5})),
    ] {
        for (upside_down, flip) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut s = plate_and_block_at_one_origin();
            if upside_down {
                let block = occ(&s, "Block");
                run(&mut s, "occurrence.move", json!({"occurrence": block, "axis": [1, 0, 0], "angle": "180 deg", "capture": true}));
            }
            let mut extra = extra.clone();
            extra["flip"] = json!(flip);
            let r = constrain(&mut s, kind, on("Plate", a), on("Block", b), extra);
            assert!(clean(&r), "{r}");
            let up = place(&s, "Block", Vec3::Z) - place(&s, "Block", Vec3::ZERO);
            let want = if upside_down == flip { Vec3::Z } else { -Vec3::Z };
            assert!(near(up, want, 1e-9), "{kind} {a} {b}, upside down {upside_down}, flip {flip}: {up:?}");
        }
    }
}
