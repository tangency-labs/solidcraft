//! Analytic regressions for lofted passages (#2435).

use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::{Body, loft_regions, measure, step_export, step_import};

fn square(half: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(-half, -half), Vec2::new(half, -half), Vec2::new(half, half), Vec2::new(-half, half)])
}

fn check(body: &Body, volume: f64, tol: f64) {
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    let got = measure(body).unwrap().volume;
    assert!((got - volume).abs() < tol * volume, "{got} vs {volume}");
}

#[test]
fn loft_regions_preserve_a_tapered_round_passage_and_step() {
    let ring = |r, h| Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![Loop2::circle(Vec2::ZERO, h)] };
    let secs = [(Plane::XY, ring(20.0, 12.0)), (Plane::XY.offset(30.0), ring(14.0, 8.0))];
    let want = PI * 30.0 / 3.0 * ((400.0 + 280.0 + 196.0) - (144.0 + 96.0 + 64.0));
    for secs in [secs.to_vec(), secs.into_iter().rev().collect()] {
        let body = loft_regions(&secs).unwrap();
        check(&body, want, 1e-3);
        assert!(!body.mesh(&crate::MeshTolerance::chord(0.001)).unwrap().contains(Vec3::new(0.0, 0.0, 10.0)), "passage was filled");
        let imported = step_import(&step_export(&[&body], "SolidCraft").unwrap()).unwrap();
        assert_eq!(imported.bodies.len(), 1);
        check(&imported.bodies[0].body, want, 1e-3);
    }
}

#[test]
fn loft_regions_smooth_inner_and_outer_walls_together() {
    // Half-width 10 + 10 (2t-1)²; the hole is half as wide. Integral of the
    // material cross-section over 40 mm is 40 * 3 * (100 + 200/3 + 100/5).
    let ring = |r| Region2 { outer: square(r), holes: vec![square(r * 0.5)] };
    let secs = [(Plane::XY, ring(20.0)), (Plane::XY.offset(20.0), ring(10.0)), (Plane::XY.offset(40.0), ring(20.0))];
    for secs in [secs.to_vec(), secs.into_iter().rev().collect()] {
        let b = loft_regions(&secs).unwrap();
        check(&b, 22400.0, 1e-4);
        assert!(!b.mesh(&crate::MeshTolerance::chord(0.001)).unwrap().contains(Vec3::new(0.0, 0.0, 10.0)), "passage was filled");
        assert_eq!(measure(&b).unwrap().merged.faces, 10, "four outer walls, four inner walls, two caps");
    }
}

#[test]
fn loft_regions_match_holes_in_opposite_curve_orders_and_facing_planes() {
    let holes = vec![Loop2::circle(Vec2::new(-8.0, 0.0), 3.0), Loop2::circle(Vec2::new(8.0, 0.0), 5.0)];
    let a = Region2 { outer: square(20.0), holes: holes.clone() };
    // Reversing the plane's x direction mirrors local x. Opposite normals must
    // leave the same physical holes and inward-facing walls.
    let down = Plane::new(Vec3::new(0.0, 0.0, 20.0), -Vec3::X, Vec3::Y).unwrap();
    let b = Region2 { outer: square(20.0), holes: vec![Loop2::circle(Vec2::new(-8.0, 0.0), 5.0), Loop2::circle(Vec2::new(8.0, 0.0), 3.0)] };
    let secs = [(Plane::XY, a), (down, b)];
    for secs in [secs.to_vec(), secs.into_iter().rev().collect()] {
        let body = loft_regions(&secs).unwrap();
        check(&body, (1600.0 - PI * 34.0) * 20.0, 1e-3);
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.001)).unwrap();
        assert!(!mesh.contains(Vec3::new(-8.0, 0.0, 10.0)));
        assert!(!mesh.contains(Vec3::new(8.0, 0.0, 10.0)));
        assert!(mesh.contains(Vec3::new(0.0, 12.0, 10.0)));
        let history = body.history().unwrap();
        // Both holes keep the original section/segment numbering, even after pairing.
        for segment in 0..(8 + holes.iter().map(|h| h.segs.len()).sum::<usize>() * 2) {
            assert!(history.faces.iter().any(|f| f.origins.contains(&crate::history::FaceOrigin::Profile { segment })), "{segment}");
        }
    }
}

