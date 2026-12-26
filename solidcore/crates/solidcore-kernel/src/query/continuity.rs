//! How two faces meet across an edge, and how curves and surfaces bend: the continuity measure
//! at one parameter of an edge (G0 to G4) and the curvature vectors combs are drawn from.
//!
//! Not upstream. At a point of the edge's curve, each face's surface is reached by dropping
//! that point on it. The faces are then compared there:
//! - G0, the gap: the distance between the two feet;
//! - G1, the normal angle: the angle between the faces' unit normals, each in the sense of the
//!   face use given (its outward side, as the caller chooses it);
//! - G2 to G4, the jumps of the normal sections' curvature `κ`, its arc-length derivative and
//!   that derivative's, read across the edge: on each face along `n × t`, the direction in its
//!   tangent plane square to the edge's unit tangent `t`. They come from each surface's exact
//!   partial derivatives to the fourth order ([`crate::eval::normal_section`]); nothing is
//!   sampled.
//!
//! Where the faces' normals are opposed (a knife edge), face b's section is read in face a's
//! frame: its normal and its across direction both turn round, so its k-th derivative of
//! curvature reads `(-1)^(k + 1)` times as much there.
//!
//! [`curve_curvature`] (an edge's curve, through [`curvature_of`] any curve) and [`iso_curvature`]
//! give the teeth of a comb: a curve's curvature vector `κ N`, and a surface's normal curvature along one of its parameter lines
//! times its normal, `(n · S_tt / |S_t|²) n`.
//!
//! The two faces need not be in one body: [`continuity_on`] and [`continuity_over`] take each
//! face use in its own B-rep and the curve to measure along, for the seam where two separate
//! sheets meet (one sheet's edge over the part the other's runs with it).
//!
//! Separate sheets need not touch. [`continuity_between`] reaches each face from its own edge:
//! face a from the station on its edge, face b from that station's foot on the other edge, over
//! the run the two edges share. A surface goes on past the edge it is trimmed at, so one point
//! dropped on both would read no gap between two sheets of one plane with a slit between them.
//! Where the two edges are one curve the two drops are one point, and the measure is
//! [`continuity_over`]'s.
//!
//! **Beside the end of a run.** Where one of the two edges ends, the run ends at that end `p` and
//! at its foot `q` on the other edge. Where the two lean from each other, `q` lies short of the
//! point of the other edge level with `p` (in the plane through `p` square to the edge that ends
//! there): of two edges cut off side by side one goes on past the run, though not past the other
//! edge's end. [`beside_run_ends`] gives how much of that edge from `q` on lies beside the end, on
//! the edge's own curve and not on its tangent at `q`: up to where it first passes that plane, or
//! leaves the radius about `p` the run was sought in, or ends. Edges that run parallel there have
//! none, whatever lies between them: what goes on past `q` goes on past `p`.
//!
//! That length is never too long: [`Curve::proved_beside`] proves each piece of the curve it takes,
//! as the run was proved, and falls short of where the curve passes the plane by about its knot
//! span over `2^DEPTH` ([`DEPTH`](crate::curve::proximity::DEPTH)).
//!
//! A face closed on itself has its seam inside one face, which no pair of face uses reaches:
//! [`closed_seam_along`] measures it the same way, between the two halves of the face's surface
//! that meet there (the surface split across its middle, each half meeting the seam on one side
//! only, so each drop lands on its own side of it).
//!
//! What is not proved: the drops find the nearest point of each surface from the given guess
//! (a gap is never smaller than the true one only where the drop found the nearest foot), and
//! the values are evaluated in floating point with no bound on their error.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::curve::curve::Curve;
use crate::curve::proximity::{foot_on, Run};
use crate::error::query::QueryFailure;
use crate::error::{Result, SolidError};
use crate::eval::normal_section::normal_section;
use crate::eval::{Partials, MAX_PARTIAL_ORDER};
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::knots::Side as Span;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_basic::{Direction, Surface as NurbSurface};
use crate::nurbs::srf_tool::p1::split;
use crate::query::brep as qbrep;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::{Brep, EdgeId, FaceId, FaceuseId};

const OP: &str = "query::continuity";

/// The continuity measure across an edge at one parameter of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityAt {
    /// The edge curve's point.
    pub point: Point3,
    /// Each face's foot of `point` (face a, then face b).
    pub feet: [Point3; 2],
    /// Each foot's surface parameters: the guesses of the next station along the edge.
    pub uv: [Point2; 2],
    /// G0: the distance between the feet.
    pub gap: f64,
    /// G1: the angle between the faces' unit normals in their uses' senses, radians.
    pub normal_angle: f64,
    /// Signed normal-section curvatures across the edge, in 1/mm, for faces
    /// a and b respectively. Each is in the sense of its own face use.
    /// Unlike the jumps, the second curvature is not flipped for opposed normals.
    pub curvatures: [f64; 2],
    /// G2 to G4: the jumps across the edge of the normal sections' curvature (1/mm), of its
    /// arc-length derivative (1/mm²) and of that derivative's (1/mm³).
    pub jumps: [f64; 3],
}

/// A tooth of a curvature comb.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurvatureAt {
    /// Where the tooth stands.
    pub point: Point3,
    /// The curvature vector, 1/mm: towards the centre of curvature, its length the curvature.
    pub curvature: Vec3,
}

/// Whether every coordinate of `v` is finite.
fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The sign of a face use against its surface's normal.
fn sense(b: &Brep, fu: FaceuseId, f: FaceId) -> Result<f64> {
    let u = b.faceuse(fu)?;
    if u.face != Some(f) {
        return Err(SolidError::invalid_input(OP, "a faceuse of another face"));
    }
    match u.orientation {
        OrientType::Same => Ok(1.0),
        OrientType::Opposite => Ok(-1.0),
        OrientType::Unknown => Err(SolidError::Unsupported {
            operation: OP,
            reason: "a faceuse whose orientation is unknown has no sense",
        }),
    }
}

/// The surface of `f`.
fn surface_of(b: &Brep, f: FaceId) -> Result<&Surface> {
    b.face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "face without a surface"))
}

/// The partial derivatives of `s` at `uv` to the fourth order, exact (no tangent replaced).
fn partials(k: &Kernel, s: &Surface, uv: Point2) -> Result<Partials> {
    let flags = EvaluateFlags {
        only_upper_half: true,
        non_zero_tangents: false,
        ..EvaluateFlags::default()
    };
    let d = s.evaluate(k, uv, MAX_PARTIAL_ORDER, MAX_PARTIAL_ORDER, flags)?;
    let mut out: Partials = [[Vec3::ZERO; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, x) in row.iter_mut().enumerate() {
            if i + j <= MAX_PARTIAL_ORDER {
                *x = d.get(i).and_then(|r| r.get(j)).copied().ok_or_else(|| {
                    SolidError::query(OP, QueryFailure::Defect { why: "the surface evaluation, asked for the partials to the fourth order, returned fewer, though an evaluation that succeeds returns every order it is asked for" })
                })?;
            }
        }
    }
    Ok(out)
}

/// One face at the station: its foot, unit normal in its use's sense and parameters.
struct Side {
    foot: Point3,
    normal: Vec3,
    uv: Point2,
}

