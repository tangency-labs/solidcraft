use super::*;
use solidcraft_derive::json;

/// #41439: the edge at the foot of a wall on a floor `length` long. A pocket in the floor starts
/// 1.9733 from the edge, so the floor beside the edge is narrower there than the blends of 2.5:
/// each is made with the floor carried on, and kept over the floor's outline, thickened by twice
/// the length of what the blend adds and more. Past some length that sheet could not be thickened and
/// both blends were refused: from 374 mm on by the 0.75.0 release, and from 593 mm on by a program built
/// from the later `main` 2dbb577e677.
///
/// By hand: the two boxes less the pocket, and the blend's section times the length, less what of
/// it stands over the pocket, which stays open.
#[test]
fn a_blend_wider_than_the_floor_beside_a_pocket_builds_on_a_long_part() {
    let (across, from, to, floor) = (2.9592_f64, 1.9733_f64, 1.9733 + 2.0009, 7.5558_f64);
    let size = 2.5_f64;
    // the round's height over the floor `y` from the edge is r - sqrt(r^2 - (r - y)^2); this is
    // what it leaves between there and where it meets the floor
    let left = |y: f64| {
        let u = size - y;
        size * u - (u * (size * size - u * u).sqrt() + size * size * (u / size).det_asin()) / 2.0
    };
    let chamfer = (size * size / 2.0, (size - from) * (size - from) / 2.0);
    let round = (left(0.0), left(from));
    assert!((round.0 - size * size * (1.0 - PI / 4.0)).abs() < 1e-12);
    for length in [300.0, 400.0, 1000.0, 3000.0] {
        for (command, given, (section, over)) in [("solid.chamfer", "distance", chamfer), ("solid.fillet", "radius", round)] {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, -30, 0], "length": length, "width": 30, "height": 10, "operation": "new", "body_name": "S"}),
            );
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": length, "width": 10, "height": 12, "operation": "join"}));
            run(
                &mut s,
                "solid.box",
                json!({"corner": [30.6449, -10.0 - to, floor], "length": across, "width": to - from, "height": 40, "operation": "cut"}),
            );
            let before = length * (300.0 + 120.0) - across * (to - from) * (10.0 - floor);
            let built = volume(&mut s);
            assert!(rel(built, before) < 1e-9, "{length} long: {built} against {before}");
            let mut asked = json!({"edges": [[3, -10, 10]]});
            asked[given] = json!(size);
            run(&mut s, command, asked);
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command}, {length} long: {:?}", s.model.results);
            let want = before + section * length - over * across;
            let got = volume(&mut s);
            assert!(rel(got, want) < 1e-9, "{command}, {length} long: {got} against {want}");
        }
    }
}

/// #41439, beside a pocket that leans in the floor: what the blend adds may not be kept straight over the
/// floor's outline there, since the pocket is open along its own walls. On a part 1000 long such a blend was
/// refused, but only because the floor's sheet could not be thickened, and it stays refused. Where that
/// sheet can be, a chamfer comes out too heavy: on a part 400 long that `main` at 2dbb577e677 builds,
/// by 0.0073 mm³ where the pocket leans by 1 degree, and by 0.0228 where it leans by 3.
///
/// By hand: the two boxes and the blend's section times the length, less the leaning pocket's prism
/// inside them, integrated across the floor apart from the kernel. The part with the blend made before the
/// pocket holds that.
#[test]
fn a_blend_beside_a_leaning_pocket_on_a_long_part_is_right_or_refused() {
    let (hx, hy, deep) = (1.4796, 1.000_45, 2.4442);
    for (lean, wants) in [(1.0_f64, [423_110.109_743_f64, 421_326.760_089]), (3.0, [423_110.092_315, 421_326.759_717])] {
        let (sin, cos) = lean.to_radians().det_sin_cos();
        let origin = [30.6449 + hx, -10.0 - 1.9733 - hy - deep * sin, 10.0 - deep * cos];
        let blends =
            [("solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 2.5})), ("solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 2.5}))];
        for (blend, want) in blends.into_iter().zip(wants) {
            let pocket = [
                ("sketch.create", json!({"plane": {"origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, cos, -sin]}, "name": "H"})),
                ("sketch.line", json!({"points": [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]], "closed": true})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "H", "distance": 10, "operation": "cut", "targets": ["S"]})),
            ];
            let part = |steps: &[(&str, serde_json::Value)]| {
                let mut s = Session::default();
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": [0, -30, 0], "length": 1000, "width": 30, "height": 10, "operation": "new", "body_name": "S"}),
                );
                run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 1000, "width": 10, "height": 12, "operation": "join"}));
                for (id, params) in steps {
                    if let Err(e) = s.execute(id, params) {
                        assert_eq!(*id, blend.0, "{lean} degrees: {e}");
                        return None;
                    }
                }
                Some(volume(&mut s))
            };
            let mut first = vec![blend.clone()];
            first.extend(pocket.clone());
            let alone = part(&first).expect("the blend alone builds");
            assert!((alone - want).abs() < 1e-3, "{} first, {lean} degrees: {alone} against {want}", blend.0);
            let mut last = pocket.to_vec();
            last.push(blend.clone());
            if let Some(got) = part(&last) {
                assert!((got - want).abs() < 1e-3, "{}, {lean} degrees: {got} against {want}", blend.0);
            }
        }
    }
}

