//! A shell whose open face meets a concave edge must not cut into the wall past that edge.
//!
//! Lower box `[0, 25] × [0, 17.5] × [0, 35]`, top box `[7.5, 22.5] × [0, w] × [35, 42.5]` with
//! `w ≤ 17.5`, and the shell opens the top box's left face (x = 7.5). That face's bottom edge is
//! concave: the lower box's top runs on from it. With walls `t` thick, the cavity is
//!
//! - in the lower box: `[t, 25 − t] × [t, 17.5 − t] × [t, 35 − t]`
//! - in the top box, out to the open face: `[7.5, 22.5 − t] × [t, w − t] × [35 − t, 42.5 − t]`
//!
//! The shell's volume is the solid's volume less those two boxes. The open face used to be
//! pushed out past the lower box's top, cutting a strip through that wall.
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

fn shell_volume(w: f64, t: f64) -> f64 {
    let solid = 25.0 * 17.5 * 35.0 + 15.0 * w * 7.5;
    let lower = (25.0 - 2.0 * t) * (17.5 - 2.0 * t) * (35.0 - 2.0 * t);
    let upper = (15.0 - t) * (w - 2.0 * t) * 7.5;
    solid - lower - upper
}

fn shelled(w: f64, t: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"height": 35.0, "length": 25.0, "width": 17.5}));
    run(&mut s, "solid.box", json!({"corner": [7.5, 0.0, 35.0], "height": 7.5, "length": 15.0, "operation": "join", "width": w}));
    run(&mut s, "solid.shell", json!({"faces": [[7.5, w / 2.0, 38.75]], "thickness": t}));
    s
}

fn check(s: &Session, want: f64) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "one body");
    let b = &st.bodies[0].body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.shell_count(), 1, "one shell");
    let got = solidcraft_kernel::measure(b).map(|m| m.volume).unwrap_or(f64::NAN);
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

#[test]
fn open_face_flush_with_the_back_keeps_the_wall_past_its_concave_edge() {
    for t in [1.0, 1.5] {
        check(&shelled(17.5, t), shell_volume(17.5, t));
    }
}

#[test]
fn open_face_inside_the_footprint_keeps_the_wall_past_its_concave_edge() {
    check(&shelled(15.0, 1.5), shell_volume(15.0, 1.5));
}

// Refs #3721: shelling a box with all four top edges filleted used to refuse
// the blend faces. Replay the command recipe supplied in the issue comment.
#[test]
fn bottom_opening_on_a_top_filleted_box_builds_a_valid_shell() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [-30, -20, 0], "length": 60, "width": 40, "height": 30}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, -20, 30], [0, 20, 30], [-30, 0, 30], [30, 0, 30]], "radius": 3}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 0, 0]], "thickness": 2, "tangent_chain": true}));
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    let volume = solidcraft_kernel::measure(body).expect("measurable shell").volume;
    // The body is convex, so the 2 mm inward offset of the R3 top rounds is
    // R1 rounds on the 56 x 36 x 28 cavity. Each round removes (1 - pi/4) r²
    // per unit length along its straight run (176 mm of runs in both cases),
    // and at each of the four corners two rounds meet over a sharp vertical
    // edge, leaving 2r³/3 of the r³ corner cube (integral of r² - (r - z)²).
    let k = 1.0 - std::f64::consts::FRAC_PI_4;
    let outer = 60.0 * 40.0 * 30.0 - (176.0 * k * 9.0 + 4.0 * 27.0 / 3.0);
    let inner = 56.0 * 36.0 * 28.0 - (176.0 * k + 4.0 / 3.0);
    assert!((volume - (outer - inner)).abs() < 1e-6, "shell volume {volume}");
}

// Refs #3105: Shell on a box must accept two opposite removed faces.
#[test]
fn box_shell_opens_two_opposite_faces() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 40, "height": 50}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 20, 25], [30, 20, 25]], "thickness": 2, "tangent_chain": true}));
    // The cavity runs through x, leaving a 2 mm wall on each y and z side.
    check(&s, 30.0 * (40.0 * 50.0 - 36.0 * 46.0));
}

// XZ sketch y points toward -Z. A quarter circle closed along its two radii,
// revolved through 360 degrees, makes the upper hemisphere (not a full sphere).
fn revolved_hemisphere() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [50, 0], "end": [0, -50], "through": [30, -40]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -50], [0, 0], [50, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "Z"}));
    assert_eq!(s.model.state().bodies[0].body.face_count(), 2, "one spherical dome and one flat disc, without a split at the seam");
    s
}

#[test]
fn hemisphere_shell_opening_flat_face_leaves_a_bowl() {
    for tangent_chain in [false, true] {
        let mut s = revolved_hemisphere();
        run(&mut s, "solid.shell", json!({"faces": [[10, 0, 0]], "thickness": 10, "tangent_chain": tangent_chain}));
        // Difference of concentric hemispheres, radii 50 and 40.
        check(&s, 2.0 / 3.0 * std::f64::consts::PI * (50.0 * 50.0 * 50.0 - 40.0 * 40.0 * 40.0));
    }
}

#[test]
fn hemisphere_shell_opening_dome_leaves_a_spherical_sided_plate() {
    for tangent_chain in [false, true] {
        let mut s = revolved_hemisphere();
        run(&mut s, "solid.shell", json!({"faces": [[30, 0, 40]], "thickness": 10, "tangent_chain": tangent_chain}));
        // Only the retained plane is offset, from z=0 to z=10. The rim stays on
        // the original R50 sphere: integrate pi*(50^2-z^2) from 0 to 10.
        check(&s, std::f64::consts::PI * (50.0 * 50.0 * 10.0 - 10.0 * 10.0 * 10.0 / 3.0));
    }
}

fn revolved_sphere() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -50], "end": [0, 50], "through": [50, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [0, -50]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "Z"}));
    assert_eq!(s.model.state().bodies[0].body.face_count(), 1);
    s
}

