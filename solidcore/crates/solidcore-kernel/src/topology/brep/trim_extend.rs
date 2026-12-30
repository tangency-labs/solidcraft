//! A face on a plane extended past one of its edges by growing its trim within the plane
//! ([`extend_trim`]), by a distance or, for a straight edge, through a point
//! ([`extend_trim_through`]), or past its whole circular rim ([`extend_circular_rim`]).
//!
//! Not upstream. A plane continued past any edge is the plane itself, its own tangent and
//! curvature continuation, so extending its face moves the trim, not the surface: the picked
//! edge moves `distance` outward within the plane (a line along its in-plane normal; a curve to
//! its offset, the kernel's own: a line's exact, an arc's exact, a spline's approximated
//! within a tenth of the body's tolerance), and each neighbouring edge is carried along its
//! end tangent to meet it (a line lengthened; a curve kept, with a straight edge added along
//! its tangent). Where the offset of a curve ends before a neighbour reaches it, as where the
//! curve runs askew into its corner, it is carried on along its own end tangent by a straight
//! edge too. Where a neighbour carried on does not meet the moved edge even so, the moved edge ends
//! square to itself at a rounded corner, or on a neighbour that itself heads outward (module
//! `ends`). With the sides square to the edge instead ([`extend_trim_square`]), the neighbours
//! are kept as they are and a straight side runs from each end of the edge along its in-plane
//! normal there to the moved edge's end (a neighbour already along it lengthened, or at an inner
//! corner of 270° shortened). Every other edge and every inner loop is kept. The face
//! is built again on a copy of its plane (its domain widened to hold the new trim, its frame and
//! orientation kept), and the result is checked valid.
//!
//! A face on a curved surface grows its trim the same way, the plane's straight lines the
//! surface's geodesics, the surface continued past its box where the new trim needs it
//! ([`curved`]). Faces of one sheet whose picked edges meet at a corner each move as far as it
//! takes for both to end on one point of the side they share ([`corner`]). How far an edge has round
//! a closed cylinder before its sheet meets itself again is read off the sheet's boundary
//! ([`turn`]).
//!
//! Deviations: none (no upstream counterpart). No recursion.

pub mod corner;
pub mod curved;
mod ends;
pub mod turn;

use std::collections::BTreeMap;

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{native_failure, Result, SolidError};
use crate::eval::Frame;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::USE_DEFAULT;
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::primitive::api_curves::create_line_segment;
use crate::prism::measure::loop_circle;
use crate::prism::profile::to_world;
use crate::prism::read::{circular_boundary, edge_run};
use crate::prism::sheet::READ_WORK;
use crate::surface::extend::ExtendRefusal;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::Surface;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::loopuse::{self, notify_ref};
use crate::topology::{Brep, EdgeId, FaceId};
use crate::EntityRef;

const OP: &str = "topology::brep::trim_extend::extend_trim";

/// How far, as a multiple of the face's size and the distance, a neighbour is carried along its
/// tangent to look for the moved edge: a neighbour meeting it at a shallower angle than about a
/// hundredth of a radian is refused.
const REACH: f64 = 100.0;

/// The face extended by [`extend_trim`]: a new one-face body.
#[derive(Debug)]
pub struct TrimExtension {
    /// The new body.
    pub brep: Brep,
    /// Its face, on a copy of the old face's plane.
    pub face: FaceId,
    /// Each old edge of the face and its edge in the new body (the picked edge's is the moved
    /// edge; a straight neighbour's the lengthened edge). A neighbour the moved edge ran along to
    /// its other end is gone, and has no entry.
    pub edges: Vec<(EdgeId, EdgeId)>,
    /// The straight edges added along a curved neighbour's tangent, or the moved edge's.
    pub added: Vec<EdgeId>,
    /// Those of `added` that carry the moved edge on past its own ends: the picked edge moved out,
    /// as much as its entry in `edges` is.
    pub run_on: Vec<EdgeId>,
}

/// One use of an edge in a loop, as the loop runs: its edge, a copy of its curve over the edge's
/// interval, and whether it runs along the curve.
#[derive(Clone)]
struct Use {
    edge: EdgeId,
    curve: Curve,
    same: bool,
    interval: Extent1d,
}

impl Use {
    /// The point where the use starts, as the loop runs.
    fn start(&self, k: &Kernel) -> Result<Point3> {
        let t = if self.same {
            self.interval.min()
        } else {
            self.interval.max()
        };
        self.curve.evaluate_point(k, t)
    }

    /// The point where the use ends, as the loop runs.
    fn end(&self, k: &Kernel) -> Result<Point3> {
        let t = if self.same {
            self.interval.max()
        } else {
            self.interval.min()
        };
        self.curve.evaluate_point(k, t)
    }

    /// The unit direction the loop runs in at the use's start (`at_end` false) or end.
    fn direction(&self, k: &Kernel, at_end: bool) -> Result<Vec3> {
        let at_max = self.same == at_end;
        let t = if at_max {
            self.interval.max()
        } else {
            self.interval.min()
        };
        let d = self.curve.evaluate(k, t, 1, at_max, true)?;
        let d = *d
            .get(1)
            .ok_or_else(|| SolidError::invalid_input(OP, "a curve without a tangent"))?;
        let d = if self.same { d } else { -d };
        d.unitize()
            .map_err(|_| SolidError::invalid_input(OP, "a curve with no tangent at an end"))
    }

    fn orientation(&self) -> OrientType {
        if self.same {
            OrientType::Same
        } else {
            OrientType::Opposite
        }
    }
}

/// A curve of the new face, the old edge it continues (none for an added edge), and how the
/// loop runs along it.
struct NewCurve {
    from: Option<EdgeId>,
    curve: Curve,
    orientation: OrientType,
}

fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// An extension refused as too long for the face, `refusal` saying why: a shorter one may build.
fn too_far(refusal: ExtendRefusal) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: None,
    }
}

/// Whether `c` is straight: a line, or a B-spline whose control points all lie within `tol` of
/// the line through its first and last (a skin's rails and flat sections are such splines).
/// Any other curve is not. Exact: the curve lies in its control points' hull.
pub fn is_straight(c: &Curve, tol: f64) -> Result<bool> {
    let b = match c.kind() {
        CurveKind::Line(_) => return Ok(true),
        CurveKind::BSpline(b) => b,
        _ => return Ok(false),
    };
    let (points, _) = b.control_polygon()?;
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Ok(false);
    };
    let Ok(u) = (last - first).unitize() else {
        return Ok(false);
    };
    Ok(points.iter().all(|&p| {
        let d = p - first;
        (d - u * d.dot(u)).length() <= tol
    }))
}

/// The straight segment from `a` to `b`, run from `a`.
fn segment(a: Point3, b: Point3) -> Result<NewCurve> {
    Ok(NewCurve {
        from: None,
        curve: Curve::from(create_line_segment(a, b)?),
        orientation: OrientType::Same,
    })
}

/// The loops of face `f` as its upward use runs them, the outer loops first.
fn loops_of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Vec<Vec<Use>>> {
    let fu = fp2::upward_faceuse(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without its upward use"))?;
    let outer = fp2::outer_loops(b, f)?;
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for lu in eu1::faceuse_loopuses(b, fu, false, None)? {
        let l = b
            .loopuse(lu)?
            .loop_
            .ok_or_else(|| SolidError::invalid_input(OP, "a loop use without its loop"))?;
        let mut uses = Vec::new();
        for eu in loopuse::edgeuses(b, lu, None, None)? {
            let e = eu1::edge(b, eu)?
                .ok_or_else(|| SolidError::invalid_input(OP, "an edge use without its edge"))?;
            let edge = b.edge(e)?;
            let mut curve = edge
                .curve
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "an edge without a curve"))?
                .copy(k)?;
            let mut interval = edge.interval;
            curve.trim(k, &mut interval, TrimMode::Silent)?;
            uses.push(Use {
                edge: e,
                curve,
                same: eu1::orientation(b, eu)? == OrientType::Same,
                interval,
            });
        }
        if uses.is_empty() {
            return Err(unsupported("a face with a vertex loop"));
        }
        if outer.contains(&l) {
            first.push(uses);
        } else {
            rest.push(uses);
        }
    }
    first.extend(rest);
    Ok(first)
}

/// `c` offset `distance` to its right seen from `normal` (`CreateSimpleOffset`): a line
/// exactly, an arc in the plane exactly, a spline within `tol` (refused past it).
fn offset(k: &Kernel, c: &Curve, normal: Vec3, distance: f64, tol: f64) -> Result<Curve> {
    let (made, gap) = match c.kind() {
        CurveKind::Line(l) => {
            let (l, gap) = l.create_simple_offset(normal, distance)?;
            (Curve::from(l), gap)
        }
        CurveKind::Ellipse(e) => e.create_simple_offset(k, tol, normal, distance, false)?,
        CurveKind::BSpline(s) => {
            let (s, gap) = s.create_simple_offset(k, tol, normal, distance, false)?;
            (Curve::from(s), gap)
        }
        _ => return Err(unsupported("an edge curve the kernel cannot offset")),
    };
    // (a NaN gap is not within it either)
    if !matches!(
        gap.partial_cmp(&tol),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    ) {
        // the offset of the edge is not within a tenth of the tolerance
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: 0,
        });
    }
    Ok(made)
}

/// The refusal of a neighbour that never meets the moved edge.
fn never() -> SolidError {
    unsupported("a neighbouring edge carried along its tangent never meets the moved edge")
}

/// The point where the ray from `from` along `along` (unit) for `reach` first meets `curve`,
/// past `tol` from `from`, and the parameter on `curve` there ([`first_crossing`]); `None` where
/// they do not meet. A search the intersector fails is refused.
fn hit(
    k: &Kernel,
    from: Point3,
    along: Vec3,
    reach: f64,
    curve: &Curve,
    tol: f64,
) -> Result<Option<(Point3, f64)>> {
    let ray = Curve::from(create_line_segment(from, from + along * reach)?);
    // the intersector's own failures refuse the extension; a stop (a cancellation, fuel run
    // out) or a port defect is passed on ([`native_failure`])
    match native_failure(first_crossing(k, &ray, curve, from, tol))? {
        Some(met) => Ok(met.map(|(p, t, _)| (p, t))),
        None => Err(never()),
    }
}

