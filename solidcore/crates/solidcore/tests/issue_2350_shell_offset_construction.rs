//! tangency-labs/solidcore#2350, S1 (WR-718): each face's offset sheet exact or certified,
//! on the default kernel.
//!
//! The issue's §3.1 parabolic sheet, the quadratic Bezier (-10, 0), (0, 10), (10, 0)
//! extruded 20 (one span, and two spans with a knot at s = 1/2), thickened by `t`:
//! towards the centre of curvature the solid is the tube formula's
//! `20 (t L - t^2 pi / 4)` (L = 22.955871, the arc length; the tangent turns by pi/2),
//! away from it `20 (t L + t^2 pi / 4)`. At t11 towards the centre the offset folds
//! (the apex's radius of curvature is 10): the thicken is refused naming 10 (D5), where
//! SMLib's port failed on its broken topology (the pinned C++ builds a folded body of one
//! span and crashes on two).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::math::det;

#[path = "support/offset_fixture.rs"]
mod offset_fixture;

use offset_fixture::{volume, Notifications};
use solidcore::error::offset::OffsetFailure;
use solidcore::error::{ErrorKind, Reason};
use solidcore::geom::object::ObjectRef;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::nurbs::b_spline_surface::p1::BSplineSurface;
use solidcore::nurbs::math::CPoint;
use solidcore::offset::offset_executive::p1::OffsetExecutive;
use solidcore::offset::offset_executive::p2::{OffsetOptions, ShellOptions};
use solidcore::query::api_queries::brep_is_manifold_solid;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3::new_brep;
use solidcore::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::loopuse::notify_ref;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{Brep, FaceId};
use solidcore::{EntityRef, Kernel};

/// The quadratic Bezier (-10, 0), (0, 10), (10, 0) in the xy-plane extruded 20 along z;
/// `two_spans` inserts a knot at s = 1/2.
fn parabola_sheet(k: &mut Kernel, two_spans: bool) -> Brep {
    let (pts, uk): (Vec<(f64, f64)>, Vec<f64>) = if two_spans {
        (
            vec![(-10.0, 0.0), (-5.0, 5.0), (5.0, 5.0), (10.0, 0.0)],
            vec![0., 0., 0., 0.5, 1., 1., 1.],
        )
    } else {
        (
            vec![(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)],
            vec![0., 0., 0., 1., 1., 1.],
        )
    };
    let pw: Vec<Vec<CPoint>> = pts
        .iter()
        .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, 1.0), CPoint::new(x, y, 20.0, 1.0)])
        .collect();
    let n = pts.len() - 1;
    let s = Surface::from(
        BSplineSurface::from_data(n, 1, 2, 1, uk.len() - 1, 3, &pw, &uk, &[0., 0., 1., 1.])
            .unwrap(),
    );
    let d = s.natural_uv_domain_with_nurb(k).unwrap();
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    {
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(k, &mut b, Some(s), &d, &mut fenv).unwrap();
    }
    b.refresh_cached_topology();
    b
}