/// `p` dropped on face `f`'s surface (from `guess`), with the normal there in the sense `sign`;
/// `None` where the drop fails or the normal is zero.
fn side(
    k: &Kernel,
    s: &Surface,
    sign: f64,
    p: Point3,
    guess: Option<Point2>,
) -> Result<Option<Side>> {
    let domain = s.natural_uv_domain_with_nurb(k)?;
    let drop = s.drop_point::<NoObject>(
        k,
        p,
        &domain,
        &DropPointOptions {
            guess_uv: guess,
            ..DropPointOptions::default()
        },
    )?;
    if !drop.success {
        return Ok(None);
    }
    let uv = drop.result_uv;
    let foot = s.evaluate_point(k, uv)?;
    let n = qbrep::evaluate_surface_normal(k, Some(s), uv)?;
    let len = n.length();
    if !(len > 0.0 && len.is_finite() && finite(foot)) {
        return Ok(None);
    }
    Ok(Some(Side {
        foot,
        normal: n * (sign / len),
        uv,
    }))
}

/// Which side of a face a point lies on ([`point_side`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceSide {
    /// Where the face's normal points (in the sense of its upward face use).
    Front,
    /// The other way.
    Back,
    /// Within the tolerance of the face's surface.
    On,
}

/// Which side of face `f` the point `p` lies on: `p` dropped on the face's surface (its whole
/// natural domain, untrimmed), and the offset from the foot read along the unit normal there in
/// the sense of the face's upward use (the side the face's normal points to, as a sheet's
/// shell uses it): [`FaceSide::Front`] past `tol` that way, [`FaceSide::Back`] past it the other,
/// [`FaceSide::On`] within it. `None` where the drop fails or the normal there is zero.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a point not finite, a tolerance not finite or negative, a
/// face without a surface or without a face use; [`SolidError::Unsupported`] for a face use
/// whose orientation is unknown; those of the drop and the evaluations.
pub fn point_side(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
    tol: f64,
) -> Result<Option<FaceSide>> {
    if !tol.is_finite() || tol < 0.0 || !finite(p) {
        return Err(SolidError::invalid_input(
            OP,
            "a point or tolerance that is not finite",
        ));
    }
    let fu = crate::topology::face::p2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a face use"))?;
    let sign = sense(b, fu, f)?;
    let s = surface_of(b, f)?;
    let Some(one) = side(k, s, sign, p, None)? else {
        return Ok(None);
    };
    let along = (p - one.foot).dot(one.normal);
    Ok(Some(if along > tol {
        FaceSide::Front
    } else if along < -tol {
        FaceSide::Back
    } else {
        FaceSide::On
    }))
}

/// The principal curvatures of a face at a point ([`principal_curvatures`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Principal {
    /// The foot of the point on the face's surface.
    pub point: Point3,
    /// The unit normal there, in the sense of the face's upward use.
    pub normal: Vec3,
    /// The larger principal curvature, 1/mm, positive where the surface bends away from
    /// `normal` (convex seen from where the normal points: a sphere's outside reads `1 / r`).
    pub k1: f64,
    /// The smaller principal curvature.
    pub k2: f64,
    /// Gaussian curvature, 1/mm²: `k1 * k2`, independent of the face's orientation.
    pub gaussian: f64,
    /// Mean curvature, 1/mm: `(k1 + k2) / 2`, convex positive against `normal`.
    pub mean: f64,
    /// The unit tangent direction of `k1`.
    pub d1: Vec3,
    /// The unit tangent direction of `k2`.
    pub d2: Vec3,
}

/// The principal curvatures of face `f` where `p` drops on its surface (its natural domain,
/// untrimmed): the surface's own (`EvaluateGeometric`, positive where it bends towards its
/// natural normal `Su x Sv`), read against the face's upward use's normal and signed convex
/// positive (each negated and the two exchanged where the use runs with the natural normal), so
/// `k1 >= k2` and a sphere's outside reads `1 / r` twice. `None` where the drop fails, the
/// normal is zero, the kernel marks the point singular (a pole), or the surface's forms
/// degenerate there. Gaussian curvature is independent of the face's orientation; mean
/// curvature has the same convex-positive sign convention as the principal curvatures.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a point not finite, a face without a surface or without a
/// face use; [`SolidError::Unsupported`] for a face use whose orientation is unknown; those of
/// the drop; an unported evaluation or a cancellation.
pub fn principal_curvatures(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    p: Point3,
) -> Result<Option<Principal>> {
    if !finite(p) {
        return Err(SolidError::invalid_input(OP, "a point that is not finite"));
    }
    let fu = crate::topology::face::p2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a face use"))?;
    principal_curvatures_on_use(k, b, f, fu, p)
}

/// [`principal_curvatures`] read against face use `fu` of `f` instead of the upward one:
/// convex positive against that use's normal (a solid's outer use: positive round the
/// material).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a point not finite, a face without a surface or a use of
/// another face; the rest as [`principal_curvatures`].
pub fn principal_curvatures_on_use(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    fu: FaceuseId,
    p: Point3,
) -> Result<Option<Principal>> {
    if !finite(p) {
        return Err(SolidError::invalid_input(OP, "a point that is not finite"));
    }
    let sign = sense(b, fu, f)?;
    let s = surface_of(b, f)?;
    let Some(one) = side(k, s, sign, p, None)? else {
        return Ok(None);
    };
    if s.is_singularity(k, one.uv, EFF_ZERO, false)?.singular {
        return Ok(None);
    }
    let g = match s.evaluate_geometric(k, one.uv, Span::Left, Span::Left) {
        Ok(g) => g,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    // the kernel's bend towards the natural normal; convex positive against the use's normal
    let (k1, k2, d1, d2) = if sign > 0.0 {
        (
            -g.principle_curvature2,
            -g.principle_curvature1,
            g.principle_curvature_vector2,
            g.principle_curvature_vector1,
        )
    } else {
        (
            g.principle_curvature1,
            g.principle_curvature2,
            g.principle_curvature_vector1,
            g.principle_curvature_vector2,
        )
    };
    let gaussian = g.gaussian_curvature;
    let mean = -sign * g.normal_curvature;
    if !(k1.is_finite()
        && k2.is_finite()
        && gaussian.is_finite()
        && mean.is_finite()
        && finite(d1)
        && finite(d2))
    {
        return Ok(None);
    }
    Ok(Some(Principal {
        point: one.foot,
        normal: one.normal,
        k1,
        k2,
        gaussian,
        mean,
        d1,
        d2,
    }))
}

/// The continuity measure across edge `e` at its curve's parameter `t`, between the faces of
/// `faceuses` (face a's use, then face b's), each normal in its use's sense. `guess`: each
/// face's parameters to drop from (the last station's), or none. `None` where the station says
/// nothing: the curve has no tangent there, a drop fails, a normal is zero, the edge runs along
/// a normal, or a normal section is degenerate (a pole).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge without a curve, a face without a surface, a
/// faceuse of no face, or a `t` that is not finite; [`SolidError::Unsupported`] for a faceuse
/// whose orientation is unknown; those of the evaluations and the drops.
pub fn continuity_at(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    faceuses: [FaceuseId; 2],
    t: f64,
    guess: [Option<Point2>; 2],
) -> Result<Option<ContinuityAt>> {
    let [fa, fb] = faceuses;
    continuity_on(k, edge_curve(b, e)?, t, [(b, fa), (b, fb)], guess)
}

/// Edge `e`'s curve.
fn edge_curve(b: &Brep, e: EdgeId) -> Result<&Curve> {
    b.edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "edge without a curve"))
}

/// [`continuity_at`] at parameter `t` of `curve`, between two face uses each in its own B-rep
/// (`sides`: face a's, then face b's): the seam where two separate sheets meet along a curve
/// of one of them, measured as an edge between two faces of one body is.
///
/// # Errors
///
/// As [`continuity_at`], for each side in its own B-rep.
pub fn continuity_on(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    sides: [(&Brep, FaceuseId); 2],
    guess: [Option<Point2>; 2],
) -> Result<Option<ContinuityAt>> {
    continuity_on_surfaces(k, curve, t, resolve_sides(sides)?, guess)
}

