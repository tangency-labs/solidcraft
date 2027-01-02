use super::*;
use solidcraft_derive::json;

/// The volume above a flat at height `z` of the ring of centre radius 10 and tube radius 4 (by
/// Pappus: the circle's segment past `z` about the axis).
fn ring(z: f64) -> f64 {
    20.0 * PI * (16.0 * (z / 4.0).det_acos() - z * (16.0 - z * z).sqrt())
}

/// The ring of [`ring`] with its flat at z 1, made by revolving the arc.
fn ring_with_a_flat() -> Session {
    let half = 15f64.sqrt();
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [10.0 - half, -1], "through": [10, -4], "end": [10.0 + half, -1]}));
    run(&mut s, "sketch.line", json!({"points": [[10.0 - half, -1], [10.0 + half, -1]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "360 deg"}));
    s
}

/// #36429: the flat of a ring made by revolving an arc, moved out by Offset Face or Transform
/// Face, is met by the ring's own tube, not by a cone along its end tangent, as it was from
/// 0.65.0 to 0.69.1. The flat is at z 1, moved to `1 - d`.
#[test]
fn a_revolved_rings_flat_moved_out_stays_on_the_ring() {
    for d in [-1.0, 0.5, 1.0, 3.0, 4.8] {
        let mut offset = ring_with_a_flat();
        run(&mut offset, "solid.offset_face", json!({"faces": [[10, 0, 1]], "distance": d}));
        let mut moved = ring_with_a_flat();
        run(&mut moved, "solid.transform_face", json!({"face": [10, 0, 1], "translate": [0, 0, -d]}));
        for s in [&mut offset, &mut moved] {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
            assert!(rel(volume(s), ring(1.0 - d)) < 1e-9, "{d}: {} against {}", volume(s), ring(1.0 - d));
        }
    }
}

/// The same flat moved again and again: after a move the ring's wall is held as a surface of
/// revolution, not a torus, and it goes on round its tube all the same. By 0.1 then 2.9 it came to
/// 2659.559 (a cone from the first move's end), by 0.5 six times to 2584.549, against 2540.827.
#[test]
fn a_ring_moved_in_several_steps_stays_on_the_ring() {
    for steps in [vec![0.1, 2.9], vec![1.0, 2.0], vec![0.5; 6], vec![2.4, 2.4], vec![2.0, -1.5, 2.5]] {
        for transform in [false, true] {
            let mut s = ring_with_a_flat();
            let mut z = 1.0;
            for d in &steps {
                if transform {
                    run(&mut s, "solid.transform_face", json!({"face": [10, 0, z], "translate": [0, 0, -d]}));
                } else {
                    run(&mut s, "solid.offset_face", json!({"faces": [[10, 0, z]], "distance": d}));
                }
                z -= d;
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{steps:?}: {:?}", s.model.results);
                assert!(rel(volume(&mut s), ring(z)) < 1e-9, "{steps:?} at {z}: {} against {}", volume(&mut s), ring(z));
            }
        }
    }
}

/// The solid made by turning the outline `lines` and `arc` (XZ, whose second axis points down) about Z.
fn turned(arc: [[f64; 2]; 3], line: &[[f64; 2]]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": arc[0], "through": arc[1], "end": arc[2]}));
    run(&mut s, "sketch.line", json!({"points": line}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "360 deg"}));
    s
}