/// Where the neighbour leaving `from` along `along` meets the moved edge, run as the picked one.
struct Meeting {
    point: Point3,
    /// The moved edge's parameter there, or at its end where it is carried on.
    t: f64,
    /// The end of the moved edge's curve, where it is carried on from there to `point`.
    carried_from: Option<Point3>,
}

impl Meeting {
    /// The moved edge carried on straight from its curve's end `end`, at `t`, to `point`; met at
    /// the end itself, within the tolerance, there is nothing to carry.
    fn past(end: Point3, t: f64, point: Point3, tol: f64) -> Self {
        let carried_from = ((point - end).length() > tol).then_some(end);
        Self {
            point: carried_from.map_or(end, |_| point),
            t,
            carried_from,
        }
    }
}

/// The moved edge, run as the picked one: a line on past both its ends (`straight`), or the picked
/// curve's offset, which runs on straight along its end tangents.
struct Moved {
    run: Use,
    straight: bool,
}

impl Moved {
    /// The end of the moved curve (`at_end`) or its start: the point, the curve's parameter there,
    /// and the unit direction that runs on past it.
    fn tip(&self, k: &Kernel, at_end: bool) -> Result<(Point3, f64, Vec3)> {
        let on = self.run.direction(k, at_end)?;
        let t = if self.run.same == at_end {
            self.run.interval.max()
        } else {
            self.run.interval.min()
        };
        Ok(if at_end {
            (self.run.end(k)?, t, on)
        } else {
            (self.run.start(k)?, t, -on)
        })
    }
}

/// Where the neighbour leaving `from` along `along` for `reach` meets the moved edge, at its end
/// (`at_end`) or start: on the curve ([`hit`]), else past that end ([`meet_past`]); `None` where it
/// meets neither.
fn meet(
    k: &Kernel,
    ray: (Point3, Vec3, f64),
    moved: &Moved,
    at_end: bool,
    tol: f64,
) -> Result<Option<Meeting>> {
    let (from, along, reach) = ray;
    let on_curve = hit(k, from, along, reach, &moved.run.curve, tol);
    if let Ok(Some((point, t))) = on_curve {
        return Ok(Some(Meeting {
            point,
            t,
            carried_from: None,
        }));
    }
    // (a search of the curve that failed may still find the neighbour past its end)
    let failed = matches!(on_curve, Err(SolidError::Unsupported { .. }));
    if moved.straight || !(failed || on_curve.is_ok()) {
        return on_curve.map(|_| None);
    }
    match meet_past(k, ray, moved, at_end, tol)? {
        Some(met) => Ok(Some(met)),
        None => on_curve.map(|_| None),
    }
}

/// Where the neighbour leaving `from` along `along` for `reach` meets the straight line that carries
/// the moved curve on past its end (`at_end`) or start along its tangent there.
fn meet_past(
    k: &Kernel,
    (from, along, reach): (Point3, Vec3, f64),
    moved: &Moved,
    at_end: bool,
    tol: f64,
) -> Result<Option<Meeting>> {
    let (end, t, away) = moved.tip(k, at_end)?;
    let line = Curve::from(create_line_segment(end, end + away * reach)?);
    let met = hit(k, from, along, reach, &line, tol)?;
    Ok(met.map(|(point, _)| Meeting::past(end, t, point, tol)))
}

/// The first point where `line` (a curve leaving `from`, on a parameter increasing away from
/// it) meets `target` past `tol` from `from`: the point, its parameter on `target` and on
/// `line`; `None` where they do not meet (the intersector's typed empty search). The one
/// crossing a neighbour carried on meets the moved edge at, on a plane ([`hit`]) and on a curved
/// surface ([`curved`]).
pub(super) fn first_crossing(
    k: &Kernel,
    line: &Curve,
    target: &Curve,
    from: Point3,
    tol: f64,
) -> Result<Option<(Point3, f64, f64)>> {
    let mut best: Option<(Point3, f64, f64)> = None;
    for (p, t2, t1) in crossings(k, line, target, from, tol)? {
        if best.is_none_or(|(_, _, b)| t1 < b) {
            best = Some((p, t2, t1));
        }
    }
    Ok(best)
}

/// Every point where `line` meets `target` past `tol` from `from`: the point, its parameter on
/// `target` and on `line`; none where they do not meet.
fn crossings(
    k: &Kernel,
    line: &Curve,
    target: &Curve,
    from: Point3,
    tol: f64,
) -> Result<Vec<(Point3, f64, f64)>> {
    let found = match intersect_curves(k, line, target, true) {
        Ok(found) => found,
        Err(e)
            if matches!(
                e.intersect_failure(),
                Some(IntersectFailure::NoIntersection)
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    };
    let points = found.points.unwrap_or_default();
    Ok(points
        .into_iter()
        .zip(found.params2)
        .zip(found.params1)
        .map(|((p, t2), t1)| (p, t2, t1))
        .filter(|(p, _, _)| (*p - from).length() > tol)
        .collect())
}

/// Face `f` of `b`, on a plane, with its edge `e` (on
/// its outer loop) moved `distance` outward within the plane and its neighbouring edges carried
/// along their end tangents to meet it (module docs), as a new one-face body. `b` is unchanged.
///
/// # Errors
///
/// - `InvalidInput`: a distance not finite and positive; `e` not an edge of `f`'s outer loop;
/// - `Unsupported`: a surface that does not reach past its trims
///   ([`Surface::reaches_past_trims`]), a vertex loop, an edge curve that
///   cannot be offset, the one neighbour of a loop of two edges not meeting the moved edge at both
///   its ends, neighbours that cross before the distance, a moved edge that crosses the face's
///   other edges or that the kernel's check refuses;
/// - `ExtendRefused`, naming no distance, for a distance too long for the face: a curved edge's
///   offset folds ([`ExtendRefusal::Folds`]), or it runs past the other end of a neighbour that
///   heads outward or across the outline ([`ExtendRefusal::CrossesOutline`]);
/// - `NotConverged`: a spline edge whose offset is not within a tenth of the tolerance;
/// - those of the curve, intersection and face constructors.
pub fn extend_trim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
) -> Result<TrimExtension> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let g = grown(k, b, f, e, Move::By(distance))?;
    build_checked(k, g)
}

/// Face `f` of `b`, on a plane, with its edge `e` (on its outer loop) moved `distance` outward
/// within the plane as [`extend_trim`] moves it, but with the extension's sides square to the
/// edge: its neighbouring edges are kept as they are, and a straight side is added from each
/// end of the edge along the edge's in-plane normal there to the moved edge's end (module
/// docs). At an end where a straight neighbour already runs along that normal (a rectangle's
/// side), the side is that neighbour lengthened, as [`extend_trim`] lengthens it: one edge, not
/// two in line; at an inner corner of 270° the neighbour runs along the side and is shortened
/// instead. A straight edge so grows by a rectangle of its length by `distance`; a curved one by
/// the band between it and its offset. `b` is unchanged.
///
/// The [`TrimExtension`]'s `edges` pair each old edge with its new one (the picked edge's is
/// the moved edge, each neighbour's itself or itself lengthened); `added` holds the sides added,
/// none, one or two.
///
/// # Errors
///
/// As [`extend_trim`]; a neighbour never needs to meet the moved edge. At an inner corner of
/// exactly 270° a straight neighbour longer than `distance` runs along the side, so it is
/// shortened to end where the moved edge does, and no side is added there. `Unsupported` for a
/// neighbour at a corner of more than 270° (one that leans back over the edge, at any distance);
/// `ExtendRefused` ([`ExtendRefusal::CrossesOutline`], naming no distance) for one at 270° that
/// `distance` uses up and for an extension whose new edges cross the face's other edges (one
/// that runs into another part of the sheet): a shorter distance may build.
pub fn extend_trim_square(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
) -> Result<TrimExtension> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let g = grown(k, b, f, e, Move::Square(distance))?;
    build_checked(k, g)
}