#[test]
fn revolved_semicircle_is_a_full_sphere_whose_only_face_cannot_be_opened() {
    let mut s = revolved_sphere();
    let before = s.doc.to_json();
    let error = s.execute("solid.shell", &json!({"faces": [[50, 0, 0]], "thickness": 10})).unwrap_err().to_string();
    assert!(error.contains("Removing every face leaves no walls"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn revolved_sphere_shell_without_openings_leaves_a_closed_hollow_sphere() {
    let mut s = revolved_sphere();
    // What the message suggests, and what #5848 wanted: the body with no faces
    // removed gives a closed hollow sphere, radii 50 and 40, as two shells.
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [], "thickness": "10 mm"}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "one hollow body");
    let hollow = &state.bodies[0].body;
    assert!(hollow.validity().is_empty(), "{:?}", hollow.validity());
    let measured = s.execute("inspect.measure", &json!({})).expect("measure the hollow sphere");
    let body = &measured["bodies"][0];
    assert_eq!(body["closed"], true, "{body}");
    assert_eq!(body["kernel"]["shells"], 2, "{body}");
    let want = 4.0 / 3.0 * std::f64::consts::PI * (50.0 * 50.0 * 50.0 - 40.0 * 40.0 * 40.0);
    assert!((body["volume_mm3"].as_f64().unwrap() - want).abs() < 1e-6 * want, "{body}");
}

/// #42230: walls to the outside and to both sides beside an opening. Opening a face takes away that
/// face's own wall and nothing else: every closed face keeps its whole wall, so the opened face is
/// covered one wall high at an inner corner. Each volume is the part grown by the wall outside, less
/// the part shrunk by the wall inside, with the opened face where it was in both. With the closed
/// faces moved out by `k` (in: `k < 0`), a block L x W x H holds
///
/// - with a slot 20 wide down to z = 10, its wall at x = 40 opened:
///   `(W + 2k) ((L + 2k) (H + 2k) - (20 - k) (H - 10))`
/// - the same slot with its floor opened: `(W + 2k) ((L + 2k) (H + 2k) - (20 - 2k) (H - 10 + k))`
/// - with a blind hole of radius 15 down to z = 10, its floor opened:
///   `(L + 2k) (W + 2k) (H + 2k) - pi (15 - k)^2 (H - 10 + k)`
#[test]
fn walls_outward_beside_an_opening_are_whole() {
    let pi = std::f64::consts::PI;
    for scale in [0.4, 1.0, 4.0] {
        let [l, w, h] = [100.0, 75.0, 40.0].map(|v| v * scale);
        let up = |v: f64| v * scale;
        for (direction, out, inn) in [("outside", 3.0, 0.0), ("both", 1.5, 1.5)] {
            for part in ["slot wall", "slot floor", "hole floor"] {
                let holds = |k: f64| match part {
                    "slot wall" => (w + 2.0 * k) * ((l + 2.0 * k) * (h + 2.0 * k) - (up(20.0) - k) * up(30.0)),
                    "slot floor" => (w + 2.0 * k) * ((l + 2.0 * k) * (h + 2.0 * k) - (up(20.0) - 2.0 * k) * (up(30.0) + k)),
                    _ => (l + 2.0 * k) * (w + 2.0 * k) * (h + 2.0 * k) - pi * (up(15.0) - k) * (up(15.0) - k) * (up(30.0) + k),
                };
                let mut s = crate::session();
                run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
                let at = if part == "hole floor" {
                    run(
                        &mut s,
                        "solid.cylinder",
                        json!({"base": [up(50.0), up(37.5), up(10.0)], "radius": up(15.0), "height": up(40.0), "operation": "cut"}),
                    );
                    [up(50.0), up(37.5), up(10.0)]
                } else {
                    let slot =
                        json!({"corner": [up(40.0), -1, up(10.0)], "length": up(20.0), "width": w + 2.0, "height": up(40.0), "operation": "cut"});
                    run(&mut s, "solid.box", slot);
                    if part == "slot wall" { [up(40.0), up(30.0), up(25.0)] } else { [up(50.0), up(30.0), up(10.0)] }
                };
                run(&mut s, "solid.shell", json!({"faces": [at], "thickness": 3, "direction": direction}));
                check(&s, holds(out) - holds(-inn));
            }
        }
    }
}

/// #42230: two blocks 10 mm apart in one body, 100 x 80 x 60 and 70 x 60 x 50, with the first one's
/// face that looks into the gap opened. The second keeps all its walls. Outside at 5 mm the first
/// holds 105 x 90 x 70 less the block, the second 80 x 70 x 60 less the block; Both sides at 5 mm
/// the first 102.5 x 85 x 65 less 97.5 x 75 x 55, the second 75 x 65 x 55 less 65 x 55 x 45.
#[test]
fn an_opening_does_not_cut_the_wall_of_a_solid_across_a_gap() {
    for (direction, want) in [("outside", 307_500.0), ("both", 271_375.0)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 100, "width": 80, "height": 60, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [110, 10, 0], "length": 70, "width": 60, "height": 50, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": "join"}));
        run(&mut s, "solid.shell", json!({"body": "A", "faces": [[100, 40, 30]], "thickness": 5, "direction": direction}));
        let bodies = &s.model.state().bodies;
        let got: f64 = bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
        assert!((got - want).abs() < 1e-6 * want, "{direction}: {got}, want {want}");
    }
}

/// #42475: an opened face that ends in an inside corner, outward by 2 and to both sides by 1 and 1.
/// Block: 40 x 30 x 10 with 20 x 30 x 10 on it, the upper one's side at x = 20 opened. With the
/// closed faces moved out by `k` it holds `((40 + 2k) (10 + 2k) + (20 + k) 10) (30 + 2k)`.
/// Turned: radius 20, height 10 with radius 10, height 10 on it, the upper one's side opened:
/// `pi ((20 + k)^2 (10 + 2k) + 10^2 10)`. Its top comes off as a loose disc, which counts.
#[test]
fn walls_outward_beside_an_inside_corner_are_whole() {
    let pi = std::f64::consts::PI;
    let block = |k: f64| ((40.0 + 2.0 * k) * (10.0 + 2.0 * k) + (20.0 + k) * 10.0) * (30.0 + 2.0 * k);
    let turned = |k: f64| pi * ((20.0 + k) * (20.0 + k) * (10.0 + 2.0 * k) + 1000.0);
    for (direction, out, inn) in [("outside", 2.0, 0.0), ("both", 1.0, 1.0)] {
        for round in [false, true] {
            let mut s = crate::session();
            let at = if round {
                run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 10}));
                run(&mut s, "solid.cylinder", json!({"base": [0, 0, 10], "radius": 10, "height": 10, "operation": "join"}));
                [10, 0, 15]
            } else {
                run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
                run(&mut s, "solid.box", json!({"corner": [0, 0, 10], "length": 20, "width": 30, "height": 10, "operation": "join"}));
                [20, 15, 15]
            };
            run(&mut s, "solid.shell", json!({"faces": [at], "thickness": 2, "direction": direction}));
            let want = if round { turned(out) - turned(-inn) } else { block(out) - block(-inn) };
            let got: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
            assert!((got - want).abs() < 1e-6 * want, "{direction}, round {round}: {got}, want {want}");
        }
    }
}

