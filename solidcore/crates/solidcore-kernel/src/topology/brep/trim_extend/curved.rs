//! A face on a curved surface extended past one of its edges by growing its trim within the
//! surface ([`extend_trim_on_surface`]), the surface continued past its parameter box where the
//! grown trim needs it.
//!
//! Not upstream. [`super::extend_trim`]'s construction carried onto a curved surface, its
//! straight lines the surface's geodesics:
//! - The picked edge moves `distance` outward across the surface: to its geodesic offset
//!   ([`geodesic_offset`]), each point the end of the geodesic of length `distance` that leaves
//!   the edge square to it, away from the face (the side the face's outer loop does not wind
//!   round, its winding the kernel's [`compute_loop_orientation_3d`]). An edge is offset piece
//!   by piece between its knots (a rational circle's quarters, a cubic's simple knots: the
//!   offset's interpolant converges slowly across any of them); one whose pieces' offsets do
//!   not meet (a corner within the edge) is refused.
//! - Each neighbouring edge is carried on along the geodesic leaving its end along its end
//!   tangent ([`geodesic_from`]: on a plane a straight line, as [`super::extend_trim`] carries
//!   it; on a cylinder a ruling, a circle or a helix) to where it meets the moved edge carried
//!   on past its ends, each end along the geodesic leaving it along its own direction there:
//!   the moved edge's end where the line touches it, else where the line crosses the moved
//!   edge, else where it crosses its continuation (the moved edge then carried on to the corner
//!   by a new edge). A picked edge that runs all the way round, from the face's seam back to it,
//!   has no neighbours but the seam itself: moved, it is still one closed curve, cut open where
//!   the seam carried on crosses it ([`cut_at_seam`]). The geodesics are [`REACH`] times the
//!   distance long, or as far as the surface they run on reaches: a corner farther away is not found. A straight neighbour
//!   whose carried piece is straight too (a ruling) is lengthened; any other is kept and its
//!   carried piece added as an edge of its own. Every other edge and every inner loop is kept.
//!   A grown trim that crosses the face's own outline is refused.
//! - A corner of the grown trim that comes out at a seam of the surface, as near to it as the
//!   geodesics are good to, is on the seam (`end_on_seams`): the face ends there, or closes
//!   where its other side is there already. The face constructor takes an edge on a seam or clear
//!   of it, not one a hair off. How near short of it is the kernel's own measure, not the body's
//!   tolerance: on a body of a loose one an edge asked to end short of the seam ends short of it.
//!   Past it, it is the tolerance.
//! - The surface is continued past each side of its parameter box the grown trim's new curves
//!   cross, as `how` says, by the kernel's one entry for that ([`Surface::extended_sides`]: a
//!   side the surface closes across or that is a point is left, a cone, sphere or torus is
//!   continued as itself whatever the continuity asked, a side refused naming a shorter distance
//!   is continued that far). Which sides is found on the surface continued as itself [`GROWTH`]
//!   times the distance past every side: the trim is grown there first and its new curves
//!   sampled against the box. The sides crossed are continued as far as that. A Tangent or
//!   Curvature trim is then grown again on the surface continued as asked (and on past that as
//!   itself, where only the geodesics that find its corners run). A side the trim is then
//!   found to pass as well is continued too: every trim is refused only if it runs past a side
//!   already continued.
//! - The face is built again on that surface from its loops' 3D curves (its pcurves the face
//!   constructor's drops of them), facing the way the old face did (turned over,
//!   [`face_p1::turn_over`], where the surface's normal turned), and the result is checked
//!   valid.
//!
//! For an intermediate sheet that will be cut to a target, [`extend_closed_cylindrical_rim`]
//! carries a closed planar cylinder rim along its rulings instead. That construction has no
//! geodesic focal limit and uses the same face reconstruction and validity checks.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::curve::geodesic_offset::{
    geodesic_end, geodesic_from, geodesic_offset, geodesic_offset_between, geodesic_run,
    GeodesicError, GeodesicOffset, Overrun, Side,
};
use crate::error::{native_failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::{zone_tol3d, USE_DEFAULT};
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO_PARAM};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::query::curve_surface_gap::{
    curve_surface_gap_bound_over_seams, curves_alongside_gap_bound,
};
use crate::surface::extend::{Continuity, ExtendRefusal, SideExtension};
use crate::surface::side::BoxSide;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p3::{brep_copy_mapped, new_brep};
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p3::{compute_loop_orientation, compute_loop_orientation_3d};
use crate::topology::loopuse::{self, notify_ref};
use crate::topology::{Brep, EdgeId, FaceId, LoopId};
use crate::EntityRef;

use super::{
    build_into, first_crossing, is_straight, loops_of, segment, Built, Grown, NewCurve,
    TrimExtension, Use,
};

const OP: &str = "topology::brep::trim_extend::extend_trim_on_surface";

/// How long, as a multiple of the distance, the geodesics are that a neighbour and the moved
/// edge's ends are carried along to find a corner. A neighbour meeting the moved edge at an
/// angle `a` meets it `distance / sin a` from where it leaves the face, so 2 finds every corner
/// whose neighbour meets the moved edge at 30 degrees or more; the moved edge's end carried on
/// to a neighbour that leans out the same way runs the same length.
pub const REACH: f64 = 2.0;

/// How far past every side of its box, as a multiple of the distance, the surface is continued
/// to grow the trim on: the moved edge lies within the distance of the face across the surface,
/// and each geodesic finding a corner within [`REACH`] times it from there, so `1 + REACH`.
pub const GROWTH: f64 = 1.0 + REACH;

/// Points sampled along each new curve of the grown trim, its ends included (33), to find the
/// sides of the box it crosses: a curve bulging past a side between two samples by less than
/// its sag there, `(L / 32)^2 / (8 r)` for a curve `L` long curving at radius `r`, is missed.
const SAMPLES: u32 = 32;

/// A proved bound on how far `piece` (a moved edge's piece, [`offset_measured`]) strays from `s`
/// over `dom` ([`curve_surface_gap_bound_over_seams`], held to `tol`: past it, infinite), or `None`
/// where it is not enclosed: a kernel that skips its proofs ("Certify geometry" off), a
/// procedural blend (its net, which the bound reads, only approximates the definition it
/// evaluates by), a surface with no net the bound takes, or a piece the bisection cannot
/// close. Each `None` is counted ([`Kernel::moved_edges_unproved`]).
fn moved_edge_gap(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    piece: &BSplineCurve,
    tol: f64,
) -> Result<Option<f64>> {
    let mut own = s;
    while let SurfaceKind::OffsetSurface(o) = own.kind() {
        own = o.base_surface();
    }
    let gap = if k.uncertified() || matches!(own.kind(), SurfaceKind::ProceduralBlend(_)) {
        None
    } else {
        let span = piece.natural_interval();
        curve_surface_gap_bound_over_seams(
            k,
            s,
            dom,
            piece,
            [span.min(), span.max()],
            GAP_BOUND_FLOOR * tol,
            [tol, tol],
            true,
        )?
    };
    if gap.is_none() {
        k.work_counters.add_moved_edge_unproved();
    }
    Ok(gap)
}

/// The fraction of the tolerance below which the proved bound on a moved edge's distance from
/// its surface stops tightening ([`offset_measured`]: the bound is held to the tolerance, so a
/// hundredth of it is the scale asked).
const GAP_BOUND_FLOOR: f64 = 1.0e-2;

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// The grown outer loop: its curves in order, and which of them are new.
struct Trim {
    /// The outer loop's curves, in the loop's order.
    outer: Vec<NewCurve>,
    /// The places in `outer` of the curves made for it (the moved edge, the lengthened
    /// neighbours, the carried and added pieces): where the trim has grown.
    fresh: Vec<usize>,
    /// The curves of `outer` that carry the moved edge on past its own ends.
    run_on: Vec<usize>,
}

impl Trim {
    /// The new curves.
    fn fresh(&self) -> impl Iterator<Item = &Curve> {
        self.fresh
            .iter()
            .filter_map(|&i| self.outer.get(i).map(|c| &c.curve))
    }
}

/// An extension of the trim refused as too long for the face, `refusal` saying why: no
/// distance is named (the route measures none that works; a shorter one may).
fn too_long(refusal: ExtendRefusal) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: None,
    }
}

/// A refusal of the offsets and geodesics as this extension's: an overrun, by its variant, is
/// the distance too long ([`too_long`]: it folds, or leaves the surface); any other is the
/// kernel's as it is.
pub(super) fn overran(e: GeodesicError) -> SolidError {
    match e {
        GeodesicError::Overrun(Overrun::Folds) => too_long(ExtendRefusal::Folds),
        GeodesicError::Overrun(Overrun::Leaves) => too_long(ExtendRefusal::LeavesSurface),
        GeodesicError::Kernel(e) => e,
    }
}

/// Face `f` of `b`, on a curved surface (not a plane: [`super::extend_trim`] grows a plane's
/// trim), with its edge `e` (on its outer loop) moved `distance` outward across the surface
/// and its neighbouring edges carried along their geodesics to meet it, the surface continued
/// past its box as `how` says where the new trim needs it (module docs), as a new one-face body.
/// `b` is unchanged.
///
/// # Errors
///
/// - `ExtendRefused`, naming no distance, for a distance too long for the face: the picked
///   edge's geodesic offset folds over itself (the distance past the edge's radius of curvature
///   on the surface, [`ExtendRefusal::Folds`]); it or a carrying geodesic leaves the surface past
///   a side that cannot be continued ([`ExtendRefusal::LeavesSurface`], both told by
///   their [`Overrun`] variant); the grown trim runs past the surface's continuation
///   ([`ExtendRefusal::PastContinuation`]) or crosses the face's own outline
///   ([`ExtendRefusal::CrossesOutline`]);
/// - `InvalidInput`: a distance not finite and positive; `e` not an edge of `f`'s outer loop;
///   the picked edge's geodesic offset refused otherwise ([`geodesic_offset`]: the surface is
///   singular on its way);
/// - `Unsupported`: a plane, a vertex loop, an outer loop of fewer than three edges, an edge the
///   outer loop runs along twice (a seam), a face whose outer loop does not run round it
///   counter-clockwise about its normal, a picked edge with a corner within it, a neighbour
///   that never meets the moved edge within [`REACH`] times the distance (parallel to it, or at
///   a shallow angle), neighbours that meet the moved edge the wrong way round, a grown trim
///   that the kernel's check refuses; a moved edge proved farther than the body's tolerance
///   from the surface;
/// - `NotConverged`: the offset or a geodesic not within a tenth of the body's tolerance;
/// - those of the extension ([`Surface::extended_sides`], refused past a pole, an apex or a
///   full turn, or a weight that vanishes), of the lifts, the intersections and the face
///   constructor.
pub fn extend_trim_on_surface(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
) -> Result<TrimExtension> {
    trim_on_surface(k, b, f, e, distance, how, true)
}

/// [`extend_trim_on_surface`], but refused as past the surface's continuation where the grown
/// trim passes a side the first look did not tell: for a caller with another route for the face,
/// whose result there stays what it was.
///
/// # Errors
/// Those of [`extend_trim_on_surface`].
pub fn extend_trim_past_the_sides_told(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
) -> Result<TrimExtension> {
    trim_on_surface(k, b, f, e, distance, how, false)
}

/// A closed planar rim on a cylinder, carried along its rulings, for an intermediate sheet
/// that will be cut back to a target. Unlike a distance extension, this does not require a
/// constant-width geodesic band: that band can fold before a perfectly valid target is reached.
/// The rim is translated exactly; its seam lengthens and every other boundary stays put.
///
/// `None` means the geometry is not this construction: a cylinder, one outer loop consisting
/// of two closed rim chains and the two uses of one straight seam, with the picked rim planar
/// and transverse to the axis. A section may be split at the seam or at its curve's start;
/// all its pieces move together. Analytic ellipses and their rational B-spline forms are accepted.
/// This is decided before building, never after a refusal.
///
/// # Errors
/// Those of [`extend_trim_on_surface`], apart from the geodesic offset's folds and convergence.
pub fn extend_closed_cylindrical_rim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
) -> Result<Option<TrimExtension>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let own = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
    let SurfaceKind::Cone(cone) = own.kind() else {
        return Ok(None);
    };
    // Require the analytic cylinder's own axial parameterisation. Merely recognising an
    // arbitrary spline as a cylinder would not prove its box continues along the rulings.
    if cone.semi_angle_deg() != 0.0 {
        return Ok(None);
    }
    let axis = cone.rev().position().z_axis();
    let loops = loops_of(k, b, f)?;
    let [outer] = loops.as_slice() else {
        return Ok(None);
    };
    let Some(at) = outer.iter().position(|u| u.edge == e) else {
        return Ok(None);
    };
    let picked = outer
        .get(at)
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked rim"))?;
    // A trim or a record round trip can keep an exact conic as its rational B-spline.
    // Read its plane from the whole control hull, not from the stored curve kind or a
    // few points. Translating along the axis preserves every point's cylinder equation;
    // transversality makes the rim a section across the rulings, with no focal limit.
    let normal = match picked.curve.kind() {
        CurveKind::Ellipse(ellipse) => ellipse.position().z_axis(),
        CurveKind::BSpline(spline) => {
            let plane = spline.is_planar(b.tolerance())?;
            if !plane.is_planar {
                return Ok(None);
            }
            plane.normal
        }
        _ => return Ok(None),
    };
    if normal.dot(axis) == 0.0 {
        return Ok(None);
    }
    let Some(rim) = rim_on_seam(k, b, outer, at, axis)? else {
        return Ok(None);
    };
    let point = picked.start(k)?;
    for u in &rim.uses {
        if !matches!(
            u.curve.kind(),
            CurveKind::Ellipse(_) | CurveKind::BSpline(_)
        ) {
            return Ok(None);
        }
        if u.edge != e {
            // A spline pseudo box can return a scaled normal. Failure to establish its
            // unit plane leaves this representation on the existing trim-extension route.
            let Ok(normal) = normal.unitize() else {
                return Ok(None);
            };
            if !u
                .curve
                .is_on_plane(k, point, normal, b.tolerance(), Some(&u.interval))?
                .on_plane
            {
                return Ok(None);
            }
        }
    }
    // The seam's incoming use points from the retained face towards the rim. The exact
    // cylinder's axis supplies the translation, independent of the seam's parameterisation.
    let axis = if rim.before.direction(k, true)?.dot(axis) > 0.0 {
        axis
    } else {
        -axis
    };
    let old_same = match fp2::upward_faceuse(b, f)? {
        Some(fu) => b.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };
    winds_left(k, b, f, old_same)?;
    // On a cylinder, the closed direction is left alone and each open end grows along the
    // axis by distance. This encloses the translated rim as a whole, without sampling which
    // box sides it crosses. Extra support below the retained trim adds no face area.
    let on = grown(k, own, &BoxSide::ALL, Continuity::Natural, distance)?;
    let trim = translated_rim(k, outer, &rim, axis * distance)?;
    build_curved_trim(k, own, loops, at, on, trim, b.tolerance(), old_same).map(Some)
}

/// The complete rim between two uses of an axial seam, in loop order.
struct Rim<'a> {
    uses: Vec<&'a Use>,
    before: &'a Use,
    after_index: usize,
}

/// Find the chart seam, then the chain containing the pick. Closure is vertex identity,
/// not coincidence of sampled points: a plane section's own start can split a closed rim
/// into several open edges. A seam has two opposite uses; every rim edge has just one.
fn rim_on_seam<'a>(
    k: &Kernel,
    b: &Brep,
    outer: &'a [Use],
    at: usize,
    axis: Vec3,
) -> Result<Option<Rim<'a>>> {
    let Some((a, seam)) = outer
        .iter()
        .enumerate()
        .find(|(_, u)| outer.iter().filter(|v| v.edge == u.edge).count() == 2)
    else {
        return Ok(None);
    };
    let Some((z, mate)) = outer
        .iter()
        .enumerate()
        .skip(a + 1)
        .find(|(_, u)| u.edge == seam.edge)
    else {
        return Ok(None);
    };
    if at == a
        || at == z
        || z - a <= 1
        || outer.len() - (z - a) <= 1
        || seam.same == mate.same
        || !is_straight(&seam.curve, b.tolerance())?
        || (seam.end(k)? - seam.start(k)?).cross(axis).length() > b.tolerance()
        || outer
            .iter()
            .any(|u| u.edge != seam.edge && outer.iter().filter(|v| v.edge == u.edge).count() != 1)
    {
        return Ok(None);
    }
    let (before, after, after_index, count) = if a < at && at < z {
        (seam, mate, z, z - a - 1)
    } else {
        (mate, seam, a, outer.len() - (z - a) - 1)
    };
    let before_index = if after_index == z { a } else { z };
    let uses: Vec<_> = outer
        .iter()
        .cycle()
        .skip(before_index + 1)
        .take(count)
        .collect();
    let ends = |u: &Use| -> Result<_> {
        let [a, z] = b.edge(u.edge)?.vertices;
        Ok(if u.same { (a, z) } else { (z, a) })
    };
    let (_, start) = ends(before)?;
    let (stop, _) = ends(after)?;
    let mut end = start;
    for u in &uses {
        let (a, z) = ends(u)?;
        if a != end {
            return Ok(None);
        }
        end = z;
    }
    if uses.is_empty() || start != stop || end != start {
        return Ok(None);
    }
    Ok(Some(Rim {
        uses,
        before,
        after_index,
    }))
}

/// [`extend_trim_on_surface`]; `further`: a side the first look did not tell is continued too.
fn trim_on_surface(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
    further: bool,
) -> Result<TrimExtension> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let own = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?
        .clone();
    if own.reaches_past_trims() {
        return Err(unsupported(
            "a plane, whose trim grows within the plane (`extend_trim`)",
        ));
    }
    let tol = b.tolerance();
    let whole = own.natural_uv_domain_with_nurb(k)?;
    let loops = loops_of(k, b, f)?;
    let outer = loops
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    let Some(at) = outer.iter().position(|u| u.edge == e) else {
        return Err(SolidError::invalid_input(
            OP,
            "an edge not on the face's outer loop",
        ));
    };
    if outer.iter().filter(|u| u.edge == e).count() > 1 {
        return Err(unsupported(
            "an edge the outer loop runs along twice (a seam): the face lies on both its sides",
        ));
    }
    if outer.len() < 3 {
        return Err(unsupported("an outer loop of fewer than three edges"));
    }
    // the face's side: its upward use's sense against the surface's normal
    let old_same = match fp2::upward_faceuse(b, f)? {
        Some(fu) => b.faceuse(fu)?.orientation == OrientType::Same,
        None => true,
    };
    // the face lies to its outer loop's left about the surface's normal where the loop winds
    // counter-clockwise about it
    let left = winds_left(k, b, f, old_same)?;

    // the sides the grown trim crosses, found on the surface continued as itself
    let probe = grown(
        k,
        &own,
        &BoxSide::ALL,
        Continuity::Natural,
        GROWTH * distance,
    )?;
    let trial = trimmed(k, &probe, &own, &whole, outer, at, distance, left, tol)?;
    let crossed = sides_crossed(k, &own, &whole, trial.fresh(), tol)?;
    let (on, trim) = if crossed.is_empty() {
        // within the box the continued surface is the face's own, bit for bit
        (own.clone(), trial)
    } else {
        // each side crossed continued as asked as far as the probe's
        let mut sides = crossed;
        loop {
            let on = grown(k, &own, &sides, how, GROWTH * distance)?;
            // continued as itself, the surface past the sides crossed is the probe's
            let again = if how == Continuity::Natural {
                None
            } else {
                // the geodesics the corners are found on run on past it: there the surface
                // continued on as itself (the face does not reach it)
                let work = grown(
                    k,
                    &on,
                    &BoxSide::ALL,
                    Continuity::Natural,
                    GROWTH * distance,
                )?;
                Some(trimmed(
                    k, &work, &own, &whole, outer, at, distance, left, tol,
                )?)
            };
            let on_whole = on.natural_uv_domain_with_nurb(k)?;
            let fresh = again.as_ref().unwrap_or(&trial).fresh();
            let past = sides_crossed(k, &on, &on_whole, fresh, tol)?;
            if past.is_empty() {
                break (on, again.unwrap_or(trial));
            }
            // past a side already continued: the continuation is too short. Another side is
            // one the first look could not tell ([`sides_crossed`]), continued too
            if !further || past.iter().any(|side| sides.contains(side)) {
                return Err(too_long(ExtendRefusal::PastContinuation));
            }
            sides.extend(past);
        }
    };
    build_curved_trim(k, &own, loops, at, on, trim, tol, old_same)
}

