//! Extend: a sheet continued past the side of its surface's box that one of its edges runs
//! along, by a distance measured across that side, as the kernel's exact extension
//! ([`Surface::extended_by_distance`]) makes it. One entry takes any sheet and routes it to the
//! one path that fits it:
//! - a sheet of one face: that face;
//! - several faces that are the pieces of one surface (the kernel's [`one_surface`]): that
//!   surface, extended once and cut again where the faces were ([`sheet_of`]);
//! - plane faces that merge into one plane face (the kernel's [`merged_faces`]): that face;
//! - otherwise one side across a curved face and the plane faces beside it (the kernel's
//!   [`extended_side`]), which refuses any other sheet with its reason.
//!
//! Ops chooses the route and the side the edge is, checks each face is its surface's whole box,
//! sequences the kernel's calls and carries the faces' and sides' attributes onto the new sheet;
//! it computes nothing.
//!
//! A face's extension comes back with its analytic kind where it has one
//! ([`Surface::copy_and_add_analytics`]: a B-spline that is a plane is made a plane).
//!
//! A face on a surface that goes on past its trims (a plane: [`Surface::reaches_past_trims`])
//! that is its surface's whole box grows its surface as any face does: the plane widened. Any
//! other such face (one with holes, or trimmed within its plane), or one whose widening is
//! refused (but for a distance below the side's resolution, which no route extends), is
//! extended by growing its trim within the surface instead, as the kernel's
//! [`extend_trim`] makes it: the edge moved outward by the distance, its neighbours carried
//! along their tangents to meet it, its holes kept; every continuation is the plane itself.
//!
//! A curved face that is its surface's whole box, the edge all of one side of it, grows its
//! surface past that side by one extension parameter, solved so the distance is met at the
//! side's middle. Asked the distance all along the edge ([`Measure::AllAlong`], what
//! [`extend_sheet`] asks), it does so only where that parameter makes one distance all along the
//! side ([`Surface::distance_is_uniform`]: a cylinder, a cone along its lines, a B-spline whose
//! rows are translates square to their translation); any other grows its trim within the
//! surface as a trimmed face does (below), and where that cannot be built grows its surface as
//! before, said so ([`ExtendNote::MiddleOnly`]). A caller that grows a sheet's faces one by one
//! and sews them asks the middle ([`Measure::AtMiddle`]).
//!
//! A caller that extends several sides of one such face, one after the other, asks first which of
//! them grow the surface alike all along ([`side_is_uniform`]). The first to grow its trim
//! instead leaves the face trimmed within its surface: a side that has to grow the surface comes
//! before it, and one after it says it was all of a side ([`Measure::AllAlongItsSide`]), as past
//! that side there is only the surface's continuation, flat where a flat run-off is asked.
//!
//! A face on a curved surface that is not its surface's whole box, or whose edge is not all of
//! one side of it (a trimmed edge), or that has holes, grows its trim within the surface the
//! same way, the plane's straight lines the surface's geodesics, as the kernel's
//! [`extend_trim_keeping_on_surface`] makes it: the edge moved `distance` outward across the
//! surface (its geodesic offset), its neighbours carried on to meet it, each as one longer edge:
//! along the surface's own parameter line where it runs along one, else along the geodesic
//! leaving its end along its tangent (or, at a rounded or an inside corner, kept or cut back; one
//! whose corner another face has too by an edge of its own, [`extend_sheet_keeping`]), its holes
//! kept, and the surface continued as asked past the sides of its box the new trim crosses. Where
//! that offset cannot be built the edge moves by one step of the surface's parameters instead, the
//! distance met at its middle ([`extend_trim_at_middle_on_surface`]), said so as for a whole side
//! ([`ExtendNote::MiddleOnly`]): so a side can still be extended after another one, moved all
//! along, has left the face trimmed.
//!
//! The edge is a record index ([`Order`]); which edge a pick means is the application's.
//!
//! An application that grows the faces of a sheet one by one asks where a side of a grown face
//! goes past its end, against the face beside it ([`past_corner_ordered`]: the kernel's
//! [`past_corner`]): out of that face, where the face may grow alone with the side running on
//! free past the corner, or into it, where it may not.

use solidcore::curve::curve::Curve;
use solidcore::error::native_failure;
use solidcore::geom::extent2d::Extent2d;
use solidcore::kernel::Kernel;
use solidcore::query::api_queries::edge_closest_point;
use solidcore::query::edge_turn::past_corner;
pub use solidcore::query::edge_turn::PastCorner;
/// Why the kernel refuses an extension as too far ([`Error::TooFar`]).
pub use solidcore::surface::extend::ExtendRefusal;
use solidcore::surface::extend::{Continuity, Extended};
use solidcore::surface::reach::curves_on_sides;
use solidcore::surface::side::BoxSide;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::brep::p3 as brep_p3;
use solidcore::topology::brep::sheet::{
    merged_faces, one_surface, preserve_side_splits, sheet_of, sheet_on, Pieces,
};
use solidcore::topology::brep::side_extend::{extended_side, faces_of};
use solidcore::topology::brep::trim_extend::corner::{corner_distances, Growth};
use solidcore::topology::brep::trim_extend::curved::{
    extend_closed_cylindrical_rim, extend_trim_at_middle_on_surface,
    extend_trim_keeping_on_surface, Neighbours,
};
use solidcore::topology::brep::trim_extend::turn::room_to_a_turn;
/// The room a sheet's edges have round their cylinder ([`extend_room_to_a_turn`]).
pub use solidcore::topology::brep::trim_extend::turn::TurnRoom;
use solidcore::topology::brep::trim_extend::{extend_circular_rim, extend_trim, TrimExtension};
use solidcore::topology::face::{p1 as face_p1, p2 as face_p2, p4 as face_p4};
use solidcore::topology::{Brep, EdgeId, FaceId};
use solidcore::{EntityRef, SolidError};
use solidcore_convert::brep::Order;

use crate::body::{copy_attributes, finish, upward, Body, Expect};
use crate::error::status;
use crate::history::{recorded_if_changed_in_order, History, Made};
use crate::session::{read_body, with_body};
use crate::{Error, Result};

/// How a surface continues past its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Continuation {
    /// The surface itself, continued.
    Natural,
    /// Tangent continuous.
    Tangent,
    /// Curvature continuous.
    Curvature,
    /// Tangent continuous and flat: each row goes on straight along its end tangent, so the
    /// extension does not bend back the way a mirrored (Tangent) one does.
    Ruled,
}

/// [`Error::Unsupported`]'s reason for a [`Continuation::Ruled`] extension of an edge trimmed
/// within a curved surface: its trim grows along the surface itself, which bends, so a flat
/// run-off is not that; the caller builds the flat strip from the edge instead.
pub const FLAT_RUN_OFF_OF_A_TRIMMED_EDGE: &str =
    "a flat run-off of an edge trimmed within a curved surface is not grown on the surface";

/// Where an extension's distance is met along the edge it grows past.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// All along the edge: every point of the new edge lies the distance from the old one,
    /// across the surface. A curved face that is its surface's whole box grows its surface past
    /// the side only where one extension parameter makes the same length on every row
    /// ([`Surface::distance_is_uniform`]); otherwise its trim grows within the surface
    /// ([`extend_trim_keeping_on_surface`]: the edge's geodesic offset), and where that cannot be
    /// built the surface grows past the side as [`Measure::AtMiddle`] has it, with
    /// [`ExtendNote::MiddleOnly`]. A face trimmed within its surface is extended the same way
    /// whichever is asked.
    AllAlong,
    /// As [`Measure::AllAlong`], for an edge that was all of one side of its surface's box before
    /// the sides extended ahead of it ([`side_is_uniform`]). Where one of those left the face
    /// trimmed within its surface, a [`Continuation::Ruled`] extension grows the trim too: past
    /// that side lies the surface's flat continuation only, not the bending surface that
    /// [`FLAT_RUN_OFF_OF_A_TRIMMED_EDGE`] is about.
    AllAlongItsSide,
    /// At the middle of the side of its surface's box the edge runs along, for a curved face
    /// that is that whole box: one extension parameter for the whole side, solved there
    /// ([`Surface::extended_by_distance`]). For a caller that grows the faces of a sheet one
    /// by one and sews them again: their sides then run on as the surfaces' own parameter
    /// lines, as it finds where they meet ([`extend_distances_at_corners`]).
    AtMiddle,
    /// As [`Measure::AtMiddle`], for a sheet grown long only to be cut back to a target, which
    /// sets the final boundary. A closed planar rim trimmed on a cylinder then grows along its
    /// rulings instead of by a geodesic offset ([`extend_closed_cylindrical_rim`]), also past
    /// the distance at which a band of constant width would fold. Not with
    /// [`Keeping::geodesics_only`]: no release to 0.76.0 did.
    ToTarget,
}

/// What a caller may want to say about an extension that built ([`extend_sheet_measured`]).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ExtendNote {
    /// The distance is met at the middle of the edge only: the edge's offset across the surface
    /// could not be built at that distance (it folds over itself, leaves the surface, or the
    /// surface cannot be continued under it), so the surface grew past the side by one parameter, as
    /// [`Measure::AtMiddle`] has it; or, a face trimmed within its surface, the edge moved by one
    /// step of that parameter ([`extend_trim_at_middle_on_surface`]), whatever was asked.
    MiddleOnly {
        /// The longest distance the offset route names that it builds, where it names one.
        uniform_up_to: Option<f64>,
        /// Why the offset route did not build: its refusal or failure, typed as it was, so the
        /// reason is kept although the extension builds.
        why: Error,
    },
}

/// Points sampled along a side to find whether an edge runs along all of it.
const SAMPLES: u32 = 9;

/// The parameters `0, 1 / SAMPLES, ..., 1` along a side.
#[allow(
    clippy::float_arithmetic,
    reason = "the sample parameters ops chooses, not a geometric quantity (docs/layers.md)"
)]
fn along() -> impl Iterator<Item = f64> {
    (0..=SAMPLES).map(|i| f64::from(i) / f64::from(SAMPLES))
}

/// How far `p` is from edge `e`; infinite where the kernel gives no distance.
fn edge_distance(k: &Kernel, b: &Brep, e: EdgeId, p: solidcore::geom::vector3d::Point3) -> f64 {
    match edge_closest_point(k, b, e, p) {
        Ok(c) if c.closest.distance.is_finite() => c.closest.distance,
        _ => f64::INFINITY,
    }
}

/// Whether side `s` of `dom` collapses to a point within `on`: by the kernel's certified side
/// diameter; undecided (the enclosure straddles `on`) is [`Error::Unsupported`].
fn collapsed(
    k: &Kernel,
    surf: &Surface,
    dom: &Extent2d,
    s: BoxSide,
    on: f64,
) -> solidcore::Result<Result<bool>> {
    let d = surf.side_diameter(k, dom, s)?;
    Ok(if d.upper <= on {
        Ok(true)
    } else if d.lower > on {
        Ok(false)
    } else {
        Err(Error::Unsupported(
            "a side's collapse to a point is undecided",
        ))
    })
}

