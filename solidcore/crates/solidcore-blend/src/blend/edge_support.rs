//! A sharp convex edge as a rolling ball's support: the pipe of the ball's radius about the
//! edge over the fan between its two faces' normals, moved in by that radius.
//!
//! About a line the pipe is a cylinder and about a circle a torus, exact. About any other curve
//! (a fillet's edge on a plane, an ellipse) it is the arc over the fan swept along the edge,
//! kept square to it with the first face's normal as its up, within the caller's fit.
//!
//! On a body the fan runs between the outward normals of the edge's two faces at its middle
//! ([`edge_pipe_between`]), the pipe of a swept edge proved regular first.

use crate::blend::contact_crossings::void_faceuse;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::det::atan2;
use crate::math::BIG_DOUBLE;
use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::query::api_queries::face_normal_at_uv;
use crate::surface::cone::Cone;
use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::{Torus, TorusOptions};
use crate::topology::edge as topology_edge;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};

const OP: &str = "blend::edge_support";

/// The samples that check a curve is a line.
pub(crate) const LINE_SAMPLES: u64 = 3;

/// The samples that check a curve is a circle.
const ARC_SAMPLES: u64 = 5;

/// The distance within which a curve is taken as a line or a circle.
pub(crate) const CURVE_TOL: f64 = 1.0e-8;

/// A sharp convex edge as a rolling ball's support: its curve, held as the pipe of the ball's
/// radius about it, over the fan between its two faces' normals, moved in by that radius.
pub struct EdgeSupport {
    /// `OffsetSurface(-sigma r, pipe)`: its point is the edge's point; its normal is the pipe's.
    pub surface: Surface,
    /// The offset that gives the pipe back (`sigma r`): the solver's signed offset on this side.
    pub offset: f64,
    /// The parameter of `surface` that runs over the fan between the faces' normals.
    pub fan: FanParameter,
    /// The pipe is swept about a curve that is neither a line nor a circle ([`swept_support`]).
    swept: bool,
}

impl EdgeSupport {
    /// Whether the pipe is swept about a curve that is neither a line nor a circle
    /// ([`swept_support`]): such a pipe is not clipped where it would fold, as a torus is, so a
    /// caller proves its tube regular first; and its fan is the faces' at one parameter carried
    /// along the edge, so a caller holds a ball to the faces' own normals at its contact.
    #[must_use]
    pub fn swept(&self) -> bool {
        self.swept
    }
}

/// The parameter of an edge support that runs over its fan: `U` for a line's bounded cylinder,
/// `V` for a circle's torus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanParameter {
    /// The bounded cylinder's angle parameter.
    U,
    /// The torus's tube-angle parameter.
    V,
}

/// How far an edge support's pipe runs over the fan between its two faces' normals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanReach {
    /// From the one normal to the other.
    Normals,
    /// Past each normal by a quarter of what the fan lacks to a half turn ([`FanReach::past`]):
    /// a ball that rides the edge only partway touches a face too where the ride starts and ends,
    /// so its contact lies on the fan's bound there, and past it where the faces turn along the
    /// edge. The pipe carries the ball across the bound; whether the faces hold it is asked of
    /// each ball ([`held_by_edge`]).
    PastNormals,
}

impl FanReach {
    /// The angle in degrees by which the pipe runs past each end of a fan of `sweep` degrees.
    fn past(self, sweep: f64) -> f64 {
        match self {
            Self::Normals => 0.0,
            Self::PastNormals => 0.25 * (180.0 - sweep.abs()),
        }
    }
}

/// The spine the pipe runs about.
enum Spine {
    Circle {
        frame: Axis2Placement,
        radius: f64,
    },
    Line {
        point: Point3,
        dir: Vec3,
    },
    /// Any other curve, over its interval (boxed: a curve is far larger than a circle).
    Curve {
        curve: Box<Curve>,
        interval: Extent1d,
    },
}

impl Spine {
    /// The spine's point nearest to `q`.
    ///
    /// # Errors
    /// `q` on a circle's axis, which has no nearest point; a drop onto a curve that fails.
    fn nearest(&self, k: &Kernel, q: Point3) -> Result<Point3> {
        Ok(match self {
            Self::Curve { curve, interval } => {
                let on = curve.drop_point(
                    k,
                    interval,
                    q,
                    None,
                    BIG_DOUBLE,
                    None,
                    SolverOperation::Minimize,
                )?;
                if !on.success {
                    return Err(SolidError::invalid_input(
                        OP,
                        "no point of the edge's curve is nearest the pipe's",
                    ));
                }
                curve.evaluate_point(k, on.parameter)?
            }
            Self::Circle { frame, radius } => {
                let c = frame.origin();
                let z = frame.z_axis();
                let d = q - c;
                let planar = d - z * d.dot(z);
                let n = planar.length();
                if n <= 0.0 {
                    return Err(SolidError::invalid_input(
                        OP,
                        "a point on the circle's axis has no nearest point on it",
                    ));
                }
                c + planar * (radius / n)
            }
            Self::Line { point, dir } => *point + *dir * (q - *point).dot(*dir),
        })
    }
}