/// #42475: a rounded end is two faces of one cylinder, opened by one pick, and it moves along with
/// the flat sides it joins smoothly. Outward it is open, with every other wall whole.
#[test]
fn a_picked_rounded_end_is_open_outward() {
    for scale in [1.0, 2.5, 10.0] {
        for slot in [false, true] {
            let up = |v: f64| v * scale;
            let end = |x: f64, operation: &str| json!({"base": [x, up(10.0), 0], "radius": up(10.0), "height": up(10.0), "operation": operation});
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length": up(40.0), "width": up(20.0), "height": up(10.0)}));
            run(&mut s, "solid.cylinder", end(up(40.0), "join"));
            if slot {
                run(&mut s, "solid.cylinder", end(0.0, "join"));
            }
            // 8, 6 and 10 are the sides of a right-angled triangle: the pick lies on the end
            let pick = [up(48.0), up(16.0), up(5.0)];
            run(&mut s, "solid.shell", json!({"faces": [pick], "thickness": up(2.0), "direction": "outside"}));
            let walls = [
                [20.0, -1.0, 5.0],
                [20.0, 21.0, 5.0],
                [39.0, -1.0, 5.0],
                [39.0, 21.0, 5.0],
                [20.0, 10.0, -1.0],
                [45.0, 10.0, 11.0],
                [48.0, 14.0, -1.0],
            ];
            assert!(is_solid(&s, &walls.map(|p| p.map(up))).iter().all(|solid| *solid), "scale {scale}, slot {slot}");
            let free = [[51.0, 10.0, 5.0], [48.8, 16.6, 5.0], [48.8, 3.4, 5.0], [45.0, 10.0, 5.0], [20.0, 10.0, 5.0]];
            assert!(is_solid(&s, &free.map(|p| p.map(up))).iter().all(|solid| !solid), "scale {scale}, slot {slot}");
        }
    }
}

/// A block 100 x 75 x 40 with a round of `radius` along its top edge at y = 0.
fn rounded_block(radius: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 75, "height": 40}));
    run(&mut s, "solid.fillet", json!({"edges": [[50, 0, 40]], "radius": radius}));
    s
}

/// The point `out` outside the round of [`rounded_block`], `turn` degrees up from the front.
fn off_round(radius: f64, turn: f64, out: f64) -> [f64; 3] {
    let (sin, cos) = turn.to_radians().det_sin_cos();
    [45.0, radius - (radius + out) * cos, 40.0 - radius + (radius + out) * sin]
}

/// Whether one of the bodies has material at each of `points`: a wall that no other wall meets is a
/// body of its own.
fn is_solid(s: &Session, points: &[[f64; 3]]) -> Vec<bool> {
    let points: Vec<_> = points.iter().map(|p| (*p).into()).collect();
    let mut solid = vec![false; points.len()];
    for body in &s.model.state().bodies {
        for (at, class) in solid.iter_mut().zip(body.body.classify_points(&points).unwrap()) {
            *at |= class != solidcraft_kernel::PointClass::Outside;
        }
    }
    solid
}

/// #42230: the top of a block opened beside its rounded edge. The round keeps its wall, which was
/// missing over more than half of it. It ran out thin toward the opening on the larger rounds, and the
/// Shell said so; since #42675 it is whole up to the edge beside the opening, and nothing is said.
#[test]
fn a_round_beside_an_opened_face_keeps_its_whole_wall() {
    for (direction, radius, outer) in [("outside", 12.0, 2.0), ("both", 6.0, 1.0), ("outside", 4.0, 2.0), ("both", 1.2, 1.0)] {
        let mut s = rounded_block(radius);
        run(&mut s, "solid.shell", json!({"faces": [[50, 40, 40]], "thickness": 2, "direction": direction}));
        let wall: Vec<_> = [0.0, 15.0, 30.0, 45.0, 60.0, 75.0, 88.0]
            .iter()
            .flat_map(|turn| [0.2, 0.8].map(|part| off_round(radius, *turn, part * outer)))
            .filter(|p| radius > outer * 2.0 || p[2] < 40.0)
            .collect();
        assert!(is_solid(&s, &wall).iter().all(|solid| *solid), "{direction}, radius {radius}");
        let said: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
        assert!(!said.iter().any(|w| w.contains("runs out thin toward the opening")), "{direction}, radius {radius}: {said:?}");
    }
}

/// #42230: one wall of a pocket with rounded corners, opened outward. It moves along with the rounds,
/// and pushed out of the way it took a strip of the floor's wall with it, so it was refused. The walls
/// end flush with it and the floor keeps its own (#43354; volume by hand as in
/// [`a_pocket_wall_opened_between_inside_rounds_is_clear`]). Tangent Chain opens all four walls and the rounds.
#[test]
fn a_pocket_wall_between_rounds_opens_alone_or_with_its_chain() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 75, "height": 40}));
    run(&mut s, "solid.box", json!({"corner": [25, 20, 15], "length": 50, "width": 35, "height": 30, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[25, 20, 27.5], [75, 20, 27.5], [25, 55, 27.5], [75, 55, 27.5]], "radius": 7.5}));
    let shell = |chain: bool| json!({"faces": [[75, 37, 27]], "thickness": 5, "direction": "outside", "tangent_chain": chain});
    run(&mut s, "solid.shell", shell(false));
    assert_eq!(s.model.results.last().unwrap().warning, None);
    let (quarter, left) = (std::f64::consts::PI / 4.0, 7.5 - 5.0);
    let (q, rounds) = (1.0 - quarter, 7.5 * 7.5);
    let pocket = 25.0 * 45.0 - 2.0 * q * left * left - 2.0 * (left * 7.5 - quarter * left * left);
    let part = 100.0 * 75.0 * 40.0 - (50.0 * 35.0 - 4.0 * q * rounds) * 25.0;
    check(&s, 110.0 * 85.0 * 50.0 - pocket * 25.0 - part);
    let strip = [[74.0, 37.0, 17.0], [74.0, 30.0, 17.0], [50.0, 22.0, 17.0], [50.0, 37.0, 19.0]];
    assert!(is_solid(&s, &strip).iter().all(|solid| *solid));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.shell", shell(true));
    // the floor's wall, up to the opened walls: a loose plate, as they are what held it
    let floor = [[27.0, 37.0, 17.0], [73.0, 37.0, 17.0], [50.0, 22.0, 17.0], [50.0, 37.0, 19.0]];
    assert!(is_solid(&s, &floor).iter().all(|solid| *solid));
    assert!(is_solid(&s, &[[50.0, 37.0, 21.0], [73.0, 37.0, 30.0], [77.0, 37.0, 30.0]]).iter().all(|solid| !solid));
}

