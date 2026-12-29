//! The picked edge of a face trimmed within a curved surface moved by one step of the surface's
//! parameters, the distance met at the edge's middle ([`super::curved::extend_trim_at_middle_on_surface`]).
//!
//! Not upstream. What a face that is its surface's whole box does with a side whose geodesic offset
//! cannot be built ([`Surface::extended_by_distance`]), for one whose other sides are trimmed: an
//! earlier extension leaves it so.
//! - An edge that runs along a side of its surface's box ([`side_moved`]) moves with that side: the
//!   surface is continued past it, the length across it met at the edge's middle, exactly, and the
//!   new edge lies on the continued surface's own side.
//! - Any other edge ([`step_at_middle`]) moves by the same step of the parameter that crosses it most
//!   squarely at its middle: along the surface's parameter lines, each as far as that step takes it.
//!
//! A neighbour of an edge that moves with a side is carried on as any other is, along the parameter
//! line it runs along, else along its geodesic, up to the side and no farther ([`way_to`]): where it
//! comes to the side is the corner. Where that geodesic does not come to the side (round the outside
//! of a torus one leaning from the meridians turns back before the inside), it keeps the angle it
//! leaves the surface's parameter lines at ([`at_the_angle`]), and comes to every side.

use crate::curve::curve::Curve;
use crate::curve::geodesic_offset::{at_constant_angle, GeodesicError, Shoot, Side};
use crate::error::{native_failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::surface::extend::{Continuity, ExtendRefusal, TorusForm};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

use super::curved::{
    as_spline, base_of, foot, lies_along, line_of, regained, tangents, too_long, unsupported, OP,
};
use super::{ends, Use};

/// How the picked edge of a trim moves.
pub(super) enum Moves {
    /// Every point along its geodesic, all by the distance.
    AllAlong,
    /// To a side of the surface continued past the edge: this stretch of it, as the loop runs along
    /// the edge.
    ToSide(Box<Use>),
    /// By one step of the parameter that crosses it, the distance at its middle.
    ByOneStep,
}

impl Moves {
    /// Whether the distance is met at the edge's middle.
    pub(super) fn at_middle(&self) -> bool {
        !matches!(self, Moves::AllAlong)
    }
}

/// The surface of a face continued past one side of its box ([`side_moved`]).
pub(super) struct SideMoved {
    pub(super) surface: Surface,
    /// The picked edge's stretch of the continued surface's side.
    pub(super) to: Use,
    /// Whether the distance is met all along that side, not at the edge's middle only.
    pub(super) uniform: bool,
}

/// The parameter along the lines that hold `held`, of `uv`.
fn along(held: SurfParamType, uv: Point2) -> f64 {
    if held == SurfParamType::U {
        uv.y
    } else {
        uv.x
    }
}

/// `m` strictly between `a` and `z`, whichever is greater.
fn between(a: f64, m: f64, z: f64) -> bool {
    (a < m && m < z) || (z < m && m < a)
}

/// The surface `own` of a face, over its box `whole`, continued as `how` says past the side of that
/// box the edge `picked` of the face's outer loop is proved to run along ([`lies_along`]), by
/// `distance` across the side at the edge's middle ([`Surface::extended_by_distance_at`]; round the
/// tube of a torus held as a B-spline, [`TorusForm::moved_round_the_tube`]). `None` for
/// an edge along no side, and where the surface closes, so that its ends cannot be told apart.
///
/// # Errors
///
/// Those of the extension; `Unsupported` for a distance below the side's resolution.
pub(super) fn side_moved(
    k: &Kernel,
    own: &Surface,
    whole: &Extent2d,
    picked: &Use,
    distance: f64,
    how: Continuity,
    tol: f64,
) -> Result<Option<SideMoved>> {
    let Some(held) = lies_along(k, own, whole, &ending(k, picked)?, tol)? else {
        return Ok(None);
    };
    let middle = picked
        .curve
        .evaluate_point(k, picked.interval.evaluate(0.5))?;
    let points = [picked.start(k)?, middle, picked.end(k)?];
    let (uv, _) = foot(k, own, whole, middle)?;
    let (su, sv) = tangents(k, own, uv)?;
    let (at, speed) = if held == SurfParamType::U {
        (uv.x, su.length())
    } else {
        (uv.y, sv.length())
    };
    let mut beside = BoxSide::ALL.into_iter().filter(|side| {
        side.is_u() == (held == SurfParamType::U) && (side.at(whole) - at).abs() * speed <= tol
    });
    let (Some(side), None) = (beside.next(), beside.next()) else {
        return Ok(None);
    };
    // a surface that closes across the side has no end there to be continued past
    let opposite = BoxSide::ALL
        .into_iter()
        .find(|s| s.is_u() == side.is_u() && *s != side)
        .ok_or_else(|| SolidError::invalid_input(OP, "a box's side"))?;
    let [p, q] = [side, opposite].map(|s| own.evaluate_point(k, s.point(whole, 0.5)));
    if (p? - q?).length() <= tol {
        return Ok(None);
    }
    let over = |s: &Surface, dom: &Extent2d, held: SurfParamType| -> Result<Option<[f64; 2]>> {
        let mut at = [0.0; 3];
        for (at, p) in at.iter_mut().zip(points) {
            *at = along(held, foot(k, s, dom, p)?.0);
        }
        let [a, m, z] = at;
        Ok(between(a, m, z).then_some([a, z]))
    };
    let Some([a, z]) = over(own, whole, held)? else {
        return Ok(None);
    };
    // The extension is measured at the middle of a box's side. The edge's middle need not be halfway
    // between the parameters of its ends, so the box is the part of the edge that is as long, in the
    // parameter, to either side of its middle.
    let (lo, hi) = (whole.min(), whole.max());
    let m = along(held, uv);
    let half = (m - a).abs().min((z - m).abs());
    let about = if held == SurfParamType::U {
        Extent2d::from_bounds(lo.x, m - half, hi.x, m + half)
    } else {
        Extent2d::from_bounds(m - half, lo.y, m + half, hi.y)
    };
    let below = || unsupported("a distance below the resolution of the side it is measured across");
    // a torus an earlier step carried on is a B-spline that has lost its label: round its tube it is
    // still moved as the torus, all along the side alike, and farther than its last arc goes
    let tube = match own.kind() {
        SurfaceKind::BSpline(_) if how == Continuity::Natural => {
            TorusForm::read(k, own)?.filter(|torus| !torus.round_the_axis(side))
        }
        _ => None,
    };
    // the edge's stretch of the side, read on the surface as it was made, whatever kind it is given
    let (made, now, uniform) = if let Some(torus) = tube {
        let made = torus.moved_round_the_tube(k, own, side, distance)?;
        (made.ok_or_else(below)?, side, true)
    } else {
        // an analytic kind is widened as itself, over its whole box and measured at the middle of that
        let widened = how == Continuity::Natural && AnalyticSupport::of(base_of(own)).is_some();
        let (dom, farther) = if widened {
            (whole, turned_farther(k, own, side, whole, &about)?)
        } else {
            (&about, 1.0)
        };
        let made = own
            .extended_by_distance_at(k, dom, &about, side, how, farther * distance)
            .map_err(|e| match e {
                // (a distance it names is one there too)
                SolidError::ExtendRefused {
                    operation,
                    refusal,
                    distance: Some(reach),
                } => SolidError::ExtendRefused {
                    operation,
                    refusal,
                    distance: Some(reach / farther),
                },
                e => e,
            })?
            .ok_or_else(below)?;
        let now = made.side_of(side);
        (made.surface, now, own.distance_is_uniform(k, side, how)?)
    };
    let held = if now.is_u() {
        SurfParamType::U
    } else {
        SurfParamType::V
    };
    let dom = made.natural_uv_domain_with_nurb(k)?;
    let Some([a, z]) = over(&made, &dom, held)? else {
        return Ok(None);
    };
    let line = made.create_iso_parametric_curve(k, held, now.at(&dom), 0.1 * tol, None, false)?;
    if line.max_gap_3d > 0.1 * tol {
        return Err(unsupported(
            "a side of the continued surface with no curve near enough to it",
        ));
    }
    let on = |t: f64| -> Result<f64> {
        let uv = if held == SurfParamType::U {
            Point2::new(now.at(&dom), t)
        } else {
            Point2::new(t, now.at(&dom))
        };
        parameter(k, &line.curve, made.evaluate_point(k, uv)?, tol)
    };
    let (from, to) = (on(a)?, on(z)?);
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !((from - to).abs() > 0.0) {
        return Ok(None);
    }
    let to = Use {
        edge: picked.edge,
        same: from < to,
        interval: Extent1d::from_raw(from.min(to), from.max(to)),
        curve: line.curve,
    };
    Ok(Some(SideMoved {
        uniform,
        surface: regained(k, own, made)?,
        to,
    }))
}

/// How many times as far the middle of `side` of the box `whole` goes as the middle of `about`'s, where
/// `own`, an analytic kind or an offset surface of one, is widened past the side: all of the side goes
/// by one angle round the axis (or by one length along a generator), and the parameter across the side
/// says the same angle everywhere, so the two go as the surface's speeds in it there. The distance is
/// that on the surface an offset one is made from, as the extension measures it.
fn turned_farther(
    k: &Kernel,
    own: &Surface,
    side: BoxSide,
    whole: &Extent2d,
    about: &Extent2d,
) -> Result<f64> {
    let speed = |on: &Extent2d| -> Result<f64> {
        let (su, sv) = tangents(k, base_of(own), side.point(on, 0.5))?;
        let across = if side.is_u() { su } else { sv };
        Ok(across.length())
    };
    let (there, here) = (speed(whole)?, speed(about)?);
    if here > 0.0 {
        Ok(there / here)
    } else {
        Err(unsupported("a surface singular at the picked edge"))
    }
}

/// The end of `u`, as the loop runs, as a corner `u` is the neighbour before.
fn ending<'a>(k: &Kernel, u: &'a Use) -> Result<ends::Corner<'a>> {
    Ok(ends::Corner {
        at: u.end(k)?,
        out: Vec3::ZERO,
        carried: u.direction(k, true)?,
        neighbour: u,
        before: true,
        met: false,
    })
}