fn thicken(k: &mut Kernel, mut sheet: Brep, distance: f64) -> solidcore::Result<Brep> {
    let mut notifications = Notifications::new(&mut sheet);
    OffsetExecutive::shell_brep(
        k,
        sheet,
        ShellOptions {
            offset: OffsetOptions {
                distance,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: false,
        },
        &[],
        &mut notifications.context(),
    )
    .result
    .map(|mut b| {
        b.refresh_cached_topology();
        b
    })
}

/// The arc length of the parabola y = (100 - x^2) / 20, x in [-10, 10].
fn arc_length() -> f64 {
    // integral of sqrt(1 + x^2 / 100): [x/2 sqrt(1 + x^2/100) + 5 asinh(x / 10)]
    let half = 5.0 * 2f64.sqrt() + 5.0 * det::asinh(1f64);
    2.0 * half
}

fn tube(t: f64, towards: bool) -> f64 {
    let turn = std::f64::consts::FRAC_PI_4 * t * t;
    20.0 * (t * arc_length() + if towards { -turn } else { turn })
}

/// The distance from `(x, y)` to the parabola arc (its closest point by bisection on
/// the derivative of the squared distance, over a fine bracket).
fn distance_to_arc(x: f64, y: f64) -> f64 {
    let f = |s: f64| {
        let (px, py) = (-10.0 + 20.0 * s, 20.0 * s * (1.0 - s));
        (det::powi(px - x, 2) + det::powi(py - y, 2)).sqrt()
    };
    let n = 2000;
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..=n {
        let s = f64::from(i) / f64::from(n);
        let d = f(s);
        if d < best.0 {
            best = (d, s);
        }
    }
    let (mut lo, mut hi) = ((best.1 - 1e-3_f64).max(0.0), (best.1 + 1e-3_f64).min(1.0));
    for _ in 0..200 {
        let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if f(a) < f(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    f(0.5 * (lo + hi))
}

/// The largest deviation of the result's B-spline faces off the sheet from the
/// distance `t` to the sheet (sampled on each face's UV domain).
fn offset_face_error(k: &Kernel, b: &Brep, t: f64) -> f64 {
    let mut worst: f64 = 0.0;
    for &f in b.face_list() {
        let face = b.face(f).unwrap();
        let s = face.surface.as_ref().unwrap();
        let d = face.uv_domain;
        let mid = s.evaluate_point(k, d.mid()).unwrap();
        let flat = (mid.z - 0.0).abs() < 1e-9 || (mid.z - 20.0).abs() < 1e-9;
        if flat || (distance_to_arc(mid.x, mid.y) - t).abs() > 1e-3 {
            continue;
        }
        for i in 0..=12 {
            for j in 0..=12 {
                let uv = solidcore::math::Point2::new(
                    d.min().x + (d.max().x - d.min().x) * f64::from(i) / 12.0,
                    d.min().y + (d.max().y - d.min().y) * f64::from(j) / 12.0,
                );
                let p = s.evaluate_point(k, uv).unwrap();
                worst = worst.max((distance_to_arc(p.x, p.y) - t).abs());
            }
        }
    }
    worst
}

/// S1's gate: the offset face is the certified offset, within the shell's tolerance
/// (1e-5) of distance `t` from the sheet at every parameter (sampled: 2.7e-6 at t2), so
/// the solid is the tube formula's to the tolerance times its boundary area. Measured at
/// t2: the offset face's area 6.7e-9 off the closed form (`N_SrfOffset`'s fit: 1.4e-8),
/// the volume 2.4e-8, from the two end caps, ruled between the sheet's edge and the
/// offset edge the executive fits; their exact step walls are S2's (§1.2).
#[test]
fn parabola_thickens_to_its_certified_offset() {
    for two in [false, true] {
        for (d, t, towards) in [(2.0, 2.0, true), (-2.0, 2.0, false), (5.0, 5.0, true)] {
            let mut k = Kernel::default();
            let sheet = parabola_sheet(&mut k, two);
            let mut b = thicken(&mut k, sheet, d).unwrap();
            assert_eq!(b.face_list().len(), 6);
            assert!(matches!(brep_is_manifold_solid(&b), Ok(true)));
            let c = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
            assert_eq!(c.failures().count(), 0, "{:?}", c.reports);
            let err = offset_face_error(&k, &b, t);
            // the certificate's guarantee: within the shell's tolerance everywhere
            assert!(err <= b.tolerance(), "offset face off the offset by {err}");
            // so the solid is the tube formula's to the tolerance over its boundary
            // (every face within the tolerance of its exact place)
            let want = tube(t, towards);
            // the sheet, its offset (no longer than the sheet plus 20 t pi / 2), two caps, two walls
            let boundary =
                40.0 * arc_length() + 10.0 * t * std::f64::consts::PI + want / 10.0 + 40.0 * t;
            let got = volume(&k, &mut b).unwrap();
            assert!(
                (got - want).abs() <= b.tolerance() * boundary,
                "{got} vs {want}"
            );
        }
    }
}

/// t11 towards the centre folds at the apex (radius 10): the default kernel refuses it,
/// naming 10 (D5), where SMLib's port failed on its broken topology.
#[test]
fn parabola_fold_is_refused_naming_its_apex_radius() {
    for two in [false, true] {
        let mut k = Kernel::default();
        let sheet = parabola_sheet(&mut k, two);
        let err = thicken(&mut k, sheet, 11.0).unwrap_err();
        let Some(failure) = err.failure() else {
            panic!("t11 towards the centre: {err:?}");
        };
        let Reason::Offset(OffsetFailure::Folds {
            face,
            distance,
            largest,
            ..
        }) = failure.reason
        else {
            panic!("t11 towards the centre: {err:?}");
        };
        assert!((largest - 10.0).abs() < 1e-9, "{largest}");
        assert_eq!(distance.abs(), 11.0);
        assert_eq!(err.sm_status(), Some(1001));
        // #2615: the refusal in solidcore's terms, naming the face and the sizes
        assert_eq!(err.kind(), ErrorKind::OffsetFolds);
        assert_eq!(err.entity(), Some(EntityRef::Face(face)));
        assert_eq!(
            err.to_string(),
            format!(
                "{}: the offset of face {} by {distance} folds: the wall is thicker than a \
                 radius of curvature of the face on that side (the largest wall that works is \
                 {largest})",
                err.operation(),
                face.index()
            )
        );
        assert!(!err.to_string().contains("1001"), "{err}");
    }
}

/// Two disjoint parabolic strips in one sheet, of heights `heights`: the first at z 0 to 20,
/// the second at z 40 to 60. Each is the quadratic Bezier with control points (-10, 0),
/// (0, 2 h), (10, 0), swept 20 along z: y = h (1 - x^2 / 100), whose apex radius is 50 / h.
fn two_parabola_sheet(k: &mut Kernel, heights: [f64; 2]) -> Brep {
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    for (i, h) in heights.into_iter().enumerate() {
        let z0 = 40.0 * i as f64;
        let pts = [(-10.0, 0.0), (0.0, 2.0 * h), (10.0, 0.0)];
        let pw: Vec<Vec<CPoint>> = pts
            .iter()
            .map(|&(x, y)| {
                vec![
                    CPoint::new(x, y, z0, 1.0),
                    CPoint::new(x, y, z0 + 20.0, 1.0),
                ]
            })
            .collect();
        let uk = [0., 0., 0., 1., 1., 1.];
        let s = Surface::from(
            BSplineSurface::from_data(2, 1, 2, 1, uk.len() - 1, 3, &pw, &uk, &[0., 0., 1., 1.])
                .unwrap(),
        );
        let d = s.natural_uv_domain_with_nurb(k).unwrap();
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(k, &mut b, Some(s), &d, &mut fenv).unwrap();
    }
    b.refresh_cached_topology();
    b
}

/// T-5017: a fold refusal names the least largest wall over every face the offset offsets, not
/// the first folding face's. Two strips fold at t11 towards their centres, the first found
/// (apex radius 10) and the one after it (apex radius 50 / 20 = 2.5): the wall that works on
/// both is under 2.5, and the refusal names that face.
#[test]
fn a_fold_names_the_least_wall_over_every_face() {
    let mut k = Kernel::default();
    let sheet = two_parabola_sheet(&mut k, [5.0, 20.0]);
    let faces = sheet.face_list().to_vec();
    assert_eq!(faces.len(), 2);
    let err = thicken(&mut k, sheet, 11.0).unwrap_err();
    let Some(&Reason::Offset(OffsetFailure::Folds { face, largest, .. })) =
        err.failure().map(|f| &f.reason)
    else {
        panic!("t11 towards the centres: {err:?}");
    };
    // the second strip's apex radius, 2.5, as the sampled least radius finds it (the first's
    // is 10, the parabola_fold test's)
    assert!((largest - 2.5).abs() < 1e-9, "{largest}");
    assert_eq!(face, faces[1]);
}

/// §3.1's closed-form shells on analytic faces, which S1 leaves to their exact offsets:
/// with every opt-in fix on they keep their closed forms.
#[test]
fn analytic_shells_keep_their_closed_forms() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::kernel::UpstreamFixes;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_cylinder, create_sphere, create_torus};
    use std::f64::consts::PI;
    let fixed = || {
        let mut k = Kernel::default();
        for name in UpstreamFixes::NAMES {
            *k.fixes.flag_mut(name).unwrap() = true;
        }
        k
    };
    // the cup r10 h20 open at its top, t2
    let mut k = fixed();
    let cup = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    let top = planar_faces_at(&k, &cup, 2, 20.0);
    let mut b = shell(&mut k, cup, -2.0, &top).unwrap();
    let want = PI * (100.0 * 20.0 - 64.0 * 18.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "cup {got} vs {want}");
    // the closed sphere R10, t2: a sealed void
    let mut k = fixed();
    let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    let mut b = shell(&mut k, ball, -2.0, &[]).unwrap();
    let want = 4.0 / 3.0 * PI * (1000.0 - 512.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "sphere {got} vs {want}");
    // the closed torus (20, 5), t1
    let mut k = fixed();
    let ring = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    let mut b = shell(&mut k, ring, -1.0, &[]).unwrap();
    let want = 2.0 * PI * PI * 20.0 * (25.0 - 16.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "torus {got} vs {want}");
}

/// A planar version of the disappearing rib in SolidCraft #16307: the xz outline
/// of a 20 mm block cut down to z14 beside a 1 mm rib, chamfered 1 mm at its top.
/// Its area is 20*14 + 1*5 + 1/2 = 285.5 mm2, swept 20 mm along y.
fn chamfered_rib(k: &mut Kernel) -> Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::Vec3;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;

    k.fixes = solidcore::kernel::UpstreamFixes::all();
    let outline = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 14.0),
        (1.0, 14.0),
        (1.0, 20.0),
        (0.0, 19.0),
    ];
    let curves: Vec<Curve> = outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .map(|(&(x0, z0), &(x1, z1))| {
            Curve::from(
                create_line_segment(Vec3::new(x0, 0.0, z0), Vec3::new(x1, 0.0, z1)).unwrap(),
            )
        })
        .collect();
    let refs: Vec<_> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 1.0, 0.0), 20.0, true).unwrap()
}

/// Once t reaches half the rib's width, its cavity has no positive volume.
/// The remaining mitred cavity is (20-2t) by (20-2t) by (14-t), open at z0.
#[test]
fn shell_removes_a_chamfered_ribs_vanished_cavity() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::error::EntityRef;
    use solidcore::geom::attribute::{Attribute, Behavior};

    for t in [0.5_f64, 1.0, 2.0] {
        let mut k = Kernel::default();
        let mut body = chamfered_rib(&mut k);
        assert!((volume(&k, &mut body).unwrap() - 5710.0).abs() < 1e-7);
        // Source reconstruction must not alias the untouched outer face's metadata.
        let rights = planar_faces_at(&k, &body, 0, 20.0);
        assert_eq!(rights.len(), 1, "t={t}: one outer face on x=20 before");
        for &right in &rights {
            body.add_attribute(
                EntityRef::Face(right),
                Attribute::new(30001, Behavior::Copy),
            )
            .unwrap();
        }
        let open = planar_faces_at(&k, &body, 2, 0.0);
        assert_eq!(open.len(), 1);
        let mut made = shell(&mut k, body, -t, &open).unwrap();
        assert!(brep_is_manifold_solid(&made).unwrap());
        let rights = planar_faces_at(&k, &made, 0, 20.0);
        assert_eq!(rights.len(), 1, "t={t}: one outer face on x=20 after");
        for right in rights {
            assert!(
                made.find_attribute(EntityRef::Face(right), 30001).is_some(),
                "t={t}: the outer face keeps its attribute"
            );
        }
        for (axis, at) in [(0, 0.0), (0, 1.0), (2, 14.0)] {
            for other in planar_faces_at(&k, &made, axis, at) {
                assert!(made.find_attribute(EntityRef::Face(other), 30001).is_none());
            }
        }
        let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
        let want = 5710.0 - det::powi(20.0 - 2.0 * t, 2) * (14.0 - t);
        let got = volume(&k, &mut made).unwrap();
        assert!((got - want).abs() < 1e-7, "t={t}: {got} vs {want}");
    }
}

