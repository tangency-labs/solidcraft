//! tangency-labs/solidcore#1449: `SmApiCreateTaperExtrude`'s draft-corner rules (SolidCraft
//! fork, tangency-labs/smlib 54148db and e8f23e0).
//!
//! - `OffsetCornerType::CurveExtension` (WR-520): each wall continues as itself (a line's
//!   plane, an arc's cone) to meet its neighbour along their exact seam, and a corner that
//!   cannot be closed is refused with why and where. It is a new corner rule, so selecting
//!   it is the opt-in.
//! - Linear-extension corners (WR-521; once the opt-in `taper_tangent_corner_planes`, now
//!   the only path): a profile of lines and arcs continues the walls as their tangent planes
//!   through the same construction (a drafted rectangle has 6 faces, not SMLib's 14) and
//!   refuses a corner they cannot close.
//!
//! The issue's repro is a strip 20 x 2 drafted 10 degrees inward over a height of 10: the
//! long walls' offsets (10 tan 10 = 1.76) meet across the short walls (half-width 1) before
//! the far end. SMLib builds a 5-face closed solid (a ridge, no far cap); the fork refused
//! it (`SM_TCR_WALL_CLOSES`) at the first corner of a short wall. Both rules now close it into
//! its ridge (#17265): the short walls close at their apexes, the long walls meet along the
//! ridge between them, and there no section is left.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::curve::curve::Curve;
use solidcore::curve::ellipse::Ellipse;
use solidcore::curve::line::Line;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::kernel::{Kernel, KernelOptions};
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::sweep::api_brep::{
    create_taper_extrude, create_taper_extrude_with_corner, OffsetCornerType, TaperCornerRefusal,
    TaperExtrude,
};
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::{Brep, Vec3};

fn p(x: f64, y: f64) -> Vec3 {
    Vec3::new(x, y, 0.0)
}

fn polygon(pts: &[Vec3]) -> Vec<Curve> {
    (0..pts.len())
        .map(|i| {
            Curve::from(
                Line::create_line_segment(3, pts[i], pts[(i + 1) % pts.len()], None).unwrap(),
            )
        })
        .collect()
}

/// The issue's strip, 20 x 2.
fn strip() -> Vec<Curve> {
    polygon(&[p(0.0, 0.0), p(20.0, 0.0), p(20.0, 2.0), p(0.0, 2.0)])
}

/// A rectangle 20 x 10.
fn rectangle() -> Vec<Curve> {
    polygon(&[p(0.0, 0.0), p(20.0, 0.0), p(20.0, 10.0), p(0.0, 10.0)])
}

/// A half disc of radius 20: its diameter and an `SmCircle` arc over the top.
fn half_disc(k: &Kernel) -> Vec<Curve> {
    let line = Line::create_line_segment(3, p(-20.0, 0.0), p(20.0, 0.0), None).unwrap();
    let arc = Ellipse::circle_from_3_points(k, p(20.0, 0.0), p(0.0, 20.0), p(-20.0, 0.0), 3, false)
        .unwrap();
    vec![Curve::from(line), Curve::from(arc)]
}

fn kernel() -> Kernel {
    Kernel::new(&KernelOptions::default())
}

fn volume(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let key_of = |_| ObjectKey(0);
    let attributes = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    brep_volume(k, b, 1e-6, &attributes).unwrap()
}

fn taper(
    k: &mut Kernel,
    curves: &[Curve],
    draft_deg: f64,
    corner: OffsetCornerType,
) -> TaperExtrude {
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    create_taper_extrude_with_corner(k, &refs, 10.0, draft_deg, 3, corner).unwrap()
}

/// The taper of `curves`, a closed manifold solid: its face count and volume.
fn built(
    k: &mut Kernel,
    curves: &[Curve],
    draft_deg: f64,
    corner: OffsetCornerType,
) -> (usize, f64) {
    let result = taper(k, curves, draft_deg, corner);
    solid(k, result)
}

/// A closed manifold solid: its face count and volume.
fn solid(k: &Kernel, result: TaperExtrude) -> (usize, f64) {
    let TaperExtrude::Solid(mut b) = result else {
        panic!("refused: {result:?}");
    };
    assert!(is_manifold_solid(&b).unwrap());
    (b.face_list().len(), volume(k, &mut b))
}

fn assert_rel(a: f64, b: f64, rel: f64) {
    assert!((a - b).abs() <= rel * a.abs().max(b.abs()), "{a} vs {b}");
}

/// A rectangle a x b with planar walls drafted by offset o over the height h:
/// h (ab + s o (a + b) + 4 o^2 / 3), s = +1 outward, -1 inward.
fn drafted_rectangle_volume(outward: bool) -> f64 {
    let (a, b, h) = (20.0_f64, 10.0_f64, 10.0_f64);
    let o = h * det::tan(10.0_f64.to_radians());
    let s = if outward { 1.0 } else { -1.0 };
    h * (a * b + s * o * (a + b) + 4.0 * o * o / 3.0)
}

/// The strip's closed solid, the hip roof: at height z the section is the rectangle
/// (a - 2 t z) x (b - 2 t z), t = tan 10, until it closes at z* = b / (2 t), so
/// V = integral (a - 2 t z)(b - 2 t z) dz = b^2 (3 a - b) / (12 t).
fn strip_volume() -> f64 {
    let (a, b) = (20.0_f64, 2.0_f64);
    let t = det::tan(10.0_f64.to_radians());
    b * b * (3.0 * a - b) / (12.0 * t)
}

/// The issue's repro (#17265): the tangent rule closes the strip into its ridge, a 5-face
/// closed solid (two triangles, two trapezoids and the cap at the profile) of the hip roof's
/// volume, through both entry points; it refused it as `WallCloses`. Fillet corners build
/// their own solid.
#[test]
fn the_tangent_rule_closes_the_strip_into_its_ridge() {
    let mut k = kernel();
    let curves = strip();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let mut b = create_taper_extrude(&mut k, &refs, 10.0, 10.0, 3, false).unwrap();
    assert!(is_manifold_solid(&b).unwrap() && b.face_list().len() == 5);
    assert_rel(volume(&k, &mut b), strip_volume(), 1e-9);
    let (faces, v) = built(&mut k, &curves, 10.0, OffsetCornerType::LinearExtension);
    assert_eq!(faces, 5);
    assert_rel(v, strip_volume(), 1e-9);
    let b = create_taper_extrude(&mut k, &refs, 10.0, 10.0, 3, true);
    assert!(b.is_ok(), "{b:?}");
}

/// The curvature-keeping rule closes the strip the same way (lines: the same walls).
#[test]
fn curve_extension_closes_the_strip_into_its_ridge() {
    let mut k = kernel();
    let (faces, v) = built(&mut k, &strip(), 10.0, OffsetCornerType::CurveExtension);
    assert_eq!(faces, 5);
    assert_rel(v, strip_volume(), 1e-9);
}

/// The strip drafted so that its long walls meet just at the far end (10 tan(angle) = 1,
/// the half-width) closes there into its ridge, with no far cap: the 5 faces of the strip's
/// closed solid, the hip roof's volume at t = 0.1,
/// b^2 (3 a - b) / (12 t) = 4 * 58 / 1.2 = 580 / 3. It was refused where the short wall
/// closes.
#[test]
fn a_ridge_on_the_far_end_closes_there() {
    let mut k = kernel();
    let angle = det::atan(0.1_f64).to_degrees();
    let (faces, v) = built(&mut k, &strip(), angle, OffsetCornerType::LinearExtension);
    assert_eq!(faces, 5);
    assert_rel(v, 580.0 / 3.0, 1e-9);
}

