//! A closed edge on a face with a seam: the rim of a whole cylinder or cone, its loop running to
//! it and back along the seam.

use super::*;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::math::CPoint;

/// The surface of revolution about z of the line from radius `r0` at z = 0 to radius `r1` at
/// z = `h`, all the way round, its seam at y = 0, x > 0.
pub(super) fn round_surface(k: &Kernel, r0: f64, r1: f64, h: f64) -> Surface {
    let pl = Axis2Placement::new(Vec3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(k, &pl, r0, r1, h, false, false).unwrap();
    c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 360.0, h))
        .unwrap();
    Surface::from(c)
}

pub(super) fn circle(h: f64, r: f64) -> Curve {
    Curve::from(create_arc(Point3::new(0.0, 0.0, h), r, 0.0, 360.0).unwrap())
}

/// The whole of [`round_surface`]: its circle at the bottom, up the seam, its circle at the top
/// back, down the seam.
fn whole(k: &mut Kernel, r0: f64, r1: f64, h: f64) -> (Brep, FaceId) {
    let surface = round_surface(k, r0, r1, h);
    face_on(
        k,
        surface,
        vec![
            (circle(0.0, r0), OrientType::Same),
            (line([r0, 0.0, 0.0], [r1, 0.0, h]), OrientType::Same),
            (circle(h, r1), OrientType::Opposite),
            (line([r1, 0.0, h], [r0, 0.0, 0.0]), OrientType::Same),
        ],
    )
}

/// `edges` of `b` pulled back `d`: the area left, once every edge of `b` is seen to have its new
/// edge and none to be added (a rim, the seam and the other rim stay three edges and two corners).
fn left(k: &mut Kernel, (b, f): &(Brep, FaceId), edges: &[EdgeId], d: f64) -> (Brep, f64) {
    let mut out = shrink_trim(k, b, *f, edges, d).unwrap_or_else(|e| panic!("{d}: {e:?}"));
    assert!(out.added.is_empty(), "{d}: {:?}", out.added);
    for e in b.edge_list() {
        assert!(out.edges.iter().any(|(old, _)| old == e), "{d}: {e:?}");
    }
    assert_eq!(out.brep.edge_list().len(), b.edge_list().len(), "{d}");
    assert_eq!(out.brep.vertex_list().len(), b.vertex_list().len(), "{d}");
    let a = area(k, &mut out.brep, out.face);
    (out.brep, a)
}

/// The refusal of `edges` pulled back `d` as reaching the far side, and the longest it names.
fn longest(k: &mut Kernel, (b, f): &(Brep, FaceId), edges: &[EdgeId], d: f64) -> f64 {
    match shrink_trim(k, b, *f, edges, d) {
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::PastFarSide,
            distance: Some(l),
            ..
        }) => l,
        other => panic!("{d}: {other:?}"),
    }
}

/// Which way face `f` faces at (0, 10, 10): 1 out from the axis, -1 toward it.
fn facing_out(k: &Kernel, b: &mut Brep, f: FaceId) -> f64 {
    let fu = fp2::upward_faceuse(b, f).unwrap().unwrap();
    let at = Point3::new(0.0, 10.0, 10.0);
    crate::query::api_queries::face_normal_at_point(k, b, f, at, 1e-6, fu)
        .unwrap()
        .expect("the point on the face")
        .value
        .y
}

