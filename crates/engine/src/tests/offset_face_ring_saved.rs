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

/// #38156: `offset-cone-top-past-flat-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): a cone of radius 25 to 10, 50 high, cut flat at y = 8, its top moved up by 16. The
/// radius at z is 25 - 0.3 z, so the top leaves the flat at z = 56.667. 0.69.0 walled the gap off
/// and saved 42130.656100 with no error.
///
/// The part is the cone 66 high cut the same way: the disc behind the chord at 8, of area
/// `r^2 (pi - acos(8 / r)) + 8 sqrt(r^2 - 64)`, over the height to 56.667 (Simpson's rule, the
/// height as `h (1 - cos t) / 2` so that the root at the end is smooth), and the frustum of radius
/// 8 to 5.2 above it, 28 / 3 high. Opened, the design is shown as saved; the rebuild says that it
/// came out differently, and Undo shows the right part, the flat and the top under their names.
#[test]
fn a_cone_top_0_69_0_walled_off_past_a_flat_is_right_when_opened() {
    let tip = 17.0 / 0.3;
    let n = 2000_u32;
    let step = PI / f64::from(n);
    let cut: f64 = (0..=n)
        .map(|i| {
            let t = f64::from(i) * step;
            let r: f64 = (25.0 - 0.15 * tip * (1.0 - t.det_cos())).max(8.0);
            let area = r * r * (PI - (8.0 / r).det_acos()) + 8.0 * (r * r - 64.0).sqrt();
            let weight = if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
            weight * area * t.det_sin()
        })
        .sum();
    let right = cut * step / 3.0 * tip / 2.0 + PI * (28.0 / 3.0) / 3.0 * (64.0 + 8.0 * 5.2 + 5.2 * 5.2);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-cone-top-past-flat-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 42_130.656_099_750_88) < 1e-9, "shown as 0.69.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), right) < 1e-8, "the rebuild: {} against {right}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let faces = run(&mut s, "model.faces", json!({"body": "A"}))["faces"].to_string();
    for name in ["F1:side", "F1:top", "F1:bottom", "F2:-y"] {
        assert!(faces.contains(name), "{name}: {faces}");
    }
}
