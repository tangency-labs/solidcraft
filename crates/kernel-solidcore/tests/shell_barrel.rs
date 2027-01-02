//! #2421: shelling a circular-meridian barrel must retain its curved wall through the rim.

// The adapter's own tests and examples, written against the router's name for it.
use cad_geom::det;
use cad_geom::det::DetMath;

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::history::FaceOrigin;
use solidcraft_kernel::*;

const RADIUS: f64 = 24.0;
const CENTRE: f64 = -10.0;
const HALF_HEIGHT: f64 = 13.4;

fn barrel() -> Body {
    let angle = (HALF_HEIGHT / RADIUS).det_asin();
    let end_radius = CENTRE + RADIUS * angle.det_cos();
    let region = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::ZERO, b: Vec2::new(end_radius, 0.0) },
                Seg2::Arc { center: Vec2::new(CENTRE, HALF_HEIGHT), radius: RADIUS, start: -angle, sweep: 2.0 * angle },
                Seg2::Line { a: Vec2::new(end_radius, 2.0 * HALF_HEIGHT), b: Vec2::new(0.0, 2.0 * HALF_HEIGHT) },
                Seg2::Line { a: Vec2::new(0.0, 2.0 * HALF_HEIGHT), b: Vec2::ZERO },
            ],
        },
        holes: vec![],
    };
    let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap()
}

// Integral of pi * (CENTRE + sqrt(r^2 - (z-HALF_HEIGHT)^2))^2.
fn integral(r: f64, z: f64) -> f64 {
    let u = z - HALF_HEIGHT;
    PI * ((CENTRE * CENTRE + r * r) * u - u.det_powi(3) / 3.0 + CENTRE * (u * (r * r - u * u).sqrt() + r * r * (u / r).det_asin()))
}

fn check_volume(body: &Body, lo: f64, hi: f64) {
    let want = integral(RADIUS, 2.0 * HALF_HEIGHT) - integral(RADIUS, 0.0) - (integral(RADIUS - 2.0, hi) - integral(RADIUS - 2.0, lo));
    let volume = measure(body).unwrap().volume;
    assert!((volume - want).abs() < want * 1e-3, "{volume} vs {want}");
}

#[test]
fn shell_of_a_revolved_barrel() {
    let barrel = barrel();
    // The side is the inner (lemon) zone of a spindle torus: SMLib's torus describes only its
    // outer zone, so the side is the exact rational surface of revolution of the arc. Two flat
    // caps and that side; the solid is the closed-form barrel, 14 mm round at mid height (`contains` asks the display mesh, so a margin round it).
    assert_eq!(barrel.face_count(), 3);
    let planes = (0..barrel.face_count()).filter(|i| matches!(face_surface(&barrel, *i), Some(FaceSurface::Plane { .. }))).count();
    assert_eq!(planes, 2, "two caps and the curved side");
    let full = integral(RADIUS, 2.0 * HALF_HEIGHT) - integral(RADIUS, 0.0);
    let volume = measure(&barrel).unwrap().volume;
    assert!((volume - full).abs() < full * 1e-3, "{volume} vs {full}");
    for turn in [0.0, 1.0, 2.5, 4.0] {
        let (c, s) = (det::cos(turn), det::sin(turn));
        assert!(
            barrel.classify_point(Vec3::new(13.8 * c, 13.8 * s, HALF_HEIGHT)).unwrap() == solidcraft_kernel::PointClass::Inside
                && barrel.classify_point(Vec3::new(14.2 * c, 14.2 * s, HALF_HEIGHT)).unwrap() == solidcraft_kernel::PointClass::Outside
        );
    }
    let result = shell(&barrel, &[Vec3::new(0.0, 0.0, 2.0 * HALF_HEIGHT)], 2.0).unwrap();
    assert!(result.validity().is_empty(), "{:?}", result.validity());
    assert_eq!(result.shell_count(), 1);
    let mesh = result.mesh(&crate::MeshTolerance::chord(0.005)).unwrap();
    assert!(mesh.contains(Vec3::new(0.0, 0.0, 1.0)), "closed floor");
    assert!(!mesh.contains(Vec3::new(0.0, 0.0, 3.0)), "open cavity");
    assert!(mesh.contains(Vec3::new(13.0, 0.0, HALF_HEIGHT)), "barrel wall");
    assert!(!mesh.contains(Vec3::new(11.0, 0.0, HALF_HEIGHT)), "inside wall");
    assert!(mesh.contains(Vec3::new(8.0, 0.0, 26.7)), "curved wall reaches the rim without a cylindrical lip cutting it away");
    check_volume(&result, 2.0, 2.0 * HALF_HEIGHT);
    let history = result.history().expect("exact shell face history");
    assert_eq!(history.operands, 1);
    // The inner wall and the inner floor, offsets of the barrel's side and bottom (the top opened).
    assert_eq!(history.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Offset { operand: 0, .. }])).count(), 2);
    let step = step_export(&[&result], "barrel shell").unwrap();
    let imported = step_import(&step).unwrap();
    assert_eq!(imported.bodies.len(), 1);
    let round_trip = &imported.bodies.first().unwrap().body;
    assert!(round_trip.validity().is_empty());
    check_volume(round_trip, 2.0, 2.0 * HALF_HEIGHT);
}

#[test]
fn barrel_shell_opens_either_or_both_caps_and_refuses_a_vanished_cavity() {
    let barrel = barrel();
    for both in [false, true] {
        let mut opened = vec![Vec3::ZERO];
        if both {
            opened.push(Vec3::new(0.0, 0.0, 2.0 * HALF_HEIGHT));
        }
        let result = shell(&barrel, &opened, 2.0).unwrap();
        assert!(result.validity().is_empty());
        let mesh = result.mesh(&crate::MeshTolerance::chord(0.005)).unwrap();
        assert!(!mesh.contains(Vec3::new(0.0, 0.0, 1.0)));
        assert_eq!(mesh.contains(Vec3::new(0.0, 0.0, 25.8)), !both);
        check_volume(&result, 0.0, 2.0 * HALF_HEIGHT - if both { 0.0 } else { 2.0 });
    }
    for thickness in [11.0, 24.0] {
        assert!(shell(&barrel, &[Vec3::ZERO], thickness).is_err());
    }
}

/// Issue #32126: shelling an open box whose cavity is narrow relative to the box size
/// must succeed across scales and placements with exact analytical volume.
#[test]
fn issue_32126_shell_open_narrow_cavity_on_large_block() {
    let cases = [
        ("60k far cavity 0.02", [100_000.0, -200_000.0, 50_000.0], [60_000.0, 40_000.0, 25_000.0], 0.02),
        ("60k origin cavity 0.02", [0.0, 0.0, 0.0], [60_000.0, 40_000.0, 25_000.0], 0.02),
        ("60k far cavity 0.03", [100_000.0, -200_000.0, 50_000.0], [60_000.0, 40_000.0, 25_000.0], 0.03),
        ("60k origin cavity 0.03", [0.0, 0.0, 0.0], [60_000.0, 40_000.0, 25_000.0], 0.03),
        ("60k far cavity 0.04", [100_000.0, -200_000.0, 50_000.0], [60_000.0, 40_000.0, 25_000.0], 0.04),
        ("60k origin cavity 0.04", [0.0, 0.0, 0.0], [60_000.0, 40_000.0, 25_000.0], 0.04),
        ("60k far cavity 0.05", [100_000.0, -200_000.0, 50_000.0], [60_000.0, 40_000.0, 25_000.0], 0.05),
        ("60k origin cavity 0.05", [0.0, 0.0, 0.0], [60_000.0, 40_000.0, 25_000.0], 0.05),
        ("4k far cavity 0.003", [100_000.0, -200_000.0, 50_000.0], [6_000.0, 4_000.0, 2_500.0], 0.003),
        ("4k origin cavity 0.003", [0.0, 0.0, 0.0], [6_000.0, 4_000.0, 2_500.0], 0.003),
    ];
    let mut failures = Vec::new();
    for (label, corner, size, cavity) in cases {
        let [a, b, c] = size;
        let t = 0.5 * (b - cavity);
        let lo = Vec3::new(corner[0], corner[1], corner[2]);
        let hi = Vec3::new(corner[0] + a, corner[1] + b, corner[2] + c);
        let blk = box_solid(lo, hi).unwrap();
        let top = Vec3::new(corner[0] + 0.5 * a, corner[1] + 0.5 * b, corner[2] + c);
        let shelled = match shell(&blk, &[top], t) {
            Ok(s) => s,
            Err(e) => {
                failures.push(format!("{label}: shell failed: {e}"));
                continue;
            }
        };
        let sb = smlib_body(&shelled).unwrap();
        let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
        if !report.is_valid() {
            failures.push(format!("{label}: check failed: {}", report.text));
            continue;
        }
        let full_vol = a * b * c;
        let want_cavity = (a - 2.0 * t) * (b - 2.0 * t) * (c - t);
        let got = sb.volume(1e-7).unwrap();
        let got_cavity = full_vol - got;
        let tol = 1e-6 * want_cavity;
        // Sanity check that an unchanged box cannot pass the cavity-volume bound.
        assert!(want_cavity > tol, "{label}: tolerance {tol} exceeds cavity {want_cavity}");
        if !got.is_finite() || (got_cavity - want_cavity).abs() > tol {
            failures.push(format!("{label}: cavity={got_cavity:.6} vs want={want_cavity:.6} (tol={tol:.6})"));
        }
    }
    assert!(failures.is_empty(), "#32126 failures:\n{}", failures.join("\n"));
}