/// The parameter of `c` at its point nearest `p`, within the tolerance of it.
fn parameter(k: &Kernel, c: &Curve, p: Point3, tol: f64) -> Result<f64> {
    let least = SolverOperation::Minimize;
    let d = c.drop_point(k, &c.natural_interval(), p, None, tol, None, least)?;
    if !(d.success && d.distance <= tol) {
        return Err(unsupported("a point off the parameter line it is on"));
    }
    Ok(d.parameter)
}

/// The moved edge that is a side's line ([`moved_line`]): all of the line on the surface the trim
/// grows on, and the picked edge's stretch of it.
pub(super) struct MovedLine {
    pub(super) curve: Curve,
    /// Its parameters at the stretch's start and end, as the loop runs: growing where the loop runs
    /// with the picked edge's own curve.
    pub(super) start: f64,
    pub(super) end: f64,
    /// The parameter held along it.
    pub(super) held: SurfParamType,
}

/// The line of `on` (over `dom`), the continued surface continued on, that `to` ([`Moves::ToSide`])
/// is a stretch of, running as the picked edge's curve does (`same`: the loop runs with it).
/// `base_box`: the box of the surface as [`side_moved`] continued it, whose side it is.
pub(super) fn moved_line(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    to: &Use,
    base_box: &Extent2d,
    same: bool,
    tol: f64,
) -> Result<MovedLine> {
    let c = ending(k, to)?;
    let none = || unsupported("a continued surface's side that is no parameter line of it");
    let held = lies_along(k, on, dom, &c, tol)?.ok_or_else(none)?;
    let line = line_of(k, on, dom, base_box, &c, held, tol)?.ok_or_else(none)?;
    let span = line.whole.natural_interval();
    let mut curve = as_spline(k, &line.whole, tol)?.ok_or_else(none)?;
    let (mut start, mut end) = (line.far, line.corner);
    if (start < end) != same {
        curve.reverse_parameterization(&span)?;
        let back = |t: f64| span.min() + (span.max() - t);
        (start, end) = (back(start), back(end));
    }
    Ok(MovedLine {
        curve: Curve::from(curve),
        start,
        end,
        held,
    })
}