/// #37284: a small first move leaves the ring's wall a short last span, from which it was no longer
/// proved a torus: by 0.04 then 1.16 the wall ran on straight, to 2078.974877. Centre radius 30,
/// tube radius 2, the flat moved out from the middle (Pappus: the circle's part below it).
#[test]
fn a_ring_moved_a_little_and_then_far_stays_on_the_ring() {
    for steps in [vec![0.04, 1.16], vec![0.01, 1.5], vec![0.002, 0.5, 0.9], vec![0.3, 0.02, 1.2]] {
        for transform in [false, true] {
            let mut s = turned([[32.0, 0.0], [30.0, -2.0], [28.0, 0.0]], &[[32.0, 0.0], [28.0, 0.0]]);
            // (through z 2: the half above the flat, whose bottom is at z 0)
            let mut z = 0.0_f64;
            for d in &steps {
                if transform {
                    run(&mut s, "solid.transform_face", json!({"face": [-30, 0, z], "translate": [0, 0, -d]}));
                } else {
                    run(&mut s, "solid.offset_face", json!({"faces": [[-30, 0, z]], "distance": d}));
                }
                z -= d;
                let want = 60.0 * PI * (4.0 * (z / 2.0).det_acos() - z * (4.0 - z * z).sqrt());
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{steps:?}: {:?}", s.model.results);
                assert!(rel(volume(&mut s), want) < 1e-9, "{steps:?} at {z}: {} against {want}", volume(&mut s));
            }
        }
    }
}

/// #37284: the end of a barrel, whose wall is an arc with its centre past the axis, moved out: the
/// wall carries on round its arc, once or again and again. It ran on straight, 6733.454720 for one
/// move of 0.8 of the first barrel, against 6733.000751. The volume between the heights a and b is
/// the integral of pi (sqrt(rho^2 - z^2) - c)^2, rho the arc's radius and c how far past the axis its
/// centre is. An end moved past the barrel's tip, where its wall meets the axis, is refused.
#[test]
fn a_barrel_s_end_moved_out_stays_on_the_barrel() {
    for (end, middle, half) in [(10.0_f64, 12.0_f64, 8.0_f64), (6.0, 11.0, 9.0), (20.0, 20.5, 5.0)] {
        let bulge = middle - end;
        let rho = (bulge * bulge + half * half) / (2.0 * bulge);
        let c = rho - middle;
        let up_to = |z: f64| {
            let w = (rho * rho - z * z).sqrt();
            PI * ((rho * rho + c * c) * z - z * z * z / 3.0 - c * (z * w + rho * rho * (z / rho).det_asin()))
        };
        let barrel = || turned([[end, -half], [middle, 0.0], [end, half]], &[[end, half], [0.0, half], [0.0, -half], [end, -half]]);
        let tip = (rho * rho - c * c).sqrt();
        let far = 0.6 * (tip - half);
        for steps in [vec![0.8], vec![-1.0], vec![far], vec![0.05, 0.7], vec![0.4, 0.4, 0.4], vec![1.5, -2.5, 2.0]] {
            for transform in [false, true] {
                let mut s = barrel();
                let mut z = half;
                for d in &steps {
                    if transform {
                        run(&mut s, "solid.transform_face", json!({"face": [-0.3 * end, 0, z], "translate": [0, 0, d]}));
                    } else {
                        run(&mut s, "solid.offset_face", json!({"faces": [[-0.3 * end, 0, z]], "distance": d}));
                    }
                    z += d;
                    let want = up_to(z) + up_to(half);
                    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{end} {steps:?}: {:?}", s.model.results);
                    assert!(rel(volume(&mut s), want) < 1e-8, "{end} {steps:?} at {z}: {} against {want}", volume(&mut s));
                }
            }
        }
        let mut s = barrel();
        let whole = volume(&mut s);
        let past = s.execute("solid.offset_face", &json!({"faces": [[-0.3 * end, 0, half]], "distance": tip - half + 1.0}));
        assert!(past.is_err() && rel(volume(&mut s), whole) < 1e-12, "{end}: past the tip, {}", volume(&mut s));
    }
}