/// Below the half-width event, the rib's mitred cavity still has positive area.
#[test]
fn shell_keeps_a_chamfered_ribs_cavity_below_half_its_width() {
    use offset_fixture::{planar_faces_at, shell};

    let mut k = Kernel::default();
    let mut body = chamfered_rib(&mut k);
    assert!((volume(&k, &mut body).unwrap() - 5710.0).abs() < 1e-7);
    let open = planar_faces_at(&k, &body, 2, 0.0);
    assert_eq!(open.len(), 1);
    let t = 0.4;
    let mut made = shell(&mut k, body, -t, &open).unwrap();
    assert!(brep_is_manifold_solid(&made).unwrap());
    let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
    assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
    let width = 20.0 - 2.0 * t;
    let rib_area = (1.0 - 2.0 * t) * (5.5 + (1.0 - 2.0_f64.sqrt()) * t);
    let want = 5710.0 - width * (width * (14.0 - t) + rib_area);
    let got = volume(&k, &mut made).unwrap();
    assert!((got - want).abs() < 1e-7, "{got} vs {want}");
}

/// The same rib with a radius-2 cylindrical round, reproducing the reporter's
/// collapsed-round refusal as well as the planar rib's disappearing cavity.
#[test]
fn shell_removes_a_rounded_ribs_vanished_cavity() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::boolean::api_brep::boolean;
    use solidcore::geom::a_object::BooleanOperation;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;

    for t in [1.0_f64, 2.0] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let edge = body
            .edges()
            .iter()
            .find(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                    let p = c.evaluate_point(&k, u).unwrap();
                    p.x.abs() < 1e-9 && (p.z - 20.0).abs() < 1e-9
                })
            })
            .map(|(id, _)| id)
            .unwrap();
        fillet_edges(&mut k, &mut body, &[edge], 2.0, 1, 1, 1.0).unwrap();
        let tool = create_box(&mut k, Point3::new(2.0, -1.0, 14.0), 20.0, 22.0, 8.0).unwrap();
        let mut body = boolean(&mut k, body, tool, BooleanOperation::Difference)
            .unwrap()
            .result;
        // 20 * (20*14 + 2*4 + pi*2^2/4).
        let input = 5760.0 + 20.0 * std::f64::consts::PI;
        assert!((volume(&k, &mut body).unwrap() - input).abs() < 1e-7);
        let open = planar_faces_at(&k, &body, 2, 0.0);
        assert_eq!(open.len(), 1);
        let mut made = shell(&mut k, body, -t, &open).unwrap();
        assert!(brep_is_manifold_solid(&made).unwrap());
        let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
        let want = input - det::powi(20.0 - 2.0 * t, 2) * (14.0 - t);
        let got = volume(&k, &mut made).unwrap();
        assert!((got - want).abs() < 1e-7, "t={t}: {got} vs {want}");
    }
}

/// An opening does not move inward: a half-width wall does not consume the rib
/// when either of its opposing faces is open. Both variants keep a finite cavity.
#[test]
fn shell_keeps_a_ribs_cavity_when_an_opposing_face_is_open() {
    use offset_fixture::{planar_faces_at, shell};

    for open_x in [0.0, 1.0] {
        let mut k = Kernel::default();
        let body = chamfered_rib(&mut k);
        let open = planar_faces_at(&k, &body, 0, open_x);
        assert_eq!(open.len(), 1);
        let t = 0.5;
        let mut made = shell(&mut k, body, -t, &open).unwrap();
        assert!(brep_is_manifold_solid(&made).unwrap());
        let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
        let left = if open_x == 0.0 { 0.0 } else { t };
        let rib_right = if open_x == 1.0 { 1.0 } else { 1.0 - t };
        let base_area = (20.0 - t - left) * (14.0 - 2.0 * t);
        let rib_height = 19.0 + (left + rib_right) / 2.0 - 2.0_f64.sqrt() * t - (14.0 - t);
        let cavity = (20.0 - 2.0 * t) * (base_area + (rib_right - left) * rib_height);
        let want = 5710.0 - cavity;
        let got = volume(&k, &mut made).unwrap();
        assert!(
            (got - want).abs() < 1e-7,
            "open x={open_x}: {got} vs {want}"
        );
    }
}

/// #18239, #22783: a 2 x 2 x 2 square boss on a 20 x 20 x 10 block, shelled closed. At a wall
/// of 1 the boss's opposite sides' offsets meet on one plane (half its width): what the boss
/// would hold of the cavity has no volume, so the boss stays solid and the cavity is the
/// block's alone, 18 x 18 x 8. A wall 5e-8 thinner would leave the boss a cavity 1e-7 wide:
/// within the body's tolerance, the tolerance by which its walls are found meeting, so no
/// solid can be built there and the boss stays solid as at 1 (#25011): the cavity is the
/// block's alone, (20 - 2t)^2 (10 - 2t). At 0.9 it builds: the block's cavity
/// (18.2 x 18.2 x 8.2) and the boss's (0.2 x 0.2 x 2).
#[test]
fn square_boss_inset_by_half_its_width_stays_solid() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let part = |k: &mut Kernel| {
        let block = create_box(k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let boss = create_box(k, Point3::new(-1.0, -1.0, 10.0), 2.0, 2.0, 2.0).unwrap();
        boolean_union(k, block, boss).unwrap()
    };
    let mut k = Kernel::default();
    let boss = part(&mut k);
    let mut b = shell(&mut k, boss, -1.0, &[]).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    let want = 4008.0 - 18.0 * 18.0 * 8.0;
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "{got} vs {want}");
    let wall = 1.0 - 5e-8;
    let mut k = Kernel::default();
    let boss = part(&mut k);
    // the cavity it would leave, 2 (1 - wall), lies within the body's tolerance
    assert!(
        2.0 * (1.0 - wall) <= boss.tolerance(),
        "{}",
        boss.tolerance()
    );
    let mut b = shell(&mut k, boss, -wall, &[]).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    let want = 4008.0 - (20.0 - 2.0 * wall) * (20.0 - 2.0 * wall) * (10.0 - 2.0 * wall);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "{got} vs {want}");
    let mut k = Kernel::default();
    let boss = part(&mut k);
    let mut b = shell(&mut k, boss, -0.9, &[]).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    let want = 4008.0 - (18.2 * 18.2 * 8.2 + 0.2 * 0.2 * 2.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "{got} vs {want}");
}