/// The components `(n . rho, n . z)` of the unit normal `n` at the circle's point `p`, `rho` the
/// unit radial at `p`: the normal in the plane of the pipe's tube.
fn tube_components(frame: &Axis2Placement, p: Point3, n: Vec3) -> Result<(f64, f64)> {
    let z = frame.z_axis();
    let d = p - frame.origin();
    let rho = (d - z * d.dot(z)).unitize()?;
    Ok((n.dot(rho), n.dot(z)))
}

/// The tube angles `[lo, hi]` (degrees, `lo < hi`, `lo` in `(-180, 180]`) clipped to where the
/// pipe does not fold through the axis (`major + radius cos a = 0`): the fan's part inside the
/// fold. `None` where none is inside or the fan has two such parts.
fn clip_at_fold(major: f64, radius: f64, lo: f64, hi: f64) -> Option<(f64, f64)> {
    if radius <= major {
        return Some((lo, hi));
    }
    let fold = atan2((radius * radius - major * major).sqrt(), -major).to_degrees();
    // the angles inside the fold, as intervals of the unwrapped angle that `[lo, hi]` can reach
    let mut parts = [(-fold, fold), (360.0 - fold, 360.0 + fold)]
        .into_iter()
        .map(|(a, b)| (lo.max(a), hi.min(b)))
        .filter(|(a, b)| a < b);
    match (parts.next(), parts.next()) {
        (Some(part), None) => Some(part),
        _ => None,
    }
}

/// The support of the edge `curve` over `ivl` between the faces with outward unit `normals` at
/// the parameter `at`, for a ball of `radius`: the pipe about the edge over the fan from the
/// first normal to the second, moved in by its radius toward the centre. About a line or a
/// circle the pipe is exact; about any other curve it is swept, the sweep asked to keep within
/// `fit` ([`swept_support`]). `reach` says how far past the normals the pipe runs.
/// `None` where the normals are parallel or span 180 degrees or more, the radius is not positive
/// and finite, or a curve other than a line or a circle has no B-spline form, cannot be cut to
/// `ivl` or swept, or `fit` is not positive and finite.
#[allow(clippy::too_many_arguments)]
pub fn edge_support(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    normals: [Vec3; 2],
    at: f64,
    radius: f64,
    fit: f64,
    reach: FanReach,
) -> Result<Option<EdgeSupport>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let p = curve.evaluate_point(k, at)?;
    if let Some((frame, major, _, _)) = curve.is_arc(k, ARC_SAMPLES, CURVE_TOL)? {
        let (r0, z0) = tube_components(&frame, p, normals[0])?;
        let (r1, z1) = tube_components(&frame, p, normals[1])?;
        // the signed angle from the first normal to the second in the tube's plane: it does not
        // wrap where the two angles straddle 180 degrees
        let sweep = atan2(r0 * z1 - z0 * r1, r0 * r1 + z0 * z1).to_degrees();
        if sweep.abs() >= 180.0 || sweep == 0.0 {
            return Ok(None);
        }
        let first = atan2(z0, r0).to_degrees();
        let start = if sweep > 0.0 { first } else { first + sweep };
        let lo = if start <= -180.0 {
            start + 360.0
        } else {
            start
        };
        let past = reach.past(sweep);
        let (lo, hi) = (lo - past, lo + sweep.abs() + past);
        let Some((lo, hi)) = clip_at_fold(major, radius, lo, hi) else {
            return Ok(None);
        };
        let domain = Extent2d::from_bounds(0.0, lo, 360.0, hi);
        let torus = Torus::create_canonical(
            k,
            &frame,
            major,
            radius,
            TorusOptions::default(),
            Some(&domain),
        )?;
        let pipe: Surface = torus.into();
        return finish(
            k,
            pipe,
            &Spine::Circle {
                frame,
                radius: major,
            },
            radius,
            FanParameter::V,
        )
        .map(Some);
    }
    if curve.is_line(k, LINE_SAMPLES, CURVE_TOL)?.is_some() {
        // the pipe runs along the edge from its start to its end, its axis the edge's direction
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let chord = p1 - p0;
        let height = chord.length();
        let dir = chord.unitize()?;
        let n0 = normals[0];
        let n1 = normals[1];
        let x0 = (n0 - dir * n0.dot(dir)).unitize()?;
        let n1_flat = n1 - dir * n1.dot(dir);
        let e = atan2(n1_flat.dot(dir.cross(x0)), n1_flat.dot(x0));
        if e.abs().to_degrees() >= 180.0 || e == 0.0 {
            return Ok(None);
        }
        // the sweep runs from the first normal to the second about `dir`: a negative sweep
        // starts from the second normal, so the frame's y never flips
        let x = if e > 0.0 { x0 } else { n1_flat.unitize()? };
        let past = reach.past(e.to_degrees());
        let x = if past > 0.0 {
            let a = past.to_radians();
            x * det::cos(a) - dir.cross(x) * det::sin(a)
        } else {
            x
        };
        let y = dir.cross(x);
        let frame = Axis2Placement::new(p0, x, y);
        let cylinder = Cone::create_canonical_bounded_cylinder(
            k,
            &frame,
            radius,
            0.0,
            e.abs().to_degrees() + 2.0 * past,
            height,
        )?;
        let pipe: Surface = cylinder.into();
        return finish(
            k,
            pipe,
            &Spine::Line { point: p0, dir },
            radius,
            FanParameter::U,
        )
        .map(Some);
    }
    swept_support(k, curve, ivl, normals, at, radius, fit, reach)
}