/// The whole cylinder of radius 10, 20 high. Either rim pulled back 5 leaves 15 of its height,
/// 2 pi 10 15 = 300 pi, and both leave 10, 200 pi: still a rim at each end and one seam, facing the
/// way it did. The same with the face turned over, its loop then running along each rim the other
/// way.
#[test]
fn a_whole_cylinder_s_rims_are_pulled_back() {
    let mut k = Kernel::default();
    let mut tube = whole(&mut k, 10.0, 10.0, 20.0);
    for turned in [false, true] {
        if turned {
            face_p1::turn_over(&k, &mut tube.0, tube.1).unwrap();
            tube.0.refresh_cached_topology();
        }
        let faced = facing_out(&k, &mut tube.0, tube.1);
        let bottom = edge_at(&k, &tube.0, [0.0, 10.0, 0.0]);
        let top = edge_at(&k, &tube.0, [0.0, 10.0, 20.0]);
        for (edges, rim, want) in [
            (&[top][..], 15.0, 300.0 * PI),
            (&[bottom][..], 5.0, 300.0 * PI),
            (&[top, bottom][..], 15.0, 200.0 * PI),
            (&[bottom, top][..], 5.0, 200.0 * PI),
        ] {
            let (mut out, a) = left(&mut k, &tube, edges, 5.0);
            let f = *out.face_list().first().unwrap();
            assert!((facing_out(&k, &mut out, f) - faced).abs() < 1e-9);
            assert!((a - want).abs() < 1e-6 * want, "{turned} {rim}: {a}");
            // the rim lies at its height all round, and the seam ends on it
            edge_at(&k, &out, [0.0, 10.0, rim]);
            edge_at(&k, &out, [0.0, -10.0, rim]);
            edge_at(&k, &out, [10.0, 0.0, 10.0]);
        }
    }
}