/// The volume of the box `[-a, a] x [-b, b] x [-c, c]` intersected with the ball of radius `r`,
/// both about the origin: each slice at height `z` is the rectangle cut by the disc of radius
/// `rho = sqrt(r^2 - z^2)`, of area `4 int_0^min(a, rho) min(b, sqrt(rho^2 - x^2)) dx`, closed
/// by `int sqrt(rho^2 - x^2) dx = x sqrt(rho^2 - x^2) / 2 + rho^2 asin(x / rho) / 2`, and the
/// slices are summed by Simpson's rule over `n` steps.
#[allow(clippy::disallowed_methods)] // the test's closed form
fn box_ball_volume(a: f64, b: f64, c: f64, r: f64, n: usize) -> f64 {
    use solidcore::math::det;
    let slice = |z: f64| {
        let rho2 = r * r - z * z;
        if rho2 <= 0.0 {
            return 0.0;
        }
        let rho = rho2.sqrt();
        let f = |x: f64| {
            x * (rho2 - x * x).max(0.0).sqrt() / 2.0 + rho2 * det::asin((x / rho).min(1.0)) / 2.0
        };
        let top = a.min(rho);
        if rho <= b {
            return 4.0 * f(top);
        }
        let xb = (rho2 - b * b).sqrt();
        if top <= xb {
            4.0 * b * top
        } else {
            4.0 * (b * xb + f(top) - f(xb))
        }
    };
    let lo = -c.min(r);
    let hi = c.min(r);
    let h = (hi - lo) / n as f64;
    let mut sum = slice(lo) + slice(hi);
    for i in 1..n {
        sum += slice(lo + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

/// #25013: the 60 x 40 x 25 block intersected with a ball of radius 35.75 about its centre (a
/// convex body: the block with its vertical edges and corners shaved), shelled closed at `t`.
/// The points at least `t` inside a convex body are the block inset by `t` intersected with the
/// ball of radius 35.75 - `t`, and the mitred offset is that set (every edge of the body is
/// convex), so the shell is the difference of the two boxes-in-balls ([`box_ball_volume`]).
/// From 0.7917 the inset sides meet again across the ball's band at mid-height; the shell was
/// refused from there (0.795) on. At 0.5 it built, 4714.624022 mm³, which checks the quadrature.
#[test]
fn a_block_rounded_by_a_ball_shells_to_its_inset() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_intersection;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_sphere};
    let r = 35.75;
    let outer = box_ball_volume(30.0, 20.0, 12.5, r, 200_000);
    let want = |t: f64| outer - box_ball_volume(30.0 - t, 20.0 - t, 12.5 - t, r - t, 200_000);
    assert!((want(0.5) - 4714.624022).abs() < 1e-5, "{}", want(0.5));
    for t in [0.5, 0.8, 2.4, 3.0] {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0).unwrap();
        let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 12.5), r).unwrap();
        let body = boolean_intersection(&mut k, block, ball).unwrap();
        let mut b = shell(&mut k, body, -t, &[]).unwrap_or_else(|e| panic!("wall {t}: {e}"));
        assert!(brep_is_manifold_solid(&b).unwrap());
        let got = volume(&k, &mut b).unwrap();
        let want = want(t);
        assert!(
            (got - want).abs() <= 1e-6 * want,
            "wall {t}: {got} vs {want}"
        );
    }
}

/// #25012: a 4.8 mm cube centred on the top of a cylinder of radius `r` and height `h`, shelled
/// closed at `t`. At a wall over half the cube's width every point of the cube lies within the
/// wall of its sides, so it holds no cavity and the cavity is the cylinder's alone, the
/// cylinder inset by the wall: pi (r^2 h - (r - t)^2 (h - 2t)) + 4.8^3. The issue's sizes that
/// were refused (30 x 60 at 2.5, 3 and 4; 30 x 30 and 31 x 62 at 3) with two that built
/// (20 x 40 and 30 x 50 at 3), all against that closed form.
#[test]
fn a_cube_on_a_cylinder_thinner_than_twice_the_wall_stays_solid() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    let cases = [
        (30.0, 60.0, 3.0),
        (30.0, 60.0, 2.5),
        (30.0, 60.0, 4.0),
        (30.0, 30.0, 3.0),
        (31.0, 62.0, 3.0),
        (20.0, 40.0, 3.0),
        (30.0, 50.0, 3.0),
    ];
    for (r, h, t) in cases {
        let mut k = Kernel::default();
        let cylinder = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, h).unwrap();
        let cube = create_box(&mut k, Point3::new(-2.4, -2.4, h), 4.8, 4.8, 4.8).unwrap();
        let body = boolean_union(&mut k, cylinder, cube).unwrap();
        let mut b = shell(&mut k, body, -t, &[])
            .unwrap_or_else(|e| panic!("cylinder {r} x {h}, wall {t}: {e}"));
        assert!(brep_is_manifold_solid(&b).unwrap());
        let want = std::f64::consts::PI * (r * r * h - (r - t) * (r - t) * (h - 2.0 * t))
            + 4.8 * 4.8 * 4.8;
        let got = volume(&k, &mut b).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "cylinder {r} x {h}, wall {t}: {got} vs {want}"
        );
    }
}

/// #25010: a stepped boss, two 2 x 2 bosses side by side on a 20 x 20 x 10 block, one `high`
/// tall at y in [-2, 0] and one `low` tall at y in [0, 2], shelled closed. The boss is not
/// convex (its lower top meets the step at a concave edge), but every face of it, and the
/// block's top, faces along x or runs along it. From a wall of half the boss's width (1) on,
/// every point of it lies within the wall of its x = -1 or x = 1 side, so it holds no cavity
/// and the cavity is the block's alone: (20 - 2t)^2 (10 - 2t). Below half, at 0.9, the boss
/// keeps its mitred cavity, 0.2 wide in x, from the block's (z = 9.1) to 0.9 under each top,
/// y in [-1.1, 1.1] up to `low - 0.9` and the strip y in [-1.1, -0.9] (0.9 clear of the step)
/// on up to `high - 0.9`.
#[test]
fn stepped_boss_inset_by_half_its_width_stays_solid() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let part = |k: &mut Kernel, high: f64, low: f64| {
        let block = create_box(k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let a = create_box(k, Point3::new(-1.0, -2.0, 10.0), 2.0, 2.0, high).unwrap();
        let b = create_box(k, Point3::new(-1.0, 0.0, 10.0), 2.0, 2.0, low).unwrap();
        let block = boolean_union(k, block, a).unwrap();
        boolean_union(k, block, b).unwrap()
    };
    // the corpus's pads differ by 1e-5 in height, the issue's by a fifth of their width
    for (high, low) in [(2.0, 1.6), (2.000_01, 2.0)] {
        let solid = 4000.0 + 4.0 * (high + low);
        for t in [1.0, 1.2, 1.5] {
            let mut k = Kernel::default();
            let body = part(&mut k, high, low);
            let mut b = shell(&mut k, body, -t, &[])
                .unwrap_or_else(|e| panic!("pads {high}/{low}, wall {t}: {e}"));
            assert!(brep_is_manifold_solid(&b).unwrap());
            let want = solid - (20.0 - 2.0 * t) * (20.0 - 2.0 * t) * (10.0 - 2.0 * t);
            let got = volume(&k, &mut b).unwrap();
            assert!(
                (got - want).abs() <= 1e-8 * want,
                "pads {high}/{low}, wall {t}: {got} vs {want}"
            );
        }
        let t = 0.9;
        let mut k = Kernel::default();
        let body = part(&mut k, high, low);
        let mut b = shell(&mut k, body, -t, &[]).unwrap();
        assert!(brep_is_manifold_solid(&b).unwrap());
        // from z = 10 - t to 10 + low - t, and the strip on to 10 + high - t
        let boss = 0.2 * (2.2 * low + 0.2 * (high - low));
        let want = solid - (18.2 * 18.2 * 8.2 + boss);
        let got = volume(&k, &mut b).unwrap();
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "pads {high}/{low}, wall {t}: {got} vs {want}"
        );
    }
}

/// #25011: the issue's 60 x 40 x 25 block with a 4.8 mm cube on top, turned about its
/// vertical axis by `angle` degrees about its centre at x = `at`, shelled closed at 2.4 mm,
/// half the cube's width. Turning the cube does not change its width: its two pairs of
/// opposite sides inset onto one plane each and it holds no cavity, as unturned (#22783), so
/// the cavity is the block's alone, 55.2 x 35.2 x 20.2, and the shell 60110.592 - 39249.408 =
/// 20861.184 mm³ wherever the cube stands. The turn rounds the cube's sides, so their insets
/// miss each other by a rounding step, one way or the other according to where it stands.
#[test]
fn turned_square_boss_inset_by_half_its_width_stays_solid_wherever_it_stands() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
    let want = 60_110.592 - 55.2 * 35.2 * 20.2;
    let mut cases: Vec<(f64, f64)> = [0.0, 1.0, 2.0, 3.0, 5.0, 7.5, 10.0, 15.0, 20.0, 25.0]
        .into_iter()
        .map(|at| (at, 45.0))
        .collect();
    cases.extend(
        [10.0, 30.0, 60.0, 90.0]
            .into_iter()
            .map(|angle| (0.0, angle)),
    );
    for (at, angle) in cases {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0).unwrap();
        let mut pad = create_box(&mut k, Point3::new(at - 2.4, -2.4, 25.0), 4.8, 4.8, 4.8).unwrap();
        api_rotate(
            &mut k,
            Some(TransformObject::Brep(&mut pad)),
            Point3::new(at, 0.0, 25.0),
            Vec3::new(0.0, 0.0, 1.0),
            angle,
        )
        .unwrap();
        let body = boolean_union(&mut k, block, pad).unwrap();
        let mut b = shell(&mut k, body, -2.4, &[])
            .unwrap_or_else(|e| panic!("cube at x = {at} turned {angle}°: {e}"));
        assert!(brep_is_manifold_solid(&b).unwrap());
        let got = volume(&k, &mut b).unwrap();
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "cube at x = {at} turned {angle}°: {got} vs {want}"
        );
    }
}