/// Build the grown trim once, retaining the correspondence of the old edges.
fn build_checked(k: &mut Kernel, g: Grown) -> Result<TrimExtension> {
    let mut nb = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    nb.set_tolerance(g.tol);
    let Built {
        face,
        edges,
        added,
        run_on,
    } = build_into(k, &mut nb, g)?;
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

/// Face `f` of `b`, on a plane, with its straight edge `e` (on its outer loop) moved outward,
/// parallel, until it passes through `through`, its neighbouring edges carried along their end
/// tangents to meet it, as [`extend_trim`] moves it by a distance: the trim grown to a corner
/// another face has moved to (an arch's leg grown to meet its extended top). One of the carried
/// neighbours must meet the moved edge at `through`, within ten of the body's tolerance. `b` is
/// unchanged.
///
/// # Errors
///
/// As [`extend_trim`], and `Unsupported` for a curved edge or one without two neighbours, a
/// point not outside the edge, a neighbour that never meets the moved edge, or none meeting it
/// at the point.
pub fn extend_trim_through(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    through: Point3,
) -> Result<TrimExtension> {
    let g = grown(k, b, f, e, Move::Through(through))?;
    build_checked(k, g)
}

/// Move all arcs of a planar face's outer circle out by `distance`. At a split both arcs
/// move together, so there is no stationary neighbour whose tangent should cut the offset.
/// Returns `None` unless the outer loop is one circle made of several edges.
///
/// # Errors
/// An invalid distance, `Unsupported` if rounding erases the growth, or the errors of
/// reading, transforming and rebuilding the trim.
pub fn extend_circular_rim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    distance: f64,
) -> Result<Option<TrimExtension>> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    if fp2::outer_loops(b, f)?.len() != 1 {
        return Ok(None);
    }
    let mut loops = loops_of(k, b, f)?.into_iter();
    let Some(outer) = loops.next().filter(|l| l.len() > 1) else {
        return Ok(None);
    };
    let (origin, x, y) = plane.position().canonical();
    let frame = Frame {
        origin: origin.to_array(),
        x_axis: x.to_array(),
        y_axis: y.to_array(),
    };
    let edges: Vec<_> = outer.iter().map(|u| (u.edge, u.same)).collect();
    let tol = b.tolerance();
    let bound = tol.min(k.tolerances.zone_tol_3d);
    let Some((center, radius)) = loop_circle(k, b, &edges, &frame, 0.1 * bound) else {
        return Ok(None);
    };

    // C + (P - C) (r + d) / r preserves every arc's interval, weights and orientation.
    let factor = (radius + distance) / radius;
    let shift = to_world(&frame, center, 0.0) * (1.0 - factor);
    if !(factor.is_finite() && shift.to_array().into_iter().all(f64::is_finite)) {
        return Err(SolidError::invalid_input(
            OP,
            "a circular extension not finite",
        ));
    }
    // The arc reader gives each arc its own circle. Check every span against the same
    // circle, allowing for the enlargement of any radial error by the scale factor.
    let mut work = READ_WORK;
    for (edge, same) in edges {
        let Some(run) = edge_run(b, edge, same) else {
            return Ok(None);
        };
        if circular_boundary(k, &run, &frame, center, radius, bound / factor, &mut work).is_none() {
            return Ok(None);
        }
    }

    // A positive distance may round away in r + d. This is a recognized rim:
    // returning None would send its arcs through the individual-edge operation.
    if factor == 1.0 {
        return Err(unsupported(
            "the extension is too small to change the radius",
        ));
    }
    let mut placement = Axis2Placement::IDENTITY;
    placement.set_origin(shift);
    let scale = Some(Vec3::new(factor, factor, factor));
    let mut moved = Vec::new();
    let mut changed = false;
    for mut u in outer {
        // The general transform's approximate identity shortcut would discard
        // representable growth. Carry the defining data and the net together.
        let before = (!changed)
            .then(|| u.curve.clone_for_evaluation())
            .transpose()?;
        match u.curve.kind_mut() {
            CurveKind::BSpline(c) => c.transform_non_identity(&placement, scale)?,
            CurveKind::Ellipse(c) => c.transform_non_identity(k, &placement, scale)?,
            CurveKind::Hyperbola(c) => c.transform_non_identity(&placement, scale)?,
            _ => return Err(unsupported("a circular boundary without a spline net")),
        }
        if let Some(before) = before {
            changed = !u.curve.same_definition(&before);
        }
        moved.push(NewCurve {
            from: Some(u.edge),
            orientation: u.orientation(),
            curve: u.curve,
        });
    }
    // Far from the origin the coordinates can still round back to the originals.
    if !changed {
        return Err(unsupported("the extension is too small to move the rim"));
    }
    let outline = Outline {
        curves: moved,
        corners: Vec::new(),
        run_on: Vec::new(),
    };
    let g = widened(k, surface, plane, loops, outline, distance, tol)?;
    build_checked(k, g).map(Some)
}

/// How far the picked edge moves: by a distance, or (a straight edge) to pass through a point.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Move {
    /// Outward by this distance.
    By(f64),
    /// Outward, parallel, to pass through this point, which one of its carried neighbours must
    /// meet it at.
    Through(Point3),
    /// Outward by this distance, the sides square to the edge: the neighbours kept, a straight
    /// side added from each end of the edge to the moved edge's end ([`extend_trim_square`]).
    Square(f64),
}

/// A face's trim grown ([`grown`]), not yet built: the plane widened to hold it, its loops'
/// curves (the outer loop first) with their counts, and the body's tolerance.
pub(crate) struct Grown {
    surface: Surface,
    domain: Extent2d,
    counts: Vec<usize>,
    curves: Vec<NewCurve>,
    /// Which of `curves` carry the moved edge on ([`TrimExtension::run_on`]).
    run_on: Vec<usize>,
    /// The tolerance of the body the face came from.
    pub(crate) tol: f64,
}

/// The unit direction from `v0` to `v1` and the in-plane normal to its right seen from
/// `normal`: the way a straight edge from `v0` to `v1` moves out.
fn outward(v0: Point3, v1: Point3, normal: Vec3) -> Result<(Vec3, Vec3)> {
    let u = (v1 - v0)
        .unitize()
        .map_err(|_| unsupported("an edge of no length"))?;
    let out = u
        .cross(normal)
        .unitize()
        .map_err(|_| unsupported("an edge along the plane's normal"))?;
    Ok((u, out))
}

/// How far the straight use `picked` of a face on the plane of normal `normal` moves outward,
/// parallel, to pass through `p` ([`Move::Through`]): `p`'s distance from its line along the
/// in-plane normal to its right.
fn distance_through(k: &Kernel, picked: &Use, normal: Vec3, p: Point3, tol: f64) -> Result<f64> {
    let v0 = picked.start(k)?;
    let (_, out) = outward(v0, picked.end(k)?, normal)?;
    let d = (p - v0).dot(out);
    if !(d.is_finite() && d > tol) {
        return Err(unsupported("a point not outside the edge"));
    }
    Ok(d)
}

/// The distance [`extend_trim`] moves the straight edge `e` (on its outer loop) of face `f` of
/// `b`, on a plane, so that the moved edge's line passes through `p`: `p`'s distance from the
/// edge's line within the plane, outward (its projection on the edge's in-plane normal), exact.
/// Only the distance: it does not check that the moved edge or a carried side reaches `p`
/// (`p` may lie past the edge's ends, where [`extend_trim_through`] refuses it); the caller
/// grows the face by it and checks the corner it wants (the corner solve does).
///
/// # Errors
///
/// `InvalidInput` for a face without a surface or an edge not on its outer loop; `Unsupported`
/// for a face not on a plane, a curved edge, or a point not outside the edge.
pub fn through_distance(k: &Kernel, b: &Brep, f: FaceId, e: EdgeId, p: Point3) -> Result<f64> {
    let surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Err(unsupported(
            "a face that is not on a plane, moved through a point",
        ));
    };
    let (_, x, y) = plane.position().canonical();
    let tol = b.tolerance();
    let loops = loops_of(k, b, f)?;
    let picked = loops
        .first()
        .and_then(|outer| outer.iter().find(|u| u.edge == e))
        .ok_or_else(|| SolidError::invalid_input(OP, "an edge not on the face's outer loop"))?;
    if !is_straight(&picked.curve, tol)? {
        return Err(unsupported("a curved edge moved through a point"));
    }
    distance_through(k, picked, x.cross(y), p, tol)
}

