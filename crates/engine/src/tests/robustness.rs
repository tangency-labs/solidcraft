//! Cases found by the robustness runs (`solidcraft-cli fuzz`, docs/robustness.md), cut down to
//! the steps that matter, and a fixed set of seeds that must keep running clean.

use cad_geom::det::DetMath;
#[cfg(feature = "solidcore")]
use cad_values::Vec3;
#[cfg(feature = "solidcore")]
use solidcraft_geom::{MeshGeom, Vec3Geom};
use std::f64::consts::PI;

use serde_json::Value;
use solidcraft_derive::json;

use super::run;
use crate::Session;
use crate::fuzz;

/// Run a script; every command must succeed and every body be a sound solid.
fn script(steps: Value) -> Session {
    let mut s = Session::default();
    for st in steps.as_array().into_iter().flatten() {
        let (c, p) = (st["command"].as_str().unwrap_or(""), &st["params"]);
        if let Err(e) = s.execute(c, p) {
            panic!("{c} {p}: {e}");
        }
    }
    for b in &s.model.state().bodies {
        let bad = b.body.validity();
        assert!(bad.is_empty(), "{}: {bad:?}", b.name);
    }
    s
}

/// Shell of a notched plate closed by a shallow arc, opening a notch wall: the arc's cylinder
/// meets the plates at an angle, so its corners need more than one linear step to move.
#[test]
fn shell_with_a_shallow_arc_side() {
    script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [37.5, 0], [37.5, 37.5], [22.5, 37.5], [22.5, 20.0], [12.5, 20.0], [12.5, 37.5], [0, 37.5]]}},
        {"command": "sketch.arc.three_point", "params": {"end": [0, 0], "start": [0, 37.5], "through": [-5.0, 18.75]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 7.5}},
        {"command": "solid.shell", "params": {"faces": [[12.5, 28.75, 3.75]], "thickness": 2.0}}
    ]));
}

/// A cut whose end only touches the plate's arc side (#897, robustness seed 14): the end lies
/// tangent to the arc at its apex, the direct boolean fails, and the last-resort nudge used to
/// push the end into the arc, leaving a sliver of it a tenth of a millimetre wide that a shell
/// then couldn't offset. The touching cut must make the same part as a cut 0.1 clear of the
/// apex (x = −10.1 .. 7.4 instead of −10 .. 7.5), less the hole's last 0.1 mm: the arc (centre
/// (0, 10), r 10) reaches x = −10 only at y = 10, so both cuts open the same patch of it, and
/// the slice x = 7.4 .. 7.5 of the r 5 hole lies wholly inside the plate. The touching cut has
/// π 5² 0.1 less volume and 2π 5 0.1 more area (the longer hole wall; the floor disc is the
/// same); a sliver left on the arc adds about a square millimetre of faces.
#[test]
fn cut_whose_end_touches_an_arc_side_leaves_no_sliver() {
    let plate = |x: f64| {
        script(json!([
            {"command": "sketch.create", "params": {"plane": "XY"}},
            {"command": "sketch.line", "params": {"points": [[0, 0], [42.5, 0], [42.5, 20.0], [0, 20.0]]}},
            {"command": "sketch.arc.three_point", "params": {"end": [0, 0], "start": [0, 20.0], "through": [-10.0, 10.0]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"distance": 27.5}},
            {"command": "solid.cylinder", "params": {"axis": [1.0, 0.0, 0.0], "base": [x, 12.5, 12.5], "height": 17.5, "operation": "cut", "radius": 5.0}}
        ]))
    };
    let (touching, clear) = (plate(-10.0), plate(-10.1));
    let area = |s: &Session| s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.area).unwrap_or(0.0)).sum::<f64>();
    let dv = total_volume(&clear) - total_volume(&touching);
    assert!((dv - PI * 25.0 * 0.1).abs() < 1e-4, "volume: clear − touching = {dv}, not π 5² 0.1");
    let da = area(&touching) - area(&clear);
    assert!((da - 2.0 * PI * 5.0 * 0.1).abs() < 1e-4, "area: touching − clear = {da}, not 2π 5 0.1: a sliver where the cut's end touches the arc");
    assert_eq!(touching.model.state().bodies.len(), 1);
}

/// Robustness seed 14 (#897) as the generator made it: the touching cut above, then a shell
/// opening the plate's top face (y = 20). Every step builds and the body is a sound solid.
#[test]
fn shell_after_a_cut_whose_end_touches_an_arc_side() {
    script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [42.5, 0], [42.5, 20.0], [0, 20.0]]}},
        {"command": "sketch.arc.three_point", "params": {"end": [0, 0], "start": [0, 20.0], "through": [-10.0, 10.0]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 27.5}},
        {"command": "solid.cylinder", "params": {"axis": [1.0, 0.0, 0.0], "base": [-10.000000000000002, 12.5, 12.5], "height": 17.5, "operation": "cut", "radius": 5.0}},
        {"command": "solid.shell", "params": {"faces": [[21.25, 19.999999999999993, 13.749999999999998]], "thickness": 2.0}}
    ]));
}

/// #827: a hinge barrel joined to a laptop lid through its mounting leaf. The barrel's top lies
/// tangent to the lid's underside where the leaf ends, so the direct boolean fails, and the
/// last-resort nudge pushed the barrel into the lid and failed too; the nudge the other way
/// parts them and the join builds. The barrel adds three quarters of a cylinder (the quarter
/// inside the leaf was there already).
#[test]
fn hinge_barrel_joins_a_filleted_lid() {
    let all = json!([
        {"command": "solid.box", "params": {"length": 320, "width": 220, "height": 6, "corner": [-160, 4, 21], "body_name": "Lid Housing"}},
        {"command": "solid.fillet", "params": {"body": "Lid Housing", "edges": [[-160, 4, 24], [160, 4, 24], [-160, 224, 24], [160, 224, 24]], "radius": 5}},
        {"command": "solid.fillet", "params": {"body": "Lid Housing", "edges": [[0, 4, 27], [0, 224, 27], [-160, 114, 27], [160, 114, 27]], "radius": 1}},
        {"command": "solid.box", "params": {"length": 296, "width": 190, "height": 1.1, "corner": [-148, 17, 20.9], "operation": "cut", "targets": ["Lid Housing"]}},
        {"command": "solid.box", "params": {"length": 14, "width": 10, "height": 6, "corner": [-123.5, 214, 16], "operation": "join", "targets": ["Lid Housing"]}},
        {"command": "solid.cylinder", "params": {"radius": 5, "height": 14, "axis": "X", "base": [-123.5, 224, 16], "operation": "join", "targets": ["Lid Housing"]}}
    ]);
    let steps = all.as_array().unwrap();
    let before = total_volume(&script(Value::Array(steps[..5].to_vec())));
    let s = script(all.clone());
    assert_eq!(s.model.state().bodies.len(), 1);
    let added = total_volume(&s) - before;
    let want = 0.75 * PI * 5.0 * 5.0 * 14.0;
    assert!((added - want).abs() < want * 1e-3, "the barrel added {added} mm³, not {want}");
}