/// Issue #32354: shelling a part with a large round at scale 1000 far from the origin
/// (100000, -200000, 50000) must not fail `generatrix_on_circle` with
/// "the generatrix is neither proved on its circle nor off it".
#[test]
fn issue_32354_shell_large_round_far_from_origin() {
    // Closed-form volume of a frustum (r0 at z=0, r1 at z=h) whose top rim is rounded by `rho`.
    let rounded_frustum_vol = |r0: f64, r1: f64, h: f64, rho: f64| -> f64 {
        let s = (r0 - r1) / h;
        let theta = s.det_atan();
        let sin_t = theta.det_sin();
        let cos_t = theta.det_cos();
        let rc = r1 - rho * (1.0 - sin_t) / cos_t;
        let zc = h - rho;
        let rt = rc + rho * cos_t;
        let zt = zc + rho * sin_t;
        let frustum = PI * zt / 3.0 * (r0 * r0 + r0 * rt + rt * rt);
        // Integral from theta to pi/2 of pi * (rc + rho * cos u)^2 * rho * cos u du:
        //   int cos u du = 1 - sin_t
        //   int cos^2 u du = (pi/2 - theta)/2 - sin_t*cos_t/2
        //   int cos^3 u du = 2/3 - sin_t + sin_t^3 / 3
        let i1 = 1.0 - sin_t;
        let i2 = 0.5 * (0.5 * PI - theta - sin_t * cos_t);
        let i3 = 2.0 / 3.0 - sin_t + sin_t * sin_t * sin_t / 3.0;
        let cap = PI * rho * (rc * rc * i1 + 2.0 * rc * rho * i2 + rho * rho * i3);
        frustum + cap
    };

    // Closed-form volume of a cylinder (R, h) with bottom rim rounded by `rho`.
    let rounded_cup_vol = |r: f64, h: f64, rho: f64| -> f64 {
        let area = rho * rho * (1.0 - PI / 4.0);
        let moment = rho * rho * rho * (5.0 / 6.0 - PI / 4.0);
        PI * r * r * h - 2.0 * PI * (r * area - moment)
    };

    // Closed-form volume of a box (a x b x c) with 4 upright edges + 4 top edges rounded by `r`.
    let rounded_crown_vol = |a: f64, b: f64, c: f64, r: f64| -> f64 {
        let lower = (a * b - (4.0 - PI) * r * r) * (c - r);
        let upper = (a - 2.0 * r) * (b - 2.0 * r) * r + (a + b - 4.0 * r) * (0.5 * PI) * r * r + (2.0 * PI / 3.0) * r * r * r;
        lower + upper
    };

    // Sanity-check cone_cap closed form against issue #32354's exact value.
    let (r0, r1, h, rho, t) = (30_000.0_f64, 21_000.0_f64, 40_000.0_f64, 12_000.0_f64, 3_000.0_f64);
    let cos_t = ((r0 - r1) / h).det_atan().det_cos();
    let sin_t = ((r0 - r1) / h).det_atan().det_sin();
    let cone_cap_want = rounded_frustum_vol(r0, r1, h, rho) - rounded_frustum_vol(r0 - t / cos_t, r1 - t * (1.0 - sin_t) / cos_t, h - t, rho - t);
    assert!((cone_cap_want - 20_574_874_478_302.67).abs() < 1.0, "{cone_cap_want}");

    let far = Vec3::new(100_000.0, -200_000.0, 50_000.0);
    let mut failures = Vec::new();

    for (pose_name, base) in [("origin", Vec3::ZERO), ("far", far)] {
        // 1. chain.cone_cap.f87c570f6d
        {
            let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(r0, 0.0), Vec2::new(r1, h), Vec2::new(0.0, h)]), holes: vec![] };
            let plane = Plane::new(base, Vec3::X, Vec3::Z).unwrap();
            let body = revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
            let edge_pt = base + Vec3::new(0.6 * r1, 0.8 * r1, h);
            let rounded = fillet(&body, &[edge_pt], rho).unwrap();
            match shell(&rounded, &[base], t) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        failures.push(format!("cone_cap {pose_name}: invalid: {}", report.text));
                    } else {
                        let got = sb.volume(1e-6).unwrap();
                        if !got.is_finite() || (got - cone_cap_want).abs() > 1e-6 * cone_cap_want {
                            failures.push(format!("cone_cap {pose_name}: vol={got:.6} vs want={cone_cap_want:.6}"));
                        }
                    }
                }
                Err(e) => failures.push(format!("cone_cap {pose_name}: shell failed: {e}")),
            }
        }

        // 2 & 3. chain.cup.7783ac64c6 and chain.cup.aa9eef397b
        for (tag, rc, hc, rhoc, tc) in [
            ("cup_r12000", 20_000.0_f64, 30_000.0_f64, 12_000.0_f64, 2_000.0_f64),
            ("cup_r8000", 20_000.0_f64, 30_000.0_f64, 8_000.0_f64, 3_000.0_f64),
        ] {
            let want = rounded_cup_vol(rc, hc, rhoc) - rounded_cup_vol(rc - tc, hc - tc, rhoc - tc);
            let body = cylinder(base, Vec3::Z, rc, hc).unwrap();
            let edge_pt = base + Vec3::new(0.6 * rc, 0.8 * rc, 0.0);
            let rounded = fillet(&body, &[edge_pt], rhoc).unwrap();
            let top = base + Vec3::new(0.0, 0.0, hc);
            match shell(&rounded, &[top], tc) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        failures.push(format!("{tag} {pose_name}: invalid: {}", report.text));
                    } else {
                        let got = sb.volume(1e-6).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-6 * want {
                            failures.push(format!("{tag} {pose_name}: vol={got:.6} vs want={want:.6}"));
                        }
                    }
                }
                Err(e) => failures.push(format!("{tag} {pose_name}: shell failed: {e}")),
            }
        }

        // 4 & 5. chain.crown.6ff0ccc699 and chain.crown.f6100599ff
        for (tag, a, b, c, r, tc) in [
            ("crown_60x40x25", 60_000.0_f64, 40_000.0_f64, 25_000.0_f64, 8_000.0_f64, 2_000.0_f64),
            ("crown_30x30x30", 30_000.0_f64, 30_000.0_f64, 30_000.0_f64, 10_000.0_f64, 4_000.0_f64),
        ] {
            let want = rounded_crown_vol(a, b, c, r) - rounded_crown_vol(a - 2.0 * tc, b - 2.0 * tc, c - tc, r - tc);
            let body = box_solid(base, base + Vec3::new(a, b, c)).unwrap();
            let uprights = [
                base + Vec3::new(0.0, 0.0, 0.5 * c),
                base + Vec3::new(a, 0.0, 0.5 * c),
                base + Vec3::new(0.0, b, 0.5 * c),
                base + Vec3::new(a, b, 0.5 * c),
            ];
            let step1 = fillet(&body, &uprights, r).unwrap();
            let k = r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
            let tops = [
                base + Vec3::new(0.5 * a, 0.0, c),
                base + Vec3::new(0.5 * a, b, c),
                base + Vec3::new(0.0, 0.5 * b, c),
                base + Vec3::new(a, 0.5 * b, c),
                base + Vec3::new(k, k, c),
                base + Vec3::new(a - k, k, c),
                base + Vec3::new(k, b - k, c),
                base + Vec3::new(a - k, b - k, c),
            ];
            let rounded = fillet(&step1, &tops, r).unwrap();
            let bottom = base + Vec3::new(0.5 * a, 0.5 * b, 0.0);
            match shell(&rounded, &[bottom], tc) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        failures.push(format!("{tag} {pose_name}: invalid: {}", report.text));
                    } else {
                        let got = sb.volume(1e-6).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-6 * want {
                            failures.push(format!("{tag} {pose_name}: vol={got:.6} vs want={want:.6}"));
                        }
                    }
                }
                Err(e) => failures.push(format!("{tag} {pose_name}: shell failed: {e}")),
            }
        }
    }

    assert!(failures.is_empty(), "#32354 failures:\n{}", failures.join("\n"));
}