/// Face `f` of `b` with its edge `e` moved as `how` says and its neighbours carried (module
/// docs): the grown trim's curves and the plane that holds them. `b` is only read.
pub(crate) fn grown(k: &Kernel, b: &Brep, f: FaceId, e: EdgeId, how: Move) -> Result<Grown> {
    let surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without a surface"))?;
    if !surface.reaches_past_trims() {
        return Err(unsupported("a surface that does not reach past its trims"));
    }
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Err(unsupported(
            "a surface that reaches past its trims but is not a plane",
        ));
    };
    let (_, x, y) = plane.position().canonical();
    let normal = x.cross(y);
    let tol = b.tolerance();
    let mut loops = loops_of(k, b, f)?.into_iter();
    let outer = loops
        .next()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without loops"))?;
    let Some(at) = outer.iter().position(|u| u.edge == e) else {
        return Err(SolidError::invalid_input(
            OP,
            "an edge not on the face's outer loop",
        ));
    };
    let picked = outer
        .get(at)
        .cloned()
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    let n = outer.len();
    let straight = is_straight(&picked.curve, tol)?;
    let distance = match how {
        Move::By(d) | Move::Square(d) => d,
        Move::Through(p) => {
            if !straight || n < 3 {
                return Err(unsupported(
                    "a curved edge, or one without two neighbours, moved through a point",
                ));
            }
            distance_through(k, &picked, normal, p, tol)?
        }
    };

    // the face's size, for how far a neighbour is followed
    let mut size = 0.0;
    for u in &outer {
        size += (u.end(k)? - u.start(k)?).length();
    }
    let reach = REACH * (size + distance);

    // the moved edge, run as the picked one, to its right seen from the face's normal: a straight
    // edge (a line, or a spline whose control points lie on its chord, as a skin's
    // rails and flat sections are) moves exactly along the in-plane normal; a curved one to its
    // offset (to its right seen from the side it runs with: the face's normal when it runs along
    // its curve)
    let moved = if straight {
        None
    } else {
        let side = if picked.same { normal } else { -normal };
        match offset(k, &picked.curve, side, distance, 0.1 * tol) {
            Ok(moved) => Some(moved),
            Err(e) => return Err(ends::not_offset(k, &picked, normal, distance, tol, e)?),
        }
    };

    let mut new_outer: Vec<NewCurve> = Vec::new();
    let mut corners: Vec<Point3> = Vec::new();
    let mut run_on: Vec<usize> = Vec::new();
    if n == 1 {
        // a closed edge: no neighbours, the offset alone
        let Some(moved) = moved else {
            return Err(unsupported("a loop of one straight edge"));
        };
        new_outer.push(NewCurve {
            from: Some(e),
            curve: moved,
            orientation: picked.orientation(),
        });
    } else {
        // the loop from the edge after the picked one round to the edge before it (one edge that
        // is both, in a loop of two: a half disc's arc, or its chord)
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
        let (v0, v1) = (picked.start(k)?, picked.end(k)?);
        let before_ray = (v0, before.direction(k, true)?, reach);
        let after_ray = (v1, -after.direction(k, false)?, reach);
        // the moved edge far enough along to meet the neighbours: a line extended both ways;
        // a curve as its offset over its own interval, then carried on along its end tangents
        // with the sides square to the edge, the moved edge's own ends instead: a straight
        // edge's ends moved along its in-plane normal; a curve's offset at its ends, each along
        // the edge's normal there (the neighbours are kept, not met)
        let square = matches!(how, Move::Square(_));
        let at_end = |point: Point3, t: f64| Meeting {
            point,
            t,
            carried_from: None,
        };
        let (first, second) = if square {
            match &moved {
                None => {
                    let (_, out) = outward(v0, v1, normal)?;
                    (
                        at_end(v0 + out * distance, 0.0),
                        at_end(v1 + out * distance, 0.0),
                    )
                }
                Some(moved) => {
                    let iv = moved.natural_interval();
                    let (ta, tz) = if picked.same {
                        (iv.min(), iv.max())
                    } else {
                        (iv.max(), iv.min())
                    };
                    (
                        at_end(moved.evaluate_point(k, ta)?, ta),
                        at_end(moved.evaluate_point(k, tz)?, tz),
                    )
                }
            }
        } else {
            let run = match &moved {
                None => {
                    // the line `distance` out along the in-plane normal to the right of the run
                    let (u, out) = outward(v0, v1, normal)?;
                    let (p, q) = (v0 + out * distance, v1 + out * distance);
                    let line = Curve::from(create_line_segment(p - u * reach, q + u * reach)?);
                    Use {
                        edge: picked.edge,
                        interval: line.natural_interval(),
                        curve: line,
                        same: true,
                    }
                }
                Some(moved) => Use {
                    edge: picked.edge,
                    curve: moved.copy(k)?,
                    same: picked.same,
                    interval: moved.natural_interval(),
                },
            };
            let run = Moved { run, straight };
            let meets = |ray, at_end| match meet(k, ray, &run, at_end, tol) {
                Ok(met) => Ok(met),
                Err(e) => Err(ends::not_offset(k, &picked, normal, distance, tol, e)?),
            };
            let met = [meets(before_ray, false)?, meets(after_ray, true)?];
            // a curved moved edge met the wrong way round: the neighbours have crossed before it
            let crossed = matches!(&met, [Some(first), Some(second)]
                if !straight && (second.t > first.t) != picked.same);
            let (first, second) = match met {
                [Some(first), Some(second)] if !crossed => (first, second),
                // moved through a point, the neighbours are carried, and so is the one neighbour of a
                // loop of two edges, at both its ends
                _ if matches!(how, Move::Through(_)) || n == 2 => return Err(never()),
                [first, second] => {
                    let asked = ends::Asked {
                        picked: &picked,
                        round: &round,
                        moved: &run,
                        met: [first, second].map(|met| met.is_some() && !crossed),
                        normal,
                        distance,
                        size,
                        tol,
                    };
                    let outline = ends::outline(k, &asked)?;
                    return widened(k, surface, plane, loops, outline, distance, tol);
                }
            };
            (first, second)
        };
        let (w0, t0, w1, t1) = (first.point, first.t, second.point, second.t);
        // a straight moved edge still runs the way the picked one did, its new ends in order
        // along it (a curved one was checked by its parameters at the ends, above: its chord
        // need not run along its start tangent, as an arc's does not)
        if straight {
            let run = picked.direction(k, false)?;
            if (w1 - w0).dot(run) <= tol {
                return Err(unsupported("the neighbours cross before the distance"));
            }
        }
        if let Move::Through(p) = how {
            let at = |w: Point3| (w - p).length() <= 10.0 * tol;
            if !(at(w0) || at(w1)) {
                return Err(unsupported(
                    "a neighbour carried along its tangent does not meet the moved edge at the point",
                ));
            }
        }
        corners.push(w0);
        corners.push(w1);
        // the curves from the edge after the picked one round to the edge before it, then the
        // edge before carried, the moved edge, the edge after carried; with the sides square to
        // the edge, a straight neighbour already running square to it at that end (its line
        // through the moved end, within the tolerance: a rectangle's side) is carried as before,
        // so it stays one edge, and any other is kept, a side added from the edge's end
        let runs_to = |end: Point3, moved_end: Point3, along: Vec3| {
            let out = moved_end - end;
            out.cross(along).length() <= tol && out.dot(along) > 0.0
        };
        let last = round.len().saturating_sub(1);
        // with the sides square to the edge, a neighbour that leaves the edge's end heading out
        // (`leave`, the way it runs away from the end) and back over the edge (`inward`, along
        // the edge from that end) would lie under the extension. At an inner corner of 270° a
        // straight one longer than the distance runs along the side, so it ends where the moved
        // edge does instead, shortened, as [`extend_trim`] ends it there; one the distance uses up
        // is too far, and one at a corner of more than 270° is refused. One that heads out leaning
        // away from the edge keeps clear of the side, which is added beside it.
        let over = |end: Point3, moved_end: Point3, leave: Vec3, inward: Vec3| {
            (moved_end - end).dot(leave) > tol
                && (runs_to(end, moved_end, leave) || leave.dot(inward) > 0.0)
        };
        let shortened =
            |u: &Use, end: Point3, far: Point3, moved_end: Point3, leave: Vec3| -> Result<bool> {
                Ok(last > 0
                    && is_straight(&u.curve, tol)?
                    && runs_to(end, moved_end, leave)
                    && (far - end).length() > (moved_end - end).length() + tol)
            };
        let (leave0, leave1) = (-before.direction(k, true)?, after.direction(k, false)?);
        let (short0, short1) = if square {
            let (in0, in1) = (picked.direction(k, false)?, -picked.direction(k, true)?);
            let short0 = shortened(&before, v0, before.start(k)?, w0, leave0)?;
            let short1 = shortened(&after, v1, after.end(k)?, w1, leave1)?;
            // a straight neighbour along the side, at 270°, that the distance uses up: a shorter
            // distance builds, so it is refused as too far (a search for a length shortens it)
            let used_up = |u: &Use, end: Point3, moved_end: Point3, leave: Vec3| -> Result<bool> {
                Ok(last > 0 && is_straight(&u.curve, tol)? && runs_to(end, moved_end, leave))
            };
            let over0 = over(v0, w0, leave0, in0) && !short0;
            let over1 = over(v1, w1, leave1, in1) && !short1;
            if (over0 && !used_up(&before, v0, w0, leave0)?)
                || (over1 && !used_up(&after, v1, w1, leave1)?)
            {
                return Err(unsupported(
                    "a neighbour at a corner of more than 270° that the side square to the edge would run over",
                ));
            }
            if over0 || over1 {
                return Err(too_far(ExtendRefusal::CrossesOutline));
            }
            (short0, short1)
        } else {
            (false, false)
        };
        let carried_before = is_straight(&before.curve, tol)?
            && (!square || short0 || runs_to(v0, w0, before.direction(k, true)?));
        let carried_after = is_straight(&after.curve, tol)?
            && (!square || short1 || runs_to(v1, w1, -after.direction(k, false)?));
        if last == 0 && !carried_before {
            // the one other edge, kept below as the edge after, carried at its far end too
            new_outer.push(segment(v0, w0)?);
        }
        for (i, u) in round.iter().enumerate().skip(1) {
            if i == last {
                // the edge before the picked one
                if carried_before {
                    let mut c = segment(u.start(k)?, w0)?;
                    c.from = Some(u.edge);
                    new_outer.push(c);
                } else {
                    new_outer.push(NewCurve {
                        from: Some(u.edge),
                        curve: u.curve.copy(k)?,
                        orientation: u.orientation(),
                    });
                    new_outer.push(segment(v0, w0)?);
                }
            } else {
                new_outer.push(NewCurve {
                    from: Some(u.edge),
                    curve: u.curve.copy(k)?,
                    orientation: u.orientation(),
                });
            }
        }
        if let Some(moved) = moved {
            let mut c = moved;
            let mut ivl = Extent1d::from_raw(t0.min(t1), t0.max(t1));
            c.trim(k, &mut ivl, TrimMode::Silent)?;
            if let Some(end) = first.carried_from {
                run_on.push(new_outer.len());
                new_outer.push(segment(w0, end)?);
            }
            new_outer.push(NewCurve {
                from: Some(e),
                curve: c,
                orientation: picked.orientation(),
            });
            if let Some(end) = second.carried_from {
                run_on.push(new_outer.len());
                new_outer.push(segment(end, w1)?);
            }
        } else {
            let mut c = segment(w0, w1)?;
            c.from = Some(e);
            new_outer.push(c);
        }
        // the edge after the picked one
        if carried_after {
            // (alone beside the picked edge, it is lengthened at both ends)
            let far = if last == 0 { w0 } else { after.end(k)? };
            let mut c = segment(w1, far)?;
            c.from = Some(after.edge);
            new_outer.push(c);
        } else {
            new_outer.push(segment(w1, v1)?);
            new_outer.push(NewCurve {
                from: Some(after.edge),
                curve: after.curve.copy(k)?,
                orientation: after.orientation(),
            });
        }
        // with the sides square to the edge, the new and changed curves (the sides, the moved
        // edge, a neighbour lengthened or shortened) must not cross the rest of the outline: an
        // extension that runs into another part of the sheet (the far wall of a slot) passes the
        // face check, so it is refused here ([`ends::crosses`])
        if square {
            let changed = |c: &NewCurve| {
                c.from.is_none_or(|from| {
                    from == e
                        || (carried_before && from == before.edge)
                        || (carried_after && from == after.edge)
                })
            };
            let marked: Vec<(NewCurve, bool)> = new_outer
                .into_iter()
                .map(|c| {
                    let new = changed(&c);
                    (c, new)
                })
                .collect();
            // (a shorter distance may keep clear: refused as too far, as [`extend_trim`] refuses
            // a grown outline that crosses itself)
            if ends::crosses(k, &marked, tol)? {
                return Err(too_far(ExtendRefusal::CrossesOutline));
            }
            new_outer = marked.into_iter().map(|(c, _)| c).collect();
        }
    }

    let outline = Outline {
        curves: new_outer,
        corners,
        run_on,
    };
    widened(k, surface, plane, loops, outline, distance, tol)
}

/// The outer loop of a grown trim, its picked edge moved.
struct Outline {
    /// Its curves, in the loop's order.
    curves: Vec<NewCurve>,
    /// The moved edge's ends, which the plane has to hold.
    corners: Vec<Point3>,
    /// Which of `curves` carry the moved edge on ([`TrimExtension::run_on`]).
    run_on: Vec<usize>,
}

