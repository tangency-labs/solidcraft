use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;

use crate::*;

/// The 60 x 40 x 20 box with r5 rounds on the three edges at (60, 40, 20).
fn corner_case(setback: Option<f64>) -> Result<Body> {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
    let edges = [Vec3::new(30.0, 40.0, 20.0), Vec3::new(60.0, 20.0, 20.0), Vec3::new(60.0, 40.0, 10.0)];
    match setback {
        Some(s) => fillet_setback(&b, &edges, 5.0, &[(Vec3::new(60.0, 40.0, 20.0), s)]),
        None => fillet(&b, &edges, 5.0),
    }
}

/// Set back 8 along each edge: outside the corner cube [52, 60] x [32, 40] x [12, 20] the body
/// is the sphere corner's, and inside it the convex body holds the hull of its points on the
/// cube's faces (299.0201) and lies within the three rounds' prisms (512 - 225 (1 - pi/4) -
/// 125 (sqrt 2 - 1)); see capi/tests/ops_kernel.cpp, corner_setback. The patch is SMLib's two
/// quadrilaterals per side: 15 faces, 36 edges, 23 vertices; the box stays the box.
#[test]
fn a_corner_set_back_8_blends_through_a_larger_patch() {
    let pi = std::f64::consts::PI;
    let sphere = measure(&corner_case(None).unwrap()).unwrap().volume;
    let out = corner_case(Some(8.0)).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    let m = measure(&out).unwrap();
    let in_c_sphere = 512.0 - 225.0 * (1.0 - pi / 4.0) - 125.0 * (1.0 - pi / 6.0);
    let prisms = 512.0 - 225.0 * (1.0 - pi / 4.0) - 125.0 * (2f64.sqrt() - 1.0);
    let outside = sphere - in_c_sphere;
    assert!(m.volume > outside + 299.0201 && m.volume < outside + prisms, "{} not in [{}, {}]", m.volume, outside + 299.0201, outside + prisms);
    assert_eq!((m.faces, m.edges, m.vertices), (15, 36, 23));
    assert!((m.bbox.min - Vec3::new(0.0, 0.0, 0.0)).len() < 1e-6 && (m.bbox.max - Vec3::new(60.0, 40.0, 20.0)).len() < 1e-6, "{:?}", m.bbox);
}

/// A setback point at no vertex, at a corner where no edge is rounded, or as long as an edge
/// there, is refused.
#[test]
fn a_setback_off_the_rounded_corner_is_refused() {
    let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
    let edges = [Vec3::new(30.0, 40.0, 20.0), Vec3::new(60.0, 20.0, 20.0), Vec3::new(60.0, 40.0, 10.0)];
    assert!(fillet_setback(&b, &edges, 5.0, &[(Vec3::new(30.0, 20.0, 10.0), 8.0)]).is_err());
    assert!(fillet_setback(&b, &edges, 5.0, &[(Vec3::new(0.0, 0.0, 0.0), 8.0)]).is_err());
    assert!(matches!(corner_case(Some(20.0)), Err(KernelError::TooLarge(_))));
}

/// A setback that does not reach past where the corner's rounds meet without one (on faces square
/// to each other, the radius) is refused by solidcore before any fill is made, naming that
/// crossing and no setback that builds. Past it, a
/// setback still too short for the corner fill (certified convex only from a setback on, as SMLib
/// f916a8d's setback corner does) is refused naming the smallest that builds,
/// at most twice the one asked for (the certificate scales the setbacks up to 2); that one builds.
#[test]
fn a_setback_not_past_the_radius_is_refused_naming_the_least() {
    std::thread::scope(|scope| {
        let h_short = std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn_scoped(scope, || {
                // 5 itself too: there the rails would cross at their ends.
                for s in [2.0, 5.0] {
                    let why = match corner_case(Some(s)) {
                        Err(KernelError::Invalid(why)) => why,
                        other => panic!("setback {s}: {:?}", other.map(|b| b.face_count())),
                    };
                    assert!(why.contains("setback must be more than 5 mm") && why.contains("contact lines meet 5 mm from it"), "{why}");
                    assert!(!why.contains(SETBACK_AT_LEAST), "{why}");
                }
            })
            .unwrap();
        // Just past the crossing too: there the model's rounds certify 5.935005935, which the fill
        // on the real rounds does not; solidcore names the setback its real fill certifies.
        let h_past: Vec<_> = [5.000005_f64, 5.5]
            .into_iter()
            .map(|asked| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        let least = match corner_case(Some(asked)) {
                            Err(KernelError::Invalid(why)) => {
                                let named = why
                                    .split_once(SETBACK_AT_LEAST)
                                    .and_then(|(_, rest)| rest.split_once(" mm"))
                                    .and_then(|(n, _)| n.parse::<f64>().ok());
                                named.unwrap_or_else(|| panic!("no least setback named: {why}"))
                            }
                            other => panic!("setback {asked}: {:?}", other.map(|b| b.face_count())),
                        };
                        eprintln!("setback {asked} refused: the smallest that builds is {least}");
                        assert!(least > asked && least <= 2.0 * asked, "{least}");
                        let out = corner_case(Some(least)).unwrap();
                        assert!(out.validity().is_empty(), "{:?}", out.validity());
                    })
                    .unwrap()
            })
            .collect();
        // The least the refusal names, for a form to show before it runs; none at no vertex.
        let b = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 40.0, 20.0)).unwrap();
        let least = crate::fillet_least_setback(&b, Vec3::new(60.0, 40.0, 20.0), 5.0).unwrap();
        assert!(least.is_some_and(|l| (l - 5.0).abs() < 1e-9), "{least:?}");
        assert_eq!(crate::fillet_least_setback(&b, Vec3::new(30.0, 20.0, 10.0), 5.0).unwrap(), None);
        h_short.join().unwrap();
        for h in h_past {
            h.join().unwrap();
        }
    });
}

