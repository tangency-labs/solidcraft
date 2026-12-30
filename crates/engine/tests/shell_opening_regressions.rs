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
use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_math::det::DetMath;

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
/// missing over more than half of it; where it still runs out thin toward the opening the Shell
/// says so, and where it is whole it says nothing.
#[test]
fn a_round_beside_an_opened_face_keeps_its_wall_or_says_where_it_is_thin() {
    for (direction, radius, outer, thin) in
        [("outside", 12.0, 2.0, true), ("both", 6.0, 1.0, true), ("outside", 4.0, 2.0, false), ("both", 1.2, 1.0, false)]
    {
        let mut s = rounded_block(radius);
        run(&mut s, "solid.shell", json!({"faces": [[50, 40, 40]], "thickness": 2, "direction": direction}));
        let wall: Vec<_> = [0.0, 15.0, 30.0, 45.0]
            .iter()
            .flat_map(|turn| [0.2, 0.8].map(|part| off_round(radius, *turn, part * outer)))
            .filter(|p| p[2] < 40.0)
            .collect();
        assert!(is_solid(&s, &wall).iter().all(|solid| *solid), "{direction}, radius {radius}");
        let said: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.clone()).collect();
        assert_eq!(said.iter().any(|w| w.contains("runs out thin toward the opening")), thin, "{direction}, radius {radius}: {said:?}");
    }
}

/// #42230: one wall of a pocket with rounded corners, opened outward. It moves along with the rounds,
/// and pushed out of the way it took a strip of the floor's wall with it: refused, and the reason
/// given is the smooth join. Tangent Chain opens all four walls and the rounds.
#[test]
fn a_pocket_wall_between_rounds_is_refused_for_the_smooth_join() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 75, "height": 40}));
    run(&mut s, "solid.box", json!({"corner": [25, 20, 15], "length": 50, "width": 35, "height": 30, "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[25, 20, 27.5], [75, 20, 27.5], [25, 55, 27.5], [75, 55, 27.5]], "radius": 7.5}));
    let shell = |chain: bool| json!({"faces": [[75, 37, 27]], "thickness": 5, "direction": "outside", "tangent_chain": chain});
    let error = s.execute("solid.shell", &shell(false)).unwrap_err().to_string();
    assert!(error.contains("joins the face beside it smoothly"), "{error}");
    run(&mut s, "solid.shell", shell(true));
    // the floor's wall, up to the opened walls: a loose plate, as they are what held it
    let floor = [[27.0, 37.0, 17.0], [73.0, 37.0, 17.0], [50.0, 22.0, 17.0], [50.0, 37.0, 19.0]];
    assert!(is_solid(&s, &floor).iter().all(|solid| *solid));
    assert!(is_solid(&s, &[[50.0, 37.0, 21.0], [73.0, 37.0, 30.0], [77.0, 37.0, 30.0]]).iter().all(|solid| !solid));
}

/// #42230: a round opened by itself moves along with the faces it joins smoothly, so the walls
/// closed the opening: refused. With the top opened too, the front keeps its whole wall and
/// nothing stands over the upper half of the round.
#[test]
fn an_opened_round_is_open_or_refused() {
    let round = off_round(12.0, 45.0, 0.0);
    for direction in ["outside", "both"] {
        let mut s = rounded_block(12.0);
        let before = s.doc.to_json();
        let error = s.execute("solid.shell", &json!({"faces": [round], "thickness": 2, "direction": direction})).unwrap_err().to_string();
        assert!(error.contains("a wall would close the opening") && error.contains("Tangent Chain opens every face"), "{direction}: {error}");
        assert_eq!(s.doc.to_json(), before, "a refused shell must preserve the design");
    }
    let mut s = rounded_block(12.0);
    run(&mut s, "solid.shell", json!({"faces": [[50, 40, 40], round], "thickness": 2, "direction": "outside"}));
    let front: Vec<_> = [2.0, 10.0, 20.0, 27.0].iter().flat_map(|z| [-0.4, -1.6].map(|y| [45.0, y, *z])).collect();
    assert!(is_solid(&s, &front).iter().all(|solid| *solid));
    let over: Vec<_> = [45.0, 60.0, 75.0].iter().flat_map(|turn| [0.4, 1.6, 4.0].map(|out| off_round(12.0, *turn, out))).collect();
    assert!(is_solid(&s, &over).iter().all(|solid| !solid));
}

/// #42675: where metal is left over the opening, the Shell says so. A pocket with rounded corners, one of its
/// walls opened, walls outward: the rounds beside it can't be moved out here so that they end flush, and the
/// walls of 2 mm run on over the opened one. Direction Inside keeps it clear and says nothing.
#[test]
fn metal_left_over_an_opening_is_said() {
    let said = |direction: &str| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 16}));
        run(&mut s, "solid.box", json!({"corner": [10, 8, 6], "length": 20, "width": 14, "height": 12, "operation": "cut"}));
        run(&mut s, "solid.fillet", json!({"edges": [[10, 8, 11], [30, 8, 11], [10, 22, 11], [30, 22, 11]], "radius": 3}));
        run(&mut s, "solid.shell", json!({"faces": [[20, 8, 11]], "thickness": 2, "direction": direction}));
        s.model.results.last().unwrap().warning.clone().unwrap_or_default()
    };
    let outside = said("outside");
    assert!(outside.contains("metal stands over the opening near ["), "{outside}");
    let inside = said("inside");
    assert!(!inside.contains("over the opening"), "{inside}");
}