/// Whether every sample of side `s` lies on one of `edges` within `on`.
fn on_edges(
    k: &Kernel,
    b: &Brep,
    surf: &Surface,
    dom: &Extent2d,
    s: BoxSide,
    edges: &[EdgeId],
    on: f64,
) -> solidcore::Result<bool> {
    for t in along() {
        let p = surf.evaluate_point(k, s.point(dom, t))?;
        if !edges.iter().any(|&e| edge_distance(k, b, e, p) <= on) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The edge of `edges` nearest side `s`'s middle, within `on`.
fn side_edge(
    k: &Kernel,
    b: &Brep,
    surf: &Surface,
    dom: &Extent2d,
    s: BoxSide,
    edges: &[EdgeId],
    on: f64,
) -> solidcore::Result<Option<EdgeId>> {
    let m = surf.evaluate_point(k, s.point(dom, 0.5))?;
    let mut best: Option<(f64, EdgeId)> = None;
    for &e in edges {
        let d = edge_distance(k, b, e, m);
        if d <= on && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, e));
        }
    }
    Ok(best.map(|(_, e)| e))
}

/// The kernel's refusal as the operation's: a weight vanishing, a pole, the apex or a full turn
/// within the distance, or a length there not measurable to the kernel's stop, names the
/// longest distance that works; a trimmed face's offset folding or leaving its surface, or its
/// grown trim running past the surface's continuation or across its outline, names none. Each
/// keeps the kernel's reason ([`Error::TooFar`]'s `why`), so a caller searching for a length
/// tells a distance too far by its kind. A distance the kernel cannot meet to its stop, naming
/// none, is not exact.
fn refused(e: SolidError) -> Error {
    match e {
        SolidError::ExtendRefused {
            refusal: ExtendRefusal::NotExact,
            distance: None,
            ..
        }
        | SolidError::NotConverged { .. } => Error::NotExact,
        SolidError::ExtendRefused {
            refusal, distance, ..
        } => Error::TooFar {
            largest: distance,
            why: refusal,
        },
        SolidError::Unsupported { reason, .. } => Error::Unsupported(reason),
        e => status(e),
    }
}

/// How near a point must be to an edge to be on it: ten of the body's tolerance.
#[allow(
    clippy::float_arithmetic,
    reason = "a tolerance ops chooses: ten of the body's"
)]
fn near(b: &Brep) -> f64 {
    10.0 * b.tolerance().max(1e-9)
}

/// The side of `surf`'s face box `dom` that `picked` runs along all of, each side not collapsed
/// a side of the face (on its `edges`), and each of the `edges` on a side ([`curves_on_sides`]:
/// a slit running in from a side may pass between the side's samples).
fn grown_side(
    k: &Kernel,
    b: &Brep,
    surf: &Surface,
    dom: &Extent2d,
    edges: &[EdgeId],
    picked: EdgeId,
    on: f64,
) -> solidcore::Result<Result<BoxSide>> {
    let mut grow = None;
    let mut sides = Vec::new();
    for s in BoxSide::ALL {
        match collapsed(k, surf, dom, s, on)? {
            Err(e) => return Ok(Err(e)),
            Ok(true) => continue,
            Ok(false) => sides.push(s),
        }
        if !on_edges(k, b, surf, dom, s, edges, on)? {
            return Ok(Err(Error::Unsupported(NOT_A_SIDE)));
        }
        if on_edges(k, b, surf, dom, s, &[picked], on)? {
            grow = Some(s);
        }
    }
    let mut curves = Vec::new();
    for &e in edges {
        let edge = b.edge(e)?;
        // an edge with no curve is a point, on the sides that meet there
        if let Some(curve) = edge.curve.as_ref() {
            let curve: &Curve = curve;
            curves.push((curve, edge.interval));
        }
    }
    if !curves_on_sides(k, surf, dom, &sides, &curves, on)? {
        return Ok(Err(Error::Unsupported(NOT_A_SIDE)));
    }
    Ok(grow.ok_or(Error::Unsupported(NOT_ALL_OF_A_SIDE)))
}

/// [`grown_side`]'s refusal of a face whose box has a side that is no side of the face.
const NOT_A_SIDE: &str = "a side of the box that is not a side of the face";
/// [`grown_side`]'s refusal of an edge that runs along no side of the box.
const NOT_ALL_OF_A_SIDE: &str = "an edge that is not all of one side of the box";
/// [`whole_box_side`]'s refusal of a face with holes.
const HOLED: &str = "a face with holes";
/// [`whole_box_side`]'s refusal of a face that is not its surface's whole box.
const NOT_WHOLE_BOX: &str = "a face that is not its surface's whole box";

/// Whether [`whole_box_side`]'s refusal says the face is trimmed within its surface, the edge
/// not a side of its box (holes, a box not the face's, an edge along no side of it): the face
/// whose trim grows within the surface instead ([`extend_trim_keeping_on_surface`]).
fn trimmed_within(e: &Error) -> bool {
    matches!(e, Error::Unsupported(r) if [NOT_A_SIDE, NOT_ALL_OF_A_SIDE, HOLED, NOT_WHOLE_BOX].contains(r))
}

/// A face and what its sides are found on: its surface, its box, its edges and how near a point
/// must be to an edge to be on it.
struct Sides<'a> {
    b: &'a Brep,
    surf: &'a Surface,
    dom: &'a Extent2d,
    edges: &'a [EdgeId],
    on: f64,
}

/// Each side of `was` (not collapsed) gives its edge's attributes to the edge on the side of
/// `now` (a face of `r`) that `mapped` says it is on.
fn carry_sides(
    k: &Kernel,
    was: &Sides<'_>,
    r: &mut Brep,
    now: (&Surface, &Extent2d, &[EdgeId]),
    mapped: [BoxSide; 4],
) -> solidcore::Result<()> {
    let (surf, dom, made) = now;
    let new_on = near(r);
    for (s, to_s) in BoxSide::ALL.into_iter().zip(mapped) {
        // a collapsed side has no edge of its own
        if !matches!(collapsed(k, was.surf, was.dom, s, was.on)?, Ok(false)) {
            continue;
        }
        let from = side_edge(k, was.b, was.surf, was.dom, s, was.edges, was.on)?;
        // the side the kernel says side s is on in the result's parameters
        let to = side_edge(k, r, surf, dom, to_s, made, new_on)?;
        if let (Some(from), Some(to)) = (from, to) {
            copy_attributes(was.b, EntityRef::Edge(from), r, EntityRef::Edge(to))?;
        }
    }
    Ok(())
}

/// The kernel's extension as the operation's answer: the surface and where each side went, no
/// effect, or the refusal.
fn extension(
    made: solidcore::Result<Option<Extended>>,
) -> solidcore::Result<Result<(Surface, [BoxSide; 4])>> {
    match made {
        Ok(Some(e)) => {
            let mapped = BoxSide::ALL.map(|s| e.side_of(s));
            Ok(Ok((e.surface, mapped)))
        }
        // a distance below the side's resolution is no extension: the sheet would come back
        // as it is, which is not what was asked
        Ok(None) => Ok(Err(Error::NoEffect)),
        Err(e) if e.is_unported() || e.is_cancelled() => Err(e),
        Err(e) => Ok(Err(refused(e))),
    }
}

/// The sheet `sheet` continued `distance` past the side of its surface's box that record edge
/// `edge` runs along, as `how` says: a new sheet, `sheet` unchanged. Its faces and sides carry
/// the attributes of the faces and sides they continue, each face facing the way it did.
///
/// - A sheet of one face: the edge all of one side of the face, its surface's whole box; the
///   face continued on its surface extended, given back its analytic kind where it has one,
///   where one extension parameter makes the distance all along the side
///   ([`Surface::distance_is_uniform`]); a curved face where it does not grows its trim within
///   its surface as a trimmed one does (below), every point of the new edge the distance from
///   the old, or where that cannot be built its surface as before ([`extend_sheet_measured`]). A
///   face on a surface that goes on past its trims (a plane) that is not its surface's whole box,
///   or has holes, is extended by growing its trim ([`extend_trim`]: the edge, on its outer loop,
///   moved `distance` outward, its neighbours carried along their tangents or, at a rounded or an
///   inside corner, kept or cut back), the same for every `how`; so is a whole one whose surface's widening is refused. A curved face that is not its
///   surface's whole box, has holes, or whose edge is not all of one side of the box (a trimmed
///   edge) grows its trim within its surface ([`extend_trim_keeping_on_surface`]: the edge moved
///   `distance` outward across the surface, its neighbours carried on along the surface's
///   parameter lines they run along, else along the geodesics leaving their ends along their
///   tangents, or, at a rounded or an inside corner, kept or cut back), the surface continued
///   past its box as `how` says where the new trim crosses it.
/// - A sheet of several faces that are the pieces of one surface, as the kernel splits a
///   surface into faces ([`one_surface`]: a skin through a section with a double knot is two
///   faces): the edge all of one side of its face, that side on the side of the surface's whole
///   box. The surface is extended once, the distance met at the picked edge's face, and cut
///   again where the faces were ([`sheet_of`]): the whole side grows, every face along it with
///   it, and the faces stay as they were split, their seams one edge each.
/// - A sheet of plane faces that merge into one plane face ([`merged_faces`]: a flat sheet the
///   skin split into faces): that face, the edge the one it is now part of, extended as a
///   one-face plane is.
/// - Any other sheet: one side across a curved face and the plane faces beside it
///   ([`extended_side`]: an arch on straight legs), the edge the curved face's or a plane's
///   beside it; the seams stay one edge each.
///
/// # Errors
/// - [`Error::Argument`]: a distance not finite and positive, an edge past the record's list or
///   not the sheet's (on a plane, not on its face's outer loop);
/// - [`Error::Unsupported`] (with what): a sheet with no faces, plane faces that do not merge
///   into one, an edge between two faces, a side whose collapse is undecided, a surface with no
///   exact extension; on a curved face trimmed within its surface, the trim refused
///   ([`extend_trim_keeping_on_surface`]: an outer loop of fewer than three edges, a neighbour
///   that leaves outward and never meets the moved edge, neighbours meeting it the wrong way
///   round); on a plane, the trim refused ([`extend_trim`]:
///   neighbours that cross, a moved edge crossing the others); across a curved face
///   and the planes beside it, the sheet not that ([`extended_side`]'s refusals: a plane's edge
///   that does not run on into a curved face, faces beyond the curved face and the planes beside
///   it, a curved face that is not a B-spline);
/// - [`Error::TooFar`], with the kernel's reason: a weight would vanish, a pole, the apex or a
///   full turn be reached, or the length not be measurable to the kernel's stop within the
///   distance (with the longest that works, when the kernel names one); on a curved face trimmed
///   within its surface, the edge's geodesic offset folds over itself (the distance past the
///   edge's radius of curvature on the surface) or runs off the surface past a side that cannot
///   be continued, or the new trim runs past the surface's continuation or crosses the face's
///   own outline (naming no distance);
/// - [`Error::NotExact`]: the distance not met to the kernel's stop, no shorter one named; on a
///   plane, a spline edge's offset not within a tenth of the tolerance; on a curved face, the
///   edge's geodesic offset not within a tenth of the tolerance;
/// - [`Error::Refused`]: on a curved face, the edge's geodesic offset refused otherwise, with
///   its reason (the surface singular on its way);
/// - [`Error::NoEffect`]: the distance below the side's resolution (the shortest extension its
///   knot can carry is proved longer), or on a curved face trimmed within its surface not past
///   the body's tolerance: no extension, the sheet would be returned as it is;
/// - the kernel's errors.
pub fn extend_sheet(
    sheet: &Body,
    order: &Order,
    edge: usize,
    distance: f64,
    how: Continuation,
) -> Result<Body> {
    extend_sheet_measured(sheet, order, edge, distance, how, Measure::AllAlong).map(|(b, _)| b)
}