/// A 200 x 200 x 40 block (z -40..0) with a blind hole of radius 25 about (50, 25) from its
/// top down to z = -29, so an 11 thick floor lies under the hole (tangency-labs/solidcraft#21674,
/// rebuilt from upstream's `Fillet/box_diff_cyl_big_rad.smb`).
fn blind_hole_block(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    let block = create_box(k, Point3::new(-100.0, -100.0, -40.0), 200.0, 200.0, 40.0).unwrap();
    let hole = create_cylinder(k, Point3::new(50.0, 25.0, -29.0), 25.0, 40.0).unwrap();
    let mut part = boolean_difference(k, block, hole).unwrap();
    part.refresh_cached_topology();
    part
}

/// The block's inset by `wall`, unmerged with extended convex edges (the executive's own
/// `do_solid_offset`, as the goldens unit `offset.offset_executive_p2` runs it), the planar
/// face at `open` (axis, value) left in place.
fn unmerged_inset(wall: f64, open: (usize, f64)) -> solidcore::Result<Brep> {
    unmerged_inset_of(blind_hole_block, wall, open)
}

/// [`unmerged_inset`] of the part `build` makes.
fn unmerged_inset_of(
    build: fn(&mut Kernel) -> Brep,
    wall: f64,
    open: (usize, f64),
) -> solidcore::Result<Brep> {
    unmerged_inset_with_steps(build, wall, open, None)
}

/// [`unmerged_inset_of`], the check for crossed planar insets given `steps` steps where that
/// is `Some` (its default where `None`).
fn unmerged_inset_with_steps(
    build: fn(&mut Kernel) -> Brep,
    wall: f64,
    open: (usize, f64),
    steps: Option<usize>,
) -> solidcore::Result<Brep> {
    use offset_fixture::planar_faces_at;
    use solidcore::offset::offset_executive::p1::OffsetOperation;
    use solidcore::offset::offset_executive::p2::SolidOffsetOptions;
    let mut k = Kernel::default();
    let mut part = build(&mut k);
    let faces = planar_faces_at(&k, &part, open.0, open.1);
    assert_eq!(faces.len(), 1, "{open:?}");
    let mut executive = OffsetExecutive::new(OffsetOperation::SolidOffset, wall, part.tolerance());
    executive.set_inset(true);
    executive.set_extend_convex_edges(true);
    executive.set_shell_faces(&faces);
    if let Some(steps) = steps {
        executive.set_crossing_witness_steps(steps);
    }
    let mut notifications = Notifications::new(&mut part);
    executive.do_solid_offset(
        &mut k,
        Some(&mut part),
        SolidOffsetOptions::default(),
        &mut notifications.context(),
    )
}

/// #21674: the block's unmerged inset by 10 with a side (y = -100) left in place moves the
/// bottom up to z = -30 and the hole's floor down to z = -39: the two insets cross (the floor
/// is 11 thick, less than two walls), so the inset has a through-hole there. Unmerged, the
/// offset keeps the input's topology and returned a body whose hole wall passes through the
/// inset bottom; it is refused as walls meeting across the floor, naming half the floor,
/// 5.5, the largest wall at which the insets do not cross. At 5 (the insets 1 apart) and with
/// the bottom left in place (nothing crosses) it builds as before.
#[test]
fn unmerged_inset_whose_floors_cross_is_refused_naming_half_the_floor() {
    let err = unmerged_inset(10.0, (1, -100.0)).unwrap_err();
    let Some(&Reason::Offset(OffsetFailure::WallsMeetAcross {
        distance, largest, ..
    })) = err.failure().map(|f| &f.reason)
    else {
        panic!("wall 10: not walls meeting across the floor: {err}");
    };
    assert!((largest - 5.5).abs() <= 1e-9, "{largest}");
    assert!((distance - 10.0).abs() <= 1e-12, "{distance}");
    assert_eq!(err.kind(), ErrorKind::OffsetCollapses);
    for (wall, open) in [(5.0, (1, -100.0)), (10.0, (2, -40.0))] {
        let result = unmerged_inset(wall, open);
        assert!(result.is_ok(), "wall {wall} open {open:?}: {result:?}");
    }
}

/// A 200 x 200 x 40 block (z -40..0) on a boss 130 x 180 x 40 under it (x -90..40,
/// y -90..90, z -80..-40), with a blind pocket 60 x 60 (x 0..60, y -30..30) from the top
/// down to z = -29. The pocket's floor lies 11 above the block's bottom over x 40..60 only
/// (the strip beside the boss) and 51 above the boss's bottom over the rest: the floor and
/// the bottom overlap, seen from above, in a strip that is a strict part of each.
fn pocket_over_strip_block(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let block = create_box(k, Point3::new(-100.0, -100.0, -40.0), 200.0, 200.0, 40.0).unwrap();
    let boss = create_box(k, Point3::new(-90.0, -90.0, -80.0), 130.0, 180.0, 40.0).unwrap();
    let pocket = create_box(k, Point3::new(0.0, -30.0, -29.0), 60.0, 60.0, 40.0).unwrap();
    let body = boolean_union(k, block, boss).unwrap();
    let mut part = boolean_difference(k, body, pocket).unwrap();
    part.refresh_cached_topology();
    part
}

/// #21674 (review): the unmerged inset by 10 of [`pocket_over_strip_block`] with a side
/// (y = -100) left in place moves the bottom up to z = -30 and the pocket's floor down to
/// z = -39 over the strip x 40..70 where the floor is 11 thick, so the insets cross there
/// though neither offset face's interior point lies over the other face (the floor's is
/// over the boss, the bottom's away from the pocket): a single interior point per face
/// misses it. The crossing is found on the faces' boundaries and
/// refused, naming half the floor. At 5 (the insets 1 apart) and with the bottom left in
/// place it builds.
#[test]
fn unmerged_inset_whose_floor_partly_crosses_the_bottom_is_refused() {
    let err = unmerged_inset_of(pocket_over_strip_block, 10.0, (1, -100.0)).unwrap_err();
    let Some(&Reason::Offset(OffsetFailure::WallsMeetAcross {
        distance, largest, ..
    })) = err.failure().map(|f| &f.reason)
    else {
        panic!("wall 10: not walls meeting across the floor: {err}");
    };
    assert!((largest - 5.5).abs() <= 1e-9, "{largest}");
    assert!((distance - 10.0).abs() <= 1e-12, "{distance}");
    assert_eq!(err.kind(), ErrorKind::OffsetCollapses);
    for (wall, open) in [(5.0, (1, -100.0)), (10.0, (2, -40.0))] {
        let result = unmerged_inset_of(pocket_over_strip_block, wall, open);
        assert!(result.is_ok(), "wall {wall} open {open:?}: {result:?}");
    }
}

/// A 200 x 200 x 40 block (z -40..0) with two blind pockets 40 x 40 from its top: one
/// (x -70..-30, y -20..20) down to z = -29, its floor 11 above the bottom, and one (x 30..70,
/// y -20..20) down to z = -29.5, its floor 10.5 above the bottom.
fn two_pocket_block(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let block = create_box(k, Point3::new(-100.0, -100.0, -40.0), 200.0, 200.0, 40.0).unwrap();
    let wide = create_box(k, Point3::new(-70.0, -20.0, -29.0), 40.0, 40.0, 40.0).unwrap();
    let narrow = create_box(k, Point3::new(30.0, -20.0, -29.5), 40.0, 40.0, 40.0).unwrap();
    let body = boolean_difference(k, block, wide).unwrap();
    let mut part = boolean_difference(k, body, narrow).unwrap();
    part.refresh_cached_topology();
    part
}