#[cfg(feature = "solidcore")]
/// #871: the fillet from the report (its feature as saved) on a plate with a block on top and
/// a window through both. Radius 1 on the window's edges and on the block's sides overlaps in
/// the 1.26 mm wall between them; the result had openings in its end faces and was accepted.
/// It is refused now, and the part is left as it was.
#[test]
fn fillet_that_would_open_the_surface_is_refused() {
    let (a, b) = (12.74437365538526, 22.69275963366936);
    let mut s = script(json!([
        {"command": "solid.box", "params": {"length": 14, "width": 21.5, "height": 10, "corner": [9.5, 8, 0]}},
        {"command": "solid.box", "params": {"length": 14, "width": b - a, "height": 10, "corner": [9.5, a, 10], "operation": "join", "targets": ["Body1"]}},
        {"command": "solid.box", "params": {"length": 14, "width": 5.2, "height": 7.1, "corner": [9.5, 14, 7], "operation": "cut", "targets": ["Body1"]}}
    ]));
    let feature = json!({
        "type": "fillet",
        "edges": [
            [23.5, 12.74437365538526, 15.0], [23.5, 10.37218682769263, 10.0], [23.5, 8.0, 5.0], [23.5, 18.75, 0.0],
            [23.5, 29.5, 5.0], [23.5, 26.09637981683468, 10.0], [23.5, 22.69275963366936, 15.0], [23.5, 17.71856664452731, 20.0],
            [23.5, 16.6, 7.0], [23.5, 14.0, 10.55], [23.5, 16.6, 14.100000000000001], [23.5, 19.200000000000003, 10.55],
            [9.5, 17.71856664452731, 20.0], [9.5, 22.69275963366936, 15.0], [9.5, 26.09637981683468, 10.0], [9.5, 29.5, 5.0],
            [9.5, 18.75, 0.0], [9.5, 8.0, 5.0], [9.5, 10.37218682769263, 10.0], [9.5, 12.74437365538526, 15.0],
            [9.5, 19.200000000000003, 10.55], [9.5, 16.6, 14.100000000000001], [9.5, 14.0, 10.55], [9.5, 16.6, 7.0]
        ],
        "radius": "1"
    });
    let before = total_volume(&s);
    let result = s.execute("solid.fillet", &json!({"edges": feature["edges"], "radius": feature["radius"]}));
    assert!(result.is_err(), "a fillet with openings in the model was accepted");
    assert!((total_volume(&s) - before).abs() < 1e-9);
    for body in &s.model.state().bodies {
        assert!(body.body.validity().is_empty() && body.body.crossed_face_loops().unwrap() == 0);
    }
    // At half the radius the rounds fit.
    run(&mut s, "solid.fillet", json!({"edges": feature["edges"], "radius": "0.5"}));
    for body in &s.model.state().bodies {
        assert!(body.body.validity().is_empty() && body.body.crossed_face_loops().unwrap() == 0);
    }
}