/// Rebuilds either moving trim on its continued support, with the source's orientation and
/// attributes mapped by its edges. The geometric and topology checks are common to both.
#[allow(clippy::too_many_arguments)]
fn build_curved_trim(
    k: &mut Kernel,
    own: &Surface,
    loops: Vec<Vec<Use>>,
    at: usize,
    on: Surface,
    trim: Trim,
    tol: f64,
    old_same: bool,
) -> Result<TrimExtension> {
    let outer = loops
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    let whole = own.natural_uv_domain_with_nurb(k)?;
    if crosses_itself(k, &trim, tol)? {
        return Err(too_long(ExtendRefusal::CrossesOutline));
    }

    // the face facing the way the old one did: its upward use's sense against the surface's
    // normal, as the old face's was against the old surface's
    let middle = middle_of(k, outer.get(at))?;
    let flip = normal_at(k, &on, &on.natural_uv_domain_with_nurb(k)?, middle)?
        .dot(normal_at(k, own, &whole, middle)?)
        < 0.0;

    let picked = outer
        .get(at)
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?
        .edge;
    let run_on = trim.run_on.into_iter().map(|i| (picked, i)).collect();
    let mut curves = trim.outer;
    let mut counts = vec![curves.len()];
    for l in loops.into_iter().skip(1) {
        counts.push(l.len());
        for u in l {
            curves.push(NewCurve {
                from: Some(u.edge),
                orientation: u.orientation(),
                curve: u.curve,
            });
        }
    }
    let domain = on.natural_uv_domain_with_nurb(k)?;
    let g = Grown {
        surface: on,
        domain,
        counts,
        curves,
        run_on,
        tol,
    };
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(tol);
    let Built {
        face,
        edges,
        added,
        run_on,
    } = build_into(k, &mut nb, g)?;
    // built facing the surface's normal (`build_into`): turned over (its surface's u and v
    // swapped) where that is not the way the old face faced
    if old_same == flip {
        face_p1::turn_over(k, &mut nb, face)?;
        nb.refresh_cached_topology();
    }
    let check = check_brep_with_keys(k, &mut nb, CheckLevel::Level2, &notify_ref)?;
    if !check.is_valid() {
        return Err(unsupported(
            "the extended trim crosses the face's other edges or is not valid",
        ));
    }
    Ok(TrimExtension {
        brep: nb,
        face,
        edges,
        added,
        run_on,
    })
}

/// The two closed rims and their seam, with the picked rim translated by `shift`. Eligibility
/// is established by [`extend_closed_cylindrical_rim`]; the other rim is kept verbatim.
fn translated_rim(k: &Kernel, outer: &[Use], rim: &Rim<'_>, shift: Vec3) -> Result<Trim> {
    let mut trim = Trim {
        outer: Vec::new(),
        fresh: Vec::new(),
        run_on: Vec::new(),
    };
    // Start at the retained rim, as for a one-edge rim. Keep every source edge, including
    // subdivision vertices, so both the face constructor and the history see the full chain.
    for u in outer
        .iter()
        .cycle()
        .skip(rim.after_index + 1)
        .take(outer.len())
    {
        let moved = rim.uses.iter().any(|v| v.edge == u.edge);
        let c = if u.edge == rim.before.edge {
            let (a, z) = if u.same == rim.before.same {
                (u.start(k)?, u.end(k)? + shift)
            } else {
                (u.start(k)? + shift, u.end(k)?)
            };
            let mut c = segment(a, z)?;
            c.from = Some(u.edge);
            c
        } else {
            let mut curve = u.curve.copy(k)?;
            if moved {
                curve.transform(k, &Axis2Placement::new(shift, Vec3::X, Vec3::Y), None)?;
            }
            NewCurve {
                from: Some(u.edge),
                curve,
                orientation: u.orientation(),
            }
        };
        if moved || u.edge == rim.before.edge {
            trim.fresh.push(trim.outer.len());
        }
        trim.outer.push(c);
    }
    Ok(trim)
}

/// The point halfway along use `u`'s interval.
fn middle_of(k: &Kernel, u: Option<&Use>) -> Result<Point3> {
    let u = u.ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    u.curve.evaluate_point(k, u.interval.evaluate(0.5))
}

/// The foot of `p` on `s` over `dom`.
fn foot(k: &Kernel, s: &Surface, dom: &Extent2d, p: Point3) -> Result<(Point2, f64)> {
    let d = s.drop_point::<NoObject>(k, p, dom, &DropPointOptions::default())?;
    if !d.success {
        return Err(unsupported(
            "a point of the trim with no foot on its surface",
        ));
    }
    Ok((d.result_uv, d.gap))
}

/// `S_u` and `S_v` at `uv`.
fn tangents(k: &Kernel, s: &Surface, uv: Point2) -> Result<(Vec3, Vec3)> {
    let d = s.evaluate(k, uv, 1, 1, EvaluateFlags::default())?;
    let at = |i: usize, j: usize| -> Result<Vec3> {
        d.get(i)
            .and_then(|r| r.get(j))
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "a surface's derivatives"))
    };
    Ok((at(1, 0)?, at(0, 1)?))
}

/// The unit normal `S_u x S_v` of `s` (over `dom`) at the foot of `p`.
pub(super) fn normal_at(k: &Kernel, s: &Surface, dom: &Extent2d, p: Point3) -> Result<Vec3> {
    let (uv, _) = foot(k, s, dom, p)?;
    let (su, sv) = tangents(k, s, uv)?;
    su.cross(sv)
        .unitize()
        .map_err(|_| unsupported("a surface singular at the picked edge"))
}

/// Whether face `f`'s outer loop, as its upward use runs it, winds counter-clockwise about its
/// surface's normal `S_u x S_v` (the kernel's [`compute_loop_orientation_3d`] of the loop's
/// primary use, read for the upward use's): the face then lies to the loop's left about it.
/// `old_same`: the upward use runs with the surface's normal. A face is valid only with its
/// outer loop counter-clockwise about its own normal (the upward use's); any other is refused.
///
/// The walk along the loop's curves can't tell where the loop goes round a point the surface closes
/// to (a cone's, a dome's top: every parameter there is one point, and the walk comes back a turn
/// away from its start). The edges' trims in the surface's parameters can, each made on its own side
/// of the seam: they are read, or made, on a copy.
pub(super) fn winds_left(k: &Kernel, b: &Brep, f: FaceId, old_same: bool) -> Result<bool> {
    // the outer loop, and whether its primary use is of the face's upward side
    let outer = |b: &Brep, f: FaceId| -> Result<(LoopId, bool)> {
        let l = *fp2::outer_loops(b, f)?
            .first()
            .ok_or_else(|| SolidError::invalid_input(OP, "a face without an outer loop"))?;
        let (primary, _) = loopuse::loop_loopuses(b, l)?;
        let upward = fp2::upward_faceuse(b, f)?;
        let on_upward = upward.is_some() && loopuse::faceuse(b, primary)? == upward;
        Ok((l, on_upward))
    };
    let (l, mut on_upward) = outer(b, f)?;
    let mut runs = compute_loop_orientation_3d(k, b, f, l, None)?;
    if runs == OrientType::Unknown {
        let (mut copy, map) = brep_copy_mapped(&mut k.metadata_view(&k.context), b)?;
        if let Some(EntityRef::Face(f)) = map.get_at(Some(EntityRef::Face(f)))? {
            let (l, primary) = outer(&copy, f)?;
            on_upward = primary;
            runs = compute_loop_orientation(k, &mut copy, f, l, None, false)?;
        }
    }
    let ccw = match runs {
        OrientType::Same => on_upward,
        OrientType::Opposite => !on_upward,
        OrientType::Unknown => {
            return Err(unsupported(
                "a face whose outer loop's winding round it cannot be decided",
            ))
        }
    };
    if ccw != old_same {
        return Err(unsupported(
            "a face whose outer loop does not run round it counter-clockwise about its normal",
        ));
    }
    Ok(ccw)
}

/// `s` continued past each side of `sides` by `distance` as `how` says, by the kernel's one
/// entry for it ([`Surface::extended_sides`]: a side that closes or is a point left, a cone,
/// sphere or torus continued by its own net); where it refuses naming a shorter distance every
/// side reaches, continued that far (the grown trim is checked against it). An analytic source
/// (a plane, cone, sphere, torus, surface of revolution or extrusion, a ball patch, or an
/// offset of one) is given back its analytic kind where it has one
/// ([`Surface::copy_and_add_analytics`], as the extension past a whole side is). Any other (a
/// B-spline) is given back as extended: the recogniser only samples it
/// ([`crate::surface::plane::Plane::is_nurb_surface_plane`]'s ten points, a 7 by 7 grid of
/// parameters), so a spline with a bump between the samples would come back a plane without it.
pub(super) fn grown(
    k: &Kernel,
    s: &Surface,
    sides: &[BoxSide],
    how: Continuity,
    distance: f64,
) -> Result<Surface> {
    let e = match s.extended_sides(k, sides, how, distance) {
        Ok(e) => e,
        Err(SolidError::ExtendRefused {
            distance: Some(reach),
            ..
        }) if reach > 0.0 && reach < distance => s.extended_sides(k, sides, how, reach)?,
        Err(e) => return Err(e),
    };
    if analytic_source(s)
        && e.sides
            .iter()
            .any(|x| matches!(x, SideExtension::Extended(_) | SideExtension::UpToLimit(_)))
    {
        e.surface.copy_and_add_analytics(k)
    } else {
        Ok(e.surface)
    }
}

/// Whether `s` is of an analytic kind ([`grown`]): a plane, cone, sphere, torus, surface of
/// revolution or extrusion, a ball patch (a sphere's), or an offset of one.
fn analytic_source(s: &Surface) -> bool {
    match s.kind() {
        SurfaceKind::Plane(_)
        | SurfaceKind::Cone(_)
        | SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::SurfOfRevolution(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::BallPatch(_) => true,
        SurfaceKind::OffsetSurface(o) => analytic_source(o.base_surface()),
        SurfaceKind::BSpline(_)
        | SurfaceKind::ProceduralBlend(_)
        | SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_) => false,
    }
}

/// The sides of `s`'s box `whole` that the points of `curves` pass: a point's foot on `s` over
/// the box past a side by more than the tolerance (in that side's parameter), or on the side
/// with the point more than the tolerance out across it (along the surface's derivative across
/// the side, outward). Distances across a side are measured square to the side: along the part
/// of the derivative across it square to the derivative along it (on a skewed parameterisation
/// the whole derivative runs partly along the side, and would read a point out across it as
/// nearer).
///
/// A point past a corner of a skewed box can have its foot on one of the two sides only, the
/// other then not told: it shows once that side is continued.
fn sides_crossed<'a>(
    k: &Kernel,
    s: &Surface,
    whole: &Extent2d,
    curves: impl Iterator<Item = &'a Curve>,
    tol: f64,
) -> Result<Vec<BoxSide>> {
    let mut crossed: Vec<BoxSide> = Vec::new();
    for c in curves {
        let ivl = c.natural_interval();
        for i in 0..=SAMPLES {
            let p = c.evaluate_point(k, ivl.evaluate(f64::from(i) / f64::from(SAMPLES)))?;
            let (uv, _) = foot(k, s, whole, p)?;
            let (su, sv) = tangents(k, s, uv)?;
            let off = p - s.evaluate_point(k, uv)?;
            for side in BoxSide::ALL {
                let (x, d, along) = if side.is_u() {
                    (uv.x, su, sv)
                } else {
                    (uv.y, sv, su)
                };
                let a2 = along.dot(along);
                let d = if a2 > 0.0 {
                    d - along * (d.dot(along) / a2)
                } else {
                    d
                };
                let speed = d.length();
                let bound = side.at(whole);
                let (past, out) = if side.is_high() {
                    (x - bound, off.dot(d))
                } else {
                    (bound - x, -off.dot(d))
                };
                let eps = if speed > 0.0 { tol / speed } else { 0.0 };
                let across = speed > 0.0 && out > tol * speed;
                if (past > eps || (past > -eps && across)) && !crossed.contains(&side) {
                    crossed.push(side);
                }
            }
        }
    }
    Ok(crossed)
}