/// The way from a corner to a side's line that its neighbour is carried on to.
pub(super) struct WayTo {
    /// The box of the surface up to the line: a geodesic on it ends where it comes to the line.
    pub(super) dom: Extent2d,
    /// The parameter held along the line, and what it is there.
    held: SurfParamType,
    to: f64,
}

/// The way from corner `c` to the line of `on` (over `dom`) along which `held` is constant and on
/// which `p` lies, a side of `base_box`. `None` where the corner is on the line.
///
/// The neighbour is followed to the line and no farther: past it the surface is not the face's, and
/// may be singular (a continued row's speed can fall to nothing just past the distance asked).
pub(super) fn way_to(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    base_box: &Extent2d,
    c: &ends::Corner<'_>,
    (held, p): (SurfParamType, Point3),
) -> Result<Option<WayTo>> {
    let (from, _) = foot(k, on, dom, c.at)?;
    let (near, _) = foot(k, on, dom, p)?;
    let u = held == SurfParamType::U;
    let (from, near, sides) = if u {
        (from.x, near.x, base_box.u_interval())
    } else {
        (from.y, near.y, base_box.v_interval())
    };
    // the side itself, not as near as a point is dropped
    let to = if (sides.min() - near).abs() < (sides.max() - near).abs() {
        sides.min()
    } else {
        sides.max()
    };
    let (mut lo, mut hi) = (dom.min(), dom.max());
    let (low, high) = if u {
        (&mut lo.x, &mut hi.x)
    } else {
        (&mut lo.y, &mut hi.y)
    };
    if from < to {
        *high = to;
    } else if from > to {
        *low = to;
    } else {
        return Ok(None);
    }
    Ok(Some(WayTo {
        dom: Extent2d::from_bounds(lo.x, lo.y, hi.x, hi.y),
        held,
        to,
    }))
}