/// Shell of a body in two pieces (a cylinder joined clear of a ring): each piece is shelled.
#[test]
fn shell_of_a_body_in_two_pieces() {
    script(json!([
        {"command": "sketch.create", "params": {"plane": "XZ"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [2.5, 0], "p1": [22.5, 17.5]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.revolve", "params": {"angle": "360 deg", "axis": "Z"}},
        {"command": "solid.cylinder", "params": {"axis": [0.0, 1.0, 0.0], "base": [-22.5, 22.5, 0.0], "height": 30.0, "operation": "join", "radius": 10.0}},
        {"command": "solid.shell", "params": {"faces": [[-22.5, 22.5, 0.0]], "thickness": 2.0}}
    ]));
}

/// A shell thicker than half the step under a notch: a 30 x 35 x 7.5 plate notched 22.5 x 5
/// down to 2.5 at its back, shelled 1.5 open at the back face. The 2.5 mm step under the notch
/// is thinner than two walls, so the offsets of its top and bottom cross; that step stays
/// solid. The cavity is the plate's walls' box `27 x 33.5 x 4.5` less the notch grown by the
/// wall (x below 24, y past 28.5): every point under the notch is within 1.25 of its top or
/// bottom, so none of it is cavity.
#[test]
fn shell_thicker_than_half_a_step_keeps_the_step_solid() {
    let mut s = Session::default();
    for (c, p) in [
        ("solid.box", json!({"height": 7.5, "length": 30.0, "width": 35.0})),
        ("solid.box", json!({"corner": [0.0, 30.0, 2.5], "height": 22.5, "length": 22.5, "operation": "cut", "width": 20.0})),
    ] {
        s.execute(c, &p).unwrap();
    }
    s.execute("solid.shell", &json!({"faces": [[18.75, 35.0, 2.5]], "thickness": 1.5})).unwrap();
    let body = 30.0 * 35.0 * 7.5 - 22.5 * 5.0 * 5.0;
    let cavity = 4.5 * (27.0 * 33.5 - 22.5 * 6.5);
    assert!((total_volume(&s) - (body - cavity)).abs() < 1e-6, "{}", total_volume(&s));
    let bodies = &s.model.state().bodies;
    assert_eq!(bodies.len(), 1);
    let v = solidcraft_kernel::validity(&bodies[0].body);
    assert!(v.ok() && matches!(v.smlib, Some(solidcraft_kernel::SmlibCheck::Valid)), "{v:?}");
}

/// `shell-in-line-slots-refused-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): an 80 x 60 x 40 plate with two slots 10 wide (x 35..45) through it along y, at
/// z 8..14 and 20..26, shelled open at x = 0. Its wall was changed from 2 mm to 3.5 mm, more
/// than half the 6 mm bridge, which 0.69.0 refused: the saved plate is the slotted block,
/// 80·60·40 - 2·10·60·6 = 184800. Opened, that is shown, the rebuild says the shell builds now
/// and shows the plate shelled, and Undo shows it as saved. The grown slots (z 4.5..17.5 and
/// 16.5..29.5) overlap, one post 17 x 53 from z 4.5 to 29.5 across the cavity 76.5 x 53 x 33, so
/// the cavity is 53 (76.5·33 - 17·25) = 111273.5 and the plate 73526.5.
#[test]
fn shell_of_in_line_slots_refused_by_0_69_0_builds_on_open() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-in-line-slots-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let slotted = 184800.0;
    assert!((total_volume(&s) - slotted).abs() < 1e-6, "shown as 0.69.0 saved it: {}", total_volume(&s));
    let said = s.settle_recheck(true).join(" ");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Plate");
    assert!((total_volume(&s) - slotted).abs() < 1e-6, "kept as saved: {}", total_volume(&s));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((total_volume(&s) - 73526.5).abs() < 1e-6, "{}", total_volume(&s));
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// The steps of a 60 x 60 x 20 plate with a dome on top: a loft from a half disc of radius `r`
/// to a point `h` over the middle of its straight side, its `tip` smooth ("tangent") or pointed.
fn domed_plate(r: f64, h: f64, smooth: bool) -> Session {
    domed_plate_after(r, h, smooth, None)
}

/// [`domed_plate`], with the step `then` between the plate and the dome.
fn domed_plate_after(r: f64, h: f64, smooth: bool, then: Option<Value>) -> Session {
    let tip = if smooth { json!({"sketch": "S2", "point": "p0", "tip": "tangent"}) } else { json!({"sketch": "S2", "point": "p0"}) };
    let mut steps = json!([
        {"command": "solid.box", "params": {"length": 60, "width": 60, "height": 20, "corner": [-30, -30, -20], "name": "A", "body_name": "A"}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S1"}},
        {"command": "sketch.line", "params": {"points": [[-r, 0], [r, 0]]}},
        {"command": "sketch.arc.three_point", "params": {"start": [r, 0], "through": [0, r], "end": [-r, 0]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, h], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S2"}},
        {"command": "sketch.point", "params": {"point": [0, 0], "id": "p0"}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.loft", "params": {"sections": [{"sketch": "S1"}, tip], "operation": "join", "targets": ["A"]}}
    ]);
    if let Some(step) = then {
        steps.as_array_mut().unwrap().insert(1, step);
    }
    script(steps)
}

/// What the shell says of the wall under a dome of radius `r`, `h` high, its tip a point over the
/// middle of the straight side (half a cone): that it is thicker than the 3 asked, at a point
/// where it is exactly that thick. Checked against the cone: a point (x, y, -3) under it is the
/// nearest of these from the outside: the slope, (3 + h (1 - ρ/r)) / √(1 + (h/r)²) with ρ its
/// distance from the axis; the straight side's foot, √(y² + 9); the round rim, √((r - ρ)² + 9).
fn says_the_wall_under_the_dome(warning: Option<&str>, r: f64, h: f64) {
    let said = warning.unwrap_or_else(|| panic!("radius {r}, {h} high: nothing said"));
    let (_, rest) = said.split_once("the wall under face ").unwrap_or_else(|| panic!("{said}"));
    let (thick, rest) = rest.split_once(" is ").and_then(|(_, r)| r.split_once(" mm thick at (")).unwrap_or_else(|| panic!("{said}"));
    let (at, rest) = rest.split_once(')').unwrap_or_else(|| panic!("{said}"));
    assert!(rest.starts_with(", not 3 mm: that face cannot be moved in by 3 mm"), "{said}");
    let thick: f64 = thick.parse().unwrap();
    let at: Vec<f64> = at.split(", ").map(|v| v.parse().unwrap()).collect();
    let (x, y, z) = (at[0], at[1], at[2]);
    assert!((z + 3.0).abs() < 1e-9 && y > 0.0, "{said}");
    let from_axis = x.det_hypot(y);
    let slope = (3.0 + h * (1.0 - from_axis / r)) / (h / r).det_hypot(1.0);
    let real = slope.min(y.det_hypot(3.0)).min((r - from_axis).det_hypot(3.0));
    assert!((thick - real).abs() < 0.02 && thick > 3.01, "{said}: it is {real} thick there");
}

/// #36479: a dome on a plate stays solid in a shell of 3 with nothing said only where its
/// footprint is no wider than two walls. The widest circle in a half disc of radius `r` has
/// radius `r / 2`: at 5.5 that is 2.75, so the dome holds no cavity and the hollow is the plate's
/// own, 54 x 54 x 14. At 8 it is 4 and at 20 it is 10: that hollow leaves the wall under the dome
/// thicker than 3. With a smooth tip, whose offset is not certified, 0.69.0 refused the shell,
/// and so does this one, at the dome's face. With a pointed tip 0.69.0 built it, so it still
/// builds, the same hollow, and says where the wall is thicker and by how much. What the refusal
/// advises works: the plate shelled first and the dome added after give that hollow too.
#[test]
fn a_shell_leaves_a_wide_dome_solid_only_where_0_69_0_did_and_says_so() {
    for smooth in [true, false] {
        for (r, h, wide) in [(2.5, 5.5, false), (5.5, 5.5, false), (8.0, 5.5, true), (20.0, 5.5, true), (20.0, 1.0, true)] {
            let mut s = domed_plate(r, h, smooth);
            let before = total_volume(&s);
            let shell = json!({"faces": [], "thickness": 3, "body": "A"});
            let made = s.execute("solid.shell", &shell);
            let case = format!("radius {r}, {h} high, smooth {smooth}");
            if wide && smooth {
                let said = made.map(|v| v.to_string()).expect_err(&case).to_string();
                assert!(said.contains("could not be moved in by 3 mm") && said.contains("add that shape after the Shell"), "{case}: {said}");
                assert!(!said.contains("proved"), "{case}, in plain words: {said}");
                let body = s.model.state().bodies[0].body.clone();
                // the dome's faces: its flat side, from just outside it, and its round one, from
                // the tip's height over its middle
                let sides = [crate::Vec3::new(0.0, -0.1, h / 2.0), crate::Vec3::new(0.0, r / 2.0, h)].map(|p| body.nearest_face(p).unwrap().1);
                assert!(sides[0] != sides[1], "{case}: {sides:?}");
                assert!(
                    sides.iter().any(|f| said.contains(&format!("face {f} could not be moved in"))),
                    "{case}, the dome is faces {sides:?}: {said}"
                );
                let after = domed_plate_after(r, h, smooth, Some(json!({"command": "solid.shell", "params": shell})));
                let hollow = before - total_volume(&after);
                assert!((hollow - 54.0 * 54.0 * 14.0).abs() < 1e-6, "{case}, the dome after the shell: a hollow of {hollow}");
                continue;
            }
            assert!(made.is_ok(), "{case}: {made:?}");
            let hollow = before - total_volume(&s);
            assert!((hollow - 54.0 * 54.0 * 14.0).abs() < 1e-6, "{case}: a hollow of {hollow}");
            let warning = s.model.results.last().and_then(|r| r.warning.as_deref());
            if wide {
                says_the_wall_under_the_dome(warning, r, h);
            } else {
                assert_eq!(warning, None, "{case}");
            }
        }
    }
}

/// The same of a sealed hollow with the shape of that plate, in a 100 x 100 x 80 block with an edge
/// rounded 15 beside its opened top, its walls 3 outward (#42675). The hollow takes a wall too, 3
/// into it: a space of 54 x 54 x 14 is left, and its dome, radius 20 and 5.5 high, is full. That wall
/// is thicker than 3 and is said, as without the opening. The hollow's wall touches no other: two bodies.
///
/// Volume: the hollow, 60 x 60 x 20 and half a cone, less that space; and the block's walls, the block
/// grown less the block. Grown, it is 106 long and its section 106 x 83, with 3 x 18 more over the
/// round and the corner outside a round of 18 less, `(1 - π/4) 18²`.
#[test]
fn a_domed_hollow_beside_an_opened_face_says_where_its_wall_is_thicker() {
    let mut s = domed_plate(20.0, 5.5, false);
    let corner = |r: f64| (1.0 - PI / 4.0) * r * r;
    run(&mut s, "solid.box", json!({"corner": [-50, -50, -40], "length": 100, "width": 100, "height": 80, "body_name": "P"}));
    run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[0, -50, 40]], "radius": 15}));
    run(&mut s, "solid.combine", json!({"target": "P", "tools": ["A"], "operation": "cut"}));
    run(&mut s, "solid.shell", json!({"body": "P", "faces": [[0, 10, 40]], "thickness": 3, "direction": "outside"}));
    assert_eq!(s.model.state().bodies.len(), 2);
    let hollow = 60.0 * 60.0 * 20.0 + PI * 20.0 * 20.0 * 5.5 / 6.0;
    let walls = 106.0 * (106.0 * 83.0 + 3.0 * 18.0 - corner(18.0)) - 100.0 * (100.0 * 80.0 - corner(15.0));
    let (got, want) = (total_volume(&s), walls + hollow - 54.0 * 54.0 * 14.0);
    assert!((got - want).abs() < 1e-6 * want, "{got}, not {want}");
    says_the_wall_under_the_dome(s.model.results.last().and_then(|r| r.warning.as_deref()), 20.0, 5.5);
}

/// `shell-low-dome-pointed-0.69.0.sc`, saved by SolidCraft 0.69.0: that plate with the pointed
/// dome of radius 20, 5.5 high, shelled 3. 0.69.0 left the dome solid and said nothing
/// (32327.917 mm³). The design opens as saved, rebuilds to the same part, and says where the
/// wall is thicker. So it does after a later edit, the plate made 4 thicker: the outside grows
/// by 60 x 60 x 4 and the hollow by 54 x 54 x 4.
#[test]
fn a_shell_saved_by_0_69_0_with_a_wide_dome_left_solid_rebuilds_the_same_and_through_an_edit() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-low-dome-pointed-0.69.0.sc");
    let saved = 32327.91730631626;
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((total_volume(&s) - saved).abs() < 1e-6, "as saved: {}", total_volume(&s));
    let check = |s: &Session, volume: f64, when: &str| {
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{when}: {errors:?}");
        assert!((total_volume(s) - volume).abs() < 1e-6, "{when}: {}", total_volume(s));
        let warnings: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.as_deref()).collect();
        assert_eq!(warnings.len(), 1, "{when}: {warnings:?}");
        says_the_wall_under_the_dome(warnings.first().copied(), 20.0, 5.5);
    };
    s.settle_recheck(true);
    check(&s, saved, "rebuilt");
    let plate = json!({"length": 60, "width": 60, "height": 24, "corner": [-30, -30, -24], "name": "A", "body_name": "A"});
    run(&mut s, "timeline.redefine", json!({"feature": "A", "command": "solid.box", "params": plate}));
    check(&s, saved + 60.0 * 60.0 * 4.0 - 54.0 * 54.0 * 4.0, "edited");
}