/// #42230: a round opened by itself moves along with the faces it joins smoothly, so the walls
/// closed the opening, and it was refused. Since #42675 it is open, and the walls beside it end
/// square to it where the round begins. By hand, in the section across the round, for walls `o`
/// outside and `i` inside: the front up to 28, the bottom, the back and the top from the round on,
/// over the whole length, and the two ends as large as the block's own section. The inner half of the
/// front and of the top runs on until it meets the round. With the top opened too, the front keeps its
/// whole wall and nothing stands over the upper half of the round.
#[test]
fn an_opened_round_is_open() {
    let round = off_round(12.0, 45.0, 0.0);
    let quarter = std::f64::consts::PI / 4.0 * 12.0 * 12.0;
    for (direction, o, i) in [("outside", 2.0_f64, 0.0_f64), ("both", 1.0, 1.0)] {
        let mut s = rounded_block(12.0);
        run(&mut s, "solid.shell", json!({"faces": [round], "thickness": 2, "direction": direction}));
        // the section with its closed sides `d` out: below the round, beside it, and the round's own
        let section = |d: f64| (28.0 + d) * (75.0 + 2.0 * d) + (12.0 + d) * (63.0 + d) + quarter;
        let along = (144.0 - (12.0 - i) * (12.0 - i)).sqrt();
        let run_on = 144.0 * cad_geom::det::asin(along / 12.0) - (12.0 - i) * along;
        let want = section(o) * (100.0 + 2.0 * o) - (section(-i) - run_on) * (100.0 - 2.0 * i);
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-6 * want, "{direction}: volume {got}, want {want}");
        let over: Vec<_> = [30.0, 45.0, 60.0].iter().flat_map(|turn| [-4.0, -0.4, 0.4, 1.6].map(|out| off_round(12.0, *turn, out))).collect();
        assert!(is_solid(&s, &over).iter().all(|solid| !solid), "{direction}: something stands in the opening");
    }
    let mut s = rounded_block(12.0);
    run(&mut s, "solid.shell", json!({"faces": [[50, 40, 40], round], "thickness": 2, "direction": "outside"}));
    let front: Vec<_> = [2.0, 10.0, 20.0, 27.0].iter().flat_map(|z| [-0.4, -1.6].map(|y| [45.0, y, *z])).collect();
    assert!(is_solid(&s, &front).iter().all(|solid| *solid));
    let over: Vec<_> = [45.0, 60.0, 75.0].iter().flat_map(|turn| [0.4, 1.6, 4.0].map(|out| off_round(12.0, *turn, out))).collect();
    assert!(is_solid(&s, &over).iter().all(|solid| !solid));
}

/// A small part with a thin wall, 30 mm and 0.6 mm: the walls of the flats beside the round ran on straight
/// over part of it. By hand as above: the grown section over the grown
/// length, without the corner in front of the round, less the block.
#[test]
fn an_opened_round_on_a_small_part_is_open() {
    let (l, w, h, r, t) = (30.0, 22.5, 12.0, 2.4_f64, 0.6);
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
    run(&mut s, "solid.fillet", json!({"edges": [[l / 2.0, 0, h]], "radius": r}));
    let near = r * (1.0 - 0.5_f64.sqrt());
    run(&mut s, "solid.shell", json!({"faces": [[l / 2.0, near, h - near]], "thickness": t, "direction": "outside"}));
    let section = |o: f64| (w + 2.0 * o) * (h + 2.0 * o) - ((r + o) * (r + o) - std::f64::consts::PI / 4.0 * r * r);
    let want = section(t) * (l + 2.0 * t) - section(0.0) * l;
    let m = s.execute("inspect.measure", &json!({})).unwrap();
    let got = m["total"]["volume_mm3"].as_f64().unwrap();
    assert!((got - want).abs() < 1e-6 * want, "volume {got}, want {want}");
}

/// A round boss on a plate, with a round at its foot, and the plate's top opened (#42675): the wall over
/// the foot ends in a step where the plate's top begins, and nothing stands over the plate. It had run on
/// over the opening before, without a word. By hand: the tray round the plate, up to its top, and the cap
/// on the boss and its foot, grown by the wall, less the plate, the boss and the foot.
#[test]
fn an_opened_plate_round_a_boss_with_a_rounded_foot_is_clear() {
    use std::f64::consts::PI;
    let (l, w, plate, top, boss, r) = (30.0, 22.5, 6.0, 15.0, 5.25, 2.25);
    let joint = boss + r;
    // the ring under a hollow quarter round of radius `q` that ends level at the joint
    let foot = |q: f64| PI * (joint * joint - (joint - q) * (joint - q)) * q - PI * PI / 2.0 * q * q * (joint - 4.0 * q / (3.0 * PI));
    for t in [0.75, 1.5] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": l, "width": w, "height": plate}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [l / 2.0, w / 2.0, plate], "radius": boss, "height": top - plate, "axis": [0, 0, 1], "operation": "join"}),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[l / 2.0 + boss, w / 2.0, plate]], "radius": r}));
        run(&mut s, "solid.shell", json!({"faces": [[2, 2, plate]], "thickness": t, "direction": "outside"}));
        let tray = (l + 2.0 * t) * (w + 2.0 * t) * (plate + t) - l * w * plate;
        let grown = boss + t;
        let cap = PI * grown * grown * (top + t - plate) + PI * (joint * joint - grown * grown) * t + foot(r - t);
        let want = tray + cap - PI * boss * boss * (top - plate) - foot(r);
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-6 * want, "{t} mm: volume {got}, want {want}");
    }
}

