//! A face on a curved surface extended past one of its edges by growing its trim within the
//! surface ([`extend_trim_on_surface`]), the surface continued past its parameter box where the
//! grown trim needs it.
//!
//! Not upstream. [`super::extend_trim`]'s construction carried onto a curved surface, its
//! straight lines the surface's geodesics:
//! - The picked edge moves `distance` outward across the surface: to its geodesic offset
//!   ([`geodesic_offset`](crate::curve::geodesic_offset::geodesic_offset)), each point the end of
//!   the geodesic of length `distance` that leaves the edge square to it, away from the face (the
//!   side the face's outer loop does not wind round, its winding the kernel's
//!   [`compute_loop_orientation_3d`]). An edge is offset piece by piece between its knots (a
//!   rational circle's quarters, a cubic's simple knots: the offset's interpolant converges
//!   slowly across any of them); one whose pieces' offsets do not meet (a corner within the
//!   edge) is refused.
//! - Each neighbouring edge is carried on to where it meets the moved edge, itself carried on past
//!   its ends, each along the geodesic leaving it along its own direction there: the moved
//!   edge's end where the neighbour touches it, else where the neighbour crosses the moved edge,
//!   else where it crosses its continuation (the moved edge then carried on to the corner). How a
//!   neighbour is carried on is chosen from the topology and from where the curves meet, before any
//!   face is built, by the first of these that says ([`Way`], [`ways_of`], [`trimmed`]):
//!   1. Another face of the body uses it, or the caller says its corner is another face's too
//!      ([`Neighbours::kept`]), or this face runs along it twice (a seam): along its geodesic, by
//!      an edge of its own from that corner (a straight one carried on straight is one longer
//!      edge). The other face's edges end there, and a shared edge is shared up to there.
//!   2. It runs along one of the surface's parameter lines (a side of the surface's box, a cone's
//!      rim, a loft's section) and leaves outward from the picked edge, and that line, on the
//!      continued surface, meets the moved edge or its continuation on both curves, the corners
//!      then standing in the loop's order and the outline lying on the surface the face is built on
//!      and crossing itself nowhere: along that line, the whole side one stretch of it. The line
//!      is seldom a geodesic, and a geodesic would leave the surface's side by about the cube of
//!      the distance. A line can fail to make a corner where the geodesic does: a small circle
//!      near a pole never gets the distance away from a meridian, two lines can run together
//!      before the moved edge, and a line can bend back over the face's own outline.
//!   3. Any other: along the geodesic leaving its end along its end tangent
//!      ([`geodesic_from`](crate::curve::geodesic_offset::geodesic_from):
//!      on a plane a straight line, as [`super::extend_trim`] carries it; on a cylinder a ruling,
//!      a circle or a helix), joined to it as one edge ([`one_edge`]), so that the side stays one
//!      side to pick next.
//!
//!   All of them are followed [`REACH`] times the distance, or as far as the surface they run on
//!   reaches: a corner farther away is not found. A moved edge carried on is one longer edge.
//!   Every other edge and every inner loop is kept. A grown trim that crosses the face's own
//!   outline is refused.
//! - Where the two neighbours, carried on, do not both meet the moved edge in the loop's order,
//!   it ends at each corner by how the neighbour runs there, the rule a plane's trim grows by
//!   (module `ends`): one that leaves outward is still carried; one that runs
//!   along the edge (a rounded corner) is kept, the moved edge ending at its own end, joined to
//!   the corner by the geodesic square to the edge; one that heads outward itself (an inside
//!   corner) is cut back to where the moved edge meets it. One that runs straight on from the
//!   edge is no corner but the rest of the same side (the piece an earlier extension carried it
//!   on by): refused, as the edge moved alone would leave it behind as a step.
//! - The surface is continued past each side of its parameter box the grown trim's new curves
//!   cross, as `how` says, by the kernel's one entry for that ([`Surface::extended_sides_apart`]: a
//!   side the surface closes across or that is a point is left, a cone, sphere or torus is
//!   continued as itself whatever the continuity asked). Where the sides cannot all be continued
//!   that far, those across u go as far as they can and those across v as far as they can, neither
//!   held back by the other ([`grown`]). Which sides is found on the surface continued as itself
//!   [`GROWTH`] times the distance past every side (a torus round its tube only so far that the box
//!   does not meet itself, [`grown`]): the trim is grown there first and its new curves sampled
//!   against the box. The sides crossed are continued as far as that. A Tangent or Curvature trim
//!   is then grown again on the surface continued as asked (and on past that as itself, where only
//!   the geodesics that find its corners run). A side the trim is then found to pass as well is
//!   continued too: every trim is refused only if it runs past a side already continued.
//! - For a Tangent or Curvature continuation, a surface an earlier extension carried on is first
//!   written with that extension's joins as plain knots, the surface as it was to its rounding
//!   ([`with_plain_joins`]): continued past the side beside it, it would be creased along them. (Not
//!   for a trim grown as releases to 0.75.0 grew it, nor a torus held as a B-spline.)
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
    from_point, offset_between, offset_by, GeodesicError, KnotLines, Overrun, Shoot, Side,
};
use crate::error::{native_failure, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::USE_DEFAULT;
use crate::intersect::api_intersectors::intersect_curves;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::certificate::runs_along;
use crate::primitive::primitive_creation::p3::bspline_with_nurb;
use crate::query::curve_surface_gap::curve_surface_gap_bound_within;
use crate::surface::extend::{
    round_the_axis, with_plain_joins, Continuity, ExtendRefusal, ExtendedSides, NotExact,
    SideExtension, TorusForm,
};
use crate::surface::side::BoxSide;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::side_extend::faces_of;
use crate::topology::brep::validation::{check_brep_with_keys, CheckLevel};
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p2 as fp2;
use crate::topology::face::p3::compute_loop_orientation_3d;
use crate::topology::loopuse::{self, notify_ref};
use crate::topology::{Brep, EdgeId, FaceId};

use super::ends::{self, Along, Runs};
use super::middle::{self, Moves};
use super::{
    build_into, crossings, first_crossing, is_straight, loops_of, segment, Built, Grown, NewCurve,
    TrimExtension, Use,
};

pub(super) const OP: &str = "topology::brep::trim_extend::extend_trim_on_surface";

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

/// A proved bound on how far `piece` (a moved edge's piece, [`offset_by_pieces`]) strays from `s`
/// over `dom` ([`curve_surface_gap_bound_within`], held to `tol`: past it, infinite), or `None`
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
    let gap = if k.uncertified() || matches!(base_of(s).kind(), SurfaceKind::ProceduralBlend(_)) {
        None
    } else {
        let span = piece.natural_interval();
        curve_surface_gap_bound_within(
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
/// its surface stops tightening ([`offset_by_pieces`]: the bound is held to the tolerance, so a
/// hundredth of it is the scale asked).
const GAP_BOUND_FLOOR: f64 = 1.0e-2;

pub(super) fn unsupported(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// What a caller says of the edges beside the picked one ([`extend_trim_keeping_on_surface`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct Neighbours<'a> {
    /// The edges whose corner at the picked edge a face of the body this one was taken from has
    /// too: each stays the edge it was, carried on by an edge of its own.
    pub kept: &'a [EdgeId],
    /// Refused unless both neighbours, carried on, meet the moved edge in the loop's order, and the
    /// grown trim passes no side of the surface but those the first look told ([`sides_late`]): for
    /// a caller that has another extension for a face this one does not fit so (one that is its
    /// surface's whole box), whose result there stays what it was.
    pub all_carried: bool,
    /// The trim is grown as releases to 0.75.0 grew it, for a design made with one: both neighbours
    /// carried on along the geodesics leaving their ends, each by an edge of its own where the two
    /// are not both straight, and refused where they do not both meet the moved edge in the loop's
    /// order. Every reading that part was refined in since stays the one it was. Not for
    /// [`extend_trim_at_middle_on_surface`], which those releases did not have.
    ///
    /// `solidcore/AGENTS.md` (4b) asks for no switch that keeps an old behaviour. This one is here
    /// because the new trims have other edges than the old: a design saved with one would change where
    /// it is opened, rebuilt, edited or undone, and what was built on those edges with it. Its reach is
    /// that and no more: set for an extension whose design does not say it was made the newer way,
    /// never for a new one, and off wherever a caller says nothing. Taken out, it takes with it
    /// [`grown_together`] and the places that read it.
    pub geodesics_only: bool,
}

/// How a neighbour of the picked edge is carried on (module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// Along the parameter line it runs along, on which this parameter is held, as one edge.
    Line(SurfParamType),
    /// Along the geodesic leaving its end, joined to it as one edge.
    Geodesic,
    /// Along that geodesic by an edge of its own, the neighbour the edge it was (lengthened only
    /// where both are straight).
    Piece,
}

impl Way {
    fn is_line(self) -> bool {
        matches!(self, Way::Line(_))
    }

    /// The way of a neighbour whose line does not make a corner.
    fn off_its_line(self) -> Self {
        match self {
            Way::Line(_) => Way::Geodesic,
            way => way,
        }
    }
}

/// What is asked of a trim: the picked edge in its face's outer loop, and how it moves.
struct Asked<'a> {
    /// The face's surface, and its box.
    own: &'a Surface,
    whole: &'a Extent2d,
    /// The surface the trim grows from, and its box: `own`, or `own` already continued past the side
    /// the picked edge moves with, whose parameters may be others.
    base: &'a Surface,
    base_box: &'a Extent2d,
    /// The face's outer loop, and the picked edge's place in it.
    outer: &'a [Use],
    at: usize,
    distance: f64,
    /// Whether the face lies to the loop's left about `own`'s normal.
    left: bool,
    /// As [`Neighbours::all_carried`].
    all_carried: bool,
    /// As [`Neighbours::geodesics_only`].
    geodesics_only: bool,
    /// How the picked edge moves.
    moves: Moves,
    tol: f64,
}

/// The grown outer loop.
struct Trim {
    /// The outer loop's curves, in the loop's order, each with whether it was made for it (the
    /// moved edge, the lengthened neighbours, the carried and added pieces): where the trim has
    /// grown.
    outer: Vec<(NewCurve, bool)>,
    /// Which of `outer` carry the moved edge on past its own ends ([`TrimExtension::run_on`]).
    run_on: Vec<usize>,
    /// Whether both neighbours, carried on, met the moved edge; not where a corner was
    /// [`settled`].
    carried: bool,
    /// The curves of `outer` that are one edge of the new face, in order: the first one's place,
    /// how many they are, and that edge.
    one: Vec<(usize, usize, NewCurve)>,
    /// How the neighbour before the picked edge, and the one after, is carried on.
    ways: [Way; 2],
}

impl Trim {
    /// The new curves.
    fn fresh(&self) -> impl Iterator<Item = &Curve> {
        self.outer
            .iter()
            .filter(|(_, new)| *new)
            .map(|(c, _)| &c.curve)
    }

    /// The new curves as the new face has them: those that are one edge there as that edge.
    fn built(&self) -> Vec<&Curve> {
        let joined = |i: usize| {
            self.one
                .iter()
                .any(|(first, count, _)| (*first..first + count).contains(&i))
        };
        self.outer
            .iter()
            .enumerate()
            .filter(|(i, (_, new))| *new && !joined(*i))
            .map(|(_, (c, _))| &c.curve)
            .chain(self.one.iter().map(|(_, _, edge)| &edge.curve))
            .collect()
    }

    /// Whether a neighbour is carried on along its parameter line.
    fn on_a_line(&self) -> bool {
        self.ways.iter().any(|way| way.is_line())
    }

    /// Whether a new curve crosses the outline but at the loop's own corners.
    fn crosses(&self, k: &Kernel, tol: f64) -> Result<bool> {
        if self.carried {
            crosses_itself(k, &self.outer, true, tol)
        } else {
            ends::crosses(k, &self.outer, tol)
        }
    }

    /// The new face's edges round the outer loop, and which of them carry the moved edge on
    /// ([`TrimExtension::run_on`]): a piece joined to it is part of it.
    fn into_edges(self) -> (Vec<NewCurve>, Vec<usize>) {
        let mut one = self.one.into_iter().peekable();
        let mut edges = Vec::new();
        let mut run_on = Vec::new();
        let mut within = 0_usize;
        for (i, (curve, _)) in self.outer.into_iter().enumerate() {
            if within > 0 {
                within -= 1;
            } else if let Some((_, count, edge)) = one.next_if(|(first, _, _)| *first == i) {
                edges.push(edge);
                within = count.saturating_sub(1);
            } else {
                if self.run_on.contains(&i) {
                    run_on.push(edges.len());
                }
                edges.push(curve);
            }
        }
        (edges, run_on)
    }
}

/// An extension of the trim refused as too long for the face, `refusal` saying why: no
/// distance is named (the route measures none that works; a shorter one may).
pub(super) fn too_long(refusal: ExtendRefusal) -> SolidError {
    SolidError::ExtendRefused {
        operation: OP,
        refusal,
        distance: None,
    }
}

/// A refusal of the offsets and geodesics as this extension's: an overrun, by its variant, is
/// the distance too long ([`too_long`]: it folds, or leaves the surface); any other is the
/// kernel's as it is.
fn overran(e: GeodesicError) -> SolidError {
    match e {
        GeodesicError::Overrun(Overrun::Folds) => too_long(ExtendRefusal::Folds),
        GeodesicError::Overrun(Overrun::Leaves) => too_long(ExtendRefusal::LeavesSurface),
        GeodesicError::Kernel(e) => e,
    }
}

/// Face `f` of `b`, on a curved surface (not a plane: [`super::extend_trim`] grows a plane's
/// trim), with its edge `e` (on its outer loop) moved `distance` outward across the surface
/// and its neighbouring edges carried on along the surface's parameter lines they run along, else
/// along their geodesics, to meet it, each as one edge (one that another face of `b` uses by an
/// edge of its own), the surface continued past its box as `how` says where the new trim needs it
/// (module docs), as a new one-face body. `b` is unchanged.
///
/// # Errors
///
/// - `ExtendRefused`, naming no distance, for a distance too long for the face: the picked
///   edge's geodesic offset folds over itself (the distance past the edge's radius of curvature
///   on the surface, [`ExtendRefusal::Folds`]); it or a carrying geodesic leaves the surface past
///   a side that cannot be continued ([`ExtendRefusal::LeavesSurface`], both told by
///   their [`Overrun`] variant); the grown trim runs past the surface's continuation
///   ([`ExtendRefusal::PastContinuation`]) or crosses the face's own outline, or past the other
///   end of a neighbour that heads outward ([`ExtendRefusal::CrossesOutline`]);
/// - `InvalidInput`: a distance not finite and positive; `e` not an edge of `f`'s outer loop;
///   the picked edge's geodesic offset refused otherwise
///   ([`geodesic_offset`](crate::curve::geodesic_offset::geodesic_offset): the surface is
///   singular on its way);
/// - `Unsupported`: a plane, a vertex loop, an outer loop of fewer than three edges, an edge the
///   outer loop runs along twice (a seam), a face whose outer loop does not run round it
///   counter-clockwise about its normal, a picked edge with a corner within it, a neighbour
///   that runs straight on from the picked edge, or that leaves outward and never meets the moved
///   edge within [`REACH`] times the distance (at a shallow angle), such neighbours that meet the
///   moved edge the wrong way round, a grown trim that the kernel's check refuses; a moved edge proved farther than the body's tolerance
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
    extend_trim_keeping_on_surface(k, b, f, e, distance, how, Neighbours::default())
}

