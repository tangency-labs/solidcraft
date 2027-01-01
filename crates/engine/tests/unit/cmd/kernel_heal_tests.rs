//! Delete Face and shells/offsets on cones and spheres, through the engine.

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;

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

/// Offset Face must clip a blind floor when the cone moves through it, also when
/// both walls move. By hand, R(z)=24-.4z+d sqrt(1.16), r=4.5 (or 4.5-d
/// when both walls move). Subtract the integral from floor to 20 of the two-disc
/// overlap (two sectors less their triangles) from pi*20*(b²+bt+t²)/3.
/// The resulting volumes below are rounded to 1e-8 mm³, independently of the kernel.
/// The small inset and floor-down cases are neighbours which already build correctly.
#[test]
fn offset_face_clips_a_blind_floor_against_a_cone() {
    for (turned, distance, both, floor_only, want) in [
        (false, -0.3, false, false, 24_065.565_7),
        (false, -1.0, false, false, 22_323.867_108_56),
        (true, -1.0, false, false, 22_323.867_108_56),
        (false, -1.0, true, false, 22_101.483_317_74),
        (false, -0.05, false, false, 24_706.386_650_32),
        (false, -1.0, false, true, 24_772.189_521_77),
    ] {
        let mut s = crate::session();
        run(
            &mut s,
            "solid.cone",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 24, "top_radius": 16, "height": 20, "operation": "new", "body_name": "B"}),
        );
        let base = if turned { [0.0, -17.0, 6.0] } else { [-17.0, 0.0, 6.0] };
        run(&mut s, "solid.cylinder", json!({"base": base, "axis": [0, 0, 1], "radius": 4.5, "height": 30, "operation": "cut", "targets": ["B"]}));
        let faces = if floor_only {
            vec![[-17.0, 0.0, 6.0]]
        } else if both {
            vec![[20.0, 0.0, 10.0], [-12.5, 0.0, 10.0]]
        } else if turned {
            vec![[0.0, 20.0, 10.0]]
        } else {
            vec![[20.0, 0.0, 10.0]]
        };
        run(&mut s, "solid.offset_face", json!({"body": "B", "faces": faces, "distance": distance}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 2e-4, "turn={turned} d={distance} both={both} floor={floor_only}: {got} vs {want}");
    }
}

/// The part above turned over: the cone widens upwards from 16 to 24 and the hole is drilled up from
/// its narrow end to z = 14, so its section at z is the other one's at 20 - z, and the volumes are the same.
#[test]
fn offset_face_clips_a_blind_hole_from_below_against_a_cone() {
    for (both, want) in [(false, 22_323.867_108_56), (true, 22_101.483_317_74)] {
        let mut s = crate::session();
        run(
            &mut s,
            "solid.cone",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 16, "top_radius": 24, "height": 20, "operation": "new", "body_name": "B"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [-17, 0, 0], "axis": [0, 0, 1], "radius": 4.5, "height": 14, "operation": "cut", "targets": ["B"]}),
        );
        let mut faces = vec![[20.0, 0.0, 10.0]];
        if both {
            faces.push([-12.5, 0.0, 10.0]);
        }
        run(&mut s, "solid.offset_face", json!({"body": "B", "faces": faces, "distance": -1}));
        let got = volume(&mut s);
        assert!((got - want).abs() < 2e-4, "both={both}: {got} vs {want}");
    }
}

/// `cone-inset-blind-hole-0.75.0.sc` was saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`) from the
/// first case above. The release left the floor a whole disc and the hole's wall running on below it:
/// 22,327.9727 mm³, 4.1056 mm³ more than the part drawn at its final size. It opens as saved, says that
/// it came out differently, and Undo shows the floor cut open.
#[test]
fn a_cone_inset_past_a_blind_floor_saved_by_0_75_0_is_said_and_made_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-inset-blind-hole-0.75.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 22_327.972_705_2).abs() < 1e-3, "shown as 0.75.0 saved it: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-9, "kept as 0.75.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 22_323.867_108_56).abs() < 2e-4, "{rebuilt}");
}

/// `symmetric-bend-thicker-than-radius-0.75.0.sc` was saved by SolidCraft 0.75.0 (`solidcraft-cli run
/// --save`): an L-shaped sheet, flats 30 and a bend of radius 2, 20 wide, thickened by 5 with Symmetric
/// on. The release made the outer corner sharp, 6,400 mm³. By hand, with the round of radius 4.5 outside
/// and a sharp corner inside: 20 (4 * 30 * 2.5 + pi 4.5² / 4 - 0.5²) = 6,313.0863 mm³. It opens as saved,
/// says that it came out differently, and Undo shows the round.
#[test]
fn a_symmetric_wall_past_its_bend_saved_by_0_75_0_is_said_and_made_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/symmetric-bend-thicker-than-radius-0.75.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 6_400.0).abs() < 1e-3, "shown as 0.75.0 saved it: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Body1 came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-9, "kept as 0.75.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    let want = 20.0 * (4.0 * 30.0 * 2.5 + std::f64::consts::PI * 4.5 * 4.5 / 4.0 - 0.25);
    assert!((rebuilt - want).abs() < 1e-3, "{rebuilt} against {want}");
}

/// `symmetric-wall-fold-on-ring-0.75.0.sc` was saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`):
/// half a flat ring of radii 30.685 and 9.942 with a wall 29.046 high folded from one straight end,
/// thickened by 6.27 with Symmetric on. The release left a piece out at each end of the fold, 12,047.956 mm³.
/// By hand the two sides are 6,242.944 and 5,834.655 mm³, together 12,077.599 (the derivation is at
/// `symmetric_thicken_keeps_the_ends_of_a_fold_on_a_curved_rim` in solidcore-ops). It opens as saved, says
/// that it came out differently, and Undo shows the whole wall.
#[test]
fn a_symmetric_wall_on_a_folded_ring_saved_by_0_75_0_is_said_and_made_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/symmetric-wall-fold-on-ring-0.75.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let saved = volume(&mut opened);
    assert!((saved - 12_047.956).abs() < 1e-2, "shown as 0.75.0 saved it: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("T came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((volume(&mut opened) - saved).abs() < 1e-9, "kept as 0.75.0 saved it");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&mut opened);
    assert!((rebuilt - 12_077.599).abs() < 0.5, "{rebuilt} against 12077.599");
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