/// SolidCraft #32441: shelling a part with a rounded hole or boss after a STEP round-trip
/// (where the fillet face is a plain analytic torus) must build across walls from `0.71 * R`
/// up to `R` with the exact closed-form volume matching the modelled part.
#[test]
fn issue_32441_shell_after_step_rounded_hole_and_boss() {
    // Volume added to a cylindrical hole of radius `a` by a quarter-torus rim fillet of
    // minor radius `r` (outer rim radius `a + r`).
    let rim_vol = |a: f64, r: f64| -> f64 {
        if r <= 0.0 {
            return 0.0;
        }
        PI * r * r * ((2.0 - 0.5 * PI) * a + (5.0 / 3.0 - 0.5 * PI) * r)
    };
    let boss_rim_removed = |b: f64, r: f64| -> f64 {
        if r <= 0.0 {
            return 0.0;
        }
        PI * r * r * ((2.0 - 0.5 * PI) * b - (5.0 / 3.0 - 0.5 * PI) * r)
    };
    let blind_hole_shell_vol = |round: f64, wall: f64, depth: f64, open_top: bool, open_bottom: bool| -> f64 {
        let a = 5.0_f64;
        let v_outer = 40.0 * 40.0 * 20.0 - PI * a * a * depth - rim_vol(a, round);
        let h_in = 20.0 - if open_top { 0.0 } else { wall } - if open_bottom { 0.0 } else { wall };
        let v_box_in = (40.0 - 2.0 * wall) * (40.0 - 2.0 * wall) * h_in;
        let a_in = a + wall;
        let r_in = (round - wall).max(0.0);
        // When the top face is open, the inner cavity opens at the top face's own hole rim
        // (`radius = a + round`) over the top thickness `wall`, while below `z = 20 - wall`
        // the offset hole has radius `a + wall` and rim round `round - wall`.
        let v_hole_in = PI * a_in * a_in * depth + rim_vol(a_in, r_in) + if open_top { PI * (a + round) * (a + round) * wall } else { 0.0 };
        v_outer - (v_box_in - v_hole_in)
    };

    // Sanity-check exact closed form against #32441's expected volumes.
    assert!((blind_hole_shell_vol(1.0, 0.8, 10.0, false, false) - 5132.801738).abs() < 1e-4);
    assert!((blind_hole_shell_vol(1.0, 1.0, 10.0, false, false) - 6346.53209).abs() < 1e-4);
    assert!((blind_hole_shell_vol(3.0, 1.0, 3.0, false, false) - 6077.6340).abs() < 1e-3);

    let step_roundtrip = |body: &Body| -> Body {
        let step = step_export(&[body], "issue_32441").unwrap();
        let imported = step_import(&step).unwrap();
        assert_eq!(imported.bodies.len(), 1);
        imported.bodies.into_iter().next().unwrap().body
    };

    let make_blind_hole_plate = |round: f64, depth: f64| -> Body {
        let plate = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let cyl = cylinder(Vec3::new(0.0, 0.0, 20.0 - depth), Vec3::Z, 5.0, depth + 1.0).unwrap();
        let holed = boolean(&plate, &cyl, BoolOp::Cut).unwrap().unwrap();
        fillet(&holed, &[Vec3::new(5.0, 0.0, 20.0)], round).unwrap()
    };

    let mut failures = Vec::new();

    // First table from #32441: blind hole (r=5, depth=10), rounds 1, 2, 3, closed shell after STEP.
    for &(round, walls) in
        &[(1.0_f64, &[0.5_f64, 0.7, 0.71, 0.8, 0.99, 1.0][..]), (2.0_f64, &[1.4_f64, 1.41, 1.9, 2.0][..]), (3.0_f64, &[2.1_f64, 2.11, 2.9, 3.0][..])]
    {
        let part = step_roundtrip(&make_blind_hole_plate(round, 10.0));
        for &wall in walls {
            let want = blind_hole_shell_vol(round, wall, 10.0, false, false);
            match shell(&part, &[], wall) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let got = sb.volume(1e-7).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                            failures.push(format!("blind R={round} t={wall}: vol={got:.6} vs want={want:.6}"));
                        }
                    } else {
                        failures.push(format!("blind R={round} t={wall}: invalid: {}", report.text));
                    }
                }
                Err(e) => failures.push(format!("blind R={round} t={wall}: shell failed: {e}")),
            }
        }
    }

    // Second table from #32441: shallow blind hole (r=5, depth=3, round=3), closed shell after STEP.
    // The offset round must continue along its tangent (straight down to the offset floor),
    // matching the modelled result and the smooth limit from round = 2.99.
    {
        let part = step_roundtrip(&make_blind_hole_plate(3.0, 3.0));
        for &wall in &[0.5_f64, 1.0, 1.4] {
            let want = blind_hole_shell_vol(3.0, wall, 3.0, false, false);
            match shell(&part, &[], wall) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let got = sb.volume(1e-7).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                            failures.push(format!("shallow R=3 d=3 t={wall}: vol={got:.6} vs want={want:.6}"));
                        }
                    } else {
                        failures.push(format!("shallow R=3 d=3 t={wall}: invalid: {}", report.text));
                    }
                }
                Err(e) => failures.push(format!("shallow R=3 d=3 t={wall}: shell failed: {e}")),
            }
        }
    }

    // Open-bottom and open-top variants at R=1, t=0.8 after STEP.
    {
        let part = step_roundtrip(&make_blind_hole_plate(1.0, 10.0));
        for (label, open_pt, open_top, open_bottom) in
            [("open-bottom R=1 t=0.8", Vec3::new(0.0, 0.0, 0.0), false, true), ("open-top R=1 t=0.8", Vec3::new(15.0, 15.0, 20.0), true, false)]
        {
            let want = blind_hole_shell_vol(1.0, 0.8, 10.0, open_top, open_bottom);
            match shell(&part, &[open_pt], 0.8) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if report.is_valid() {
                        let got = sb.volume(1e-7).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                            failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                        }
                    } else {
                        failures.push(format!("{label}: invalid: {}", report.text));
                    }
                }
                Err(e) => failures.push(format!("{label}: shell failed: {e}")),
            }
        }
    }

    // Through-hole and round-boss top rim at R=1, t=0.8 after STEP.
    {
        let plate = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let cyl = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 22.0).unwrap();
        let holed = boolean(&plate, &cyl, BoolOp::Cut).unwrap().unwrap();
        let rounded = fillet(&holed, &[Vec3::new(5.0, 0.0, 20.0)], 1.0).unwrap();
        let t = 0.8_f64;
        let v_outer = 40.0 * 40.0 * 20.0 - PI * 25.0 * 20.0 - rim_vol(5.0, 1.0);
        let h_in = 20.0 - 2.0 * t;
        let s_in = 40.0 - 2.0 * t;
        let a_in = 5.0 + t;
        let v_in = s_in * s_in * h_in - PI * a_in * a_in * h_in - rim_vol(a_in, 1.0 - t);
        let want = v_outer - v_in;
        let part = step_roundtrip(&rounded);
        match shell(&part, &[], t) {
            Ok(shelled) => {
                let sb = smlib_body(&shelled).unwrap();
                let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = sb.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                        failures.push(format!("through-hole R=1 t=0.8: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("through-hole R=1 t=0.8: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("through-hole R=1 t=0.8: shell failed: {e}")),
        }
    }
    {
        let plate = box_solid(Vec3::new(-20.0, -20.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let boss = cylinder(Vec3::new(0.0, 0.0, 10.0), Vec3::Z, 6.0, 8.0).unwrap();
        let joined = boolean(&plate, &boss, BoolOp::Union).unwrap().unwrap();
        let rounded = fillet(&joined, &[Vec3::new(6.0, 0.0, 18.0)], 1.0).unwrap();
        let t = 0.8_f64;
        let v_outer = 40.0 * 40.0 * 10.0 + PI * 36.0 * 8.0 - boss_rim_removed(6.0, 1.0);
        let s_in = 40.0 - 2.0 * t;
        let b_in = 6.0 - t;
        let v_in = s_in * s_in * (10.0 - 2.0 * t) + PI * b_in * b_in * 8.0 - boss_rim_removed(b_in, 1.0 - t);
        let want = v_outer - v_in;
        let part = step_roundtrip(&rounded);
        match shell(&part, &[], t) {
            Ok(shelled) => {
                let sb = smlib_body(&shelled).unwrap();
                let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                if report.is_valid() {
                    let got = sb.volume(1e-7).unwrap();
                    if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                        failures.push(format!("boss-top R=1 t=0.8: vol={got:.6} vs want={want:.6}"));
                    }
                } else {
                    failures.push(format!("boss-top R=1 t=0.8: invalid: {}", report.text));
                }
            }
            Err(e) => failures.push(format!("boss-top R=1 t=0.8: shell failed: {e}")),
        }
    }

    assert!(failures.is_empty(), "#32441 failures ({}):\n{}", failures.len(), failures.join("\n"));
}

/// #32555: shelling an open-top rounded-corner plate with a rounded bottom edge and a front
/// slot must build across all `(r, h, wall)` combinations where the closed shell builds,
/// without producing a degenerate/kinked edge (`SmBSplineCurve::Test #11/#12/#13/#14`).
#[test]
fn issue_32555_shell_open_plate_slot_through_rounded_bottom_edge() {
    let l = 60.0_f64;
    let w = 40.0_f64;
    let h_box = 12.0_f64;
    let rc = 8.0_f64;

    // Exact closed-form volume of the top-open shelled plate for any wall `t < rc` (both `t < r`
    // and `t >= r`, and both `h - t >= t` and `h - t < t`).
    let closed_form_vol = |r: f64, h: f64, t: f64| -> f64 {
        let loop_fillet = |len: f64, wid: f64, r_corner: f64, r_bot: f64| -> f64 {
            if r_bot <= 0.0 {
                return 0.0;
            }
            let straight = 2.0 * (len - 2.0 * r_corner) + 2.0 * (wid - 2.0 * r_corner);
            (1.0 - 0.25 * PI) * r_bot * r_bot * straight + PI * r_bot * r_bot * ((2.0 - 0.5 * PI) * r_corner - (5.0 / 3.0 - 0.5 * PI) * r_bot)
        };
        let v_outer = l * w * h_box - (4.0 - PI) * rc * rc * h_box - loop_fillet(l, w, rc, r) - 15.0 * 8.0 * (h_box - h);

        let li = l - 2.0 * t;
        let wi = w - 2.0 * t;
        let hi = h_box - t;
        let rci = rc - t;
        let ri = (r - t).max(0.0);
        let z_slot = (h - t).max(t);
        let dz = (r - z_slot).clamp(0.0, ri);
        let overlap_area = if dz > 0.0 && ri > 0.0 {
            let sq = (ri * ri - dz * dz).max(0.0).sqrt();
            ri * dz - 0.5 * (dz * sq + ri * ri * (dz / ri).min(1.0).det_asin())
        } else {
            0.0
        };
        let v_slot_in = (15.0 + 2.0 * t) * 8.0 * (h_box - z_slot) - overlap_area * (15.0 + 2.0 * t);
        let v_inner = li * wi * hi - (4.0 - PI) * rci * rci * hi - loop_fillet(li, wi, rci, ri) - v_slot_in;
        v_outer - v_inner
    };

    let k = rc * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let mut failures = Vec::new();

    for &(r, h, walls) in &[
        (2.5_f64, 5.0_f64, &[1.5_f64, 2.2, 2.5, 2.8, 3.2][..]),
        (3.0_f64, 5.0_f64, &[1.5_f64, 2.0, 2.001, 2.2, 2.5, 2.8, 3.2][..]),
        (3.25_f64, 5.0_f64, &[1.5_f64, 2.2, 2.5, 2.8, 3.2][..]),
        (3.5_f64, 5.0_f64, &[1.5_f64, 2.2, 2.5, 2.8, 3.2][..]),
        (4.0_f64, 5.0_f64, &[1.5_f64, 2.2, 2.5, 2.8, 3.2][..]),
        (4.0_f64, 6.0_f64, &[1.5_f64, 2.2, 2.5, 2.8, 3.2][..]),
        (4.0_f64, 7.0_f64, &[1.5_f64, 2.2, 2.5, 2.8, 3.2][..]),
        (3.0_f64, 6.0_f64, &[1.5_f64, 2.5, 3.2][..]),
        (5.0_f64, 7.0_f64, &[1.5_f64, 2.5, 3.2][..]),
        (6.0_f64, 8.0_f64, &[1.5_f64, 2.5, 3.2][..]),
    ] {
        let plate = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 12.0)).unwrap();
        let corners = [Vec3::new(-30.0, -20.0, 6.0), Vec3::new(-30.0, 20.0, 6.0), Vec3::new(30.0, -20.0, 6.0), Vec3::new(30.0, 20.0, 6.0)];
        let step1 = fillet(&plate, &corners, rc).unwrap();
        let bottom_loop = [
            Vec3::new(0.0, -20.0, 0.0),
            Vec3::new(0.0, 20.0, 0.0),
            Vec3::new(-30.0, 0.0, 0.0),
            Vec3::new(30.0, 0.0, 0.0),
            Vec3::new(-30.0 + k, -20.0 + k, 0.0),
            Vec3::new(30.0 - k, -20.0 + k, 0.0),
            Vec3::new(-30.0 + k, 20.0 - k, 0.0),
            Vec3::new(30.0 - k, 20.0 - k, 0.0),
        ];
        let step2 = fillet(&step1, &bottom_loop, r).unwrap();
        let slot = box_solid(Vec3::new(-7.5, -24.0, h), Vec3::new(7.5, -12.0, h + 7.0)).unwrap();
        let slotted = boolean(&step2, &slot, BoolOp::Cut).unwrap().unwrap();

        for &wall in walls {
            let want = closed_form_vol(r, h, wall);
            match shell(&slotted, &[Vec3::new(20.0, 10.0, 12.0)], wall) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        failures.push(format!("r={r} h={h} t={wall}: invalid: {}", report.text));
                    } else {
                        let got = sb.volume(1e-6).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                            failures.push(format!("r={r} h={h} t={wall}: vol={got:.6} vs want={want:.6}"));
                        }
                    }
                }
                Err(e) => failures.push(format!("r={r} h={h} t={wall}: shell failed: {e}")),
            }
        }
    }

    assert!(failures.is_empty(), "#32555 failures ({}):\n{}", failures.len(), failures.join("\n"));
}