/// Whether a new curve of the grown outer loop crosses another of its curves anywhere but at an
/// end the two share (the loop's own corners), the two uses of one edge (a seam) apart.
fn crosses_itself(k: &Kernel, trim: &Trim, tol: f64) -> Result<bool> {
    let ends = |c: &Curve| -> Result<[Point3; 2]> {
        let ivl = c.natural_interval();
        Ok([
            c.evaluate_point(k, ivl.min())?,
            c.evaluate_point(k, ivl.max())?,
        ])
    };
    // within ten of the tolerance, as the face constructor merges the loop's vertices
    let near = |p: Point3, q: Point3| (p - q).length() <= 10.0 * tol;
    for &i in &trim.fresh {
        let Some(a) = trim.outer.get(i) else { continue };
        let ea = ends(&a.curve)?;
        for (j, c) in trim.outer.iter().enumerate() {
            // each pair of new curves once; a seam's two uses are one edge
            if j == i
                || (j < i && trim.fresh.contains(&j))
                || (a.from.is_some() && a.from == c.from)
            {
                continue;
            }
            let ec = ends(&c.curve)?;
            let shared: Vec<Point3> = ea
                .iter()
                .filter(|p| ec.iter().any(|q| near(**p, *q)))
                .copied()
                .collect();
            let found = match intersect_curves(k, &a.curve, &c.curve, true) {
                Ok(found) => found,
                Err(e)
                    if matches!(
                        e.intersect_failure(),
                        Some(crate::error::intersect::IntersectFailure::NoIntersection)
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            };
            let points = found.points.unwrap_or_default();
            if points.iter().any(|p| !shared.iter().any(|q| near(*p, *q))) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The geodesic from `from` along `d` on `s` (over `dom`), `reach` long, within a tenth of `tol`
/// ([`geodesic_from`]): on its own arc length from 0.
pub(super) fn geodesic(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    from: Point3,
    d: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Curve> {
    settled(
        geodesic_from(k, s, dom, from, d, reach, 0.1 * tol).map_err(overran)?,
        tol,
    )
}

/// The geodesic `g`, where it is within a tenth of `tol`.
fn settled(g: GeodesicOffset, tol: f64) -> Result<Curve> {
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(g.worst <= 0.1 * tol) {
        // the geodesic is not within a tenth of the tolerance
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(g.stations).unwrap_or(u32::MAX),
        });
    }
    Ok(g.curve)
}

/// [`geodesic`] read off one integration ([`geodesic_run`]): what a pull-back carries its edge on
/// by. (What a face is grown by keeps [`geodesic`]: its curves are saved, to the last digit.)
pub(super) fn geodesic_carried(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    from: Point3,
    d: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Curve> {
    settled(
        geodesic_run(k, s, dom, from, d, reach, 0.1 * tol).map_err(overran)?,
        tol,
    )
}

/// `c` over `[0, to]`.
fn piece(k: &Kernel, c: &Curve, to: f64) -> Result<Curve> {
    let mut c = c.copy(k)?;
    let mut ivl = Extent1d::from_raw(c.natural_interval().min(), to);
    c.trim(k, &mut ivl, TrimMode::Silent)?;
    Ok(c)
}

/// One end of the grown trim: where the carried neighbour meets the moved edge (its parameter
/// on the moved edge there, `None` where it meets the moved edge's own carried end), the
/// neighbour's carried piece (run from the neighbour's end) and the piece the moved edge is
/// carried on by (run from its end), if any.
struct Corner {
    point: Point3,
    t: Option<f64>,
    carried: Curve,
    added: Option<Curve>,
}

/// The corner where the neighbour ending at `from`, carried along its geodesic in direction `d`
/// (`reach` long), first meets the moved edge `moved` carried on past its end `end` (at its
/// parameter `end_t`) along its geodesic in direction `away` (its direction there, pointing away
/// from it). One corner, found where the geometry puts it: the moved edge's end itself where it
/// lies on the neighbour's line (within the tolerance: the line touches the moved edge's end,
/// which the intersector need not report as a crossing); else where the line crosses the moved
/// edge; else where it crosses the moved edge's continuation, which leaves its end away from it,
/// the moved edge then carried on to the corner by a new edge. On a plane the geodesics are the
/// straight lines [`super::extend_trim`] carries along; on a cylinder or cone its rulings and
/// helices.
#[allow(clippy::too_many_arguments)]
fn corner(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    from: Point3,
    d: Vec3,
    moved: &Curve,
    (end, end_t): (Point3, f64),
    away: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Corner> {
    let line = geodesic(k, s, dom, from, d, reach, tol)?;
    let dropped = line.drop_point(
        k,
        &line.natural_interval(),
        end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success && dropped.distance <= tol && dropped.parameter > tol {
        return Ok(Corner {
            point: end,
            t: Some(end_t),
            carried: piece(k, &line, dropped.parameter)?,
            added: None,
        });
    }
    if let Some((p, t, along)) = first_crossing(k, &line, moved, from, tol)? {
        return Ok(Corner {
            point: p,
            t: Some(t),
            carried: piece(k, &line, along)?,
            added: None,
        });
    }
    let on = geodesic(k, s, dom, end, away, reach, tol)?;
    let Some((p, t_on, along)) = first_crossing(k, &line, &on, from, tol)? else {
        return Err(unsupported(
            "a neighbouring edge carried along its tangent never meets the moved edge",
        ));
    };
    // the neighbour meets the moved edge at its end (within the tolerance): the corner is the end
    if (p - end).length() <= tol || t_on <= tol {
        return Ok(Corner {
            point: end,
            t: Some(end_t),
            carried: piece(k, &line, along)?,
            added: None,
        });
    }
    Ok(Corner {
        point: p,
        t: None,
        carried: piece(k, &line, along)?,
        added: Some(piece(k, &on, t_on)?),
    })
}

/// `crossing` of `line` and `piece` ([`first_crossing`]: the point, its parameter on the piece and
/// on the line), its point on both within the tolerance. The search gives a crossing close to an
/// end of the piece as that end, and an end that stops a little short of the line as one too: the
/// point is then taken from one curve to the other in turn, onto the nearest point of each, which
/// settles where the two cross. `None` where they do not, the piece stopping short.
fn on_both(
    k: &Kernel,
    line: &Curve,
    piece: &Curve,
    crossing: (Point3, f64, f64),
    tol: f64,
) -> Result<Option<(Point3, f64, f64)>> {
    let within = 0.01 * tol;
    let (mut point, mut t, mut along) = crossing;
    let mut apart = (piece.evaluate_point(k, t)? - point).length();
    let nearest = |c: &Curve, p: Point3| {
        let ivl = c.natural_interval();
        c.drop_point(k, &ivl, p, None, within, None, SolverOperation::Minimize)
    };
    for _ in 0..SETTLING {
        if apart <= within {
            break;
        }
        let on_piece = nearest(piece, point)?;
        if !on_piece.success {
            break;
        }
        t = on_piece.parameter;
        let there = piece.evaluate_point(k, t)?;
        let on_line = nearest(line, there)?;
        if !on_line.success {
            break;
        }
        along = on_line.parameter;
        point = line.evaluate_point(k, along)?;
        apart = (there - point).length();
    }
    Ok((apart <= tol).then_some((point, t, along)))
}

/// The most times [`on_both`] takes a point from one curve to the other. Each time leaves the
/// square of the cosine of the angle they cross at of the way still to go: 64 settle a crossing
/// at 45 degrees far below any tolerance, and one at 30 degrees from a millimetre to 1e-8.
const SETTLING: usize = 64;

/// `pieces`, a rim all the way round moved outward ([`offset_pieces`]) across `s` (over `dom`), cut
/// open where the seam carried on (`line`, from the seam's end `from`) crosses it, instead of at
/// its own ends (both at `end`): the closed curve started and ended there, each piece proved on
/// the surface ([`proved_on`]), the point, and the seam's carried piece. A point of a rim that
/// slants across the seam moves square to the rim, so to one side of the seam: the moved rim's
/// ends lie off the seam, and the seam crosses it once, a little way along from them. `None`
/// where the seam carried on passes the ends themselves (a rim square to its seam there, nothing
/// to cut again) or never meets the moved rim, or where the moved rim does not close.
#[allow(clippy::too_many_arguments)]
fn cut_at_seam(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    pieces: &[BSplineCurve],
    end: Point3,
    line: &Curve,
    from: Point3,
    tol: f64,
) -> Result<Option<(Curve, Point3, Curve)>> {
    let dropped = line.drop_point(
        k,
        &line.natural_interval(),
        end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    if dropped.success && dropped.distance <= tol && dropped.parameter > tol {
        return Ok(None);
    }
    let (Some(first), Some(last)) = (pieces.first(), pieces.last()) else {
        return Ok(None);
    };
    let start = first.evaluate_point(first.natural_interval().min())?;
    if (last.evaluate_point(last.natural_interval().max())? - start).length() > tol {
        return Ok(None);
    }
    // the crossing nearest the seam's end, and the piece it is on
    let mut crossing: Option<(usize, (Point3, f64, f64))> = None;
    for (i, piece) in pieces.iter().enumerate() {
        let piece = Curve::from(piece.clone());
        let Some(c) = first_crossing(k, line, &piece, from, tol)? else {
            continue;
        };
        let Some(c) = on_both(k, line, &piece, c, tol)? else {
            continue;
        };
        if crossing.is_none_or(|(_, (_, _, along))| c.2 < along) {
            crossing = Some((i, c));
        }
    }
    let Some((at, (point, t, along))) = crossing else {
        return Ok(None);
    };
    let Some(cut) = pieces.get(at) else {
        return Ok(None);
    };
    let ivl = cut.natural_interval();
    // the part of the cut piece over `[a, z]`; none where it is no longer than a point (the
    // crossing at a joint between two pieces, within the tolerance)
    let part = |a: f64, z: f64| -> Result<Option<BSplineCurve>> {
        let whole = Curve::from(cut.clone());
        if (whole.evaluate_point(k, a)? - whole.evaluate_point(k, z)?).length() <= tol {
            return Ok(None);
        }
        let mut c = whole;
        c.trim(k, &mut Extent1d::from_raw(a, z), TrimMode::Silent)?;
        match c.kind() {
            CurveKind::BSpline(c) => Ok(Some(c.clone())),
            _ => Err(unsupported("a geodesic offset that is not a B-spline")),
        }
    };
    let mut round: Vec<BSplineCurve> = Vec::new();
    round.extend(part(t, ivl.max())?);
    round.extend(pieces.iter().skip(at + 1).cloned());
    round.extend(pieces.iter().take(at).cloned());
    round.extend(part(ivl.min(), t)?);
    // cut there, no piece runs across the seam, past the side of the surface's box it lies on
    for piece in &round {
        proved_on(k, s, dom, piece, tol)?;
    }
    if round.is_empty() {
        return Ok(None);
    }
    Ok(Some((joined(round)?, point, piece(k, line, along)?)))
}

/// Whether a moved edge is proved on its surface as it is made ([`offset_pieces`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Proof {
    /// It is.
    Now,
    /// It is only tried: read at its spans' middles and no more, for a search that proves what it
    /// settles on.
    Later,
    /// It is read at the quarter points too, and its pieces are proved by the caller
    /// ([`proved_on`]), once it is known where they are cut.
    ByCaller,
}

/// `curve` over `ivl` offset `distance` along `s` (over `dom`) to `side` ([`geodesic_offset`]),
/// within a tenth of `tol` (measured at each span's middle and quarter points against the
/// geodesics shot there, [`geodesic_offset_between`]: not proved), and each piece whose distance
/// from `s` is enclosed ([`moved_edge_gap`]) proved within `tol` of it over its whole length: the
/// face is built again from it, so a piece proved off the surface between the points measured
/// is refused (one not enclosed is taken on the measured gaps, and counted): piece by piece between
/// the curve's interior knots, each piece interpolated on its own, joined end to end on the
/// curve's own parameters. At every knot, not only where the curve is at most once
/// differentiable (a rational circle's quarters, a cubic fit's Hermite joints): an interpolating
/// cubic does not converge across a jump in the curve's second derivative, and across a jump in
/// its third (a cubic's simple knot, the surface's knot line the edge lies on) it converges too
/// slowly to reach a tenth of the tolerance (#32916: a fit-point loft's edge, its six simple knots
/// in one piece, still 1.1e-5 off at 1025 stations against a stop of 1e-6; split at them, each
/// piece within 1.4e-7 at 257). A knot within the tolerance of an end of `ivl` (along the curve)
/// makes no piece.
/// Where two pieces' offsets do not meet within the tolerance the curve turns at the knot (a
/// corner, the offsets `2 d sin(a / 2)` apart for a turn `a`): refused.
///
/// Gives the offset with the farthest it measured the offset from the geodesics' own ends;
/// with [`Proof::Later`], neither read between the middles nor proved on the surface.
#[allow(clippy::too_many_arguments)]
pub(super) fn offset_measured(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    curve: &Curve,
    ivl: &Extent1d,
    distance: f64,
    side: Side,
    tol: f64,
    proof: Proof,
) -> Result<(Curve, f64)> {
    let (pieces, worst) = offset_pieces(k, s, dom, curve, ivl, distance, side, tol, proof)?;
    Ok((joined(pieces)?, worst))
}

/// [`offset_measured`]'s pieces, before they are joined, and the farthest it measured them.
#[allow(clippy::too_many_arguments)]
fn offset_pieces(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    curve: &Curve,
    ivl: &Extent1d,
    distance: f64,
    side: Side,
    tol: f64,
    proof: Proof,
) -> Result<(Vec<BSplineCurve>, f64)> {
    let breaks = breaks_of(k, curve, ivl, tol)?;
    let mut pieces: Vec<BSplineCurve> = Vec::new();
    let mut worst = 0.0_f64;
    for w in breaks.windows(2) {
        let [a, z] = w else { continue };
        // the piece on its own (its ends the curve's ends: at a knot where the curve turns,
        // each piece's tangent there is its own side's)
        let mut part = curve.copy(k)?;
        let mut span = Extent1d::from_raw(*a, *z);
        part.trim(k, &mut span, TrimMode::Silent)?;
        let off =
            geodesic_offset(k, s, dom, &part, &span, distance, side, 0.1 * tol).map_err(overran)?;
        // read at the spans' quarter points too, not only their middles
        let between = if proof == Proof::Later {
            0.0
        } else {
            geodesic_offset_between(k, s, dom, &part, &off, distance, side, 0.1 * tol)
                .map_err(overran)?
        };
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(off.worst.max(between) <= 0.1 * tol) {
            // the offset is not within a tenth of the tolerance
            return Err(SolidError::NotConverged {
                operation: OP,
                iterations: u32::try_from(off.stations).unwrap_or(u32::MAX),
            });
        }
        worst = worst.max(off.worst).max(between);
        let CurveKind::BSpline(piece) = off.curve.kind() else {
            return Err(unsupported("a geodesic offset that is not a B-spline"));
        };
        if proof == Proof::Now {
            proved_on(k, s, dom, piece, tol)?;
        }
        pieces.push(piece.clone());
    }
    meet(&pieces, tol)?;
    Ok((pieces, worst))
}

/// [`offset_measured`]'s curve alone, proved as it is made.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn offset_by_pieces(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    curve: &Curve,
    ivl: &Extent1d,
    distance: f64,
    side: Side,
    tol: f64,
) -> Result<Curve> {
    offset_measured(k, s, dom, curve, ivl, distance, side, tol, Proof::Now).map(|(c, _)| c)
}

/// The ends of the pieces the offset of `curve` over `ivl` is made in ([`offset_measured`]): its
/// own, and each knot of the curve's own form between (a conic's are its rational quarters'),
/// farther than `tol` along the curve from either end. One that cannot be read is a failure, not a
/// curve without joints.
pub(super) fn breaks_of(k: &Kernel, curve: &Curve, ivl: &Extent1d, tol: f64) -> Result<Vec<f64>> {
    let mut breaks = vec![ivl.min()];
    let (knots, _) = curve.knots(k, Some(ivl))?;
    for kn in knots {
        // every interior knot: an interpolating cubic converges to the offset only on either
        // side of a jump in any of its first three derivatives
        if !(kn > ivl.min() && kn < ivl.max()) {
            continue;
        }
        // farther than the tolerance from either end along the curve (its speed there times
        // the parameter between): nearer, the piece would be no longer than a point
        let speed = curve
            .evaluate(k, kn, 1, false, true)?
            .get(1)
            .map_or(0.0, |d| d.length());
        if (kn - ivl.min()) * speed > tol && (ivl.max() - kn) * speed > tol {
            breaks.push(kn);
        }
    }
    breaks.push(ivl.max());
    Ok(breaks)
}

/// The offsets `pieces` of one curve's pieces, in its order, joined into one.
///
/// # Errors
///
/// `Unsupported` where two that follow one another end more than `tol` apart (the curve turns
/// between them); that of the join.
pub(super) fn end_to_end(pieces: Vec<BSplineCurve>, tol: f64) -> Result<Curve> {
    meet(&pieces, tol)?;
    joined(pieces)
}

/// Refuses `pieces` where two that follow one another end more than `tol` apart ([`end_to_end`]).
fn meet(pieces: &[BSplineCurve], tol: f64) -> Result<()> {
    // consecutive pieces meet: each is within a tenth of the tolerance of the offset's own ends,
    // which meet where the curve is smooth
    for w in pieces.windows(2) {
        let [a, z] = w else { continue };
        let (p, q) = (
            a.evaluate_point(a.natural_interval().max())?,
            z.evaluate_point(z.natural_interval().min())?,
        );
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !((p - q).length() <= tol) {
            return Err(unsupported(
                "the picked edge turns at a corner within it: its offsets either side do not meet",
            ));
        }
    }
    Ok(())
}

/// Refuses `piece` of a moved edge where it is proved farther than `tol` from `s`: the face is
/// built again from this curve, so it is held within the tolerance of the surface all along, not
/// only where it was measured (a bump of the surface between the stations and the points read
/// leaves an interpolant through them off it there). Where the gap cannot be enclosed the piece
/// is taken on the measured gaps.
fn proved_on(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    piece: &BSplineCurve,
    tol: f64,
) -> Result<()> {
    if moved_edge_gap(k, s, dom, piece, tol)?.is_some_and(|g| g > tol) {
        return Err(unsupported(
            "a moved edge proved farther than the body's tolerance from the surface",
        ));
    }
    Ok(())
}

/// The pieces of a moved edge ([`offset_pieces`]) as one curve, on the edge's own parameters.
fn joined(mut pieces: Vec<BSplineCurve>) -> Result<Curve> {
    match pieces.len() {
        1 => pieces
            .pop()
            .map(Curve::from)
            .ok_or_else(|| unsupported("an offset of no piece")),
        _ => Ok(Curve::from(BSplineCurve::create_by_joining(
            &mut pieces,
            None,
        )?)),
    }
}

/// The outer loop `outer` grown on surface `on` past its use `at`, moved `distance` (module
/// docs): its curves in loop order and the new ones among them. `left`: the face lies to the
/// loop's left about `own`'s normal (`own` the face's surface, `whole` its box).
#[allow(clippy::too_many_arguments)]
fn trimmed(
    k: &Kernel,
    on: &Surface,
    own: &Surface,
    whole: &Extent2d,
    outer: &[Use],
    at: usize,
    distance: f64,
    left: bool,
    tol: f64,
) -> Result<Trim> {
    let dom = on.natural_uv_domain_with_nurb(k)?;
    let n = outer.len();
    let picked = outer
        .get(at)
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    let round: Vec<Use> = outer
        .iter()
        .cycle()
        .skip(at + 1)
        .take(n - 1)
        .cloned()
        .collect();
    let after = round
        .first()
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge after"))?;
    let before = round
        .last()
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge before"))?;

    // outward: away from the face, across the loop's run; about `on`'s normal, which may face
    // the other way from `own`'s
    let middle = middle_of(k, Some(&picked))?;
    let flip = normal_at(k, on, &dom, middle)?.dot(normal_at(k, own, whole, middle)?) < 0.0;
    // to the right of the run where the face lies to its left; the run is the curve's own
    // direction where the use runs along it
    let right_of_curve = left == picked.same;
    let side = if right_of_curve == flip {
        Side::Left
    } else {
        Side::Right
    };
    let ivl = picked.interval;
    // a rim all the way round, from the seam and back to it: the seam is no neighbour the moved
    // rim ends on, only where the closed curve is cut
    let (v0, v1) = (picked.start(k)?, picked.end(k)?);
    let round_to_seam = before.edge == after.edge && (v1 - v0).length() <= tol;
    // (a rim's pieces are proved on the surface once it is known where the seam cuts them)
    let proof = if round_to_seam {
        Proof::ByCaller
    } else {
        Proof::Now
    };
    let c = &picked.curve;
    let (offset, worst) = offset_pieces(k, on, &dom, c, &ivl, distance, side, tol, proof)?;
    // the moved edge's parameters at the loop's start and end of it, and the loop's sense on it
    let (t_start, t_end, sense) = if picked.same {
        (ivl.min(), ivl.max(), 1.0)
    } else {
        (ivl.max(), ivl.min(), -1.0)
    };
    // the moved edge's ends and its directions there, as the geodesics reach them (not through
    // the offset's fit)
    let end = |t: f64| {
        geodesic_end(k, on, &dom, &picked.curve, t, distance, side, 0.1 * tol).map_err(overran)
    };
    let ((m0, d0), (m1, d1)) = (end(t_start)?, end(t_end)?);
    let recut = if round_to_seam {
        let line = geodesic(
            k,
            on,
            &dom,
            v0,
            before.direction(k, true)?,
            REACH * distance,
            tol,
        )?;
        cut_at_seam(k, on, &dom, &offset, m0, &line, v0, tol)?
    } else {
        None
    };
    let (moved, (t_start, t_end), c0, c1) = if let Some((moved, point, carried)) = recut {
        let ivl = moved.natural_interval();
        let ends = if picked.same {
            (ivl.min(), ivl.max())
        } else {
            (ivl.max(), ivl.min())
        };
        let at = |t: f64| -> Result<Corner> {
            Ok(Corner {
                point,
                t: Some(t),
                carried: carried.copy(k)?,
                added: None,
            })
        };
        (moved, ends, at(ends.0)?, at(ends.1)?)
    } else {
        if proof == Proof::ByCaller {
            for piece in &offset {
                proved_on(k, on, &dom, piece, tol)?;
            }
        }
        let moved = joined(offset)?;
        let c0 = corner(
            k,
            on,
            &dom,
            v0,
            before.direction(k, true)?,
            &moved,
            (m0, t_start),
            d0 * -sense,
            REACH * distance,
            tol,
        )?;
        let c1 = corner(
            k,
            on,
            &dom,
            v1,
            -after.direction(k, false)?,
            &moved,
            (m1, t_end),
            d1 * sense,
            REACH * distance,
            tol,
        )?;
        (moved, (t_start, t_end), c0, c1)
    };
    let (a, z) = (c0.t.unwrap_or(t_start), c1.t.unwrap_or(t_end));
    // each corner found, and the moved edge's own ends, with the corner of the old trim it was
    // and the way it came from there
    let carried_way = |c: &Curve| -> Result<Vec3> {
        c.evaluate(k, c.natural_interval().max(), 1, true, true)?
            .get(1)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "a carried edge's direction"))
    };
    let arrivals = [
        Arrival {
            point: c0.point,
            was: v0,
            way: Way::Along(carried_way(&c0.carried)?),
        },
        Arrival {
            point: c1.point,
            was: v1,
            way: Way::Along(carried_way(&c1.carried)?),
        },
        Arrival {
            point: m0,
            was: v0,
            way: Way::SquareTo(d0, side),
        },
        Arrival {
            point: m1,
            was: v1,
            way: Way::SquareTo(d1, side),
        },
    ];
    // the corners in the loop's order along the moved edge
    if (z - a) * sense <= 0.0 {
        return Err(unsupported(
            "the neighbours meet the moved edge the other way round",
        ));
    }
    let mut piece = moved;
    let mut span = Extent1d::from_raw(a.min(z), a.max(z));
    piece.trim(k, &mut span, TrimMode::Silent)?;

    let mut fresh: Vec<usize> = Vec::new();
    let mut run_on: Vec<usize> = Vec::new();
    let mut new_outer: Vec<NewCurve> = Vec::new();
    // the edges from the one after the picked one round to the one before it, kept
    let last = round.len().saturating_sub(1);
    for u in round.iter().take(last).skip(1) {
        new_outer.push(NewCurve {
            from: Some(u.edge),
            curve: u.curve.copy(k)?,
            orientation: u.orientation(),
        });
    }
    let mut push = |c: NewCurve, new: bool| {
        let at = new_outer.len();
        if new {
            fresh.push(at);
        }
        new_outer.push(c);
        at
    };
    // the edge before, carried to the first corner
    if is_straight(&before.curve, tol)? && is_straight(&c0.carried, tol)? {
        let mut c = segment(before.start(k)?, c0.point)?;
        c.from = Some(before.edge);
        push(c, true);
    } else {
        push(
            NewCurve {
                from: Some(before.edge),
                curve: before.curve.copy(k)?,
                orientation: before.orientation(),
            },
            false,
        );
        push(
            NewCurve {
                from: None,
                curve: c0.carried,
                orientation: OrientType::Same,
            },
            true,
        );
    }
    // the moved edge carried back from its start to the first corner, run toward it
    if let Some(added) = c0.added {
        run_on.push(push(
            NewCurve {
                from: None,
                curve: added,
                orientation: OrientType::Opposite,
            },
            true,
        ));
    }
    push(
        NewCurve {
            from: Some(picked.edge),
            curve: piece,
            orientation: picked.orientation(),
        },
        true,
    );
    if let Some(added) = c1.added {
        run_on.push(push(
            NewCurve {
                from: None,
                curve: added,
                orientation: OrientType::Same,
            },
            true,
        ));
    }
    // the edge after, carried back from the last corner
    if is_straight(&after.curve, tol)? && is_straight(&c1.carried, tol)? {
        let mut c = segment(c1.point, after.end(k)?)?;
        c.from = Some(after.edge);
        push(c, true);
    } else {
        push(
            NewCurve {
                from: None,
                curve: c1.carried,
                orientation: OrientType::Opposite,
            },
            true,
        );
        push(
            NewCurve {
                from: Some(after.edge),
                curve: after.curve.copy(k)?,
                orientation: after.orientation(),
            },
            false,
        );
    }
    end_on_seams(k, on, &dom, &mut new_outer, &fresh, &arrivals, worst, tol)?;
    Ok(Trim {
        outer: new_outer,
        fresh,
        run_on,
    })
}

/// Where a corner of the old trim came to on the grown one.
struct Arrival {
    point: Point3,
    was: Point3,
    way: Way,
}

/// The way an [`Arrival`] comes to its point.
enum Way {
    /// Along this direction (a carried edge's at its end).
    Along(Vec3),
    /// Square to the moved edge, which runs in this direction there, to this side of it.
    SquareTo(Vec3, Side),
}

/// Where a point of a surface lies by the seam at the two ends of its box in one parameter.
struct BySeam {
    /// How far it is from the point of the seam straight across from it: no less than from the seam.
    distance: f64,
    /// Whether it lies at the box's upper end.
    high: bool,
    /// The surface's derivative in that parameter, square to the seam.
    across: Vec3,
    /// `S_u x S_v`.
    normal: Vec3,
}

/// The foot of `p` on `on` (over `dom`) by the seam that closes it in `along`; `None` where it has
/// none, or the surface is a point there.
fn by_seam(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    along: SurfParamType,
    p: Point3,
) -> Result<Option<BySeam>> {
    let Some((uv, _)) = native_failure(foot(k, on, dom, p))? else {
        return Ok(None);
    };
    beside_seam(k, on, dom, along, uv, p)
}

/// [`by_seam`] for a point whose foot is at `uv`. The side is told by the surface's derivatives
/// there; the distance is measured in space. The derivative times the way to the seam in the
/// parameter is no distance: where the parameter runs slowly it is next to nothing however far the
/// seam.
fn beside_seam(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    along: SurfParamType,
    uv: Point2,
    p: Point3,
) -> Result<Option<BySeam>> {
    let Some((su, sv)) = native_failure(tangents(k, on, uv))? else {
        return Ok(None);
    };
    let (x, side, d, beside) = if along == SurfParamType::U {
        (uv.x, dom.u_interval(), su, sv)
    } else {
        (uv.y, dom.v_interval(), sv, su)
    };
    let b2 = beside.dot(beside);
    let across = if b2 > 0.0 {
        d - beside * (d.dot(beside) / b2)
    } else {
        d
    };
    let (low, up) = (x - side.min(), side.max() - x);
    let high = up < low;
    // straight across, not along the parameter's own line, which may run at a slant to the seam
    let way = if high { up } else { -low };
    let shift = if b2 > 0.0 {
        -way * d.dot(beside) / b2
    } else {
        0.0
    };
    let to = if along == SurfParamType::U {
        let v = dom.v_interval();
        let end = if high { side.max() } else { side.min() };
        Point2::new(end, (uv.y + shift).max(v.min()).min(v.max()))
    } else {
        let u = dom.u_interval();
        let end = if high { side.max() } else { side.min() };
        Point2::new((uv.x + shift).max(u.min()).min(u.max()), end)
    };
    let Some(q) = native_failure(on.evaluate_point(k, to))? else {
        return Ok(None);
    };
    let distance = (p - q).length();
    Ok(
        (across.length() > 0.0 && distance.is_finite()).then_some(BySeam {
            distance,
            high,
            across,
            normal: su.cross(sv),
        }),
    )
}

/// Whether the corner `a` of the grown trim came to the seam that closes `on` (over `dom`) in
/// `along`, and was not there before:
/// - within a tenth of the distance the kernel takes two points for one in (a tenth of `exact`), on
///   either side of it: a corner asked for on the seam comes out on either side by the
///   integration's rounding;
/// - or past it, by no more than `tol`, the body's tolerance: no surface lies past its seam that is
///   not the face's own on the other side of it, and within the tolerance the two are one place.
///
/// A corner that stops farther short of the seam than the first is short of it, whatever the
/// body's tolerance: the gap left there was asked for.
fn on_seam(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    along: SurfParamType,
    a: &Arrival,
    exact: f64,
    tol: f64,
) -> Result<bool> {
    let Some(at) = by_seam(k, on, dom, along, a.point)? else {
        return Ok(false);
    };
    let way = match a.way {
        Way::Along(d) => d,
        Way::SquareTo(d, Side::Left) => at.normal.cross(d),
        Way::SquareTo(d, Side::Right) => -at.normal.cross(d),
    };
    // it has crossed the seam where it lies at the end of the box it moves away from
    let past = (way.dot(at.across) > 0.0) != at.high;
    if !(at.distance <= 0.1 * exact || (past && at.distance <= tol)) {
        return Ok(false);
    }
    let was = by_seam(k, on, dom, along, a.was)?;
    Ok(!was.is_some_and(|w| w.distance <= exact))
}

/// The new curves `fresh` of the grown loop `outer`, on `on` (over `dom`), put on each seam of it
/// that one of the trim's `arrivals` came to ([`on_seam`]). A curve that lies along the seam
/// between two of them (`worst`: how far the moved edge was measured from the geodesics' ends)
/// becomes the seam's own piece there, any other that ends at one ends on the seam.
///
/// The geodesics that find a corner are not exact, so an edge moved exactly to the seam comes out
/// on either side of it, and an edge there and yet not on the seam is on neither side of the
/// surface's box to the face constructor, and makes no valid face. Farther off, the curves are
/// left as they are; so are the face's kept edges, and a corner that was on the seam already and
/// moved along it (a tube's rim, or a side on the seam). A seam no corner came to is not made.
#[allow(clippy::too_many_arguments)]
fn end_on_seams(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    outer: &mut [NewCurve],
    fresh: &[usize],
    arrivals: &[Arrival],
    worst: f64,
    tol: f64,
) -> Result<()> {
    let exact = zone_tol3d(k, USE_DEFAULT).min(tol);
    for along in [SurfParamType::U, SurfParamType::V] {
        if !on.is_periodic(k, dom, along)? {
            continue;
        }
        let mut corners: Vec<(Point3, bool)> = Vec::new();
        for a in arrivals {
            corners.push((a.point, on_seam(k, on, dom, along, a, exact, tol)?));
            // the corner it came from stays where it was, however short the way
            corners.push((a.was, false));
        }
        if !corners.iter().any(|(_, met)| *met) {
            continue;
        }
        let side = if along == SurfParamType::U {
            dom.u_interval()
        } else {
            dom.v_interval()
        };
        let made =
            on.create_iso_parametric_curve(k, along, side.min(), 0.1 * exact, Some(dom), false);
        // (a seam that can't be made is replaced by nothing: the edges stay as they are, and the
        // face must still pass the validity check)
        let Some(seam) = native_failure(made)?.map(|s| s.curve) else {
            continue;
        };
        // the seam's parameter nearest a point, and how far the point is from it
        let beside = |p: Point3| -> Result<Option<(f64, f64)>> {
            let d = native_failure(seam.drop_point(
                k,
                &seam.natural_interval(),
                p,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            ))?;
            Ok(d.filter(|d| d.success).map(|d| (d.parameter, d.distance)))
        };
        // an end of a new curve is at the corner nearest it, the old trim's among them (a corner
        // found on two curves is one point only within the tolerance)
        let at_seam = |p: Point3| -> bool {
            corners
                .iter()
                .map(|(c, met)| ((*c - p).length(), *met))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .is_some_and(|(d, met)| met && d <= 2.0 * tol)
        };
        for &i in fresh {
            let Some(c) = outer.get_mut(i) else { continue };
            let ivl = c.curve.natural_interval();
            let first = c.curve.evaluate_point(k, ivl.min())?;
            let last = c.curve.evaluate_point(k, ivl.max())?;
            let a = if at_seam(first) { beside(first)? } else { None };
            let z = if at_seam(last) { beside(last)? } else { None };
            if let (Some(a), Some(z)) = (a, z) {
                let within = a.1.max(z.1) + exact + 2.0 * worst;
                if let Some((piece, up)) =
                    piece_of_seam(k, &seam, &c.curve, [a.0, z.0], within, [0.1 * exact, tol])?
                {
                    c.curve = piece;
                    if !up {
                        c.orientation = match c.orientation {
                            OrientType::Same => OrientType::Opposite,
                            OrientType::Opposite => OrientType::Same,
                            OrientType::Unknown => OrientType::Unknown,
                        };
                    }
                    continue;
                }
            }
            for (at, last) in [(a, false), (z, true)] {
                if let Some((t, _)) = at {
                    let q = seam.evaluate_point(k, t)?;
                    c.curve = ended_at(k, &c.curve, last, q, tol)?;
                }
            }
        }
    }
    Ok(())
}

/// The piece of `seam` that `c` runs along, between the seam's parameters `ends` beside `c`'s two
/// ends, and whether it runs the seam's way: `None` where `c` is not proved `within` that of it
/// from end to end ([`curves_alongside_gap_bound`]), or runs through the point a closed seam
/// starts at.
///
/// That point is at both ends of a closed seam. An end of `c` nearer it than `near` along the seam
/// is at it, and one at the end of the seam that `c` cannot run on from, by no more than `over`, is
/// at the other.
fn piece_of_seam(
    k: &Kernel,
    seam: &Curve,
    c: &Curve,
    ends: [f64; 2],
    within: f64,
    [near, over]: [f64; 2],
) -> Result<Option<(Curve, bool)>> {
    let [mut a, mut z] = ends;
    let whole = seam.natural_interval();
    let direction = |c: &Curve, t: f64| -> Result<Vec3> {
        c.evaluate(k, t, 1, false, true)?
            .get(1)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "a seam's direction"))
    };
    let (at_a, at_z) = (direction(seam, a)?, direction(seam, z)?.length());
    let up = direction(c, c.natural_interval().min())?.dot(at_a) > 0.0;
    let start = seam.evaluate_point(k, whole.min())?;
    if (seam.evaluate_point(k, whole.max())? - start).length() <= over {
        let (low, high) = (whole.min(), whole.max());
        let (from, to) = if up { (low, high) } else { (high, low) };
        if (to - a).abs() * at_a.length() <= over || (from - a).abs() * at_a.length() <= near {
            a = from;
        }
        if (from - z).abs() * at_z <= over || (to - z).abs() * at_z <= near {
            z = to;
        }
    }
    let onward = if up { a < z } else { z < a };
    if !onward {
        return Ok(None);
    }
    let mut piece = seam.copy(k)?;
    let mut span = Extent1d::from_raw(a.min(z), a.max(z));
    piece.trim(k, &mut span, TrimMode::Silent)?;
    let bound = match (c.bspline_part(k)?, piece.bspline_part(k)?) {
        (Some(c), Some(s)) => curves_alongside_gap_bound(k, &c, &s, up, within)?,
        _ => None,
    };
    Ok(bound.is_some_and(|b| b <= within).then_some((piece, up)))
}

/// `c` with its first end (or its `last`) at `q`, no farther from it than the tolerance `tol`: a
/// line drawn there; a B-spline cut where it passes `q` nearest, if it runs on past it, and its end
/// control point put there. Every new curve is one of the two.
fn ended_at(k: &Kernel, c: &Curve, last: bool, q: Point3, tol: f64) -> Result<Curve> {
    let mut cut = c.copy(k)?;
    if matches!(c.kind(), CurveKind::BSpline(_)) {
        let ivl = c.natural_interval();
        // (looked for on the half that ends there: a curve that closes has its other end there too)
        let mid = ivl.evaluate(0.5);
        let half = if last {
            Extent1d::from_raw(mid, ivl.max())
        } else {
            Extent1d::from_raw(ivl.min(), mid)
        };
        let foot = c.drop_point(k, &half, q, None, tol, None, SolverOperation::Minimize)?;
        let mut kept = if last {
            Extent1d::from_raw(ivl.min(), foot.parameter)
        } else {
            Extent1d::from_raw(foot.parameter, ivl.max())
        };
        // (not a knot's width from the end: nothing to cut)
        let off = ivl.length() - kept.length();
        if foot.success && kept.length() > 0.0 && off > EFF_ZERO_PARAM * ivl.length() {
            cut.trim(k, &mut kept, TrimMode::Silent)?;
        }
    }
    match cut.kind() {
        CurveKind::BSpline(b) => {
            let mut b = b.clone();
            let index = if last {
                b.number_control_points()?.saturating_sub(1)
            } else {
                0
            };
            let weight = b.control_polygon()?.1.get(index).copied();
            let form = if weight.is_some() {
                ControlPointForm::EuclideanRational
            } else {
                ControlPointForm::NonRational
            };
            b.set_control_point(form, index, q, weight.unwrap_or(1.0))?;
            Ok(Curve::from(b))
        }
        CurveKind::Line(_) => {
            let ivl = c.natural_interval();
            let other = c.evaluate_point(k, if last { ivl.min() } else { ivl.max() })?;
            let (a, z) = if last { (other, q) } else { (q, other) };
            Ok(segment(a, z)?.curve)
        }
        _ => c.copy(k),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::det;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::cone::Cone;
    use crate::surface::surface::p2::SurfaceKind;
    use crate::topology::brep::side_extend::on_edge;
    use crate::topology::brep::trim_extend::turn::{room_to_a_turn, TurnRoom};

    const TOL: f64 = 1e-6;
    const PI: f64 = std::f64::consts::PI;

    /// The bicubic B-spline sheet over x and y in [0, 10] (its parameters u = x / 10 and
    /// v = y / 10), 20 even spans each way, each control point at its Greville abscissae (so the
    /// surface is the plane z = 0: linear precision), the control point (18, 9) raised `bump` in
    /// z. That point's basis lives on u in [0.75, 0.95] and v in [0.3, 0.5] and peaks at 2/3 each
    /// way at their middles (a uniform cubic's), so the sheet rises 4/9 of `bump` at (8.5, 4).
    fn sheet_with_bump(bump: f64) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let spans = 20_u32;
        let mut knots = vec![0.0; 4];
        knots.extend((1..spans).map(|i| f64::from(i) / f64::from(spans)));
        knots.extend([1.0; 4]);
        let greville: Vec<f64> = (0..knots.len() - 4)
            .map(|i| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0)
            .collect();
        let pw: Vec<Vec<CPoint>> = greville
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                greville
                    .iter()
                    .enumerate()
                    .map(|(j, &y)| {
                        let z = if (i, j) == (18, 9) { bump } else { 0.0 };
                        CPoint::new(10.0 * x, 10.0 * y, z, 1.0)
                    })
                    .collect()
            })
            .collect();
        let n = greville.len() - 1;
        let r = knots.len() - 1;
        Surface::from(BSplineSurface::from_data(n, n, 3, 3, r, r, &pw, &knots, &knots).unwrap())
    }

    /// [`sheet_with_bump`] with a bump of 1e-3 (the sheet 4.4e-4 above z = 0 at (8.5, 4)),
    /// continued 3 past every side as itself, as the trim's probe is: the bump lies between
    /// every point the analytic recogniser samples on the continued box, which read it as the
    /// plane z = 0. A B-spline is given back as extended, so the continuation keeps the source's
    /// net and the bump with it; the flat sheet stays a B-spline too.
    #[test]
    fn a_spline_with_a_bump_between_the_samples_keeps_it() {
        let k = Kernel::default();
        let bumped = sheet_with_bump(1e-3);
        let top = bumped.evaluate_point(&k, Point2::new(0.85, 0.4)).unwrap();
        assert!(
            top.distance(Point3::new(8.5, 4.0, 4.0e-3 / 9.0)) <= 1e-12,
            "{top:?}"
        );
        // what the recogniser makes of the continuation: the plane z = 0, without the bump
        let e = bumped
            .extended_sides(&k, &BoxSide::ALL, Continuity::Natural, 3.0)
            .unwrap();
        let read = e.surface.copy_and_add_analytics(&k).unwrap();
        assert!(
            matches!(read.kind(), SurfaceKind::Plane(_)),
            "{:?}",
            read.kind()
        );
        let out = grown(&k, &bumped, &BoxSide::ALL, Continuity::Natural, 3.0).unwrap();
        assert!(
            matches!(out.kind(), SurfaceKind::BSpline(_)),
            "{:?}",
            out.kind()
        );
        let (uv, gap) = foot(&k, &out, &out.natural_uv_domain_with_nurb(&k).unwrap(), top).unwrap();
        assert!(gap <= 1e-12, "{gap} at {uv:?}");
        let flat = grown(
            &k,
            &sheet_with_bump(0.0),
            &BoxSide::ALL,
            Continuity::Natural,
            3.0,
        )
        .unwrap();
        assert!(
            matches!(flat.kind(), SurfaceKind::BSpline(_)),
            "{:?}",
            flat.kind()
        );
    }

    /// The surface of the half cylinder of radius 10 about z, from (10, 0) over (0, 10) to
    /// (-10, 0) (u 0 to 180 degrees), 20 high (v 0 to 20); as its exact B-spline form with
    /// `spline`.
    /// [`half_cylinder`] about the axis through (`x0`, 0).
    fn half_cylinder_at(k: &Kernel, spline: bool, x0: f64) -> Surface {
        let pl = Axis2Placement::new(Vec3::new(x0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
        c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0))
            .unwrap();
        let s = Surface::from(c);
        if spline {
            let form = crate::blend::fillet_section::station::as_b_spline(k, &s)
                .unwrap()
                .unwrap()
                .into_owned();
            Surface::from(form)
        } else {
            s
        }
    }

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        Curve::from(
            create_line_segment(Point3::new(a[0], a[1], a[2]), Point3::new(b[0], b[1], b[2]))
                .unwrap(),
        )
    }

    /// The top of the trim at height `h` (the plane z = h): the half circle from (10, 0, h)
    /// over (0, 10, h) to (-10, 0, h).
    fn flat_top(h: f64) -> Curve {
        flat_top_at(h, 0.0)
    }

    /// [`flat_top`] about the axis through (`x0`, 0).
    fn flat_top_at(h: f64, x0: f64) -> Curve {
        Curve::from(create_arc(Point3::new(x0, 0.0, h), 10.0, 0.0, 180.0).unwrap())
    }

    /// The top of the trim by the plane through (0, 0, 15) with normal (0, 0.5, 1): the half
    /// ellipse z = 15 - y / 2 on the cylinder, from (10, 0, 15) over (0, 10, 10) to
    /// (-10, 0, 15). Exactly: the half circle's rational quadratic net (two quarters, middle
    /// weights 1 / sqrt 2) mapped by the affine z = 15 - y / 2, which maps the curve with it.
    fn slanted_top() -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64, wt: f64| CPoint {
            x: x * wt,
            y: y * wt,
            z: (15.0 - 0.5 * y) * wt,
            w: wt,
        };
        let net = [
            p(10.0, 0.0, 1.0),
            p(10.0, 10.0, w),
            p(0.0, 10.0, 1.0),
            p(-10.0, 10.0, w),
            p(-10.0, 0.0, 1.0),
        ];
        Curve::from(
            BSplineCurve::from_data(3, 4, 7, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0])
                .unwrap(),
        )
    }

    /// The half cylinder's face below `top` (running from (10, 0, h) to (-10, 0, h)), on the
    /// whole surface of [`half_cylinder`]: the bottom half circle, the side up x = -10, the top
    /// back, the side down x = 10. Built as the extension builds its faces, and checked valid.
    fn trimmed_face(k: &mut Kernel, spline: bool, top: Curve, h: f64) -> (Brep, FaceId) {
        trimmed_face_at(k, spline, top, h, 0.0)
    }

    /// [`trimmed_face`] about the axis through (`x0`, 0) (`top` placed there too).
    fn trimmed_face_at(
        k: &mut Kernel,
        spline: bool,
        top: Curve,
        h: f64,
        x0: f64,
    ) -> (Brep, FaceId) {
        let surface = half_cylinder_at(k, spline, x0);
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        let curve = |c: Curve, o: OrientType| NewCurve {
            from: None,
            curve: c,
            orientation: o,
        };
        let g = Grown {
            surface,
            domain,
            counts: vec![4],
            curves: vec![
                curve(flat_top_at(0.0, x0), OrientType::Same),
                curve(
                    line([x0 - 10.0, 0.0, 0.0], [x0 - 10.0, 0.0, h]),
                    OrientType::Same,
                ),
                curve(top, OrientType::Opposite),
                curve(
                    line([x0 + 10.0, 0.0, h], [x0 + 10.0, 0.0, 0.0]),
                    OrientType::Same,
                ),
            ],
            run_on: Vec::new(),
            tol: TOL,
        };
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        b.set_tolerance(TOL);
        let built = build_into(k, &mut b, g).unwrap();
        assert!(
            check_brep_with_keys(k, &mut b, CheckLevel::Level2, &notify_ref)
                .unwrap()
                .is_valid()
        );
        (b, built.face)
    }

    /// The edge of `b` through `p`.
    fn edge_at(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
        let p = Point3::new(p[0], p[1], p[2]);
        *b.edge_list()
            .iter()
            .find(|&&e| on_edge(k, b, e, p, 1e-6))
            .expect("an edge through the point")
    }

    fn area(k: &Kernel, out: &mut TrimExtension) -> f64 {
        crate::mass::integrator::properties::face_area(k, &mut out.brep, out.face, 1e-10).unwrap()
    }

    fn kind(out: &TrimExtension) -> SurfaceKind {
        out.brep
            .face(out.face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .kind()
            .clone()
    }

    fn top_z(b: &Brep) -> f64 {
        b.vertex_list()
            .iter()
            .map(|&v| b.vertex(v).unwrap().point.z)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// The half cylinder cut flat at z = 15 (its surface 20 high), the top moved up 5: the
    /// moved top is the half circle at z = 20, the sides lengthened. One face, still on the
    /// cylinder, of area pi 10 20 = 200 pi (the half cylinder's pi r h), four edges.
    #[test]
    fn a_half_cylinder_cut_flat_grows_up_its_cylinder() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural).unwrap();
        assert!(matches!(kind(&out), SurfaceKind::Cone(_)));
        let a = area(&k, &mut out);
        assert!((a - 200.0 * PI).abs() < 1e-6 * 200.0 * PI, "{a}");
        assert!((top_z(&out.brep) - 20.0).abs() < 1e-6);
        assert_eq!(out.brep.edge_list().len(), 4);
        assert!(out.added.is_empty());
        // the moved top is the half circle at z = 20, the sides lengthened
        for p in [[0.0, 10.0, 20.0], [10.0, 0.0, 17.5], [-10.0, 0.0, 17.5]] {
            edge_at(&k, &out.brep, p);
        }
    }

    /// The half cylinder's flat top (a rational half circle) offset piece by piece on a query
    /// whose optional work has run out: reading the curve's knots stops it, and that stop is
    /// the answer (not a curve with no joints, offset in one piece).
    #[test]
    fn a_knot_read_that_stops_stops_the_offset() {
        use crate::geom::context::ProofWork;
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        let s = b.face(f).unwrap().surface.clone().unwrap();
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let edge = b.edge(top).unwrap();
        let c = edge.curve.clone().unwrap();
        k.context.set_proof_work(Some(ProofWork::new(0)));
        let got = offset_by_pieces(&k, &s, &dom, &c, &edge.interval, 5.0, Side::Left, TOL);
        assert!(
            matches!(&got, Err(SolidError::OutOfFuel { operation, .. })
                if *operation == "curve::curve::p2::Curve"),
            "{:?}",
            got.map(|_| ())
        );
    }

    /// Cut at z = 18 and moved up 5, the top passes the surface's own top (z = 20): the cylinder
    /// is continued past it, along its rulings, which is the cylinder itself for every
    /// continuity. Natural, Tangent and Curvature each give one face on the cylinder 23 high:
    /// 230 pi. So does the cylinder's exact B-spline form, continued by its own net (straight
    /// across that side, its rows' every continuation the same line).
    #[test]
    fn a_cylinder_continued_along_its_rulings_is_the_same_every_way() {
        let mut k = Kernel::default();
        for spline in [false, true] {
            let (b, f) = trimmed_face(&mut k, spline, flat_top(18.0), 18.0);
            let top = edge_at(&k, &b, [0.0, 10.0, 18.0]);
            for how in [
                Continuity::Natural,
                Continuity::Tangent,
                Continuity::Curvature,
            ] {
                let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, how)
                    .unwrap_or_else(|e| panic!("{spline} {how:?}: {e:?}"));
                let a = area(&k, &mut out);
                assert!(
                    (a - 230.0 * PI).abs() < 1e-6 * 230.0 * PI,
                    "{spline} {how:?}: {a}"
                );
                assert!((top_z(&out.brep) - 23.0).abs() < 1e-6, "{spline} {how:?}");
                assert_eq!(out.brep.edge_list().len(), 4, "{spline} {how:?}");
                if !spline {
                    assert!(matches!(kind(&out), SurfaceKind::Cone(_)), "{how:?}");
                }
            }
        }
    }

    /// The half cylinder cut by the plane through (0, 0, 15) with normal (0, 0.5, 1), its slanted
    /// top moved up 5 across the cylinder. Unrolled (s = 10 theta along the arc, z up) the top
    /// is z(s) = 15 - 5 sin(s / 10), s from 0 to 10 pi, and the cylinder is developable, so the
    /// moved top is its parallel curve 5 away: each of its points 5 from the old top, on the
    /// cylinder. Its ends lie inside the strip, at s = sqrt 5 and 10 pi - sqrt 5 (z' = -+1/2 at
    /// the ends: the normal (1, 2) / sqrt 5 there), z = 15 + 2 sqrt 5, so it is carried on along
    /// its end tangent (slope -+1/2) to the sides s = 0 and 10 pi, at z = 15 + 2.5 sqrt 5 =
    /// 20.590 (past the surface's top: the cylinder continued, itself every way). Area: under
    /// the old top 150 pi - 100, plus the band 5 L - (5^2 / 2) 2 atan(1/2) (L the old top's
    /// length, the band's inner side turning 2 atan(1/2) toward it), less the two pieces of the
    /// band past the strip's sides (15 sqrt 5 + 5 each) and plus the two pieces under the carried
    /// ends (15 sqrt 5 + 11.25 each): 150 pi - 100 + 5 L - 25 atan(1/2) + 12.5 = 538.6269.
    #[test]
    fn a_slanted_cut_grows_its_ellipse_up_the_cylinder() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, slanted_top(), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 10.0]);
        // L = 10 int_0^pi sqrt(1 + cos^2(t) / 4) dt: the integrand is smooth and pi-periodic, so
        // the trapezoid rule over its period is exact to rounding
        let n = 256;
        let length = (0..n)
            .map(|i| {
                let c = det::cos(PI * f64::from(i) / f64::from(n));
                (1.0 + 0.25 * c * c).sqrt()
            })
            .sum::<f64>()
            * 10.0
            * PI
            / f64::from(n);
        let want = 150.0 * PI - 100.0 + 5.0 * length - 25.0 * det::atan(0.5) + 12.5;
        let corner = 15.0 + 2.5 * 5f64.sqrt();
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            assert!(matches!(kind(&out), SurfaceKind::Cone(_)), "{how:?}");
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{how:?}: {a} vs {want}");
            // the moved top, two pieces carried along its end tangents, the sides lengthened
            // to them, the bottom
            assert_eq!(out.added.len(), 2, "{how:?}");
            assert_eq!(out.brep.edge_list().len(), 6, "{how:?}");
            for x in [10.0, -10.0] {
                let at = Point3::new(x, 0.0, corner);
                assert!(
                    out.brep
                        .vertex_list()
                        .iter()
                        .any(|&v| (out.brep.vertex(v).unwrap().point - at).length() < 1e-6),
                    "{how:?}: no corner at {at:?}"
                );
            }
            // those two are the moved top's own, not a neighbour's
            let carried: Vec<_> = out.added.iter().map(|a| (top, *a)).collect();
            assert_eq!(out.run_on, carried, "{how:?}");
            // each point of the moved top on the cylinder and 5 from the old top, unrolled
            let moved = out
                .edges
                .iter()
                .find(|(old, _)| *old == top)
                .map(|(_, new)| *new)
                .unwrap();
            let edge = out.brep.edge(moved).unwrap();
            let c = edge.curve.as_ref().unwrap();
            for i in 0..=64 {
                let p = c
                    .evaluate_point(&k, edge.interval.evaluate(f64::from(i) / 64.0))
                    .unwrap();
                assert!((det::hypot(p.x, p.y) - 10.0).abs() < 1e-6, "{how:?}: {p:?}");
                let s = 10.0 * det::atan2(p.y, p.x);
                // the foot on z(t) = 15 - 5 sin(t / 10): (t - s) + (z(t) - z) z'(t) = 0
                let mut t = s;
                for _ in 0..50 {
                    let (zt, d1, d2) = (
                        15.0 - 5.0 * det::sin(t / 10.0),
                        -0.5 * det::cos(t / 10.0),
                        0.05 * det::sin(t / 10.0),
                    );
                    let g = (t - s) + (zt - p.z) * d1;
                    let dg = 1.0 + d1 * d1 + (zt - p.z) * d2;
                    t -= g / dg;
                }
                let gap = det::hypot(t - s, 15.0 - 5.0 * det::sin(t / 10.0) - p.z);
                assert!((gap - 5.0).abs() < 1e-6, "{how:?}: {p:?} is {gap} away");
            }
        }
    }

    /// The flat cut's side x = 10 (a ruling, u = 0 of the surface) moved 5 round the axis: the
    /// bottom and top half circles carried on round it (their geodesics) to meet it, the surface
    /// continued past its side u = 0 (round the axis, in every mode, the cylinder itself:
    /// [`Surface::extended_sides`] continues a cone as itself).
    /// In each the face gains the strip 5 across and 15 high: 150 pi + 75, one face, the half
    /// circles kept and a piece round the axis added to each.
    #[test]
    fn a_side_moved_round_the_axis_adds_its_strip() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let side = edge_at(&k, &b, [10.0, 0.0, 7.5]);
        let want = 150.0 * PI + 75.0;
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, side, 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{how:?}: {a} vs {want}");
            // the half circles kept, each with its carried piece round the axis added
            assert_eq!(out.brep.edge_list().len(), 6, "{how:?}");
            assert_eq!(out.added.len(), 2, "{how:?}");
        }
        // Natural: still the cylinder, the moved side the ruling at angle -1/2 radian on it
        let out = extend_trim_on_surface(&mut k, &b, f, side, 5.0, Continuity::Natural).unwrap();
        let at = [10.0 * det::cos(0.5), -10.0 * det::sin(0.5), 7.5];
        edge_at(&k, &out.brep, at);
    }

    /// Far from the origin (229 m along x) and far out (a kilometre up), the flat cut grows as at
    /// the origin: 200 pi there; 10 pi (15 + 1e6) a kilometre up. And just past the tolerance
    /// (1e-4): 10 pi 15.0001.
    #[test]
    fn far_out_far_away_and_short_distances_grow_as_near_ones() {
        let mut k = Kernel::default();
        let x0 = 229_000.0;
        let (b, f) = trimmed_face_at(&mut k, false, flat_top_at(15.0, x0), 15.0, x0);
        let top = edge_at(&k, &b, [x0, 10.0, 15.0]);
        let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural).unwrap();
        let a = area(&k, &mut out);
        assert!((a - 200.0 * PI).abs() < 1e-6 * 200.0 * PI, "{a}");

        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        for (d, want) in [(1e6, 10.0 * PI * (15.0 + 1e6)), (1e-4, 10.0 * PI * 15.0001)] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, top, d, Continuity::Natural)
                .unwrap_or_else(|e| panic!("{d}: {e:?}"));
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{d}: {a} vs {want}");
            assert!(
                (top_z(&out.brep) - (15.0 + d)).abs() < 1e-6 * (15.0 + d),
                "{d}"
            );
        }
    }

    /// Moved 25 up, past the slanted top's radius of curvature on the cylinder (unrolled,
    /// z'' = sin(s / 10) / 20 is 1/20 at its middle, where z' = 0: the radius is 20), the top's
    /// offset folds over itself: refused as too long, by its kind ([`ExtendRefusal::Folds`]),
    /// naming no distance. A plane's trim is not this route's.
    #[test]
    fn an_offset_that_folds_and_a_plane_are_refused() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, slanted_top(), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 10.0]);
        match extend_trim_on_surface(&mut k, &b, f, top, 25.0, Continuity::Natural) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::Folds,
                distance: None,
                ..
            }) => {}
            other => panic!("{other:?}"),
        }
        let plane =
            crate::primitive::api_primitives::create_plane(&mut k, Point3::ZERO, 9.0, 8.0).unwrap();
        let pf = *plane.face_list().first().unwrap();
        let pe = *plane.edge_list().first().unwrap();
        assert!(matches!(
            extend_trim_on_surface(&mut k, &plane, pf, pe, 5.0, Continuity::Natural),
            Err(SolidError::Unsupported { .. })
        ));
        for d in [0.0, -1.0, f64::NAN] {
            assert!(matches!(
                extend_trim_on_surface(&mut k, &b, f, top, d, Continuity::Natural),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }

    /// Each overrun of the offsets and geodesics is this extension's refusal as too long, by
    /// its variant and naming no distance; any other refusal of theirs passes through as it is.
    #[test]
    fn each_overrun_is_refused_as_too_long_by_its_variant() {
        for (o, why) in [
            (Overrun::Folds, ExtendRefusal::Folds),
            (Overrun::Leaves, ExtendRefusal::LeavesSurface),
        ] {
            match overran(GeodesicError::Overrun(o)) {
                SolidError::ExtendRefused {
                    operation,
                    refusal,
                    distance: None,
                } => assert_eq!((operation, refusal), (OP, why)),
                other => panic!("{o:?}: {other:?}"),
            }
        }
        let other = SolidError::invalid_input("curve::geodesic_offset", "a distance finite");
        assert!(matches!(
            overran(GeodesicError::Kernel(other)),
            SolidError::InvalidInput {
                operation: "curve::geodesic_offset",
                reason: "a distance finite",
            }
        ));
    }

    /// The cylinder of radius 10 about z, `h` high, round half its turn (u 0 to 180 degrees) or
    /// all of it.
    fn cylinder(k: &Kernel, turn: f64, h: f64) -> Surface {
        let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(k, &pl, 10.0, 10.0, h, false, false).unwrap();
        c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, turn, h))
            .unwrap();
        Surface::from(c)
    }

    /// The face on `surface` bounded by `curves` (each run as its orientation says), built as
    /// the extension builds its faces, and checked valid.
    fn face_on(
        k: &mut Kernel,
        surface: Surface,
        curves: Vec<(Curve, OrientType)>,
    ) -> (Brep, FaceId) {
        face_within(k, surface, curves, TOL)
    }

    /// [`face_on`] in a body of the tolerance `tol`.
    fn face_within(
        k: &mut Kernel,
        surface: Surface,
        curves: Vec<(Curve, OrientType)>,
        tol: f64,
    ) -> (Brep, FaceId) {
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        let g = Grown {
            surface,
            domain,
            counts: vec![curves.len()],
            curves: curves
                .into_iter()
                .map(|(curve, orientation)| NewCurve {
                    from: None,
                    curve,
                    orientation,
                })
                .collect(),
            run_on: Vec::new(),
            tol,
        };
        let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
        b.set_tolerance(tol);
        let built = build_into(k, &mut b, g).unwrap();
        assert!(
            check_brep_with_keys(k, &mut b, CheckLevel::Level2, &notify_ref)
                .unwrap()
                .is_valid()
        );
        (b, built.face)
    }

    /// The point of the radius-10 cylinder at unrolled `(s, z)` (s = 10 theta).
    fn unrolled_point(s: f64, z: f64) -> [f64; 3] {
        [10.0 * det::cos(s / 10.0), 10.0 * det::sin(s / 10.0), z]
    }

    /// The face on the half cylinder `h` high bounded by the unrolled outline `pts` (each side
    /// along s an arc round the axis, each along z a ruling), run counter-clockwise.
    fn unrolled_face(k: &mut Kernel, h: f64, pts: &[(f64, f64)]) -> (Brep, FaceId) {
        unrolled_face_on(k, 180.0, h, pts)
    }

    /// [`unrolled_face`] on the cylinder round `turn` degrees.
    fn unrolled_face_on(k: &mut Kernel, turn: f64, h: f64, pts: &[(f64, f64)]) -> (Brep, FaceId) {
        let mut pts = pts.to_vec();
        let n = pts.len();
        let twice: f64 = (0..n)
            .map(|i| {
                let (p, q) = (pts[i], pts[(i + 1) % n]);
                p.0 * q.1 - q.0 * p.1
            })
            .sum();
        if twice < 0.0 {
            pts.reverse();
        }
        let mut curves = Vec::new();
        for i in 0..n {
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            if p.1 == q.1 {
                let (a, z) = (p.0.min(q.0), p.0.max(q.0));
                let arc = create_arc(
                    Point3::new(0.0, 0.0, p.1),
                    10.0,
                    (a / 10.0).to_degrees(),
                    (z / 10.0).to_degrees(),
                )
                .unwrap();
                let o = if q.0 > p.0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                };
                curves.push((Curve::from(arc), o));
            } else {
                curves.push((
                    line(unrolled_point(p.0, p.1), unrolled_point(q.0, q.1)),
                    OrientType::Same,
                ));
            }
        }
        let s = cylinder(k, turn, h);
        face_on(k, s, curves)
    }

    /// The room round the turn of the edges of a face through `at`, moved out together.
    fn turn_room(k: &Kernel, b: &Brep, f: FaceId, at: &[[f64; 3]]) -> Option<TurnRoom> {
        let picked: Vec<_> = at.iter().map(|&p| (f, edge_at(k, b, p))).collect();
        room_to_a_turn(k, b, &picked).unwrap()
    }

    /// The half tube of radius 10 trimmed out of the whole cylinder, 20 high, from s = 0 to
    /// s = 10 pi (#38414): from either side the other is half a turn off, 10 pi = 31.4159 round,
    /// less the 21 tolerances (2.1e-5) the two edges need between them. Both moved out together
    /// share it. The side at s = 10 pi goes out to the ruling the surface closes along, and
    /// builds nine tolerances short of the limit; the side at s = 0 lies on that ruling and crosses
    /// it at once: no distance is named, nor for the two together. The top is no ruling: it has no
    /// such limit.
    #[test]
    fn a_half_tubes_side_has_the_other_half_turn() {
        let mut k = Kernel::default();
        let half = [(0.0, 0.0), (10.0 * PI, 0.0), (10.0 * PI, 20.0), (0.0, 20.0)];
        let (b, f) = unrolled_face_on(&mut k, 360.0, 20.0, &half);
        let (far, near) = ([-10.0, 0.0, 10.0], [10.0, 0.0, 10.0]);
        let room = turn_room(&k, &b, f, &[far]).unwrap();
        assert!((room.limit - (10.0 * PI - 2.1e-5)).abs() < 1e-9, "{room:?}");
        let builds = room.builds.unwrap();
        assert!((builds - (10.0 * PI - 3e-5)).abs() < 1e-9, "{room:?}");
        let room = turn_room(&k, &b, f, &[near]).unwrap();
        assert!((room.limit - (10.0 * PI - 2.1e-5)).abs() < 1e-9, "{room:?}");
        assert_eq!(room.builds, None);
        let both = turn_room(&k, &b, f, &[far, near]).unwrap();
        assert!((both.limit - (5.0 * PI - 1.05e-5)).abs() < 1e-9, "{both:?}");
        assert_eq!(both.builds, None);
        assert_eq!(turn_room(&k, &b, f, &[[0.0, 10.0, 20.0]]), None);
    }

    /// A face that is all of a half cylinder keeps its surface's own limit. Trimmed to a quarter
    /// (s = 5 pi) within it, its side has three quarters of a turn, 15 pi, and no distance is
    /// named: the surface is not the whole turn.
    #[test]
    fn a_face_within_less_than_a_turn_names_no_distance() {
        let mut k = Kernel::default();
        let whole = [(0.0, 0.0), (10.0 * PI, 0.0), (10.0 * PI, 20.0), (0.0, 20.0)];
        let (b, f) = unrolled_face(&mut k, 20.0, &whole);
        assert_eq!(turn_room(&k, &b, f, &[[-10.0, 0.0, 10.0]]), None);
        let quarter = [(0.0, 0.0), (5.0 * PI, 0.0), (5.0 * PI, 20.0), (0.0, 20.0)];
        let (b, f) = unrolled_face(&mut k, 20.0, &quarter);
        let room = turn_room(&k, &b, f, &[[0.0, 10.0, 10.0]]).unwrap();
        assert!((room.limit - (15.0 * PI - 2.1e-5)).abs() < 1e-9, "{room:?}");
        assert_eq!(room.builds, None);
    }

    /// The face that is all of the half cylinder, its two sides moved out together: alone each
    /// keeps the surface's own limit (above), but that limit, asked of one side at a time, gives
    /// each all of the half turn the face leaves open. Together they share it, 5 pi each, where
    /// the face closes on itself; the distance named leaves the 21 tolerances (1e-6) the two
    /// edges need and nine more, halved: 5 pi - 1.5e-5.
    #[test]
    fn two_sides_of_a_face_that_is_all_of_its_surface_share_its_turn() {
        let mut k = Kernel::default();
        let whole = [(0.0, 0.0), (10.0 * PI, 0.0), (10.0 * PI, 20.0), (0.0, 20.0)];
        let (b, f) = unrolled_face(&mut k, 20.0, &whole);
        let (far, near) = ([-10.0, 0.0, 10.0], [10.0, 0.0, 10.0]);
        assert_eq!(turn_room(&k, &b, f, &[far]), None);
        assert_eq!(turn_room(&k, &b, f, &[near]), None);
        let both = turn_room(&k, &b, f, &[far, near]).unwrap();
        assert!((both.limit - 5.0 * PI).abs() < 1e-9, "{both:?}");
        let builds = both.builds.unwrap();
        assert!((builds - (5.0 * PI - 1.5e-5)).abs() < 1e-9, "{both:?}");
    }

    /// A step cut into the half tube's far side: 10 high it ends at s = 10 pi, above that at
    /// s = 5 pi. The lower side meets s = 0 half a turn on, 10 pi, the step beside it off its
    /// heights. The upper one's lower corner turns back over the face, so its heights change as
    /// it moves out: its room is not told. The two picked together keep the lower one's limit, but
    /// not the distance it builds at, which nothing says the upper one builds at too.
    #[test]
    fn a_stepped_side_has_room_only_where_it_is_certain() {
        let mut k = Kernel::default();
        let stepped = [
            (0.0, 0.0),
            (10.0 * PI, 0.0),
            (10.0 * PI, 10.0),
            (5.0 * PI, 10.0),
            (5.0 * PI, 20.0),
            (0.0, 20.0),
        ];
        let (b, f) = unrolled_face_on(&mut k, 360.0, 20.0, &stepped);
        let room = turn_room(&k, &b, f, &[[-10.0, 0.0, 5.0]]).unwrap();
        assert!((room.limit - (10.0 * PI - 2.1e-5)).abs() < 1e-9, "{room:?}");
        assert!(room.builds.is_some(), "{room:?}");
        let (lower, upper) = ([-10.0, 0.0, 5.0], [0.0, 10.0, 15.0]);
        assert_eq!(turn_room(&k, &b, f, &[upper]), None);
        for (picks, pick) in [([lower, upper], 0), ([upper, lower], 1)] {
            let both = turn_room(&k, &b, f, &picks).unwrap();
            assert_eq!((both.pick, both.limit), (pick, room.limit));
            assert_eq!(both.builds, None);
        }
    }

    /// An arm of the face, heights 10 to 20, ends at s = 10, a slot of 30.5 or 31.5 tolerances
    /// (1e-6) short of the column beside it. Less the 21 the two need between them, it may move
    /// 9.5 or 10.5 tolerances; nine less is 0.5, within the tolerance and so no extension at all
    /// (none is named), or 1.5.
    #[test]
    fn a_distance_within_the_tolerance_is_not_named() {
        for (slot, limit, builds) in [
            (3.05e-5, 9.5e-6, None),
            (3.15e-5, 1.05e-5, Some(1.5e-6_f64)),
        ] {
            let mut k = Kernel::default();
            let far = 10.0 + slot;
            let slotted = [
                (0.0, 0.0),
                (20.0, 0.0),
                (20.0, 20.0),
                (far, 20.0),
                (far, 5.0),
                (5.0, 5.0),
                (5.0, 10.0),
                (10.0, 10.0),
                (10.0, 20.0),
                (0.0, 20.0),
            ];
            let (b, f) = unrolled_face_on(&mut k, 360.0, 20.0, &slotted);
            let room = turn_room(&k, &b, f, &[unrolled_point(10.0, 15.0)]).unwrap();
            assert!((room.limit - limit).abs() < 1e-9, "{room:?}");
            assert_eq!(room.builds.is_some(), builds.is_some(), "{room:?}");
            if let (Some(got), Some(want)) = (room.builds, builds) {
                assert!((got - want).abs() < 1e-9, "{room:?}");
            }
        }
    }

    /// The way face `f` of `b` faces at `p`: its surface's normal there, turned where its upward
    /// use runs against it.
    fn facing(k: &Kernel, b: &Brep, f: FaceId, p: [f64; 3]) -> Vec3 {
        let s = b.face(f).unwrap().surface.as_ref().unwrap();
        let dom = s.natural_uv_domain_with_nurb(k).unwrap();
        let n = normal_at(k, s, &dom, Point3::new(p[0], p[1], p[2])).unwrap();
        let fu = fp2::upward_faceuse(b, f).unwrap().unwrap();
        if b.faceuse(fu).unwrap().orientation == OrientType::Same {
            n
        } else {
            -n
        }
    }

    /// The slanted cut's area grown `d` (`d` below the top's radius of curvature on the
    /// cylinder, 20): under the old top 150 pi - 100; the band between it and its parallel
    /// curve `d` away, `d L - d^2 atan(1/2)` (its inner side turning 2 atan(1/2)); and at each
    /// end the right triangle between the end's normal (`d` long), the moved top's end tangent
    /// carried to the side (`d / 2` long: the slope there is 1/2) and the side: `d^2 / 4` each.
    fn slanted_area(d: f64) -> f64 {
        let n = 256;
        let length = (0..n)
            .map(|i| {
                let c = det::cos(PI * f64::from(i) / f64::from(n));
                (1.0 + 0.25 * c * c).sqrt()
            })
            .sum::<f64>()
            * 10.0
            * PI
            / f64::from(n);
        150.0 * PI - 100.0 + d * length - d * d * det::atan(0.5) + 0.5 * d * d
    }

    /// Ten millimetres up the slanted cut (the window's own distance): the half cylinder
    /// continued round its axis only a quarter of the half turn it leaves open (45 degrees, 7.854
    /// mm), less than the corner geodesics' reach (20 mm), which now stop at its side and find the
    /// corners within it. Area `slanted_area(10)`, the corners at z = 15 + 10 sqrt 5 / 2 =
    /// 26.180. And each side ruling moved 6 round the axis, either side the same: 150 pi + 6 15.
    #[test]
    fn ten_up_the_slant_and_either_side_round_the_axis_grow() {
        let mut k = Kernel::default();
        let (b, f) = trimmed_face(&mut k, false, slanted_top(), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 10.0]);
        let want = slanted_area(10.0);
        let corner = 15.0 + 5.0 * 5f64.sqrt();
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, top, 10.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{how:?}: {a} vs {want}");
            assert!((top_z(&out.brep) - corner).abs() < 1e-6, "{how:?}");
        }
        let (b, f) = trimmed_face(&mut k, false, flat_top(15.0), 15.0);
        let want = 150.0 * PI + 90.0;
        for x in [-10.0, 10.0] {
            let side = edge_at(&k, &b, [x, 0.0, 7.5]);
            for how in [
                Continuity::Natural,
                Continuity::Tangent,
                Continuity::Curvature,
            ] {
                let mut out = extend_trim_on_surface(&mut k, &b, f, side, 6.0, how)
                    .unwrap_or_else(|e| panic!("{x} {how:?}: {e:?}"));
                let a = area(&k, &mut out);
                assert!((a - want).abs() < 1e-6 * want, "{x} {how:?}: {a} vs {want}");
            }
        }
    }

    /// A hook on the cylinder (unrolled): its tip (4, 10) to (10, 10) moved 5 down carries its
    /// sides s = 4 and s = 10 down to z = 5, across the hook's own edge z = 6: refused, not
    /// built overlapping itself.
    #[test]
    fn a_trim_grown_across_its_own_outline_is_refused() {
        let mut k = Kernel::default();
        let hook = [
            (0.0, 0.0),
            (30.0, 0.0),
            (30.0, 30.0),
            (4.0, 30.0),
            (4.0, 10.0),
            (10.0, 10.0),
            (10.0, 24.0),
            (24.0, 24.0),
            (24.0, 6.0),
            (0.0, 6.0),
        ];
        let (b, f) = unrolled_face(&mut k, 35.0, &hook);
        let tip = edge_at(&k, &b, unrolled_point(7.0, 10.0));
        match extend_trim_on_surface(&mut k, &b, f, tip, 5.0, Continuity::Natural) {
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::CrossesOutline,
                distance: None,
                ..
            }) => {}
            other => panic!("{:?}", other.map(|_| ())),
        }
    }

    /// The flat cut's half face on the whole cylinder (u 0 to 360, periodic), its side x = 10 on
    /// the seam: the loop's winding is the kernel's, across the seam; the top moved 5 up gives
    /// the half cylinder 20 high, 200 pi.
    #[test]
    fn a_half_face_with_a_side_on_the_seam_grows() {
        let mut k = Kernel::default();
        let s = cylinder(&k, 360.0, 20.0);
        let (b, f) = face_on(
            &mut k,
            s,
            vec![
                (flat_top(0.0), OrientType::Same),
                (
                    line([-10.0, 0.0, 0.0], [-10.0, 0.0, 15.0]),
                    OrientType::Same,
                ),
                (flat_top(15.0), OrientType::Opposite),
                (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural).unwrap();
        let a = area(&k, &mut out);
        assert!((a - 200.0 * PI).abs() < 1e-6 * 200.0 * PI, "{a}");
    }

    /// The issue's cylinder `x^2+y^2=100` below `z=22-slope*x`. Integrating the area element
    /// `10 dtheta dz` gives `10 integral_0^2pi (22-slope*10*cos(theta)+23) dtheta = 900*pi`
    /// after translating its rim 23 along the rulings. Volume is zero: the sheet encloses
    /// no material. Growing the bottom by 5 gives
    /// `10 integral_0^2pi (22-slope*10*cos(theta)+5) dtheta = 540*pi`, keeping the top unchanged.
    /// Its two seam uses must still share one edge. The mirrored cut and a flat rim use
    /// the same construction; the latter already grows correctly by its geodesic offset.
    /// Both conic storage forms are exercised, also with spline seams and the face turned
    /// over (swapping its surface parameters and reversing its loop uses).
    #[test]
    fn a_closed_planar_rim_can_grow_past_its_geodesic_focal_distance() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};

        let mut k = Kernel::default();
        for (slope, spline, turned) in [
            (1.0_f64, false, false),
            (-1.0, false, true),
            (0.0, false, false),
            (1.0, true, false),
            (-1.0, true, true),
            (0.0, true, true),
        ] {
            let scale = (1.0 + slope * slope).sqrt();
            let ellipse = Ellipse::new(
                &k,
                Point3::new(0.0, 0.0, 22.0),
                Vec3::new(1.0, 0.0, -slope) / scale,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 360.0),
                10.0 * scale,
                10.0,
                &EllipseOptions::default(),
            )
            .unwrap();
            let top = if spline {
                Curve::from(ellipse.base().clone())
            } else {
                Curve::from(ellipse)
            };
            let seam = |a, z| {
                let curve = line(a, z);
                if spline {
                    let CurveKind::Line(line) = curve.kind() else {
                        panic!("a straight seam");
                    };
                    Curve::from(line.base_with_nurb().unwrap().into_owned())
                } else {
                    curve
                }
            };
            let circle = Curve::from(create_arc(Point3::ZERO, 10.0, 0.0, 360.0).unwrap());
            let end = 22.0 - 10.0 * slope;
            let surface = cylinder(&k, 360.0, 37.0);
            let (mut b, f) = face_on(
                &mut k,
                surface,
                vec![
                    (circle, OrientType::Same),
                    (seam([10.0, 0.0, 0.0], [10.0, 0.0, end]), OrientType::Same),
                    (top, OrientType::Opposite),
                    (seam([10.0, 0.0, end], [10.0, 0.0, 0.0]), OrientType::Same),
                ],
            );
            if turned {
                face_p1::turn_over(&k, &mut b, f).unwrap();
                b.refresh_cached_topology();
            }
            let rim = edge_at(&k, &b, [0.0, 10.0, 22.0]);
            let mut out = extend_closed_cylindrical_rim(&mut k, &b, f, rim, 23.0)
                .unwrap()
                .expect("a closed planar rim on a cylinder");
            let got = area(&k, &mut out);
            assert!(
                (got - 900.0 * PI).abs() < 1e-6 * 900.0 * PI,
                "{slope}: {got}"
            );
            assert_eq!(out.brep.edge_list().len(), 3);
            assert!(out.added.is_empty());
            edge_at(&k, &out.brep, [0.0, 10.0, 45.0]);
            edge_at(&k, &out.brep, [10.0, 0.0, end + 23.0]);
            // Growing the bottom instead follows the seam in the opposite direction and
            // keeps the slanted top: area 2*pi*10*(22+5)=540*pi.
            let bottom = edge_at(&k, &b, [0.0, 10.0, 0.0]);
            assert_ne!(bottom, rim);
            let ends = b.edge(bottom).unwrap().vertices;
            assert_eq!(ends[0], ends[1], "the bottom is a closed rim, not the seam");
            let mut down = extend_closed_cylindrical_rim(&mut k, &b, f, bottom, 5.0)
                .unwrap()
                .expect("the bottom rim");
            let got = area(&k, &mut down);
            assert!(
                (got - 540.0 * PI).abs() < 1e-6 * 540.0 * PI,
                "{slope}: {got}"
            );
            edge_at(&k, &down.brep, [0.0, 10.0, -5.0]);
            edge_at(&k, &down.brep, [0.0, 10.0, 22.0]);
            assert_eq!(down.brep.edge_list().len(), 3);
            assert!(down.added.is_empty());
            if slope == 0.0 {
                let mut old =
                    extend_trim_on_surface(&mut k, &b, f, bottom, 5.0, Continuity::Natural)
                        .unwrap();
                assert!((area(&k, &mut old) - got).abs() < 1e-6 * 540.0 * PI);
            }
        }
    }

    /// A section of `x^2+y^2=100`, `z=22-slope*x`, split opposite the chart seam into two
    /// arcs. Its area element is `10 dtheta dz`: translating the entire rim by 23 gives
    /// `10 integral_0^2pi (22-10*slope*cos(theta)+23) dtheta = 900*pi`. Moving the bottom
    /// down by 5 instead gives `540*pi`. Both volumes are zero: this sheet encloses no material.
    /// A picked arc is open, but the rim is closed. Either pick must move both arcs, keep
    /// their source identities and keep the seam shared. The mirror, parameter swap on turn
    /// over, and the already-working shallow slope have the same integrals. Every case was
    /// previously rejected by the four-use gate, before the translation could be built.
    #[test]
    fn a_planar_rim_split_at_the_seam_moves_as_one_rim() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};

        let mut k = Kernel::default();
        for (slope, spline, turned) in [
            (1.0_f64, false, false),
            (-1.0, false, true),
            (0.6, true, false),
        ] {
            let scale = (1.0 + slope * slope).sqrt();
            let ellipse = Ellipse::new(
                &k,
                Point3::new(0.0, 0.0, 22.0),
                Vec3::new(1.0, 0.0, -slope) / scale,
                Vec3::Y,
                Extent1d::from_min_max(0.0, 360.0),
                10.0 * scale,
                10.0,
                &EllipseOptions::default(),
            )
            .unwrap();
            let top = if spline {
                Curve::from(ellipse.base().clone())
            } else {
                Curve::from(ellipse)
            };
            let interval = top.natural_interval();
            let middle = interval.evaluate(0.5);
            let mut first = top.copy(&k).unwrap();
            first
                .trim(
                    &k,
                    &mut Extent1d::from_min_max(interval.min(), middle),
                    TrimMode::Silent,
                )
                .unwrap();
            let mut last = top;
            last.trim(
                &k,
                &mut Extent1d::from_min_max(middle, interval.max()),
                TrimMode::Silent,
            )
            .unwrap();
            let end = 22.0 - 10.0 * slope;
            let surface = cylinder(&k, 360.0, 37.0);
            let (mut b, f) = face_on(
                &mut k,
                surface,
                vec![
                    (
                        Curve::from(create_arc(Point3::ZERO, 10.0, 0.0, 360.0).unwrap()),
                        OrientType::Same,
                    ),
                    (line([10.0, 0.0, 0.0], [10.0, 0.0, end]), OrientType::Same),
                    (last, OrientType::Opposite),
                    (first, OrientType::Opposite),
                    (line([10.0, 0.0, end], [10.0, 0.0, 0.0]), OrientType::Same),
                ],
            );
            if turned {
                face_p1::turn_over(&k, &mut b, f).unwrap();
                b.refresh_cached_topology();
            }
            assert_eq!(loops_of(&k, &b, f).unwrap()[0].len(), 5);
            for y in [-10.0, 10.0] {
                let rim = edge_at(&k, &b, [0.0, y, 22.0]);
                let ends = b.edge(rim).unwrap().vertices;
                assert_ne!(ends[0], ends[1], "an open arc of a closed rim");
                let mut out = extend_closed_cylindrical_rim(&mut k, &b, f, rim, 23.0)
                    .unwrap()
                    .expect("the complete planar rim");
                let got = area(&k, &mut out);
                assert!(
                    (got - 900.0 * PI).abs() < 1e-6 * 900.0 * PI,
                    "{slope}: {got}"
                );
                assert_eq!(out.brep.edge_list().len(), 4);
                assert_eq!(out.edges.len(), 4);
                assert!(loops_of(&k, &b, f)
                    .unwrap()
                    .iter()
                    .flatten()
                    .all(|u| out.edges.iter().any(|(from, _)| *from == u.edge)));
                assert!(out.added.is_empty());
                edge_at(&k, &out.brep, [0.0, -10.0, 45.0]);
                edge_at(&k, &out.brep, [0.0, 10.0, 45.0]);
                edge_at(&k, &out.brep, [0.0, 10.0, 0.0]);
            }
            // Picking the single bottom rim must retain both arcs of the slanted top.
            let bottom = edge_at(&k, &b, [0.0, 10.0, 0.0]);
            let mut out = extend_closed_cylindrical_rim(&mut k, &b, f, bottom, 5.0)
                .unwrap()
                .expect("the bottom opposite a subdivided rim");
            let got = area(&k, &mut out);
            assert!(
                (got - 540.0 * PI).abs() < 1e-6 * 540.0 * PI,
                "{slope}: {got}"
            );
            assert_eq!(out.brep.edge_list().len(), 4);
            assert!(out.added.is_empty());
            edge_at(&k, &out.brep, [0.0, -10.0, 22.0]);
            edge_at(&k, &out.brep, [0.0, 10.0, 22.0]);
            edge_at(&k, &out.brep, [0.0, 10.0, -5.0]);
        }
    }

    /// The whole cylinder cut flat at 15 (its seam an edge the loop runs along twice): the top
    /// circle moved 5 up gives the cylinder 20 high, 2 pi 10 20 = 400 pi, the seam lengthened
    /// and still one edge. The seam itself is refused: the face lies on both its sides.
    #[test]
    fn a_whole_cylinder_grows_its_top_and_refuses_its_seam() {
        let mut k = Kernel::default();
        let s = cylinder(&k, 360.0, 20.0);
        let circle =
            |h: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, h), 10.0, 0.0, 360.0).unwrap());
        let (b, f) = face_on(
            &mut k,
            s,
            vec![
                (circle(0.0), OrientType::Same),
                (line([10.0, 0.0, 0.0], [10.0, 0.0, 15.0]), OrientType::Same),
                (circle(15.0), OrientType::Opposite),
                (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let top = edge_at(&k, &b, [0.0, 10.0, 15.0]);
        let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural).unwrap();
        let a = area(&k, &mut out);
        assert!((a - 400.0 * PI).abs() < 1e-6 * 400.0 * PI, "{a}");
        assert_eq!(out.brep.edge_list().len(), 3);
        let seam = edge_at(&k, &b, [10.0, 0.0, 7.5]);
        match extend_trim_on_surface(&mut k, &b, f, seam, 5.0, Continuity::Natural) {
            Err(SolidError::Unsupported { reason, .. }) => {
                assert!(reason.contains("runs along twice"), "{reason}");
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
    }

    /// The face on the whole cylinder of radius `10 scale` (its seam at 0 degrees), `20 scale`
    /// high, from `a0` to `a1` degrees round it.
    fn part_tube(k: &mut Kernel, scale: f64, a0: f64, a1: f64) -> (Brep, FaceId) {
        part_tube_within(k, scale, a0, a1, TOL)
    }

    /// [`part_tube`] in a body of the tolerance `tol`.
    fn part_tube_within(k: &mut Kernel, scale: f64, a0: f64, a1: f64, tol: f64) -> (Brep, FaceId) {
        let (r, h) = (10.0 * scale, 20.0 * scale);
        let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(k, &pl, r, r, h, false, false).unwrap();
        c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 360.0, h))
            .unwrap();
        let arc = |z: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, z), r, a0, a1).unwrap());
        let up = |a: f64, z0: f64, z1: f64| line(round(r, a, z0), round(r, a, z1));
        let curves = vec![
            (arc(0.0), OrientType::Same),
            (up(a1, 0.0, h), OrientType::Same),
            (arc(h), OrientType::Opposite),
            (up(a0, h, 0.0), OrientType::Same),
        ];
        face_within(k, Surface::from(c), curves, tol)
    }

    /// The point of the cylinder of radius `r` about z at `a` degrees and height `z`.
    fn round(r: f64, a: f64, z: f64) -> [f64; 3] {
        [
            r * det::cos(a.to_radians()),
            r * det::sin(a.to_radians()),
            z,
        ]
    }

    /// Part tubes ([`part_tube`]) whose side at `a` degrees from the seam, on either hand of it,
    /// is moved to the seam: `10 scale a` along the wall, and a hair less and more (within a tenth
    /// of the tolerance). The side comes to be the seam and the face ends there: `200 scale^2` times the
    /// angle from the seam to the other side, its two arcs each carried on by one of their own.
    /// 2.6e-5 before the seam the face is that much smaller; as much past it, it would lie on the
    /// other side of the seam too: refused.
    #[test]
    fn a_side_moved_to_the_seam_ends_there() {
        let mut k = Kernel::default();
        // (one angle at 100 times the size: the longer the geodesics, the slower)
        for (scale, angles) in [
            (1.0, &[15.0, 30.0, 40.0, 60.0, 90.0][..]),
            (0.01, &[15.0, 30.0, 40.0, 60.0][..]),
            (100.0, &[15.0][..]),
        ] {
            for &a in angles {
                for (a0, a1, side) in [(a, 200.0, a), (160.0, 360.0 - a, 360.0 - a)] {
                    let (b, f) = part_tube(&mut k, scale, a0, a1);
                    let e = edge_at(&k, &b, round(10.0 * scale, side, 10.0 * scale));
                    let to_seam = 10.0 * scale * f64::to_radians(a);
                    let whole = 200.0 * scale * scale * f64::to_radians(200.0);
                    for (off, short) in [
                        (0.0, 0.0),
                        (-1e-9, 0.0),
                        (1e-9, 0.0),
                        (-5e-8, 0.0),
                        (5e-8, 0.0),
                        (-2.6e-5, 2.6e-5),
                    ] {
                        let what = format!("{a0} to {a1}, scale {scale}, off by {off}");
                        let mut out = extend_trim_on_surface(
                            &mut k,
                            &b,
                            f,
                            e,
                            to_seam + off,
                            Continuity::Natural,
                        )
                        .unwrap_or_else(|e| panic!("{what}: {e:?}"));
                        assert_eq!(out.brep.edge_list().len(), 6, "{what}");
                        let (got, want) = (area(&k, &mut out), whole - 20.0 * scale * short);
                        assert!((got - want).abs() < 1e-7 * want, "{what}: {got} vs {want}");
                    }
                    match extend_trim_on_surface(
                        &mut k,
                        &b,
                        f,
                        e,
                        to_seam + 2.6e-5,
                        Continuity::Natural,
                    ) {
                        Err(
                            SolidError::Unsupported { .. }
                            | SolidError::ExtendRefused {
                                refusal: ExtendRefusal::CrossesOutline,
                                ..
                            },
                        ) => {}
                        other => panic!("{a0} to {a1}, scale {scale}: {:?}", other.map(|_| ())),
                    }
                }
            }
        }
    }

    /// The tube from its seam to 330 degrees, its far side moved the 30 degrees left, and the same
    /// from 30 degrees back: the two sides are one edge on the seam, and the tube is whole
    /// (`400 pi`): its two rims each in two arcs, and the seam.
    #[test]
    fn a_side_moved_to_the_side_on_the_seam_closes_the_tube() {
        let mut k = Kernel::default();
        for (a0, a1, side) in [(0.0, 330.0, 330.0), (30.0, 360.0, 30.0)] {
            let (b, f) = part_tube(&mut k, 1.0, a0, a1);
            let e = edge_at(&k, &b, round(10.0, side, 10.0));
            for off in [0.0, -5e-8, 5e-8] {
                let d = 10.0 * 30.0_f64.to_radians() + off;
                let mut out =
                    extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural).unwrap();
                assert_eq!(out.brep.edge_list().len(), 5, "{a0} to {a1}, off by {off}");
                let a = area(&k, &mut out);
                assert!((a - 400.0 * PI).abs() < 1e-8 * 400.0 * PI, "{a}");
            }
        }
    }

    /// `c`, a rational curve about z, stretched `sx` along x and `sy` along y: a circle's arc
    /// becomes the ellipse's, each point at the angle it was drawn from.
    fn stretched(c: &BSplineCurve, sx: f64, sy: f64) -> (Vec<CPoint>, Vec<f64>) {
        let (knots, counts) = c.knots(None).unwrap();
        let knots = knots
            .iter()
            .zip(&counts)
            .flat_map(|(x, m)| (0..*m).map(|_| *x))
            .collect();
        let points = c.control_points().unwrap();
        let points = points.iter().map(|p| CPoint {
            x: p.x * sx,
            y: p.y * sy,
            ..*p
        });
        (points.collect(), knots)
    }

    /// The face on the whole tube over the ellipse of half axes 12 (x, the seam's) and 8, 20 high,
    /// between the points drawn from `a0` and `a1` degrees, in a body of the tolerance `tol`.
    fn part_elliptical_tube(k: &mut Kernel, a0: f64, a1: f64, tol: f64) -> (Brep, FaceId) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let ellipse = |z: f64, a0: f64, a1: f64| {
            let circle = create_arc(Point3::new(0.0, 0.0, z), 1.0, a0, a1).unwrap();
            stretched(&circle, 12.0, 8.0)
        };
        let ((low, knots), (high, _)) = (ellipse(0.0, 0.0, 360.0), ellipse(20.0, 0.0, 360.0));
        let (n, m) = (low.len() - 1, knots.len() - 1);
        let net: Vec<Vec<CPoint>> = low.iter().zip(&high).map(|(a, b)| vec![*a, *b]).collect();
        let up = [0.0, 0.0, 1.0, 1.0];
        let s = BSplineSurface::from_data(n, 1, 2, 1, m, 3, &net, &knots, &up).unwrap();
        let arc = |z: f64| {
            let (points, knots) = ellipse(z, a0, a1);
            let (n, m) = (points.len() - 1, knots.len() - 1);
            Curve::from(BSplineCurve::from_data(3, n, m, 2, &points, &knots).unwrap())
        };
        let side = |a: f64, z0: f64, z1: f64| line(on_ellipse(a, z0), on_ellipse(a, z1));
        let curves = vec![
            (arc(0.0), OrientType::Same),
            (side(a1, 0.0, 20.0), OrientType::Same),
            (arc(20.0), OrientType::Opposite),
            (side(a0, 20.0, 0.0), OrientType::Same),
        ];
        face_within(k, Surface::from(s), curves, tol)
    }

    /// The point of [`part_elliptical_tube`]'s ellipse drawn from `a` degrees, at height `z`.
    fn on_ellipse(a: f64, z: f64) -> [f64; 3] {
        let [x, y, z] = round(1.0, a, z);
        [12.0 * x, 8.0 * y, z]
    }

    /// The length of that ellipse from `a0` to `a1` degrees: the integral of
    /// `sqrt(144 sin^2 + 64 cos^2)` by Simpson's rule on 4000 parts.
    fn ellipse_length(a0: f64, a1: f64) -> f64 {
        let h = (a1 - a0).to_radians() / 4000.0;
        let speed = |i: u32| {
            let a = a0.to_radians() + h * f64::from(i);
            let (x, y) = (12.0 * det::sin(a), 8.0 * det::cos(a));
            (x * x + y * y).sqrt()
        };
        let sum: f64 = (0..2000)
            .map(|i| speed(2 * i) + 4.0 * speed(2 * i + 1) + speed(2 * i + 2))
            .sum();
        h / 3.0 * sum
    }

    /// An imported body carries its file's tolerance, up to a millimetre. A side asked to end short
    /// of the seam by less than that ends where it was asked (or is refused), never on the seam:
    /// - tubes over an ellipse at 0.1, 0.05 short: 20 times the length from the seam to the other
    ///   side less 0.05, 690.82265525;
    /// - the same tube from the seam round to 330 degrees, its far side 0.09 short of it, and from
    ///   30 degrees back: the slit of 0.09 is never closed;
    /// - a round tube at 0.1, 0.09 short: never 0.09 longer; 0.3 short: 6 less than up to the seam
    ///   (nearer it than two tolerances the kernel's check takes no side beside the seam).
    #[test]
    fn a_loose_tolerance_does_not_end_a_side_on_the_seam() {
        let mut k = Kernel::default();
        for (a0, a1, side) in [(40.0, 200.0, 40.0), (160.0, 320.0, 320.0)] {
            let (b, f) = part_elliptical_tube(&mut k, a0, a1, 0.1);
            let e = edge_at(&k, &b, on_ellipse(side, 10.0));
            let d = ellipse_length(0.0, 40.0) - 0.05;
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural).unwrap();
            let (got, want) = (
                area(&k, &mut out),
                20.0 * (ellipse_length(0.0, 200.0) - 0.05),
            );
            assert!((want - 690.822_655_25).abs() < 1e-6, "{want}");
            assert!((got - want).abs() < 1e-4, "{a0} to {a1}: {got} vs {want}");
        }
        let as_asked = |k: &Kernel, out: Result<TrimExtension>, want: f64| match out {
            Ok(mut out) => {
                let got = area(k, &mut out);
                assert!((got - want).abs() < 1e-3, "{got} vs {want}");
            }
            Err(
                SolidError::Unsupported { .. }
                | SolidError::ExtendRefused { .. }
                | SolidError::NotConverged { .. },
            ) => {}
            Err(e) => panic!("{e:?}"),
        };
        for (a0, a1, side) in [(0.0, 330.0, 330.0), (30.0, 360.0, 30.0)] {
            let (b, f) = part_elliptical_tube(&mut k, a0, a1, 0.1);
            let e = edge_at(&k, &b, on_ellipse(side, 10.0));
            let d = ellipse_length(0.0, 30.0) - 0.09;
            let out = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural);
            as_asked(&k, out, 20.0 * (ellipse_length(0.0, 360.0) - 0.09));
        }
        let (b, f) = part_tube_within(&mut k, 1.0, 40.0, 200.0, 0.1);
        let e = edge_at(&k, &b, round(10.0, 40.0, 10.0));
        let to_seam = 10.0 * 40.0_f64.to_radians();
        let whole = 200.0 * 200.0_f64.to_radians();
        let out = extend_trim_on_surface(&mut k, &b, f, e, to_seam - 0.09, Continuity::Natural);
        as_asked(&k, out, whole - 1.8);
        let mut out =
            extend_trim_on_surface(&mut k, &b, f, e, to_seam - 0.3, Continuity::Natural).unwrap();
        let a = area(&k, &mut out);
        assert!((a - (whole - 6.0)).abs() < 1e-4, "{a}");
    }

    /// Past the seam a side is on it within the body's tolerance: a round tube of radius 10 at the
    /// tolerances 1e-5 and 0.1 moved 0.15 and half of one past ends on the seam,
    /// `200 pi 200 / 180`. Moved three past it is not cut short: refused.
    #[test]
    fn a_side_past_the_seam_within_the_tolerance_ends_there() {
        let mut k = Kernel::default();
        for tol in [1e-5, 0.1] {
            for (a0, a1, side) in [(40.0, 200.0, 40.0), (160.0, 320.0, 320.0)] {
                let (b, f) = part_tube_within(&mut k, 1.0, a0, a1, tol);
                let e = edge_at(&k, &b, round(10.0, side, 10.0));
                let to_seam = 10.0 * 40.0_f64.to_radians();
                for past in [0.15, 0.5] {
                    let d = to_seam + past * tol;
                    let mut out =
                        extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural).unwrap();
                    let (got, want) = (area(&k, &mut out), 200.0 * 200.0_f64.to_radians());
                    assert!((got - want).abs() < 1e-5, "{a0} to {a1}: {got} vs {want}");
                }
                let d = to_seam + 3.0 * tol;
                let past = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural);
                assert!(past.is_err(), "{a0} to {a1}, tolerance {tol}");
            }
        }
    }

    /// The way to the seam a few tolerances long: in bodies of the tolerance 0.05 (what a file that
    /// states 0.1 is read at) the side of a round and of an elliptical tube 0.105, 0.15 and 0.19 from
    /// the seam (about, on the ellipse) moved to it, on either hand of it. The old corner stays where it was and the face
    /// ends at the seam: `200 pi 200 / 180` and 20 times the ellipse's length. And the top of a round
    /// tube with a side on the seam moved up as little: its old corner is on the seam and moves along
    /// it, `100 pi / 9` times the height.
    #[test]
    fn a_way_to_the_seam_of_a_few_tolerances_leaves_the_old_corner() {
        let mut k = Kernel::default();
        for d in [0.105, 0.15, 0.19] {
            let (on_circle, on_oval) = ((d / 10.0_f64).to_degrees(), (d / 8.0_f64).to_degrees());
            for high in [false, true] {
                for oval in [false, true] {
                    let a = if oval { on_oval } else { on_circle };
                    let (a0, a1, side) = if high {
                        (160.0, 360.0 - a, 360.0 - a)
                    } else {
                        (a, 200.0, a)
                    };
                    let (b, f, pick, way, want) = if oval {
                        let (b, f) = part_elliptical_tube(&mut k, a0, a1, 0.05);
                        let want = 20.0 * ellipse_length(0.0, 200.0);
                        (b, f, on_ellipse(side, 10.0), ellipse_length(0.0, a), want)
                    } else {
                        let (b, f) = part_tube_within(&mut k, 1.0, a0, a1, 0.05);
                        let want = 200.0 * 200.0_f64.to_radians();
                        (b, f, round(10.0, side, 10.0), d, want)
                    };
                    let e = edge_at(&k, &b, pick);
                    let mut out =
                        extend_trim_on_surface(&mut k, &b, f, e, way, Continuity::Natural)
                            .unwrap_or_else(|e| panic!("{a0} to {a1}, oval {oval}: {e:?}"));
                    assert_eq!(out.brep.edge_list().len(), 6, "{a0} to {a1}, oval {oval}");
                    let got = area(&k, &mut out);
                    assert!(
                        (got - want).abs() < 1e-4,
                        "{a0} to {a1}, oval {oval}: {got} vs {want}"
                    );
                }
            }
            let (b, f) = part_tube_within(&mut k, 1.0, 0.0, 200.0, 0.05);
            let top = edge_at(&k, &b, round(10.0, 100.0, 20.0));
            let mut out =
                extend_trim_on_surface(&mut k, &b, f, top, d, Continuity::Natural).unwrap();
            let (got, want) = (area(&k, &mut out), 2000.0 * PI / 180.0 * (20.0 + d));
            assert!((got - want).abs() < 1e-4, "{d} up: {got} vs {want}");
        }
    }

    /// The torus of radii 10 and 3 above z = 2, its outer rim (3 asin(2 / 3) up its section from the
    /// seam at z = 0) moved down to 0.05 and to 0.002 short of it, in bodies of the tolerances 0.05
    /// and 0.005. Between the section's angles `v` and `pi - asin(2 / 3)` the area is
    /// `2 pi 3 (10 (pi - asin(2 / 3) - v) + 3 (2 / 3 - sin v))`: 488.24092646 and 492.16159046
    /// (492.32495 up to the seam), met within a tenth of the tolerance times the rim's 26 pi.
    #[test]
    fn a_loose_torus_ends_as_far_short_of_its_seam_as_asked() {
        use crate::surface::torus::{Torus, TorusOptions};
        let mut k = Kernel::default();
        let v0 = det::asin(2.0 / 3.0);
        for (tol, short, known) in [(0.05, 0.05, 488.240_926_46), (0.005, 0.002, 492.161_590_46)] {
            let whole = Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0);
            let options = TorusOptions::default();
            let torus =
                Torus::new(&k, Vec3::ZERO, Vec3::X, Vec3::Y, whole, 10.0, 3.0, options).unwrap();
            let (cos, z) = (det::cos(v0), 2.0);
            let rim =
                |r: f64| Curve::from(create_arc(Point3::new(0.0, 0.0, z), r, 0.0, 360.0).unwrap());
            // the section over the seam in the plane y = 0, from the outer rim up and over
            let section = {
                let pl = Axis2Placement::new(Point3::new(10.0, 0.0, 0.0), Vec3::X, Vec3::Z);
                let (from, to) = (v0.to_degrees(), 180.0 - v0.to_degrees());
                let quadratic = crate::nurbs::b_spline_curve::NurbCircleParam::Quadratic;
                Curve::from(
                    BSplineCurve::create_circle_segment(3, &pl, 3.0, from, to, quadratic).unwrap(),
                )
            };
            let curves = vec![
                (rim(10.0 + 3.0 * cos), OrientType::Same),
                (section.copy(&k).unwrap(), OrientType::Same),
                (rim(10.0 - 3.0 * cos), OrientType::Opposite),
                (section, OrientType::Opposite),
            ];
            let (b, f) = face_within(&mut k, Surface::from(torus), curves, tol);
            let e = edge_at(&k, &b, [0.0, 10.0 + 3.0 * cos, z]);
            let d = 3.0 * v0 - short;
            let mut out = extend_trim_on_surface(&mut k, &b, f, e, d, Continuity::Natural).unwrap();
            let v = short / 3.0;
            let want = 6.0 * PI * (10.0 * (PI - v0 - v) + 3.0 * (2.0 / 3.0 - det::sin(v)));
            assert!((want - known).abs() < 1e-7, "{want}");
            let got = area(&k, &mut out);
            assert!(
                (got - want).abs() < 0.1 * tol * 26.0 * PI,
                "{got} vs {want}"
            );
        }
    }

    /// A closed tube of two cubic spans whose parameter comes to a stand at (14, 0), halfway round
    /// from its seam up the z axis: 1e-9 short of that the derivative times the way to the seam is
    /// under 1e-7, and the seam is 14 away. A point 1e-6 from the seam in the parameter lies
    /// `3e-6 |(5, -3)|` = 1.7493e-5 from it.
    #[test]
    fn the_seam_is_as_far_as_it_is_in_space_where_the_parameter_runs_slowly() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = Kernel::default();
        let round = [
            [0.0, 0.0],
            [5.0, -3.0],
            [14.0, 0.0],
            [14.0, 0.0],
            [14.0, 8.0],
            [-5.0, 3.0],
            [0.0, 0.0],
        ];
        let net: Vec<Vec<CPoint>> = round
            .iter()
            .map(|&[x, y]| [0.0, 20.0].map(|z| CPoint::new(x, y, z, 1.0)).to_vec())
            .collect();
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let up = [0.0, 0.0, 1.0, 1.0];
        let s = BSplineSurface::from_data(6, 1, 3, 1, 10, 3, &net, &knots, &up).unwrap();
        let s = Surface::from(s);
        let dom = Extent2d::from_bounds(0.0, 0.0, 2.0, 1.0);
        let at = |u: f64| {
            let uv = Point2::new(u, 0.5);
            let p = s.evaluate_point(&k, uv).unwrap();
            let (su, _) = tangents(&k, &s, uv).unwrap();
            let by = beside_seam(&k, &s, &dom, SurfParamType::U, uv, p).unwrap();
            (by.expect("a side").distance, su.length() * u)
        };
        let (far, estimate) = at(1.0 - 1e-9);
        assert!(estimate < 1e-7, "{estimate}");
        assert!((far - 14.0).abs() < 1e-6, "{far}");
        let (near, _) = at(1e-6);
        assert!((near - 1.7493e-5).abs() < 1e-8, "{near}");
    }

    /// The seam's piece takes an edge's place only where the whole edge is proved beside it: an edge
    /// 20 long up a straight seam with a bump of 0.001 between 10.3 and 10.5 (between two of 33 even
    /// points, 10 and 10.625) is not, the same edge without it is, whichever way it runs. On a
    /// closed seam an edge that ends where the seam starts is the piece up to its other end.
    #[test]
    fn an_edge_with_a_narrow_bump_is_not_the_seam() {
        let k = Kernel::default();
        let seam = line([10.0, 0.0, 0.0], [10.0, 0.0, 20.0]);
        for bump in [0.0, 1e-3] {
            for back in [false, true] {
                let mut points: Vec<CPoint> = [
                    (0.0, 0.0),
                    (10.3, 0.0),
                    (10.4, bump),
                    (10.5, 0.0),
                    (20.0, 0.0),
                ]
                .iter()
                .map(|&(z, out)| CPoint::new(10.0 + out, 0.0, z, 1.0))
                .collect();
                let mut knots = vec![0.0, 0.0, 10.3, 10.4, 10.5, 20.0, 20.0];
                let ivl = seam.natural_interval();
                let mut ends = [ivl.min(), ivl.max()];
                if back {
                    points.reverse();
                    knots = vec![0.0, 0.0, 9.5, 9.6, 9.7, 20.0, 20.0];
                    ends.reverse();
                }
                let c = Curve::from(BSplineCurve::from_data(3, 4, 6, 1, &points, &knots).unwrap());
                let on = piece_of_seam(&k, &seam, &c, ends, 1e-5, [1e-6; 2]).unwrap();
                assert_eq!(
                    on.map(|(_, up)| up),
                    (bump == 0.0).then_some(!back),
                    "{bump}"
                );
            }
        }
        let arc = |a0: f64, a1: f64| {
            Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, a0, a1).unwrap())
        };
        let ring = arc(0.0, 360.0);
        let ivl = ring.natural_interval();
        let ends = [ivl.evaluate(0.75), ivl.min()];
        let (piece, up) = piece_of_seam(&k, &ring, &arc(270.0, 360.0), ends, 1e-5, [1e-6; 2])
            .unwrap()
            .expect("the last quarter");
        assert!(up);
        let from = piece
            .evaluate_point(&k, piece.natural_interval().min())
            .unwrap();
        assert!(
            (from - Vec3::new(0.0, -10.0, 0.0)).length() < 1e-9,
            "{from:?}"
        );
        // the first quarter's end is no end of the last one
        let ends = [ivl.evaluate(0.75), ivl.evaluate(0.25)];
        let none = piece_of_seam(&k, &ring, &arc(270.0, 360.0), ends, 1e-5, [1e-6; 2]).unwrap();
        assert!(none.is_none());
    }

    /// A curve's end put at a point near it: a line, a B-spline and a rational one, each end.
    #[test]
    fn an_end_is_put_where_it_belongs() {
        let k = Kernel::default();
        let nudge = Vec3::new(3e-7, -2e-7, 1e-7);
        let quarter = Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 90.0).unwrap());
        let rational = Curve::from(quarter.bspline_part(&k).unwrap().unwrap().into_owned());
        for c in [line([0.0, 0.0, 0.0], [0.0, 0.0, 20.0]), rational] {
            let ivl = c.natural_interval();
            for last in [false, true] {
                let ends = |c: &Curve| {
                    let i = c.natural_interval();
                    let at = |t: f64| c.evaluate_point(&k, t).unwrap();
                    (at(i.min()), at(i.max()))
                };
                let (a, z) = ends(&c);
                let q = if last { z } else { a } + nudge;
                let (a1, z1) = ends(&ended_at(&k, &c, last, q, TOL).unwrap());
                let (moved, kept) = if last { (z1, a1 - a) } else { (a1, z1 - z) };
                assert!(
                    (moved - q).length() < 1e-13 && kept.length() < 1e-13,
                    "{ivl:?}"
                );
            }
        }
        // a fitted arc of radius 10, 0.15 long through 31 points, put 0.05 back from either end: cut
        // there, 0.1 long, not turned back over the ten points past it
        let at = |s: f64| Vec3::new(10.0 * det::cos(s / 10.0), 10.0 * det::sin(s / 10.0), 0.0);
        let params: Vec<f64> = (0..=30).map(|i| f64::from(i) * 0.005).collect();
        let points: Vec<Vec3> = params.iter().map(|&s| at(s)).collect();
        let method = crate::nurbs::crv_fit::p1::ParamMethod::ChordLength;
        let arc = Curve::from(
            BSplineCurve::create_interpolating_curve_with_params(
                method,
                3,
                3,
                &points,
                &[],
                None,
                false,
                Some(&params),
            )
            .unwrap(),
        );
        for (last, q) in [(true, at(0.1)), (false, at(0.05))] {
            let cut = ended_at(&k, &arc, last, q, 0.1).unwrap();
            let long = cut.length(&k, &cut.natural_interval(), 1e-9).unwrap();
            assert!((long - 0.1).abs() < 1e-8, "{last}: {long}");
        }
    }

    /// The whole cylinder below the plane z = 15 - 0.3 (x cos a + y sin a), its top one ellipse
    /// from the seam x = 10 round to it. Moved up 2 across the cylinder, whichever way `a` the
    /// plane leans: unrolled the top is one period of a wave, and its parallel curve 2 away is
    /// one of the same turning (none over a period), so the band between them is 2 L, with L the
    /// top's length, the integral of 10 sqrt(1 + 0.09 sin^2 t) over a turn. Area 300 pi + 2 L.
    /// Where the plane does not lean along the seam's side the moved top's ends lie beside the
    /// seam, which crosses it a little farther along: the seam is lengthened to there and stays
    /// one edge, the top one closed edge.
    #[test]
    fn a_whole_cylinder_cut_at_a_slant_grows_its_top_whichever_way_it_leans() {
        let n = 256;
        let length = (0..n)
            .map(|i| {
                let c = det::cos(2.0 * PI * f64::from(i) / f64::from(n));
                (1.0 + 0.09 * c * c).sqrt()
            })
            .sum::<f64>()
            * 20.0
            * PI
            / f64::from(n);
        let want = 300.0 * PI + 2.0 * length;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        for lean in [0.0, 37.0, 90.0, 180.0, 215.0, 270.0] {
            let (sin, cos) = det::sin_cos(PI * lean / 180.0);
            let z = |x: f64, y: f64| 15.0 - 0.3 * (x * cos + y * sin);
            // the circle's rational quarters lifted onto the plane, an affine map
            let net: Vec<CPoint> = [
                (10.0, 0.0, 1.0),
                (10.0, 10.0, w),
                (0.0, 10.0, 1.0),
                (-10.0, 10.0, w),
                (-10.0, 0.0, 1.0),
                (-10.0, -10.0, w),
                (0.0, -10.0, 1.0),
                (10.0, -10.0, w),
                (10.0, 0.0, 1.0),
            ]
            .iter()
            .map(|&(x, y, wt)| CPoint::new(x * wt, y * wt, z(x, y) * wt, wt))
            .collect();
            let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
            let top = Curve::from(BSplineCurve::from_data(3, 8, 11, 2, &net, &knots).unwrap());
            let mut k = Kernel::default();
            let s = cylinder(&k, 360.0, 20.0);
            let bottom = Curve::from(create_arc(Point3::ZERO, 10.0, 0.0, 360.0).unwrap());
            let h = z(10.0, 0.0);
            let (b, f) = face_on(
                &mut k,
                s,
                vec![
                    (bottom, OrientType::Same),
                    (line([10.0, 0.0, 0.0], [10.0, 0.0, h]), OrientType::Same),
                    (top, OrientType::Opposite),
                    (line([10.0, 0.0, h], [10.0, 0.0, 0.0]), OrientType::Same),
                ],
            );
            let e = edge_at(&k, &b, [-10.0, 0.0, z(-10.0, 0.0)]);
            for how in [Continuity::Natural, Continuity::Curvature] {
                let mut out = extend_trim_on_surface(&mut k, &b, f, e, 2.0, how)
                    .unwrap_or_else(|err| panic!("leaning {lean}, {how:?}: {err:?}"));
                let a = area(&k, &mut out);
                assert!(
                    (a - want).abs() < 1e-6 * want,
                    "leaning {lean}, {how:?}: {a} vs {want}"
                );
                assert_eq!(out.brep.edge_list().len(), 3, "leaning {lean}, {how:?}");
                assert!(out.added.is_empty(), "leaning {lean}, {how:?}");
            }
        }
    }

    /// The half cylinder's top made of two quarter ellipses meeting at (0, 10, 10) with a
    /// thousandth of a radian between them (unrolled): the slanted cut's first quarter
    /// (z = 15 - y / 2, level there) and the plane z = 10 + x / 1000 beyond (sloping down by a
    /// thousandth there), one rational quadratic with a double knot at the joint. Its two
    /// halves' offsets 5 across end 2 5 sin(1/2000) = 0.005 apart there, far past the
    /// tolerance: refused, not joined over the gap.
    #[test]
    fn an_edge_with_a_corner_within_it_is_refused() {
        let mut k = Kernel::default();
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64, z: f64, wt: f64| CPoint {
            x: x * wt,
            y: y * wt,
            z: z * wt,
            w: wt,
        };
        let net = [
            p(10.0, 0.0, 15.0, 1.0),
            p(10.0, 10.0, 10.0, w),
            p(0.0, 10.0, 10.0, 1.0),
            p(-10.0, 10.0, 10.0 - 0.01, w),
            p(-10.0, 0.0, 10.0 - 0.01, 1.0),
        ];
        let kinked = Curve::from(
            BSplineCurve::from_data(3, 4, 7, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0])
                .unwrap(),
        );
        let s = half_cylinder_at(&k, false, 0.0);
        let (b, f) = face_on(
            &mut k,
            s,
            vec![
                (flat_top(0.0), OrientType::Same),
                (
                    line([-10.0, 0.0, 0.0], [-10.0, 0.0, 9.99]),
                    OrientType::Same,
                ),
                (kinked, OrientType::Opposite),
                (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let top = edge_at(
            &k,
            &b,
            unrolled_point(15.0 * PI / 2.0, 10.0 - 0.01 * det::sin(PI / 4.0)),
        );
        let s = b.face(f).unwrap().surface.clone().unwrap();
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let edge = b.edge(top).unwrap();
        let c = edge.curve.clone().unwrap();
        // into the face (on its own box): the pieces' offsets themselves
        match offset_by_pieces(&k, &s, &dom, &c, &edge.interval, 5.0, Side::Left, TOL) {
            Err(SolidError::Unsupported { reason, .. }) => {
                assert!(reason.contains("corner within it"), "{reason}");
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
        match extend_trim_on_surface(&mut k, &b, f, top, 5.0, Continuity::Natural) {
            Err(SolidError::Unsupported { reason, .. }) => {
                assert!(reason.contains("corner within it"), "{reason}");
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
    }

    /// On the skewed patch S(u, v) = (w, v, w^2 / 20), w = u + 100 v (u -1 to 1, v 0 to 1;
    /// its derivative across the side v = 0, `S_v = (100, 1, 10 w)`, runs mostly along it), the
    /// curve (x, -10 tol, x^2 / 20), x from -0.1 to 0.1, lies ten tolerances out across that
    /// side all along (the side's own points moved -10 tol in y, square to `S_u` there): the side
    /// is crossed. Measured along the whole `S_v` it would read a hundredth of that, inside.
    #[test]
    fn a_side_of_a_skewed_patch_is_crossed_square_to_it() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let k = Kernel::default();
        // the biquadratic's net: each coordinate's blossom at u-arguments (0, 0), (0, 1),
        // (1, 1) of t = (u + 1) / 2 and the same v-arguments
        let g = |t: f64, v: f64| 2.0 * t - 1.0 + 100.0 * v;
        let args = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
        let pw: Vec<Vec<CPoint>> = args
            .iter()
            .map(|&[t1, t2]| {
                args.iter()
                    .map(|&[v1, v2]| {
                        let x = g(0.5 * (t1 + t2), 0.5 * (v1 + v2));
                        let z = (g(t1, v1) * g(t2, v2) + g(t1, v2) * g(t2, v1)) / 40.0;
                        CPoint::new(x, 0.5 * (v1 + v2), z, 1.0)
                    })
                    .collect()
            })
            .collect();
        let s = Surface::from(
            BSplineSurface::from_data(
                2,
                2,
                2,
                2,
                5,
                5,
                &pw,
                &[-1.0, -1.0, -1.0, 1.0, 1.0, 1.0],
                &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let whole = Extent2d::from_bounds(-1.0, 0.0, 1.0, 1.0);
        let on = s.evaluate_point(&k, Point2::new(0.5, 0.25)).unwrap();
        let w = 0.5 + 25.0;
        assert!(
            on.distance(Point3::new(w, 0.25, w * w / 20.0)) <= 1e-9,
            "{on:?}"
        );
        let dy = -10.0 * TOL;
        let net = [
            CPoint::new(-0.1, dy, 0.0005, 1.0),
            CPoint::new(0.0, dy, -0.0005, 1.0),
            CPoint::new(0.1, dy, 0.0005, 1.0),
        ];
        let out = Curve::from(
            BSplineCurve::from_data(3, 2, 5, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
        );
        let crossed = sides_crossed(&k, &s, &whole, std::iter::once(&out), TOL).unwrap();
        assert_eq!(crossed, vec![BoxSide::VMin]);
    }

    /// The grown face faces the way the old one did, at the picked edge's middle, for the face
    /// as built and turned over (its surface's u and v swapped, its normal the other way).
    #[test]
    fn the_grown_face_faces_the_way_the_old_one_did() {
        let mut k = Kernel::default();
        let (mut b, f) = trimmed_face(&mut k, false, slanted_top(), 15.0);
        let top = edge_at(&k, &b, [0.0, 10.0, 10.0]);
        let mid = [0.0, 10.0, 10.0];
        for turned in [false, true] {
            if turned {
                face_p1::turn_over(&k, &mut b, f).unwrap();
                b.refresh_cached_topology();
            }
            let was = facing(&k, &b, f, mid);
            for how in [Continuity::Natural, Continuity::Curvature] {
                let out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, how)
                    .unwrap_or_else(|e| panic!("{turned} {how:?}: {e:?}"));
                let now = facing(&k, &out.brep, out.face, mid);
                assert!(
                    now.dot(was) > 1.0 - 1e-9,
                    "{turned} {how:?}: {now:?} vs {was:?}"
                );
            }
        }
    }

    /// The slanted cut's quarter (u 0 to 90), its top the slanted ellipse over [0, 1 + 1e-13]:
    /// its quarter knot at 1 lies 1e-13 from its end, within the tolerance along it, and makes
    /// no piece. Moved 5 up it grows as half the slanted cut does (the end at u = 90 has its
    /// normal straight up: no corner piece there): `slanted_area(5) / 2`.
    #[test]
    fn a_knot_at_an_edges_end_makes_no_piece() {
        let mut k = Kernel::default();
        let mut top = slanted_top();
        let mut ivl = Extent1d::from_raw(0.0, 1.0 + 1e-13);
        top.trim(&k, &mut ivl, TrimMode::Silent).unwrap();
        let (knots, _) = top.knots(&k, None).unwrap();
        assert!(knots.contains(&1.0), "{knots:?}");
        let end = top
            .evaluate_point(&k, top.natural_interval().max())
            .unwrap();
        let s = half_cylinder_at(&k, false, 0.0);
        let (b, f) = face_on(
            &mut k,
            s,
            vec![
                (
                    Curve::from(create_arc(Point3::ZERO, 10.0, 0.0, 90.0).unwrap()),
                    OrientType::Same,
                ),
                (
                    line([0.0, 10.0, 0.0], [end.x, end.y, end.z]),
                    OrientType::Same,
                ),
                (top, OrientType::Opposite),
                (line([10.0, 0.0, 15.0], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let e = edge_at(
            &k,
            &b,
            unrolled_point(5.0 * PI / 2.0, 15.0 - 5.0 * det::sin(PI / 4.0)),
        );
        let mut out = extend_trim_on_surface(&mut k, &b, f, e, 5.0, Continuity::Natural).unwrap();
        let a = area(&k, &mut out);
        let want = 0.5 * slanted_area(5.0);
        assert!((a - want).abs() < 1e-6 * want, "{a} vs {want}");
    }

    /// Half the cone of radius 10 at z = 0 narrowing to 5 at z = 20, cut flat at z = 18
    /// (radius 5.5): its top moved 5 up the cone (along its generator, 5 20 / sqrt(20^2 + 5^2)
    /// up) past the surface's own top, which is continued. Area: half the frustum's lateral
    /// area, pi (10 + r) l / 2, l the generator's length to the new top.
    #[test]
    fn a_cone_cut_flat_grows_up_its_generator() {
        let mut k = Kernel::default();
        let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(&k, &pl, 10.0, 5.0, 20.0, false, false).unwrap();
        c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0))
            .unwrap();
        let arc = |h: f64, r: f64| {
            Curve::from(create_arc(Point3::new(0.0, 0.0, h), r, 0.0, 180.0).unwrap())
        };
        let (b, f) = face_on(
            &mut k,
            Surface::from(c),
            vec![
                (arc(0.0, 10.0), OrientType::Same),
                (line([-10.0, 0.0, 0.0], [-5.5, 0.0, 18.0]), OrientType::Same),
                (arc(18.0, 5.5), OrientType::Opposite),
                (line([5.5, 0.0, 18.0], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let top = edge_at(&k, &b, [0.0, 5.5, 18.0]);
        let slant = (1.0 + 1.0 / 16.0_f64).sqrt();
        let z = 18.0 + 5.0 / slant;
        let want = PI * (10.0 + (10.0 - z / 4.0)) * z * slant / 2.0;
        for how in [
            Continuity::Natural,
            Continuity::Tangent,
            Continuity::Curvature,
        ] {
            let mut out = extend_trim_on_surface(&mut k, &b, f, top, 5.0, how)
                .unwrap_or_else(|e| panic!("{how:?}: {e:?}"));
            let a = area(&k, &mut out);
            assert!((a - want).abs() < 1e-6 * want, "{how:?}: {a} vs {want}");
            assert!((top_z(&out.brep) - z).abs() < 1e-6, "{how:?}");
        }
    }

    /// Refused: a neighbour meeting the moved edge at a shallow angle, the top cut by
    /// z = 25 - 2 y (slope 2 unrolled at the sides: the ruling meets the moved top's end tangent
    /// at atan(1/2) = 26.6 degrees, its corner d sqrt 5 = 2.24 d up, past the reach 2 d).
    #[test]
    fn a_shallow_neighbour_is_refused() {
        let mut k = Kernel::default();
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let p = |x: f64, y: f64, wt: f64| CPoint {
            x: x * wt,
            y: y * wt,
            z: (25.0 - 2.0 * y) * wt,
            w: wt,
        };
        let net = [
            p(10.0, 0.0, 1.0),
            p(10.0, 10.0, w),
            p(0.0, 10.0, 1.0),
            p(-10.0, 10.0, w),
            p(-10.0, 0.0, 1.0),
        ];
        let steep = Curve::from(
            BSplineCurve::from_data(3, 4, 7, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0])
                .unwrap(),
        );
        let s = cylinder(&k, 180.0, 30.0);
        let (b, f) = face_on(
            &mut k,
            s,
            vec![
                (flat_top(0.0), OrientType::Same),
                (
                    line([-10.0, 0.0, 0.0], [-10.0, 0.0, 25.0]),
                    OrientType::Same,
                ),
                (steep, OrientType::Opposite),
                (line([10.0, 0.0, 25.0], [10.0, 0.0, 0.0]), OrientType::Same),
            ],
        );
        let top = edge_at(&k, &b, [0.0, 10.0, 5.0]);
        match extend_trim_on_surface(&mut k, &b, f, top, 2.0, Continuity::Natural) {
            Err(SolidError::Unsupported { reason, .. }) => {
                assert!(reason.contains("never meets"), "{reason}");
            }
            other => panic!("{:?}", other.map(|_| ())),
        }
    }

    /// The cubic B-spline sheet over x in [-2, 18] and y in [0, 10] (its parameters x and y: each
    /// control point at its Greville abscissae, so the surface is the plane z = 0, linear
    /// precision), with knots at the integers and a run of knots 0.02 apart at x 8.30 to 8.38
    /// and 0.04 apart at y 6.92 to 7.08 (7 one of the integers), the one control point whose
    /// basis lives on exactly that box raised `bump` in z. Its basis peaks at 2/3 in each direction (a
    /// uniform cubic's), so the surface rises 4/9 of `bump` at (8.34, 7) and is z = 0 off the box.
    fn narrow_bump_sheet(bump: f64) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let clamped = |lo: f64, hi: f64, extra: &[f64]| {
            let mut inner: Vec<f64> = ((lo as i32 + 1)..(hi as i32)).map(f64::from).collect();
            inner.extend_from_slice(extra);
            inner.sort_by(f64::total_cmp);
            let mut u = vec![lo; 4];
            u.extend(inner);
            u.extend([hi; 4]);
            u
        };
        let u = clamped(-2.0, 18.0, &[8.30, 8.32, 8.34, 8.36, 8.38]);
        let v = clamped(0.0, 10.0, &[6.92, 6.96, 7.04, 7.08]);
        let greville = |t: &[f64]| -> Vec<f64> {
            (0..t.len() - 4)
                .map(|i| (t[i + 1] + t[i + 2] + t[i + 3]) / 3.0)
                .collect()
        };
        let (gu, gv) = (greville(&u), greville(&v));
        // the control point whose basis spans 8.30 to 8.38 (and 6.92 to 7.08): its first knot
        let iu = u.iter().position(|&x| x == 8.30).unwrap();
        let iv = v.iter().position(|&x| x == 6.92).unwrap();
        let pw: Vec<Vec<CPoint>> = gu
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                gv.iter()
                    .enumerate()
                    .map(|(j, &y)| {
                        let z = if i == iu && j == iv { bump } else { 0.0 };
                        CPoint::new(x, y, z, 1.0)
                    })
                    .collect()
            })
            .collect();
        Surface::from(
            BSplineSurface::from_data(
                gu.len() - 1,
                gv.len() - 1,
                3,
                3,
                u.len() - 1,
                v.len() - 1,
                &pw,
                &u,
                &v,
            )
            .unwrap(),
        )
    }

    /// The line y = 5 from x = 0 to 16 on [`narrow_bump_sheet`], moved 2 across it to its left
    /// (+y about the normal +z): the geodesic offset is the line y = 7, z = 0, built through 17
    /// stations at the integers and measured at the spans' middles and quarter points, every
    /// one off the bump's box (8.30 to 8.38). On the flat sheet it is accepted. With a bump of
    /// 1e-4 (the sheet 4.4e-5 above the line at x = 8.34, 44 tolerances) the measured gaps
    /// still pass (each within a tenth of the tolerance, which alone accepted it before) but the
    /// curve is not within the tolerance of the surface: refused, not built into a face off it.
    #[test]
    fn a_moved_edge_off_its_surface_between_the_points_read_is_refused() {
        let k = Kernel::default();
        let edge = line([0.0, 5.0, 0.0], [16.0, 5.0, 0.0]);
        let ivl = edge.natural_interval();
        let flat = narrow_bump_sheet(0.0);
        let dom = flat.natural_uv_domain_with_nurb(&k).unwrap();
        let moved = offset_by_pieces(&k, &flat, &dom, &edge, &ivl, 2.0, Side::Left, TOL).unwrap();
        let p = moved.evaluate_point(&k, 0.52125).unwrap();
        assert!(p.distance(Point3::new(8.34, 7.0, 0.0)) <= 1e-9, "{p:?}");
        // its gap was enclosed (proved), not taken on the measured gaps alone
        assert_eq!(k.work_counters.moved_edges_unproved(), 0);

        let bumped = narrow_bump_sheet(1e-4);
        let dom = bumped.natural_uv_domain_with_nurb(&k).unwrap();
        let top = bumped.evaluate_point(&k, Point2::new(8.34, 7.0)).unwrap();
        assert!((top.z - 4.0e-5 / 0.9).abs() <= 1e-12, "{top:?}");
        // what was measured passes: the offset through the stations, its gaps at the spans'
        // middles and quarter points within a tenth of the tolerance
        let off =
            geodesic_offset(&k, &bumped, &dom, &edge, &ivl, 2.0, Side::Left, 0.1 * TOL).unwrap();
        let between =
            geodesic_offset_between(&k, &bumped, &dom, &edge, &off, 2.0, Side::Left, 0.1 * TOL)
                .unwrap();
        assert!(
            off.worst.max(between) <= 0.1 * TOL,
            "{} {between}",
            off.worst
        );
        // the curve runs 4.4e-5 under the bump
        let under = off.curve.evaluate_point(&k, 0.52125).unwrap();
        assert!(under.distance(top) >= 40.0 * TOL, "{under:?} {top:?}");
        assert!(matches!(
            offset_by_pieces(&k, &bumped, &dom, &edge, &ivl, 2.0, Side::Left, TOL),
            Err(SolidError::Unsupported { .. })
        ));
    }

    /// A moved edge whose bound the bisection stops open (its budget, forced here with
    /// [`crate::query::curve_surface_gap::with_depth_cap`]) is not enclosed: taken on its
    /// measured gaps and counted, not refused as proved off the surface (#32004 review). The arch
    /// `z = h - c (x - 8)^2` over x 0..16 at y = 7 on the flat [`narrow_bump_sheet`], its top a
    /// picometre under the tolerance, is proved within it; stopped at the first pieces, each still
    /// open past the tolerance, it is `None`, counted once.
    #[test]
    fn a_moved_edge_whose_bound_is_stopped_open_is_unproved_not_refused() {
        let k = Kernel::default();
        let flat = narrow_bump_sheet(0.0);
        let dom = flat.natural_uv_domain_with_nurb(&k).unwrap();
        let (h, c) = (TOL - 1e-12, 1e-9);
        let net = [
            CPoint::new(0.0, 7.0, h - 64.0 * c, 1.0),
            CPoint::new(8.0, 7.0, h + 64.0 * c, 1.0),
            CPoint::new(16.0, 7.0, h - 64.0 * c, 1.0),
        ];
        let arch =
            BSplineCurve::from_data(3, 2, 5, 2, &net, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        let proved = moved_edge_gap(&k, &flat, &dom, &arch, TOL).unwrap();
        assert!(proved.is_some_and(|g| g <= TOL), "{proved:?}");
        assert_eq!(k.work_counters.moved_edges_unproved(), 0);
        let stopped = crate::query::curve_surface_gap::with_depth_cap(0, || {
            moved_edge_gap(&k, &flat, &dom, &arch, TOL)
        });
        assert_eq!(stopped.unwrap(), None);
        assert_eq!(k.work_counters.moved_edges_unproved(), 1);
    }
}