/// [`extend_trim_on_surface`] with what the caller says of the neighbours, `beside`.
///
/// # Errors
///
/// As [`extend_trim_on_surface`], and with [`Neighbours::all_carried`] `Unsupported` for any
/// neighbour that never meets the moved edge, and [`ExtendRefusal::PastContinuation`] for a side
/// found passed only once the others are continued.
pub fn extend_trim_keeping_on_surface(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
    beside: Neighbours<'_>,
) -> Result<TrimExtension> {
    trim_moved(k, b, f, e, distance, how, beside, false).map(|made| made.trim)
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
    let moved = translated_rim(k, outer, &rim, axis * distance)?;
    if crosses_itself(k, &moved, true, b.tolerance())? {
        return Err(too_long(ExtendRefusal::CrossesOutline));
    }
    let curves = moved.into_iter().map(|(c, _)| c).collect();
    build_curved_trim(
        k,
        own,
        loops,
        at,
        on,
        (curves, Vec::new()),
        b.tolerance(),
        old_same,
    )
    .map(Some)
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

/// What [`extend_trim_at_middle_on_surface`] makes.
#[derive(Debug)]
pub struct AtMiddle {
    /// The extended face.
    pub trim: TrimExtension,
    /// Whether every point of the new edge lies the distance from the old all the same: the edge runs
    /// along a side of its surface that one parameter moves by one length
    /// ([`Surface::distance_is_uniform`]).
    pub uniform: bool,
}

/// [`extend_trim_keeping_on_surface`] with the picked edge moved by one step of the surface's
/// parameters, as a face that is its surface's whole box grows past a side
/// ([`Surface::extended_by_distance`]): the distance met at the edge's middle, and elsewhere as
/// far as that step goes there. For an edge whose geodesic offset cannot be built.
///
/// An edge that runs along a side of its surface's box moves with that side, the surface continued
/// past it as `how` says by just that distance: the new edge is the continued surface's side,
/// exactly, and the neighbours are carried on to it, or to where it runs on past the edge's ends.
/// Any other edge is carried along the parameter lines that cross it, fitted as an offset is
/// (module `middle`).
///
/// # Errors
///
/// As [`extend_trim_keeping_on_surface`], but that no edge folds; `Unsupported` for a neighbour
/// that never meets the moved edge at any corner (none is kept or cut back), and for an edge those
/// parameter lines do not all leave to its outer side; those of
/// [`Surface::extended_by_distance_at`].
pub fn extend_trim_at_middle_on_surface(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
    beside: Neighbours<'_>,
) -> Result<AtMiddle> {
    trim_moved(k, b, f, e, distance, how, beside, true)
}

/// [`extend_trim_keeping_on_surface`], or with `at_middle` [`extend_trim_at_middle_on_surface`].
#[allow(clippy::too_many_arguments)]
fn trim_moved(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    distance: f64,
    how: Continuity,
    beside: Neighbours<'_>,
    at_middle: bool,
) -> Result<AtMiddle> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a distance not finite and positive",
        ));
    }
    let mut own = b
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
    // (only these two mirror the rows one by one; the others are linear in the net. A torus an
    // earlier step carried on is read by its form's arcs, which are to stay as they are)
    let mirrored = matches!(how, Continuity::Tangent | Continuity::Curvature);
    let plain = |k: &Kernel, s: Surface| -> Result<Surface> {
        if beside.geodesics_only || !mirrored || TorusForm::read(k, &s)?.is_some() {
            return Ok(s);
        }
        Ok(with_plain_joins(&s, tol)?.unwrap_or(s))
    };
    own = plain(k, own)?;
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
    // the surface the trim grows from: the face's own, or that already continued past the side of its
    // box the edge moves with
    let mut base = own.clone();
    let mut base_box = whole;
    let mut uniform = !at_middle;
    let mut moves = Moves::AllAlong;
    if at_middle {
        moves = Moves::ByOneStep;
        let picked = outer
            .get(at)
            .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
        if let Some(moved) = middle::side_moved(k, &own, &whole, picked, distance, how, tol)? {
            base = plain(k, moved.surface)?;
            base_box = base.natural_uv_domain_with_nurb(k)?;
            uniform = moved.uniform;
            moves = Moves::ToSide(Box::new(moved.to));
        }
    }
    let asked = Asked {
        own: &own,
        whole: &whole,
        base: &base,
        base_box: &base_box,
        outer,
        at,
        distance,
        left,
        all_carried: beside.all_carried,
        geodesics_only: beside.geodesics_only,
        moves,
        tol,
    };
    let stays = |e: EdgeId| -> Result<bool> {
        let uses = loops.iter().flatten().filter(|u| u.edge == e).count();
        Ok(uses > 1 || beside.kept.contains(&e) || faces_of(b, e)?.iter().any(|g| *g != f))
    };
    // a trim as it was grown before carries each neighbour on by an edge of its own
    let mut ways = if asked.geodesics_only {
        [Way::Piece; 2]
    } else {
        ways_of(k, &asked, stays)?
    };
    let grown = |k: &Kernel, s: &Surface, sides: &[BoxSide], how: Continuity, by: f64| {
        if asked.geodesics_only {
            grown_together(k, s, sides, how, by)
        } else {
            grown(k, s, sides, how, by)
        }
    };

    // the sides the grown trim crosses, found on the surface continued as itself
    let probe = grown(
        k,
        &base,
        &BoxSide::ALL,
        Continuity::Natural,
        GROWTH * distance,
    )?;
    // a neighbour follows its line where that makes a corner both on the surface continued as
    // itself, which says which sides are crossed, and on the surface continued as asked, which the
    // trim is built on: one more round for each found not to on the second (two at most)
    let (on, trim) = 'ways: loop {
        let trial = trimmed(k, &probe, None, &asked, ways)?;
        let read = sides_crossed(k, &base, &base_box, trial.fresh(), tol)?;
        if read.is_empty() {
            // within the box the continued surface is the one it grows from, bit for bit
            break (base.clone(), trial);
        }
        // (a trim as it was grown before is on the surface continued past every side read, needed
        // or not: which ones they are is part of the surface it made)
        let mut crossed = if asked.geodesics_only {
            read.clone()
        } else {
            sides_needed(k, &base, &probe, &read, &trial.built(), distance, tol)?
        };
        // (each round but the last continues one side more: four at most)
        loop {
            // each side crossed continued as far as the probe's
            let on = grown(k, &base, &crossed, how, GROWTH * distance)?;
            if how == Continuity::Natural {
                // continued as itself, the surface past them is the probe's
                let late = sides_late(k, &on, &crossed, trial.fresh(), &asked)?;
                if late.is_empty() {
                    break 'ways (on, trial);
                }
                crossed.extend(late);
                continue;
            }
            // the geodesics the corners are found on run on past it: there the surface continued
            // on as itself (the face does not reach it)
            let work = grown(
                k,
                &on,
                &BoxSide::ALL,
                Continuity::Natural,
                GROWTH * distance,
            )?;
            let trim = trimmed(k, &work, Some(&on), &asked, trial.ways)?;
            let same = trim.ways == trial.ways;
            // continued as asked the surface bends otherwise than as itself: a side left out
            // stays so only where it holds the trim there too, its neighbours going the same way
            let left_out = read.iter().any(|side| !crossed.contains(side));
            if left_out && !(same && holds(k, &on, &work, &trim.built(), tol)?) {
                let late: Vec<BoxSide> = crossed
                    .iter()
                    .filter(|side| !read.contains(side))
                    .copied()
                    .collect();
                crossed = [read.clone(), late].concat();
                continue;
            }
            if same {
                let late = sides_late(k, &on, &crossed, trim.fresh(), &asked)?;
                if late.is_empty() {
                    break 'ways (on, trim);
                }
                crossed.extend(late);
                continue;
            }
            ways = trim.ways;
            break;
        }
    };
    // (one that follows a line crosses nothing: `trimmed`)
    let crosses = if asked.geodesics_only {
        // (read as it was then: a crossing is any place the intersector names)
        crosses_itself(k, &trim.outer, false, tol)?
    } else {
        !trim.on_a_line() && trim.crosses(k, tol)?
    };
    if crosses {
        return Err(too_long(ExtendRefusal::CrossesOutline));
    }

    let moved = trim.into_edges();
    let trim = build_curved_trim(k, &own, loops, at, on, moved, tol, old_same)?;
    Ok(AtMiddle { trim, uniform })
}

/// The face `own` with outer loop `moved`, built on its continued support `on`: the curves in the
/// loop's order and which of them carry the moved edge on ([`TrimExtension::run_on`]). It faces the
/// way the old one did (`old_same`), its edges mapped to those they come from, its other loops kept.
/// The checks on the finished face are the same for every way its outer loop was moved.
#[allow(clippy::too_many_arguments)]
fn build_curved_trim(
    k: &mut Kernel,
    own: &Surface,
    loops: Vec<Vec<Use>>,
    at: usize,
    on: Surface,
    moved: (Vec<NewCurve>, Vec<usize>),
    tol: f64,
    old_same: bool,
) -> Result<TrimExtension> {
    let picked = middle_of(k, loops.first().and_then(|outer| outer.get(at)))?;
    let whole = own.natural_uv_domain_with_nurb(k)?;
    // the face facing the way the old one did: its upward use's sense against the surface's
    // normal, as the old face's was against the old surface's
    let flip = normal_at(k, &on, &on.natural_uv_domain_with_nurb(k)?, picked)?
        .dot(normal_at(k, own, &whole, picked)?)
        < 0.0;

    let (mut curves, run_on) = moved;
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
fn translated_rim(
    k: &Kernel,
    outer: &[Use],
    rim: &Rim<'_>,
    shift: Vec3,
) -> Result<Vec<(NewCurve, bool)>> {
    let mut moved_outer = Vec::new();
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
        moved_outer.push((c, moved || u.edge == rim.before.edge));
    }
    Ok(moved_outer)
}

/// The point halfway along use `u`'s interval.
fn middle_of(k: &Kernel, u: Option<&Use>) -> Result<Point3> {
    let u = u.ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    u.curve.evaluate_point(k, u.interval.evaluate(0.5))
}

/// The foot of `p` on `s` over `dom`.
pub(super) fn foot(k: &Kernel, s: &Surface, dom: &Extent2d, p: Point3) -> Result<(Point2, f64)> {
    let d = s.drop_point::<NoObject>(k, p, dom, &DropPointOptions::default())?;
    if !d.success {
        return Err(unsupported(
            "a point of the trim with no foot on its surface",
        ));
    }
    Ok((d.result_uv, d.gap))
}