/// The curve a neighbour that leaves its corner `at` along `carried` is carried on by to a side's line
/// of `on` (over `dom`), `way` there, where its geodesic does not come to it: at the angle it has at the
/// corner to the lines
/// that cross that one ([`at_constant_angle`]), ending on it. With how fast it runs at the corner.
/// `None` for a neighbour that does not leave towards the line, and where the surface ends or lies
/// along the way first.
///
/// # Errors
///
/// `NotConverged` where the curve does not settle within a tenth of `tol`: that says nothing about
/// where the neighbour goes. A stop or a port defect ([`native_failure`]).
pub(super) fn at_the_angle(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    (at, carried): (Point3, Vec3),
    way: &WayTo,
    tol: f64,
) -> Result<Option<(Curve, f64)>> {
    let stop = 0.1 * tol;
    let made = Shoot::new(k, on, dom, None, 1.0, Side::Left, stop)
        .and_then(|shoot| at_constant_angle(&shoot, at, carried, way.held, way.to, stop))
        .map_err(GeodesicError::into_solid_error);
    let made = match made {
        Err(e @ SolidError::NotConverged { .. }) => return Err(e),
        made => native_failure(made)?,
    };
    let Some(made) = made else {
        return Ok(None);
    };
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(made.worst <= stop) {
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(made.stations).unwrap_or(u32::MAX),
        });
    }
    let speed = made
        .curve
        .evaluate(k, made.curve.natural_interval().min(), 1, false, true)?
        .get(1)
        .map_or(0.0, |d| d.length());
    Ok(Some((made.curve, speed)))
}