/// For the 3.5 mm request, certified_scale returns s = 3.5 * k / 1000 = 35*k/10000,
/// with integer k in 1001..=2000 after refusing the original request. Match that exact
/// decimal grid, not one platform's measured result. Each grid value has at most four
/// decimal places; division and multiplication round by less than 7*gamma_2 mm,
/// far below half a unit of trimmed_mm's six-decimal display (0.5e-6 mm).
/// This checks the search/message contract, not a continuous geometric minimum.
#[cfg(target_os = "windows")]
pub(super) fn named_fill_setback_on_search_grid(why: &str, prefix: &str) -> f64 {
    let named = why
        .split_once(prefix)
        .and_then(|(_, rest)| rest.split_once(" mm"))
        .map(|(number, _)| number)
        .unwrap_or_else(|| panic!("no fill setback named: {why}"));
    let on_grid = (1001..=2000).any(|k| {
        let units = 35 * k;
        let decimal = format!("{}.{:04}", units / 10000, units % 10000);
        named == decimal.trim_end_matches('0').trim_end_matches('.')
    });
    assert!(on_grid, "named setback is not on the certified search grid: {why}");
    named.parse().unwrap_or_else(|e| panic!("named setback is not a number: {why}: {e}"))
}

/// tangency-labs/solidcraft#13913: the 40 x 30 x 20 box's corner (40, 30, 20), its three edges
/// rounded r3, set back 3.5. The refusal names the setback at which solidcore's fill builds;
/// that named setback builds a valid body. Keep the existing non-Windows 3.5595 regression pin.
/// Windows checks the search's discrete grid and the message's build promise instead (#14813).
/// This is a refusal-message contract, not a continuous geometric minimum.
#[test]
fn a_setback_too_short_for_the_fill_is_refused_naming_the_one_that_builds() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 20.0)).unwrap();
    let edges = [Vec3::new(20.0, 30.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(40.0, 30.0, 10.0)];
    let corner = Vec3::new(40.0, 30.0, 20.0);
    let why = match fillet_setback(&b, &edges, 3.0, &[(corner, 3.5)]) {
        Err(KernelError::Invalid(why)) => why,
        other => panic!("setback 3.5: {:?}", other.map(|b| b.face_count())),
    };
    #[cfg(not(target_os = "windows"))]
    let least = {
        assert!(why.contains(&format!("{SETBACK_AT_LEAST}3.5595 mm")), "{why}");
        3.5595
    };
    #[cfg(target_os = "windows")]
    let least = named_fill_setback_on_search_grid(&why, SETBACK_AT_LEAST);
    let out = fillet_setback(&b, &edges, 3.0, &[(corner, least)]).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
}

/// #13832: a corner no setback builds is refused naming the corner and what rules the setbacks
/// out, not only as "larger than the faces beside its edges allow". It stays the kind of refusal
/// a smaller radius may cure ([`KernelError::TooLarge`]), which a fillet set to reduce its radius
/// goes on from. The box of 40 x 30 x 3.55 rounded 3 and set back 3.5 at (40, 30, 3.55): the
/// patch builds from 3.5595 on (the test above), longer than the upright edge.
#[test]
fn a_corner_no_setback_builds_is_named_with_the_cause() {
    let b = box_solid(Vec3::ZERO, Vec3::new(40.0, 30.0, 3.55)).unwrap();
    let edges = [Vec3::new(20.0, 30.0, 3.55), Vec3::new(40.0, 15.0, 3.55), Vec3::new(40.0, 30.0, 1.775)];
    let why = match fillet_setback(&b, &edges, 3.0, &[(Vec3::new(40.0, 30.0, 3.55), 3.5)]) {
        Err(KernelError::TooLarge(why)) => why,
        other => panic!("{:?}", other.map(|b| b.face_count())),
    };
    // the first words the Fillet dialog and the search for a smaller radius read
    assert!(why.starts_with("the fillet with corner setbacks is larger than the faces beside its edges allow"), "{why}");
    assert!(why.contains("the corner at (40.000, 30.000, 3.550)"), "{why}");
    assert!(why.contains("the setback the patch needs does not fit on the corner's edges"), "{why}");
}