/// The taper of a rectangle `a` x `b` with linear corners to `height` at `slope` (the
/// walls' lean in per unit of height), capped at both ends.
fn rectangle_taper(k: &mut Kernel, a: f64, b: f64, height: f64, slope: f64) -> TaperExtrude {
    let curves = polygon(&[p(0.0, 0.0), p(a, 0.0), p(a, b), p(0.0, b)]);
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let angle = det::atan(slope).to_degrees();
    create_taper_extrude_with_corner(
        k,
        &refs,
        height,
        angle,
        3,
        OffsetCornerType::LinearExtension,
    )
    .unwrap()
}

/// #29957: a rectangle drafted in so that its walls close exactly at the far end (slope
/// times height half the narrower side) closes there, with no far cap: 30 x 30 at slope 1
/// over 15 into the pyramid 30^2 * 15 / 3 = 4500, its apex (15, 15, 15); 30 x 50 at 0.75
/// over 20 into the hip roof with a ridge 50 - 30 = 20 long at the top,
/// h b (2 a + ridge) / 6 = 20 * 30 * (100 + 20) / 6 = 12000; and that at a hundredth, 0.3 x
/// 0.5 at 0.75 over 0.2, 0.2 * 0.3 * (1 + 0.2) / 6 = 0.012. Each was refused, at the
/// profile's first corner. The square's neighbouring slopes build as before: 0.999 the
/// frustum to a top 30 - 2 * 15 * 0.999 = 0.03 across, 15 (900 + 0.0009 + 0.9) / 3 =
/// 4504.5045, 6 faces; 1.001 the pyramid closing at 15 / 1.001, 900 (15 / 1.001) / 3.
#[test]
fn walls_closing_exactly_at_the_far_end_close_there() {
    // a, b, height, slope, volume, faces, the highest vertex's height
    let cases = [
        (30.0, 30.0, 15.0, 1.0, 4500.0, 5, 15.0),
        (30.0, 50.0, 20.0, 0.75, 12_000.0, 5, 20.0),
        (0.3, 0.5, 0.2, 0.75, 0.012, 5, 0.2),
        (30.0, 30.0, 15.0, 0.999, 4504.5045, 6, 15.0),
        (30.0, 30.0, 15.0, 1.001, 4500.0 / 1.001, 5, 15.0 / 1.001),
    ];
    for (a, b, height, slope, want, faces, top) in cases {
        let mut k = kernel();
        let result = rectangle_taper(&mut k, a, b, height, slope);
        let TaperExtrude::Solid(mut body) = result else {
            panic!("{a} x {b} over {height} at {slope}: {result:?}");
        };
        assert!(is_manifold_solid(&body).unwrap(), "{a} x {b} at {slope}");
        assert_eq!(body.face_list().len(), faces, "{a} x {b} at {slope}");
        let highest = body
            .vertex_list()
            .iter()
            .map(|&v| body.vertex(v).unwrap().point.z)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            (highest - top).abs() <= 1e-9 * top,
            "{a} x {b} at {slope}: {highest}"
        );
        assert_rel(volume(&k, &mut body), want, 1e-9);
    }
}

/// A 30 x 30 square with its corner (30, 30) cut back 1 along both sides, drafted at
/// slope 1: the bevel's wall closes where the inset sides x = y = 30 - d meet on its inset
/// x + y = 59 - d sqrt 2, at d = 1 / (2 - sqrt 2) = 1 + sqrt 2 / 2, while the square is
/// still 2 (15 - d) across. Tapered to exactly that height the far cap would pinch at
/// (30 - d, 30 - d): refused there, at the far end (#29957).
#[test]
fn a_wall_closing_on_the_far_end_with_the_section_open_is_refused_there() {
    let mut k = kernel();
    let d = 1.0 + 0.5 * std::f64::consts::SQRT_2;
    let curves = polygon(&[
        p(0.0, 0.0),
        p(30.0, 0.0),
        p(30.0, 29.0),
        p(29.0, 30.0),
        p(0.0, 30.0),
    ]);
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let result = create_taper_extrude_with_corner(
        &mut k,
        &refs,
        d,
        45.0,
        3,
        OffsetCornerType::LinearExtension,
    )
    .unwrap();
    let TaperExtrude::Refused(refusal) = result else {
        panic!("built: {result:?}");
    };
    assert_eq!(refusal.reason, TaperCornerRefusal::WallCloses);
    let at = Vec3::new(30.0 - d, 30.0 - d, d);
    assert!(at.distance(refusal.corner) <= 1e-6, "{refusal:?}");
}

/// A 3-4-5 triangle drafted 45 degrees in: every wall's section shrinks to the incentre
/// (1, 1) at the height of the inradius, 1 (tan 45 = 1), so the closed taper is the
/// pyramid of volume 6 * 1 / 3 = 2 with 4 faces and 4 vertices.
#[test]
fn a_triangle_closes_at_its_incentre() {
    let mut k = kernel();
    let curves = polygon(&[p(0.0, 0.0), p(4.0, 0.0), p(0.0, 3.0)]);
    let TaperExtrude::Solid(mut b) =
        taper(&mut k, &curves, 45.0, OffsetCornerType::LinearExtension)
    else {
        panic!("refused");
    };
    assert!(is_manifold_solid(&b).unwrap());
    assert_eq!((b.face_list().len(), b.vertex_list().len()), (4, 4));
    let apex = b
        .vertex_list()
        .iter()
        .map(|&v| b.vertex(v).unwrap().point)
        .fold(
            Vec3::new(0.0, 0.0, -1.0),
            |a, q| if q.z > a.z { q } else { a },
        );
    assert!(apex.distance(Vec3::new(1.0, 1.0, 1.0)) <= 1e-9, "{apex:?}");
    assert_rel(volume(&k, &mut b), 2.0, 1e-9);
}

/// A rectangle 2 x (2 + d) drafted 45 degrees in closes at height 1: its long walls meet
/// along a ridge of length d. A ridge well over the tolerance is built as one (6 vertices);
/// one far below it is the apex of a pyramid (5 vertices). The volume is the hip roof's,
/// b^2 (3a - b) / 12 with a = 2 + d, b = 2 (tan 45 = 1), either way.
#[test]
fn a_ridge_closes_as_a_ridge_and_a_point_as_an_apex() {
    for (d, vertices) in [(1e-3, 6), (1e-12, 5)] {
        let mut k = kernel();
        let a = 2.0 + d;
        let curves = polygon(&[p(0.0, 0.0), p(a, 0.0), p(a, 2.0), p(0.0, 2.0)]);
        let TaperExtrude::Solid(mut b) =
            taper(&mut k, &curves, 45.0, OffsetCornerType::LinearExtension)
        else {
            panic!("d {d}: refused");
        };
        assert!(is_manifold_solid(&b).unwrap(), "d {d}");
        assert_eq!(
            (b.face_list().len(), b.vertex_list().len()),
            (5, vertices),
            "d {d}"
        );
        assert_rel(volume(&k, &mut b), 4.0 * (3.0 * a - 2.0) / 12.0, 1e-9);
    }
}

/// Between the two: a ridge shorter than the B-rep's tolerance but longer than the closure
/// bound (`tol s / (s + H)`, half the tolerance at 45 degrees over a height of 10 with an
/// offset of 10) is neither one apex nor two vertices, so it is refused where its first
/// short wall closes rather than built with a sub-tolerance ridge.
#[test]
fn a_ridge_shorter_than_the_tolerance_is_refused() {
    let mut k = kernel();
    // the B-rep's tolerance, from the 1e-3 case that builds: the taper's walls are closed
    // to that same tolerance (both the kernel's default B-rep tolerance)
    let curves = polygon(&[p(0.0, 0.0), p(2.001, 0.0), p(2.001, 2.0), p(0.0, 2.0)]);
    let TaperExtrude::Solid(b) = taper(&mut k, &curves, 45.0, OffsetCornerType::LinearExtension)
    else {
        panic!("refused");
    };
    let tol = b.tolerance();
    let a = 2.0 + 0.75 * tol;
    let curves = polygon(&[p(0.0, 0.0), p(a, 0.0), p(a, 2.0), p(0.0, 2.0)]);
    let result = taper(&mut k, &curves, 45.0, OffsetCornerType::LinearExtension);
    let TaperExtrude::Refused(refusal) = result else {
        panic!("built: {result:?}");
    };
    assert_eq!(refusal.reason, TaperCornerRefusal::WallCloses);
    let corners = [p(0.0, 0.0), p(a, 0.0), p(a, 2.0), p(0.0, 2.0)];
    assert!(
        corners.iter().any(|c| c.distance(refusal.corner) <= 1e-12),
        "{refusal:?}"
    );
}