/// Each face use's surface and sense (`+1` where the use runs with the surface's normal).
fn resolve_sides<'b>(sides: [(&'b Brep, FaceuseId); 2]) -> Result<[(&'b Surface, f64); 2]> {
    let one = |(b, fu): (&'b Brep, FaceuseId)| -> Result<(&'b Surface, f64)> {
        let f = b
            .faceuse(fu)?
            .face
            .ok_or_else(|| SolidError::invalid_input(OP, "a faceuse of no face"))?;
        Ok((surface_of(b, f)?, sense(b, fu, f)?))
    };
    let [a, b] = sides;
    Ok([one(a)?, one(b)?])
}

/// [`continuity_on`] between two surfaces, each with its normal's sense (`+1` or `-1`):
/// the measure itself, which [`continuity_on`] takes for the face uses' surfaces and senses.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `t` that is not finite; those of the evaluations and the
/// drops.
pub fn continuity_on_surfaces(
    k: &Kernel,
    curve: &Curve,
    t: f64,
    sides: [(&Surface, f64); 2],
    guess: [Option<Point2>; 2],
) -> Result<Option<ContinuityAt>> {
    let Some((point, tangent)) = station_on(k, curve, t)? else {
        return Ok(None);
    };
    measure_at(k, point, tangent, [point, point], sides, guess)
}

/// The point of `curve` at `t` and its unit tangent there; `None` where the curve has none or a
/// value is not finite.
fn station_on(k: &Kernel, curve: &Curve, t: f64) -> Result<Option<(Point3, Vec3)>> {
    if !t.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "an edge parameter that is not finite",
        ));
    }
    let d = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&d1)) = (d.first(), d.get(1)) else {
        return Err(SolidError::query(OP, QueryFailure::Defect { why: "the curve evaluation, asked for the first derivative, returned fewer, though an evaluation that succeeds returns every order it is asked for" }));
    };
    let speed = d1.length();
    if !(speed > 0.0 && speed.is_finite() && finite(point)) {
        return Ok(None);
    }
    Ok(Some((point, d1 * (1.0 / speed))))
}

/// The measure at the station `point` of a seam running along `tangent`, each surface reached by
/// dropping its own point of `from` on it (the station itself on both, for one edge); `None` as
/// [`continuity_at`].
fn measure_at(
    k: &Kernel,
    point: Point3,
    tangent: Vec3,
    from: [Point3; 2],
    sides: [(&Surface, f64); 2],
    guess: [Option<Point2>; 2],
) -> Result<Option<ContinuityAt>> {
    // one face at the station, with its normal section across the edge; `None` as below
    let one_side =
        |(s, sign): (&Surface, f64), p: Point3, g: Option<Point2>| -> Result<Option<_>> {
            let Some(one) = side(k, s, sign, p, g)? else {
                return Ok(None);
            };
            // across the edge, in the face's tangent plane
            let across = one.normal.cross(tangent);
            let len = across.length();
            if !(len > 0.0 && len.is_finite()) {
                return Ok(None);
            }
            let d = partials(k, s, one.uv)?;
            let Some(jet) = normal_section(&d, one.normal, across * (1.0 / len)) else {
                return Ok(None);
            };
            Ok(Some((one, jet.values())))
        };
    let ([s0, s1], [p0, p1], [g0, g1]) = (sides, from, guess);
    let Some((a, ja)) = one_side(s0, p0, g0)? else {
        return Ok(None);
    };
    let Some((bb, jb)) = one_side(s1, p1, g1)? else {
        return Ok(None);
    };
    let opposed = a.normal.dot(bb.normal) < 0.0;
    let mut jumps = [0.0_f64; 3];
    for (kk, ((j, x), y)) in jumps.iter_mut().zip(ja).zip(jb).enumerate() {
        let flip = if opposed && kk % 2 == 0 { -1.0 } else { 1.0 };
        *j = (x - flip * y).abs();
    }
    // clamp: constant bounds, the lower below the upper (cannot panic)
    let normal_angle = det::acos(a.normal.dot(bb.normal).clamp(-1.0, 1.0));
    Ok(Some(ContinuityAt {
        point,
        feet: [a.foot, bb.foot],
        uv: [a.uv, bb.uv],
        gap: a.foot.distance(bb.foot),
        normal_angle,
        curvatures: [ja[0], jb[0]],
        jumps,
    }))
}

/// The curvature vector `κ N` of edge `e`'s curve at its parameter `t`: [`curvature_of`] its
/// curve. `None` where the curve has no tangent there or a value is not finite.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge without a curve or a `t` that is not finite; those
/// of the evaluation.
pub fn curve_curvature(k: &Kernel, b: &Brep, e: EdgeId, t: f64) -> Result<Option<CurvatureAt>> {
    let curve = b
        .edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "edge without a curve"))?;
    curvature_of(k, curve, t)
}

/// The curvature vector `κ N` of `curve` at its parameter `t`, from the curve's first two
/// derivatives: `(C' × C'') × C' / |C'|⁴` (zero where the curve is straight). `None` where the
/// curve has no tangent there or a value is not finite.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `t` that is not finite; those of the evaluation.
pub fn curvature_of(k: &Kernel, curve: &Curve, t: f64) -> Result<Option<CurvatureAt>> {
    if !t.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "a curve parameter that is not finite",
        ));
    }
    let d = curve.evaluate(k, t, 2, true, false)?;
    let (Some(&point), Some(&d1), Some(&d2)) = (d.first(), d.get(1), d.get(2)) else {
        return Err(SolidError::query(OP, QueryFailure::Defect { why: "the curve evaluation, asked for the second derivative, returned fewer, though an evaluation that succeeds returns every order it is asked for" }));
    };
    let s2 = d1.dot(d1);
    if !(s2 > 0.0) {
        return Ok(None);
    }
    let curvature = d1.cross(d2).cross(d1) * (1.0 / (s2 * s2));
    Ok((finite(point) && finite(curvature)).then_some(CurvatureAt { point, curvature }))
}

/// Face `f`'s surface's normal curvature along its `u` parameter line (`along_u`) or its `v`
/// line through `uv`, times its unit normal: `(n · S_tt / |S_t|²) n`, `n` the unit normal of
/// `S_u × S_v` (the surface's own sense). `None` at a pole (no tangent along the line, or no
/// normal) or where a value is not finite.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without a surface; those of the evaluation.
pub fn iso_curvature(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv: Point2,
    along_u: bool,
) -> Result<Option<CurvatureAt>> {
    let s = surface_of(b, f)?;
    let flags = EvaluateFlags {
        non_zero_tangents: false,
        ..EvaluateFlags::default()
    };
    let d = s.evaluate(k, uv, 2, 2, flags)?;
    let at = |i: usize, j: usize| {
        d.get(i).and_then(|r| r.get(j)).copied().ok_or_else(|| {
            SolidError::query(OP, QueryFailure::Defect { why: "the surface evaluation, asked for the partials to the second order, returned fewer, though an evaluation that succeeds returns every order it is asked for" })
        })
    };
    let (point, su, sv) = (at(0, 0)?, at(1, 0)?, at(0, 1)?);
    let (along, bend) = if along_u {
        (su, at(2, 0)?)
    } else {
        (sv, at(0, 2)?)
    };
    let speed2 = along.dot(along);
    let n = su.cross(sv);
    let len = n.length();
    if !(speed2 > 0.0 && len > 0.0) {
        return Ok(None);
    }
    let n = n * (1.0 / len);
    let curvature = n * (n.dot(bend) / speed2);
    Ok((finite(point) && finite(curvature)).then_some(CurvatureAt { point, curvature }))
}