/// [`extend_sheet`] with the distance met where `measure` says, and what the caller may want to
/// say about the extension ([`ExtendNote`]; none for most). [`extend_sheet`] is this
/// [`Measure::AllAlong`], its note dropped.
///
/// # Errors
/// Those of [`extend_sheet`]. [`Measure::AllAlong`] refuses nothing [`Measure::AtMiddle`]
/// builds: where a curved face's offset route cannot be built, the face grows as
/// [`Measure::AtMiddle`] has it (with [`ExtendNote::MiddleOnly`]), or is refused as that is.
pub fn extend_sheet_measured(
    sheet: &Body,
    order: &Order,
    edge: usize,
    distance: f64,
    how: Continuation,
    measure: Measure,
) -> Result<(Body, Option<ExtendNote>)> {
    extend_sheet_keeping(
        sheet,
        order,
        edge,
        Keeping::default(),
        distance,
        how,
        measure,
    )
}

/// What an extension of one face keeps for the faces it is to be sewn to again
/// ([`extend_sheet_keeping`]). Nothing by default: a sheet by itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Keeping<'a> {
    /// The sides, record edges beside the picked one, whose corner there another face has too. On a
    /// curved face that grows its trim each stays the edge it was up to that corner, carried on past
    /// it by an edge of its own ([`extend_trim_keeping_on_surface`]); a side no other face meets
    /// there becomes one longer edge. Nothing else reads it: a surface that grows past its box keeps
    /// each side one edge, and a plane's trim keeps its curved ones as they are.
    pub corners: &'a [usize],
    /// Whether the interior split vertices along the ungrown sides of a whole-box face stay
    /// (`preserve_side_splits`), for a sheet whose edge count or neighbour sewing relies on them
    /// (#34349).
    pub side_splits: bool,
    /// Whether a curved face's trim grows only as releases to 0.75.0 grew it, for a design made with
    /// one ([`Neighbours::geodesics_only`]): what they refused is refused, as a caller that goes on
    /// after a refusal (with a shorter distance, without that side) made its result so. For saved
    /// designs only: why it is there and how far it reaches is said there.
    pub geodesics_only: bool,
}

/// [`extend_sheet_measured`] for a sheet of one face taken from a larger sheet, to be sewn to the
/// rest again: `keep` says what of it must stay for that.
///
/// # Errors
/// Those of [`extend_sheet_measured`], and [`Error::Argument`] for a corner's edge past the
/// record's list.
pub fn extend_sheet_keeping(
    sheet: &Body,
    order: &Order,
    edge: usize,
    keep: Keeping<'_>,
    distance: f64,
    how: Continuation,
    measure: Measure,
) -> Result<(Body, Option<ExtendNote>)> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(Error::Argument);
    }
    let picked = *order.edges.get(edge).ok_or(Error::Argument)?;
    let corners = keep
        .corners
        .iter()
        .map(|&e| order.edges.get(e).copied().ok_or(Error::Argument))
        .collect::<Result<Vec<EdgeId>>>()?;
    let how = continuity(how);
    // the sheet is only read: the result is a new body, and the record's edge is the sheet's own
    read_body("extend_sheet", sheet, |k, b| {
        let faces = brep_p1::faces(b, None)?;
        match faces.as_slice() {
            [] => return Ok(Err(Error::Unsupported("a sheet with no faces"))),
            [f] => {
                let keep = Kept {
                    corners: &corners,
                    side_splits: keep.side_splits,
                    geodesics_only: keep.geodesics_only,
                };
                return one_face(k, b, *f, picked, keep, how, distance, measure);
            }
            _ => {}
        }
        if let Some(pieces) = one_surface(k, b)? {
            return Ok(pieces_extended(k, b, &pieces, picked, how, distance)?.map(plain));
        }
        let mut planes = true;
        for &f in &faces {
            planes = planes && face_p2::surface(b, f)?.is_some_and(Surface::reaches_past_trims);
        }
        if planes {
            merged_extended(k, b, picked, how, distance)
        } else {
            Ok(side_extended(k, b, &faces, picked, how, distance)?.map(plain))
        }
    })
    .and_then(|r| r.map(|(b, note)| (Body::new(b), note)))
}

/// The kernel's name for `how`.
fn continuity(how: Continuation) -> Continuity {
    match how {
        Continuation::Natural => Continuity::Natural,
        Continuation::Tangent => Continuity::Tangent,
        Continuation::Curvature => Continuity::Curvature,
        Continuation::Ruled => Continuity::Ruled,
    }
}

/// Whether record edge `edge` of `sheet`, one curved face that is its surface's whole box, the
/// edge all of one side of it, extended as `how` says grows the surface by one distance all along
/// it ([`Surface::distance_is_uniform`]), and so leaves the face its surface's whole box. Where
/// it does not, [`Measure::AllAlong`] grows its trim, or the surface at the side's middle. `None`
/// for any other sheet or edge. Nothing is built.
///
/// # Errors
/// [`Error::Argument`] for an edge past the record's list; the kernel's errors.
pub fn side_is_uniform(
    sheet: &Body,
    order: &Order,
    edge: usize,
    how: Continuation,
) -> Result<Option<bool>> {
    let picked = *order.edges.get(edge).ok_or(Error::Argument)?;
    let how = continuity(how);
    read_body("side_is_uniform", sheet, |k, b| {
        let faces = brep_p1::faces(b, None)?;
        let [f] = faces.as_slice() else {
            return Ok(None);
        };
        let Some(surf) = face_p2::surface(b, *f)?.cloned() else {
            return Ok(None);
        };
        if surf.reaches_past_trims() {
            return Ok(None);
        }
        let holed = face_p2::loops(b, *f, false, None)?.len() != 1;
        let dom = face_p2::uv_domain(b, *f)?;
        match whole_box_side(k, b, *f, &surf, &dom, holed, picked)? {
            Ok(side) => Ok(Some(surf.distance_is_uniform(k, side, how)?)),
            Err(_) => Ok(None),
        }
    })
}

/// An extension with nothing to say about it.
fn plain(b: Brep) -> (Brep, Option<ExtendNote>) {
    (b, None)
}

/// [`Keeping`], its corners' sides as edges of the body.
#[derive(Clone, Copy, Default)]
struct Kept<'a> {
    corners: &'a [EdgeId],
    side_splits: bool,
    /// As [`Keeping::geodesics_only`].
    geodesics_only: bool,
}

/// [`extend_sheet`] on a sheet of one face `f`, the distance met where `measure` says, with what
/// `keep` says kept ([`extend_sheet_keeping`]).
#[allow(clippy::too_many_arguments)]
fn one_face(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    keep: Kept<'_>,
    how: Continuity,
    distance: f64,
    measure: Measure,
) -> solidcore::Result<Result<(Brep, Option<ExtendNote>)>> {
    let Some(surf) = face_p2::surface(b, f)?.cloned() else {
        return Ok(Err(Error::Unsupported("a face with no surface")));
    };
    let holed = face_p2::loops(b, f, false, None)?.len() != 1;
    let dom = face_p2::uv_domain(b, f)?;
    if !surf.reaches_past_trims() {
        // a face that is its surface's whole box, the edge all of one side of it, grows its
        // surface past that side where one parameter means one distance all along it (or the
        // middle is asked); one trimmed within its surface (or with holes) grows its trim
        // within the surface, the surface continued past its box where the trim needs it
        // (a flat run-off is not the trim grown along the bending surface: it is refused with
        // its own reason, for the caller to build from the edge; past what was a side of the box
        // the surface is its flat continuation)
        let grow = match whole_box_side(k, b, f, &surf, &dom, holed, picked)? {
            Ok(s) => s,
            Err(e)
                if trimmed_within(&e)
                    && how == Continuity::Ruled
                    && measure != Measure::AllAlongItsSide =>
            {
                return Ok(Err(Error::Unsupported(FLAT_RUN_OFF_OF_A_TRIMMED_EDGE)))
            }
            Err(e) if trimmed_within(&e) => {
                // A target sets the final boundary. A closed rim can grow along the cylinder's
                // rulings without the focal limit of a constant-width geodesic offset. Decide
                // from its geometry, before building: a failure of this construction is kept.
                // (releases to 0.76.0 moved such a rim by its offset, or refused it)
                let along = if measure == Measure::ToTarget
                    && !keep.geodesics_only
                    && how == Continuity::Natural
                    && distance > b.tolerance()
                {
                    extend_closed_cylindrical_rim(k, b, f, picked, distance).transpose()
                } else {
                    None
                };
                if let Some(made) = along {
                    return Ok(curved_trim_finished(k, b, f, picked, made)?.map(plain));
                }
                let beside = Neighbours {
                    kept: keep.corners,
                    geodesics_only: keep.geodesics_only,
                    ..Neighbours::default()
                };
                if keep.geodesics_only {
                    // (those releases had no other way for a face trimmed within its surface)
                    let made = curved_trim_grown(k, b, f, picked, how, distance, beside)?;
                    return Ok(made.map(plain));
                }
                return trimmed_side(k, b, f, picked, how, distance, beside);
            }
            Err(e) => return Ok(Err(e)),
        };
        // (each way named, so that a new one has to say here which it is)
        let at_middle = match measure {
            Measure::AtMiddle | Measure::ToTarget => true,
            Measure::AllAlong | Measure::AllAlongItsSide => false,
        };
        if at_middle || surf.distance_is_uniform(k, grow, how)? {
            return Ok(surface_grown(
                k,
                b,
                f,
                &surf,
                &dom,
                grow,
                picked,
                how,
                distance,
                keep.side_splits,
            )?
            .map(plain));
        }
        return all_along(k, b, f, &surf, &dom, grow, picked, keep, how, distance);
    }
    // a face on a surface that goes on past its trims (a plane) grows the surface as any face
    // does when it is the surface's whole box (the plane widened); otherwise, or where that is
    // refused, it grows its trim within the surface, the same for every continuation, its holes
    // kept
    if let Ok(grow) = whole_box_side(k, b, f, &surf, &dom, holed, picked)? {
        // a distance below the side's resolution is the answer whatever the route: there is no
        // extension that short (the trim's route would only refuse it otherwise)
        if let r @ (Ok(_) | Err(Error::NoEffect)) = surface_grown(
            k,
            b,
            f,
            &surf,
            &dom,
            grow,
            picked,
            how,
            distance,
            keep.side_splits,
        )? {
            return Ok(r.map(plain));
        }
    }
    Ok(trim_grown(k, b, f, picked, distance)?.map(plain))
}