/// #32553: shelling an open-top rounded-corner plate with a rounded bottom edge and a front slot
/// must build cleanly for walls just past `h - wall = r` (where the offset slot floor cuts
/// slightly into the offset bottom round), rather than failing with `NoRadialCandidate` (status
/// 1001).
#[test]
fn issue_32553_shell_slot_floor_just_past_round_inset() {
    let l = 60.0_f64;
    let w = 40.0_f64;
    let h_box = 12.0_f64;
    let rc = 8.0_f64;

    // Exact closed-form volume of the top-open shelled plate for wall `t < r`.
    let closed_form_vol = |r: f64, h: f64, t: f64| -> f64 {
        let loop_fillet = |len: f64, wid: f64, r_corner: f64, r_bot: f64| -> f64 {
            let straight = 2.0 * (len - 2.0 * r_corner) + 2.0 * (wid - 2.0 * r_corner);
            (1.0 - 0.25 * PI) * r_bot * r_bot * straight + PI * r_bot * r_bot * ((2.0 - 0.5 * PI) * r_corner - (5.0 / 3.0 - 0.5 * PI) * r_bot)
        };
        let v_outer = l * w * h_box - (4.0 - PI) * rc * rc * h_box - loop_fillet(l, w, rc, r) - 15.0 * 8.0 * (h_box - h);

        let li = l - 2.0 * t;
        let wi = w - 2.0 * t;
        let hi = h_box - t;
        let rci = rc - t;
        let ri = r - t;
        let dz = (r - (h - t)).max(0.0);
        let overlap_area = if dz > 0.0 {
            let sq = (ri * ri - dz * dz).sqrt();
            ri * dz - 0.5 * (dz * sq + ri * ri * (dz / ri).det_asin())
        } else {
            0.0
        };
        let v_slot_in = (15.0 + 2.0 * t) * 8.0 * (h_box - (h - t)) - overlap_area * (15.0 + 2.0 * t);
        let v_inner = li * wi * hi - (4.0 - PI) * rci * rci * hi - loop_fillet(li, wi, rci, ri) - v_slot_in;
        v_outer - v_inner
    };

    // Sanity-check closed form against #32553's expected volume at r=4, h=6, t=2.01.
    assert!((closed_form_vol(4.0, 6.0, 2.01) - 8350.6714).abs() < 1e-3);

    let k = rc * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let mut failures = Vec::new();

    for &(r, h, walls) in &[
        (3.5_f64, 5.5_f64, &[2.0_f64, 2.008, 2.009, 2.012][..]),
        (4.0_f64, 6.0_f64, &[2.0_f64, 2.009, 2.0095, 2.01, 2.0105, 2.011][..]),
        (4.5_f64, 6.5_f64, &[2.0_f64, 2.0105, 2.011, 2.012, 2.014][..]),
        (5.0_f64, 7.0_f64, &[2.0_f64, 2.011, 2.012, 2.014][..]),
    ] {
        let plate = box_solid(Vec3::new(-30.0, -20.0, 0.0), Vec3::new(30.0, 20.0, 12.0)).unwrap();
        let corners = [Vec3::new(-30.0, -20.0, 6.0), Vec3::new(-30.0, 20.0, 6.0), Vec3::new(30.0, -20.0, 6.0), Vec3::new(30.0, 20.0, 6.0)];
        let step1 = fillet(&plate, &corners, rc).unwrap();
        let bottom_loop = [
            Vec3::new(0.0, -20.0, 0.0),
            Vec3::new(0.0, 20.0, 0.0),
            Vec3::new(-30.0, 0.0, 0.0),
            Vec3::new(30.0, 0.0, 0.0),
            Vec3::new(-30.0 + k, -20.0 + k, 0.0),
            Vec3::new(30.0 - k, -20.0 + k, 0.0),
            Vec3::new(-30.0 + k, 20.0 - k, 0.0),
            Vec3::new(30.0 - k, 20.0 - k, 0.0),
        ];
        let step2 = fillet(&step1, &bottom_loop, r).unwrap();
        let slot = box_solid(Vec3::new(-7.5, -24.0, h), Vec3::new(7.5, -12.0, h + 7.0)).unwrap();
        let slotted = boolean(&step2, &slot, BoolOp::Cut).unwrap().unwrap();

        for &wall in walls {
            let want = closed_form_vol(r, h, wall);
            match shell(&slotted, &[Vec3::new(20.0, 10.0, 12.0)], wall) {
                Ok(shelled) => {
                    let sb = smlib_body(&shelled).unwrap();
                    let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
                    if !report.is_valid() {
                        failures.push(format!("r={r} h={h} t={wall}: invalid: {}", report.text));
                    } else {
                        let got = sb.volume(1e-6).unwrap();
                        if !got.is_finite() || (got - want).abs() > 1e-5 * want {
                            failures.push(format!("r={r} h={h} t={wall}: vol={got:.6} vs want={want:.6}"));
                        }
                    }
                }
                Err(e) => failures.push(format!("r={r} h={h} t={wall}: shell failed: {e}")),
            }
        }
    }

    assert!(failures.is_empty(), "#32553 failures ({}):\n{}", failures.len(), failures.join("\n"));
}