/// The block with a rounded edge beside its opened top, with a sealed hollow in it, a ball of
/// radius `b`. The block's own walls are as without the hollow, and the hollow takes a wall too:
/// the ball of radius `b + i` less the one of `b - o`, for walls grown `o` out and `i` in. The
/// hollow was filled where the wall beside the round is the kernel's to make, until #33688.
///
/// The block is `l` by `w` by `h` with a round of radius `r` along one top edge. A corner less its
/// round of radius `a` has an area of `q a^2`, `q = 1 - pi / 4`.
/// - Grown by `o` it is `l + 2 o` long and its section `(w + 2 o)(h + o) + o (r + o) - q (r + o)^2`:
///   it ends level with the opened top, but for the wall over the round, which goes up `o` more
///   and ends in a step where the round does.
/// - Sunk by `i` it is `l - 2 i` long and its section `(w - 2 i)(h - i) - i (r - i) - q (r - i)^2`,
///   the same step the other way.
#[test]
fn a_sealed_hollow_keeps_its_wall_beside_an_opened_face() {
    let pi = std::f64::consts::PI;
    let q = 1.0 - pi / 4.0;
    let (l, w, h, r) = (40.0_f64, 24.0_f64, 20.0_f64, 6.0_f64);
    let ball = |a: f64| 4.0 / 3.0 * pi * a * a * a;
    let grown = |o: f64| ((w + 2.0 * o) * (h + o) + o * (r + o) - q * (r + o) * (r + o)) * (l + 2.0 * o);
    let sunk = |i: f64| ((w - 2.0 * i) * (h - i) - i * (r - i) - q * (r - i) * (r - i)) * (l - 2.0 * i);
    for (direction, b, o, i) in [("outside", 2.8, 1.2, 0.0), ("outside", 4.8, 1.2, 0.0), ("both", 2.8, 0.6, 0.6), ("both", 4.8, 0.6, 0.6)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": l, "width": w, "height": h, "body_name": "P"}));
        run(&mut s, "solid.fillet", json!({"body": "P", "edges": [[l / 2.0, 0, h]], "radius": r}));
        run(&mut s, "solid.sphere", json!({"center": [20, 13.2, 8.8], "radius": b, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.shell", json!({"body": "P", "faces": [[20, 16, h]], "thickness": 1.2, "direction": direction}));
        let state = s.model.state();
        // the hollow's wall touches no other wall: it is a body of its own
        assert_eq!(state.bodies.len(), 2, "{direction}, hollow of {b}");
        for made in &state.bodies {
            assert!(made.body.validity().is_empty(), "{direction}, {b}: {:?}", made.body.validity());
        }
        let want = grown(o) - sunk(i) + ball(b + i) - ball(b - o);
        let got: f64 = state.bodies.iter().map(|made| solidcraft_kernel::measure(&made.body).unwrap().volume).sum();
        assert!((got - want).abs() < 1e-6 * want, "{direction}, hollow of {b}: {got}, not {want}");
    }
}

/// #43354: one wall of a pocket with rounded upright edges opened, walls outward: the walls end flush
/// with it, also where the back of the part is further from the opening than the far end of the round.
/// There the check for missing walls looked for one over the empty pocket, and the right shell was
/// dropped for one with metal over the opening.
///
/// By hand, for a part `l` by `w` by `h` with a pocket `a` by `b` whose opened wall is at `y`, its floor
/// at `z` and its rounds of radius `r`, walls `t`: the part grown by `t` all round, less the pocket
/// narrower by `t` but for the opened side, less the part. At each of the two far corners the
/// pocket lacks `q (r - t)^2`, `q = 1 - pi / 4`; at each of the two beside the opening what lies
/// under the grown round, whose wall ends in a step `r` from the corner: `(r - t) r - pi / 4 (r - t)^2`.
#[test]
fn a_pocket_wall_opened_between_inside_rounds_is_clear() {
    let quarter = std::f64::consts::PI / 4.0;
    let parts = [
        ([100.0, 75.0, 40.0], [25.0, 20.0, 15.0], [50.0, 35.0], 7.5, 5.0),
        ([120.0, 90.0, 35.0], [30.0, 25.0, 12.0], [60.0, 40.0], 9.0, 4.0),
        ([80.0, 70.0, 30.0], [20.0, 20.0, 10.0], [40.0, 30.0], 6.0, 3.0),
        ([40.0, 30.0, 16.0], [10.0, 8.0, 6.0], [20.0, 14.0], 3.0, 2.0),
    ];
    for ([l, w, h], [x, y, z], [a, b], r, t) in parts {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
        run(&mut s, "solid.box", json!({"corner": [x, y, z], "length": a, "width": b, "height": h, "operation": "cut"}));
        let up = (z + h) / 2.0;
        let corners = json!([[x, y, up], [x + a, y, up], [x, y + b, up], [x + a, y + b, up]]);
        run(&mut s, "solid.fillet", json!({"edges": corners, "radius": r}));
        run(&mut s, "solid.shell", json!({"faces": [[x + a / 2.0, y, up]], "thickness": t, "direction": "outside"}));
        assert_eq!(s.model.results.last().unwrap().warning, None, "{t} mm");
        let (q, left) = (1.0 - quarter, r - t);
        let pocket = (a - 2.0 * t) * (b - t) - 2.0 * q * left * left - 2.0 * (left * r - quarter * left * left);
        let part = l * w * h - (a * b - 4.0 * q * r * r) * (h - z);
        check(&s, (l + 2.0 * t) * (w + 2.0 * t) * (h + 2.0 * t) - pocket * (h - z) - part);
    }
}

/// The shell is `pieces` separate bodies, each one valid and in one shell, with the volume `want` together.
/// Where the whole floor about a boss or a pocket is opened, the wall around it stands apart from the
/// wall around the part, as beside a sharp corner.
fn check_pieces(s: &Session, pieces: usize, want: f64) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), pieces, "separate bodies");
    let mut got = 0.0;
    for b in &st.bodies {
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
        assert_eq!(b.body.shell_count(), 1, "one shell each");
        got += solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(f64::NAN);
    }
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

/// The body turned 31 degrees about z and then 24 about x, and the point `at` with it.
fn turned(s: &mut Session, at: [f64; 3]) -> [f64; 3] {
    run(s, "solid.move", json!({"bodies": ["P"], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 31}));
    run(s, "solid.move", json!({"bodies": ["P"], "origin": [0, 0, 0], "axis": [1, 0, 0], "angle": 24}));
    let ((sa, ca), (sb, cb)) = (31.0_f64.to_radians().det_sin_cos(), 24.0_f64.to_radians().det_sin_cos());
    let (x, y) = (at[0] * ca - at[1] * sa, at[0] * sa + at[1] * ca);
    [x, y * cb - at[2] * sb, y * sb + at[2] * cb]
}

/// #43354: a boss on a plate whose foot round is no larger than the wall, the plate's top opened. The round
/// stayed where it was and the boss's wall followed it over the opening. Grown by the wall, the round is gone:
/// the boss's wall goes straight down to the plate, as beside a sharp corner. By hand: the plate and
/// the boss grown, less both and the metal of the round, a ring whose section is a square of side
/// `r` less a quarter disc.
#[test]
fn a_foot_round_no_larger_than_the_wall_leaves_the_plate_clear() {
    let pi = std::f64::consts::PI;
    let (l, w, p, b, h) = (30.0, 24.0, 6.0, 5.25, 9.0);
    for (r, t, tilt) in [(2.25, 2.25, false), (2.25, 3.0, true), (1.0, 1.5, false), (0.5, 2.0, true)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": l, "width": w, "height": p, "body_name": "P"}));
        run(&mut s, "solid.cylinder", json!({"base": [15, 12, p], "radius": b, "height": h, "operation": "join", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[15.0 + b, 12, p]], "radius": r}));
        let at = if tilt { turned(&mut s, [2.0, 2.0, p]) } else { [2.0, 2.0, p] };
        run(&mut s, "solid.shell", json!({"faces": [at], "thickness": t, "direction": "outside"}));
        assert_eq!(s.model.results.last().unwrap().warning, None, "round {r}, wall {t}");
        let far: f64 = b + r;
        let round = pi * (far * far - b * b) * r - pi * pi / 2.0 * r * r * (far - 4.0 * r / (3.0 * pi));
        let grown = (l + 2.0 * t) * (w + 2.0 * t) * (p + t) + pi * (b + t) * (b + t) * (h + t);
        check_pieces(&s, 2, grown - l * w * p - pi * b * b * h - round);
    }
}

