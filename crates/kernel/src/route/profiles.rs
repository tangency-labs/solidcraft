//! The router's bodies from profiles, as `solidcraft_kernel::profiles`: a profile of curves in
//! space revolved or extruded, a sheet of planar faces, a ball, the pieces an scx curve gives a
//! profile, and a planar segment's Bézier spans.

use scx_brep::op::Outcome as _;
use scx_num::extent1d::Extent1d;
use scx_num::frame::{Frame, Sense};
use scx_num::math::Affine;
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use scx_planar::CurveRegion;
use solidcraft_kernel_api::affine::Matrix;
use solidcraft_values::Seg2;

pub use solidcraft_kernel_api::profiles::{ProfileCurve, ProfileRefused};

use crate::body::Body;
use crate::scx::gaps::Gap;

/// The largest coordinate a profile's body may reach (mm).
pub const MAX_COORD: f64 = 1e9;

/// The largest turn a revolve takes: a whole one, with room for its rounding.
const TURN_LIMIT: f64 = std::f64::consts::TAU * (1.0 + 1e-12);

fn refused(e: impl std::fmt::Display) -> ProfileRefused {
    ProfileRefused(e.to_string())
}

/// The error for a profile sweep this router does not make yet.
fn not_made(what: &str, why: &str) -> ProfileRefused {
    refused(super::unported(Gap::Helper, format!("{what}: {why}")))
}

fn coord_ok(p: &[f64]) -> bool {
    p.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD)
}

/// `c` as an scx curve over its interval, field for field: a line from 0 to 1, an arc as its
/// circle over its angles, a NURBS curve over its knots' domain.
fn scx_piece(i: usize, c: &ProfileCurve) -> Result<(scx_curve::Curve, Extent1d), ProfileRefused> {
    let bad = |e: &dyn std::fmt::Display| refused(format!("profile curve {i}: {e}"));
    let interval = |a: f64, b: f64| Extent1d::new(a, b).filter(|e| e.min() < e.max()).ok_or_else(|| bad(&"an empty or reversed interval"));
    match c {
        ProfileCurve::Line { start, end } => {
            if !coord_ok(start) || !coord_ok(end) {
                return Err(bad(&"a coordinate that is not finite or out of range"));
            }
            let line = scx_curve::Line::through(crate::scx::point(*start), crate::scx::point(*end)).map_err(|e| bad(&e))?;
            Ok((scx_curve::Curve::Line(line), interval(0.0, 1.0)?))
        }
        ProfileCurve::Arc { center, axis, reference, radius, start, end } => {
            if !coord_ok(center) || !radius.is_finite() || !(*radius > 0.0) {
                return Err(bad(&"a centre or radius that is not finite, or a radius that is not positive"));
            }
            let turn = end - start;
            if !(turn > 0.0 && turn <= TURN_LIMIT) {
                return Err(bad(&"an arc whose turn is not in (0, 2 pi]"));
            }
            let frame = Frame::new(crate::scx::point(*center), crate::scx::vector(*axis), crate::scx::vector(*reference))
                .ok_or_else(|| bad(&"an arc's axis or reference of no direction, or along each other"))?;
            let circle = scx_curve::Circle::new(frame, Length::from_mm(*radius), Sense::Forward).map_err(|e| bad(&e))?;
            Ok((scx_curve::Curve::Circle(circle), interval(*start, *end)?))
        }
        ProfileCurve::Nurbs { degree, points, knots } => {
            if points.iter().any(|p| !coord_ok(&p[..3]) || !p[3].is_finite() || !(p[3] > 0.0)) {
                return Err(bad(&"a control point that is not finite or out of range, or a weight that is not positive"));
            }
            let knots = scx_nurbs::KnotVector::new(*degree, knots.clone()).map_err(|e| bad(&e))?;
            let xyz = points.iter().map(|p| [p[0], p[1], p[2]]).collect();
            let weights = points.iter().any(|p| p[3] != 1.0).then(|| points.iter().map(|p| p[3]).collect());
            let n = scx_nurbs::NurbsCurve::new(knots, xyz, weights).map_err(|e| bad(&e))?;
            let over = n.domain();
            Ok((scx_curve::Curve::from(n), over))
        }
    }
}