/// The step of the parameters of `on` (over `dom`) that takes the middle of the picked edge
/// `distance` along the parameter line of `on` that crosses the edge most squarely there, to `side`
/// of the edge's curve about `on`'s normal.
///
/// # Errors
///
/// [`ExtendRefusal::LeavesSurface`] where that line ends sooner.
pub(super) fn step_at_middle(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    picked: &Use,
    side: Side,
    distance: f64,
    tol: f64,
) -> Result<(f64, f64)> {
    let singular = |_| unsupported("a surface singular at the picked edge");
    let t = picked.interval.evaluate(0.5);
    let d = picked.curve.evaluate(k, t, 1, false, true)?;
    let (Some(&p), Some(&tangent)) = (d.first(), d.get(1)) else {
        return Err(SolidError::invalid_input(OP, "a curve without a tangent"));
    };
    let (uv, _) = foot(k, on, dom, p)?;
    let (su, sv) = tangents(k, on, uv)?;
    let right = tangent.cross(su.cross(sv)).unitize().map_err(singular)?;
    let out = match side {
        Side::Left => -right,
        Side::Right => right,
    };
    let (u, v) = (
        su.unitize().map_err(singular)?.dot(out),
        sv.unitize().map_err(singular)?.dot(out),
    );
    // along a line that u grows on, v held; or the other way round
    let (held, value) = if u.abs() >= v.abs() {
        (SurfParamType::V, uv.y)
    } else {
        (SurfParamType::U, uv.x)
    };
    let made = on.create_iso_parametric_curve(k, held, value, 0.1 * tol, None, false)?;
    if made.max_gap_3d > 0.1 * tol {
        return Err(unsupported("a parameter line with no curve near enough"));
    }
    let line = made.curve;
    let from = parameter(k, &line, p, tol)?;
    let with = line
        .evaluate(k, from, 1, false, true)?
        .get(1)
        .is_some_and(|d| d.dot(out) > 0.0);
    let run = if with { distance } else { -distance };
    let end = line.find_parameter_at_arc_length(k, from, run)?;
    if end.past_end {
        return Err(too_long(ExtendRefusal::LeavesSurface));
    }
    let ran = Extent1d::from_raw(from.min(end.end_param), from.max(end.end_param));
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !((line.length(k, &ran, 1e-9)? - distance).abs() <= 0.1 * tol) {
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: 0,
        });
    }
    let (to, _) = foot(k, on, dom, line.evaluate_point(k, end.end_param)?)?;
    let (step, grows) = if held == SurfParamType::V {
        (to.x - uv.x, u > 0.0)
    } else {
        (to.y - uv.y, v > 0.0)
    };
    // (a line that comes round across a closed surface's seam ends at a lesser parameter)
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(if grows { step > 0.0 } else { step < 0.0 }) {
        return Err(unsupported(
            "a parameter line that runs over the seam its surface closes at",
        ));
    }
    Ok(if held == SurfParamType::V {
        (step, 0.0)
    } else {
        (0.0, step)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::sphere::Sphere;

    /// A curve on a sphere of radius 20 that leaves the equator at 45 degrees comes to the circle at
    /// latitude 30, but not to within 1e-19: that is a curve that did not settle, not a neighbour that
    /// never comes to the side's line. At the tolerance asked for a body it is there.
    #[test]
    fn a_way_at_the_angle_that_does_not_settle_is_no_way_that_misses() {
        let k = Kernel::default();
        let frame = Axis2Placement::default();
        let s = Surface::from(Sphere::create_canonical(&k, &frame, 20.0).expect("a sphere"));
        let dom = s.natural_uv_domain_with_nurb(&k).expect("a box");
        let at_latitude = |lat: f64| {
            let (sin, cos) = crate::math::det::sin_cos(lat.to_radians());
            let p = Point3::new(0.0, 20.0 * cos, 20.0 * sin);
            (p, foot(&k, &s, &dom, p).expect("a foot").0)
        };
        let ((at, from), (_, up)) = (at_latitude(0.0), at_latitude(30.0));
        let held_v = (up.y - from.y).abs() > (up.x - from.x).abs();
        let way = WayTo {
            dom,
            held: if held_v {
                SurfParamType::V
            } else {
                SurfParamType::U
            },
            to: if held_v { up.y } else { up.x },
        };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let run =
            |tol: f64| at_the_angle(&k, &s, &dom, (at, Vec3::new(half, 0.0, half)), &way, tol);
        assert!(run(1e-6).expect("a curve").is_some());
        let e = run(1e-19).err();
        assert!(matches!(e, Some(SolidError::NotConverged { .. })), "{e:?}");
    }
}