/// `shell-slot-floor-past-round-0.69.0.sc`, saved by SolidCraft 0.69.0: a 60 x 40 x 12 tray with
/// corners of radius 8 and its bottom loop rounded 3.5, a slot 15 wide cut 8 into the front down
/// to z = 5.5, shelled 2.008 with the top open. The inside of the slot's floor is at z = 3.492,
/// 0.008 below the axis of the inside round, so it crosses that round 2.1e-5 from the round's
/// tangent line (#35124). Opened, the rebuild is taken with nothing said and keeps the volume
/// 0.69.0 saved.
///
/// The volume in closed form, for a tray `l x w x h` with corners `c` and its bottom loop rounded
/// `b`: `l w h - (4 - π) c² h - (1 - π/4) b² (2 (l - 2c) + 2 (w - 2c)) - π b² ((2 - π/2) c -
/// (5/3 - π/2) b)`. The walls are the outside less its slot, minus the inside (every size inset by
/// the wall) less the slot grown by the wall; the inside round has already taken the sliver of
/// that slot under its axis, `A` in section. That is 8439.0382894519 mm³.
#[test]
fn a_shell_saved_by_0_69_0_with_a_slot_floor_just_past_the_inside_round_rebuilds_the_same() {
    let tray = |l: f64, w: f64, h: f64, c: f64, b: f64| {
        let straight = 2.0 * (l - 2.0 * c) + 2.0 * (w - 2.0 * c);
        l * w * h - (4.0 - PI) * c * c * h - (1.0 - PI / 4.0) * b * b * straight - PI * b * b * ((2.0 - PI / 2.0) * c - (5.0 / 3.0 - PI / 2.0) * b)
    };
    let (t, floor) = (2.008_f64, 5.5_f64);
    let (b, down) = (3.5 - t, 3.5 - (floor - t));
    let sliver = b * down - 0.5 * (down * (b * b - down * down).sqrt() + b * b * (down / b).det_asin());
    let outside = tray(60.0, 40.0, 12.0, 8.0, 3.5) - 15.0 * 8.0 * (12.0 - floor);
    let slot = (15.0 + 2.0 * t) * (8.0 * (12.0 - (floor - t)) - sliver);
    let want = outside - (tray(60.0 - 2.0 * t, 40.0 - 2.0 * t, 12.0 - t, 8.0 - t, b) - slot);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-slot-floor-past-round-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = total_volume(&s);
    assert!((saved - want).abs() < 1e-6, "as 0.69.0 saved it: {saved}, in closed form {want}");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "the same shape: nothing to say: {said:?}");
    assert!(s.undo.is_empty(), "nothing kept as saved, nothing to undo");
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "every feature builds: {errors:?}");
    let rebuilt = total_volume(&s);
    assert!((rebuilt - want).abs() < 1e-6, "rebuilt: {rebuilt}, in closed form {want}");
    let bad = s.model.state().bodies[0].body.validity();
    assert!(bad.is_empty(), "{bad:?}");
}

/// A shell thicker than a small chamfer can survive (#17130, robustness seeds 12 and 324): a
/// 0.5 chamfer between two faces at a right angle is 0.5 √2 wide, its inset narrows by
/// 2 t tan 22.5° and closes at t = 0.854. At a wall of 2 it has no inset, so the cavity is
/// the unchamfered part's and the outside keeps the chamfer, a prism of 0.5² / 2 by its length.
///
/// First part: 37.5 x 37.5 x 7.5 with a 10 x 17.5 slot, the top edge of the slot's wall
/// x = 22.5 chamfered, open at the bottom. Body (37.5² - 10 17.5) 7.5 - 0.125 17.5; cavity
/// the profile inset by 2, 33.5² - 14 17.5, times 5.5.
///
/// Second part: 20 x 40 x 15 with a 7.5 x 20 slot, the top edge of the slot's wall x = 5
/// chamfered, open at the side x = 20. Body (20 40 - 7.5 20) 15 - 0.125 20; cavity
/// (18 36 - 11.5 20) 11.
#[test]
fn shell_thicker_than_a_chamfer_drops_the_chamfer_from_its_cavity() {
    let first = script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [37.5, 0], [37.5, 37.5], [22.5, 37.5], [22.5, 20], [12.5, 20], [12.5, 37.5], [0, 37.5], [0, 0]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 7.5}},
        {"command": "solid.chamfer", "params": {"distance": 0.5, "edges": [[22.5, 28.75, 7.5]]}},
        {"command": "solid.shell", "params": {"faces": [[17.0, 17.5, 0]], "thickness": 2}}
    ]));
    let want = (37.5 * 37.5 - 10.0 * 17.5) * 7.5 - 0.125 * 17.5 - (33.5 * 33.5 - 14.0 * 17.5) * 5.5;
    assert!((total_volume(&first) - want).abs() < 1e-6, "{} {want}", total_volume(&first));

    let second = script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [20, 0], [20, 40], [12.5, 40], [12.5, 20], [5, 20], [5, 40], [0, 40], [0, 0]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 15}},
        {"command": "solid.chamfer", "params": {"distance": 0.5, "edges": [[5, 30, 15]]}},
        {"command": "solid.shell", "params": {"faces": [[20, 20, 7.5]], "thickness": 2}}
    ]));
    let want = (20.0 * 40.0 - 7.5 * 20.0) * 15.0 - 0.125 * 20.0 - (18.0 * 36.0 - 11.5 * 20.0) * 11.0;
    assert!((total_volume(&second) - want).abs() < 1e-6, "{} {want}", total_volume(&second));
}

fn total_volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(0.0)).sum()
}

/// Volume of a box L×W×H with its vertical edges rounded (R) and its bottom loop filleted
/// (ρ ≤ R): the straight runs lose (1 − π/4)ρ² each, the corners a quarter turn of that
/// (Pappus, about the corner's axis).
fn rounded_box(l: f64, w: f64, h: f64, r: f64, rho: f64) -> f64 {
    use std::f64::consts::PI;
    let a = (1.0 - PI / 4.0) * rho * rho;
    let xbar = rho * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    l * w * h - (4.0 - PI) * r * r * h - a * (2.0 * (l - 2.0 * r) + 2.0 * (w - 2.0 * r)) - 2.0 * PI * (r - xbar) * a
}

/// Box, fillets, shell: a 60×40×30 box with its vertical edges rounded r5 and its bottom loop
/// r3, shelled 2 mm with the top open. The bottom round runs round the corners as spindle tori
/// (the tube wider than its circle), which the offset now takes.
#[test]
fn shell_of_a_filleted_box() {
    let s = script(json!([
        {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 30}},
        {"command": "solid.fillet", "params": {"edges": [[0, 0, 15], [60, 0, 15], [60, 40, 15], [0, 40, 15]], "radius": 5}},
        {"command": "solid.fillet", "params": {"edges": [[30, 0, 0], [60, 20, 0], [30, 40, 0], [0, 20, 0]], "radius": 3}},
        {"command": "solid.shell", "params": {"faces": [[30, 20, 30]], "thickness": 2}}
    ]));
    let want = rounded_box(60.0, 40.0, 30.0, 5.0, 3.0) - rounded_box(56.0, 36.0, 28.0, 3.0, 1.0);
    let v = total_volume(&s);
    assert!((v - want).abs() < 1e-4 * want, "{v} vs {want}");
}

/// The first tutorial part: a 60×40×15 plate with its top front edge and front right edge
/// rounded r2, shelled with the top open. At 2 mm the rounds' inner sides collapse to sharp
/// edges (the intended behaviour); at 1.5 mm the top's round, tangent to the open top, keeps its
/// tangency (every face moves in, the opening is swept out through the top).
#[test]
fn shell_of_the_tutorial_plate() {
    let base = json!([
        {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 15}},
        {"command": "solid.fillet", "params": {"edges": [[30, 0, 15], [60, 0, 7]], "radius": 2}}
    ]);
    let s0 = script(base.clone());
    let body = total_volume(&s0);
    // 2 mm: the cavity is a sharp 56 × 36 box from z = 2 up through the top.
    let mut steps = base.as_array().cloned().unwrap_or_default();
    steps.push(json!({"command": "solid.shell", "params": {"faces": [[30, 20, 15]], "thickness": 2}}));
    let v = total_volume(&script(Value::Array(steps)));
    let want = body - 56.0 * 36.0 * 13.0;
    assert!((v - want).abs() < 1e-4 * want, "{v} vs {want}");
    // 1.5 mm: a 57 × 37 × 12 cavity with r0.5 rounds, opened by its top face (57 × 36.5)
    // swept up through the top (estimated: the rounds' mitre is left out, hence 1e-3).
    let mut steps = base.as_array().cloned().unwrap_or_default();
    steps.push(json!({"command": "solid.shell", "params": {"faces": [[30, 20, 15]], "thickness": 1.5}}));
    let v = total_volume(&script(Value::Array(steps)));
    let a = (1.0 - std::f64::consts::PI / 4.0) * 0.25;
    let want = body - (57.0 * 37.0 * 12.0 - a * (57.0 + 12.0)) - 57.0 * 36.5 * 1.5;
    assert!((v - want).abs() < 1e-3 * want, "{v} vs {want}");
}

/// Shell after a drilled hole (its tip a cone): the cone moves like the other faces.
#[test]
fn shell_after_a_drilled_hole() {
    for open in [[30.0, 0.0, 7.5], [10.0, 10.0, 15.0]] {
        script(json!([
            {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 15}},
            {"command": "solid.hole", "params": {"position": [30, 20, 15], "diameter": 5, "depth": 8, "type": "drilled"}},
            {"command": "solid.shell", "params": {"faces": [open], "thickness": 2}}
        ]));
    }
}