/// The inside rounds of #30027: rounds a hair larger than the wall, so the shell's inset leaves an
/// inside round of radius `d` (1e-6 to 1e-4), at scale 1 at the origin.
const INSIDE_ROUNDS_30027: [f64; 11] = [1e-6, 2e-6, 5e-6, 1e-5, 1.5e-5, 2e-5, 3e-5, 4e-5, 5e-5, 8e-5, 1e-4];

/// Shells the `rounded` body and checks it against the closed-form volume `want`. #30027 accepts the inside
/// round kept or closed to the sharp corner, which differ by at most (1 - π/4)·d²·54 (1.2e-7 mm³
/// at d = 1e-4); SMLib's volume at relative accuracy 1e-8 (2e-4 mm³ here) with a bound of 1e-7 of
/// the volume (2e-3 mm³) takes both. The block's topology and radii are checked separately.
fn shell_30027<E: std::fmt::Display>(
    tag: &str,
    rounded: std::result::Result<Body, E>,
    open: Vec3,
    wall: f64,
    want: f64,
    failures: &mut Vec<String>,
) -> Option<Body> {
    let body = match rounded {
        Ok(body) => body,
        Err(e) => {
            failures.push(format!("{tag}: round failed: {e}"));
            return None;
        }
    };
    match shell(&body, &[open], wall) {
        Ok(shelled) => {
            let sb = smlib_body(&shelled).unwrap();
            let report = sb.check(solidcraft_smlib::CheckLevel::All).unwrap();
            if !shelled.validity().is_empty() || !report.is_valid() {
                failures.push(format!("{tag}: invalid: {:?} {}", shelled.validity(), report.text.lines().next().unwrap_or("")));
            } else {
                let got = sb.volume(1e-8).unwrap();
                if !got.is_finite() || (got - want).abs() > 1e-7 * want {
                    failures.push(format!("{tag}: vol={got:.9} vs want={want:.9}"));
                } else {
                    println!("{tag}: built {got:.9}");
                    return Some(shelled);
                }
            }
        }
        Err(e) => failures.push(format!("{tag}: shell failed: {e}")),
    }
    None
}

/// Issue #30027 (its own script): a 60 x 40 x 25 block with one top edge rounded 3 + d, hollowed
/// to walls 3 with the bottom open, so the cavity's top edge keeps a round of radius d. By hand,
/// 60000 - (1 - π/4)·r²·60 less the cavity 54·34·22 - (1 - π/4)(r - 3)²·54.
#[test]
fn issue_30027_shell_one_round_a_hair_larger_than_the_wall() {
    let k = 1.0 - 0.25 * PI;
    let want = |r: f64| 60_000.0 - k * r * r * 60.0 - (54.0 * 34.0 * 22.0 - k * (r - 3.0) * (r - 3.0) * 54.0);
    // The issue's hand values for rounds 3, 3.00002 and 3.0001.
    assert!((want(3.0) - 19492.115008235).abs() < 1e-8);
    assert!((want(3.00002) - 19492.113463101).abs() < 1e-8);
    assert!((want(3.0001) - 19492.107282556).abs() < 1e-8);
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
    let mut failures = Vec::new();
    for d in INSIDE_ROUNDS_30027 {
        let rounded = fillet(&block, &[Vec3::new(30.0, 0.0, 25.0)], 3.0 + d);
        shell_30027(&format!("one edge d={d:e}"), rounded, Vec3::new(30.0, 20.0, 0.0), 3.0, want(3.0 + d), &mut failures);
    }
    assert!(failures.is_empty(), "#30027 one edge, {} of {} refused or wrong:\n{}", failures.len(), INSIDE_ROUNDS_30027.len(), failures.join("\n"));
}

/// The rounded block has six outer faces, one bottom rim face, and five cavity walls.
/// Its outer edges and vertices number 15 and 10 (three edges and two vertices more
/// than a sharp box). The sharp cavity contributes 12 edges and 8 vertices. A retained
/// inner round adds its cylinder, three edges, and two vertices to that cavity.
#[test]
fn issue_30027_shell_keeps_the_outside_round_and_resolves_the_inside() {
    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
    for (d, keeps_inside) in [(2e-5, false), (8e-5, true), (1e-4, true)] {
        let rounded = fillet(&block, &[Vec3::new(30.0, 0.0, 25.0)], 3.0 + d).unwrap();
        let body = shell(&rounded, &[Vec3::new(30.0, 20.0, 0.0)], 3.0).unwrap();
        let expected = if keeps_inside { (13, 30, 20, 1) } else { (12, 27, 18, 1) };
        assert_eq!((body.face_count(), body.edge_count(), body.vertex_count(), body.shell_count()), expected, "topology at d={d:e}");
        let cylinder_count = |r: f64| {
            (0..body.face_count())
                .filter(|&i| matches!(face_surface(&body, i), Some(FaceSurface::Cylinder { radius, .. }) if (radius - r).abs() < 1e-9))
                .count()
        };
        assert_eq!(cylinder_count(3.0 + d), 1, "outer cylinder at d={d:e}");
        assert_eq!(cylinder_count(d), usize::from(keeps_inside), "inner cylinder at d={d:e}");
    }
}

/// The crown of #30027 at scale `s`: a 60s x 40s x 25s block, its uprights rounded 8s, the loop
/// around its top rounded rho, open at the bottom, wall t. What a round rb takes off the top loop
/// of a rounded rectangle (l x w, corners rc) is (1 - π/4)·rb² along the straight edges and the
/// ring of revolution at each corner.
fn crown_30027(s: f64, rho: f64, t: f64) -> f64 {
    let k = 1.0 - 0.25 * PI;
    let loop_round = |l: f64, w: f64, rc: f64, rb: f64| {
        k * rb * rb * (2.0 * (l - 2.0 * rc) + 2.0 * (w - 2.0 * rc)) + PI * rb * rb * ((2.0 - 0.5 * PI) * rc - (5.0 / 3.0 - 0.5 * PI) * rb)
    };
    let (a, b, c, rc) = (60.0 * s, 40.0 * s, 25.0 * s, 8.0 * s);
    let outer = (a * b - (4.0 - PI) * rc * rc) * c - loop_round(a, b, rc, rho);
    let inner = ((a - 2.0 * t) * (b - 2.0 * t) - (4.0 - PI) * (rc - t) * (rc - t)) * (c - t) - loop_round(a - 2.0 * t, b - 2.0 * t, rc - t, rho - t);
    outer - inner
}

/// A cylinder (radius, height) with its bottom rim rounded rho: the ring the round takes off,
/// revolved, has area (1 - π/4)·rho² and moment rho³·(5/6 - π/4) from the side.
fn cup_30027(radius: f64, h: f64, rho: f64) -> f64 {
    let k = 1.0 - 0.25 * PI;
    PI * radius * radius * h - 2.0 * PI * (radius * k * rho * rho - rho * rho * rho * (5.0 / 6.0 - 0.25 * PI))
}