/// A Shell to the outside never leaves metal over its opening without a word: the body is the one worked out by
/// hand, or the note names the opening. A small part with its round opened, and a plate round a boss with a
/// round at its foot; main's #42675 builds both.
#[test]
fn metal_over_an_opening_is_never_silent() {
    use std::f64::consts::PI;
    let check = |mut s: Session, faces: serde_json::Value, t: f64, want: f64, over: [f64; 3]| {
        run(&mut s, "solid.shell", json!({"faces": faces, "thickness": t, "direction": "outside"}));
        let m = s.execute("inspect.measure", &json!({})).unwrap();
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        let said = s.model.results.last().unwrap().warning.clone().unwrap_or_default();
        let exact = (got - want).abs() < 1e-6 * want;
        assert!(exact || said.contains("metal stands over the opening near ["), "{over:?}: volume {got}, want {want}, said {said:?}");
        assert!(!(exact && is_solid(&s, &[over])[0]), "{over:?}: the opening is not clear");
    };
    let (l, w) = (30.0, 22.5);
    let (h, r, t) = (12.0, 2.4_f64, 0.6);
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": l, "width": w, "height": h}));
    run(&mut s, "solid.fillet", json!({"edges": [[l / 2.0, 0, h]], "radius": r}));
    let near = r * (1.0 - 0.5_f64.sqrt());
    let section = |o: f64| (w + 2.0 * o) * (h + 2.0 * o) - ((r + o) * (r + o) - PI / 4.0 * r * r);
    let want = section(t) * (l + 2.0 * t) - section(0.0) * l;
    // just inside the round's end on the top, over the round
    check(s, json!([[l / 2.0, near, h - near]]), t, want, [l / 2.0, r - 0.1, h + 0.5 * t]);

    let (plate, top, boss, foot_r, t) = (6.0, 15.0, 5.25, 2.25, 1.5);
    let joint = boss + foot_r;
    // the ring under a hollow quarter round of radius `q` that ends level at the joint
    let foot = |q: f64| PI * (joint * joint - (joint - q) * (joint - q)) * q - PI * PI / 2.0 * q * q * (joint - 4.0 * q / (3.0 * PI));
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": l, "width": w, "height": plate}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [l / 2.0, w / 2.0, plate], "radius": boss, "height": top - plate, "axis": [0, 0, 1], "operation": "join"}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[l / 2.0 + boss, w / 2.0, plate]], "radius": foot_r}));
    let tray = (l + 2.0 * t) * (w + 2.0 * t) * (plate + t) - l * w * plate;
    let grown = boss + t;
    let cap = PI * grown * grown * (top + t - plate) + PI * (joint * joint - grown * grown) * t + foot(foot_r - t);
    let want = tray + cap - PI * boss * boss * (top - plate) - foot(foot_r);
    // just past the foot's end, over the plate
    check(s, json!([[2, 2, plate]]), t, want, [l / 2.0 + joint + 0.1, w / 2.0, plate + 0.5 * t]);
}