/// [`one_face`] on a curved face that is its surface's whole box, side `grow` of which the
/// picked edge is all of, where one extension parameter does not make one distance along it
/// ([`Surface::distance_is_uniform`]): its trim grown within the surface by the edge's offset
/// across it ([`curved_trim_grown`]), every point of the new edge the distance from the old.
/// Where that is not built (its offset folds over itself or leaves the surface, the surface
/// cannot be continued under it, any other refusal or failure of that route but a
/// cancellation), the surface grows past the side as [`Measure::AtMiddle`] has it
/// ([`surface_grown`]), with [`ExtendNote::MiddleOnly`] keeping that route's refusal, or is
/// refused as that is: what builds measured at the middle builds here. A distance no farther
/// than the body's tolerance is such a refusal too ([`Error::NoEffect`]): the edge's offset is
/// not measured below it, while the step solved at the middle can move the side's ends much
/// farther than the distance where the side is much faster there, so it is said, not silent.
#[allow(clippy::too_many_arguments)]
fn all_along(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    surf: &Surface,
    dom: &Extent2d,
    grow: BoxSide,
    picked: EdgeId,
    keep: Kept<'_>,
    how: Continuity,
    distance: f64,
) -> solidcore::Result<Result<(Brep, Option<ExtendNote>)>> {
    // The offset route is tried first and the box route kept where it does not build: a case
    // that built on main (measured at the middle) must still build. Which route builds is not
    // known before trying (a fold, a surface that cannot be continued under the trim, a
    // geodesic that does not settle); its refusal is kept in the note, typed, not dropped.
    // The offset route takes only corners its carried neighbours meet at, the surface continued
    // past the sides told at first only: any other is refused, as it was, for the box route below,
    // which made the sheet before this route could, and later steps rely on it.
    let beside = Neighbours {
        kept: keep.corners,
        all_carried: true,
        geodesics_only: keep.geodesics_only,
    };
    let why = match curved_trim_grown(k, b, f, picked, how, distance, beside) {
        Ok(Ok(r)) => return Ok(Ok(plain(r))),
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(Err(why)) => why,
        Err(e) => refused(e),
    };
    let note = Some(middle_only(why));
    Ok(surface_grown(
        k,
        b,
        f,
        surf,
        dom,
        grow,
        picked,
        how,
        distance,
        keep.side_splits,
    )?
    .map(|r| (r, note)))
}

/// [`one_face`] on a curved face trimmed within its surface: its trim grown by the edge's offset
/// across the surface ([`curved_trim_grown`]), or where that is refused by one step of the surface's
/// parameters, the distance met at the edge's middle ([`trim_grown_at_middle`]), as [`all_along`]
/// has it for a whole side. Said ([`ExtendNote::MiddleOnly`], with why the offset was refused) but
/// where that step is the distance all along the edge too. Refused as the offset is where neither is
/// built, the step's solve not settling included: the offset's reason says which shorter distance to
/// ask, which a caller searching for one goes by.
///
/// The second is another construction with its own meaning, asked for by name and said in the reply, not
/// the first tried again with looser bounds. It does follow a refusal, which `solidcore/AGENTS.md` (4b)
/// asks to avoid. What the shape tells beforehand is asked beforehand (a whole side, a closed rim on a
/// cylinder). Whether the offset exists is not among it: its geodesics may fold between two stations,
/// run off the surface continued, or miss the neighbours, and following them all is how one finds out,
/// which is the construction itself.
///
/// # Errors
/// A stop or a port defect of either ([`native_failure`]): neither is a refusal of this edge.
fn trimmed_side(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
    beside: Neighbours<'_>,
) -> solidcore::Result<Result<(Brep, Option<ExtendNote>)>> {
    let why = match curved_trim_grown(k, b, f, picked, how, distance, beside)? {
        Ok(r) => return Ok(Ok(plain(r))),
        // no route extends an edge of a hole, or by less than the tolerance
        Err(why @ (Error::Argument | Error::NoEffect)) => return Ok(Err(why)),
        Err(why) => why,
    };
    let made = trim_grown_at_middle(k, b, f, picked, how, distance, beside);
    match native_failure(made)? {
        Some(Ok((r, true))) => Ok(Ok(plain(r))),
        Some(Ok((r, false))) => Ok(Ok((r, Some(middle_only(why))))),
        Some(Err(_)) | None => Ok(Err(why)),
    }
}

/// [`ExtendNote::MiddleOnly`] of an edge whose offset was refused for `why`.
fn middle_only(why: Error) -> ExtendNote {
    let uniform_up_to = match why {
        Error::TooFar { largest, .. } => largest,
        _ => None,
    };
    ExtendNote::MiddleOnly { uniform_up_to, why }
}

/// The face `f` of `b` with its trim grown past `picked`, the edge moved by one step of the surface's
/// parameters with the distance met at its middle ([`extend_trim_at_middle_on_surface`]), and whether
/// that is the distance all along it.
fn trim_grown_at_middle(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
    beside: Neighbours<'_>,
) -> solidcore::Result<Result<(Brep, bool)>> {
    let made = extend_trim_at_middle_on_surface(k, b, f, picked, distance, how, beside)?;
    Ok(trim_finished(k, b, f, Some(picked), made.trim)?.map(|r| (r, made.uniform)))
}

/// Natural extension by a distance of the entire outer rim of a one-face sheet. Returns
/// the record and its history, or `None` unless the rim is a circle in several pieces.
///
/// # Errors
/// An invalid distance or order, or an error constructing or recording the extension.
pub fn extend_circular_rim_with_history(
    sheet: &Body,
    order: &Order,
    distance: f64,
) -> Result<Option<(solidcore_record::brep::Brep, History)>> {
    let (result, mapped) = sheet.copy_with_order(order)?;
    let [f] = mapped.faces.as_slice() else {
        return Ok(None);
    };
    let made = Made::Local { moved: &[0] };
    let edit = recorded_if_changed_in_order(&result, &mapped, made, || {
        with_body("extend_circular_rim", &result, |k, b| {
            let Some(trim) = extend_circular_rim(k, b, *f, distance)? else {
                return Ok(Ok(false));
            };
            Ok(trim_finished(k, b, *f, None, trim)?.map(|grown| {
                *b = grown;
                true
            }))
        })?
    })?;
    Ok(edit.map(|(history, record, _)| (record, history)))
}

/// [`one_face`] on a plane face by its trim ([`extend_trim`]): the edge, on its outer loop,
/// moved `distance` outward, its neighbours carried along their tangents.
fn trim_grown(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    distance: f64,
) -> solidcore::Result<Result<Brep>> {
    // the trim grows past an edge of its outer loop, not of a hole
    if !face_p4::edges(b, f, None, true, None)?.contains(&picked) {
        return Ok(Err(Error::Argument));
    }
    let made = match extend_trim(k, b, f, picked, distance) {
        Ok(made) => made,
        Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
        Err(SolidError::NotConverged { .. }) => {
            return Ok(Err(Error::Unsupported(
                "the moved edge or a corner's geodesic does not settle within a tenth of the body's tolerance",
            )))
        }
        Err(e) => return Ok(Err(refused(e))),
    };
    trim_finished(k, b, f, Some(picked), made)
}

/// Tag the grown face and edges as those of `b` they continue. A whole circular rim
/// has no single picked edge and no extra segments carrying one on.
fn trim_finished(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: Option<EdgeId>,
    made: TrimExtension,
) -> solidcore::Result<Result<Brep>> {
    let mut r = made.brep;
    copy_attributes(b, EntityRef::Face(f), &mut r, EntityRef::Face(made.face))?;
    // (the edges that carry the moved edge on are the picked edge moved out, as it is)
    let run_on = made
        .run_on
        .into_iter()
        .filter_map(|to| picked.map(|from| (from, to)));
    for (from, to) in made.edges.into_iter().chain(run_on) {
        copy_attributes(b, EntityRef::Edge(from), &mut r, EntityRef::Edge(to))?;
    }
    finish(k, r, Expect::FACES)
}

/// [`one_face`] on a curved face trimmed within its surface by its trim
/// ([`extend_trim_keeping_on_surface`]): the edge, on its outer loop, moved `distance` outward
/// across the surface, its neighbours carried on along the surface's parameter lines they run
/// along, else along the geodesics leaving their ends along their tangents, or at a rounded or an
/// inside corner kept or cut back, the surface continued as `how` says past the sides of its box
/// the new trim crosses, one found crossed only once the others are continued too. Neither of the
/// last two where `beside` asks for neighbours carried on: refused ([`Neighbours::all_carried`]).
/// An offset or geodesic not within a tenth of the tolerance is `Unsupported` with its own
/// reason (not the box route's `NotExact`: no distance is too far for it).
fn curved_trim_grown(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
    beside: Neighbours<'_>,
) -> solidcore::Result<Result<Brep>> {
    // the trim grows past an edge of its outer loop, not of a hole
    if !face_p4::edges(b, f, None, true, None)?.contains(&picked) {
        return Ok(Err(Error::Argument));
    }
    // an edge moved no farther than the body's tolerance has not moved: no extension
    if distance <= b.tolerance() {
        return Ok(Err(Error::NoEffect));
    }
    let grown = extend_trim_keeping_on_surface(k, b, f, picked, distance, how, beside);
    curved_trim_finished(k, b, f, picked, grown)
}

/// Carries the source's attributes onto a curved trim's result, with the same typed refusals
/// for either boundary construction.
fn curved_trim_finished(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    grown: solidcore::Result<TrimExtension>,
) -> solidcore::Result<Result<Brep>> {
    let made = match grown {
        Ok(made) => made,
        Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
        Err(SolidError::NotConverged { .. }) => {
            return Ok(Err(Error::Unsupported(
                "the moved edge or a corner's geodesic does not settle within a tenth of the body's tolerance",
            )))
        }
        Err(e) => return Ok(Err(refused(e))),
    };
    trim_finished(k, b, f, Some(picked), made)
}

/// The side of the box `dom` of face `f`'s surface `surf` that `picked` runs along all of, the
/// face that surface's whole box, without holes ([`surface_grown`]'s face).
fn whole_box_side(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surf: &Surface,
    dom: &Extent2d,
    holed: bool,
    picked: EdgeId,
) -> solidcore::Result<Result<BoxSide>> {
    if holed {
        return Ok(Err(Error::Unsupported(HOLED)));
    }
    let edges = face_p4::edges(b, f, None, false, None)?;
    if !edges.contains(&picked) {
        return Ok(Err(Error::Argument));
    }
    // the face is its surface's whole box, as the kernel's extension decides it
    if !surf.is_whole_box(k, dom)? {
        return Ok(Err(Error::Unsupported(NOT_WHOLE_BOX)));
    }
    grown_side(k, b, surf, dom, &edges, picked, near(b))
}