/// A frustum (r0 at z = 0, r1 at z = h) with its top rim rounded rho.
fn frustum_30027(r0: f64, r1: f64, h: f64, rho: f64) -> f64 {
    let theta = ((r0 - r1) / h).det_atan();
    let (sin_t, cos_t) = (theta.det_sin(), theta.det_cos());
    let rc = r1 - rho * (1.0 - sin_t) / cos_t;
    let zc = h - rho;
    let rt = rc + rho * cos_t;
    let zt = zc + rho * sin_t;
    let i1 = 1.0 - sin_t;
    let i2 = 0.5 * (0.5 * PI - theta - sin_t * cos_t);
    let i3 = 2.0 / 3.0 - sin_t + sin_t * sin_t * sin_t / 3.0;
    PI * zt / 3.0 * (r0 * r0 + r0 * rt + rt * rt) + PI * rho * (rc * rc * i1 + 2.0 * rc * rho * i2 + rho * rho * i3)
}

/// The cone cap of #30027 at scale `s`: the frustum r0 = 30s, r1 = 21s, h = 40s with its top rim
/// rounded 2s + d, hollowed to walls 2s with the bottom open, so the inside round is d.
fn cone_cap_30027(s: f64, d: f64) -> f64 {
    let (r0, r1, hc, tc) = (30.0 * s, 21.0 * s, 40.0 * s, 2.0 * s);
    let theta = ((r0 - r1) / hc).det_atan();
    frustum_30027(r0, r1, hc, tc + d) - frustum_30027(r0 - tc / theta.det_cos(), r1 - tc * (1.0 - theta.det_sin()) / theta.det_cos(), hc - tc, d)
}

/// Issue #30027 at scale 1000 (cads-last-stand `chain.crown.1c0765824e`, `chain.cup.49e6540ea9`,
/// `chain.cone_cap.a46637de78`): the crown, cup and cone cap 1000 times as large, each round
/// 1e-4 larger than the wall, so the cavity keeps an inside round of radius 1e-4 on a part tens of
/// metres across. The crown is a 60000 x 40000 x 25000 block with its uprights rounded 8000 and the
/// loop around its top 3000.0001, hollowed to walls 3000 with the bottom open.
///
/// The kept round shows in the topology (faces, edges, vertices, shells). The cup and the cone cap
/// have three faces outside (wall, round, end), three inside and the rim: 7 faces, 6 circles and 4
/// seams (10 edges), a vertex on each circle (6); sharp inside, 6 faces. The crown has 17 faces
/// outside (top, 4 straight rounds and 4 corner rounds, 4 uprights, 4 sides), 17 inside and the
/// rim: 35 faces; on each side five loops of 8 edges (the top's, between the straight and corner
/// rounds, under the rounds, the uprights' 8 vertical edges, the rim's), 80 edges, and three
/// loops of 8 vertices, 48; sharp inside, 27 faces. The kept round's faces are its kind of
/// radius 1e-4: the cup's and the cone cap's one torus, the crown's four corner tori and four
/// straight rounds, each a cylinder or the spline the kernel holds it as.
#[test]
fn issue_30027_shell_parts_at_scale_1000_with_a_round_a_hair_larger_than_the_wall() {
    let (crown, cup, cone_cap) = (
        crown_30027(1000.0, 3000.0001, 3000.0),
        cup_30027(20_000.0, 30_000.0, 3000.0001) - cup_30027(17_000.0, 27_000.0, 1e-4),
        cone_cap_30027(1000.0, 1e-4),
    );
    // The corpus's exact volumes.
    assert!((crown - 18_355_048_041_416.333).abs() < 1e-1, "{crown}");
    assert!((cup - 12_950_687_402_551.517).abs() < 1e-1, "{cup}");
    assert!((cone_cap - 14_855_092_364_045.781).abs() < 1e-1, "{cone_cap}");
    let mut failures = Vec::new();
    let cylinder_body = cylinder(Vec3::ZERO, Vec3::Z, 20_000.0, 30_000.0).unwrap();
    let rounded = fillet(&cylinder_body, &[Vec3::new(12_000.0, 16_000.0, 0.0)], 3000.0001);
    let keeps = |tag: &str, shelled: Option<Body>, want: (usize, usize, usize, usize), rounds: (usize, usize), failures: &mut Vec<String>| {
        if let Some(b) = shelled {
            let got = (b.face_count(), b.edge_count(), b.vertex_count(), b.shell_count());
            if got != want {
                failures.push(format!("{tag}: topology {got:?}, want {want:?} with the inside round kept"));
            }
            // (tori of minor radius 1e-4, cylinders of radius 1e-4 or splines)
            let near = |r: f64| (r - 1e-4).abs() <= 1e-10;
            let mut found = (0, 0);
            for i in 0..b.face_count() {
                match face_surface(&b, i) {
                    Some(FaceSurface::Torus { minor, .. }) if near(minor) => found.0 += 1,
                    Some(FaceSurface::Cylinder { radius, .. }) if near(radius) => found.1 += 1,
                    None => found.1 += 1,
                    _ => {}
                }
            }
            if found != rounds {
                failures.push(format!("{tag}: inside round faces {found:?}, want {rounds:?}"));
            }
        }
    };
    let shelled = shell_30027("cup at scale 1000, d=1e-4", rounded, Vec3::new(0.0, 0.0, 30_000.0), 3000.0, cup, &mut failures);
    keeps("cup at scale 1000", shelled, (7, 10, 6, 1), (1, 0), &mut failures);
    let region = Region2 {
        outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(30_000.0, 0.0), Vec2::new(21_000.0, 40_000.0), Vec2::new(0.0, 40_000.0)]),
        holes: vec![],
    };
    let frustum_body = revolve(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    let rounded = fillet(&frustum_body, &[Vec3::new(12_600.0, 16_800.0, 40_000.0)], 2000.0001);
    let shelled = shell_30027("cone_cap at scale 1000, d=1e-4", rounded, Vec3::ZERO, 2000.0, cone_cap, &mut failures);
    keeps("cone_cap at scale 1000", shelled, (7, 10, 6, 1), (1, 0), &mut failures);
    let block = box_solid(Vec3::ZERO, Vec3::new(60_000.0, 40_000.0, 25_000.0)).unwrap();
    let uprights = [
        Vec3::new(0.0, 0.0, 12_500.0),
        Vec3::new(60_000.0, 0.0, 12_500.0),
        Vec3::new(0.0, 40_000.0, 12_500.0),
        Vec3::new(60_000.0, 40_000.0, 12_500.0),
    ];
    let tops = [
        Vec3::new(30_000.0, 0.0, 25_000.0),
        Vec3::new(30_000.0, 40_000.0, 25_000.0),
        Vec3::new(0.0, 20_000.0, 25_000.0),
        Vec3::new(60_000.0, 20_000.0, 25_000.0),
        Vec3::new(3_200.0, 1_600.0, 25_000.0),
        Vec3::new(3_200.0, 38_400.0, 25_000.0),
        Vec3::new(56_800.0, 1_600.0, 25_000.0),
        Vec3::new(56_800.0, 38_400.0, 25_000.0),
    ];
    let rounded = fillet(&fillet(&block, &uprights, 8_000.0).unwrap(), &tops, 3000.0001);
    let shelled = shell_30027("crown at scale 1000, d=1e-4", rounded, Vec3::new(30_000.0, 20_000.0, 0.0), 3_000.0, crown, &mut failures);
    keeps("crown at scale 1000", shelled, (35, 80, 48, 1), (4, 4), &mut failures);
    assert!(failures.is_empty(), "#30027 at scale 1000, {} of 3 refused or wrong:\n{}", failures.len(), failures.join("\n"));
}