/// A quarter disc of radius 10 (its two radii and an `SmCircle` arc) drafted 45 degrees in:
/// it is tangential (its inscribed circle touches both radii and the arc), so the three
/// walls' sections, the arc's on its cone, shrink to the inscribed circle's centre, on the
/// bisector at `R / (1 + sin 45)` from the corner, at the height of its radius
/// `rho = R sin 45 / (1 + sin 45)` (4.14), drafted over 6.
#[test]
fn a_quarter_disc_closes_at_its_inscribed_centre() {
    let mut k = kernel();
    let r = 10.0;
    let a = Line::create_line_segment(3, p(0.0, 0.0), p(r, 0.0), None).unwrap();
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let arc =
        Ellipse::circle_from_3_points(&k, p(r, 0.0), p(r * h, r * h), p(0.0, r), 3, false).unwrap();
    let c = Line::create_line_segment(3, p(0.0, r), p(0.0, 0.0), None).unwrap();
    let curves = [Curve::from(a), Curve::from(arc), Curve::from(c)];
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    // over 6, past the apex, before the arc's cone reaches its axis at 10
    let result = create_taper_extrude_with_corner(
        &mut k,
        &refs,
        6.0,
        45.0,
        3,
        OffsetCornerType::LinearExtension,
    )
    .unwrap();
    let TaperExtrude::Solid(mut b) = result else {
        panic!("refused: {result:?}");
    };
    assert!(is_manifold_solid(&b).unwrap());
    let lines = solidcore::topology::brep::validation::check_brep(
        &mut k,
        &mut b,
        solidcore::topology::brep::validation::CheckLevel::Level2,
    )
    .unwrap()
    .lines();
    assert!(lines.is_empty(), "{lines:?}");
    let rho = r * h / (1.0 + h);
    let along = r / (1.0 + h);
    let want = Vec3::new(along * h, along * h, rho);
    let apex = b
        .vertex_list()
        .iter()
        .map(|&v| b.vertex(v).unwrap().point)
        .fold(
            Vec3::new(0.0, 0.0, -1.0),
            |a, q| if q.z > a.z { q } else { a },
        );
    assert!(apex.distance(want) <= 1e-9 * r, "{apex:?} vs {want:?}");
}

/// A rectangle drafted outward: SMLib's tangent rule gave 14 faces (two flat corner
/// triangles at each corner, coplanar with the walls beside them); the tangent rule, and
/// the curvature-keeping rule, meet the four walls at corner edges (6 faces). The volume is
/// the same exact prismatoid.
#[test]
fn a_drafted_rectangle_has_six_faces() {
    let expected = drafted_rectangle_volume(true);
    let mut k = kernel();
    let (faces, v) = built(
        &mut k,
        &rectangle(),
        -10.0,
        OffsetCornerType::LinearExtension,
    );
    assert_eq!(faces, 6);
    assert_rel(v, expected, 1e-9);

    let mut k = kernel();
    let (faces, v) = built(
        &mut k,
        &rectangle(),
        -10.0,
        OffsetCornerType::CurveExtension,
    );
    assert_eq!(faces, 6);
    assert_rel(v, expected, 1e-9);

    // inward there is no gap at the corners: every rule gives the same 6 faces
    let mut k = kernel();
    let (faces, v) = built(
        &mut k,
        &rectangle(),
        10.0,
        OffsetCornerType::LinearExtension,
    );
    assert_eq!(faces, 6);
    assert_rel(v, drafted_rectangle_volume(false), 1e-9);
}