/// [`edge_support`] about a curve that is neither a line nor a circle: the arc of `radius` over
/// the fan swept along the edge (the sweep asked to keep within `fit`), kept upright with the first face's normal as its
/// up ([`BSplineSurface::create_sweep_surface_traced`]): at each section the arc starts from
/// that normal made square to the edge, the direction the first face's normal has at `at`. The
/// fan's angle is the normals' at `at`, as for a circle. The swept surface runs along the edge
/// in its first parameter and over the fan in its second ([`FanParameter::V`], as on a torus).
/// `None` as [`edge_support`] says.
#[allow(clippy::too_many_arguments)]
fn swept_support(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    normals: [Vec3; 2],
    at: f64,
    radius: f64,
    fit: f64,
    reach: FanReach,
) -> Result<Option<EdgeSupport>> {
    if !(fit.is_finite() && fit > 0.0) {
        return Ok(None);
    }
    // a curve that cannot be cut to the edge, has no tangent there or cannot be swept has no
    // support, as before; only a cancellation and an unported step stop
    match sweep_pipe(k, curve, ivl, normals, at, radius, fit, reach) {
        Err(e) if !e.is_unported_or_cancelled() => Ok(None),
        made => made,
    }
}

/// [`swept_support`]'s construction, its failures not yet read as no support.
#[allow(clippy::too_many_arguments)]
fn sweep_pipe(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    normals: [Vec3; 2],
    at: f64,
    radius: f64,
    fit: f64,
    reach: FanReach,
) -> Result<Option<EdgeSupport>> {
    let Some(path) = curve.bspline_part(k)? else {
        return Ok(None);
    };
    let mut path: BSplineCurve = path.into_owned();
    let mut span = ivl;
    path.trim(k, &mut span, TrimMode::Silent)?;
    let span = path.natural_interval();
    let tangent = |t: f64| -> Result<Vec3> {
        let d = path.evaluate(t, 1, true, true)?;
        let Some(&d1) = d.get(1) else {
            return Err(SolidError::invalid_input(
                OP,
                "an edge's curve with no tangent",
            ));
        };
        d1.unitize()
    };
    // the fan's signed angle about the edge's tangent where the normals were taken
    let t_at = tangent(at.max(span.min()).min(span.max()))?;
    let square = |n: Vec3, t: Vec3| (n - t * n.dot(t)).unitize();
    let (x_at, n1_at) = (square(normals[0], t_at)?, square(normals[1], t_at)?);
    let sweep = atan2(n1_at.dot(t_at.cross(x_at)), n1_at.dot(x_at)).to_degrees();
    if !sweep.is_finite() || sweep.abs() >= 180.0 || sweep == 0.0 {
        return Ok(None);
    }
    // the arc about the origin, square to the edge's start tangent t0 as the edge lies (the
    // sweep carries the origin onto each section's point and t0 onto its tangent, keeping the
    // up square to it), over the fan from the first normal made square to t0. It turns
    // negatively about t0 (y = x x t0), so the surface's normal, along t0 x (the arc's
    // tangent), points away from the edge as a torus's does: from the first normal where the
    // fan turns that way, from its far end where it turns the other way.
    let t0 = tangent(span.min())?;
    let n0 = square(normals[0], t0)?;
    let x0 = if sweep > 0.0 {
        let a = sweep.to_radians();
        n0 * det::cos(a) + t0.cross(n0) * det::sin(a)
    } else {
        n0
    };
    let y0 = x0.cross(t0);
    let past = reach.past(sweep);
    let section = BSplineCurve::create_circle_segment(
        3,
        &Axis2Placement::new(Point3::ZERO, x0, y0),
        radius,
        0.0 - past,
        sweep.abs() + past,
        NurbCircleParam::Quadratic,
    )?;
    let (net, _) = BSplineSurface::create_sweep_surface_traced(
        &section,
        &path,
        None,
        false,
        fit,
        None,
        Some(normals[0]),
    )?;
    let pipe: Surface = net.into();
    let spine = Curve::from(path);
    finish(
        k,
        pipe,
        &Spine::Curve {
            curve: Box::new(spine),
            interval: span,
        },
        radius,
        FanParameter::V,
    )
    .map(|support| {
        Some(EdgeSupport {
            swept: true,
            ..support
        })
    })
}