/// #43354: a rectangular boss with its upright edges rounded and a foot round of 1 mm all around it, the
/// plate's top opened, walls of 1.5 mm outward. Metal stayed over the opening, and nobody was told: the
/// way from a side of the foot to the nearest other edge led through the boss. Also with one
/// upright edge rounded and the foot round on the two sides beside it. By hand as above, the foot round
/// along the straight sides and in a ring around each rounded corner.
#[test]
fn a_foot_round_about_a_boss_with_rounded_corners_leaves_the_plate_clear() {
    let pi = std::f64::consts::PI;
    let (q, t, foot) = (1.0 - pi / 4.0, 1.5, 1.0);
    let all = json!([[14, 10, 10], [26, 10, 10], [14, 20, 10], [26, 20, 10]]);
    // (upright edges and their radius, how many, edges with a foot round and how long its straight part is)
    for (upright, r, corners, feet, straight) in
        [(all, 2.0, 4.0, json!([[20, 10, 6]]), 28.0), (json!([[14, 10, 10]]), 3.0, 1.0, json!([[20, 10, 6], [14, 15, 6]]), 16.0)]
    {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 6}));
        run(&mut s, "solid.box", json!({"corner": [14, 10, 6], "length": 12, "width": 10, "height": 9, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": upright, "radius": r}));
        run(&mut s, "solid.fillet", json!({"edges": feet, "radius": foot}));
        run(&mut s, "solid.shell", json!({"faces": [[2, 2, 6]], "thickness": t, "direction": "outside"}));
        assert_eq!(s.model.results.last().unwrap().warning, None, "{corners} corners of {r} mm");
        let far: f64 = r + foot;
        let ring = pi * (far * far - r * r) * foot - pi * pi / 2.0 * foot * foot * (far - 4.0 * foot / (3.0 * pi));
        let part = 40.0 * 30.0 * 6.0 + (12.0 * 10.0 - corners * q * r * r) * 9.0 + straight * q * foot * foot + corners / 4.0 * ring;
        let grown = 43.0 * 33.0 * 7.5 + (15.0 * 13.0 - corners * q * (r + t) * (r + t)) * 10.5;
        check_pieces(&s, 2, grown - part);
    }
}

/// #43354: four rounds in a pocket no larger than the wall, walls outward. Whichever face was opened, the
/// Shell was refused: a round moved out by its radius or more has no surface. Its corner is sharp
/// there, as the two walls beside it meet. By hand, as in
/// [`a_pocket_wall_opened_between_inside_rounds_is_clear`], with nothing left of the rounds in the grown part.
#[test]
fn rounds_of_a_pocket_no_larger_than_the_wall_end_in_sharp_corners() {
    let q = 1.0 - std::f64::consts::PI / 4.0;
    let ([l, w, h], [x, y, z], [a, b]) = ([60.0, 50.0, 24.0], [15.0, 12.0, 8.0], [28.0, 22.0]);
    for (r, t, tilt) in [(3.0, 3.0, false), (2.0, 3.0, true), (1.0, 2.5, false)] {
        let around = (l + 2.0 * t) * (w + 2.0 * t);
        let pocket = (a - 2.0 * t) * (b - 2.0 * t);
        let opened = [
            (1, [x + a / 2.0, y, 16.0], around * (h + 2.0 * t) - (a - 2.0 * t) * (b - t) * (h - z)),
            (1, [5.0, 5.0, 0.0], around * (h + t) - pocket * (h - z)),
            (2, [3.0, 3.0, h], around * (h + t) - pocket * (h - z - t)),
        ];
        for (pieces, at, grown) in opened {
            let mut s = crate::session();
            run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h, "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [x, y, z], "length": a, "width": b, "height": h, "operation": "cut", "targets": ["P"]}));
            let corners = json!([[x, y, 16], [x + a, y, 16], [x, y + b, 16], [x + a, y + b, 16]]);
            run(&mut s, "solid.fillet", json!({"edges": corners, "radius": r}));
            let at = if tilt { turned(&mut s, at) } else { at };
            run(&mut s, "solid.shell", json!({"faces": [at], "thickness": t, "direction": "outside"}));
            check_pieces(&s, pieces, grown - l * w * h + (a * b - 4.0 * q * r * r) * (h - z));
        }
    }
}

/// #43354: a bore whose wall a STEP file holds as two half cylinders, in a block with a pocket whose
/// rounds are no larger than the wall. A pick on either half opens the whole bore. With the other half
/// moved out as a wall, the picked one went with it and 2 mm of metal stood in the bore (22241.172
/// mm³ where 21034.801 is right). By hand: the block grown by `t` all round, less the bore and the
/// pocket narrower by `t`, less the part.
#[test]
fn a_bore_of_two_halves_is_opened_whole_beside_rounds_used_up() {
    let text = include_str!("../../../tests/step-regressions/block_hole_two_half_arc_rims.step");
    // The bore's one face becomes two, parted by a line at x = 35 and one at x = 25.
    let halves = "#901=CARTESIAN_POINT('',(35.0,20.0,0.));
#902=CARTESIAN_POINT('',(25.0,20.0,0.));
#903=DIRECTION('',(0.,0.,1.));
#904=VECTOR('',#903,1.);
#905=LINE('',#901,#904);
#906=LINE('',#902,#904);
#907=EDGE_CURVE('',#7,#18,#905,.T.);
#908=EDGE_CURVE('',#9,#20,#906,.T.);
#911=ORIENTED_EDGE('',*,*,#21,.T.);
#912=ORIENTED_EDGE('',*,*,#908,.F.);
#913=ORIENTED_EDGE('',*,*,#10,.F.);
#914=ORIENTED_EDGE('',*,*,#907,.T.);
#915=EDGE_LOOP('',(#911,#912,#913,#914));
#916=FACE_OUTER_BOUND('',#915,.T.);
#917=ADVANCED_FACE('',(#916),#189,.F.);
#921=ORIENTED_EDGE('',*,*,#22,.T.);
#922=ORIENTED_EDGE('',*,*,#907,.F.);
#923=ORIENTED_EDGE('',*,*,#11,.F.);
#924=ORIENTED_EDGE('',*,*,#908,.T.);
#925=EDGE_LOOP('',(#921,#922,#923,#924));
#926=FACE_OUTER_BOUND('',#925,.T.);
#927=ADVANCED_FACE('',(#926),#189,.F.);
";
    let (shell, closed) = ("#193=CLOSED_SHELL", "#178,#192)");
    assert_eq!((text.matches(shell).count(), text.matches(closed).count()), (1, 1));
    let text = text.replace(shell, &format!("{halves}{shell}")).replace(closed, "#178,#917,#927)");
    let file = std::env::temp_dir().join(format!("solidcraft_bore_of_two_halves_{}.step", std::process::id()));
    std::fs::write(&file, text).unwrap();
    let pi = std::f64::consts::PI;
    let (q, r, t) = (1.0 - pi / 4.0, 1.5, 2.0);
    for at in [[30, 25, 10], [30, 15, 10]] {
        let mut s = crate::session();
        run(&mut s, "file.insert_step", json!({"path": file.to_str().unwrap(), "link": false}));
        assert_eq!(s.model.state().bodies[0].body.face_count(), 8, "the bore's wall is two faces");
        run(
            &mut s,
            "solid.box",
            json!({"corner": [6, 8, 6], "length": 12, "width": 24, "height": 30, "operation": "cut", "targets": ["HalfArcs_b01"]}),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[6, 8, 13], [18, 8, 13], [6, 32, 13], [18, 32, 13]], "radius": r}));
        run(&mut s, "solid.shell", json!({"faces": [at], "thickness": t, "direction": "outside"}));
        let bore = 25.0 * pi;
        let part = 60.0 * 40.0 * 20.0 - bore * 20.0 - (12.0 * 24.0 - 4.0 * q * r * r) * 14.0;
        check(&s, 64.0 * 44.0 * 24.0 - bore * 24.0 - 8.0 * 20.0 * 14.0 - part);
    }
    let _ = std::fs::remove_file(&file);
}