#[test]
fn loft_regions_refuse_missing_holes_and_hostile_sections() {
    let a = Region2 { outer: square(20.0), holes: vec![square(10.0)] };
    let b = Region2 { outer: square(20.0), holes: vec![] };
    for secs in [vec![], vec![(Plane::XY, a.clone())], vec![(Plane::XY, a.clone()); 51]] {
        assert!(loft_regions(&secs).is_err());
    }
    assert!(loft_regions(&[(Plane::XY, a.clone()), (Plane::XY.offset(20.0), b)]).unwrap_err().to_string().contains("same number of holes"));
    let many = Region2 { outer: square(20.0), holes: vec![square(1.0); 129] };
    assert!(loft_regions(&[(Plane::XY, many.clone()), (Plane::XY.offset(20.0), many)]).is_err());
    let bad = Region2 { outer: square(20.0), holes: vec![Loop2::circle(Vec2::ZERO, f64::NAN)] };
    assert!(loft_regions(&[(Plane::XY, a), (Plane::XY.offset(20.0), bad)]).is_err());
}

#[test]
fn loft_regions_name_the_sections_whose_holes_differ() {
    let refused = |counts: &[usize], step: f64| {
        let secs: Vec<_> = counts
            .iter()
            .enumerate()
            .map(|(i, &n)| (Plane::XY.offset(step * i as f64), Region2 { outer: square(20.0), holes: vec![square(10.0); n] }))
            .collect();
        loft_regions(&secs).unwrap_err().to_string()
    };
    let cases: [(&[usize], &str); 6] = [
        (&[1, 0], "section 1 has 1, but section 2 has 0"),
        (&[0, 1], "section 1 has 0, but section 2 has 1"),
        (&[1, 0, 1], "section 1 has 1, but section 2 has 0"),
        (&[0, 0, 1, 0, 0], "section 1 has 0, but section 3 has 1"),
        (&[1, 0, 0], "section 2 has 0, but section 1 has 1"),
        (&[0, 0, 1, 0, 2], "section 1 has 0, but section 3 has 1, section 5 has 2"),
    ];
    for (counts, named) in cases {
        // The numbers are the sections' places as given, whichever way they are stacked.
        for step in [20.0, -20.0] {
            assert_eq!(refused(counts, step), format!("invalid input: every loft section must have the same number of holes: {named}"));
        }
    }
}

#[test]
fn loft_end_refusals_keep_the_given_end_and_strength_and_pass_on_stops() {
    use solidcore_ops::sweep::LoftEnd;

    let square = LoftEnd::Square { weight: 2.2, order: 1, by_control_points: false };
    for reversed in [false, true] {
        for built_first in [false, true] {
            let (ends, reason) = if built_first {
                (
                    [square, LoftEnd::Free],
                    "the strength at the first section makes the loft's walls pass through a cap: lower the strength, or move the sections farther apart",
                )
            } else {
                (
                    [LoftEnd::Free, square],
                    "the strength at the last section makes the loft's walls pass through a cap: lower the strength, or move the sections farther apart",
                )
            };
            let error = crate::loft_shape::ends_refused(solidcore_ops::Error::Refused { operation: "loft", reason }, ends, reversed);
            let which = if built_first != reversed { "first" } else { "last" };
            assert!(matches!(&error, crate::KernelError::Invalid(_)), "{error}");
            let message = error.to_string();
            assert!(message.contains(&format!("strength at the {which} section")), "{message}");
            assert!(message.contains(&format!("{which} section strength 2.2")), "{message}");
            assert!(message.contains("lower the strength") && message.contains("farther apart"), "{message}");

            for stopped in [solidcore_ops::Error::Cancelled, solidcore_ops::Error::OutOfFuel { op: "loft", spent: 10, limit: 10 }] {
                let error = crate::loft_shape::ends_refused(stopped, ends, reversed);
                assert!(matches!(&error, crate::KernelError::Stopped(_)), "{error}");
                assert!(!error.to_string().contains("lower the strength"), "{error}");
            }
        }
    }
}