fn scx_pieces(profile: &[ProfileCurve]) -> Result<Vec<(scx_curve::Curve, Extent1d)>, ProfileRefused> {
    profile.iter().enumerate().map(|(i, c)| scx_piece(i, c)).collect()
}

/// The one region `pieces` bound in `frame`'s plane; several are refused, as no step here
/// makes one body of their sweeps.
fn one_region(what: &str, pieces: &[(scx_curve::Curve, Extent1d)], frame: &Frame, cx: &scx_brep::op::Cx<'_>) -> Result<CurveRegion, ProfileRefused> {
    let mut budget = crate::scx::budget();
    let mut regions = scx_planar::regions_in_frame(pieces, frame, cx.doc.resolution(), &mut budget, cx.stop)
        .map_err(|e| refused(format!("{what}: the profile: {e}")))?;
    if regions.len() != 1 {
        return Err(not_made(what, &format!("the profile bounds {} separate regions; their sweeps are not made into one body", regions.len())));
    }
    regions.pop().ok_or_else(|| refused(format!("{what}: the profile bounds no region")))
}

/// The plane `pieces` lie in, as scx proves it (its frame's z the normal).
fn plane_of(what: &str, pieces: &[(scx_curve::Curve, Extent1d)], cx: &scx_brep::op::Cx<'_>) -> Result<Frame, ProfileRefused> {
    let mut budget = crate::scx::budget();
    let found =
        scx_planar::region_of_curves(pieces, cx.doc.resolution(), &mut budget, cx.stop).map_err(|e| refused(format!("{what}: the profile: {e}")))?;
    Ok(found.frame)
}

/// `brep` moved by `place` (rows the images of x, y and z, then the translation).
fn placed(brep: scx_brep::Brep, place: Option<&Matrix>) -> Result<Body, ProfileRefused> {
    let mut brep = brep;
    if let Some(m) = place {
        let a = affine(m).ok_or_else(|| refused("the placing map is not a regular affine map"))?;
        let doc = scx_brep::Document::default();
        let mut draft = brep.edit();
        draft.transform(&a, &doc).map_err(refused)?;
        brep = draft.finish(&doc).map_err(refused)?.0;
    }
    Ok(Body::of_scx(crate::scx::ScxBody::hold(brep)))
}

/// How near two points are the same point (mm): scx's default zone.
///
/// # Errors
///
/// None: kept for callers that took the kernel's refusal.
pub fn zone_tolerance() -> Result<f64, ProfileRefused> {
    Ok(scx_num::consts::ZONE_DEFAULT)
}

