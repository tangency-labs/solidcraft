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

/// #36429: Transform Face on a face with rounds all round it, whose corners are quarter tori
/// tangent to it, is refused, as up to 0.69.1, and the part stays as it was. With the corners
/// carried on round their tubes too it left them standing over the moved face, walled off
/// (13022.707 for the block moved in by 1.5, where the top sliced off is 12978.987).
#[test]
fn a_face_with_rounds_all_round_it_is_not_moved_out_from_under_them() {
    for (pocket, side, top, moves) in
        [(false, 4.5, 3.0, vec![-1.5, -0.3]), (false, 1.5, 1.0, vec![-0.3]), (true, 4.5, 3.0, vec![-0.9, -1.5]), (true, 3.0, 1.0, vec![-0.3])]
    {
        for d in moves {
            let mut s = rounded_all_round(pocket, side, top);
            let before = volume(&mut s);
            let (face, up) = if pocket { ([0.0, 0.0, -8.0], -d) } else { ([15.0, 12.0, 20.0], d) };
            let e = s.execute("solid.transform_face", &json!({"face": face, "translate": [0, 0, up]}));
            assert!(e.is_err(), "pocket {pocket}, rounds {side} and {top}, moved {d}: {}", volume(&mut s));
            assert!(rel(volume(&mut s), before) < 1e-12, "pocket {pocket}, rounds {side} and {top}, moved {d}");
        }
    }
}

/// #38230: a revolved part whose outer wall is an arc of a little more than half a circle, so that
/// the wall reaches 0.002 past its flat end. The end moved in by `d` leaves the wall past it as a
/// lip: the wall meets the moved end on the inside of the arc's top, not on the outside.
///
/// The wall ends 1.96 degrees past its top, which was taken for a round that is tangent to the end
/// and was carried on straight, so that only the outside meeting was left: 8376.493 at 1.106.
///
/// By hand, with the arc's centre `(a, b)` and radius `r` from its three points: the volume is
/// `pi` times the integral of `x^2 dy` along the arc, from its foot at the lower end to the inner
/// meeting. At `x = a + r c`, `y = b + r s`, `t` the angle, the integral is `r F`,
/// `F = a^2 s + a r (t + s c) + r^2 (s - s^3 / 3)`: 9697.759 before the move, 8821.688 at 1.106.
#[test]
fn an_end_moved_in_below_a_wall_that_reaches_past_it_keeps_the_lip() {
    let [p, q, e]: [[f64; 2]; 3] = [[17.554, 0.0], [21.333, -3.648], [17.947, -7.296]];
    // the circle through the three points
    let square = |[x, y]: [f64; 2]| x * x + y * y;
    let twice = 2.0 * (p[0] * (q[1] - e[1]) + q[0] * (e[1] - p[1]) + e[0] * (p[1] - q[1]));
    let a = (square(p) * (q[1] - e[1]) + square(q) * (e[1] - p[1]) + square(e) * (p[1] - q[1])) / twice;
    let b = (square(p) * (e[0] - q[0]) + square(q) * (p[0] - e[0]) + square(e) * (q[0] - p[0])) / twice;
    let r = square([p[0] - a, p[1] - b]).sqrt();
    let along = |[x, y]: [f64; 2]| {
        let (c, s) = ((x - a) / r, (y - b) / r);
        a * a * s + a * r * (s.det_atan2(c) + s * c) + r * r * (s - s * s * s / 3.0)
    };
    let part = |end: [f64; 2]| PI * r * (along(end) - along(e));
    assert!((part(p) - 9_697.759).abs() < 1e-3, "{}", part(p));
    for d in [0.1, 1.106] {
        let up = -d - b;
        let lipped = part([a - (r * r - up * up).sqrt(), -d]);
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": p, "through": q, "end": e}));
        run(&mut s, "sketch.line", json!({"points": [e, [0, e[1]]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, e[1]], [0, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], p]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "360 deg"}));
        assert!(rel(volume(&mut s), part(p)) < 1e-9, "before: {} against {}", volume(&mut s), part(p));
        run(&mut s, "solid.transform_face", json!({"face": [4.0, 3.0, 0], "translate": [0, 0, d]}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{d}: {:?}", s.model.results);
        assert!(rel(volume(&mut s), lipped) < 1e-9, "{d}: {} against {lipped}", volume(&mut s));
    }
}

/// TEMPORARY (#38230), to be removed after one run: it fails on purpose. The kernel prints what
/// each move carries the wall on to; this gives the volumes after each move, for the end moved in
/// by 1.51 at once and by 0.302 and then 1.208.
///
/// By hand, as above with half the turn in place of `pi`: 1467.047 before, 1405.340 at 0.302, and
/// at 1.51 1194.441 with the lip and 982.110 without. The wall's circle, centre `(12.017, -2.224)`
/// and radius 2.324, crosses the end moved by 1.51 at x 9.805 (the lip's inside) and 14.229.
#[test]
fn probe_an_end_moved_in_twice() {
    let mut found = Vec::new();
    for steps in [vec![1.51], vec![0.302, 1.208]] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [11.342, 0], "through": [14.341, -2.23], "end": [11.384, -4.46]}));
        run(&mut s, "sketch.line", json!({"points": [[11.384, -4.46], [0, -4.46]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, -4.46], [0, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [11.342, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "Z", "angle": "193.98 deg"}));
        let mut z = 0.0;
        for d in &steps {
            let at = [-0.414_083_182_411_344_56, 3.377_309_858_162_868, z];
            let answer = s.execute("solid.transform_face", &json!({"face": at, "translate": [0, 0, d]}));
            z += d;
            found.push(format!("{steps:?} at {z}: {} ({:?})", volume(&mut s), answer.err().map(|e| e.to_string())));
        }
    }
    panic!("{found:#?}");
}