/// Rounding a box's edges one at a time: an edge running into an earlier round (of the same
/// radius or another) takes off about what each round alone would (the corner where they meet
/// is small). The upright runs on tangentially into the first round's end arc, and that into
/// the top right edge: its tangent chain, which the default (`tangent_chain`) rounds too, taking
/// off about what a round of that edge (38 long, past the first round) would as well.
#[test]
fn fillet_into_an_earlier_round() {
    let box_ = json!({"command": "solid.box", "params": {"length": 60, "width": 40, "height": 15}});
    let lost = |r: f64, len: f64| (1.0 - PI / 4.0) * r * r * len;
    for r2 in [2.0, 3.0] {
        let s = script(json!([
            box_,
            {"command": "solid.fillet", "params": {"edges": [[30, 0, 15]], "radius": 2, "tangent_chain": false}},
            {"command": "solid.fillet", "params": {"edges": [[60, 0, 7]], "radius": r2, "tangent_chain": false}}
        ]));
        let want = 36000.0 - lost(2.0, 60.0) - lost(r2, 15.0);
        let v = total_volume(&s);
        assert!((v - want).abs() < 2.0, "r2 {r2}: {v} vs {want}");
    }
    let s = script(json!([
        box_,
        {"command": "solid.fillet", "params": {"edges": [[30, 0, 15]], "radius": 2}},
        {"command": "solid.fillet", "params": {"edges": [[60, 0, 7]], "radius": 2}}
    ]));
    let want = 36000.0 - lost(2.0, 60.0) - lost(2.0, 15.0) - lost(2.0, 38.0);
    let v = total_volume(&s);
    assert!((v - want).abs() < 2.0, "the upright's tangent chain: {v} vs {want}");
}

/// Fixed seeds run without a panic and leave valid bodies (seed 16: a partial face contact,
/// fused), and the original seed 5 edge contact is kept as two bodies without distortion. What a
/// seed's steps come to is not compared with what the builds that chose the seeds made (truck's):
/// the kernel's reference is the ladder (`tests/kernel-cases/ladder`).
#[test]
fn fixed_seeds_run_clean() {
    // A panic, a body that is not valid or a step that moved the volume the wrong way; a step the
    // kernel refuses is not one.
    let clean = |r: &fuzz::Run| !matches!(r.outcome.kind.as_str(), "panic" | "invalid" | "volume");
    for seed in FIXED_SEEDS {
        if *seed == 5 {
            // Seed 5 originally joined these boxes along only an edge. Accepting it once required
            // silently shifting the tool; since 94ee28d5c ("a join keeps solids that only touch as
            // separate bodies") the join keeps the new box a body of its own and says why, as
            // `join_touching_along_an_edge_keeps_a_separate_body` asserts in tests.rs.
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 25, "width": 15, "height": 10}));
            let r = run(
                &mut s,
                "solid.box",
                json!({
                    "corner": [25, 2.5, 10], "length": 17.5, "width": 17.5,
                    "height": 20, "operation": "join"
                }),
            );
            assert_eq!(r["notice"]["contact"], "along_edge", "{r}");
            // 25 x 15 x 10 and 17.5 x 17.5 x 20, unmoved and sharing no volume.
            assert!((total_volume(&s) - (3750.0 + 6125.0)).abs() < 1e-6, "{}", total_volume(&s));
            assert_eq!(s.model.state().bodies.len(), 2);
            for b in &s.model.state().bodies {
                assert!(b.body.validity().is_empty(), "{}: {:?}", b.name, b.body.validity());
            }
            continue;
        }
        if *seed == 16 {
            // Seed 16 patterns a short cylinder around a block: one copy's end lies on a side of
            // the block with half of it past the block's bottom edge (#674). The end and the side
            // are split along each other's outline and the half disc they share goes: the block,
            // half of the first cylinder (the other half is inside the block) and three whole ones.
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 25.0, "width": 47.5, "height": 37.5}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"axis": [1.0, 0.0, 0.0], "base": [0.0, 7.5, 0.0], "height": 2.5, "operation": "join", "radius": 5.0}),
            );
            run(&mut s, "solid.pattern.circular", json!({"axis": "Z", "count": 4, "features": ["Cylinder1"]}));
            // (Within the measured round sides' mesh error, about 0.03 mm³ a cylinder.)
            let want = 25.0 * 47.5 * 37.5 + 3.5 * PI * 25.0 * 2.5;
            assert!((total_volume(&s) - want).abs() < 0.2, "{} vs {want}", total_volume(&s));
            assert!(s.model.state().bodies.iter().all(|b| b.body.validity().is_empty()));
            let r = fuzz::run(*seed, 8);
            assert!(clean(&r), "seed {seed}: {:?}\n{}", r.outcome, r.script());
            continue;
        }
        let r = fuzz::run(*seed, 8);
        assert!(clean(&r), "seed {seed}: {:?}\n{}", r.outcome, r.script());
    }
}

const FIXED_SEEDS: &[u64] = &[3, 5, 11, 16, 21, 29, 33, 35];

/// #29713: a hollow cylinder (R20 × 60, closed 2.4 mm wall) with a square notch in its top rim
/// exactly as deep as the wall, so the notch's flat side touches the hollow along a line. A small
/// round or chamfer on an outer rim takes a few mm³ off; it came back with the hollow added, at
/// 128888 mm³, more than the solid cylinder holds, and no error.
#[test]
fn a_rim_blend_beside_a_notch_touching_the_hollow_keeps_the_hollow() {
    let base = json!([
        {"command": "solid.cylinder", "params": {"radius": 20, "height": 60, "base": [0, 0, 0], "body_name": "Part"}},
        {"command": "solid.shell", "params": {"faces": [], "thickness": 2.4, "body": "Part"}},
        {"command": "solid.box", "params": {"length": 4.8, "width": 4.8, "height": 20, "corner": [-2.4, 17.6, 40], "operation": "cut", "targets": ["Part"]}}
    ]);
    let v0 = total_volume(&script(base.clone()));
    // the notch reaches the hollow along a line only: the wall alone, less the notch's bite
    assert!((21_000.0..22_000.0).contains(&v0), "{v0}");
    // A 0.28 round on a rim of radius 20 removes (1 - π/4)·0.28²·2π·20 ≈ 2.1 mm³ at most; a
    // 0.28 chamfer there 0.28²/2·2π·20 ≈ 4.9 mm³.
    for (command, params, most) in [
        ("solid.fillet", json!({"edges": [[0, -20, 60]], "radius": 0.28}), 2.2),
        ("solid.chamfer", json!({"edges": [[0, -20, 0]], "distance": 0.28}), 5.0),
    ] {
        let mut steps = base.as_array().cloned().unwrap_or_default();
        steps.push(json!({"command": command, "params": params}));
        let v = total_volume(&script(Value::Array(steps)));
        assert!(v < v0 && v > v0 - most, "{command}: {v} from {v0}");
    }
}

/// A lip, a groove and an outside lip on the rim of a rounded, shelled enclosure (#29: the
/// lip's walls continue the shell's walls, which a boolean join couldn't do).
#[test]
fn lip_on_a_rounded_shelled_rim() {
    use std::f64::consts::PI;
    let base = json!([
        {"command": "solid.box", "params": {"corner": [-40, -30, 0], "length": 80, "width": 60, "height": 30}},
        {"command": "solid.fillet", "params": {"edges": [[40, 30, 15], [-40, 30, 15], [-40, -30, 15], [40, -30, 15]], "radius": 6}},
        {"command": "solid.shell", "params": {"faces": [[0, 0, 30]], "thickness": 2}}
    ]);
    let v0 = total_volume(&script(base.clone()));
    let ar = |w: f64, h: f64, r: f64| w * h - (4.0 - PI) * r * r;
    let inside = ar(78.0, 58.0, 5.0) - ar(76.0, 56.0, 4.0);
    for (extra, want) in [
        (json!({}), v0 + inside * 1.5),
        (json!({"side": "outside"}), v0 + (ar(80.0, 60.0, 6.0) - ar(78.0, 58.0, 5.0)) * 1.5),
        // (The groove's band comes from the rim's meshed outline: within its sag.)
        (json!({"type": "groove"}), v0 - inside * 1.5),
    ] {
        let mut p = json!({"face": [0, 29, 30], "width": 1, "height": 1.5});
        if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        let mut steps = base.as_array().cloned().unwrap_or_default();
        steps.push(json!({"command": "plastic.lip", "params": p}));
        let v = total_volume(&script(Value::Array(steps)));
        assert!((v - want).abs() < 1e-3 * want, "{extra}: {v} vs {want}");
    }
}