/// [`one_face`] by its surface `surf` (the face's box `dom`) extended past side `grow`
/// ([`whole_box_side`]), the distance met at the side's middle; the extension given back its
/// analytic kind where it has one ([`Surface::copy_and_add_analytics`]: a B-spline that is a
/// plane, a plane).
#[allow(clippy::too_many_arguments)]
fn surface_grown(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    surf: &Surface,
    dom: &Extent2d,
    grow: BoxSide,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
    keep_side_splits: bool,
) -> solidcore::Result<Result<Brep>> {
    let edges = face_p4::edges(b, f, None, false, None)?;
    let on = near(b);
    let (grown, mapped) = match extension(surf.extended_by_distance(k, dom, grow, how, distance))? {
        Ok(made) => made,
        Err(e) => return Ok(Err(e)),
    };
    // the extension's sides are found on it as the kernel made it, whatever kind it is given
    let grown_dom = grown.natural_uv_domain_with_nurb(k)?;
    let grown_eval = grown.copy(k)?;
    let grown = grown.copy_and_add_analytics(k)?;
    let (mut r, nf) = sheet_on(k, grown, b.tolerance())?;
    // the face and each side stand for the face and side they continue
    copy_attributes(b, EntityRef::Face(f), &mut r, EntityRef::Face(nf))?;
    let made = face_p4::edges(&r, nf, None, false, None)?;
    let was = Sides {
        b,
        surf,
        dom,
        edges: &edges,
        on,
    };
    carry_sides(k, &was, &mut r, (&grown_eval, &grown_dom, &made), mapped)?;
    let (mut r, nf) = if keep_side_splits {
        let grown_to = BoxSide::ALL
            .into_iter()
            .zip(mapped)
            .find_map(|(from, to)| (from == grow).then_some(to))
            .unwrap_or(grow);
        apply_side_splits_or_keep(k, b, f, picked, r, nf, grown_to)?
    } else {
        (r, nf)
    };
    // the new face faces the way the old one did
    if let (Some(was), Some(now)) = (upward(b, f)?, upward(&r, nf)?) {
        if was != now {
            face_p1::flip_face_orientation(&mut r, nf)?;
        }
    }
    finish(k, r, Expect::FACES)
}

/// Best-effort side-split preservation on a copy of `r`: runs `preserve_side_splits` and copies
/// edge attributes on a copied sheet, returning the split copy only when every step succeeds.
/// Propagates cancellation and fuel exhaustion; on any other error (or when no splits apply)
/// keeps `main`'s unsplit `(r, nf)` so nothing that extended on `main` can newly fail (#34349).
fn apply_side_splits_or_keep(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    r: Brep,
    nf: FaceId,
    grown_to: BoxSide,
) -> solidcore::Result<(Brep, FaceId)> {
    let attempt: solidcore::Result<Option<(Brep, FaceId)>> = (|| {
        let (mut trial, map) = brep_p3::brep_copy_mapped(k, &r)?;
        let Some(trial_nf) = brep_p1::faces(&trial, None)?.into_iter().find(|&cf| {
            map.get_at(Some(EntityRef::Face(cf))).ok().flatten() == Some(EntityRef::Face(nf))
        }) else {
            return Ok(None);
        };
        let splits = preserve_side_splits(k, b, f, picked, &mut trial, trial_nf, grown_to)?;
        if splits.is_empty() {
            return Ok(None);
        }
        for (new_edge, old_edge) in splits {
            copy_attributes(
                b,
                EntityRef::Edge(old_edge),
                &mut trial,
                EntityRef::Edge(new_edge),
            )?;
        }
        Ok(Some((trial, trial_nf)))
    })();
    match attempt {
        Ok(Some(split)) => Ok(split),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Ok(None) | Err(_) => Ok((r, nf)),
    }
}

/// [`extend_sheet`] on a sheet whose faces are the pieces of one surface (`pieces`).
fn pieces_extended(
    k: &mut Kernel,
    b: &Brep,
    pieces: &Pieces,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
) -> solidcore::Result<Result<Brep>> {
    // the face the picked edge bounds, and its side the edge is all of
    let mut at = None;
    for &(f, dom) in &pieces.faces {
        let edges = face_p4::edges(b, f, None, false, None)?;
        if edges.contains(&picked) {
            at = Some((f, dom, edges));
            break;
        }
    }
    let Some((f, dom, edges)) = at else {
        return Ok(Err(Error::Argument));
    };
    let Some(surf) = face_p2::surface(b, f)?.cloned() else {
        return Ok(Err(Error::Unsupported("a face with no surface")));
    };
    let on = near(b);
    let grow = match grown_side(k, b, &surf, &dom, &edges, picked, on)? {
        Ok(s) => s,
        Err(e) => return Ok(Err(e)),
    };
    // a side inside the whole box is a seam, which two faces share
    if !pieces.on_side(&dom, grow) {
        return Ok(Err(Error::Unsupported("an edge between two faces")));
    }
    // the one surface extended once, the distance met at the picked edge's face
    let made = pieces
        .surface
        .extended_by_distance_at(k, &pieces.whole, &dom, grow, how, distance);
    let (grown, mapped) = match extension(made)? {
        Ok(made) => made,
        Err(e) => return Ok(Err(e)),
    };
    // cut again where the faces were, each new face in the order of the old
    let (mut r, made) = sheet_of(k, grown, &pieces.u_cuts, &pieces.v_cuts, b.tolerance())?;
    if made.len() != pieces.faces.len() {
        return Ok(Err(Error::Unsupported(
            "the surface cut again is not as many faces",
        )));
    }
    for (&(old, old_dom), &(new, new_dom)) in pieces.faces.iter().zip(&made) {
        let (Some(old_surf), Some(new_surf)) = (
            face_p2::surface(b, old)?.cloned(),
            face_p2::surface(&r, new)?.cloned(),
        ) else {
            return Ok(Err(Error::Unsupported("a face with no surface")));
        };
        copy_attributes(b, EntityRef::Face(old), &mut r, EntityRef::Face(new))?;
        let old_edges = face_p4::edges(b, old, None, false, None)?;
        let new_edges = face_p4::edges(&r, new, None, false, None)?;
        let was = Sides {
            b,
            surf: &old_surf,
            dom: &old_dom,
            edges: &old_edges,
            on,
        };
        carry_sides(k, &was, &mut r, (&new_surf, &new_dom, &new_edges), mapped)?;
        // each new face faces the way the old one did
        if let (Some(was), Some(now)) = (upward(b, old)?, upward(&r, new)?) {
            if was != now {
                face_p1::flip_face_orientation(&mut r, new)?;
            }
        }
    }
    finish(k, r, Expect::FACES)
}

/// [`extend_sheet`] on a sheet of plane faces: merged where they are one face
/// ([`merged_faces`]), and the one plane face they make extended as one face is, the picked edge
/// the one it is now part of.
fn merged_extended(
    k: &mut Kernel,
    b: &Brep,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
) -> solidcore::Result<Result<(Brep, Option<ExtendNote>)>> {
    let merged = merged_faces(k, b)?;
    let faces = brep_p1::faces(&merged.brep, None)?;
    let [f] = faces.as_slice() else {
        return Ok(Err(Error::Unsupported(
            "plane faces that do not merge into one",
        )));
    };
    let edge = match merged.edges.iter().find(|&&(was, _)| was == picked) {
        None => return Ok(Err(Error::Argument)),
        // removed between two faces merged into one
        Some(&(_, None)) => return Ok(Err(Error::Unsupported("an edge between two faces"))),
        Some(&(_, Some(now))) => now,
    };
    // a plane: one route whatever the measure
    one_face(
        k,
        &merged.brep,
        *f,
        edge,
        Kept::default(),
        how,
        distance,
        Measure::AllAlong,
    )
}

/// [`extend_sheet`] on any other sheet of `faces`: one side across a curved face and the plane
/// faces beside it ([`extended_side`]), each new face and edge standing for the one it continues.
fn side_extended(
    k: &mut Kernel,
    b: &Brep,
    faces: &[FaceId],
    picked: EdgeId,
    how: Continuity,
    distance: f64,
) -> solidcore::Result<Result<Brep>> {
    // the face the picked edge bounds
    let mut at = None;
    for &f in faces {
        if face_p4::edges(b, f, None, false, None)?.contains(&picked) {
            at = Some(f);
            break;
        }
    }
    let Some(f) = at else {
        return Ok(Err(Error::Argument));
    };
    let made = match extended_side(k, b, f, picked, how, distance) {
        Ok(Some(made)) => made,
        // a distance below the side's resolution is no extension
        Ok(None) => return Ok(Err(Error::NoEffect)),
        Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
        Err(SolidError::NotConverged { .. }) => {
            return Ok(Err(Error::Unsupported(
                "the moved edge or a corner's geodesic does not settle within a tenth of the body's tolerance",
            )))
        }
        Err(e) => return Ok(Err(refused(e))),
    };
    let mut r = made.brep;
    for &(old, new) in &made.faces {
        copy_attributes(b, EntityRef::Face(old), &mut r, EntityRef::Face(new))?;
        // each new face faces the way the old one did
        if let (Some(was), Some(now)) = (upward(b, old)?, upward(&r, new)?) {
            if was != now {
                face_p1::flip_face_orientation(&mut r, new)?;
            }
        }
    }
    for (old, new) in made.edges.iter().filter_map(|&(o, n)| n.map(|n| (o, n))) {
        copy_attributes(b, EntityRef::Edge(old), &mut r, EntityRef::Edge(new))?;
    }
    finish(k, r, Expect::FACES)
}

/// Where record edge `side` of record face `face` of `sheet`, continued straight on past its end
/// at record vertex `vertex`, goes against every other face round that vertex: the kernel's
/// [`past_corner`], decided past `straight` radians (in `(0, pi / 2)`). Ops maps the record
/// indices; the kernel computes. The sheet is only read: the kernel works on a copy (the
/// binormal it takes may build a missing pcurve).
///
/// # Errors
/// - [`Error::Argument`]: an index past the order;
/// - the kernel's refusals ([`past_corner`]: a `straight` angle out of range, a vertex that is
///   not an end of `side`, a `side` that does not bound `face`) and its errors.
pub fn past_corner_ordered(
    sheet: &Body,
    order: &Order,
    side: usize,
    face: usize,
    vertex: usize,
    straight: f64,
) -> Result<PastCorner> {
    let (copy, mapped) = sheet.copy_with_order(order)?;
    with_body("past_corner_ordered", &copy, |k, b| {
        let (Some(&s), Some(&f), Some(&v)) = (
            mapped.edges.get(side),
            mapped.faces.get(face),
            mapped.vertices.get(vertex),
        ) else {
            return Ok(Err(Error::Argument));
        };
        Ok(Ok(past_corner(k, b, s, f, v, straight)?))
    })?
}