/// #41439, beside a low boss with a bore through it that leans: the bore opens in the boss's top and not in
/// the floor, and what the chamfer adds over the boss is kept open straight over the bore as it runs
/// under the floor. A chamfer on a part 1000 long was refused, since the floor's sheet could not be
/// thickened. Where that sheet can be, it comes out too heavy: on a part 300 long that `main` at
/// 9881753cccc builds, by 0.0169 mm³ where the bore leans by 0.1 degree, and by 0.1704 where it leans by 1.
///
/// By hand: the two boxes and the boss, less the pocket and the bore, and the chamfer's section times
/// the length, less what of it stands over the pocket, in the boss, and over its bore along the bore's own
/// axis, integrated apart from the kernel. The part with the chamfer made before the boss holds that.
#[test]
fn a_chamfer_beside_a_low_boss_with_a_leaning_bore_on_a_long_part_is_right_or_refused() {
    for (lean, want) in [(0.0_f64, 430_095.083_022_f64), (0.1, 430_095.082_769), (0.5, 430_095.081_449), (1.0, 430_095.079_073)] {
        let (sin, cos) = lean.to_radians().det_sin_cos();
        let chamfer = [("solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 4.5}))];
        let beside = [
            ("solid.box", json!({"corner": [30.6449, -15, 7.5558], "length": 3, "width": 2, "height": 40, "operation": "cut"})),
            ("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "P"})),
            ("sketch.circle.center", json!({"center": [100, -12], "radius": 1})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "P", "distance": 3, "operation": "join", "targets": ["S"]})),
            // the bore's axis meets the floor's plane in the boss's middle
            (
                "sketch.create",
                json!({"plane": {"origin": [100.0, -12.0 - 9.0 * sin, 10.0 - 9.0 * cos], "x_dir": [1, 0, 0], "y_dir": [0, cos, -sin]}, "name": "B"}),
            ),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 0.6})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "B", "distance": 14, "operation": "cut", "targets": ["S"]})),
        ];
        let part = |steps: &[&[(&str, serde_json::Value)]]| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 1000, "width": 30, "height": 10, "operation": "new", "body_name": "S"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 1000, "width": 10, "height": 12, "operation": "join"}));
            for (id, params) in steps.iter().copied().flatten() {
                if let Err(e) = s.execute(id, params) {
                    assert_eq!(*id, "solid.chamfer", "{lean} degrees: {e}");
                    return None;
                }
            }
            Some(volume(&mut s))
        };
        let first = part(&[&chamfer, &beside]).expect("the chamfer alone builds");
        assert!((first - want).abs() < 1e-5, "chamfer first, {lean} degrees: {first} against {want}");
        let last = part(&[&beside, &chamfer]);
        // (beside a bore that runs straight up it builds)
        assert!(last.is_some() || lean > 0.0, "refused beside a straight bore");
        if let Some(got) = last {
            assert!((got - want).abs() < 1e-5, "{lean} degrees: {got} against {want}");
        }
    }
}

/// #41439, beside a slot with flat walls that leans and breaks through the floor's end: its walls
/// stand on the floor's outer loop, and what the chamfer adds may not be kept straight over the
/// floor's outline there, since the slot is open along its own walls. Such a chamfer was refused,
/// but only because the floor's sheet could not be thickened; with that sheet thickened it came
/// out too heavy, by up to 30 mm³ on the first part here. It stays refused.
///
/// The part with the chamfer made before the slot holds what is right.
#[test]
fn a_chamfer_beside_a_leaning_slot_through_the_end_of_a_long_part_is_right_or_refused() {
    let third = 33.3333_f64;
    let (hx, hy) = (31.8210 / 2.0, 3.3860 / 2.0);
    for (length, lean) in [(1200.0_f64, 4.0_f64), (1200.0, 1.5), (800.0, 4.0), (2000.0, 0.5)] {
        let (sin, cos) = lean.to_radians().det_sin_cos();
        let chamfer = ("solid.chamfer", json!({"edges": [[length / 2.0, -third, third]], "distance": 13.9212}));
        // half of the slot lies outside the part's end at x = 0
        let slot = [
            ("sketch.create", json!({"plane": {"origin": [0.0, -40.3188, 25.6237], "x_dir": [1, 0, 0], "y_dir": [0, cos, -sin]}, "name": "H"})),
            ("sketch.line", json!({"points": [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]], "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "H", "distance": 60, "operation": "cut", "targets": ["S"]})),
        ];
        let part = |steps: &[(&str, serde_json::Value)]| {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, -100, 0], "length": length, "width": 100, "height": third, "operation": "new", "body_name": "S"}),
            );
            run(&mut s, "solid.box", json!({"corner": [0, -third, third], "length": length, "width": third, "height": 40, "operation": "join"}));
            for (id, params) in steps {
                if let Err(e) = s.execute(id, params) {
                    assert_eq!(*id, chamfer.0, "{length} long, {lean} degrees: {e}");
                    return None;
                }
            }
            Some(volume(&mut s))
        };
        let mut first = vec![chamfer.clone()];
        first.extend(slot.clone());
        let want = part(&first).expect("the chamfer alone builds");
        // (the slot takes some of what the chamfer adds, and of the floor)
        let whole = length * (100.0 * third + third * 40.0 + 13.9212 * 13.9212 / 2.0);
        assert!(want < whole - 100.0 && want > whole - 2000.0, "chamfer first, {length} long, {lean} degrees: {want} against {whole}");
        let mut last = slot.to_vec();
        last.push(chamfer.clone());
        if let Some(got) = part(&last) {
            assert!(rel(got, want) < 1e-8, "{length} long, {lean} degrees: {got} against {want}");
        }
    }
}