#[test]
fn a_strengthened_loft_with_a_hole_refuses_a_wall_through_its_cap() {
    use crate::continuity_order::Continuity;
    use crate::loft_shape::{LoftLeave, LoftShape};

    let ring = |r, h| Region2 { outer: Loop2::circle(Vec2::ZERO, r), holes: vec![Loop2::circle(Vec2::ZERO, h)] };
    let sections = [(Plane::XY, ring(20.0, 10.0)), (Plane::XY.offset(40.0), ring(30.0, 15.0))];
    // For a first-end tangent, r = a + d u² and z = w L u + (40 - w L) u².
    // Integrating π r² z' gives π[40(a² + ad + d²/3) - w L(ad/3 + 2d²/15)].
    // Subtract the hole (a = 10, d = 5, L = √1625) from the outside
    // (a = 20, d = 10, L = √1700). At w = 0.5 both z coordinates increase.
    let want = PI * (19000.0 - 0.5 * (80.0 * 1700.0_f64.sqrt() - 20.0 * 1625.0_f64.sqrt()));
    for reversed in [false, true] {
        let given: Vec<_> = if reversed { sections.iter().rev().cloned().collect() } else { sections.to_vec() };
        let end = usize::from(reversed);
        let which = if reversed { "last" } else { "first" };
        for joined in [false, true] {
            let mut shape = LoftShape::default();
            shape.continuity[end] = Continuity::G1;
            shape.leave[end] = LoftLeave { angle: 0.0, strength: 0.5 };
            // Region lofting turns the hole against the outline before building both walls.
            let body = crate::loft_regions_shaped(&given, &[joined; 2], &shape).unwrap();
            let volume = measure(&body).unwrap().volume;
            assert!((volume - want).abs() < 1e-6 * want, "{volume} vs {want}");

            shape.leave[end].strength = 2.2;
            let error = crate::loft_regions_shaped(&given, &[joined; 2], &shape).unwrap_err();
            assert!(matches!(&error, crate::KernelError::Invalid(_)), "{error}");
            let message = error.to_string();
            assert!(message.contains(which) && message.contains("2.2"), "{message}");
            assert!(message.contains("lower") && message.contains("farther apart"), "{message}");
        }
    }
}

#[test]
fn loft_regions_bound_segments_after_matching() {
    // Each sketch fits the input budget, but independently resampling both holes
    // would exceed it in every section. Refuse before allocating the topology.
    let circle = |x, n| Loop2 {
        segs: (0..n)
            .map(|i| solidcore_record::Seg2::Arc {
                center: Vec2::new(x, 0.0),
                radius: 1.0,
                start: i as f64 * std::f64::consts::TAU / n as f64,
                sweep: std::f64::consts::TAU / n as f64,
            })
            .collect(),
    };
    let a = Region2 { outer: square(20.0), holes: vec![circle(-8.0, 10_001), circle(8.0, 2)] };
    let b = Region2 { outer: square(20.0), holes: vec![circle(-8.0, 2), circle(8.0, 10_001)] };
    let err = loft_regions(&[(Plane::XY, a), (Plane::XY.offset(20.0), b)]).unwrap_err().to_string();
    assert!(err.contains("matching loft sections would create too many segments"), "{err}");
}

#[test]
fn loft_regions_refuse_ambiguous_hole_pairings_in_any_draw_order() {
    let ring = |centres: [Vec2; 2]| Region2 { outer: square(20.0), holes: centres.into_iter().map(|c| Loop2::circle(c, 1.0)).collect() };
    let a = ring([Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0)]);
    // Ties, and two source holes whose unique nearest candidate is the same hole.
    for centres in [[Vec2::new(0.0, -5.0), Vec2::new(0.0, 5.0)], [Vec2::new(4.0, 0.0), Vec2::new(10.0, 0.0)]] {
        for centres in [centres, [centres[1], centres[0]]] {
            let secs = [(Plane::XY, a.clone()), (Plane::XY.offset(20.0), ring(centres))];
            for secs in [secs.to_vec(), secs.into_iter().rev().collect()] {
                let err = loft_regions(&secs).unwrap_err().to_string();
                assert!(err.contains("hole correspondence is ambiguous"), "{err}");
            }
        }
    }
}