/// The grown trim: the new `outline` and the original `holes`, on the plane `surface`
/// widened by `distance` and to hold the outline's corners.
fn widened(
    k: &Kernel,
    surface: &Surface,
    plane: &Plane,
    holes: impl Iterator<Item = Vec<Use>>,
    outline: Outline,
    distance: f64,
    tol: f64,
) -> Result<Grown> {
    let (origin, x, y) = plane.position().canonical();
    let scale = plane.uv_scale();
    // the plane widened to hold the new trim: its box grown by the distance, and the new corners
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let param = |p: Point3| {
        let d = p - origin;
        (d.dot(x) / scale.x, d.dot(y) / scale.y)
    };
    let (gu, gv) = (distance / scale.x.abs(), distance / scale.y.abs());
    let (mut u0, mut v0, mut u1, mut v1) = (
        natural.u_min() - gu,
        natural.v_min() - gv,
        natural.u_max() + gu,
        natural.v_max() + gv,
    );
    for p in &outline.corners {
        let (u, v) = param(*p);
        (u0, v0, u1, v1) = (u0.min(u), v0.min(v), u1.max(u), v1.max(v));
    }
    let (mu, mv) = (0.01 * (u1 - u0), 0.01 * (v1 - v0));
    let domain = Extent2d::from_bounds(u0 - mu, v0 - mv, u1 + mu, v1 + mv);
    if !(u0.is_finite() && v0.is_finite() && u1.is_finite() && v1.is_finite()) {
        return Err(SolidError::invalid_input(OP, "a plane box not finite"));
    }
    let grown = Surface::from(Plane::new(origin, x, y, scale, &domain));
    let grown_domain = grown.natural_uv_domain_with_nurb(k)?;

    // the loops' curves, the outer loop first
    let mut all: Vec<NewCurve> = outline.curves;
    let mut counts = vec![all.len()];
    for l in holes {
        counts.push(l.len());
        for u in l {
            all.push(NewCurve {
                from: Some(u.edge),
                orientation: u.orientation(),
                curve: u.curve,
            });
        }
    }
    Ok(Grown {
        surface: grown,
        domain: grown_domain,
        counts,
        curves: all,
        run_on: outline.run_on,
        tol,
    })
}

/// A grown face made in a body ([`build_into`]).
pub(crate) struct Built {
    /// The face.
    pub(crate) face: FaceId,
    /// Each old edge with the edge it is now (the picked edge's the moved edge, a straight
    /// neighbour's the lengthened one).
    pub(crate) edges: Vec<(EdgeId, EdgeId)>,
    /// The edges added along a curved neighbour's tangent, or the moved edge's.
    pub(crate) added: Vec<EdgeId>,
    /// Those of `added` that carry the moved edge on.
    pub(crate) run_on: Vec<EdgeId>,
}

/// Whether `curve` passes within `tol` of `p` (its foot on the curve there): a drop that finds no
/// foot is no; a stop (cancelled, out of fuel) or a port defect is passed on
/// ([`native_failure`]), never read as a miss.
fn passes_through(k: &Kernel, curve: &Curve, p: Point3, tol: f64) -> Result<bool> {
    let on = native_failure(curve.drop_point(
        k,
        &curve.natural_interval(),
        p,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    ))?;
    Ok(on.is_some_and(|on| on.success && on.distance <= tol))
}