/// The closed `profile` turned `angle` (radians, 0 < angle <= 2 pi) right-handed about the
/// line through `origin` along `axis`; `cap` closes the ends of a turn short of a whole one
/// (without it, the walls alone). Each profile curve makes one wall. With `place`, the body is
/// then moved by that map.
///
/// The curves (any order and direction, ends meeting within scx's zone) must close into the
/// loops of one region in a plane holding the axis (`scx_planar::regions_in_frame`).
///
/// # Errors
///
/// A profile not planar, not closed, crossing itself or the axis, or bounding several
/// regions; an axis of no length; a turn out of range; numbers not finite; scx's refusal.
pub fn revolve_curves(
    profile: &[ProfileCurve],
    origin: [f64; 3],
    axis: [f64; 3],
    angle: f64,
    cap: bool,
    place: Option<&Matrix>,
) -> Result<Body, ProfileRefused> {
    const WHAT: &str = "revolve_curves";
    if !coord_ok(&origin) {
        return Err(refused(format!("{WHAT}: the axis point is not finite or out of range")));
    }
    if !(angle.is_finite() && angle > 1e-9 && angle <= TURN_LIMIT) {
        return Err(refused(format!("{WHAT}: the turn {angle} is not in (0, 2 pi]")));
    }
    let a = crate::scx::vector(axis).normalized().ok_or_else(|| refused(format!("{WHAT}: the axis has no direction")))?.as_vec();
    let pieces = scx_pieces(profile)?;
    let brep = crate::scx::with_cx(|cx| {
        let n = plane_of(WHAT, &pieces, cx)?.z().as_vec();
        // The plane through the axis nearest the profile's: the pieces must lie in it within
        // the zone (regions_in_frame checks), so an axis off their plane is refused there.
        let z = (n - a * n.dot(a)).normalized().ok_or_else(|| refused(format!("{WHAT}: the axis is square to the profile's plane")))?.as_vec();
        // x = a × z, so the frame's y is the axis, as scx_make::revolve turns about.
        let frame = Frame::new(crate::scx::point(origin), z, a.cross(z)).ok_or_else(|| refused(format!("{WHAT}: no frame on the axis")))?;
        let r = one_region(WHAT, &pieces, &frame, cx)?;
        let full = angle >= std::f64::consts::TAU - 1e-9;
        let turn = if full { scx_make::Turn::Full } else { scx_make::Turn::Partial { from: 0.0, to: angle } };
        // Each arc its own wall, as each curve is (`revolve_joined` keeps arcs as given).
        if full || cap {
            let made = scx_make::revolve_joined(&r.region, &r.joins, &frame, turn, cx).map_err(|e| refused(format!("{WHAT}: {e}")))?;
            crate::scx::warned::say_all("revolve", None, &made.warnings());
            Ok(made.body)
        } else {
            // The pin's uncapped part turn: arcs as given, a curve's spans one wall by `joins`
            // (scx KS57S4, PF4682).
            let made = scx_make::revolve_sheet_joined(&r.region, &r.joins, &frame, turn, cx).map_err(|e| refused(format!("{WHAT}: {e}")))?;
            crate::scx::warned::say_all("revolve", None, &made.warnings());
            Ok(made.body)
        }
    })?;
    placed(brep, place)
}

/// The closed `profile` moved `distance` along `direction` (square to the profile's plane),
/// its walls straight, one per profile curve; `cap` closes both ends.
///
/// # Errors
///
/// As [`revolve_curves`]: a profile not planar, not closed or bounding several regions; a
/// direction of no length or not square to the profile; a distance out of range. Without
/// `cap` the walls alone make one sheet, a tube open at both ends; a profile with a hole is then
/// refused, as its walls would be sheets apart.
pub fn extrude_curves(profile: &[ProfileCurve], direction: [f64; 3], distance: f64, cap: bool) -> Result<Body, ProfileRefused> {
    const WHAT: &str = "extrude_curves";
    if !(distance.is_finite() && distance > 1e-9 && distance < MAX_COORD) {
        return Err(refused(format!("{WHAT}: the distance {distance} is out of range")));
    }
    let d = crate::scx::vector(direction).normalized().ok_or_else(|| refused(format!("{WHAT}: the direction has no length")))?.as_vec();
    let pieces = scx_pieces(profile)?;
    let brep = crate::scx::with_cx(|cx| {
        let on = plane_of(WHAT, &pieces, cx)?;
        // The plane square to the direction through the profile's: an aslant direction leaves
        // the pieces off it, refused by regions_in_frame.
        let hint = if on.x().as_vec().cross(d).length() > 0.5 { on.x().as_vec() } else { on.y().as_vec() };
        let frame = Frame::new(on.origin(), d, hint).ok_or_else(|| refused(format!("{WHAT}: no frame square to the direction")))?;
        let r = one_region(WHAT, &pieces, &frame, cx)?;
        let span = scx_make::Span::new(Length::from_mm(0.0), Length::from_mm(distance));
        if !cap {
            if !r.region.holes().is_empty() {
                return Err(not_made(WHAT, "an uncapped extrusion of a profile with a hole: its walls are sheets apart"));
            }
            let outline = scx_planar::Polycurve::new(r.region.outer().segments().to_vec(), cx.doc.resolution())
                .map_err(|e| refused(format!("{WHAT}: the profile: {e}")))?;
            let joins = r.joins.first().map_or(&[][..], Vec::as_slice);
            let made = scx_make::extrude_sheet_joined(&outline, joins, &frame, span, cx).map_err(|e| refused(format!("{WHAT}: {e}")))?;
            crate::scx::warned::say_all("extrusion", None, &made.warnings());
            return Ok(made.body);
        }
        let made = scx_make::extrude_joined(&r.region, &r.joins, &frame, span, cx).map_err(|e| refused(format!("{WHAT}: {e}")))?;
        crate::scx::warned::say_all("extrusion", None, &made.warnings());
        Ok(made.body)
    })?;
    placed(brep, None)
}