/// One station of [`continuity_along`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContinuityStation {
    /// How far along the edge's parameter: 0 at its start, 1 at its end.
    pub edge_fraction: f64,
    /// The measure there.
    pub measure: ContinuityAt,
    /// [`ContinuityAt::normal_angle`] in degrees, for display.
    pub normal_angle_deg: f64,
}

/// The fractions of `n` stations over a parameter interval, both ends included; a closed
/// curve's end is its start, taken once.
fn fractions(n: usize, closed: bool) -> impl Iterator<Item = f64> {
    let steps = if closed {
        n
    } else {
        n.saturating_sub(1).max(1)
    };
    (0..n).map(move |i| i as f64 / steps as f64)
}

/// [`continuity_at`] at `stations` even steps of edge `e`'s interval, its ends included, each
/// station's drops starting from the last one's feet. Stations that say nothing are left out.
///
/// # Errors
///
/// Those of [`continuity_at`].
pub fn continuity_along(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    faceuses: [FaceuseId; 2],
    stations: usize,
) -> Result<Vec<ContinuityStation>> {
    let [fa, fb] = faceuses;
    let interval = b.edge(e)?.interval;
    continuity_over(
        k,
        edge_curve(b, e)?,
        interval,
        [0.0, 1.0],
        [(b, fa), (b, fb)],
        stations,
    )
}

/// [`continuity_on`] at `stations` even steps over the part `part` of `interval` (fractions of
/// it, `[start, end]`; `[0, 1]` is the whole), its ends included, each station's drops
/// starting from the last one's feet; each station's [`ContinuityStation::edge_fraction`] is
/// its fraction of `interval`. The seam of two separate sheets over the part of one's edge
/// where the other's runs with it ([`Curve::proved_overlap`]). Stations that say nothing are
/// left out.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a part not finite; those of [`continuity_on`].
pub fn continuity_over(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    part: [f64; 2],
    sides: [(&Brep, FaceuseId); 2],
    stations: usize,
) -> Result<Vec<ContinuityStation>> {
    continuity_over_surfaces(k, curve, interval, part, resolve_sides(sides)?, stations)
}

/// [`continuity_over`] between two surfaces, each with its normal's sense
/// ([`continuity_on_surfaces`]).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a part not finite; those of [`continuity_on_surfaces`].
pub fn continuity_over_surfaces(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    part: [f64; 2],
    sides: [(&Surface, f64); 2],
    stations: usize,
) -> Result<Vec<ContinuityStation>> {
    let [f0, f1] = part;
    if !(f0.is_finite() && f1.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "a part of an edge that is not finite",
        ));
    }
    let mut out = Vec::new();
    let mut guess: [Option<Point2>; 2] = [None, None];
    for step in fractions(stations, false) {
        // the whole interval's fractions exactly as they are: `0 + 1 * step` is `step`
        let f = f0 + (f1 - f0) * step;
        let Some(m) = continuity_on_surfaces(k, curve, interval.evaluate(f), sides, guess)? else {
            continue;
        };
        guess = [Some(m.uv[0]), Some(m.uv[1])];
        out.push(ContinuityStation {
            edge_fraction: f,
            measure: m,
            normal_angle_deg: m.normal_angle.to_degrees(),
        });
    }
    Ok(out)
}

/// The measure along the run where the edges of two separate sheets lie together
/// ([`Curve::proved_overlap`]'s `run`): `stations` even steps of the first edge's parameter over its
/// part of the run, its ends included, each face reached from its own edge (`edges`: each edge's
/// curve and interval; `sides`: each edge's face use). The first face is reached from the
/// station, the second from the station's foot on the second edge over its part of the run, so
/// the gap is the distance between the two sheets' edges and not between their surfaces, which
/// go on past them. Each station's [`ContinuityStation::edge_fraction`] is its fraction of the
/// first edge's interval, its point the first edge's. Stations that say nothing, or that have no
/// foot on the second edge, are left out.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a run not finite; those of [`continuity_on`] and of the drop
/// on the second edge.
pub fn continuity_between(
    k: &Kernel,
    edges: [(&Curve, Extent1d); 2],
    run: &Run,
    sides: [(&Brep, FaceuseId); 2],
    stations: usize,
) -> Result<Vec<ContinuityStation>> {
    let [(first, interval), (second, _)] = edges;
    let ([[f0, f1], _], [_, theirs]) = (run.fractions, run.intervals);
    if ![f0, f1, theirs.min(), theirs.max()]
        .iter()
        .all(|x| x.is_finite())
    {
        return Err(SolidError::invalid_input(OP, "a run that is not finite"));
    }
    let surfaces = resolve_sides(sides)?;
    let mut out = Vec::new();
    let mut guess: [Option<Point2>; 2] = [None, None];
    for step in fractions(stations, false) {
        let f = f0 + (f1 - f0) * step;
        let Some((point, tangent)) = station_on(k, first, interval.evaluate(f))? else {
            continue;
        };
        let Some((s, _)) = foot_on(k, second, &theirs, point)? else {
            continue;
        };
        let across = second.evaluate_point(k, s)?;
        if !finite(across) {
            continue;
        }
        let Some(m) = measure_at(k, point, tangent, [point, across], surfaces, guess)? else {
            continue;
        };
        guess = [Some(m.uv[0]), Some(m.uv[1])];
        out.push(ContinuityStation {
            edge_fraction: f,
            measure: m,
            normal_angle_deg: m.normal_angle.to_degrees(),
        });
    }
    Ok(out)
}

/// How far each of two `edges` (its curve and interval) still lies beside the other past the ends
/// of their `run` ([`Curve::proved_overlap`] within `radius`): for the first edge, then for the
/// second, the arc length ([`Curve::length`] at `accuracy`) past the low and past the high end of
/// its part of the run that is within `radius` of the other edge's end there and not past it,
/// followed along the edge's curve (module docs, "Beside the end of a run"): that length or less,
/// never more. 0 where the edges run parallel, lean towards each other or have no tangent.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a run or a radius not finite; those of the evaluations and of
/// the length; a cancellation.
pub fn beside_run_ends(
    k: &Kernel,
    edges: [(&Curve, Extent1d); 2],
    run: &Run,
    radius: f64,
    accuracy: f64,
) -> Result<[[f64; 2]; 2]> {
    if !radius.is_finite() {
        return Err(SolidError::invalid_input(OP, "a radius that is not finite"));
    }
    let ([(first, whole), (second, other_whole)], [mine, theirs]) = (edges, run.intervals);
    let end = |part: &Extent1d, high: bool| if high { part.max() } else { part.min() };
    // at the low or the high end of the first edge's part: the first edge's length, the second's
    let at = |high: bool| -> Result<[f64; 2]> {
        let other_high = high == run.same_sense;
        let (t, s) = (end(&mine, high), end(&theirs, other_high));
        let (Some((p, u)), Some((q, w))) = (station_on(k, first, t)?, station_on(k, second, s)?)
        else {
            return Ok([0.0; 2]);
        };
        // each tangent turned to run out of the run
        let out = |t: Vec3, high: bool| if high { t } else { t * -1.0 };
        let (u, w) = (out(u, high), out(w, other_high));
        // what each edge has past the run's end, to its own end that way
        let past = [t, end(&whole, high)];
        let other_past = [s, end(&other_whole, other_high)];
        Ok([
            beside_end(k, (first, past), (p, u), (q, w), radius, accuracy)?,
            beside_end(k, (second, other_past), (q, w), (p, u), radius, accuracy)?,
        ])
    };
    let ([a_low, b_low], [a_high, b_high]) = (at(false)?, at(true)?);
    let second = if run.same_sense {
        [b_low, b_high]
    } else {
        [b_high, b_low]
    };
    Ok([[a_low, a_high], second])
}

