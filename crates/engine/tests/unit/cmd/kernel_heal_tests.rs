//! Delete Face and shells/offsets on cones and spheres, through the engine.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_math::det::DetMath;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

/// A box with a drilled hole (cone tip) shells: the cavity is the box shrunk by the wall and the
/// hole grown by it (its cone slid down its axis), measured against that analytic volume.
#[test]
fn shell_a_box_with_a_drilled_hole() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 8, "depth": 10, "type": "drilled", "tip_angle": 118}));
    let v_body = volume(&mut s);
    let (r, t) = (4.0, 2.0);
    let a = (59.0f64).to_radians();
    // Cylinder depth from the measured body: 24000 − π r² h − π r² (r / tan α) / 3.
    let h = (24000.0 - v_body - PI * r * r * (r / a.det_tan()) / 3.0) / (PI * r * r);
    assert!(h > 9.0 && h < 11.0, "{h}");
    run(&mut s, "solid.shell", json!({"faces": [[5, 5, 20]], "thickness": t}));
    let v_shell = volume(&mut s);
    let apex = 20.0 - h - r / a.det_tan() - t / a.det_sin();
    let big_r = r + t;
    let joint = apex + big_r / a.det_tan();
    let grown = PI * big_r * big_r * (20.0 - joint) + PI * big_r * big_r * (joint - apex) / 3.0;
    let cavity = 36.0 * 26.0 * 18.0 - grown;
    let want = v_body - cavity;
    assert!((v_shell - want).abs() < 2e-4 * want, "{v_shell} vs {want}");
}

/// Offset Face on a cone and a sphere move them exactly.
#[test]
fn offset_cone_and_sphere_faces() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": 10}));
    let r = run(&mut s, "solid.offset_face", json!({"faces": [[10, 0, 0]], "distance": 2}));
    let v = volume(&mut s);
    assert!((v - 4.0 / 3.0 * PI * 1728.0).abs() < 1e-3 * v, "{v} {r}");
}

/// Offset Face on a torus changes its tube radius and keeps the major radius.
#[test]
fn offset_torus_face() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    run(&mut s, "solid.torus", json!({"major": 20, "minor": 5}));
    let v0 = volume(&mut s);
    assert!((v0 - 2.0 * PI * PI * 20.0 * 25.0).abs() < 1e-3 * v0, "{v0}");
    run(&mut s, "solid.offset_face", json!({"faces": [[25, 0, 0]], "distance": 1}));
    let v = volume(&mut s);
    assert!((v - 2.0 * PI * PI * 20.0 * 36.0).abs() < 1e-3 * v, "{v}");
}

/// #42523: a block whose top and bottom each fold at one inside corner, and the pocket of that
/// shape, the wall beside the corner moved in 3. The kernel refuses the move, and without the small
/// wall the moved one takes in it carried a piece of the top on past its crease: 97099.114 for the
/// block, with no message. A refusal is right too, no other volume.
///
/// By hand: over the plan the wall leaves the block is `60 + 0.3 |u| + 0.3 |v|` high, `u` and `v` the
/// distances across the two folds: 97099.90525285385, summed over the pieces the folds cut it into.
#[test]
fn a_wall_moved_in_at_a_corner_of_two_folds_is_right_or_refused() {
    let want = 97_099.905_252_853_85;
    for pocket in [false, true] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [30, -25], [30, 45], [0, 45], [0, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 960, "direction": "symmetric", "operation": "new", "body_name": "P"}));
        for (name, degrees, side) in [
            ("T", -60.0_f64, json!([[-90, 87], [0, 60], [90, 87], [90, -500], [-90, -500], [-90, 87]])),
            ("B", 24.0, json!([[-90, -27], [0, 0], [90, -27], [90, 500], [-90, 500], [-90, -27]])),
        ] {
            let (x, y) = (degrees.to_radians().det_cos(), degrees.to_radians().det_sin());
            run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 0], "x_dir": [x, y, 0], "y_dir": [0, 0, 1]}}));
            run(&mut s, "sketch.line", json!({"points": side}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 900, "direction": "symmetric", "operation": "new", "body_name": name}));
            run(&mut s, "solid.combine", json!({"target": "P", "tools": [name], "operation": "intersect"}));
        }
        let (mut want, mut distance) = (want, -3.0);
        if pocket {
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-20, -60, -200], "length": 80, "width": 105, "height": 500, "operation": "new", "body_name": "W"}),
            );
            run(&mut s, "solid.combine", json!({"target": "W", "tools": ["P"], "operation": "cut"}));
            (want, distance) = (80.0 * 105.0 * 500.0 - want, 3.0);
        }
        let wall = json!({"faces": [[25.0, -12.5, 31.921325519560646]], "distance": distance});
        match s.execute("solid.offset_face", &wall) {
            Ok(_) => {
                let got = volume(&mut s);
                assert!((got - want).abs() < 1e-8 * want, "pocket {pocket}: {got}, not {want}");
            }
            Err(e) => assert!(e.to_string().contains("can't be moved by this amount"), "pocket {pocket}: {e}"),
        }
    }
}