/// A sheet of planar faces bounded by the closed `loops`: one face for each region they bound
/// (loops at even nesting depth outer, those directly inside them holes).
///
/// # Errors
///
/// Curves not planar or not closing into loops, loops crossing or touching; scx's refusal.
pub fn planar_faces(loops: &[ProfileCurve]) -> Result<Body, ProfileRefused> {
    const WHAT: &str = "planar_faces";
    let pieces = scx_pieces(loops)?;
    let brep = crate::scx::with_cx(|cx| {
        let mut budget = crate::scx::budget();
        let found = scx_planar::region_of_curves(&pieces, cx.doc.resolution(), &mut budget, cx.stop)
            .map_err(|e| refused(format!("{WHAT}: the curves: {e}")))?;
        let regions: Vec<scx_planar::Region> = found.regions.into_iter().map(|r| r.region).collect();
        let made = scx_make::sheet(&regions, &found.frame, cx).map_err(|e| refused(format!("{WHAT}: {e}")))?;
        Ok(made.body)
    })?;
    placed(brep, None)
}

/// `matrix` (rows the images of x, y and z, then the translation) as scx's map; `None` for one
/// that is not affine or not finite.
fn affine(m: &Matrix) -> Option<Affine> {
    if m.iter().flatten().any(|v| !v.is_finite()) || m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || m[3][3] != 1.0 {
        return None;
    }
    let row = |j: usize| XVec3::new(m[j][0], m[j][1], m[j][2]);
    Some(Affine::from_axes(row(0), row(1), row(2), Point3::new(m[3][0], m[3][1], m[3][2])))
}

/// A ball of `radius` about `center`, moved by `place` (rows the images of x, y and z, then the
/// translation).
///
/// # Errors
///
/// scx's refusal: a centre that is not finite, a radius that is not positive, a map that is not
/// a regular one.
pub fn ball(center: [f64; 3], radius: f64, place: Option<&Matrix>) -> Result<Body, ProfileRefused> {
    let frame = crate::scx::frame_along(center, [0.0, 0.0, 1.0]).map_err(refused)?;
    let made = crate::scx::with_cx(|cx| scx_make::sphere(&frame, Length::from_mm(radius), cx)).map_err(refused)?;
    placed(made.body, place)
}