/// Whether a piece of an edge `length` long lies beside the edges that run along it at either end
/// but for `tolerance`: less how much of it does from each of its ends on ([`beside_run_ends`]).
pub fn lies_beside(length: f64, beside: [f64; 2], tolerance: f64) -> bool {
    let [before, after] = beside;
    length - (before + after) <= tolerance
}

/// The length of `curve` from the first parameter of `past` on towards the second, starting at `q`
/// along the unit vector `along`, that stays within `radius` of `p` and before the plane through
/// `p` square to the unit vector `ends`, or less ([`Curve::proved_beside`]); 0 where it starts past
/// the plane or farther off than the radius, or does not run towards the plane.
fn beside_end(
    k: &Kernel,
    (curve, past): (&Curve, [f64; 2]),
    (q, along): (Point3, Vec3),
    (p, ends): (Point3, Vec3),
    radius: f64,
    accuracy: f64,
) -> Result<f64> {
    if !((p - q).dot(ends) > 0.0 && along.dot(ends) > 0.0) {
        return Ok(0.0);
    }
    let [from, _] = past;
    let to = curve.proved_beside(k, past, (p, ends), radius)?;
    let proved = Extent1d::from_min_max(from.min(to), from.max(to));
    if !(proved.max() > proved.min()) {
        return Ok(0.0);
    }
    curve.length(k, &proved, accuracy)
}

/// A part of an edge's curve ([`edge_part`]).
#[derive(Clone, Debug, PartialEq)]
pub struct EdgePart {
    /// Its arc length.
    pub length: f64,
    /// Points of the curve at even steps over it, its ends included.
    pub points: Vec<Point3>,
}

/// The part `part` of `curve` over `interval` (fractions of it, `[start, end]`): its arc length
/// ([`Curve::length`] at `accuracy`) and its points at `stations` even steps, the ends included.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a part or a length not finite; those of the evaluations.
pub fn edge_part(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    part: [f64; 2],
    stations: usize,
    accuracy: f64,
) -> Result<EdgePart> {
    let [f0, f1] = part;
    if !(f0.is_finite() && f1.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "a part of an edge that is not finite",
        ));
    }
    let whole = Extent1d::from_min_max(interval.evaluate(f0), interval.evaluate(f1));
    let length = curve.length(k, &whole, accuracy)?;
    if !length.is_finite() {
        return Err(SolidError::invalid_input(OP, "an edge of no finite length"));
    }
    let points = fractions(stations, false)
        .map(|step| curve.evaluate_point(k, interval.evaluate(f0 + (f1 - f0) * step)))
        .collect::<Result<_>>()?;
    Ok(EdgePart { length, points })
}

/// How far a curve is from one surface, at `stations` even steps over the part `part` of
/// `interval` as [`continuity_over_surfaces`] steps (fractions of it, its ends included, each
/// station's drop starting from the last one's foot): each station's point of the curve dropped on
/// the surface, and its distance to the foot. The G0 seam of a sheet's side that runs along a
/// curve with no face beside it (a T-spline side attached to sketch curves). Stations whose drop
/// fails or whose normal there is zero are left out.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a part not finite; those of the curve's evaluation and the
/// drop.
pub fn gap_over_surface(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    part: [f64; 2],
    surface: &Surface,
    stations: usize,
) -> Result<Vec<f64>> {
    let [f0, f1] = part;
    if !(f0.is_finite() && f1.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "a part of a curve that is not finite",
        ));
    }
    let mut out = Vec::new();
    let mut guess: Option<Point2> = None;
    for step in fractions(stations, false) {
        let f = f0 + (f1 - f0) * step;
        let d = curve.evaluate(k, interval.evaluate(f), 0, true, false)?;
        let Some(&point) = d.first() else {
            continue;
        };
        if !finite(point) {
            continue;
        }
        let Some(one) = side(k, surface, 1.0, point, guess)? else {
            continue;
        };
        guess = Some(one.uv);
        out.push(point.distance(one.foot));
    }
    Ok(out)
}

/// The seam of the B-spline surface `surface` closed in `closes` (its boundary rows at both ends
/// of that parameter one curve: a clamped closed net, as a closed face's record holds it),
/// measured as [`continuity_over_surfaces`] measures an edge at `stations` even steps of the
/// seam's parameter, its ends included: between the surface's two halves split across the middle
/// of `closes` ([`split`]), each in the surface's own sense, along the first half's boundary row
/// at the start of `closes`. A rational surface is split and measured as it is (its weights
/// carried by the split, the seam row a rational curve). Each half meets the seam on one side
/// only, so the drop of a seam
/// point lands on that side: the first half at its start, the second at its end.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for [`Direction::UV`], knots that do not fit the net, or a
/// domain of no length; those of the split and of
/// [`continuity_over_surfaces`].
pub fn closed_seam_along(
    k: &Kernel,
    surface: &NurbSurface,
    closes: Direction,
    stations: usize,
) -> Result<Vec<ContinuityStation>> {
    let (closing, running, degree) = match closes {
        Direction::U => (surface.u_knots(), surface.v_knots(), surface.q()),
        Direction::V => (surface.v_knots(), surface.u_knots(), surface.p()),
        Direction::UV => {
            return Err(SolidError::invalid_input(
                OP,
                "a seam along both parameters",
            ))
        }
    };
    let (Some(&a), Some(&b)) = (closing.first(), closing.last()) else {
        return Err(SolidError::invalid_input(OP, "a closed seam of no knots"));
    };
    let (Some(&c), Some(&d)) = (running.first(), running.last()) else {
        return Err(SolidError::invalid_input(OP, "a closed seam of no knots"));
    };
    if !(a < b && c < d) {
        return Err(SolidError::invalid_input(
            OP,
            "a closed seam on a domain of no length",
        ));
    }
    let (first, second) = split(surface, a + (b - a) * 0.5, closes)?;
    // the seam: the first half's boundary row at the start of `closes`
    let row: Vec<CPoint> = match closes {
        Direction::U => first.row(0)?.to_vec(),
        _ => (0..=first.n())
            .map(|i| first.cpt(i, 0))
            .collect::<Result<_>>()?,
    };
    let seam = NurbCurve::new(row, degree, running.to_vec())?;
    let curve = Curve::from(BSplineCurve::from_gw_nurb(3, &seam));
    let halves = [
        Surface::from(BSplineSurface::from_gw_nurb(&first)),
        Surface::from(BSplineSurface::from_gw_nurb(&second)),
    ];
    let [h0, h1] = &halves;
    continuity_over_surfaces(
        k,
        &curve,
        Extent1d::from_min_max(c, d),
        [0.0, 1.0],
        [(h0, 1.0), (h1, 1.0)],
        stations,
    )
}

/// The parts of a seam that [`seam_normal_angle`] reads (fractions of its interval), each
/// with its stations: 257 even stations over the whole, and 129 over each end's 1/32, where a
/// corner patch's kink sits.
pub const SEAM_PARTS: [([f64; 2], usize); 3] = [
    ([0.0, 1.0], 257),
    ([0.0, 1.0 / 32.0], 129),
    ([31.0 / 32.0, 1.0], 129),
];