/// The wall named by a refusal of walls meeting across, or `None` where the inset built.
fn crossing_refusal(result: solidcore::Result<Brep>) -> Option<f64> {
    match result {
        Ok(_) => None,
        Err(err) => {
            let Some(&Reason::Offset(OffsetFailure::WallsMeetAcross {
                distance, largest, ..
            })) = err.failure().map(|f| &f.reason)
            else {
                panic!("not walls meeting across a floor: {err}");
            };
            assert!((distance - 10.0).abs() <= 1e-12, "{distance}");
            Some(largest)
        }
    }
}

/// #21674 (review): the unmerged inset by 10 of [`two_pocket_block`] with a side (y = -100)
/// left in place crosses the bottom's inset under both pockets (floors 11 and 10.5 thick,
/// less than two walls). With its steps the check refuses it naming half the thinner floor,
/// 5.25. With no steps it finds no crossing and the inset builds, as before the check. With
/// the fewest steps that find a crossing the scan runs out before the other pair: the
/// crossing found is real, so the inset is still refused, naming half the floor it found.
/// The scan judges the 11 thick floor first, so that is 5.5 (and the steps are found by
/// search, not taken from a count of the scan's work).
#[test]
fn unmerged_inset_whose_crossing_check_runs_out_after_a_crossing_is_refused() {
    let at = |steps: Option<usize>| {
        crossing_refusal(unmerged_inset_with_steps(
            two_pocket_block,
            10.0,
            (1, -100.0),
            steps,
        ))
    };
    let full = at(None).expect("wall 10: the crossings are refused");
    assert!((full - 5.25).abs() <= 1e-9, "{full}");
    assert_eq!(at(Some(0)), None, "no steps: the inset builds as before");
    // the fewest steps with a refusal: more steps take the same scan further, so once a
    // crossing is found it stays found
    let mut high = 1;
    while at(Some(high)).is_none() {
        high *= 2;
        assert!(high <= 1 << 20, "no refusal within {high} steps");
    }
    let mut low = high / 2;
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if at(Some(mid)).is_some() {
            high = mid;
        } else {
            low = mid;
        }
    }
    let first = at(Some(high)).expect("refused at the fewest steps");
    assert!((first - 5.5).abs() <= 1e-9, "{high} steps: {first}");
}

// ---- Stage S2 (mitres): pure-function closed raw offset surface Σ (#13827 §1.2, §6 step 2) ----

#[test]
fn s2_box_shell_and_solid_offset_close_exactly() {
    use offset_fixture::planar_faces_at;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    body.refresh_cached_topology();

    // 1. Closed inward shell by -2.0: 6 sheets, 12 edges, 8 vertices on [2, 38] x [2, 28] x [2, 8].
    let closed_spec = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: BTreeSet::new(),
    };
    let raw =
        build_raw_offset_surface(&k, &mut body, &closed_spec, &MitreOptions::default()).unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "closed shell defects: {:?}",
        report.defects
    );
    assert_eq!(raw.sheets.len(), 6);
    assert_eq!(raw.edges.len(), 12);
    assert_eq!(raw.vertices.len(), 8);
    assert!(
        report.max_endpoint_gap < 1e-9,
        "gap {}",
        report.max_endpoint_gap
    );
    assert!(
        report.max_sheet_gap < 1e-9,
        "sheet gap {}",
        report.max_sheet_gap
    );

    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_z, mut max_z) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in &raw.vertices {
        min_x = min_x.min(v.point.x);
        max_x = max_x.max(v.point.x);
        min_y = min_y.min(v.point.y);
        max_y = max_y.max(v.point.y);
        min_z = min_z.min(v.point.z);
        max_z = max_z.max(v.point.z);
    }
    assert!((min_x - 2.0).abs() < 1e-9 && (max_x - 38.0).abs() < 1e-9);
    assert!((min_y - 2.0).abs() < 1e-9 && (max_y - 28.0).abs() < 1e-9);
    assert!((min_z - 2.0).abs() < 1e-9 && (max_z - 8.0).abs() < 1e-9);

    // 2. Open-top inward shell by -2.0: top stays at z = 10, bottom at z = 2.
    let top = planar_faces_at(&k, &body, 2, 10.0);
    assert_eq!(top.len(), 1);
    let open_spec = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: top.into_iter().collect(),
    };
    let raw_open =
        build_raw_offset_surface(&k, &mut body, &open_spec, &MitreOptions::default()).unwrap();
    let rep_open = raw_open.verify_closed(&k).unwrap();
    assert!(
        rep_open.is_closed(),
        "open shell defects: {:?}",
        rep_open.defects
    );
    let max_open_z = raw_open
        .vertices
        .iter()
        .map(|v| v.point.z)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_open_z = raw_open
        .vertices
        .iter()
        .map(|v| v.point.z)
        .fold(f64::INFINITY, f64::min);
    assert!((max_open_z - 10.0).abs() < 1e-9 && (min_open_z - 2.0).abs() < 1e-9);

    // 3. Outward solid offset by +2.0: vertices on [-2, 42] x [-2, 32] x [-2, 12].
    let out_spec = OffsetSpec::SolidOffset { distance: 2.0 };
    let raw_out =
        build_raw_offset_surface(&k, &mut body, &out_spec, &MitreOptions::default()).unwrap();
    let rep_out = raw_out.verify_closed(&k).unwrap();
    assert!(
        rep_out.is_closed(),
        "outward offset defects: {:?}",
        rep_out.defects
    );
    let min_out_x = raw_out
        .vertices
        .iter()
        .map(|v| v.point.x)
        .fold(f64::INFINITY, f64::min);
    let max_out_x = raw_out
        .vertices
        .iter()
        .map(|v| v.point.x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((min_out_x - (-2.0)).abs() < 1e-9 && (max_out_x - 42.0).abs() < 1e-9);
}

#[test]
fn s2_analytic_solids_cylinder_sphere_torus_close_and_collapse() {
    use offset_fixture::planar_faces_at;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::{create_cylinder, create_sphere, create_torus};
    use std::collections::BTreeSet;

    let mut k = Kernel::default();

    // 1. Cylinder cup (r=10, h=20, open top, t=-2).
    let mut cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    cyl.refresh_cached_topology();
    let cyl_top = planar_faces_at(&k, &cyl, 2, 20.0);
    assert_eq!(cyl_top.len(), 1);
    let raw_cyl = build_raw_offset_surface(
        &k,
        &mut cyl,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: cyl_top.into_iter().collect(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_cyl = raw_cyl.verify_closed(&k).unwrap();
    assert!(
        rep_cyl.is_closed(),
        "cylinder cup defects: {:?}",
        rep_cyl.defects
    );

    // 2. Closed sphere (R=10): t=-2 closes; t=-10 collapses to spine -> Collapses refusal.
    let mut sph = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    sph.refresh_cached_topology();
    let raw_sph = build_raw_offset_surface(
        &k,
        &mut sph,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_sph = raw_sph.verify_closed(&k).unwrap();
    assert!(rep_sph.is_closed(), "sphere defects: {:?}", rep_sph.defects);

    let err_sph = build_raw_offset_surface(
        &k,
        &mut sph,
        &OffsetSpec::Shell {
            thickness: -10.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_sph.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::Collapses { .. }))
        ),
        "expected Collapses at r + d = 0, got {err_sph:?}"
    );

    // 3. Closed torus (R=20, r=5): t=-1 Regular, t=-5 Collapses (Spine), t=-7 Inverted swallowtail.
    let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    tor.refresh_cached_topology();
    let raw_tor = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -1.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_tor = raw_tor.verify_closed(&k).unwrap();
    assert!(
        rep_tor.is_closed(),
        "torus t=-1 defects: {:?}",
        rep_tor.defects
    );

    let err_tor = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -5.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_tor.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::Collapses { .. }))
        ),
        "expected torus Collapses at r + d = 0, got {err_tor:?}"
    );

    let raw_tor_inv = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -7.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    assert!(raw_tor_inv.sheets.iter().any(|s| matches!(
        s.role,
        SheetRole::OffsetFace {
            class: SheetClass::Inverted,
            ..
        }
    )));
    let rep_tor_inv = raw_tor_inv.verify_closed(&k).unwrap();
    assert!(
        rep_tor_inv.is_closed(),
        "inverted torus defects: {:?}",
        rep_tor_inv.defects
    );
}