/// The volume of the half disc drafted outward with its walls kept: at height t the
/// section is the disc of radius 20 + t tan 3 cut by the line y = -t tan 3 (the plane
/// wall), so its area is pi r^2 / 2 + d sqrt(r^2 - d^2) + r^2 asin(d / r); Simpson's rule
/// over the height.
fn half_disc_cone_volume() -> f64 {
    let o = det::tan(3.0_f64.to_radians());
    let area = |t: f64| {
        let (r, d) = (20.0 + t * o, t * o);
        std::f64::consts::PI * r * r / 2.0 + d * (r * r - d * d).sqrt() + r * r * det::asin(d / r)
    };
    let n = 200;
    let h = 10.0 / f64::from(n);
    let mut sum = area(0.0) + area(10.0);
    for i in 1..n {
        sum += area(f64::from(i) * h) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

/// A half disc drafted outward: the curvature-keeping rule continues the arc's cone to
/// the diameter's plane (4 faces, the exact volume); the tangent rule continues the
/// cone's ends as flat pieces (6 faces, the volume WR-402's fix gives, 6555.9139).
#[test]
fn a_half_disc_keeps_its_cone_or_gets_tangent_planes() {
    let mut k = kernel();
    let d = half_disc(&k);
    let (faces, v) = built(&mut k, &d, -3.0, OffsetCornerType::CurveExtension);
    assert_eq!(faces, 4);
    assert_rel(v, half_disc_cone_volume(), 1e-6);

    let (faces, v) = built(&mut k, &d, -3.0, OffsetCornerType::LinearExtension);
    assert_eq!(faces, 6);
    assert_rel(v, 6555.9139, 1e-7);
}

/// A profile curve that is neither a line nor an arc has no exact wall: the
/// curvature-keeping rule refuses it at its start, and the tangent rule leaves it to
/// SMLib's offset method. (A B-spline that is a straight line is a line, #16639.)
#[test]
fn a_free_form_corner_is_not_exact() {
    use solidcore::nurbs::b_spline_curve::p1::{
        BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
    };
    let mut k = kernel();
    // the rectangle with its bottom side a quadratic B-spline bowed out by 0.25
    let mut curves = rectangle();
    curves[0] = Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &[p(0.0, 0.0), p(10.0, -0.5), p(20.0, 0.0)],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap(),
    );
    let TaperExtrude::Refused(refusal) =
        taper(&mut k, &curves, -10.0, OffsetCornerType::CurveExtension)
    else {
        panic!("built");
    };
    assert_eq!(refusal.reason, TaperCornerRefusal::NotExact);
    let (faces, _) = built(&mut k, &curves, -10.0, OffsetCornerType::LinearExtension);
    assert_eq!(faces, 14);
}

/// #16639: the rectangle with its bottom side a straight B-spline segment drafts as the
/// rectangle of lines under both corner rules (the curvature rule refused it as not exact):
/// 6 faces, 12 edges, 8 vertices, the prismatoid's volume.
#[test]
fn a_straight_spline_side_drafts_as_its_line() {
    use solidcore::nurbs::b_spline_curve::p1::BSplineCurve;
    let expected = drafted_rectangle_volume(true);
    let mut curves = rectangle();
    curves[0] =
        Curve::from(BSplineCurve::create_line_segment(3, p(0.0, 0.0), p(20.0, 0.0)).unwrap());
    for corner in [
        OffsetCornerType::LinearExtension,
        OffsetCornerType::CurveExtension,
    ] {
        let mut k = kernel();
        let TaperExtrude::Solid(b) = taper(&mut k, &curves, -10.0, corner) else {
            panic!("{corner:?}: refused");
        };
        assert_eq!(
            (b.faces().len(), b.edges().len(), b.vertices().len()),
            (6, 12, 8),
            "{corner:?}"
        );
        let (_, v) = built(&mut k, &curves, -10.0, corner);
        assert_rel(v, expected, 1e-9);
    }
}

/// A leg on a foot (#18452, the foot of a lettering "Omega"): the foot's top runs left into a
/// sharp notch, where a curve (a parabola, so the tangent rule takes SMLib's offset method)
/// leaves it at 27.5 degrees, 0.83 from the leg's far side, x = 0.
fn leg_on_a_foot() -> Vec<Curve> {
    use solidcore::nurbs::b_spline_curve::p1::{
        BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
    };
    let notch = p(0.83, 0.875);
    let parabola = BSplineCurve::create_canonical(&CanonicalData {
        dim: 3,
        degree: 2,
        control_points: &[notch, p(1.9, 1.465), p(2.8, 3.0)],
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[3, 3],
        knots: &[0.0, 1.0],
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })
    .unwrap();
    let line = |a, b| Curve::from(Line::create_line_segment(3, a, b, None).unwrap());
    vec![
        line(p(0.0, 0.0), p(3.5, 0.0)),
        line(p(3.5, 0.0), p(3.5, 0.94)),
        line(p(3.5, 0.94), notch),
        Curve::from(parabola),
        line(p(2.8, 3.0), p(0.0, 3.0)),
        line(p(0.0, 3.0), p(0.0, 0.0)),
    ]
}

/// The tangent rule continues the notch's walls as a long wedge, which reaches the leg's
/// far wall partway down a 45 degree draft 0.3 deep: SMLib's offset method built an open
/// shell there. It is refused where the walls meet, on the far wall (x = z at 45 degrees);
/// a 20 degree draft, whose wedge stops short of it, builds.
#[test]
fn walls_meeting_across_the_offset_method_are_refused_where_they_meet() {
    let mut k = kernel();
    let curves = leg_on_a_foot();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let result = create_taper_extrude_with_corner(
        &mut k,
        &refs,
        0.3,
        45.0,
        3,
        OffsetCornerType::LinearExtension,
    )
    .unwrap();
    let TaperExtrude::Refused(refusal) = result else {
        panic!("built: {result:?}");
    };
    assert_eq!(refusal.reason, TaperCornerRefusal::WallCloses);
    let at = refusal.corner;
    assert!((at.x - at.z).abs() <= 1e-5, "{at:?}");
    assert!(
        at.z > 0.0 && at.z < 0.3 && at.y > 0.0 && at.y < 0.875,
        "{at:?}"
    );

    let result = create_taper_extrude_with_corner(
        &mut k,
        &refs,
        0.3,
        20.0,
        3,
        OffsetCornerType::LinearExtension,
    )
    .unwrap();
    solid(&k, result);
}

/// A corner of a chain of lines, rounded to `r` (0 for sharp).
type Corner = (Vec3, f64);

/// The closed counterclockwise outline through `corners` (every angle a right one), each
/// rounded to its radius by an arc tangent to both sides.
fn rounded_outline(k: &Kernel, corners: &[Corner]) -> Vec<Curve> {
    let n = corners.len();
    let way = |i: usize| {
        (corners[(i + 1) % n].0 - corners[i % n].0)
            .unitize()
            .unwrap()
    };
    let mut curves = Vec::new();
    for i in 0..n {
        let ((a, ra), (b, rb)) = (corners[i], corners[(i + 1) % n]);
        let (u, v) = (way(i), way(i + 1));
        let end = b - rb * u;
        curves.push(Curve::from(
            Line::create_line_segment(3, a + ra * u, end, None).unwrap(),
        ));
        if rb > 0.0 {
            // the round's middle lies r / sqrt 2 either way from its centre
            let mid = end + rb * v + rb * std::f64::consts::FRAC_1_SQRT_2 * (u - v);
            let arc = Ellipse::circle_from_3_points(k, end, mid, b + rb * v, 3, false).unwrap();
            curves.push(Curve::from(arc));
        }
    }
    curves
}

/// The outline of a U 1 thick about the open path (0, 0), (0, 20), (`w`, 20), (`w`, `foot`),
/// the path's corners rounded 1: 1.5 outside and 0.5 inside.
fn thin_u(k: &Kernel, w: f64, foot: f64) -> Vec<Curve> {
    rounded_outline(
        k,
        &[
            (p(-0.5, 0.0), 0.0),
            (p(0.5, 0.0), 0.0),
            (p(0.5, 19.5), 0.5),
            (p(w - 0.5, 19.5), 0.5),
            (p(w - 0.5, foot), 0.0),
            (p(w + 0.5, foot), 0.0),
            (p(w + 0.5, 20.5), 1.5),
            (p(-0.5, 20.5), 1.5),
        ],
    )
}

/// The integral over d from 0 to `d` of what the four rounds of [`thin_u`] add to its sharp
/// outline moved out by d. A right corner rounded to r holds (1 - pi/4) r^2 between the arc
/// and the corner: the outside rounds, of radius 1.5 + d, leave theirs out, and the inside
/// ones, of radius 0.5 - d until that is used up, fill theirs.
fn u_rounds(d: f64) -> f64 {
    let cube = |x: f64| x * x * x;
    let used = 0.5 - d.min(0.5);
    2.0 * (1.0 - 0.25 * std::f64::consts::PI) * (cube(0.5) - cube(used) - cube(1.5 + d) + cube(1.5))
        / 3.0
}

/// #38114: a U 1 thick, its corners rounded 1, drafted out over 10. The inside rounds, 0.5,
/// are used up where d = z tan(angle) reaches 0.5, and the corners go on sharp from there.
///
/// Moved out by d, the sharp U is 1 + 2d thick along a middle line of 20 + d, 30, and
/// 20 + d, so its section is (1 + 2d)(70 + 2d) = 70 + 142 d + 4 d^2, and with dz = dd / t
/// and D = 10 t the solid is (70 D + 71 D^2 + 4/3 D^3 + rounds(D)) / t. At 5 degrees the
/// rounds last 5.715 of the height, at 2 degrees all of it, and at tan = 0.05 they end just at
/// the far end. The walls are the outline's 8 lines and 4 rounds, with 2 caps.
#[test]
fn an_inside_round_used_up_before_the_far_end_goes_on_as_a_sharp_corner() {
    let slope = |degrees: f64| det::tan(degrees.to_radians());
    for corner in [
        OffsetCornerType::LinearExtension,
        OffsetCornerType::CurveExtension,
    ] {
        for (t, height) in [
            (slope(2.0), 10.0),
            (slope(5.0), 10.0),
            (slope(5.0), -10.0),
            (0.05, 10.0),
        ] {
            let mut k = kernel();
            let curves = thin_u(&k, 30.0, 0.0);
            let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
            let result = create_taper_extrude_with_corner(
                &mut k,
                &refs,
                height,
                -det::atan(t).to_degrees(),
                3,
                corner,
            )
            .unwrap();
            let (faces, v) = solid(&k, result);
            assert_eq!(faces, 14, "slope {t} over {height}");
            let d = 10.0 * t;
            let sharp = 70.0 * d + 71.0 * d * d + 4.0 / 3.0 * d * d * d;
            assert_rel(v, (sharp + u_rounds(d)) / t, 1e-9);
        }
    }
}

/// The same on an outside round: a 20 x 10 block with one corner rounded 0.5, drafted 5
/// degrees in over 10. The section is (20 - 2d)(10 - 2d) = 200 - 60 d + 4 d^2 less
/// (1 - pi/4)(0.5 - d)^2 while the round lasts, which is (1 - pi/4) 0.5^3 / 3 in all.
#[test]
fn an_outside_round_used_up_by_an_inward_draft_goes_on_as_a_sharp_corner() {
    let mut k = kernel();
    let corners = [
        (p(0.0, 0.0), 0.0),
        (p(20.0, 0.0), 0.5),
        (p(20.0, 10.0), 0.0),
        (p(0.0, 10.0), 0.0),
    ];
    let curves = rounded_outline(&k, &corners);
    let (faces, v) = built(&mut k, &curves, 5.0, OffsetCornerType::LinearExtension);
    assert_eq!(faces, 7);
    let t = det::tan(5.0_f64.to_radians());
    let d = 10.0 * t;
    let sharp = 200.0 * d - 30.0 * d * d + 4.0 / 3.0 * d * d * d;
    let round = (1.0 - 0.25 * std::f64::consts::PI) * 0.125 / 3.0;
    assert_rel(v, (sharp - round) / t, 1e-9);
}

/// A U with its legs 4 apart drafted out 20 degrees: the inside rounds are used up at
/// d = 0.5, and the slot between the legs, 3 wide, closes at d = 1.5.
///
/// With both feet level the slot is gone there, and the section goes on as one block. Until
/// then it is (1 + 2d)(44 + 2d) = 44 + 90 d + 4 d^2, from there on
/// (5 + 2d)(20.5 + 2d) = 102.5 + 51 d + 4 d^2, both 188 at d = 1.5.
///
/// With one foot 5 higher than the other the legs meet where the rest of the slot's mouth is
/// open. That is refused at the point and the depth where they meet: in the middle, at the
/// slot's end, y = 19.5 - 1.5, and at the height 1.5 / tan 20.
#[test]
fn a_slot_closing_above_its_used_up_rounds_closes_or_is_refused_at_its_depth() {
    let mut k = kernel();
    let t = det::tan(20.0_f64.to_radians());
    let level = thin_u(&k, 4.0, 0.0);
    let (_, v) = built(&mut k, &level, -20.0, OffsetCornerType::LinearExtension);
    let d = 10.0 * t;
    let open = 44.0 * 1.5 + 45.0 * 2.25 + 4.0 / 3.0 * 3.375;
    let block = |d: f64| 102.5 * d + 25.5 * d * d + 4.0 / 3.0 * d * d * d;
    let want = (open + block(d) - block(1.5) + u_rounds(d)) / t;
    assert_rel(v, want, 1e-9);

    let uneven = thin_u(&k, 4.0, 5.0);
    let result = taper(&mut k, &uneven, -20.0, OffsetCornerType::LinearExtension);
    let TaperExtrude::Refused(refusal) = result else {
        panic!("built: {result:?}");
    };
    assert_eq!(refusal.reason, TaperCornerRefusal::WallCloses);
    let at = Vec3::new(2.0, 18.0, 1.5 / t);
    assert!(at.distance(refusal.corner) <= 1e-6, "{refusal:?}");
}

/// Simpson's rule for `f` over `a` to `b` in `n` pairs of steps.
fn simpson(f: impl Fn(f64) -> f64, a: f64, b: f64, n: u32) -> f64 {
    let step = (b - a) / f64::from(2 * n);
    let mut sum = f(a) + f(b);
    for i in 1..2 * n {
        sum += if i % 2 == 1 { 4.0 } else { 2.0 } * f(a + f64::from(i) * step);
    }
    sum * step / 3.0
}

/// The part of a disc of radius `r` on one side of its centre line, up to `h` from that line.
fn disc_strip(r: f64, h: f64) -> f64 {
    let h = h.min(r);
    h * (r * r - h * h).max(0.0).sqrt() + r * r * det::asin((h / r).min(1.0))
}

/// The closed outline of lines through `points`, the side from point `i` to the next an arc
/// through `mid` for each `(i, mid)` in `arcs`.
fn outline(k: &Kernel, points: &[Vec3], arcs: &[(usize, Vec3)]) -> Vec<Curve> {
    let n = points.len();
    (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            match arcs.iter().find(|(j, _)| *j == i) {
                Some((_, mid)) => {
                    Curve::from(Ellipse::circle_from_3_points(k, a, *mid, b, 3, false).unwrap())
                }
                None => Curve::from(Line::create_line_segment(3, a, b, None).unwrap()),
            }
        })
        .collect()
}