/// #41439, round the whole foot of a rib with a pocket that leans in the floor beside it: the round is
/// wider than the floor behind the rib, so it is made with the floor carried on and kept over the
/// floor's faces, where the pocket is open along its own walls and not straight up. Such a round was
/// refused, but only because the faces' sheet could not be thickened; with that sheet thickened it
/// came out too heavy, by 0.0244 mm³ on the first part here. It stays refused. Beside a pocket that
/// runs straight up it builds.
///
/// The part with the round made before the pocket holds what is right.
#[test]
fn a_round_of_a_rib_s_foot_beside_a_leaning_pocket_on_a_long_part_is_right_or_refused() {
    let (hx, hy, deep) = (1.4796, 1.000_45, 2.4442);
    for (length, lean) in [(600.0_f64, 3.0_f64), (600.0, 1.0), (1000.0, 3.0), (600.0, 0.0)] {
        let (sin, cos) = lean.to_radians().det_sin_cos();
        let origin = [30.6449 + hx, -10.0 - 1.9733 - hy - deep * sin, 10.0 - deep * cos];
        let round = ("solid.fillet", json!({"edges": [[length / 2.0, -10, 10], [length / 2.0, 0, 10], [0, -5, 10], [length, -5, 10]], "radius": 4}));
        let pocket = [
            ("sketch.create", json!({"plane": {"origin": origin, "x_dir": [1, 0, 0], "y_dir": [0, cos, -sin]}, "name": "H"})),
            ("sketch.line", json!({"points": [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]], "closed": true})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "H", "distance": 10, "operation": "cut", "targets": ["S"]})),
        ];
        let part = |steps: &[(&str, serde_json::Value)]| {
            let mut s = Session::default();
            run(
                &mut s,
                "solid.box",
                json!({"corner": [-10, -30, 0], "length": length + 20.0, "width": 31.5, "height": 10, "operation": "new", "body_name": "S"}),
            );
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": length, "width": 10, "height": 12, "operation": "join"}));
            for (id, params) in steps {
                if let Err(e) = s.execute(id, params) {
                    assert_eq!(*id, round.0, "{length} long, {lean} degrees: {e}");
                    return None;
                }
            }
            Some(volume(&mut s))
        };
        let mut first = vec![round.clone()];
        first.extend(pocket.clone());
        let want = part(&first).expect("the round alone builds");
        // (the round adds to the boxes, and the pocket takes less than its own box away)
        let boxes = (length + 20.0) * 31.5 * 10.0 + length * 10.0 * 12.0;
        assert!(want > boxes && want < boxes + 16.0 * (2.0 * length + 20.0), "round first, {length} long, {lean} degrees: {want} against {boxes}");
        let mut last = pocket.to_vec();
        last.push(round.clone());
        let got = part(&last);
        assert!(got.is_some() || lean > 0.0, "{length} long: refused beside a pocket that runs straight up");
        if let Some(got) = got {
            assert!((got - want).abs() < 1e-3, "{length} long, {lean} degrees: {got} against {want}");
        }
    }
}

/// The same fault in Thicken itself: a small patch made into a long bar, and a plate with a narrow slit in
/// it thickened by 2 mm, were refused as not a closed solid (#41439).
#[test]
fn a_thickened_patch_keeps_corners_that_lie_near_together() {
    let slit = json!([[0, 0], [30, 0], [30, 20], [15.05, 20], [15.05, 5], [15, 5], [15, 20], [0, 20], [0, 0]]);
    for (points, thickness, want) in [(json!([[0, 0], [2, 0], [2, 2], [0, 2], [0, 0]]), 900.0, 3600.0), (slit, 2.0, 2.0 * (600.0 - 0.05 * 15.0))] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": points}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "P"}));
        run(&mut s, "surface.thicken", json!({"bodies": ["P"], "thickness": thickness}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{thickness}: {:?}", s.model.results);
        let m = run(&mut s, "inspect.measure", json!({}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(rel(got, want) < 1e-9, "{thickness}: {got} against {want}");
    }
}