#[test]
fn s2_parabolic_sheet_thicken_one_sided_symmetric_and_fold_refusal() {
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec, SheetRole,
    };

    let mut k = Kernel::default();
    for two_spans in [false, true] {
        let mut sheet = parabola_sheet(&mut k, two_spans);

        // One-sided thicken (0, 2) and symmetric thicken (-1, 1) in one pass (§1.5).
        for (d1, d2) in [(0.0, 2.0), (-2.0, 0.0), (-1.0, 1.0)] {
            let raw = build_raw_offset_surface(
                &k,
                &mut sheet,
                &OffsetSpec::Thicken { d1, d2 },
                &MitreOptions::default(),
            )
            .unwrap();
            let report = raw.verify_closed(&k).unwrap();
            assert!(
                report.is_closed(),
                "two_spans={two_spans} ({d1}, {d2}) defects: {:?}",
                report.defects
            );
            assert_eq!(raw.sheets.len(), 6, "2 offset sheets + 4 step walls");
            let step_count = raw
                .sheets
                .iter()
                .filter(|s| matches!(s.role, SheetRole::StepWall { .. }))
                .count();
            assert_eq!(step_count, 4);
        }

        // Fold refusal at t = 11 toward centre of curvature (apex radius = 10, D5).
        // Check both signs because the parabola's normal points toward or away from focus.
        let r_neg = build_raw_offset_surface(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: -11.0, d2: 0.0 },
            &MitreOptions::default(),
        );
        let r_pos = build_raw_offset_surface(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: 0.0, d2: 11.0 },
            &MitreOptions::default(),
        );
        let fold_err = r_neg
            .err()
            .or_else(|| r_pos.err())
            .expect("one direction must fold");
        let Some(&Reason::Offset(OffsetFailure::Folds { largest, .. })) =
            fold_err.failure().map(|f| &f.reason)
        else {
            panic!("expected OffsetFailure::Folds naming 10, got {fold_err:?}");
        };
        assert!((largest - 10.0).abs() < 1e-2, "largest={largest}");
    }
}

#[test]
fn s2_k4_vertex_mitre_graph_splits_non_concurring_apex() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_pyramid;
    use solidcore::topology::brep::p1 as bp1;
    use std::collections::BTreeMap;

    let mut k = Kernel::default();
    let mut pyr = create_pyramid(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 15.0).unwrap();
    pyr.refresh_cached_topology();

    // Assign unequal inward displacements to opposite pairs of side faces so the 4 sloped
    // planes no longer meet at a single apex point, forcing a k = 4 vertex mitre graph split.
    let mut displacements = BTreeMap::new();
    for f in bp1::faces(&pyr, None).unwrap() {
        let surf = pyr.face(f).unwrap().surface.as_ref().unwrap();
        if let solidcore::surface::surface::p2::SurfaceKind::Plane(pl) = surf.kind() {
            let (_, n, _) = pl.is_planar();
            let d = if n.z.abs() > 0.99 {
                -1.0 // base
            } else if n.x.abs() > n.y.abs() {
                -2.0 // E/W sides
            } else {
                -1.0 // N/S sides
            };
            displacements.insert(f, d);
        }
    }

    let raw = build_raw_offset_surface(
        &k,
        &mut pyr,
        &OffsetSpec::PerFace { displacements },
        &MitreOptions::default(),
    )
    .unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "k=4 pyramid defects: {:?}",
        report.defects
    );
    let ridge_edges = raw
        .edges
        .iter()
        .filter(|e| e.kind == MitreKind::VertexGraph)
        .count();
    assert_eq!(
        ridge_edges, 1,
        "expected 1 newly minted ridge edge from k=4 apex split"
    );
    assert_eq!(
        raw.vertices.len(),
        6,
        "4 base corners + 2 split apex vertices"
    );
}

#[test]
fn s2_rig_316_step_walls_collapsed_spine_and_inverted_round_close() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    // 40 x 30 x 10 box with bottom outline filleted at radius `r`, shelled `t = -2.0` open
    // at the bottom (tangency-labs/solidcraft#316, ruling D1):
    // - r = 2.4 (> t): 4 regular r=0.4 offset rounds + 4 unified step walls
    // - r = 2.0 (= t): 4 rounds collapse to Spine -> dropped and walls mitre directly across
    // - r = 1.5 (< t): 4 Inverted swallowtail r=0.5 rounds + 4 unified step walls
    for (r, expect_steps, expect_spines, expect_inverted) in [
        (2.4_f64, 4usize, 0usize, false),
        (2.0_f64, 0usize, 4usize, false),
        (1.5_f64, 4usize, 0usize, true),
    ] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        let bottom_edges: Vec<_> = body
            .edges()
            .iter()
            .filter(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                    let p = c.evaluate_point(&k, u).unwrap();
                    p.z.abs() < 1e-9
                })
            })
            .map(|(id, _)| id)
            .collect();
        assert_eq!(bottom_edges.len(), 4);
        fillet_edges(&mut k, &mut body, &bottom_edges, r, 1, 1, 1.0).unwrap();
        body.refresh_cached_topology();

        let bottom = planar_faces_at(&k, &body, 2, 0.0);
        assert_eq!(bottom.len(), 1);
        let open_faces: BTreeSet<FaceId> = bottom.into_iter().collect();

        let raw = build_raw_offset_surface(
            &k,
            &mut body,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces,
            },
            &MitreOptions::default(),
        )
        .unwrap();
        let report = raw.verify_closed(&k).unwrap();
        assert!(
            report.is_closed(),
            "316 r={r} defects: {:?}",
            report.defects
        );
        let step_count = raw
            .sheets
            .iter()
            .filter(|s| matches!(s.role, SheetRole::StepWall { .. }))
            .count();
        assert_eq!(step_count, expect_steps, "316 r={r}: step wall count");
        assert_eq!(
            raw.dropped_spines.len(),
            expect_spines,
            "316 r={r}: spine count"
        );
        let has_inv = raw.sheets.iter().any(|s| {
            matches!(
                s.role,
                SheetRole::OffsetFace {
                    class: SheetClass::Inverted,
                    ..
                }
            )
        });
        assert_eq!(has_inv, expect_inverted, "316 r={r}: inverted sheet flag");
        if expect_spines > 0 {
            assert!(
                raw.edges.iter().any(|e| e.kind == MitreKind::AcrossSpine),
                "316 r={r}: expected AcrossSpine mitre edges"
            );
        }
    }
}