/// Moves the pipe in by its radius on the side the pipe's normal faces away from the spine.
fn finish(
    k: &Kernel,
    pipe: Surface,
    spine: &Spine,
    radius: f64,
    fan: FanParameter,
) -> Result<EdgeSupport> {
    let domain = pipe.natural_uv_domain_with_nurb(k)?;
    let mid = Point2::new(
        0.5 * (domain.min().x + domain.max().x),
        0.5 * (domain.min().y + domain.max().y),
    );
    let q = pipe.evaluate_point(k, mid)?;
    let n = pipe.evaluate_normal(k, mid, Side::Left, Side::Left)?;
    let outward = q - spine.nearest(k, q)?;
    let sigma = if n.dot(outward) >= 0.0 { 1.0 } else { -1.0 };
    let moved = OffsetSurface::new(k, -sigma * radius, pipe, true, SS_UNKNOWN)?;
    Ok(EdgeSupport {
        surface: moved.into(),
        offset: sigma * radius,
        fan,
        swept: false,
    })
}

/// The use of `edge` on the side of `face` its outward normal points to ([`void_faceuse`]). An
/// edge's first use may lie on either side: which one depends on how the body was made (the way
/// the wall's profile was drawn), and the tube on the material's side is another tube.
///
/// # Errors
/// Those of the topology queries.
pub(crate) fn void_edgeuse(target: &Brep, edge: EdgeId, face: FaceId) -> Result<Option<EdgeuseId>> {
    let Some(away) = void_faceuse(target, face)? else {
        return Ok(None);
    };
    for &eu in &target.edge(edge)?.edgeuses {
        if crate::topology::edgeuse::p1::faceuse(target, eu)? == Some(away) {
            return Ok(Some(eu));
        }
    }
    Ok(None)
}

/// The outward unit normal of `face` at the point of its surface nearest `point`, on the side of
/// its void region; `None` where the face has no surface, the drop fails or no use of it faces
/// a void.
///
/// # Errors
/// Those of the drop, the topology queries and the normal's evaluation.
pub(crate) fn outward_normal_near(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    point: Point3,
) -> Result<Option<Vec3>> {
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(None);
    }
    let Some(away) = void_faceuse(target, face)? else {
        return Ok(None);
    };
    Ok(Some(
        face_normal_at_uv(k, target, face, dropped.result_uv, away)?.value,
    ))
}