/// #38852: a 30 x 10 block with a half round of radius 6 cut into its long side, drafted in 20
/// degrees over 10. The round grows to 6 + d while the far side comes in to 10 - d from its
/// centre, so they touch at d = 2, where nothing but the round's side reaches the wall: the
/// section falls into two pieces there and both go on.
///
/// The section at d is the rectangle (30 - 2d)(10 - 2d) less the round's disc between the
/// lines d and 10 - d from its centre line.
#[test]
fn a_round_growing_into_the_wall_across_splits_the_section() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(30.0, 0.0),
        p(30.0, 10.0),
        p(21.0, 10.0),
        p(9.0, 10.0),
        p(0.0, 10.0),
    ];
    let curves = outline(&k, &points, &[(3, p(15.0, 4.0))]);
    let t = det::tan(20.0_f64.to_radians());
    let area = |d: f64| {
        let r = 6.0 + d;
        (30.0 - 2.0 * d) * (10.0 - 2.0 * d) - disc_strip(r, 10.0 - d) + disc_strip(r, d)
    };
    let top = 10.0 * t;
    let want = (simpson(area, 0.0, 2.0, 2000) + simpson(area, 2.0, top, 20000)) / t;
    for corner in [
        OffsetCornerType::LinearExtension,
        OffsetCornerType::CurveExtension,
    ] {
        let result = taper(&mut k, &curves, 20.0, corner);
        let (faces, v) = solid(&k, result);
        assert_eq!(faces, 9);
        assert_rel(v, want, 1e-6);
    }
}

/// #38852: a U drafted out over 10 whose slot is narrower at its mouth, 4, than at
/// its floor, 8. The mouth closes at d = 2 or a little before, and what is left of the slot is a
/// hole in the section: in the far end's cap too at 15 degrees, and closed at a point before the
/// far end at 20.
///
/// The block about the slot is 30 + 2d by 20 + 2d. The slot's sides lean by 2 over its depth of
/// 12, so moved in by d each is d sec(lean) further in along x, and at the depth y the slot is
/// w(y) = 4 + y / 3 - 2 d sec(lean) wide, from its mouth at -d to its floor at 12 - d, where that
/// is over 0. The hole closes where the depth the sides meet at reaches the floor.
#[test]
fn a_slot_closing_at_its_mouth_leaves_a_hole() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(30.0, 0.0),
        p(30.0, 20.0),
        p(17.0, 20.0),
        p(19.0, 8.0),
        p(11.0, 8.0),
        p(13.0, 20.0),
        p(0.0, 20.0),
    ];
    let curves = outline(&k, &points, &[]);
    let sec = (1.0_f64 + 1.0 / 36.0).sqrt();
    let area = |d: f64| {
        let w = |y: f64| 4.0 + y / 3.0 - 2.0 * d * sec;
        // from the mouth, or from the depth the sides meet at
        let y0 = (-d).max(6.0 * d * sec - 12.0);
        let y1 = 12.0 - d;
        (30.0 + 2.0 * d) * (20.0 + 2.0 * d) - 0.5 * (w(y0) + w(y1)) * (y1 - y0)
    };
    let mouth = 12.0 / (6.0 * sec + 1.0);
    let gone = 24.0 / (6.0 * sec + 1.0);
    let block = |d: f64| (30.0 + 2.0 * d) * (20.0 + 2.0 * d);
    for degrees in [15.0_f64, 20.0] {
        let t = det::tan(degrees.to_radians());
        let top = 10.0 * t;
        let mut want = simpson(area, 0.0, mouth, 1) + simpson(area, mouth, top.min(gone), 1);
        if top > gone {
            want += simpson(block, gone, top, 1);
        }
        let (faces, v) = built(&mut k, &curves, -degrees, OffsetCornerType::CurveExtension);
        assert_eq!(faces, 10, "{degrees}");
        assert_rel(v, want / t, 1e-9);
    }
}