/// Issue #30027's corpus parts (cads-last-stand `chain.tray`, `chain.cup`, `chain.cone_cap`,
/// `chain.crown` with the round `eps` over the wall), shelled with the inside round of radius d.
/// Each closed form is checked against the corpus's exact volume at d = 2e-5 (the tray's less
/// the hole of radius 5 the corpus drills afterwards).
#[test]
fn issue_30027_shell_corpus_parts_with_a_round_a_hair_larger_than_the_wall() {
    // A 60 x 40 x 25 block with its four upright edges rounded r, open at the top, wall t.
    let tray =
        |r: f64, t: f64| (2400.0 - (4.0 - PI) * r * r) * 25.0 - ((60.0 - 2.0 * t) * (40.0 - 2.0 * t) - (4.0 - PI) * (r - t) * (r - t)) * (25.0 - t);
    let cup = cup_30027;
    let crown = |rho: f64, t: f64| crown_30027(1.0, rho, t);
    let (r0, r1, hc, tc) = (30.0_f64, 21.0_f64, 40.0_f64, 2.0_f64);
    let cone_cap = |d: f64| cone_cap_30027(1.0, d);
    // The corpus's exact volumes at d = 2e-5.
    assert!((tray(3.00002, 3.0) - 75.0 * PI - 19_179.236_322_815_4).abs() < 1e-8);
    assert!((cup(20.0, 30.0, 3.00002) - cup(17.0, 27.0, 2e-5) - 12_950.684_344_439_123).abs() < 1e-8);
    assert!((cone_cap(2e-5) - 14_855.091_073_893_107).abs() < 1e-8);
    assert!((crown(3.00002, 3.0) - 18_355.043_430_476_79).abs() < 1e-8);

    let block = box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 25.0)).unwrap();
    let uprights = [Vec3::new(0.0, 0.0, 12.5), Vec3::new(60.0, 0.0, 12.5), Vec3::new(0.0, 40.0, 12.5), Vec3::new(60.0, 40.0, 12.5)];
    let cylinder_body = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 30.0).unwrap();
    let region = Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(r0, 0.0), Vec2::new(r1, hc), Vec2::new(0.0, hc)]), holes: vec![] };
    let frustum_body = revolve(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI).unwrap().pop().unwrap();
    let crown_uprights = fillet(&block, &uprights, 8.0).unwrap();
    let crown_tops = [
        Vec3::new(30.0, 0.0, 25.0),
        Vec3::new(30.0, 40.0, 25.0),
        Vec3::new(0.0, 20.0, 25.0),
        Vec3::new(60.0, 20.0, 25.0),
        Vec3::new(3.2, 1.6, 25.0),
        Vec3::new(3.2, 38.4, 25.0),
        Vec3::new(56.8, 1.6, 25.0),
        Vec3::new(56.8, 38.4, 25.0),
    ];
    let mut failures = Vec::new();
    for d in INSIDE_ROUNDS_30027 {
        let rounded = fillet(&block, &uprights, 3.0 + d);
        shell_30027(&format!("tray d={d:e}"), rounded, Vec3::new(52.5, 20.0, 25.0), 3.0, tray(3.0 + d, 3.0), &mut failures);
        let rounded = fillet(&cylinder_body, &[Vec3::new(12.0, 16.0, 0.0)], 3.0 + d);
        shell_30027(&format!("cup d={d:e}"), rounded, Vec3::new(0.0, 0.0, 30.0), 3.0, cup(20.0, 30.0, 3.0 + d) - cup(17.0, 27.0, d), &mut failures);
        let rounded = fillet(&frustum_body, &[Vec3::new(12.6, 16.8, 40.0)], tc + d);
        shell_30027(&format!("cone_cap d={d:e}"), rounded, Vec3::ZERO, tc, cone_cap(d), &mut failures);
        let rounded = fillet(&crown_uprights, &crown_tops, 3.0 + d);
        shell_30027(&format!("crown d={d:e}"), rounded, Vec3::new(30.0, 20.0, 0.0), 3.0, crown(3.0 + d, 3.0), &mut failures);
    }
    assert!(
        failures.is_empty(),
        "#30027 corpus parts, {} of {} refused or wrong:\n{}",
        failures.len(),
        4 * INSIDE_ROUNDS_30027.len(),
        failures.join("\n")
    );
}

