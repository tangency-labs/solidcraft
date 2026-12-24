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
/// same. It ran on straight, 1606.447577 against 1581.396332 for a move of 1.6. Transform Face leaves
/// the fillet where it is, on a plain block's flat too, so the flat has a pit down to it round the
/// pin: the ring above the flat less that pit, the pin of radius 0.8 from its old foot down to z -2.6, and
/// the fillet of 0.32 (Pappus: its section's area (1 - pi / 4) r^2, that section's centroid
/// r (10 - 3 pi) / (3 (4 - pi)) out from the pin).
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
        let want = ring(z) - PI * (0.8 + r) * (0.8 + r) * d + PI * 0.64 * 4.2 + fillet;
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