/// `curve` over `interval`, as the profile curves that are it: a line as its line, a circle as
/// its arc, any other curve as its exact NURBS form.
///
/// # Errors
///
/// scx's refusal: an interval that is not finite and increasing, a curve with no NURBS form (an
/// intersection curve).
pub fn curve_pieces(curve: &scx_curve::Curve, interval: [f64; 2]) -> Result<Vec<ProfileCurve>, ProfileRefused> {
    let over =
        Extent1d::new(interval[0], interval[1]).filter(|e| e.min() < e.max()).ok_or_else(|| refused("the interval is not finite and increasing"))?;
    let arr = |p: Point3| [p.x, p.y, p.z];
    if let scx_curve::Curve::Line(_) = curve {
        return Ok(vec![ProfileCurve::Line { start: arr(curve.point(over.min())), end: arr(curve.point(over.max())) }]);
    }
    // A circle stays an arc, so a revolve about an axis through its centre makes a sphere.
    if let scx_curve::Curve::Circle(c) = curve {
        let f = c.frame();
        let vec = |v: XVec3| [v.x, v.y, v.z];
        let axis = f.z().as_vec() * c.sense().sign();
        return Ok(vec![ProfileCurve::Arc {
            center: arr(f.origin()),
            axis: vec(axis),
            reference: vec(f.x().as_vec()),
            radius: c.radius().mm(),
            start: over.min(),
            end: over.max(),
        }]);
    }
    let n = curve.nurbs_over(over).map_err(refused)?;
    let weights = n.weights();
    let points = n.points().iter().enumerate().map(|(i, p)| [p[0], p[1], p[2], weights.and_then(|w| w.get(i).copied()).unwrap_or(1.0)]).collect();
    Ok(vec![ProfileCurve::Nurbs { degree: n.degree(), points, knots: n.knots().to_vec() }])
}

/// A planar segment's homogeneous Bézier spans `(x w, y w, w)`, in the direction it runs: a
/// line one span of degree 1, an arc rational quadratics of at most a quarter turn each, the
/// others their own control points. `None` for a segment scx's profile does not read (an arc
/// past two turns, a Bézier of no degree).
pub fn seg_spans(seg: &Seg2) -> Option<Vec<Vec<[f64; 3]>>> {
    crate::prism::loose::seg(seg).ok()?.spans()
}

#[cfg(test)]
mod tests {
    use solidcraft_math::det::DetMath;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    use super::*;

    fn line(a: [f64; 3], b: [f64; 3]) -> ProfileCurve {
        ProfileCurve::Line { start: a, end: b }
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs()
    }

    fn volume(b: &Body) -> f64 {
        crate::measure(b).unwrap().volume
    }

