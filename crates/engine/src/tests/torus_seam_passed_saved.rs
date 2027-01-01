use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// The integral of `f` over `[a, b]` (Simpson).
fn integral(a: f64, b: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 2000;
    let step = (b - a) / f64::from(n);
    let weight = |i: i32| if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
    (0..=n).map(|i| weight(i) * f(a + step * f64::from(i))).sum::<f64>() * step / 3.0
}

/// What the torus about the origin (major 10, minor 2.5) shares with a cylinder of radius 4 from
/// z = -1 to 10 whose axis is `apart` from the torus's. At the distance r = 10 + 2.5 sin t from its
/// axis the torus reaches h = 2.5 cos t above and below z = 0, and the cylinder holds the angle
/// 2 acos((r² + d² - 4²) / 2dr) of that circle, from z = -1 (or -h) to h. The integrand has a kink
/// where h = 1.
fn shared_with_a_cylinder(apart: f64) -> f64 {
    let held = |t: f64| {
        let (r, h) = (10.0 + 2.5 * t.det_sin(), 2.5 * t.det_cos());
        let past = (r * r + apart * apart - 16.0) / (2.0 * apart * r);
        2.0 * past.clamp(-1.0, 1.0).det_acos() * r * (h + h.min(1.0)) * h
    };
    let kink = 0.4_f64.det_acos();
    integral(-FRAC_PI_2, -kink, held) + integral(-kink, kink, held) + integral(kink, FRAC_PI_2, held)
}

/// #37600: the cylinder's wall a hair past the torus's outer equator, a quarter or half a turn round
/// the torus from where its seams meet. The crossings beside the contact were always found there,
/// and looking for them again lost the join and the cut, and gave the torus less the cylinder,
/// 1126.5 mm³, for the 107.2 they share.
#[test]
fn a_cylinder_a_hair_past_a_torus_away_from_its_seam_keeps_the_torus() {
    let (torus, cylinder) = (TAU * PI * 10.0 * 6.25, PI * 16.0 * 11.0);
    // past the equator, turned about the cylinder's own axis, then round the torus
    for (past, turn, place) in [(1.362_339_38e-7, 120.92, 90.0), (3e-8, 90.0, 90.0), (1e-7, 300.0, 90.0), (1.362_339_38e-7, 300.0, 180.0)] {
        let base = [8.5 + past, 0.0, -1.0];
        let shared = shared_with_a_cylinder(base[0]);
        for (operation, want) in [("join", torus + cylinder - shared), ("cut", torus - shared), ("intersect", shared)] {
            let mut s = Session::default();
            run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": 10, "minor": 2.5, "operation": "new", "body_name": "A"}));
            run(&mut s, "solid.cylinder", json!({"base": base, "axis": [0, 0, 1], "radius": 4, "height": 11, "operation": "new", "body_name": "B"}));
            for (angle, origin) in [(turn, base), (place, [0.0; 3])] {
                run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [0, 0, 1], "angle": angle, "origin": origin}));
            }
            run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": operation}));
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1, "{past} {turn} {place} {operation}");
            let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
            assert!((volume - want).abs() < 1e-6 * want, "{past} {turn} {place} {operation}: {volume}, by integration {want}");
        }
    }
}

/// The area two circles of radius `a` and `b` share, their centres `d` apart.
fn shared_area(a: f64, b: f64, d: f64) -> f64 {
    let small = a.min(b);
    if d <= (a - b).abs() {
        return PI * small * small;
    }
    if d >= a + b {
        return 0.0;
    }
    // the chord through both crossings is x from the first centre and half of it is h
    let x = (d * d + a * a - b * b) / (2.0 * d);
    let h = ((a - x) * (a + x)).max(0.0).sqrt();
    let sector = |r: f64, to: f64| r * r * (to / r).clamp(-1.0, 1.0).det_acos();
    sector(a, x) + sector(b, d - x) - d * h
}

/// #37600: near contacts at the torus's seam that built before the crossings beside it were looked
/// for, and were refused with them: a loop left open, faces in the wrong order round an edge, no
/// place there for a face, and a face with material on both sides. They build as they did.
///
/// At the height z = r sin t the torus (R, r) is the ring between the circles R - r cos t and
/// R + r cos t, so what it shares with the cylinder there is the difference of two circles' shares.
#[test]
fn a_cylinder_a_hair_off_a_torus_at_its_seam_still_builds_what_it_did() {
    // torus (major, minor), cylinder (axis from the torus's, radius, from z, height), its turn
    for ((major, minor), (apart, radius, low, height), turn, operation) in [
        ((31.93, 2.5), (30.430_000_01, 4.0, -1.035, 3.45), 0.0, "join"),
        ((12.73, 7.36), (12.129_999_9, 7.96, -0.5, 1.0), 0.0, "cut"),
        ((10.0, 4.3), (11.430_000_016_223_413, 2.87, -4.04, 8.08), 0.0, "join"),
        ((32.51, 18.3), (29.670_000_1, 21.14, -0.3, 1.0), 252.7, "intersect"),
    ] {
        let (major, minor, apart, radius): (f64, f64, f64, f64) = (major, minor, apart, radius);
        let base = [apart, 0.0, low];
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": major, "minor": minor, "operation": "new", "body_name": "A"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": base, "axis": [0, 0, 1], "radius": radius, "height": height, "operation": "new", "body_name": "B"}),
        );
        if turn != 0.0 {
            run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [0, 0, 1], "angle": turn, "origin": base}));
        }
        run(&mut s, "solid.combine", json!({"target": "A", "tools": ["B"], "operation": operation}));

        let held = |t: f64| {
            let wide = minor * t.det_cos();
            (shared_area(major + wide, radius, apart) - shared_area(major - wide, radius, apart)) * wide
        };
        let at = |z: f64| FRAC_PI_2 - (z / minor).clamp(-1.0, 1.0).det_acos();
        let shared = integral(at(low), at(low + height), held);
        let (torus, cylinder) = (TAU * PI * major * minor * minor, PI * radius * radius * height);
        let want = match operation {
            "join" => torus + cylinder - shared,
            "cut" => torus - shared,
            _ => shared,
        };
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{major} {operation}");
        let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
        assert!((volume - want).abs() < 1e-6 * want, "{major} {operation}: {volume}, by integration {want}");
    }
}