/// #38852: the same slot with straight sides, 4 wide, its lips rounded 2, drafted out 20 degrees.
/// It closes along its whole depth at d = 2, and from there on the two lips, circles of radius
/// 2 + d side by side, leave a groove that ends where they cross.
///
/// The lips' centres are 8 apart and stay at the depth 2 below the block's own top, so the groove
/// is the part between the top line, r = 2 + d above the centres, and the two circles: the
/// rectangle 8 by r less two quarter discs while r is at most 4, and from there on cut at the
/// height sqrt(r^2 - 16) the circles cross at.
#[test]
fn a_slot_that_closes_between_round_lips_leaves_their_groove() {
    let mut k = kernel();
    let q = 2.0 * std::f64::consts::FRAC_1_SQRT_2;
    let points = [
        p(0.0, 0.0),
        p(30.0, 0.0),
        p(30.0, 20.0),
        p(19.0, 20.0),
        p(17.0, 18.0),
        p(17.0, 8.0),
        p(13.0, 8.0),
        p(13.0, 18.0),
        p(11.0, 20.0),
        p(0.0, 20.0),
    ];
    let arcs = [(3, p(19.0 - q, 18.0 + q)), (7, p(11.0 + q, 18.0 + q))];
    let curves = outline(&k, &points, &arcs);
    let t = det::tan(20.0_f64.to_radians());
    let quarter = std::f64::consts::FRAC_PI_4;
    let block = |d: f64| (30.0 + 2.0 * d) * (20.0 + 2.0 * d);
    let open = |d: f64| {
        let r = 2.0 + d;
        block(d) - (8.0 * r - 2.0 * quarter * r * r) - (4.0 - 2.0 * d) * (10.0 - d)
    };
    // the area over x from -4 to 4 between the circle about the nearer centre and the top line
    let groove = |d: f64| {
        let r = 2.0 + d;
        let under = 0.5 * (4.0 * (r * r - 16.0).max(0.0).sqrt() + r * r * det::asin(4.0 / r));
        2.0 * (4.0 * r - under)
    };
    let top = 10.0 * t;
    let want =
        (simpson(open, 0.0, 2.0, 1) + simpson(|d| block(d) - groove(d), 2.0, top, 20000)) / t;
    let (_, v) = built(&mut k, &curves, -20.0, OffsetCornerType::CurveExtension);
    assert_rel(v, want, 1e-6);
}

/// #38852: a 60 x 40 plate with a slot 6 wide in its top that ends in a full round 4 above the
/// bottom, drafted in by 5 and by 8 over 10. The bottom touches the round at d = 2, where the plate
/// falls into two pieces; it passes the round's centre, 7 above it, at d = 7. Drafted in by 8 it
/// was refused, as if a wall closed on the far end.
///
/// The section at d is the rectangle (60 - 2d)(40 - 2d) less the slot, 2r wide with r = 3 + d: the
/// strip above the higher of the round's centre and the bottom line, and the part of the round
/// between the two while the bottom line is the lower.
#[test]
fn a_side_that_comes_past_the_centre_of_a_slots_round_end_still_splits_the_plate() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(60.0, 0.0),
        p(60.0, 40.0),
        p(28.0, 40.0),
        p(28.0, 7.0),
        p(22.0, 7.0),
        p(22.0, 40.0),
        p(0.0, 40.0),
    ];
    let curves = outline(&k, &points, &[(4, p(25.0, 4.0))]);
    let section = |d: f64| {
        let (r, under) = (3.0 + d, 7.0 - d);
        let round = disc_strip(r, under.max(0.0));
        let strip = 2.0 * r * (40.0 - d - d.max(7.0));
        (60.0 - 2.0 * d) * (40.0 - 2.0 * d) - round - strip
    };
    // the closed forms of the same plate four times as high, worked out on their own
    for (lean, four) in [(5.0_f64, 62_691.373_534), (8.0, 50_612.908_057)] {
        // in parts that end where the bottom reaches the round and its centre
        let mut parts = simpson(section, 0.0, 2.0, 1);
        parts += simpson(section, 2.0, lean.min(7.0), 20_000);
        if lean > 7.0 {
            parts += simpson(section, 7.0, lean, 1);
        }
        let want = 10.0 * parts / lean;
        assert_rel(want, four / 4.0, 1e-7);
        let degrees = det::atan2(lean, 10.0).to_degrees();
        for corner in [
            OffsetCornerType::LinearExtension,
            OffsetCornerType::CurveExtension,
        ] {
            let (_, v) = built(&mut k, &curves, degrees, corner);
            assert_rel(v, want, 1e-6);
        }
    }
}

/// #39472: a plate whose slot ends in a full round, drafted in past the round's centre, that stopped
/// with "end angle outside [-360, 360]": from the bottom's touch on, the round's second half ends at
/// a whole turn give or take a rounding. Three more are the same plate turned and
/// moved.
///
/// The section at d is worked out as in the test above.
#[test]
fn a_round_whose_half_ends_at_a_whole_turn_builds() {
    let mut k = kernel();
    let (w, h, x0, x1, c) = (60.149_f64, 42.745_f64, 25.267_f64, 33.264_f64, 9.0375_f64);
    let (height, degrees) = (43.309_f64, 12.1991_f64);
    let (mid, r0) = (0.5 * (x0 + x1), 0.5 * (x1 - x0));
    let section = |d: f64| {
        let (r, under) = (r0 + d, c - d);
        let strip = 2.0 * r * (h - d - d.max(c));
        (w - 2.0 * d) * (h - 2.0 * d) - disc_strip(r, under.max(0.0)) - strip
    };
    let lean = height * det::tan(degrees.to_radians());
    let touch = 0.5 * (c - r0);
    let mut parts = simpson(section, 0.0, touch, 1);
    parts += simpson(section, touch, c, 20_000);
    parts += simpson(section, c, lean, 1);
    let want = height * parts / lean;
    // the same integral by adaptive quadrature, worked out on its own
    assert_rel(want, 51_382.850_940, 1e-9);
    for (turn, dx, dy) in [
        (0.0_f64, 0.0, 0.0),
        (90.0, 0.0, 0.0),
        (180.0, 12.5, -40.25),
        (37.0, 3.0, 8.0),
    ] {
        let turn = turn.to_radians();
        let (sin, cos) = (det::sin(turn), det::cos(turn));
        let at = |x: f64, y: f64| p(x * cos - y * sin + dx, x * sin + y * cos + dy);
        let points = [
            at(0.0, 0.0),
            at(w, 0.0),
            at(w, h),
            at(x1, h),
            at(x1, c),
            at(x0, c),
            at(x0, h),
            at(0.0, h),
        ];
        let curves = outline(&k, &points, &[(4, at(mid, c - r0))]);
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let corner = OffsetCornerType::CurveExtension;
        let made = create_taper_extrude_with_corner(&mut k, &refs, height, degrees, 3, corner);
        let (_, v) = solid(&k, made.unwrap());
        assert_rel(v, want, 1e-6);
    }
}

/// #39691: a slot's round drawn in two arcs that join at its lowest point, just where the bottom
/// reaches it as the plate is drafted in. The touch at the joint went unseen. The plate of the slot
/// test above, with the same section.
#[test]
fn a_round_in_two_arcs_splits_the_plate_where_they_join() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(60.0, 0.0),
        p(60.0, 40.0),
        p(28.0, 40.0),
        p(28.0, 7.0),
        p(25.0, 4.0),
        p(22.0, 7.0),
        p(22.0, 40.0),
        p(0.0, 40.0),
    ];
    let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    // the second time with one arc's radius off by about 1e-10, as points rounded to nine digits
    // give it: it touches that much later than the other
    for off in [0.0, 1e-10] {
        let arcs = [
            (4, p(25.0 + half + off, 7.0 - half)),
            (5, p(25.0 - half, 7.0 - half)),
        ];
        let curves = outline(&k, &points, &arcs);
        for (lean, four) in [(5.0_f64, 62_691.373_534), (8.0, 50_612.908_057)] {
            let degrees = det::atan2(lean, 10.0).to_degrees();
            let (_, v) = built(&mut k, &curves, degrees, OffsetCornerType::CurveExtension);
            assert_rel(v, four / 4.0, 1e-6);
        }
    }
}