/// The same cylinder's rim pulled back to its other rim (20) or past it (1000): refused as
/// reaching the far side, the longest 20 less at most [`short_of`], and that one builds; both rims
/// by 12 likewise, 10.
/// The seam itself is refused: the face lies on both its sides.
#[test]
fn a_whole_cylinder_s_rim_pulled_back_too_far_is_refused() {
    let mut k = Kernel::default();
    let tube = whole(&mut k, 10.0, 10.0, 20.0);
    let bottom = edge_at(&k, &tube.0, [0.0, 10.0, 0.0]);
    let top = edge_at(&k, &tube.0, [0.0, 10.0, 20.0]);
    for (rim, d) in [(top, 1000.0), (bottom, 20.0)] {
        let l = longest(&mut k, &tube, &[rim], d);
        assert!(l < 20.0 && 20.0 - l <= short_of(TOL, d), "{d}: {l}");
        let named = shrink_trim(&mut k, &tube.0, tube.1, &[rim], l);
        assert!(named.is_ok(), "{d}: {l} does not build: {:?}", named.err());
    }
    let l = longest(&mut k, &tube, &[top, bottom], 12.0);
    assert!(l < 10.0 && 10.0 - l <= short_of(TOL, 12.0), "{l}");
    let seam = edge_at(&k, &tube.0, [10.0, 0.0, 10.0]);
    match shrink_trim(&mut k, &tube.0, tube.1, &[seam], 5.0) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(reason.contains("runs along twice"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

/// The whole cone narrowing from radius 10 to 5 over a height of 20: its rulings are
/// `s` = sqrt(20^2 + 5^2) long, and at `t` along one from the wide end the radius is
/// 10 - 5 t / s. The frustum left between radii p and q is pi (p + q) times the ruling left,
/// s - d. The wide rim by 5 and by 10 (the surface then continued up to the cone's apex), the
/// narrow one by 5. Past the ruling's length the wide rim is past the narrow one: refused, the
/// longest `s`.
#[test]
fn a_whole_cone_s_rims_are_pulled_back_along_its_rulings() {
    let mut k = Kernel::default();
    let cone = whole(&mut k, 10.0, 5.0, 20.0);
    let s = 425.0_f64.sqrt();
    let wide = edge_at(&k, &cone.0, [0.0, 10.0, 0.0]);
    let narrow = edge_at(&k, &cone.0, [0.0, 5.0, 20.0]);
    for (rim, d, p, q) in [
        (wide, 5.0, 10.0 - 25.0 / s, 5.0),
        (wide, 10.0, 10.0 - 50.0 / s, 5.0),
        (narrow, 5.0, 10.0, 5.0 + 25.0 / s),
    ] {
        let (_, a) = left(&mut k, &cone, &[rim], d);
        let want = PI * (p + q) * (s - d);
        assert!((a - want).abs() < 1e-6 * want, "{d}: {a} against {want}");
    }
    let l = longest(&mut k, &cone, &[wide], 21.0);
    assert!(l < s && s - l <= short_of(TOL, 21.0), "{l} against {s}");
}

/// The curve on the cylinder of radius 10 about z, from (10, 0) round to it again, whose heights at
/// the nine points of the circle's rational quadratic net (its four quarters) are `z`.
pub(super) fn round_at(z: [f64; 9]) -> Curve {
    round_scaled(z, 1.0)
}

/// [`round_at`], `s` times its size.
pub(super) fn round_scaled(z: [f64; 9], s: f64) -> Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let xy = [
        (10.0, 0.0),
        (10.0, 10.0),
        (0.0, 10.0),
        (-10.0, 10.0),
        (-10.0, 0.0),
        (-10.0, -10.0),
        (0.0, -10.0),
        (10.0, -10.0),
        (10.0, 0.0),
    ];
    let net: Vec<CPoint> = xy
        .iter()
        .zip(z)
        .enumerate()
        .map(|(i, (&(x, y), z))| {
            let w = if i % 2 == 0 { 1.0 } else { w };
            CPoint {
                x: x * w * s,
                y: y * w * s,
                z: z * w * s,
                w,
            }
        })
        .collect();
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
    Curve::from(BSplineCurve::from_data(3, 8, 11, 2, &net, &knots).unwrap())
}

/// The circle of radius 10 sheared up to z = 14 + 0.3 y: its net mapped by it, which maps the curve
/// with it.
pub(super) fn slanted_rim() -> Curve {
    round_at(SLANTED)
}

/// [`slanted_rim`]'s heights.
const SLANTED: [f64; 9] = [14.0, 17.0, 17.0, 17.0, 14.0, 11.0, 11.0, 11.0, 14.0];

/// The whole cylinder of radius 10 up to `rim`, which starts and ends at (10, 0, `z`), all `s`
/// times its size (`rim` as it is).
fn up_to_rim(k: &mut Kernel, rim: Curve, z: f64, s: f64) -> (Brep, FaceId) {
    let (r, z) = (10.0 * s, z * s);
    let surface = round_surface(k, r, r, 20.0 * s);
    face_on(
        k,
        surface,
        vec![
            (circle(0.0, r), OrientType::Same),
            (line([r, 0.0, 0.0], [r, 0.0, z]), OrientType::Same),
            (rim, OrientType::Opposite),
            (line([r, 0.0, z], [r, 0.0, 0.0]), OrientType::Same),
        ],
    )
}

/// A closed rim that dips to the seam from both sides (its net level at z = 15 but for its ends at
/// 14, so it leaves them at a slope of 1 in 10) turns a corner there: its ends move apart, by twice
/// the distance times the slope's sine, and no one edge joins them. Refused as that.
#[test]
fn a_closed_rim_with_a_corner_on_the_seam_is_refused() {
    let mut k = Kernel::default();
    let rim = round_at([14.0, 15.0, 15.0, 15.0, 15.0, 15.0, 15.0, 15.0, 14.0]);
    let cut = up_to_rim(&mut k, rim, 14.0, 1.0);
    let e = edge_at(&k, &cut.0, [-10.0, 0.0, 15.0]);
    match shrink_trim(&mut k, &cut.0, cut.1, &[e], 1.0) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(reason.contains("a corner on the seam"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

/// The whole cylinder of radius 10 cut at a slant, by z = 14 + 0.3 y, steepest across the seam:
/// there the geodesic square to the rim leaves the seam to one side, and the moved rim crosses the
/// seam elsewhere than at its own end. Unrolled, the rim is z = 14 + 3 sin(s / 10) and the moved
/// one its parallel `d` below (its tightest bend has a radius of 100 / 3, far more than `d`); over
/// a whole turn the rim's tangent turns by nothing, so the strip between them is its length times
/// `d`, and what is left is 2 pi 10 14 less it. The rim is the ellipse of semiaxes 10 and
/// sqrt(109): its length the integral of sqrt(100 + 9 cos^2 t) over a turn, the mean of the
/// integrand at 64 even steps to rounding (it is periodic).
/// The same at 1/100 and 100 times its size. At `d` = 11.5 the moved rim's lowest point, straight
/// below the rim's (z = 11), is past the bottom: refused, the longest 11.
#[test]
fn a_slanted_rim_crosses_the_seam_away_from_its_own_end() {
    let mut k = Kernel::default();
    let round: f64 = (0..64)
        .map(|i| {
            let c = det::cos(f64::from(i) * PI / 32.0);
            (100.0 + 9.0 * c * c).sqrt()
        })
        .sum::<f64>()
        * (PI / 32.0);
    for (s, d) in [(1.0, 1.0), (1.0, 4.0), (0.01, 4.0), (100.0, 4.0)] {
        let cut = up_to_rim(&mut k, round_scaled(SLANTED, s), 14.0, s);
        let rim = edge_at(&k, &cut.0, [0.0, 10.0 * s, 17.0 * s]);
        let (out, a) = left(&mut k, &cut, &[rim], d * s);
        let want = (280.0 * PI - round * d) * s * s;
        assert!(
            (a - want).abs() < 1e-5 * want,
            "{s} {d}: {a} against {want}"
        );
        // its highest and lowest points move straight down the cylinder
        edge_at(&k, &out, [0.0, 10.0 * s, (17.0 - d) * s]);
        edge_at(&k, &out, [0.0, -10.0 * s, (11.0 - d) * s]);
        // the seam is cut on itself, not where the rim's own end went: below the line straight
        // across the slope there, d sqrt(1 + 0.3^2) down, less than a tenth of d off it
        let corner = out
            .vertex_list()
            .iter()
            .map(|&v| out.vertex(v).unwrap().point)
            .find(|p| p.z > s)
            .expect("the moved rim's corner");
        assert!(corner.y.abs() < 10.0 * TOL && corner.x > 0.0, "{corner:?}");
        let down = 14.0 - corner.z / s;
        assert!((down - d * 1.09_f64.sqrt()).abs() < 0.1 * d, "{s}: {down}");
    }
    let cut = up_to_rim(&mut k, slanted_rim(), 14.0, 1.0);
    let rim = edge_at(&k, &cut.0, [0.0, 10.0, 17.0]);
    let l = longest(&mut k, &cut, &[rim], 11.5);
    assert!((11.0 - l).abs() < 1e-3, "{l}");
}

/// The same cylinder cut at 45 degrees, by z = 22 - x (the seam at the cut's lowest point, square to
/// it) and by z = 22 + y (steepest across the seam). Unrolled the rim is a cosine of amplitude 10
/// over s / 10, its tightest bend a radius of 10 at its highest and its lowest point. So pulled back
/// 5 it is its parallel 5 below, and leaves 2 pi 10 22 less 5 times its length: the ellipse of
/// semiaxes 10 and 10 sqrt(2), the integral of sqrt(100 + 100 cos^2 t) over a turn. Pulled back 11
/// it folds over itself at its highest point, 1 above the bottom at its lowest: refused as that,
/// the longest 10 to a hundredth of it (a fold smaller than the stations tell is not seen), and
/// that one builds.
#[test]
fn a_steeply_slanted_rim_is_pulled_back_until_it_folds() {
    let mut k = Kernel::default();
    let round: f64 = (0..64)
        .map(|i| {
            let c = det::cos(f64::from(i) * PI / 32.0);
            (100.0 + 100.0 * c * c).sqrt()
        })
        .sum::<f64>()
        * (PI / 32.0);
    let from_seam = [12.0, 12.0, 22.0, 32.0, 32.0, 32.0, 22.0, 12.0, 12.0];
    let across_seam = [22.0, 32.0, 32.0, 32.0, 22.0, 12.0, 12.0, 12.0, 22.0];
    for (heights, z, [x, y]) in [
        (from_seam, 12.0, [-10.0, 0.0]),
        (across_seam, 22.0, [0.0, 10.0]),
    ] {
        let surface = round_surface(&k, 10.0, 10.0, 40.0);
        let cut = face_on(
            &mut k,
            surface,
            vec![
                (circle(0.0, 10.0), OrientType::Same),
                (line([10.0, 0.0, 0.0], [10.0, 0.0, z]), OrientType::Same),
                (round_at(heights), OrientType::Opposite),
                (line([10.0, 0.0, z], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let rim = edge_at(&k, &cut.0, [x, y, 32.0]);
        let (out, a) = left(&mut k, &cut, &[rim], 5.0);
        let want = 440.0 * PI - round * 5.0;
        assert!((a - want).abs() < 1e-5 * want, "{z}: {a} against {want}");
        // its highest and lowest points move straight down the cylinder
        edge_at(&k, &out, [x, y, 27.0]);
        edge_at(&k, &out, [-x, -y, 7.0]);
        let l = match shrink_trim(&mut k, &cut.0, cut.1, &[rim], 11.0) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::Folds,
                distance: Some(l),
                ..
            }) => l,
            other => panic!("{z}: {other:?}"),
        };
        assert!((l - 10.0).abs() < 0.1, "{z}: {l}");
        let named = shrink_trim(&mut k, &cut.0, cut.1, &[rim], l);
        assert!(named.is_ok(), "{z}: {l} does not build: {:?}", named.err());
    }
}

/// The whole cylinder of radius 10, 20 high, with a hole 60 to 120 degrees round and z from 4 to
/// 10, 10 pi / 3 by 6. Its top pulled back 5 keeps the hole: 300 pi less 20 pi. By 12 it crosses
/// the hole and by 17 it passes it whole: refused, the longest 10 (down to the hole's top).
#[test]
fn a_whole_cylinder_s_hole_is_kept_or_refuses_the_rim() {
    let mut k = Kernel::default();
    let at = |deg: f64, z: f64| {
        let t = deg * PI / 180.0;
        [10.0 * det::cos(t), 10.0 * det::sin(t), z]
    };
    let part =
        |z: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, z), 10.0, 60.0, 120.0).unwrap());
    let surface = round_surface(&k, 10.0, 10.0, 20.0);
    let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
    let loops = vec![
        (circle(0.0, 10.0), OrientType::Same),
        (line([10.0, 0.0, 0.0], [10.0, 0.0, 20.0]), OrientType::Same),
        (circle(20.0, 10.0), OrientType::Opposite),
        (line([10.0, 0.0, 20.0], [10.0, 0.0, 0.0]), OrientType::Same),
        // the hole, the other way round
        (line(at(60.0, 4.0), at(60.0, 10.0)), OrientType::Same),
        (part(10.0), OrientType::Same),
        (line(at(120.0, 10.0), at(120.0, 4.0)), OrientType::Same),
        (part(4.0), OrientType::Opposite),
    ];
    let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
    b.set_tolerance(TOL);
    let g = Grown {
        surface,
        domain,
        counts: vec![4, 4],
        curves: loops
            .into_iter()
            .map(|(curve, orientation)| NewCurve {
                from: None,
                curve,
                orientation,
            })
            .collect(),
        run_on: Vec::new(),
        tol: TOL,
    };
    let f = build_into(&mut k, &mut b, g).unwrap().face;
    let tube = (b, f);
    let top = edge_at(&k, &tube.0, [0.0, 10.0, 20.0]);
    let (_, a) = left(&mut k, &tube, &[top], 5.0);
    assert!((a - 280.0 * PI).abs() < 1e-6 * 280.0 * PI, "{a}");
    for d in [12.0, 17.0] {
        let l = longest(&mut k, &tube, &[top], d);
        assert!(l < 10.0 && 10.0 - l <= short_of(TOL, d), "{d}: {l}");
    }
}

/// The whole cylinder of radius 10, 15 high, with a notch in its top down to z = 14 at the seam, 10
/// degrees to either side. The rest of the rim pulled back 5 passes both sides of the notch and
/// meets the seam from both, carried on to it: a whole rim at z = 10, 200 pi. The same at 1/100 and
/// 100 times its size, and 400 higher, 8200 pi: the edge is carried on as far as the notch is long,
/// past it to the seam, 10 degrees on, not as far as the outline, 13 turns.
#[test]
fn a_rim_notched_at_the_seam_is_carried_on_to_it() {
    for (s, up) in [
        (1.0, 0.0),
        (0.01, 0.0),
        (100.0, 0.0),
        (1.0, 400.0),
        (100.0, 400.0),
    ] {
        notched_rim(s, up);
    }
}

/// [`a_rim_notched_at_the_seam_is_carried_on_to_it`] `up` higher and `s` times its size.
fn notched_rim(s: f64, up: f64) {
    let mut k = Kernel::default();
    let (b, f, e) = notched_tube(&mut k, s, up);
    let top = (15.0 + up) * s;
    let mut out = shrink_trim(&mut k, &b, f, &[e], 5.0 * s).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    let want = 20.0 * PI * (10.0 + up) * s * s;
    assert!(
        (a - want).abs() < 1e-5 * want,
        "{s} {up}: {a} against {want}"
    );
    edge_at(&k, &out.brep, [0.0, 10.0 * s, top - 5.0 * s]);
}

/// How long the notched rim takes to be pulled back 5 and to be refused at 20, past the other rim,
/// and the longest it names: 15, the height of the rim, less at most [`short_of`]. Printed, for a
/// release build, with what the distances between come to; not run with the others.
#[test]
#[ignore = "prints times: run it alone in a release build"]
fn a_notched_rim_s_times() {
    for s in [1.0, 100.0] {
        let mut k = Kernel::default();
        let (b, f, e) = notched_tube(&mut k, s, 0.0);
        let start = std::time::Instant::now();
        shrink_trim(&mut k, &b, f, &[e], 5.0 * s).unwrap();
        println!(
            "TIME notched size {s}: pulled back in {:?}",
            start.elapsed()
        );
        for d in [8.0, 11.0, 14.0, 16.0] {
            let made = shrink_trim(&mut k, &b, f, &[e], d * s).map(|_| "built");
            println!("TIME notched size {s}: by {d} times it: {made:?}");
        }
        let start = std::time::Instant::now();
        let l = longest(&mut k, &(b, f), &[e], 20.0 * s);
        println!(
            "TIME notched size {s}: refused in {:?}, longest {l}",
            start.elapsed()
        );
        assert!(
            l < 15.0 * s && 15.0 * s - l <= short_of(TOL, 20.0 * s),
            "{s}: {l}"
        );
    }
}

/// The notched cylinder, its face and the edge of its rim outside the notch.
fn notched_tube(k: &mut Kernel, s: f64, up: f64) -> (Brep, FaceId, EdgeId) {
    let (bottom, notch, top) = (0.0, (14.0 + up) * s, (15.0 + up) * s);
    let surface = round_surface(k, 10.0 * s, 10.0 * s, (20.0 + up) * s);
    // z falling from 15 to 14 over the turn `from` to `to` (degrees): the unrolled straight line,
    // as the quadratic arc's net with its heights even along it
    let slope = |from: f64, to: f64, za: f64, zb: f64| {
        let half = 0.5 * (to - from) * PI / 180.0;
        let w = det::cos(half);
        let at = |deg: f64, r: f64, z: f64, wt: f64| {
            let t = deg * PI / 180.0;
            CPoint {
                x: r * det::cos(t) * wt * s,
                y: r * det::sin(t) * wt * s,
                z: z * wt,
                w: wt,
            }
        };
        let net = [
            at(from, 10.0, za, 1.0),
            at(0.5 * (from + to), 10.0 / w, 0.5 * (za + zb), w),
            at(to, 10.0, zb, 1.0),
        ];
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        Curve::from(BSplineCurve::from_data(3, 2, 5, 2, &net, &knots).unwrap())
    };
    let rim = Curve::from(create_arc(Point3::new(0.0, 0.0, top), 10.0 * s, 10.0, 350.0).unwrap());
    let (b, f) = face_on(
        k,
        surface,
        vec![
            (circle(bottom, 10.0 * s), OrientType::Same),
            (
                line([10.0 * s, 0.0, 0.0], [10.0 * s, 0.0, notch]),
                OrientType::Same,
            ),
            (slope(350.0, 360.0, top, notch), OrientType::Opposite),
            (rim, OrientType::Opposite),
            (slope(0.0, 10.0, notch, top), OrientType::Opposite),
            (
                line([10.0 * s, 0.0, notch], [10.0 * s, 0.0, 0.0]),
                OrientType::Same,
            ),
        ],
    );
    let e = edge_at(k, &b, [0.0, 10.0 * s, top]);
    (b, f, e)
}

/// A whole cylinder whose top has steps: z = 12 from 180 degrees on round to the seam, 6 from 90
/// to 180 and 18 from the seam to 90. The edge at 12 ends on the seam, where the face goes on up on
/// the other side: pulled back 2 the seam would be cut on one side only, which isn't built, and is
/// refused as that. The edge at 18 ends at a step down to 12 beside the seam, which is no seam:
/// pulled back 3 it is 5 pi long at 15, the area 5 pi 3 less.
#[test]
fn an_edge_that_ends_on_the_seam_with_the_face_beyond_it_is_refused() {
    let mut k = Kernel::default();
    let surface = round_surface(&k, 10.0, 10.0, 20.0);
    let part = |h: f64, from: f64, to: f64| {
        Curve::from(create_arc(Point3::new(0.0, 0.0, h), 10.0, from, to).unwrap())
    };
    let up =
        |x: f64, y: f64, from: f64, to: f64| (line([x, y, from], [x, y, to]), OrientType::Same);
    let stepped = face_on(
        &mut k,
        surface,
        vec![
            (circle(0.0, 10.0), OrientType::Same),
            up(10.0, 0.0, 0.0, 12.0),
            (part(12.0, 180.0, 360.0), OrientType::Opposite),
            up(-10.0, 0.0, 12.0, 6.0),
            (part(6.0, 90.0, 180.0), OrientType::Opposite),
            up(0.0, 10.0, 6.0, 18.0),
            (part(18.0, 0.0, 90.0), OrientType::Opposite),
            up(10.0, 0.0, 18.0, 12.0),
            up(10.0, 0.0, 12.0, 0.0),
        ],
    );
    let low = edge_at(&k, &stepped.0, [0.0, -10.0, 12.0]);
    match shrink_trim(&mut k, &stepped.0, stepped.1, &[low], 2.0) {
        Err(SolidError::Unsupported { reason, .. }) => {
            assert!(reason.contains("ends on the seam"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    let c = 10.0 * det::cos(PI / 4.0);
    let high = edge_at(&k, &stepped.0, [c, c, 18.0]);
    let (_, a) = left(&mut k, &stepped, &[high], 3.0);
    let want = PI * (10.0 * 12.0 + 5.0 * 6.0 + 5.0 * 15.0);
    assert!((a - want).abs() < 1e-6 * want, "{a} against {want}");
}

/// The curve `c` from its parameter `a` to `z`.
fn piece(k: &Kernel, c: &Curve, a: f64, z: f64) -> Curve {
    let mut c = c.copy(k).unwrap();
    c.trim(k, &mut Extent1d::from_raw(a, z), TrimMode::Silent)
        .unwrap();
    c
}

/// [`up_to_rim`] with the rim in two edges, parted at (-10, 0): both picked, in either order, move
/// as one run.
fn up_to_two(k: &mut Kernel, rim: &Curve, z: f64) -> (Brep, FaceId) {
    let surface = round_surface(k, 10.0, 10.0, 20.0);
    let ivl = rim.natural_interval();
    let mid = ivl.evaluate(0.5);
    let (first, last) = (piece(k, rim, ivl.min(), mid), piece(k, rim, mid, ivl.max()));
    face_on(
        k,
        surface,
        vec![
            (circle(0.0, 10.0), OrientType::Same),
            (line([10.0, 0.0, 0.0], [10.0, 0.0, z]), OrientType::Same),
            (last, OrientType::Opposite),
            (first, OrientType::Opposite),
            (line([10.0, 0.0, z], [10.0, 0.0, 0.0]), OrientType::Same),
        ],
    )
}

/// The rims of [`a_whole_cylinder_s_rims_are_pulled_back`] and
/// [`a_slanted_rim_crosses_the_seam_away_from_its_own_end`] in two edges (the areas are derived
/// there): the slanted one meets the seam within one of its edges, whose part beyond the seam is
/// joined to the other edge, so the rim stays two edges with one corner on the seam. Turned about
/// (the slope the other way), it meets the seam within the other edge.
#[test]
fn a_rim_in_two_edges_is_pulled_back_whole() {
    let mut k = Kernel::default();
    let level = round_at([15.0; 9]);
    let up = [14.0, 17.0, 17.0, 17.0, 14.0, 11.0, 11.0, 11.0, 14.0];
    let round: f64 = (0..64)
        .map(|i| {
            let c = det::cos(f64::from(i) * PI / 32.0);
            (100.0 + 9.0 * c * c).sqrt()
        })
        .sum::<f64>()
        * (PI / 32.0);
    for (rim, z, side, d, want) in [
        (level, 15.0, 15.0, 5.0, 200.0 * PI),
        (round_at(up), 14.0, 17.0, 4.0, 280.0 * PI - 4.0 * round),
        (
            round_at(up.map(|z| 28.0 - z)),
            14.0,
            11.0,
            4.0,
            280.0 * PI - 4.0 * round,
        ),
    ] {
        let cut = up_to_two(&mut k, &rim, z);
        let a = edge_at(&k, &cut.0, [0.0, 10.0, side]);
        let b = edge_at(&k, &cut.0, [0.0, -10.0, 2.0 * z - side]);
        assert_ne!(a, b);
        for edges in [[a, b], [b, a]] {
            let (out, got) = left(&mut k, &cut, &edges, d);
            assert!(
                (got - want).abs() < 1e-5 * want,
                "{side}: {got} against {want}"
            );
            edge_at(&k, &out, [0.0, 10.0, side - d]);
            edge_at(&k, &out, [0.0, -10.0, 2.0 * z - side - d]);
        }
        // (refused the same way whichever edge meets the seam: looked at once)
        if side < z {
            let l = longest(&mut k, &cut, &[a, b], 16.0);
            assert!((side - l).abs() < 1e-3, "{side}: {l}");
        }
    }
}

/// A rim in two edges that meet in a valley at the seam and in one across from it: on each side
/// z = 14 + 0.1 |y|. Unrolled, each edge starts and ends at a slope of 1 in 10, an angle
/// `a` = atan 0.1, and turns by 2 a between, about centres below it; each valley turns back by
/// 2 a. Moved `d` down, the parallel of an edge loses (2 a) d^2 / 2 on its length times `d`, and
/// the corner of a valley, carried on along both edges, adds d^2 tan a: the strip is
/// L d - 2 a d^2 + 0.2 d^2 in all, `L` the rim's length, the integral of sqrt(100 + cos^2 t)
/// over a turn (each edge that of z = 14 +- 0.1 y, 10 cos t a radian). The whole face is
/// 2 pi 10 14 and 0.1 times the integral of |y|, 400. Both corners stay where they were, straight
/// below: sqrt(1.01) d down.
#[test]
fn a_rim_in_two_edges_with_a_corner_on_the_seam_is_pulled_back() {
    let mut k = Kernel::default();
    let side = |k: &Kernel, up: bool| {
        let s = if up { 1.0 } else { -1.0 };
        let tilted = round_at([
            14.0,
            14.0 + s,
            14.0 + s,
            14.0 + s,
            14.0,
            14.0 - s,
            14.0 - s,
            14.0 - s,
            14.0,
        ]);
        let ivl = tilted.natural_interval();
        let mid = ivl.evaluate(0.5);
        if up {
            piece(k, &tilted, ivl.min(), mid)
        } else {
            piece(k, &tilted, mid, ivl.max())
        }
    };
    let (first, last) = (side(&k, true), side(&k, false));
    let surface = round_surface(&k, 10.0, 10.0, 20.0);
    let cut = face_on(
        &mut k,
        surface,
        vec![
            (circle(0.0, 10.0), OrientType::Same),
            (line([10.0, 0.0, 0.0], [10.0, 0.0, 14.0]), OrientType::Same),
            (last, OrientType::Opposite),
            (first, OrientType::Opposite),
            (line([10.0, 0.0, 14.0], [10.0, 0.0, 0.0]), OrientType::Same),
        ],
    );
    let a = edge_at(&k, &cut.0, [0.0, 10.0, 15.0]);
    let b = edge_at(&k, &cut.0, [0.0, -10.0, 15.0]);
    let d = 2.0;
    let mut out = shrink_trim(&mut k, &cut.0, cut.1, &[a, b], d).unwrap();
    let round: f64 = (0..64)
        .map(|i| {
            let c = det::cos(f64::from(i) * PI / 32.0);
            (100.0 + c * c).sqrt()
        })
        .sum::<f64>()
        * (PI / 32.0);
    let turn = det::atan(0.1);
    let want = 280.0 * PI + 40.0 - (round * d - 2.0 * turn * d * d + 0.2 * d * d);
    let got = area(&k, &mut out.brep, out.face);
    assert!((got - want).abs() < 1e-5 * want, "{got} against {want}");
    let low = 14.0 - 1.01_f64.sqrt() * d;
    edge_at(&k, &out.brep, [10.0, 0.0, low]);
    edge_at(&k, &out.brep, [-10.0, 0.0, low]);
}