/// #42675: where metal is left over the opening, the Shell says so. A boss with a round of 1 mm at the
/// foot of one side and one of 3 mm opposite, the plate's top beside it opened, walls of 1.5 mm outward:
/// the small round is used up, the large one is not, and a wall runs on over the plate. Direction Inside
/// keeps it clear and says nothing.
#[test]
fn metal_left_over_an_opening_is_said() {
    let said = |direction: &str| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 6}));
        run(&mut s, "solid.box", json!({"corner": [14, 10, 6], "length": 12, "width": 10, "height": 9, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [[20, 10, 6]], "radius": 1}));
        run(&mut s, "solid.fillet", json!({"edges": [[20, 20, 6]], "radius": 3}));
        run(&mut s, "solid.shell", json!({"faces": [[2, 2, 6]], "thickness": 1.5, "direction": direction}));
        s.model.results.last().unwrap().warning.clone().unwrap_or_default()
    };
    let outside = said("outside");
    assert!(outside.contains("metal stands over the opening near ["), "{outside}");
    let inside = said("inside");
    assert!(!inside.contains("over the opening"), "{inside}");
}

/// The volume a cylinder of radius `q` shares with a wider one of radius `c` that it crosses at a
/// right angle, its axis `beside` the other's: its chords of `2 sqrt(c^2 - (beside + s)^2)` over its
/// section, with `s = q sin(u)` and the midpoint rule.
fn bored_out(q: f64, c: f64, beside: f64) -> f64 {
    let (steps, pi) = (20_000_u32, std::f64::consts::PI);
    let h = pi / f64::from(steps);
    let strip = |i: u32| {
        let (sin, cos) = ((f64::from(i) + 0.5) * h - pi / 2.0).det_sin_cos();
        let (s, half) = (beside + q * sin, q * cos);
        4.0 * half * half * (c * c - s * s).sqrt() * h
    };
    (0..steps).map(strip).sum()
}

/// The names of the faces on a ball, each once: a face that the ball's seam parts once more has a
/// number behind its name in each part.
fn dome_names(s: &Session) -> std::collections::BTreeSet<String> {
    use solidcraft_doc::kernel::{FaceSurface, FaceSurfaceKind, face_surface_kind};
    let state = s.model.state();
    let names = solidcraft_doc::naming::face_names(&state.bodies[0]);
    let on_ball = |f: &usize| matches!(face_surface_kind(&state.bodies[0].body, *f), FaceSurfaceKind::Analytic(FaceSurface::Sphere { .. }));
    let of_the_whole = |name: &str| match name.rsplit_once('#') {
        Some((whole, part)) if part.parse::<usize>().is_ok() => whole.to_owned(),
        _ => name.to_owned(),
    };
    (0..names.len()).filter(on_ball).map(|f| of_the_whole(&names[f])).collect()
}