/// #37284: a ring's flat with a pin on it, a fillet round the pin's foot, moved out by Transform Face:
/// the fillet runs on into the flat smoothly, and the ring's wall carries on round its tube all the
/// same. It ran on straight, 25.051245 too much for a move of 1.6. The fillet comes along (#37981): the
/// ring above the flat, the pin of radius 0.8 from the flat down to z -2.6, and the fillet of 0.32
/// (Pappus: its section's area (1 - pi / 4) r^2, that section's centroid r (10 - 3 pi) / (3 (4 - pi))
/// out from the pin). In all 992.885636 for a move of 0.4, 1584.484643 for 1.6 and 2270.742686 for 3.
#[test]
fn a_ring_s_flat_with_a_filleted_pin_stays_on_the_ring() {
    let half = (16.0_f64 - 1.6 * 1.6).sqrt();
    let r = 0.32;
    let fillet = 2.0 * PI * (0.8 + r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))) * (1.0 - PI / 4.0) * r * r;
    for d in [0.4, 1.6, 3.0] {
        let mut s = turned([[10.0 + half, -1.6], [10.0, -4.0], [10.0 - half, -1.6]], &[[10.0 + half, -1.6], [10.0 - half, -1.6]]);
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [-10, 0, -2.6], "axis": "Z", "radius": 0.8, "height": 4.6, "operation": "join", "targets": ["Body1"]}),
        );
        run(&mut s, "solid.fillet", json!({"edges": [[-9.2, 0, 1.6]], "radius": r}));
        run(&mut s, "solid.transform_face", json!({"face": [0, 10, 1.6], "translate": [0, 0, -d]}));
        let z = 1.6 - d;
        let want = ring(z) + PI * 0.64 * (4.2 - d) + fillet;
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), want) < 1e-8, "{d}: {} against {want}", volume(&mut s));
    }
}

/// `offset-face-ring-flat-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): the
/// same ring, its flat moved out by 3. 0.69.0 made and saved the cone, 2687.856441, with no error.
/// Opened, it is shown as saved; the rebuild makes the ring, says it came out differently and
/// keeps the saved one, and Undo shows the ring.
#[test]
fn a_ring_0_69_0_ran_on_as_a_cone_is_a_ring_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-ring-flat-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 2_687.856_440_657_738) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Ring came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), ring(-2.0)) < 1e-9, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `offset-face-barrel-end-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`): the
/// first barrel of [`a_barrel_s_end_moved_out_stays_on_the_barrel`], its end moved out by 0.8, whose
/// wall 0.70.0 ran on straight. Opened, it is shown as saved; the rebuild carries the wall on round,
/// says it came out differently and keeps the saved one, and Undo shows the barrel.
#[test]
fn a_barrel_0_70_0_ran_on_straight_is_a_barrel_when_rebuilt() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-barrel-end-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 6_733.454_720) < 1e-9, "shown as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Barrel came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), 6_733.000_750_859) < 1e-8, "the rebuild: {}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `offset-face-barrel-past-tip-0.70.0.sc`, saved by SolidCraft 0.70.0: a barrel (5 / 8 / 8) whose end
/// was moved out by 3.731, past the tip at 11.431 where its wall meets the axis. Such a move is refused
/// now. Opened, the design is shown as saved; the rebuild keeps that body and says that the move can't
/// be rebuilt.
#[test]
fn a_barrel_0_70_0_moved_past_its_tip_opens_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-barrel-past-tip-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 2_684.056_089_698) < 1e-9, "shown as 0.70.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("The body as it was saved is kept") && said.contains("OffsetFace1 can't be rebuilt in this version"), "{said}");
    assert!(rel(volume(&mut s), 2_684.056_089_698) < 1e-9, "kept as 0.70.0 saved it: {}", volume(&mut s));
}

/// A 30 x 24 x 20 block, its upright edges rounded by `side` and then its top's edges by `top`,
/// or a pocket of that outline, 8 deep in a block, with its floor rounded the same way.
fn rounded_all_round(pocket: bool, side: f64, top: f64) -> Session {
    let mut s = Session::default();
    let (x, y, z, at) = if pocket { (-15.0, -12.0, -2.0, [0.0, -12.0, -8.0]) } else { (0.0, 0.0, 9.0, [15.0, 0.0, 20.0]) };
    if pocket {
        run(&mut s, "solid.box", json!({"corner": [-40, -40, -30], "length": 80, "width": 80, "height": 30, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [x, y, -8], "length": 30, "width": 24, "height": 20, "operation": "cut", "targets": ["A"]}));
    } else {
        run(&mut s, "solid.box", json!({"corner": [x, y, 0], "length": 30, "width": 24, "height": 20, "body_name": "A"}));
    }
    let upright = json!([[x, y, z], [x + 30.0, y, z], [x + 30.0, y + 24.0, z], [x, y + 24.0, z]]);
    run(&mut s, "solid.fillet", json!({"edges": upright, "radius": side}));
    run(&mut s, "solid.fillet", json!({"edges": [at], "radius": top, "tangent_chain": true}));
    s
}