/// #37600: the same for Split Body with the cylinder's wall as the tool, its whole surface, so the
/// torus comes apart into what lies inside the endless cylinder and the rest. Split with the
/// crossings beside the seam, the parts were bodies that failed the check.
#[test]
fn a_body_split_by_a_cylinder_a_hair_off_a_torus_at_its_seam_still_splits() {
    // the tube's radius (the torus's major is 10), the cylinder's axis, radius, from z, height, turn
    for (minor, at, (radius, low, height), turn) in [
        (2.5, [9.310_000_1, 0.0], (3.19, -1.764, 5.88), 35.13),
        (2.5, [8.500_000_01, 0.0], (4.0, -0.3, 1.0), 313.1),
        (5.48, [9.595_068_424_927_007, 6.302_781_895_716_27], (4.0, -0.3, 1.0), 35.13),
    ] {
        let (minor, at, radius): (f64, [f64; 2], f64) = (minor, at, radius);
        let base = [at[0], at[1], low];
        let mut s = Session::default();
        run(&mut s, "solid.torus", json!({"center": [0, 0, 0], "major": 10, "minor": minor, "operation": "new", "body_name": "A"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": base, "axis": [0, 0, 1], "radius": radius, "height": height, "operation": "new", "body_name": "B"}),
        );
        run(&mut s, "solid.move", json!({"bodies": ["B"], "axis": [0, 0, 1], "angle": turn, "origin": base}));
        let wall = [at[0] - radius * 0.3_f64.det_cos(), at[1] + radius * 0.3_f64.det_sin(), 0.1];
        run(&mut s, "solid.split_body", json!({"body": "A", "tool": {"body": "B", "point": wall}}));

        let apart = (at[0] * at[0] + at[1] * at[1]).sqrt();
        let inside = integral(-FRAC_PI_2, FRAC_PI_2, |t| {
            let wide = minor * t.det_cos();
            (shared_area(10.0 + wide, radius, apart) - shared_area(10.0 - wide, radius, apart)) * wide
        });
        let torus = TAU * PI * 10.0 * minor * minor;
        let mut want = [inside, torus - inside, PI * radius * radius * height];
        let state = s.model.state();
        let mut made: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect();
        want.sort_by(f64::total_cmp);
        made.sort_by(f64::total_cmp);
        assert_eq!(made.len(), 3, "{at:?}: {made:?}");
        assert!(made.iter().zip(want).all(|(made, want)| (made - want).abs() < 1e-6 * want), "{at:?}: {made:?}, by integration {want:?}");
    }
}

/// `torus-seam-passed-by-turned-cylinder-0.69.0.sc`, saved by SolidCraft 0.69.0: #37600's torus
/// (major 10, minor 2.5) joined with a cylinder (radius 4, z from -1 to 10) whose axis is 8.500002
/// from the torus's, so that its wall is 2e-6 past the outer equator where both of the torus's
/// seams meet. The cylinder is turned 180° about its own axis, so that its own seam is away from
/// there. 0.69.0 saved the cylinder alone, with no message. The design opens as saved, the note
/// says it came out differently, and Undo shows the two joined (the boolean family's pending
/// result version, `boolean-torus-seam-passed-by-cylinder.txt`).
#[test]
fn a_join_a_hair_past_a_torus_seam_saved_by_0_69_0_keeps_the_torus_after_undo() {
    let (major, minor, radius, apart) = (10.0_f64, 2.5_f64, 4.0_f64, 8.500_002_f64);
    // At the distance r = 10 + 2.5 sin t from its axis the torus reaches h = 2.5 cos t above and
    // below z = 0, and the cylinder holds the angle 2 acos((r² + d² - 4²) / 2dr) of that circle,
    // from z = -1 (or -h) to h. The integrand has a kink where h = 1.
    let held = |t: f64| {
        let (r, h) = (major + minor * t.det_sin(), minor * t.det_cos());
        let past = (r * r + apart * apart - radius * radius) / (2.0 * apart * r);
        2.0 * past.clamp(-1.0, 1.0).det_acos() * r * (h + h.min(1.0)) * h
    };
    let kink = (1.0 / minor).det_acos();
    let shared = integral(-FRAC_PI_2, -kink, held) + integral(-kink, kink, held) + integral(kink, FRAC_PI_2, held);
    let (torus, cylinder) = (TAU * PI * major * minor * minor, PI * radius * radius * 11.0);

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/torus-seam-passed-by-turned-cylinder-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({ "path": path }));
    let is = |s: &Session, want: f64, when: &str| {
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1, "{when}: one body");
        let volume = solidcraft_kernel::measure(&state.bodies[0].body).unwrap().volume;
        assert!((volume - want).abs() < 1e-6 * want, "{when}: {volume} vs {want}");
    };
    is(&opened, cylinder, "shown as saved");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    is(&opened, cylinder, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    is(&opened, torus + cylinder - shared, "rebuilt");
}