/// The fewest stations that must say something for [`seam_normal_angle`] to read a seam: as
/// many as the whole part has.
pub const SEAM_MIN_STATIONS: usize = 257;

/// The rounding of the dot product of two unit normals that [`seam_normal_angle`]'s `acos`
/// takes: `δ = 8u` (the product `γ_3`, each normal's length within `2u` of 1, twice).
pub const SEAM_DOT_ROUNDING: f64 = 8.0 * (f64::EPSILON / 2.0);

/// The rounding of a [`seam_normal_angle`] reading `theta`: a bound on `|acos(c + d) - acos(c)|`
/// for `|d| <= δ` ([`SEAM_DOT_ROUNDING`]). It is at most `acos(1 - δ)` everywhere (worst at
/// `c = 1`), and `acos(1 - δ) = sqrt(2 δ) (1 + δ / 12 + 3 δ^2 / 160 + ...) <= sqrt(2 δ) (1 + δ)`,
/// the floor. Where `theta >= 2` floors the exact angle is within a floor `<= theta / 2` of the
/// reading, so the derivative `1 / sin` of `acos` between them is at most
/// `1 / sin(theta / 2) <= pi / theta`, and the rounding at most `pi δ / theta`: `4.1e-12` at
/// `6.8e-4` radians, against `4.22e-8` at 0. The reading `min(θ, π - θ)` has the same bound.
#[must_use]
pub fn seam_angle_rounding(theta: f64) -> f64 {
    let floor = (2.0 * SEAM_DOT_ROUNDING).sqrt() * (1.0 + SEAM_DOT_ROUNDING);
    if theta >= 2.0 * floor {
        std::f64::consts::PI * SEAM_DOT_ROUNDING / theta
    } else {
        floor
    }
}

/// Whether seam reading `angle` is farther from tangent than reading `bar` by more than the
/// two readings' rounding ([`seam_angle_rounding`], at each). A NaN is farther.
#[must_use]
pub fn seam_angle_farther(angle: f64, bar: f64) -> bool {
    !(angle <= bar + seam_angle_rounding(angle) + seam_angle_rounding(bar))
}

/// The largest angle between the normals of two surfaces along `curve` over `interval`,
/// either way round (`min(θ, π - θ)`, so the senses fold out): [`continuity_over_surfaces`]
/// over each of [`SEAM_PARTS`] with its stations. `None` where fewer than
/// [`SEAM_MIN_STATIONS`] stations say something or an angle is not finite.
///
/// # Errors
///
/// Those of [`continuity_over_surfaces`].
pub fn seam_normal_angle(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    sides: [(&Surface, f64); 2],
) -> Result<Option<f64>> {
    let mut worst = 0.0_f64;
    let mut stations = 0_usize;
    for (part, n) in SEAM_PARTS {
        for station in continuity_over_surfaces(k, curve, interval, part, sides, n)? {
            let t = station.measure.normal_angle;
            if !t.is_finite() {
                return Ok(None);
            }
            worst = worst.max(t.min(std::f64::consts::PI - t));
            stations += 1;
        }
    }
    Ok((stations >= SEAM_MIN_STATIONS).then_some(worst))
}

/// Whether [`seam_normal_angle`] reads at most `limit`: the same stations in the same order,
/// from the same guesses, given up at the first station whose angle is past `limit`. That
/// station's angle is a lower bound of the reading, or the reading is `None` (a later angle
/// not finite, too few stations), so either way the answer is no, and the stations after it
/// need not be read. `Some(reading)` (as [`seam_normal_angle`]'s) where it is at most `limit`;
/// `None` where it is not, or reads nothing.
///
/// # Errors
///
/// Those of [`continuity_on_surfaces`] at the stations read.
pub fn seam_normal_angle_within(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    sides: [(&Surface, f64); 2],
    limit: f64,
) -> Result<Option<f64>> {
    let mut worst = 0.0_f64;
    let mut stations = 0_usize;
    for ([f0, f1], n) in SEAM_PARTS {
        // continuity_over_surfaces, a station at a time
        let mut guess: [Option<Point2>; 2] = [None, None];
        for step in fractions(n, false) {
            let f = f0 + (f1 - f0) * step;
            let Some(m) = continuity_on_surfaces(k, curve, interval.evaluate(f), sides, guess)?
            else {
                continue;
            };
            guess = [Some(m.uv[0]), Some(m.uv[1])];
            let t = m.normal_angle;
            if !t.is_finite() {
                return Ok(None);
            }
            let t = t.min(std::f64::consts::PI - t);
            if !(t <= limit) {
                return Ok(None);
            }
            worst = worst.max(t);
            stations += 1;
        }
    }
    Ok((stations >= SEAM_MIN_STATIONS && worst <= limit).then_some(worst))
}

/// [`seam_normal_angle`] of edge `e` of `b` between its two faces (each in the sense of its
/// first face use), along the edge's curve over its interval.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge that is not a seam of two faces, an edge without
/// a curve, a face without a surface or a face use; those of [`seam_normal_angle`].
pub fn edge_seam_normal_angle(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<f64>> {
    let mut fs = crate::topology::edge::faces(b, e, None)?;
    fs.sort();
    fs.dedup();
    let &[fa, fb] = fs.as_slice() else {
        return Err(SolidError::invalid_input(
            OP,
            "an edge that is not a seam of two faces",
        ));
    };
    let use_of = |f: FaceId| -> Result<FaceuseId> {
        crate::topology::face::p2::faceuses(b, f)?
            .0
            .ok_or_else(|| SolidError::invalid_input(OP, "a face without a face use"))
    };
    let sides = resolve_sides([(b, use_of(fa)?), (b, use_of(fb)?)])?;
    let interval = b.edge(e)?.interval;
    seam_normal_angle(k, edge_curve(b, e)?, interval, sides)
}

/// The comb of edge `e`: [`curve_curvature`] at `teeth` even steps of its interval, the ends
/// included (a closed edge's end is its start, once). Stations with no tangent are left out.
///
/// # Errors
///
/// Those of [`curve_curvature`] and the topology lookups.
pub fn edge_comb(k: &Kernel, b: &Brep, e: EdgeId, teeth: usize) -> Result<Vec<CurvatureAt>> {
    let edge = b.edge(e)?;
    let curve = edge
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "edge without a curve"))?;
    let (v0, v1) = crate::topology::edge::start_end_vertices(b, e)?;
    let closed = v0.is_some() && v0 == v1;
    curve_comb(k, curve, edge.interval, teeth, closed)
}

/// The comb of `curve` over `interval` of its parameter: [`curvature_of`] at `teeth` even
/// steps, the ends included (a `closed` curve's end is its start, once). Stations with no
/// tangent are left out.
///
/// # Errors
///
/// Those of [`curvature_of`].
pub fn curve_comb(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    teeth: usize,
    closed: bool,
) -> Result<Vec<CurvatureAt>> {
    let mut out = Vec::new();
    for f in fractions(teeth, closed) {
        if let Some(c) = curvature_of(k, curve, interval.evaluate(f))? {
            out.push(c);
        }
    }
    Ok(out)
}