/// The volume of a 30 x 24 outline, its corners rounded by `side`, over a height `h`, less what a
/// round of `top` along one of its rims takes: `(1 - pi / 4) top^2` along the straight parts and,
/// by Pappus, round each corner on the radius of that section's centroid, which lies
/// `(10 - 3 pi) / (12 - 3 pi) top` in from the side.
fn rounded_prism(h: f64, side: f64, top: f64) -> f64 {
    let area = 720.0 - (4.0 - PI) * side * side;
    let section = (1.0 - PI / 4.0) * top * top;
    let in_from_side = (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI) * top;
    let rim = 2.0 * (54.0 - 4.0 * side) + 2.0 * PI * (side - in_from_side);
    area * h - section * rim
}

/// #36429: Transform Face on a face with rounds all round it, whose corners are quarter tori
/// tangent to it, takes the rounds along (#33987): the block drawn at its new height.
/// With the corners carried on round their tubes it left them standing over the moved face,
/// walled off (13022.707 for the block moved in by 1.5).
#[test]
fn a_face_with_rounds_all_round_it_is_not_moved_out_from_under_them() {
    for (side, top, moves) in [(4.5, 3.0, vec![-1.5, -0.3]), (1.5, 1.0, vec![-0.3])] {
        for d in moves {
            let mut s = rounded_all_round(false, side, top);
            run(&mut s, "solid.transform_face", json!({"face": [15.0, 12.0, 20.0], "translate": [0, 0, d]}));
            let want = rounded_prism(20.0 + d, side, top);
            assert!(rel(volume(&mut s), want) < 1e-9, "rounds {side} and {top}, moved {d}: {} against {want}", volume(&mut s));
        }
    }
}

/// #37981: a pocket's floor moved up, out of the body, takes the fillets all round it along, their
/// corners with them, where the move was refused (#36429). The pocket's outline is 30 x 24 with
/// corners of radius `side`; `s` inside it, its area is `30 x 24 - (4 - pi) side^2 - (108 - 2 (4 -
/// pi) side) s + pi s^2`, and over a fillet of radius `foot` the inset is `s = foot - sqrt(foot^2 -
/// z^2)`, which sums to `(1 - pi/4) foot^2`, and squared to `(5/3 - pi/2) foot^3`.
#[test]
fn a_pocket_s_floor_moved_up_takes_the_fillets_all_round_it_along() {
    for (side, foot, up) in [(4.5, 3.0, 0.9), (4.5, 3.0, 1.5), (3.0, 1.0, 0.3)] {
        let mut s = rounded_all_round(true, side, foot);
        run(&mut s, "solid.transform_face", json!({"face": [0.0, 0.0, -8.0], "translate": [0, 0, up]}));
        let pocket = (720.0 - (4.0 - PI) * side * side) * (8.0 - up) - (108.0 - 2.0 * (4.0 - PI) * side) * (1.0 - PI / 4.0) * foot * foot
            + PI * (5.0 / 3.0 - PI / 2.0) * foot * foot * foot;
        let (got, want) = (volume(&mut s), 192_000.0 - pocket);
        assert!(rel(got, want) < 1e-9, "rounds {side} and {foot}, floor up {up}: {got} not {want}");
    }
}

/// The half section of a revolved part whose outer wall is an arc of a little more than half a
/// circle: the wall's start on the end at z 0, a point on it, and its foot at the lower end.
type Lipped = [[f64; 2]; 3];