/// #42523, a wall moved out: the wall beside it, coming 4 forward, is taken in, and the block's top folds
/// along a line through the corner between the two, so the fold runs on under the moved wall. The
/// kernel put a sliver between the halves of the top there: 50554.127, with no message. A refusal is
/// right too, no other volume.
///
/// By hand: over the plan, 40 by 32.5, the top's height less the bottom's, each linear on either side
/// of its fold: 50552.91994842907, summed over the pieces the two folds cut the plan into.
#[test]
fn a_wall_moved_out_past_a_fold_s_end_is_right_or_refused() {
    let want = 50_552.919_948_429_07;
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [40, -4], [40, 28], [0, 28], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 400, "direction": "symmetric", "operation": "new", "body_name": "P"}));
    for (name, x_dir, [before, at, after], far) in [
        ("T", [0.2820894364259273, -0.9593881122136665, 0.0], [18.784844974136334, 40.0, 59.48722684501111], -150),
        ("B", [0.9561136027662321, 0.292996209199668, 0.0], [-2.365522804647143, 0.0, -22.8262397428402], 150),
    ] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [20, 0, 0], "x_dir": x_dir, "y_dir": [0, 0, 1]}}));
        run(&mut s, "sketch.line", json!({"points": [[-70, before], [0, at], [70, after], [70, far], [-70, far], [-70, before]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 400, "direction": "symmetric", "operation": "new", "body_name": name}));
        run(&mut s, "solid.combine", json!({"target": "P", "tools": [name], "operation": "intersect"}));
    }
    match s.execute("solid.offset_face", &json!({"faces": [[15, 0, 20]], "distance": 4.5, "body": "P"})) {
        Ok(_) => {
            let got = volume(&mut s);
            assert!((got - want).abs() < 1e-8 * want, "{got}, not {want}");
        }
        Err(e) => assert!(e.to_string().contains("offset faces: "), "{e}"),
    }
}

/// #22792: a ball R 1200 with its top cut off at z = 720, a notch R 115 cut from z = -240 up
/// through the top across the sphere's seam, then split at z = -240, and the part above shelled
/// 120 inward, closed. Split Body leaves the part's floor rim as two arcs (its rim is a chain of
/// two edges), and the shell was refused: the offset of the sphere "loses its surface's seam,
/// which meets the face's boundary at 1 end on 2 rims". By hand (solidcore's offset tests,
/// `a_split_sphere_notched_across_its_seam_shells_closed`) the shelled part is
/// 1571977505.58073713 mm³.
#[test]
fn a_split_sphere_notched_across_its_seam_shells_closed() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"center": [0.0, 0.0, 0.0], "radius": 1200.0, "operation": "new", "body_name": "Part"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 2402.0, "width": 2402.0, "height": 1200.0, "corner": [-1201.0, -1201.0, 720.0], "operation": "cut", "targets": ["Part"]}),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 115.0, "height": 960.0, "base": [953.1202002269408, 114.72525406097867, -240.0], "axis": "Z", "operation": "cut", "targets": ["Part"]}),
    );
    run(&mut s, "solid.split_body", json!({"body": "Part", "plane": {"origin": [0.0, 0.0, -240.0], "normal": [0.0, 0.0, 1.0]}}));
    run(&mut s, "solid.shell", json!({"faces": [], "thickness": 120.0, "body": "Part"}));
    let got = solidcraft_kernel::measure(&s.model.state().body("Part").unwrap().body).unwrap().volume;
    // the hand value 1571977505.58073713, as the nearest f64
    let want = 1_571_977_505.580_737;
    assert!((got - want).abs() <= 1e-9 * want, "{got} vs {want}");
}