/// A G2 corner leaves the round beside a joined box as one piece. The box face that cut the
/// round is an end of that piece, but the piece runs out past the face, so the face's wall
/// does not hold it. A 1 mm shell open at the bottom has to offset the round (radius 4 to 3)
/// rather than refuse it as a collapse.
#[test]
fn a_shell_keeps_a_g2_round_a_joined_box_does_not_hold() {
    let plate = box_solid(Vec3::new(-33.0, -14.0, 0.0), Vec3::new(33.0, 14.0, 10.0)).unwrap();
    let edges = [
        Vec3::new(33.0, -14.0, 5.0),
        Vec3::new(0.0, -14.0, 10.0),
        Vec3::new(33.0, 0.0, 10.0),
        Vec3::new(33.0, 14.0, 5.0),
        Vec3::new(0.0, 14.0, 10.0),
        Vec3::new(-33.0, 0.0, 10.0),
        Vec3::new(-33.0, -14.0, 5.0),
        Vec3::new(-33.0, 14.0, 5.0),
    ];
    let rounded = fillet_g2_corners(&plate, &edges, 4.0, &[]).unwrap();
    let block = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
    let joined = boolean(&rounded, &block, BoolOp::Union).unwrap().unwrap();
    let open = [Vec3::new(-20.0, 0.0, 0.0)];
    let shelled = shell(&joined, &open, 1.0).unwrap_or_else(|e| panic!("1 mm shell: {e}"));
    assert!(shelled.validity().is_empty(), "{:?}", shelled.validity());
    let radius = |body: &Body, want: f64| {
        (0..body.face_count()).any(|i| matches!(face_surface(body, i), Some(FaceSurface::Cylinder { radius, .. }) if (radius - want).abs() < 1e-6))
    };
    assert!(radius(&shelled, 4.0), "outer round of radius 4");
    assert!(radius(&shelled, 3.0), "inner offset of that round, radius 3");
    let before = measure(&joined).unwrap().volume;
    let after = measure(&shelled).unwrap().volume;
    assert!(after < before && after > 0.0, "shell volume {after} from {before}");
    // The cavity opens through the bottom: a point in the plate, half a millimetre up, is outside.
    assert_eq!(shelled.classify_point(Vec3::new(-20.0, 0.0, 0.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
    // A wall thicker than the G2 corner is still refused as a fold, not as a collapse of the round.
    let thick = shell(&joined, &open, 1.5).unwrap_err().to_string();
    assert!(!thick.contains("collapses"), "{thick}");
}

/// #42861's part: the cubic Bezier (8.10296242787002, 0), (a, 13.084311217820886), (a, 29.19404257183763),
/// (8.10296242787002, 40) with a = -2.1124947085933585 (a neck of radius 0.441369575522486 at z = 20), and, given
/// `upper`, a second such cubic from z 40 to 80 (a second neck at z 60), closed by the axis and revolved whole; cut below
/// z = `lo` and, given, above z = `hi`.
fn hourglass_42861(upper: bool, lo: f64, hi: Option<f64>) -> Body {
    let p = Vec2::new;
    let (r, a) = (8.10296242787002, -2.1124947085933585);
    let neck = |z0: f64| Seg2::Cubic { p0: p(r, z0), p1: p(a, z0 + 13.084311217820886), p2: p(a, z0 + 29.19404257183763), p3: p(r, z0 + 40.0) };
    let top = if upper { 80.0 } else { 40.0 };
    let mut segs = vec![neck(0.0)];
    if upper {
        segs.push(neck(40.0));
    }
    segs.extend([
        Seg2::Line { a: p(r, top), b: p(0.0, top) },
        Seg2::Line { a: p(0.0, top), b: Vec2::ZERO },
        Seg2::Line { a: Vec2::ZERO, b: p(r, 0.0) },
    ]);
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let whole = build::revolve_whole_sides(&plane, &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI, &|_, _| false).unwrap().pop().unwrap();
    let e = 20.0;
    let below = box_solid(Vec3::new(-e, -e, -1.0), Vec3::new(e, e, lo)).unwrap();
    let mut part = boolean(&whole, &below, BoolOp::Cut).unwrap().unwrap();
    if let Some(hi) = hi {
        let above = box_solid(Vec3::new(-e, -e, hi), Vec3::new(e, e, top + 1.0)).unwrap();
        part = boolean(&part, &above, BoolOp::Cut).unwrap().unwrap();
    }
    part
}

/// The largest body tolerance the volumes below are bounded with (mm): the shells keep 2e-5, and a looser one fails, so
/// the bound cannot loosen unseen.
const TOLERANCE_42861: f64 = 2e-5;

/// `body` is a valid solid whose volume is `want` within its tolerance over `area`, an upper bound on the area of its
/// cavity's revolved wall (the offset surface, the one surface made within the tolerance). The bound is what the
/// tolerance allows, about 3.8e-3 mm^3 at the largest area here; the errors measured are far under it: 9.1e-6 (the
/// hourglass cut at 28 and 29), 5e-6 (the dome) and 3e-10 (the stem).
fn assert_volume_42861(what: &str, body: &Body, want: f64, area: f64) {
    assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
    let t = body.tolerance();
    assert!(t <= TOLERANCE_42861, "{what}: tolerance {t}");
    let v = measure(body).unwrap().volume;
    assert!((v - want).abs() <= t * area, "{what}: {v} against {want}");
}

/// The wall is refused for passing the axis, naming a point and the least radius `limit` of the face on the displaced
/// side over the stretch its offset keeps behind the axis (the radius is found by sampling: within 1e-3).
fn assert_passes_axis_42861(what: &str, made: Result<Body>, limit: f64) {
    match made {
        Err(KernelError::WallFolds { largest: Some(largest), at: Some(_), .. }) => {
            assert!((largest - limit).abs() < 1e-3, "{what}: names {largest}, not {limit}");
        }
        other => panic!("{what}: {:?}", other.map(|b| measure(&b).map(|m| m.volume))),
    }
}

#[test]
fn issue_42861_a_cut_hourglass_shell_is_decided_on_the_wall_as_the_merge_trims_it() {
    let top = Vec3::new(3.0964222709432168, 0.9578356525012872, 40.0);
    // cut at z 28 and 29, shelled 1.726 with the top open: the offset of the wall crosses the axis twice, between z 11.920
    // and 29.518, and the cavity's floor (z 29.726, 30.726) trims it clear of that stretch. Closed forms: the solid of
    // revolution less the cavity, pi r^2 integrated along the profile and its offset (Gauss-Legendre, 20 points on 256
    // pieces); the cavity's revolved wall has an area of 191.755 and 190.238
    for (cut, want, area) in [(28.0, 481.0339406207, 192.0), (29.0, 474.1326559901, 191.0)] {
        let shelled = shell(&hourglass_42861(false, cut, None), &[top], 1.726).unwrap();
        assert_volume_42861(&format!("cut {cut}"), &shelled, want, area);
    }
    // cut at 27: a wall of 1.40 is trimmed clear (the floor's offset point reaches the axis at a wall of 1.424892); 1.726
    // keeps the stretch from the floor at z 28.726 to the crossing at 29.518, behind the axis, and 1.48 the stretch from
    // 28.48 to 28.636: refused, naming the least radius r / n_r over the source under that stretch (at its floor end,
    // z 28.268 and 28.096 on the source)
    let cut27 = hourglass_42861(false, 27.0, None);
    assert_volume_42861("cut 27, wall 1.40", &shell(&cut27, &[top], 1.40).unwrap(), 418.3545511989, 223.0);
    assert_passes_axis_42861("cut 27, wall 1.726", shell(&cut27, &[top], 1.726), 1.487088);
    assert_passes_axis_42861("cut 27, wall 1.48", shell(&cut27, &[top], 1.48), 1.436205);
    // the waist alone, kept between z 16 and 26, shelled 0.6 with its top open: the offset passes the axis around the neck
    // (the smallest r / n_r, 0.441370, at z 20)
    let waist = hourglass_42861(false, 16.0, Some(26.0));
    assert_passes_axis_42861("waist, wall 0.6", shell(&waist, &[Vec3::new(-0.1, 0.0, 26.0)], 0.6), 0.441370);
    // two necks, cut at 28 and shelled 1.726 with the top at z 80 open: the upper face's offset keeps the stretch round
    // its neck (z 60) behind the axis, inside the stretch the lower faces' offsets leave it
    let two = hourglass_42861(true, 28.0, None);
    assert_passes_axis_42861("two necks", shell(&two, &[Vec3::new(3.0964222709432168, 0.9578356525012872, 80.0)], 1.726), 0.441370);
}

#[test]
fn issue_42861_the_neck_alone_thickened_both_ways_past_the_axis_is_refused() {
    // the neck's cubic of hourglass_42861 alone, revolved whole into a sheet (radius 0.441369575522486 at z 20, where its
    // tangent runs along the axis), thickened 1.726 both ways: the inner wall is the sheet's offset by 0.863, which at the
    // neck stands 0.863 - 0.441369575522486 = 0.421630 behind the axis, so it passes through the axis all round. Refused,
    // naming the neck's least radius r / n_r, 0.441370. Main builds a solid here whose inner wall passes the axis by
    // that 0.421630 on every meridian
    let p = Vec2::new;
    let (r, a) = (8.10296242787002, -2.1124947085933585);
    let neck = Seg2::Cubic { p0: p(r, 0.0), p1: p(a, 13.084311217820886), p2: p(a, 29.19404257183763), p3: p(r, 40.0) };
    let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let sheet = surfaces::revolve_sheet_whole_curves(&plane, &[vec![neck]], Vec2::ZERO, Vec2::Y, 0.0, 2.0 * PI, &|_, _| false).unwrap();
    assert_passes_axis_42861("neck, 1.726 both ways", thicken(&sheet, 1.726, true), 0.441370);
}

/// #42861's stem part: a disc of radius 10 from z 0 to 5 and on it a stem from z 5 to 15 whose side is the cubic Bezier
/// (e, 5), (a, 25/3), (a, 35/3), (e, 15), closed by the axis and revolved whole, each segment its own face. The thin stem:
/// e 0.5, a 0.45 (radius 0.5 - 0.15 t(1 - t), 0.4625 at z 10); the waisted stem: e 1, a 1/15 (radius 1 - 2.8 t(1 - t),
/// 0.3 at z 10).
fn pin_42861(e: f64, a: f64) -> Body {
    let p = Vec2::new;
    let segs = vec![
        Seg2::Line { a: Vec2::ZERO, b: p(10.0, 0.0) },
        Seg2::Line { a: p(10.0, 0.0), b: p(10.0, 5.0) },
        Seg2::Line { a: p(10.0, 5.0), b: p(e, 5.0) },
        Seg2::Cubic { p0: p(e, 5.0), p1: p(a, 25.0 / 3.0), p2: p(a, 35.0 / 3.0), p3: p(e, 15.0) },
        Seg2::Line { a: p(e, 15.0), b: p(0.0, 15.0) },
        Seg2::Line { a: p(0.0, 15.0), b: Vec2::ZERO },
    ];
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    build::revolve_whole_sides(&plane, &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI, &|_, _| false).unwrap().pop().unwrap()
}

#[test]
fn issue_42861_a_stem_thinner_than_the_wall_is_decided_after_the_merge() {
    // the thin stem shelled 0.55, over its radius everywhere: the stem's offset lies wholly behind the axis. The merge
    // recognises it as a revolution with a frame of its own, whose generator's sides are not the source's: a whole turn
    // of a generator behind the axis is the same surface as one in front, so which it is cannot be read on it. With the
    // stem's top open, refused as not certified (the stem's offset generator has a stretch behind the axis)
    let thin = pin_42861(0.5, 0.45);
    let top_open = shell(&thin, &[Vec3::new(0.1, 0.1, 15.0)], 0.55).unwrap_err().to_string();
    assert!(top_open.contains("could not tell whether"), "{top_open}");
    // with the disc's bottom open, the stem stays solid and the cavity is the disc inset by the wall: pi (500 + 2.2575 -
    // 9.45^2 4.45), the stem's volume 2.2575 pi exactly; the cavity's walls have an area under 600. This body comes from
    // the shell's retry that takes a feature narrower than two walls off and joins it back solid (solidcore's
    // thin_features), after the first try is refused at the axis: a change to that retry moves this assertion
    let open = shell(&thin, &[Vec3::new(3.0, 1.0, 0.0)], 0.55).unwrap();
    assert_volume_42861("thin stem, bottom open", &open, PI * (500.0 + 2.2575 - 9.45 * 9.45 * 4.45), 600.0);
    // the waisted stem shelled 0.55, under its ends' radius and over its waist's: the wall's offset crosses the axis twice,
    // and is carried on past the stem's ends to meet the disc's offset as a B-spline, whose kept stretch is not read; the
    // offset of the stem's side has a stretch behind the axis, so whether the face passes it is not certified
    let waisted = pin_42861(1.0, 1.0 / 15.0);
    let refused = shell(&waisted, &[Vec3::new(3.0, 1.0, 0.0)], 0.55).unwrap_err().to_string();
    assert!(refused.contains("could not tell whether"), "{refused}");
}

/// #42861's dome: the cubic Bezier (0, 10), (4, 10), (10, 4), (10, 0), from the axis (square to it, the pole) out to
/// the rim, closed by the flat bottom z = 0 and the axis, revolved whole. Its least radius of curvature is 4, at the pole.
fn dome_42861() -> Body {
    let p = Vec2::new;
    let segs = vec![
        Seg2::Cubic { p0: p(0.0, 10.0), p1: p(4.0, 10.0), p2: p(10.0, 4.0), p3: p(10.0, 0.0) },
        Seg2::Line { a: p(10.0, 0.0), b: Vec2::ZERO },
        Seg2::Line { a: Vec2::ZERO, b: p(0.0, 10.0) },
    ];
    let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
    let plane = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    build::revolve_whole_sides(&plane, &[region], Vec2::ZERO, Vec2::Y, 2.0 * PI, &|_, _| false).unwrap().pop().unwrap()
}

#[test]
fn issue_42861_a_dome_shelled_from_its_pole_keeps_no_stretch_behind_the_axis() {
    // shelled 2, under the least radius: the offset of the wall starts on the axis at the pole and leaves it at once, so
    // the decision after the merge finds nothing behind the axis and the shell builds, with the bottom open and closed
    // (as on main). Closed forms: the solid of revolution less the cavity, pi r^2 integrated along the profile and its
    // offset by 2 (Gauss-Legendre, 20 points on 256 pieces); the cavity's revolved wall has an area of 357.800 and 254.949
    let dome = dome_42861();
    let open = shell(&dome, &[Vec3::new(3.0, 1.0, 0.0)], 2.0).unwrap();
    assert_volume_42861("dome, bottom open", &open, 922.9850027244, 358.0);
    let closed = shell(&dome, &[], 2.0).unwrap();
    assert_volume_42861("dome, closed", &closed, 1303.5724228572, 255.0);
}