/// Pins of radius 4 closed by a half ball, with a hole across their side and the dome split beside
/// its middle, open at both parts of the dome (#46240). The first six were refused
/// though 0.79.0 builds them; the last three came out without the rim of the dome, with no message.
///
/// By hand: the wall ends where its inner side meets the ball, `h = sqrt(16 - c^2)` above the dome's
/// edge with `c = 4 - t`, so `pi (16 H - c^2 (H - t)) + 2 pi h^3 / 3` for the height `H` below the
/// dome; less the hole in the pin, and with what the hole grown by the wall keeps of the hollow.
#[test]
fn a_pin_with_a_hole_across_and_its_dome_split_beside_the_middle_is_shelled() {
    // height, the hole's start, direction and radius, across the split, its distance, the wall
    for (height, base, along, hole, across, off, wall) in [
        (
            6.0,
            [11.328181553692426, 2.1023291736315675, 3.595012214042914],
            [-0.9984763448235259, -0.05518141741430295],
            0.288,
            [-0.9106235652861294, -0.41323688405753234],
            0.04,
            0.721,
        ),
        (
            6.0,
            [11.328181553692426, 2.1023291736315675, 3.595012214042914],
            [-0.9984763448235259, -0.05518141741430295],
            0.288,
            [-0.9106235652861294, -0.41323688405753234],
            0.04,
            0.56,
        ),
        (
            6.0,
            [11.3728796514501, 1.2935425320242082, 4.97],
            [-0.9984763448235259, -0.05518141741430295],
            0.502,
            [-0.9106235652861294, -0.41323688405753234],
            0.01,
            0.634,
        ),
        (
            6.0,
            [11.333314575164046, 2.0094500712626764, 4.16],
            [-0.9984763448235259, -0.05518141741430295],
            0.647,
            [-0.9106235652861294, -0.41323688405753234],
            0.103,
            0.59,
        ),
        (
            6.0,
            [11.343412774550863, 1.8267289001599711, 2.45],
            [-0.9984763448235259, -0.05518141741430295],
            0.202,
            [-0.9106235652861294, -0.41323688405753234],
            0.092,
            0.882,
        ),
        (6.0, [-10.0, 1.5, 3.0], [1.0, 0.0], 0.3, [0.0, -1.0], 0.1, 0.7),
        (6.0, [-10.0, 1.5, 3.0], [1.0, 0.0], 0.3, [0.0, -1.0], 0.05, 0.7),
        (
            10.0,
            [-6.834649025593482, -7.299891348297869, 7.001],
            [0.6855761053553084, 0.7280009641242565],
            0.238,
            [-0.36812657432243784, -0.9297756854626962],
            2.0,
            1.756,
        ),
        (
            10.0,
            [5.128068419706984, 8.585864853513822, 7.283],
            [-0.522949966201666, -0.8523633807535823],
            0.198,
            [0.40149071087626176, -0.915863095162194],
            2.0,
            1.816,
        ),
    ] {
        let mut s = crate::session();
        let on_dome = |side: f64| [side * across[0], side * across[1], height + (16.0 - side * side).sqrt()];
        let (one, other) = (on_dome(3.6), on_dome(-3.6));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 4, "height": height, "operation": "new", "body_name": "P"}),
        );
        run(&mut s, "solid.sphere", json!({"center": [0.0, 0.0, height], "radius": 4, "body_name": "Q"}));
        run(&mut s, "solid.combine", json!({"target": "P", "tools": ["Q"], "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": base, "axis": [along[0], along[1], 0.0], "radius": hole, "height": 38, "operation": "cut"}));
        let plane = json!({"origin": [off * across[0], off * across[1], 0.0], "normal": [across[0], across[1], 0.0]});
        run(&mut s, "solid.split_face", json!({"faces": [one], "body": "P", "plane": plane}));
        let halves = dome_names(&s);
        assert_eq!(halves.len(), 2, "the dome in two halves");
        run(&mut s, "solid.shell", json!({"faces": [one, other], "thickness": wall, "body": "P"}));
        let (pi, inner) = (std::f64::consts::PI, 4.0_f64 - wall);
        let h = (16.0 - inner * inner).sqrt();
        let beside = along[0] * base[1] - along[1] * base[0];
        let whole = pi * (16.0 * height - inner * inner * (height - wall)) + 2.0 * pi * h * h * h / 3.0;
        check(&s, whole - bored_out(hole, 4.0, beside) + bored_out(hole + wall, inner, beside));
        // the split stays, and what is left of each half keeps its name
        assert_eq!(dome_names(&s), halves, "split at {off}, wall {wall}");
    }
}

/// What an upright cylinder of radius `q`, its axis `beside` the pin's, holds of the pin of radius 4
/// with a ball on its height `height`, from `floor` up to the ball and no farther than `reach` from
/// the pin's axis: rings round that axis, each with its arc in the cylinder, by the midpoint rule
/// over `u` with the ring's radius `middle + half sin(u)`.
fn bored_down(q: f64, beside: f64, reach: f64, floor: f64, height: f64) -> f64 {
    let (steps, pi) = (20_000_u32, std::f64::consts::PI);
    let (low, high) = (beside - q, reach.min(beside + q));
    let (middle, half, h) = (f64::midpoint(low, high), (high - low) / 2.0, pi / f64::from(steps));
    let ring = |i: u32| {
        let (sin, cos) = ((f64::from(i) + 0.5) * h - pi / 2.0).det_sin_cos();
        let r = middle + half * sin;
        let arc = 2.0 * ((r * r + beside * beside - q * q) / (2.0 * r * beside)).clamp(-1.0, 1.0).det_acos();
        arc * r * (height + (16.0 - r * r).sqrt() - floor) * half * cos * h
    };
    (0..steps).map(ring).sum()
}

/// A pin closed by a half ball, an upright hole beside its middle that stops inside, open at the
/// dome (#46240). The dome's seam ran across what the hole's wall leaves of the dome, and that piece
/// of it was only fitted when the shell was saved, 0.0003 mm off the ball, so three of these four
/// walls were refused.
///
/// By hand: the pin's shell with no hole as in the test above, less the hole, and with what the
/// hole grown by the wall, on a floor that much lower, keeps of the hollow.
#[test]
fn a_pin_with_an_upright_hole_beside_its_middle_is_shelled() {
    let (height, hole, floor) = (6.0_f64, 0.496_f64, 3.6_f64);
    let at = [2.372867813835822_f64, -0.9497821790946039_f64];
    let beside = (at[0] * at[0] + at[1] * at[1]).sqrt();
    for wall in [0.552_f64, 0.56, 0.58, 0.8] {
        let mut s = crate::session();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 4, "height": height, "operation": "new", "body_name": "P"}),
        );
        run(&mut s, "solid.sphere", json!({"center": [0.0, 0.0, height], "radius": 4, "body_name": "Q"}));
        run(&mut s, "solid.combine", json!({"target": "P", "tools": ["Q"], "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [at[0], at[1], floor], "axis": [0, 0, 1], "radius": hole, "height": 38, "operation": "cut"}));
        let on_dome = [0.8175306956793491, 2.0424601738154013, 9.340658617698013];
        run(&mut s, "solid.shell", json!({"faces": [on_dome], "thickness": wall, "body": "P"}));
        let (pi, inner) = (std::f64::consts::PI, 4.0 - wall);
        let h = (16.0 - inner * inner).sqrt();
        let whole = pi * (16.0 * height - inner * inner * (height - wall)) + 2.0 * pi * h * h * h / 3.0;
        let hole_out = bored_down(hole, beside, 4.0, floor, height);
        let kept = bored_down(hole + wall, beside, inner, floor - wall, height);
        check(&s, whole - hole_out + kept);
    }
}