/// The #851 part: a wall of radius 21 meets the front face square and runs out tangent into the
/// back face, in a knife edge at (62⅙, 0). Its two blends below are checked against the volumes
/// of the swept corner (the wall's angle integrated over the section), through the display plan.
fn knife_edge_part() -> Session {
    script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [41.5, -21]}},
        {"command": "sketch.dimension", "params": {"entities": ["l2"], "text_at": [36.5, -8.5], "value": "21 mm"}},
        {"command": "sketch.line", "params": {"infer": true, "points": ["p2", [61.5, -21]]}},
        {"command": "sketch.dimension", "params": {"entities": ["l5"], "text_at": [54.5, -26.5], "value": "21"}},
        {"command": "sketch.circle.center", "params": {"center": "l5.end", "radius": 21}},
        {"command": "sketch.line", "params": {"infer": true, "points": ["p3", [62.166666666666664, 0]]}},
        {"command": "sketch.constraint.tangent", "params": {"a": "c1", "b": "l6"}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"direction": "positive", "distance": "10 mm", "operation": "new", "profiles": [0, 1], "sketch": 1}}
    ]))
}

#[cfg(feature = "solidcore")]
/// The volume of the session's bodies through the display plan.
fn planned_volume(s: &Session) -> f64 {
    s.model
        .state()
        .bodies
        .iter()
        .map(|b| {
            solidcraft_kernel::evaluate::plan_mesh(&b.body.mesh_plan(&solidcraft_kernel::MeshTolerance::chord(2e-4)).unwrap())
                .unwrap()
                .measure()
                .volume
        })
        .sum()
}

#[cfg(feature = "solidcore")]
/// #851: the arc's top edge runs out tangent to the back face at the knife edge's top. The blend
/// is cut by that face along a curve that touches the wall's contact at the tip.
#[test]
fn blend_an_arc_edge_that_runs_out_tangent_to_a_face() {
    let arc = json!([[47.3174, -6.1508, 10]]);
    for (command, params, removed) in
        [("solid.fillet", json!({"edges": arc, "radius": 2}), 25.506), ("solid.chamfer", json!({"edges": arc, "distance": 2}), 58.077)]
    {
        let mut s = knife_edge_part();
        let before = planned_volume(&s);
        s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"));
        let after = planned_volume(&s);
        assert!((before - after - removed).abs() < 0.05, "{command}: removed {}, expected {removed}", before - after);
        for b in &s.model.state().bodies {
            assert!(b.body.validity().is_empty(), "{command}: {:?}", b.body.validity());
        }
    }
}

/// A block 10 high from x = -12 to 22 and y = -16 to 16, with a slot 20 wide in its side x = -12 and half
/// a round boss of radius 10 standing in it at x = 0. The slot's walls y = 10 and y = -10 run out tangent
/// to the boss, in two knife edges of air at (0, 10) and (0, -10).
fn block_with_a_boss_between_walls() -> Session {
    script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[-12, 10], [0, 10]]}},
        {"command": "sketch.arc.three_point", "params": {"start": [0, 10], "through": [-10, 0], "end": [0, -10]}},
        {"command": "sketch.line", "params": {"points": [[0, -10], [-12, -10], [-12, -16], [22, -16], [22, 16], [-12, 16], [-12, 10]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 10, "operation": "new", "body_name": "A"}}
    ]))
}

/// The volume of [`block_with_a_boss_between_walls`].
const BOSS_BETWEEN_WALLS: f64 = 10.0 * (34.0 * 32.0 - 12.0 * 20.0 + 50.0 * PI);

/// The section a round of radius `r` takes off a square edge.
fn off_a_square_edge(r: f64) -> f64 {
    (1.0 - PI / 4.0) * r * r
}

/// Edges that end at a knife edge of air, which is not blended itself, round as if it were not there: the
/// top and the bottom edge of a wall lose the round's section along their 12 mm. The boss's top edge
/// loses it swept half a turn about the boss's axis (Pappus): the section's centroid lies
/// `r (5/6 - pi/4) / (1 - pi/4)` in from the edge.
#[test]
fn edges_that_end_at_a_knife_edge_of_air_round() {
    let wall = |r: f64| 12.0 * off_a_square_edge(r);
    let r = 0.5;
    let boss = PI * (10.0 * off_a_square_edge(r) - (5.0 / 6.0 - PI / 4.0) * r * r * r);
    let edges = [
        ([-6, 10, 10], r, wall(r)),
        ([-6, 10, 0], r, wall(r)),
        ([-10, 0, 10], r, boss),
        ([-6, 10, 10], 0.2, wall(0.2)),
        ([-6, 10, 10], 2.0, wall(2.0)),
    ];
    for (edge, r, removed) in edges {
        let mut s = block_with_a_boss_between_walls();
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": r}));
        let (got, want) = (total_volume(&s), BOSS_BETWEEN_WALLS - removed);
        assert!((got - want).abs() < 1e-5, "{edge:?} at {r}: {got} against {want}");
        assert!(s.model.state().bodies.iter().all(|b| b.body.validity().is_empty()), "{edge:?} at {r}");
    }
}

/// The first round of [`edges_that_end_at_a_knife_edge_of_air_round`], saved by 0.69.0, opens as saved
/// and rebuilds the same.
#[test]
fn a_round_that_ends_at_a_knife_edge_of_air_saved_by_0_69_0_rebuilds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/round-ending-at-an-air-knife-edge-0.69.0.sc");
    let want = BOSS_BETWEEN_WALLS - 12.0 * off_a_square_edge(0.5);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((total_volume(&s) - want).abs() < 1e-5, "as saved: {} against {want}", total_volume(&s));
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "the same shape: nothing to say: {said:?}");
    run(&mut s, "timeline.compute_all", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((total_volume(&s) - want).abs() < 1e-5, "rebuilt: {} against {want}", total_volume(&s));
}

/// Seed 20 cuts a patterned cylinder's holes through a filleted plate. The lenient retry of a
/// face's parameter boundary (#970) searched the whole cylinder for a point and found it across
/// the seam, half a turn away; the face was divided wrongly and the cut failed. Such a boundary
/// is refused now, and the cut builds as before #970.
#[test]
fn a_boundary_found_across_a_seam_is_not_used() {
    let r = fuzz::run(20, 8);
    assert_eq!(r.outcome.kind, "ok", "seed 20: {:?}\n{}", r.outcome, r.script());
    assert!(r.steps.iter().any(|s| s.kind == "circular pattern"), "the pattern must build, not be skipped as unsupported: {:?}", r.unsupported);
}