/// The grown face `g` made in `nb` (on its own copy of the plane, the upward use the same way
/// as the plane), as a [`Built`]. `nb`'s other faces are untouched; its cached topology is
/// refreshed.
///
/// # Errors
///
/// `Unsupported` where the curves make no face or a curve makes no edge of it; those of the
/// face constructor.
pub(crate) fn build_into(k: &mut Kernel, nb: &mut Brep, g: Grown) -> Result<Built> {
    let Grown {
        surface: grown,
        domain: grown_domain,
        counts,
        curves: all,
        run_on: carrying,
        tol,
    } = g;
    let mut curves = Vec::new();
    let mut orientations = Vec::new();
    let mut ends: Vec<(Option<EdgeId>, Point3, Point3, Curve)> = Vec::new();
    for c in &all {
        let iv = c.curve.natural_interval();
        let (a, z) = (
            c.curve.evaluate_point(k, iv.min())?,
            c.curve.evaluate_point(k, iv.max())?,
        );
        ends.push((c.from, a, z, c.curve.copy(k)?));
        curves.push(Some(c.curve.copy(k)?));
        orientations.push(c.orientation);
    }

    let made = {
        let mut state = ArenaNotifyState::new(&*nb);
        let mut env = state.env(None);
        let key_of = env.key_of;
        let this_face = |f: FaceId| key_of(EntityRef::Face(f));
        let region = nb.infinite_region();
        make_face_with_curves(
            k,
            nb,
            region,
            FaceCurvesInput {
                loops: counts,
                curves_3d: Some(curves),
                uv_curves: None,
                orientations,
                loop_points: Vec::new(),
            },
            grown,
            &grown_domain,
            OrientType::Same,
            None,
            &this_face,
            &mut env,
        )?
    };
    let face = made
        .face
        .ok_or_else(|| unsupported("the extended trim makes no face"))?;
    nb.refresh_cached_topology();

    // each new edge by its ends and its middle (two edges can share both ends: a half disc's
    // arc and chord, a hole of two half circles), each taken once: the old edge it continues,
    // or an added one
    let mut by_ends: BTreeMap<EdgeId, (Point3, Point3, Point3)> = BTreeMap::new();
    for ne in crate::topology::face::p4::edges(nb, face, None, false, None)? {
        let edge = nb.edge(ne)?;
        let [a, z] = edge.vertices;
        let middle = edge
            .curve
            .as_ref()
            .ok_or_else(|| unsupported("an edge of the extended trim without a curve"))?
            .evaluate_point(k, edge.interval.evaluate(0.5))?;
        by_ends.insert(ne, (nb.vertex(a)?.point, nb.vertex(z)?.point, middle));
    }
    // within ten of the tolerance: the face constructor merges vertices and shares curves
    // within its tolerance, and an edge's curve is within the tolerance of its vertices
    let close = |p: Point3, q: Point3| (p - q).length() <= 10.0 * tol;
    let mut edges: Vec<(EdgeId, EdgeId)> = Vec::new();
    let mut added = Vec::new();
    let mut run_on = Vec::new();
    // the edges taken, for a curve the loop runs along twice
    let mut taken: BTreeMap<EdgeId, (Point3, Point3, Point3)> = BTreeMap::new();
    let matching = |pool: &BTreeMap<EdgeId, (Point3, Point3, Point3)>,
                    (a, z, curve): (Point3, Point3, &Curve)|
     -> Result<Option<EdgeId>> {
        for (&ne, &(p, q, middle)) in pool {
            if !((close(p, a) && close(q, z)) || (close(p, z) && close(q, a))) {
                continue;
            }
            if passes_through(k, curve, middle, 10.0 * tol)? {
                return Ok(Some(ne));
            }
        }
        Ok(None)
    };
    for (i, (from, a, z, curve)) in ends.into_iter().enumerate() {
        if let Some(ne) = matching(&by_ends, (a, z, &curve))? {
            if let Some(v) = by_ends.remove(&ne) {
                taken.insert(ne, v);
            }
            match from {
                Some(old) => edges.push((old, ne)),
                None => added.push(ne),
            }
            if carrying.contains(&i) {
                run_on.push(ne);
            }
        } else if matching(&taken, (a, z, &curve))?.is_none() {
            // not the second use of an edge the loop runs along twice (a seam: the
            // constructor shares the two coincident curves as one edge)
            return Err(unsupported("a curve of the extended trim made no edge"));
        }
    }
    Ok(Built {
        face,
        edges,
        added,
        run_on,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_curves::create_arc;
    use crate::primitive::api_primitives::create_plane;
    use crate::primitive::api_trim_ops::create_planar_faces;

    fn line(a: [f64; 2], b: [f64; 2]) -> Curve {
        Curve::from(
            create_line_segment(Point3::new(a[0], a[1], 0.0), Point3::new(b[0], b[1], 0.0))
                .expect("line"),
        )
    }

    /// The one face of the planar body bounded by `curves`.
    fn planar(k: &mut Kernel, curves: &[Curve]) -> (Brep, FaceId) {
        let b = create_planar_faces(k, curves).expect("planar face");
        let f = *b.face_list().first().expect("a face");
        (b, f)
    }

    /// The edge of `b` whose ends are `p` and `q` (either way round).
    fn edge_between(b: &Brep, p: [f64; 2], q: [f64; 2]) -> EdgeId {
        let at = |v, w: [f64; 2]| {
            let pt = b.vertex(v).expect("vertex").point;
            (pt.x - w[0]).abs() < 1e-9 && (pt.y - w[1]).abs() < 1e-9
        };
        *b.edge_list()
            .iter()
            .find(|&&e| {
                let [a, z] = b.edge(e).expect("edge").vertices;
                (at(a, p) && at(z, q)) || (at(a, q) && at(z, p))
            })
            .expect("the edge")
    }

    /// The box of the body's vertices, `[x0, y0, x1, y1]`.
    fn bounds(b: &Brep) -> [f64; 4] {
        let mut r = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for &v in b.vertex_list() {
            let p = b.vertex(v).expect("vertex").point;
            r = [r[0].min(p.x), r[1].min(p.y), r[2].max(p.x), r[3].max(p.y)];
        }
        r
    }

    fn near(a: [f64; 4], b: [f64; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
    }

    /// Each side of the 9 by 8 rectangle sheet moves 5 out, its neighbours lengthened: every old
    /// edge has its new edge, none added.
    #[test]
    fn a_rectangle_grows_on_the_side_of_its_edge() {
        let mut k = Kernel::default();
        let b = create_plane(&mut k, Point3::new(0.0, 0.0, 0.0), 9.0, 8.0).expect("plane");
        let f = *b.face_list().first().expect("face");
        for (p, q, want) in [
            ([0.0, 0.0], [9.0, 0.0], [0.0, -5.0, 9.0, 8.0]),
            ([9.0, 0.0], [9.0, 8.0], [0.0, 0.0, 14.0, 8.0]),
            ([9.0, 8.0], [0.0, 8.0], [0.0, 0.0, 9.0, 13.0]),
            ([0.0, 8.0], [0.0, 0.0], [-5.0, 0.0, 9.0, 8.0]),
        ] {
            let e = edge_between(&b, p, q);
            let out = extend_trim(&mut k, &b, f, e, 5.0).expect("extended");
            assert!(
                near(bounds(&out.brep), want),
                "{p:?}-{q:?}: {:?}",
                bounds(&out.brep)
            );
            assert_eq!(out.edges.len(), 4);
            assert!(out.added.is_empty());
            assert!(matches!(
                out.brep
                    .face(out.face)
                    .expect("face")
                    .surface
                    .as_ref()
                    .map(Surface::kind),
                Some(SurfaceKind::Plane(_))
            ));
        }
    }

    /// The trapezoid (0, 0)-(10, 0)-(7, 6)-(2, 6): its top moved up 5, its leaning sides carried
    /// up to y = 11 (the top gets shorter: from (2 + 5/3, 11) to (7 - 5/2, 11)).
    #[test]
    fn a_trapezoid_s_sides_are_carried_along() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [7.0, 6.0]),
                line([7.0, 6.0], [2.0, 6.0]),
                line([2.0, 6.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [7.0, 6.0], [2.0, 6.0]);
        let out = extend_trim(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 10.0, 11.0]),
            "{:?}",
            bounds(&out.brep)
        );
        let top = out
            .edges
            .iter()
            .find(|(old, _)| *old == e)
            .map(|(_, new)| *new)
            .expect("the moved edge");
        let [a, z] = out.brep.edge(top).expect("edge").vertices;
        let mut xs = [
            out.brep.vertex(a).expect("vertex").point.x,
            out.brep.vertex(z).expect("vertex").point.x,
        ];
        xs.sort_by(f64::total_cmp);
        assert!((xs[0] - (2.0 + 5.0 / 3.0)).abs() < 1e-9, "{xs:?}");
        assert!((xs[1] - 4.5).abs() < 1e-9, "{xs:?}");
    }

    /// SolidCraft #32057, the sides square to the edge: the same trapezoid (0, 0)-(10, 0)-(7, 6)-
    /// (2, 6), its top (7, 6)-(2, 6) moved up 5 with its leaning sides kept, a side added from
    /// each end straight up to y = 11. The new top runs the old one's length, from x = 2 to 7
    /// (not from 2 + 5/3 to 4.5, as carried), so the box is [0, 0]-[10, 11]; four old edges
    /// each have their new one and two sides are added: six edges.
    #[test]
    fn a_trapezoid_s_top_grows_with_sides_square_to_it() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [7.0, 6.0]),
                line([7.0, 6.0], [2.0, 6.0]),
                line([2.0, 6.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [7.0, 6.0], [2.0, 6.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 10.0, 11.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.edges.len(), 4);
        assert_eq!(out.added.len(), 2);
        let top = out
            .edges
            .iter()
            .find(|(old, _)| *old == e)
            .map(|(_, new)| *new)
            .expect("the moved edge");
        let [a, z] = out.brep.edge(top).expect("edge").vertices;
        let (pa, pz) = (
            out.brep.vertex(a).expect("vertex").point,
            out.brep.vertex(z).expect("vertex").point,
        );
        let mut xs = [pa.x, pz.x];
        xs.sort_by(f64::total_cmp);
        assert!(
            (xs[0] - 2.0).abs() < 1e-9 && (xs[1] - 7.0).abs() < 1e-9,
            "{xs:?}"
        );
        assert!((pa.y - 11.0).abs() < 1e-9 && (pz.y - 11.0).abs() < 1e-9);
        // each side runs straight up from an old corner: x fixed, y from 6 to 11
        for side in &out.added {
            let [a, z] = out.brep.edge(*side).expect("edge").vertices;
            let (pa, pz) = (
                out.brep.vertex(a).expect("vertex").point,
                out.brep.vertex(z).expect("vertex").point,
            );
            assert!((pa.x - pz.x).abs() < 1e-9, "{pa:?} {pz:?}");
            let mut ys = [pa.y, pz.y];
            ys.sort_by(f64::total_cmp);
            assert!(
                (ys[0] - 6.0).abs() < 1e-9 && (ys[1] - 11.0).abs() < 1e-9,
                "{ys:?}"
            );
        }
    }

    /// On the 9 by 8 rectangle the sides square to an edge are its neighbours lengthened: the
    /// same box as [`a_rectangle_grows_on_the_side_of_its_edge`], [0, 0]-[9, 13] for the top,
    /// and the same four edges, each side one edge (none added in line with it).
    #[test]
    fn a_rectangle_grows_the_same_with_sides_square_to_its_edge() {
        let mut k = Kernel::default();
        let b = create_plane(&mut k, Point3::new(0.0, 0.0, 0.0), 9.0, 8.0).expect("plane");
        let f = *b.face_list().first().expect("face");
        let e = edge_between(&b, [9.0, 8.0], [0.0, 8.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 9.0, 13.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.edges.len(), 4);
        assert!(out.added.is_empty());
        assert_eq!(out.brep.edge_list().len(), 4);
    }

    /// Each end on its own: the right trapezoid (0, 0)-(10, 0)-(10, 6)-(2, 6), its top moved up
    /// 5 with the sides square to it. At (10, 6) the side x = 10 already runs square to the top:
    /// it is lengthened to (10, 11). At (2, 6) the leaning side is kept and a side added up to
    /// (2, 11). Four old edges and one added, five edges; the box is [0, 0]-[10, 11].
    #[test]
    fn only_a_neighbour_not_square_to_the_edge_gets_a_side() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, 6.0]),
                line([10.0, 6.0], [2.0, 6.0]),
                line([2.0, 6.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, 6.0], [2.0, 6.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 10.0, 11.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.edges.len(), 4);
        assert_eq!(out.added.len(), 1);
        assert_eq!(out.brep.edge_list().len(), 5);
        let right = edge_between(&b, [10.0, 0.0], [10.0, 6.0]);
        let long = out
            .edges
            .iter()
            .find(|(old, _)| *old == right)
            .map(|(_, new)| *new)
            .expect("the right side");
        let [a, z] = out.brep.edge(long).expect("edge").vertices;
        let mut ys = [
            out.brep.vertex(a).expect("vertex").point.y,
            out.brep.vertex(z).expect("vertex").point.y,
        ];
        ys.sort_by(f64::total_cmp);
        assert!(
            (ys[0]).abs() < 1e-9 && (ys[1] - 11.0).abs() < 1e-9,
            "{ys:?}"
        );
    }

    /// The arched sheet below, its half circle of radius 5 about (5, 5) moved to radius 10 with
    /// the sides square to it: at its ends (10, 5) and (0, 5) the arc's normal is along x, so
    /// the sides run out to (15, 5) and (-5, 5), the moved arc's ends. The vertices (0, 0),
    /// (10, 0), (10, 5), (15, 5), (-5, 5), (0, 5) span [-5, 0]-[15, 5] ([`bounds`] is the
    /// vertices' box: the arc's top, (5, 15), is no vertex).
    #[test]
    fn an_arc_grows_with_sides_along_its_normal() {
        let mut k = Kernel::default();
        let arc =
            Curve::from(create_arc(Point3::new(5.0, 5.0, 0.0), 5.0, 0.0, 180.0).expect("arc"));
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, 5.0]),
                arc,
                line([0.0, 5.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, 5.0], [0.0, 5.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [-5.0, 0.0, 15.0, 5.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.added.len(), 2);
        let arc = out
            .edges
            .iter()
            .find(|(old, _)| *old == e)
            .map(|(_, new)| *new)
            .expect("the moved edge");
        let [a, z] = out.brep.edge(arc).expect("edge").vertices;
        let mut xs = [
            out.brep.vertex(a).expect("vertex").point.x,
            out.brep.vertex(z).expect("vertex").point.x,
        ];
        xs.sort_by(f64::total_cmp);
        assert!(
            (xs[0] + 5.0).abs() < 1e-9 && (xs[1] - 15.0).abs() < 1e-9,
            "{xs:?}"
        );
    }

    /// An L (0, 0)-(10, 0)-(10, 4)-(4, 4)-(4, 10)-(0, 10): its inner corner at (4, 4) is 270°.
    /// The ends of the new edge that `old` became in `out`, sorted by y then x.
    fn new_ends(out: &TrimExtension, old: EdgeId) -> [[f64; 2]; 2] {
        let new = out
            .edges
            .iter()
            .find(|(o, _)| *o == old)
            .map(|(_, n)| *n)
            .expect("the edge in the result");
        let [a, z] = out.brep.edge(new).expect("edge").vertices;
        let at = |v| {
            let p = out.brep.vertex(v).expect("vertex").point;
            [p.x, p.y]
        };
        let mut ends = [at(a), at(z)];
        ends.sort_by(|p, q| p[1].total_cmp(&q[1]).then(p[0].total_cmp(&q[0])));
        ends
    }

    fn near_points(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(p, q)| (p - q).abs() < 1e-9)
    }

    /// SolidCraft #32057, an inner corner of 270°: the L (0, 0)-(10, 0)-(10, 4)-(4, 4)-(4, 10)-
    /// (0, 10), its edge (10, 4)-(4, 4) moved up 5 with the sides square to it. At (10, 4) the side
    /// x = 10 runs square to it and is lengthened to (10, 9); at (4, 4) the next edge (4, 4)-(4, 10)
    /// runs along the side, 6 long, more than 5, so it is shortened to (4, 9)-(4, 10) and no side
    /// is added. Six edges as before, none added; the box stays [0, 0]-[10, 10] (the area grows
    /// from 64 by 6 x 5 to 94).
    #[test]
    fn an_inner_corner_s_next_edge_is_shortened() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, 4.0]),
                line([10.0, 4.0], [4.0, 4.0]),
                line([4.0, 4.0], [4.0, 10.0]),
                line([4.0, 10.0], [0.0, 10.0]),
                line([0.0, 10.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, 4.0], [4.0, 4.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 10.0, 10.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.edges.len(), 6);
        assert!(out.added.is_empty());
        assert_eq!(out.brep.edge_list().len(), 6);
        let moved = new_ends(&out, e);
        assert!(near_points(moved, [[4.0, 9.0], [10.0, 9.0]]), "{moved:?}");
        let next = new_ends(&out, edge_between(&b, [4.0, 4.0], [4.0, 10.0]));
        assert!(near_points(next, [[4.0, 9.0], [4.0, 10.0]]), "{next:?}");
        let right = new_ends(&out, edge_between(&b, [10.0, 0.0], [10.0, 4.0]));
        assert!(near_points(right, [[10.0, 0.0], [10.0, 9.0]]), "{right:?}");
    }

    /// SolidCraft #32057, both ends at 270°: the slot's floor (20, 10)-(10, 10) of the sheet
    /// (0, 0)-(30, 0)-(30, 20)-(20, 20)-(20, 10)-(10, 10)-(10, 20)-(0, 20) moved up 5 with the
    /// sides square to it. Both walls, 10 long, run along the sides and are shortened, to
    /// (20, 15)-(20, 20) and (10, 15)-(10, 20); the floor moves to y = 15. Eight edges, none added
    /// (the area grows from 500 by 10 x 5 to 550).
    #[test]
    fn a_slot_s_walls_are_shortened() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [30.0, 0.0]),
                line([30.0, 0.0], [30.0, 20.0]),
                line([30.0, 20.0], [20.0, 20.0]),
                line([20.0, 20.0], [20.0, 10.0]),
                line([20.0, 10.0], [10.0, 10.0]),
                line([10.0, 10.0], [10.0, 20.0]),
                line([10.0, 20.0], [0.0, 20.0]),
                line([0.0, 20.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [20.0, 10.0], [10.0, 10.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 5.0).expect("extended");
        assert_eq!(out.edges.len(), 8);
        assert!(out.added.is_empty());
        assert_eq!(out.brep.edge_list().len(), 8);
        let floor = new_ends(&out, e);
        assert!(
            near_points(floor, [[10.0, 15.0], [20.0, 15.0]]),
            "{floor:?}"
        );
        let right = new_ends(&out, edge_between(&b, [20.0, 20.0], [20.0, 10.0]));
        assert!(
            near_points(right, [[20.0, 15.0], [20.0, 20.0]]),
            "{right:?}"
        );
        let left = new_ends(&out, edge_between(&b, [10.0, 10.0], [10.0, 20.0]));
        assert!(near_points(left, [[10.0, 15.0], [10.0, 20.0]]), "{left:?}");
    }

    /// SolidCraft #32057: the L of [`an_inner_corner_s_next_edge_is_shortened`] moved up 6, then 7:
    /// the next edge (4, 4)-(4, 10) is 6 long, so the distance uses it up (6) or runs past its far
    /// end (7), onto the edge (4, 10)-(0, 10). Refused as too far, naming no distance: a shorter
    /// one builds.
    #[test]
    fn an_inner_corner_s_next_edge_used_up_is_refused() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, 4.0]),
                line([10.0, 4.0], [4.0, 4.0]),
                line([4.0, 4.0], [4.0, 10.0]),
                line([4.0, 10.0], [0.0, 10.0]),
                line([0.0, 10.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, 4.0], [4.0, 4.0]);
        for d in [6.0, 7.0] {
            assert!(
                matches!(
                    extend_trim_square(&mut k, &b, f, e, d),
                    Err(SolidError::ExtendRefused {
                        refusal: ExtendRefusal::CrossesOutline,
                        distance: None,
                        ..
                    })
                ),
                "{d}"
            );
        }
    }

    /// SolidCraft #32057, a corner of more than 270°: the sheet (0, 0)-(100, 0)-(100, 40)-
    /// (50, 40)-(56, 80)-(0, 80), its edge (100, 40)-(50, 40) moved up 20 with the sides square to
    /// it. The next edge leaves (50, 40) towards (56, 80), up and back over the edge: at y = 60
    /// it is at x = 53, so the moved edge from (50, 60) to (100, 60) would cross it and the side
    /// up from (50, 40) would lie inside the sheet. Refused, not built crossing itself.
    #[test]
    fn a_neighbour_leaning_over_the_edge_is_refused() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [100.0, 0.0]),
                line([100.0, 0.0], [100.0, 40.0]),
                line([100.0, 40.0], [50.0, 40.0]),
                line([50.0, 40.0], [56.0, 80.0]),
                line([56.0, 80.0], [0.0, 80.0]),
                line([0.0, 80.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [100.0, 40.0], [50.0, 40.0]);
        assert!(matches!(
            extend_trim_square(&mut k, &b, f, e, 20.0),
            Err(SolidError::Unsupported { .. })
        ));
    }

    /// SolidCraft #32057, an extension that runs into another part of the sheet: the hook
    /// (0, 0)-(40, 0)-(40, 30)-(14, 30)-(14, 26)-(36, 26)-(30, 10)-(10, 10)-(4, 26)-(0, 26), its
    /// floor (30, 10)-(10, 10) moved up with the sides square to it. Both walls lean away from the
    /// floor, so sides are added up from (30, 10) and (10, 10). By 10 the floor ends at y = 20,
    /// below the lip y = 26 (the walls there at x = 30 + 6 x 10 / 16 = 33.75 and 10 - 3.75 =
    /// 6.25, clear of the sides): built, twelve edges, two of them added, the box unchanged. By 18 the
    /// side x = 30 runs up to y = 28 across the lip's underside (14, 26)-(36, 26): refused as too
    /// far (a shorter distance builds).
    #[test]
    fn an_extension_into_another_part_of_the_sheet_is_refused() {
        let mut k = Kernel::default();
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [40.0, 0.0]),
                line([40.0, 0.0], [40.0, 30.0]),
                line([40.0, 30.0], [14.0, 30.0]),
                line([14.0, 30.0], [14.0, 26.0]),
                line([14.0, 26.0], [36.0, 26.0]),
                line([36.0, 26.0], [30.0, 10.0]),
                line([30.0, 10.0], [10.0, 10.0]),
                line([10.0, 10.0], [4.0, 26.0]),
                line([4.0, 26.0], [0.0, 26.0]),
                line([0.0, 26.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [30.0, 10.0], [10.0, 10.0]);
        let out = extend_trim_square(&mut k, &b, f, e, 10.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 40.0, 30.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.added.len(), 2);
        assert_eq!(out.brep.edge_list().len(), 12);
        let floor = new_ends(&out, e);
        assert!(
            near_points(floor, [[10.0, 20.0], [30.0, 20.0]]),
            "{floor:?}"
        );
        assert!(matches!(
            extend_trim_square(&mut k, &b, f, e, 18.0),
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::CrossesOutline,
                ..
            })
        ));
    }

    /// The arched sheet (a line and a half circle of radius 5 about (5, 5)): its arc moves to
    /// the circle of radius 10, its sides carried up to meet it at y = 5 + 5 sqrt 3.
    #[test]
    fn an_arc_is_offset_and_its_neighbours_meet_it() {
        let mut k = Kernel::default();
        let arc =
            Curve::from(create_arc(Point3::new(5.0, 5.0, 0.0), 5.0, 0.0, 180.0).expect("arc"));
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, 5.0]),
                arc,
                line([0.0, 5.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, 5.0], [0.0, 5.0]);
        let out = extend_trim(&mut k, &b, f, e, 5.0).expect("extended");
        let top = 5.0 + 5.0 * 3f64.sqrt();
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 10.0, top]),
            "{:?}",
            bounds(&out.brep)
        );
        assert!(out.added.is_empty());
        // the arc's side: the arc leaves its corner along x = 0, so the side moves out square
        // to itself, from (0, 5) to (-5, 5), and the arc stays
        let side = edge_between(&b, [0.0, 5.0], [0.0, 0.0]);
        let out = extend_trim(&mut k, &b, f, side, 5.0).expect("square");
        assert!(
            near(bounds(&out.brep), [-5.0, 0.0, 10.0, 5.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!((out.edges.len(), out.added.len()), (4, 1));
    }

    /// A square of side 10 whose top is a dent, an arc of radius 10 about (5, 2 h), h = 5 sqrt 3,
    /// from (0, h) down and up to (10, h). Its offset by 2 towards the centre ends at x = 1 and 9,
    /// short of the sides, and is carried on there along its tangents, at 30 degrees, to x = 0 and
    /// 10.
    #[test]
    fn a_curve_whose_offset_ends_short_of_a_side_is_carried_on() {
        let mut k = Kernel::default();
        let h = 5.0 * 3f64.sqrt();
        let arc = Curve::from(
            create_arc(Point3::new(5.0, 2.0 * h, 0.0), 10.0, 240.0, 300.0).expect("arc"),
        );
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, h]),
                arc,
                line([0.0, h], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, h], [0.0, h]);
        let out = extend_trim(&mut k, &b, f, e, 2.0).expect("extended");
        // the offset ends at (9, 2 h - 8 cos 30) and climbs tan 30 more over the last 1
        let top = 2.0 * h - 4.0 * 3f64.sqrt() + 1.0 / 3f64.sqrt();
        assert!(
            near(bounds(&out.brep), [0.0, 0.0, 10.0, top]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!((out.added.len(), out.edges.len()), (2, 4));
    }

    /// The quarter disc (0, 0)-(10, 0), the arc about the origin to (0, 10), back down x = 0:
    /// its bottom moved down 5, the arc kept with a straight edge added along its tangent at
    /// (10, 0) down to (10, -5).
    #[test]
    fn a_curved_neighbour_gets_an_edge_along_its_tangent() {
        let mut k = Kernel::default();
        let arc =
            Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 90.0).expect("arc"));
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                arc,
                line([0.0, 10.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [0.0, 0.0], [10.0, 0.0]);
        let out = extend_trim(&mut k, &b, f, e, 5.0).expect("extended");
        assert!(
            near(bounds(&out.brep), [0.0, -5.0, 10.0, 10.0]),
            "{:?}",
            bounds(&out.brep)
        );
        assert_eq!(out.added.len(), 1);
        assert_eq!(out.edges.len(), 3);
    }

    /// The half disc of radius 10 about the origin, y >= 0: its loop has two edges, the chord
    /// (-10, 0)-(10, 0) and the arc. The chord moved 3 down keeps the arc and adds a straight edge
    /// along its tangent, straight down, at each end: the corners lie in x -10..10, y -3..0. The
    /// arc moved 3 out is the half circle of radius 13, and the chord is lengthened to its ends.
    #[test]
    fn the_two_edges_of_a_half_disc_each_move() {
        let mut k = Kernel::default();
        let arc =
            Curve::from(create_arc(Point3::new(0.0, 0.0, 0.0), 10.0, 0.0, 180.0).expect("arc"));
        let (b, f) = planar(&mut k, &[line([-10.0, 0.0], [10.0, 0.0]), arc]);
        let edges = b.edge_list().to_vec();
        assert_eq!(edges.len(), 2);
        let straight = |e: EdgeId| {
            is_straight(
                b.edge(e).expect("edge").curve.as_ref().expect("curve"),
                1e-6,
            )
            .expect("straight or not")
        };
        for e in edges {
            let out = extend_trim(&mut k, &b, f, e, 3.0).expect("extended");
            let (want, added) = if straight(e) {
                ([-10.0, -3.0, 10.0, 0.0], 2)
            } else {
                ([-13.0, 0.0, 13.0, 0.0], 0)
            };
            assert!(
                near(bounds(&out.brep), want),
                "{:?}, not {want:?}",
                bounds(&out.brep)
            );
            assert_eq!(out.added.len(), added);
            assert_eq!(out.edges.len(), 2);
        }
    }

    /// Scaling is about the rim's centre, even off the world plane. Two arcs sharing their
    /// endpoints and radius but with different centres form a lens and stay separate.
    #[test]
    fn only_a_common_circle_grows_as_one() {
        let mut k = Kernel::default();
        let center = Point3::new(4.0, -3.0, 6.0);
        let arc = |c, start, end| Curve::from(create_arc(c, 10.0, start, end).unwrap());
        let (disc, f) = planar(
            &mut k,
            &[arc(center, 0.0, 180.0), arc(center, 180.0, 360.0)],
        );
        let out = extend_circular_rim(&mut k, &disc, f, 5.0).unwrap().unwrap();
        assert_eq!(out.edges.len(), 2);
        assert!(out.added.is_empty());
        assert!(near(bounds(&out.brep), [-11.0, -3.0, 19.0, -3.0]));
        for &v in out.brep.vertex_list() {
            assert!((out.brep.vertex(v).unwrap().point.z - center.z).abs() < 1e-9);
        }

        let other = center + Vec3::new(10.0, 10.0, 0.0);
        let (lens, f) = planar(&mut k, &[arc(center, 0.0, 90.0), arc(other, 180.0, 270.0)]);
        assert!(extend_circular_rim(&mut k, &lens, f, 5.0)
            .unwrap()
            .is_none());
    }

    /// Moved through a point, an edge goes where the distance to that point would take it: the
    /// rectangle's top through (3, 13) is its top moved up 5, edge for edge; a point inside the
    /// face, or one off every carried neighbour's line, is refused, and so is a curved edge.
    #[test]
    fn an_edge_moved_through_a_point_is_the_edge_moved_by_its_distance() {
        let mut k = Kernel::default();
        let b = create_plane(&mut k, Point3::new(0.0, 0.0, 0.0), 9.0, 8.0).expect("plane");
        let f = *b.face_list().first().expect("face");
        let top = edge_between(&b, [9.0, 8.0], [0.0, 8.0]);
        let by = extend_trim(&mut k, &b, f, top, 5.0).expect("by the distance");
        // the corner the left side, carried up, meets the moved top at
        let through =
            extend_trim_through(&mut k, &b, f, top, Point3::new(0.0, 13.0, 0.0)).expect("through");
        assert!(
            near(bounds(&through.brep), bounds(&by.brep)),
            "{:?}",
            bounds(&through.brep)
        );
        assert_eq!(through.edges.len(), by.edges.len());
        assert!(through.added.is_empty());
        // inside the face
        assert!(matches!(
            extend_trim_through(&mut k, &b, f, top, Point3::new(3.0, 4.0, 0.0)),
            Err(SolidError::Unsupported { .. })
        ));
        // outside, but on no carried neighbour: the sides run up x = 0 and x = 9
        assert!(matches!(
            extend_trim_through(&mut k, &b, f, top, Point3::new(3.0, 13.0, 0.0)),
            Err(SolidError::Unsupported { .. })
        ));
        // a curved edge
        let arc =
            Curve::from(create_arc(Point3::new(5.0, 5.0, 0.0), 5.0, 0.0, 180.0).expect("arc"));
        let (b, f) = planar(
            &mut k,
            &[
                line([0.0, 0.0], [10.0, 0.0]),
                line([10.0, 0.0], [10.0, 5.0]),
                arc,
                line([0.0, 5.0], [0.0, 0.0]),
            ],
        );
        let e = edge_between(&b, [10.0, 5.0], [0.0, 5.0]);
        assert!(matches!(
            extend_trim_through(&mut k, &b, f, e, Point3::new(5.0, 15.0, 0.0)),
            Err(SolidError::Unsupported { .. })
        ));
    }

    /// The middle check that tells two edges sharing their ends apart: the cubic Bezier
    /// (0, 0), (1, 2), (3, 2), (4, 0) passes through its middle (2, 1.5) and not its chord's
    /// (2, 0); on a cancelled kernel the drop's stop is the answer, not a miss (which would end
    /// as "made no edge").
    #[test]
    fn a_middle_check_passes_a_stop_on() {
        let mut k = Kernel::default();
        let net = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]]
            .map(|[x, y]| crate::nurbs::math::CPoint::new(x, y, 0.0, 1.0));
        let bow = Curve::from(
            crate::nurbs::b_spline_curve::BSplineCurve::from_data(
                3,
                3,
                7,
                3,
                &net,
                &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .expect("cubic"),
        );
        assert!(passes_through(&k, &bow, Point3::new(2.0, 1.5, 0.0), 1e-6).unwrap());
        assert!(!passes_through(&k, &bow, Point3::new(2.0, 0.0, 0.0), 1e-6).unwrap());
        let stop = crate::kernel::CancelToken::new();
        stop.cancel();
        k.set_cancel_token(stop);
        let got = passes_through(&k, &bow, Point3::new(2.0, 1.5, 0.0), 1e-6);
        assert!(matches!(got, Err(SolidError::Cancelled { .. })), "{got:?}");
    }

    /// The ray from (2, -1) straight up meets the Bezier bow (0, 0), (1, 2), (3, 2), (4, 0) at
    /// its middle, (2, 1.5); on a cancelled kernel the intersector's stop is the answer, not a
    /// neighbour that never meets the moved edge.
    #[test]
    fn a_carried_neighbours_crossing_passes_a_stop_on() {
        let mut k = Kernel::default();
        let net = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]]
            .map(|[x, y]| crate::nurbs::math::CPoint::new(x, y, 0.0, 1.0));
        let bow = Curve::from(
            crate::nurbs::b_spline_curve::BSplineCurve::from_data(
                3,
                3,
                7,
                3,
                &net,
                &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .expect("cubic"),
        );
        let from = Point3::new(2.0, -1.0, 0.0);
        let up = Vec3::new(0.0, 1.0, 0.0);
        let (p, _) = hit(&k, from, up, 10.0, &bow, 1e-6).unwrap().unwrap();
        assert!(p.distance(Point3::new(2.0, 1.5, 0.0)) <= 1e-6, "{p:?}");
        let stop = crate::kernel::CancelToken::new();
        stop.cancel();
        k.set_cancel_token(stop);
        let got = hit(&k, from, up, 10.0, &bow, 1e-6);
        assert!(matches!(got, Err(SolidError::Cancelled { .. })), "{got:?}");
    }

    /// A square 20 x 20 with a round hole of two half circles (radius 3 about (10, 10)): the
    /// hole's two edges share both their ends. Its bottom moved 5 down, each old edge maps to
    /// the new edge on its own curve (its middle there), each new edge to one old edge: the
    /// half circles to the half circles they were, not both to the first.
    #[test]
    fn edges_that_share_their_ends_keep_their_own_new_edges() {
        let mut k = Kernel::default();
        let tol = 1e-6;
        let rect = [
            line([0.0, 0.0], [20.0, 0.0]),
            line([20.0, 0.0], [20.0, 20.0]),
            line([20.0, 20.0], [0.0, 20.0]),
            line([0.0, 20.0], [0.0, 0.0]),
        ];
        let half = |a: f64, z: f64| {
            Curve::from(create_arc(Point3::new(10.0, 10.0, 0.0), 3.0, a, z).expect("arc"))
        };
        let plane = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            crate::math::Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-1.0, -1.0, 21.0, 21.0),
        ));
        let domain = plane.natural_uv_domain_with_nurb(&k).expect("box");
        let curve = |c: Curve, o: OrientType| NewCurve {
            from: None,
            curve: c,
            orientation: o,
        };
        let mut curves: Vec<NewCurve> = rect
            .iter()
            .map(|c| curve(c.copy(&k).expect("copy"), OrientType::Same))
            .collect();
        // the hole runs clockwise: the half circles reversed, upper then lower
        curves.push(curve(half(0.0, 180.0), OrientType::Opposite));
        curves.push(curve(half(180.0, 360.0), OrientType::Opposite));
        let g = Grown {
            surface: plane,
            domain,
            counts: vec![4, 2],
            curves,
            run_on: Vec::new(),
            tol,
        };
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).expect("brep");
        b.set_tolerance(tol);
        let built = build_into(&mut k, &mut b, g).expect("the holed square");
        let middle = |k: &Kernel, b: &Brep, e: EdgeId| {
            let edge = b.edge(e).expect("edge");
            edge.curve
                .as_ref()
                .expect("curve")
                .evaluate_point(k, edge.interval.evaluate(0.5))
                .expect("point")
        };
        let mut seen = built.added.clone();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 6, "{:?}", built.added);
        let bottom = edge_between(&b, [0.0, 0.0], [20.0, 0.0]);
        let out = extend_trim(&mut k, &b, built.face, bottom, 5.0).expect("extended");
        let mut news: Vec<EdgeId> = out.edges.iter().map(|(_, n)| *n).collect();
        news.sort();
        news.dedup();
        assert_eq!(news.len(), 6, "{:?}", out.edges);
        for (old, new) in &out.edges {
            let (p, q) = (middle(&k, &b, *old), middle(&k, &out.brep, *new));
            // the hole's edges are where they were; the square's moved or lengthened
            if (p - Point3::new(10.0, 10.0, 0.0)).length() < 3.5 {
                assert!((p - q).length() < 1e-9, "{p:?} -> {q:?}");
            }
        }
    }

    #[test]
    fn a_distance_not_positive_is_refused() {
        let mut k = Kernel::default();
        let b = create_plane(&mut k, Point3::new(0.0, 0.0, 0.0), 9.0, 8.0).expect("plane");
        let f = *b.face_list().first().expect("face");
        let e = *b.edge_list().first().expect("edge");
        for d in [0.0, -1.0, f64::NAN] {
            assert!(matches!(
                extend_trim(&mut k, &b, f, e, d),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }
}