/// How far each of the record edges `edges` of the sheet `sheet` (each on one face's outer
/// loop) moves across its face, in order, when they are extended `distance` together as `how`
/// says, so that faces whose picked edges meet at a side they share (a corner) end on one point
/// of it: the kernel's [`corner_distances`]. Each face then grows alone by its distance, by
/// [`extend_sheet_measured`]'s route for it at [`Measure::AtMiddle`], and the caller sews them.
///
/// Ops tells the kernel which faces grow their trim within their surfaces (the faces
/// [`extend_sheet`] routes to [`extend_trim`] or [`extend_trim_keeping_on_surface`]): only
/// corners with such a face are solved; a corner of faces that grow their surfaces past a side of
/// their boxes keeps `distance` on both, as they meet today. It computes nothing.
///
/// # Errors
/// - [`Error::Argument`]: a distance not finite and positive, no edges, an edge past the record's
///   list or of no face;
/// - [`Error::Unsupported`] (with what): an edge between two faces; the kernel's refusals (a face
///   with another picked edge that must move on to meet a corner, a face that would move more than four times the distance to meet a corner, faces that carry their
///   shared side along different curves, corners that do not settle) and those of each face's
///   grown trim ([`extend_trim`], [`extend_trim_keeping_on_surface`]);
/// - [`Error::NotExact`]: an offset or a corner not met to the kernel's stop;
/// - the kernel's errors.
pub fn extend_distances_at_corners(
    sheet: &Body,
    order: &Order,
    edges: &[usize],
    distance: f64,
    how: Continuation,
    geodesics_only: bool,
) -> Result<Vec<f64>> {
    if !(distance.is_finite() && distance > 0.0) || edges.is_empty() {
        return Err(Error::Argument);
    }
    let picked = edges
        .iter()
        .map(|&e| order.edges.get(e).copied().ok_or(Error::Argument))
        .collect::<Result<Vec<EdgeId>>>()?;
    let how = Growth {
        how: continuity(how),
        geodesics_only,
    };
    read_body("extend_distances_at_corners", sheet, |k, b| {
        let faces = brep_p1::faces(b, None)?;
        let mut picks = Vec::new();
        let mut trimmed = Vec::new();
        for &e in &picked {
            let mut of = None;
            for &f in &faces {
                if face_p4::edges(b, f, None, false, None)?.contains(&e) {
                    if of.is_some() {
                        return Ok(Err(Error::Unsupported("an edge between two faces")));
                    }
                    of = Some(f);
                }
            }
            let Some(f) = of else {
                return Ok(Err(Error::Argument));
            };
            picks.push((f, e));
            trimmed.push(grows_its_trim(k, b, f, e, how.how, distance)?);
        }
        Ok(
            match corner_distances(k, b, &picks, &trimmed, distance, how) {
                Ok(d) => Ok(d),
                Err(e) if e.is_unported() || e.is_cancelled() => return Err(e),
                Err(e) => Err(refused(e)),
            },
        )
    })
    .and_then(|r| r)
}

/// How far the record edges `edges` of the sheet `sheet` (each of one face) may be extended
/// together naturally before the sheet meets itself again round the cylinder their faces lie on:
/// the kernel's [`room_to_a_turn`], read off the sheet's own boundary with nothing built. `None`
/// where no edge's room is certain (another surface, an edge that is no ruling, an outline that
/// slopes or bends in the way); a distance is named as building only where every edge of `edges`
/// builds at it. [`extend_sheet_measured`] has that limit itself only for a face
/// that is all of a surface less than a turn round. It computes nothing.
///
/// # Errors
/// - [`Error::Argument`]: no edges, or one past the record's list, of no face or of two;
/// - the kernel's errors.
pub fn extend_room_to_a_turn(
    sheet: &Body,
    order: &Order,
    edges: &[usize],
) -> Result<Option<TurnRoom>> {
    if edges.is_empty() {
        return Err(Error::Argument);
    }
    let picked = edges
        .iter()
        .map(|&e| order.edges.get(e).copied().ok_or(Error::Argument))
        .collect::<Result<Vec<EdgeId>>>()?;
    read_body("extend_room_to_a_turn", sheet, |k, b| {
        let mut picks = Vec::new();
        for &e in &picked {
            let &[f] = faces_of(b, e)?.as_slice() else {
                return Ok(Err(Error::Argument));
            };
            picks.push((f, e));
        }
        Ok(Ok(room_to_a_turn(k, b, &picks)?))
    })
    .and_then(|r| r)
}

/// Whether [`extend_sheet_measured`] grows face `f` of `b` past its edge `picked` by its trim
/// within its surface ([`trim_grown`], [`curved_trim_grown`]) rather than its surface past a side
/// of its box ([`surface_grown`]), as [`one_face`] routes it at [`Measure::AtMiddle`] (the faces
/// of a sheet grown one by one and sewn, which this solve is for): a face with holes or that is not its surface's
/// whole box; a plane that is its whole box whose edge is not all of one side of it, or whose
/// widening by `distance` is refused (the plane's trim grows instead: a sloping top of a wall whose
/// outline still fills its plane's box); a curved face whose edge is not all of one side of its
/// box. A plane that widens does not, nor one whose distance is below the side's resolution (no
/// extension either way); nor a curved face whose side is undecided (as [`surface_grown`]
/// refuses it).
fn grows_its_trim(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    picked: EdgeId,
    how: Continuity,
    distance: f64,
) -> solidcore::Result<bool> {
    let Some(surf) = face_p2::surface(b, f)?.cloned() else {
        return Ok(false);
    };
    if face_p2::loops(b, f, false, None)?.len() != 1 {
        return Ok(true);
    }
    let dom = face_p2::uv_domain(b, f)?;
    if !surf.is_whole_box(k, &dom)? {
        return Ok(true);
    }
    let edges = face_p4::edges(b, f, None, false, None)?;
    if surf.reaches_past_trims() {
        // [`one_face`]: the plane widened past the side its edge is all of, its trim grown where
        // that is refused (the edge no whole side, or the widening itself), not where the
        // distance is below the side's resolution
        let Ok(grow) = grown_side(k, b, &surf, &dom, &edges, picked, near(b))? else {
            return Ok(true);
        };
        return Ok(matches!(
            extension(surf.extended_by_distance(k, &dom, grow, how, distance))?,
            Err(e) if e != Error::NoEffect
        ));
    }
    Ok(
        match grown_side(k, b, &surf, &dom, &edges, picked, near(b))? {
            Ok(_) => false,
            Err(e) => trimmed_within(&e),
        },
    )
}