/// #13832: where a corner at the other end of an edge cuts its round before any patch builds, the
/// refusal says how far the setbacks reach. The box from x = 13 to 40 less the cylinder of radius
/// 20 about (40, 40), four edges rounded 2, set back 4 at (20, 40, 20): the round of the edge
/// x = 13 has its contact line at x = 15, 5 from the corner; the reach is that less a margin of a
/// thousand of the edge's tolerances.
#[test]
fn a_corner_whose_rounds_are_cut_before_a_patch_builds_names_that_reach() {
    let block = box_solid(Vec3::new(13.0, 0.0, 0.0), Vec3::new(40.0, 40.0, 20.0)).unwrap();
    let b = boolean(&block, &cylinder(Vec3::new(40.0, 40.0, -2.0), Vec3::Z, 20.0, 24.0).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let d = 200f64.sqrt();
    let edges = [Vec3::new(16.5, 40.0, 20.0), Vec3::new(20.0, 40.0, 10.0), Vec3::new(40.0 - d, 40.0 - d, 20.0), Vec3::new(13.0, 20.0, 20.0)];
    let why = match fillet_setback(&b, &edges, 2.0, &[(Vec3::new(20.0, 40.0, 20.0), 4.0)]) {
        Err(KernelError::TooLarge(why)) => why,
        other => panic!("{:?}", other.map(|b| b.face_count())),
    };
    assert!(why.contains("the corner at (20.000, 40.000, 20.000)"), "{why}");
    let reach = why.split_once("the corner at the other end of an edge limits to ").and_then(|(_, rest)| rest.strip_suffix(" mm"));
    let reach: f64 = reach.and_then(|r| r.parse().ok()).unwrap_or_else(|| panic!("no reach named: {why}"));
    // a thousand tolerances are at most 0.01 mm; the message rounds to 0.001 mm
    assert!(reach < 5.0 && 5.0 - reach < 0.0106, "{why}");
}

/// The pyramid on the rectangle (±10, ±6, 0) with its apex at (0, 0, 12), all eight edges
/// rounded r 3/2 (brep-bench `fillet/rectangular-pyramid-all-edges`, MIT/Apache). No ball
/// touches the four faces at the apex (the rectangle has no inscribed circle), so the apex
/// is no setback fill: the result is (K ⊖ B) ⊕ B, a ridge round about y = 0,
/// z = 12 − 3√5/2 from x = −x′ to x′, x′ = (5√5 − √61)/4, closed by a sphere at each end, and
/// a sphere at each base corner: 5 planes, 9 cylinders and 6 sphere patches. Its volume and
/// area are Steiner's, V′ + S′r + M′r² + 4πr³/3 and S′ + 2M′r + 4πr², over the pyramid
/// shrunk by r (the case file's closed form, evaluated: 848.69097216022387 and
/// 527.66072666645737).
#[test]
fn a_pyramid_apex_without_a_common_ball_rounds_to_its_ridge_exactly() {
    let (l, s) = (5f64.sqrt(), 61f64.sqrt());
    let mut faces = vec![HalfSpace { n: Vec3::new(0.0, 0.0, -1.0), d: 0.0 }];
    for k in [-1.0, 1.0] {
        faces.push(HalfSpace { n: Vec3::new(0.0, 2.0 * k / l, 1.0 / l), d: 12.0 / l });
        faces.push(HalfSpace { n: Vec3::new(6.0 * k / s, 0.0, 5.0 / s), d: 60.0 / s });
    }
    let pyramid = convex_polyhedron(&faces).unwrap();
    let mut edges = vec![Vec3::new(0.0, -6.0, 0.0), Vec3::new(0.0, 6.0, 0.0), Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
    for x in [-5.0, 5.0] {
        for y in [-3.0, 3.0] {
            edges.push(Vec3::new(x, y, 6.0));
        }
    }
    let out = fillet(&pyramid, &edges, 1.5).unwrap();
    assert!(out.validity().is_empty(), "{:?}", out.validity());
    let m = measure(&out).unwrap();
    let rel = |a: f64, b: f64| (a - b).abs() / b;
    assert!(rel(m.volume, 848.690_972_160_223_9) < 1e-9, "volume {}", m.volume);
    assert!(rel(m.area, 527.660_726_666_457_3) < 1e-9, "area {}", m.area);
    assert_eq!(m.faces, 20);
}