/// The pipe about the sharp edge `edge` of `target` as the support of a ball of `radius` rolled
/// off `faces[0]` onto it, `faces[1]` the face beyond: its fan runs from the faces' outward
/// normals at the edge's middle, or past them ([`edge_support`], `reach`). `None` where the edge
/// has no curve, a face has no surface or the drop fails, or [`edge_support`] gives none, and for
/// a pipe swept about a curve that is neither a line nor a circle whose tube is not proved regular. The tube is proved
/// on the side of the edge's use `proved_at`: the balls lie on the void's ([`void_edgeuse`]).
///
/// # Errors
/// Those of the topology queries, the drops and the normals' evaluation, and
/// those the tube's proof passes on ([`SolidError::is_unported_or_cancelled`]: an unported step,
/// a cancellation, and the other failures no fallback may hide).
pub(crate) fn edge_pipe_between(
    k: &Kernel,
    target: &Brep,
    edge: EdgeId,
    faces: [FaceId; 2],
    radius: f64,
    proved_at: EdgeuseId,
    reach: FanReach,
) -> Result<Option<EdgeSupport>> {
    let Some(curve) = topology_edge::evaluation_curve(target, edge)? else {
        return Ok(None);
    };
    let ivl = topology_edge::interval(target, edge)?;
    let at = ivl.evaluate(0.5);
    let middle = curve.evaluate_point(k, at)?;
    let mut normals = [Vec3::UNDEF; 2];
    for (normal, face) in normals.iter_mut().zip(faces) {
        let Some(n) = outward_normal_near(k, target, face, middle)? else {
            return Ok(None);
        };
        *normal = n;
    }
    // a pipe swept about a curve that is neither a line nor a circle is asked to lie within a
    // hundredth of the body's tolerance of the exact one ([`PIPE_FIT`])
    let fit = target.tolerance() * PIPE_FIT;
    let Some(support) = edge_support(k, &curve, ivl, normals, at, radius, fit, reach)? else {
        return Ok(None);
    };
    // a swept pipe is not clipped where it folds, as a torus is: the tube of the ball's radius
    // over the faces' outward fan is proved regular all along the edge, or it is no support,
    // on the side of the edge the caller asks for.
    // The proof runs on a standing copy, as the trial that first builds this support does, so
    // the trial and the roll it decides take the same answer.
    if support.swept() {
        let mut copy = target.clone_standing_for_self()?;
        // a proof that fails proves nothing: only a cancellation and an unported step stop
        let regular = match crate::query::tangent_edge::tube_regularity(
            k, &mut copy, proved_at, radius, true,
        ) {
            Ok(regular) => Some(regular),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        if regular != Some(crate::query::tangent_edge::TubeRegularity::Regular) {
            return Ok(None);
        }
    }
    Ok(Some(support))
}

/// The parameters over `domain` of the ball's `centre` on `support`, an edge's pipe moved in onto
/// the edge ([`EdgeSupport`]): its foot on the pipe, which the centre lies on. The two share their
/// parameters. `None` where `support` is no moved pipe or the centre has no foot on it.
///
/// # Errors
/// Those of the drop.
pub(crate) fn pipe_foot(
    k: &Kernel,
    support: &Surface,
    domain: &Extent2d,
    centre: Point3,
) -> Result<Option<Point2>> {
    let SurfaceKind::OffsetSurface(moved) = support.kind() else {
        return Ok(None);
    };
    let foot = moved.base_surface().drop_point::<NoObject>(
        k,
        centre,
        domain,
        &DropPointOptions::default(),
    )?;
    Ok(foot.success.then_some(foot.result_uv))
}

/// The share of the body's tolerance the sweep is asked to keep a pipe about a sharp edge's
/// curve within the exact pipe ([`edge_support`]): a hundredth, so the rail traced on it is
/// left nearly all of the bound the roll-over's `rail_on_edge` checks it on the edge by (the
/// solver's fit and twice the edge's zone, each at least the body's tolerance). It is the
/// sweep's asked fit, not a proved one: the rail is checked on the edge after the trace, and
/// each section's ball in the faces' own fan (the roll-over's `carried_rolled`, and for a
/// piece that rides an edge partway the recovery's `ride_carried`).
pub(crate) const PIPE_FIT: f64 = 0.01;

/// Whether a ball centred at `centre` that touches a sharp convex edge at its point `on`, where
/// the edge's two faces have the outward unit normals `n0` and `n1`, is held by the edge there
/// and clear of both faces, its centre known to within `reach`.
///
/// A ball on the edge is clear of a face where its centre is not past the plane through `on`,
/// along the edge, that holds the face's normal: past it, the ball cuts into the face. The two
/// planes bound the closed fan between the normals. On its bound the ball touches the edge and
/// the face at once: the crossing a ride starts and ends at. So the fan is closed, with no
/// margin inside it, and a centre known to within `reach` is refused only where it is past a
/// plane by more than that. `false` where the normals are parallel: the edge is not sharp there.
///
/// # Errors
/// None but those of the unit direction of the edge, for normals that are not finite.
pub(crate) fn held_by_edge(
    centre: Point3,
    on: Point3,
    n0: Vec3,
    n1: Vec3,
    reach: f64,
) -> Result<bool> {
    let cross = n0.cross(n1);
    if cross.length() <= 0.0 {
        return Ok(false);
    }
    let along = cross.unitize()?;
    let to = centre - on;
    // the directions across the edge from each normal toward the other
    let (from0, from1) = (along.cross(n0), n1.cross(along));
    Ok(to.dot(from0) >= -reach && to.dot(from1) >= -reach)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::line::Line;
    use crate::math::det;

    fn k() -> Kernel {
        Kernel::default()
    }

    #[test]
    fn a_fold_boundary_touch_has_no_width() {
        let fold = atan2(3.0_f64.sqrt(), -1.0).to_degrees();
        assert_eq!(clip_at_fold(1.0, 2.0, fold, 180.0), None);
    }

    #[test]
    fn a_wrapped_fold_touch_does_not_hide_a_valid_interval() {
        let major: f64 = 1.0;
        let radius: f64 = 1.01;
        let fold = atan2((radius * radius - major * major).sqrt(), -major).to_degrees();
        let part = clip_at_fold(major, radius, 50.0, 360.0 - fold);
        assert_eq!(part, Some((50.0, fold)));
    }

    /// The support's point at each of 9 parameter pairs and its offset pipe's point, with the
    /// pipe's distance from the edge (`radius` for the pipe).
    fn check_support(
        k: &Kernel,
        e: &EdgeSupport,
        radius: f64,
        dist: impl Fn(Point3) -> f64,
        in_fan: impl Fn(Point3) -> bool,
    ) {
        let surf = &e.surface;
        let d = surf.natural_uv_domain_with_nurb(k).unwrap();
        let pipe = OffsetSurface::new(
            k,
            e.offset,
            surf.clone_for_evaluation().unwrap(),
            false,
            SS_UNKNOWN,
        )
        .unwrap();
        for i in 0..3 {
            for j in 0..3 {
                let f = |lo: f64, hi: f64, s: usize| lo + (hi - lo) * (s as f64) / 2.0;
                let uv = Point2::new(f(d.min().x, d.max().x, i), f(d.min().y, d.max().y, j));
                let on_edge = surf.evaluate_point(k, uv).unwrap();
                assert!(dist(on_edge) < 1e-12);
                let p = pipe.evaluate_point(k, uv).unwrap();
                assert!((dist(p) - radius).abs() < 1e-12);
                assert!(in_fan(p));
            }
        }
    }

    #[test]
    fn circle_support_is_the_pipe_over_the_fan() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let ivl = Extent1d::from_min_max(0.0, 360.0);
        let normals = [Vec3::Z, Vec3::X];
        let e = edge_support(&k, &curve, ivl, normals, 0.0, 10.0, 1e-9, FanReach::Normals)
            .unwrap()
            .unwrap();
        let dist = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            (det::powi(rho - 7.0, 2) + det::powi(q.z - 10.0, 2)).sqrt()
        };
        let in_fan = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            q.z >= 10.0 - 1e-12 && rho >= 7.0 - 1e-12
        };
        check_support(&k, &e, 10.0, dist, in_fan);
    }

    #[test]
    fn line_support_is_the_pipe_over_the_fan() {
        let k = k();
        let curve: Curve = Line::create_canonical(Point3::new(1.5, 0.0, 0.0), Vec3::Z).into();
        let ivl = Extent1d::from_min_max(0.0, 20.0);
        let normals = [Vec3::Y, Vec3::X];
        let e = edge_support(&k, &curve, ivl, normals, 5.0, 3.0, 1e-9, FanReach::Normals)
            .unwrap()
            .unwrap();
        let dist = |q: Point3| (det::powi(q.x - 1.5, 2) + q.y * q.y).sqrt();
        let in_fan = |q: Point3| q.x >= 1.5 - 1e-12 && q.y >= -1e-12;
        check_support(&k, &e, 3.0, dist, in_fan);
    }

    /// A ball of radius 9 on the edge along y between a face with normal +x and one with +z: held
    /// all over the closed fan, on its two bounds too (there it touches a face as well), and past
    /// a bound only as far as its centre is known.
    #[test]
    fn a_ball_is_held_by_an_edge_over_its_closed_fan() {
        let (on, r, reach) = (Point3::new(2.0, 5.0, 11.0), 9.0, 1e-4);
        let held = |degrees: f64| {
            let a = degrees.to_radians();
            let centre = on + (Vec3::X * det::cos(a) + Vec3::Z * det::sin(a)) * r;
            held_by_edge(centre, on, Vec3::X, Vec3::Z, reach).unwrap()
        };
        // 1e-4 at the radius 9 is 6.4e-4 degrees
        for inside in [0.0, 0.07, 45.0, 89.93, 90.0, -6e-4, 90.0006] {
            assert!(held(inside), "{inside}");
        }
        for past in [-7e-4, -0.07, 90.0007, 90.07, 180.0, 225.0, 270.0] {
            assert!(!held(past), "{past}");
        }
        let centre = on + Vec3::X * r;
        assert!(!held_by_edge(centre, on, Vec3::X, Vec3::X, reach).unwrap());
    }

    /// A support that reaches past the normals keeps the pipe and the edge and runs past each
    /// normal by a quarter of what the fan lacks to a half turn: over a right angle, 22.5
    /// degrees on each side, about a line, a circle and an ellipse arc alike (the arc's first
    /// normal is the one square to it all along, which the sweep is kept upright by).
    #[test]
    fn a_support_past_the_normals_runs_over_both_bounds() {
        let k = k();
        let frame = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let line: Curve = Line::create_canonical(Point3::ZERO, Vec3::Y).into();
        let circle: Curve = Ellipse::create_canonical_circle(&k, &frame, 40.0, None, None)
            .unwrap()
            .into();
        let ellipse: Curve = Ellipse::create_canonical(
            &k,
            &frame,
            40.0,
            30.0,
            Some(&Extent1d::from_min_max(0.0, 90.0)),
            None,
        )
        .unwrap()
        .into();
        for (curve, ivl, normals) in [
            (&line, Extent1d::from_min_max(0.0, 10.0), [Vec3::X, Vec3::Z]),
            (
                &circle,
                Extent1d::from_min_max(0.0, 90.0),
                [Vec3::X, Vec3::Z],
            ),
            (
                &ellipse,
                Extent1d::from_min_max(0.0, 90.0),
                [Vec3::Z, Vec3::X],
            ),
        ] {
            let at = ivl.min();
            let on = curve.evaluate_point(&k, at).unwrap();
            let turned = |reach: FanReach| {
                let e = edge_support(&k, curve, ivl, normals, at, 5.0, 1e-8, reach)
                    .unwrap()
                    .unwrap();
                let d = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
                let pipe = OffsetSurface::new(
                    &k,
                    e.offset,
                    e.surface.clone_for_evaluation().unwrap(),
                    false,
                    SS_UNKNOWN,
                )
                .unwrap();
                // the four corners' directions from the edge's start, where they lie on it
                let mut angles: Vec<f64> = [
                    (d.min().x, d.min().y),
                    (d.max().x, d.min().y),
                    (d.min().x, d.max().y),
                    (d.max().x, d.max().y),
                ]
                .iter()
                .filter_map(|&(u, v)| {
                    let to = pipe.evaluate_point(&k, Point2::new(u, v)).unwrap() - on;
                    ((to.length() - 5.0).abs() < 1e-8)
                        .then(|| atan2(to.dot(Vec3::Z), to.dot(Vec3::X)).to_degrees())
                })
                .collect();
                angles.sort_by(f64::total_cmp);
                (angles[0], angles[angles.len() - 1])
            };
            let (lo, hi) = turned(FanReach::Normals);
            assert!(lo.abs() < 1e-6 && (hi - 90.0).abs() < 1e-6, "{lo} {hi}");
            let (lo, hi) = turned(FanReach::PastNormals);
            assert!(
                (lo + 22.5).abs() < 1e-6 && (hi - 112.5).abs() < 1e-6,
                "{lo} {hi}"
            );
        }
    }

    /// A line support's domain corners lie along the edge, over its whole length.
    #[test]
    fn line_support_runs_along_the_edge() {
        let k = k();
        let curve: Curve = Line::create_canonical(Point3::new(1.5, 0.0, 0.0), Vec3::Z).into();
        let ivl = Extent1d::from_min_max(0.0, 20.0);
        let normals = [Vec3::Y, Vec3::X];
        let e = edge_support(&k, &curve, ivl, normals, 5.0, 3.0, 1e-9, FanReach::Normals)
            .unwrap()
            .unwrap();
        let domain = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
        for u in [domain.min().x, domain.max().x] {
            for v in [domain.min().y, domain.max().y] {
                let q = e.surface.evaluate_point(&k, Point2::new(u, v)).unwrap();
                assert!(
                    q.z >= -1e-9 && q.z <= 20.0 + 1e-9,
                    "corner ({u}, {v}) at z {}",
                    q.z
                );
            }
        }
    }

    /// A quarter of the ellipse x^2 / 9 + y^2 / 4 = 1 in z = 0, between a face above it (normal
    /// +z) and the elliptic wall outside it (#16948, a sharp edge neither a line nor a circle):
    /// its support is the arc over the fan swept along it. At 9 x 9 points, the support lies on
    /// the ellipse; along the fan (the second parameter) its foot stays put; the pipe lies the
    /// radius from it; the fan's ends lie straight up, +z, all along (the first face's normal,
    /// square to the edge everywhere) and level and outward (the wall's normal at the middle, a
    /// quarter turn from +z, carried upright); the normal points away from the edge. Each within
    /// 1e-6, the body's default tolerance, which a support farther from its edge would carry into
    /// the rail traced on it (the sweep is asked for 1e-8 and keeps within the largest deviation
    /// the assertion names).
    #[test]
    fn an_ellipse_arc_s_support_is_its_pipe_swept_over_the_fan() {
        let k = k();
        let frame = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
        let ivl = Extent1d::from_min_max(0.0, 90.0);
        let curve: Curve = Ellipse::create_canonical(&k, &frame, 3.0, 2.0, Some(&ivl), None)
            .unwrap()
            .into();
        // the wall's outward normal at the middle: along (2 cos t, 3 sin t) at t = 45 degrees
        let wall = Vec3::new(2.0, 3.0, 0.0).unitize().unwrap();
        let (radius, fit) = (0.5, 1e-8);
        let e = edge_support(
            &k,
            &curve,
            ivl,
            [Vec3::Z, wall],
            45.0,
            radius,
            fit,
            FanReach::Normals,
        )
        .unwrap()
        .unwrap();
        assert!(e.swept());
        assert_eq!(e.fan, FanParameter::V);
        let pipe = OffsetSurface::new(
            &k,
            e.offset,
            e.surface.clone_for_evaluation().unwrap(),
            false,
            SS_UNKNOWN,
        )
        .unwrap();
        let d = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
        let near = |q: Point3| {
            let on = curve
                .drop_point(
                    &k,
                    &ivl,
                    q,
                    None,
                    BIG_DOUBLE,
                    None,
                    SolverOperation::Minimize,
                )
                .unwrap();
            assert!(on.success);
            curve.evaluate_point(&k, on.parameter).unwrap()
        };
        let tol = 1e-6;
        // the largest deviation of each kind: off the ellipse, the foot moving along the fan,
        // the pipe off the radius, the fan's start off +z, its end off level
        let mut worst = [0.0_f64; 5];
        let mut keep = |i: usize, x: f64| {
            if let Some(w) = worst.get_mut(i) {
                *w = w.max(x.abs());
            }
        };
        let f = |lo: f64, hi: f64, s: usize| lo + (hi - lo) * (s as f64) / 8.0;
        for i in 0..9 {
            let u = f(d.min().x, d.max().x, i);
            let first = e
                .surface
                .evaluate_point(&k, Point2::new(u, d.min().y))
                .unwrap();
            for j in 0..9 {
                let v = f(d.min().y, d.max().y, j);
                let uv = Point2::new(u, v);
                let on_edge = e.surface.evaluate_point(&k, uv).unwrap();
                keep(0, on_edge.distance(near(on_edge)));
                keep(1, on_edge.distance(first));
                let p = pipe.evaluate_point(&k, uv).unwrap();
                let foot = near(p);
                keep(2, p.distance(foot) - radius);
                let n = e
                    .surface
                    .evaluate_normal(&k, uv, Side::Left, Side::Left)
                    .unwrap();
                assert!(
                    n.dot(p - foot) > 0.0,
                    "{uv:?}: the normal points at the edge"
                );
                let outward = Vec3::new(foot.x / 4.5, foot.y / 2.0, 0.0)
                    .unitize()
                    .unwrap();
                assert!((p - foot).dot(outward) > -tol, "{uv:?}: inside the wall");
                // the arc runs from the wall's end of the fan to +z (it turns so that the normal
                // points away from the edge)
                if j == 0 {
                    keep(4, (p.z - foot.z) / radius);
                }
                if j == 8 {
                    keep(3, (p - foot).cross(Vec3::Z).length() / radius);
                }
            }
        }
        assert!(worst.iter().all(|&w| w < tol), "{worst:?}");
    }

    /// A fan past the pipe's fold is clipped at the fold: its support stays on the edge and its pipe does not pass the axis.
    #[test]
    fn a_fan_past_the_pipe_s_fold_is_clipped_there() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let normals = [Vec3::Z, Vec3::new(-1.0, 0.0, 0.0)];
        let e = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 360.0),
            normals,
            0.0,
            10.0,
            1e-9,
            FanReach::Normals,
        )
        .unwrap()
        .unwrap();
        let dist = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            (det::powi(rho - 7.0, 2) + det::powi(q.z - 10.0, 2)).sqrt()
        };
        check_support(&k, &e, 10.0, dist, |q: Point3| q.z >= 10.0 - 1e-12);
        let d = e.surface.natural_uv_domain_with_nurb(&k).unwrap();
        for v in [d.min().y, d.max().y] {
            assert!(7.0 + 10.0 * det::cos(v.to_radians()) >= -1e-9);
        }
    }

    /// A fan wholly past the pipe's fold has no support.
    #[test]
    fn a_fan_wholly_past_the_fold_has_no_support() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let normals = [Vec3::new(-0.8, 0.0, 0.6), Vec3::new(-1.0, 0.0, 0.0)];
        let r = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 360.0),
            normals,
            0.0,
            10.0,
            1e-9,
            FanReach::Normals,
        )
        .unwrap();
        assert!(r.is_none());
    }

    /// A fan straddling 180 degrees keeps its short arc (the ends' angles 170 and -170 span 20).
    #[test]
    fn a_fan_across_180_degrees_is_the_short_arc() {
        let k = k();
        let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let (c, s) = (
            det::cos(10.0_f64.to_radians()),
            det::sin(10.0_f64.to_radians()),
        );
        let normals = [Vec3::new(-c, 0.0, s), Vec3::new(-c, 0.0, -s)];
        let e = edge_support(
            &k,
            &curve,
            Extent1d::from_min_max(0.0, 360.0),
            normals,
            0.0,
            3.0,
            1e-9,
            FanReach::Normals,
        )
        .unwrap()
        .unwrap();
        let dist = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            (det::powi(rho - 7.0, 2) + det::powi(q.z - 10.0, 2)).sqrt()
        };
        let in_fan = |q: Point3| {
            let rho = (q.x * q.x + q.y * q.y).sqrt();
            rho <= 7.0 - 3.0 * c + 1e-12 && (q.z - 10.0).abs() <= 3.0 * s + 1e-12
        };
        check_support(&k, &e, 3.0, dist, in_fan);
    }
}