/// #39691: a 60 x 40 plate with a slot 6 wide in its top and one in its bottom, their round ends
/// facing each other 2 apart, each drawn in two arcs: the joints meet at d = 1, and the plate falls
/// into two pieces there.
///
/// The section at d is the rectangle less both slots, 2r wide with r = 3 + d, their half discs
/// about centres 8 apart; from d = 1 on the lens the discs share is counted once.
#[test]
fn two_rounds_in_two_arcs_that_meet_at_their_joints_split_the_plate() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(27.0, 0.0),
        p(27.0, 16.0),
        p(30.0, 19.0),
        p(33.0, 16.0),
        p(33.0, 0.0),
        p(60.0, 0.0),
        p(60.0, 40.0),
        p(33.0, 40.0),
        p(33.0, 24.0),
        p(30.0, 21.0),
        p(27.0, 24.0),
        p(27.0, 40.0),
        p(0.0, 40.0),
    ];
    let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let arcs = [
        (2, p(30.0 - half, 16.0 + half)),
        (3, p(30.0 + half, 16.0 + half)),
        (9, p(30.0 + half, 24.0 - half)),
        (10, p(30.0 - half, 24.0 - half)),
    ];
    let curves = outline(&k, &points, &arcs);
    let section = |d: f64| {
        let r = 3.0 + d;
        let slot = 2.0 * r * (16.0 - d) + 0.5 * std::f64::consts::PI * r * r;
        let lens = if r > 4.0 {
            2.0 * r * r * det::acos(4.0 / r) - 8.0 * (r * r - 16.0).sqrt()
        } else {
            0.0
        };
        (60.0 - 2.0 * d) * (40.0 - 2.0 * d) - 2.0 * slot + lens
    };
    let want = 10.0 * (simpson(section, 0.0, 1.0, 1) + simpson(section, 1.0, 4.0, 20_000)) / 4.0;
    let degrees = det::atan2(4.0_f64, 10.0).to_degrees();
    let (_, v) = built(&mut k, &curves, degrees, OffsetCornerType::CurveExtension);
    assert_rel(v, want, 1e-6);
}

/// #39691: two keyhole slots, one in the bottom and one in the top of a plate, whose rounds touch
/// its right side within a millionth of the same height. The second was cut at the first one's height, where it
/// had no corner with the side yet, and the plate was refused.
///
/// The volume is the outline's distance, up to the lean, summed over the plate on a grid of 0.005
/// without the kernel.
#[test]
fn two_rounds_that_touch_one_side_a_hair_apart_split_the_plate() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(13.0, 0.0),
        p(13.0, 10.0),
        p(15.0, 16.0),
        p(17.0, 10.0),
        p(17.0, 0.0),
        p(22.0, 0.0),
        p(22.0, 40.0),
        p(17.0, 40.0),
        p(17.0, 30.0),
        p(15.0, 24.0),
        p(13.0, 30.0),
        p(13.0, 40.0),
        p(0.0, 40.0),
    ];
    // circles through the slots' corners and tips: 2 r = 6 + 2^2 / 6
    let r = 10.0 / 3.0;
    let off = 5.8e-7;
    let arcs = [
        (2, p(15.0 - r, 16.0 - r)),
        (3, p(15.0 + r, 16.0 - r)),
        (9, p(15.0 + r + off, 24.0 + r)),
        (10, p(15.0 - r, 24.0 + r)),
    ];
    let curves = outline(&k, &points, &arcs);
    for (lean, want) in [(2.0_f64, 5_512.017), (5.0, 3_466.807)] {
        let degrees = det::atan2(lean, 10.0).to_degrees();
        let (_, v) = built(&mut k, &curves, degrees, OffsetCornerType::CurveExtension);
        assert_rel(v, want, 1e-6);
    }
}

/// #39691: two plates with a keyhole slot, its round drawn in two arcs, drafted in until all of
/// the section has closed. They came out as 5254.55 and 3215.71, the section having run through
/// itself from the joint on until it was inside out.
///
/// Every point of the plate stands as high as the draft takes to reach it from the outline, so the
/// volumes are the outline's distance summed over the plate, on a grid of 0.005 without the kernel.
#[test]
fn a_keyhole_slot_in_two_arcs_closes_to_its_ridges() {
    let mut k = kernel();
    let first = [
        p(0.0, 0.0),
        p(27.084, 0.0),
        p(27.084, 35.673),
        p(11.347, 35.673),
        p(11.347, 22.260_000_053),
        p(9.789, 18.391),
        p(8.231, 22.260_000_053),
        p(8.231, 35.673),
        p(0.0, 35.673),
    ];
    let second = [
        p(0.0, 0.0),
        p(-43.367_525_281, 6.567_556_241),
        p(-47.979_278_786, -23.885_222_443),
        p(-26.459_644_758, -27.144_145_009),
        p(-25.009_670_613, -17.569_534_896),
        p(-21.784_748_292, -9.654_964_946),
        p(-21.047_843_204, -18.169_512_049),
        p(-22.497_817_349, -27.744_122_162),
        p(-4.611_753_505, -30.452_778_685),
    ];
    let plates = [
        (
            first,
            [
                (4, p(11.874_457_109, 19.799_405_39)),
                (5, p(7.703_542_891, 19.799_405_39)),
            ],
            (17.676, 31.1146),
            5_286.638,
        ),
        (
            second,
            [
                (4, p(-26.513_643_873, -12.342_407_215)),
                (5, p(-18.063_614_827, -13.622_075_368)),
            ],
            (7.415, 54.9855),
            3_400.494,
        ),
    ];
    for (points, arcs, (height, degrees), want) in plates {
        let curves = outline(&k, &points, &arcs);
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        let corner = OffsetCornerType::CurveExtension;
        let made = create_taper_extrude_with_corner(&mut k, &refs, height, degrees, 3, corner);
        let (_, v) = solid(&k, made.unwrap());
        assert_rel(v, want, 1e-6);
    }
}

/// #41027: a block with a slot in its top and one in its bottom, a web 4 thick between their
/// floors, every inside corner rounded 1, drafted in 20 degrees over 10. The web closes along its
/// whole length at d = 2, with no wall used up there, and the block falls into its two legs. (It
/// was refused there, and before #38852 built running through itself.)
///
/// The section at d is the rectangle less both slots, 10 + 2d wide with their corners rounded
/// r = 1 + d; from d = 2 on what the slots share is counted once: between the middles of the
/// rounds, 8 wide, less the rounds' sagging from there.
#[test]
fn a_web_closing_between_two_slots_splits_the_block() {
    let mut k = kernel();
    let corners = [
        (p(0.0, 0.0), 0.0),
        (p(10.0, 0.0), 0.0),
        (p(10.0, 10.0), 1.0),
        (p(20.0, 10.0), 1.0),
        (p(20.0, 0.0), 0.0),
        (p(30.0, 0.0), 0.0),
        (p(30.0, 24.0), 0.0),
        (p(20.0, 24.0), 0.0),
        (p(20.0, 14.0), 1.0),
        (p(10.0, 14.0), 1.0),
        (p(10.0, 24.0), 0.0),
        (p(0.0, 24.0), 0.0),
    ];
    let curves = rounded_outline(&k, &corners);
    let section = |d: f64| {
        let r = 1.0 + d;
        let slot = 10.0 * (10.0 + 2.0 * d) - (2.0 - 0.5 * std::f64::consts::PI) * r * r;
        let shared = if r > 3.0 {
            16.0 * (r - 3.0) + 2.0 * r * r * det::acos(3.0 / r) - 6.0 * (r * r - 9.0).sqrt()
        } else {
            0.0
        };
        (30.0 - 2.0 * d) * (24.0 - 2.0 * d) - 2.0 * slot + shared
    };
    let t = det::tan(20.0_f64.to_radians());
    let want = (simpson(section, 0.0, 2.0, 1) + simpson(section, 2.0, 10.0 * t, 20_000)) / t;
    for corner in [
        OffsetCornerType::LinearExtension,
        OffsetCornerType::CurveExtension,
        OffsetCornerType::FilletCorner,
    ] {
        let (_, v) = built(&mut k, &curves, 20.0, corner);
        assert_rel(v, want, 1e-6);
    }
}