#[test]
fn s2_rig_cov_shell_again_step_walls_splice_into_sharp_neighbours() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    // 70 x 50 x 30 box with R6 vertical rounds, shelled 2 mm open on top, then Stage S2 run
    // for a second 0.5 mm shell open at the inner flat wall y = -23 (D2).
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };
    let mut box_body =
        create_box(&mut k, Point3::new(-35.0, -25.0, 0.0), 70.0, 50.0, 30.0).unwrap();
    let vertical_edges: Vec<_> = box_body
        .edges()
        .iter()
        .filter(|(_, e)| {
            let c = e.curve.as_ref().unwrap();
            let p0 = c.evaluate_point(&k, e.interval.min()).unwrap();
            let p1 = c.evaluate_point(&k, e.interval.max()).unwrap();
            (p0.x - p1.x).abs() < 1e-9 && (p0.y - p1.y).abs() < 1e-9 && (p0.z - p1.z).abs() > 1.0
        })
        .map(|(id, _)| id)
        .collect();
    assert_eq!(vertical_edges.len(), 4);
    fillet_edges(&mut k, &mut box_body, &vertical_edges, 6.0, 1, 1, 1.0).unwrap();
    box_body.refresh_cached_topology();

    let top = planar_faces_at(&k, &box_body, 2, 30.0);
    assert_eq!(top.len(), 1);
    let mut shelled = shell(&mut k, box_body, -2.0, &top).unwrap();
    shelled.refresh_cached_topology();

    let inner_wall = planar_faces_at(&k, &shelled, 1, -23.0);
    assert_eq!(inner_wall.len(), 1);
    let open_faces: BTreeSet<FaceId> = inner_wall.into_iter().collect();

    let raw = build_raw_offset_surface(
        &k,
        &mut shelled,
        &OffsetSpec::Shell {
            thickness: -0.5,
            open_faces,
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "cov-shell-again defects: {:?}",
        report.defects
    );
    let step_count = raw
        .sheets
        .iter()
        .filter(|s| matches!(s.role, SheetRole::StepWall { .. }))
        .count();
    assert_eq!(
        step_count, 2,
        "expected 2 vertical step walls along the inner flat's tangent edges"
    );
}

#[test]
fn s2_shell_rig_sweep_closes_across_varied_solids() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::{create_box, create_cone, create_wedge};
    use std::collections::BTreeSet;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };

    // 1. Cone frustum (r_bot=10, r_top=4, h=15): open bottom, open top, inward/outward solid offset.
    let mut cone = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 4.0, 15.0).unwrap();
    cone.refresh_cached_topology();
    let cone_bot = planar_faces_at(&k, &cone, 2, 0.0);
    let cone_top = planar_faces_at(&k, &cone, 2, 15.0);
    assert_eq!(cone_bot.len(), 1);
    assert_eq!(cone_top.len(), 1);

    for (label, spec) in [
        (
            "cone open bottom",
            OffsetSpec::Shell {
                thickness: -1.5,
                open_faces: cone_bot.iter().copied().collect(),
            },
        ),
        (
            "cone open top",
            OffsetSpec::Shell {
                thickness: -1.5,
                open_faces: cone_top.iter().copied().collect(),
            },
        ),
        (
            "cone inward solid",
            OffsetSpec::SolidOffset { distance: -1.0 },
        ),
        (
            "cone outward solid",
            OffsetSpec::SolidOffset { distance: 1.0 },
        ),
    ] {
        let raw = build_raw_offset_surface(&k, &mut cone, &spec, &MitreOptions::default()).unwrap();
        let rep = raw.verify_closed(&k).unwrap();
        assert!(rep.is_closed(), "{label} defects: {:?}", rep.defects);
    }

    // 2. Wedge (sloped planes): shell open at y=0 and outward solid offset.
    let mut wedge = create_wedge(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        [30.0, 20.0, 15.0],
        [5.0, 25.0],
        [3.0, 12.0],
    )
    .unwrap();
    wedge.refresh_cached_topology();
    let wedge_base = planar_faces_at(&k, &wedge, 1, 0.0);
    assert_eq!(wedge_base.len(), 1);
    for (label, spec) in [
        (
            "wedge shell",
            OffsetSpec::Shell {
                thickness: -1.5,
                open_faces: wedge_base.into_iter().collect(),
            },
        ),
        ("wedge outward", OffsetSpec::SolidOffset { distance: 1.5 }),
    ] {
        let raw =
            build_raw_offset_surface(&k, &mut wedge, &spec, &MitreOptions::default()).unwrap();
        let rep = raw.verify_closed(&k).unwrap();
        assert!(rep.is_closed(), "{label} defects: {:?}", rep.defects);
    }

    // 3. Through-tube box (open on both z=0 and z=10).
    let mut tube_box = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    tube_box.refresh_cached_topology();
    let mut open_both: BTreeSet<FaceId> = BTreeSet::new();
    open_both.extend(planar_faces_at(&k, &tube_box, 2, 0.0));
    open_both.extend(planar_faces_at(&k, &tube_box, 2, 10.0));
    assert_eq!(open_both.len(), 2);
    let raw_tube = build_raw_offset_surface(
        &k,
        &mut tube_box,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: open_both,
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_tube = raw_tube.verify_closed(&k).unwrap();
    assert!(
        rep_tube.is_closed(),
        "through-tube defects: {:?}",
        rep_tube.defects
    );

    // 4. Vertical-filleted box (r=4 on all 4 vertical edges, open top z=10) swept through
    //    regular (t=-2), collapsed spine (t=-4), and inverted swallowtail (t=-5).
    let mut fbox = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    let vertical_edges: Vec<_> = fbox
        .edges()
        .iter()
        .filter(|(_, e)| {
            let c = e.curve.as_ref().unwrap();
            let p0 = c.evaluate_point(&k, e.interval.min()).unwrap();
            let p1 = c.evaluate_point(&k, e.interval.max()).unwrap();
            (p0.x - p1.x).abs() < 1e-9 && (p0.y - p1.y).abs() < 1e-9 && (p0.z - p1.z).abs() > 1.0
        })
        .map(|(id, _)| id)
        .collect();
    assert_eq!(vertical_edges.len(), 4);
    fillet_edges(&mut k, &mut fbox, &vertical_edges, 4.0, 1, 1, 1.0).unwrap();
    fbox.refresh_cached_topology();
    let top: BTreeSet<FaceId> = planar_faces_at(&k, &fbox, 2, 10.0).into_iter().collect();
    assert_eq!(top.len(), 1);

    for (thickness, expect_spines, expect_inverted) in [
        (-2.0_f64, 0usize, false),
        (-4.0_f64, 4usize, false),
        (-5.0_f64, 0usize, true),
    ] {
        let raw = build_raw_offset_surface(
            &k,
            &mut fbox,
            &OffsetSpec::Shell {
                thickness,
                open_faces: top.clone(),
            },
            &MitreOptions::default(),
        )
        .unwrap();
        let rep = raw.verify_closed(&k).unwrap();
        assert!(
            rep.is_closed(),
            "vertical-fillet box t={thickness} defects: {:?}",
            rep.defects
        );
        assert_eq!(raw.dropped_spines.len(), expect_spines);
        let has_inv = raw.sheets.iter().any(|s| {
            matches!(
                s.role,
                SheetRole::OffsetFace {
                    class: SheetClass::Inverted,
                    ..
                }
            )
        });
        assert_eq!(has_inv, expect_inverted);
        if expect_spines > 0 {
            assert!(raw.edges.iter().any(|e| e.kind == MitreKind::AcrossSpine));
        }
    }
}

#[test]
fn s2_verify_closed_detects_topological_and_geometric_defects() {
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, ClosednessDefect, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 10.0).unwrap();
    body.refresh_cached_topology();

    let base = build_raw_offset_surface(
        &k,
        &mut body,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    assert!(base.verify_closed(&k).unwrap().is_closed());

    // 1. Dropping one edge use breaks both ∂Σ = 0 and loop chaining.
    let mut missing_use = base.clone();
    missing_use.sheets[0].loops[0].edges.pop();
    let rep1 = missing_use.verify_closed(&k).unwrap();
    assert!(!rep1.is_closed());
    assert!(rep1
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::UnbalancedEdgeUse { .. })));
    assert!(rep1
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::BrokenLoopChain { .. })));

    // 2. Perturbing a vertex position triggers EndpointMismatch.
    let mut moved_v = base.clone();
    moved_v.vertices[0].point += Vec3::new(5.0, 0.0, 0.0);
    let rep2 = moved_v.verify_closed(&k).unwrap();
    assert!(!rep2.is_closed());
    assert!(rep2
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::EndpointMismatch { .. })));

    // 3. Clearing a sheet's loops triggers EmptySheet.
    let mut empty_sheet = base;
    empty_sheet.sheets[0].loops.clear();
    let rep3 = empty_sheet.verify_closed(&k).unwrap();
    assert!(!rep3.is_closed());
    assert!(rep3
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::EmptySheet { .. })));
}