/// #13331: a loft between two parallel squares has planar sides, each joining two parallel
/// lines: a tapered square duct (the reporter's hopper) and a square prism alike. The skin
/// gave B-spline walls, which count as "other" and which Convert to Sheet Metal refuses.
#[test]
fn a_loft_between_parallel_squares_has_planar_sides() {
    for top in [100.0, 55.0] {
        let secs =
            [(Plane::XY, Region2 { outer: square(55.0), holes: vec![] }), (Plane::XY.offset(120.0), Region2 { outer: square(top), holes: vec![] })];
        let body = loft_regions(&secs).unwrap();
        let (a, b) = (110.0f64 * 110.0, (2.0 * top) * (2.0 * top));
        check(&body, 120.0 / 3.0 * (a + b + (a * b).sqrt()), 1e-6);
        let types = measure(&body).unwrap().merged.face_types;
        assert_eq!(types.get("plane"), Some(&6), "top {top}: {types:?}");
    }
}

/// #32258: a loft from a 30 square at z 0 to a square `s` across centred over it at z 20, for `s`
/// 0.00003, 0.00004 and 0.0001: three, four and ten times the kernel's 1e-5 tolerance, so the top
/// is a face of its own. The body is the frustum, four flat walls and two caps (6 faces, 12 edges,
/// 8 vertices) in one closed shell. By hand its volume is h/3 (A + a + √(Aa)) =
/// 20/3 (900 + s² + 30 s): 6000.006000006, 6000.0080000106667 and 6000.0200000666667. Its area
/// is the two caps, 900 + s², and four trapezoid walls of parallel sides 30 and `s` whose height is
/// the slant √(400 + ((30 − s)/2)²): 2400.0009600005328, 2400.0012800009472 and
/// 2400.0032000059200. The 0.00003 top is refused on main before it is built ("profile has no
/// area": its 9e-10 mm² is under the fixed 1e-9 bound); the other two pass that bound on main.
#[test]
fn a_loft_to_a_top_a_few_tolerances_across_keeps_its_top_face() {
    let square = |lo: f64, hi: f64| Loop2::polygon(&[Vec2::new(lo, lo), Vec2::new(hi, lo), Vec2::new(hi, hi), Vec2::new(lo, hi)]);
    for s in [3e-5, 4e-5, 1e-4] {
        let secs = [
            (Plane::XY, Region2 { outer: square(0.0, 30.0), holes: vec![] }),
            (Plane::XY.offset(20.0), Region2 { outer: square(15.0 - 0.5 * s, 15.0 + 0.5 * s), holes: vec![] }),
        ];
        let body = loft_regions(&secs).unwrap_or_else(|e| panic!("top {s}: {e:?}"));
        assert!(body.validity().is_empty(), "top {s}: {:?}", body.validity());
        let counts = (body.face_count(), body.edge_count(), body.vertex_count(), body.shell_count());
        assert_eq!(counts, (6, 12, 8, 1), "top {s}: faces, edges, vertices, shells");
        let m = measure(&body).unwrap();
        let volume = 20.0 / 3.0 * (900.0 + s * s + 30.0 * s);
        let slant = (400.0 + (0.5 * (30.0 - s)) * (0.5 * (30.0 - s))).sqrt();
        let area = 900.0 + s * s + 4.0 * (0.5 * (30.0 + s) * slant);
        assert!((m.volume - volume).abs() <= 1e-12 * volume, "top {s}: volume {} vs {volume}", m.volume);
        assert!((m.area - area).abs() <= 1e-12 * area, "top {s}: area {} vs {area}", m.area);
    }
}

/// The faces of `body` whose surface `measure` names `kind`.
fn faces_of(body: &Body, kind: &str) -> usize {
    measure(body).unwrap().merged.face_types.get(kind).copied().unwrap_or(0)
}

/// #13331: a loft through three parallel squares whose corners line up (half sides 55, 77.5 and
/// 100 at z 0, 60 and 120) is one tapered duct with four flat walls. The skin through three
/// sections made each wall a B-spline surface ("other"), which Convert to Sheet Metal refuses.
#[test]
fn a_loft_through_three_squares_in_line_has_planar_walls() {
    let secs: Vec<(Plane, Region2)> = [(0.0, 55.0), (60.0, 77.5), (120.0, 100.0)]
        .iter()
        .map(|&(z, h)| (Plane::XY.offset(z), Region2 { outer: square(h), holes: vec![] }))
        .collect();
    let body = loft_regions(&secs).unwrap();
    let (a, b) = (110.0f64 * 110.0, 200.0f64 * 200.0);
    check(&body, 120.0 / 3.0 * (a + b + (a * b).sqrt()), 1e-6);
    assert_eq!(faces_of(&body, "plane"), 6, "{:?}", measure(&body).unwrap().merged.face_types);
}