/// The part of #38230 moved once, and the one moved twice.
const REACHES_PAST: Lipped = [[17.554, 0.0], [21.333, -3.648], [17.947, -7.296]];
const MOVED_TWICE: Lipped = [[11.342, 0.0], [14.341, -2.23], [11.384, -4.46]];

/// The volume of the part of that half section turned by `turn` degrees, its end moved in by `depth`
/// (0: not moved) and the wall past the end left as a lip, so that the wall meets the end on the
/// inside of the arc's top.
///
/// By hand, with the arc's centre `(a, b)` and radius `r` from its three points: the volume is half
/// the turn times the integral of `x^2 dy` along the arc, from its foot at the lower end to the
/// inner meeting. At `x = a + r c`, `y = b + r s`, `t` the angle, the integral is `r F`,
/// `F = a^2 s + a r (t + s c) + r^2 (s - s^3 / 3)`.
fn lipped([p, q, e]: Lipped, turn: f64, depth: f64) -> f64 {
    let square = |[x, y]: [f64; 2]| x * x + y * y;
    let twice = 2.0 * (p[0] * (q[1] - e[1]) + q[0] * (e[1] - p[1]) + e[0] * (p[1] - q[1]));
    let a = (square(p) * (q[1] - e[1]) + square(q) * (e[1] - p[1]) + square(e) * (p[1] - q[1])) / twice;
    let b = (square(p) * (e[0] - q[0]) + square(q) * (p[0] - e[0]) + square(e) * (q[0] - p[0])) / twice;
    let r = square([p[0] - a, p[1] - b]).sqrt();
    let along = |[x, y]: [f64; 2]| {
        let (c, s) = ((x - a) / r, (y - b) / r);
        a * a * s + a * r * (s.det_atan2(c) + s * c) + r * r * (s - s * s * s / 3.0)
    };
    let up = -depth - b;
    let end = if depth == 0.0 { p } else { [a - (r * r - up * up).sqrt(), -depth] };
    turn.to_radians() / 2.0 * r * (along(end) - along(e))
}