/// A chamfer on a concave edge fills the corner, so it adds material, as a fillet there does. The
/// fuzzer expected every chamfer to shrink the body and reported these as a wrong volume (about
/// 1 % of the designs of a 6,000-seed run; seed 7100465: a box, a shell, a chamfer of an inside
/// edge). On a shelled 20 mm box, a 1 mm chamfer of an inside bottom edge adds its 16 mm long
/// half-square prism, and one of an outside bottom edge takes 20 mm of it away.
#[test]
fn chamfer_of_a_concave_edge_adds_material() {
    let shelled = || {
        vec![
            json!({"command": "solid.box", "params": {"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20}}),
            json!({"command": "solid.shell", "params": {"faces": [[10, 10, 20]], "thickness": 2}}),
        ]
    };
    let base = total_volume(&script(Value::Array(shelled())));
    let chamfered = |edge: [f64; 3]| {
        let mut steps = shelled();
        steps.push(json!({"command": "solid.chamfer", "params": {"edges": [edge], "distance": 1}}));
        total_volume(&script(Value::Array(steps)))
    };
    let inside = chamfered([10.0, 2.0, 2.0]);
    let outside = chamfered([10.0, 0.0, 0.0]);
    assert!((inside - (base + 16.0 * 0.5)).abs() < 1e-6, "inside edge: {base} -> {inside}");
    assert!((outside - (base - 20.0 * 0.5)).abs() < 1e-6, "outside edge: {base} -> {outside}");
    let r = fuzz::run(7100465, 8);
    assert!(r.outcome.kind != "volume", "seed 7100465: {:?}\n{}", r.outcome, r.script());
}

/// The volume of the ball of radius `ball` about (50, 0, 0) cut out of the solid torus of radii 50
/// and `tube` about the z axis (`tube` < `ball`). At a point of the tube's disc at distance `t`
/// from its centre and angle `th`, which is ρ = 50 + t cos th from the axis, the ball takes the
/// angle 2 arccos(1 + (t² − ball²) / (2 · 50 · ρ)) about the axis. Simpson's rule over t and the
/// trapezoid rule over th (periodic) give it to about 1e-12 of itself.
fn lens_volume(tube: f64, ball: f64) -> f64 {
    const MAJOR: f64 = 50.0;
    let (n, m) = (2000_u32, 256_u32);
    let h = tube / f64::from(n);
    let mut total = 0.0;
    for i in 0..=n {
        let t = f64::from(i) * h;
        let weight = if i == 0 || i == n {
            1.0
        } else if i % 2 == 1 {
            4.0
        } else {
            2.0
        };
        let ring: f64 = (0..m)
            .map(|j| {
                let rho = MAJOR + t * (std::f64::consts::TAU * f64::from(j) / f64::from(m)).det_cos();
                rho * 2.0 * (1.0 + (t * t - ball * ball) / (2.0 * MAJOR * rho)).det_acos()
            })
            .sum::<f64>()
            * std::f64::consts::TAU
            / f64::from(m);
        total += weight * t * ring;
    }
    total * h / 3.0
}

/// A closed hollow of a tiny lens (a Ø1.2 ball meeting a Ø1 ring tube, #18373; stress corpus
/// S1195) is made and measures. Its walls are pieces of tori that sweep about a degree and a half
/// round the ring's axis, which the flat reader could not read back ("flat arrays: face 5: a NURBS
/// form that is not its analytic surface"): the shell reported success and the body could no
/// longer be measured, and since #18636 such a shell was refused and the lens kept. The reader now
/// reads each wall back as the torus of the arrays' own numbers where the kernel proves it on the
/// face's form, and else as that exact form, so both walls of the report build (0.06 and 0.1 mm).
/// Each hollow passes the kernel's check, has its cavity as a second shell, and is the lens less
/// its inward offset, the ball of radius 0.6 − w cut out of the tube of radius 0.5 − w
/// ([`lens_volume`]).
#[test]
fn a_closed_hollow_of_a_tiny_lens_builds_and_measures() {
    for wall in [0.06, 0.1] {
        let mut s = script(json!([
            {"command": "solid.torus", "params": {"major": 50, "minor": 0.5, "operation": "new", "body_name": "Base", "name": "Ring"}},
            {"command": "solid.sphere", "params": {"diameter": 1.2, "center": [50, 0, 0], "operation": "new", "body_name": "Tool", "name": "Ball"}},
            {"command": "solid.combine", "params": {"target": "Base", "tools": ["Tool"], "operation": "intersect"}}
        ]));
        s.execute("solid.shell", &json!({"faces": [], "thickness": wall, "body": "Base", "name": "Hollow"}))
            .unwrap_or_else(|e| panic!("{wall}: {e}"));
        let state = s.model.state();
        let base = state.bodies.iter().find(|b| b.name == "Base").unwrap();
        assert!(base.body.validity().is_empty(), "{wall}: {:?}", base.body.validity());
        solidcraft_kernel::check_kept(&base.body).unwrap_or_else(|e| panic!("{wall}: {e}"));
        let m = solidcraft_kernel::measure(&base.body).unwrap();
        assert_eq!(m.shells, 2, "{wall}: the lens's wall and its cavity");
        let want = lens_volume(0.5, 0.6) - lens_volume(0.5 - wall, 0.6 - wall);
        assert!((m.volume - want).abs() < 1e-9 * want, "{wall}: {} mm3, the lens less its offset {want}", m.volume);
    }
}

/// #36433: a spline side straight but for one raised control point has a bump 0.2 high and four
/// 0.04 spans wide, between any few points of it. The display mesh the viewport draws and picks on
/// has the bump: its faces' triangles, and the lines of the side's two edges.
#[cfg(feature = "solidcore")]
#[test]
fn a_narrow_bump_in_a_spline_side_is_in_the_display_mesh() {
    let points: Vec<[f64; 2]> = (0..=200).map(|i| [f64::from(i) * 0.04, if i == 90 { 0.3 } else { 0.0 }]).collect();
    let s = script(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.spline.control_point", "params": {"points": points}},
        {"command": "sketch.line", "params": {"points": [[8, 0], [8, -4], [0, -4], [0, 0]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 10}},
    ]));
    let state = s.model.state();
    let mesh = state.bodies.first().unwrap().mesh();
    let top = mesh.bounds().max.y;
    assert!((top - 0.2).abs() < 0.02, "the faces reach y {top}");
    let bumped = mesh.edges.iter().filter(|e| e.iter().any(|p| (p.y - 0.2).abs() < 0.02)).count();
    assert_eq!(bumped, 2, "the side's top and bottom edges");
}

/// The steps of a block under a loft from its top to a smaller, turned rectangle, shelled 3.279
/// with the loft's top open: the part of the review of #36167.
#[cfg(feature = "solidcore")]
fn block_under_a_turned_loft() -> (Value, Value) {
    let steps = json!([
        {"command": "solid.box", "params": {"corner": [0, 0, -18.11], "length": 35.94, "width": 41.77, "height": 18.11, "operation": "new", "body_name": "A"}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "R"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [35.94, 41.77]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 14.7], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Q"}},
        {"command": "sketch.line", "params": {"points": [[5.962, 0.394], [38.96, 2.288], [36.759, 40.639], [3.761, 38.745], [5.962, 0.394]]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.loft", "params": {"sections": [{"sketch": "R"}, {"sketch": "Q"}], "operation": "join", "targets": ["A"]}}
    ]);
    (steps, json!({"thickness": 3.279, "faces": [[21.36053201250175, 20.516542316288323, 14.7]], "body": "A"}))
}

/// The volume and the faces, edges and shells of the session's one body, checked as a sound solid.
#[cfg(feature = "solidcore")]
fn volume_and_counts(state: &solidcraft_doc::ModelState) -> (f64, [usize; 3]) {
    let [b] = state.bodies.as_slice() else { panic!("{} bodies", state.bodies.len()) };
    assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
    let m = solidcraft_kernel::measure(&b.body).unwrap();
    (m.volume, [b.body.face_count(), b.body.edge_count(), m.shells])
}

/// With "Certify geometry" off, that shell is refused in the fast run and built in the certified
/// one. The rules for a touching wall (tangency-labs/solidcore#3776) build it in the fast run too,
/// as another body with two edges fewer, so they are left to the certified run, which takes them
/// only where the shell without them is refused. The shell is the one 0.70.0 made (18521.473303
/// mm³, 46 edges), with the setting off and on.
#[cfg(feature = "solidcore")]
#[test]
fn a_shell_only_the_certified_run_builds_keeps_the_body_0_70_0_made() {
    solidcraft_kernel::rigor::following_designs(|| {
        let (steps, shell) = block_under_a_turned_loft();
        for certify in [false, true] {
            let mut s = script(steps.clone());
            run(&mut s, "document.certify_geometry", json!({"on": certify}));
            run(&mut s, "solid.shell", shell.clone());
            let (volume, [_, edges, shells]) = volume_and_counts(&s.model.state());
            assert!((volume - 18521.473303).abs() < 1e-6, "certify {certify}: {volume}");
            assert_eq!((edges, shells), (46, 1), "certify {certify}");
        }
    });
}

/// The live preview's fast pass has no certified run behind it. solidcore's refuses that shell, and
/// the closed 2 mm shell of [`block_lofted_to_a_cylinder`] that only the rules for a touching wall
/// build: both refusals are marked for the preview's certified pass (#29568). A kernel that needs
/// no such rules shows the body at once. Either pass shows the body OK makes: never the other
/// one, and no refusal where OK builds. The volumes are held to 0.01 mm³: over both sides of the
/// first shell's walls, 2 · 18521 / 3.279 = 11300 mm², that is a millionth of a mm.
#[cfg(feature = "solidcore")]
#[test]
fn a_preview_leaves_the_rules_for_a_touching_wall_to_its_certified_pass() {
    solidcraft_kernel::rigor::following_designs(|| {
        let (steps, shell) = block_under_a_turned_loft();
        let closed = json!({"thickness": 2, "faces": [], "body": "A"});
        for (steps, shell, want) in [(steps, shell, 18521.473303), (block_lofted_to_a_cylinder(), closed, 39188.344)] {
            let mut s = script(steps);
            assert!(!s.doc.certify_geometry);
            let cmds = vec![("solid.shell".to_string(), shell.clone())];
            let fast = match s.preview_world_evaluated(&cmds) {
                Ok((_, evaluated)) => Some(volume_and_counts(&evaluated.0.state())),
                Err(refused) => {
                    assert!(refused.is_unretried(), "{shell}: {refused}");
                    None
                }
            };
            let mut certified = s.scratch();
            certified.model.set_preview_certified(true);
            certified.execute("solid.shell", &shell).unwrap();
            run(&mut s, "solid.shell", shell.clone());
            let (shown, made) = (volume_and_counts(&certified.model.state()), volume_and_counts(&s.model.state()));
            assert!(shown.1 == made.1 && (shown.0 - want).abs() < 0.01, "{shell}: the preview shows what OK makes: {shown:?}, {made:?}");
            assert!(
                fast.is_none_or(|fast| fast.1 == made.1 && (fast.0 - want).abs() < 0.01),
                "{shell}: the fast preview shows what OK makes: {fast:?}, {made:?}"
            );
            assert!((made.0 - want).abs() < 0.01, "{shell}: {}, want {want}", made.0);
        }
    });
}

/// The part of tangency-labs/solidcore#3776: a 20 x 47 x 54 block lofted over 30 to a cylinder of
/// radius 21 whose circle stands off the block's middle.
#[cfg(feature = "solidcore")]
fn block_lofted_to_a_cylinder() -> Value {
    let plane = |x: f64| json!({"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    json!([
        {"command": "solid.box", "params": {"corner": [-20, 0, 0], "length": 20, "width": 47, "height": 54, "operation": "new", "body_name": "A"}},
        {"command": "sketch.create", "params": {"plane": plane(0.0), "name": "R"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [47, 54]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": plane(30.0), "name": "O"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 21}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.loft", "params": {"sections": [{"sketch": "R"}, {"sketch": "O"}], "operation": "join", "targets": ["A"]}},
        {"command": "sketch.create", "params": {"plane": plane(30.0), "name": "Z"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 21}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": "Z", "distance": 50, "operation": "join"}}
    ])
}

/// [`block_lofted_to_a_cylinder`] still shells 2 mm, closed and open at the block's top, with
/// "Certify geometry" off: the fast run leaves the rules for a touching wall to
/// the certified run and says so, or its refusal would be the last word. The volumes are the
/// integrals over the part's own surfaces made outside the kernel (39188.344 and 37793.571).
#[cfg(feature = "solidcore")]
#[test]
fn a_block_lofted_to_a_cylinder_its_walls_touch_shells_with_certify_off() {
    solidcraft_kernel::rigor::following_designs(|| {
        for (faces, want, shells) in [(json!([]), 39188.344, 2), (json!([[-10, 23.5, 54]]), 37793.571, 1)] {
            let mut s = script(block_lofted_to_a_cylinder());
            assert!(!s.doc.certify_geometry);
            run(&mut s, "solid.shell", json!({"thickness": 2, "faces": faces, "body": "A"}));
            let (volume, [_, _, made]) = volume_and_counts(&s.model.state());
            assert!((volume - want).abs() < 0.01, "{shells} shells: {volume}, want {want}");
            assert_eq!(made, shells);
        }
    });
}

/// A cone read back from a STEP file and moved, by 1 m, by 100 m, and there and back, has the normals of a
/// cone up to its tip. All of a
/// cone's lie at one angle to its base, so against the base's normal every one is 1 (the base) or
/// `-r / sqrt(r² + h²)`. The file's first knot is a rounding below the tip's parameter, so the tip was
/// taken for a point like any other, and its normals pointed up to 179 degrees off.
#[cfg(feature = "solidcore")]
#[test]
fn a_cone_from_step_keeps_its_tip_s_normals_when_moved() {
    let (r, h) = (1.5f64, 2.1f64);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cone.step");
    let mut made = script(json!([{"command": "solid.cone", "params": {"radius": r, "height": h, "body_name": "Cone"}}]));
    run(&mut made, "solid.move", json!({"bodies": ["Cone"], "axis": [1, 2, 0.5], "origin": [0, 0, 0], "angle": "37 deg"}));
    run(&mut made, "file.export", json!({"path": path}));
    let far = [14000.3, -99000.7, 300.1];
    // (The last one goes 100 m out and back. Moves that follow each other are made as one.)
    for (to, back) in [([0.0; 3], None), ([140.0, -990.0, 30.0], None), (far, None), (far, Some(far.map(|x| -x)))] {
        let mut s = script(json!([{"command": "file.insert_step", "params": {"path": path}}]));
        let body = s.model.state().bodies[0].name.clone();
        run(&mut s, "solid.move", json!({"bodies": [body], "translate": to, "axis": [0.3, 1, 0.2], "origin": [0, 0, 0], "angle": "33 deg"}));
        if let Some(back) = back {
            run(&mut s, "solid.move", json!({"bodies": [body], "translate": back}));
        }
        let mesh = s.model.state().bodies[0].mesh();
        // The base is the one flat face: its corners share their normal.
        let flat = |t: &&[u32; 3]| t.windows(2).all(|c| mesh.normals[c[0] as usize].dist(mesh.normals[c[1] as usize]) < 1e-12);
        let base = mesh.normals[mesh.triangles.iter().find(flat).unwrap()[0] as usize];
        let wall = -r / (r * r + h * h).sqrt();
        let (mut on_base, mut on_wall) = (0, 0);
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            let along = n.dot(base);
            on_base += usize::from((along - 1.0).abs() < 1e-9);
            on_wall += usize::from((along - wall).abs() < 1e-6);
            assert!(
                (along - 1.0).abs() < 1e-9 || (along - wall).abs() < 1e-6,
                "moved by {to:?}, back {back:?}: {n:?} at {p:?}, {along} along the base's"
            );
        }
        assert!(on_base > 8 && on_wall > 8, "{on_base} on the base, {on_wall} on the wall");
    }
}

/// A fillet weld with a tapered or a rounded end that is built 100 m from the origin is shaded as the
/// same weld at the origin: each normal of its display mesh is one that the near one has there. The
/// bead's end runs to a point at the web's corner. So far out a node lies only to 1e-11 mm on it, and
/// its normals pointed up to 90 degrees off. (A corner is built to 1e-6 mm, which over a bead of some
/// millimetres turns a normal by less than 1e-5.)
#[cfg(feature = "solidcore")]
#[test]
fn a_bead_s_tip_is_shaded_alike_100_m_from_the_origin() {
    let bead = |ends: &str, [x, y, z]: [f64; 3]| {
        let s = script(json!([
            {"command": "solid.box", "params": {"corner": [x - 40.0, y - 30.0, z], "length": 80, "width": 60, "height": 8, "operation": "new", "body_name": "Base"}},
            {"command": "solid.box", "params": {"corner": [x - 25.0, y - 4.0, z + 8.0], "length": 50, "width": 8, "height": 30, "operation": "new", "body_name": "Web"}},
            {"command": "weld.create", "params": {"weld_type": "fillet", "size": {"z": 6}, "size_by_leg": true, "ends": ends,
                "picks": {"line": [{"body": "Web", "index": 9, "edge": [x, y - 4.0, z + 8.0]}]}}},
            {"command": "weld.to_bodies", "params": {}}
        ]));
        let state = s.model.state();
        state.bodies.iter().find(|b| b.name.starts_with("W1")).unwrap().mesh()
    };
    let away = [14000.0, -99000.0, 300.0];
    for ends in ["tapered", "rounded"] {
        let (near, far) = (bead(ends, [0.0; 3]), bead(ends, away));
        assert_eq!(near.normals.len(), far.normals.len(), "{ends}");
        let tip = Vec3::new(25.0, -4.0, 8.0);
        let mut at_tip = 0;
        for (p, n) in far.positions.iter().zip(&far.normals) {
            let q = *p - Vec3::from(away);
            at_tip += usize::from(q.dist(tip) < 1e-6);
            let same = near.positions.iter().zip(&near.normals).any(|(a, m)| a.dist(q) < 1e-6 && m.dist(*n) < 1e-5);
            assert!(same, "{ends}: {n:?} at {q:?} is no normal of the weld at the origin");
        }
        assert!(at_tip > 4, "{ends}: {at_tip} corners at the tip");
    }
}