/// #41027: a 28 x 25 plate with a slot in its top and one in its bottom, each 6 wide with a full
/// round at its end, that pass each other 2 apart, drafted in 25 degrees with every corner rule
/// (no corner of it opens a gap, so all three give the same walls). The web between the slots
/// closes face to face at d = 1, over the 1 it is long, and past either end of it a round goes on
/// into the other slot's side. At d = 1.5 the 3 of plate over the second slot is gone too: the
/// round corner rule stopped there with a shell that was not closed, the others at d = 1.
///
/// The section at d is added up in strips across it: from the second slot's round, or the bottom,
/// up to the first one's, or the top.
#[test]
fn slots_that_pass_each_other_split_the_plate_as_the_web_between_them_closes() {
    let mut k = kernel();
    let points = [
        p(0.0, 0.0),
        p(10.0, 0.0),
        p(10.0, 19.0),
        p(16.0, 19.0),
        p(16.0, 0.0),
        p(28.0, 0.0),
        p(28.0, 25.0),
        p(8.0, 25.0),
        p(8.0, 18.0),
        p(2.0, 18.0),
        p(2.0, 25.0),
        p(0.0, 25.0),
    ];
    let curves = outline(&k, &points, &[(2, p(13.0, 22.0)), (8, p(5.0, 15.0))]);
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let t = det::tan(25.0_f64.to_radians());
    let section = |d: f64| {
        let (r, wide, strips) = (3.0 + d, 28.0 - 2.0 * d, 2000);
        let reach = |x: f64| (x.abs() < r).then(|| (r * r - x * x).sqrt());
        let of_strip = |i: i32| {
            let x = d + (f64::from(i) + 0.5) * wide / f64::from(strips);
            let low = reach(x - 13.0).map_or(d, |up| 19.0 + up);
            let high = reach(x - 5.0).map_or(25.0 - d, |down| 18.0 - down);
            (high - low).max(0.0)
        };
        (0..strips).map(of_strip).sum::<f64>() * wide / f64::from(strips)
    };
    for height in [2.0, 2.2, 3.0, 3.25, 4.0, 8.0] {
        let want = simpson(section, 0.0, height * t, 200) / t;
        for corner in [
            OffsetCornerType::LinearExtension,
            OffsetCornerType::CurveExtension,
            OffsetCornerType::FilletCorner,
        ] {
            let made = create_taper_extrude_with_corner(&mut k, &refs, height, 25.0, 3, corner);
            let (_, v) = solid(&k, made.unwrap());
            assert_rel(v, want, 2e-5);
        }
    }
}

/// #38852: a star of five points, 30 to its tips and 12 to its inside corners, its corners given
/// to six decimals, drafted in to its middle. Every wall lies as far from the middle as any other,
/// `a`, so the star only shrinks and is a pyramid of height a / tan(angle). The inside corners all
/// come to the middle together, to the rounding of the decimals: that is no split.
#[test]
fn a_star_drafted_to_its_middle_is_a_pyramid() {
    let mut k = kernel();
    let six = |v: f64| (v * 1e6).round() / 1e6;
    let tenth = std::f64::consts::PI / 5.0;
    let points: Vec<Vec3> = (0..10)
        .map(|i| {
            let r = if i % 2 == 0 { 30.0 } else { 12.0 };
            let turn = tenth * f64::from(i);
            p(six(r * det::cos(turn)), six(r * det::sin(turn)))
        })
        .collect();
    let curves = outline(&k, &points, &[]);
    // ten triangles between the middle, a tip and an inside corner
    let area = 5.0 * 30.0 * 12.0 * det::sin(tenth);
    let side = (30.0_f64 * 30.0 + 12.0 * 12.0 - 2.0 * 30.0 * 12.0 * det::cos(tenth)).sqrt();
    let a = area / (5.0 * side);
    let degrees = 60.0_f64;
    let height = a / det::tan(degrees.to_radians());
    assert!(height < 10.0);
    let (faces, v) = built(&mut k, &curves, degrees, OffsetCornerType::LinearExtension);
    assert_eq!(faces, 11);
    assert_rel(v, area * height / 3.0, 1e-6);
}

/// #39691: a 30 x 28 plate with a plain slot 6 wide, its sides running smoothly into its round end,
/// and 3 mm of plate beside it. Drafted in, that strip closes along the slot's whole side at once,
/// just as the round touches the plate's side below it. The plate was refused there ("the draft
/// closes a wall") wherever rounding did not put the round's touch first.
///
/// The section at `d` is the plate `[d, 30 - d] x [d, 28 - d]` less the slot grown to the radius
/// `3 + d` about `(6, 12)`: a half disc below `y = 12` and a strip above it, both cut off at `x = d`
/// from `d = 1.5` on.
#[test]
fn a_strip_beside_a_plain_slot_closes_as_its_round_touches() {
    let mut k = kernel();
    let (w, h, c, r0, mid) = (30.0_f64, 28.0_f64, 12.0_f64, 3.0_f64, 6.0_f64);
    let (height, lean) = (10.0_f64, 2.5_f64);
    let section = |d: f64| {
        let r = r0 + d;
        let from = (d - mid).max(-r);
        let half = |x: f64| {
            0.5 * (x * (r * r - x * x).max(0.0).sqrt()
                + r * r * det::asin((x / r).clamp(-1.0, 1.0)))
        };
        (w - 2.0 * d) * (h - 2.0 * d) - (half(r) - half(from)) - (r - from) * (h - d - c)
    };
    let mut parts = simpson(section, 0.0, 1.5, 200);
    parts += simpson(section, 1.5, lean, 20_000);
    let want = height * parts / lean;
    let degrees = det::atan(lean / height).to_degrees();
    for (turn, dx, dy) in [
        (0.0_f64, 0.0, 0.0),
        (90.0, 0.0, 0.0),
        (180.0, 12.5, -40.25),
        (37.0, 3.0, 8.0),
        (71.3, -0.7, 21.9),
    ] {
        // the slot by the left side, and by the right
        for x0 in [mid - r0, w - mid - r0] {
            let (sin, cos) = (det::sin(turn.to_radians()), det::cos(turn.to_radians()));
            let at = |x: f64, y: f64| p(x * cos - y * sin + dx, x * sin + y * cos + dy);
            let x1 = x0 + 2.0 * r0;
            let points = [
                at(0.0, 0.0),
                at(w, 0.0),
                at(w, h),
                at(x1, h),
                at(x1, c),
                at(x0, c),
                at(x0, h),
                at(0.0, h),
            ];
            let curves = outline(&k, &points, &[(4, at(x0 + r0, c - r0))]);
            let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
            let corner = OffsetCornerType::CurveExtension;
            let made = create_taper_extrude_with_corner(&mut k, &refs, height, degrees, 3, corner);
            let (_, v) = solid(&k, made.unwrap());
            assert_rel(v, want, 1e-6);
        }
    }
}