/// Three squares whose corners do not line up (half sides 55, 80, 100): the walls bend between
/// the sections, and stay B-spline surfaces.
#[test]
fn a_loft_through_three_squares_out_of_line_keeps_curved_walls() {
    let secs: Vec<(Plane, Region2)> = [(0.0, 55.0), (60.0, 80.0), (120.0, 100.0)]
        .iter()
        .map(|&(z, h)| (Plane::XY.offset(z), Region2 { outer: square(h), holes: vec![] }))
        .collect();
    let body = loft_regions(&secs).unwrap();
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!((faces_of(&body, "plane"), faces_of(&body, "other")), (2, 4));
}

/// A loft between two D shapes (three lines and a half circle), the top one 0.6 times the
/// bottom: the three walls on the lines are flat, the one on the arcs is not.
#[test]
fn a_loft_of_lines_and_an_arc_has_planar_walls_on_the_lines() {
    let d = |k: f64| {
        let (w, h) = (30.0 * k, 20.0 * k);
        let line = |a: Vec2, b: Vec2| solidcore_record::Seg2::Line { a, b };
        Loop2 {
            segs: vec![
                line(Vec2::new(-w, -h), Vec2::new(w, -h)),
                solidcore_record::Seg2::Arc { center: Vec2::new(w, 0.0), radius: h, start: -PI / 2.0, sweep: PI },
                line(Vec2::new(w, h), Vec2::new(-w, h)),
                line(Vec2::new(-w, h), Vec2::new(-w, -h)),
            ],
        }
    };
    let secs = [(Plane::XY, Region2 { outer: d(1.0), holes: vec![] }), (Plane::XY.offset(50.0), Region2 { outer: d(0.6), holes: vec![] })];
    let body = loft_regions(&secs).unwrap();
    let a = 60.0 * 40.0 + PI * 400.0 / 2.0;
    let b = a * 0.36;
    check(&body, 50.0 / 3.0 * (a + b + (a * b).sqrt()), 1e-6);
    assert_eq!(faces_of(&body, "plane"), 5, "{:?}", measure(&body).unwrap().merged.face_types);
    // Every wall, flat or not, still comes from its segments: the names a saved design picks by.
    let history = body.history().unwrap();
    for segment in 0..8 {
        assert!(history.faces.iter().any(|f| f.origins.contains(&crate::history::FaceOrigin::Profile { segment })), "{segment}");
    }
}

/// V = |sin(theta)| integral r dA for the triangles swept by ruled walls.
/// The 6 x 8 block contributes 48*(40-3); the r4 half-disc contributes
/// 8*pi*(40+16/(3*pi)). Their sum M is 2823.9763158 mm^3. At a quarter turn,
/// the issue's r5, 5 x 10 block at 50 gives 50*(50+12.5*pi)-125+250/3.
#[test]
fn solid_lofts_keep_the_apps_pairing_between_turned_radial_sections() {
    use cad_geom::det::DetMath;
    use solidcore_record::Seg2;
    for (r, w, d) in [(4.0, 6.0, 40.0), (5.0, 5.0, 50.0)] {
        let profile = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(d, r), b: Vec2::new(d - w, r) },
                Seg2::Line { a: Vec2::new(d - w, r), b: Vec2::new(d - w, -r) },
                Seg2::Line { a: Vec2::new(d - w, -r), b: Vec2::new(d, -r) },
                Seg2::Arc { center: Vec2::new(d, 0.0), radius: r, start: -PI / 2.0, sweep: PI },
            ],
        };
        let moment = d * (2.0 * r * w + PI * r * r / 2.0) - r * w * w + 2.0 * r * r * r / 3.0;
        for degrees in [-120.0, -90.0, -60.0, -30.0, 30.0, 60.0, 90.0, 120.0] {
            let angle = degrees * PI / 180.0;
            let planes = [
                Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z },
                Plane { origin: Vec3::ZERO, x: Vec3::new(angle.det_cos(), angle.det_sin(), 0.0), y: Vec3::Z },
            ];
            let sections = planes.map(|p| (p, Region2 { outer: profile.clone(), holes: vec![] }));
            let body = loft_regions(&sections).unwrap();
            check(&body, angle.det_sin().abs() * moment, 1e-6);
        }
    }
}