    /// The rectangle x 5..10, z 0..10 in the plane y = 0, its sides in no order and two of them
    /// run backwards.
    fn rectangle() -> Vec<ProfileCurve> {
        vec![
            line([10.0, 0.0, 10.0], [10.0, 0.0, 0.0]),
            line([5.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line([5.0, 0.0, 10.0], [5.0, 0.0, 0.0]),
            line([10.0, 0.0, 10.0], [5.0, 0.0, 10.0]),
        ]
    }

    #[test]
    fn revolve_curves_turns_a_loose_rectangle_into_a_ring() {
        // A whole turn about z: π (10² − 5²) · 10.
        let ring = revolve_curves(&rectangle(), [0.0; 3], [0.0, 0.0, 1.0], TAU, false, None).unwrap();
        assert!(!ring.is_surface());
        assert!(rel(volume(&ring), 750.0 * PI) < 1e-9, "{}", volume(&ring));
        // A quarter, capped: a quarter of that; uncapped, the walls alone.
        let quarter = revolve_curves(&rectangle(), [0.0; 3], [0.0, 0.0, 1.0], FRAC_PI_2, true, None).unwrap();
        assert!(rel(volume(&quarter), 187.5 * PI) < 1e-9, "{}", volume(&quarter));
        let walls = revolve_curves(&rectangle(), [0.0; 3], [0.0, 0.0, 1.0], FRAC_PI_2, false, None).unwrap();
        assert!(walls.is_surface());
        // The four walls: two cylinders (2π r h / 4) and two flat quarter rings.
        let area = crate::measure(&walls).unwrap().area;
        let want = (2.0 * PI * 10.0 * 10.0 + 2.0 * PI * 5.0 * 10.0) / 4.0 + 2.0 * 75.0 * PI / 4.0;
        assert!(rel(area, want) < 1e-9, "{area} vs {want}");
    }

    #[test]
    fn revolve_curves_turns_right_handed_and_is_placed() {
        // A quarter about z, right-handed from the profile's plane (x > 0, y = 0): the body lies
        // in y > 0.
        let quarter = revolve_curves(&rectangle(), [0.0; 3], [0.0, 0.0, 1.0], FRAC_PI_2, true, None).unwrap();
        let b = crate::measure(&quarter).unwrap().bbox;
        assert!(b.min.y > -1e-9 && b.max.y > 9.0, "{b:?}");
        // Moved 100 along x.
        let m = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [100.0, 0.0, 0.0, 1.0]];
        let moved = revolve_curves(&rectangle(), [0.0; 3], [0.0, 0.0, 1.0], TAU, true, Some(&m)).unwrap();
        let b = crate::measure(&moved).unwrap().bbox;
        assert!((b.min.x - 90.0).abs() < 1e-9 && (b.max.x - 110.0).abs() < 1e-9, "{b:?}");
    }

    #[test]
    fn revolve_curves_takes_arcs_and_an_axis_along_the_profile() {
        // A half disc of radius 3 (its diameter on the axis) turned whole: the ball, 4/3 π r³.
        let half = [
            line([0.0, 0.0, -3.0], [0.0, 0.0, 3.0]),
            ProfileCurve::Arc { center: [0.0; 3], axis: [0.0, 1.0, 0.0], reference: [0.0, 0.0, 1.0], radius: 3.0, start: 0.0, end: PI },
        ];
        let ball = revolve_curves(&half, [0.0; 3], [0.0, 0.0, 1.0], TAU, true, None).unwrap();
        assert!(rel(volume(&ball), 36.0 * PI) < 1e-9, "{}", volume(&ball));
    }

    #[test]
    fn revolve_curves_refuses_what_it_cannot_make() {
        let z = [0.0, 0.0, 1.0];
        let mut open = rectangle();
        open.pop();
        let e = revolve_curves(&open, [0.0; 3], z, TAU, true, None).unwrap_err();
        assert!(e.0.contains("does not close"), "{e}");
        // A side lifted out of the plane.
        let mut bent = rectangle();
        bent[1] = line([5.0, 0.0, 0.0], [10.0, 3.0, 0.0]);
        assert!(revolve_curves(&bent, [0.0; 3], z, TAU, true, None).is_err());
        // An axis off the profile's plane, and one square to it.
        let e = revolve_curves(&rectangle(), [0.0, 5.0, 0.0], z, TAU, true, None).unwrap_err();
        assert!(e.0.contains("off the plane"), "{e}");
        assert!(revolve_curves(&rectangle(), [0.0; 3], [0.0, 1.0, 0.0], TAU, true, None).is_err());
        // An axis through the profile.
        let e = revolve_curves(&rectangle(), [7.0, 0.0, 0.0], z, TAU, true, None).unwrap_err();
        assert!(!e.0.is_empty());
        for bad in [0.0, -1.0, 7.0, f64::NAN] {
            assert!(revolve_curves(&rectangle(), [0.0; 3], z, bad, true, None).is_err(), "{bad}");
        }
        assert!(revolve_curves(&rectangle(), [0.0; 3], [0.0; 3], TAU, true, None).is_err());
        assert!(revolve_curves(&[], [0.0; 3], z, TAU, true, None).is_err());
        // Two separate rectangles: two regions.
        let mut two = rectangle();
        two.extend(rectangle().into_iter().map(|c| match c {
            ProfileCurve::Line { start, end } => line([start[0] + 10.0, 0.0, start[2]], [end[0] + 10.0, 0.0, end[2]]),
            other => other,
        }));
        let e = revolve_curves(&two, [0.0; 3], z, TAU, true, None).unwrap_err();
        assert!(e.0.contains("2 separate regions"), "{e}");
    }

    #[test]
    fn extrude_curves_extrudes_lines_arcs_and_nurbs() {
        // A square of side 10 in z = 0 up 5.
        let square = [
            line([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line([10.0, 10.0, 0.0], [10.0, 0.0, 0.0]),
            line([0.0, 10.0, 0.0], [10.0, 10.0, 0.0]),
            line([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]),
        ];
        let b = extrude_curves(&square, [0.0, 0.0, 2.0], 5.0, true).unwrap();
        assert!(rel(volume(&b), 500.0) < 1e-9, "{}", volume(&b));
        let b = crate::measure(&b).unwrap().bbox;
        assert!(b.min.z.abs() < 1e-9 && (b.max.z - 5.0).abs() < 1e-9, "{b:?}");
        // A whole circle of radius 2, along -z by 3.
        let circle = [ProfileCurve::Arc { center: [0.0; 3], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 2.0, start: 0.0, end: TAU }];
        let b = extrude_curves(&circle, [0.0, 0.0, -1.0], 3.0, true).unwrap();
        assert!(rel(volume(&b), 12.0 * PI) < 1e-9, "{}", volume(&b));
        // The arch y = 4 − x² (one quadratic NURBS of two spans) over its base: 32/3, up 2.
        let arch = [
            ProfileCurve::Nurbs {
                degree: 2,
                points: vec![[-2.0, 0.0, 0.0, 1.0], [-1.0, 4.0, 0.0, 1.0], [1.0, 4.0, 0.0, 1.0], [2.0, 0.0, 0.0, 1.0]],
                knots: vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            },
            line([2.0, 0.0, 0.0], [-2.0, 0.0, 0.0]),
        ];
        let b = extrude_curves(&arch, [0.0, 0.0, 1.0], 2.0, true).unwrap();
        assert!(rel(volume(&b), 64.0 / 3.0) < 1e-9, "{}", volume(&b));
        // Aslant to the profile's plane.
        assert!(extrude_curves(&square, [1.0, 0.0, 1.0], 5.0, true).is_err());
        // Uncapped: the walls alone, one for each profile curve (the arch's two spans are one
        // curve). The arch is 2 (√17 + asinh(4) / 4) long over its base of 4.
        let arc = 2.0 * (17f64.sqrt() + 4f64.det_asinh() / 4.0);
        for (profile, height, walls, around) in [(&square[..], 5.0, 4, 40.0), (&circle[..], 3.0, 1, 4.0 * PI), (&arch[..], 2.0, 2, arc + 4.0)] {
            let b = extrude_curves(profile, [0.0, 0.0, 1.0], height, false).unwrap();
            let m = crate::measure(&b).unwrap();
            assert!(b.is_surface() && b.face_count() == walls, "{} walls", b.face_count());
            assert!(rel(m.area, around * height) < 1e-9, "{} not {}", m.area, around * height);
            assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - height).abs() < 1e-9, "{:?}", m.bbox);
        }
        // With a hole its walls would be two sheets: refused by name.
        let hole =
            ProfileCurve::Arc { center: [5.0, 5.0, 0.0], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 2.0, start: 0.0, end: TAU };
        let holed: Vec<ProfileCurve> = square.iter().cloned().chain([hole]).collect();
        assert!(extrude_curves(&holed, [0.0, 0.0, 1.0], 5.0, false).unwrap_err().0.contains("profile with a hole"));
        assert!(extrude_curves(&square, [0.0, 0.0, 1.0], 0.0, true).is_err());
    }

    #[test]
    fn planar_faces_makes_a_face_with_its_hole() {
        let sq = |o: f64, s: f64| {
            vec![
                line([o, o, 1.0], [o + s, o, 1.0]),
                line([o + s, o, 1.0], [o + s, o + s, 1.0]),
                line([o + s, o + s, 1.0], [o, o + s, 1.0]),
                line([o, o + s, 1.0], [o, o, 1.0]),
            ]
        };
        let mut loops = sq(0.0, 10.0);
        loops.extend(sq(3.0, 4.0));
        let sheet = planar_faces(&loops).unwrap();
        assert!(sheet.is_surface());
        assert_eq!(sheet.face_count(), 1);
        let area = crate::measure(&sheet).unwrap().area;
        assert!(rel(area, 84.0) < 1e-9, "{area}");
    }
}