/// `S_u` and `S_v` at `uv`.
pub(super) fn tangents(k: &Kernel, s: &Surface, uv: Point2) -> Result<(Vec3, Vec3)> {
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
pub(super) fn winds_left(k: &Kernel, b: &Brep, f: FaceId, old_same: bool) -> Result<bool> {
    let l = *fp2::outer_loops(b, f)?
        .first()
        .ok_or_else(|| SolidError::invalid_input(OP, "a face without an outer loop"))?;
    let (primary, _) = loopuse::loop_loopuses(b, l)?;
    let upward = fp2::upward_faceuse(b, f)?;
    let on_upward = upward.is_some() && loopuse::faceuse(b, primary)? == upward;
    let ccw = match compute_loop_orientation_3d(k, b, f, l, None)? {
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
/// entry for it ([`Surface::extended_sides_apart`]: a side that closes or is a point left, a cone,
/// sphere or torus continued by its own net). Where the sides are not all continued that far
/// together, those across u and those across v go each as far as they can by themselves: a half
/// cylinder runs on along its rulings however little of its turn is left open round it. Only where
/// one of the two is not continued at all so are all sides by the longest distance found that they
/// all reach. (The grown trim is checked against what was made.) An analytic source
/// (a plane, cone, sphere, torus, surface of revolution or extrusion, a ball patch, or an
/// offset of one) is given back its analytic kind where it has one
/// ([`Surface::copy_and_add_analytics`], as the extension past a whole side is). Any other (a
/// B-spline) is given back as extended: the recogniser only samples it
/// ([`crate::surface::plane::Plane::is_nurb_surface_plane`]'s ten points, a 7 by 7 grid of
/// parameters), so a spline with a bump between the samples would come back a plane without it.
///
/// A torus continued as itself runs on round its tube for less than half of the turn its tube
/// leaves open past either side ([`Surface::extended_sides_apart`]). Continued past both for all of
/// it, its box would end on the line the face's other side runs along, or hold part of the tube
/// twice: a point there has two feet on the box, and rounding says which of them a neighbour or a
/// geodesic starts from (from the one at the box's end it leaves the box at once). Nothing is lost
/// by it: a point farther round than half is nearer the face's other side, so [`sides_crossed`]
/// reads it as past that one, and no trim that reaches it is built. (Where the parameters of its last
/// arc run to infinity sooner, a side goes nine tenths of the way there, as no trim is built close to
/// that: for a tube of one arc nine tenths of half, less for one an earlier step carried on.)
/// Round its axis a cone, cylinder, sphere or torus is kept apart so too, and runs on as far as
/// `distance` takes it on its smallest circle: a corner on a circle near the axis lies much farther
/// round than the distance measured at the side's middle, and a line that does not reach its corner
/// would be left for a geodesic without a word. Asked for a straight run-off (`Tangent`, `Ruled`)
/// it is not turned farther than [`Surface::extended_sides`] turns it: past that the caller's flat
/// extension stands.
fn grown(
    k: &Kernel,
    s: &Surface,
    sides: &[BoxSide],
    how: Continuity,
    distance: f64,
) -> Result<Surface> {
    let (across_u, across_v): (Vec<BoxSide>, Vec<BoxSide>) =
        sides.iter().copied().partition(|side| side.is_u());
    if !across_u.is_empty() && !across_v.is_empty() {
        // no shorter distance is searched for here: one for all sides is needed only where the two
        // directions fail by themselves
        match s.extended_sides_apart(k, None, sides, how, distance, NotExact::AsIs) {
            Ok(e) => return kept_kind(k, s, e),
            Err(SolidError::ExtendRefused {
                refusal: ExtendRefusal::NotExact,
                ..
            }) => {}
            Err(SolidError::ExtendRefused {
                distance: Some(reach),
                ..
            }) if reach > 0.0 && reach < distance => {}
            Err(e) => return Err(e),
        }
        let turns = in_order(s, across_u, across_v);
        // Where this fails, a solve that does not settle included, all go on together, as releases to
        // 0.75.0 took them: what they built so still builds.
        if let Some(on) = native_failure(each_as_far(k, s, &turns, how, distance))? {
            return Ok(on);
        }
    }
    kept_kind(k, s, as_far(k, s, None, sides, how, distance)?)
}

/// [`grown`] as releases to 0.75.0 continued a surface ([`Neighbours::geodesics_only`]): all of
/// `sides` together, by `distance` or by the one distance they all reach.
fn grown_together(
    k: &Kernel,
    s: &Surface,
    sides: &[BoxSide],
    how: Continuity,
    distance: f64,
) -> Result<Surface> {
    let e = match s.extended_sides(k, sides, how, distance) {
        Err(SolidError::ExtendRefused {
            distance: Some(reach),
            ..
        }) if reach > 0.0 && reach < distance => s.extended_sides(k, sides, how, reach)?,
        other => other?,
    };
    kept_kind(k, s, e)
}

/// The sides of `s` across u and those across v in the order [`Surface::extended_sides`] continues
/// them: a blend's spine before its section, and the sides round an axis before those along the
/// tube. Run on straight along its tube first, a torus is none any more, and its sides round the
/// axis would not turn on.
fn in_order(s: &Surface, across_u: Vec<BoxSide>, across_v: Vec<BoxSide>) -> [Vec<BoxSide>; 2] {
    let base = base_of(s);
    let spine_v = matches!(base.kind(), SurfaceKind::ProceduralBlend(b) if b.definition_map().2);
    if spine_v || round_the_axis(base, BoxSide::VMin) == Some(true) {
        [across_v, across_u]
    } else {
        [across_u, across_v]
    }
}

/// `s` continued past the sides of each of `turns` in turn, each as far as it can ([`as_far`]). The
/// parameters of `s` are kept (its net by each extension, its points by an analytic kind given
/// back, [`Surface::copy_and_add_analytics`]), so a side is the same side after the others grew,
/// and the distance is met at the box of `s`, not where the surface has grown.
fn each_as_far(
    k: &Kernel,
    s: &Surface,
    turns: &[Vec<BoxSide>],
    how: Continuity,
    distance: f64,
) -> Result<Surface> {
    let face = s.natural_uv_domain_with_nurb(k)?;
    let mut on = s.clone();
    for sides in turns {
        let e = as_far(k, &on, Some(face), sides, how, distance)?;
        on = kept_kind(k, s, e)?;
    }
    Ok(on)
}

/// `s` continued past `sides` by `distance` or, where it is refused naming a shorter one, by that;
/// measured at `face` ([`Surface::extended_sides_apart`]).
fn as_far(
    k: &Kernel,
    s: &Surface,
    face: Option<Extent2d>,
    sides: &[BoxSide],
    how: Continuity,
    distance: f64,
) -> Result<ExtendedSides> {
    let by = |d: f64| s.extended_sides_apart(k, face, sides, how, d, NotExact::Shorter);
    match by(distance) {
        // (where a shorter one had to be searched for, the extension by it came back instead)
        Err(SolidError::ExtendRefused {
            distance: Some(reach),
            ..
        }) if reach > 0.0 && reach < distance => by(reach),
        other => other,
    }
}

/// The surface `e` made of `s` ([`grown`]): of its analytic kind where a side was extended.
fn kept_kind(k: &Kernel, s: &Surface, e: ExtendedSides) -> Result<Surface> {
    if e.sides
        .iter()
        .any(|x| matches!(x, SideExtension::Extended(_) | SideExtension::UpToLimit(_)))
    {
        regained(k, s, e.surface)
    } else {
        Ok(e.surface)
    }
}

/// `extended`, `s` continued, with its analytic kind where `s` is of one ([`grown`]).
pub(super) fn regained(k: &Kernel, s: &Surface, extended: Surface) -> Result<Surface> {
    if analytic_source(s) {
        extended.copy_and_add_analytics(k)
    } else {
        Ok(extended)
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

/// How near, in tolerances, a curve is to a surface that holds it ([`holds`]). A body is valid
/// only with its vertices within half the tolerance of their faces; a vertex stands at the end of a
/// curve, and a tenth is left for the points between those measured.
const HELD: f64 = 0.4;

/// Whether surface `s`, not continued any further, holds `curves`, which were made on `on`, `s`
/// continued on past every side: each point measured is within [`HELD`] of `s`, or `on` is no
/// nearer to it (by more than a hundredth of the tolerance), so that no side continued past brings
/// the surface to it (the old stretch of a neighbour, as far off as the body has it). Measured at
/// the ends and at [`SAMPLES`] steps between them, and at each knot and the quarters between
/// knots, as closely as an offset is fitted ([`offset_by_pieces`]). A point without a foot is not
/// held.
fn holds(k: &Kernel, s: &Surface, on: &Surface, curves: &[&Curve], tol: f64) -> Result<bool> {
    let gap = |s: &Surface, dom: &Extent2d, p: Point3| -> Result<f64> {
        let d = s.drop_point::<NoObject>(k, p, dom, &DropPointOptions::default())?;
        Ok(if d.success { d.gap } else { f64::INFINITY })
    };
    let (box_s, box_on) = (
        s.natural_uv_domain_with_nurb(k)?,
        on.natural_uv_domain_with_nurb(k)?,
    );
    for c in curves {
        let ivl = c.natural_interval();
        let steps = (0..=SAMPLES).map(|i| ivl.evaluate(f64::from(i) / f64::from(SAMPLES)));
        let mut at: Vec<f64> = steps.collect();
        let (knots, _) = c.knots(k, Some(&ivl))?;
        for span in knots.windows(2) {
            let [a, z] = span else { continue };
            at.extend([0.0, 0.25, 0.5, 0.75].map(|x| a + x * (z - a)));
        }
        for t in at {
            let p = c.evaluate_point(k, t)?;
            let off = gap(s, &box_s, p)?;
            if off <= HELD * tol {
                continue;
            }
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN is not held
            if !(off.is_finite() && off <= gap(on, &box_on, p)? + 0.01 * tol) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Of the sides `read` of `s`'s box that `trim`, the new edges grown on `probe`, `s` continued as
/// itself past every side, was read to cross ([`sides_crossed`]), those `s` has to be continued past
/// to hold it. Decided before the face is built, from where the edges run.
///
/// A point past one side is read against the sides beside it from the corner of the box, along
/// the surface's directions there. Where the surface bends on past the first side, a point of the
/// second side's own line, continued, reads as out across that one: by `b l^2 / 2`, `l` how far on
/// it is and `b` how the line bends there within the surface's tangent plane, square to itself.
/// So a side is left out where the surface continued past the others already holds the trim
/// ([`holds`]), and stays where that is not shown. One continued without need costs more than its
/// size: a Tangent or Curvature continuation mirrors each row of the net by itself, so past two
/// sides that meet the surface is creased between them, and one continued as itself far past a
/// side can turn back.
fn sides_needed(
    k: &Kernel,
    s: &Surface,
    probe: &Surface,
    read: &[BoxSide],
    trim: &[&Curve],
    distance: f64,
    tol: f64,
) -> Result<Vec<BoxSide>> {
    let mut needed = read.to_vec();
    for side in read {
        // (a side is misread only beside one that is crossed)
        if !needed.iter().any(|other| other.is_u() != side.is_u()) {
            continue;
        }
        let rest: Vec<BoxSide> = needed.iter().filter(|x| *x != side).copied().collect();
        let over = grown(k, s, &rest, Continuity::Natural, GROWTH * distance)?;
        if holds(k, &over, probe, trim, tol)? {
            needed = rest;
        }
    }
    Ok(needed)
}

/// Whether `curves` lie over `s`'s own box ([`sides_crossed`]).
fn within<'a>(
    k: &Kernel,
    s: &Surface,
    curves: impl Iterator<Item = &'a Curve>,
    tol: f64,
) -> Result<bool> {
    let whole = s.natural_uv_domain_with_nurb(k)?;
    Ok(sides_crossed(k, s, &whole, curves, tol)?.is_empty())
}

/// The sides that the grown trim's new `curves` pass on `on`, the face's surface continued past
/// the sides `crossed`: those the first look could not tell ([`sides_crossed`]), to be continued
/// too.
///
/// # Errors
///
/// [`ExtendRefusal::PastContinuation`] for a side already continued, whose continuation is then too
/// short, and for any with [`Neighbours::all_carried`].
fn sides_late<'a>(
    k: &Kernel,
    on: &Surface,
    crossed: &[BoxSide],
    curves: impl Iterator<Item = &'a Curve>,
    asked: &Asked<'_>,
) -> Result<Vec<BoxSide>> {
    let whole = on.natural_uv_domain_with_nurb(k)?;
    let late = sides_crossed(k, on, &whole, curves, asked.tol)?;
    if late
        .iter()
        .any(|side| asked.all_carried || crossed.contains(side))
    {
        return Err(too_long(ExtendRefusal::PastContinuation));
    }
    Ok(late)
}

/// Whether a new curve of the grown outer loop crosses another of its curves, meeting it within the
/// tolerance ([`ends::held`]), anywhere but at an end the two share (the loop's own corners), the
/// two uses of one edge (a seam) apart. `outer`:
/// the loop's curves, each with whether it is new, its neighbours carried ([`Trim::carried`]).
/// (Where a corner is [`settled`] a moved edge can run on tangent into the edge it now meets,
/// where the intersector also finds points beside the corner: [`ends::crosses`] takes those.)
fn crosses_itself(k: &Kernel, outer: &[(NewCurve, bool)], held: bool, tol: f64) -> Result<bool> {
    let ends = |c: &Curve| -> Result<[Point3; 2]> {
        let ivl = c.natural_interval();
        Ok([
            c.evaluate_point(k, ivl.min())?,
            c.evaluate_point(k, ivl.max())?,
        ])
    };
    // within ten of the tolerance, as the face constructor merges the loop's vertices
    let near = |p: Point3, q: Point3| (p - q).length() <= 10.0 * tol;
    for (i, (a, new)) in outer.iter().enumerate() {
        if !new {
            continue;
        }
        let ea = ends(&a.curve)?;
        for (j, (c, also)) in outer.iter().enumerate() {
            // each pair of new curves once; a seam's two uses are one edge
            if j == i || (j < i && *also) || (a.from.is_some() && a.from == c.from) {
                continue;
            }
            let ec = ends(&c.curve)?;
            let shared: Vec<Point3> = ea
                .iter()
                .filter(|p| ec.iter().any(|q| near(**p, *q)))
                .copied()
                .collect();
            let found = match intersect_curves(k, &a.curve, &c.curve, !held) {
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
            if !held {
                let points = found.points.unwrap_or_default();
                if points.iter().any(|p| !shared.iter().any(|q| near(*p, *q))) {
                    return Ok(true);
                }
                continue;
            }
            for (&on_a, &on_c) in found.params1.iter().zip(&found.params2) {
                // where they do meet: the intersector takes two a thousandth apart for meeting
                let met = (a.curve.evaluate_point(k, on_a)?, on_c, on_a);
                let met = ends::held(k, &a.curve, &c.curve, met, tol)?;
                if met.is_some_and(|(p, _, _)| !shared.iter().any(|q| near(p, *q))) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// The geodesic from `from` along `d` on `s` (over `dom`), `reach` long, within a tenth of `tol`
/// ([`from_point`]), the knot lines beside it read as `lines` says: on its own arc length from 0.
fn geodesic(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    from: Point3,
    d: Vec3,
    reach: f64,
    tol: f64,
) -> Result<Curve> {
    let stop = 0.1 * tol;
    let g = Shoot::new(k, s, dom, None, reach, Side::Left, stop)
        .and_then(|shoot| from_point(&shoot.reading(lines), from, d, stop))
        .map_err(overran)?;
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

/// `c` over its parameters from `from` to `to`, either way round.
fn piece(k: &Kernel, c: &Curve, from: f64, to: f64) -> Result<Curve> {
    let mut c = c.copy(k)?;
    let mut ivl = Extent1d::from_raw(from.min(to), from.max(to));
    c.trim(k, &mut ivl, TrimMode::Silent)?;
    Ok(c)
}

/// The surface a chain of offsets is made from.
pub(super) fn base_of(s: &Surface) -> &Surface {
    let mut own = s;
    while let SurfaceKind::OffsetSurface(o) = own.kind() {
        own = o.base_surface();
    }
    own
}

/// The parameter line of a surface that a neighbour of the picked edge runs along ([`line_of`]).
pub(super) struct Line {
    /// All of it on the surface's box.
    pub(super) whole: Curve,
    /// Its parameters at the neighbour's other end and at the corner.
    pub(super) far: f64,
    pub(super) corner: f64,
}

impl Line {
    /// Whether its parameter grows past the corner, the way the neighbour is carried on.
    fn grows(&self) -> bool {
        self.corner > self.far
    }
}

/// How the neighbour before the picked edge, and the one after, is to be carried on, from what the
/// body and the face's own surface say (module docs): `stays` whether an edge keeps its corner
/// whatever it runs along. A neighbour on a parameter line is still taken off it by [`trimmed`]
/// where that line, on the continued surface, makes no corner.
fn ways_of(
    k: &Kernel,
    asked: &Asked<'_>,
    stays: impl Fn(EdgeId) -> Result<bool>,
) -> Result<[Way; 2]> {
    let (own, whole, tol) = (asked.own, asked.whole, asked.tol);
    let picked = asked
        .outer
        .get(asked.at)
        .ok_or_else(|| SolidError::invalid_input(OP, "the picked edge"))?;
    // the kinds whose parameter lines are the surface's own; a blend's and a ball patch's are read
    // off a net, which may only approximate them
    let lined = matches!(
        base_of(own).kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
    );
    let way = |u: Option<&Use>, before: bool| -> Result<Way> {
        let u = u.ok_or_else(|| SolidError::invalid_input(OP, "a neighbouring edge"))?;
        if stays(u.edge)? {
            return Ok(Way::Piece);
        }
        // a straight one's line is its geodesic too
        if !lined || is_straight(&u.curve, tol)? {
            return Ok(Way::Geodesic);
        }
        let (at, carried) = if before {
            (u.end(k)?, u.direction(k, true)?)
        } else {
            (u.start(k)?, -u.direction(k, false)?)
        };
        // the way the picked edge moves at the corner: to the right of its run where the face lies
        // to its left; none where the surface is singular there
        let (uv, _) = foot(k, own, whole, at)?;
        let (su, sv) = tangents(k, own, uv)?;
        let Ok(right) = picked.direction(k, !before)?.cross(su.cross(sv)).unitize() else {
            return Ok(Way::Geodesic);
        };
        let out = if asked.left { right } else { -right };
        if !ends::leaves_outward(k, carried.dot(out)) {
            return Ok(Way::Geodesic);
        }
        let c = ends::Corner {
            at,
            out,
            carried,
            neighbour: u,
            before,
            met: false,
        };
        Ok(lies_along(k, asked.base, asked.base_box, &c, tol)?.map_or(Way::Geodesic, Way::Line))
    };
    let others = asked.outer.len().saturating_sub(1);
    let mut round = asked.outer.iter().cycle().skip(asked.at + 1).take(others);
    let after = way(round.next(), false)?;
    Ok([way(round.last(), true)?, after])
}

/// The parameter held along the line of `s` (over its box `dom`) that the neighbour of corner `c`
/// is proved to run along, within the tolerance, if any ([`runs_along`]). One not proved to is no
/// line's: it keeps its own curve.
pub(super) fn lies_along(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    c: &ends::Corner<'_>,
    tol: f64,
) -> Result<Option<SurfParamType>> {
    let u = c.neighbour;
    // where a point of one curve lies on the other, over a part of it
    let foot = |on: &Curve, over: &Extent1d, p: Point3| -> Result<Option<f64>> {
        let d = on.drop_point(k, over, p, None, tol, None, SolverOperation::Minimize)?;
        Ok((d.success && d.distance <= tol).then_some(d.parameter))
    };
    for held in [SurfParamType::U, SurfParamType::V] {
        let Some(line) = line_of(k, s, dom, dom, c, held, tol)? else {
            continue;
        };
        let between = if c.at_max() {
            [line.far, line.corner]
        } else {
            [line.corner, line.far]
        };
        let part = Extent1d::from_raw(line.far.min(line.corner), line.far.max(line.corner));
        let to_line = |t: f64| foot(&line.whole, &part, u.curve.evaluate_point(k, t)?);
        let to_curve = |t: f64| foot(&u.curve, &u.interval, line.whole.evaluate_point(k, t)?);
        // (a curve without a net, or of too high a degree, is not proved)
        let proved = || {
            let (curve, on) = (ends::spline_of(&u.curve)?, ends::spline_of(&line.whole)?);
            let over = [u.interval.min(), u.interval.max()];
            runs_along(k, curve, over, on, between, [&to_line, &to_curve], tol)
        };
        if native_failure(proved())? == Some(true) {
            return Ok(Some(held));
        }
    }
    Ok(None)
}

/// The line of `s` (over `dom`) along which `held` stays what it is at the middle of corner
/// `c`'s neighbour, if the neighbour's ends lie on it too, within the tolerance, either side of
/// that middle. Beside a side of the box `own` (the face's surface's own, which `s` continues),
/// within the tolerance, it is that side: exactly, not as near as a point is dropped.
pub(super) fn line_of(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    own: &Extent2d,
    c: &ends::Corner<'_>,
    held: SurfParamType,
    tol: f64,
) -> Result<Option<Line>> {
    let u = c.neighbour;
    let middle = u.curve.evaluate_point(k, u.interval.evaluate(0.5))?;
    let (uv, _) = foot(k, s, dom, middle)?;
    let (su, sv) = tangents(k, s, uv)?;
    let (value, speed, sides) = if held == SurfParamType::U {
        (uv.x, su.length(), [own.min().x, own.max().x])
    } else {
        (uv.y, sv.length(), [own.min().y, own.max().y])
    };
    // the ends' feet far off that line, by ten times the tolerance: it runs along none
    let ends = [c.at, c.far(k)?];
    for end in ends {
        let (at, _) = foot(k, s, dom, end)?;
        let at = s.evaluate_point(
            k,
            if held == SurfParamType::U {
                Point2::new(uv.x, at.y)
            } else {
                Point2::new(at.x, uv.y)
            },
        )?;
        if (at - end).length() > 10.0 * tol {
            return Ok(None);
        }
    }
    let beside = sides
        .into_iter()
        .filter(|side| (side - value).abs() * speed <= tol);
    for value in beside.chain([value]) {
        let made = s.create_iso_parametric_curve(k, held, value, 0.1 * tol, None, false)?;
        if made.max_gap_3d > 0.1 * tol {
            continue;
        }
        let whole = made.curve;
        let span = whole.natural_interval();
        // its parameters at a point of the neighbour: at both ends where it closes there
        let seam = whole.evaluate_point(k, span.min())?;
        let closed = (whole.evaluate_point(k, span.max())? - seam).length() <= tol;
        let at = |p: Point3| -> Result<Vec<f64>> {
            let least = SolverOperation::Minimize;
            let d = whole.drop_point(k, &span, p, None, tol, None, least)?;
            Ok(if !(d.success && d.distance <= tol) {
                Vec::new()
            } else if closed && (p - seam).length() <= tol {
                vec![span.min(), span.max()]
            } else {
                vec![d.parameter]
            })
        };
        let (fars, corners) = (at(c.far(k)?)?, at(c.at)?);
        for m in at(middle)? {
            for &far in &fars {
                for &corner in &corners {
                    if (far < m && m < corner) || (corner < m && m < far) {
                        return Ok(Some(Line { whole, far, corner }));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Steps a parameter line is measured in to find how far it is followed ([`Carry::along`]).
const LINE_STEPS: u32 = 64;

/// The curve a neighbour is carried on along.
struct Carry {
    curve: Curve,
    /// Its parameter at the corner.
    from: f64,
    /// How far along it a parameter 1 more is, near the corner: negative where the neighbour
    /// is carried on towards lesser parameters.
    rate: f64,
    /// Whether it is a parameter line, not a geodesic.
    line: bool,
}

impl Carry {
    /// The geodesic `curve`, on its own length from the corner.
    fn geodesic(curve: Curve) -> Self {
        Self {
            from: curve.natural_interval().min(),
            curve,
            rate: 1.0,
            line: false,
        }
    }

    /// `line` past its corner, about `reach` long (its chords added up) or to its end; `None` where it ends at the corner.
    fn along(k: &Kernel, line: &Line, reach: f64, tol: f64) -> Result<Option<Self>> {
        let span = line.whole.natural_interval();
        let grows = line.grows();
        let end = if grows { span.max() } else { span.min() };
        let mut last = line.whole.evaluate_point(k, line.corner)?;
        let (mut stop, mut run) = (line.corner, 0.0);
        for i in 1..=LINE_STEPS {
            let from = stop;
            stop = line.corner + (end - line.corner) * (f64::from(i) / f64::from(LINE_STEPS));
            let p = line.whole.evaluate_point(k, stop)?;
            let step = (p - last).length();
            if run + step >= reach {
                // that part of the step: a line's speed changes little over one
                stop = from + (stop - from) * ((reach - run) / step);
                run = reach;
                break;
            }
            run += step;
            last = p;
        }
        if run <= tol {
            return Ok(None);
        }
        let speed = line
            .whole
            .evaluate(k, line.corner, 1, !grows, true)?
            .get(1)
            .map_or(0.0, |d| d.length());
        Ok(Some(Self {
            curve: piece(k, &line.whole, line.corner, stop)?,
            from: line.corner,
            rate: if grows { speed } else { -speed },
            line: true,
        }))
    }

    /// About how far along it from the corner parameter `t` is.
    fn run(&self, t: f64) -> f64 {
        (t - self.from) * self.rate
    }

    /// From the corner to parameter `t`.
    fn up_to(&self, k: &Kernel, t: f64) -> Result<Along> {
        Ok(Along {
            curve: piece(k, &self.curve, self.from, t)?,
            away: self.rate > 0.0,
        })
    }
}

/// One end of the grown trim: where the neighbour meets the moved edge (its parameter on the
/// moved edge there, `None` where it meets the moved edge's own carried end), what becomes of the
/// neighbour, the piece it is carried on or joined to the moved edge by (none where it is cut
/// back), the piece the moved edge is carried on by (run from its end), if any, and the neighbour
/// and its piece as one curve where they are a parameter line's.
struct Corner {
    point: Point3,
    t: Option<f64>,
    side: ends::Side,
    along: Option<Along>,
    added: Option<Curve>,
    whole: Option<Along>,
}

impl Corner {
    /// The neighbour carried on along `along` to `point`, at `t` of the moved edge.
    fn carried(point: Point3, t: Option<f64>, along: Along, added: Option<Curve>) -> Self {
        Self {
            point,
            t,
            side: ends::Side::Carried,
            along: Some(along),
            added,
            whole: None,
        }
    }
}

/// The two ends of the moved edge, at the loop's start and end of it.
struct Ends {
    start: Corner,
    end: Corner,
    /// How the neighbour before the picked edge, and the one after, is carried on to them.
    ways: [Way; 2],
    /// Whether they stand in the loop's order along the moved edge.
    ordered: bool,
}

impl Ends {
    /// Whether both neighbours are carried on to them ([`Trim::carried`]).
    fn carried(&self) -> bool {
        [&self.start, &self.end]
            .iter()
            .all(|end| matches!(end.side, ends::Side::Carried))
    }
}

/// How much farther along a neighbour's line one meeting must lie than another to be a later one:
/// ten times the distance at which the intersector takes two curves for meeting, as where they do
/// and where they come that near lie some way apart along them.
const NEAR_MISS: f64 = 1e-2;

/// Where `carry` first meets `target` past the tolerance from its corner `from`, held to both
/// curves ([`ends::held`]), and where the intersector alone has them meet first, which can be beside
/// `target`'s end: each the point, its parameter on `target` and on `carry`.
#[allow(clippy::type_complexity)]
fn meeting(
    k: &Kernel,
    carry: &Carry,
    target: &Curve,
    from: Point3,
    tol: f64,
) -> Result<[Option<(Point3, f64, f64)>; 2]> {
    let mut first = [None, None];
    let sooner = |best: &mut Option<(Point3, f64, f64)>, met: (Point3, f64, f64)| {
        if best.is_none_or(|b| carry.run(met.2) < carry.run(b.2)) {
            *best = Some(met);
        }
    };
    let [on_both, near] = &mut first;
    for met in crossings(k, &carry.curve, target, from, tol)? {
        sooner(near, met);
        if let Some(met) = ends::held(k, &carry.curve, target, met, tol)? {
            if (met.0 - from).length() > tol {
                sooner(on_both, met);
            }
        }
    }
    Ok(first)
}

/// The moved edge's continuation past its end, `found` its geodesic there: none for a parameter line
/// (`line`) to meet where it runs off the surface. Any other failure says nothing of where the
/// surface ends, and is passed on, but for a neighbour carried along its geodesic that passes
/// `beside` the moved edge as near as the intersector has it: that is its corner without a
/// continuation.
fn continuation(found: Result<Curve>, line: bool, beside: bool) -> Result<Option<Curve>> {
    match found {
        found if beside && !line => native_failure(found),
        Err(SolidError::ExtendRefused {
            refusal: ExtendRefusal::LeavesSurface,
            ..
        }) if line => Ok(None),
        found => found.map(Some),
    }
}

/// The corner where the neighbour ending at `from`, carried on along `carry`, first meets the
/// moved edge carried on past its end `tip` along its geodesic there (`reach` long). One corner,
/// found where the geometry puts it: the moved edge's end itself where it
/// lies on the neighbour's line (within the tolerance: the line touches the moved edge's end,
/// which the intersector need not report as a crossing); else where the line crosses the moved
/// edge; else where it crosses the moved edge's continuation, which leaves its end away from it,
/// the moved edge then carried on to the corner; `None` where it meets neither. A parameter line
/// makes a corner only where it meets one of them within the tolerance: a moved edge whose
/// geodesic runs off the surface at its end has no continuation for it to meet, and one that does
/// not settle there is refused ([`continuation`]). On a plane the geodesics are the straight lines [`super::extend_trim`] carries along;
/// on a cylinder or cone its rulings and helices.
#[allow(clippy::too_many_arguments)]
fn corner(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    from: Point3,
    carry: &Carry,
    tip: Tip<'_>,
    reach: f64,
    as_read: bool,
    tol: f64,
) -> Result<Option<Corner>> {
    let line = &carry.curve;
    // where the neighbour's line meets a curve: each place held to both, or as the intersector
    // reads them, the first along the line
    let meeting = |target: &Curve| -> Result<[Option<(Point3, f64, f64)>; 2]> {
        if as_read {
            Ok([first_crossing(k, line, target, from, tol)?, None])
        } else {
            meeting(k, carry, target, from, tol)
        }
    };
    let dropped = line.drop_point(
        k,
        &line.natural_interval(),
        tip.end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    // (every corner stands on the neighbour's line, and the moved edge is brought to it)
    let at_end = |along: f64| -> Result<Option<Corner>> {
        let p = if as_read {
            tip.end
        } else {
            line.evaluate_point(k, along)?
        };
        let along = carry.up_to(k, along)?;
        Ok(Some(Corner::carried(p, Some(tip.t), along, None)))
    };
    if dropped.success && dropped.distance <= tol && carry.run(dropped.parameter) > tol {
        return at_end(dropped.parameter);
    }
    let [met, beside] = meeting(tip.moved)?;
    // one passed nearer, just beside the moved edge's end, is the corner on its continuation
    let nearer = |(_, _, b): (Point3, f64, f64), m: f64| carry.run(m) - carry.run(b) > NEAR_MISS;
    if let Some((p, t, along)) = met.filter(|m| !beside.is_some_and(|b| nearer(b, m.2))) {
        let along = carry.up_to(k, along)?;
        return Ok(Some(Corner::carried(p, Some(t), along, None)));
    }
    let on = match tip.away {
        Some(away) => {
            let found = geodesic(k, s, dom, lines, tip.end, away, reach, tol);
            continuation(found, carry.line, beside.is_some())?
        }
        None => None,
    };
    let met = match &on {
        Some(on) => {
            let [met, _] = meeting(on)?;
            met.map(|met| (on, met))
        }
        None => None,
    };
    match (met, beside) {
        // the neighbour meets the moved edge at its end (within the tolerance): the corner is
        // the end
        (Some((_, (p, t_on, along))), _) if (p - tip.end).length() <= tol || t_on <= tol => {
            at_end(along)
        }
        (Some((on, (p, t_on, along))), _) => {
            let along = carry.up_to(k, along)?;
            let added = piece(k, on, on.natural_interval().min(), t_on)?;
            Ok(Some(Corner::carried(p, None, along, Some(added))))
        }
        // as near as the intersector has them, for the face's check to say
        (None, Some((p, t, along))) if !carry.line => {
            let along = carry.up_to(k, along)?;
            Ok(Some(Corner::carried(p, Some(t), along, None)))
        }
        (None, _) => Ok(None),
    }
}

/// The B-spline that curve `c` is, the way it runs; `None` for a kind that is none.
pub(super) fn as_spline(k: &Kernel, c: &Curve, tol: f64) -> Result<Option<BSplineCurve>> {
    let Some(b) = bspline_with_nurb(k, c)? else {
        return Ok(None);
    };
    let (own, ivl) = (b.natural_interval(), c.natural_interval());
    let same = |t: f64, at: f64| -> Result<bool> {
        Ok((b.evaluate_point(t)? - c.evaluate_point(k, at)?).length() <= tol)
    };
    Ok((same(own.min(), ivl.min())? && same(own.max(), ivl.max())?).then_some(b))
}

/// How often [`continuing`] halves the length over which two joined pieces are made to run on into
/// each other. Each is a cubic spline through stations `h` apart, within `w` of its curve half way
/// between them, `w` a tenth of the tolerance. Where the curve's fourth derivative is `d`, the
/// spline that ends with two spans as one cubic (as the fit does) is `0.02585 d h^4` off in the
/// middle of its last span and `0.1796 d h^3` off in its slope at the end (computed for `x^4 / 24`,
/// the same from 17 stations up): it turns off the curve by up to `6.95 w / h`. The control point
/// beside the joint is `2 h / 3` from it, so there that is `4.63 w` or 0.463 of the tolerance for
/// the piece itself, and `h / h'` times that for the one it joins, whose stations are `h'` apart:
/// together over half the tolerance for two good fits. Halved three times they are within it where
/// `h` is up to 7.6 times `h'`. A corner is still told: one that turns by more than 4 tolerances
/// over the control point's distance.
const JOINT_HALVINGS: u32 = 3;

/// The least distance of a control point from its joint that [`continuing`] halves to, in square
/// roots of the tolerance. Moved by up to half the tolerance at `x` roots of it from the joint, the
/// point adds up to `1 / (2 x^2)` to the edge's curvature there: at ten a radius of 200 at least,
/// so an edge joined can still be offset.
const LEAST_HANDLE: f64 = 10.0;

/// Control point `i` of `c`, of the weights `weights`, moved to `point`.
fn put(c: &mut BSplineCurve, weights: &[f64], i: usize, point: Point3) -> Result<()> {
    match weights.get(i) {
        Some(&w) => c.set_control_point(ControlPointForm::EuclideanRational, i, point, w),
        None => c.set_control_point(ControlPointForm::NonRational, i, point, 1.0),
    }
}

/// `add`, whose start continues `base` past its end (`at_end`) or whose end runs into its start,
/// made to leave it at the same point, along the same tangent and at the same speed, so that the
/// two joined turn nowhere: `add` is a fit, near in its points but less so in its direction, and
/// an edge that turns by a hair is refused when it is offset ([`offset_by_pieces`]). A turn that
/// would move `add` by more than half the tolerance is made nearer the joint, where it moves it
/// less ([`JOINT_HALVINGS`]); `None` where it still would.
fn continuing(
    base: &BSplineCurve,
    mut add: BSplineCurve,
    at_end: bool,
    tol: f64,
) -> Result<Option<BSplineCurve>> {
    // a straight piece has no control point of its own beside the joint
    if add.degree()? < 2 {
        add.degree_elevate(2)?;
    }
    let (on, own) = (base.natural_interval(), add.natural_interval());
    let (b, a) = if at_end {
        (
            base.evaluate(on.max(), 1, true, true)?,
            add.evaluate(own.min(), 1, false, true)?,
        )
    } else {
        (
            base.evaluate(on.min(), 1, false, true)?,
            add.evaluate(own.max(), 1, true, true)?,
        )
    };
    let (Some(&p), Some(&run), Some(slow)) = (b.first(), b.get(1), a.get(1)) else {
        return Ok(None);
    };
    let Ok(way) = run.unitize() else {
        return Ok(None);
    };
    let ratio = slow.length() / run.length();
    if !(ratio.is_finite() && ratio > 0.0) {
        return Ok(None);
    }
    add.edit_parameterization(&Extent1d::from_raw(0.0, ratio * own.length()))?;
    for halving in 0..=JOINT_HALVINGS {
        let (points, weights) = add.control_polygon()?;
        let last = points.len().saturating_sub(1);
        let (end, next) = if at_end {
            (0, 1)
        } else {
            (last, last.saturating_sub(1))
        };
        let (Some(&was), Some(&beside), true) = (points.get(end), points.get(next), last > 1)
        else {
            return Ok(None);
        };
        let handle = (beside - was).length();
        let to = if at_end {
            p + way * handle
        } else {
            p - way * handle
        };
        if (p - was).length() > 0.5 * tol {
            return Ok(None);
        }
        if (to - beside).length() <= 0.5 * tol {
            put(&mut add, &weights, end, p)?;
            put(&mut add, &weights, next, to)?;
            return Ok(Some(add));
        }
        if halving < JOINT_HALVINGS && 0.5 * handle >= LEAST_HANDLE * tol.sqrt() {
            // a knot half way along the span at the joint puts the control point beside it half
            // as far away, the curve the same
            let (knots, _) = add.knots(None)?;
            let span = if at_end {
                knots.first().zip(knots.get(1))
            } else {
                knots.last().zip(knots.iter().nth_back(1))
            };
            let Some((&joint, &other)) = span else {
                return Ok(None);
            };
            add.insert_knots(&[joint + 0.5 * (other - joint)])?;
        }
    }
    Ok(None)
}

/// `curve`, its last point (`at_max`) or its first brought to `to`, the corner it was found to
/// meet another curve at. The two are found to meet within the tolerance, but a body is valid only
/// with each edge's end within half of it from its vertex, and the vertex stands at the end of the
/// one or the other. Left as it is within a tenth of the tolerance, as near as the curves are to
/// what they are fitted to (nearer than the check asks: a corner kept through several extensions
/// is brought from where the last one left it). Two meetings each within the tolerance can put the
/// two ends twice that apart; past it the curve is left, for the face's check to say.
fn brought(k: &Kernel, curve: Curve, at_max: bool, to: Point3, tol: f64) -> Result<Curve> {
    let ivl = curve.natural_interval();
    let end = curve.evaluate_point(k, if at_max { ivl.max() } else { ivl.min() })?;
    let gap = (end - to).length();
    if gap <= 0.1 * tol || gap > 2.0 * tol {
        return Ok(curve);
    }
    let Some(mut spline) = as_spline(k, &curve, tol)? else {
        return Ok(curve);
    };
    let (points, weights) = spline.control_polygon()?;
    let i = if at_max {
        points.len().saturating_sub(1)
    } else {
        0
    };
    put(&mut spline, &weights, i, to)?;
    Ok(Curve::from(spline))
}

/// `parts`, curves of a loop that run on into each other, as one edge: the one that part `base`
/// is, its curve as it was with the others added at its ends. `None` where they do not make one
/// curve that turns nowhere: they then stay edges of their own.
fn one_edge(
    k: &Kernel,
    parts: &[(NewCurve, bool)],
    base: usize,
    tol: f64,
) -> Result<Option<NewCurve>> {
    let Some((held, _)) = parts.get(base) else {
        return Ok(None);
    };
    let Some(mut joined) = as_spline(k, &held.curve, tol)? else {
        return Ok(None);
    };
    let same = held.orientation == OrientType::Same;
    // from the base out, first the way the loop runs, then back
    let after = parts.iter().skip(base + 1).map(|p| (p, true));
    let before = parts.iter().take(base).rev().map(|p| (p, false));
    for ((part, _), later) in after.chain(before) {
        let Some(mut add) = as_spline(k, &part.curve, tol)? else {
            return Ok(None);
        };
        if part.orientation != held.orientation {
            let whole = add.natural_interval();
            add.reverse_parameterization(&whole)?;
        }
        let at_end = later == same;
        let Some(add) = continuing(&joined, add, at_end, tol)? else {
            return Ok(None);
        };
        let mut segments = if at_end { [joined, add] } else { [add, joined] };
        joined = BSplineCurve::create_by_joining(&mut segments, None)?;
    }
    Ok(Some(NewCurve {
        from: held.from,
        curve: Curve::from(joined),
        orientation: held.orientation,
    }))
}

/// The moved edge at one of its ends: the curve, the end, its parameter there, and the unit
/// direction running on past it; none where the curve itself runs on, as far as its surface does.
#[derive(Clone, Copy)]
struct Tip<'a> {
    moved: &'a Curve,
    end: Point3,
    t: f64,
    away: Option<Vec3>,
}

/// Where the moved edge ends at corner `c` when the two neighbours, carried on, do not both meet
/// it in the loop's order: by how the neighbour runs there ([`ends::runs`], the rule of
/// [`super::ends`], its straight lines the surface's geodesics). `met` is where the neighbour,
/// carried on, meets the moved edge ([`corner`]), if it does; `bend` the picked edge's own
/// curvature outward at the corner; `stays` whether the neighbour keeps its corner
/// ([`Way::Piece`]): one the moved edge would cut back is refused.
#[allow(clippy::too_many_arguments)]
fn settled(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    c: &ends::Corner<'_>,
    tip: Tip<'_>,
    met: Option<Corner>,
    bend: f64,
    stays: bool,
    distance: f64,
    tol: f64,
) -> Result<Corner> {
    let straight = is_straight(&c.neighbour.curve, tol)?;
    let runs = ends::runs(k, c.carried.dot(c.out), c.met, || {
        Ok(!straight && strays(k, s, dom, c, bend.max(0.0), tol)? == Some(true))
    })?;
    match runs {
        Runs::Outward => met.ok_or_else(never),
        // it runs straight on from the edge: no rounded corner, but the rest of the side (what an
        // earlier extension carried it on by), which would be left behind
        Runs::Along if straight || strays(k, s, dom, c, 0.0, tol)?.is_none() => Err(never()),
        // square to the edge from the corner to the moved edge's own end
        Runs::Along => Ok(Corner {
            point: tip.end,
            t: Some(tip.t),
            side: ends::Side::Square,
            along: Some(Along {
                curve: geodesic(k, s, dom, lines, c.at, c.out, distance, tol)?,
                away: true,
            }),
            added: None,
            whole: None,
        }),
        Runs::Into if stays => Err(unsupported(
            "a neighbouring edge another face has the corner of, which the moved edge cuts back",
        )),
        Runs::Into => on_neighbour(k, s, dom, lines, c, tip, distance, tol),
    }
}

/// The corner where a neighbour carried on along all of `carry`, a curve run from its corner, ends on
/// `moved`, the moved edge's whole line; `None` where it does not end within the tolerance of it.
fn ending_on(k: &Kernel, carry: &Carry, moved: &Curve, tol: f64) -> Result<Option<Corner>> {
    let end = carry.curve.natural_interval().max();
    if carry.run(end) <= tol {
        return Ok(None);
    }
    let p = carry.curve.evaluate_point(k, end)?;
    let over = moved.natural_interval();
    let on = moved.drop_point(k, &over, p, None, tol, None, SolverOperation::Minimize)?;
    if !(on.success && on.distance <= tol) {
        return Ok(None);
    }
    let along = carry.up_to(k, end)?;
    Ok(Some(Corner::carried(p, Some(on.parameter), along, None)))
}

/// The refusal of a neighbour that, carried on, never meets the moved edge.
fn never() -> SolidError {
    unsupported("a neighbouring edge carried along its tangent never meets the moved edge")
}

/// Steps a neighbour's curvature is read at between two of its knots ([`steps_of`]).
const READ_STEPS: u32 = 32;

/// The parameters the neighbour of corner `c` is read at, from the corner on: [`READ_STEPS`]
/// steps between two knots of its curve.
fn steps_of(k: &Kernel, c: &ends::Corner<'_>) -> Result<Vec<f64>> {
    let u = c.neighbour;
    let (a, z) = (u.interval.min(), u.interval.max());
    let (knots, _) = u.curve.knots(k, None)?;
    let mut stops = vec![a];
    stops.extend(knots.into_iter().filter(|t| *t > a && *t < z));
    stops.push(z);
    if c.at_max() {
        stops.reverse();
    }
    let mut steps = vec![c.parameter()];
    for span in stops.windows(2) {
        let &[from, to] = span else { continue };
        for i in 1..=READ_STEPS {
            steps.push(from + (to - from) * (f64::from(i) / f64::from(READ_STEPS)));
        }
    }
    Ok(steps)
}

/// The curvature of `c` at `t` towards `out`, a unit direction square to it there: positive
/// where the curve bends that way.
fn curvature(k: &Kernel, c: &Curve, t: f64, from_left: bool, out: Vec3) -> Result<f64> {
    let d = c.evaluate(k, t, 2, from_left, true)?;
    let (Some(d1), Some(d2)) = (d.get(1), d.get(2)) else {
        return Err(SolidError::invalid_input(
            OP,
            "a curve without two derivatives",
        ));
    };
    Ok(d2.dot(out) / d1.length_squared())
}

/// The side the neighbour of corner `c`, which runs along the picked edge there, strays to across
/// the surface from a curve that leaves the corner with it, bending outward by the geodesic
/// curvature `past` (0: the geodesic along the edge's tangent): outward (`true`) or inward,
/// whichever it is the first time, or `None` where it runs along that curve to its other end. How
/// far it strays, `h`, is its geodesic curvature less `past` integrated twice along it
/// (`h'' = kg - K h`, the surface's own curvature `K` moving it by less than the tolerance's share
/// while `h` is that small), and counts past the tolerance and the kernel's angle tolerance: the
/// edges are often fits, whose curvature is only near. Read at [`steps_of`]'s steps.
///
/// It curves outward where it strays outward from both the edge's tangent geodesic and the edge
/// continued at its own curvature `bend` there: from the one of them farther out,
/// `past = max(bend, 0)`.
fn strays(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    c: &ends::Corner<'_>,
    past: f64,
    tol: f64,
) -> Result<Option<bool>> {
    let curve = &c.neighbour.curve;
    // the unit direction across the neighbour in the surface at `t`, one way all along it
    let across = |t: f64, from_left: bool| -> Result<(Vec3, f64)> {
        let d = curve.evaluate(k, t, 1, from_left, true)?;
        let (Some(&p), Some(&run)) = (d.first(), d.get(1)) else {
            return Err(SolidError::invalid_input(OP, "a curve without a tangent"));
        };
        let across = normal_at(k, s, dom, p)?
            .cross(run)
            .unitize()
            .map_err(|_| unsupported("a neighbouring edge with no tangent along the surface"))?;
        Ok((across, run.length()))
    };
    let flat = det::sin(k.tolerances.ang_tol_rad());
    let sign = if across(c.parameter(), c.at_max())?.0.dot(c.out) < 0.0 {
        -1.0
    } else {
        1.0
    };
    let (mut height, mut slope, mut run) = (0.0_f64, 0.0_f64, 0.0_f64);
    for step in steps_of(k, c)?.windows(2) {
        let &[from, to] = step else { continue };
        // each end read from inside the step
        let read = |t: f64, other: f64| -> Result<(f64, f64)> {
            let from_left = t > other;
            let (across, speed) = across(t, from_left)?;
            let kg = curvature(k, curve, t, from_left, across * sign)?;
            Ok((kg - past, speed))
        };
        let ((k0, v0), (k1, v1)) = (read(from, to)?, read(to, from)?);
        // the curvature taken to change evenly along the step
        let length = 0.5 * (v0 + v1) * (to - from).abs();
        height += length * (slope + length * (2.0 * k0 + k1) / 6.0);
        slope += 0.5 * length * (k0 + k1);
        run += length;
        if height.abs() > tol.max(flat * run) {
            return Ok(Some(height > 0.0));
        }
    }
    Ok(None)
}

/// The moved edge ending on the neighbour of corner `c`, which heads outward itself: where the
/// neighbour, followed from the corner, first meets the moved edge or its continuation past its
/// end `tip`; the neighbour cut back to there, or left out where that is its other end. Refused as
/// too long where they do not meet: the moved edge has passed the neighbour's other end. The
/// continuation is followed as far as a neighbour leaving the edge at the angle this one does
/// needs, at most past the neighbour's length.
fn on_neighbour(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    c: &ends::Corner<'_>,
    tip: Tip<'_>,
    distance: f64,
    tol: f64,
) -> Result<Corner> {
    let u = c.neighbour;
    let far = c.far(k)?;
    let lean = c.carried.dot(c.out).abs();
    let reach = REACH * (distance / lean).min(distance + (far - c.at).length());
    // each meeting: the point, its parameter on the neighbour, on the moved edge (none on the
    // continuation) and on the continuation
    let mut met: Vec<(Point3, f64, Option<f64>, f64)> = Vec::new();
    let dropped = u.curve.drop_point(
        k,
        &u.interval,
        tip.end,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    )?;
    let at_end = dropped.success && dropped.distance <= tol;
    if at_end {
        met.push((tip.end, dropped.parameter, Some(tip.t), 0.0));
    }
    // the continuation, if the surface goes on past the moved edge's end; one the integration
    // does not settle is a failure to say, not a surface that ends, unless the neighbour runs
    // through the end itself. A moved edge that runs on itself has its continuation in its own
    // curve, as far as the surface goes: its meetings are those on that curve below
    let on = match tip.away {
        Some(away) => match geodesic(k, s, dom, lines, tip.end, away, reach, tol) {
            Err(e @ SolidError::NotConverged { .. }) if !at_end => return Err(e),
            found => native_failure(found)?,
        },
        None => None,
    };
    for (p, t, on_neighbour) in crossings(k, &u.curve, tip.moved, c.at, tol)? {
        met.push((p, on_neighbour, Some(t), 0.0));
    }
    if let Some(on) = &on {
        for (p, t, on_neighbour) in crossings(k, &u.curve, on, c.at, tol)? {
            if t > tol {
                met.push((p, on_neighbour, None, t));
            }
        }
    }
    if met.is_empty() {
        return Err(too_long(ExtendRefusal::CrossesOutline));
    }
    // the intersector meets curves up to a thousandth apart (a neighbour passing just beyond the
    // moved edge's end): a meeting is one within the tolerance of both
    let mut on_both = Vec::new();
    for (p, on_neighbour, t, past) in met {
        let there = match (t, &on) {
            (Some(t), _) => tip.moved.evaluate_point(k, t)?,
            (None, Some(on)) => on.evaluate_point(k, past)?,
            (None, None) => continue,
        };
        let here = u.curve.evaluate_point(k, on_neighbour)?;
        if (there - p).length() <= tol && (here - p).length() <= tol {
            on_both.push((here, on_neighbour, t, past));
        }
    }
    let corner = c.parameter();
    let first = on_both
        .iter()
        .min_by(|a, b| (a.1 - corner).abs().total_cmp(&(b.1 - corner).abs()))
        .map(|m| m.0);
    // a continuation that winds round the surface meets the neighbour there on every turn: the
    // first of them
    let first = first.and_then(|p| {
        on_both
            .into_iter()
            .filter(|m| (m.0 - p).length() <= tol)
            .min_by(|a, b| a.3.total_cmp(&b.3))
    });
    let Some((p, on_neighbour, t, past)) = first else {
        return Err(SolidError::NotConverged {
            operation: OP,
            iterations: 0,
        });
    };
    let (point, side) = if (p - far).length() <= tol {
        (far, ends::Side::Gone)
    } else {
        (p, ends::Side::Cut(on_neighbour))
    };
    // met at the moved edge's own end (within the tolerance), it is not carried on
    let (t, added) = match (t, &on) {
        (None, Some(on)) if (p - tip.end).length() > tol => {
            let from = on.natural_interval().min();
            (None, Some(piece(k, on, from, past)?))
        }
        (None, _) => (Some(tip.t), None),
        (t, _) => (t, None),
    };
    Ok(Corner {
        point,
        t,
        side,
        along: None,
        added,
        whole: None,
    })
}

/// `curve` over `ivl` offset `distance` along `s` (over `dom`) to `side` ([`offset_by`], the
/// surface's knot lines beside the curve read as `lines` says),
/// within a tenth of `tol` (measured at each span's middle and quarter points against the
/// geodesics shot there, [`offset_between`]: not proved), and each piece whose distance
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
#[allow(clippy::too_many_arguments)]
fn offset_by_pieces(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    curve: &Curve,
    ivl: &Extent1d,
    distance: f64,
    side: Side,
    step: Option<(f64, f64)>,
    tol: f64,
) -> Result<Curve> {
    let mut breaks = vec![ivl.min()];
    // the knots of the curve's own form (a conic's are its rational quarters'); one that cannot
    // be read is a failure, not a curve without joints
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
    let mut pieces: Vec<BSplineCurve> = Vec::new();
    for w in breaks.windows(2) {
        let [a, z] = w else { continue };
        // the piece on its own (its ends the curve's ends: at a knot where the curve turns,
        // each piece's tangent there is its own side's)
        let mut part = curve.copy(k)?;
        let mut span = Extent1d::from_raw(*a, *z);
        part.trim(k, &mut span, TrimMode::Silent)?;
        let shoot = Shoot::new(k, s, dom, Some(&part), distance, side, 0.1 * tol)
            .map_err(overran)?
            .reading(lines)
            .stepping(step);
        let off = offset_by(&shoot, &span, 0.1 * tol).map_err(overran)?;
        // read at the spans' quarter points too, not only their middles
        let between = offset_between(&shoot, &span, &off).map_err(overran)?;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(off.worst.max(between) <= 0.1 * tol) {
            // the offset is not within a tenth of the tolerance
            return Err(SolidError::NotConverged {
                operation: OP,
                iterations: u32::try_from(off.stations).unwrap_or(u32::MAX),
            });
        }
        let CurveKind::BSpline(piece) = off.curve.kind() else {
            return Err(unsupported("a geodesic offset that is not a B-spline"));
        };
        // the face is built again from this curve: proved within the tolerance of the surface
        // all along, not only where it was measured (a bump of the surface between the
        // stations and the points read leaves an interpolant through them off it there);
        // where the gap cannot be enclosed, taken on the measured gaps as before
        if moved_edge_gap(k, s, dom, piece, tol)?.is_some_and(|g| g > tol) {
            return Err(unsupported(
                "a moved edge proved farther than the body's tolerance from the surface",
            ));
        }
        pieces.push(piece.clone());
    }
    // consecutive pieces meet: each is within a tenth of the tolerance of the geodesics' ends,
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

/// The picked edge moved ([`moved_edge`]).
struct MovedEdge {
    curve: Curve,
    /// Its parameters above the picked edge's start and end, as the loop runs, its points there, and
    /// its unit directions on past them: none where the curve itself runs on.
    ends: [f64; 2],
    at: [Point3; 2],
    away: [Option<Vec3>; 2],
    /// The parameter held along it, where it is a line of the surface.
    held: Option<SurfParamType>,
}

/// The edge `picked` of `asked` moved as [`Asked::moves`] says on surface `on` (over `dom`), to `side`
/// of its curve about `on`'s normal: running the way that curve does.
fn moved_edge(
    k: &Kernel,
    on: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    asked: &Asked<'_>,
    picked: &Use,
    side: Side,
) -> Result<MovedEdge> {
    let (distance, tol) = (asked.distance, asked.tol);
    let step = match &asked.moves {
        Moves::AllAlong => None,
        Moves::ByOneStep => Some(middle::step_at_middle(
            k, on, dom, picked, side, distance, tol,
        )?),
        Moves::ToSide(to) => {
            let line = middle::moved_line(k, on, dom, to, asked.base_box, picked.same, tol)?;
            return Ok(MovedEdge {
                ends: [line.start, line.end],
                at: [
                    line.curve.evaluate_point(k, line.start)?,
                    line.curve.evaluate_point(k, line.end)?,
                ],
                away: [None, None],
                held: Some(line.held),
                curve: line.curve,
            });
        }
    };
    let (ivl, of) = (picked.interval, &picked.curve);
    let curve = offset_by_pieces(k, on, dom, lines, of, &ivl, distance, side, step, tol)?;
    let (start, end, sense) = if picked.same {
        (ivl.min(), ivl.max(), 1.0)
    } else {
        (ivl.max(), ivl.min(), -1.0)
    };
    // its ends and its directions there, as the geodesics reach them (not through the offset's fit)
    let shoot = Shoot::new(k, on, dom, Some(of), distance, side, 0.1 * tol)
        .map_err(overran)?
        .reading(lines)
        .stepping(step);
    let (m0, d0) = shoot.end_at(start).map_err(overran)?;
    let (m1, d1) = shoot.end_at(end).map_err(overran)?;
    Ok(MovedEdge {
        curve,
        ends: [start, end],
        at: [m0, m1],
        away: [Some(d0 * -sense), Some(d1 * sense)],
        held: None,
    })
}

/// The outer loop of `asked` grown on surface `on` past its picked edge (module docs), its
/// neighbours carried on as `ways` says ([`ways_of`]): its curves in loop order and the new ones
/// among them.
///
/// A neighbour follows its parameter line only where that makes a corner. Of each line by itself:
/// it meets the moved edge or its continuation ([`met_on_line`]), over `bound` (the surface the face
/// is built on, where `on` runs on past it) and across none of the face's old sides. Of the two
/// corners together, whichever neighbour is on a line: they stand in the loop's order, and the
/// whole outline lies over `bound` and crosses itself nowhere; where not, neither follows its line,
/// as no one of them is to blame. All of this is where curves meet, read before any face is built,
/// and an error on the way is passed on, never taken for an answer; [`Trim::ways`] says how each
/// was carried on.
///
/// # Errors
///
/// The corners out of the loop's order, and those of [`extend_trim_on_surface`].
fn trimmed(
    k: &Kernel,
    on: &Surface,
    bound: Option<&Surface>,
    asked: &Asked<'_>,
    ways: [Way; 2],
) -> Result<Trim> {
    let &Asked {
        own,
        whole,
        base_box,
        outer,
        at,
        distance,
        left,
        all_carried,
        geodesics_only: as_read,
        tol,
        ..
    } = asked;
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
    // A trim that does not settle is refused, so its geodesics take a start a rounding off a knot
    // line as on it. A caller with another extension to fall back on keeps the reading it had:
    // which of a sheet's sides it grows by the trim decides which can be extended after them.
    let all_carried = all_carried || as_read;
    let lines = if all_carried {
        KnotLines::PassedBy
    } else {
        KnotLines::Met
    };
    let ivl = picked.interval;
    let MovedEdge {
        curve: moved,
        ends: [t_start, t_end],
        at: [m0, m1],
        away: [away0, away1],
        held,
    } = moved_edge(k, on, &dom, lines, asked, &picked, side)?;
    let sense = if picked.same { 1.0 } else { -1.0 };
    // a caller that asks for it, or a moved edge met at its middle, takes only neighbours carried on
    let all_carried = all_carried || asked.moves.at_middle();
    // the way the moved edge leaves the picked one's start, or its end: to the right of the run
    // where the face lies to its left about `on`'s normal
    let out = |p: Point3, at_end: bool| -> Result<Vec3> {
        let right = picked
            .direction(k, at_end)?
            .cross(normal_at(k, on, &dom, p)?)
            .unitize()
            .map_err(|_| unsupported("an edge along its surface's normal"))?;
        Ok(if left == flip { -right } else { right })
    };
    let (v0, v1) = (picked.start(k)?, picked.end(k)?);
    // the way the moved edge leaves each corner is found where the corner is settled by it
    let c0 = ends::Corner {
        at: v0,
        out: Vec3::ZERO,
        carried: before.direction(k, true)?,
        neighbour: &before,
        before: true,
        met: false,
    };
    let c1 = ends::Corner {
        at: v1,
        out: Vec3::ZERO,
        carried: -after.direction(k, false)?,
        neighbour: &after,
        before: false,
        met: false,
    };
    let (tip0, tip1) = (
        Tip {
            moved: &moved,
            end: m0,
            t: t_start,
            away: away0,
        },
        Tip {
            moved: &moved,
            end: m1,
            t: t_end,
            away: away1,
        },
    );
    let reach = REACH * distance;
    // where the neighbour of `c`, carried on `way`, meets the moved edge; `way` off its line where
    // that does not
    let meets = |c: &ends::Corner<'_>, tip: Tip<'_>, way: &mut Way| -> Result<Option<Corner>> {
        if let Way::Line(held) = *way {
            let met = met_on_line(k, on, &dom, lines, base_box, c, held, tip, reach, tol)?;
            if met.is_some() {
                return Ok(met);
            }
            *way = Way::Geodesic;
        }
        let Some(held) = held else {
            let on_way = geodesic(k, on, &dom, lines, c.at, c.carried, reach, tol)?;
            let carry = Carry::geodesic(on_way);
            return corner(k, on, &dom, lines, c.at, &carry, tip, reach, as_read, tol);
        };
        // to a side's line: the neighbour ends where it comes to it, along its geodesic or, where that
        // does not come to it, at the angle it has at the corner
        let Some(to) = middle::way_to(k, on, &dom, base_box, c, (held, tip.end))? else {
            return Ok(None);
        };
        let on_way = geodesic(k, on, &to.dom, lines, c.at, c.carried, reach, tol);
        // (one that does not settle is not carried on either: the way at the angle is measured by
        // itself, and refused where that does not settle)
        if let Some(on_way) = native_failure(on_way)? {
            let met = ending_on(k, &Carry::geodesic(on_way), tip.moved, tol)?;
            if met.is_some() {
                return Ok(met);
            }
        }
        let Some((curve, speed)) = middle::at_the_angle(k, on, &dom, (c.at, c.carried), &to, tol)?
        else {
            return Ok(None);
        };
        let carry = Carry {
            from: curve.natural_interval().min(),
            curve,
            rate: speed,
            line: false,
        };
        ending_on(k, &carry, tip.moved, tol)
    };
    // the corners in the loop's order along the moved edge
    let in_order =
        |a: &Corner, z: &Corner| (z.t.unwrap_or(t_end) - a.t.unwrap_or(t_start)) * sense > 0.0;
    // the two ends of the moved edge, the neighbours carried on `ways`
    let ends_by = |mut ways: [Way; 2]| -> Result<Ends> {
        let [way0, way1] = &mut ways;
        let (e0, e1) = match (meets(&c0, tip0, way0), meets(&c1, tip1, way1)) {
            // (two that meet it the wrong way round along a line are not settled)
            (Ok(Some(a)), Ok(Some(z))) if in_order(&a, &z) || way0.is_line() || way1.is_line() => {
                (a, z)
            }
            (a, z) if all_carried => (a?.ok_or_else(never)?, z?.ok_or_else(never)?),
            (a, z) => {
                let (mut c0, mut c1) = (c0, c1);
                c0.out = out(v0, false)?;
                c1.out = out(v1, true)?;
                let (a, z) = (met_by(k, &c0, a)?, met_by(k, &c1, z)?);
                // met the wrong way round, neither is taken for meeting it
                let both = a.is_some() && z.is_some();
                c0.met = a.is_some() && !both;
                c1.met = z.is_some() && !both;
                let straight = is_straight(&picked.curve, tol)?;
                let bend = |c: &ends::Corner<'_>| -> Result<f64> {
                    if straight {
                        return Ok(0.0);
                    }
                    // the corner before is at the run's start, the other at its end
                    let at_max = picked.same != c.before;
                    let t = if at_max { ivl.max() } else { ivl.min() };
                    curvature(k, &picked.curve, t, at_max, c.out)
                };
                let [stay0, stay1] = [*way0, *way1].map(|way| way == Way::Piece);
                (
                    settled(
                        k,
                        on,
                        &dom,
                        lines,
                        &c0,
                        tip0,
                        a,
                        bend(&c0)?,
                        stay0,
                        distance,
                        tol,
                    )?,
                    settled(
                        k,
                        on,
                        &dom,
                        lines,
                        &c1,
                        tip1,
                        z,
                        bend(&c1)?,
                        stay1,
                        distance,
                        tol,
                    )?,
                )
            }
        };
        Ok(Ends {
            ordered: in_order(&e0, &e1),
            start: e0,
            end: e1,
            ways,
        })
    };
    // the outline with the moved edge ending there
    let outline = |pair: &Ends| -> Result<Trim> {
        let (e0, e1) = (&pair.start, &pair.end);
        let (a, z) = (e0.t.unwrap_or(t_start), e1.t.unwrap_or(t_end));
        let mut piece = moved.copy(k)?;
        let mut span = Extent1d::from_raw(a.min(z), a.max(z));
        piece.trim(k, &mut span, TrimMode::Silent)?;
        // it, or the piece it is carried on by, ends at each corner
        let mut added = [None, None];
        for (added, (end, at_max)) in added.iter_mut().zip([(e0, a > z), (e1, z > a)]) {
            match &end.added {
                // (or as near as it was read to be, a trim as it was grown before)
                on if as_read => added.clone_from(on),
                Some(on) => *added = Some(brought(k, on.clone(), true, end.point, tol)?),
                None => piece = brought(k, piece, at_max, end.point, tol)?,
            }
        }
        let [added0, added1] = &added;

        // the edges from the one after the picked one round to the one before it, kept
        let mut new_outer: Vec<(NewCurve, bool)> = Vec::new();
        let last = round.len().saturating_sub(1);
        for u in round.iter().take(last).skip(1) {
            let kept = NewCurve {
                from: Some(u.edge),
                curve: u.curve.copy(k)?,
                orientation: u.orientation(),
            };
            new_outer.push((kept, false));
        }
        // the curves that are one edge of the new face
        let mut one: Vec<(usize, usize, NewCurve)> = Vec::new();
        let [way0, way1] = pair.ways;
        let as_one =
            |way: Way, side: &ends::Side| way != Way::Piece && matches!(side, ends::Side::Carried);
        // the edge before and what joins it to the first corner
        let first = new_outer.len();
        let made = ends::joined(k, &c0, e0.point, &e0.side, e0.along.clone(), tol)?;
        if as_one(way0, &e0.side) {
            let edge = lengthened(k, &c0, &made, e0.whole.clone(), tol)?;
            one.extend(edge.map(|edge| (first, made.len(), edge)));
        }
        new_outer.extend(made);
        // the moved edge carried back from its start to the first corner, run toward it
        let carried_on = |curve: &Curve, orientation: OrientType| {
            let added = NewCurve {
                from: None,
                curve: curve.clone(),
                orientation,
            };
            (added, true)
        };
        let mut run: Vec<(NewCurve, bool)> = Vec::new();
        run.extend(added0.iter().map(|c| carried_on(c, OrientType::Opposite)));
        let base = run.len();
        let moved = NewCurve {
            from: Some(picked.edge),
            curve: piece,
            orientation: picked.orientation(),
        };
        run.push((moved, true));
        run.extend(added1.iter().map(|c| carried_on(c, OrientType::Same)));
        // (a trim as it was grown before leaves them edges of their own)
        if run.len() > 1 && !as_read {
            let edge = one_edge(k, &run, base, tol)?;
            one.extend(edge.map(|edge| (new_outer.len(), run.len(), edge)));
        }
        let at = new_outer.len();
        let run_on = (0..run.len()).filter(|i| *i != base).map(|i| at + i);
        let run_on = run_on.collect();
        new_outer.extend(run);
        // the edge after and what joins it to the last corner
        let first = new_outer.len();
        let made = ends::joined(k, &c1, e1.point, &e1.side, e1.along.clone(), tol)?;
        if as_one(way1, &e1.side) {
            let edge = lengthened(k, &c1, &made, e1.whole.clone(), tol)?;
            one.extend(edge.map(|edge| (first, made.len(), edge)));
        }
        new_outer.extend(made);
        Ok(Trim {
            outer: new_outer,
            run_on,
            carried: pair.carried(),
            one,
            ways: pair.ways,
        })
    };

    // whether what the neighbour's line adds at its corner lies on the surface built on and
    // crosses none of the face's old sides
    let clear = |end: &Corner| -> Result<bool> {
        let added = |curve: &Curve| NewCurve {
            from: None,
            curve: curve.clone(),
            orientation: OrientType::Same,
        };
        let line = end.along.iter().map(|along| &along.curve);
        let mut curves: Vec<(NewCurve, bool)> = line
            .chain(&end.added)
            .map(|curve| (added(curve), true))
            .collect();
        if let Some(bound) = bound {
            if !within(k, bound, curves.iter().map(|(c, _)| &c.curve), tol)? {
                return Ok(false);
            }
        }
        curves.extend(round.iter().map(|u| {
            let old = NewCurve {
                from: Some(u.edge),
                ..added(&u.curve)
            };
            (old, false)
        }));
        Ok(!crosses_itself(k, &curves, true, tol)?)
    };

    // the ways: each line by itself, then the two corners together
    let mut pair = ends_by(ways)?;
    let mut ways = pair.ways;
    for (way, end) in ways.iter_mut().zip([&pair.start, &pair.end]) {
        if way.is_line() && !clear(end)? {
            *way = Way::Geodesic;
        }
    }
    if ways != pair.ways {
        pair = ends_by(ways)?;
    }
    if pair.ways.iter().any(|way| way.is_line()) {
        let stands = pair.ordered && {
            let trim = outline(&pair)?;
            let over = match bound {
                Some(bound) => within(k, bound, trim.fresh(), tol)?,
                None => true,
            };
            over && !trim.crosses(k, tol)?
        };
        if !stands {
            pair = ends_by(pair.ways.map(Way::off_its_line))?;
        }
    }
    if !pair.ordered {
        return Err(disorder(&pair));
    }
    outline(&pair)
}

/// The refusal of ends of the moved edge that do not stand in the loop's order.
fn disorder(pair: &Ends) -> SolidError {
    if pair.carried() {
        unsupported("the neighbours meet the moved edge the other way round")
    } else {
        too_long(ExtendRefusal::CrossesOutline)
    }
}

/// The corner where the neighbour of `c`, carried on along the line of `s` (over `dom`) it runs
/// along with `held` constant, meets the moved edge at its end `tip` ([`corner`]), the neighbour
/// and its piece one stretch of that line; `None` where it runs along none there, the line goes no
/// farther, or it does not meet the edge. `own`: the box of the surface `s` continues.
#[allow(clippy::too_many_arguments)]
fn met_on_line(
    k: &Kernel,
    s: &Surface,
    dom: &Extent2d,
    lines: KnotLines,
    own: &Extent2d,
    c: &ends::Corner<'_>,
    held: SurfParamType,
    tip: Tip<'_>,
    reach: f64,
    tol: f64,
) -> Result<Option<Corner>> {
    let Some(line) = line_of(k, s, dom, own, c, held, tol)? else {
        return Ok(None);
    };
    let Some(carry) = Carry::along(k, &line, reach, tol)? else {
        return Ok(None);
    };
    let Some(mut met) = corner(k, s, dom, lines, c.at, &carry, tip, reach, false, tol)? else {
        return Ok(None);
    };
    if let Some(along) = &met.along {
        let ivl = along.curve.natural_interval();
        let to = if along.away { ivl.max() } else { ivl.min() };
        // its other end stays where the edge next to it ends
        let whole = piece(k, &line.whole, line.far, to)?;
        met.whole = Some(Along {
            curve: brought(k, whole, line.far > to, c.far(k)?, tol)?,
            away: along.away,
        });
    }
    Ok(Some(met))
}

/// The neighbour of corner `c` carried on as one edge: `made`, its curve and the piece it is
/// carried on by in the loop's order ([`ends::joined`]), as `whole` where they are one parameter
/// line's, else joined ([`one_edge`]); `None` where they are one curve already or make none.
fn lengthened(
    k: &Kernel,
    c: &ends::Corner<'_>,
    made: &[(NewCurve, bool)],
    whole: Option<Along>,
    tol: f64,
) -> Result<Option<NewCurve>> {
    if made.len() < 2 {
        return Ok(None);
    }
    if let Some(whole) = whole {
        return Ok(Some(NewCurve {
            from: Some(c.neighbour.edge),
            orientation: whole.orientation(c.before),
            curve: whole.curve,
        }));
    }
    let base = if c.before { 0 } else { made.len() - 1 };
    one_edge(k, made, base, tol)
}

/// What [`corner`] found, `r`, for a corner to be [`settled`]: a neighbour that leaves outward
/// must meet the moved edge, refused as it always was; of any other, whose own direction says
/// where the edge ends, a search the geodesics or the intersector fail is one that found no
/// meeting (a stop or a port defect is passed on, [`native_failure`]).
fn met_by(k: &Kernel, c: &ends::Corner<'_>, r: Result<Option<Corner>>) -> Result<Option<Corner>> {
    if ends::leaves_outward(k, c.carried.dot(c.out)) {
        return r?.ok_or_else(never).map(Some);
    }
    Ok(native_failure(r)?.flatten())
}

#[cfg(test)]
#[path = "curved_ends_tests.rs"]
mod ends_tests;

#[cfg(test)]
#[path = "curved_lines_tests.rs"]
mod lines_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::geodesic_offset::{geodesic_offset, geodesic_offset_between};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::math::det;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::surface::cone::Cone;
    use crate::surface::surf_of_extrusion::SurfOfExtrusion;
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

    /// The half circle of radius 10 extruded 20, continued 75 past every side, which its sides round
    /// the axis cannot be together: it runs on 75 along its rulings all the same, both ways, and
    /// round the axis at least the 7.85 that is a quarter of what is left open.
    #[test]
    fn a_wall_runs_on_along_its_rulings_whatever_is_left_round_it() {
        let k = Kernel::default();
        let arc = Curve::from(create_arc(Point3::ZERO, 10.0, 0.0, 180.0).unwrap());
        let span = arc.natural_interval();
        let domain = Extent2d::from_bounds(span.min(), 0.0, span.max(), 20.0);
        let mut wall = SurfOfExtrusion::new(&k, arc, Point3::ZERO, Vec3::Z, domain, false).unwrap();
        wall.make_nurb(&k).unwrap();
        let wall = Surface::from(wall);
        let refused = wall.extended_sides_apart(
            &k,
            None,
            &BoxSide::ALL,
            Continuity::Natural,
            75.0,
            NotExact::Named,
        );
        assert!(
            matches!(refused, Err(SolidError::ExtendRefused { distance: Some(d), .. }) if d < 75.0),
            "{refused:?}"
        );
        let on = grown(&k, &wall, &BoxSide::ALL, Continuity::Natural, 75.0).unwrap();
        let dom = on.natural_uv_domain_with_nurb(&k).unwrap();
        for (turn, z) in [
            (90.0, 94.9),
            (90.0, -74.9),
            (0.0, 94.9),
            (-44.0, 10.0),
            (224.0, 94.9),
        ] {
            let (sin, cos) = det::sin_cos(f64::to_radians(turn));
            let p = Point3::new(10.0 * cos, 10.0 * sin, z);
            let (_, gap) = foot(&k, &on, &dom, p).unwrap();
            assert!(gap <= 1e-9, "{turn} {z}: {gap}");
        }
    }

    /// The flat patch of degree 1 both ways over u and v in [0, 1] with these corners: at (0, 0),
    /// (0, 1), (1, 0) and (1, 1).
    fn four_sided([a, b, c, d]: [[f64; 2]; 4]) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        let at = |p: [f64; 2]| CPoint::new(p[0], p[1], 0.0, 1.0);
        let net = [vec![at(a), at(b)], vec![at(c), at(d)]];
        let knots = [0.0, 0.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &net, &knots, &knots).unwrap())
    }

    /// The patch over x from 0 to 10 whose sides across it run from y = 0 to y = 10 + x: at u it is
    /// 10 + 10 u high. Continued past x = 10, by twice its length along v = 1/2 (sqrt(10^2 + 5^2)),
    /// it goes on to u = 3, and past its top by 15, which is its height at the middle of the patch
    /// (u = 1/2), to v = 2. At the middle of the box as it has grown (u = 3/2) it is 25 high, and
    /// 15 there would be v = 1.6. The sides asked together are measured at the patch too.
    #[test]
    fn a_direction_continued_after_the_other_is_measured_at_the_face() {
        let k = Kernel::default();
        let s = four_sided([[0.0, 0.0], [0.0, 10.0], [10.0, 0.0], [10.0, 20.0]]);
        let long = 2.0 * 125.0_f64.sqrt();
        let natural = Continuity::Natural;
        let u = as_far(&k, &s, None, &[BoxSide::UMax], natural, long).unwrap();
        let face = s.natural_uv_domain_with_nurb(&k).unwrap();
        let top = [BoxSide::VMax];
        let apart = as_far(&k, &u.surface, Some(face), &top, natural, 15.0).unwrap();
        let ends = |s: &Surface| s.natural_uv_domain_with_nurb(&k).unwrap().max();
        let end = ends(&apart.surface);
        assert!(
            (end.x - 3.0).abs() < 1e-6 && (end.y - 2.0).abs() < 1e-6,
            "{end:?}"
        );
        // measured where the surface has grown instead
        let grown_box = as_far(&k, &u.surface, None, &top, natural, 15.0).unwrap();
        assert!((ends(&grown_box.surface).y - 1.6).abs() < 1e-6);

        // both directions by one distance: along v = 1/2 it is 15 / sqrt(125) of u
        let turns = [vec![BoxSide::UMax], vec![BoxSide::VMax]];
        let each = ends(&each_as_far(&k, &s, &turns, natural, 15.0).unwrap());
        let across = 1.0 + 15.0 / 125.0_f64.sqrt();
        assert!(
            (each.x - across).abs() < 1e-6 && (each.y - 2.0).abs() < 1e-6,
            "{each:?}"
        );
        let all = grown(&k, &s, &turns.concat(), natural, 15.0).unwrap();
        assert!(
            ends(&all).distance(each) < 1e-9,
            "{:?} {each:?}",
            ends(&all)
        );
    }

    /// The triangle from the point (0, 0) up to the side from (-5, 10) to (5, 10), its side v = 0
    /// that point: it is left, and the other three go on by 5. Along v = 1/2 the triangle is 5
    /// wide, so u runs from -1 to 2, and at its middle it is 10 high, so v runs to 1.5.
    #[test]
    fn each_direction_goes_as_far_as_it_can_beside_a_side_that_is_a_point() {
        let k = Kernel::default();
        let s = four_sided([[0.0, 0.0], [-5.0, 10.0], [0.0, 0.0], [5.0, 10.0]]);
        let turns = [
            vec![BoxSide::UMin, BoxSide::UMax],
            vec![BoxSide::VMin, BoxSide::VMax],
        ];
        let on = each_as_far(&k, &s, &turns, Continuity::Natural, 5.0).unwrap();
        let dom = on.natural_uv_domain_with_nurb(&k).unwrap();
        for (is, want) in [
            (dom.min().x, -1.0),
            (dom.max().x, 2.0),
            (dom.min().y, 0.0),
            (dom.max().y, 1.5),
        ] {
            assert!((is - want).abs() < 1e-6, "{dom:?}");
        }
    }

    /// A torus of radii 6 and 0.2, a quarter turn of each, as it is and with its u and v swapped (a
    /// face turned over): its sides round the axis come first. Asked for a straight run-off by 0.8
    /// it then turns on round its axis on the torus, at the middle of its tube, and runs on past
    /// both ends of the tube.
    #[test]
    fn a_torus_turns_on_round_its_axis_before_it_runs_on_along_its_tube() {
        use crate::surface::torus::{Torus, TorusOptions};
        let k = Kernel::default();
        let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let quarter = Extent2d::from_bounds(0.0, 90.0, 90.0, 180.0);
        let across_u = vec![BoxSide::UMin, BoxSide::UMax];
        let across_v = vec![BoxSide::VMin, BoxSide::VMax];
        for swapped in [false, true] {
            let options = TorusOptions::default();
            let torus = Torus::create_canonical(&k, &pl, 6.0, 0.2, options, Some(&quarter));
            let mut s = Surface::from(torus.unwrap());
            if swapped {
                s.swap_uv(&k).unwrap();
            }
            let turns = in_order(&s, across_u.clone(), across_v.clone());
            let round = if swapped { &across_v } else { &across_u };
            assert_eq!(&turns[0], round, "swapped: {swapped}");

            let on = each_as_far(&k, &s, &turns, Continuity::Ruled, 0.8).unwrap();
            // the box's extents round the axis and along the tube
            let sides = |s: &Surface| {
                let d = s.natural_uv_domain_with_nurb(&k).unwrap();
                if swapped {
                    (d.v_interval(), d.u_interval())
                } else {
                    (d.u_interval(), d.v_interval())
                }
            };
            let ((turn, tube), (turned, run)) = (sides(&s), sides(&on));
            assert!(
                turned.min() < turn.min() && turned.max() > turn.max(),
                "swapped: {swapped}: {turned:?}"
            );
            assert!(
                run.min() < tube.min() && run.max() > tube.max(),
                "swapped: {swapped}: {run:?}"
            );
            for t in [turned.min(), turned.max()] {
                let uv = if swapped {
                    Point2::new(tube.mid(), t)
                } else {
                    Point2::new(t, tube.mid())
                };
                let p = on.evaluate_point(&k, uv).unwrap();
                let off = det::hypot(det::hypot(p.x, p.y) - 6.0, p.z) - 0.2;
                assert!(off.abs() < 1e-9, "swapped: {swapped}: {off} off the torus");
            }
        }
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
        let got = offset_by_pieces(
            &k,
            &s,
            &dom,
            KnotLines::Met,
            &c,
            &edge.interval,
            5.0,
            Side::Left,
            None,
            TOL,
        );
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
            // the moved top, carried on along its end tangents, the sides lengthened to it, the
            // bottom
            assert!(out.added.is_empty(), "{how:?}");
            assert_eq!(out.brep.edge_list().len(), 4, "{how:?}");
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
            assert_eq!(out.run_on, out.added, "{how:?}");
            // each point of the moved top on the cylinder and, up to where it is carried on, 5
            // from the old top, unrolled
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
                if s < 5f64.sqrt() || s > 10.0 * PI - 5f64.sqrt() {
                    continue;
                }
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
    /// bottom and top half circles carried on round it to meet it, the surface
    /// continued past its side u = 0 (round the axis, in every mode, the cylinder itself:
    /// [`Surface::extended_sides`] continues a cone as itself).
    /// In each the face gains the strip 5 across and 15 high: 150 pi + 75, one face, the half
    /// circles longer.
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
            // the half circles are still one edge each
            assert_eq!(out.brep.edge_list().len(), 4, "{how:?}");
            assert!(out.added.is_empty(), "{how:?}");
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
    /// continued round its axis by a little less than half of the half turn it leaves open (15.7 mm),
    /// less than the corner geodesics' reach (20 mm), which stop at its side and find the corners
    /// within it. Area `slanted_area(10)`, the corners at z = 15 + 10 sqrt 5 / 2 =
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
        match offset_by_pieces(
            &k,
            &s,
            &dom,
            KnotLines::Met,
            &c,
            &edge.interval,
            5.0,
            Side::Left,
            None,
            TOL,
        ) {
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
        let moved = offset_by_pieces(
            &k,
            &flat,
            &dom,
            KnotLines::Met,
            &edge,
            &ivl,
            2.0,
            Side::Left,
            None,
            TOL,
        )
        .unwrap();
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
        let between = geodesic_offset_between(
            &k,
            &bumped,
            &dom,
            &edge,
            &ivl,
            &off,
            2.0,
            Side::Left,
            0.1 * TOL,
        )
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
            offset_by_pieces(
                &k,
                &bumped,
                &dom,
                KnotLines::Met,
                &edge,
                &ivl,
                2.0,
                Side::Left,
                None,
                TOL
            ),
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