#[cfg(test)]
// The tests build their sheets and closed forms (placements, pi); ops itself computes none.
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::geom::vector3d::Vec3;
    use solidcore::surface::cone::Cone;
    use solidcore::surface::surface::SurfaceKind;

    use crate::session;
    use crate::sweep::{extrude, Curve, DraftCorner};
    use solidcore::math::det;

    /// The quarter cylinder sheet r 10, 20 high (the rig's `cov-extend-quarter-cylinder-along-
    /// its-axis`), and its order (the kernel's own lists).
    fn quarter() -> (Body, Order) {
        let mut k = Kernel::default();
        let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(&k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
        c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 90.0, 20.0))
            .unwrap();
        let (b, _) = sheet_on(&mut k, Surface::from(c), 1e-6).unwrap();
        let order = Order {
            split_edges: 0,
            faces: b.face_list().to_vec(),
            edges: b.edge_list().to_vec(),
            vertices: b.vertex_list().to_vec(),
        };
        (Body::new(b), order)
    }

    /// The record index of the edge through `p`.
    fn edge_at(body: &Body, order: &Order, p: [f64; 3]) -> usize {
        let k = Kernel::default();
        let b = body.lock();
        let p = solidcore::geom::vector3d::Point3::new(p[0], p[1], p[2]);
        order
            .edges
            .iter()
            .position(|&e| edge_distance(&k, &b, e, p) < 1e-9)
            .unwrap()
    }

    fn step_box(body: &Body) -> (SurfaceKind, Extent2d) {
        let k = Kernel::default();
        let b = body.lock();
        let f = b.face_list()[0];
        let s = face_p2::surface(&b, f).unwrap().unwrap();
        (s.kind().clone(), s.step_uv_domain_with_nurb(&k).unwrap())
    }

    /// #38058: a ruled loft between two cubic splines (30 long, 10 apart), its offset by 2, that
    /// offset's upper edge extended by 1. The check that the extension does not run back
    /// through the sheet asks whether the two surfaces coincide; they do, being one surface
    /// where they overlap, and the proof shows that neither folds over from its derivatives'
    /// directions. It tested each direction along u against each along v: a bicubic piece has
    /// 3 x 4 of either, so `n` pieces make (12 n)^2 pairs. The extreme directions decide it:
    /// one pass, at most 10 tests for each (2 for its box, 2 for each of the box's 4 corners)
    /// and 4 for the extremes, for each of the at most 5 planes it looks along.
    #[test]
    fn an_extended_offset_loft_is_compared_with_itself_in_one_pass_over_its_directions() {
        let section = |points: &[[f64; 2]], z: f64| {
            let spans = points.len() - 3;
            let mut knots = vec![0.0; 4];
            knots.extend((1..spans).map(|i| i as f64 / spans as f64));
            knots.extend([1.0; 4]);
            vec![Curve::Nurbs {
                degree: 3,
                points: points.iter().map(|[x, y]| [*x, *y, z, 1.0]).collect(),
                knots,
            }]
        };
        let lower = section(
            &[
                [0.0, -1.407_044],
                [5.0, 5.49],
                [10.0, 1.303_319],
                [15.0, 3.85],
                [20.0, -1.417_754],
                [25.0, 0.79],
                [30.0, -2.094_722],
            ],
            0.0,
        );
        let upper = section(
            &[
                [0.0, -0.82],
                [6.0, -0.079_078],
                [12.0, 5.669_456],
                [18.0, -1.39],
                [24.0, 1.149_72],
                [30.0, 2.892_315],
            ],
            10.0,
        );
        // each step's sheet read back from its record, as an application keeps it
        let kept = |b: &Body| Body::from_record(&b.to_record().unwrap().0, true).unwrap();
        let (sheet, _) = kept(&crate::sweep::loft_sheet(&[lower, upper], 1).unwrap().0);
        crate::offset::offset_sheet(&sheet, 2.0).unwrap();
        let (sheet, order) = kept(&sheet);
        let top = {
            let k = Kernel::default();
            let b = sheet.lock();
            let p = solidcore::geom::vector3d::Point3::new(
                15.175_815_181_876_12,
                -0.350_933_838_959_283_4,
                9.882_568_535_211_82,
            );
            let distances: Vec<f64> = order
                .edges
                .iter()
                .map(|&e| edge_distance(&k, &b, e, p))
                .collect();
            (0..distances.len())
                .min_by(|&i, &j| distances[i].total_cmp(&distances[j]))
                .unwrap()
        };
        let (extended, _) = extend_sheet_measured(
            &sheet,
            &order,
            top,
            1.0,
            Continuation::Natural,
            Measure::AtMiddle,
        )
        .unwrap();
        let (extended, _) = kept(&extended);
        let surface = |body: &Body| {
            let b = body.lock();
            let f = b.face_list()[0];
            face_p2::surface(&b, f).unwrap().unwrap().clone()
        };
        let (was, now) = (surface(&sheet), surface(&extended));
        let pieces = |s: &Surface| {
            let SurfaceKind::BSpline(s) = s.kind() else {
                panic!("a B-spline");
            };
            let net = s.gw_nurb().unwrap();
            assert_eq!(net.degrees(), (3, 3));
            let spans = |knots: &[f64]| knots.windows(2).filter(|w| w[0] < w[1]).count() as u64;
            spans(net.u_knots()) * spans(net.v_knots())
        };
        let directions = 12 * (pieces(&was) + pieces(&now));
        let most = 5 * (10 * 2 * directions + 4);
        assert!(
            directions * directions > 100 * most,
            "{directions} directions either way"
        );
        // the two nets as plain B-splines: an offset's own net is marked as fitted, and the proof
        // is asked of exact ones only
        let exact = |s: &Surface| {
            let SurfaceKind::BSpline(s) = s.kind() else {
                panic!("a B-spline");
            };
            Surface::from(
                solidcore::nurbs::b_spline_surface::BSplineSurface::from_gw_nurb(
                    s.gw_nurb().unwrap(),
                ),
            )
        };
        let (was, now) = (exact(&was), exact(&now));
        for (a, b) in [(&now, &was), (&was, &now)] {
            let (found, tests) = session::counted(
                solidcore::kernel::WorkCounters::coincidence_direction_tests,
                || {
                    session::run("coincidence", |k| {
                        Ok(a.coincidence_check(k, b, 1e-6, false)?.are_coincident)
                    })
                },
            );
            assert!(found.unwrap());
            assert!(tests > 0, "the proof looked at the directions");
            assert!(tests <= most, "{tests} tests, at most {most}");
        }
    }

    #[test]
    fn the_quarter_cylinder_continues_along_its_axis_as_itself() {
        let (sheet, order) = quarter();
        // the top arc, through (10 cos 10, 10 sin 10, 20)
        let top = edge_at(&sheet, &order, [9.84807753012208, 1.7364817766693033, 20.0]);
        let out = extend_sheet(&sheet, &order, top, 5.0, Continuation::Natural).unwrap();
        let (kind, d) = step_box(&out);
        assert!(matches!(kind, SurfaceKind::Cone(_)));
        assert!(
            (d.min().y - 0.0).abs() < 1e-12 && (d.max().y - 25.0).abs() < 1e-12,
            "{d:?}"
        );
        assert!((d.max().x - d.min().x - 90.0).abs() < 1e-12);
        // the input is unchanged
        assert!((step_box(&sheet).1.max().y - 20.0).abs() < 1e-12);
    }

    #[test]
    fn round_the_axis_tangent_is_the_mirrored_spline() {
        let (sheet, order) = quarter();
        // the straight side at angle 90, through (0, 10, 10)
        let side = edge_at(&sheet, &order, [0.0, 10.0, 10.0]);
        let out = extend_sheet(&sheet, &order, side, 3.0, Continuation::Tangent).unwrap();
        // the kernel's Tangent run-off round the axis is the quarter's B-spline with its end
        // span mirrored, straight along the axis; given back its analytic kind (as SolidCraft's
        // Extend Sheet does) it is that spline section extruded along the axis, on the same
        // parameters, not the cylinder: the mirrored arc turns about another axis
        let kind = step_box(&out).0;
        assert!(
            matches!(kind, SurfaceKind::SurfOfExtrusion(_)),
            "{:?}",
            std::mem::discriminant(&kind)
        );
    }

    /// A body whose edge list is not in id order (as an importer may leave it): the record's
    /// edge is the sheet's own, not one of a renumbered copy (REVIEW2 finding 1).
    #[test]
    fn an_edge_list_out_of_id_order_extends_the_side_asked() {
        let (sheet, _) = quarter();
        {
            let mut b = sheet.lock();
            let mut edges = b.edge_list().to_vec();
            edges.reverse();
            b.set_edge_list(edges).unwrap();
        }
        let order = {
            let b = sheet.lock();
            Order {
                split_edges: 0,
                faces: b.face_list().to_vec(),
                edges: b.edge_list().to_vec(),
                vertices: b.vertex_list().to_vec(),
            }
        };
        let top = edge_at(&sheet, &order, [9.84807753012208, 1.7364817766693033, 20.0]);
        let out = extend_sheet(&sheet, &order, top, 5.0, Continuation::Natural).unwrap();
        let (_, d) = step_box(&out);
        assert!(
            (d.max().y - 25.0).abs() < 1e-12 && d.min().y.abs() < 1e-12,
            "{d:?}"
        );
        assert!((d.max().x - d.min().x - 90.0).abs() < 1e-12, "{d:?}");
    }

    /// The corpus's `cov-extend-quarter-cylinder-along-its-axis`: the record's quarter cylinder
    /// sheet, its top arc (record edge 3) extended naturally by 5: the cylinder continued to 25
    /// high, (pi / 2) 10 25 = 392.70, one face with four edges, as the rig measured.
    #[test]
    fn the_corpus_quarter_cylinder_continues_as_the_rig_measured() {
        use crate::test_corpus::{area, entry, operand, raw_counts, rel, rig, rig_fixes, valid};
        let case = "surfaces/cov-extend-quarter-cylinder-along-its-axis";
        rig_fixes();
        let e = entry(case);
        let call = e["calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["op"] == "extend_sheet")
            .unwrap();
        let p = &call["params"];
        let edge = usize::try_from(p["edge"]["picked"][0]["index"].as_u64().unwrap()).unwrap();
        assert_eq!(p["how"], "natural");
        let (sheet, order) = operand(case, "b2");
        let out = extend_sheet(
            &sheet,
            &order,
            edge,
            p["distance"].as_f64().unwrap(),
            Continuation::Natural,
        )
        .unwrap();
        valid(case, &out);
        let (a, m) = (area(&out), rig(&e));
        println!(
            "{case}: area {a} (rig {}), counts {:?}",
            m.area,
            out.counts().unwrap()
        );
        assert!(rel(a, m.area) < 1e-9, "area {a} vs rig {}", m.area);
        assert!(rel(a, 125.0 * std::f64::consts::PI) < 1e-9, "area {a}");
        assert_eq!(out.counts().unwrap(), raw_counts(&e));
        assert!(matches!(step_box(&out).0, SurfaceKind::Cone(_)));
    }

    /// A distance below the side's resolution grows nothing: refused as no effect, not
    /// returned as if extended.
    #[test]
    fn a_rounding_sized_distance_is_no_effect() {
        let (sheet, order) = quarter();
        let top = edge_at(&sheet, &order, [9.84807753012208, 1.7364817766693033, 20.0]);
        for d in [3.5691962659704166e-16, f64::MIN_POSITIVE] {
            assert_eq!(
                extend_sheet(&sheet, &order, top, d, Continuation::Natural).err(),
                Some(Error::NoEffect),
                "{d:e}"
            );
        }
    }

    #[test]
    fn bad_asks_are_refused() {
        let (sheet, order) = quarter();
        for d in [0.0, -1.0, f64::NAN] {
            assert_eq!(
                extend_sheet(&sheet, &order, 0, d, Continuation::Natural).err(),
                Some(Error::Argument)
            );
        }
        assert_eq!(
            extend_sheet(&sheet, &order, 99, 1.0, Continuation::Natural).err(),
            Some(Error::Argument)
        );
    }

    /// The issue's corner (tangency-labs/solidcraft#31078): the square 0..20 x 0..20 in z = 0,
    /// a ruled strip off its edge x = 20 leaning `a` degrees up, 5 long, and one off its edge
    /// y = 20 leaning `b` degrees up, 8 long, sewn into one sheet, with its order and record.
    fn corner(a: f64, b: f64) -> (Body, Order, solidcore_record::brep::Brep) {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
        let line =
            |start: [f64; 3], end: [f64; 3]| solidcore_record::brep::Curve::Line { start, end };
        let (a, b) = (a.to_radians(), b.to_radians());
        let base = extrude(
            &[Curve::Line {
                start: [0.0; 3],
                end: [20.0, 0.0, 0.0],
            }],
            [0.0, 1.0, 0.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap();
        let (ax, az) = (20.0 + 5.0 * det::cos(a), 5.0 * det::sin(a));
        let strip_a = crate::surface::ruled(
            &line([20.0, 0.0, 0.0], [20.0, 20.0, 0.0]),
            &line([ax, 0.0, az], [ax, 20.0, az]),
            false,
        )
        .unwrap();
        let (by, bz) = (20.0 + 8.0 * det::cos(b), 8.0 * det::sin(b));
        let strip_b = crate::surface::ruled(
            &line([0.0, 20.0, 0.0], [20.0, 20.0, 0.0]),
            &line([0.0, by, bz], [20.0, by, bz]),
            false,
        )
        .unwrap();
        let (strip_a, _) = Body::from_record(&strip_a, true).unwrap();
        let (strip_b, _) = Body::from_record(&strip_b, true).unwrap();
        let sheet = crate::stitch::sew(&[&base, &strip_a, &strip_b], 1e-6)
            .unwrap()
            .body;
        let (record, order) = sheet.to_record().unwrap();
        (sheet, order, record)
    }

    /// The record index of the vertex at `p`.
    fn vertex_at(record: &solidcore_record::brep::Brep, p: [f64; 3]) -> usize {
        record
            .vertices
            .iter()
            .position(|v| (0..3).all(|i| (v.point[i] - p[i]).abs() < 1e-9))
            .unwrap()
    }

    /// The 30 degree strip's seam with the square, its face (the one its end edge at the corner
    /// bounds) and the corner (20, 20, 0).
    fn strip_side(body: &Body, order: &Order, record: &solidcore_record::brep::Brep) -> [usize; 3] {
        let a = 30f64.to_radians();
        let seam = edge_at(body, order, [20.0, 10.0, 0.0]);
        let end = edge_at(
            body,
            order,
            [20.0 + 2.5 * det::cos(a), 20.0, 2.5 * det::sin(a)],
        );
        let face = record.edges[end].uses[0].face as usize;
        [seam, face, vertex_at(record, [20.0, 20.0, 0.0])]
    }

    /// The 30 degree strip's seam continued past the corner (along +y): it leaves the square
    /// (a 90 degree corner turning away) and leaves the 15 degree strip's tangent plane (15
    /// degrees out of it, past the half degree asked): out of every face. With the second strip
    /// flat (0 degrees, in the square's plane) the continuation runs along that strip's end edge
    /// (x = 20, y 20..28): along. A whole degree asked leaves 15 degrees out still out.
    #[test]
    fn a_seam_continued_past_the_corner_leaves_or_runs_along() {
        let half = 0.5f64.to_radians();
        let (body, order, record) = corner(30.0, 15.0);
        let [seam, face, v] = strip_side(&body, &order, &record);
        assert_eq!(
            past_corner_ordered(&body, &order, seam, face, v, half).unwrap(),
            PastCorner::Leaves
        );
        assert_eq!(
            past_corner_ordered(&body, &order, seam, face, v, 1f64.to_radians()).unwrap(),
            PastCorner::Leaves
        );
        let (flat, order, record) = corner(30.0, 0.0);
        let [seam, face, v] = strip_side(&flat, &order, &record);
        assert_eq!(
            past_corner_ordered(&flat, &order, seam, face, v, half).unwrap(),
            PastCorner::Along
        );
        // The second strip leaning 0.4 degrees: the continuation is 0.4 degrees out of its plane,
        // within half a degree (in it, along its end edge: along) and past 0.3 (out of it).
        let (tilted, order, record) = corner(30.0, 0.4);
        let [seam, face, v] = strip_side(&tilted, &order, &record);
        assert_eq!(
            past_corner_ordered(&tilted, &order, seam, face, v, half).unwrap(),
            PastCorner::Along
        );
        assert_eq!(
            past_corner_ordered(&tilted, &order, seam, face, v, 0.3f64.to_radians()).unwrap(),
            PastCorner::Leaves
        );
    }

    /// Refused: a straight angle out of (0, pi / 2); a side that doesn't bound the face (the
    /// square's free edge y = 0 against the strip); a vertex that isn't an end of the side (the
    /// square's corner (0, 0, 0)); an index past the order.
    #[test]
    fn a_corner_asked_wrongly_is_refused() {
        let half = 0.5f64.to_radians();
        let (body, order, record) = corner(30.0, 15.0);
        let [seam, face, v] = strip_side(&body, &order, &record);
        for straight in [0.0, -1.0, std::f64::consts::FRAC_PI_2, f64::NAN] {
            assert!(past_corner_ordered(&body, &order, seam, face, v, straight).is_err());
        }
        let reason = |r: Result<PastCorner>| match r {
            Err(Error::Refused { reason, .. }) => reason,
            other => panic!("refused: {other:?}"),
        };
        // The square's edge y = 0 from its corner (0, 0, 0): a side of the square, not of the strip.
        let free = edge_at(&body, &order, [10.0, 0.0, 0.0]);
        let origin = vertex_at(&record, [0.0, 0.0, 0.0]);
        assert_eq!(
            reason(past_corner_ordered(&body, &order, free, face, origin, half)),
            "an edge that does not bound the face"
        );
        assert_eq!(
            reason(past_corner_ordered(&body, &order, seam, face, origin, half)),
            "a vertex that is not an end of the edge"
        );
        assert_eq!(
            past_corner_ordered(&body, &order, 999, face, v, half).err(),
            Some(Error::Argument)
        );
    }

    /// A closed side (a cylinder's rim, its one vertex at both ends) has no corner to run past:
    /// at its own vertex it runs along; at another vertex (the other rim's) it is refused, as an
    /// open side's foreign vertex is.
    #[test]
    fn a_closed_side_runs_along_at_its_own_vertex_only() {
        let half = 0.5f64.to_radians();
        let sheet = extrude(
            &[Curve::Arc {
                center: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 10.0,
                start: 0.0,
                end: 2.0 * std::f64::consts::PI,
            }],
            [0.0, 0.0, 1.0],
            20.0,
            0.0,
            DraftCorner::Curvature,
            false,
        )
        .unwrap();
        let (record, order) = sheet.to_record().unwrap();
        let rim = edge_at(&sheet, &order, [0.0, 10.0, 0.0]);
        let top = edge_at(&sheet, &order, [0.0, 10.0, 20.0]);
        let [own, also] = record.edges[rim].vertices;
        assert_eq!(own, also, "the rim is closed");
        let foreign = record.edges[top].vertices[0] as usize;
        assert_ne!(foreign, own as usize);
        let face = record.edges[rim].uses[0].face as usize;
        assert_eq!(
            past_corner_ordered(&sheet, &order, rim, face, own as usize, half).unwrap(),
            PastCorner::Along
        );
        match past_corner_ordered(&sheet, &order, rim, face, foreign, half) {
            Err(Error::Refused { reason, .. }) => {
                assert_eq!(reason, "a vertex that is not an end of the edge");
            }
            other => panic!("refused: {other:?}"),
        }
    }

    /// A face round the corner whose edge ends there at a sharp kink of its own curve, the curve
    /// running on past the edge: the prism on the triangle A (0, 0, 0), B (20, 0, 0), C (B + 10
    /// along 135 degrees), its side A-B-C one degree-1 spline with its knot at B, the bottom
    /// cap's two edges A-B and B-C each on that whole spline (over its parameters 0…1 and 1…2,
    /// as a trimmed edge is). The cap's corner at B is 45 degrees; each of its two edges at B
    /// continued past B (as a side of the wall standing on it) runs out of that corner. Read with
    /// the curve's tangent from the span past B (135 degrees from the edge's own), the cap's
    /// corner would turn over and take either continuation in. Both ways round the spline, so
    /// the edge ending at B is read first once.
    #[test]
    fn a_corner_at_a_kink_of_its_edges_curve_is_read_inside_the_edge() {
        let half = 0.5f64.to_radians();
        let (s, c) = (det::sin(135f64.to_radians()), det::cos(135f64.to_radians()));
        let (a, b, k) = (
            [0.0, 0.0, 0.0],
            [20.0, 0.0, 0.0],
            [20.0 + 10.0 * c, 10.0 * s, 0.0],
        );
        for reversed in [false, true] {
            let (first, last) = if reversed { (k, a) } else { (a, k) };
            let spline = Curve::Nurbs {
                degree: 1,
                points: [first, b, last].map(|p| [p[0], p[1], p[2], 1.0]).to_vec(),
                knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            };
            let line = Curve::Line {
                start: last,
                end: first,
            };
            let prism = extrude(
                &[spline, line],
                [0.0, 0.0, 1.0],
                10.0,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            // The extrusion makes each span its own curve: the cap's two edges at B are put back
            // on the whole spline, over the parameters they had.
            let (mut record, _) = prism.to_record().unwrap();
            let whole = solidcore_record::brep::Curve::Spline {
                knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
                points: vec![first, b, last],
            };
            let mut moved = 0;
            for e in &mut record.edges {
                if let solidcore_record::brep::Curve::Spline { points, .. } = &e.curve {
                    if points.iter().all(|p| p[2] == 0.0) {
                        e.curve = whole.clone();
                        moved += 1;
                    }
                }
            }
            assert_eq!(moved, 2);
            let (cut, order) = Body::from_record(&record, true).unwrap();
            let v = vertex_at(&record, b);
            let mid = |p: [f64; 3], q: [f64; 3]| [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1]), 0.0];
            let cap_edge = edge_at(&cut, &order, mid(a, k));
            let cap: Vec<u32> = record.edges[cap_edge].uses.iter().map(|u| u.face).collect();
            for side in [
                edge_at(&cut, &order, mid(a, b)),
                edge_at(&cut, &order, mid(b, k)),
            ] {
                let wall = record.edges[side]
                    .uses
                    .iter()
                    .map(|u| u.face)
                    .find(|f| !cap.contains(f))
                    .unwrap() as usize;
                assert_eq!(
                    past_corner_ordered(&cut, &order, side, wall, v, half).unwrap(),
                    PastCorner::Leaves,
                    "reversed {reversed}, side {side}"
                );
            }
        }
    }

    /// Extending edges together refuses what it cannot take before the kernel sees it: a
    /// distance not finite and positive, no edges, an edge past the record's list (#31079).
    #[test]
    fn bad_asks_for_corner_distances_are_refused() {
        let (sheet, order) = quarter();
        let top = edge_at(&sheet, &order, [9.84807753012208, 1.7364817766693033, 20.0]);
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                extend_distances_at_corners(
                    &sheet,
                    &order,
                    &[top],
                    d,
                    Continuation::Natural,
                    false
                )
                .err(),
                Some(Error::Argument),
                "{d}"
            );
        }
        assert_eq!(
            extend_distances_at_corners(&sheet, &order, &[], 1.0, Continuation::Natural, false)
                .err(),
            Some(Error::Argument)
        );
        assert_eq!(
            extend_distances_at_corners(
                &sheet,
                &order,
                &[top, 99],
                1.0,
                Continuation::Natural,
                false
            )
            .err(),
            Some(Error::Argument)
        );
    }

    /// When `preserve_side_splits` encounters a non-cancel error (here a picked edge id that does
    /// not exist in `orig`), `apply_side_splits_or_keep` keeps `main`'s unsplit 3-edge sheet
    /// instead of failing the extend (#34349), while succeeding with the split 4-edge sheet when
    /// valid.
    #[test]
    fn apply_side_splits_falls_back_to_unsplit_sheet_on_error() {
        use solidcore::geom::axis2_placement::Axis2Placement;
        use solidcore::math::{Point3, Vec3};
        use solidcore::surface::cone::Cone;
        use solidcore::topology::brep::p3::with_kernel_callbacks;
        use solidcore::topology::brep::p9::make_vertex_split_edge;

        let mut k = Kernel::default();
        let pl = Axis2Placement::new(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        let cyl = Cone::create_canonical(&k, &pl, 5.0, 5.0, 10.0, false, false).unwrap();
        let (mut orig, orig_f) = sheet_on(&mut k, Surface::from(cyl), 1e-6).unwrap();
        assert_eq!(orig.edge_list().len(), 3);

        // Split the top rim at (-5, 0, 10) so `orig` has 4 edges.
        let top_edge = orig
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                solidcore::query::edge::closest_point(&k, &orig, e, Point3::new(0.0, 5.0, 10.0))
                    .ok()
                    .flatten()
                    .is_some_and(|c| c.distance < 1e-4)
            })
            .unwrap();
        let bot_edge = orig
            .edge_list()
            .iter()
            .copied()
            .find(|&e| {
                solidcore::query::edge::closest_point(&k, &orig, e, Point3::new(0.0, 5.0, 0.0))
                    .ok()
                    .flatten()
                    .is_some_and(|c| c.distance < 1e-4)
            })
            .unwrap();
        let hit = solidcore::query::edge::closest_point(
            &k,
            &orig,
            top_edge,
            Point3::new(-5.0, 0.0, 10.0),
        )
        .unwrap()
        .unwrap();
        orig.set_editing_enabled(true);
        let split = with_kernel_callbacks(&mut k, &mut orig, |k, b, env| {
            make_vertex_split_edge(k, b, top_edge, hit.parameter, env, &|e, _| {
                solidcore::topology::loopuse::notify_ref(EntityRef::Edge(e))
            })
        })
        .unwrap();
        assert!(split.split);
        orig.set_editing_enabled(false);
        orig.refresh_cached_topology();
        assert_eq!(orig.edge_list().len(), 4);

        let pl_ext = Axis2Placement::new(Point3::new(0.0, 0.0, -1.0), Vec3::X, Vec3::Y);
        let cyl_ext = Cone::create_canonical(&k, &pl_ext, 5.0, 5.0, 11.0, false, false).unwrap();
        let (grown, grown_f) = sheet_on(&mut k, Surface::from(cyl_ext), 1e-6).unwrap();
        assert_eq!(grown.edge_list().len(), 3);

        // Build a 12-edge box to obtain an EdgeId guaranteed to be missing from `orig` (4 edges).
        let box_body = crate::body::make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let missing_edge = *box_body.lock().edge_list().last().unwrap();
        assert!(orig.edge(missing_edge).is_err());

        // Forced error in `preserve_side_splits` falls back cleanly to `main`'s 3-edge sheet.
        let (kept, _) = apply_side_splits_or_keep(
            &mut k,
            &orig,
            orig_f,
            missing_edge,
            grown,
            grown_f,
            BoxSide::VMin,
        )
        .unwrap();
        assert_eq!(kept.edge_list().len(), 3);

        // With the valid picked edge, the split 4-edge sheet is returned.
        let (split, _) = apply_side_splits_or_keep(
            &mut k,
            &orig,
            orig_f,
            bot_edge,
            kept,
            grown_f,
            BoxSide::VMin,
        )
        .unwrap();
        assert_eq!(split.edge_list().len(), 4);
    }
}