/// The comb along face `f`'s surface's `u` line (`along_u`) at `v = fixed`, or its `v` line
/// at `u = fixed`, over `span` of the running parameter: [`iso_curvature`] at `teeth` even
/// steps, the ends included. Stations at a pole are left out.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a parameter that is not finite; those of
/// [`iso_curvature`].
pub fn iso_comb(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    along_u: bool,
    fixed: f64,
    span: [f64; 2],
    teeth: usize,
) -> Result<Vec<CurvatureAt>> {
    let [s0, s1] = span;
    if !(fixed.is_finite() && s0.is_finite() && s1.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "a parameter that is not finite",
        ));
    }
    let mut out = Vec::new();
    for frac in fractions(teeth, false) {
        let s = s0 + (s1 - s0) * frac;
        let uv = if along_u {
            Point2::new(s, fixed)
        } else {
            Point2::new(fixed, s)
        };
        if let Some(c) = iso_curvature(k, b, f, uv, along_u)? {
            out.push(c);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::KernelOptions;
    use crate::primitive::api_primitives::create_plane;
    use crate::primitive::api_primitives::{create_cylinder, create_sphere};
    use crate::topology::face::p1::turn_over;

    /// The line from (0, 0, 0) to (0, 0, 8) and one leaning from it, (0, 0.1, 0) to (0, 0.4, 8),
    /// end side by side: the first's end has its foot 0.12 / sqrt(64.09) short of the leaning
    /// line's, which is level with it. That length lies beside the first's end; nothing else does,
    /// and drawn the other way it is at the leaning line's low end.
    #[test]
    fn a_leaning_line_lies_beside_the_end_of_the_other_past_its_foot() {
        use crate::curve::line::Line;
        use crate::curve::proximity::Overlap;

        let k = Kernel::new(&KernelOptions::default());
        let line = |a: [f64; 3], b: [f64; 3]| {
            Curve::from(Line::from_points(
                Point3::from_array(a),
                Point3::from_array(b),
                3,
            ))
        };
        let upright = line([0.0; 3], [0.0, 0.0, 8.0]);
        let (low, high) = ([0.0, 0.1, 0.0], [0.0, 0.4, 8.0]);
        let past = 0.12 / 64.09_f64.sqrt();
        for (leaning, second) in [
            (line(low, high), [0.0, past]),
            (line(high, low), [past, 0.0]),
        ] {
            let (ours, theirs) = (upright.natural_interval(), leaning.natural_interval());
            let overlap = upright
                .proved_overlap(&k, &ours, &leaning, &theirs, 0.5)
                .unwrap();
            let Overlap::Proved(run) = overlap else {
                panic!("{overlap:?}");
            };
            let edges = [(&upright, ours), (&leaning, theirs)];
            let beside = beside_run_ends(&k, edges, &run, 0.5, 1e-9).unwrap();
            for (got, want) in beside
                .iter()
                .flatten()
                .zip([0.0, 0.0, second[0], second[1]])
            {
                assert!((got - want).abs() <= 1e-9, "{beside:?} against {second:?}");
            }
            assert!(beside_run_ends(&k, edges, &run, f64::NAN, 1e-9).is_err());
        }
    }

    /// Beside the line from (0, 0.49) up to `p` = (0, 1), arcs through `q`, their foot of `p`, whose
    /// tangent there leans from the line by `atan(1 / 2)`: `p - q` runs along (-2, 1), and the arcs'
    /// centres lie on that line. What lies beside `p` is measured on the arc, not on its tangent at
    /// `q` (solidcraft#40234), and is never more than that:
    /// - of radius 3.2 about a centre to the left, up to y = 1.002: it turns up, towards the plane
    ///   y = 1, and is `3.2 (atan(1 / 2) - asin((c_y - 1) / 3.2))` = 0.2200 long to there, where the
    ///   tangent is `0.2 sqrt(5) / 2` = 0.2236;
    /// - of radius 1 about one to the right: it turns away, and is
    ///   `asin(1 - c_y) - atan(1 / 2)` = 0.1764 long to y = 1, where the tangent is 0.1677;
    /// - of radius 3.2 about one to the right: it leaves the half millimetre about `p` before it
    ///   gets to y = 1, at the angle `acos((d^2 + 3.2^2 - 0.5^2) / (2 * 3.2 d))` from `q` about its
    ///   centre, `d = 3.2 + |p - q|` from `p` (the law of cosines): 0.2095.
    #[test]
    fn what_lies_beside_an_end_is_measured_on_a_curved_edge() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::curve::line::Line;
        use crate::curve::proximity::Overlap;
        use crate::math::det::{acos, asin, atan};
        type Length<'f> = &'f dyn Fn(Point3, f64, Point3) -> f64;

        let k = Kernel::new(&KernelOptions::default());
        let radius = 0.5;
        let p = Point3::new(0.0, 1.0, 0.0);
        let line = Curve::from(Line::from_points(Point3::new(0.0, 0.49, 0.0), p, 3));
        let lean = atan(0.5);
        let left = |_: Point3, r: f64, c: Point3| r * (lean - asin((c.y - 1.0) / r));
        let right = |_: Point3, r: f64, c: Point3| r * (asin((1.0 - c.y) / r) - lean);
        let leaves = |q: Point3, r: f64, _: Point3| {
            let d = r + (p - q).length();
            r * acos((d * d + r * r - radius * radius) / (2.0 * r * d))
        };
        let rows: [(&str, [f64; 2], f64, f64, Length<'_>); 3] = [
            ("towards", [0.4, 0.8], 3.2, -1.0, &left),
            ("away", [0.3, 0.85], 1.0, 1.0, &right),
            ("too far", [0.4, 0.8], 3.2, 1.0, &leaves),
        ];
        for (name, [x, y], r, side, length) in rows {
            let q = Point3::new(x, y, 0.0);
            let to_centre = side * r / 5.0_f64.sqrt();
            let c = q + Vec3::new(2.0, -1.0, 0.0) * to_centre;
            // the angles about the centre at y = 0.49 and at y = 1.002, counter-clockwise: upwards
            // on the right of a centre, downwards on its left
            let angle = |y: f64| {
                let a = asin((y - c.y) / r).to_degrees();
                if side < 0.0 {
                    a
                } else {
                    180.0 - a
                }
            };
            let (a, b) = (angle(0.49), angle(1.002));
            let turn = Extent1d::from_min_max(a.min(b), a.max(b));
            let opts = EllipseOptions::default();
            let arc = Ellipse::new_circle(&k, c, Vec3::X, Vec3::Y, turn, r, &opts).unwrap();
            let arc = Curve::from(arc);
            let (ours, theirs) = (line.natural_interval(), arc.natural_interval());
            let overlap = line
                .proved_overlap(&k, &ours, &arc, &theirs, radius)
                .unwrap();
            let Overlap::Proved(run) = overlap else {
                panic!("{name}: {overlap:?}");
            };
            assert_eq!(run.same_sense, side < 0.0, "{name}");
            let edges = [(&line, ours), (&arc, theirs)];
            let [on_line, on_arc] = beside_run_ends(&k, edges, &run, radius, 1e-9).unwrap();
            let [other, past] = if run.same_sense {
                on_arc
            } else {
                [on_arc[1], on_arc[0]]
            };
            let want = length(q, r, c);
            assert!(
                past <= want + 1e-12 && want - past <= 1e-9,
                "{name}: {past} against {want}"
            );
            // the line ends at `p` and both start at y = 0.49: nothing lies past the other three ends
            assert_eq!((on_line, other), ([0.0; 2], 0.0), "{name}");
        }
    }

    /// A point above a flat sheet and one below are on its two sides, one on it is on it; the
    /// sheet turned over ([`turn_over`]) swaps the two sides, the point on it still on it, and
    /// turned over again they are as they were.
    #[test]
    fn points_above_and_below_a_sheet_are_on_its_two_sides() {
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = create_plane(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0).unwrap();
        let f = b.face_list()[0];
        let at = |b: &Brep, z: f64| {
            point_side(&k, b, f, Point3::new(1.0, 1.0, z), 1e-9)
                .unwrap()
                .unwrap()
        };
        let (up, down) = (at(&b, 3.0), at(&b, -3.0));
        assert!(
            matches!(
                (up, down),
                (FaceSide::Front, FaceSide::Back) | (FaceSide::Back, FaceSide::Front)
            ),
            "{up:?} {down:?}"
        );
        assert_eq!(at(&b, 0.0), FaceSide::On);
        turn_over(&k, &mut b, f).unwrap();
        assert_eq!((at(&b, 3.0), at(&b, -3.0)), (down, up), "point_side swaps");
        assert_eq!(at(&b, 0.0), FaceSide::On);
        turn_over(&k, &mut b, f).unwrap();
        assert_eq!((at(&b, 3.0), at(&b, -3.0)), (up, down));
        assert!(point_side(&k, &b, f, Point3::new(f64::NAN, 0.0, 0.0), 1e-9).is_err());
    }

    /// The principal curvatures of `b` at `p`, from the face whose foot of `p` is nearest.
    fn principal_of(k: &Kernel, b: &Brep, p: Point3) -> Principal {
        b.face_list()
            .iter()
            .filter_map(|&f| principal_curvatures(k, b, f, p).unwrap())
            .min_by(|x, y| x.point.distance(p).total_cmp(&y.point.distance(p)))
            .unwrap()
    }

    /// A sphere of radius 4 seen from outside: both principal curvatures 1/4.
    #[test]
    fn a_sphere_bends_by_its_inverse_radius_both_ways() {
        let mut k = Kernel::new(&KernelOptions::default());
        let b = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 4.0).unwrap();
        let pr = principal_of(&k, &b, Point3::new(3.0, 4.0, 5.0));
        assert!(
            (pr.k1 - 0.25).abs() < 1e-9 && (pr.k2 - 0.25).abs() < 1e-9,
            "{pr:?}"
        );
        assert!((pr.point.length() - 4.0).abs() < 1e-9, "{pr:?}");
    }

    /// A cylinder of radius 3 from outside: 1/3 round it, 0 along it.
    #[test]
    fn a_cylinder_bends_round_and_not_along() {
        let mut k = Kernel::new(&KernelOptions::default());
        let b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 3.0, 10.0).unwrap();
        let pr = principal_of(&k, &b, Point3::new(5.0, 0.0, 5.0));
        assert!((pr.k1 - 1.0 / 3.0).abs() < 1e-9, "{pr:?}");
        assert!(pr.k2.abs() < 1e-9, "{pr:?}");
        // the curved direction runs round the axis, square to it
        assert!(pr.d1.z.abs() < 1e-9, "{pr:?}");
    }

    /// The saddle `z = x y` (a bilinear patch over [-1, 1]^2) at its middle: one curvature up,
    /// one down, 1 each.
    #[test]
    fn a_saddle_bends_both_ways() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::sheet::face_on;
        let mut k = Kernel::new(&KernelOptions::default());
        let patch = BSplineSurface::create_bilinear_surface(
            Point3::new(-1.0, -1.0, 1.0),
            Point3::new(1.0, -1.0, -1.0),
            Point3::new(-1.0, 1.0, -1.0),
            Point3::new(1.0, 1.0, 1.0),
        )
        .unwrap();
        let surface = Surface::from(patch);
        let bx = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let f = face_on(&mut k, &mut b, surface, &bx).unwrap();
        let pr = principal_curvatures(&k, &b, f, Point3::new(0.0, 0.0, 0.5))
            .unwrap()
            .unwrap();
        assert!(pr.k1 > 0.0 && pr.k2 < 0.0, "{pr:?}");
        assert!(
            (pr.k1 - 1.0).abs() < 1e-9 && (pr.k2 + 1.0).abs() < 1e-9,
            "{pr:?}"
        );
    }

    /// A clamped surface closed in u: the uniform periodic cubic tube on four points made
    /// clamped ([`crate::nurbs::iges::clamp_surface`]), C2 at its seam; and the square tube of
    /// degree 1, creased there.
    fn closed_tube(degree: usize) -> NurbSurface {
        let square = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let around = 4 + degree;
        let rows: Vec<Vec<CPoint>> = (0..around)
            .map(|i| {
                let [x, y] = square[i % 4];
                vec![
                    CPoint::new(x, y, 0.0, crate::nurbs::math::NOW),
                    CPoint::new(x, y, 2.0, crate::nurbs::math::NOW),
                ]
            })
            .collect();
        let knots: Vec<f64> = (0..=around + degree).map(|k| k as f64).collect();
        let mut s = NurbSurface::new(rows, degree, 1, knots, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        crate::nurbs::iges::clamp_surface(&mut s, [degree as f64, (4 + degree) as f64], [0.0, 1.0])
            .unwrap();
        s
    }

    /// The seam of a closed cubic tube meets with no gap, no angle and no curvature jump; the
    /// square tube's meets at a right angle.
    #[test]
    fn a_closed_face_seam_is_measured_between_its_halves() {
        let k = Kernel::new(&KernelOptions::default());
        let smooth = closed_seam_along(&k, &closed_tube(3), Direction::U, 9).unwrap();
        assert_eq!(smooth.len(), 9);
        for st in &smooth {
            assert!(st.measure.gap < 1e-9, "{st:?}");
            assert!(st.measure.normal_angle < 1e-9, "{st:?}");
            assert!(st.measure.jumps[0].abs() < 1e-6, "{st:?}");
        }
        let creased = closed_seam_along(&k, &closed_tube(1), Direction::U, 5).unwrap();
        assert!(!creased.is_empty());
        for st in &creased {
            assert!(st.measure.gap < 1e-9, "{st:?}");
            assert!(
                (st.measure.normal_angle - std::f64::consts::FRAC_PI_2).abs() < 1e-6,
                "{st:?}"
            );
        }
        assert!(closed_seam_along(&k, &closed_tube(3), Direction::UV, 9).is_err());
    }

    /// solidcraft#34063: a rational surface's seam is measured as any other's. The tube on a
    /// whole circle of radius 2 written as four rational quarter arcs (weights 1, √2/2) closes
    /// where the first arc starts: its halves meet there with no gap, no angle and no jump of
    /// the curvature across (1/2 on both sides, the circle's).
    #[test]
    fn a_rational_closed_seam_is_measured_between_its_halves() {
        let k = Kernel::new(&KernelOptions::default());
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let around: [(f64, f64, f64); 9] = [
            (2.0, 0.0, 1.0),
            (2.0, 2.0, h),
            (0.0, 2.0, 1.0),
            (-2.0, 2.0, h),
            (-2.0, 0.0, 1.0),
            (-2.0, -2.0, h),
            (0.0, -2.0, 1.0),
            (2.0, -2.0, h),
            (2.0, 0.0, 1.0),
        ];
        let rows: Vec<Vec<CPoint>> = around
            .iter()
            .map(|&(x, y, w)| {
                vec![
                    CPoint::new(x * w, y * w, 0.0, w),
                    CPoint::new(x * w, y * w, 3.0 * w, w),
                ]
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        let tube = NurbSurface::new(rows, 2, 1, u, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let seam = closed_seam_along(&k, &tube, Direction::U, 9).unwrap();
        assert_eq!(seam.len(), 9);
        for st in &seam {
            assert!(st.measure.gap < 1e-9, "{st:?}");
            assert!(st.measure.normal_angle < 1e-9, "{st:?}");
            assert!(st.measure.jumps[0].abs() < 1e-6, "{st:?}");
        }
    }
}