/// The part of [`lipped`] with its end where it was drawn.
fn lipped_part([p, q, e]: Lipped, turn: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": p, "through": q, "end": e}));
    run(&mut s, "sketch.line", json!({"points": [e, [0, e[1]]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, e[1]], [0, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], p]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": turn}));
    s
}

/// #38230: a wall that reaches 0.002 past the flat end it stands on. The end moved in leaves the
/// wall past it as a lip.
///
/// The wall ends 1.96 degrees past its top, which was taken for a round that is tangent to the end
/// and was carried on straight, so that only the outside meeting was left: 8376.493 at 1.106.
#[test]
fn an_end_moved_in_below_a_wall_that_reaches_past_it_keeps_the_lip() {
    assert!((lipped(REACHES_PAST, 360.0, 0.0) - 9_697.759).abs() < 1e-3);
    assert!((lipped(REACHES_PAST, 360.0, 1.106) - 8_821.688).abs() < 1e-3);
    for d in [0.1, 1.106] {
        let mut s = lipped_part(REACHES_PAST, "360 deg");
        let (before, after) = (lipped(REACHES_PAST, 360.0, 0.0), lipped(REACHES_PAST, 360.0, d));
        assert!(rel(volume(&mut s), before) < 1e-9, "before: {} against {before}", volume(&mut s));
        run(&mut s, "solid.transform_face", json!({"face": [4.0, 3.0, 0], "translate": [0, 0, d]}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), after) < 1e-9, "{d}: {} against {after}", volume(&mut s));
    }
}

/// #38230: an end moved in twice ends where one move of the whole distance does, the lip kept:
/// 1405.340 at 0.302 and 1194.441 at 1.51.
///
/// The first move leaves the wall a torus held as a B-spline. The second carried that on by a
/// quarter of the turn its tube leaves open, up to z 1.281, short of the end moved to 1.51: only
/// the outside meeting was left, 982.110.
#[test]
fn an_end_moved_in_twice_keeps_the_lip_as_one_move_does() {
    const TURN: f64 = 193.98;
    assert!((lipped(MOVED_TWICE, TURN, 0.302) - 1_405.340).abs() < 1e-3);
    assert!((lipped(MOVED_TWICE, TURN, 1.51) - 1_194.441).abs() < 1e-3);
    for steps in [vec![1.51], vec![0.302, 1.208]] {
        let mut s = lipped_part(MOVED_TWICE, "193.98 deg");
        let mut z = 0.0;
        for d in &steps {
            let at = [-0.414_083_182_411_344_56, 3.377_309_858_162_868, z];
            run(&mut s, "solid.transform_face", json!({"face": at, "translate": [0, 0, d]}));
            z += d;
            let want = lipped(MOVED_TWICE, TURN, z);
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{steps:?} at {z}: {:?}", s.model.results);
            assert!(rel(volume(&mut s), want) < 1e-9, "{steps:?} at {z}: {} against {want}", volume(&mut s));
        }
    }
}

/// #38230, review: a part turned by 300 degrees whose end is moved in twice by about a thousandth of
/// its height keeps the lip: 159.387308 after the first move and 159.367127 after the second. The
/// first move leaves the wall a torus held as a B-spline, and one that is not read as a torus again
/// lost the lip in the second: 151.982276.
#[test]
fn an_end_moved_in_twice_by_a_thousandth_keeps_the_lip() {
    const TURN: f64 = 300.0;
    let part: Lipped = [[2.445_617_143_3, 0.0], [4.886_290_612_5, -0.962_323_065_3], [2.861_723_312_1, -2.630_879_300_8]];
    let mut s = lipped_part(part, "300 deg");
    let mut z = 0.0;
    for (d, by_hand) in [(0.001_339_348_2, 159.387_308), (0.001_291_531_1, 159.367_127)] {
        run(&mut s, "solid.transform_face", json!({"face": [-1.0, 0.5, z], "translate": [0, 0, d]}));
        z += d;
        let want = lipped(part, TURN, z);
        assert!((want - by_hand).abs() < 1e-5, "{want} at {z}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{z}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), want) < 1e-9, "{z}: {} against {want}", volume(&mut s));
    }
}

/// #38230, review: the same after three moves of 0.05 to 0.13 percent of the height, 582.3402 in the
/// end. After two the wall can no longer be carried on as a torus, and is carried on as any B-spline
/// is; left as it was, it no longer met the end, and the last move was refused.
#[test]
fn an_end_moved_in_three_times_by_a_hair_keeps_the_lip() {
    const TURN: f64 = 300.0;
    let part: Lipped = [[3.585_554_043, 0.0], [6.991_399_717, -1.645_692_833], [6.437_180_471, -4.772_323_881]];
    assert!((lipped(part, TURN, 0.011_272_197_277_955_16) - 582.340_2).abs() < 1e-4);
    let mut s = lipped_part(part, "300 deg");
    let mut z = 0.0;
    for d in [0.002_182_150_324_755_171_4, 0.002_708_281_475_011_31, 0.006_381_765_478_188_681] {
        run(&mut s, "solid.transform_face", json!({"face": [-1.0, 0.5, z], "translate": [0, 0, d]}));
        z += d;
        let want = lipped(part, TURN, z);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{z}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), want) < 1e-7, "{z}: {} against {want}", volume(&mut s));
    }
}

/// `offset-face-lip-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`): the part
/// of #38230 with its end moved in by 1.106. 0.69.0 cut the lip off and saved 8376.493, the same
/// integral up to the outside meeting, with no error. Opened, it is shown as saved; the rebuild
/// keeps the lip, says it came out differently and keeps the saved one, and Undo shows the lip.
#[test]
fn a_part_0_69_0_cut_the_lip_off_has_it_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-lip-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 8_376.493).abs() < 1e-3, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let want = lipped(REACHES_PAST, 360.0, 1.106);
    assert!(rel(volume(&mut s), want) < 1e-9, "the rebuild: {} against {want}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
