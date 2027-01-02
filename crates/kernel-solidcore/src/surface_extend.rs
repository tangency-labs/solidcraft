//! Extend (Surface › Extend): boundary edges of a surface body pushed outward across their
//! face, by a distance, up to a plane, a face or a whole body (natural or law), or (natural only)
//! back to the surface's own bounds. Three ways to continue past an edge, each SMLib's extension of the surface
//! (`smlib_extend_sheet`, `SmBSplineSurface::CreateExtendedSurface`):
//!
//! - natural: the surface itself continued (a B-spline's end spans as their own polynomials,
//!   which keeps a plane, a cylinder or any conic section on itself);
//! - tangent: continued flat, tangent to the surface across the edge (G1): each line of the
//!   surface across the edge goes on straight along its tangent there (solidcore's Ruled
//!   continuation), so a bent surface runs off straight instead of curling back. An edge
//!   trimmed within a curved surface (whose trim would grow along the bending surface) runs off
//!   as the law strip at 0° instead: flat, tangent to the surface, square to the edge;
//! - curvature: continued keeping the surface's curvature across the edge too (G2).
//!
//! The face is extended where it is its surface's whole parameter box and the edge is a whole
//! side of it: the box grows past that side, the sides next to it continue along the surface's
//! parameter lines, and the face stays one face on the extended surface. Edges picked on two
//! sides grow the box on both, meeting at the box's corner. A face trimmed within its surface
//! (the edge not a whole side of its box: a trimmed edge) grows its trim instead: the edge moved
//! out across the surface by the distance, the edges next to it carried along their tangents to
//! meet it, the surface continued past its box (as the mode says) only where the moved edge
//! needs it, and the face stays one face (solidcore-ops' Extend, solidcore's
//! `extend_trim_on_surface`; a plane's trim grows within its plane the same way). A whole
//! circular outline picked for a natural distance extension grows concentrically, all arcs at once.
//!
//! A body of several faces grows face by face, each extended alone as above and the faces sewn
//! back together. A side that lengthens is shared with the face next to it: that face grows too,
//! past its edge continuing the picked one, when the two meet tangent along the side (the faces
//! of one smooth surface, a spline's spans extruded, grow as one); across a crease it grows only
//! when that edge is picked as well, and otherwise the extension is refused (it would run past
//! the face beside it), unless the face beside it does not grow and its edge runs on along the
//! side past the side's end (a wall standing on part of a floor's edge, #30988): there the side
//! grows along that edge, the face beside it stays as it is, and the two are sewn along the longer
//! stretch, that face's edge split where the side now ends ([`sewn_along`]); an extension that
//! would run on past the end of that edge, or off it, is refused, and so is one up to a target
//! (not supported yet). Where the face beside it can't grow (its edge there lies between it and
//! a third face, as where a second strip leaves the base's next edge) and the side, continued,
//! leaves every face round the corner (solidcore's test
//! [`solidcore_ops::extend::past_corner_ordered`]: each turns away from it or stands at an angle
//! to it), the face grows alone: its side runs on free past the corner, on the face's own
//! surface continued (a planar law strip's seam on the line of the base's edge), and the face
//! as kept (after any trim back to a target) must cross no face it shares no edge with, those
//! grown with it as they end up included; into or along a face round the corner, or with a second face
//! grown past that corner too, it is refused. The lengthened sides must meet again: faces whose
//! extensions part are refused.
//! Trimmed faces whose moved edges would meet the side they share at different heights (two
//! walls' slanted tops at the edge between the walls) are moved apart only as far as needed
//! (solidcore's `trim_extend::corner`): the side is carried on to the farther of the two points,
//! and the face that falls short moves its edge on, parallel across its surface, to meet it
//! there, so both end on the one shared edge; faces that would part even so are refused with the
//! reason. A face grown farther than the distance by that is grown alone like any other.
//! Faces that shared no edge are not sewn, even where an extension reaches another. Up to a target, the face is extended
//! past it and trimmed back where the target meets it ([`crate::trim_keep`]: SMLib's exact
//! intersection). The length it is extended is searched for ([`searched`]): first a little past
//! the least length that can reach the target ([`first_length`]), lengthened where the target
//! misses it, shortened where the kernel refuses it as too far for its surface (its reason
//! typed, [`Refusal::TooFar`], with the distance it builds at where it names one). Round a closed
//! cylinder a trimmed sheet has the room its trim took away, read off its boundary and refused
//! past before anything is built ([`within_a_turn`]). Up to a whole body, it is cut where it first runs into the body's faces as they
//! are, bounded where they end ([`crate::surface_trim::stop_extension`]); where the body is
//! smaller than the extension, so that part of it would run on past the body, it is cut instead
//! where it first meets the surfaces of the faces it meets first, each extended, as up to one face
//! ([`past_the_body`]); and where it passes a surface body beside its border and meets none of its
//! faces, by the surfaces of the faces it passes beside ([`faces_passed_beside`]).
//! [`extend_surface_growing_target`] grows those faces of a surface body
//! too, so the two meet. Back to the bounds is each picked edge's face untrimmed to its
//! surface's box ([`crate::untrim`]); on a sheet of several faces, each is untrimmed alone and
//! sewn back to the faces it shared edges with, wherever their boundaries still meet
//! ([`back_to_bounds`]). A plane's straight edges pushed out with their neighbours lengthened
//! keep the exact planar extension ([`crate::surfaces::extend`]).
//!
//! Up to each other ([`ExtendLimit::EachOther`]): the end edges of two faces at a corner they
//! share (two strips off a base's two edges at its corner), each face continued past its edge
//! until it runs into the other face continued too (bounded where that ends), both cut where
//! they meet and sewn there ([`each_other`]).
//!
//! Refused rather than built: edges between two faces (but for law), edges of holes, and a trimmed edge whose
//! trim cannot grow, with solidcore's reason (an edge next to it carried along its tangent never
//! meets the moved edge, which on a plane also ends square to itself at a rounded corner, or on a
//! neighbour at an inside one; the moved edge folds over itself, the distance past its radius of
//! curvature across the surface; the surface cannot be continued where the moved edge runs).
//!
//! A negative distance pulls the edges back into their face instead ([`pulled_back`]): each
//! edge moved into the face across its surface by the distance, the measure a positive extension
//! grows by turned inward, the face trimmed along it and its neighbouring edges cut where they
//! meet it (solidcore's `trim_extend::shrink`); one face, in natural, tangent or curvature mode
//! alike, refused past the face's far side with the longest pull-back that builds.
//!
//! A fourth mode, law, builds the extension from the picked edges themselves, not from the
//! surface's box, so a trimmed edge extends too: a ruled strip leaving the edge at a constant
//! angle to the surface (0: tangent), by a distance, up to a plane, a face or sketch curves (the
//! strip alone cut there, the surface never) or up to a whole body (the strip stopped where it
//! first runs into the body's faces), sewn to the surface along the edge. Not back to the
//! surface's bounds: a strip that leaves the surface has no point of them to stop at. See [`ExtendMode::Law`] and the
//! notes at [`law_strip`].
//!
//! Law also takes edges between two faces (a solid's edges, a stitched sheet's seams, #35407):
//! the strip leaves them away from a reference face ([`ExtendOptions::face`]; by default the face
//! beside the most picked edges, as Surface › Ruled takes it), at the angle to it, by a distance
//! or up to a plane, a face or sketch curves. Each such edge already has its two faces, so the
//! strip is not sewn on: it is the result alone, a new body ([`ExtendNote::StandsAlone`]), and
//! the body it leaves is not changed ([`law_between`]).
//!
//! The edges law picks may form several chains ([`law_chains`]): each has a strip of its own, all
//! sewn on (or kept, off edges between two faces) as one result. A chain's sharp corners are
//! mitred or rounded ([`ExtendOptions::corners`]), and its rulings may run along a fixed direction
//! instead of at an angle to the surface ([`ExtendOptions::direction`]), both as Surface › Ruled
//! builds them (#34043).

use solidcraft_geom::prelude::*;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::extend::{ExtendRefusal, PastCorner};
use solidcore_ops::measure::Toward;
use solidcore_ops::ruled_strip::{Look, Reach, Refused, far_tolerance, ruling_angle};
use solidcore_ops::seam_ends::{direction_from_vertex, inward_part, seam_direction};
use solidcore_record::Vec3;
use solidcore_record::brep::{self};
use solidcraft_kernel_api::op_values::BoundsApart;
use solidcraft_smlib::trim::{Continuation, Measure};

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, FaceOrigin, FaceProv};
use crate::native::{body_from_smlib_ordered, smlib_body_ordered, smlib_operand_ordered};
use crate::splitface::{FarPoints, ToolSide, far_points};
use crate::surface_ruled::{Ruled, RuledCorners, RuledMode, copies_a_face};
use crate::surface_trim::TrimKeep;
use crate::surfaces::{Followed, Parts, nearest_rim_edge, sewn_following, sheet_of_following};
use crate::{KernelError, Result, SplitTool, record};

/// Most edge picks.
const MAX_PICKS: usize = 10_000;
/// The longest extension by a distance, in mm (a kilometre).
const MAX_DISTANCE: f64 = 1e6;
/// How far past its edge, in body sizes, an extension up to a target runs at the most before it
/// is trimmed back to the target: a target farther than that is not reached.
const REACH: f64 = 50.0;
/// How near its closing length, as a part of it, an extension up to a target counts as closed on
/// the sheet it grew from ([`up_to`]).
const CLOSING: f64 = 1e-3;
/// The room an extension up to a target is first built with past the least length that can
/// reach it ([`first_length`]): a path across a curved surface runs longer than the straight
/// distance (a quarter turn of a cylinder by pi / 2 against sqrt 2, 1.11 times), and a little
/// more room saves a doubling.
const FIRST_ROOM: f64 = 1.25;
/// The shortest first length of an extension up to a target, in body sizes ([`first_length`]):
/// a target the edges already reach, or nearly, is not searched for from nothing.
const FIRST_REACH: f64 = 0.1;

pub use solidcraft_kernel_api::op_values::{ExtendMode, ExtendNote};

/// The largest law-extension angle (radians, either way) short of a right angle: at 90° the
/// strip would stand along the surface's normal, no longer an extension of it
/// ([`solidcore_ops::ruled_strip::ANGLE_LIMIT`]).
pub const LAW_ANGLE_LIMIT: f64 = solidcore_ops::ruled_strip::ANGLE_LIMIT;

/// How far an extension goes, over solidcore's body.
pub type ExtendLimit<'a> = solidcraft_kernel_api::op_values::ExtendLimit<'a, Body>;
/// What [`extend_surface`] does, over solidcore's body.
pub type ExtendOptions<'a> = solidcraft_kernel_api::op_values::ExtendOptions<'a, Body>;

/// What stopped an extension up to a whole body.
#[derive(Default)]
struct StoppedBy {
    /// The faces of the body whose surfaces, extended, cut the extension; none where the body's
    /// faces as they are stop all of it.
    faces: Vec<usize>,
    /// Where those surfaces cut it, where they did: one end, or one for each strip of an Angle
    /// extension off several chains.
    ends: Vec<FarEnd>,
}

/// The far end of an extension that surfaces cut: the edges those cuts made.
struct FarEnd {
    /// The extension as it was cut: the result itself, or a strip before it is sewn to the surface
    /// (the sewing moves none of its edges, but numbers them anew).
    on: Body,
    /// The edges of `on` that the cuts made, told by the cuts' own histories ([`cut_edges`]) and not
    /// by where they lie; `None` where a cut has no history.
    edges: Option<BTreeSet<usize>>,
}

/// What an extension up to a whole body does where it meets none of the body's faces.
#[derive(Clone, Copy, PartialEq)]
enum Beside {
    /// It stops on the surfaces, extended, of a surface body's faces it passes beside
    /// ([`faces_passed_beside`]).
    Stops,
    /// It misses the body: nothing is looked for beside it.
    Misses,
}

/// The boundary edges of `body` picked by points on them, extended as `opts` says. The result is
/// a surface body whose history is over `[body]`: an extended face is the face it was (bounded
/// differently) and its edges the edges they continue.
///
/// A law extension off edges between two faces is the strip alone, not the body extended
/// ([`ExtendNote::StandsAlone`]): only [`extend_surface_noted`] builds it, and this refuses it.
pub fn extend_surface(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    let mut notes = Vec::new();
    let (out, _) = extend_meeting(body, at, opts, Beside::Stops, None, &mut notes)?;
    if notes.contains(&ExtendNote::StandsAlone) {
        return Err(stands_alone());
    }
    Ok(out)
}

/// [`extend_surface`] up to the surface of a face, for a caller that takes the result only where
/// it comes down on `sheet`, the other surface as it is: lengths that can't bring it there are not
/// tried ([`Landing`]). What is built, and what a refusal says, is the same.
pub(crate) fn extend_surface_onto(body: &Body, at: &[Vec3], opts: &ExtendOptions, sheet: &Body) -> Result<Body> {
    extend_meeting(body, at, opts, Beside::Misses, Some(sheet), &mut Vec::new()).map(|(out, _)| out)
}

/// The refusal of a strip that stands alone where the caller takes only the body extended.
fn stands_alone() -> KernelError {
    KernelError::Invalid("an Angle strip off edges between two faces is a new body of its own: the body itself can't be extended there".into())
}

/// [`extend_surface`], with what the caller may want to say about the extension: an extension by
/// a distance ([`ExtendLimit::Distance`]) of a face that is its surface's whole box, met at the
/// middle of the side its edge runs along only where it could not be met all along the edge
/// ([`ExtendNote::MiddleOnly`], one for each such edge); a tangent extension of an edge trimmed
/// within a curved surface that could not run off flat and grew along the surface
/// ([`ExtendNote::TangentFollowsSurface`]); an extension by a distance of a face (of a sheet
/// of one face or of several) that could not be checked for running back through the face it extends
/// ([`ExtendNote::SelfCrossingUnchecked`]); a face back on its bounds
/// ([`ExtendLimit::Bounds`]) that could not be sewn back to the faces beside it and is left
/// apart from them ([`ExtendNote::BoundsLeftApart`]); and an extension up to a whole body that
/// ends past it ([`ExtendNote::EndsPastBody`]), or whose end could not be measured against it
/// ([`ExtendNote::EndUnchecked`]). A law extension off edges between two faces (a solid's, or a
/// sheet's seams) is the strip alone, its history over `[body]`, which is left as it is
/// ([`ExtendNote::StandsAlone`]: the caller keeps it as a new body). Otherwise the limits stop
/// where they are asked to (a target, the bounds, each other), and say nothing.
pub fn extend_surface_noted(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Vec<ExtendNote>)> {
    let mut notes = Vec::new();
    let (out, stopped) = extend_meeting(body, at, opts, Beside::Stops, None, &mut notes)?;
    if let (ExtendLimit::UpToBody(target), false) = (opts.limit, stopped.ends.is_empty()) {
        notes.extend(said_of_the_end(|past| all_end_past(body, &out, &stopped.ends, target, past))?);
    }
    Ok((out, notes))
}

/// The kernel checks a look at an extension's end may take ([`said_of_the_end`]), a count of work
/// and not of time, so that it ends at the same place on every machine: a quarter of the least that
/// Compare allows one exact cut.
const LOOK_CHECKS: u64 = 1_000_000;

/// What is said of the end of an extension that is built, by `look`, which measures the end
/// ([`ends_past`]). Words only: whatever `look` meets, the extension stands. So the look runs under an
/// allowance of its own, [`LOOK_CHECKS`], with every kernel call it makes: it stops with the work it
/// is part of and spends none of the kernel checks that work may be allowed (with none of those
/// left, the look finds itself stopped). Only a cancel ends the work here. What the look saw past
/// the body before it failed or was stopped is said, with the reason why the rest was not looked at;
/// where it saw nothing, that the end was not checked.
fn said_of_the_end(look: impl FnOnce(&mut Option<Past>) -> Result<()>) -> Result<Option<ExtendNote>> {
    let mut past = None;
    let (looked, _) = solidcraft_smlib::stop::within_polls(LOOK_CHECKS, || crate::watch::under_stop(|| look(&mut past)));
    let cancelled = || crate::watch::cancelled() || solidcraft_smlib::stop::token().is_some_and(|t| t.is_explicitly_cancelled());
    let words = |e: &KernelError| e.failed_words().unwrap_or_else(|| e.to_string());
    match (past, looked) {
        (_, Err(e)) if cancelled() => Err(e),
        (Some(Past { at, farthest, edges }), looked) => {
            Ok(Some(ExtendNote::EndsPastBody { at, farthest, edges, unchecked: looked.err().map(|e| words(&e)) }))
        }
        (None, Ok(())) => Ok(None),
        (None, Err(e)) => Ok(Some(ExtendNote::EndUnchecked { why: words(&e) })),
    }
}

/// [`extend_surface`] up to a whole body (`opts.limit` [`ExtendLimit::UpToBody`]) the extension has
/// to meet: refused where it passes the body beside its border and meets none of its faces, which
/// is no joint for a mutual trim ([`Beside::Misses`]).
pub(crate) fn extend_onto_body(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    extend_meeting(body, at, opts, Beside::Misses, None, &mut Vec::new()).map(|(out, _)| out)
}

pub use solidcraft_kernel_api::op_values::TANGENT_FOLLOWS_THE_SURFACE;

/// [`extend_surface`] up to a whole body (`opts.limit` [`ExtendLimit::UpToBody`]), with the target
/// body's faces grown to meet it: where the target is smaller than the extension, so that the
/// extension stops on the surfaces of the faces it meets first, extended, those faces grow too,
/// each its surface continued naturally ([`grown_target`]), until the extension's far end lies on
/// them all along. The extended surface, and the grown target (its history over `[target]`), or
/// `None` where the extension stops on the target's faces as they are and nothing need grow.
/// Only a surface body's faces grow: a solid's are refused with the reason.
pub fn extend_surface_growing_target(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Option<Body>)> {
    let ExtendLimit::UpToBody(target) = opts.limit else {
        return Err(KernelError::Invalid("only an extension up to a whole body grows the body it extends up to".into()));
    };
    let mut notes = Vec::new();
    let (out, stopped) = extend_meeting(body, at, opts, Beside::Stops, None, &mut notes)?;
    if notes.contains(&ExtendNote::StandsAlone) {
        return Err(stands_alone());
    }
    if stopped.faces.is_empty() {
        return Ok((out, None));
    }
    let grown = grown_target(target, &stopped.faces, &out, body, at, opts)?;
    Ok((out, Some(grown)))
}

/// [`extend_picked`], and where it refuses a natural or curvature extension of a rim that runs
/// all the way round a face, stored in several pieces, the extension of the rim as one edge
/// ([`whole_rims`]).
///
/// Such an extension moves the edge within its surface and carries the edges beside it on to meet
/// it. A tube cut at a slant has none there: its rim is one ellipse, in two pieces only because
/// the ellipse's own start lies away from the tube's seam, and a piece carried on along itself
/// never meets the other. Tried only after a refusal, so what was built stays as it was. A tangent
/// or law extension builds a strip off the pieces picked and needs no whole rim. Nor is a negative
/// distance tried so: [`pulled_back`] judges the pieces picked itself, and says why one alone can't
/// be moved.
fn extend_meeting(
    body: &Body,
    at: &[Vec3],
    opts: &ExtendOptions,
    beside: Beside,
    onto: Option<&Body>,
    notes: &mut Vec<ExtendNote>,
) -> Result<(Body, StoppedBy)> {
    let refused = match extend_picked(body, at, opts, beside, onto, notes) {
        Err(e)
            if matches!(opts.mode, ExtendMode::Natural | ExtendMode::Curvature)
                && match opts.limit {
                    ExtendLimit::Distance(d) => d > 0.0,
                    ExtendLimit::UpTo(_) | ExtendLimit::UpToBody(_) => true,
                    ExtendLimit::Bounds | ExtendLimit::EachOther => false,
                }
                && !halts(&e) =>
        {
            e
        }
        out => return out,
    };
    let Some(whole) = whole_rims(body, at)? else { return Err(refused) };
    notes.clear();
    let (out, faces) = extend_picked(&whole, at, opts, beside, onto, notes)?;
    Ok((crate::record::after(out, &whole, &crate::record::counts(&[body])), faces))
}

/// `body` with every picked rim that runs all the way round its face, from a seam back to it, in
/// several pieces of one curve joined into one edge, its history over `[body]`. `None` where
/// there is no such rim, or its pieces are not one curve (a corner between two of them).
fn whole_rims(body: &Body, at: &[Vec3]) -> Result<Option<Body>> {
    let r = crate::native::shared_brep_record(body)?;
    let Ok(picked) = off_seams(&r, body.size(), at).and_then(|at| picked_edges(&r, body.size(), &at)) else { return Ok(None) };
    let mut joints: BTreeSet<usize> = BTreeSet::new();
    for (e, f) in picked {
        joints.extend(joints_round_a_rim(&r, f, e)?);
    }
    if joints.is_empty() || joints.len() > solidcore_ops::stitch::MAX_JOINS {
        return Ok(None);
    }
    let joined = crate::guard("Extend", || joined_in(body, &joints.into_iter().collect::<Vec<_>>()))?;
    let Ok((record, edit)) = joined else { return Ok(None) };
    crate::record::body_from_ops_edit(record, edit, &BTreeSet::new(), body).map(Some)
}

/// The vertices between the pieces of the rim edge `e` of face `f` is on, where the rim runs from
/// a seam of the face all the way round and back to that seam; none for any other edge.
fn joints_round_a_rim(r: &brep::Brep, f: usize, e: usize) -> Result<Vec<usize>> {
    let (edges, i) = in_outer_loop(r, f, e)?;
    // The loop from the picked edge on, once round.
    let round: Vec<&brep::OrientedEdge> = edges.iter().cycle().skip(i).take(edges.len()).collect();
    let on_rim = |u: &&brep::OrientedEdge| r.edges.get(u.edge as usize).is_some_and(on_an_outline);
    let after = round.iter().take_while(|u| on_rim(u)).count();
    let before = round.iter().rev().take_while(|u| on_rim(u)).count();
    let ends_on = |u: Option<&&brep::OrientedEdge>| u.map(|u| u.edge);
    // No seam at all, or two different edges bounding the rim: it does not run round to itself.
    if after == round.len() || ends_on(round.get(after)) != ends_on(round.iter().rev().nth(before)) {
        return Ok(Vec::new());
    }
    // Every piece but the last, in the rim's own order, ends at a joint.
    let pieces = round.iter().skip(round.len() - before).chain(round.iter().take(after));
    let count = (before + after).saturating_sub(1);
    pieces.take(count).map(|u| ends(r, u).map(|[_, to]| to as usize)).collect()
}

/// [`extend_surface`], and the faces of the target body whose surfaces, extended, cut the
/// extension (up to a whole body smaller than the extension or beside it, [`past_the_body`]; none
/// otherwise). `beside` says what it does where it meets none of that body's faces.
fn extend_picked(
    body: &Body,
    at: &[Vec3],
    opts: &ExtendOptions,
    beside: Beside,
    onto: Option<&Body>,
    notes: &mut Vec<ExtendNote>,
) -> Result<(Body, StoppedBy)> {
    body.require_brep("extend")?;
    if at.is_empty() {
        return Err(KernelError::Invalid("pick the edges to extend".into()));
    }
    if at.len() > MAX_PICKS {
        return Err(KernelError::Invalid("too many edges picked".into()));
    }
    if at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("an edge point is not finite".into()));
    }
    match opts.limit {
        ExtendLimit::Distance(d) if !d.is_finite() || d == 0.0 => {
            return Err(KernelError::Invalid(
                "the extension distance must be a number other than zero (a negative one pulls the edges back into their face)".into(),
            ));
        }
        ExtendLimit::Distance(d) if d.abs() > MAX_DISTANCE => {
            return Err(KernelError::Invalid(format!("the extension distance must be at most {MAX_DISTANCE} mm either way")));
        }
        ExtendLimit::Bounds if opts.mode != ExtendMode::Natural => {
            return Err(KernelError::Invalid("only a natural extension goes back to the surface's bounds".into()));
        }
        ExtendLimit::UpToBody(_) if !matches!(opts.mode, ExtendMode::Natural | ExtendMode::Law) => {
            return Err(KernelError::Invalid("not supported yet: a tangent or curvature extension up to a whole body (pick a face of it)".into()));
        }
        ExtendLimit::EachOther if opts.mode == ExtendMode::Law => {
            return Err(KernelError::Invalid(
                "extending at each other continues each face in its own surface (natural, tangent or curvature): a law extension builds a new strip off the edges".into(),
            ));
        }
        _ => {}
    }
    // A direction stands instead of the angle, which is not read then.
    if opts.mode == ExtendMode::Law && opts.direction.is_none() && ruling_angle(opts.angle).is_none() {
        return Err(KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()));
    }
    // Two picks, counted before any is looked for on the body.
    if let ExtendLimit::EachOther = opts.limit
        && at.len() != 2
    {
        return Err(two_edges());
    }
    if opts.face.is_some() && opts.mode != ExtendMode::Law {
        return Err(KernelError::Invalid("a reference face belongs to an Angle extension".into()));
    }
    if (opts.direction.is_some() || opts.corners != RuledCorners::Mitre) && opts.mode != ExtendMode::Law {
        return Err(KernelError::Invalid("round corners and a direction belong to an Angle extension".into()));
    }
    let record = crate::native::shared_brep_record(body)?;
    let at = &off_seams(&record, body.size(), at)?;
    // A negative distance pulls the edges back into their face, whatever the continuation (the
    // face only shrinks within its surface).
    if let ExtendLimit::Distance(d) = opts.limit
        && d < 0.0
    {
        return pulled_back(body, &record, at, -d, opts.mode).map(alone);
    }
    if let ExtendLimit::EachOther = opts.limit {
        // The usual refusals: edges between two faces, edges of holes.
        let picked = picked_edges(&record, body.size(), at)?;
        return each_other(body, &picked, opts.mode).map(alone);
    }
    if opts.mode == ExtendMode::Law {
        let rule = law_rulings(opts)?;
        return match law_picks(&record, body.size(), at)? {
            // Edges between two faces: the strips stand alone (#35407).
            LawPicks::Between(edges) => {
                let picks = law_chains(&record, at, &edges)?;
                reference_faces(body, &record, &picks, opts.face)?;
                let strip = law_between(body, &record, &picks, &rule, opts)?;
                notes.push(ExtendNote::StandsAlone);
                // Along a direction the strip takes nothing from the face.
                if opts.face.is_none() && opts.direction.is_none() {
                    notes.extend(face_taken(body, &record, &edges.iter().copied().collect())?);
                }
                Ok(alone(strip))
            }
            // The usual refusal: edges of holes.
            LawPicks::Boundary(picked) => {
                let edges: Vec<usize> = picked.iter().map(|(e, _)| *e).collect();
                reference_face(body, &record, &edges.iter().copied().collect(), opts.face)?;
                let picks = law_chains(&record, at, &edges)?;
                // A boundary edge has only the one face beside it.
                law_on_boundary(body, &record, &picks, &Ruled { face: None, ..rule }, opts.limit, beside)
            }
        };
    }
    // A plane's straight edges pushed out with their neighbours lengthened: the exact planar
    // extension (what designs saved before the other modes build).
    if let (ExtendMode::Natural, ExtendLimit::Distance(d), true) = (opts.mode, opts.limit, opts.neighbours)
        && plain_planar(&record)
    {
        return crate::surfaces::extend(body, at, d).map(alone);
    }
    let picked = picked_edges(&record, body.size(), at)?;
    // Resolve the whole rim on the original sheet, before one_face moves any of its arcs.
    // At a join both arcs move, so there is no unselected neighbour to lengthen.
    if let (ExtendMode::Natural, ExtendLimit::Distance(d)) = (opts.mode, opts.limit)
        && whole_outer_rim(&record, &picked)
    {
        let form = body.ops_body_result("extend", || KernelError::Invalid("extend requires a surface body".into()))?;
        let (sheet, order) = &*form;
        if let Some((grown, history)) =
            solidcore_ops::extend::extend_circular_rim_with_history(sheet, order, d).map_err(|e| crate::body::ops_failure("extend", e))?
        {
            return record::body_from_ops_edit(grown, history, &BTreeSet::new(), body).map(alone);
        }
    }
    let out = match opts.limit {
        ExtendLimit::Bounds => {
            let faces: BTreeSet<usize> = picked.iter().map(|(_, f)| *f).collect();
            back_to_bounds(body, &faces.into_iter().collect::<Vec<_>>(), notes).map(alone)
        }
        // Not returned early: a tangent refusal is taken below.
        ExtendLimit::Distance(d) => {
            continued(body, at, &picked, d, opts.mode, true).map_err(KernelError::from).and_then(|(out, grown, free, said, grew)| {
                crosses_nothing_now(&out, &free)?;
                if body.face_count() == 1 {
                    let moved: Vec<(usize, usize)> = grown.iter().flat_map(|(f, edges)| edges.iter().map(|e| (*e, *f))).collect();
                    notes.extend(runs_back_through_nothing(body, &out, &moved, opts.mode, halts)?);
                }
                notes.extend(grown_faces_run_back_through_nothing(&grew, opts.mode)?);
                notes.extend(said);
                Ok(alone(out))
            })
        }
        ExtendLimit::UpTo(tool) => up_to(body, at, &picked, tool, opts.mode, onto).map(alone),
        ExtendLimit::UpToBody(target) => up_to_body(body, at, &picked, (target, beside), opts.mode),
        // Taken above.
        ExtendLimit::EachOther => each_other(body, &picked, opts.mode).map(alone),
    };
    match out {
        // Tangent off an edge trimmed within a curved surface, which solidcore does not grow on
        // the surface ([`tangent_run_off`]).
        Err(KernelError::Invalid(m)) if opts.mode == ExtendMode::Tangent && m.contains(solidcore_ops::extend::FLAT_RUN_OFF_OF_A_TRIMMED_EDGE) => {
            tangent_run_off(body, at, &record, &picked, opts, &m, notes)
        }
        out => out,
    }
}

/// The flat run-off of a tangent extension off `picked` edges trimmed within a curved surface,
/// which solidcore refused to grow on the surface with `refused`
/// ([`solidcore_ops::extend::FLAT_RUN_OFF_OF_A_TRIMMED_EDGE`]), tried in turn:
/// 1. where the surface is straight across the picked edges ([`straight_across`]: a cylinder's
///    arc moved along its rulings), the trim grown along it, which is the flat run-off itself: one
///    face, as natural grows it;
/// 2. where it bends across them, the flat run-off built from the edges themselves: the law strip
///    at 0° (tangent to the surface, square to the edge), sewn on: one strip for each chain of the
///    picked edges, as a sheet's two opposite ends are two chains (#38598);
/// 3. where no such strip can be built (strips off a corner whose far edges don't meet), the trim
///    grown along the surface, as it was before tangent ran off flat, so a design that built then
///    still builds: [`ExtendNote::TangentFollowsSurface`] says it bends.
///
/// Only a distance or a plane or face to reach (`opts.limit`) gets here; another limit is
/// refused with `refused`. What the growth along the surface says (a distance met at the side's
/// middle only) goes into `notes` too.
fn tangent_run_off(
    body: &Body,
    at: &[Vec3],
    record: &brep::Brep,
    picked: &[(usize, usize)],
    opts: &ExtendOptions,
    refused: &str,
    notes: &mut Vec<ExtendNote>,
) -> Result<(Body, StoppedBy)> {
    let reach = match opts.limit {
        ExtendLimit::Distance(d) => d,
        _ => body.size().max(1e-6) * REACH,
    };
    let grown = |notes: &mut Vec<ExtendNote>| match opts.limit {
        ExtendLimit::Distance(d) => {
            continued(body, at, picked, d, ExtendMode::Natural, true).map_err(KernelError::from).and_then(|(out, _, free, said, _)| {
                crosses_nothing_now(&out, &free)?;
                notes.extend(said);
                Ok(alone(out))
            })
        }
        ExtendLimit::UpTo(tool) => up_to(body, at, picked, tool, ExtendMode::Natural, None).map(alone),
        _ => Err(KernelError::Invalid(refused.to_owned())),
    };
    if straight_across(record, picked, reach, far_tolerance(body.size(), reach))? {
        return grown(notes);
    }
    flat_off_each_chain(body, at, record, picked, opts.limit).map(alone).or_else(|_| {
        let out = grown(notes)?;
        notes.push(ExtendNote::TangentFollowsSurface);
        Ok(out)
    })
}

/// Stations along each picked edge where [`straight_across`] reads the surface's bending.
const STRAIGHT_SAMPLES: usize = 16;

/// Whether each picked edge's face is straight square to the edge however far the run goes, by
/// the form of its surface, not by how much it bends at the edge (a surface flat at the edge may
/// curve past it): at every one of [`STRAIGHT_SAMPLES`] + 1 stations along the edge, the line
/// square to the edge in the tangent plane is a straight line of the surface
/// ([`solidcore_ops::eval_surface::ExactSurface::straight_square_to`]: a plane; a cylinder, a
/// cone or a spline straight one way, its edge square to those rulings), tilted from it by no
/// more than would move the end of a run of `reach` by `tol`. Such a surface continued naturally
/// along those lines is the flat run-off itself. A station that cannot be read is taken as
/// bending.
fn straight_across(r: &brep::Brep, picked: &[(usize, usize)], reach: f64, tol: f64) -> Result<bool> {
    use solidcore_ops::eval_surface::ExactSurface;
    let tilt = tol / reach.max(tol).max(1e-12);
    for &(e, f) in picked {
        let edge = record_edge(r, e)?;
        let face = r.faces.get(f).ok_or_else(|| failed("topology", format!("no face {f}")))?;
        let Ok(curve) = ExactCurve::read(edge.parameters()) else { return Ok(false) };
        let Ok(surface) = ExactSurface::new(face.parameters()) else { return Ok(false) };
        for i in 0..=STRAIGHT_SAMPLES {
            let fraction = i as f64 / STRAIGHT_SAMPLES as f64;
            let straight =
                curve.at(edge.interval, fraction).is_some_and(|(p, along)| surface.straight_square_to(p, along, tol.max(1e-9) * 1e3, tilt));
            if !straight {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// An extension that extended no face of a target body.
fn alone(out: Body) -> (Body, StoppedBy) {
    (out, StoppedBy::default())
}

/// Whether `face` lies on a plane.
fn is_flat(face: &brep::Face) -> bool {
    matches!(face.surface, brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. })
}

/// One planar face, one loop of straight edges: what [`crate::surfaces::extend`] takes.
fn plain_planar(record: &brep::Brep) -> bool {
    let [face] = record.faces.as_slice() else { return false };
    let [brep::Loop::Edges { edges }] = face.loops.as_slice() else { return false };
    is_flat(face) && edges.iter().all(|u| record.edges.get(u.edge as usize).is_some_and(|e| matches!(e.curve, brep::Curve::Line { .. })))
}

/// All edges of one planar face's outer loop, with more than one edge. A repeated pick
/// cannot stand in for an unpicked edge. The kernel checks whether the loop is circular.
fn whole_outer_rim(record: &brep::Brep, picked: &[(usize, usize)]) -> bool {
    let [face] = record.faces.as_slice() else { return false };
    let Some(brep::Loop::Edges { edges }) = face.loops.first() else { return false };
    if edges.len() < 2 || picked.len() < edges.len() || !matches!(face.surface, brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. }) {
        return false;
    }
    let selected: BTreeSet<_> = picked.iter().map(|&(e, _)| e).collect();
    selected.len() == edges.len() && edges.iter().all(|u| selected.contains(&(u.edge as usize)))
}

/// Each record edge's curve.
fn edge_curves(record: &brep::Brep) -> Result<Vec<ExactCurve>> {
    record
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| ExactCurve::read(e.parameters()).map_err(|err| KernelError::Failed(format!("extend: edge {i}'s curve: {err}"))))
        .collect()
}

/// Whether `e` is an edge an extension can grow: one face's, on its outer loop (its first).
fn on_an_outline(e: &brep::Edge) -> bool {
    matches!(e.uses.as_slice(), [only] if only.r#loop == 0)
}

/// The picks `at`, one moved where it is at a point where an edge that can't be extended and an
/// outline edge both end (where a full cylinder's seam meets its rim, [r, 0, h]), and
/// [`picked_edges`] would take the first of them or a rim that closes on itself there: to the
/// middle of that outline edge, so that every later pick from the point finds it. An Angle
/// strip ([`ExtendMode::Law`]) leaves an edge between two faces too: that one is picked along its
/// middle, not at such a point.
pub(crate) fn off_seams(record: &brep::Brep, size: f64, at: &[Vec3]) -> Result<Vec<Vec3>> {
    let on = size * 1e-9 + 1e-9;
    let curves = edge_curves(record)?;
    let mut out = at.to_vec();
    for p in &mut out {
        let Some((d, taken)) = nearest_rim_edge(record, *p, size * 0.05 + 1e-6) else { continue };
        let ends_here = |(e, c): (&brep::Edge, &ExactCurve)| e.interval.into_iter().filter_map(|t| c.point(t)).any(|q| q.dist(*p) <= on);
        // Only a pick at an end moves: one along an edge's middle is on it. A closed rim moves
        // too where an edge that can't be extended ends on it: a later pick there can take that one.
        let seam_ends_here = || record.edges.iter().zip(&curves).any(|(e, c)| !on_an_outline(e) && ends_here((e, c)));
        let at_a_seam = record
            .edges
            .get(taken)
            .zip(curves.get(taken))
            .is_some_and(|(e, c)| ends_here((e, c)) && (!on_an_outline(e) || (e.vertices[0] == e.vertices[1] && seam_ends_here())));
        if d > on || !at_a_seam {
            continue;
        }
        let rim = record.edges.iter().zip(&curves).position(|(e, c)| on_an_outline(e) && ends_here((e, c)));
        if let Some(rim) = rim {
            *p = edge_middle(record, rim)?;
        }
    }
    Ok(out)
}

/// The boundary edges the points pick, each with its face: the edge each point picks
/// ([`edges_at`]). An edge two faces share, or one of a hole, is refused.
pub(crate) fn picked_edges(record: &brep::Brep, size: f64, at: &[Vec3]) -> Result<Vec<(usize, usize)>> {
    on_the_boundary(record, &edges_at(record, size, at)?)
}

/// The record edge each point picks: the edge nearest it ([`nearest_rim_edge`]), within a
/// twentieth of the body's size, whatever faces lie beside it.
fn edges_at(record: &brep::Brep, size: f64, at: &[Vec3]) -> Result<Vec<usize>> {
    let reach = size * 0.05 + 1e-6;
    at.iter().map(|p| nearest_rim_edge(record, *p, reach).map(|(_, i)| i).ok_or_else(|| KernelError::Invalid(format!("no edge at {p}")))).collect()
}

/// The picked `edges`, each with its face: an edge two faces share, or one of a hole, is refused.
fn on_the_boundary(record: &brep::Brep, edges: &[usize]) -> Result<Vec<(usize, usize)>> {
    let mut picked = Vec::with_capacity(edges.len());
    for &index in edges {
        let edge = record_edge(record, index)?;
        let [only] = edge.uses.as_slice() else {
            return Err(KernelError::Invalid("an edge between two faces can't be extended: pick edges on the surface's boundary".into()));
        };
        // A face's first loop is its outer one (as SMLib keeps them).
        if only.r#loop != 0 {
            return Err(KernelError::Invalid("not supported yet: extending an edge of a hole (Untrim takes holes away)".into()));
        }
        picked.push((index, only.face as usize));
    }
    Ok(picked)
}

/// The picks `at` on a one-face `body`, as the kernel's own nearest-edge pick ([`one_face`]) is to
/// read them. That pick can take the face's seam where [`picked_edges`] took a rim: at the corner
/// the two share, where the last digit decides, or a little way off it along the seam. A pick no
/// farther from a seam than from the outline edge nearest it (the kernel's closest points) is
/// moved to that outline edge's middle; any other finds an outline edge by itself and stays.
fn past_seams(body: &Body, at: &[Vec3]) -> Result<Vec<Vec3>> {
    let r = body.record();
    // An edge the one face uses twice is a seam.
    let is_seam = |e: &brep::Edge| e.uses.len() > 1;
    let form = if r.edges.iter().any(is_seam) { body.ops_body() } else { None };
    let Some(form) = form else { return Ok(at.to_vec()) };
    let (ops, order) = &*form;
    let on = body.size() * 1e-9 + 1e-9;
    let mut out = at.to_vec();
    for p in &mut out {
        let mut seam = f64::INFINITY;
        let mut outline: Option<(f64, usize)> = None;
        for (i, e) in r.edges.iter().enumerate() {
            let Some(c) = ops.edge_closest_point(order, i, [p.x, p.y, p.z]).map_err(|err| crate::body::ops_failure("pick", err))? else { continue };
            if is_seam(e) {
                seam = seam.min(c.distance);
            } else if on_an_outline(e) && outline.is_none_or(|(d, _)| c.distance < d) {
                outline = Some((c.distance, i));
            }
        }
        if let Some((d, e)) = outline
            && seam <= d + on
        {
            *p = edge_middle(r, e)?;
        }
    }
    Ok(out)
}

/// The faces of `body` continued `distance` past the picked edges (`at`, which `picked` names
/// with their faces), as `mode` says, and the faces that grew. One face is extended by SMLib
/// ([`one_face`]); a body of several grows face by face ([`grown`] says which past which edges),
/// each face extended alone and the faces that shared edges sewn back together, each the face it
/// was. Where grown faces meet at a corner (a side two of them share at the ends of their grown
/// edges), each moves as far as solidcore's corner solve says ([`corner_distances`]: farther
/// than `distance` for a trimmed face whose edge would meet the side short of its neighbour's),
/// so both end on one point of it; a corner of faces that grow their surfaces past their boxes'
/// sides keeps `distance`, as before. Faces whose lengthened sides part (no longer one edge) are
/// refused.
///
/// A side lengthened across a crease onto a face that does not grow ([`Along`]) runs on along
/// that face's edge: the face's side and the edge running on from it are joined into one first
/// ([`rest_pieces`], before any face is extended; where they do not run on as one, the crease is
/// refused as it always was), the sewing splits that edge where the side now ends
/// ([`crate::surfaces::sheet_of_split`]), and [`sewn_along`] checks the result. Only for an
/// extension by its own distance (`exact`): one built long to be trimmed back to a target would
/// run past that face's edge before it is trimmed, and is refused as not supported yet.
///
/// A single face extended by its own distance (`exact`) meets it all along the side
/// ([`Measure::AllAlong`]), saying where it could not ([`ExtendNote`]); one built long to be
/// trimmed back ([`Measure::ToTarget`]), and each of several faces, meets its length at the
/// middle of its side ([`Measure::AtMiddle`]), with no note.
///
/// A side that runs on free past a corner of the face beside it ([`grown`]) is sewn to that face
/// along its first part, its edge split where the corner lies on it; the part past the corner is
/// one new edge. Those faces (of `body`) come third: the caller checks them, as it keeps them
/// ([`crosses_nothing_now`]). A side run along a face's edge and another run on free past a
/// corner in one extension are not supported yet.
///
/// Fifth, for an extension by its own distance (`exact`) of a body of several faces, each face
/// grown, alone, as it was and as it is now ([`Grew`]): the caller tests each against itself
/// ([`runs_back_through_nothing`]), as it does a one-face body (#35119). None for one face, nor
/// for one built long to be trimmed back (what is kept of it is not known yet).
///
/// The faces that grew come with the edges each grew past. In the history of an extension built
/// long to be trimmed back, each of those edges moved out is the edge it was, by the tag the kernel
/// carries through the extension ([`sides_ending_on`] reads it): one face's history names every edge so,
/// and of several faces the sewing follows these.
///
/// Before anything is built, a distance that would take the sheet round a cylinder onto its own
/// far side is refused ([`within_a_turn`]).
fn continued(
    body: &Body,
    at: &[Vec3],
    picked: &[(usize, usize)],
    distance: f64,
    mode: ExtendMode,
    exact: bool,
) -> Attempted<(Body, GrownPast, BTreeSet<usize>, Vec<ExtendNote>, Vec<Grew>)> {
    if body.face_count() == 1 {
        // The face grows once past an edge, however many picks are on it: the picks are taken one
        // after another below, and a second one would grow the edge already moved again.
        let mut taken = BTreeSet::new();
        let at: Vec<Vec3> = at.iter().enumerate().filter(|(i, _)| picked.get(*i).is_none_or(|(e, _)| taken.insert(*e))).map(|(_, p)| *p).collect();
        let at = at.as_slice();
        if mode == ExtendMode::Natural {
            within_a_turn(body, at, distance)?;
        }
        // one built long to be trimmed back to a target is measured at the middle, as before:
        // the target, not the length, sets where it ends
        let measure = if exact { Measure::AllAlong } else { Measure::ToTarget };
        let (out, notes, moved) =
            one_face(body, &past_seams(body, at)?, distance, mode, measure, false).map_err(|r| if exact { r } else { together(r, picked) })?;
        // the edges the extension moved, not `picked`: at a corner the two can name different ones
        let past = moved.unwrap_or_else(|| picked.iter().map(|(e, _)| *e).collect());
        return Ok((out, BTreeMap::from([(0, past)]), BTreeSet::new(), notes, Vec::new()));
    }
    let r = body.record();
    let Grown { faces: grow, along, crease: mut first, free } = grown(body, r, picked)?;
    if mode == ExtendMode::Natural {
        // every edge that grows, not only those picked: across a smooth split they grow too
        within_a_turn(body, &grown_middles(r, picked, &grow)?, distance)?;
    }
    if let (Some(c), true) = (first, along.is_empty()) {
        return Err(crease(c.side, c.cont).into());
    }
    // The faces that do not grow first, in every group, so that a crease is refused before any
    // face is extended, naming the first in `grown`'s order that fails.
    let groups = connected_faces(r);
    let mut rests = Vec::with_capacity(groups.len());
    for faces in &groups {
        let rest: Vec<(usize, bool)> = faces.iter().filter(|f| !grow.contains_key(f)).map(|f| (*f, false)).collect();
        rests.push(if rest.is_empty() { Vec::new() } else { rest_pieces(r, &rest, &along, &mut first)? });
    }
    if let Some(c) = first {
        return Err(crease(c.side, c.cont).into());
    }
    if !along.is_empty() && !exact {
        return Err(KernelError::Invalid(
            "not supported yet: extending up to a target along part of an edge of the face next to it (extend it by a distance)".into(),
        )
        .into());
    }
    if !along.is_empty() && !free.is_empty() {
        return Err(KernelError::Invalid(
            "not supported yet: one side running on along an edge of the face next to it and another running on free past a corner (extend them one at a time)".into(),
        )
        .into());
    }
    let distances = if has_corner(r, &grow)? { corner_distances(body, r, &grow, distance, mode)? } else { BTreeMap::new() };
    // Try extending and sewing without keeping side splits first, matching `main` so multi-face
    // bodies that already sew cleanly (such as a cylinder wall with a lid) keep their exact face
    // order and face names. Retry with `keep_side_splits = true` only when the faces part or the
    // edge count comes up short (#34349).
    let attempt = |keep_side_splits: bool| -> std::result::Result<(Body, GrownPast, BTreeSet<usize>, Vec<ExtendNote>, Vec<Grew>), (Refusal, bool)> {
        let mut shells = Vec::new();
        // Each grown face may add edges of its own (a neighbour kept and a piece carried on beside
        // it); every edge the body had stays one edge, each side two faces shared shared again.
        // A neighbour the moved edge ran along to its other end is one fewer.
        let mut edges_now = body.edge_count();
        // the ends of the sides two grown faces share where each kept the side and added a piece of
        // its own past it: by (side, its vertex there), the faces that did
        let mut past: BTreeMap<(usize, u32), BTreeSet<usize>> = BTreeMap::new();
        let mut grew = Vec::new();
        for (faces, kept) in groups.iter().zip(rests.iter()) {
            let mut pieces = Vec::new();
            // The moved edges of each of those pieces, named as the edges they were.
            let mut moved: Vec<Followed> = Vec::new();
            for (&f, edges) in grow.iter().filter(|(f, _)| faces.contains(f)) {
                let alone = crate::surfaces::taken(body, r, &[(f, false)]).map_err(|e| (e.into(), false))?;
                let points = edges.iter().map(|e| edge_middle(r, *e)).collect::<Result<Vec<_>>>().map_err(|e| (e.into(), false))?;
                // measured at the side's middle: the sides then run on as the surfaces' own
                // parameter lines, where `grown` and the corner solve find them
                let measure = if exact { Measure::AtMiddle } else { Measure::ToTarget };
                let extended = |keep_side_splits: bool| match distances.get(&f) {
                    // a face moved on to meet its neighbour at a corner: refused as too far, it is
                    // refused at the distance asked, naming no distance of its own to build at
                    Some(&d) => one_face(&alone, &points, d, mode, measure, keep_side_splits).map_err(|r| match r {
                        Refusal::TooFar { at, why, .. } => Refusal::TooFar { at, distance, why, largest: None },
                        r => r,
                    }),
                    None => one_face(&alone, &points, distance, mode, measure, keep_side_splits)
                        .map_err(|r| if exact { r } else { together(r, &edges.iter().map(|e| (*e, f)).collect::<Vec<_>>()) }),
                };
                let (longer, ..) = extended(keep_side_splits).map_err(|e| (e, false))?;
                let mut count = longer.edge_count();
                if !keep_side_splits && count < alone.edge_count() {
                    // Fewer because a neighbour is gone, or because the pieces of a side were joined
                    // (#34349)? Joined pieces are not gone: the sewing splits the side again, or the
                    // faces part and the retry keeps them. With its splits kept the face has only
                    // the edges that are gone fewer.
                    count = match extended(true) {
                        Ok((kept, ..)) => kept.edge_count(),
                        Err(e) if crate::watch::cancelled() => return Err((e, false)),
                        Err(_) => alone.edge_count(),
                    };
                }
                edges_now = (edges_now + count).saturating_sub(alone.edge_count());
                for &e in edges {
                    for (side, at) in next_to(r, f, e).map_err(|e| (e.into(), false))? {
                        let shared = record_edge(r, side).map_err(|e| (e.into(), false))?.uses.len() == 2;
                        if shared && keeps_corner(r, at, &longer, &alone).map_err(|e| (e.into(), false))? {
                            past.entry((side, at)).or_default().insert(f);
                        }
                    }
                }
                if !exact {
                    let named = record::after(longer.clone(), &alone, &record::counts(&[body]));
                    let mut sides = Followed::new();
                    for &edge in edges {
                        for now in edges_from(&named, &BTreeSet::from([edge])).map_err(|e| (e.into(), false))? {
                            sides.entry(now).or_default().push(EdgeOrigin::Edge { operand: 0, edge });
                        }
                    }
                    moved.push(sides);
                }
                pieces.push((longer.record().clone(), vec![record::from_face(0, f, Change::Modified)]));
                // The face's own edges it grew past, picked on it alone as `one_face` picked them. The
                // sewing below moves no face, so `longer` is the face as the result keeps it. Where
                // they cannot be picked the face cannot be tested, which the caller says.
                if exact {
                    let picked = picked_edges(alone.record(), alone.size(), &points);
                    grew.push(Grew { was: alone, now: longer, picked });
                }
            }
            pieces.extend(kept.iter().cloned());
            shells.push((pieces, moved));
        }
        // Two faces that grow along a side they share (a tube split round, its arcs) each add the
        // piece past it, and the sewing makes one edge of the two.
        let twice = past.values().filter(|faces| faces.len() > 1).count();
        let edges_now = edges_now.saturating_sub(twice);
        // Only faces that shared an edge are sewn together: an extension that reaches another part
        // of the body leaves the two as they are, each face its own.
        if !free.is_empty() {
            // A side running on free past a corner is longer than the edge it was sewn along: it is
            // split where the corner lies on it, then sewn.
            let tol = 10.0 * body.tolerance();
            let (joined, moved) = shells_sewn(shells, Some(tol)).map_err(|e| (e.into(), true))?;
            let out = sheet_of_following(joined, &moved, false, &[body]).map_err(|e| (e.into(), true))?;
            // Each side running on free past a corner adds the one edge past that corner, besides
            // those a grown face adds of its own.
            if (out.face_count(), out.edge_count()) != (body.face_count(), edges_now + free.len()) {
                return Err((parted().into(), true));
            }
            return Ok((out, grow.clone(), free.iter().map(|(f, _, _)| *f).collect(), Vec::new(), grew));
        }
        if along.is_empty() {
            // One shell is sewn in place; of several, each is sewn first, then all put in one body.
            let sewn = match shells.pop() {
                Some((pieces, moved)) if shells.is_empty() => sheet_of_following(pieces, &moved, true, &[body]),
                last => {
                    shells.extend(last);
                    shells_sewn(shells, None).and_then(|(joined, moved)| sheet_of_following(joined, &moved, false, &[body]))
                }
            };
            let out = sewn.map_err(|e| (e.into(), true))?;
            if (out.face_count(), out.edge_count()) != (body.face_count(), edges_now) {
                return Err((parted().into(), true));
            }
            return Ok((out, grow.clone(), BTreeSet::new(), Vec::new(), grew));
        }
        let (out, splits) = if shells.len() == 1 {
            let pieces = shells.into_iter().flat_map(|(pieces, _)| pieces).collect();
            crate::surfaces::sheet_of_split(pieces, &[], &[body], 0.0).map_err(|e| (e.into(), true))?
        } else {
            let (mut joined, mut splits) = (Vec::new(), Vec::new());
            for (pieces, _) in shells {
                if pieces.len() > 1 {
                    let (piece, _, made) = crate::surfaces::sewn_split(pieces, &[], 0.0).map_err(|e| (e.into(), true))?;
                    joined.push(piece);
                    splits.extend(made);
                } else {
                    joined.extend(pieces);
                }
            }
            (crate::surfaces::sheet_of(joined, false, &[body]).map_err(|e| (e.into(), true))?, splits)
        };
        sewn_along(body, &out, &along, &grow, &splits).map_err(|e| (e.into(), true))?;
        Ok((out, grow.clone(), BTreeSet::new(), Vec::new(), grew))
    };
    match attempt(false) {
        Ok(res) => Ok(res),
        Err((first_err, retryable)) => {
            if retryable && !crate::watch::cancelled() {
                match attempt(true) {
                    Ok(res) => return Ok(res),
                    Err((retry_err, _)) if crate::watch::cancelled() => return Err(retry_err),
                    Err(_) => {}
                }
            }
            Err(first_err)
        }
    }
}

/// The faces that grew ([`continued`]), by their index in the body, each with the body's edges it
/// grew past.
type GrownPast = BTreeMap<usize, BTreeSet<usize>>;

/// Faces to sew, each with its history, and the edges followed of each ([`Followed`]).
type Pieces = (Vec<(brep::Brep, Vec<FaceProv>)>, Vec<Followed>);

/// Each shell of several pieces sewn into one, split first within `split` when given
/// ([`sewn_following`]); a shell of one piece as it is.
fn shells_sewn(shells: Vec<Pieces>, split: Option<f64>) -> Result<Pieces> {
    let (mut joined, mut followed) = (Vec::new(), Vec::new());
    for (mut pieces, mut moved) in shells {
        if pieces.len() > 1 {
            let (piece, edges) = sewn_following(pieces, &moved, split)?;
            joined.push(piece);
            followed.push(edges);
        } else if let Some(piece) = pieces.pop() {
            joined.push(piece);
            followed.push(moved.pop().unwrap_or_default());
        }
    }
    Ok((joined, followed))
}

/// The edges of `now` that come from the edges `was` of the body it was made from, by its history
/// (none for no edges asked).
fn edges_from(now: &Body, was: &BTreeSet<usize>) -> Result<BTreeSet<usize>> {
    if was.is_empty() {
        return Ok(BTreeSet::new());
    }
    let history = now.history().ok_or_else(|| failed("extend", "the extension has no history"))?;
    let from = |o: &EdgeOrigin| matches!(o, EdgeOrigin::Edge { operand: 0, edge } if was.contains(edge));
    Ok(history.edges.iter().enumerate().filter(|(_, e)| e.origins.iter().any(from)).map(|(i, _)| i).collect())
}

/// The moved sides of `long` (`body` with its faces `grown` continued) with an end on `body`, the
/// surface as it was: the edges grown past, moved out, told by where they come from and not by where
/// they lie ([`continued`]), each with the straight edges that carry it on past its ends. Such a side
/// ends on the side beside it (at an inside corner). Neither a
/// corner the extension added ([`added_corners`]) nor an edge apart from the surface
/// ([`keeps_far_edge`]) tells whether a cut keeps part of it, so it is followed through the cut: it
/// is cut off where no edge kept comes from it ([`edges_from`]). An end that stays where the side
/// ended before, at a cone's apex or a pole it turns about, is not on the side beside it.
fn sides_ending_on(body: &Body, long: &Body, grown: &GrownPast) -> Result<BTreeSet<usize>> {
    Ok(ended_on(body, long, grown)?.into_values().flatten().collect())
}

/// [`sides_ending_on`] by the edge of `body` each such side was.
fn ended_on(body: &Body, long: &Body, grown: &GrownPast) -> Result<BTreeMap<usize, BTreeSet<usize>>> {
    let on = near_the_surface(body).max(far_tolerance(body.size(), long.size()));
    let same = on_tolerance(long, body);
    let (r, before) = (long.record(), body.record());
    let at = |r: &brep::Brep, v: u32| r.vertices.get(v as usize).map(|w| w.point).ok_or_else(|| failed("cut back", format!("no vertex {v}")));
    let mut out = BTreeMap::new();
    for e in grown.values().flatten().copied().collect::<BTreeSet<_>>() {
        let old = record_edge(before, e)?.vertices.iter().map(|v| at(before, *v)).collect::<Result<Vec<_>>>()?;
        // (the moved edge, and the straight ones that carry it on past its ends)
        let side = edges_from(long, &BTreeSet::from([e]))?;
        for v in side.iter().map(|s| Ok(record_edge(r, *s)?.vertices)).collect::<Result<Vec<_>>>()?.concat() {
            let p = at(r, v)?;
            let mut apart = true;
            for o in &old {
                apart &= solidcore_ops::measure::point_distance(p, *o).map_err(|e| crate::body::ops_failure("cut back", e))?.value > same;
            }
            if apart && !body.faces_within(Vec3::new(p[0], p[1], p[2]), on)?.is_empty() {
                out.insert(e, side.clone());
            }
        }
    }
    Ok(out)
}

/// How near a corner of an extension of `body` must lie to it to be one of its own.
fn near_the_surface(body: &Body) -> f64 {
    body.size().max(1e-6) * 1e-3
}

/// Whether the grown face `longer` still has a vertex where vertex `at` of `r` was: the side that
/// ended there was kept and a piece carried on beside it, not lengthened as one edge. `alone` is
/// the face before it grew.
fn keeps_corner(r: &brep::Brep, at: u32, longer: &Body, alone: &Body) -> Result<bool> {
    let p = r.vertices.get(at as usize).map(|v| v.point).ok_or_else(|| failed("extend", format!("no vertex {at}")))?;
    let tol = on_tolerance(longer, alone);
    Ok(longer.record().vertices.iter().any(|v| v.point.iter().zip(p).all(|(a, b)| (a - b).abs() <= tol)))
}

/// How much shorter an extension that came round onto the sheet is built again
/// ([`continued_open`]): this share of its length at least,
const OPEN_BY: f64 = 1e-3;
/// this many times what tells its far end from the sheet ([`far_tolerance`]), as the gap round a
/// cone is narrower at the thin end than at the middle, where it is measured,
const OPEN_TOLERANCES: f64 = 50.0;
/// and this share of its length at most.
const OPEN_BY_AT_MOST: f64 = 0.1;
/// How many times as wide the gap is tried next where a sheet does not build with it. A face
/// beside others needs one that grows with its radius: 0.063 at radius 10, 0.204 at 100.
const WIDER: f64 = 4.0;

/// The refusal `r` of one face extended past `picked` (edge, face), for the search for a length
/// ([`searched`]). Past several edges the kernel grows one after the other, so the distance it names
/// is the room the last has once the others are `distance` out: no limit of the length they all can
/// go, and below zero where the others took more than there is. It is not handed on then: the search
/// halves its way to a length that builds (#41326).
fn together(r: Refusal, picked: &[(usize, usize)]) -> Refusal {
    let several = picked.iter().map(|(e, _)| *e).collect::<BTreeSet<_>>().len() > 1;
    match r {
        Refusal::TooFar { at, distance, why, .. } if several => Refusal::TooFar { at, distance, why, largest: None },
        r => r,
    }
}

/// [`continued`] for an extension built `length` long to be cut back at a target, its far end
/// kept off the sheet. The search for the length ([`searched`]) tries the longest the kernel
/// names, which round a cylinder, a cone, a sphere or a torus is all the turn the sheet leaves
/// open: there the far end closes on the sheet's other side. The target crosses such a tube twice,
/// and the piece past the second crossing hangs on to the sheet by that side: it was kept as well,
/// and nothing told that the far end was still there, as it lies on an edge of the sheet (#41326).
/// So an extension that came round ([`came_round`]) is built again a little shorter ([`OPEN_BY`]),
/// far enough from the sheet for [`keeps_far_edge`], and shorter still ([`WIDER`]) where that does
/// not build: the faces of a sheet of several part where the far end comes too near one of them.
/// One of several faces that does not build at `length` itself is tried shorter for that reason
/// too, and refused as it was where that does not help. A target met only in that gap is not
/// reached.
fn continued_open(
    body: &Body,
    at: &[Vec3],
    picked: &[(usize, usize)],
    length: f64,
    mode: ExtendMode,
) -> Attempted<(Body, GrownPast, BTreeSet<usize>, Vec<ExtendNote>, Vec<Grew>)> {
    let widest = length * OPEN_BY_AT_MOST;
    let mut gap = (length * OPEN_BY).max(OPEN_TOLERANCES * far_tolerance(body.size(), length)).min(widest);
    let refused = match continued(body, at, picked, length, mode, false) {
        Ok(long) if !came_round(long.0.record(), body.record()) => return Ok(long),
        Ok(_) => None,
        Err(r) if r.halts() || too_long(&r) || mode != ExtendMode::Natural || body.face_count() == 1 => return Err(r),
        Err(r) => Some(r),
    };
    loop {
        match continued(body, at, picked, length - gap, mode, false) {
            Ok(open) => return Ok(open),
            Err(r) if r.halts() => return Err(r),
            Err(r) if gap >= widest => return Err(refused.unwrap_or(r)),
            Err(_) => gap = (gap * WIDER).min(widest),
        }
    }
}

/// Whether the extension `long` of the sheet `body` closed on it: more often than on the sheet
/// does a side of a face lie on another one ([`joins`]), or on another side of the same face, a
/// seam. The second is told on its own: a face beside others that closes on itself comes off the
/// face it shared that side with, so one join is gained and one lost.
fn came_round(long: &brep::Brep, body: &brep::Brep) -> bool {
    joins(long) > joins(body) || seams(long) > seams(body)
}

/// How often a side of a face of `r` lies on another side, of the same face or the next: once
/// where two faces share an edge or a tube has its seam. (A shared edge that got a corner on it
/// counts twice, and is as good open.)
fn joins(r: &brep::Brep) -> usize {
    r.edges.iter().map(|e| e.uses.len().saturating_sub(1)).sum()
}

/// How many edges of `r` one face uses more than once: its seams.
fn seams(r: &brep::Brep) -> usize {
    r.edges.iter().filter(|e| e.uses.iter().enumerate().any(|(i, u)| e.uses.iter().take(i).any(|v| v.face == u.face))).count()
}

/// Refuses `distance` where the edges of `body` nearest `at`, continued naturally, would wrap
/// round their cylinder past a full turn onto the sheet itself: solidcore's room to a turn, read
/// off the sheet's own boundary before anything is built (#38414). `at` names every edge that
/// grows, as the extension picks it: for one face the picks themselves, which [`one_face`] hands
/// to the same picker; for several the middles of the edges [`grown`] finds
/// ([`grown_middles`]). The refusal names the distance that fits where all of them build at it. A
/// face that is all of a surface less than a turn round is refused by that surface's own limit as
/// it is extended; a flat run-off leaves the cylinder and has none, so only a natural extension
/// asks this.
fn within_a_turn(body: &Body, at: &[Vec3], distance: f64) -> Attempted<()> {
    let points: Vec<[f64; 3]> = at.iter().map(|p| [p.x, p.y, p.z]).collect();
    let reach = body.size() * 0.05 + 1e-6;
    let (sb, _) = smlib_body_ordered(body)?;
    let room = sb.extend_room_to_a_turn(&points, reach).map_err(|e| failed("extend", e))?;
    match room {
        Some(room) if distance > room.limit => {
            Err(Refusal::TooFar { at: at.get(room.pick).copied(), distance, why: ExtendRefusal::OverATurn, largest: room.builds })
        }
        _ => Ok(()),
    }
}

/// The middle of every edge that grows: the `picked` ones (edge, face) first, so that a refusal
/// points at one of them where it can, then those that grow with them ([`grown`]).
fn grown_middles(r: &brep::Brep, picked: &[(usize, usize)], grow: &BTreeMap<usize, BTreeSet<usize>>) -> Result<Vec<Vec3>> {
    let mut seen = BTreeSet::new();
    let edges = picked.iter().map(|(e, _)| *e).chain(grow.values().flatten().copied());
    edges.filter(|e| seen.insert(*e)).map(|e| edge_middle(r, e)).collect()
}

/// A face of a body of several, extended alone by [`continued`]: `was`, the face as it was (a
/// body of that one face), `now`, it extended (one face, as the result keeps it), and `picked`,
/// the edges of `was` it grew past with its face (0), as [`picked_edges`] gives them, or why
/// they could not be picked.
struct Grew {
    was: Body,
    now: Body,
    picked: Result<Vec<(usize, usize)>>,
}

/// Whether two faces `grow` names meet at a corner: a side one grows along at the end of its
/// grown edge that the other shares, the other's edge there grown too.
fn has_corner(r: &brep::Brep, grow: &BTreeMap<usize, BTreeSet<usize>>) -> Result<bool> {
    for (&f, edges) in grow {
        for &e in edges {
            for (side, at) in next_to(r, f, e)? {
                let other = match record_edge(r, side)?.uses.as_slice() {
                    [a, b] => [a.face, b.face].into_iter().map(|g| g as usize).find(|g| *g != f),
                    _ => None,
                };
                let Some(g) = other else { continue };
                let Some(theirs) = grow.get(&g) else { continue };
                if theirs.contains(&continuing(r, g, side, at)?) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// How far each face `grow` names moves past its grown edges so that faces meeting at a corner
/// end on one point of the side they share: solidcore's corner solve (solidcraft-smlib's
/// `extend_distances_at_corners`, solidcore's `trim_extend::corner`), the distance or farther
/// for a trimmed face that moves on to meet its neighbour. By face; a face missing moves
/// `distance`.
fn corner_distances(
    body: &Body,
    r: &brep::Brep,
    grow: &BTreeMap<usize, BTreeSet<usize>>,
    distance: f64,
    mode: ExtendMode,
) -> Attempted<BTreeMap<usize, f64>> {
    let how = match mode {
        ExtendMode::Natural => Continuation::Natural,
        // As each face is built ([`one_face`]): the corner is solved for the flat run-off.
        ExtendMode::Tangent => Continuation::Ruled,
        ExtendMode::Curvature => Continuation::Curvature,
        ExtendMode::Law => return Err(failed("extend", "a law extension is built from its edges, not by SMLib's continuation").into()),
    };
    let mut faces = Vec::new();
    let mut points = Vec::new();
    for (&f, edges) in grow {
        for &e in edges {
            let p = edge_middle(r, e)?;
            faces.push(f);
            points.push([p.x, p.y, p.z]);
        }
    }
    let reach = body.size() * 0.05 + 1e-6;
    let (sb, _) = smlib_body_ordered(body)?;
    let moved = sb.extend_distances_at_corners(&points, reach, distance, how).map_err(|e| match e {
        // a face's surface too far for the distance: typed, as one face's is ([`one_face`]),
        // at the faces' edges together, naming no distance (the faces move on by their own)
        solidcraft_smlib::Error::ExtendTooFar { why, .. } => Refusal::TooFar { at: None, distance, why, largest: None },
        solidcraft_smlib::Error::Unported(why) => {
            KernelError::Invalid(format!("the extended faces can't meet at their corner: {why} (not supported yet)")).into()
        }
        solidcraft_smlib::Error::NotExact => KernelError::Invalid(format!(
            "the extended faces can't be made to meet exactly at their corner {distance} mm out: a face's moved edge or its corner can't be found to the kernel's tolerance"
        ))
        .into(),
        e => failed("extend", e).into(),
    })?;
    let mut out: BTreeMap<usize, f64> = BTreeMap::new();
    for (f, d) in faces.into_iter().zip(moved) {
        let at = out.entry(f).or_insert(d);
        *at = at.max(d);
    }
    Ok(out)
}

/// The refusal of faces whose lengthened sides part.
fn parted() -> KernelError {
    KernelError::Invalid(
        "the extended faces part along the sides they lengthen: their extensions don't meet again (extend each face on its own)".into(),
    )
}

/// The refusal of a side lengthened along a crease (edge `side`) onto a face that does not grow
/// past its edge `cont` continuing the grown one.
fn crease(side: usize, cont: usize) -> KernelError {
    KernelError::Invalid(format!(
        "extending the edge lengthens its face along edge {side}, a crease with the face next to it: pick that face's edge {cont} too"
    ))
}

/// A face's faces with their histories, as [`crate::surfaces::sheet_of`] takes them.
pub(crate) type Piece = (brep::Brep, Vec<FaceProv>);

/// The faces `rest` of `r` (each with whether to turn it over) as one piece, each face kept.
pub(crate) fn kept_piece(r: &brep::Brep, rest: &[(usize, bool)]) -> Result<Piece> {
    let c = Parts::of(r, rest)?.canonical()?;
    let kept = c
        .faces
        .iter()
        .map(|p| rest.get(*p).map(|(f, _)| record::from_face(0, *f, Change::Kept)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failed("sew", "a face of the rest of the body is missing"))?;
    Ok((c.brep, kept))
}

/// The faces `rest` of `r` (those of one group that do not grow) as the pieces to sew back, each
/// face kept: one piece, as before, unless a lengthened side runs on along part of an edge of
/// some of them (`along`). Those faces are then a piece of their own, with each such side and
/// the edge running on from it joined into one edge ([`join_along`]; the side is free in the
/// piece, the face that grows being left out of it), so that the sewing splits it again where
/// the side now ends; the rest of them stay a piece as they are. Where a side and its edge do not
/// run on as one, the crease is noted in `first`, the first in [`grown`]'s order kept, and no
/// piece of those faces is given.
fn rest_pieces(r: &brep::Brep, rest: &[(usize, bool)], along: &[Along], first: &mut Option<Crease>) -> Result<Vec<Piece>> {
    let here: Vec<&Along> = along.iter().filter(|a| rest.iter().any(|(f, _)| *f == a.neighbour)).collect();
    if here.is_empty() {
        return Ok(vec![kept_piece(r, rest)?]);
    }
    let (beside, others): (Vec<(usize, bool)>, Vec<(usize, bool)>) = rest.iter().copied().partition(|(f, _)| here.iter().any(|a| a.neighbour == *f));
    let mut pieces = Vec::with_capacity(2);
    if !others.is_empty() {
        pieces.push(kept_piece(r, &others)?);
    }
    let (piece, kept) = kept_piece(r, &beside)?;
    match join_along(r, piece, &kept, &here)? {
        Ok(joined) => pieces.push(joined),
        Err(c) => {
            if first.is_none_or(|f| c.order < f.order) {
                *first = Some(c);
            }
        }
    }
    Ok(pieces)
}

/// Whether two points are the same to the bit: a vertex copied, not computed.
fn same_point(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
}

/// The piece `piece` (faces of `r` with the histories `kept`) with each side of `along` and the
/// edge running on from it joined into one edge at the side's end (solidcore's
/// [`solidcore_ops::stitch::join_edges_at`]), and each face's history; or the crease of the
/// first side, in [`grown`]'s order, whose edges are not joined there (they turn, a third edge
/// meets them, they are two curves rather than one running on, or joining them would grow a
/// tolerance; of the first [`NAMED_CREASES`] sides, else the first side).
fn join_along(r: &brep::Brep, piece: brep::Brep, kept: &[FaceProv], along: &[&Along]) -> Result<std::result::Result<Piece, Crease>> {
    let mut sides: Vec<(&Along, usize)> = Vec::with_capacity(along.len());
    for a in along {
        let p = r.vertices.get(a.at as usize).map(|v| v.point).ok_or_else(|| failed("sew", format!("no vertex {}", a.at)))?;
        let v = piece
            .vertices
            .iter()
            .position(|x| same_point(x.point, p))
            .ok_or_else(|| failed("sew", format!("vertex {} is missing from the faces beside the extension", a.at)))?;
        sides.push((*a, v));
    }
    sides.sort_by_key(|(a, _)| a.order);
    let mut vertices: Vec<usize> = Vec::with_capacity(sides.len());
    for (_, v) in &sides {
        if !vertices.contains(v) {
            vertices.push(*v);
        }
    }
    if vertices.len() > solidcore_ops::stitch::MAX_JOINS {
        return Err(KernelError::Invalid("too many sides run along the faces next to them".into()));
    }
    let Ok((record, edit)) = joined_at(&piece, &vertices)? else {
        // Which side's edges are not joined: the first alone that is not, of the first
        // `NAMED_CREASES` (or, where each of those is joined alone, the first).
        for (a, v) in sides.iter().take(NAMED_CREASES) {
            if joined_at(&piece, &[*v])?.is_err() {
                return Ok(Err(a.crease()));
            }
        }
        return match sides.first() {
            Some((a, _)) => Ok(Err(a.crease())),
            None => Err(failed("sew", "no side to join")),
        };
    };
    Ok(Ok((record, joined_faces(&edit, kept)?)))
}

/// The histories of the faces of a piece whose edges were joined ([`joined_at`]'s `edit`), each
/// the one it had in the piece (`kept`).
fn joined_faces(edit: &solidcore_ops::history::History, kept: &[FaceProv]) -> Result<Vec<FaceProv>> {
    edit.faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [solidcore_ops::history::FaceOrigin::Face(i)] => kept.get(*i).cloned(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| joining("a face beside the extension is no longer the face it was"))
}

/// The most sides [`join_along`] tries one at a time to name the crease: each try is a round
/// trip of the piece through solidcore.
const NAMED_CREASES: usize = 16;

/// What [`joined_at`] gives: the joined record and the edit's history, or `Err(())` where
/// solidcore does not join the edges.
type Joined = std::result::Result<(brep::Brep, solidcore_ops::history::History), ()>;

/// `piece` with the two edges at each of its record's `vertices` joined, and the edit's history;
/// `Err(())` where solidcore does not join them (or cannot take the piece).
fn joined_at(piece: &brep::Brep, vertices: &[usize]) -> Result<Joined> {
    crate::guard("Extend", || joined_in(&Body::from_record(piece.clone())?, vertices))
}

/// [`joined_at`] on `body`, the piece made a body. A piece solidcore-ops cannot convert is an
/// error of its own, split as [`join_refusal`] splits the join's: a kernel defect converting it
/// is [`KernelError::Internal`], a cancelled, re-entered or out-of-fuel conversion or a refused
/// record fails the extension ([`Body::ops_body_result`]). The join never ran, so none is the
/// crease; only the join's own refusal is.
fn joined_in(body: &Body, vertices: &[usize]) -> Result<Joined> {
    let form = body.ops_body_result(JOINING, || joining("the piece has no exact form"))?;
    let (ops, order) = &*form;
    match solidcore_ops::stitch::join_edges_at(ops, order, vertices) {
        Ok((joined, edit)) => {
            let (record, _) = joined.to_record().map_err(|e| crate::body::ops_failure(JOINING, e))?;
            Ok(Ok((record, edit)))
        }
        Err(e) => join_refusal(e).map(Err),
    }
}

/// [`joined_at`]'s answer to the join's error: a geometric refusal is the crease (`Ok`); any other
/// fails the extension as [`crate::body::ops_failure`] types it, a cancelled or out-of-fuel join
/// [`KernelError::Stopped`] and a kernel defect [`KernelError::Internal`], so the caller tells
/// them from a modelling failure.
fn join_refusal(e: solidcore_ops::Error) -> Result<()> {
    match e {
        e @ (solidcore_ops::Error::Internal(_)
        | solidcore_ops::Error::Cancelled
        | solidcore_ops::Error::Reentered
        | solidcore_ops::Error::OutOfFuel { .. }) => Err(crate::body::ops_failure(JOINING, e)),
        _ => Ok(()),
    }
}

/// What an error of [`joined_at`] names.
const JOINING: &str = "extend: joining the edges beside the extension";

/// A failure joining the edges beside an extension.
fn joining(e: &str) -> KernelError {
    KernelError::Failed(format!("{JOINING}: {e}"))
}

/// The points of the vertices of face `f` of `r`, as stored.
fn face_points(r: &brep::Brep, f: usize) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for l in r.faces.get(f).map(|face| face.loops.as_slice()).unwrap_or_default() {
        let vertices: Vec<u32> = match l {
            brep::Loop::Edges { edges } => edges.iter().filter_map(|u| r.edges.get(u.edge as usize)).flat_map(|e| e.vertices).collect(),
            brep::Loop::Vertex { vertex } => vec![*vertex],
        };
        out.extend(vertices.into_iter().filter_map(|v| r.vertices.get(v as usize)).map(|v| v.point));
    }
    out
}

/// `out` (the faces of `body`, those of `grow` extended, sewn back with the edges split where
/// another piece's vertex lies inside them, `splits`) checked for each side `along` names,
/// lengthened along part of an edge of the face next to it:
/// - the faces are those of `body`;
/// - the grown face and the face next to it share an edge: else the side left that face's edge;
/// - no edge of a grown face was split, but at one of that face's own vertices (a vertex its
///   extension left out, put back where another face meets it): else the side ran on past the
///   end of that face's edge (or past a vertex on it where another edge meets it);
/// - the edges two faces share are as many as before: fewer, and extensions parted; more, and
///   one met a face it did not share an edge with.
fn sewn_along(body: &Body, out: &Body, along: &[Along], grow: &BTreeMap<usize, BTreeSet<usize>>, splits: &[crate::surfaces::Split]) -> Result<()> {
    if out.face_count() != body.face_count() {
        return Err(parted());
    }
    let history = out.history().ok_or_else(|| failed("sew", "the extended faces can't be told apart"))?;
    let now = |f: usize| {
        history
            .faces
            .iter()
            .position(|h| h.origins.contains(&FaceOrigin::Face { operand: 0, face: f }))
            .ok_or_else(|| failed("sew", format!("face {f} is missing from the extended body")))
    };
    let (r, o) = (body.record(), out.record());
    for a in along {
        let (f, g) = (now(a.face)?, now(a.neighbour)?);
        let shared = o.edges.iter().any(|e| e.uses.iter().any(|u| u.face as usize == f) && e.uses.iter().any(|u| u.face as usize == g));
        if !shared {
            return Err(KernelError::Invalid(format!(
                "the extension leaves the face next to it: lengthened, edge {} runs off that face's edge {} instead of along it",
                a.side, a.cont
            )));
        }
    }
    for split in splits {
        for &f in split.faces.iter().filter(|f| grow.contains_key(*f)) {
            if face_points(r, f).into_iter().any(|p| same_point(p, split.at)) {
                continue;
            }
            return Err(match along.iter().find(|a| a.face == f) {
                Some(a) => KernelError::Invalid(format!(
                    "the extension runs past the end of the face next to it: lengthened, edge {} runs on past the end of that face's edge {}, or past a vertex on it where another edge meets it (extend it at most to there)",
                    a.side, a.cont
                )),
                None => parted(),
            });
        }
    }
    let sewn = |b: &brep::Brep| b.edges.iter().filter(|e| e.uses.len() == 2).count();
    match sewn(o).cmp(&sewn(r)) {
        std::cmp::Ordering::Less => Err(parted()),
        std::cmp::Ordering::Greater => Err(KernelError::Invalid(
            "not supported yet: the extension meets a face it shared no edge with, besides the one it runs along (extend it less)".into(),
        )),
        std::cmp::Ordering::Equal => Ok(()),
    }
}

/// The faces of `r` in the groups that shared edges connect, each in face order.
pub(crate) fn connected_faces(r: &brep::Brep) -> Vec<Vec<usize>> {
    connected_without(r, &[])
}

/// [`connected_faces`] with the faces `out` taken out, each a group of its own: what is left of
/// the sheet's groups between them.
fn connected_without(r: &brep::Brep, out: &[usize]) -> Vec<Vec<usize>> {
    let mut group: Vec<usize> = (0..r.faces.len()).collect();
    for e in &r.edges {
        let mut uses = e.uses.iter().map(|u| u.face as usize).filter(|f| !out.contains(f));
        let Some(first) = uses.next() else { continue };
        for other in uses {
            let (Some(&keep), Some(&gone)) = (group.get(first), group.get(other)) else { continue };
            for g in group.iter_mut().filter(|g| **g == gone) {
                *g = keep;
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (f, g) in group.into_iter().enumerate() {
        out.entry(g).or_default().push(f);
    }
    out.into_values().collect()
}

/// A side that a growing face lengthens across a crease onto a face that does not grow: the side
/// may run on along that face's edge past its end ([`grown`], [`continued`]).
#[derive(Clone, Copy, Debug)]
struct Along {
    /// Where it comes among the creased sides, in [`grown`]'s order.
    order: usize,
    /// The face that grows.
    face: usize,
    /// The side it lengthens, an edge it shares with `neighbour`.
    side: usize,
    /// The face next to it, which does not grow.
    neighbour: usize,
    /// The neighbour's edge that meets the side at `at`, round its outer loop.
    cont: usize,
    /// The vertex where the side ends, which the extension moves on along `cont`.
    at: u32,
}

impl Along {
    fn crease(&self) -> Crease {
        Crease { order: self.order, side: self.side, cont: self.cont }
    }
}

/// A creased side that refuses the extension: where it comes in [`grown`]'s order, the side, and
/// the edge of the face next to it that would have to grow too ([`crease`]).
#[derive(Clone, Copy, Debug)]
struct Crease {
    order: usize,
    side: usize,
    cont: usize,
}

/// What [`grown`] finds: the boundary edges each face grows past (by face), the sides lengthened
/// along a crease onto a face that does not grow, the first crease onto a face that grows but not
/// past the edge continuing the grown one, and the sides that run on free past a corner of the
/// face beside them (face, side, the corner's record vertex): one side free at both its ends is
/// two.
struct Grown {
    faces: BTreeMap<usize, BTreeSet<usize>>,
    along: Vec<Along>,
    crease: Option<Crease>,
    free: BTreeSet<(usize, usize, u32)>,
}

/// The boundary edges each face grows past (by face): the `picked` ones (edge, face), and those
/// that continue a grown edge across a side it lengthens onto a face meeting its own tangent
/// there (solidcore's exact test, [`crate::blend::smooth_joins`]). A side lengthening along a
/// crease onto a face that grows, but not past the edge continuing the grown one, is a crease
/// that refuses the extension (it would run past that face). Onto a face that does not grow at
/// all it is an [`Along`]: whether the side can run on along that face's edge is told when the
/// faces are sewn back ([`continued`]), and refused as the crease where it can't.
///
/// The face beside a side can't grow past its edge continuing the grown one when that edge lies
/// between it and another face (a base whose next edge carries a second strip). There the face
/// grows alone and its side runs on free past the corner, when the two meet at a crease and the
/// continuation leaves every face round the corner ([`runs_free`]); a tangent neighbour, which
/// would have to grow with it, is refused, and so is a second face grown past an edge ending at
/// that corner (the two extensions would cross: that is two faces extended at each other).
fn grown(body: &Body, r: &brep::Brep, picked: &[(usize, usize)]) -> Result<Grown> {
    let mut smooth: BTreeMap<usize, bool> = BTreeMap::new();
    let mut grow: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    let mut free: BTreeSet<(usize, usize, u32)> = BTreeSet::new();
    let mut todo = picked.to_vec();
    // (face, the face next to it, its edge that must grow, the creased side between, the vertex
    // where the side ends): checked once all have grown.
    let mut creased = Vec::new();
    let mut count = 0usize;
    while let Some((e, f)) = todo.pop() {
        if !grow.entry(f).or_default().insert(e) {
            continue;
        }
        count += 1;
        if count > MAX_PICKS {
            return Err(KernelError::Invalid("too many edges to extend".into()));
        }
        for (side, at) in next_to(r, f, e)? {
            let uses = &record_edge(r, side)?.uses;
            let other = match uses.as_slice() {
                [_] => continue,
                [a, b] => [a.face, b.face].into_iter().map(|g| g as usize).find(|g| *g != f),
                _ => return Err(KernelError::Invalid(format!("not supported yet: extending along edge {side}, which more than two faces share"))),
            };
            // A seam: the face lengthens along it on both sides at once.
            let Some(g) = other else { continue };
            let cont = continuing(r, g, side, at)?;
            let is_smooth = match smooth.get(&side) {
                Some(&known) => known,
                None => {
                    let known = crate::blend::smooth_joins(body, &[side])?.first().copied().unwrap_or(false);
                    *smooth.entry(side).or_insert(known)
                }
            };
            // `g` goes on past the corner into an edge it shares with another face: it can't grow
            // there, so the face grows alone, its side running on free.
            if !matches!(record_edge(r, cont)?.uses.as_slice(), [only] if only.r#loop == 0) {
                if is_smooth {
                    return Err(KernelError::Invalid(format!(
                        "not supported yet: extending past edge {e}, whose face runs on tangent into the face next to it along edge {side}: that face would grow with it, past its edge {cont}, which lies between two faces"
                    )));
                }
                runs_free(body, e, side, f, at)?;
                free.insert((f, side, at));
                continue;
            }
            if is_smooth {
                todo.push((cont, g));
            } else {
                creased.push((f, g, cont, side, at));
            }
        }
    }
    let (mut along, mut crease) = (Vec::new(), None);
    for (order, (f, g, cont, side, at)) in creased.into_iter().enumerate() {
        match grow.get(&g) {
            Some(edges) if edges.contains(&cont) => {}
            Some(_) => {
                crease.get_or_insert(Crease { order, side, cont });
            }
            None => along.push(Along { order, face: f, side, neighbour: g, cont, at }),
        }
    }
    for &(f, side, at) in &free {
        for (&g, edges) in &grow {
            if g == f {
                continue;
            }
            for &e in edges {
                if record_edge(r, e)?.vertices.contains(&at) {
                    return Err(KernelError::Invalid(format!(
                        "extending past edge {e} as well grows two faces past the corner where side {side} runs on free: their extensions would cross there (extend the two at each other: up_to \"each_other\")"
                    )));
                }
            }
        }
    }
    Ok(Grown { faces: grow, along, crease, free })
}

/// The faces that share an edge with face `f` of `r`.
pub(crate) fn neighbours(r: &brep::Brep, f: usize) -> BTreeSet<usize> {
    r.edges
        .iter()
        .filter(|e| e.uses.iter().any(|u| u.face as usize == f))
        .flat_map(|e| e.uses.iter().map(|u| u.face as usize))
        .filter(|g| *g != f)
        .collect()
}

/// Refuses `piece` (face `f` of `body`, grown or cut alone) where it crosses a face of `body`, but
/// those in `skip`, or ends on it: SMLib's imprint of each by the other ([`meet`]) makes an edge
/// wherever they meet. A face that shares an edge with `f` is refused only where they meet off
/// the edges they share ([`meets_off_shared`]); at the corners its sides run past it is read
/// too ([`runs_free`]).
fn crosses_nothing(body: &Body, r: &brep::Brep, f: usize, piece: &Body, skip: &[usize]) -> Result<()> {
    match crossed_face(body, r, f, piece, skip, 0.0)? {
        Some((h, _)) => Err(KernelError::Invalid(format!("the extended face would cross face {h} of the surface"))),
        None => Ok(()),
    }
}

/// The first face of `body` (record `r`), but those in `skip`, that `piece` (made from its face
/// `f`) crosses or ends on, as [`crosses_nothing`] tells it, and `true`; where there is none, the first
/// that `piece` meets in a curve not proved to lie on the edges `f` shares with it nor off them, and
/// `false`. `reach` is how near the edges `f` shares the piece's own may run and still be those edges
/// ([`meets_off_shared`]).
pub(crate) fn crossed_face(body: &Body, r: &brep::Brep, f: usize, piece: &Body, skip: &[usize], reach: f64) -> Result<Option<(usize, bool)>> {
    let near = neighbours(r, f);
    let mut unproved = None;
    for h in 0..r.faces.len() {
        if h == f || skip.contains(&h) {
            continue;
        }
        let crosses = if near.contains(&h) {
            meets_off_shared(piece, body, h, &shared_edges(r, f, h), reach)?
        } else {
            Some(meet(piece, None, body, Some(&[h]))?)
        };
        match crosses {
            Some(false) => {}
            Some(true) => return Ok(Some((h, true))),
            None => unproved = unproved.or(Some((h, false))),
        }
    }
    Ok(unproved)
}

/// The edges of `r` faces `f` and `g` both use.
pub(crate) fn shared_edges(r: &brep::Brep, f: usize, g: usize) -> Vec<usize> {
    let uses = |e: &brep::Edge, x: usize| e.uses.iter().any(|u| u.face as usize == x);
    r.edges.iter().enumerate().filter(|(_, e)| uses(e, f) && uses(e, g)).map(|(i, _)| i).collect()
}

/// How an edge runs against some edges of a body, within a distance ([`runs_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RunsOn {
    /// On one of them over its whole interval, proved.
    On,
    /// Not on any one of them: a point of it is farther than that from each.
    Off,
    /// Neither was shown.
    Unproved,
}

/// Points of an edge read for one that lies off the others ([`runs_on`]).
const OFF_STATIONS: usize = 8;

/// How `e` (an edge of any record) runs against the edges `shared` of `body`, within `tol`. On one
/// of them where it is the very curve of it over a part of its interval (as an edge is that a
/// sewing left as it was, or split), or where solidcore proves it. That proof answers `false` both
/// for a curve that leaves the edge and for one it cannot prove in the halvings it allows itself,
/// which a long curved edge needs more of even against itself: a point farther than `tol` from every
/// one of `shared` tells the two apart.
pub(crate) fn runs_on(body: &Body, shared: &[usize], e: &brep::Edge, tol: f64) -> Result<RunsOn> {
    let r = body.record();
    let edges = shared.iter().map(|s| record_edge(r, *s)).collect::<Result<Vec<_>>>()?;
    let part_of = |s: &brep::Edge| s.parameters() == e.parameters() && s.interval[0] <= e.interval[0] && e.interval[1] <= s.interval[1];
    if edges.iter().any(|s| part_of(s)) {
        return Ok(RunsOn::On);
    }
    let form = body.ops_body().ok_or_else(|| failed("shared edge", "the surface has no solidcore form"))?;
    let (ops, order) = &*form;
    if ops.curve_on_edges(order, shared, e.parameters(), e.interval, tol).map_err(|err| crate::body::ops_failure("shared edge", err))? {
        return Ok(RunsOn::On);
    }
    let Ok(own) = ExactCurve::read(e.parameters()) else {
        return Ok(RunsOn::Unproved);
    };
    // Whether `p` is farther than `tol` from each of the edges, by solidcore's own closest points. One
    // that is not found, or fails, shows nothing.
    let clear = |p: Vec3| -> Result<bool> {
        for s in shared {
            match ops.edge_closest_point(order, *s, [p.x, p.y, p.z]) {
                Ok(Some(near)) if near.distance > tol => {}
                Err(err) if crate::body::ops_stopped(&err) => return Err(crate::body::ops_failure("shared edge", err)),
                _ => return Ok(false),
            }
        }
        Ok(true)
    };
    let [a, b] = e.interval;
    let mut off = false;
    for k in 0..=OFF_STATIONS {
        if let Some(p) = own.point(a + (b - a) * k as f64 / OFF_STATIONS as f64)
            && clear(p)?
        {
            off = true;
            break;
        }
    }
    Ok(if off { RunsOn::Off } else { RunsOn::Unproved })
}

/// Whether `piece` meets face `g` of `body`, a face it is sewn to along `body`'s edges `shared`,
/// anywhere but along those edges: SMLib's imprint each way, less every meeting curve that lies on
/// one of `shared` over its whole interval ([`runs_on`], within [`on_tolerance`], or `reach` where the
/// piece was built to be sewn along them from farther off than that); `None` where that is shown of
/// some curve neither way, and of none that it leaves them. The imprint splits
/// curves at the operands' edge boundaries. A side run on past a corner and back into another
/// part of the face it stands on (the far arm of a U) meets it off the edges they share.
pub(crate) fn meets_off_shared(piece: &Body, body: &Body, g: usize, shared: &[usize], reach: f64) -> Result<Option<bool>> {
    let [cut_piece, cut_body] = crate::intersection::imprinted_both_ways(piece, body, g);
    let met = [cut_piece?, cut_body?];
    if met.iter().all(Option::is_none) {
        return Ok(Some(false));
    }
    let tol = on_tolerance(piece, body).max(reach);
    let mut proved = true;
    for (cut, indices) in met.into_iter().flatten() {
        for i in indices {
            let e = cut.record().edges.get(i).ok_or_else(|| failed("crossing", "the imprint edge is missing"))?;
            match runs_on(body, shared, e, tol)? {
                RunsOn::On => {}
                RunsOn::Off => return Ok(Some(true)),
                RunsOn::Unproved => proved = false,
            }
        }
    }
    Ok(proved.then_some(false))
}

/// Whether `a` (or its faces `a_face`) and `b` (or its faces `b_face`) meet anywhere their own
/// edges don't already: SMLib's imprint of each by the other. One way alone misses a side of the one lying inside a
/// face of the other: the curve where they meet is that side, an edge the one imprinted already
/// had, while in the other it is new.
fn meet(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>) -> Result<bool> {
    Ok(crate::intersection::has_meeting_edges(a, a_face, b, b_face)? || crate::intersection::has_meeting_edges(b, b_face, a, a_face)?)
}

/// Refuses `out` (a body extended, its history over the body it was) where a face made from one
/// of the faces in `free` (those with a side run on free past a corner, [`grown`]) crosses another
/// face of `out`, or ends on it ([`face_crossed`]): read on the result as kept, each face at its
/// final size, those grown with it included, after any trim back to a target.
fn crosses_nothing_now(out: &Body, free: &BTreeSet<usize>) -> Result<()> {
    match face_crossed(out, free)? {
        Some(g) => Err(KernelError::Invalid(format!("the extended face would cross face {g} of the surface"))),
        None => Ok(()),
    }
}

/// The first face of `out` that a face of it made from one of the faces `from` (faces of the one
/// body its history is over) crosses or ends on: SMLib's imprint of each face by the other
/// ([`meet`]); for a face it shares edges with, off those edges ([`meets_off_shared`]).
pub(crate) fn face_crossed(out: &Body, from: &BTreeSet<usize>) -> Result<Option<usize>> {
    if from.is_empty() {
        return Ok(None);
    }
    let h = out.history().ok_or_else(|| failed("crossing", "the result has no history"))?;
    let o = out.record();
    for (i, fp) in h.faces.iter().enumerate() {
        if !matches!(fp.origins.as_slice(), [FaceOrigin::Face { operand: 0, face }] if from.contains(face)) {
            continue;
        }
        let piece = crate::surfaces::taken(out, o, &[(i, false)])?;
        let near = neighbours(o, i);
        for g in (0..o.faces.len()).filter(|g| *g != i) {
            let crosses = if near.contains(&g) {
                meets_off_shared(&piece, out, g, &shared_edges(o, i, g), 0.0)? != Some(false)
            } else {
                meet(&piece, None, out, Some(&[g]))?
            };
            if crosses {
                return Ok(Some(g));
            }
        }
    }
    Ok(None)
}

/// Refuses `out` (`body`, one face, continued past its edges `picked` as `mode` says) where the
/// extension runs back through the face it continues (#34464). The result is still one face, so
/// [`crosses_nothing_now`] has no other face to test it against; on a body of several faces it
/// tests a face against the others only, so each face grown is tested here too, alone as it was
/// against itself extended ([`Grew`], #35119). Yet a continuation can pass through the face as
/// it was: a sheet that hooks back across its own flat Tangent run-off. The extended
/// face is split along the picked edges as they were ([`extension_pieces`]); each piece of the
/// extension is tested against `body`'s face off the picked edges, along which it continues the
/// face ([`crosses_the_face`]), whether or not another piece could be ([`crossing_in_any`]);
/// where the extended face can't be split there, it is read whole ([`crosses_on_grid`]), which may find a crossing but
/// proves none absent. A plane's continuation, and an analytic surface's natural one,
/// stay on the surface, which never passes through itself: neither is split, nor is any
/// continuation found on the face's analytic surface (a cylinder's Tangent one along its
/// rulings): those need no check and say nothing. Where the test cannot be made (a split
/// refused), the result stands as it did, that being no proof of a crossing, and says so
/// ([`ExtendNote::SelfCrossingUnchecked`], [`crossing_verdict`]). A stop, or what `halts` says
/// ends the work, still ends it where no crossing was found: on a one-face body [`halts`] (the kernel failing inside too, as
/// since #34728); on a face of several [`was_stopped`] alone, so a check the kernel failed in
/// leaves the face built as before #35119, with the note.
fn runs_back_through_nothing(
    body: &Body,
    out: &Body,
    picked: &[(usize, usize)],
    mode: ExtendMode,
    halts: fn(&KernelError) -> bool,
) -> Result<Option<ExtendNote>> {
    // A lemon (a turned barrel's side, #34092) had no analytic surface before it was read as a
    // torus, and it meets the torus's outer sheet on the axis: it is checked as it was then.
    let was = crate::face_surface(body, 0).filter(|s| !s.is_lemon());
    match &was {
        Some(crate::FaceSurface::Plane { .. }) => return Ok(None),
        Some(_) if mode == ExtendMode::Natural => return Ok(None),
        _ => {}
    }
    // A continuation that stayed on the face's analytic surface (a cylinder's along its rulings,
    // in any mode) is that surface, which never passes through itself.
    if let (Some(was), Some(now)) = (&was, crate::face_surface(out, 0))
        && crate::same_surface(was, &now, on_tolerance(out, body), &out.outline_bounds())
    {
        return Ok(None);
    }
    let edges: Vec<usize> = picked.iter().map(|(e, _)| *e).collect::<BTreeSet<_>>().into_iter().collect();
    let crosses = match extension_pieces(body, out, &edges) {
        Ok(pieces) => crossing_in_any(pieces.iter().map(|piece| crosses_the_face(piece, body))),
        // No piece to test: the whole extended face is read against the face as it was. Its part
        // on that face lies along it, which is no crossing.
        Err(e) => crossing_in_any(std::iter::once(Err(e)).chain(std::iter::once_with(|| crosses_on_grid(out, body)))),
    };
    crossing_verdict(crosses, halts)
}

/// What `reads`, each of one part of an extension, say together, whatever order they come in: a
/// crossing found in any of them is one, whatever became of the others, since a part that could
/// not be read proves nothing of them. With none found, a part that could not be read leaves the
/// whole undecided, by its failure: a call out of its allowance ([`KernelError::Stopped`]) before
/// the kernel failing inside ([`KernelError::Internal`]), and that before a refusal, so neither
/// is hidden behind one. Work that was stopped ([`was_stopped`]) reads no further part.
fn crossing_in_any(reads: impl IntoIterator<Item = Result<bool>>) -> Result<bool> {
    let rank = |e: &KernelError| match e {
        KernelError::Stopped(_) => 2,
        KernelError::Internal(_) => 1,
        _ => 0,
    };
    let mut undecided: Option<KernelError> = None;
    for read in reads {
        match read {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(e) if was_stopped(&e) => return Err(e),
            Err(e) => {
                undecided = match undecided.take() {
                    Some(u) if rank(&u) >= rank(&e) => Some(u),
                    _ => Some(e),
                }
            }
        }
    }
    undecided.map_or(Ok(false), Err)
}

/// Each face of a body of several that a distance extension grew ([`Grew`]), tested against
/// itself as it was (#35119), as a one-face body is ([`runs_back_through_nothing`]); a face whose
/// edges could not be picked alone is not checked, and says so. Main built these faces
/// unchecked, so only a stop ([`was_stopped`]) ends the work here: any other failure of the check,
/// the kernel failing inside included, leaves the face built as main built it, with the note
/// ([`ExtendNote::SelfCrossingUnchecked`]). The check reads copies; the faces are not touched.
fn grown_faces_run_back_through_nothing(grew: &[Grew], mode: ExtendMode) -> Result<Vec<ExtendNote>> {
    let mut notes = Vec::new();
    for g in grew {
        notes.extend(match &g.picked {
            Ok(picked) => runs_back_through_nothing(&g.was, &g.now, picked, mode, was_stopped)?,
            Err(e) => crossing_verdict(Err(e.clone()), was_stopped)?,
        });
    }
    Ok(notes)
}

/// What [`runs_back_through_nothing`] makes of its read `got`: a crossing found is refused; none
/// found passes, saying nothing; a stop (`KernelError::Stopped`, or what `halts` says ends the
/// work) still ends it; any other failure (the extension could not be split along the picked
/// edges, or a piece's meeting with the face could not be read at all) leaves the extension as
/// it was built, with a note that it was not checked ([`ExtendNote::SelfCrossingUnchecked`]),
/// since nothing was verified.
fn crossing_verdict(got: Result<bool>, halts: impl Fn(&KernelError) -> bool) -> Result<Option<ExtendNote>> {
    match got {
        Ok(true) => Err(KernelError::Invalid(
            "the extension would run back through the face it extends: extend it a shorter distance, or in another mode".into(),
        )),
        Ok(false) => Ok(None),
        Err(e) if halts(&e) || matches!(e, KernelError::Stopped(_)) => Err(e),
        Err(e) => Ok(Some(ExtendNote::SelfCrossingUnchecked { why: e.failed_words().unwrap_or_else(|| e.to_string()) })),
    }
}

/// Points along each meeting curve [`crosses_the_face`] reads, besides its ends.
const CROSSING_SAMPLES: usize = 8;

/// The cosine of the least angle between two faces' normals at a point where they cross (1°):
/// nearer parallel, they touch there or lie on one another, as a continuation does along the
/// edge it leaves, rather than cross.
const CROSSING_COS: f64 = 0.999_847_695_156_391;

/// Whether `piece` (one face, part of one-face `body`'s extension) crosses `body`'s face: where
/// the two meet (SMLib's imprint each way; where an imprint refuses, as it can on a piece that
/// crosses the face, the piece split by the face's surface, a face tool, [`crate::splitface`]),
/// some point of a meeting curve lies on both faces (within [`on_tolerance`]) with their normals
/// there apart by more than 1° ([`CROSSING_COS`], solidcore's
/// [`solidcore_ops::Body::faces_cross_at`]), clear of every edge of `body` (the picked edges,
/// along which the piece continues the face, among them) by a thousandth of the face's least
/// extent ([`solidcore_ops::Body::face_box_least_side`]), and never less than a hundred times
/// that tolerance. A meeting curve cut into the piece is read at its middle along its own edge
/// too ([`solidcore_ops::Body::edge_crosses_face_at_middle`]): the piece's surface still runs
/// through the face as it was outside the piece's trim, so a point dropped onto it can land
/// there and miss the piece (#34464's 30 and 40 mm rows); where that read cannot be made, the edge is
/// skipped. A kernel failure or a stop in the other reads ends the work
/// ([`crate::body::ops_failure`]). Touching the face, lying on it, or meeting it only along or
/// next to its edges is no crossing.
fn crosses_the_face(piece: &Body, body: &Body) -> Result<bool> {
    let stopping = |e: &KernelError| halts(e) || matches!(e, KernelError::Stopped(_));
    let mut points = Vec::new();
    // The piece cut along where it meets the face, with the edges the cut made: read along
    // those edges too (`edge_crosses_face_at_middle`).
    let mut on_piece = Vec::new();
    let mut refused = false;
    for (i, got) in crate::intersection::imprinted_both_ways(piece, body, 0).into_iter().enumerate() {
        match got {
            Ok(Some((cut, made))) => {
                curve_points(&cut, made.clone(), &mut points)?;
                if i == 0 {
                    on_piece.push((cut, made));
                }
            }
            Ok(None) => {}
            Err(e) if stopping(&e) => return Err(e),
            Err(_) => refused = true,
        }
    }
    // Where the split refuses too (its trims fail SMLib's check, as they do on a sheet that runs
    // back through itself across the face's whole height), the meeting is read on a grid
    // instead ([`sampled_meetings`]) below.
    let mut split_refused = None;
    let split = if refused {
        let tool = SplitTool::Face { body, face: 0 };
        match crate::splitface::split_counted_if_crossed(piece, &[0], &tool) {
            Ok(split) => split,
            Err(e) if stopping(&e) => return Err(e),
            Err(e) => {
                split_refused = Some(e);
                None
            }
        }
    } else {
        None
    };
    if let Some((split, _, _)) = split {
        let h = split.history().ok_or_else(|| failed("crossing", "the split has no history"))?;
        let made: Vec<usize> = h
            .edges
            .iter()
            .enumerate()
            .filter(|(_, prov)| !prov.origins.iter().any(|o| matches!(o, EdgeOrigin::Edge { .. })))
            .map(|(i, _)| i)
            .collect();
        curve_points(&split, made.clone(), &mut points)?;
        on_piece.push((split, made));
    }
    let tol = on_tolerance(piece, body);
    let mesh = || KernelError::Invalid("a mesh body has no faces to cross".into());
    let (was, extension) = (body.ops_body_result("a crossing", mesh)?, piece.ops_body_result("a crossing", mesh)?);
    let ((ops, order), (piece_ops, piece_order)) = (&*was, &*extension);
    let face = solidcore_ops::FaceIn { body: ops, order, face: 0 };
    let other = solidcore_ops::FaceIn { body: piece_ops, order: piece_order, face: 0 };
    let ops_failed = |e| crate::body::ops_failure("reading where the extension meets the face", e);
    let clear = clear_of_edges(ops, order, tol)?;
    let all_edges: Vec<usize> = (0..body.edge_count()).collect();
    let mut crossings = Vec::new();
    for p in points {
        crossings.extend(solidcore_ops::Body::faces_cross_at(face, other, [p.x, p.y, p.z], tol, CROSSING_COS).map_err(ops_failed)?);
    }
    if split_refused.is_some() {
        crossings.extend(sampled_meetings(piece, other, face, &all_edges, clear, tol)?);
    }
    // A point of a meeting curve is dropped onto the piece's surface above; where that surface
    // passes through the point twice (its part on the face as it was, which a continuation on
    // one surface still carries outside its trim, and the part of the extension that curls back
    // through it), the drop can land on the first and find the point off the piece. Read along
    // the cut's own edges, each edge's middle lies on the piece by construction.
    // This read along the cut's edges only adds crossings the drop above could miss: where it
    // cannot be made (the cut has no exact form, the edge's middle cannot be read), that edge is
    // skipped, so an extension main builds is never refused for it. A stop still ends the work.
    for (cut, made) in &on_piece {
        let cut_form = match cut.ops_body_result("a crossing", mesh) {
            Ok(form) => form,
            Err(e) if stopping(&e) => return Err(e),
            Err(_) => continue,
        };
        let (cut_ops, cut_order) = &*cut_form;
        for e in made {
            let Some(g) = faces_along(cut, *e) else { continue };
            let side = solidcore_ops::FaceIn { body: cut_ops, order: cut_order, face: g };
            match solidcore_ops::Body::edge_crosses_face_at_middle(side, *e, face, tol, CROSSING_COS).map_err(ops_failed) {
                Ok(found) => crossings.extend(found),
                Err(e) if stopping(&e) => return Err(e),
                Err(_) => {}
            }
        }
    }
    for on in crossings {
        let near_edge = ops.closest_to_point(order, &[], &all_edges, on).map_err(ops_failed)?.is_none_or(|c| c.distance <= clear);
        if !near_edge {
            return Ok(true);
        }
    }
    // A grid read that found no crossing proves none: the split's refusal still stands.
    split_refused.map_or(Ok(false), Err)
}

/// How far a crossing lies from the edges of the one face of `ops` to count: a share of the
/// face's least extent (a tall narrow face's width, not its height), at least a hundred times
/// `tol`, the tolerance the points lie on it within.
fn clear_of_edges(ops: &solidcore_ops::Body, order: &solidcore_ops::Order, tol: f64) -> Result<f64> {
    let least = ops.face_box_least_side(order, 0).map_err(|e| crate::body::ops_failure("reading where the extension meets the face", e))?;
    Ok((least * 1e-3).max(100.0 * tol))
}

/// Whether one-face `sheet`, `body`'s face continued and still holding it, crosses that face on
/// the grid read alone ([`sampled_meetings`]): for an extended face that can't be split along
/// the edges it grew from. Where the sheet lies on the face, their normals are parallel, so that
/// part is no crossing. `false` proves nothing.
fn crosses_on_grid(sheet: &Body, body: &Body) -> Result<bool> {
    let tol = on_tolerance(sheet, body);
    let mesh = || KernelError::Invalid("a mesh body has no faces to cross".into());
    let (was, extended) = (body.ops_body_result("a crossing", mesh)?, sheet.ops_body_result("a crossing", mesh)?);
    let ((ops, order), (sheet_ops, sheet_order)) = (&*was, &*extended);
    let face = solidcore_ops::FaceIn { body: ops, order, face: 0 };
    let other = solidcore_ops::FaceIn { body: sheet_ops, order: sheet_order, face: 0 };
    let clear = clear_of_edges(ops, order, tol)?;
    let edges: Vec<usize> = (0..body.edge_count()).collect();
    Ok(!sampled_meetings(sheet, other, face, &edges, clear, tol)?.is_empty())
}

/// Grid lines across [`sampled_meetings`]' piece each way.
const MEETING_GRID: usize = 17;

/// Where one-face `piece` (its face `other`) crosses face `face`, read on the piece's own
/// surface with no imprint and no split, for where SMLib refuses both: solidcore's grid read
/// ([`solidcore_ops::Body::crossings_on_grid`], on a [`MEETING_GRID`] grid of the box of the
/// piece's trims, then of its record's own box), clear of the face's body's edges `edges` by
/// `clear`, normals apart by more than 1° ([`CROSSING_COS`]). The piece's normal there comes from
/// its own parameters, not from a point dropped onto its surface, which a piece of a surface that
/// curls back through the face carries twice
/// ([`solidcore_ops::Body::edge_crosses_face_at_middle`]).
fn sampled_meetings(
    piece: &Body,
    other: solidcore_ops::FaceIn<'_>,
    face: solidcore_ops::FaceIn<'_>,
    edges: &[usize],
    clear: f64,
    tolerance: f64,
) -> Result<Vec<[f64; 3]>> {
    let Some(f) = piece.record().faces.first() else { return Ok(Vec::new()) };
    let read = |domain| {
        solidcore_ops::Body::crossings_on_grid(other, f.parameters(), domain, face, edges, clear, tolerance, CROSSING_COS, MEETING_GRID)
            .map_err(|e| crate::body::ops_failure("reading where the extension meets the face", e))
    };
    // A piece split off keeps the whole surface it was cut from, and its record's box is that
    // surface's: only the grid's lines past the old edge fall on the piece, as few as two or
    // three, and a crossing between the edge and the first of them went unread (#35351's hook,
    // 16 and 25 mm Natural). The box of the piece's trims puts every line on it. The record's box
    // is read too: its lines lie elsewhere, and one can fall short of a crossing near the edge
    // that every line across a long piece is past.
    let trims = trims_box(f);
    let found = read(trims)?;
    if found.is_empty() && trims != f.domain { read(f.domain) } else { Ok(found) }
}

/// The part of face `f`'s parameter box its trims take: the box of its loops' trim curves within
/// `f.domain`. The whole of `f.domain` where the loops don't give one inside it (a loop that is a
/// lone vertex, trims a turn away on a closed surface).
fn trims_box(f: &brep::Face) -> [[f64; 2]; 2] {
    if f.loops.iter().any(|l| !matches!(l, brep::Loop::Edges { .. })) {
        return f.domain;
    }
    let Some([u, v]) = crate::surfaces::uv_box(&f.loops) else { return f.domain };
    let [du, dv] = f.domain;
    let within = |[a, z]: [f64; 2], [low, high]: [f64; 2]| [a.max(low), z.min(high)];
    let (u, v) = (within(u, du), within(v, dv));
    if u[0] < u[1] && v[0] < v[1] { [u, v] } else { f.domain }
}

/// The first face of `b` whose loops use record edge `e`.
fn faces_along(b: &Body, e: usize) -> Option<usize> {
    b.record()
        .faces
        .iter()
        .position(|f| f.loops.iter().any(|l| matches!(l, brep::Loop::Edges { edges } if edges.iter().any(|u| u.edge as usize == e))))
}

/// Points along record edges `edges` of `b` ([`CROSSING_SAMPLES`] inside each), added to `out`.
fn curve_points(b: &Body, edges: Vec<usize>, out: &mut Vec<Vec3>) -> Result<()> {
    for i in edges {
        let e = b.record().edges.get(i).ok_or_else(|| failed("crossing", "a meeting edge is missing"))?;
        let c = ExactCurve::read(e.parameters()).map_err(|err| failed("crossing", err.to_string()))?;
        let [t0, t1] = e.interval;
        out.extend((1..CROSSING_SAMPLES).filter_map(|k| c.point(t0 + (t1 - t0) * k as f64 / CROSSING_SAMPLES as f64)));
    }
    Ok(())
}

/// The pieces of `out` (one-face `body` continued past its edges `edges`) that are the extension:
/// its face split along those edges as they were, each swept along the face's normal
/// ([`crate::splitface::curves3d_tool`]). A sweep may cut the face as it was too, and the
/// extension again where it curls back across it: a piece a point inside which lies on the face
/// as it was (within [`on_tolerance`]) is part of that face; every other piece is the extension's.
fn extension_pieces(body: &Body, out: &Body, edges: &[usize]) -> Result<Vec<Body>> {
    let wires = edges.iter().map(|e| crate::point_path::edge_path(body, *e)).collect::<Result<Vec<_>>>()?;
    let tool = crate::splitface::curves3d_tool(out, &[0], wires, None)?;
    let Some((split, _, _)) = crate::splitface::split_counted_if_crossed(out, &[0], &tool)? else { return Ok(Vec::new()) };
    let tol = on_tolerance(out, body);
    let was = body.ops_body_result("a piece of the extension", || KernelError::Invalid("a mesh body has no faces to extend".into()))?;
    let (ops, order) = &*was;
    let r = split.record();
    let mut pieces = Vec::new();
    for f in 0..split.face_count() {
        let piece = crate::surfaces::taken(&split, r, &[(f, false)])?;
        let inside = crate::surface_untrim::face_point(&piece, 0)?;
        let on =
            ops.point_on_face(order, 0, [inside.x, inside.y, inside.z], tol).map_err(|e| crate::body::ops_failure("a piece of the extension", e))?;
        if on.is_none() {
            pieces.push(piece);
        }
    }
    Ok(pieces)
}

/// Whether side `side` of face `f`, grown past edge `e`, may run on free past its end at record
/// vertex `at`: only out of every other face round that vertex (solidcore's test,
/// [`past_corner`], at the smooth-join angle): each either turns a corner of less than a
/// straight angle away from the side's line, or stands at an angle to it. Into a face (a
/// re-entrant corner, or a face the corner lies on the side of) the side would run across it;
/// along a face's edge it would lie on that edge: both refused.
fn runs_free(body: &Body, e: usize, side: usize, f: usize, at: u32) -> Result<()> {
    match past_corner(body, side, f, at)? {
        PastCorner::Leaves => Ok(()),
        PastCorner::Enters => Err(KernelError::Invalid(format!(
            "extending past edge {e} would run its side {side} on across a face next to it, which turns a re-entrant corner there or goes on past it"
        ))),
        PastCorner::Along => Err(KernelError::Invalid(format!(
            "not supported yet: extending past edge {e}, whose side {side} would run on along an edge of a face next to it"
        ))),
    }
}

/// Where side `side` of face `f`, continued past its end at record vertex `at`, goes against the
/// faces of `body` round that vertex ([`solidcore_ops::extend::past_corner_ordered`], decided
/// past the smooth-join angle).
fn past_corner(body: &Body, side: usize, f: usize, at: u32) -> Result<PastCorner> {
    let form = body.ops_body_result("a corner", || KernelError::Invalid("a mesh body has no corners".into()))?;
    let (ops, order) = &*form;
    solidcore_ops::extend::past_corner_ordered(ops, order, side, f, at as usize, crate::smooth_edges::ANGLE)
        .map_err(|e| crate::body::ops_failure("deciding where a side runs past a corner", e))
}

fn record_edge(r: &brep::Brep, e: usize) -> Result<&brep::Edge> {
    r.edges.get(e).ok_or_else(|| failed("topology", format!("no edge {e}")))
}

/// The outer loop of face `f` and where edge `e` is in it.
fn in_outer_loop(r: &brep::Brep, f: usize, e: usize) -> Result<(&[brep::OrientedEdge], usize)> {
    let face = r.faces.get(f).ok_or_else(|| failed("topology", format!("no face {f}")))?;
    let Some(brep::Loop::Edges { edges }) = face.loops.first() else { return Err(failed("topology", format!("face {f} has no edge loop"))) };
    let i = edges.iter().position(|u| u.edge as usize == e).ok_or_else(|| failed("topology", format!("edge {e} is not on face {f}'s outer loop")))?;
    Ok((edges, i))
}

/// The vertices edge use `u` runs from and to round its loop.
fn ends(r: &brep::Brep, u: &brep::OrientedEdge) -> Result<[u32; 2]> {
    let [a, b] = record_edge(r, u.edge as usize)?.vertices;
    Ok(if u.forward { [a, b] } else { [b, a] })
}

/// The sides of face `f` next to its edge `e` round its outer loop, each with the vertex it
/// shares with `e`: the edges an extension past `e` lengthens.
pub(crate) fn next_to(r: &brep::Brep, f: usize, e: usize) -> Result<Vec<(usize, u32)>> {
    let (edges, i) = in_outer_loop(r, f, e)?;
    let n = edges.len();
    let (Some(prev), Some(this), Some(next)) = (edges.get((i + n - 1) % n), edges.get(i), edges.get((i + 1) % n)) else { return Ok(Vec::new()) };
    let [from, to] = ends(r, this)?;
    let mut out = Vec::with_capacity(2);
    for (u, v) in [(prev, from), (next, to)] {
        if u.edge as usize != e && !out.iter().any(|(s, _)| *s == u.edge as usize) {
            out.push((u.edge as usize, v));
        }
    }
    Ok(out)
}

/// The edge of face `g`'s outer loop that meets its side `side` at vertex `at`.
fn continuing(r: &brep::Brep, g: usize, side: usize, at: u32) -> Result<usize> {
    let (edges, i) = in_outer_loop(r, g, side)?;
    let n = edges.len();
    let this = edges.get(i).ok_or_else(|| failed("topology", "a loop position"))?;
    let [from, to] = ends(r, this)?;
    let k = if from == at {
        (i + n - 1) % n
    } else if to == at {
        (i + 1) % n
    } else {
        return Err(failed("topology", format!("edge {side} does not end at vertex {at}")));
    };
    match edges.get(k) {
        Some(u) if u.edge as usize != side => Ok(u.edge as usize),
        _ => Err(KernelError::Invalid(format!("not supported yet: extending along edge {side}, the only side of the face next to it"))),
    }
}

/// The point halfway along record edge `e`.
fn edge_middle(r: &brep::Brep, e: usize) -> Result<Vec3> {
    let edge = record_edge(r, e)?;
    let c = ExactCurve::read(edge.parameters()).map_err(|err| failed("edge", format!("edge {e}'s curve: {err}")))?;
    c.point(0.5 * (edge.interval[0] + edge.interval[1])).ok_or_else(|| failed("edge", format!("edge {e} has no middle")))
}

/// The two ends of record edge `e`: its curve at the ends of its interval.
fn edge_ends(r: &brep::Brep, e: usize) -> Result<[Vec3; 2]> {
    let edge = record_edge(r, e)?;
    let c = ExactCurve::read(edge.parameters()).map_err(|err| failed("edge", format!("edge {e}'s curve: {err}")))?;
    let [t0, t1] = edge.interval;
    c.point(t0).zip(c.point(t1)).map(|(a, b)| [a, b]).ok_or_else(|| failed("edge", format!("edge {e} has no ends")))
}

/// The one face of `body` continued `distance` past each picked edge, as `mode` says, the
/// distance met where `measure` says ([`Measure::AllAlong`]: every point of the new edge the
/// distance from the old; [`Measure::AtMiddle`]: at the middle of the side of its surface's box
/// the edge runs along, for a face that is that whole box; [`Measure::ToTarget`]: the same, for a
/// sheet a target then cuts). With a note for each edge whose
/// distance, asked all along it, is met at the middle only. Last, the edges of `body` it moved, as
/// the extension itself picked them; none where one of them cannot be told.
fn one_face(
    body: &Body,
    at: &[Vec3],
    distance: f64,
    mode: ExtendMode,
    measure: Measure,
    keep_side_splits: bool,
) -> Attempted<(Body, Vec<ExtendNote>, Option<BTreeSet<usize>>)> {
    let how = match mode {
        ExtendMode::Natural => Continuation::Natural,
        // Tangent goes on flat, straight along the surface's tangent across the edge: the
        // mirrored run-off (SMLib's Tangent) bends back the way the surface came.
        ExtendMode::Tangent => Continuation::Ruled,
        ExtendMode::Curvature => Continuation::Curvature,
        ExtendMode::Law => return Err(failed("extend", "a law extension is built from its edges, not by SMLib's continuation").into()),
    };
    let reach = body.size() * 0.05 + 1e-6;
    let (sb, ob) = smlib_operand_ordered(body)?;
    let mut sheet = sb.tagged(0).map_err(|e| failed("tag", e))?;
    // The edge each point picks on the sheet as it was, as the extension itself picks it: at a corner
    // the first of the two in the face's loop.
    let mut picks = Vec::new();
    for p in at {
        let edge = sheet.extend_pick([p.x, p.y, p.z], reach).map_err(|e| failed("extend", e))?;
        picks.push(edge.and_then(|e| record_of(ob.as_ref()?, e)));
    }
    let mut notes = Vec::new();
    let mut moved = Some(BTreeSet::new());
    let refusal = |e, at| match e {
        // too far for the surface: the kernel's reason and the longest that works, kept whole for
        // a search for a length, worded where it is said ([`Refusal::error`])
        solidcraft_smlib::Error::ExtendTooFar { largest, why } => Refusal::TooFar { at, distance, why, largest },
        e => Refusal::Other(one_face_error(e, at, distance)),
    };
    for step in steps(body.record(), &picks) {
        // where each point of this step picks now
        let mut on = Vec::new();
        for &i in &step {
            let Some(p) = at.get(i).copied() else { continue };
            let edge = picks.get(i).copied().flatten().filter(|e| !picks.iter().take(i).any(|ahead| *ahead == Some(*e)));
            let now = match (i, edge) {
                (1.., Some(edge)) => still_there(body, &sheet, ob.as_ref(), edge, p)?,
                _ => p,
            };
            on.push((i, p, edge, now));
        }
        // (an edge named again moves once)
        let points: Vec<[f64; 3]> = on.iter().filter(|(_, _, edge, _)| edge.is_some()).map(|(.., now)| [now.x, now.y, now.z]).collect();
        if points.len() > 1 {
            // (a flat face has no notes)
            if let Some(next) = sheet.extend_flat_sheet(&points, reach, distance).map_err(|e| refusal(e, None))? {
                sheet = next;
                let edges: Option<Vec<usize>> = step.iter().map(|&i| picks.get(i).copied().flatten()).collect();
                moved = moved.zip(edges).map(|(mut moved, edges)| {
                    moved.extend(edges);
                    moved
                });
                continue;
            }
        }
        for (i, p, edge, on) in on {
            // (a point that picks what one ahead of it did picks again on the sheet as it is now)
            let edge = if i == 0 || edge.is_some() { edge } else { picked_now(&sheet, ob.as_ref(), on, reach)? };
            moved = moved.zip(edge).map(|(mut moved, edge)| {
                moved.insert(edge);
                moved
            });
            let extended = if keep_side_splits {
                sheet.extend_sheet_keeping_splits([on.x, on.y, on.z], reach, distance, how, measure)
            } else {
                sheet.extend_sheet_measured([on.x, on.y, on.z], reach, distance, how, measure)
            };
            let (next, note) = extended.map_err(|e| refusal(e, Some(p)))?;
            sheet = next;
            notes.extend(note.and_then(|n| said(n, p)));
        }
    }
    let (out, order) = body_from_smlib_ordered(&sheet)?;
    let history = match (ob, order) {
        (Some(ob), Some(or)) => sheet.history().map_err(|e| failed("history", e))?.history(&[ob], &or).ok().map(|mut h| {
            // The extended face is the face it was, bounded differently.
            for f in &mut h.faces {
                if f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 }) {
                    f.change = Change::Modified;
                }
            }
            h
        }),
        _ => None,
    };
    Ok((out.with_checked_history(history, &crate::record::counts(&[body])), notes, moved))
}

/// The points of `picks` (the edge of one-face `r` each picks) in the steps they are extended in, one
/// step after another. On a flat face, picked edges that adjoin round its outline are one step, moved
/// at once: one moved after another would carry the last one's neighbours on straight, though they are
/// picked too (#42126). Edges with an edge that is not picked between them are steps of their own: the
/// two of a stair moved at once can run into the outline between them. Elsewhere, and where an edge
/// cannot be told, every point is a step.
fn steps(r: &brep::Brep, picks: &[Option<usize>]) -> Vec<Vec<usize>> {
    let flat = r.faces.first().is_some_and(is_flat);
    let edge = |i: usize| picks.get(i).copied().flatten().filter(|_| flat);
    // (an edge that is not in the outer loop has no neighbours here; extending it says why not)
    let beside = |e: usize| next_to(r, 0, e).unwrap_or_default().into_iter().map(|(side, _)| side);
    let mut left: Vec<usize> = (0..picks.len()).collect();
    let mut steps = Vec::new();
    while let Some(&first) = left.first() {
        let mut step = Vec::new();
        let mut next = vec![first];
        left.retain(|&i| i != first);
        while let Some(i) = next.pop() {
            step.push(i);
            let near: BTreeSet<usize> = edge(i).into_iter().flat_map(|e| beside(e).chain([e])).collect();
            let (joined, rest): (Vec<_>, Vec<_>) = left.into_iter().partition(|&k| edge(k).is_some_and(|e| near.contains(&e)));
            next.extend(joined);
            left = rest;
        }
        step.sort_unstable();
        steps.push(step);
    }
    steps
}

/// The record edge of the body `now` was made from, its edges numbered as `order` says, that the edge
/// of `now` picked at `p` within `reach` comes from; none where it cannot be told.
fn picked_now(now: &solidcraft_smlib::Brep, order: Option<&solidcraft_smlib::history::Order>, p: Vec3, reach: f64) -> Result<Option<usize>> {
    let edge = now.extend_pick([p.x, p.y, p.z], reach).map_err(|e| failed("extend", e))?;
    let (_, now_order) = body_from_smlib_ordered(now)?;
    let (Some(edge), Some(order), Some(now_order), Ok(raw)) = (edge, order, now_order, now.history()) else { return Ok(None) };
    let Ok(history) = raw.history(std::slice::from_ref(order), &now_order) else { return Ok(None) };
    let origins = record_of(&now_order, edge).and_then(|e| history.edges.get(e)).map(|e| e.origins.as_slice());
    Ok(origins.and_then(|from| {
        from.iter().find_map(|o| match o {
            EdgeOrigin::Edge { operand: 0, edge } => Some(*edge),
            _ => None,
        })
    }))
}

/// The record edge that edge `e` of the SMLib body numbered by `order` is.
fn record_of(order: &solidcraft_smlib::history::Order, e: usize) -> Option<usize> {
    if order.edges.is_empty() { Some(e) } else { order.edges.get(e).copied() }
}

/// Where to pick, on `now`, the record edge `edge` of one-face `body`, which `p` picked there: `now`
/// is `body`, its edges numbered as `order` says and tagged with that, with other edges, picked ahead
/// of it, extended, which can cut an edge back at an inside corner. The middle of the edge of `now`
/// that comes from it by its tag, however short, as by now the edge nearest `p` can be the one that
/// cut it back, also where the picked edge still runs by `p`. `p` itself where the edges cannot be
/// told apart by their tags. Refused where no edge comes from it.
fn still_there(body: &Body, now: &solidcraft_smlib::Brep, order: Option<&solidcraft_smlib::history::Order>, edge: usize, p: Vec3) -> Result<Vec3> {
    let raw = now.history().map_err(|e| failed("history", e))?;
    let (now, now_order) = body_from_smlib_ordered(now)?;
    let (Some(order), Some(now_order)) = (order, now_order) else { return Ok(p) };
    let Ok(history) = raw.history(std::slice::from_ref(order), &now_order) else { return Ok(p) };
    let from = EdgeOrigin::Edge { operand: 0, edge };
    if let Some(left) = history.edges.iter().position(|e| e.origins.contains(&from)) {
        return edge_middle(now.record(), left);
    }
    // The pieces of a side can be joined to one edge, which comes from one of them only (#34349):
    // the picked edge is there where the whole of it lies on one edge of `now`.
    if let Some(middle) = on_one_edge(record_edge(body.record(), edge)?, now.record(), body.size() * 1e-7 + 1e-9)? {
        return Ok(middle);
    }
    Err(KernelError::Invalid(format!(
        "the edge at {p} is gone once the edges picked before it are extended: they run along it to its other end (leave it out, or extend it first)"
    )))
}

/// The middle of `edge` where it runs along one edge of `now`, within `slack`
/// ([`solidcore_ops::curve::runs_along`]); none where it does not. Read at points, not proved: the proof
/// of [`solidcore_ops::Body::curve_on_edges`] is not found for every rim that was in two pieces (one
/// that ends a rounding off the closed edge's seam, a spline within a ten-millionth of the size).
/// A failure to read is not a "no": stopped work is passed on at once, any other failure where no
/// other edge of `now` answers.
fn on_one_edge(edge: &brep::Edge, now: &brep::Brep, slack: f64) -> Result<Option<Vec3>> {
    let mut unread = None;
    for e in &now.edges {
        match solidcore_ops::curve::runs_along(edge.parameters(), edge.interval, e.parameters(), e.interval, slack) {
            Ok(Some([x, y, z])) => return Ok(Some(Vec3::new(x, y, z))),
            // not along this one, or a curve that can't be asked
            Ok(None) | Err(solidcore_ops::Error::Argument) => {}
            Err(e) if crate::body::ops_stopped(&e) => return Err(crate::body::ops_failure("reading where a picked edge went", e)),
            Err(e) => unread = unread.or(Some(e)),
        }
    }
    unread.map_or(Ok(None), |e| Err(crate::body::ops_failure("reading where a picked edge went", e)))
}

/// The face of the one-face sheet `body` pulled back `distance` (positive) from the boundary
/// edges the points `at` pick (an extension by `-distance`), one after another in the order
/// picked: each edge moved into the face across its surface by `distance`, the measure a
/// positive extension grows by (on a plane its in-plane offset, on a curved surface its geodesic
/// offset), the face trimmed along it, its neighbouring edges cut where they meet it (solidcore's
/// `trim_extend::shrink`, through SMLib's `shrink_sheet`). The face is the face it was, bounded
/// differently. Refused: an Angle extension (it builds a strip off the edges, which has no inside to
/// pull back into), the usual picks ([`picked_edges`]: an edge between two faces, an edge of a
/// hole), a sheet of several faces, an edge that ends at an inner corner of the face and one piece
/// of a curve kept in several edges, an ellipse's quarter (none supported yet), and a distance that
/// reaches the face's far side or folds a curved edge's offset, naming the longest pull-back that
/// builds.
fn pulled_back(body: &Body, record: &brep::Brep, at: &[Vec3], distance: f64, mode: ExtendMode) -> Result<Body> {
    if mode == ExtendMode::Law {
        return Err(KernelError::Invalid(
            "an Angle extension builds a new strip off the edges: a negative distance pulls the edges back into their face in natural, tangent or curvature mode".into(),
        ));
    }
    // The usual refusals: edges between two faces, edges of holes.
    let picked = picked_edges(record, body.size(), at)?;
    if body.face_count() != 1 {
        return Err(KernelError::Invalid("not supported yet: pulling back an edge of a sheet of several faces (one face at a time)".into()));
    }
    // Each edge once, picked again on SMLib's sheet by its middle: on the edge itself, so no
    // other edge is as near.
    let mut edges: Vec<usize> = Vec::with_capacity(picked.len());
    for (e, _) in &picked {
        if !edges.contains(e) {
            edges.push(*e);
        }
    }
    let middles = edges.iter().map(|e| edge_middle(record, *e)).collect::<Result<Vec<_>>>()?;
    let points: Vec<[f64; 3]> = middles.iter().map(|p| [p.x, p.y, p.z]).collect();
    let reach = body.size() * 0.05 + 1e-6;
    let (sb, ob) = smlib_operand_ordered(body)?;
    let sheet = sb.tagged(0).map_err(|e| failed("tag", e))?;
    let one = match middles.as_slice() {
        [p] => Some(*p),
        _ => None,
    };
    let sheet = match sheet.shrink_sheet(&points, reach, distance) {
        Ok(out) => out,
        Err(e) => {
            // Which of several edges is not supported: the first that is refused so alone. Work
            // stopped while asking is a stop, not that refusal.
            let at = match &e {
                solidcraft_smlib::Error::Unported(_) if one.is_none() => {
                    // untraced: a trace's failed call is the one that was asked for
                    solidcraft_smlib::trace::scoped(None, || {
                        first_refused(&middles, |p| match sheet.shrink_sheet(&[[p.x, p.y, p.z]], reach, distance) {
                            Err(solidcraft_smlib::Error::Unported(_)) => Ok(true),
                            Err(e) if crate::smlib_stopped(&e) => Err(failed("extend", e)),
                            _ => Ok(false),
                        })
                    })?
                }
                _ => one,
            };
            return Err(pull_back_error(e, at, distance));
        }
    };
    let (out, order) = body_from_smlib_ordered(&sheet)?;
    let history = match (ob, order) {
        (Some(ob), Some(or)) => sheet.history().map_err(|e| failed("history", e))?.history(&[ob], &or).ok().map(|mut h| {
            // The face pulled back is the face it was, bounded differently.
            for f in &mut h.faces {
                if f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 }) {
                    f.change = Change::Modified;
                }
            }
            h
        }),
        _ => None,
    };
    Ok(out.with_checked_history(history, &crate::record::counts(&[body])))
}

/// SMLib's refusal `e` of the edge at `at` (the edges, with no one edge) pulled back `distance`,
/// as this command says it: too far, with the longest pull-back that builds, as a negative
/// distance ([`solidcraft_kernel_api::fit::built_fit_note`]), rounded toward zero to the note's
/// micrometre ([`NOTE_STEP`]).
fn pull_back_error(e: solidcraft_smlib::Error, at: Option<Vec3>, distance: f64) -> KernelError {
    let edge = at.map_or_else(|| "the edges".to_string(), |at| format!("the edge at {at}"));
    match e {
        solidcraft_smlib::Error::ExtendTooFar { largest, why } => {
            let because = match why {
                ExtendRefusal::Folds => "its offset into the face folds over itself: the distance is past its radius of curvature on the surface",
                ExtendRefusal::LeavesSurface => "its offset into the face leaves the surface",
                ExtendRefusal::CrossesItself => {
                    "the moved edge would cross itself: a part of the face it runs along both sides of is no wider than twice the distance"
                }
                _ => "it would reach the far side of the face (or cross its other edges)",
            };
            let note = largest
                .filter(|l| l.is_finite())
                .map(|l| (l / NOTE_STEP).floor() * NOTE_STEP)
                .filter(|l| *l > 0.0)
                .map(|l| format!("; {}", solidcraft_kernel_api::fit::built_fit_note("distance", -l)))
                .unwrap_or_default();
            KernelError::Invalid(format!("{edge} cannot be pulled back {distance} mm: {because}{note}"))
        }
        solidcraft_smlib::Error::Unported(why) => KernelError::Invalid(format!("not supported yet: pulling back {edge}: {why}")),
        solidcraft_smlib::Error::NotExact => KernelError::Invalid(format!(
            "{edge} cannot be pulled back {distance} mm: its offset into the face can't be built within the body's tolerance"
        )),
        solidcraft_smlib::Error::NoMatch { .. } => {
            KernelError::Invalid(format!("no edge at {}", at.map_or_else(|| "a pick".to_string(), |p| p.to_string())))
        }
        solidcraft_smlib::Error::Argument => {
            KernelError::Invalid(format!("{edge} cannot be pulled back: it is not an edge of its face's outer boundary"))
        }
        solidcraft_smlib::Error::Rejected { reason, .. } => KernelError::Invalid(format!("{edge} cannot be pulled back {distance} mm: {reason}")),
        e => failed("extend", e),
    }
}

/// solidcore-ops' note on the extension of the edge picked at `at`, as the adapter says it.
fn said(n: solidcraft_smlib::trim::ExtendNote, at: Vec3) -> Option<ExtendNote> {
    match n {
        solidcraft_smlib::trim::ExtendNote::MiddleOnly { uniform_up_to, why } => {
            Some(ExtendNote::MiddleOnly { at, uniform_up_to, why: offset_refusal(&why) })
        }
        // a note this adapter does not say yet
        _ => None,
    }
}

/// Why the edge's offset across the surface was not built, in words: the kernel's own reason
/// where it gives one (the offset folds over itself, leaves the surface, …). A distance too far
/// for the offset is said by its typed reason, in [`reason`]'s words: the clause a refusal past
/// the surface's own bounds ends with ([`too_far`] says the offset's own four in a sentence of
/// their own, with the distance), which reads inside the note's brackets.
fn offset_refusal(why: &solidcore_ops::Error) -> String {
    match why {
        solidcore_ops::Error::Refused { reason, .. } => (*reason).to_string(),
        solidcore_ops::Error::Unsupported(what) | solidcore_ops::Error::Unported(what) => format!("not supported yet: {what}"),
        solidcore_ops::Error::TooFar { why, .. } => reason(*why).into(),
        solidcore_ops::Error::NoEffect => "the distance is within the body's tolerance, too short to measure all along the edge".into(),
        e => e.to_string(),
    }
}

/// SMLib's refusal `e` of the edge at `at` (the edges together: `None`) continued `distance`,
/// other than too far for its surface ([`one_face`]), as this command says it.
fn one_face_error(e: solidcraft_smlib::Error, at: Option<Vec3>, distance: f64) -> KernelError {
    let edge = at.map_or_else(|| "the edges".to_string(), |at| format!("the edge at {at}"));
    match e {
        solidcraft_smlib::Error::Unsupported => KernelError::Invalid("not supported yet: extending this edge".into()),
        // solidcore-ops' reason for a sheet it cannot extend yet (a trimmed edge whose trim
        // cannot grow, a sheet no route takes), kept rather than dropped
        solidcraft_smlib::Error::Unported(why) => KernelError::Invalid(format!("not supported yet: extending this edge: {why}")),
        solidcraft_smlib::Error::NotExact => KernelError::Invalid(format!(
            "the surface cannot be extended exactly {distance} mm there: the extension would run past a pole of its surface, wrap round it, or not reach that length"
        )),
        solidcraft_smlib::Error::NoMatch { .. } => {
            KernelError::Invalid(at.map_or_else(|| "no edge at a picked point".into(), |at| format!("no edge at {at}")))
        }
        solidcraft_smlib::Error::NoEffect => KernelError::Invalid(format!(
            "the extension distance {distance} mm is too short to move the edge: within the body's tolerance or below what the surface's side can carry"
        )),
        // the kernel's refusal of this edge at this distance, in its words (the surface is
        // singular there; an offset that folds or leaves the surface is too far, typed)
        solidcraft_smlib::Error::Rejected { reason, .. } => KernelError::Invalid(format!("{edge} cannot be extended {distance} mm: {reason}")),
        solidcraft_smlib::Error::Argument => {
            KernelError::Invalid(format!("{edge} cannot be extended: it is not an edge of its face's outer boundary"))
        }
        e => failed("extend", e),
    }
}

/// An extension's failure on its way to the search for its length ([`searched`]): too far for
/// its surface, as the kernel says why (typed, never told by its words), or any other.
#[derive(Debug, Clone, PartialEq)]
enum Refusal {
    /// The kernel refused the edge at `at` (the edges together: `None`) continued `distance` as
    /// too far for its surface (a
    /// pole, an apex or a full turn reached, a weight vanishing, its length not measurable to the
    /// kernel's stop; a trimmed face's offset folding or leaving its surface, its grown trim
    /// running past the surface's continuation or across its outline): why, and the longest
    /// distance that works, when the kernel names one. A shorter extension may build.
    TooFar { at: Option<Vec3>, distance: f64, why: ExtendRefusal, largest: Option<f64> },
    /// Any other failure, said as it is.
    Other(KernelError),
}

/// An extension's step, failing with a [`Refusal`].
type Attempted<T> = std::result::Result<T, Refusal>;

impl From<KernelError> for Refusal {
    fn from(e: KernelError) -> Self {
        Refusal::Other(e)
    }
}

/// A refusal said where the extension fails ([`Refusal::error`]).
impl From<Refusal> for KernelError {
    fn from(r: Refusal) -> Self {
        r.error()
    }
}

impl Refusal {
    /// The refusal as the command says it: a distance too far in one sentence for its reason,
    /// naming the distance the kernel names as building ([`solidcraft_kernel_api::fit::built_fit_note`],
    /// read back by `named_fit`), any other as it is. A fold or a trim that runs past is said in
    /// the words it always was.
    fn error(self) -> KernelError {
        match self {
            Refusal::TooFar { at, distance, why, largest } => too_far(at, distance, why, largest),
            Refusal::Other(e) => e,
        }
    }

    /// Whether the work was stopped as it failed ([`halts`]).
    fn halts(&self) -> bool {
        match self {
            Refusal::Other(e) => halts(e),
            Refusal::TooFar { .. } => stopped(),
        }
    }
}

/// The edge at `at` (the edges, with no one edge) continued `distance`, refused as too far for
/// its surface for `why`, as the command says it ([`Refusal::error`]), with the longest distance
/// that works, `largest`, where the kernel names one.
fn too_far(at: Option<Vec3>, distance: f64, why: ExtendRefusal, largest: Option<f64>) -> KernelError {
    let edge = at.map_or_else(|| "the edges".to_string(), |at| format!("the edge at {at}"));
    let because = match why {
        ExtendRefusal::Folds => {
            return KernelError::Invalid(format!(
                "{edge} cannot be extended {distance} mm: the offset folds over itself: the distance is past the curve's radius of curvature on the surface"
            ));
        }
        ExtendRefusal::LeavesSurface => {
            return KernelError::Invalid(format!(
                "{edge} cannot be extended {distance} mm: the offset leaves the surface: a geodesic runs out of its parameter box"
            ));
        }
        ExtendRefusal::PastContinuation => {
            return KernelError::Invalid("not supported yet: extending this edge: the grown trim runs past the surface's continuation".into());
        }
        ExtendRefusal::CrossesOutline => {
            return KernelError::Invalid(
                "not supported yet: extending this edge that far: the grown trim crosses the face's own outline (a shorter distance may not)".into(),
            );
        }
        ExtendRefusal::EdgeGone => {
            return KernelError::Invalid(format!(
                "one of the picked edges is gone once the edges beside it are extended {distance} mm: they run along it to its other end (leave it out, or extend a shorter distance)"
            ));
        }
        why => reason(why),
    };
    KernelError::Invalid(format!("the surface cannot be extended {distance} mm past {edge}: {because}{}", fit_note(largest)))
}

/// Why an extension is too far for its surface ([`ExtendRefusal`]), in the command's words.
fn reason(why: ExtendRefusal) -> &'static str {
    match why {
        ExtendRefusal::Folds => "the moved edge's offset folds over itself, past its radius of curvature on the surface",
        ExtendRefusal::LeavesSurface => "the moved edge's offset leaves the surface",
        ExtendRefusal::PastContinuation => "the grown trim runs past the surface's continuation",
        ExtendRefusal::CrossesOutline => "the grown trim crosses the face's own outline",
        ExtendRefusal::PastFarSide => "it would reach the far side of the face",
        ExtendRefusal::CrossesItself => "the moved edge would cross itself",
        ExtendRefusal::EdgeGone => "one of the picked edges is gone once the edges beside it are extended",
        ExtendRefusal::PastPole => "it would run past a pole of its surface",
        ExtendRefusal::PastApex => "it would run past the apex of its cone",
        ExtendRefusal::OverATurn => "it would wrap round its surface past a full turn",
        ExtendRefusal::WeightVanishes => "a weight of the extended surface would not stay positive",
        ExtendRefusal::NotExact => "its length across the side can't be measured to the kernel's tolerance that far",
        ExtendRefusal::LengthNotMet => "its length can't be certified to the kernel's tolerance",
        _ => "it would run past what its surface allows",
    }
}

/// The note naming the distance an extension refused as too far builds at, `largest`, where the
/// kernel names one ([`solidcraft_kernel_api::fit::built_fit_note`]: read back by `named_fit`),
/// rounded down to the note's micrometre ([`NOTE_STEP`]): the kernel names the bound itself (a
/// pole, a full turn) and refuses a distance past it, so a distance rounded up would be refused.
fn fit_note(largest: Option<f64>) -> String {
    largest
        .filter(|l| l.is_finite())
        .map(|l| (l / NOTE_STEP).floor() * NOTE_STEP)
        .filter(|l| *l > 0.0)
        .map(|l| format!("; {}", solidcraft_kernel_api::fit::built_fit_note("distance", l)))
        .unwrap_or_default()
}

/// The step the note of a distance is printed to, in mm ([`solidcraft_kernel_api::fit::trimmed_mm`]:
/// six places).
const NOTE_STEP: f64 = 1e-6;

/// An extension up to its `target` ("target", "body") that every length reaching it is too far
/// for ([`searched`]), refused with the kernel's reason `r` and the distance it builds at, where
/// it names one.
fn short_of(r: Refusal, target: &str) -> KernelError {
    match r {
        Refusal::TooFar { why, largest, .. } => {
            KernelError::Invalid(format!("the extension can't reach the {target} it extends up to: {}{}", reason(why), fit_note(largest)))
        }
        Refusal::Other(e) => e,
    }
}

/// Whether `r` refuses an extension as too far for its surface ([`Refusal::TooFar`]): a shorter
/// extension may build.
fn too_long(r: &Refusal) -> bool {
    matches!(r, Refusal::TooFar { .. })
}

/// The up-to search over `attempt` ([`solidcore_ops::ruled_strip::up_to_target`]), first
/// `first` long and at most `longest` ([`first_length`]): a length the target misses lengthened,
/// one too long ([`too_long`]) shortened, to the longest the kernel names as working where it
/// names one. While it lengthens one again, and at the length the kernel names, the search takes
/// any failure as a fold (one so near its fold it cannot be built); any other failure met there
/// is kept ([`kept_refusal`]) and said where no length cuts at the target, rather than told as a
/// fold or as a distance it builds at. Where every length reaching
/// the `target` is too far, that is said with the kernel's reason ([`short_of`]: the last
/// refusal naming the distance it builds at, else the last). A failure of the work itself
/// ([`halts`]: it was stopped, or the kernel failed inside) ends the search there: it is the
/// answer, and no other length is tried. Nor is one past the distance named for a full turn: that
/// is the turn itself, or short of it by the gap the sheet's edges need between them.
fn searched<T>(first: f64, longest: f64, target: &str, mut attempt: impl FnMut(f64) -> Attempted<Option<T>>) -> Result<Reach<T>> {
    let mut refused = None;
    let mut past: Option<Refusal> = None;
    let mut halted: Option<KernelError> = None;
    let found = solidcore_ops::ruled_strip::up_to_target(
        first,
        longest,
        |length| {
            // once halted the search only runs out its steps, trying nothing
            if let Some(e) = &halted {
                return Err(Refusal::Other(e.clone()));
            }
            // past the distance named before a full turn there is only the gap the edges need
            match &past {
                Some(r @ Refusal::TooFar { why: ExtendRefusal::OverATurn, largest: Some(l), .. }) if length > *l => return Err(r.clone()),
                _ => {}
            }
            attempt(length).inspect_err(|r| {
                if r.halts() {
                    halted = Some(KernelError::from(r.clone()));
                } else {
                    match r {
                        Refusal::Other(e) => refused = kept_refusal(refused.take(), e),
                        Refusal::TooFar { largest, .. } => {
                            if largest.is_some() || !matches!(past, Some(Refusal::TooFar { largest: Some(_), .. })) {
                                past = Some(r.clone());
                            }
                        }
                    }
                }
            })
        },
        |r: &Refusal| match r {
            Refusal::TooFar { largest, .. } => Refused::TooLong { largest: *largest },
            Refusal::Other(_) => Refused::Other,
        },
    );
    if let Some(e) = halted {
        return Err(e);
    }
    match (found?, refused, past) {
        (Reach::Cut(cut), ..) => Ok(Reach::Cut(cut)),
        (_, Some(e), _) => Err(e),
        (Reach::Folded, None, Some(r)) => Err(short_of(r, target)),
        (found, None, _) => Ok(found),
    }
}

/// Where an extension up to `target` (a tool of a cut) is measured to for its first length
/// ([`first_length`]): a plane itself; a face by its body's bounds (its surface extended may
/// reach nearer than they do, and the first length then runs past it: the cut takes it there);
/// `None` for a tool of curves, built at the longest first, as before.
fn toward_tool(tool: &SplitTool) -> Option<Toward> {
    match tool {
        SplitTool::Plane(plane) => {
            let (o, n) = (plane.origin, plane.normal());
            Some(Toward::Plane { origin: [o.x, o.y, o.z], normal: [n.x, n.y, n.z] })
        }
        SplitTool::Face { body, .. } => toward_body(body),
        _ => None,
    }
}

/// Where an extension up to the whole of `target` is measured to: its bounds ([`first_length`]);
/// `None` for a target with no solidcore form (a mesh, refused where it would cut) or bounds
/// that can't be found.
fn toward_body(target: &Body) -> Option<Toward> {
    let (lo, hi) = target.ops_body()?.0.bounds().ok()?;
    Some(Toward::Box { lo, hi })
}

/// The first length of an extension of `body`'s edges `edges` (of `r`) up to a target at
/// `toward`, held under `longest`: [`FIRST_ROOM`] times the least length that can reach it from
/// the edges' middles ([`solidcore_ops::measure::reach_to`]: a path on a surface is never shorter
/// than the straight distance), at least [`FIRST_REACH`] body sizes; `longest` with nothing to
/// measure to. The search goes on from it either way ([`searched`]): it only saves building an
/// extension many times longer than the target needs, which a curved surface may not carry
/// (round past a full turn, past a pole) or SMLib's check refuse (#32273). Only a saving: with
/// nothing to measure, or a measure that fails, it is `longest`, the search as before.
fn first_length(body: &Body, r: &brep::Brep, edges: impl IntoIterator<Item = usize>, toward: Option<Toward>, longest: f64) -> f64 {
    let least = toward.and_then(|toward| {
        let from = edges.into_iter().map(|e| edge_middle(r, e).ok().map(|p| [p.x, p.y, p.z])).collect::<Option<Vec<_>>>()?;
        solidcore_ops::measure::reach_to(&from, toward).ok()
    });
    match least {
        Some(least) => (FIRST_ROOM * least).max(FIRST_REACH * body.size().max(1e-6)).min(longest),
        None => longest,
    }
}

/// Whether failure `e` is the work's own rather than the extension's answer: the kernel failed
/// inside, or the work on this thread was stopped (cancelled, or its allowance spent).
pub(crate) fn halts(e: &KernelError) -> bool {
    matches!(e, KernelError::Internal(_)) || stopped()
}

/// Whether the work on this thread was stopped (cancelled, or its allowance spent).
pub(crate) fn stopped() -> bool {
    solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) || crate::watch::cancelled()
}

/// Whether the work on this thread was stopped (cancelled, or its allowance spent), whatever
/// failure `e` it met: [`halts`] without the kernel's own failures ([`stopped`]). Taken where a
/// failed check means only "not verified" (the several-face self-crossing check, #35119).
pub(crate) fn was_stopped(_e: &KernelError) -> bool {
    stopped()
}

/// The faces extended past the target and cut back where the target meets them ([`cut_back`]):
/// of the shells that grew, the pieces the faces themselves lie in; a shell apart kept whole. The
/// extension is first built a little past the least length that can reach the target
/// ([`first_length`]), at most [`REACH`] body sizes long; one the target misses is lengthened,
/// one too long ([`too_long`]: past a pole, an apex or a full turn of its surface; a trimmed edge
/// of a curved face whose offset folds past its radius of curvature, or leaves the surface) is
/// shortened ([`solidcore_ops::ruled_strip::up_to_target`] picks the lengths, as a law
/// extension's): only a target the extension reaches before it is too long is accepted, the
/// target cutting it all along. Even at the longest length, a piece of the far boundary left
/// by the split means the extension fell short. A side run on free is checked after the cut.
/// The sheet itself stays whole: a target that crosses it is taken where it meets the extension again
/// past the picked edge, and refused, saying so, where no length has that (#38413). Only where the
/// target crosses the picked edge itself does the sheet end on it there, longer on one side and
/// trimmed on the other.
///
/// Round a closed surface the kernel names the full turn as the longest length it builds, but
/// there the extension ends on the sheet's own other edge: joined to it, what lies past the
/// target can't be told from the sheet, so nothing is cut off, or a second face stays. With one
/// edge picked that length, and any within [`CLOSING`] of it, is taken as too long, and the
/// search goes on between the longest that missed the target and it. (With more edges picked the
/// length named is what the others leave open, not where the sheet closes.)
///
/// `onto`: the sheet the extension has to come down on, where only that is of use ([`Landing`]).
fn up_to(body: &Body, at: &[Vec3], picked: &[(usize, usize)], tool: &SplitTool, mode: ExtendMode, onto: Option<&Body>) -> Result<Body> {
    let longest = body.size().max(1e-6) * REACH;
    let longest = onto.map_or(Ok(longest), |sheet| Ok::<_, KernelError>(longest.min(past_all_of(body, at, sheet)?)))?;
    let first = first_length(body, body.record(), picked.iter().map(|(e, _)| *e), toward_tool(tool), longest);
    // the cut's first refusal (the target misses the extension), said where no length reaches it
    let mut missed = None;
    // the target crosses the sheet itself: the face whose extension it didn't cut past the edge
    let mut crosses = None;
    // the length at which the extension closes on the sheet itself, once the kernel names it
    let mut closes: Option<f64> = None;
    let mut reached = Vec::new();
    let mut landing = Landing::default();
    let attempt = |length: f64| -> Attempted<_> {
        if let Some(refused) = landing.passed_by(length) {
            return Err(refused);
        }
        if closes.is_some_and(|turn| length >= turn * (1.0 - CLOSING)) {
            return Err(Refusal::TooFar { at: None, distance: length, why: ExtendRefusal::OverATurn, largest: None });
        }
        // built long to be cut back to the target: no distance to say anything about
        let (long, grown, free, _, _) = continued_open(body, at, picked, length, mode).inspect_err(|r| {
            if let (Refusal::TooFar { why: ExtendRefusal::OverATurn, largest: Some(turn), .. }, [_]) = (r, picked) {
                closes = Some(closes.map_or(*turn, |c| c.min(*turn)));
            }
            landing.refused(length, r);
        })?;
        if let Some(sheet) = onto {
            landing.built(length, far_from(body, &long, &grown, sheet)?);
        }
        let cut = match cut_back(body, &long, &grown, picked, tool) {
            Ok(CutBack::Cut(cut)) => *cut,
            Ok(CutBack::Crosses(face)) => {
                crosses.get_or_insert(face);
                return Ok(None);
            }
            Ok(CutBack::CutsAnother) => return Err(KernelError::Invalid(CUTS_ANOTHER_PART.into()).into()),
            Err(e @ KernelError::Invalid(_)) => {
                missed.get_or_insert(e);
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let tol = far_tolerance(body.size(), length);
        if keeps_far_edge(body, &long, Some(&grown), &cut, tol)? {
            if matches!(tool, SplitTool::Face { .. }) {
                remember_cut(&cut, &mut reached)?;
            }
            return Ok(None);
        }
        Ok(Some((long, cut, free, tol)))
    };
    let found = searched(first, longest, "target", attempt);
    // With no cut past the picked edge at any length, a target that crosses the sheet is refused
    // for that, not for how far the surface could be continued looking for another crossing. A
    // failure of the work itself stays what it is.
    let unreached = match &found {
        Ok(reach) => !matches!(reach, Reach::Cut(_)),
        Err(e) => matches!(e, KernelError::Invalid(_)) && !halts(e),
    };
    if let Some(face) = crosses.filter(|_| unreached) {
        return Err(KernelError::Invalid(format!(
            "the target crosses the sheet itself: the extension of face {face} doesn't reach a crossing past the picked edge"
        )));
    }
    let (long, cut, free, tol) = match found? {
        Reach::Cut(cut) => cut,
        Reach::Missed => {
            return Err(
                missed.unwrap_or_else(|| KernelError::Invalid("the extension never reaches the face it extends up to (all along the edges)".into()))
            );
        }
        Reach::Folded => {
            return Err(KernelError::Invalid(
                "the extension folds over itself or leaves its surface before it reaches the face it extends up to".into(),
            ));
        }
    };
    check_cut_coverage(&long, &cut, std::slice::from_ref(tool), &reached, tol)?;
    let out = crate::record::after(cut, &long, &crate::record::counts(&[body]));
    crosses_nothing_now(&out, &free)?;
    Ok(out)
}

/// What an up-to search ([`up_to`]) knows of where an extension of one side can still come down on
/// a sheet: the longest length built (it missed, or the search had ended there), how far its far
/// edge is from the sheet, and the shortest length refused as too long.
///
/// A longer extension only adds what lies past that far edge, no farther from it than it is
/// longer. So where the sheet is farther off than the lengths left between the two, none of them
/// comes down on it, and none is built (#42489: an end running level above the other sheet was
/// lengthened to its fold, then up to 24 times in between, for a minute).
#[derive(Default)]
struct Landing {
    missed: Option<(f64, f64)>,
    too_long: Option<(f64, Refusal)>,
}

/// How much farther a longer extension may lie past the far edge than it is longer: a side
/// lengthened at a slant runs on by more than the distance across the edge (at 60°, twice it).
/// And how much longer than straight the way to the sheet may be ([`past_all_of`]).
const LANDING_ROOM: f64 = 2.0;

impl Landing {
    /// The extension `length` long was built, its far edge `clear` of the sheet.
    fn built(&mut self, length: f64, clear: f64) {
        if self.missed.is_none_or(|(longest, _)| length > longest) {
            self.missed = Some((length, clear));
        }
    }

    /// The one `length` long was refused.
    fn refused(&mut self, length: f64, r: &Refusal) {
        if too_long(r) && self.too_long.as_ref().is_none_or(|(shortest, _)| length < *shortest) {
            self.too_long = Some((length, r.clone()));
        }
    }

    /// The refusal of the one `length` long, unbuilt, where no length left comes down on the sheet.
    fn passed_by(&self, length: f64) -> Option<Refusal> {
        let ((low, clear), (high, refused)) = (self.missed?, self.too_long.as_ref()?);
        (low < length && length < *high && LANDING_ROOM * (high - low) < clear).then(|| refused.clone())
    }
}

/// The longest extension of `body` at `at` that can still come down on `sheet`: [`LANDING_ROOM`]
/// times the way from there to the sheet's farthest corner. A bend that turns toward a flat target
/// meets it within half a turn, a way of at most pi / 2 times the straight one.
fn past_all_of(body: &Body, at: &[Vec3], sheet: &Body) -> Result<f64> {
    let Some(form) = sheet.ops_body() else { return Ok(f64::INFINITY) };
    let (lo, hi) = form.0.bounds().map_err(|e| failed("target bounds", e.to_string()))?;
    let mut farthest = 0.0_f64;
    for p in at {
        let d = solidcore_ops::measure::box_max_distance_to_point(lo, hi, [p.x, p.y, p.z]).map_err(|e| failed("target distance", e.to_string()))?;
        farthest = farthest.max(d);
    }
    Ok(LANDING_ROOM * (farthest + body.size()))
}

/// How far the edges `long` ends on, `body` with its faces `grown` continued, are from `sheet`.
fn far_from(body: &Body, long: &Body, grown: &GrownPast, sheet: &Body) -> Result<f64> {
    let (off, r) = (near_the_surface(body), long.record());
    let mut far = BTreeSet::new();
    for (f, was) in face_origins(long)?.into_iter().enumerate().filter(|(_, was)| grown.contains_key(was)) {
        let gained = added_corners(body, r, f, was, off)?;
        let new = |v: u32| r.vertices.get(v as usize).is_some_and(|v| gained.contains(&Vec3::new(v.point[0], v.point[1], v.point[2])));
        for l in r.faces.get(f).into_iter().flat_map(|f| &f.loops) {
            let brep::Loop::Edges { edges } = l else { continue };
            for u in edges {
                if record_edge(r, u.edge as usize)?.vertices.into_iter().all(new) {
                    far.insert(u.edge as usize);
                }
            }
        }
    }
    let faces: Vec<usize> = (0..sheet.face_count()).collect();
    let far: Vec<usize> = far.into_iter().collect();
    // (no such edge, or none measured: nothing is known, and every length is tried)
    Ok(crate::distance::edges_closest(long, &far, sheet, crate::distance::Members::Faces(&faces))?.map_or(0.0, |d| d.distance))
}

/// Why an extension is refused up to a target that crosses the edge it grows past, where that edge
/// doesn't tell which part of the surface ends on the target ([`grows_one_plain_edge`]).
const CUTS_ANOTHER_PART: &str = "the target also cuts through another part of the surface, which would be cut off with the extension";

/// Whether face `was` of `body` grows past one edge, a picked one, and it is plain: closed, or at each
/// of its ends the next side of the face leaves the corner into the face by more than the angle that
/// counts as smooth. So not at an inside corner, nor beside a round or another edge that runs on along
/// it. False too where any of this cannot be read.
fn grows_one_plain_edge(body: &Body, was: usize, picked: &[(usize, usize)], grown: &GrownPast) -> Result<bool> {
    let mut edges = grown.get(&was).into_iter().flatten().copied();
    let (Some(e), None) = (edges.next(), edges.next()) else { return Ok(false) };
    if !picked.contains(&(e, was)) {
        return Ok(false);
    }
    let r = body.record();
    let edge = record_edge(r, e)?;
    if edge.vertices[0] == edge.vertices[1] {
        return Ok(true);
    }
    let sides = next_to(r, was, e)?;
    let Ok(curve) = ExactCurve::read(edge.parameters()) else { return Ok(false) };
    if sides.len() != 2 {
        return Ok(false);
    }
    // Square to the edge in the face, at `fraction` of it, always to the same side of the edge.
    let across = |fraction: f64| -> Option<Vec3> {
        let (at, along) = curve.at(edge.interval, fraction)?;
        seam_direction(body.face_normal_at(was, at).ok()??, along)
    };
    let (Some(middle), Ok(inward)) = (across(0.5), body.edge_inward(e, was)) else { return Ok(false) };
    for (side, v) in sides {
        let into = across(if edge.vertices[0] == v { 0.0 } else { 1.0 });
        let (Some(into), Some(leaves)) = (into, direction_from_vertex(record_edge(r, side)?, v)) else { return Ok(false) };
        if inward_part(leaves, into, middle, Vec3::from(inward)) <= crate::smooth_edges::ANGLE {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What a target face has to part of `long`, `body` with its faces `grown` continued, from the points
/// `near` on the pieces that stay: the corners each face gained ([`added_corners`]), and the ends of
/// the moved sides that end on the side beside them (`sides`, [`sides_ending_on`]), which are no such
/// corners. A target that parts only the other extensions is continued to those sides. The faces
/// that didn't grow are not named: one apart from those the target cuts would leave the question
/// without an answer.
fn extension_apart(body: &Body, long: &Body, grown: &GrownPast, near: &[Vec3], sides: &BTreeSet<usize>) -> Result<FarPoints> {
    let off = near_the_surface(body);
    let r = long.record();
    let mut far = Vec::new();
    for (f, was) in face_origins(long)?.into_iter().enumerate().filter(|(_, was)| grown.contains_key(was)) {
        far.extend(added_corners(body, r, f, was, off)?);
    }
    for side in sides {
        for v in record_edge(r, *side)?.vertices {
            let v = r.vertices.get(v as usize).ok_or_else(|| failed("cut back", format!("no vertex {v}")))?;
            far.push(Vec3::new(v.point[0], v.point[1], v.point[2]));
        }
    }
    Ok(far_points(near, &far))
}

/// The faces of the shells of `long` that grew ([`continued`]), which a target is cut into.
fn grown_shells(long: &Body, grown: &GrownPast) -> Result<Vec<usize>> {
    let origin = face_origins(long)?;
    let grows = |f: &usize| origin.get(*f).is_some_and(|o| grown.contains_key(o));
    Ok(connected_faces(long.record()).into_iter().filter(|s| s.iter().any(grows)).flatten().collect())
}

/// [`extension_apart`] from the points of `body` that stay ([`staying`]; `inside`: one in each face).
fn parted_by_a_face(body: &Body, long: &Body, grown: &GrownPast, ended: &BTreeMap<usize, BTreeSet<usize>>, inside: &[Vec3]) -> Result<FarPoints> {
    let near = grown.keys().map(|f| staying(body, *f, grown, ended, inside)).collect::<Result<Vec<_>>>()?.concat();
    extension_apart(body, long, grown, &near, &ended.values().flatten().copied().collect())
}

/// Points of face `was` of `body` on the piece of it a target keeps: the middle of each edge it grew
/// past that `ended` ([`ended_on`]) names, or with none the point `points` has inside it.
fn staying(body: &Body, was: usize, grown: &GrownPast, ended: &BTreeMap<usize, BTreeSet<usize>>, points: &[Vec3]) -> Result<Vec<Vec3>> {
    let past = grown.get(&was).into_iter().flatten().filter(|e| ended.contains_key(e));
    let held = past.map(|e| edge_middle(body.record(), *e)).collect::<Result<Vec<_>>>()?;
    if !held.is_empty() {
        return Ok(held);
    }
    points.get(was).map(|p| vec![*p]).ok_or_else(|| failed("cut back", format!("face {was} has no point inside")))
}

/// What [`cut_back`] makes of an extension.
enum CutBack {
    /// The extension cut where the target meets it past the picked edges.
    Cut(Box<Body>),
    /// The target crosses the sheet itself, and this extension doesn't reach where the target
    /// meets it past the picked edge of this face of the sheet (nothing may be there to reach).
    Crosses(usize),
    /// The target crosses an edge the sheet grows past that is not plain ([`CUTS_ANOTHER_PART`]).
    CutsAnother,
}

/// `long` (`body` with its faces `grown` continued past their edges, [`continued`]) cut where the
/// tool meets the shells that grew (the faces edges join to a grown one), the sheet it grew from
/// whole in it. A shell apart from those is kept whole, the tool crossing it or not: it isn't
/// extended, so there is nothing to cut back. The pieces are told by the face each is a piece of,
/// not by picks as a Trim's are, so no pick limit applies.
///
/// Where the target doesn't cross the sheet as it was, of a face it cuts the region holding a point
/// inside the face as it was is kept ([`crate::surface_untrim::face_point`]), or, past a side that
/// ends on the one beside it ([`ended_on`]), the region holding the middle of that side as it was
/// (the face goes on past the target there, on the far side of its neighbour, and a point inside it
/// can lie there); of one it misses, the face whole. Refused where the tool misses a grown face's
/// extension, wholly or in part (every piece of that face is kept, its extension with them), or
/// runs along it (a piece kept still reaches a corner the extension added, or holds part of a moved
/// side that ends on the side beside it, whose ends are no such corners: [`sides_ending_on`]).
///
/// A tool may cross a face as it was, too (#38413). That doesn't make the sheet shorter: only the
/// strip past the edges is cut ([`Trial::strip_cut`]), and where the target doesn't meet that all
/// along, it is told ([`CutBack::Crosses`]). But where the target crosses an edge of `picked`
/// (edges, with their faces), that end has points on both sides of it, and "up to" it is the target
/// itself: of that face only the region of its inside is kept, trimming it where it lay past the
/// target ([`Trial::regions_kept`]). So it has to be a plain edge ([`grows_one_plain_edge`]). The
/// history is over `[long]`.
fn cut_back(body: &Body, long: &Body, grown: &GrownPast, picked: &[(usize, usize)], tool: &SplitTool) -> Result<CutBack> {
    let origin = face_origins(long)?;
    let faces = grown_shells(long, grown)?;
    // The points inside the faces of `body` are read once, for all of them, and only where asked for:
    // a plane or a curve runs on past the sheet, so it needs none before the split.
    let mut points = None;
    let mut apart = FarPoints::default();
    let ended = ended_on(body, long, grown)?;
    if matches!(tool, SplitTool::Face { .. }) {
        let inside: &[Vec3] = points.insert(crate::surface_untrim::face_points(body)?);
        apart = parted_by_a_face(body, long, grown, &ended, inside)?;
    }
    let (split, map, made) = crate::splitface::split_apart_if_crossed(long, &faces, tool, &apart)?.ok_or_else(never_met)?;
    let cut: Vec<usize> = faces.iter().zip(&made).filter(|(_, m)| **m != 0).map(|(f, _)| *f).collect();
    let points = match points {
        Some(points) => points,
        None if cut.is_empty() => Vec::new(),
        None => crate::surface_untrim::face_points(body)?,
    };
    let reach = split.size().max(1e-6) * 1e-3;
    let trial = Trial { body, long, grown, tool, origin, faces, cut, apart, ended, points, reach };
    let held = trial.parts_of_the_sheet(picked)?;
    let mut edge_crossed = false;
    for h in held.iter().filter(|h| h.edge_crossed || h.parts.iter().any(|(_, past)| *past)) {
        if !grows_one_plain_edge(body, h.was, picked, grown)? {
            return Ok(CutBack::CutsAnother);
        }
        edge_crossed = true;
    }
    if !edge_crossed && held.iter().any(|h| h.parts.len() > 1) {
        return trial.strip_cut();
    }
    trial.regions_kept(&split, &map, &held, picked)
}

/// Why a target that crosses no face an extension grew is refused ([`cut_back`]).
fn never_met() -> KernelError {
    KernelError::Invalid("the target never meets the extension: it doesn't cross the faces grown past the picked edges".into())
}

/// An extension being cut back to its target ([`cut_back`]).
struct Trial<'a> {
    /// The surface as it was.
    body: &'a Body,
    /// It with its faces continued.
    long: &'a Body,
    /// The faces of `body` that grew, with the edges they grew past.
    grown: &'a GrownPast,
    /// The target.
    tool: &'a SplitTool<'a>,
    /// The face of `body` each face of `long` is ([`face_origins`]).
    origin: Vec<usize>,
    /// The faces of `long` the target is cut into ([`grown_shells`]).
    faces: Vec<usize>,
    /// Those of `faces` it cuts.
    cut: Vec<usize>,
    /// What a target face has to part ([`extension_apart`]).
    apart: FarPoints,
    /// The moved sides that end on the side beside them ([`ended_on`]).
    ended: BTreeMap<usize, BTreeSet<usize>>,
    /// A point inside each face of `body`; none where the target cuts no face.
    points: Vec<Vec3>,
    /// How far from a piece a point inside it may lie.
    reach: f64,
}

/// A face the target cuts, as it was before it grew ([`Trial::parts_of_the_sheet`]).
struct Held {
    /// The face of the extended body.
    face: usize,
    /// The face of the body it was.
    was: usize,
    /// A point inside it as it was.
    inside: Vec3,
    /// A point inside every part the target parts it into, and whether that part goes with a picked
    /// edge past the target ([`edges_past`]); none where it doesn't.
    parts: Vec<(Vec3, bool)>,
    /// Whether the target crosses a picked edge of it: more than one part has a piece of it.
    edge_crossed: bool,
}

/// The pieces of a face the target cuts that hold parts of it as it was ([`Trial::regions_kept`]).
struct HeldPieces {
    /// Those of its inside.
    inside: BTreeSet<usize>,
    /// Those of every part of it that stays.
    all: BTreeSet<usize>,
    /// Whether the target parts it as it was.
    parted: bool,
    /// Whether an edge of it is picked.
    picks: bool,
    /// Whether the target crosses that edge.
    edge_crossed: bool,
}

impl Trial<'_> {
    /// The face of `body` that face `f` of `long` was.
    fn was(&self, f: usize) -> Result<usize> {
        self.origin.get(f).copied().ok_or_else(|| failed("cut back", format!("face {f} comes from no face")))
    }

    /// The faces of `long` that grew.
    fn grew(&self) -> Vec<usize> {
        self.faces.iter().copied().filter(|f| self.origin.get(*f).is_some_and(|o| self.grown.contains_key(o))).collect()
    }

    /// The first face of `body` whose extension `cut` still holds part of by a moved side that ends
    /// on the side beside it ([`sides_ending_on`]).
    fn side_kept(&self, cut: &Body) -> Result<Option<usize>> {
        for side in self.ended.values().flatten() {
            if !edges_from(cut, &BTreeSet::from([*side]))?.is_empty() {
                let face = record_edge(self.long.record(), *side)?.uses.first().map(|u| u.face as usize);
                return self.was(face.ok_or_else(|| failed("cut back", format!("edge {side} has no face")))?).map(Some);
            }
        }
        Ok(None)
    }

    /// Each face of `cut` as it was before it grew, with a point inside it and one in every part the
    /// target parts it into, whether the target crosses an edge of it that is `picked`, and which
    /// parts lie along a picked edge past the target ([`edges_past`]; not told for a tool of several
    /// curves, which has no one side). The face as it was, bounded by its own edges, is split by the
    /// very tool that cuts `faces` of `long` ([`crate::splitface::split_as_within`]): no parts where
    /// the target doesn't cross it. A part with its inside on the target itself (within the bodies'
    /// tolerance: a sliver where the target runs along the face's own edge) is no part of its own.
    fn parts_of_the_sheet(&self, picked: &[(usize, usize)]) -> Result<Vec<Held>> {
        let Self { body, long, tool, .. } = *self;
        let mut out = Vec::new();
        let mut were = Vec::new();
        for &face in &self.cut {
            let was = self.was(face)?;
            let inside = self.points.get(was).copied().ok_or_else(|| failed("cut back", format!("face {was} has no point inside")))?;
            out.push(Held { face, was, inside, parts: Vec::new(), edge_crossed: false });
            were.push(was);
        }
        if out.is_empty() {
            return Ok(out);
        }
        let Some((parts, of)) = crate::splitface::split_as_within(body, &were, tool, (long, &self.faces, &self.apart))? else { return Ok(out) };
        // one field tells how far a point is from the target; a tool of several curves has no one side
        let target = if crate::splitface::field_count(tool)? == 1 { Some(crate::splitface::ToolSide::of(tool, long)?) } else { None };
        let tol = on_tolerance(body, long);
        let insides = crate::surface_untrim::face_points(&parts)?;
        // the faces of `parts` that `Held::parts` are
        let mut numbers = vec![Vec::new(); out.len()];
        for (held, numbers) in out.iter_mut().zip(&mut numbers) {
            let own: Vec<(usize, Vec3)> =
                insides.iter().zip(&of).enumerate().filter(|(_, (_, o))| **o == held.was).map(|(i, (p, _))| (i, *p)).collect();
            // whole, its one point stands
            if own.len() < 2 {
                continue;
            }
            let edges: Vec<usize> = picked.iter().filter(|(_, f)| *f == held.was).map(|(e, _)| *e).collect();
            let mut along = 0;
            for (part, p) in own {
                if target.as_ref().is_some_and(|t| t.at(p).abs() <= tol) {
                    continue;
                }
                held.parts.push((p, false));
                numbers.push(part);
                along += usize::from(has_part_of(body, &edges, &parts, part, tol)?);
            }
            held.edge_crossed = along > 1;
        }
        let Some(target) = target else { return Ok(out) };
        let past = edges_past(body, picked, &out, &target, tol)?;
        for (held, numbers) in out.iter_mut().zip(&numbers) {
            let edges: Vec<usize> = picked.iter().filter(|(e, f)| *f == held.was && past.contains(e)).map(|(e, _)| *e).collect();
            if edges.is_empty() || held.edge_crossed {
                continue;
            }
            let along = numbers.iter().map(|part| has_part_of(body, &edges, &parts, *part, tol)).collect::<Result<Vec<bool>>>()?;
            // a face with nothing left short of the target stays whole, and its extension is refused
            if along.iter().all(|a| *a) {
                continue;
            }
            for ((_, past), along) in held.parts.iter_mut().zip(along) {
                *past = along;
            }
        }
        Ok(out)
    }

    /// `long` cut by the whole of the target (`split`, `map` the face of `long` each of its faces is
    /// a piece of), keeping the regions the faces of `body` lie in. Where the target crosses a picked
    /// edge, that face ends on it there. The picked edges that join end to end are one rim: where the
    /// target crosses it anywhere, a face whose own picked edge lies wholly past the target loses the
    /// part along that edge too ([`edges_past`]), so every face ends on the target. The faces beside
    /// it stay whole, unless what they keep past the target holds on to the extension there: then
    /// they are cut with it.
    fn regions_kept(&self, split: &Body, map: &[usize], held: &[Held], picked: &[(usize, usize)]) -> Result<CutBack> {
        let Self { body, long, tool, .. } = *self;
        let (region, count) = crate::splitface::regions(split, tool)?;
        let mut sheet = Vec::new();
        let mut rim_crossed = false;
        for h in held {
            let holding = |p: Vec3| -> Result<usize> {
                piece_holding(split, map, h.face, p, self.reach)?
                    .ok_or_else(|| failed("cut back", format!("no piece of face {} holds its inside", h.was)))
            };
            let parted = h.parts.len() > 1;
            let stay = if parted { vec![h.inside] } else { staying(body, h.was, self.grown, &self.ended, &self.points)? };
            let inside = stay.into_iter().map(holding).collect::<Result<BTreeSet<_>>>()?;
            let trimmed = h.parts.iter().any(|(_, past)| *past);
            rim_crossed |= trimmed || h.edge_crossed;
            let mut all = if trimmed { BTreeSet::new() } else { inside.clone() };
            if parted {
                for (p, _) in h.parts.iter().filter(|(_, past)| !*past) {
                    all.insert(holding(*p)?);
                }
            }
            let picks = picked.iter().any(|(_, f)| *f == h.was);
            sheet.push(HeldPieces { inside, all, parted, picks, edge_crossed: h.edge_crossed });
        }
        // Which pieces are kept, and whether the target crosses a face kept whole. Faces not cut, those
        // of the shells apart included, are kept whole.
        let cut: BTreeSet<usize> = self.cut.iter().copied().collect();
        let keeping = |beside_whole: bool| -> (Vec<bool>, bool) {
            let mut wanted = vec![false; count];
            let mut want = |piece: usize| {
                if let Some(w) = region.get(piece).and_then(|r| wanted.get_mut(*r)) {
                    *w = true;
                }
            };
            map.iter().enumerate().filter(|(_, f)| !cut.contains(f)).for_each(|(piece, _)| want(piece));
            let mut crossed = false;
            for s in &sheet {
                if s.edge_crossed || !(s.picks || beside_whole) {
                    s.inside.iter().copied().for_each(&mut want);
                } else {
                    crossed |= s.parted && s.all.len() > 1;
                    s.all.iter().copied().for_each(&mut want);
                }
            }
            (region.iter().map(|r| wanted.get(*r).copied().unwrap_or(false)).collect(), crossed)
        };
        let grew = self.grew();
        let (mut kept, mut crossed) = keeping(true);
        let mut uncut = still_reaches(body, long, split, &self.origin, map, &grew, &kept)?;
        if uncut.is_some() && rim_crossed {
            (kept, crossed) = keeping(false);
            uncut = still_reaches(body, long, split, &self.origin, map, &grew, &kept)?;
        }
        let mut out = None;
        if uncut.is_none() {
            let cut = if crossed {
                cut_outside(long, split, map, &kept, self.reach)?
            } else {
                let dropped: Vec<usize> = kept.iter().enumerate().filter(|(_, k)| !**k).map(|(i, _)| i).collect();
                // The split's lines are the cut back, which the pieces kept do not keep.
                let trimmed = if dropped.is_empty() { split.clone() } else { crate::surfaces::faces_taken_away(split, &dropped)? };
                crate::record::after(trimmed, split, &crate::record::counts(&[long]))
            };
            uncut = self.side_kept(&cut)?;
            out = Some(cut);
        }
        match (uncut, out) {
            (None, Some(cut)) => Ok(CutBack::Cut(Box::new(cut))),
            (Some(was), _) if crossed => Ok(CutBack::Crosses(was)),
            (was, _) => Err(KernelError::Invalid(format!(
                "the target doesn't cut the extension of face {} off: it misses it, or crosses only part of it",
                was.unwrap_or_default()
            ))),
        }
    }

    /// `long` with only the strips past the edges the sheet grew past cut by the target, for one that
    /// crosses the sheet as it was but none of its picked edges. `long` is parted along the sheet's
    /// own edges first, so what the target does to the sheet and to the strips is told apart. The
    /// sheet's pieces are all kept, and of a strip the pieces that lie along an edge it grew past;
    /// then `long` is cut afresh along the lines between those and the rest ([`cut_outside`]), so no
    /// line is left across the sheet.
    fn strip_cut(&self) -> Result<CutBack> {
        let Self { body, long, tool, .. } = *self;
        let grew = self.grew();
        let mut lines = Vec::new();
        for f in grew.iter().copied().filter(|f| self.cut.contains(f)) {
            lines.extend(own_edges_inside(body, self.was(f)?, long, f)?.into_iter().map(|e| (f, e)));
        }
        let Some((first, _)) = lines.first().copied() else {
            let f = grew.first().copied().ok_or_else(never_met)?;
            return Ok(CutBack::Crosses(self.was(f)?));
        };
        let parted = parted_along(long, body, &lines)?;
        let of = face_origins(&parted)?;
        let listed: BTreeSet<usize> = self.faces.iter().copied().collect();
        let faces: Vec<usize> = of.iter().enumerate().filter(|(_, f)| listed.contains(f)).map(|(i, _)| i).collect();
        let Some((split, map, _)) = crate::splitface::split_apart_if_crossed(&parted, &faces, tool, &self.apart)? else {
            return Ok(CutBack::Crosses(self.was(first)?));
        };
        // the piece of each face parted that is the face as it was
        let mut sheet = BTreeMap::new();
        for f in lines.iter().map(|(f, _)| *f).collect::<BTreeSet<_>>() {
            let was = self.was(f)?;
            let inside = self.points.get(was).copied().ok_or_else(|| failed("cut back", format!("face {was} has no point inside")))?;
            let piece = piece_holding(&parted, &of, f, inside, self.reach)?
                .ok_or_else(|| failed("cut back", format!("no piece of face {was} holds its inside")))?;
            sheet.insert(f, piece);
        }
        // each piece's face of `long`, and whether it is of a strip
        let pieces: Vec<(usize, bool)> = map
            .iter()
            .map(|q| {
                let f = of.get(*q).copied().ok_or_else(|| failed("cut back", format!("no face {q}")))?;
                Ok((f, sheet.get(&f).is_some_and(|s| s != q)))
            })
            .collect::<Result<_>>()?;
        let mut kept: Vec<bool> = pieces.iter().map(|(_, strip)| !strip).collect();
        let on = on_tolerance(&split, body);
        for (e, edge) in split.record().edges.iter().enumerate() {
            let [a, b] = edge.uses.as_slice() else { continue };
            let (a, b) = (a.face as usize, b.face as usize);
            let strip = match (pieces.get(a), pieces.get(b)) {
                (Some((f, false)), Some((g, true))) if f == g => b,
                (Some((f, true)), Some((g, false))) if f == g => a,
                _ => continue,
            };
            let Some(past) = pieces.get(strip).and_then(|(f, _)| self.origin.get(*f)).and_then(|was| self.grown.get(was)) else { continue };
            let past: Vec<usize> = past.iter().copied().collect();
            let near = body.closest_to_point(&[], &past, edge_middle(split.record(), e)?.into())?;
            if let Some(k) = kept.get_mut(strip) {
                *k |= near.is_some_and(|c| c.distance <= on);
            }
        }
        let map: Vec<usize> = pieces.iter().map(|(f, _)| *f).collect();
        if let Some(was) = still_reaches(body, long, &split, &self.origin, &map, &grew, &kept)? {
            return Ok(CutBack::Crosses(was));
        }
        let cut = cut_outside(long, &split, &map, &kept, self.reach)?;
        Ok(match self.side_kept(&cut)? {
            Some(was) => CutBack::Crosses(was),
            None => CutBack::Cut(Box::new(cut)),
        })
    }
}

/// The edges of face `was` of `body` that run inside face `f` of `long`, the face it was continued
/// to: those not on its boundary all along. One with no curve of its own (at a pole) is none.
fn own_edges_inside(body: &Body, was: usize, long: &Body, f: usize) -> Result<Vec<usize>> {
    let of = |r: &brep::Brep, f: usize| -> Vec<usize> {
        r.edges.iter().enumerate().filter(|(_, e)| e.uses.iter().any(|u| u.face as usize == f)).map(|(i, _)| i).collect()
    };
    let rim = of(long.record(), f);
    let on = on_tolerance(long, body);
    let mut out = Vec::new();
    for e in of(body.record(), was) {
        let edge = record_edge(body.record(), e)?;
        let Ok(curve) = ExactCurve::read(edge.parameters()) else { continue };
        for fraction in [0.001, 0.5, 0.999] {
            let (p, _) = curve.at(edge.interval, fraction).ok_or_else(|| failed("cut back", format!("cannot evaluate edge {e}")))?;
            if long.closest_to_point(&[], &rim, p.into())?.is_none_or(|c| c.distance > on) {
                out.push(e);
                break;
            }
        }
    }
    Ok(out)
}

/// The first of the faces `grew` of `long` (`body` extended) whose extension the pieces `kept` of
/// `split` (`long` cut by the target; `map` the face of `long` each is of) don't cut off, by the
/// face of `body` it was (`origin`); `None` where every one is cut back.
fn still_reaches(body: &Body, long: &Body, split: &Body, origin: &[usize], map: &[usize], grew: &[usize], kept: &[bool]) -> Result<Option<usize>> {
    // A grown face is cut back where a piece is dropped and no piece kept reaches a corner its
    // extension added (one off the face as it was): a target running along the extension, or
    // across only part of it, keeps a piece that still runs to the far end.
    let (off, on) = (near_the_surface(body), split.size().max(1e-6) * 1e-9);
    for &f in grew {
        let was = origin.get(f).copied().unwrap_or(f);
        if map.iter().zip(kept).all(|(of, k)| *of != f || *k) {
            return Ok(Some(was));
        }
        for p in added_corners(body, long.record(), f, was, off)? {
            let reached = split.faces_within(p, on)?.iter().any(|(piece, _)| map.get(*piece) == Some(&f) && kept.get(*piece) == Some(&true));
            if reached {
                return Ok(Some(was));
            }
        }
    }
    Ok(None)
}

/// The piece of face `f` nearest `p` within `reach`: of the faces of `split`, each a piece of the
/// face `map` names, by their exact distances.
fn piece_holding(split: &Body, map: &[usize], f: usize, p: Vec3, reach: f64) -> Result<Option<usize>> {
    let near = split.faces_within(p, reach)?.into_iter().filter(|(piece, _)| map.get(*piece) == Some(&f));
    Ok(near.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(piece, _)| piece))
}

/// The edges of `picked` that lie past the target on a rim the target crosses. The picked edges that
/// share a vertex are one rim. The side its sheet is kept on is that of the inside of a face whose
/// own picked edge the target crosses, or, with none (the target passes through a corner of the rim),
/// that of an edge whose face the target doesn't part. An edge on the other side lies past it. A rim
/// that lies wholly past the target has neither, so none of its edges is told. `held` are the faces
/// of `body` the target cuts.
fn edges_past(body: &Body, picked: &[(usize, usize)], held: &[Held], target: &crate::splitface::ToolSide, tol: f64) -> Result<BTreeSet<usize>> {
    let record = body.record();
    let of = |face: usize| held.iter().find(|h| h.was == face);
    let mut left: Vec<(usize, usize)> = picked.to_vec();
    let mut out = BTreeSet::new();
    while let Some(first) = left.pop() {
        let mut rim = vec![first];
        let mut corners = BTreeSet::from(record_edge(record, first.0)?.vertices);
        loop {
            let mut apart = Vec::new();
            let before = rim.len();
            for (e, f) in left {
                let ends = record_edge(record, e)?.vertices;
                if ends.iter().any(|v| corners.contains(v)) {
                    corners.extend(ends);
                    rim.push((e, f));
                } else {
                    apart.push((e, f));
                }
            }
            left = apart;
            if rim.len() == before {
                break;
            }
        }
        if rim.len() < 2 {
            continue;
        }
        let mut sides = Vec::new();
        for (e, f) in &rim {
            sides.push((*e, *f, target.at(edge_middle(record, *e)?)));
        }
        let crossed = rim.iter().filter_map(|(_, f)| of(*f)).filter(|h| h.edge_crossed).map(|h| target.at(h.inside)).find(|s| s.abs() > tol);
        let whole = || sides.iter().filter(|(_, f, _)| of(*f).is_none_or(|h| h.parts.len() < 2)).map(|(_, _, s)| *s).find(|s| s.abs() > tol);
        let Some(kept) = crossed.or_else(whole) else { continue };
        out.extend(sides.iter().filter(|(_, _, s)| s.abs() > tol && (*s > 0.0) != (kept > 0.0)).map(|(e, _, _)| *e));
    }
    Ok(out)
}

/// Whether face `f` of `parts` (`body` with faces split) runs along any part of the edges `edges`
/// of `body`: the middle of one of its own boundary edges lies on one of them within `tol` (the
/// kernel's closest point of the edge).
fn has_part_of(body: &Body, edges: &[usize], parts: &Body, f: usize, tol: f64) -> Result<bool> {
    let form = body.ops_body().ok_or_else(|| failed("cut back", "the sheet has no solidcore form"))?;
    let (ops, order) = &*form;
    let record = parts.record();
    let face = record.faces.get(f).ok_or_else(|| failed("cut back", format!("no face {f}")))?;
    for l in &face.loops {
        let brep::Loop::Edges { edges: uses } = l else { continue };
        for u in uses {
            let own = u.edge as usize;
            if record_edge(record, own)?.uses.len() != 1 {
                continue;
            }
            let p = edge_middle(record, own)?;
            for &e in edges {
                let near = ops.edge_closest_point(order, e, [p.x, p.y, p.z]).map_err(|err| failed("cut back", err.to_string()))?;
                if near.is_some_and(|c| c.distance <= tol) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// `long` with its faces parted along edges of `from`, `lines` naming for each the face and the edge
/// ([`solidcore_ops::trim::split_faces_along_edges`]). The history is over `[long]`.
fn parted_along(long: &Body, from: &Body, lines: &[(usize, usize)]) -> Result<Body> {
    const WHAT: &str = "extend: cutting the extension where it ends";
    let no_form = || KernelError::Failed(format!("{WHAT}: the extension has no exact form"));
    let (form, edges) = (long.ops_body_result(WHAT, no_form)?, from.ops_body_result(WHAT, no_form)?);
    let ((ops, order), (cut_ops, cut_order)) = (&*form, &*edges);
    let refused = |e| crate::body::ops_failure(WHAT, e);
    let (parted, edit) = solidcore_ops::trim::split_faces_along_edges(ops, order, cut_ops, cut_order, lines).map_err(refused)?;
    let (record, _) = parted.to_record().map_err(refused)?;
    let parted = crate::record::body_from_ops_edit(record, edit, &BTreeSet::new(), long)?.with_color(long.color());
    let check = parted.smlib()?.check(solidcraft_smlib::CheckLevel::All).map_err(|e| failed("cut back", e))?;
    if !check.is_valid() {
        return Err(failed("cut back", format!("SMLib's check refuses the result: {check}")));
    }
    Ok(parted)
}

/// `long` cut only where a piece of a face `split` keeps (`kept`) meets one it doesn't, the
/// pieces not kept taken away: `split` is `long` cut by the target, `map` the face of `long` each
/// of its faces is a piece of, and pieces kept that meet along a line of that cut stay one face, as
/// they were. `long` is cut afresh along just the lines between the two ([`parted_along`]) rather
/// than the pieces of `split` joined again, so a face of any surface comes out with no line across
/// it. The history is over `[long]`.
fn cut_outside(long: &Body, split: &Body, map: &[usize], kept: &[bool], reach: f64) -> Result<Body> {
    let mut lines = Vec::new();
    for (e, edge) in split.record().edges.iter().enumerate() {
        let [a, b] = edge.uses.as_slice() else { continue };
        let (a, b) = (a.face as usize, b.face as usize);
        let (Some(f), Some(g)) = (map.get(a), map.get(b)) else { continue };
        if f == g && kept.get(a) != kept.get(b) {
            lines.push((*f, e));
        }
    }
    let parted = parted_along(long, split, &lines)?;
    let of = face_origins(&parted)?;
    // The pieces to drop, by a point inside each piece of the first cut that was dropped.
    let insides = crate::surface_untrim::face_points(split)?;
    let mut dropped = BTreeSet::new();
    for ((p, f), _) in insides.iter().zip(map).zip(kept).filter(|(_, k)| !**k) {
        let piece =
            piece_holding(&parted, &of, *f, *p, reach)?.ok_or_else(|| failed("cut back", format!("no piece of face {f} holds what is cut off")))?;
        dropped.insert(piece);
    }
    let dropped: Vec<usize> = dropped.into_iter().collect();
    let trimmed = crate::surfaces::faces_taken_away(&parted, &dropped)?;
    Ok(crate::record::after(trimmed, &parted, &crate::record::counts(&[long])))
}

/// Growing opposite edges can move both ends of a side. As in the whole-body stop, a
/// lengthened side still contains the middle of its original edge.
fn continues_side(body: &Body, was: usize, long: &Body, edge: usize, on: f64) -> Result<bool> {
    for original in body.rim_edges(&[was])? {
        let middle = edge_middle(body.record(), original)?;
        if long.closest_to_point(&[], &[edge], middle.into())?.is_some_and(|p| p.distance <= on) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The corners of face `f` of `long` (`body` extended) farther than `off` from face `was` of
/// `body`, the face it was: those its extension added.
fn added_corners(body: &Body, long: &brep::Brep, f: usize, was: usize, off: f64) -> Result<Vec<Vec3>> {
    let face = long.faces.get(f).ok_or_else(|| failed("cut back", format!("no face {f}")))?;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for l in &face.loops {
        let brep::Loop::Edges { edges } = l else { continue };
        for u in edges {
            for v in record_edge(long, u.edge as usize)?.vertices {
                if !seen.insert(v) {
                    continue;
                }
                let w = long.vertices.get(v as usize).ok_or_else(|| failed("cut back", format!("no vertex {v}")))?;
                let p = Vec3::new(w.point[0], w.point[1], w.point[2]);
                if !body.faces_within(p, off)?.iter().any(|(g, _)| *g == was) {
                    out.push(p);
                }
            }
        }
    }
    Ok(out)
}

/// The face of `body` each face of `long` (`body` extended) is: its history's one origin, or, with
/// no history, the one face of a body of one.
fn face_origins(long: &Body) -> Result<Vec<usize>> {
    let Some(h) = long.history() else {
        return if long.face_count() == 1 { Ok(vec![0]) } else { Err(failed("cut back", "the extension has no history")) };
    };
    h.faces
        .iter()
        .map(|fp| match fp.origins.as_slice() {
            [FaceOrigin::Face { operand: 0, face }] => Ok(*face),
            _ => Err(failed("cut back", "a face of the extension comes from no one face")),
        })
        .collect()
}

/// How far past its edges (picked at `at`) `body` extends to reach past all of `target`: its own
/// reach ([`REACH`]), or past the farthest corner of the target's box from a pick, with room for the
/// body's other points, when that is farther.
fn reach_of(body: &Body, at: &[Vec3], target: &Body) -> Result<f64> {
    let size = body.size().max(1e-6);
    let own = size * REACH;
    // A target with no solidcore form (a mesh) is refused where it would cut.
    let (Some(p), Some(form)) = (at.first(), target.ops_body()) else { return Ok(own) };
    let (lo, hi) = form.0.bounds().map_err(|e| failed("target bounds", e.to_string()))?;
    let farthest =
        solidcore_ops::measure::box_max_distance_to_point(lo, hi, [p.x, p.y, p.z]).map_err(|e| failed("target distance", e.to_string()))?;
    Ok(own.max(farthest + 2.0 * size))
}

/// A point inside each face of `body`, in face order, read once for all faces
/// ([`crate::surface_untrim::face_points`]).
fn inside_points(body: &Body) -> Result<Vec<Vec3>> {
    crate::surface_untrim::face_points(body)
}

/// The refusal of an extension part of which never meets the body it extends up to.
fn missed_the_body() -> KernelError {
    KernelError::Invalid("part of the extension never meets the body it would extend up to".into())
}

/// Whether `e` is the stop's refusal of an extension part of which never meets the body
/// ([`crate::surface_trim::stop_extension`]).
fn never_meets(e: &KernelError) -> bool {
    matches!(e, KernelError::Invalid(m) if m.contains("never meets the body"))
}

/// How much of the longest extension's length one that has not come round to the surface must have for
/// [`up_to_body`] to stop it instead: enough that it reaches what the longest reaches.
const NEARLY: f64 = 0.99;

/// The faces extended past the target body and cut where they first run into it, keeping the
/// pieces the surface's own faces lie in, and the faces of the target whose surfaces, extended,
/// cut them. Where the target's faces as they are stop all of the extension, they cut it and no
/// face is extended. Where the target is smaller than the extension (part of it never meets the
/// target as it is), the surfaces of the faces it meets first cut it, each extended
/// ([`past_the_body`]), or, where it meets none of a surface body's, those of the faces it passes
/// beside ([`stopping_faces`]). The extension is first built a little past the least length that can
/// reach the body's bounds ([`first_length`]), at most long enough to pass the whole body
/// ([`reach_of`]); one part of which never meets the body short of that is lengthened, one too
/// long ([`too_long`]) shortened, as [`up_to`] does: only a body the extension reaches before it
/// is too long is accepted (the stop says where part of it never meets the body). Where no
/// shorter length is stopped whole by the body as it is, the longest one is stopped by the faces
/// it meets first, as the whole extension is: a body smaller than the extension (a lid narrower
/// than the edge) is still reached. Near a full turn the far edge has come round to the
/// surface, or as good as ([`continued_open`] keeps it off by a little), and the cut of the longest one can fail for that, or keep the far end with the surface it
/// has come round to ([`runs_past_the_body`]): then the longest that has not come
/// round is stopped so, where it is nearly as long ([`NEARLY`]), or one built that long where the
/// search tried none. What that one passes beside stops it only where the longest meets no face of the
/// body from in front either. A refusal that is an answer (a face set back behind another's surface)
/// stands.
fn up_to_body(body: &Body, at: &[Vec3], picked: &[(usize, usize)], (target, beside): (&Body, Beside), mode: ExtendMode) -> Result<(Body, StoppedBy)> {
    let inside = inside_points(body)?;
    let reach = reach_of(body, at, target)?;
    let first = first_length(body, body.record(), picked.iter().map(|(e, _)| *e), toward_body(target), reach);
    let mut missed = None;
    let mut shortened = false;
    // the longest shortened extension that missed part of the body, with its sides run on free
    // and the stop's refusal: where no length is cut whole, the faces it meets first may still
    // stop it. One with a moved side that ends on the surface (`longest_on`) is kept apart
    let mut longest: Option<Missing> = None;
    let mut longest_on: Option<Missing> = None;
    let attempt = |length: f64| -> Attempted<Option<((Body, StoppedBy), BTreeSet<usize>)>> {
        let (long, grown, free, _, _) = continued_open(body, at, picked, length, mode).inspect_err(|r| shortened |= too_long(r))?;
        let sides = sides_ending_on(body, &long, &grown)?;
        match crate::surface_trim::stop_extension(&long, &sides, body, &inside, target) {
            Ok(cut) => Ok(Some((alone(crate::record::after(cut, &long, &crate::record::counts(&[body]))), free))),
            // a shortened extension, or one short of the longest, that misses part of the body
            // may be too short: the search goes on, the longest such kept
            Err(e) if (shortened || length < reach) && never_meets(&e) => {
                missed.get_or_insert(e.clone());
                let kept = if sides.is_empty() { &mut longest } else { &mut longest_on };
                if kept.as_ref().is_none_or(|(l, ..)| length > *l) {
                    *kept = Some((length, long, grown, free, e));
                }
                Ok(None)
            }
            // the whole extension passes the body by in part: the faces it meets first stop it
            Err(e) if never_meets(&e) => Ok(met_first(body, &long, &grown, &inside, (target, beside), e).map(|cut| Some((cut, free)))?),
            Err(e) => Err(e.into()),
        }
    };
    let found = searched(first, reach, "body", attempt);
    match &found {
        Ok(Reach::Cut(_)) => {}
        Err(e) if halts(e) => {}
        // No length was stopped whole by the body as it is (missed in part, or a longer one
        // lengthening again failed): a body smaller than the extension (part of the longest
        // shortened one never meets it) is stopped by the faces it meets first, as where the
        // whole extension builds ([`past_the_body`]'s checks guard it). Where that refuses too,
        // the search's own answer is said.
        _ => {
            longest_on = longest_on.filter(|(on, ..)| longest.as_ref().is_none_or(|(l, ..)| on > l));
            let least = longest_on.as_ref().map_or(0.0, |(on, ..)| on * NEARLY);
            let mut longest = longest.filter(|(l, ..)| *l >= least);
            let mut beside = beside;
            if let Some((on, long, ..)) = &longest_on {
                match crate::surface_trim::faces_met_first(long, body, &inside, target) {
                    Ok(met) if met.is_empty() => {}
                    Err(e) if halts(&e) => return Err(e),
                    // It meets one, or can't be told not to.
                    _ => beside = Beside::Misses,
                }
                if longest.is_none() {
                    longest = short_of_a_turn(body, at, picked, on * NEARLY, mode)?;
                }
            }
            for (_, long, grown, free, e) in longest_on.into_iter().chain(longest) {
                match met_first(body, &long, &grown, &inside, (target, beside), e) {
                    Ok(cut) => {
                        // A side run on free is checked as it is kept, after the cut.
                        crosses_nothing_now(&cut.0, &free)?;
                        return Ok(cut);
                    }
                    Err(e) if halts(&e) => return Err(e),
                    // Come round to the surface, the far end is joined to it and kept with it.
                    Err(e) if e == runs_past_the_body() => {}
                    Err(KernelError::Invalid(_)) => break,
                    Err(_) => {}
                }
            }
        }
    }
    let (out, free) = match found? {
        Reach::Cut(cut) => cut,
        Reach::Missed => {
            return Err(missed.unwrap_or_else(missed_the_body));
        }
        Reach::Folded => {
            return Err(KernelError::Invalid(
                "the extension folds over itself or leaves its surface before it reaches the body it extends up to".into(),
            ));
        }
    };
    // A side run on free is checked as it is kept, after the cut.
    crosses_nothing_now(&out.0, &free)?;
    Ok(out)
}

/// An extension part of which never meets the body it extends up to: its length, the extension, the
/// faces that grew, its sides run on free ([`continued`]), and the stop's refusal.
type Missing = (f64, Body, GrownPast, BTreeSet<usize>, KernelError);

/// The extension of `body` by `length`, which is nearly a full turn, to be stopped instead of one that
/// has come round ([`up_to_body`]). `None` where it does not build, or has a moved side that ends on
/// the surface all the same ([`sides_ending_on`]).
fn short_of_a_turn(body: &Body, at: &[Vec3], picked: &[(usize, usize)], length: f64, mode: ExtendMode) -> Result<Option<Missing>> {
    let (long, grown, free, _, _) = match continued(body, at, picked, length, mode, false) {
        Ok(built) => built,
        Err(r) if r.halts() => return Err(r.into()),
        Err(_) => return Ok(None),
    };
    let on_surface = !sides_ending_on(body, &long, &grown)?.is_empty();
    Ok((!on_surface).then(|| (length, long, grown, free, missed_the_body())))
}

/// `long`, an extension of `body` (its faces `grown` continued) that passes `target` by in part
/// (`missed`, the stop's refusal), stopped by the surfaces of the target's faces it meets first
/// or passes beside ([`stopping_faces`], [`past_the_body`]), with those faces.
fn met_first(
    body: &Body,
    long: &Body,
    grown: &GrownPast,
    inside: &[Vec3],
    (target, beside): (&Body, Beside),
    missed: KernelError,
) -> Result<(Body, StoppedBy)> {
    let sides = sides_ending_on(body, long, grown)?;
    // (the pieces kept are those the points inside the faces lie in)
    let near: Vec<Vec3> = grown.keys().filter_map(|f| inside.get(*f).copied()).collect();
    let apart = extension_apart(body, long, grown, &near, &sides)?;
    let stops = stopping_faces(body, long, (inside, &apart), (target, beside), missed)?;
    let (cut, end) = past_the_body(body, long, grown, (inside, &apart), sides, target, &stops)?;
    Ok((cut, stops.at(end)))
}

/// The most faces of a target whose surfaces, extended, cut an extension past it.
const MAX_STOP_FACES: usize = 64;

/// The most free edges of a target an extension that passes beside it is compared with one by one
/// ([`faces_passed_beside`]).
const MAX_BORDER_EDGES: usize = 256;

/// Faces of a target body, each with points where an extension meets it (none for a face the
/// extension passes beside).
type MetFaces = Vec<(usize, Vec<Vec3>)>;

/// Faces a target body met first, or passed beside, split into those whose extended surface passes
/// the original surface by (`kept`) and those left out because their extended surface cuts the
/// original surface (`dropped`).
struct StoppingFaces {
    kept: MetFaces,
    dropped: MetFaces,
    /// Whether the extension meets no face of the target from in front, and these are the ones it
    /// passes beside ([`faces_passed_beside`]).
    beside: bool,
}

impl StoppingFaces {
    /// What stopped the extension that these faces' surfaces cut at `end`.
    fn at(self, end: FarEnd) -> StoppedBy {
        StoppedBy { faces: self.kept.into_iter().map(|(f, _)| f).collect(), ends: vec![end] }
    }
}

/// The faces of `target` whose surfaces, extended, stop `long`, an extension of `body` that passes
/// the target by in part, each with points along where they do: the faces it meets first
/// ([`crate::surface_trim::faces_met_first`]), or, where it meets none from in front, those it
/// passes beside ([`faces_passed_beside`]), where the
/// caller takes those ([`Beside`]). Splits out those whose surfaces, extended, pass the
/// surface itself by (`kept`) from those that cut or run into it (`dropped`). A face in `dropped`
/// (a side the extension runs nearly along, a face slanting back over the edge) is left out while
/// others stop the extension in front of it; where none is left, that is refused, and where the
/// kept faces leave the extension running through a dropped face, [`check_dropped_not_crossed`]
/// refuses it. `missed` (the stop's refusal) is told where there is no such face at all.
fn stopping_faces(
    body: &Body,
    long: &Body,
    (inside, apart): (&[Vec3], &FarPoints),
    (target, or_beside): (&Body, Beside),
    missed: KernelError,
) -> Result<StoppingFaces> {
    let first = crate::surface_trim::faces_met_first(long, body, inside, target)?;
    let beside = first.is_empty() && or_beside == Beside::Stops;
    let met = if beside { faces_passed_beside(long, inside, apart, target)? } else { first };
    if met.is_empty() {
        return Err(missed);
    }
    if met.len() > MAX_STOP_FACES {
        return Err(KernelError::Invalid(format!(
            "not supported yet: an extension that meets more than {MAX_STOP_FACES} faces of the body it extends up to first"
        )));
    }
    let all: Vec<usize> = (0..body.face_count()).collect();
    let mut kept = Vec::with_capacity(met.len());
    let mut dropped = Vec::new();
    for (face, points) in met {
        let tool = SplitTool::Face { body: target, face };
        match crate::splitface::split_counted_if_crossed(body, &all, &tool) {
            // It passes the surface by: no face of the surface is cut.
            Ok(None) => kept.push((face, points)),
            Ok(Some((_, _, made))) if made.iter().all(|m| *m == 0) => kept.push((face, points)),
            // It crosses the surface, or runs into it and ends there.
            Ok(Some(_)) | Err(KernelError::Invalid(_)) => {
                dropped.push((face, points));
            }
            Err(e) => return Err(e),
        }
    }
    if kept.is_empty()
        && let Some((face, _)) = dropped.first()
    {
        return Err(cuts_the_surface_itself(*face));
    }
    Ok(StoppingFaces { kept, dropped, beside })
}

/// The refusal of a face met first whose extended surface cuts the original surface itself.
fn cuts_the_surface_itself(face: usize) -> KernelError {
    KernelError::Invalid(format!(
        "the surface of face {face} of the body it extends up to, extended, cuts the surface itself: extend up to a face that passes it by instead"
    ))
}

/// The faces of the surface body `target` that `long`, an extension that meets none of its faces,
/// passes beside. A sheet runs on past its border as the faces there do, so at each place beside
/// it, it is the surface of the face nearest there, extended. Each face with a free edge cuts the
/// extension (keeping the pieces that hold `inside`) with its surface, extended as it stops the
/// extension (to part `apart`, [`extension_apart`]), and is passed
/// where a place along that cut has it nearest; of several as near (past a corner, all that meet
/// there are), each is. What the extension comes to is checked whole after it is cut by them all
/// ([`ends_on_the_nearest`]), so a face left out here is never left out without a word. A face that
/// no place found has nearest, while some places could not be found, is that failure: whether it is
/// passed can't be told. None for a target with no border (a solid, a closed surface, a mesh).
fn faces_passed_beside(long: &Body, inside: &[Vec3], apart: &FarPoints, target: &Body) -> Result<MetFaces> {
    if target.is_mesh() || !target.is_surface() {
        return Ok(Vec::new());
    }
    // Each border face, with its free edges.
    let mut border: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for e in boundary_edges(target) {
        if let Some([u]) = target.record().edges.get(e).map(|e| e.uses.as_slice()) {
            border.entry(u.face as usize).or_default().push(e);
        }
    }
    if border.len() > MAX_STOP_FACES || border.values().map(Vec::len).sum::<usize>() > MAX_BORDER_EDGES {
        return Err(KernelError::Invalid(format!(
            "not supported yet: an extension that passes beside a surface body with more than {MAX_STOP_FACES} faces or {MAX_BORDER_EDGES} edges along its border (extend up to one face instead)"
        )));
    }
    let tol = on_tolerance(target, long);
    let mut passed = Vec::new();
    for (face, edges) in border {
        let tool = SplitTool::Face { body: target, face };
        let cut = match crate::surface_trim::trim_keep_apart_if_crossed(long, &tool, TrimKeep::Regions(inside), Some(apart)) {
            Ok(Some(cut)) => cut,
            // Its surface misses the extension, or ends inside it: it stops nothing.
            Ok(None) | Err(KernelError::Invalid(_)) => continue,
            Err(e) => return Err(e),
        };
        let (mut along, mut unmeasured) = (Vec::new(), None);
        for (end, points) in cut_ends(&cut)? {
            let places = places_between(&cut, end, target, &edges, f64::INFINITY)?;
            along.extend(points);
            along.extend(places.at);
            unmeasured = unmeasured.or(places.missing);
        }
        if nearest_faces_of(target, &along, tol)?.iter().any(|n| n.contains(&face)) {
            passed.push((face, Vec::new()));
        } else if let Some(e) = unmeasured {
            return Err(e);
        }
    }
    Ok(passed)
}

/// For each of `points`, every face of `target` as near it as the nearest one, within `tol`: at a
/// joint or past a corner several are, and which one the kernel names first says nothing. None
/// for a point the kernel can't measure.
fn nearest_faces_of(target: &Body, points: &[Vec3], tol: f64) -> Result<Vec<Vec<usize>>> {
    let first = crate::surface_trim::exact_nearest_faces(target, points)?;
    points
        .iter()
        .zip(first)
        .map(|(p, face)| {
            let Some(face) = face else { return Ok(Vec::new()) };
            let Some(near) = crate::distance::point_closest(*p, target, crate::distance::Members::Faces(&[face]))? else { return Ok(Vec::new()) };
            Ok(target.faces_within(*p, near.distance + tol)?.into_iter().map(|(f, _)| f).collect())
        })
        .collect()
}

/// The edges of `cut`, a body trimmed once or by several trims in turn, that a trim made, by its
/// history over the body it was before the first: those that are no edge of that body. `None` where
/// `cut` has no history.
fn cut_edges(cut: &Body) -> Option<BTreeSet<usize>> {
    let made = |o: &EdgeOrigin| !matches!(o, EdgeOrigin::Edge { .. });
    Some(cut.history()?.edges.iter().enumerate().filter(|(_, e)| e.origins.iter().all(made)).map(|(i, _)| i).collect())
}

/// The refusal to tell the end of an extension by cuts that have no history.
fn untold_end() -> KernelError {
    failed("stop", "the cut extension has no history")
}

/// Each free edge of `cut` that its trim made ([`cut_edges`]), with [`GROW_SAMPLES`] points inside it.
fn cut_ends(cut: &Body) -> Result<Vec<(usize, Vec<Vec3>)>> {
    let made = cut_edges(cut).ok_or_else(untold_end)?;
    let form = cut.ops_body().ok_or_else(|| failed("stop", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let mut ends = Vec::new();
    for i in boundary_edges(cut).into_iter().filter(|i| made.contains(i)) {
        let along = ops.edge_points(order, i, GROW_SAMPLES).map_err(|err| failed("stop", err.to_string()))?;
        ends.push((i, along.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect()));
    }
    Ok(ends)
}

/// The places [`places_between`] finds along an edge.
struct Places {
    /// The places, in order along the edge.
    at: Vec<Vec3>,
    /// The first failure to measure a free edge against the edge, if any: a place by that one may
    /// be missing, while the others still split the edge. What decides where an extension stops
    /// takes no answer that such a place could change.
    missing: Option<KernelError>,
}

/// Places along edge `edge` of `out` by the free edges `border` of `target`, however close together
/// those are: the places nearest the ends and the middle of each and where the two come nearest,
/// every place where they meet (both ends of a stretch they share), the edge's own ends, and the
/// middle between each two neighbours of all these. So a slot or a narrow face that evenly spaced
/// points step over has a place inside it, also where one free edge crosses into it and out
/// again. Only the free edges that come within `reach` of the edge count (all of them, at
/// infinity): one that stays farther is left out by its box, or by that nearest place, before
/// anything else is asked of it.
fn places_between(out: &Body, edge: usize, target: &Body, border: &[usize], reach: f64) -> Result<Places> {
    let e = record_edge(out.record(), edge)?;
    let form = out.ops_body().ok_or_else(|| failed("stop", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let form = target.ops_body().ok_or_else(|| failed("stop", "the target has no solidcore form"))?;
    let (target_ops, target_order) = &*form;
    let r = target.record();
    let tol = on_tolerance(out, target);
    // `None` where no box is proved: such an edge is measured.
    let held = |e: &brep::Edge| {
        let mut b = solidcraft_geom::Aabb3::EMPTY;
        crate::body::edge_curve_bounds(e.parameters(), e.interval, &mut b).map(|()| b)
    };
    let hold = held(e);
    let mut at = Vec::new();
    let mut missing = None;
    for &b in border {
        let free = record_edge(r, b)?;
        // An imported edge may lie off its face by its own tolerance.
        let (reach, tol) = (reach + free.tolerance, tol + free.tolerance);
        if hold.zip(held(free)).is_some_and(|(x, y)| crate::body::shell_groups::boxes_separate(x, y, reach)) {
            continue;
        }
        let ends = free.vertices;
        let ends = ends.iter().filter_map(|v| r.vertices.get(*v as usize)).map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]));
        let closest = || {
            #[cfg(test)]
            if let Some(e) = tests::unmeasured_border() {
                return Err(e);
            }
            crate::distance::edges_closest(out, &[edge], target, crate::distance::Members::Edges(&[b]))
        };
        let nearest = match closest() {
            Ok(Some(c)) if c.distance > reach => continue,
            Ok(found) => found,
            Err(e) if halts(&e) => return Err(e),
            Err(e) => {
                missing.get_or_insert(e);
                None
            }
        };
        // The nearest place is one: an edge that crosses more than once is met at each.
        if nearest.is_none_or(|c| c.distance <= tol) {
            let met = crate::watch::under_stop(|| ops.edge_meets_curve(order, edge, &target_ops.edge_curve(target_order, b)?, tol));
            match met.map_err(|err| crate::body::ops_failure("stop", err)) {
                Ok(met) => at.extend(met.into_iter().map(|m| m.parameter)),
                Err(e) if halts(&e) => return Err(e),
                Err(e) => {
                    missing.get_or_insert(e);
                }
            }
        }
        let middle = target_ops.edge_points(target_order, b, 1).map_err(|err| failed("stop", err.to_string()))?;
        for p in ends.chain(middle.into_iter().map(|[x, y, z]| Vec3::new(x, y, z))).chain(nearest.map(|c| c.from)) {
            let near = ops.edge_closest_point(order, edge, [p.x, p.y, p.z]).map_err(|err| failed("stop", err.to_string()))?;
            at.extend(near.map(|c| c.parameter));
        }
    }
    let at = ops.edge_points_between(order, edge, &at).map_err(|err| failed("stop", err.to_string()))?;
    Ok(Places { at: at.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect(), missing })
}

/// The surfaces of faces of `target`, each extended as it cuts `near`, an extension, to part `apart`
/// ([`extension_apart`]), prepared once for many points.
struct Extended<'a> {
    target: &'a Body,
    near: &'a Body,
    apart: &'a FarPoints,
    faces: BTreeMap<usize, Option<ToolSide>>,
}

impl Extended<'_> {
    /// Whether `p` lies within `tol` of the surface of face `face`, extended. Never of a surface
    /// that can't be a tool.
    fn holds(&mut self, face: usize, p: Vec3, tol: f64) -> Result<bool> {
        let side = match self.faces.entry(face) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => new.insert(match ToolSide::of_apart(&SplitTool::Face { body: self.target, face }, self.near, self.apart) {
                Ok(side) => Some(side),
                Err(KernelError::Invalid(_)) => None,
                Err(e) => return Err(e),
            }),
        };
        Ok(side.as_ref().is_some_and(|s| s.holds(p, tol)))
    }
}

impl FarEnd {
    /// The free edges of the end, each with its ends and [`GROW_SAMPLES`] points inside it, in order,
    /// those on `body`, the surface extended, left out (an end can start at a corner of it), and an
    /// edge with none left. A side of the extension is none of them wherever it lies, also what is
    /// left of one between two cuts, with neither end on `body`.
    fn points(&self, body: &Body, tol: f64) -> Result<Vec<(usize, Vec<Vec3>)>> {
        let made = self.edges.as_ref().ok_or_else(untold_end)?;
        let form = self.on.ops_body().ok_or_else(|| failed("stop", "the extension has no solidcore form"))?;
        let (ops, order) = &*form;
        let r = self.on.record();
        let mut ends = Vec::new();
        for i in boundary_edges(&self.on).into_iter().filter(|i| made.contains(i)) {
            let Some([Some(a), Some(b)]) =
                r.edges.get(i).map(|e| e.vertices.map(|v| r.vertices.get(v as usize).map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]))))
            else {
                continue;
            };
            let inside = ops.edge_points(order, i, GROW_SAMPLES).map_err(|err| failed("stop", err.to_string()))?;
            let along = std::iter::once(a).chain(inside.into_iter().map(|[x, y, z]| Vec3::new(x, y, z))).chain([b]);
            let off: Vec<Vec3> = along.filter(|p| body.face_at(*p, tol).is_none()).collect();
            if !off.is_empty() {
                ends.push((i, off));
            }
        }
        Ok(ends)
    }
}

/// Whether each of `points` lies within `tol` of a face of `b`, in one pass of the kernel.
fn on_a_face(b: &Body, points: &[Vec3], tol: f64) -> Result<Vec<bool>> {
    match b.faces_and_dists_at(points, tol) {
        Ok(near) => Ok(near.iter().map(Option::is_some).collect()),
        Err(e) if halts(&e) => Err(e),
        // A point the kernel can't measure fails the pass for all: each is asked alone.
        Err(_) => Ok(points.iter().map(|p| b.face_at(*p, tol).is_some()).collect()),
    }
}

/// Where an extension ends past the body it extends up to ([`ExtendNote::EndsPastBody`]).
struct Past {
    at: Vec3,
    farthest: f64,
    edges: usize,
}

/// Where `out`, `body` extended up to `target` and cut by the surfaces, extended, of its faces,
/// ends past the target: the edges of its far end `end` ([`FarEnd::points`]) with a point off the
/// target. Each is asked at its evenly spaced points and at the places by those of the target's
/// free edges it crosses or touches ([`places_between`]), where a slot narrower than the spacing
/// shows: between two such places the edge is on the target all along, or off it. `past` names the
/// middle one of the first such edge's evenly spaced points off the target, or, where those all lie
/// on it, the place farthest from it, and says how far from it the farthest of those points and
/// places lies: the end runs at least that far, and may run farther between them. It stays `None` where the extension ends on the target all along. An edge that can't be measured
/// whole is the failure, told once the others are looked at; what was seen is in `past`.
fn ends_past(body: &Body, out: &Body, end: &FarEnd, target: &Body, past: &mut Option<Past>) -> Result<()> {
    if target.is_mesh() {
        return Ok(());
    }
    let tol = on_tolerance(out, target);
    let whole: Vec<usize> = (0..target.face_count()).collect();
    let border = boundary_edges(target);
    // The points off the target, each with its distance from it.
    let off = |points: Vec<Vec3>| -> Result<Vec<(Vec3, f64)>> {
        let on = on_a_face(target, &points, tol)?;
        let off: Vec<Vec3> = points.into_iter().zip(on).filter(|(_, on)| !on).map(|(p, _)| p).collect();
        if off.is_empty() {
            return Ok(Vec::new());
        }
        let at: Vec<[f64; 3]> = off.iter().map(|p| [p.x, p.y, p.z]).collect();
        let near = target.closest_to_points(&whole, &at)?;
        off.into_iter()
            .zip(near)
            .map(|(p, c)| c.map(|c| (p, c.distance)).ok_or_else(|| failed("stop", format!("the kernel found no point of the body nearest {p}"))))
            .collect()
    };
    let mut unread = None;
    for (edge, points) in end.points(body, tol)? {
        let evenly = off(points);
        let places = places_between(&end.on, edge, target, &border, 2.0 * tol);
        let (places, missing) = match places {
            Ok(Places { at, missing }) => (Ok(at), missing),
            Err(e) => (Err(e), None),
        };
        let between = places.and_then(|at| {
            let on = on_a_face(body, &at, tol)?;
            off(at.into_iter().zip(on).filter(|(_, on)| !on).map(|(p, _)| p).collect())
        });
        let mut read = |got: Result<Vec<(Vec3, f64)>>| {
            got.unwrap_or_else(|e| {
                unread.get_or_insert(e);
                Vec::new()
            })
        };
        let (evenly, between) = (read(evenly), read(between));
        if let Some(e) = missing {
            unread.get_or_insert(e);
        }
        let middle = evenly.get(evenly.len() / 2).or_else(|| between.iter().max_by(|a, b| a.1.total_cmp(&b.1)));
        if let Some(&(middle, _)) = middle {
            let seen = past.get_or_insert(Past { at: middle, farthest: 0.0, edges: 0 });
            seen.farthest = evenly.iter().chain(&between).fold(seen.farthest, |far, (_, d)| far.max(*d));
            seen.edges += 1;
        }
        if stopped() {
            return Err(unread.unwrap_or_else(|| KernelError::Stopped("stop: the end was not looked at whole".into())));
        }
    }
    unread.map_or(Ok(()), Err)
}

/// [`ends_past`] over each of the `ends` of `out`, `past` told of them all: the first that can't be
/// measured whole is the failure, told once the others are looked at, unless the look is stopped.
fn all_end_past(body: &Body, out: &Body, ends: &[FarEnd], target: &Body, past: &mut Option<Past>) -> Result<()> {
    let mut unread = None;
    for end in ends {
        if let Err(e) = ends_past(body, out, end, target, past) {
            unread.get_or_insert(e);
            if stopped() {
                break;
            }
        }
    }
    unread.map_or(Ok(()), Err)
}

/// The refusal of an extension that runs on past the body it extends up to, and past the
/// surfaces of the faces it meets first, extended.
fn runs_past_the_body() -> KernelError {
    KernelError::Invalid(
        "part of the extension runs on past the body it would extend up to, and no surface of the faces it meets first, extended, stops it there"
            .into(),
    )
}

/// The refusal of an extension that the surfaces of the faces it meets first, extended, would
/// stop elsewhere than on those faces where it meets them ([`ends_on`]).
fn stops_off_the_body() -> KernelError {
    KernelError::Invalid(
        "the surfaces of the faces of the body the extension meets first, extended, don't stop it on those faces: one stops it short of another, or a curved face's surface cuts it where there is no body (extend up to one face instead)"
            .into(),
    )
}

/// The refusal of an extension that passes a surface body beside its border, where the surfaces of
/// the faces there, extended, would not stop each part of it on the face nearest that part
/// ([`ends_on_the_nearest`]).
fn stops_off_the_nearest() -> KernelError {
    KernelError::Invalid(
        "the extension passes beside the body, and the surfaces of the faces along the body's border, extended, don't stop each part of it on the face nearest there: one stops it short of another, or a face between two others is passed over (extend up to one face instead)"
            .into(),
    )
}

/// Whether the extension `long` of `body` that passes `target` beside its border, cut at `end` by
/// the surfaces, extended, of the target's faces, ends on `target` continued: every place along that
/// end, those [`FarEnd::points`] gives and those between the target's free edges
/// ([`places_between`]), lies within `tol` of the surface, extended, of a face nearest there
/// ([`nearest_faces_of`]). So a face whose surface could not cut the extension, cut the surface
/// itself or was passed over is either not the nearest anywhere, or the extension is refused. Where
/// every place found does, but some could not be found, that failure: the end isn't proved.
fn ends_on_the_nearest(body: &Body, (long, apart): (&Body, &FarPoints), end: &FarEnd, target: &Body, tol: f64) -> Result<bool> {
    let border = boundary_edges(target);
    let mut on = Extended { target, near: long, apart, faces: BTreeMap::new() };
    let ends = end.points(body, tol)?;
    let mut unmeasured = None;
    for (edge, points) in &ends {
        let places = places_between(&end.on, *edge, target, &border, f64::INFINITY)?;
        unmeasured = unmeasured.or(places.missing);
        let mut points = points.clone();
        points.extend(places.at);
        for (p, nearest) in points.iter().zip(nearest_faces_of(target, &points, tol)?) {
            let mut lies = false;
            for face in nearest {
                lies = lies || on.holds(face, *p, tol)?;
            }
            if !lies {
                return Ok(false);
            }
        }
    }
    unmeasured.map_or(Ok(!ends.is_empty()), Err)
}

/// How near a point must be to an edge to lie on it: ten times the larger tolerance of `a` and
/// `b`, and at least a ten-millionth of `a`'s size.
pub(crate) fn on_tolerance(a: &Body, b: &Body) -> f64 {
    (10.0 * a.tolerance().max(b.tolerance())).max(1e-7 * a.size())
}

/// Open boundary edge indices of `cut`.
fn boundary_edges(cut: &Body) -> Vec<usize> {
    cut.record().edges.iter().enumerate().filter(|(_, e)| e.uses.len() == 1).map(|(i, _)| i).collect()
}

/// Whether `p` lies on one of `edges` of `ops` (in `order`) within `tol`.
fn point_on_edges(ops: &solidcore_ops::body::Body, order: &solidcore_ops::order::Order, edges: &[usize], p: Vec3, tol: f64) -> Result<bool> {
    for &i in edges {
        let near = ops.edge_closest_point(order, i, [p.x, p.y, p.z]).map_err(|e| failed("stop", e.to_string()))?;
        if near.is_some_and(|c| c.distance <= tol) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether every one of `points` lies on a boundary edge of `cut` within `tol` (the kernel's
/// closest point of each edge): where the extension meets the faces it was cut by, it ends there,
/// neither short of them (a face set back behind another's extended surface) nor past them (a
/// curved face's surface, extended, cutting where there is no body).
fn ends_on(cut: &Body, points: &[Vec3], tol: f64) -> Result<bool> {
    let form = cut.ops_body().ok_or_else(|| failed("stop", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let edges = boundary_edges(cut);
    for p in points {
        if !point_on_edges(ops, order, &edges, *p, tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Refuses `cut` when it runs through a face met first (`dropped`) that [`stopping_faces`] left
/// out because its extended surface cuts the original surface (#41766): if any point where the
/// extension met that face still lies strictly inside `cut` (on a face of `cut`, off its boundary
/// edges within `tol`), the kept faces stopped the extension behind that face rather than in
/// front of it.
fn check_dropped_not_crossed(cut: &Body, dropped: &[(usize, Vec<Vec3>)], tol: f64) -> Result<()> {
    if dropped.is_empty() {
        return Ok(());
    }
    let form = cut.ops_body().ok_or_else(|| failed("stop", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let edges = boundary_edges(cut);
    for (face, points) in dropped {
        for p in points {
            if cut.face_at(*p, tol).is_some() && !point_on_edges(ops, order, &edges, *p, tol)? {
                return Err(cuts_the_surface_itself(*face));
            }
        }
    }
    Ok(())
}

/// `long`, the faces `grown` of `body` extended past the whole of `target`, cut by the surfaces of
/// the target's faces that stop it (`stops`: those it meets first, or passes beside, whose surfaces
/// pass the surface by, [`stopping_faces`]), each extended as up to one face ([`SplitTool::Face`]),
/// to part the corners it gained from the surface (`apart`, [`extension_apart`]),
/// keeping the pieces the surface's own faces lie in (`inside`): so the extension stops where it
/// first meets one of them, all along its edges. Its history is over `[body]`. With the end the cuts
/// made, told by their history over `long` ([`cut_edges`]). `sides` are the moved sides of `long` that
/// end on the side beside them ([`sides_ending_on`]): what is left of them is followed cut by cut. Refused where part of the extension
/// still runs on past them all ([`keeps_far_edge`], and for a moved side that ends on the side beside
/// it, [`sides_ending_on`]), or where the cut does not end where it should ([`ends_where_it_should`]).
fn past_the_body(
    body: &Body,
    long: &Body,
    grown: &GrownPast,
    (inside, apart): (&[Vec3], &FarPoints),
    mut sides: BTreeSet<usize>,
    target: &Body,
    stops: &StoppingFaces,
) -> Result<(Body, FarEnd)> {
    let counts = crate::record::counts(&[long]);
    let mut cut = crate::boolean_record::operand(long, 0, &counts);
    for (face, _) in &stops.kept {
        let tool = SplitTool::Face { body: target, face: *face };
        cut = match crate::surface_trim::trim_keep_apart_if_crossed(&cut, &tool, TrimKeep::Regions(inside), Some(apart)) {
            Ok(Some(next)) => {
                sides = edges_from(&next, &sides)?;
                crate::record::after(next, &cut, &counts)
            }
            // Already cut short of this face's surface by another's.
            Ok(None) => cut,
            Err(KernelError::Invalid(_)) => return Err(runs_past_the_body()),
            Err(e) => return Err(e),
        };
    }
    if !sides.is_empty() || keeps_far_edge(body, long, Some(grown), &cut, far_tolerance(body.size(), long.size()))? {
        return Err(runs_past_the_body());
    }
    let end = FarEnd { edges: cut_edges(&cut), on: cut.clone() };
    ends_where_it_should(body, (long, apart), (&cut, &end), target, stops)?;
    Ok((crate::record::after(cut, long, &crate::record::counts(&[body])), end))
}

/// Refuses `cut`, `long` cut at `end` by the surfaces, extended, of `target`'s faces that stop it
/// (`stops`), where it does not end on them where the extension meets them ([`ends_on`]: a face set back behind
/// another's surface, or a curved face's surface cutting where there is no body) or, where it passes
/// them beside, on those nearest there ([`ends_on_the_nearest`]); where it runs through a face left
/// out by [`stopping_faces`] ([`check_dropped_not_crossed`]); and where it runs through the target
/// anywhere else ([`crate::surface_trim::crosses_body_interior`]).
fn ends_where_it_should(
    body: &Body,
    (long, apart): (&Body, &FarPoints),
    (cut, end): (&Body, &FarEnd),
    target: &Body,
    stops: &StoppingFaces,
) -> Result<()> {
    let StoppingFaces { kept, dropped, beside } = stops;
    let tol = on_tolerance(cut, target);
    if *beside {
        if !ends_on_the_nearest(body, (long, apart), end, target, tol)? {
            return Err(stops_off_the_nearest());
        }
    } else {
        let points: Vec<Vec3> = kept.iter().flat_map(|(_, p)| p.iter().copied()).collect();
        if !ends_on(cut, &points, tol)? {
            return Err(stops_off_the_body());
        }
    }
    check_dropped_not_crossed(cut, dropped, tol)?;
    if crate::surface_trim::crosses_body_interior(cut, target)? {
        return Err(runs_through_the_body());
    }
    Ok(())
}

/// The refusal of an extension stopped on extended target surfaces that still passes through
/// another part of the target body (#41766).
fn runs_through_the_body() -> KernelError {
    KernelError::Invalid("part of the extension runs through the body it would extend up to: extend up to one face instead".into())
}

/// Most rounds in which [`grown_target`] grows the target's face.
const GROW_ROUNDS: usize = 8;

/// Points along each edge of the extension's far end that [`grown_target`] brings onto the
/// target.
const GROW_SAMPLES: usize = 7;

/// `target` (a surface body of one face) with its face grown so that the far end of `out`
/// (`body` extended up to its surface, extended) lies on it: each round, every point of that far
/// end off the target ([`far_end_points`]) picks the boundary edge nearest it
/// ([`nearest_boundary_edge`]), and each edge picked moves out by the farthest such distance,
/// the face's surface continued naturally ([`extend_surface`], its neighbours lengthened). On a
/// plane whose edge the point lies square across from, one round reaches it exactly; on a curved
/// surface the distance across it is longer than the straight one, and the next round grows on;
/// a point nearest a corner moves an edge through it by the distance to the corner, so the face
/// may grow past what it needs there. Once every point lies on it, the grown target is checked
/// whole: `body` extended (at `at`, as `opts` says) up to it as it is must stop on its faces
/// ([`extend_meeting`] extends none), so a far end that crosses a gap or notch in it between the
/// points is refused, not left off it (as is one whose points all lie on the target as it was:
/// `faces` says the extension did not stop on it). The history is over `[target]`, the face the
/// face it was. A solid target, one of several faces, a face that can't be extended there, a far
/// end not reached in [`GROW_ROUNDS`] rounds and one that crosses a gap are refused.
fn grown_target(target: &Body, faces: &[usize], out: &Body, body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    if !target.is_surface() {
        return Err(KernelError::Invalid(
            "not supported yet: growing a face of a solid body to meet the extension (only a surface body's faces grow; leave the body as it is to stop on its face's surface, extended)"
                .into(),
        ));
    }
    if target.face_count() != 1 || faces.len() != 1 || faces.first() != Some(&0) {
        return Err(KernelError::Invalid(
            "not supported yet: growing a surface body of more than one face to meet the extension (leave it as it is to stop on its faces' surfaces, extended)"
                .into(),
        ));
    }
    let tol = on_tolerance(out, target);
    let ends = far_end_points(out, body, tol)?;
    let counts = crate::record::counts(&[target]);
    let cant = |why: String| KernelError::Invalid(format!("the face of the body the surface extends up to can't be grown to meet it: {why}"));
    // The target grown so far, its history over `[target]`.
    let mut grown: Option<Body> = None;
    for _ in 0..GROW_ROUNDS {
        let cur = grown.as_ref().unwrap_or(target);
        // Each edge to move, and how far.
        let mut past: BTreeMap<usize, f64> = BTreeMap::new();
        for p in &ends {
            if cur.face_at(*p, tol).is_some() {
                continue;
            }
            let Some((e, d)) = nearest_boundary_edge(cur, *p)? else {
                return Err(cant("it has no open edge to grow past".into()));
            };
            if d <= tol {
                continue;
            }
            let slot = past.entry(e).or_insert(d);
            if d > *slot {
                *slot = d;
            }
        }
        if past.is_empty() {
            let gap = || cant("part of the extension's far end crosses a gap or notch in it".into());
            let Some(g) = grown else { return Err(gap()) };
            let met = ExtendOptions { limit: ExtendLimit::UpToBody(&g), ..*opts };
            let (_, extended) = extend_meeting(body, at, &met, Beside::Stops, None, &mut Vec::new()).map_err(|e| cant(e.to_string()))?;
            if !extended.faces.is_empty() {
                return Err(gap());
            }
            return Ok(g);
        }
        // The edges' middles before any moves: a lengthened neighbour still passes through its
        // old middle.
        let picks = past.iter().map(|(e, d)| Ok((edge_middle(cur.record(), *e)?, *d))).collect::<Result<Vec<_>>>()?;
        for (at, d) in picks {
            let opts = ExtendOptions {
                mode: ExtendMode::Natural,
                limit: ExtendLimit::Distance(d),
                neighbours: true,
                angle: 0.0,
                face: None,
                corners: RuledCorners::Mitre,
                direction: None,
            };
            let next = extend_surface(grown.as_ref().unwrap_or(target), &[at], &opts).map_err(|e| cant(e.to_string()))?;
            grown = Some(match grown {
                Some(prev) => crate::record::after(next, &prev, &counts),
                None => next,
            });
        }
    }
    Err(cant("the extension's far end lies too far beyond it".into()))
}

/// The points of the far end of `out` (an extension of `body`): its vertices that are off `body`
/// (within `tol`), and [`GROW_SAMPLES`] points along each of its edges both of whose ends are
/// (the kernel's points along the edge).
fn far_end_points(out: &Body, body: &Body, tol: f64) -> Result<Vec<Vec3>> {
    let r = out.record();
    let form = out.ops_body().ok_or_else(|| failed("grow", "the extension has no solidcore form"))?;
    let (ops, order) = &*form;
    let off = |v: u32| -> Option<Vec3> {
        let [x, y, z] = r.vertices.get(v as usize)?.point;
        let p = Vec3::new(x, y, z);
        body.face_at(p, tol).is_none().then_some(p)
    };
    let mut points: Vec<Vec3> = (0..r.vertices.len()).filter_map(|v| u32::try_from(v).ok().and_then(off)).collect();
    for (i, e) in r.edges.iter().enumerate() {
        let [a, b] = e.vertices;
        if off(a).is_some() && off(b).is_some() {
            let along = ops.edge_points(order, i, GROW_SAMPLES).map_err(|err| failed("grow", err.to_string()))?;
            points.extend(along.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)));
        }
    }
    Ok(points)
}

/// The boundary edge of `b` nearest `p`, and how far (the kernel's closest point of each edge),
/// the nearest first: of edges as near (within a billionth), one whose nearest point lies inside
/// it, square across from `p`, before one whose nearest point is an end (within a billionth of
/// its interval). Moved out that far along its surface, an edge square across from `p` reaches
/// it; one through the corner nearest `p` brings `p` at least onto its side.
pub(crate) fn nearest_boundary_edge(b: &Body, p: Vec3) -> Result<Option<(usize, f64)>> {
    let form = b.ops_body().ok_or_else(|| failed("grow", "the body has no solidcore form"))?;
    let (ops, order) = &*form;
    let mut best: Option<(usize, f64, bool)> = None;
    for (i, e) in b.record().edges.iter().enumerate() {
        if e.uses.len() != 1 {
            continue;
        }
        let Some(c) = ops.edge_closest_point(order, i, [p.x, p.y, p.z]).map_err(|err| failed("grow", err.to_string()))? else { continue };
        let [t0, t1] = e.interval;
        let margin = 1e-9 * (t1 - t0).abs();
        let square = c.parameter > t0.min(t1) + margin && c.parameter < t0.max(t1) - margin;
        let better = match best {
            None => true,
            Some((_, d, was)) if (c.distance - d).abs() <= 1e-9 * d.max(c.distance) => square && !was,
            Some((_, d, _)) => c.distance < d,
        };
        if better {
            best = Some((i, c.distance, square));
        }
    }
    Ok(best.map(|(i, d, _)| (i, d)))
}

/// The faces of the picked edges (`faces`, each once) back on their surfaces' bounds, their
/// holes kept. A one-face sheet is untrimmed in place ([`untrimmed_in_place`]). On a sheet of
/// several faces ([`sewn_back_to_bounds`]) each picked face is untrimmed alone and the faces are
/// sewn back where they shared edges, so that a trim undone across a seam leaves the seam
/// joined. Where that can't be sewn for one face alone, the face is untrimmed in place as
/// before, so what built before still builds, and `notes` says when and why that left it apart
/// from the faces beside it ([`ExtendNote::BoundsLeftApart`]). Several are refused with the reason
/// ([`not_sewn_back`]), a failure of the kernel sewing them among them. Work stopped is passed on.
/// A face already on its bounds is refused.
fn back_to_bounds(body: &Body, faces: &[usize], notes: &mut Vec<ExtendNote>) -> Result<Body> {
    if body.face_count() == 1 {
        let [face] = faces else { return Err(KernelError::Invalid("pick edges of the sheet's one face".into())) };
        return untrimmed_in_place(body, *face);
    }
    let mut alone = untrimmed_alone(body, faces);
    if faces.len() > 1 {
        // One of several that can't go back is refused in its own words: it is not the sewing.
        alone = Ok(alone?);
    }
    let why = match alone.and_then(|alone| sewn_back_to_bounds(body, faces, &alone)) {
        Ok(Ok(out)) => return Ok(out),
        Ok(Err(why)) => why,
        Err(e) if falls_back(&e) => BoundsApart::NotSewn { why: e.failed_words().unwrap_or_else(|| e.to_string()) },
        Err(e) => return Err(e),
    };
    let [face] = faces else { return Err(not_sewn_back(why)) };
    let out = untrimmed_in_place(body, *face)?;
    // A face that shared no edge and no corner has none to lose, and is not said to be left apart.
    // One held by a corner alone comes off as a shell of its own.
    if joining_edges(out.record()) < joining_edges(body.record()) || out.shell_count() > body.shell_count() {
        notes.push(ExtendNote::BoundsLeftApart { why });
    }
    Ok(out)
}

/// The refusal of several faces that can't be sewn back on their bounds, for the reason `why`.
fn not_sewn_back(why: BoundsApart) -> KernelError {
    const ALONE: &str = "(a face picked alone goes back, left apart from the others)";
    KernelError::Invalid(match why {
        BoundsApart::Parted => {
            format!("the faces' bounds don't meet again along the edges they shared: back on their bounds the faces would part {ALONE}")
        }
        BoundsApart::LiesAlong => {
            format!("back on their bounds a face would lie along an edge of another face that it was not sewn to there {ALONE}")
        }
        BoundsApart::HeldByACorner => {
            format!("a face of the sheet is held to the others by a corner alone, and sewing the faces back would let it go {ALONE}")
        }
        BoundsApart::NotSewn { why } => format!("the faces could not be sewn back on their bounds: {why}"),
    })
}

/// Whether a single face that could not be sewn back to its bounds ([`back_to_bounds`]) is
/// untrimmed in place instead: for every failure but work stopped (cancelled, or its allowance
/// spent, whether the thread's stop says so or the kernel only reports it), a kernel failure
/// inside included, since the in-place untrim built before.
fn falls_back(e: &KernelError) -> bool {
    !(stopped() || matches!(e, KernelError::Stopped(_)))
}

/// Face `face` of `body` untrimmed in place (SMLib's own untrim of it in the whole body: a face of
/// a sheet of several is left apart from the faces it shared edges with); one already on its
/// bounds is refused.
fn untrimmed_in_place(body: &Body, face: usize) -> Result<Body> {
    let before = crate::measure(body)?.area;
    let back = crate::untrim(body, face, crate::UntrimHoles::At(&[]), true, true)?;
    let after = crate::measure(&back)?.area;
    if (after - before).abs() <= 1e-9 * before.abs().max(1e-12) {
        return Err(already_on_bounds());
    }
    Ok(back)
}

/// The refusal of a picked edge whose face is already its surface's whole box.
fn already_on_bounds() -> KernelError {
    KernelError::Invalid("the edge already lies on its surface's bounds".into())
}

/// The faces `faces` of `body` each taken out of it and untrimmed alone on its surface's box
/// ([`untrimmed_in_place`]).
fn untrimmed_alone(body: &Body, faces: &[usize]) -> Result<BTreeMap<usize, Body>> {
    let mut alone = BTreeMap::new();
    for &f in faces {
        alone.insert(f, untrimmed_in_place(&crate::surfaces::taken(body, body.record(), &[(f, false)])?, 0)?);
    }
    Ok(alone)
}

/// The faces `faces` of `body` (a sheet of several) on their surfaces' bounds, each as it is in
/// `alone` ([`untrimmed_alone`]), and every group of faces that shared edges sewn back together,
/// each face the face it was: picked ones bounded differently,
/// the others kept. The sewing splits an edge where another piece's vertex lies inside it
/// ([`crate::surfaces::sewn_split`]), so a face untrimmed past the end of the edge it shared
/// with a face left trimmed is sewn to it along that edge and runs on free past its end; beside a
/// face that already reaches as far it is sewn to it all along, and the seam is made one edge
/// again ([`whole_seams`]). Faces that shared no edge are not sewn. Where the faces are not sewn
/// as they were ([`not_as_before`]), or a face is held to the others by a corner the sewing would
/// not keep ([`held_by_a_corner`]), why: nothing is left apart here ([`back_to_bounds`] does that,
/// for one face alone).
fn sewn_back_to_bounds(body: &Body, faces: &[usize], alone: &BTreeMap<usize, Body>) -> Result<std::result::Result<Body, BoundsApart>> {
    let r = body.record();
    // Each picked face apart, and the faces kept where edges of theirs still join them.
    let parts = connected_without(r, faces);
    // Where a seam of the body itself is split already, it stays so.
    let split_before: Vec<[f64; 3]> = split_seams(r, Some, faces).into_iter().filter_map(|v| r.vertices.get(v)).map(|v| v.point).collect();
    let mut joined = Vec::new();
    for group in connected_faces(r) {
        let mut pieces: Vec<Piece> =
            group.iter().filter_map(|f| alone.get(f).map(|b| (b.record().clone(), vec![record::from_face(0, *f, Change::Modified)]))).collect();
        // Parts that meet only at a corner between them are pieces of their own: the kernel takes
        // no record of two sheets on one vertex, and the sewing puts them back on it.
        for part in parts.iter().filter(|p| p.iter().all(|f| group.contains(f) && !alone.contains_key(f))) {
            pieces.push(kept_piece(r, &part.iter().map(|f| (*f, false)).collect::<Vec<_>>())?);
        }
        if pieces.len() > 1 {
            joined.push(whole_seams(crate::surfaces::sewn_split(pieces, &[], 0.0)?.0, faces, &split_before, on_tolerance(body, body))?);
        } else {
            joined.extend(pieces);
        }
    }
    let out = crate::surfaces::sheet_of(joined, false, &[body])?;
    if out.face_count() != body.face_count() {
        return Err(failed("bounds", "a face was lost sewing the faces back"));
    }
    Ok(match not_as_before(body, &out, alone)? {
        Some(why) => Err(why),
        // Said last: a face that would part all the same is told that.
        None if held_by_a_corner(r, &parts) => Err(BoundsApart::HeldByACorner),
        None => Ok(out),
    })
}

/// Whether faces of `r` are held to each other at a vertex by the vertex alone, so that sewing
/// `parts` (its faces in pieces, [`connected_without`]) back along edges would let one go: the
/// faces round a vertex stay on one vertex only where the edges that end there and the pieces
/// connect them all. Such are the third sheet on a line two others are
/// sewn along, held by the line's two ends, and sheets stitched at a point.
fn held_by_a_corner(r: &brep::Brep, parts: &[Vec<usize>]) -> bool {
    let parts: Vec<BTreeSet<usize>> = parts.iter().map(|faces| faces.iter().copied().collect()).collect();
    // The faces of each edge that ends at a vertex, and each face with a loop that is the vertex.
    let mut at: BTreeMap<u32, Vec<BTreeSet<usize>>> = BTreeMap::new();
    for e in &r.edges {
        for v in e.vertices {
            at.entry(v).or_default().push(e.uses.iter().map(|u| u.face as usize).collect());
        }
    }
    for (f, face) in r.faces.iter().enumerate() {
        for l in &face.loops {
            if let brep::Loop::Vertex { vertex } = l {
                at.entry(*vertex).or_default().push(BTreeSet::from([f]));
            }
        }
    }
    at.values().any(|joined| {
        let round: BTreeSet<usize> = joined.iter().flatten().copied().collect();
        let mut reached: BTreeSet<usize> = round.first().copied().into_iter().collect();
        loop {
            let before = reached.len();
            for set in joined.iter().chain(&parts) {
                if !set.is_disjoint(&reached) {
                    reached.extend(set.intersection(&round));
                }
            }
            if reached.len() == before {
                return reached.len() < round.len();
            }
        }
    })
}

/// `piece`, faces sewn back on their bounds, with each seam of a face of `faces` made one edge
/// where it is split at a vertex only that seam's two edges end at ([`joined_at`]): the corner a
/// trimmed face had on the side of the face beside it, once both reach past it. A split the seam
/// had before (within `tol` of a point of `split_before`) stays. The sheet is then the same
/// whichever order its faces went back in, and the seam keeps the one name it has. A seam the
/// kernel does not join there (its two edges are not one curve, or joining them would grow a
/// tolerance) stays split: it is sewn all the same.
fn whole_seams(piece: Piece, faces: &[usize], split_before: &[[f64; 3]], tol: f64) -> Result<Piece> {
    let (r, histories) = &piece;
    let mut at = split_seams(r, |f| histories.get(f).and_then(own_face), faces);
    if !at.is_empty() && !split_before.is_empty() {
        let sheet = Body::from_record(r.clone())?;
        let mut new = Vec::new();
        for v in at {
            let mut was_split = false;
            for p in split_before {
                was_split = was_split || vertex_near(&sheet, v, *p, tol)?;
            }
            if !was_split {
                new.push(v);
            }
        }
        at = new;
    }
    if at.is_empty() {
        return Ok(piece);
    }
    let joined = |vertices: &[usize]| -> Result<Option<Piece>> {
        match joined_at(&piece.0, vertices) {
            Ok(Ok((r, edit))) => Ok(Some((r, joined_faces(&edit, &piece.1)?))),
            Ok(Err(())) => Ok(None),
            Err(e) if falls_back(&e) => {
                log::debug!("Surface Extend: a seam sewn back stays split: {e}");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    };
    if let Some(whole) = joined(&at)? {
        return Ok(whole);
    }
    if at.len() > 1 {
        // Those joined alone, together (of the first few: each try is a round trip).
        let mut some = Vec::new();
        for &v in at.iter().take(NAMED_CREASES) {
            if joined(&[v])?.is_some() {
                some.push(v);
            }
        }
        if !some.is_empty()
            && let Some(whole) = joined(&some)?
        {
            return Ok(whole);
        }
    }
    Ok(piece)
}

/// The vertices of `r` where two edges end and no other, both edges of one seam between a face of
/// `faces` and one other face, the faces named by `name`.
fn split_seams(r: &brep::Brep, name: impl Fn(usize) -> Option<usize>, faces: &[usize]) -> Vec<usize> {
    let mut seam_of = BTreeMap::new();
    for (pair, edges) in named_seams(r, name) {
        if faces.contains(&pair.0) || faces.contains(&pair.1) {
            seam_of.extend(edges.into_iter().filter(|e| r.edges.get(*e).is_some_and(|e| e.uses.len() == 2)).map(|e| (e, pair)));
        }
    }
    let mut ending: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, e) in r.edges.iter().enumerate() {
        for v in e.vertices {
            ending.entry(v).or_default().push(i);
        }
    }
    ending
        .into_iter()
        .filter(|(_, edges)| match edges.as_slice() {
            [a, b] => a != b && seam_of.get(a).is_some_and(|seam| seam_of.get(b) == Some(seam)),
            _ => false,
        })
        .map(|(v, _)| v as usize)
        .collect()
}

/// Why `out` (the faces of `body` sewn back, those of `alone` on their surfaces' bounds, each as
/// it was untrimmed alone) is not sewn as `body` was, or `None` where it is:
/// - along the whole of each edge two faces shared they are sewn again; else their bounds part
///   there, or a third face came to lie on part of it and one of the two was sewn to that instead;
/// - each edge two faces share now lies on those they shared, or on a side of one of the two that
///   went back which holds an edge they shared: the seam runs on past where it ended, along a
///   neighbour that already reached further. Else a face came to lie along another's edge (a face
///   whose trim ran across its surface, not along its box, lies over the one cut off it), as it
///   did where one is left open on a seam of two others ([`open_along_a_seam`]).
///
/// Which edges an edge lies on is the kernel's proof over the whole of it
/// ([`solidcore_ops::Body::curve_on_edges_together`]), not a count: a seam lost and another edge
/// met would leave the count as it was.
fn not_as_before(body: &Body, out: &Body, alone: &BTreeMap<usize, Body>) -> Result<Option<BoundsApart>> {
    let (r, o) = (body.record(), out.record());
    let history = out.history().ok_or_else(|| failed("bounds", "the faces sewn back can't be told apart"))?;
    let was: Vec<usize> =
        history.faces.iter().map(own_face).collect::<Option<_>>().ok_or_else(|| failed("bounds", "the faces sewn back can't be told apart"))?;
    let (before, now) = (named_seams(r, Some), named_seams(o, |f| was.get(f).copied()));
    let tol = on_tolerance(body, out);
    let none = Vec::new();
    // Two faces kept share what they shared, unless the sewing split it or met another edge.
    let went_back = |(a, b): &(usize, usize)| alone.contains_key(a) || alone.contains_key(b);
    let as_it_was = |pair: &(usize, usize), old: &[usize], new: &[usize]| !went_back(pair) && old.len() == new.len();
    for (pair, old) in &before {
        let new = now.get(pair).unwrap_or(&none);
        if as_it_was(pair, old, new) {
            continue;
        }
        for e in record_edges(r, old)? {
            if !lies_on(out, new, e, tol)? {
                return Ok(Some(BoundsApart::Parted));
            }
        }
    }
    for (pair, new) in &now {
        let old = before.get(pair).unwrap_or(&none);
        if as_it_was(pair, old, new) {
            continue;
        }
        let shared = record_edges(r, old)?;
        for e in record_edges(o, new)? {
            if lies_on(body, old, e, tol)? {
                continue;
            }
            let mut runs_on = false;
            for back in [pair.0, pair.1].iter().filter_map(|f| alone.get(f)) {
                for side in 0..back.record().edges.len() {
                    runs_on = runs_on || (lies_on(back, &[side], e, tol)? && any_lies_on(back, &[side], &shared, tol)?);
                }
            }
            if !runs_on {
                return Ok(Some(BoundsApart::LiesAlong));
            }
        }
    }
    Ok(open_along_a_seam(body, out, &was, alone, tol)?.then_some(BoundsApart::LiesAlong))
}

/// Whether a face of `out` (its faces the faces `was` of `body`) has an open edge lying on an edge
/// two other faces of its part of the sheet share, where it had none before: a face of `alone`,
/// back on its bounds, on any such edge, or a face kept, on a seam of one that went back. That edge
/// has its two faces, so the sewing left the third open on it: the face lies over one of them, or
/// stands on their seam. Which two of three open edges on one line are sewn is up to the order and
/// the way the faces were drawn, so the one left over is looked for among all three. The sewing
/// split each of the two edges where the other ends, so one lies on the other only where both end
/// at the same points, but for a seam of another face that went back, which may be one edge again
/// since ([`whole_seams`]).
fn open_along_a_seam(body: &Body, out: &Body, was: &[usize], alone: &BTreeMap<usize, Body>, tol: f64) -> Result<bool> {
    let (r, o) = (body.record(), out.record());
    let open = |r: &brep::Brep, f: usize, name: &dyn Fn(usize) -> Option<usize>| -> Vec<usize> {
        let on_f = |e: &brep::Edge| matches!(e.uses.as_slice(), [u] if name(u.face as usize) == Some(f));
        r.edges.iter().enumerate().filter(|(_, e)| on_f(e)).map(|(i, _)| i).collect()
    };
    let (before, now) = (named_seams(r, Some), named_seams(o, |f| was.get(f).copied()));
    for group in connected_faces(r) {
        let group: BTreeSet<usize> = group.into_iter().collect();
        for &f in &group {
            let went_back = alone.contains_key(&f);
            let others = |pairs: &BTreeMap<(usize, usize), Vec<usize>>| -> Vec<(usize, bool)> {
                pairs
                    .iter()
                    .filter(|((a, b), _)| *a != f && *b != f && group.contains(a))
                    .flat_map(|((a, b), edges)| edges.iter().map(|e| (*e, alone.contains_key(a) || alone.contains_key(b))))
                    .collect()
            };
            let mut theirs = others(&now);
            theirs.retain(|(_, back)| went_back || *back);
            if theirs.is_empty() {
                continue;
            }
            let had: Vec<usize> = others(&before).into_iter().map(|(e, _)| e).collect();
            for side in record_edges(o, &open(o, f, &|i| was.get(i).copied()))? {
                let mut near = Vec::new();
                for (e, back) in &theirs {
                    if *back || same_ends(out, side, record_edge(o, *e)?, tol)? {
                        near.push(*e);
                    }
                }
                if lies_on(out, &near, side, tol)? && !any_lies_on(body, &had, &record_edges(r, &open(r, f, &Some))?, tol)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether edges `a` and `b` of `body` end at the same points, either way round, within `tol` and
/// their own tolerances.
fn same_ends(body: &Body, a: &brep::Edge, b: &brep::Edge, tol: f64) -> Result<bool> {
    let reach = tol + a.tolerance.max(b.tolerance);
    let near = |v: u32, w: u32| match body.record().vertices.get(w as usize) {
        Some(w) => vertex_near(body, v as usize, w.point, reach),
        None => Ok(false),
    };
    let ([p, q], [s, t]) = (a.vertices, b.vertices);
    Ok((near(p, s)? && near(q, t)?) || (near(p, t)? && near(q, s)?))
}

/// The edges `of` of `r`.
fn record_edges<'a>(r: &'a brep::Brep, of: &[usize]) -> Result<Vec<&'a brep::Edge>> {
    of.iter().map(|e| record_edge(r, *e)).collect()
}

/// Whether the whole of edge `e` (of any body) lies on the edges `on` of `b`, on one of them or on
/// several end to end, within `tol` and the edges' own tolerances. Edges out of its reach are not
/// asked ([`crate::intersection::edges_in_reach`]).
fn lies_on(b: &Body, on: &[usize], e: &brep::Edge, tol: f64) -> Result<bool> {
    let own = on.iter().filter_map(|i| b.record().edges.get(*i)).map(|e| e.tolerance).fold(e.tolerance, f64::max);
    let near = crate::intersection::edges_in_reach(b, on, e, tol + own);
    if near.is_empty() {
        return Ok(false);
    }
    let form = bounds_form(b)?;
    let (ops, order) = &*form;
    ops.curve_on_edges_together(order, &near, e.parameters(), e.interval, tol + own).map_err(bounds_failure)
}

/// What an error of the checks of a sheet sewn back on its bounds names.
const BOUNDS: &str = "SMLib extend: bounds";

/// `b` in solidcore-ops' form, for those checks.
fn bounds_form(b: &Body) -> Result<crate::body::OpsForm> {
    b.ops_body_result(BOUNDS, || failed("bounds", "the surface has no solidcore form"))
}

/// An error of those checks: stopped work stays stopped, so that [`falls_back`] passes it on.
fn bounds_failure(e: solidcore_ops::Error) -> KernelError {
    crate::body::ops_failure(BOUNDS, e)
}

/// Whether vertex `v` of `b`'s record lies within `tol` of `p`.
fn vertex_near(b: &Body, v: usize, p: [f64; 3], tol: f64) -> Result<bool> {
    let form = bounds_form(b)?;
    let (ops, order) = &*form;
    Ok(ops.vertex_distance(order, v, p).map_err(bounds_failure)?.value <= tol)
}

/// Whether one of `edges` lies on the edges `on` of `b` ([`lies_on`]).
fn any_lies_on(b: &Body, on: &[usize], edges: &[&brep::Edge], tol: f64) -> Result<bool> {
    for e in edges.iter().copied() {
        if lies_on(b, on, e, tol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The face of the operand that a face with the history `h` was, where it was one.
fn own_face(h: &FaceProv) -> Option<usize> {
    match h.origins.as_slice() {
        [FaceOrigin::Face { operand: 0, face }] => Some(*face),
        _ => None,
    }
}

/// How many edges of `r` join two different faces.
fn joining_edges(r: &brep::Brep) -> usize {
    named_seams(r, Some).values().map(Vec::len).sum()
}

/// The edges of `r` each two different faces share, the faces named by `name` (one it names none
/// left out). An edge a face shares with itself (the seam of a closed surface back on its bounds)
/// joins no two faces and is none.
fn named_seams(r: &brep::Brep, name: impl Fn(usize) -> Option<usize>) -> BTreeMap<(usize, usize), Vec<usize>> {
    let mut pairs: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, e) in r.edges.iter().enumerate() {
        let faces: BTreeSet<usize> = e.uses.iter().filter_map(|u| name(u.face as usize)).collect();
        for &a in &faces {
            for &b in faces.iter().filter(|b| **b > a) {
                pairs.entry((a, b)).or_default().push(i);
            }
        }
    }
    pairs
}

// ---- Up to each other -----------------------------------------------------------------------
//
// Two faces at a corner they share, each with a free end edge there (two law strips off a base's
// two edges at its corner, leaving a gap between them): each face is continued past its end
// edge in its own surface (as the mode says) until it runs into the other face, continued the
// same way and bounded where that ends; both are cut where they meet, keeping the pieces the faces lie in, and
// sewn there. The meeting line runs from the corner (both faces' sides reach it); the shorter
// face's piece ends on its far edge, the taller one's runs on along the meeting line up to its
// own far edge, past the shorter one's top: the joint is the line from the corner up to the
// shorter one's top, and the taller face keeps its part above it as a free edge. For that the
// shorter one's surface is continued past its far edge too (naturally), to cut the taller.
//
// Refused: two edges on one face, edges that share no corner, faces that already meet at that
// corner, a face whose side at either end of its end edge would run across or along a face
// round that end (as a plain extension past that corner, [`runs_free`]) or would have to take
// the face beside it along, faces that don't meet within [`MEET_REACHES`]' last of the corner
// or meet the extension only in part, a meeting that cuts into a face itself (the faces meet
// behind their end edges), a cut face crossing another face of the sheet, and a result that
// does not close the corner (no one joint from it, a face parted from a face it was sewn to,
// or sewn to one it didn't meet). A part of the sheet apart from the two is left as it was.

/// How far past their end edges, in sizes of the two faces (taken together), two faces extended
/// at each other are continued before each is cut where the other's surface meets it, tried in
/// turn: faces that meet past the last are refused as not meeting.
/// (A curvature continuation reaches only so far: the nearer tries let one meet close by.)
const MEET_REACHES: [f64; 7] = [0.0625, 0.125, 0.25, 0.5, 1.0, 2.0, 4.0];

/// The faces of the two picked end edges (`picked`: edge, face) extended at each other, as
/// `mode` continues each (module notes above). The result's history is over `[body]`: the two
/// faces are the faces they were (bounded differently), the others kept.
fn each_other(body: &Body, picked: &[(usize, usize)], mode: ExtendMode) -> Result<Body> {
    let &[(e1, f1), (e2, f2)] = picked else { return Err(two_edges()) };
    if f1 == f2 {
        return Err(KernelError::Invalid("the two edges are on one face: pick the end edge of each of two faces at the corner they share".into()));
    }
    let r = body.record();
    let corner = shared_end(r, e1, e2)?.ok_or_else(|| {
        KernelError::Invalid("the two edges don't meet at a corner: pick the end edges of two faces where they leave one corner".into())
    })?;
    if r.edges.iter().any(|e| meets(e, f1, f2) && e.vertices.contains(&corner)) {
        return Err(KernelError::Invalid("the two faces already meet at that corner".into()));
    }
    // Each face's sides at both ends of its end edge run on while the face is continued: out of
    // every face round those ends, as a plain extension past them must.
    for (e, f) in [(e1, f1), (e2, f2)] {
        ends_run_free(body, r, e, f)?;
    }
    // The nearest reach first: a curved face continued far can wrap round its surface; farther
    // only while the two don't yet meet right across each other. Where a face can't be continued
    // as far as the next try (a curvature continuation reaches only so far), the reaches between
    // the last short one and that are halved a few times. The reaches go by the two faces' own
    // size: a part of the sheet apart from them, however far, doesn't lengthen them.
    let size = crate::surfaces::taken(body, r, &[(f1, false), (f2, false)])?.size().max(1e-6);
    let mut ladder = MEET_REACHES.into_iter().map(|k| size * k).filter(|d| *d <= MAX_DISTANCE);
    let (mut short, mut unbuilt): (Option<(f64, KernelError)>, Option<(f64, KernelError)>) = (None, None);
    let mut halvings = 0;
    let mut next = ladder.next();
    while let Some(reach) = next {
        match met_at(body, r, [(e1, f1), (e2, f2)], corner, reach, mode)? {
            Tried::Met(out) => return Ok(out),
            Tried::Short(e) => short = Some((reach, e)),
            Tried::Unbuilt(e) => unbuilt = Some((reach, e)),
        }
        next = match (&short, &unbuilt) {
            (Some((lo, _)), Some((hi, _))) if halvings < MEET_HALVINGS => {
                halvings += 1;
                Some(0.5 * (lo + hi))
            }
            (_, Some(_)) => None,
            (_, None) => ladder.next(),
        };
    }
    Err(match (short, unbuilt) {
        (Some((lo, _)), Some((_, e))) => KernelError::Invalid(format!(
            "the two faces don't meet right across each other within {lo:.6} mm past their end edges, and can't be continued farther as the mode says ({e})"
        )),
        (Some((_, e)), None) | (None, Some((_, e))) => e,
        (None, None) => KernelError::Invalid(format!(
            "the two faces are too large to extend at each other: they would be continued {:.0} mm, past {MAX_DISTANCE} mm",
            size * MEET_REACHES[0]
        )),
    })
}

/// How many times the reaches between a short one and one a face can't be continued to are
/// halved ([`each_other`]).
const MEET_HALVINGS: usize = 4;

/// What one try of [`each_other`] at a reach came to.
enum Tried {
    /// The two faces met and closed the corner: the result.
    Met(Body),
    /// They don't meet right across each other this far out ([`Met::Short`]).
    Short(KernelError),
    /// A face (or the surface it is cut by) can't be continued this far.
    Unbuilt(KernelError),
}

/// The faces of the two picked end edges (`picks`: edge, face) continued `reach` past them and
/// cut where each runs into the other ([`each_other`]).
fn met_at(body: &Body, r: &brep::Brep, picks: [(usize, usize); 2], corner: u32, reach: f64, mode: ExtendMode) -> Result<Tried> {
    let [(e1, f1), (e2, f2)] = picks;
    let built = continued_alone(body, r, e1, f1, reach, mode).and_then(|long1| {
        let long2 = continued_alone(body, r, e2, f2, reach, mode)?;
        let tool1 = cut_surface(r, e1, f1, &long1, corner, reach)?;
        let tool2 = cut_surface(r, e2, f2, &long2, corner, reach)?;
        Ok((long1, long2, tool1, tool2))
    });
    let (long1, long2, tool1, tool2) = match built {
        Ok(t) => t,
        Err(e @ KernelError::Invalid(_)) => return Ok(Tried::Unbuilt(e)),
        Err(e) => return Err(e),
    };
    let (cut1, cut2) = match (cut_where_met(body, r, (e1, f1), &long1, &tool2, reach)?, cut_where_met(body, r, (e2, f2), &long2, &tool1, reach)?) {
        (Met::Cut(a), Met::Cut(b)) => (a, b),
        (Met::Short(e), _) | (_, Met::Short(e)) => return Ok(Tried::Short(e)),
    };
    crosses_nothing(body, r, f1, &cut1, &[f2])?;
    crosses_nothing(body, r, f2, &cut2, &[f1])?;
    let out = sewn_at_corner(body, r, [(f1, &cut1), (f2, &cut2)])?;
    closes_corner(body, r, &out, [f1, f2], corner)?;
    Ok(Tried::Met(out))
}

/// What [`cut_where_met`] makes of a face's extension and the other face's surface: the piece
/// kept, or why the two don't meet right across it at this reach (a farther one may).
enum Met {
    Cut(Body),
    Short(KernelError),
}

/// The refusal of anything but two picks for extending at each other.
fn two_edges() -> KernelError {
    KernelError::Invalid("extending at each other takes two edges: the end edge of each of two faces at the corner they share".into())
}

/// The vertex record edges `a` and `b` both end at, if any.
fn shared_end(r: &brep::Brep, a: usize, b: usize) -> Result<Option<u32>> {
    let [a0, a1] = record_edge(r, a)?.vertices;
    let bv = record_edge(r, b)?.vertices;
    Ok([a0, a1].into_iter().find(|v| bv.contains(v)))
}

/// Whether edge `e` is used by both faces `f` and `g` (two different faces).
fn meets(e: &brep::Edge, f: usize, g: usize) -> bool {
    f != g && e.uses.iter().any(|u| u.face as usize == f) && e.uses.iter().any(|u| u.face as usize == g)
}

/// Refuses face `f` continued past its end edge `e` where a side of it at either end of `e`
/// can't run on free there ([`runs_free`]: it would run across or along a face round that end),
/// or is shared with a face that would have to grow with it: one meeting it tangent, or whose
/// boundary goes on past that end along a free edge (the face beside a plain extension grows
/// with it there, which extending at each other does not do).
fn ends_run_free(body: &Body, r: &brep::Brep, e: usize, f: usize) -> Result<()> {
    for (side, at) in next_to(r, f, e)? {
        if let Some(g) = record_edge(r, side)?.uses.iter().map(|u| u.face as usize).find(|g| *g != f) {
            let cont = continuing(r, g, side, at)?;
            if matches!(record_edge(r, cont)?.uses.as_slice(), [only] if only.r#loop == 0) {
                return Err(KernelError::Invalid(format!(
                    "not supported yet: extending at each other past edge {e}, whose side {side} is shared with a face whose edge {cont} goes on past that end: that face would have to grow with it"
                )));
            }
            if crate::blend::smooth_joins(body, &[side])?.first().copied().unwrap_or(false) {
                return Err(KernelError::Invalid(format!(
                    "not supported yet: extending at each other past edge {e}, whose face runs on tangent into the face next to it along edge {side}"
                )));
            }
        }
        runs_free(body, e, side, f, at)?;
    }
    Ok(())
}

/// Face `f` of `body` alone, continued `reach` past its edge `e` as `mode` says.
fn continued_alone(body: &Body, r: &brep::Brep, e: usize, f: usize, reach: f64, mode: ExtendMode) -> Result<Body> {
    let alone = crate::surfaces::taken(body, r, &[(f, false)])?;
    // built long to be cut where it meets the other, as it always was
    Ok(one_face(&alone, &[edge_middle(r, e)?], reach, mode, Measure::AtMiddle, false)?.0)
}

/// The surface the other face is cut by: `long` (face `f` of `r` continued past its end edge
/// `e` as the mode says, so the cut is where the two continuations meet) continued naturally
/// `reach` past its far edge too (the side of `e` away from `corner`), so the taller face,
/// running on past this one's top, is cut by this one's surface continued there. The cut takes
/// the face as it is, bounded where it ends ([`cut_where_met`]): only past these two sides, never
/// behind the face's own sides (where its surface, a plane through the base's edge say, can
/// cross the other face itself).
///
/// Continuing a target face's surface for a cut is #31077's job: once that lands this calls it,
/// so the job keeps one implementation.
fn cut_surface(r: &brep::Brep, e: usize, f: usize, long: &Body, corner: u32, reach: f64) -> Result<Body> {
    let Some((far, _)) = next_to(r, f, e)?.into_iter().find(|(_, at)| *at != corner) else { return Ok(long.clone()) };
    Ok(one_face(long, &[edge_middle(r, far)?], reach, ExtendMode::Natural, Measure::AtMiddle, false)?.0)
}

/// `long` (face `f` of `body` continued past its end edge `e`) cut where it first runs into `tool`
/// (the other face continued past its end and far edges), keeping the piece face `f` lies in:
/// the tool's face exactly as it is, bounded where it ends ([`crate::surface_trim::stop_extension`],
/// solidcore's imprint), so the part of the other surface behind that face's own sides cuts
/// nothing. Refused where the tool cuts face `f` itself anywhere (the other surface cuts into
/// the face, clips a corner of it or crosses it in a closed loop: the two faces meet behind
/// their end edges). Short of meeting at this reach ([`Met::Short`], a farther one may meet):
/// where the tool never meets the extension, or meets it only in part (part of its far end
/// never meets the tool, or the kept piece runs on past the tool's side).
fn cut_where_met(body: &Body, r: &brep::Brep, (e, f): (usize, usize), long: &Body, tool: &Body, reach: f64) -> Result<Met> {
    let inside = crate::surface_untrim::face_point(body, f)?;
    let alone = crate::surfaces::taken(body, r, &[(f, false)])?;
    let moved = edges_from(long, &edges_from(&alone, &BTreeSet::from([e]))?)?;
    match crate::surface_trim::stop_extension(long, &moved, &alone, &[inside], tool) {
        Ok(cut) => Ok(Met::Cut(cut)),
        // Why the stop refused: read again exactly, the face alone first.
        Err(KernelError::Invalid(_)) => {
            if crate::intersection::has_meeting_edges(&alone, None, tool, None)? {
                return Err(KernelError::Invalid(
                    "the other face's surface cuts into this face itself: the two faces meet behind their end edges, not past them".into(),
                ));
            }
            if !crate::intersection::has_meeting_edges(long, None, tool, None)? {
                return Ok(Met::Short(KernelError::Invalid(format!("the two faces don't meet within {reach:.6} mm past their end edges"))));
            }
            Ok(Met::Short(KernelError::Invalid(
                "the other face's surface meets this face's extension only in part: it doesn't run right across it".into(),
            )))
        }
        Err(e) => Err(e),
    }
}

/// The faces of `body` but `cuts`' two, kept, sewn to the two cut faces, each the face it was;
/// a cut face's edge longer than the other's along the meeting line is split where the other's
/// corner lies on it. Only the faces joined by edges to the two (their shells) are sewn: a part
/// of the sheet apart from them stays apart, even with an edge lying on a cut face's new edge.
fn sewn_at_corner(body: &Body, r: &brep::Brep, cuts: [(usize, &Body); 2]) -> Result<Body> {
    let cut = |f: &usize| cuts.iter().any(|(c, _)| c == f);
    let (near, apart): (Vec<Vec<usize>>, Vec<Vec<usize>>) = connected_faces(r).into_iter().partition(|faces| faces.iter().any(cut));
    let rest: Vec<usize> = near.into_iter().flatten().filter(|f| !cut(f)).collect();
    let mut pieces: Vec<_> = kept_faces(r, &rest)?.into_iter().collect();
    for (f, cut) in cuts {
        let made = (0..cut.face_count()).map(|_| record::from_face(0, f, Change::Modified)).collect();
        pieces.push((cut.record().clone(), made));
    }
    let mut all = vec![crate::surfaces::sewn_split_within(pieces, 10.0 * body.tolerance())?];
    for faces in apart {
        all.extend(kept_faces(r, &faces)?);
    }
    crate::surfaces::sheet_of(all, false, &[body])
}

/// Faces `faces` of `r` as they are, each kept: one piece, or none for no faces.
fn kept_faces(r: &brep::Brep, faces: &[usize]) -> Result<Option<(brep::Brep, Vec<crate::history::FaceProv>)>> {
    if faces.is_empty() {
        return Ok(None);
    }
    let rest: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    let c = Parts::of(r, &rest)?.canonical()?;
    let kept = c
        .faces
        .iter()
        .map(|p| rest.get(*p).map(|(f, _)| record::from_face(0, *f, Change::Kept)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failed("sew", "a face of the rest of the body is missing"))?;
    Ok(Some((c.brep, kept)))
}

/// Refuses `out` (`body` with faces `faces` extended at each other) unless it closes the corner:
/// as many faces as before, every two faces that met still meeting, and the two faces meeting
/// along one edge more than before, the one edge of theirs that ends at `corner` (a vertex of
/// `body`'s record).
fn closes_corner(body: &Body, r: &brep::Brep, out: &Body, faces: [usize; 2], corner: u32) -> Result<()> {
    let h = out.history().ok_or_else(|| failed("corner", "the result has no history"))?;
    let mut now: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, fp) in h.faces.iter().enumerate() {
        if let [FaceOrigin::Face { operand: 0, face }] = fp.origins.as_slice() {
            now.insert(*face, i);
        }
    }
    if out.face_count() != body.face_count() || now.len() != r.faces.len() {
        return Err(KernelError::Invalid("the faces extended at each other come apart into more faces than they were".into()));
    }
    let o = out.record();
    for e in &r.edges {
        let [a, b] = e.uses.as_slice() else { continue };
        let (Some(&a), Some(&b)) = (now.get(&(a.face as usize)), now.get(&(b.face as usize))) else { continue };
        if a != b && !o.edges.iter().any(|x| meets(x, a, b)) {
            return Err(KernelError::Invalid("the faces extended at each other part from a face they were sewn to".into()));
        }
    }
    let [f1, f2] = faces;
    let (Some(&a), Some(&b)) = (now.get(&f1), now.get(&f2)) else {
        return Err(failed("corner", "an extended face is missing from the result"));
    };
    // Nor met by a face they didn't meet before but each other.
    let was: BTreeMap<usize, usize> = now.iter().map(|(f, i)| (*i, *f)).collect();
    for e in &o.edges {
        let [x, y] = e.uses.as_slice() else { continue };
        let (Some(&fx), Some(&fy)) = (was.get(&(x.face as usize)), was.get(&(y.face as usize))) else { continue };
        let pair = [fx, fy];
        if fx != fy
            && pair.iter().any(|f| faces.contains(f))
            && !(pair.contains(&f1) && pair.contains(&f2))
            && !r.edges.iter().any(|e| meets(e, fx, fy))
        {
            return Err(KernelError::Invalid(format!(
                "the faces extended at each other would be sewn to face {} of the surface, which they didn't meet before",
                if faces.contains(&fx) { fy } else { fx }
            )));
        }
    }
    let before = r.edges.iter().filter(|e| meets(e, f1, f2)).count();
    let joints: Vec<&brep::Edge> = o.edges.iter().filter(|e| meets(e, a, b)).collect();
    let v = r.vertices.get(corner as usize).ok_or_else(|| failed("corner", format!("no vertex {corner}")))?;
    let at_corner = |e: &brep::Edge| {
        e.vertices
            .iter()
            .filter_map(|w| o.vertices.get(*w as usize))
            .any(|w| solidcore_ops::vertex_meet::points_meet(v.point, v.tolerance, w.point, w.tolerance).is_some())
    };
    let from_corner = joints.iter().filter(|e| at_corner(e)).count();
    if joints.len() != before + 1 || from_corner != 1 {
        return Err(KernelError::Invalid(format!(
            "the two faces' extensions don't close the corner: they meet along {} new edges, {from_corner} of them from the corner, not one",
            joints.len().saturating_sub(before)
        )));
    }
    Ok(())
}

// ---- Law extension -------------------------------------------------------------------------
//
// The strip is built from the picked edges' own curves, never from the source surface's
// parameter box: the ruled surface on the chain of picked edges ([`crate::surface_ruled`]), each
// ruling leaving its edge square to it at `angle` to the surface (in the plane of the face's
// normal and the face's outward direction across the edge), `distance` long. On a straight edge of
// a plane the strip is a plane; on an arc whose rulings keep their angle to its axis, a cylinder
// or cone; elsewhere the exact ruled surface to a fair far curve. The strip is then sewn to the
// source along the picked edges: the source's faces are kept as they are, the strip's faces are
// made from the edges they stand on.

/// The edges a law extension's points pick: all on the surface's boundary, each with its face
/// (the strip is sewn on there), or all between two faces (a solid's edges, a sheet's seams: the
/// strip stands alone, #35407).
enum LawPicks {
    Boundary(Vec<(usize, usize)>),
    Between(Vec<usize>),
}

/// How [`LawPicks`] reads the edges `at` picks on `record`, an edge for each point in turn:
/// boundary edges as [`picked_edges`] takes them (a hole's refused), or edges two faces share. Picks of both kinds
/// together, and an edge with no face or three or more beside it, are refused with the reason.
fn law_picks(record: &brep::Brep, size: f64, at: &[Vec3]) -> Result<LawPicks> {
    let edges = edges_at(record, size, at)?;
    let mut faces_beside = Vec::new();
    for &e in &edges {
        faces_beside.push(record_edge(record, e)?.uses.len());
    }
    if faces_beside.iter().all(|n| *n == 1) {
        return on_the_boundary(record, &edges).map(LawPicks::Boundary);
    }
    if faces_beside.contains(&0) {
        return Err(KernelError::Invalid("a picked edge has no face beside it: an Angle strip leaves a face".into()));
    }
    if faces_beside.iter().any(|n| *n > 2) {
        return Err(KernelError::Invalid(
            "an Angle extension takes edges with one face beside them or two, not an edge where three or more faces meet".into(),
        ));
    }
    if faces_beside.contains(&1) {
        return Err(KernelError::Invalid(
            "the picked edges mix the surface's boundary with edges between two faces: extend each kind in a feature of its own".into(),
        ));
    }
    Ok(LawPicks::Between(edges))
}

/// The chains a law extension's picks form ([`law_chains`]).
struct LawChains {
    chains: Vec<Chain>,
    /// With several chains: how many picked edges, of them all, lie beside each face (an edge
    /// counted for each of its uses), so that every strip leaves the face beside the most picked
    /// edges where the picks name no face ([`crate::surface_ruled::ruled_surface_close`]).
    beside: Option<HashMap<usize, usize>>,
}

/// Some of an extension's picks: those on edges that join end to end.
struct Chain {
    /// The picks, in the order they were given.
    at: Vec<Vec3>,
    /// The record's edges they pick.
    edges: BTreeSet<usize>,
}

/// The picks `at` (each on the edge of `r` that `picked` gives in the same place) in the chains
/// their edges make: edges that share a vertex are in one chain. Edges that all join make one
/// chain, of `at` as it is.
fn picked_chains(r: &brep::Brep, at: &[Vec3], picked: &[usize]) -> Result<Vec<Chain>> {
    // Each chain's vertices, its edges and its picks' places in `at`.
    let mut chains: Vec<(BTreeSet<u32>, BTreeSet<usize>, BTreeSet<usize>)> = Vec::new();
    for (i, &e) in picked.iter().enumerate() {
        let mut ends: BTreeSet<u32> = record_edge(r, e)?.vertices.iter().copied().collect();
        let mut edges = BTreeSet::from([e]);
        let mut places = BTreeSet::from([i]);
        let (joined, mut apart): (Vec<_>, Vec<_>) = chains.into_iter().partition(|(v, es, _)| es.contains(&e) || !v.is_disjoint(&ends));
        for (v, es, ps) in joined {
            ends.extend(v);
            edges.extend(es);
            places.extend(ps);
        }
        apart.push((ends, edges, places));
        chains = apart;
    }
    Ok(chains.into_iter().map(|(_, edges, places)| Chain { at: places.iter().filter_map(|i| at.get(*i).copied()).collect(), edges }).collect())
}

/// The chains the picked `edges` of `record` form (`at` the points picking them, one each):
/// [`picked_chains`], with the faces beside them all counted where there are several.
fn law_chains(record: &brep::Brep, at: &[Vec3], edges: &[usize]) -> Result<LawChains> {
    let chains = picked_chains(record, at, edges)?;
    let beside = if chains.len() > 1 {
        let mut faces = Vec::new();
        for e in chains.iter().flat_map(|c| &c.edges) {
            faces.extend(record_edge(record, *e)?.uses.iter().map(|u| u.face as usize));
        }
        Some(crate::surface_ruled::edges_beside(faces.into_iter()))
    } else {
        None
    };
    Ok(LawChains { chains, beside })
}

/// What `build` makes of each chain in turn. With several chains a refusal says which one it is
/// of, by its first pick.
fn each_chain<T>(picks: &LawChains, mut build: impl FnMut(&Chain) -> Result<T>) -> Result<Vec<T>> {
    let several = picks.chains.len() > 1;
    picks
        .chains
        .iter()
        .map(|chain| {
            build(chain).map_err(|e| match (e, chain.at.first()) {
                (KernelError::Invalid(m), Some(p)) if several => KernelError::Invalid(format!("the strip off the edges at {p}: {m}")),
                (e, _) => e,
            })
        })
        .collect()
}

/// [`reference_face`] for every chain: each strip leaves the face, so each chain needs an edge
/// beside it.
fn reference_faces(body: &Body, record: &brep::Brep, picks: &LawChains, face: Option<Vec3>) -> Result<()> {
    each_chain(picks, |chain| reference_face(body, record, &chain.edges, face)).map(|_| ())
}

/// Checks the law extension's reference face `face` (a point on it, [`ExtendOptions::face`]): it
/// must lie beside one of the picked `edges` of `record`, the faces the strip can leave. None
/// given passes: the face beside the most picked edges is taken, as Surface › Ruled takes it.
fn reference_face(body: &Body, record: &brep::Brep, edges: &BTreeSet<usize>, face: Option<Vec3>) -> Result<()> {
    let Some(p) = face else { return Ok(()) };
    if !p.is_finite() {
        return Err(KernelError::Invalid("the reference face's point is not finite".into()));
    }
    let f = crate::surfaces::nearest_face(body, p)?;
    let mut beside = false;
    for &e in edges {
        beside |= record_edge(record, e)?.uses.iter().any(|u| u.face as usize == f);
    }
    if !beside {
        return Err(KernelError::Invalid("the reference face must lie beside the picked edges".into()));
    }
    Ok(())
}

/// How far from a face's edges, as a share of the body's size, a point naming it is kept
/// ([`face_taken`]).
const NAMING_CLEARANCE: f64 = 0.05;

/// What is said of a law extension off `edges` between two faces with no reference face given,
/// where the edges don't settle it ([`crate::surface_ruled::unsettled_faces`]): the face taken and
/// the other, each by a point on it near the edge and clear of the face's own edges, so picking
/// there finds that face; no points where the kernel finds none.
fn face_taken(body: &Body, record: &brep::Brep, edges: &BTreeSet<usize>) -> Result<Vec<ExtendNote>> {
    let reach = NAMING_CLEARANCE * body.size();
    crate::surface_ruled::unsettled_faces(record, edges)
        .into_iter()
        .map(|(edge, taken, other)| {
            let point = |face: usize| -> Result<Vec3> {
                match body.face_point_clear_of_edges(face, edge_middle(record, edge)?, reach) {
                    Ok(Some(p)) => Ok(p),
                    Err(e @ KernelError::Stopped(_)) => Err(e),
                    Ok(None) | Err(_) => crate::surface_untrim::face_point(body, face),
                }
            };
            // The strip is built: a face the kernel finds no point on doesn't refuse it.
            let points = match point(taken).and_then(|t| Ok((t, point(other)?))) {
                Ok(points) => Some(points),
                Err(e) if stopped() || matches!(e, KernelError::Stopped(_)) => return Err(e),
                Err(_) => None,
            };
            Ok(ExtendNote::ReferenceFaceTaken { points })
        })
        .collect()
}

/// The law extension of the chains `picks` (of `record`) between two faces: the strips alone,
/// one body whose history is over `[body]`, which is left as it is. By a distance, or up to a
/// plane, a face or sketch curves as [`law_strip_up_to`] cuts a boundary strip; never sewn, since every
/// picked edge already has its two faces. Up to a whole body is not supported yet: its stop keeps
/// the pieces the surface's own faces lie in, and a strip alone has none.
fn law_between(body: &Body, record: &brep::Brep, picks: &LawChains, rule: &Ruled, opts: &ExtendOptions) -> Result<Body> {
    let strips = each_chain(picks, |chain| {
        match opts.limit {
            ExtendLimit::Distance(d) => off_the_body(body, picks, chain, rule, runs_for(opts.limit), Some(d))?,
            ExtendLimit::UpTo(_) => off_the_body(body, picks, chain, rule, runs_for(opts.limit), None)?,
            _ => {}
        }
        match opts.limit {
            ExtendLimit::Distance(d) => law_strip(body, picks, chain, rule, d),
            ExtendLimit::UpTo(tool) => law_strip_up_to(body, record, picks, chain, rule, tool),
            ExtendLimit::UpToBody(_) => Err(KernelError::Invalid(
                "not supported yet: an Angle extension off edges between two faces up to a whole body (pick a face of it)".into(),
            )),
            // Refused before the picks are read: a strip leaving the surface has no point of its
            // bounds to stop at, and law builds no faces at each other.
            ExtendLimit::Bounds => Err(KernelError::Invalid("only a natural extension goes back to the surface's bounds".into())),
            ExtendLimit::EachOther => {
                Err(KernelError::Invalid("an Angle extension builds a new strip off the edges, never two faces at each other".into()))
            }
        }
    })?;
    strips_pass_no_place_twice(body, record, picks, &strips, rule, opts.limit)?;
    strips_apart(&strips, matches!(rule.mode, RuledMode::Direction(_)))?;
    let several = match <[Body; 1]>::try_from(strips) {
        Ok([strip]) => return Ok(strip),
        Err(several) => several,
    };
    crate::surfaces::sheet_of(several.iter().map(strip_piece).collect::<Result<_>>()?, false, &[body])
}

/// The law extension of the chains `picks` (of `record`) on the surface's boundary, going as far
/// as `limit` says: each chain's strip built on its own, by the distance or as long as it needs
/// to reach the target, and all of them sewn to the surface. With the faces of a whole target
/// body whose surfaces, extended, cut them ([`law_past_the_body`]).
///
/// Strips of two chains that meet are refused, and so is one along a fixed direction that lies on
/// the surface or crosses it: at an angle a strip always leaves the surface at its edge, along a
/// direction it may run back into it.
fn law_on_boundary(
    body: &Body,
    record: &brep::Brep,
    picks: &LawChains,
    rule: &Ruled,
    limit: ExtendLimit,
    beside: Beside,
) -> Result<(Body, StoppedBy)> {
    let along = matches!(rule.mode, RuledMode::Direction(_));
    if along {
        each_chain(picks, |chain| off_the_body(body, picks, chain, rule, runs_for(limit), None))?;
    }
    let mut stopped = StoppedBy::default();
    let strips = match limit {
        ExtendLimit::Distance(d) => each_chain(picks, |chain| law_strip(body, picks, chain, rule, d))?,
        ExtendLimit::UpTo(tool) => each_chain(picks, |chain| law_strip_up_to(body, record, picks, chain, rule, tool))?,
        ExtendLimit::UpToBody(target) => {
            // The stop cuts a strip where it is sewn to the surface: one strip is the result as
            // it stands, several are taken off their results to be sewn on together.
            if let ([chain], false) = (picks.chains.as_slice(), along) {
                return law_up_to_body(body, record, picks, chain, rule, (target, beside));
            }
            each_chain(picks, |chain| {
                let (out, by) = law_up_to_body(body, record, picks, chain, rule, (target, beside))?;
                stopped.faces.extend(by.faces);
                stopped.ends.extend(by.ends);
                strip_of(body, &out)
            })?
        }
        // Refused before the picks are read: a strip leaving the surface has no point of its
        // bounds to stop at, and law builds no faces at each other.
        ExtendLimit::Bounds => return Err(KernelError::Invalid("only a natural extension goes back to the surface's bounds".into())),
        ExtendLimit::EachOther => {
            return Err(KernelError::Invalid("an Angle extension builds a new strip off the edges, never two faces at each other".into()));
        }
    };
    strips_pass_no_place_twice(body, record, picks, &strips, rule, limit)?;
    strips_apart(&strips, along)?;
    if along {
        let faces = single_faces(body)?;
        for (chain, strip) in picks.chains.iter().zip(&strips) {
            clear_of_the_surface(body, record, &faces, chain, strip)?;
        }
    }
    let count = picks.chains.iter().map(|c| c.edges.len()).sum();
    stopped.faces.sort_unstable();
    stopped.faces.dedup();
    Ok((sewn_to(body, &strips, count)?, stopped))
}

/// The faces of `out` (`body` with one chain's strip sewn on) that are not faces of `body`, as a
/// surface body of their own with the history they have in `out` (over `[body]`).
fn strip_of(body: &Body, out: &Body) -> Result<Body> {
    let h = out.history().ok_or_else(|| failed("strip", "the result has no history"))?;
    let added: Vec<(usize, bool)> = h
        .faces
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. })))
        .map(|(i, _)| (i, false))
        .collect();
    let c = Parts::of(out.record(), &added)?.canonical()?;
    let made = c
        .faces
        .iter()
        .map(|p| h.faces.get(added.get(*p)?.0).cloned())
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failed("strip", "a face of the strip is missing"))?;
    crate::surfaces::sheet_of(vec![(c.brep, made)], false, &[body])
}

/// A strip's record and the history of its faces, to be joined with others.
fn strip_piece(strip: &Body) -> Result<(brep::Brep, Vec<FaceProv>)> {
    let made = strip.history().map(|h| h.faces.clone()).ok_or_else(|| failed("sew", "the strip has no history"))?;
    Ok((strip.record().clone(), made))
}

/// How many places where its edge comes back over itself a strip up to a target is asked at
/// ([`passes_no_place_twice`]).
const PLACES_ASKED: usize = 64;

/// [`passes_no_place_twice`] for the strip of each chain of `picks`, along a fixed direction; at an
/// angle nothing is asked.
fn strips_pass_no_place_twice(body: &Body, record: &brep::Brep, picks: &LawChains, strips: &[Body], rule: &Ruled, limit: ExtendLimit) -> Result<()> {
    let RuledMode::Direction(along) = rule.mode else { return Ok(()) };
    let length = if let ExtendLimit::Distance(d) = limit { Some(d) } else { None };
    let mut strips = strips.iter();
    each_chain(picks, |chain| strips.next().map_or(Ok(()), |strip| passes_no_place_twice(body, record, chain, strip, along, length))).map(|_| ())
}

/// Refuses `strip`, `along` a fixed direction off `chain` (edges of `record`, `body`'s), where it
/// crosses or covers itself above one edge: where the edge comes back, seen along the direction, to
/// a place it passed, nearer than the strip is long there
/// ([`solidcore_ops::ruled_strip::passes_over_itself`]). `length` is the strip's, `None` for one
/// that ends on a target: then the strip is asked just below the place the edge comes back at,
/// clear of the edge. Two edges' strips are [`clear_of_itself`]'s. Refused too where the search ran
/// out before its end and showed no such place: nothing after it asks a strip of one face. An edge
/// that can't be read goes to the log: it is no proof of a crossing.
fn passes_no_place_twice(body: &Body, record: &brep::Brep, chain: &Chain, strip: &Body, along: Vec3, length: Option<f64>) -> Result<()> {
    let tol = on_tolerance(body, strip);
    let direction = [along.x, along.y, along.z];
    for &e in &chain.edges {
        let curve = crate::surface_ruled::base_curve(record, e, true)?;
        let (long, most) = length.map_or((f64::INFINITY, PLACES_ASKED), |d| (d, 1));
        let Some(found) = solidcore_ops::ruled_strip::passes_over_itself(&curve.knots, &curve.ctrl, direction, long, tol, most) else {
            log::warn!("surface extend: an edge could not be checked for a strip that crosses itself");
            continue;
        };
        let mut places = found.places;
        if length.is_none() && !places.is_empty() {
            places = reached_from_below(body, strip, e, &places, tol)?;
        }
        if let Some([low, high]) = places.first() {
            let instead = if length.is_some() { "a shorter distance" } else { "a nearer target" };
            return Err(over_itself("would cross or cover itself", [low, high], instead));
        }
        if !found.settled {
            return Err(KernelError::Invalid(
                "the strip along that direction could not be checked for crossing itself: seen along it, one of its edges runs back and forth too many times. Use another direction".into(),
            ));
        }
    }
    Ok(())
}

/// The refusal of a strip along a direction that `how` says passes its own edge, off `low` to `high`.
fn over_itself(how: &str, [low, high]: [&[f64; 3]; 2], instead: &str) -> KernelError {
    let at = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
    KernelError::Invalid(format!(
        "the strip along that direction {how}: it starts at {} and reaches its edge again at {}. Use {instead} or another direction",
        at(low),
        at(high)
    ))
}

/// `e`, the failure to cut the strip off `chain`, built `length` long, at a target. Where that strip
/// runs along a fixed direction and passes through its own edge, no cut of it need pass the
/// kernel's check: said as that, as [`passes_no_place_twice`] says it of a strip that was cut.
/// The crossing may lie past the target, so the words are of the strip that was to be cut. A
/// refusal in this crate's own words, and any other failure, stays as it is.
fn cut_failed(e: KernelError, body: &Body, record: &brep::Brep, chain: &Chain, rule: &Ruled, length: f64) -> KernelError {
    let RuledMode::Direction(along) = rule.mode else { return e };
    if matches!(e, KernelError::Invalid(_)) || halts(&e) {
        return e;
    }
    let (direction, tol) = ([along.x, along.y, along.z], on_tolerance(body, body));
    let passed = chain.edges.iter().find_map(|&edge| {
        let curve = crate::surface_ruled::base_curve(record, edge, true).ok()?;
        solidcore_ops::ruled_strip::passes_over_itself(&curve.knots, &curve.ctrl, direction, length, tol, 1)?.places.into_iter().next()
    });
    let Some([low, high]) = &passed else { return e };
    let how = format!("can't be cut at its target: {length:.6} mm long, to reach right past it, it would cross or cover itself");
    over_itself(&how, [low, high], "a nearer target")
}

/// Those of `places`, where edge `e` of `body` comes back over itself (the lower point first), that
/// `strip` reaches from below: it lies just below the upper point, clear of the edge.
fn reached_from_below(body: &Body, strip: &Body, e: usize, places: &[[[f64; 3]; 2]], tol: f64) -> Result<Vec<[[f64; 3]; 2]>> {
    let form = body.ops_body().ok_or_else(|| failed("Angle strip", "the body has no solidcore form"))?;
    let (ops, order) = &*form;
    let mut asked = Vec::new();
    let mut below = Vec::new();
    for place in places {
        let Some(p) = solidcore_ops::ruled_strip::below_the_return(*place, tol) else { continue };
        let near = ops.edge_closest_point(order, e, p).map_err(|e| failed("Angle strip", e.to_string()))?;
        if near.is_some_and(|c| c.distance > 2.0 * tol) {
            asked.push(*place);
            below.push(p);
        }
    }
    let faces: Vec<usize> = (0..strip.face_count()).collect();
    let found = strip.closest_to_points(&faces, &below)?;
    Ok(asked.into_iter().zip(found).filter(|(_, c)| c.as_ref().is_some_and(|c| c.distance <= tol)).map(|(place, _)| place).collect())
}

/// Refuses strips that meet off the edges they share ([`meets_off_shared`], [`meet`]): sewn to one
/// surface they would make a sheet that crosses or covers itself. Strips of different chains are
/// always asked, and refused where they only touch too ([`corners_touch`]), sewn on or alone: the
/// sheet would have a joint nobody picked. Strips of one chain are asked `along` a fixed
/// direction, where the chain may turn back beside itself as seen along it (at an angle each
/// leaves its own edge, and corners that cut them away are refused as they are built). Bodies
/// whose boxes are apart are not imprinted ([`crate::apart`]).
fn strips_apart(strips: &[Body], along: bool) -> Result<()> {
    for (i, a) in strips.iter().enumerate() {
        for b in strips.iter().skip(i + 1) {
            if crate::apart(a, b)? {
                continue;
            }
            if meet(a, None, b, None)? {
                return Err(KernelError::Invalid(
                    "the strips off two of the chains would cross each other: use a shorter distance or another angle, or extend them in features of their own".into(),
                ));
            }
            if corners_touch(a, b)? {
                return Err(KernelError::Invalid(
                    "the strips off two of the chains would touch each other: use another distance or another angle, or extend them in features of their own".into(),
                ));
            }
        }
        if along {
            clear_of_itself(a)?;
        }
    }
    Ok(())
}

/// Whether a corner of `a` or `b` lies on the other, within [`on_tolerance`]. Strips that touch
/// along any stretch of their sides have a corner at each end of it, and [`meet`] finds nothing
/// there: its imprint makes no edge where both already have one.
fn corners_touch(a: &Body, b: &Body) -> Result<bool> {
    for (one, other) in [(a, b), (b, a)] {
        let corners: Vec<[f64; 3]> = one.record().vertices.iter().map(|v| v.point).collect();
        let faces: Vec<usize> = (0..other.face_count()).collect();
        let tol = on_tolerance(one, other);
        if other.closest_to_points(&faces, &corners)?.into_iter().flatten().any(|c| c.distance <= tol) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The faces of `body`, each as a body of its own.
fn single_faces(body: &Body) -> Result<Vec<Body>> {
    (0..body.face_count()).map(|f| crate::surfaces::taken(body, body.record(), &[(f, false)])).collect()
}

/// Refuses `strip`, one chain's along a fixed direction, where one of its faces meets another
/// anywhere but along the edges they share.
fn clear_of_itself(strip: &Body) -> Result<()> {
    if strip.face_count() < 2 {
        return Ok(());
    }
    let r = strip.record();
    let faces = single_faces(strip)?;
    for (i, a) in faces.iter().enumerate() {
        for (j, b) in faces.iter().enumerate().skip(i + 1) {
            if crate::apart(a, b)? {
                continue;
            }
            let shared = shared_edges(r, i, j);
            let crosses = if shared.is_empty() { meet(a, None, b, None)? } else { meets_off_shared(a, strip, j, &shared, 0.0)? != Some(false) };
            if crosses {
                return Err(KernelError::Invalid(
                    "the strips off two of the edges would cross or cover each other along that direction: use another direction or a shorter distance".into(),
                ));
            }
        }
    }
    Ok(())
}

/// Refuses `strip`, along a fixed direction off `chain` (edges of `record`, `body`'s), where it
/// meets a face of `body` (`faces`: each on its own) anywhere but along the edges it stands on
/// ([`meets_off_shared`]).
fn clear_of_the_surface(body: &Body, record: &brep::Brep, faces: &[Body], chain: &Chain, strip: &Body) -> Result<()> {
    for (g, face) in faces.iter().enumerate() {
        if crate::apart(strip, face)? {
            continue;
        }
        let shared: Vec<usize> =
            chain.edges.iter().copied().filter(|e| record.edges.get(*e).is_some_and(|x| x.uses.iter().any(|u| u.face as usize == g))).collect();
        let crosses =
            if shared.is_empty() { meet(strip, None, body, Some(&[g]))? } else { meets_off_shared(strip, body, g, &shared, 0.0)? != Some(false) };
        if crosses {
            let at = face.point_inside_face(0)?;
            return Err(KernelError::Invalid(format!(
                "the strip along that direction would cross the surface's face at {at}: use another direction"
            )));
        }
    }
    Ok(())
}

/// How far, as a share of the body's size, the strip [`off_the_body`] builds to look at reaches
/// at most.
const PROBE_REACH: f64 = 0.05;

/// How many tolerances a probe's reach is kept above ([`off_the_body`]), so the point inside it
/// is clear of the edge it leaves.
const PROBE_CLEARANCE: f64 = 8.0;

/// How many times at most [`lies_however_short`] halves a strip that lies on the body, or does
/// not build (one folding sooner, on a tightly curved edge).
const PROBE_HALVINGS: usize = 8;

/// The plane a cut by `tool` stops an extension at, a point of it and its normal: a plane's own or
/// a flat face's. `None` for a curved face and for curves.
fn flat_target(tool: &SplitTool) -> Option<(Vec3, Vec3)> {
    match tool {
        SplitTool::Plane(plane) => Some((plane.origin, plane.normal())),
        SplitTool::Face { body, face } => match crate::surface_kind::face_surface(body, *face)? {
            crate::surface_kind::FaceSurface::Plane { normal, point } => Some((point, normal.vec())),
            _ => None,
        },
        _ => None,
    }
}

/// How far from `p` along the unit `along` the plane through a point with a normal lies: 0 where
/// it is behind, or never met.
fn run_to(p: Vec3, along: Vec3, (point, normal): (Vec3, Vec3)) -> f64 {
    let [p, along, point, normal] = [p, along, point, normal].map(|v| [v.x, v.y, v.z]);
    let run = solidcore_ops::lines::plane_crossing(p, along, point, normal);
    run.filter(|t| t.is_finite() && *t > 0.0).unwrap_or(0.0)
}

/// How far a law strip that goes as far as `limit` says runs from a point of its edge in a unit
/// direction: its distance, or to the plane its target lies in ([`flat_target`]). 0 where that is
/// not known before the cut: up to a curved face, curves or a whole body.
fn runs_for(limit: ExtendLimit<'_>) -> impl Fn(Vec3, Vec3) -> f64 {
    let (by, flat) = match limit {
        ExtendLimit::Distance(d) => (d, None),
        ExtendLimit::UpTo(tool) => (0.0, flat_target(tool)),
        _ => (0.0, None),
    };
    move |p, along| flat.map_or(by, |plane| run_to(p, along, plane))
}

/// Refuses a law strip off `chain` that would lie on a face of the body itself: off edges between
/// two faces, an angle that turns it onto the other face beside its edges (the top face the
/// reference and -90° on a box's top edge lays it on the side face below); along a fixed
/// direction, one that points back into the face it leaves. Such a strip is a
/// copy of that face, not an extension, and its stop up to a target could not tell its far edge
/// from the body's ([`keeps_far_edge`] skips edges that end on the body). A short strip, its
/// own length whatever the strip asked for (a strip shorter than the tolerance would find its
/// edge's faces beside every point of it), is built and a point inside each of its faces asked
/// whether it lies on the body, and shorter ones after it while it does ([`lies_however_short`]).
/// One that never builds proves nothing, and the strip asked for answers for itself.
///
/// Lying on the body however short it is does not make a strip a copy: where the body bends away
/// smoothly at the edge (a round off the top, a wall going over into an arc) the distance between
/// them shrinks with the square of the length, so a short strip only lies closer. So one whose
/// probes all lie on the body is refused only if its rulings also stay on a face beside the edge,
/// wherever they are beside it, to second order and as far as `length` says (how far the strip
/// asked for runs from a point of its edge in a direction, [`runs_for`]:
/// [`copies_a_face`]).
///
/// A face narrower than the probe reaches is passed over by it, so a strip `distance` long,
/// shorter than the probe, is asked itself the same way, within the body's own modelling
/// tolerance ([`Body::tolerance`]) and built as closely ([`law_strip_within`]). The point inside
/// it lies near its edge, where a strip that leaves the face at a small angle is still within the
/// tolerance of it: it lies on the face only where it would not have left it by its far edge
/// either ([`runs_along`]). It too is a copy only if its rulings stay on a face, by the same angle
/// and bend, read from nearer the edge.
fn off_the_body(
    body: &Body,
    picks: &LawChains,
    chain: &Chain,
    rule: &Ruled,
    length: impl Fn(Vec3, Vec3) -> f64,
    distance: Option<f64>,
) -> Result<()> {
    let longest = body.size().max(1e-6) * PROBE_REACH;
    let tol = far_tolerance(body.size(), longest);
    let on_a_face = |probe: &Body, _| -> Result<bool> {
        for f in 0..probe.face_count() {
            if body.face_at(probe.point_inside_face(f)?, tol).is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let copies = |within: f64| {
        let look = Look { clear: PROBE_CLEARANCE * within, within, reach: longest, tol };
        copies_a_face(body, &chain.at, &Ruled { distance: longest, ..*rule }, picks.beside.as_ref(), &length, look)
    };
    let (lies, reach) = lies_however_short(longest, tol, true, |r| law_strip(body, picks, chain, rule, r), on_a_face)?;
    let mut copy = lies && copies(tol)?;
    let near = body.tolerance();
    // The longest strip no probe has answered for: none was clear of the body, or the last one was.
    let open = if lies { longest } else { reach };
    if let Some(d) = distance.filter(|d| !copy && *d < open && d / 2.0 > PROBE_CLEARANCE * near) {
        let along_a_face = |strip: &Body, length: f64| -> Result<bool> {
            for f in 0..strip.face_count() {
                if runs_along(body, chain, strip.point_inside_face(f)?, length, near)? {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        let (lies, _) = lies_however_short(d, near, false, |r| law_strip_within(body, picks, chain, rule, r, near), along_a_face)?;
        copy = lies && copies(near)?;
    }
    if copy {
        let other = if matches!(rule.mode, RuledMode::Direction(_)) { "direction" } else { "angle or reference face" };
        return Err(KernelError::Invalid(format!("the Angle strip would lie on a face of the body beside the picked edges: use another {other}")));
    }
    Ok(())
}

/// Whether the strip `build` makes, `longest` long at first, lies on the body as `on_the_body`
/// reads it (given its length), and the length it was last built or tried at. A strip that lies
/// on it is halved and asked again, while its inside stays clear of its edge by more than `tol`:
/// a copy of the face beside its edges lies on it however short it is, where one that only runs
/// over another face farther off soon stops short of that. With `folds`, a strip that does not
/// build (it folds sooner, on a tightly curved edge) is halved the same way. Without, a shorter one
/// says nothing of the strip asked for, which may leave the face farther out: the search ends. A
/// strip that never builds lies on nothing.
fn lies_however_short(
    longest: f64,
    tol: f64,
    folds: bool,
    build: impl Fn(f64) -> Result<Body>,
    on_the_body: impl Fn(&Body, f64) -> Result<bool>,
) -> Result<(bool, f64)> {
    let mut reach = longest;
    let mut lies = false;
    for halved in 0..=PROBE_HALVINGS {
        match build(reach) {
            Ok(strip) => {
                lies = on_the_body(&strip, reach)?;
                if !lies {
                    break;
                }
            }
            // Stopped, or a defect: no answer about the body.
            Err(e) if halts(&e) || matches!(e, KernelError::Stopped(_)) => return Err(e),
            Err(_) if !(lies || folds) => break,
            Err(_) => {}
        }
        if halved == PROBE_HALVINGS || reach / 2.0 < PROBE_CLEARANCE * tol {
            break;
        }
        reach /= 2.0;
    }
    Ok((lies, reach))
}

/// Whether a law strip `length` long off `chain`, `p` a point inside it, runs along a face of
/// `body`: `p` lies within `tol` of the face, and so does the strip's far edge by what `p` has
/// risen off the face from the edges ([`solidcore_ops::ruled_strip::stays_along`]). The rulings
/// are straight and start on the edges, so a strip on the face whose far edge passes within `tol`
/// of the rulings' ends ([`law_strip_within`]) has risen no more than its share of `tol` at `p`.
fn runs_along(body: &Body, chain: &Chain, p: Vec3, length: f64, tol: f64) -> Result<bool> {
    let Some((off, face)) = body.face_and_dist_at(p, tol) else { return Ok(false) };
    let form = body.ops_body().ok_or_else(|| failed("Angle strip", "the body has no solidcore form"))?;
    let (ops, order) = &*form;
    let mut start: Option<(f64, Vec3)> = None;
    for &e in &chain.edges {
        let near = ops.edge_closest_point(order, e, [p.x, p.y, p.z]).map_err(|e| failed("Angle strip", e.to_string()))?;
        if let Some(c) = near.filter(|c| start.is_none_or(|(d, _)| c.distance < d)) {
            start = Some((c.distance, Vec3::new(c.point[0], c.point[1], c.point[2])));
        }
    }
    let Some((out, at)) = start else { return Ok(true) };
    let foot = body.point_lies_on_face(face, at, tol)?;
    Ok(solidcore_ops::ruled_strip::stays_along([off, out], at, foot, length, tol))
}

/// How a law extension's strips are ruled, as `opts` says: along its direction, else at its angle
/// to the surface ([`law_angle`]), with its corners and reference face. The distance is not read:
/// each strip built has its own ([`law_strip`]).
fn law_rulings(opts: &ExtendOptions) -> Result<Ruled> {
    if opts.direction.is_some() && opts.corners == RuledCorners::Round {
        return Err(KernelError::Invalid("strips along one direction meet at every corner: there is no corner to round".into()));
    }
    let mode = match opts.direction {
        Some(v) if !v.is_finite() => return Err(KernelError::Invalid("the Angle extension's direction is not finite".into())),
        Some(v) => RuledMode::Direction(v),
        None => law_angle(opts.angle)?,
    };
    Ok(Ruled { distance: 0.0, mode, flip: false, corners: opts.corners, face: opts.face, chain_side: None })
}

/// The rulings of a law extension at `angle` (0: tangent): the ruled surface measures its angle
/// from the face's normal, turned away from the face
/// ([`solidcore_ops::ruled_strip::ruling_angle`]).
fn law_angle(angle: f64) -> Result<RuledMode> {
    let angle = ruling_angle(angle).ok_or_else(|| KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()))?;
    Ok(RuledMode::Angle { angle, reference: None })
}

/// The law strip alone on the edges of `chain`, one of `picks`, `distance` long and ruled as
/// `rule` says ([`law_rulings`]), as its own surface body whose history is over `[body]`; a strip
/// that would fold over itself is refused. Where the rulings turn freely along an edge, the far
/// edge is a fair curve of the ruled surface, refined until it passes within [`far_tolerance`] of
/// the rulings' ends. The rule's face is the one beside the edges the angle is measured from
/// ([`ExtendOptions::face`]; `None`: as Surface › Ruled chooses, over all the picks).
fn law_strip(body: &Body, picks: &LawChains, chain: &Chain, rule: &Ruled, distance: f64) -> Result<Body> {
    law_strip_within(body, picks, chain, rule, distance, far_tolerance(body.size(), distance))
}

/// [`law_strip`] whose far edge passes within `tol` of the rulings' ends.
fn law_strip_within(body: &Body, picks: &LawChains, chain: &Chain, rule: &Ruled, distance: f64, tol: f64) -> Result<Body> {
    let branches = |e: KernelError| match e {
        KernelError::Invalid(m) if m.contains("chain") || m.contains("branch") || m.contains("loop") => {
            KernelError::Invalid(format!("an Angle extension takes chains of edges, open or closed: {m}"))
        }
        e => e,
    };
    crate::surface_ruled::ruled_surface_close(body, &chain.at, &Ruled { distance, ..*rule }, tol, picks.beside.as_ref()).map_err(branches)
}

/// The flat run-off of the picked edges by a distance or up to a target: for each chain of them
/// ([`picked_chains`]) the law strip at 0° off `body` as it is, all of them sewn to it at once,
/// so each is the strip it would be alone. Refused where one of them is, where two of them run
/// into each other or one runs into the surface ([`strip_meets_surface`]), or for any other limit.
fn flat_off_each_chain(body: &Body, at: &[Vec3], record: &brep::Brep, picked: &[(usize, usize)], limit: ExtendLimit) -> Result<Body> {
    let on: Vec<usize> = picked.iter().map(|(e, _)| *e).collect();
    let picks = law_chains(record, at, &on)?;
    let chains = &picks.chains;
    let flat = Ruled { distance: 0.0, mode: law_angle(0.0)?, flip: false, corners: RuledCorners::Mitre, face: None, chain_side: None };
    let strips = chains
        .iter()
        .map(|c| match limit {
            ExtendLimit::Distance(d) => law_strip(body, &picks, c, &flat, d),
            ExtendLimit::UpTo(tool) => law_strip_up_to(body, record, &picks, c, &flat, tool),
            _ => Err(KernelError::Invalid("only an extension by a distance or up to a face runs off flat in strips".into())),
        })
        .collect::<Result<Vec<_>>>()?;
    let boxes = strips.iter().map(|s| Ok(s.conservative_bounds()?.0.inflated(2.0 * s.tolerance()))).collect::<Result<Vec<_>>>()?;
    for (i, (a, a_box)) in strips.iter().zip(&boxes).enumerate() {
        for (b, b_box) in strips.iter().zip(&boxes).skip(i + 1) {
            if a_box.meets(b_box) && meet(a, None, b, None)? {
                return Err(KernelError::Invalid("the flat strips off the picked edges would run into each other".into()));
            }
        }
    }
    for (strip, chain) in strips.iter().zip(chains) {
        if strip_meets_surface(body, record, strip, &chain.edges)? {
            return Err(KernelError::Invalid("a flat strip off the picked edges would run into the surface".into()));
        }
    }
    sewn_to(body, &strips, chains.iter().map(|c| c.edges.len()).sum())
}

/// Whether `strip`, a flat run-off standing on `edges` of `body` (whose record is `r`), meets a face
/// of `body` anywhere but along those edges: a strip long enough runs through the sheet's opposite
/// bend. The strip's lines are tangent to the face they stand on. A line tangent to a cylinder, a
/// cone or a sphere meets it nowhere else, unless it lies on it, so those faces are not asked about
/// their own strip.
fn strip_meets_surface(body: &Body, r: &brep::Brep, strip: &Body, edges: &BTreeSet<usize>) -> Result<bool> {
    let mut under: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &e in edges {
        for u in &record_edge(r, e)?.uses {
            under.entry(u.face as usize).or_default().push(e);
        }
    }
    let others: Vec<usize> = (0..r.faces.len()).filter(|g| !under.contains_key(g)).collect();
    if !others.is_empty() && meet(strip, None, body, Some(&others))? {
        return Ok(true);
    }
    for (&g, shared) in &under {
        let touches_once = matches!(
            crate::face_surface(body, g),
            Some(crate::FaceSurface::Cylinder { .. } | crate::FaceSurface::Cone { .. } | crate::FaceSurface::Sphere { .. })
        );
        if !touches_once && meets_off_shared(strip, body, g, shared, 0.0)? != Some(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `strips` sewn to `body` along the `count` edges they stand on: one surface body whose history
/// is over `[body]`, the body's faces kept, the strips' faces as their own histories say. Strips
/// that do not sew along every picked edge, or sew along any other, are refused.
fn sewn_to(body: &Body, strips: &[Body], count: usize) -> Result<Body> {
    let r = body.record();
    let all: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, false)).collect();
    let c = Parts::of(r, &all)?.canonical()?;
    let kept = c
        .faces
        .iter()
        .map(|p| all.get(*p).map(|(f, _)| record::from_face(0, *f, Change::Kept)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| failed("sew", "a face of the surface is missing"))?;
    let mut pieces = vec![(c.brep, kept)];
    for strip in strips {
        pieces.push(strip_piece(strip)?);
    }
    let out = crate::surfaces::sheet_of(pieces, true, &[body])?;
    let faces: usize = strips.iter().map(Body::face_count).sum();
    let edges: usize = strips.iter().map(Body::edge_count).sum();
    if out.face_count() != body.face_count() + faces || out.edge_count() + count != body.edge_count() + edges {
        let why = if strips.len() > 1 {
            "the strips off the picked chains can't be sewn to the surface along the picked edges alone: use another distance, or extend them in features of their own"
        } else {
            "the extension can't be sewn to the surface along the picked edges"
        };
        return Err(KernelError::Invalid(why.into()));
    }
    Ok(out)
}

/// The law extension of the edges of `chain`, one of `picks`, by `distance`: its strip sewn on.
fn law(body: &Body, picks: &LawChains, chain: &Chain, rule: &Ruled, distance: f64) -> Result<Body> {
    let strip = law_strip(body, picks, chain, rule, distance)?;
    sewn_to(body, std::slice::from_ref(&strip), chain.edges.len())
}

/// How the search for a law strip's length reads its failure `e`
/// ([`solidcore_ops::ruled_strip::up_to_target`]): a strip that folds over itself, or whose
/// corners cut one of its strips away, is too long (naming no length); any other is not. Both
/// are this crate's own refusals ([`crate::surface_ruled`]): told by their words until they are
/// typed (#32938).
fn law_folds(e: &KernelError) -> Refused {
    match e {
        KernelError::Invalid(m) if m.contains("fold over itself") || m.contains("cut a strip away entirely") => Refused::TooLong { largest: None },
        _ => Refused::Other,
    }
}

/// The law strip off `chain`, one of `picks` (edges of `record`), up to a plane, a face or
/// sketch curves (swept along the sketch's normal, or their own `along`, as a natural extension
/// is cut by them): the strip built first a little past the least length that can reach the
/// target ([`first_length`]), at most [`REACH`] body sizes long, cut where the target meets it
/// keeping the piece on the edges. Not sewn: the caller sews it on, or keeps it alone. A
/// strip the target misses, wholly or in part (the piece kept still holds part of the strip's
/// far edge), is lengthened, and refused at the longest. Where the strip folds over itself (or
/// its corners cut one of its strips away), a shorter one is built
/// ([`solidcore_ops::ruled_strip::up_to_target`] picks the lengths): only a target the strip
/// reaches before it folds is accepted; one past the fold (or so near it the strip can't be
/// built) is refused as a fold.
fn law_strip_up_to(body: &Body, record: &brep::Brep, picks: &LawChains, chain: &Chain, rule: &Ruled, tool: &SplitTool) -> Result<Body> {
    let longest = body.size().max(1e-6) * REACH;
    let first = first_length(body, record, chain.edges.iter().copied(), toward_tool(tool), longest);
    law_strip_up_to_tools(body, record, picks, chain, rule, std::slice::from_ref(tool), first, longest).map(|(strip, _)| strip)
}

/// Cut a law strip back to the regions touching its starting edges. If all pieces
/// belong to those regions the tool missed: there is no removal whose history
/// could be composed with the split's.
fn cut_law_strip(strip: &Body, tool: &SplitTool, on_edges: &[Vec3], apart: &FarPoints) -> Result<Option<Body>> {
    let all: Vec<_> = (0..strip.face_count()).collect();
    let Some((split, _, _)) = crate::splitface::split_apart_if_crossed(strip, &all, tool, apart)? else { return Ok(None) };
    let (region, _) = crate::splitface::regions(&split, tool)?;
    let mut wanted = BTreeSet::new();
    for face in crate::surface_trim::exact_nearest_faces(&split, on_edges)? {
        let r = face.and_then(|f| region.get(f)).ok_or_else(|| failed("cut back", "no region at the start of the strip"))?;
        wanted.insert(*r);
    }
    let dropped: Vec<_> = region.iter().enumerate().filter_map(|(i, r)| (!wanted.contains(r)).then_some(i)).collect();
    if dropped.is_empty() {
        return Ok(None);
    }
    let trimmed = crate::surfaces::faces_taken_away(&split, &dropped)?;
    Ok(Some(crate::record::after(trimmed, &split, &crate::record::counts(&[strip]))))
}

/// What a target face has to part of `long`, a law strip of `body` alone or sewn to it: its corners
/// off the surface it starts on, from its edges there, by the points `on_edges`.
fn strip_apart(body: &Body, long: &Body, on_edges: &[Vec3]) -> Result<FarPoints> {
    let off = body.size().max(1e-6) * 1e-3;
    let mut far = Vec::new();
    for v in &long.record().vertices {
        let p = Vec3::new(v.point[0], v.point[1], v.point[2]);
        if body.faces_within(p, off)?.is_empty() {
            far.push(p);
        }
    }
    Ok(far_points(on_edges, &far))
}

/// [`law_strip_up_to`] with the strip built first `first` long, up to `reach` long, and cut by each of
/// `tools` in turn, keeping the piece on the edges: it stops where it first meets one of them. A tool that no
/// longer crosses the strip (another cut it shorter) cuts nothing; a strip one of them misses in
/// part, after all the cuts, is refused as [`law_strip_up_to`] refuses it. The strip alone, not yet
/// sewn to the surface. With the end the cuts made.
#[allow(clippy::too_many_arguments)]
fn law_strip_up_to_tools(
    body: &Body,
    record: &brep::Brep,
    picks: &LawChains,
    chain: &Chain,
    rule: &Ruled,
    tools: &[SplitTool],
    first: f64,
    reach: f64,
) -> Result<(Body, FarEnd)> {
    let on_edges = chain.edges.iter().map(|e| edge_middle(record, *e)).collect::<Result<Vec<_>>>()?;
    let missed = || KernelError::Invalid("the extension never reaches the face it extends up to (all along the edges)".into());
    // A strip too long for its corners (the mitres meet and cut a strip away) is shortened as a
    // folding one is: a shorter strip keeps that strip.
    let folds = law_folds;
    let mut reached = Vec::new();
    let mut split_failure = None;
    // The strip `length` long cut at the targets, or `None` where they miss it (wholly or in
    // part); `Err` with the fold's message where that strip folds.
    let attempt = |length: f64| -> Result<_> {
        let long = law_strip(body, picks, chain, rule, length)?;
        let counts = crate::record::counts(&[&long]);
        let mut cut = crate::boolean_record::operand(&long, 0, &counts);
        let faces = tools.iter().any(|t| matches!(t, SplitTool::Face { .. }));
        let apart = if faces { strip_apart(body, &long, &on_edges)? } else { far_points(&on_edges, &[]) };
        for tool in tools {
            // A round corner has no picked edge of its own: it is kept as joined to its strips.
            cut = match cut_law_strip(&cut, tool, &on_edges, &apart) {
                Ok(Some(next)) => crate::record::after(next, &cut, &counts),
                // One of several tools misses the strip: another cut it shorter.
                Ok(None) if tools.len() > 1 => cut,
                Ok(None) | Err(KernelError::Invalid(_)) => return Ok(None),
                // After a partial cut, a steep wave can fail to split the next trial strip.
                // Allow one more doubling, keeping the failure if no complete cut is found.
                Err(e) if !reached.is_empty() && split_failure.is_none() && e.wrapper_operation_failed() && !stopped() => {
                    split_failure = Some(e);
                    return Ok(None);
                }
                Err(e) => return Err(cut_failed(e, body, record, chain, rule, length)),
            };
        }
        let tol = far_tolerance(body.size(), length);
        if keeps_far_edge(body, &long, None, &cut, tol)? {
            if matches!(tools, [SplitTool::Face { .. }]) {
                remember_cut(&cut, &mut reached)?;
            }
            return Ok(None);
        }
        Ok(Some((long, cut, tol)))
    };
    let folded = || KernelError::Invalid("the strip would fold over itself before it reaches the face it extends up to: use a smaller angle".into());
    let (long, cut, tol) = match solidcore_ops::ruled_strip::up_to_target(first, reach, attempt, folds)? {
        Reach::Cut(cut) => cut,
        Reach::Missed => return Err(split_failure.unwrap_or_else(missed)),
        Reach::Folded => return Err(split_failure.unwrap_or_else(folded)),
    };
    // During bisection the length search treats any error as a fold. Check the
    // winning cut here so that losing part of the target keeps its own refusal.
    check_cut_coverage(&long, &cut, tools, &reached, tol)?;
    let end = FarEnd { edges: cut_edges(&cut), on: cut.clone() };
    Ok((crate::record::after(cut, &long, &crate::record::counts(&[body])), end))
}

/// The law extension of the edges of `chain`, one of `picks` (edges of `record`), up to a whole body: the
/// strip built first a little past the least length that can reach `target`'s bounds
/// ([`first_length`]), lengthened where the body misses part of it, at most long enough to pass
/// the whole of `target` ([`reach_of`]), and sewn to the surface,
/// then stopped where it first runs into the body's faces as they are, never extended
/// ([`crate::surface_trim::stop_extension`], as a natural extension up to a body is), keeping the
/// pieces the surface's own faces lie in. The surface itself is never cut (the stop cuts only
/// what the extension added). A strip part of which never meets the body, or that runs on past a
/// side of it, is refused, as the stop refuses it. Where the long strip folds over itself (or its
/// corners cut one of its strips away), a shorter one is built
/// ([`solidcore_ops::ruled_strip::up_to_target`]): only a body the strip reaches before it folds
/// is accepted. Where no strip that was built meets the body all along (a body smaller than the
/// extension, the long strip folding or not), the longest of them that the body missed in part is
/// cut by the surfaces of the faces it meets first, extended ([`law_past_the_body`]), never a
/// longer one that folds.
fn law_up_to_body(
    body: &Body,
    record: &brep::Brep,
    picks: &LawChains,
    chain: &Chain,
    rule: &Ruled,
    (target, beside): (&Body, Beside),
) -> Result<(Body, StoppedBy)> {
    let reach = reach_of(body, &chain.at, target)?;
    let first = first_length(body, record, chain.edges.iter().copied(), toward_body(target), reach);
    let inside = inside_points(body)?;
    let folds = law_folds;
    // The extension `length` long stopped at the body, or `None` where part of it never meets
    // the body (a shorter strip may still reach it before folding: the stop says which).
    let missed_by = |e: &KernelError| matches!(e, KernelError::Invalid(m) if m.contains("never meets the body"));
    // The stop's own refusal of a strip that was built (it runs on past a side of the body, or
    // the body cuts the surface), or an internal failure building one, the first internal
    // failure over any other ([`noted`]): the search takes any failure as a fold while it
    // lengthens a strip again, and this says why instead.
    let mut refused = None;
    // The longest strip that was built and that the body missed in part.
    let mut longest_missed: Option<f64> = None;
    let attempt = |length: f64| -> Result<Option<Body>> {
        let long = law(body, picks, chain, rule, length).map_err(|e| noted(&mut refused, e, false))?;
        // a strip's far edge is no edge of the surface moved
        match crate::surface_trim::stop_extension(&long, &BTreeSet::new(), body, &inside, target) {
            Ok(cut) => Ok(Some(crate::record::after(cut, &long, &crate::record::counts(&[body])))),
            Err(e) if missed_by(&e) => {
                longest_missed = Some(longest_missed.map_or(length, |l| l.max(length)));
                Ok(None)
            }
            Err(e) => Err(noted(&mut refused, cut_failed(e, body, record, chain, rule, length), true)),
        }
    };
    let found = solidcore_ops::ruled_strip::up_to_target(first, reach, attempt, folds)?;
    // Missed, or folded past a strip the body missed in part, the stop refusing none.
    let short = matches!(found, Reach::Missed | Reach::Folded) && refused.is_none();
    match (reached_body(found, refused), longest_missed) {
        (Ok(cut), _) => Ok(alone(cut)),
        (Err(missed), Some(length)) if short => law_past_the_body(body, record, picks, chain, rule, (target, beside), length, &inside, missed),
        (Err(e), _) => Err(e),
    }
}

/// A law extension up to a whole body smaller than it ([`law_up_to_body`] found part of the strip
/// that never meets it): the strip `reach` long (one that was built and that the body missed in
/// part, so short of any fold), sewn to the surface, meets the target first on
/// some faces, or passes a surface body beside some; of those whose surfaces pass the surface
/// by ([`stopping_faces`]), the strip is cut by the surfaces, each extended, as up to one face,
/// and sewn to the surface ([`law_strip_up_to_tools`]). With those faces. `missed` (the search's miss
/// or fold) is told where the strip can't be built or meets no face from in front. Refused, as [`past_the_body`]
/// refuses it, where the cut does not end on those faces where the strip meets them.
#[allow(clippy::too_many_arguments)]
fn law_past_the_body(
    body: &Body,
    record: &brep::Brep,
    picks: &LawChains,
    chain: &Chain,
    rule: &Ruled,
    (target, beside): (&Body, Beside),
    reach: f64,
    inside: &[Vec3],
    missed: KernelError,
) -> Result<(Body, StoppedBy)> {
    let Ok(long) = law(body, picks, chain, rule, reach) else { return Err(missed) };
    let on_edges = chain.edges.iter().map(|e| edge_middle(record, *e)).collect::<Result<Vec<_>>>()?;
    let apart = strip_apart(body, &long, &on_edges)?;
    let stops = stopping_faces(body, &long, (inside, &apart), (target, beside), missed)?;
    let tools: Vec<SplitTool> = stops.kept.iter().map(|(face, _)| SplitTool::Face { body: target, face: *face }).collect();
    // Already sewn to the surface.
    let (cut, end) = law_strip_up_to_tools(body, record, picks, chain, rule, &tools, reach, reach).map_err(|e| match e {
        KernelError::Invalid(m) if m.contains("never reaches") => runs_past_the_body(),
        e => e,
    })?;
    let out = sewn_to(body, std::slice::from_ref(&cut), chain.edges.len())?;
    ends_where_it_should(body, (&long, &apart), (&out, &end), target, &stops)?;
    Ok((out, stops.at(end)))
}

/// `e`, a failure of a law strip up to a body (`stopped`: the stop's, else building the strip),
/// noted in `refused` ([`kept_refusal`]) unless it is a strip that could not be built short of
/// an internal failure: one so near its fold it can't be built is a fold
/// ([`solidcore_ops::ruled_strip::up_to_target`]), never told.
fn noted(refused: &mut Option<KernelError>, e: KernelError, stopped: bool) -> KernelError {
    if stopped || matches!(e, KernelError::Internal(_)) {
        *refused = kept_refusal(refused.take(), &e);
    }
    e
}

/// The stop's refusal kept of `saved` and a new one `e`: the first internal failure, else the
/// first refusal ([`law_up_to_body`]).
fn kept_refusal(saved: Option<KernelError>, e: &KernelError) -> Option<KernelError> {
    match saved {
        Some(s @ KernelError::Internal(_)) => Some(s),
        Some(s) if !matches!(e, KernelError::Internal(_)) => Some(s),
        _ => Some(e.clone()),
    }
}

/// What a law extension up to a whole body comes to ([`law_up_to_body`]): the strip cut, a miss,
/// or a fold, unless the stop refused a strip it was given (`refused`), whose reason is told. A
/// strip found later still stands over a refusal of a longer one (a strip that ran on past a
/// side of the body); an internal failure of the stop is never hidden by one.
fn reached_body<T>(reach: Reach<T>, refused: Option<KernelError>) -> Result<T> {
    match (reach, refused) {
        (_, Some(e @ KernelError::Internal(_))) => Err(e),
        (Reach::Cut(cut), _) => Ok(cut),
        (_, Some(e)) => Err(e),
        (Reach::Missed, None) => Err(missed_the_body()),
        (Reach::Folded, None) => {
            Err(KernelError::Invalid("the strip would fold over itself before it reaches the body it extends up to: use a smaller angle".into()))
        }
    }
}

/// Only free edges created by the split mark where a partial cut reached the target.
/// The history is still relative to the uncut trial, so it excludes the starting
/// edges, sides and surviving pieces of the far edge.
fn remember_cut(cut: &Body, points: &mut Vec<[f64; 3]>) -> Result<()> {
    let history = cut.history().ok_or_else(|| failed("cut back", "the cut has no history"))?;
    for (edge, source) in cut.record().edges.iter().zip(&history.edges) {
        if edge.uses.len() != 1 || !source.origins.is_empty() {
            continue;
        }
        let curve = ExactCurve::read(edge.parameters()).map_err(|err| failed("cut back", err.to_string()))?;
        // A narrow crest can meet the trial boundary very near either end of a long cut.
        for fraction in [0.001, 0.5, 0.999] {
            let (p, _) = curve.at(edge.interval, fraction).ok_or_else(|| failed("cut back", "cannot evaluate the cut edge"))?;
            points.push(p.into());
        }
    }
    Ok(())
}

/// A longer curvature extension can bend away from a shorter one. Only the extra
/// distance introduced by trimming the longer strip can indicate lost coverage.
/// Use the same length tolerance as the far-edge test, independent of sheet area.
fn check_cut_coverage(long: &Body, cut: &Body, tools: &[SplitTool], points: &[[f64; 3]], tol: f64) -> Result<()> {
    let [SplitTool::Face { body: target, face }] = tools else { return Ok(()) };
    if points.is_empty() {
        return Ok(());
    }
    let distances = |b: &Body| b.closest_to_points(&(0..b.face_count()).collect::<Vec<_>>(), points);
    let trimmed = distances(cut)?;
    let untrimmed = distances(long)?;
    let missed = || KernelError::Invalid("the extension misses part of the target face reached by a shorter extension".into());
    let unknown = || failed("cut back", "cannot measure the distance to a previous cut");
    let on_strip = on_tolerance(long, cut);
    let mut moved = Vec::new();
    for (kept, whole) in trimmed.into_iter().zip(untrimmed) {
        let (kept, whole) = (kept.ok_or_else(unknown)?, whole.ok_or_else(unknown)?);
        if kept.distance - whole.distance > tol {
            if whole.distance <= on_strip {
                return Err(missed());
            }
            // The strip moved. At an oblique crossing its normal foot can now
            // lie beyond the trim. The nearest retained point must then be
            // on the target, too, for the cut to have followed the crossing.
            moved.push(kept.to);
        }
    }
    if !moved.is_empty() {
        let history = cut.history().ok_or_else(|| failed("cut back", "the cut has no history"))?;
        let made: Vec<usize> = (cut.record().edges.iter().zip(&history.edges).enumerate())
            .filter(|(_, (edge, source))| edge.uses.len() == 1 && source.origins.is_empty())
            .map(|(i, _)| i)
            .collect();
        let border: Vec<usize> = (target.record().edges.iter().enumerate())
            .filter(|(_, edge)| edge.uses.iter().any(|u| u.face as usize == *face))
            .map(|(i, _)| i)
            .collect();
        let hits = target.closest_to_points(&[*face], &moved)?;
        for (to, hit) in moved.iter().zip(hits) {
            let hit = hit.ok_or_else(unknown)?;
            if hit.distance <= tol {
                continue;
            }
            let near = |b: &Body, edges: &[usize], p: [f64; 3]| -> Result<bool> {
                Ok(!edges.is_empty() && b.closest_to_point(&[], edges, p)?.is_some_and(|c| c.distance <= tol))
            };
            if !near(target, &border, hit.to)? || !near(cut, &made, *to)? {
                return Err(missed());
            }
        }
    }
    Ok(())
}

/// A wave can cut away both ends and the middle of a far edge yet leave short pieces
/// between them. Follow every surviving piece through all cuts back to `long`, before
/// composing the history with the original sheet. Only free edges with both vertices
/// off the original face, and away from the ends its face starts from ([`start_ends`]),
/// can be far edges. A law strip (`grown` absent) stands on the sheet along its near
/// edges alone and has no sides carried over from the sheet: its far edge may end on
/// any face, the one it leaves included (across a slot), so only those ends count (#38955).
/// A moved side that ends on the side beside it has an end on the face: [`sides_ending_on`]
/// finds it and the caller asks.
///
/// A side of a face grown at two opposite sides runs from one extension's far end to
/// the other's, both ends off the sheet, along that side as it was ([`continues_side`]).
/// It is no far edge at any length, and the cut keeps it (#36215).
fn keeps_far_edge(body: &Body, long: &Body, grown: Option<&GrownPast>, cut: &Body, tol: f64) -> Result<bool> {
    let history = cut.history().ok_or_else(|| failed("cut back", "the cut has no history"))?;
    let origins = grown.map(|_| face_origins(long)).transpose()?;
    let r = long.record();
    let surviving: BTreeSet<_> = history
        .edges
        .iter()
        .flat_map(|piece| &piece.origins)
        .filter_map(|source| match source {
            crate::history::EdgeOrigin::Edge { operand: 0, edge } => Some(*edge),
            _ => None,
        })
        .collect();
    let mut starts = BTreeMap::<usize, Vec<[Vec3; 2]>>::new();
    let mut far = BTreeMap::<usize, Vec<usize>>::new();
    for (edge, e) in r.edges.iter().enumerate() {
        let [u] = e.uses.as_slice() else { continue };
        let was = origins.as_ref().and_then(|faces| faces.get(u.face as usize)).copied();
        if let Some(grown) = grown
            && !was.is_some_and(|f| grown.contains_key(&f))
        {
            continue;
        }
        let near: &Vec<[Vec3; 2]> = match starts.entry(u.face as usize) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => new.insert(start_ends(body, long, u.face as usize, was)?),
        };
        let on_sheet = |v: u32| -> Result<bool> {
            let w = r.vertices.get(v as usize).ok_or_else(|| failed("cut back", format!("no vertex {v}")))?;
            let p: Vec3 = w.point.into();
            if near.iter().flatten().any(|q| q.dist(p) <= tol) {
                return Ok(true);
            }
            let Some(face) = was else { return Ok(false) };
            Ok(body.faces_within(p, tol)?.iter().any(|(f, _)| *f == face))
        };
        let [a, b] = e.vertices;
        if on_sheet(a)? || on_sheet(b)? {
            continue;
        }
        if let Some(face) = was
            && continues_side(body, face, long, edge, tol)?
        {
            continue;
        }
        if surviving.contains(&edge) {
            return Ok(true);
        }
        far.entry(u.face as usize).or_default().push(edge);
    }
    // A split can misattribute a surviving piece to another edge of `long` (or
    // drop all edge origins). When edge origins are present, an edge with empty
    // origins is newly created by the target cut and must not be mistaken for a
    // surviving far edge when the target sits just inside the search cap.
    let on_far_tol = on_tolerance(long, cut).min(tol);
    let vertex = |v: u32| cut.record().vertices.get(v as usize).map(|w| w.point).ok_or_else(|| failed("cut back", "missing boundary vertex"));
    for (i, piece) in cut.record().edges.iter().enumerate() {
        let [u] = piece.uses.as_slice() else { continue };
        if !surviving.is_empty() && history.edges.get(i).is_none_or(|e| e.origins.is_empty()) {
            continue;
        }
        let Some(face) = history.faces.get(u.face as usize) else { continue };
        for origin in &face.origins {
            let FaceOrigin::Face { operand: 0, face } = origin else { continue };
            let Some(edges) = far.get(face) else { continue };
            let on_far = |p| -> Result<bool> { Ok(long.closest_to_point(&[], edges, p)?.is_some_and(|c| c.distance <= on_far_tol)) };
            let [a, b] = piece.vertices;
            if on_far(vertex(a)?)? && on_far(vertex(b)?)? && on_far(edge_middle(cut.record(), i)?.into())? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The ends of the edges of `body` that face `f` of `long` starts from: the picked edges a law
/// strip's face stands on, or, for an extension of face `was`, that face's own edges. An edge
/// sewn over a gap may lie off the face by more than the far edge is told by.
fn start_ends(body: &Body, long: &Body, f: usize, was: Option<usize>) -> Result<Vec<[Vec3; 2]>> {
    let r = body.record();
    let edges: Vec<usize> = match was {
        Some(face) => {
            let own = |e: &brep::Edge| e.uses.iter().any(|u| u.face as usize == face);
            r.edges.iter().enumerate().filter(|(_, e)| own(e)).map(|(i, _)| i).collect()
        }
        None => {
            let made = long.history().and_then(|h| h.faces.get(f)).ok_or_else(|| failed("cut back", "the strip has no history"))?;
            made.origins
                .iter()
                .filter_map(|o| match o {
                    FaceOrigin::Edge { operand: 0, edge } => Some(*edge),
                    _ => None,
                })
                .collect()
        }
    };
    edges.into_iter().map(|e| edge_ends(r, e)).collect()
}

/// The first of `points` that `refused` answers yes for; its error ends the search.
fn first_refused(points: &[Vec3], refused: impl Fn(Vec3) -> Result<bool>) -> Result<Option<Vec3>> {
    for p in points {
        if refused(*p)? {
            return Ok(Some(*p));
        }
    }
    Ok(None)
}

pub(crate) fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib extend: {what}"), e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surfaces::nearest_record_edge;
    use crate::{measure, patch_region};
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};
    use solidcraft_geom::bspline::NurbsSurface;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};

    /// Both rims of a tube of radius 5 and height 10 extended by 2 at once, picked away from its seam:
    /// each rim is a closed edge, still there once the other is extended. 14 high, 2π·5 round.
    #[test]
    fn both_rims_of_a_tube_extend_at_once() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        for at in [[10.0, 0.0], [0.0, 10.0]] {
            let at = at.map(|z| Vec3::new(-5.0, 0.0, z));
            for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
                let out = extend_surface(&tube, &at, &with(mode, ExtendLimit::Distance(2.0), true)).unwrap();
                assert!(rel(area(&out), 140.0 * PI) < 1e-7, "{mode:?}: {}", area(&out));
            }
        }
    }

    /// The neighbouring piece's conversion for the join keeps its errors, as
    /// [`a_kernel_defect_joining_the_edges_is_internal`] keeps the join's: a kernel defect
    /// converting it stays [`KernelError::Internal`], a refusal to take it fails the extension;
    /// neither is the crease, since the join never ran.
    #[test]
    fn a_piece_the_kernel_cannot_convert_is_no_crease() {
        for (internal, defect) in [(true, true), (false, false)] {
            let mut piece = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
            piece.ops =
                std::sync::Arc::new(crate::form_cell::FormCell::refused_for(crate::body::OpsRefusal { why: "test refusal".into(), internal }));
            match joined_in(&piece, &[0]) {
                Err(KernelError::Internal(m)) if defect => assert!(m.contains("test refusal"), "{m}"),
                Err(KernelError::Failed(m)) if !defect => assert!(m.contains("test refusal"), "{m}"),
                other => panic!("internal {internal}: {:?}", other.err()),
            }
        }
    }

    /// A kernel defect while joining the edges beside the extension stays
    /// [`KernelError::Internal`]; a cancelled or out-of-fuel join is [`KernelError::Stopped`], and a
    /// re-entered one fails the extension; a refusal, the edges turning there, is the crease.
    #[test]
    fn a_kernel_defect_joining_the_edges_is_internal() {
        assert!(matches!(
            join_refusal(solidcore_ops::Error::Internal("boom".into())),
            Err(KernelError::Internal(m)) if m.contains("boom")
        ));
        for stop in [solidcore_ops::Error::Cancelled, solidcore_ops::Error::OutOfFuel { op: "join_edges_at", spent: 11, limit: 10 }] {
            assert!(matches!(join_refusal(stop), Err(KernelError::Stopped(_))));
        }
        assert!(matches!(join_refusal(solidcore_ops::Error::Reentered), Err(KernelError::Failed(_))));
        assert_eq!(join_refusal(solidcore_ops::Error::Unsupported("turns")), Ok(()));
    }

    /// Where a tube's seam meets its rim, (5, 0, 10), both edges are at no distance: the pick
    /// takes the rim, whichever comes first (the seam has the same face on both sides, #41013), and
    /// is moved to the rim's middle, half a turn round at (-5, 0, 10).
    #[test]
    fn a_pick_where_a_seam_meets_its_rim_is_moved_onto_the_rim() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let mut record = crate::native::brep_record(&tube).unwrap();
        let corner = Vec3::new(5.0, 0.0, 10.0);
        for _ in 0..2 {
            let ends_there = |e: &brep::Edge| {
                let c = ExactCurve::read(e.parameters()).unwrap();
                e.interval.into_iter().any(|t| c.point(t).unwrap().dist(corner) < 1e-9)
            };
            let rim = record.edges.iter().position(|e| ends_there(e) && e.uses.len() == 1);
            let taken = nearest_rim_edge(&record, corner, tube.size() * 0.05 + 1e-6).map(|(_, i)| i);
            assert!(rim.is_some());
            assert_eq!(taken, rim);
            let moved = off_seams(&record, tube.size(), &[corner]).unwrap();
            assert!(moved[0].dist(Vec3::new(-5.0, 0.0, 10.0)) < 1e-9, "{moved:?}");
            crate::surfaces::list_edges_backwards(&mut record);
        }
    }

    /// A sheet 20 wide (x) and 40 high (z), 800 mm^2, one edge extended by 5: a side edge gives
    /// 25 × 40 = 1000, the top or bottom 20 × 45 = 900. A point on an edge picks that edge however
    /// near its end it lies, nearer than half of a 32nd of the edge (#37541).
    #[test]
    fn a_pick_near_the_end_of_an_edge_takes_the_edge_it_lies_on() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[line], 0.0, 40.0).unwrap();
        let picks = [
            ([20.0, 0.0, 20.0], 1000.0),
            ([20.0, 0.0, 0.5], 1000.0),
            ([20.0, 0.0, 0.3], 1000.0),
            ([0.0, 0.0, 39.7], 1000.0),
            ([0.2, 0.0, 0.0], 900.0),
            ([0.2, 0.0, 40.0], 900.0),
        ];
        for ([x, y, z], want) in picks {
            for neighbours in [true, false] {
                let opts = with(ExtendMode::Natural, ExtendLimit::Distance(5.0), neighbours);
                let out = extend_surface(&sheet, &[Vec3::new(x, y, z)], &opts).unwrap();
                assert!(rel(area(&out), want) < 1e-9, "({x}, {y}, {z}), neighbours {neighbours}: {}", area(&out));
            }
        }
    }

    /// A pick along the middle of a tube's seam stays there, though an outline edge ends at it.
    #[test]
    fn a_pick_along_a_seam_stays_where_an_outline_edge_ends_on_it() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let mut record = crate::native::brep_record(&tube).unwrap();
        let mid = Vec3::new(5.0, 0.0, 5.0);
        assert_eq!(off_seams(&record, tube.size(), &[mid]).unwrap(), vec![mid]);
        // Another sheet's outline edge ending at the seam's middle (only its curve and use matter).
        let mut fin = record.edges.iter().find(|e| on_an_outline(e)).unwrap().clone();
        fin.curve = brep::Curve::Line { start: [5.0, 0.0, 5.0], end: [8.0, 0.0, 5.0] };
        fin.nurbs = None;
        fin.interval = [0.0, 1.0];
        record.edges.push(fin);
        assert_eq!(off_seams(&record, tube.size(), &[mid]).unwrap(), vec![mid]);
    }

    /// A tube of radius 5 about z, 10 high, its seam at x = 5.
    fn tube() -> Body {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap()
    }

    /// Several picks on one edge extend it once (#41769), as one pick does: a tube of radius 5,
    /// 10 high, by 3 at its top rim is 13 high, 2π·5·13; half of it, whose rim is no closed
    /// edge, 2π·5·13 / 2. Each pick more used to extend the edge again.
    #[test]
    fn picks_on_one_edge_extend_it_once() {
        for (sweep, want) in [(2.0 * PI, 130.0 * PI), (PI, 65.0 * PI)] {
            let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep }];
            let wall = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
            let rim = [Vec3::new(0.0, 5.0, 10.0), Vec3::new(3.0, 4.0, 10.0), Vec3::new(-3.0, 4.0, 10.0)];
            for picks in [&rim[..1], &rim[..]] {
                let out = extend_surface(&wall, picks, &natural(3.0)).unwrap();
                assert!(rel(area(&out), want) < 1e-9, "{} picks: {} for {want}", picks.len(), area(&out));
            }
        }
    }

    /// A tube of radius 10 trimmed by the plane z = 20 - 0.3 (x cos a + y sin a), its slanted rim
    /// extended by 2 (#41769). The rim is one ellipse: which way `a` the plane leans turns the
    /// tube round, no more, so every direction gives the same, whichever part of the rim is
    /// picked, also two picks on it: 400π for the tube, and 2 L for the band (L the ellipse's
    /// length, 10 ∫ √(1 + 0.09 cos² t) dt round it; a closed band between parallel curves on a
    /// cylinder has no more). The rim, stored in two pieces but for the plane leaning to -X, is
    /// one edge then, and the face is still the tube's.
    #[test]
    fn a_tube_trimmed_at_a_slant_extends_at_its_rim_whichever_way_it_leans() {
        let n = 256;
        let length = (0..n).map(|i| (1.0 + 0.09 * (2.0 * PI * f64::from(i) / f64::from(n)).det_cos().det_powi(2)).sqrt()).sum::<f64>() * 20.0 * PI
            / f64::from(n);
        let want = 400.0 * PI + 2.0 * length;
        assert!((want - 1385.08).abs() < 5e-3, "{want}");
        for lean in [0.0f64, 90.0, 180.0, 270.0, 37.0] {
            let (sin, cos) = lean.to_radians().det_sin_cos();
            let trimmed = tube_cut_at_a_slant(lean);
            let on_rim = |turn: f64| {
                let (y, x) = turn.to_radians().det_sin_cos();
                Vec3::new(10.0 * x, 10.0 * y, 20.0 - 3.0 * (x * cos + y * sin))
            };
            for picks in [vec![on_rim(30.0)], vec![on_rim(200.0)], vec![on_rim(100.0), on_rim(280.0)]] {
                for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
                    let what = format!("leaning {lean}, {} picks from {:?}, {mode:?}", picks.len(), picks[0]);
                    let out =
                        extend_surface(&trimmed, &picks, &with(mode, ExtendLimit::Distance(2.0), true)).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(rel(area(&out), want) < 1e-6, "{what}: {} for {want}", area(&out));
                    assert_eq!((out.face_count(), edges(&out)), (1, 3), "{what}");
                    let history = out.history().unwrap_or_else(|| panic!("{what}: no history"));
                    assert_eq!(history.faces[0].origins, [FaceOrigin::Face { operand: 0, face: 0 }], "{what}");
                }
            }
        }
    }

    /// The tube of [`a_tube_trimmed_at_a_slant_extends_at_its_rim_whichever_way_it_leans`], its plane
    /// leaning to `lean` degrees.
    fn tube_cut_at_a_slant(lean: f64) -> Body {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 30.0).unwrap();
        let (sin, cos) = lean.to_radians().det_sin_cos();
        let l = 1.09f64.sqrt();
        let slant = Plane { origin: Vec3::new(0.0, 0.0, 20.0), x: Vec3::new(-sin, cos, 0.0), y: Vec3::new(-cos / l, -sin / l, 0.3 / l) };
        let trimmed = crate::trim_keep(&tube, &SplitTool::Plane(slant), TrimKeep::Regions(&[Vec3::new(0.0, 10.0, 2.0)])).unwrap();
        assert!(rel(area(&trimmed), 400.0 * PI) < 1e-9);
        trimmed
    }

    /// The same tube's slanted rim pulled back 2 is the tube less the same band, 400π - 2 L, where
    /// the rim is one edge. Where it is stored in two pieces it is refused, one picked or both, as
    /// any piece of a curve is: only a growth takes the whole rim for it.
    #[test]
    fn a_slanted_tube_rim_is_pulled_back_only_where_it_is_one_edge() {
        let n = 256;
        let length = (0..n).map(|i| (1.0 + 0.09 * (2.0 * PI * f64::from(i) / f64::from(n)).det_cos().det_powi(2)).sqrt()).sum::<f64>() * 20.0 * PI
            / f64::from(n);
        let want = 400.0 * PI - 2.0 * length;
        // the edges of the rim, by their middles: all but the seam and the bottom
        let rim = |b: &Body| -> Vec<Vec3> { (0..edges(b)).map(|e| edge_middle(b.record(), e).unwrap()).filter(|p| p.z > 12.0).collect() };
        // leaning to -X the ellipse starts at the seam
        let trimmed = tube_cut_at_a_slant(180.0);
        let picks = rim(&trimmed);
        assert_eq!(picks.len(), 1);
        let small = extend_surface(&trimmed, &picks, &natural(-2.0)).unwrap();
        assert!(rel(area(&small), want) < 1e-6, "{} for {want}", area(&small));
        let trimmed = tube_cut_at_a_slant(90.0);
        let picks = rim(&trimmed);
        assert_eq!(picks.len(), 2);
        let e = extend_surface(&trimmed, &picks[..1], &natural(-2.0)).unwrap_err().to_string();
        assert!(e.contains("one piece of a curve"), "{e}");
        let e = extend_surface(&trimmed, &picks, &natural(-2.0)).unwrap_err().to_string();
        assert!(e.contains("one piece of a curve"), "{e}");
    }

    /// A pick no farther from a tube's seam than from its rim, at their corner or a little below
    /// or above it, extends the rim (#37398): it is read half a turn round, at x = -5. By 3 the
    /// tube is 13 high, by 2 at both rims 14, up to z = 15 it is 15: 2π·5 times each.
    #[test]
    fn a_pick_on_a_seam_by_a_rim_extends_the_rim() {
        let tube = tube();
        let r = tube.record();
        let top = (0..r.edges.len()).find(|&i| on_an_outline(&r.edges[i]) && edge_middle(r, i).unwrap().z > 5.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::Z).unwrap());
        for z in [10.0, 9.99, 10.01] {
            let at = [Vec3::new(5.0, 0.0, z)];
            let read = past_seams(&tube, &at).unwrap();
            assert!(read[0].dist(Vec3::new(-5.0, 0.0, 10.0)) < 1e-9, "{z}: {}", read[0]);
            for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
                let (out, ..) = continued(&tube, &at, &[], 3.0, mode, true).unwrap();
                assert!(rel(area(&out), 130.0 * PI) < 1e-7, "{mode:?} {z}: {}", area(&out));
            }
            let both = [at[0], Vec3::new(5.0, 0.0, 10.0 - z)];
            let (out, ..) = continued(&tube, &both, &[], 2.0, ExtendMode::Natural, true).unwrap();
            assert!(rel(area(&out), 140.0 * PI) < 1e-7, "both {z}: {}", area(&out));
            let out = up_to(&tube, &at, &[(top, 0)], &tool, ExtendMode::Natural, None).unwrap();
            assert!(rel(area(&out), 150.0 * PI) < 1e-7, "up to {z}: {}", area(&out));
        }
    }

    /// A tube cut by the plane z = 10 + x: its top is the half circle on x > 0, in two pieces that
    /// meet at the seam, and an arc of an ellipse. A pick at the seam's end, or a little below it,
    /// is read inside one of the two pieces. One on a piece, however near the seam, or at a corner
    /// away from the seam stays, as every pick on a sheet with no seam does.
    #[test]
    fn a_pick_by_a_seam_is_read_on_a_rim_in_two_pieces_and_no_other_moves() {
        let slant = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 10.0), Vec3::new(-1.0, 0.0, 1.0)).unwrap());
        let cut = crate::trim(&tube(), &slant, Vec3::new(5.0, 0.0, 1.0)).unwrap();
        assert_eq!((cut.face_count(), edges(&cut)), (1, 5), "the seam, the bottom rim, two arcs and the cut");
        for z in [10.0, 9.99] {
            let p = past_seams(&cut, &[Vec3::new(5.0, 0.0, z)]).unwrap()[0];
            assert!((p.z - 10.0).abs() < 1e-9 && p.x > 0.5 && p.y.abs() > 0.5, "{z}: {p}");
        }
        let stay = [Vec3::new(5.0 * 0.01f64.det_cos(), 5.0 * 0.01f64.det_sin(), 10.0), Vec3::new(0.0, 5.0, 10.0), Vec3::new(-5.0, 0.0, 0.0)];
        assert_eq!(past_seams(&cut, &stay).unwrap(), stay.to_vec());
        let corner = [Vec3::new(10.0, 10.0, 0.0)];
        assert_eq!(past_seams(&square(), &corner).unwrap(), corner.to_vec());
    }

    /// A tube of radius r cut to z = 22 - m*(x*u + y*v), its slant falling towards (u, v), and
    /// extended up to a flat plane h = 22 + m*r + 0.3*r above it. The slant averages out round
    /// the tube, so the area is `integral_0^2pi r*22 dt = 44*pi*r` before and `2*pi*r*h` after,
    /// whichever way the cut faces. An even band round the rim folds once the slope reaches
    /// about 0.8; at 0.3 on the wide tube it did not settle; at 0.6 it already built.
    #[test]
    fn a_closed_slanted_tube_rim_extends_to_a_plane() {
        // the pick on the rim and the kept side, on the unit circle: 2 and 1 radians round
        let (rim, side) = ((-0.416_146_836_5, 0.909_297_426_8), (0.540_302_305_9, 0.841_470_984_8));
        for (r, m) in [(10.0_f64, 1.0_f64), (10.0, 0.6), (5.0, 1.6), (20.0, 0.8), (20.0, 0.3)] {
            for (u, v) in [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                let case = format!("radius {r}, slope {m} towards ({u}, {v})");
                let h = 22.0 + m * r + 0.3 * r;
                let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: 0.0, sweep: 2.0 * PI }];
                let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, h + 5.0).unwrap();
                let slant = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 22.0), Vec3::new(m * u, m * v, 1.0)).unwrap());
                let cut = crate::trim(&tube, &slant, Vec3::new(r * side.0, r * side.1, 0.22)).unwrap();
                assert_eq!(cut.face_count(), 1, "{case}");
                let before = cut.ops_body().unwrap().0.area(1e-8).unwrap();
                assert!(rel(before, 44.0 * PI * r) < 1e-7, "{case}: {before}");
                let target = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, h), Vec3::Z).unwrap());
                let at = [Vec3::new(r * rim.0, r * rim.1, 22.0 - m * r * (rim.0 * u + rim.1 * v))];
                let out =
                    extend_surface(&cut, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&target), true)).unwrap_or_else(|e| panic!("{case}: {e}"));
                assert_eq!(out.face_count(), 1, "{case}");
                let form = out.ops_body().unwrap();
                let (got, want) = (form.0.area(1e-8).unwrap(), 2.0 * PI * r * h);
                assert!(rel(got, want) < 1e-7, "{case}: {got} vs {want}");
                let (lo, hi) = form.0.bounds().unwrap();
                assert!(lo.iter().zip([-r, -r, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{case}: {lo:?}");
                assert!(hi.iter().zip([r, r, h]).all(|(a, b)| (a - b).abs() < 1e-6), "{case}: {hi:?}");
            }
        }
    }

    /// The kernel's refusal of `distance` as too far for `why`, naming no length.
    fn too_far_for(why: ExtendRefusal, distance: f64) -> Refusal {
        Refusal::TooFar { at: Some(Vec3::new(0.0, 0.0, 0.0)), distance, why, largest: None }
    }

    /// A trim grown 10 or more crosses its face's own outline; a target 3 out is cut by any
    /// shorter one. The up-to search shortens past the crossing as past a fold: from 100 it is
    /// halved to 6.25 (100 / 2^4), which reaches the target. The crossing is told by its kind.
    #[test]
    fn an_up_to_search_shortens_past_a_trim_crossing_its_outline() {
        let got = searched(100.0, 100.0, "target", |l| {
            if l >= 10.0 { Err(too_far_for(ExtendRefusal::CrossesOutline, l)) } else { Ok((l >= 3.0).then_some(l)) }
        });
        assert_eq!(got, Ok(Reach::Cut(6.25)));
    }

    /// The same search from a first length of 1 (#32273): lengthened, 1 and 2 miss, 4 cuts the
    /// target 3 out, never built 10 or more; a target 12 out, past the crossing, is lengthened to
    /// 16, refused, and missed between 8 and 16: the extension can't reach it, for the kernel's
    /// reason (no length past 10 builds).
    #[test]
    fn an_up_to_search_lengthens_from_its_first_length() {
        let mut tried = Vec::new();
        let got = searched(1.0, 100.0, "target", |l| {
            tried.push(l);
            if l >= 10.0 { Err(too_far_for(ExtendRefusal::CrossesOutline, l)) } else { Ok((l >= 3.0).then_some(l)) }
        });
        assert_eq!((got, tried), (Ok(Reach::Cut(4.0)), vec![1.0, 2.0, 4.0]));
        let got =
            searched(1.0, 100.0, "target", |l| if l >= 10.0 { Err(too_far_for(ExtendRefusal::Folds, l)) } else { Ok((l >= 12.0).then_some(l)) });
        let e = got.unwrap_err().to_string();
        assert!(e.contains("can't reach the target it extends up to") && e.contains("folds over itself"), "{e}");
    }

    /// A box-route refusal names the longest distance that works (a cylinder's rest of its
    /// turn, 47.1): from the longest, 866, the search tries that length next, not halvings of
    /// 866 (#32273: 866, then 47.1).
    #[test]
    fn an_up_to_search_tries_the_length_the_kernel_names() {
        let turn = 47.1;
        let mut tried = Vec::new();
        let got = searched(866.0, 866.0, "target", |l| {
            tried.push(l);
            if l > turn {
                Err(Refusal::TooFar { at: Some(Vec3::new(0.0, 10.0, 5.0)), distance: l, why: ExtendRefusal::OverATurn, largest: Some(turn) })
            } else {
                Ok((l >= 3.05).then_some(l))
            }
        });
        assert_eq!((got, tried), (Ok(Reach::Cut(turn)), vec![866.0, turn]));
    }

    /// A length the kernel names that then fails to build (a sheet closing on its own seam at a
    /// full turn) is taken as too long and bisected below; a target never reached there is
    /// refused with that failure, not with a distance it would build at: from 1, lengthened to
    /// 64 and refused naming 47.1, then 47.1, then bisected between 32 and 47.1.
    #[test]
    fn an_up_to_search_says_a_failure_at_the_length_the_kernel_names() {
        let turn = 47.1;
        let seam = KernelError::Invalid("the extended sheet closes on its own seam".into());
        let mut tried = Vec::new();
        let got = searched(1.0, 866.0, "target", |l| {
            tried.push(l);
            if l > turn {
                Err(Refusal::TooFar { at: None, distance: l, why: ExtendRefusal::OverATurn, largest: Some(turn) })
            } else if l == turn {
                Err(seam.clone().into())
            } else {
                Ok(None::<f64>)
            }
        });
        assert_eq!(got.unwrap_err(), seam);
        assert_eq!(&tried[..8], &[1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, turn]);
        assert!(tried[8..].iter().all(|l| (32.0..turn).contains(l)), "{tried:?}");
    }

    /// Each too-far reason is said in one sentence with the distance asked; one naming a length
    /// says it builds there, in the words `named_fit` reads back (#32920's ask); a fold or a trim
    /// running past keeps the words it always had.
    #[test]
    fn a_distance_too_far_is_said_by_its_reason() {
        let at = Some(Vec3::new(0.0, 10.0, 5.0));
        for (why, says) in [
            (ExtendRefusal::PastPole, "past a pole"),
            (ExtendRefusal::PastApex, "past the apex"),
            (ExtendRefusal::OverATurn, "past a full turn"),
            (ExtendRefusal::WeightVanishes, "weight"),
            (ExtendRefusal::NotExact, "measured"),
            (ExtendRefusal::LengthNotMet, "certified"),
        ] {
            let named = Refusal::TooFar { at, distance: 866.0, why, largest: Some(47.12) }.error().to_string();
            assert!(named.contains("cannot be extended 866 mm") && named.contains(says), "{why:?}: {named}");
            assert_eq!(solidcraft_kernel_api::fit::named_fit(&named), Some(47.12), "{named}");
            let unnamed = Refusal::TooFar { at, distance: 866.0, why, largest: None }.error().to_string();
            assert!(unnamed.contains(says) && solidcraft_kernel_api::fit::named_fit(&unnamed).is_none(), "{unnamed}");
        }
        for (why, says) in [
            (ExtendRefusal::Folds, "cannot be extended 25 mm: the offset folds over itself"),
            (ExtendRefusal::LeavesSurface, "cannot be extended 25 mm: the offset leaves the surface"),
            (ExtendRefusal::PastContinuation, "the grown trim runs past the surface's continuation"),
            (ExtendRefusal::CrossesOutline, "the grown trim crosses the face's own outline"),
            (ExtendRefusal::EdgeGone, "one of the picked edges is gone once the edges beside it are extended"),
        ] {
            let e = too_far_for(why, 25.0).error().to_string();
            assert!(e.contains(says), "{why:?}: {e}");
        }
        let other = KernelError::Invalid("no edge at (1, 2, 3)".into());
        assert_eq!(Refusal::Other(other.clone()).error(), other);
        // the faces of a corner refused together: no one edge named
        let corner = Refusal::TooFar { at: None, distance: 25.0, why: ExtendRefusal::PastPole, largest: None }.error().to_string();
        assert!(corner.contains("cannot be extended 25 mm past the edges: it would run past a pole"), "{corner}");
    }

    /// A pull-back too far says which way it is, each kind its own, with the longest that builds
    /// where one does, as the negative distance typed for it. One not supported says the kernel's reason (a corner), not
    /// that the edge is none of the face's.
    #[test]
    fn a_pull_back_too_far_says_why() {
        let at = Some(Vec3::new(17.0, 23.0, 5.0));
        for (why, says) in [
            (ExtendRefusal::Folds, "folds over itself"),
            (ExtendRefusal::LeavesSurface, "leaves the surface"),
            (ExtendRefusal::CrossesItself, "the moved edge would cross itself"),
            (ExtendRefusal::PastFarSide, "it would reach the far side of the face"),
        ] {
            let named = pull_back_error(solidcraft_smlib::Error::ExtendTooFar { largest: Some(7.25), why }, at, 25.0).to_string();
            assert!(named.contains("cannot be pulled back 25 mm") && named.contains(says), "{why:?}: {named}");
            assert!(named.ends_with("; it builds at a distance of -7.25 mm"), "{named}");
            let unnamed = pull_back_error(solidcraft_smlib::Error::ExtendTooFar { largest: None, why }, at, 25.0).to_string();
            assert!(unnamed.contains(says) && !unnamed.contains("it builds at"), "{unnamed}");
        }
        let corner = "it is one closed edge with a corner where it closes";
        let e = pull_back_error(solidcraft_smlib::Error::Unported(corner), at, 25.0).to_string();
        assert!(e.contains("not supported yet") && e.contains(corner), "{e}");
    }

    /// An edge extended at its middle only, its offset across the surface too far for it, says
    /// the offset's own reason (fold, leaves the surface, past the continuation, across the
    /// outline, …), typed since #32982, in the words its refusal uses ([`reason`]), not one
    /// sentence for all of them; the longest distance the offset builds to stays the note's.
    /// Before #32982 the offset's fold and leaving came as the kernel's text; 0.68.0 said "the
    /// offset leaves the surface" there.
    #[test]
    fn a_middle_only_note_says_why_the_offset_is_too_far() {
        let at = Vec3::new(17.0, 23.0, 5.0);
        for (why, says) in [
            (ExtendRefusal::Folds, "the moved edge's offset folds over itself, past its radius of curvature on the surface"),
            (ExtendRefusal::LeavesSurface, "the moved edge's offset leaves the surface"),
            (ExtendRefusal::PastContinuation, "the grown trim runs past the surface's continuation"),
            (ExtendRefusal::CrossesOutline, "the grown trim crosses the face's own outline"),
            (ExtendRefusal::CrossesItself, "the moved edge would cross itself"),
            (ExtendRefusal::EdgeGone, "one of the picked edges is gone once the edges beside it are extended"),
            (ExtendRefusal::PastPole, "it would run past a pole of its surface"),
            (ExtendRefusal::PastApex, "it would run past the apex of its cone"),
            (ExtendRefusal::OverATurn, "it would wrap round its surface past a full turn"),
            (ExtendRefusal::WeightVanishes, "a weight of the extended surface would not stay positive"),
            (ExtendRefusal::NotExact, "its length across the side can't be measured to the kernel's tolerance that far"),
            (ExtendRefusal::LengthNotMet, "its length can't be certified to the kernel's tolerance"),
        ] {
            for largest in [None, Some(8.5)] {
                let too_far = solidcore_ops::Error::TooFar { largest, why };
                assert_eq!(offset_refusal(&too_far), says, "{why:?}");
                let note = solidcraft_smlib::trim::ExtendNote::MiddleOnly { uniform_up_to: largest, why: too_far };
                assert_eq!(said(note, at), Some(ExtendNote::MiddleOnly { at, uniform_up_to: largest, why: says.into() }), "{why:?}");
            }
        }
        // the other reasons as they were
        let refused = solidcore_ops::Error::Refused { operation: "offset", reason: "the offset does not settle" };
        assert_eq!(offset_refusal(&refused), "the offset does not settle");
        assert_eq!(
            offset_refusal(&solidcore_ops::Error::NoEffect),
            "the distance is within the body's tolerance, too short to measure all along the edge"
        );
    }

    /// The distance an extension builds at is the kernel's bound (a full turn, a pole), and one
    /// past it is refused: the note rounds it down to its micrometre, never up. The rest of a
    /// cylinder R 10's turn from a quarter, 15 pi = 47.12388980, is said 47.123889 (to the
    /// nearest, 47.12389, past the bound); a pole 2.5 pi = 7.85398163 out, 7.853981. A bound
    /// under a micrometre names nothing.
    #[test]
    fn the_distance_an_extension_builds_at_is_said_rounded_down() {
        use std::f64::consts::PI;
        for (bound, says) in [(15.0 * PI, "47.123889 mm"), (2.5 * PI, "7.853981 mm"), (10.0, "10 mm")] {
            let note = fit_note(Some(bound));
            let named = solidcraft_kernel_api::fit::named_fit(&note).unwrap_or(f64::NAN);
            assert!(note.contains(says) && named <= bound && bound - named < 1e-6, "{bound}: {note}");
        }
        for nothing in [Some(4e-7), Some(0.0), Some(-1.0), Some(f64::NAN), Some(f64::INFINITY), None] {
            assert_eq!(fit_note(nothing), "", "{nothing:?}");
        }
    }

    /// An extension folds from 10 on and a target 8 out is missed short of that; between 5
    /// (the first that does not fold) and 10 every length fails for another reason (the target
    /// cuts the surface). Lengthening again, the search takes those failures as folds; their
    /// reason is said, not a fold.
    #[test]
    fn an_up_to_search_says_a_failure_met_lengthening_again() {
        let other = KernelError::Invalid("the body it extends up to cuts the surface itself".into());
        let got = searched(20.0, 20.0, "target", |l| {
            if l >= 10.0 {
                Err(too_far_for(ExtendRefusal::Folds, l))
            } else if l > 5.0 {
                Err(other.clone().into())
            } else {
                Ok(None::<f64>)
            }
        });
        assert_eq!(got, Err(other));
    }

    /// A search stopped while it narrows down (the reach too long, half of it missing the
    /// target): the attempt that met the stop gives the answer, its failure, over a refusal met
    /// before it, and no length is tried after it.
    #[test]
    fn an_up_to_search_stops_where_its_work_is_stopped() {
        let other = KernelError::Invalid("the body it extends up to cuts the surface itself".into());
        let stopped = KernelError::Failed("the extension cancelled".into());
        let stop = solidcraft_smlib::stop::Stop::new();
        let mut calls = 0;
        let got = stop.within(|| {
            searched(20.0, 20.0, "target", |l| {
                calls += 1;
                match calls {
                    1 => Err(too_far_for(ExtendRefusal::Folds, l)),
                    2 => Ok(None::<f64>),
                    3 => Err(other.clone().into()),
                    _ => {
                        stop.stop();
                        assert!(l > 10.0 && l < 20.0, "{l}");
                        Err(stopped.clone().into())
                    }
                }
            })
        });
        assert_eq!((got, calls), (Err(stopped), 4));
    }

    /// Reading whether a picked edge lies on one edge of the sheet as it is now: its middle where it
    /// does, none on a sheet without it, and stopped work is passed on as a stop, not as "none".
    #[test]
    fn a_stop_while_a_joined_edge_is_looked_for_is_not_a_gone_edge() {
        let s = square();
        let edge = &s.record().edges[0];
        assert!(on_one_edge(edge, s.record(), 1e-6).unwrap().is_some());
        let mut others = s.record().clone();
        others.edges.remove(0);
        assert_eq!(on_one_edge(edge, &others, 1e-6), Ok(None));
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let token = stop.within(solidcraft_smlib::stop::token).unwrap();
        let got = solidcore_ops::cancel::within(&token, || on_one_edge(edge, &others, 1e-6));
        assert!(matches!(got, Err(KernelError::Stopped(_))), "{got:?}");
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }
    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }
    fn with(mode: ExtendMode, limit: ExtendLimit, neighbours: bool) -> ExtendOptions {
        ExtendOptions { mode, limit, neighbours, angle: 0.0, face: None, corners: RuledCorners::Mitre, direction: None }
    }
    fn natural(d: f64) -> ExtendOptions<'static> {
        with(ExtendMode::Natural, ExtendLimit::Distance(d), true)
    }
    fn edges(b: &Body) -> usize {
        b.edge_count()
    }
    fn square() -> Body {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        patch_region(&Plane::XY, &r).unwrap()
    }
    /// A strip of the cylinder of radius 10 about Z, heights 0…20, angles 0…`sweep`: the arc
    /// extruded, one face, its edges two generators and two arcs.
    fn cylinder_strip(sweep: f64) -> Body {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep }];
        crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap()
    }

    /// The half tube of radius 10 about Z, heights 0…20, x > 0: a whole circle extruded, cut by
    /// the plane x = 0. The circle closes at (10, 0), so it is two quarter faces sewn there.
    fn half_tube() -> Body {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 20.0).unwrap();
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::X).unwrap());
        crate::trim_keep(&tube, &cut, TrimKeep::Side(Vec3::new(10.0, 0.0, 10.0))).unwrap()
    }

    /// #38414: the half tube has the half turn its trim took away, 10 π = 31.416, before its side
    /// comes round to the other one. By 31 it builds, 20 (10 π + 31) = 1248.3185 in area; by 32
    /// it is refused as wrapping round past a full turn, naming the distance that fits, at which
    /// it builds. Both sides out together have half of it each: 15 builds, 20 (10 π + 30), 16
    /// is refused.
    #[test]
    fn a_trimmed_tube_extends_to_the_turn_its_trim_left() {
        let tube = half_tube();
        assert_eq!(tube.face_count(), 2);
        assert!(rel(area(&tube), 200.0 * PI) < 1e-9, "{}", area(&tube));
        let (side, other) = (Vec3::new(0.0, -10.0, 10.0), Vec3::new(0.0, 10.0, 10.0));
        for (at, d, most) in [(vec![side], 31.0, 10.0 * PI), (vec![side, other], 15.0, 5.0 * PI)] {
            let grown = |d: f64| 20.0 * (10.0 * PI + d * at.len() as f64);
            let out = extend_surface(&tube, &at, &natural(d)).unwrap();
            assert!(rel(area(&out), grown(d)) < 1e-6, "{d}: {} vs {}", area(&out), grown(d));
            let e = extend_surface(&tube, &at, &natural(d + 1.0)).unwrap_err().to_string();
            assert!(e.contains("wrap round its surface past a full turn"), "{e}");
            let fits = solidcraft_kernel_api::fit::named_fit(&e).unwrap_or_else(|| panic!("{e}"));
            assert!(fits <= most && most - fits < 1e-3, "{e}");
            let out = extend_surface(&tube, &at, &natural(fits)).unwrap();
            assert!(rel(area(&out), grown(fits)) < 1e-6, "{fits}: {} vs {}", area(&out), grown(fits));
        }
    }

    /// The half tube sewn from two sheets, a quarter arc each, -90° to 0° and 0° to 90°: each face is all of its own
    /// quarter of the cylinder, no closed one. Its side at y = -10 has the same half turn, 10 π,
    /// before it comes to the other face's. That is past nothing of its own surface, which has
    /// three quarters of a turn left, so 32 is refused naming the distance that fits, and it builds:
    /// 20 (10 π + that) in area.
    #[test]
    fn a_half_tube_of_two_sewn_quarters_names_the_distance_that_fits() {
        let quarter = |start: f64| {
            let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep: PI / 2.0 }];
            crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap()
        };
        let tube = crate::stitch(&[&quarter(-PI / 2.0), &quarter(0.0)], 0.0).unwrap();
        assert_eq!(tube.face_count(), 2);
        let at = [Vec3::new(0.0, -10.0, 10.0)];
        let e = extend_surface(&tube, &at, &natural(32.0)).unwrap_err().to_string();
        assert!(e.contains("wrap round its surface past a full turn"), "{e}");
        let fits = solidcraft_kernel_api::fit::named_fit(&e).unwrap_or_else(|| panic!("{e}"));
        assert!(fits <= 10.0 * PI && 10.0 * PI - fits < 1e-3, "{e}");
        let out = extend_surface(&tube, &at, &natural(fits)).unwrap();
        let want = 20.0 * (10.0 * PI + fits);
        assert!(rel(area(&out), want) < 1e-6, "{fits}: {} vs {want}", area(&out));
    }

    /// The half tube split all round at z = 10, its side at y = -10 picked below the split and the
    /// one at y = 10 above it. Across the smooth split both sides grow at every height, so they
    /// share the half turn as two whole sides do: 5 π = 15.708 each, not the 10 π that a side
    /// facing no picked edge would have. 15 builds, 20 (10 π + 30) in area, and so does the
    /// distance that 32 is refused naming.
    #[test]
    fn picks_across_a_smooth_split_share_the_turn() {
        let split = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 10.0), Vec3::Z).unwrap());
        let tube = crate::split_faces(&half_tube(), &[0, 1], &split).unwrap();
        assert_eq!(tube.face_count(), 4);
        let at = [Vec3::new(0.0, -10.0, 5.0), Vec3::new(0.0, 10.0, 15.0)];
        let e = extend_surface(&tube, &at, &natural(32.0)).unwrap_err().to_string();
        assert!(e.contains("wrap round its surface past a full turn"), "{e}");
        let fits = solidcraft_kernel_api::fit::named_fit(&e).unwrap_or_else(|| panic!("{e}"));
        assert!(fits <= 5.0 * PI && 5.0 * PI - fits < 1e-3, "{e}");
        for d in [15.0, fits] {
            let out = extend_surface(&tube, &at, &natural(d)).unwrap_or_else(|e| panic!("{d}: {e}"));
            let want = 20.0 * (10.0 * PI + 2.0 * d);
            assert!(rel(area(&out), want) < 1e-6, "{d}: {} vs {want}", area(&out));
            assert_eq!(out.face_count(), 4);
        }
    }

    /// The other half of the tube, x < 0, is one face. Its top arc picked 0.1 from either end goes
    /// 40 up along the axis, to 10 π · 60 = 1884.956 in area: the corner beside the pick is as
    /// near by samples to the side that ends there, but the arc is what is extended, and the
    /// side's 10 π = 31.4 round the turn is no limit of it.
    #[test]
    fn a_rim_picked_beside_a_corner_has_no_turn_to_keep_to() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 20.0).unwrap();
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::X).unwrap());
        let half = crate::trim_keep(&tube, &cut, TrimKeep::Side(Vec3::new(-10.0, 0.0, 10.0))).unwrap();
        assert_eq!(half.face_count(), 1);
        let (x, y) = (-10.0 * 0.01f64.det_sin(), 10.0 * 0.01f64.det_cos());
        for y in [y, -y] {
            let out = extend_surface(&half, &[Vec3::new(x, y, 20.0)], &natural(40.0)).unwrap();
            assert!(rel(area(&out), 600.0 * PI) < 1e-6, "{y}: {}", area(&out));
        }
    }

    /// The up-to search on the half tube toward a target it never reaches (#38414), its first
    /// length 12.5: 12.5 and 25 are built and miss, 50 is refused before anything is built,
    /// naming the 10 π that fits, that is built and misses, and the bisections between it and 50
    /// lie past it and are not tried. Three extensions are built, not one for every length.
    #[test]
    fn an_up_to_search_builds_nothing_past_a_trimmed_tubes_turn() {
        let tube = half_tube();
        let at = [Vec3::new(0.0, -10.0, 10.0)];
        let picked = picked_edges(tube.record(), tube.size(), &at).unwrap();
        let (mut built, mut refused) = (Vec::new(), 0);
        let got = searched(12.5, 1000.0, "target", |l| match continued(&tube, &at, &picked, l, ExtendMode::Natural, false) {
            Ok(_) => {
                built.push(l);
                Ok(None::<f64>)
            }
            Err(r) => {
                assert!(matches!(r, Refusal::TooFar { why: ExtendRefusal::OverATurn, .. }), "{l}: {r:?}");
                refused += 1;
                Err(r)
            }
        });
        let e = got.unwrap_err().to_string();
        assert!(e.contains("can't reach the target") && e.contains("past a full turn"), "{e}");
        assert_eq!(&built[..2], &[12.5, 25.0]);
        assert_eq!(built.len(), 3, "{built:?}");
        assert!(built[2] <= 10.0 * PI && 10.0 * PI - built[2] < 1e-3, "{built:?}");
        assert_eq!(refused, 1);
    }

    /// The strip of the cylinder of radius 10 about Z from angle 0 to `sweep`, `height` tall.
    fn tall_strip(sweep: f64, height: f64) -> Body {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep }];
        crate::extrude_sheet(&Plane::XY, &[arc], 0.0, height).unwrap()
    }

    /// #41326: a strip `sweep` round extended up to a plane that crosses its cylinder at two
    /// angles ends at the first of them, `first`: the area is 10 · height · `first`. The quarter
    /// strip and x = -6 (first at π - acos 0.6): it was doubled from a height of 471 on, where a
    /// tenth of its diagonal is more than the 15 π of the turn it leaves open. The strip of 240°
    /// and the plane through 315° and 345°: wrong at any height, as the search came to a full
    /// turn by doubling. The sheet starts where it did: nothing is left beside (10, 0).
    #[test]
    fn an_extension_up_to_a_plane_stops_at_the_first_crossing_whatever_the_height() {
        let quarter = (FRAC_PI_2, Vec3::new(-6.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0), PI - 0.6f64.det_acos());
        let (middle, half) = (330f64.to_radians(), 15f64.to_radians());
        let out = Vec3::new(middle.det_cos(), middle.det_sin(), 0.0);
        let far = (240f64.to_radians(), out * (10.0 * half.det_cos()), out, middle - half);
        for (height, (sweep, origin, normal, first)) in
            [20.0, 470.0, 472.0, 1000.0, 5000.0, 20000.0].into_iter().flat_map(|h| [(h, quarter), (h, far)])
        {
            let what = format!("{height} high, {sweep} round");
            let strip = tall_strip(sweep, height);
            let tool = SplitTool::Plane(Plane::from_normal(origin, normal).unwrap());
            let at = [Vec3::new(10.0 * sweep.det_cos(), 10.0 * sweep.det_sin(), 0.5 * height)];
            let got = extend_surface(&strip, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
            let want = 10.0 * height * first;
            assert!(rel(area(&got), want) < 1e-6, "{what}: {} vs {want}", area(&got));
            assert_eq!((got.face_count(), edges(&got)), (1, 4), "{what}");
            let beside = Vec3::new(10.0 * 0.05f64.det_cos(), -10.0 * 0.05f64.det_sin(), 0.5 * height);
            assert!(got.face_at(beside, 0.1).is_none(), "{what}: a piece on the far side");
        }
    }

    /// Both ends of the quarter strip out up to a plane that crosses its cylinder at `first` and
    /// `second` degrees: the area is 10 · height times the angle from the one round to the other
    /// over the strip. The rim from far edge to far edge was taken for a far edge the plane had
    /// left on, so no length was long enough, and it was refused at any height. 1000 high the first
    /// length tried is past the turn for both ends, and the distance named there is no limit.
    #[test]
    fn both_ends_extended_up_to_a_plane_stop_at_its_two_crossings() {
        for (height, (first, second)) in [20.0, 1000.0]
            .into_iter()
            .flat_map(|h| [(130.0_f64, 320.0_f64), (100.0, 350.0), (160.0, 290.0), (100.0, 320.0), (165.0, 285.0)].map(|c| (h, c)))
        {
            let strip = tall_strip(FRAC_PI_2, height);
            let (middle, half) = ((0.5 * (first + second)).to_radians(), (0.5 * (second - first)).to_radians());
            let out = Vec3::new(middle.det_cos(), middle.det_sin(), 0.0);
            let tool = SplitTool::Plane(Plane::from_normal(out * (10.0 * half.det_cos()), out).unwrap());
            let at = [Vec3::new(0.0, 10.0, 0.5 * height), Vec3::new(10.0, 0.0, 0.5 * height)];
            let got = extend_surface(&strip, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true))
                .unwrap_or_else(|e| panic!("{height} high, {first} and {second}: {e}"));
            let want = 10.0 * height * (first + 360.0 - second).to_radians();
            assert!(rel(area(&got), want) < 1e-6, "{height} high, {first} and {second}: {} vs {want}", area(&got));
            assert_eq!((got.face_count(), edges(&got)), (1, 4), "{height} high, {first} and {second}");
        }
    }

    /// The same strip, 1000 high, up to the face x = -6 of a block and up to the whole block.
    #[test]
    fn an_extension_up_to_a_block_stops_at_the_first_crossing_of_a_tall_sheet() {
        let strip = tall_strip(FRAC_PI_2, 1000.0);
        let block = crate::box_solid(Vec3::new(-30.0, -30.0, -5.0), Vec3::new(-6.0, 30.0, 1005.0)).unwrap();
        let face = crate::surfaces::nearest_face(&block, Vec3::new(-6.0, 0.0, 500.0)).unwrap();
        let tool = SplitTool::Face { body: &block, face };
        let want = 1e4 * (PI - 0.6f64.det_acos());
        for (what, limit) in [("face", ExtendLimit::UpTo(&tool)), ("body", ExtendLimit::UpToBody(&block))] {
            let got = extend_surface(&strip, &[Vec3::new(0.0, 10.0, 500.0)], &with(ExtendMode::Natural, limit, true)).unwrap();
            assert!(rel(area(&got), want) < 1e-6, "{what}: {} vs {want}", area(&got));
            assert_eq!(got.face_count(), 1, "{what}");
        }
    }

    /// #41326 on a sheet of several faces: a flat wall 15 long before the arc. By the 15 π left open
    /// the arc's face closes on itself and comes off the wall, which is refused as faces that part.
    /// Built to be cut back it gets a gap instead, and stays on the wall. Up to
    /// x = -6 the arc ends at the first crossing at any height; up to a plane that leans away and
    /// crosses only the lower two thirds of the cylinder it is refused.
    #[test]
    fn an_extension_of_an_arc_beside_a_wall_does_not_close_on_itself() {
        let wall = Seg2::Line { a: Vec2::new(10.0, -15.0), b: Vec2::new(10.0, 0.0) };
        let arc = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 };
        for height in [20.0, 200.0, 1000.0] {
            let sheet = crate::extrude_sheet(&Plane::XY, &[vec![wall, arc]], 0.0, height).unwrap();
            assert_eq!((sheet.face_count(), joins(sheet.record()), seams(sheet.record())), (2, 1, 0), "{height}");
            let at = [Vec3::new(0.0, 10.0, 0.5 * height)];
            let picked = picked_edges(sheet.record(), sheet.size(), &at).unwrap();
            let closed = continued(&sheet, &at, &picked, 15.0 * PI, ExtendMode::Natural, false);
            assert_eq!(closed.err().map(|r| KernelError::from(r).to_string()), Some(parted().to_string()), "{height}");
            let open = continued_open(&sheet, &at, &picked, 15.0 * PI, ExtendMode::Natural).unwrap().0;
            assert_eq!((joins(open.record()), seams(open.record())), (1, 0), "{height}");

            let to = |normal: Vec3| {
                let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(-6.0, 0.0, 0.0), normal).unwrap());
                extend_surface(&sheet, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true))
            };
            let got = to(Vec3::new(-1.0, 0.0, 0.0)).unwrap_or_else(|e| panic!("{height} high: {e}"));
            let want = height * (15.0 + 10.0 * (PI - 0.6f64.det_acos()));
            assert!(rel(area(&got), want) < 1e-6, "{height}: {} vs {want}", area(&got));
            assert_eq!(got.face_count(), 2, "{height}");
            if let Ok(got) = to(Vec3::new(-1.0, 0.0, -6.0 / height)) {
                panic!("{height} high, up to the leaning plane: built, area {}", area(&got));
            }
        }
    }

    /// #41326 on a tube trimmed to its half x > 0, whose length is named a hair short of the turn.
    /// Up to the plane x = -6 it ends at the first crossing, π / 2 and π - acos 0.6 round from
    /// y = -10, at any height; up to a plane that leans away and crosses only the lower two thirds
    /// of the cylinder it is refused.
    #[test]
    fn an_extension_of_a_tall_trimmed_tube_stops_at_the_first_crossing() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI }];
        for height in [20.0, 400.0, 1000.0, 5000.0] {
            let tube = crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&circle), 0.0, height).unwrap();
            let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 0.0), Vec3::X).unwrap());
            let half = crate::trim_keep(&tube, &cut, TrimKeep::Side(Vec3::new(10.0, 0.0, 0.5 * height))).unwrap();
            let what = format!("{height} high, a half of {} faces", half.face_count());
            let at = [Vec3::new(0.0, 10.0, 0.5 * height)];
            let to = |normal: Vec3| {
                let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(-6.0, 0.0, 0.0), normal).unwrap());
                extend_surface(&half, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true))
            };
            let got = to(Vec3::new(-1.0, 0.0, 0.0)).unwrap_or_else(|e| panic!("{what}: {e}"));
            let want = 10.0 * height * (FRAC_PI_2 + PI - 0.6f64.det_acos());
            assert!(rel(area(&got), want) < 1e-6, "{what}: {} vs {want}", area(&got));
            if let Ok(got) = to(Vec3::new(-1.0, 0.0, -6.0 / height)) {
                panic!("{what}, up to the leaning plane: built, area {}", area(&got));
            }
        }
    }

    /// An extension built to be cut back stays open: the quarter strip by the 15 π of the turn it
    /// leaves open closes to a tube with a seam, and is built with a gap instead, at one end and
    /// with both ends out together by half of it each. A shorter one is built as asked, and so is a
    /// tube lengthened at its rim, whose seam was there.
    #[test]
    fn an_extension_to_be_cut_back_does_not_close_on_its_sheet() {
        let strip = tall_strip(FRAC_PI_2, 20.0);
        let (side, other) = (Vec3::new(0.0, 10.0, 10.0), Vec3::new(10.0, 0.0, 10.0));
        for (at, whole) in [(vec![side], 15.0 * PI), (vec![side, other], 7.5 * PI)] {
            let picked = picked_edges(strip.record(), strip.size(), &at).unwrap();
            let closed = continued(&strip, &at, &picked, whole, ExtendMode::Natural, false).unwrap().0;
            assert_eq!(joins(closed.record()), 1, "{at:?}");
            let open = continued_open(&strip, &at, &picked, whole, ExtendMode::Natural).unwrap().0;
            assert_eq!(joins(open.record()), 0, "{at:?}");
            let left = 1.0 - area(&open) / (400.0 * PI);
            assert!(left > 5e-4 && left < 2e-3, "{at:?}: {left} of the turn left open");
            let short = continued_open(&strip, &at, &picked, 5.0, ExtendMode::Natural).unwrap().0;
            assert!(rel(area(&short), 20.0 * (5.0 * PI + 5.0 * at.len() as f64)) < 1e-6, "{at:?}: {}", area(&short));
        }
        let (tube, rim) = (tube(), [Vec3::new(-5.0, 0.0, 10.0)]);
        let picked = picked_edges(tube.record(), tube.size(), &rim).unwrap();
        let taller = continued_open(&tube, &rim, &picked, 5.0, ExtendMode::Natural).unwrap().0;
        assert_eq!(joins(taller.record()), joins(tube.record()));
        assert!(rel(area(&taller), 150.0 * PI) < 1e-6, "{}", area(&taller));
    }

    /// Arc length of z = x²/20 from 0 to x.
    fn parabola_arc(x: f64) -> f64 {
        0.5 * x * (1.0 + (x / 10.0).det_powi(2)).sqrt() + 5.0 * (x / 10.0).det_asinh()
    }
    /// The parabolic sheet z = x²/20 over 0 ≤ x, y ≤ 10: the parabola (a quadratic Bézier,
    /// sketched on the plane y = 0 whose sketch y is −z) extruded 10 along y.
    fn parabola() -> Body {
        let p = vec![Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(5.0, 0.0), b: Vec2::new(10.0, -5.0), w: 1.0 }];
        crate::extrude_sheet(&Plane::XZ, &[p], 0.0, 10.0).unwrap()
    }

    /// Two faces of one body, in the plane y = 0 with a 3 mm gap between them: each corner
    /// extended 1.5 lands on the plane x = 0 where the other reaches too. They stay two faces,
    /// each extended as it would be alone.
    #[test]
    fn faces_apart_extend_without_taking_each_other_in() {
        let line = |a: f64, b: f64| vec![Seg2::Line { a: Vec2::new(a, 0.0), b: Vec2::new(b, 0.0) }];
        let two = crate::extrude_sheet(&Plane::XY, &[line(1.5, 10.0), line(-10.0, -1.5)], 1.5, 10.0).unwrap();
        assert!(rel(area(&two), 144.5) < 1e-9);
        let first = extend_surface(&two, &[Vec3::new(1.5, 0.0, 5.0), Vec3::new(5.0, 0.0, 1.5)], &natural(1.5)).unwrap();
        assert!(rel(area(&first), 172.25) < 1e-9, "{}", area(&first));
        assert_eq!(first.face_count(), 2);
        let both = extend_surface(&first, &[Vec3::new(-1.5, 0.0, 5.0), Vec3::new(-5.0, 0.0, 1.5)], &natural(1.5)).unwrap();
        assert!(rel(area(&both), 200.0) < 1e-9, "{}", area(&both));
        assert_eq!((both.face_count(), edges(&both)), (2, 8));
        // The one edge that reaches the other face leaves two faces as well.
        let inner = extend_surface(&first, &[Vec3::new(-1.5, 0.0, 5.0)], &natural(1.5)).unwrap();
        assert_eq!((inner.face_count(), edges(&inner)), (2, 8));
    }

    /// An extension cut back by its target keeps none of the lines its split cut along (they are
    /// the cut, not lines split on purpose) and is not protected from regularisation, as a Surface
    /// Trim's result ([`crate::surface_trim`]'s `a_trim_keeps_no_split_lines`): the square of
    /// [`a_planar_extension_is_unchanged`] extended up to the plane x = 15, with or without
    /// lines of its own (split at y = 5), 150 mm^2 either way.
    #[test]
    fn an_extension_cut_back_keeps_no_split_lines() {
        let s = square();
        let across = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 5.0, 0.0), Vec3::Y).unwrap());
        let split = crate::split_faces(&s, &[0], &across).unwrap();
        assert!(split.split_lines().is_some());
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(15.0, 0.0, 0.0), Vec3::X).unwrap());
        for (what, sheet, at) in [("plain", &s, Vec3::new(10.0, 5.0, 0.0)), ("split", &split, Vec3::new(10.0, 2.5, 0.0))] {
            let up = extend_surface(sheet, &[at], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
            assert!(rel(area(&up), 150.0) < 1e-9, "{what}: {}", area(&up));
            assert!(up.split_lines().is_none(), "{what}: {:?}", up.split_lines());
            assert!(!up.regularization_protected, "{what}");
        }
    }

    /// A round picked with the straight sides it runs smoothly into moves with them (#42126): it
    /// stays smooth, about the same centre, in whatever order the edges are picked and named how
    /// often. So does a slot's whole outline. Areas by hand.
    #[test]
    fn a_rounded_corner_extends_with_the_sides_beside_it() {
        let (p, line) = (Vec2::new, |a, b| Seg2::Line { a, b });
        let arc = |center, radius, start, sweep| Seg2::Arc { center, radius, start, sweep };
        let sheet = |segs, holes| patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes }).unwrap();
        // 40 x 20 with the corner at (40, 20) rounded at radius 10
        let rounded = sheet(
            vec![
                line(p(0.0, 0.0), p(40.0, 0.0)),
                line(p(40.0, 0.0), p(40.0, 10.0)),
                arc(p(30.0, 10.0), 10.0, 0.0, FRAC_PI_2),
                line(p(30.0, 20.0), p(0.0, 20.0)),
                line(p(0.0, 20.0), p(0.0, 0.0)),
            ],
            vec![],
        );
        let (round, top, right) = (Vec3::new(30.0 + 5.0 * SQRT_2, 10.0 + 5.0 * SQRT_2, 0.0), Vec3::new(15.0, 20.0, 0.0), Vec3::new(40.0, 5.0, 0.0));
        // the top's strip 30 x 2, the right's 10 x 2, and the round's quarter ring from 10 to 12
        let want = 800.0 - 100.0 + 25.0 * PI + 80.0 + FRAC_PI_4 * 44.0;
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            for picks in [&[round, top, right][..], &[top, round, right], &[right, top, round], &[round, top, round, right]] {
                let out = extend_surface(&rounded, picks, &ExtendOptions { mode, ..natural(2.0) }).unwrap();
                assert!(rel(area(&out), want) < 1e-9, "{mode:?} {picks:?}: {} vs {want}", area(&out));
                assert_eq!(edges(&out), 5, "{mode:?} {picks:?}");
                let at = Vec3::new(30.0 + 6.0 * SQRT_2, 10.0 + 6.0 * SQRT_2, 0.0);
                let (off, moved) = nearest_rim_edge(out.record(), at, 1e-6).unwrap();
                let circle = crate::edge_circle(&out, moved).unwrap();
                assert!(off < 1e-9 && circle.center.dist(Vec3::new(30.0, 10.0, 0.0)) < 1e-9 && (circle.radius - 12.0).abs() < 1e-9);
            }
        }
        // a slot 30 long and 10 wide round a hole, all its outline by 3
        let slot = sheet(
            vec![
                line(p(0.0, -5.0), p(30.0, -5.0)),
                arc(p(30.0, 0.0), 5.0, -FRAC_PI_2, PI),
                line(p(30.0, 5.0), p(0.0, 5.0)),
                arc(p(0.0, 0.0), 5.0, FRAC_PI_2, PI),
            ],
            vec![Loop2::circle(p(10.0, 0.0), 2.0)],
        );
        let ends = [Vec3::new(35.0, 0.0, 0.0), Vec3::new(15.0, 5.0, 0.0), Vec3::new(-5.0, 0.0, 0.0), Vec3::new(15.0, -5.0, 0.0)];
        let out = extend_surface(&slot, &ends, &natural(3.0)).unwrap();
        assert!(rel(area(&out), 30.0 * 16.0 + PI * 60.0) < 1e-9, "{}", area(&out));
        assert_eq!(edges(&out), 5);
    }

    /// Picked edges with others between them move one after another (#42126): the two right-hand edges
    /// of a stair, the longer step first, extended up to x = 80 fill its 80 x 40 rectangle; a corner's
    /// round picked with the short side opposite, by 5 mm, in either order, takes 225π/4 for its 100 as
    /// the sides beside it run on to its circle of radius 15, and the side a strip 5 x 60.
    #[test]
    fn picked_edges_that_do_not_adjoin_extend_one_after_another() {
        let (p, line) = (Vec2::new, |a, b| Seg2::Line { a, b });
        let sheet = |segs| patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
        let stair = [p(0.0, 0.0), p(60.0, 0.0), p(60.0, 20.0), p(40.0, 20.0), p(40.0, 40.0), p(0.0, 40.0)];
        let stair = patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&stair), holes: vec![] }).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(80.0, 0.0, 0.0), Vec3::X).unwrap());
        let picks = [Vec3::new(60.0, 10.0, 0.0), Vec3::new(40.0, 30.0, 0.0)];
        let out = extend_surface(&stair, &picks, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&out), 3200.0) < 1e-9, "{}", area(&out));
        let rounded = sheet(vec![
            line(p(0.0, 0.0), p(100.0, 0.0)),
            line(p(100.0, 0.0), p(100.0, 50.0)),
            Seg2::Arc { center: p(90.0, 50.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
            line(p(90.0, 60.0), p(0.0, 60.0)),
            line(p(0.0, 60.0), p(0.0, 0.0)),
        ]);
        let (round, side) = (Vec3::new(90.0 + 5.0 * SQRT_2, 50.0 + 5.0 * SQRT_2, 0.0), Vec3::new(0.0, 30.0, 0.0));
        for picks in [[round, side], [side, round]] {
            let out = extend_surface(&rounded, &picks, &natural(5.0)).unwrap();
            assert!(rel(area(&out), 6000.0 - 100.0 + 56.25 * PI + 300.0) < 1e-9, "{picks:?}: {}", area(&out));
        }
    }

    /// Picked edges that meet at a sharp corner move together too, a curved one as a straight one
    /// (#42126): a half disc extended at its arc and its chord by 2 is half a disc of radius 12
    /// on a strip 24 x 2, whichever is picked first.
    #[test]
    fn an_arc_and_its_chord_extend_alike_in_either_order() {
        let outer = Loop2 {
            segs: vec![
                Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
                Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
            ],
        };
        let half = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
        let (arc, chord) = (Vec3::new(0.0, 10.0, 0.0), Vec3::ZERO);
        for picks in [[arc, chord], [chord, arc]] {
            let out = extend_surface(&half, &picks, &natural(2.0)).unwrap();
            assert!(rel(area(&out), 72.0 * PI + 48.0) < 1e-9, "{picks:?}: {}", area(&out));
        }
    }

    /// A face grown at two opposite sides up to one target reaches it at both (#36215): the half
    /// cylinder of radius 10 about Z (angles 0…π, heights 0…20) extended at both its generators,
    /// x = ±10, up to the plane y = −2. Its circle meets the plane at angles −asin(1/5) and
    /// π + asin(1/5), so each side runs on through asin(1/5) of the circle:
    /// 10 (π + 2 asin(1/5)) × 20, one face, down to y = −2. Each of the face's arcs then runs from
    /// one extension's far end to the other's, along the arc as it was: no far edge, which once
    /// kept every length short of the target until the two sides together wrapped past a turn.
    #[test]
    fn a_face_grown_at_two_opposite_sides_reaches_the_target_at_both() {
        let s = cylinder_strip(PI);
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, -2.0, 0.0), Vec3::Y).unwrap());
        let at = [Vec3::new(10.0, 0.0, 10.0), Vec3::new(-10.0, 0.0, 10.0)];
        let up = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        let want = 10.0 * (PI + 2.0 * 0.2_f64.det_asin()) * 20.0;
        assert!(rel(area(&up), want) < 1e-6, "{} against {want}", area(&up));
        assert_eq!(up.face_count(), 1);
        let bb = measure(&up).unwrap().bbox;
        assert!((bb.min.y + 2.0).abs() < 1e-6, "{bb:?}");
    }

    /// A B-spline face grown at two opposite sides up to one target is grown no farther than it takes
    /// to reach it (#36215): the parabolic sheet z = x²/20, x −10…10, y 0…10, up to z = 8, meets it at
    /// x = ±√160 = ±12.65 and stays the parabola, 20 arc(√160). A Bézier piece of it over ±a has its
    /// middle control point at z = −a²/20, so its net is as large as its box: under 100 here even at
    /// three times the reach (a = 38, z = 72). It was grown by 50 times the sheet's size instead, a net
    /// tens of thousands of mm large.
    #[test]
    fn a_spline_face_grown_at_two_opposite_sides_keeps_a_net_of_its_size() {
        let p = vec![Seg2::Conic { a: Vec2::new(-10.0, -5.0), apex: Vec2::new(0.0, 5.0), b: Vec2::new(10.0, -5.0), w: 1.0 }];
        let s = crate::extrude_sheet(&Plane::XZ, &[p], 0.0, 10.0).unwrap();
        assert!(rel(area(&s), 20.0 * parabola_arc(10.0)) < 1e-4, "{}", area(&s)); // (measured on meshes)
        let bb = measure(&s).unwrap().bbox;
        let y = 0.5 * (bb.min.y + bb.max.y);
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 8.0), Vec3::Z).unwrap());
        let at = [Vec3::new(10.0, y, 5.0), Vec3::new(-10.0, y, 5.0)];
        let up = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        let want = 20.0 * parabola_arc(160.0_f64.sqrt());
        assert!(rel(area(&up), want) < 1e-4, "{} against {want}", area(&up)); // (measured on meshes)
        let faces = &up.record().faces;
        assert_eq!(faces.len(), 1);
        let brep::Surface::Spline { points, .. } = faces[0].parameters() else { panic!("{:?}", faces[0].surface) };
        let largest = points.iter().flatten().flatten().fold(0.0_f64, |m, v| m.max(v.abs()));
        assert!(largest < 100.0, "a control point {largest} mm away");
    }

    /// An extension up to a slanted wall comes to it all along its edge, though another face of the
    /// same sheet lies across its far edge on the way (#36215), an Angle strip and a natural one. A channel along y 0…20: a lip
    /// x 0…10 at z = 0, a web down to z = −20, a floor to x = 60, a web back up to z = 0, and there a
    /// second lip x 22.5…60, y 5…12. The first lip's end x = 10 is extended level (0°) up to the
    /// wall over the line x = 12 + 0.8y, which passes the second lip by (x = 21.6 at y = 12): a
    /// strip x 10…12 at y = 0 and 10…28 at y = 20, 20 (2 + 18)/2 = 200. The strip tried 13.27 long
    /// ends at x = 23.27, short of the wall from y = 14.08 on, and the middle of its far edge,
    /// (23.27, 10, 0), lies on the second lip: taken for a side of the sheet, it left the strip
    /// that long, 200 − (28 − 23.27)²/1.6 = 186. Tried twice as long the wall cuts it all along, but
    /// the middle, (36.53, 10, 0), is on the second lip still: taken for a far edge kept, the natural
    /// extension was refused.
    #[test]
    fn an_extension_whose_far_edge_lies_across_another_face_still_reaches_its_target() {
        let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let v = Vec2::new;
        let line = |p: [Vec2; 2]| Seg2::Line { a: p[0], b: p[1] };
        let outline = [v(10.0, 0.0), v(0.0, 0.0), v(0.0, -20.0), v(60.0, -20.0), v(60.0, 0.0)];
        let segs: Vec<Seg2> = outline.windows(2).map(|p| line([p[0], p[1]])).collect();
        let channel = crate::extrude_sheet(&xz, &[segs], -20.0, 0.0).unwrap();
        let lip = Region2 { outer: Loop2::polygon(&[v(22.5, 5.0), v(60.0, 5.0), v(60.0, 12.0), v(22.5, 12.0)]), holes: vec![] };
        let sheet = crate::stitch(&[&channel, &patch_region(&Plane::XY, &lip).unwrap()], 0.0).unwrap();
        let was = 200.0 + 400.0 + 1200.0 + 400.0 + 37.5 * 7.0;
        assert_eq!(sheet.face_count(), 5);
        assert!(rel(area(&sheet), was) < 1e-9, "{}", area(&sheet));
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![line([v(12.0, 0.0), v(28.0, 20.0)])]], -5.0, 5.0).unwrap();
        let tool = SplitTool::Face { body: &wall, face: 0 };
        for mode in [ExtendMode::Law, ExtendMode::Natural] {
            let up = extend_surface(&sheet, &[Vec3::new(10.0, 10.0, 0.0)], &with(mode, ExtendLimit::UpTo(&tool), true)).unwrap();
            assert!(rel(area(&up), was + 200.0) < 1e-9, "{mode:?}: {} against {}", area(&up), was + 200.0);
        }
    }

    /// The default (natural, by a distance, neighbours lengthened) on a plane's straight edges
    /// is today's planar extension, exactly; the general path builds the same square.
    #[test]
    fn a_planar_extension_is_unchanged() {
        let s = square();
        let old = crate::extend(&s, &[Vec3::new(10.0, 5.0, 0.0)], 5.0).unwrap();
        let new = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &natural(5.0)).unwrap();
        assert_eq!(measure(&old).unwrap().area, measure(&new).unwrap().area);
        assert_eq!(edges(&old), edges(&new));
        // Up to the plane x = 15 takes the general path: the same 15 × 10, its lengthened sides
        // one edge each.
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(15.0, 0.0, 0.0), Vec3::X).unwrap());
        let up = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&up), 150.0) < 1e-9, "{}", area(&up));
        assert_eq!((up.face_count(), edges(&up)), (1, 4));
        // Up to x = 17: 170.
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(17.0, 0.0, 0.0), Vec3::X).unwrap());
        let up = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&up), 170.0) < 1e-9, "{}", area(&up));
        let bb = measure(&up).unwrap().bbox;
        assert!((bb.max.x - 17.0).abs() < 1e-9, "{bb:?}");
    }

    /// Each sketch arc becomes one rational quadratic spline, even across several quarters.
    fn split_disc(radius: f64, sweeps: &[f64], holes: Vec<Loop2>) -> Body {
        let mut start = 0.0;
        let mut segs = Vec::new();
        for &sweep in sweeps {
            segs.push(Seg2::Arc { center: Vec2::new(0.0, 0.0), radius, start, sweep });
            start += sweep;
        }
        patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes }).unwrap()
    }

    fn check_circular_rim(r: f64, d: f64, sweeps: &[f64]) {
        let disc = split_disc(r, sweeps, vec![]);
        check_rim_extension(&disc, r, d, sweeps);
    }

    fn check_rim_extension(disc: &Body, r: f64, d: f64, sweeps: &[f64]) {
        assert_eq!(edges(disc), sweeps.len());
        let mut picks: Vec<_> = (0..edges(disc)).map(|e| edge_middle(disc.record(), e).unwrap()).collect();
        assert!(whole_outer_rim(disc.record(), &picked_edges(disc.record(), disc.size(), &picks).unwrap()));
        let radius = r + d;
        // Moving every point radially by d gives the same disc however the rim was split.
        let want = PI * radius * radius;
        let check = |picks: &[Vec3], neighbours| {
            let out = extend_surface(disc, picks, &ExtendOptions { neighbours, ..natural(d) }).unwrap();
            let m = measure(&out).unwrap();
            assert!(rel(m.area, want) < 1e-6, "{sweeps:?}, {picks:?}, neighbours={neighbours}: {} vs {want}", m.area);
            assert_eq!((m.faces, m.edges), (1, sweeps.len()));
            assert!((m.bbox.min.x + radius).abs() < 1e-6 && (m.bbox.max.x - radius).abs() < 1e-6, "{:?}", m.bbox);
            let history = out.history().unwrap();
            assert_eq!(history.faces[0].change, Change::Modified);
            assert_eq!(history.faces[0].origins, [FaceOrigin::Face { operand: 0, face: 0 }]);
            for old in 0..edges(disc) {
                // The two halves share both ends. Identify each by a point in its interior.
                let moved = edge_middle(disc.record(), old).unwrap() * (radius / r);
                let (_, new) = nearest_record_edge(out.record(), moved, 1e-6).unwrap();
                assert_eq!(history.edges[new].origins, record::pieces_of(0, [old]));
                let arc = crate::edge_circle(&out, new).unwrap();
                assert!(arc.center.dist(Vec3::ZERO) < 1e-6 && (arc.radius - radius).abs() < 1e-6);
                assert!((arc.angle - crate::edge_circle(disc, old).unwrap().angle).abs() < 1e-6);
            }
        };
        for neighbours in [true, false] {
            check(&picks, neighbours);
            picks.reverse();
            check(&picks, neighbours);
        }
    }

    #[test]
    fn circular_rim_in_halves() {
        check_circular_rim(10.0, 5.0, &[PI, PI]);
        check_circular_rim(8.0, 3.0, &[PI, PI]);
    }

    #[test]
    fn circular_rim_keeps_a_representable_growth_near_unit_scale() {
        let r = 8.0;
        let disc = split_disc(r, &[PI, PI], vec![]);
        let picks = [Vec3::new(0.0, r, 0.0), Vec3::new(0.0, -r, 0.0)];
        // 2048 ulps at r, yet the scale differs from one by only 4.55e-13.
        let d = 2048.0 * f64::EPSILON * r;
        let grown = extend_surface(&disc, &picks, &natural(d)).unwrap();
        assert_eq!(grown.record().tolerance, disc.record().tolerance);
        assert_eq!(grown.history().unwrap().faces[0].change, Change::Modified);
        assert_eq!(edges(&grown), 2);
        for i in 0..2 {
            let middle = edge_middle(grown.record(), i).unwrap();
            assert!((middle.dist(Vec3::ZERO) - (r + d)).abs() < 16.0 * f64::EPSILON * r, "{middle:?}");
        }
        // Below half an ulp the radius is unchanged. No modified face may be returned.
        let form = disc.ops_body().unwrap();
        assert!(matches!(
            solidcore_ops::extend::extend_circular_rim_with_history(&form.0, &form.1, f64::EPSILON),
            Err(solidcore_ops::Error::Unsupported(_))
        ));
    }

    #[test]
    fn circular_rim_in_unequal_arcs() {
        check_circular_rim(8.0, 3.0, &[FRAC_PI_2, 3.0 * FRAC_PI_2]);
    }

    #[test]
    fn circular_rim_in_thirds() {
        check_circular_rim(8.0, 3.0, &[2.0 * PI / 3.0; 3]);
    }

    #[test]
    fn circular_rim_with_a_shallow_rational_arc() {
        use solidcore_ops::spline_projection::{PlanarPiece, project_edges};

        // The 0.005 mm arc is 500 patch tolerances long. Its middle control is only
        // r sin²(s/2) / cos(s/2) ≈ 6.25e-7 mm off the chord, inside the 1e-6 mm read.
        let short = 0.0005;
        let sweeps = [short, PI - short, PI];
        let disc = split_disc(10.0, &sweeps, vec![]);
        let report = disc.ops_body().unwrap().0.check(solidcore_ops::CheckLevel::Geometry).unwrap();
        assert!(report.is_valid(), "{report}");
        let record = disc.record();
        let edge = (0..edges(&disc)).find(|&i| (crate::edge_circle(&disc, i).unwrap().angle - short).abs() < 1e-6).unwrap();
        assert!(matches!(record.edges[edge].parameters(), brep::Curve::RationalSpline { .. }));
        let read = project_edges(record, &Plane::XY, &[edge], 0.1 * record.tolerance);
        assert!(matches!(read[0].as_deref(), Some([PlanarPiece::Seg(Seg2::Line { .. })])));
        check_rim_extension(&disc, 10.0, 5.0, &sweeps);
    }

    #[test]
    fn circular_rim_with_only_shallow_rational_arcs() {
        use solidcore_ops::extend::extend_circular_rim_with_history;
        use solidcore_ops::spline_projection::{PlanarPiece, project_edges};

        // The kernel takes half the record tolerance. Each chord is 6.54e-5 mm
        // long (> 10 kernel tolerances). With h = pi/240 the middle control
        // stands r sin²(h)/cos(h) = 4.28e-7 mm off it, inside the 5e-7 mm read.
        let r = 0.0025;
        let sweep = 2.0 * PI / 240.0;
        let disc = split_disc(r, &[sweep; 240], vec![]);
        let record = disc.record();
        let all: Vec<_> = (0..240).collect();
        assert_eq!(edges(&disc), all.len());
        let form = disc.ops_body().unwrap();
        let tol = form.0.tolerance().unwrap();
        assert_eq!(tol, 0.5 * record.tolerance);
        let read = project_edges(record, &Plane::XY, &all, 0.1 * tol);
        let chords: Vec<_> = read
            .iter()
            .filter_map(|p| match p.as_deref() {
                Some([PlanarPiece::Seg(Seg2::Line { a, b })]) => Some((*a, *b)),
                _ => None,
            })
            .collect();
        assert_eq!(chords.len(), all.len());
        let report = form.0.check(solidcore_ops::CheckLevel::Geometry).unwrap();
        assert!(report.is_valid(), "{report}");
        let (grown, history) = extend_circular_rim_with_history(&form.0, &form.1, r).unwrap().unwrap();
        assert_eq!(grown.tolerance, record.tolerance);
        assert_eq!(grown.edges.len(), all.len());
        assert_eq!(grown.vertices.len(), all.len());
        assert!(grown.vertices.iter().all(|v| (point_of(v).dist(Vec3::ZERO) - 2.0 * r).abs() < 1e-12));
        let mut origins = BTreeSet::new();
        for (new, from) in history.edges.iter().enumerate() {
            assert_eq!(from.len(), 1);
            assert!(origins.insert(from[0]));
            let want = edge_middle(record, from[0]).unwrap() * 2.0;
            assert!(edge_middle(&grown, new).unwrap().dist(want) < 1e-12);
        }
        assert_eq!(origins.len(), all.len());

        // Same endpoints and weights, but all the middle controls now lie on
        // their chords. Even a radial check of the whole polygon would pass.
        let segs = chords.into_iter().map(|(a, b)| Seg2::Conic { a, apex: (a + b) * 0.5, b, w: (sweep / 2.0).det_cos() }).collect();
        let polygon = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: vec![] }).unwrap();
        let form = polygon.ops_body().unwrap();
        assert!(extend_circular_rim_with_history(&form.0, &form.1, r).unwrap().is_none());
    }

    #[test]
    fn circular_rim_excludes_a_short_straight_chord() {
        // Replace the same short arc by its chord. Even its midpoint is within
        // the reading tolerance of the circle, but the edge really is straight.
        let short = 0.0005;
        let top = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: short, sweep: PI - short };
        let bottom = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: PI, sweep: PI };
        let chord = Seg2::Line { a: bottom.end(), b: top.start() };
        let outer = Loop2 { segs: vec![chord, top, bottom] };
        let sheet = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
        let form = sheet.ops_body().unwrap();
        assert!(solidcore_ops::extend::extend_circular_rim_with_history(&form.0, &form.1, 5.0).unwrap().is_none());
    }

    #[test]
    fn circular_rim_keeps_the_hole() {
        let hole = Loop2::circle(Vec2::new(2.0, 0.0), 1.0);
        let sheet = split_disc(10.0, &[PI, PI], vec![hole]);
        let picks = [Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -10.0, 0.0)];
        let full = extend_surface(&sheet, &picks, &natural(5.0)).unwrap();
        assert!(rel(area(&full), PI * (15.0 * 15.0 - 1.0)) < 1e-6);
        assert_eq!(edges(&full), edges(&sheet));
        let on_hole = Vec3::new(2.0, 1.0, 0.0);
        let (_, old) = nearest_record_edge(sheet.record(), on_hole, 1e-6).unwrap();
        let (_, new) = nearest_record_edge(full.record(), on_hole, 1e-6).unwrap();
        assert_eq!(full.history().unwrap().edges[new].origins, record::pieces_of(0, [old]));
    }

    #[test]
    fn circular_rim_one_closed_edge_or_one_of_two_halves() {
        let top = [Vec3::new(0.0, 10.0, 0.0)];
        let whole = split_disc(10.0, &[2.0 * PI], vec![]);
        let full = extend_surface(&whole, &top, &natural(5.0)).unwrap();
        assert!(rel(area(&full), PI * 15.0 * 15.0) < 1e-6);
        let sheet = split_disc(10.0, &[PI, PI], vec![]);
        let partial = extend_surface(&sheet, &top, &natural(5.0)).unwrap();
        // Only the upper half grows. The two sides follow the lower half's end tangents.
        let bb = measure(&partial).unwrap().bbox;
        assert!((bb.min.y + 10.0).abs() < 1e-6 && (bb.max.y - 15.0).abs() < 1e-6, "{bb:?}");
        assert_eq!(edges(&partial), edges(&sheet) + 2);
    }

    /// The disc that grows as one circle, pulled back. In one closed edge: from radius 10 by 2 to
    /// radius 8, and grown 5 then pulled back 5 to the disc it was. In arcs, which grow together, it
    /// is refused, with one of them picked or all: a pull-back moves one edge after another here, and
    /// one arc alone would leave the others behind.
    #[test]
    fn circular_rim_pulled_back() {
        let r = 10.0;
        let whole = split_disc(r, &[2.0 * PI], vec![]);
        let small = extend_surface(&whole, &[Vec3::new(0.0, r, 0.0)], &natural(-2.0)).unwrap();
        assert!(rel(area(&small), PI * 64.0) < 1e-6, "{}", area(&small));
        let grown = extend_surface(&whole, &[Vec3::new(0.0, r, 0.0)], &natural(5.0)).unwrap();
        let again = extend_surface(&grown, &[Vec3::new(0.0, r + 5.0, 0.0)], &natural(-5.0)).unwrap();
        assert!(rel(area(&again), PI * 100.0) < 1e-6, "{}", area(&again));
        for sweeps in [&[PI, PI][..], &[FRAC_PI_2, 3.0 * FRAC_PI_2], &[2.0 * PI / 3.0; 3]] {
            let disc = split_disc(r, sweeps, vec![]);
            let picks: Vec<_> = (0..edges(&disc)).map(|e| edge_middle(disc.record(), e).unwrap()).collect();
            assert_eq!(picks.len(), sweeps.len());
            for some in [&picks[..1], &picks[..]] {
                let e = extend_surface(&disc, some, &natural(-2.0)).unwrap_err().to_string();
                assert!(e.contains("one piece of a curve"), "{sweeps:?}: {e}");
            }
        }
    }

    /// A cylinder strip (radius 10, a quarter turn, heights 0…20): extended 5 along its axis
    /// (its top arc picked), 10 · π/2 · 25; 5 around its circumference (a straight edge
    /// picked), 10 · (π/2 + ½) · 20; both, meeting at the box's corner, 10 · (π/2 + ½) · 25; up
    /// to the plane z = 30, 10 · π/2 · 30. Each stays one cylindrical face; the sides along the
    /// extension are the old edges lengthened.
    #[test]
    fn a_cylinder_strip_extended_along_its_axis_and_around() {
        let c = cylinder_strip(FRAC_PI_2);
        assert!(rel(area(&c), 100.0 * PI) < 1e-3);
        let top = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0);
        let side = Vec3::new(0.0, 10.0, 10.0);
        let cylinder =
            |b: &Body| matches!(crate::face_surface(b, 0), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6);

        let up = extend_surface(&c, &[top], &natural(5.0)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 25.0;
        assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
        assert!((measure(&up).unwrap().bbox.max.z - 25.0).abs() < 1e-6);
        assert!(up.face_count() == 1 && cylinder(&up) && edges(&up) == 4, "{}", edges(&up));

        let round = extend_surface(&c, &[side], &natural(5.0)).unwrap();
        let want = 10.0 * (FRAC_PI_2 + 0.5) * 20.0;
        assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
        assert!(round.face_count() == 1 && cylinder(&round) && edges(&round) == 4);
        // The moved edge is at angle π/2 + ½ (5 mm of arc): x = −10 sin ½.
        assert!((measure(&round).unwrap().bbox.min.x + 10.0 * 0.5f64.det_sin()).abs() < 1e-6, "{:?}", measure(&round).unwrap().bbox);

        let both = extend_surface(&c, &[top, side], &natural(5.0)).unwrap();
        let want = 10.0 * (FRAC_PI_2 + 0.5) * 25.0;
        assert!(rel(area(&both), want) < 1e-3, "{} vs {want}", area(&both)); // (measured on meshes)

        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 30.0), Vec3::Z).unwrap());
        let to = extend_surface(&c, &[top], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 30.0;
        assert!(rel(area(&to), want) < 1e-3, "{} vs {want}", area(&to)); // (measured on meshes)
        assert!((measure(&to).unwrap().bbox.max.z - 30.0).abs() < 1e-6);

        // The history: the face is the one it was, trimmed differently.
        let h = up.history().unwrap();
        assert_eq!(h.faces.first().map(|f| f.change), Some(crate::history::Change::Modified));
    }

    /// The same strip swept as a B-spline sheet (a rational arc extruded): its end spans
    /// continue as themselves, so the extension stays on the cylinder.
    #[test]
    fn an_extruded_cylinder_strip_continues_on_its_cylinder() {
        let sheet = cylinder_strip(FRAC_PI_2);
        let top = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0);
        let up = extend_surface(&sheet, &[top], &natural(5.0)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 25.0;
        assert!(rel(area(&up), want) < 1e-3, "{} vs {want}", area(&up)); // (measured on meshes)
        let round = extend_surface(&sheet, &[Vec3::new(0.0, 10.0, 10.0)], &natural(5.0)).unwrap();
        let want = 10.0 * (FRAC_PI_2 + 0.5) * 20.0;
        assert!(rel(area(&round), want) < 1e-3, "{} vs {want}", area(&round)); // (measured on meshes)
        assert!(matches!(crate::face_surface(&round, 0), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6));
    }

    /// #34464's strip (0° to 90°, radius 10, 20 tall) continued in Tangent mode past its straight
    /// edge at (0, 10). The continuation used to curl back round the axis and, from 26 mm on,
    /// through the face (#34307). Since #31971 it runs off flat: the plane y = 10, tangent to the
    /// cylinder there, out to x = −d. A tangent line never re-enters its circle, so nothing
    /// crosses the face at any distance. Each extension builds as one face, of area
    /// 5π · 20 + d · 20, reaching x = −d at y = 10, with nothing said.
    #[test]
    fn a_tangent_extension_of_the_issues_strip_runs_off_flat_at_every_distance() {
        let c = cylinder_strip(FRAC_PI_2);
        let side = Vec3::new(0.0, 10.0, 10.0);
        for d in [15.0, 26.0, 30.0, 40.0] {
            let (out, notes) = extend_surface_noted(&c, &[side], &with(ExtendMode::Tangent, ExtendLimit::Distance(d), true)).unwrap();
            assert_eq!(out.face_count(), 1, "{d}");
            assert!(notes.is_empty(), "{d}: {notes:?}");
            let want = 5.0 * PI * 20.0 + d * 20.0;
            let m = measure(&out).unwrap();
            let got = m.area;
            assert!((got - want).abs() < want * 1e-6, "{d}: {got} vs {want}");
            let bb = m.bbox;
            assert!((bb.min.x + d).abs() < 1e-6 && (bb.max.y - 10.0).abs() < 1e-6, "{d}: {bb:?}");
        }
    }

    /// The same strip run off a short way (#35351). Its one face is then a single spline: the
    /// arc's knot span (5π wide) and the run-off's straight one. The check for running back
    /// through the face splits that face along the old edge; the arc's piece keeps the whole
    /// spline, its trims over the arc's span alone. Where the arc's span is the wider (5, 8, 10
    /// and 12 mm), SMLib's import took that piece for the cylinder its trims lie on but compared
    /// the two over the whole spline, run-off and all, and refused the piece ("a surface its
    /// analytic form does not match"): the check could not be made, and the extension came with
    /// a note saying so. At 15 mm the run-off's span is the wider, no cylinder is read and the
    /// piece stays a spline, so it was checked. Nothing crosses the face at any distance (the
    /// run-off is tangent to the circle), so each builds as one face, of area 5π · 20 + d · 20,
    /// with nothing said.
    #[test]
    fn a_short_tangent_run_off_of_the_issues_strip_is_checked_without_a_note() {
        let c = cylinder_strip(FRAC_PI_2);
        let side = Vec3::new(0.0, 10.0, 10.0);
        for d in [5.0, 8.0, 10.0, 12.0, 15.0] {
            let (out, notes) = extend_surface_noted(&c, &[side], &with(ExtendMode::Tangent, ExtendLimit::Distance(d), true)).unwrap();
            assert_eq!(out.face_count(), 1, "{d}");
            assert!(notes.is_empty(), "{d}: {notes:?}");
            let want = 5.0 * PI * 20.0 + d * 20.0;
            let got = measure(&out).unwrap().area;
            assert!((got - want).abs() < want * 1e-6, "{d}: {got} vs {want}");
        }
    }

    /// The strip run off 5 mm, then split by the plane x = 0, which runs along the old edge: the
    /// arc's piece keeps the whole spline with trims over the arc alone (as in
    /// [`a_short_tangent_run_off_of_the_issues_strip_is_checked_without_a_note`]). SMLib's import
    /// refused that piece, so every operation that goes through SMLib failed on the split sheet.
    /// Thickened 1 mm it is what the unsplit sheet thickens to: the quarter annulus from radius
    /// 10 to 11 and the 5 × 1 slab off the run-off, 20 tall: 20 · (π/4 · (11² − 10²) + 5).
    #[test]
    fn a_short_run_off_split_along_the_old_edge_still_thickens() {
        let c = cylinder_strip(FRAC_PI_2);
        let (out, _) = extend_surface_noted(&c, &[Vec3::new(0.0, 10.0, 10.0)], &with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true)).unwrap();
        let along = SplitTool::Plane(Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap());
        let split = crate::split_faces(&out, &[0], &along).unwrap();
        assert_eq!(split.face_count(), 2);
        split.smlib().unwrap();
        let thick = crate::thicken(&split, 1.0, false).unwrap();
        let want = 20.0 * (FRAC_PI_4 * (121.0 - 100.0) + 5.0);
        let got = measure(&thick).unwrap().volume;
        assert!((got - want).abs() < want * 1e-6, "{got} vs {want}");
    }

    /// A sheet that really does run back through itself: one cubic span, a hook, from (0, 0)
    /// (control points (15, 0) and (4, 12)) to (4, 6), extruded 0…20. Its end tangent is
    /// P3 − P2 = (0, −6), straight down, so the flat Tangent run-off past the edge at (4, 6) is
    /// the plane x = 4 going down. The span is at x = 4 again near its start: x(t) =
    /// 45t(1 − t)² + 12t²(1 − t) + 4t³ = 4 at t ≈ 0.101, where y(t) = 36t²(1 − t) + 6t³ ≈ 0.34.
    /// So the run-off meets the face across the line (4, 0.34, z), about 5.66 below the edge.
    /// 3 mm on, it stops at y = 3, short of that line: checked, it builds as one face and says
    /// nothing. 10 mm on, it reaches y = −4, through the face. SMLib neither imprints the plane
    /// piece on the spline face there nor splits it along it (its trims fail the check), so the
    /// crossing is read on the piece's own grid ([`sampled_meetings`]) and refused. Natural
    /// continues the cubic past t = 1, which turns back too: 10 mm of arc on it reaches t ≈ 1.27
    /// at (7.15, −3.42), past the span's own point (5.30, 0.80) at t ≈ 0.16, so it is refused at
    /// 10, 15 and 20 mm as well.
    #[test]
    fn a_hooked_sheet_run_back_through_itself_is_never_passed_in_silence() {
        let v = Vec2::new;
        let hook = vec![Seg2::Cubic { p0: v(0.0, 0.0), p1: v(15.0, 0.0), p2: v(4.0, 12.0), p3: v(4.0, 6.0) }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[hook], 0.0, 20.0).unwrap();
        let end = Vec3::new(4.0, 6.0, 10.0);
        let tangent = |d: f64| with(ExtendMode::Tangent, ExtendLimit::Distance(d), true);
        let (short, notes) = extend_surface_noted(&sheet, &[end], &tangent(3.0)).unwrap();
        assert_eq!(short.face_count(), 1);
        assert!(notes.is_empty(), "{notes:?}");
        assert!((measure(&short).unwrap().bbox.min.y - 0.0).abs() < 1e-6, "{:?}", measure(&short).unwrap().bbox);
        for mode in [ExtendMode::Tangent, ExtendMode::Natural] {
            for d in [10.0, 15.0, 20.0] {
                let e = extend_surface_noted(&sheet, &[end], &with(mode, ExtendLimit::Distance(d), true)).unwrap_err().to_string();
                assert!(e.contains("run back through the face it extends"), "{mode:?} {d}: {e}");
            }
        }
    }

    /// #35119's sheet: the strip of [`a_tangent_extension_of_the_issues_strip_runs_off_flat_at_every_distance`]
    /// and a flat one (y = 0, x from 10 to 20) beside it, one sheet of two faces sharing the
    /// generator at (10, 0). The quarter cylinder's straight edge at (0, 10), a free edge, grows in
    /// Tangent mode alone, as the one-face strip does: since #31971 it runs off flat, the plane
    /// y = 10 out to x = −d, tangent to the cylinder there, so it never comes back to the quarter
    /// cylinder, and it stays at y = 10, clear of the flat face at y = 0. Each distance builds two
    /// faces, of area 5π · 20 + 10 · 20 + d · 20, reaching x = −d, and says nothing (the check of
    /// the grown face against itself is made and finds nothing). Natural, the extension stays on
    /// the cylinder (90° to 239°, clear of the flat face): 26 · 20 more, no test made. Both far
    /// edges picked, the flat face's at (20, 0) too, which runs on in its own plane to x = 20 + d:
    /// d · 20 more on each face, nothing said.
    #[test]
    fn a_tangent_extension_of_the_issues_two_face_sheet_runs_off_flat_at_every_distance() {
        let quarter = vec![
            Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(10.0, 0.0) },
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 },
        ];
        let c = crate::extrude_sheet(&Plane::XY, &[quarter], 0.0, 20.0).unwrap();
        assert_eq!(c.face_count(), 2);
        let base = 5.0 * PI * 20.0 + 200.0;
        let (side, far) = (Vec3::new(0.0, 10.0, 10.0), Vec3::new(20.0, 0.0, 10.0));
        let tangent = |d: f64| with(ExtendMode::Tangent, ExtendLimit::Distance(d), true);
        for d in [15.0, 26.0, 30.0, 40.0] {
            let (out, notes) = extend_surface_noted(&c, &[side], &tangent(d)).unwrap();
            assert_eq!(out.face_count(), 2, "{d}");
            assert!(notes.is_empty(), "{d}: {notes:?}");
            let want = base + d * 20.0;
            let m = measure(&out).unwrap();
            assert!((m.area - want).abs() < want * 1e-6, "{d}: {} vs {want}", m.area);
            let bb = m.bbox;
            assert!((bb.min.x + d).abs() < 1e-6 && (bb.max.y - 10.0).abs() < 1e-6, "{d}: {bb:?}");
        }
        let round = extend_surface(&c, &[side], &natural(26.0)).unwrap();
        assert_eq!(round.face_count(), 2);
        assert!(rel(area(&round), base + 520.0) < 1e-3, "{}", area(&round)); // (measured on meshes)
        for d in [15.0, 26.0] {
            let (both, notes) = extend_surface_noted(&c, &[side, far], &tangent(d)).unwrap();
            assert_eq!(both.face_count(), 2, "{d}");
            assert!(notes.is_empty(), "{d}: {notes:?}");
            let want = base + 2.0 * d * 20.0;
            let m = measure(&both).unwrap();
            assert!((m.area - want).abs() < want * 1e-6, "{d}: {} vs {want}", m.area);
            assert!((m.bbox.min.x + d).abs() < 1e-6 && (m.bbox.max.x - 20.0 - d).abs() < 1e-6, "{d}: {:?}", m.bbox);
        }
    }

    /// The same hook where its crossing was passed with only the "not checked" note (#35351).
    ///
    /// Natural continues the cubic, x = 45t − 78t² + 37t³ and y = 36t² − 30t³, past t = 1. It is at
    /// one point at t and s where, with p = t + s and q = ts, 45 − 78p + 37(p² − q) = 0 and
    /// 36p − 30(p² − q) = 0: p = 45/33.6 and q = p² − 1.2p, so t ≈ 0.1579 and s ≈ 1.1814, 5.41 mm
    /// of arc past the edge. The grid's lines lay over the whole spline, t = 0 to 1.358 at 16 mm, and
    /// none fell between the edge and the crossing clear of the edge. Tangent's crossing, 5.62 mm
    /// below the edge, was missed so at 60 mm; at 100 and 150 mm only that grid has a line short
    /// of it, so these stay refused.
    ///
    /// Curvature at 24 to 26 mm turns back up over the edge's height, so the sweep that splits the
    /// extension off cuts it in two, and the piece read first, undecided, ended the check before
    /// the other. From 28 mm on that split is refused itself, and nothing was read. In both the
    /// extension passes the span at t ≈ 0.15 (its own spline evaluated apart from the kernel),
    /// as Natural's does.
    #[test]
    fn a_hooked_sheet_run_back_through_itself_is_refused_at_the_distances_it_was_only_noted() {
        let v = Vec2::new;
        let hook = vec![Seg2::Cubic { p0: v(0.0, 0.0), p1: v(15.0, 0.0), p2: v(4.0, 12.0), p3: v(4.0, 6.0) }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[hook], 0.0, 20.0).unwrap();
        let end = Vec3::new(4.0, 6.0, 10.0);
        let extended = |mode, d: f64| extend_surface_noted(&sheet, &[end], &with(mode, ExtendLimit::Distance(d), true));
        for (mode, distances) in [
            (ExtendMode::Natural, [15.5, 16.0, 25.0, 26.0, 40.0]),
            (ExtendMode::Tangent, [25.0, 40.0, 60.0, 100.0, 150.0]),
            (ExtendMode::Curvature, [24.0, 25.0, 26.0, 30.0, 40.0]),
        ] {
            for d in distances {
                match extended(mode, d) {
                    Ok((_, notes)) => panic!("{mode:?} {d}: built, {notes:?}"),
                    Err(e) => assert!(e.to_string().contains("run back through the face it extends"), "{mode:?} {d}: {e}"),
                }
            }
        }
        // Short of the crossing each builds, checked, with nothing said.
        for (mode, d) in [(ExtendMode::Natural, 5.0), (ExtendMode::Tangent, 5.0), (ExtendMode::Curvature, 8.0)] {
            let (short, notes) = extended(mode, d).unwrap();
            assert_eq!(short.face_count(), 1, "{mode:?} {d}");
            assert!(notes.is_empty(), "{mode:?} {d}: {notes:?}");
        }
    }

    /// #38598: a flat middle 20 wide between two bends of radius 5, 20 long, both bends cut at
    /// 45° by one plane (y = 5√½ − 5), so each end edge is trimmed within its cylinder, as every
    /// face of a STEP import is. The two ends share no vertex: two chains. Tangent, both picked
    /// together, each runs off flat at 45° as it does alone: two strips sewn on, five faces, the
    /// 10 edges and 3 more a strip, nothing said. The sheet's section is 20 + 2 · 5π/4 long, so
    /// d on each end makes the area (20 + 5π/2 + 2d) · 20, the ends at x = ±(10 + (5 + d)√½) and
    /// y = 5√½ − 5 − d√½. 10 is past the 5π/4 of cylinder left, which used to be refused; 3 is
    /// short of it, which used to bend on. Up to the plane y = −5 a strip is 5√½ / √½ = 5 long.
    #[test]
    fn a_tangent_extension_of_two_trimmed_ends_runs_each_off_flat() {
        let half = 0.5f64.sqrt();
        let cap = vec![
            Seg2::Arc { center: Vec2::new(10.0, -5.0), radius: 5.0, start: 0.0, sweep: FRAC_PI_2 },
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(-10.0, 0.0) },
            Seg2::Arc { center: Vec2::new(-10.0, -5.0), radius: 5.0, start: FRAC_PI_2, sweep: FRAC_PI_2 },
        ];
        let whole = crate::extrude_sheet(&Plane::XY, &[cap], 0.0, 20.0).unwrap();
        let (x, y) = (10.0 + 5.0 * half, 5.0 * half - 5.0);
        let level = |y: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, y, 0.0), Vec3::Y).unwrap());
        let s = crate::trim(&whole, &level(y), Vec3::new(0.0, 0.0, 10.0)).unwrap();
        assert_eq!((s.face_count(), edges(&s)), (3, 10));
        let ends = [Vec3::new(x, y, 10.0), Vec3::new(-x, y, 10.0)];
        let r = s.record();
        assert_eq!(picked_chains(r, &ends, &edges_at(r, s.size(), &ends).unwrap()).unwrap().len(), 2);

        let floor = level(-5.0);
        for (limit, d) in [(ExtendLimit::Distance(10.0), 10.0), (ExtendLimit::Distance(3.0), 3.0), (ExtendLimit::UpTo(&floor), 5.0)] {
            let (out, notes) = extend_surface_noted(&s, &ends, &with(ExtendMode::Tangent, limit, true)).unwrap_or_else(|e| panic!("{d}: {e}"));
            assert!(notes.is_empty(), "{d}: {notes:?}");
            assert_eq!((out.face_count(), edges(&out)), (5, 16), "{d}");
            let m = measure(&out).unwrap();
            let want = (20.0 + 2.5 * PI + 2.0 * d) * 20.0;
            assert!(rel(m.area, want) < 1e-6, "{d}: {} vs {want}", m.area);
            let tip = x + d * half;
            assert!((m.bbox.max.x - tip).abs() < 1e-6 && (m.bbox.min.x + tip).abs() < 1e-6, "{d}: {:?}", m.bbox);
            assert!((m.bbox.min.y - (y - d * half)).abs() < 1e-6, "{d}: {:?}", m.bbox);
        }
    }

    /// #35119: the hook of [`a_hooked_sheet_run_back_through_itself_is_never_passed_in_silence`]
    /// with a flat face before it (y = 0, x from −10 to 0, met tangent at (0, 0)), one sheet of
    /// two faces. The hook's edge at (4, 6) grows alone, in Tangent mode: its flat run-off is the
    /// plane x = 4 going down, as on the one-face hook, so it meets the hook along (4, 0.34, z) and
    /// never comes near the flat face (x ≤ 0). The test of a grown face against the sheet's other
    /// faces finds nothing there, and the one-face test was made only on a sheet of one face, so
    /// on #34728 10 mm on built through the hook with nothing said. Now each grown face is tested
    /// against itself as it was, as a one-face sheet is: 3 mm on, short of the line, it is checked
    /// and builds two faces saying nothing; 10 mm on, to y = −4, the check finds the crossing and
    /// the extension is refused, as on one face.
    #[test]
    fn a_hooked_face_of_a_two_face_sheet_run_back_through_itself_is_never_passed_in_silence() {
        let v = Vec2::new;
        let profile = vec![
            Seg2::Line { a: v(-10.0, 0.0), b: v(0.0, 0.0) },
            Seg2::Cubic { p0: v(0.0, 0.0), p1: v(15.0, 0.0), p2: v(4.0, 12.0), p3: v(4.0, 6.0) },
        ];
        let sheet = crate::extrude_sheet(&Plane::XY, &[profile], 0.0, 20.0).unwrap();
        assert_eq!(sheet.face_count(), 2);
        let end = Vec3::new(4.0, 6.0, 10.0);
        let tangent = |d: f64| with(ExtendMode::Tangent, ExtendLimit::Distance(d), true);
        let (short, notes) = extend_surface_noted(&sheet, &[end], &tangent(3.0)).unwrap();
        assert_eq!(short.face_count(), 2);
        assert!(notes.is_empty(), "{notes:?}");
        assert!((measure(&short).unwrap().bbox.min.y - 0.0).abs() < 1e-6, "{:?}", measure(&short).unwrap().bbox);
        let e = extend_surface_noted(&sheet, &[end], &tangent(10.0)).unwrap_err().to_string();
        assert!(e.contains("run back through the face it extends"), "{e}");
    }

    /// The verdict on #34464's self-crossing read: a crossing is the typed refusal, none passes
    /// without a word, a stop still ends the work, and a read that could not be made at all (a
    /// split refused, the kernel's words kept) leaves the extension built with a note that it was
    /// not checked, never a silent pass. The kernel failing inside ends a one-face check
    /// ([`halts`]) but only leaves the note on a face of several ([`was_stopped`], #35119).
    #[test]
    fn a_self_crossing_check_that_cannot_be_made_says_so() {
        let never = |_: &KernelError| false;
        let e = crossing_verdict(Ok(true), never).unwrap_err().to_string();
        assert!(e.contains("run back through the face it extends"), "{e}");
        assert_eq!(crossing_verdict(Ok(false), never), Ok(None));
        let stop = KernelError::Stopped("split: cancelled".into());
        assert_eq!(crossing_verdict(Err(stop.clone()), never), Err(stop));
        let halted = KernelError::Internal("panic".into());
        assert_eq!(crossing_verdict(Err(halted.clone()), |e| matches!(e, KernelError::Internal(_))), Err(halted.clone()));
        // A one-face sheet's check (`halts`, as since #34728): the kernel failing inside ends
        // the work. A face of several (`was_stopped`, #35119): main built it unchecked, so the same
        // failure builds it with the note, in the kernel's words; a stop still ends the work.
        assert_eq!(crossing_verdict(Err(halted.clone()), halts), Err(halted.clone()));
        assert_eq!(
            crossing_verdict(Err(halted), was_stopped),
            Ok(Some(ExtendNote::SelfCrossingUnchecked { why: "kernel internal error: panic".into() }))
        );
        let stop = KernelError::Stopped("split: cancelled".into());
        assert_eq!(crossing_verdict(Err(stop.clone()), was_stopped), Err(stop.clone()));
        // The several-face loop itself: a face whose check the kernel failed in is built with
        // the note; a stopped one ends the work.
        let grew = |picked: Result<Vec<(usize, usize)>>| Grew { was: cylinder_strip(FRAC_PI_2), now: cylinder_strip(FRAC_PI_2), picked };
        assert_eq!(
            grown_faces_run_back_through_nothing(&[grew(Err(KernelError::Internal("panic".into())))], ExtendMode::Tangent),
            Ok(vec![ExtendNote::SelfCrossingUnchecked { why: "kernel internal error: panic".into() }])
        );
        assert_eq!(grown_faces_run_back_through_nothing(&[grew(Err(stop.clone()))], ExtendMode::Tangent), Err(stop));
        let refused = KernelError::Failed("SMLib extend: a classification found 0 nearest points".into());
        assert_eq!(
            crossing_verdict(Err(refused), never),
            Ok(Some(ExtendNote::SelfCrossingUnchecked { why: "SMLib extend: a classification found 0 nearest points".into() }))
        );
        let invalid = KernelError::Invalid("a mesh body has no faces to extend".into());
        assert_eq!(
            crossing_verdict(Err(invalid), never),
            Ok(Some(ExtendNote::SelfCrossingUnchecked { why: "invalid input: a mesh body has no faces to extend".into() }))
        );
    }

    /// The parts of an extension are read in the order a split happens to give them, so what they
    /// say together must not hang on it: a crossing in one is refused whatever the others met, and
    /// with none, the kernel failing inside one part is never hidden behind another's refusal
    /// (it was, where the refusal came first), nor a call out of its allowance behind either. A
    /// cancel ends the work with no further part read.
    #[test]
    fn a_self_crossing_check_does_not_depend_on_the_order_of_the_pieces() {
        let refused = || Err(KernelError::Failed("split: refused".into()));
        let internal = || Err(KernelError::Internal("panic".into()));
        let spent = || Err(KernelError::Stopped("split: out of fuel".into()));
        for (one, other, together) in [
            (refused(), Ok(true), Ok(true)),
            (internal(), Ok(true), Ok(true)),
            (spent(), Ok(true), Ok(true)),
            (Ok(false), Ok(true), Ok(true)),
            (Ok(false), refused(), refused()),
            (Ok(false), internal(), internal()),
            (refused(), internal(), internal()),
            (refused(), spent(), spent()),
            (internal(), spent(), spent()),
            (Ok(false), Ok(false), Ok(false)),
        ] {
            assert_eq!(crossing_in_any([one.clone(), other.clone()]), together, "{one:?}, {other:?}");
            assert_eq!(crossing_in_any([other.clone(), one.clone()]), together, "{other:?}, {one:?}");
        }
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let mut read = 0;
        let parts = [refused(), Ok(true)].into_iter().inspect(|_| read += 1);
        assert_eq!(stop.within(|| crossing_in_any(parts)), refused());
        assert_eq!(read, 1);
    }

    /// #34464's strip: the 15 mm Tangent extension, checked and clear of its face, says nothing;
    /// a plane's and a cylinder's Natural extension need no check and say nothing either.
    #[test]
    fn a_checked_or_unneeded_self_crossing_check_says_nothing() {
        let c = cylinder_strip(FRAC_PI_2);
        let side = Vec3::new(0.0, 10.0, 10.0);
        for mode in [ExtendMode::Tangent, ExtendMode::Natural] {
            let (out, notes) = extend_surface_noted(&c, &[side], &with(mode, ExtendLimit::Distance(15.0), true)).unwrap();
            assert_eq!(out.face_count(), 1, "{mode:?}");
            assert!(notes.is_empty(), "{mode:?}: {notes:?}");
        }
    }

    /// Curved sheets whose extensions run away from their faces, a guard on the self-crossing
    /// read (#35351): the parabola z = x²/20 past x = 10 (Tangent and Curvature, 10 mm: it opens
    /// upward, and both continuations rise away from it), and the S-shaped cubic of
    /// [`tangent_runs_off_flat_where_the_surface_bends_only_past_the_edge`], untrimmed, past
    /// either end (Natural 10 and 30, Curvature 10, Tangent 10: each end bends away from the rest
    /// of the S). Each is checked (none is a surface's own continuation) and builds as one face
    /// with nothing said: the crossing read refuses nothing that does not cross.
    #[test]
    fn extensions_clear_of_their_faces_are_checked_and_say_nothing() {
        let v = Vec2::new;
        let s = vec![Seg2::Cubic { p0: v(-10.0, 5.0), p1: v(-10.0 / 3.0, 0.0), p2: v(10.0 / 3.0, 0.0), p3: v(10.0, -5.0) }];
        let s_curve = crate::extrude_sheet(&Plane::XZ, &[s], 0.0, 10.0).unwrap();
        let p = parabola();
        let mut cases: Vec<(&str, &Body, Vec3, ExtendMode, f64)> = vec![
            ("parabola", &p, Vec3::new(10.0, 5.0, 5.0), ExtendMode::Tangent, 10.0),
            ("parabola", &p, Vec3::new(10.0, 5.0, 5.0), ExtendMode::Curvature, 10.0),
        ];
        for at in [Vec3::new(10.0, 5.0, 5.0), Vec3::new(-10.0, 5.0, -5.0)] {
            for (mode, d) in [(ExtendMode::Natural, 10.0), (ExtendMode::Natural, 30.0), (ExtendMode::Curvature, 10.0), (ExtendMode::Tangent, 10.0)] {
                cases.push(("S-curve", &s_curve, at, mode, d));
            }
        }
        for (what, sheet, at, mode, d) in cases {
            let (out, notes) = extend_surface_noted(sheet, &[at], &with(mode, ExtendLimit::Distance(d), true))
                .unwrap_or_else(|e| panic!("{what} at {at:?}, {mode:?} {d}: {e}"));
            assert_eq!(out.face_count(), 1, "{what} at {at:?}, {mode:?} {d}");
            assert!(notes.is_empty(), "{what} at {at:?}, {mode:?} {d}: {notes:?}");
        }
    }

    /// The parabolic B-spline sheet z = x²/20 (0 ≤ x, y ≤ 10) extended 5 past its edge x = 10,
    /// naturally: the parabola itself continues, 5 mm of arc further (to x* where its arc
    /// length grows by 5): area 10 · (s(10) + 5), reaching z = x*²/20.
    #[test]
    fn a_bspline_extended_naturally() {
        let p = parabola();
        let base = 10.0 * parabola_arc(10.0);
        assert!(rel(area(&p), base) < 1e-4, "{} vs {base}", area(&p)); // (measured on meshes)
        let edge = [Vec3::new(10.0, 5.0, 5.0)];
        let nat = extend_surface(&p, &edge, &natural(5.0)).unwrap();
        let (mut lo, mut hi) = (10.0, 20.0);
        for _ in 0..100 {
            let m = 0.5 * (lo + hi);
            if parabola_arc(m) - parabola_arc(10.0) < 5.0 { lo = m } else { hi = m }
        }
        let x = 0.5 * (lo + hi);
        let bb = measure(&nat).unwrap().bbox;
        assert!((bb.max.x - x).abs() < 1e-6 && (bb.max.z - x * x / 20.0).abs() < 1e-6, "{bb:?} vs x* = {x}");
        assert!(rel(area(&nat), base + 50.0) < 1e-4, "{} vs {}", area(&nat), base + 50.0); // (measured on meshes)
        assert_eq!(nat.face_count(), 1);
    }

    /// Back to the surface's own bounds: the half saddle (a B-spline over 0…10 × 0…10, x from 0
    /// to 5) goes back to its whole patch; the half cylinder trimmed by a slanted plane (top
    /// from z = 15 down to 10 and back) goes back to its span, heights 0…15: 150π.
    #[test]
    fn extended_back_to_the_surfaces_bounds() {
        let front = (Plane::XZ, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }]);
        let back = (Plane { origin: Vec3::new(0.0, 10.0, 0.0), ..Plane::XZ }, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, -10.0) }]);
        let saddle = crate::loft_sheet(&[front, back]).unwrap();
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(5.0, 0.0, 0.0), Vec3::X).unwrap());
        let half = crate::trim(&saddle, &cut, Vec3::new(1.0, 5.0, 0.5)).unwrap();
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        let whole = extend_surface(&half, &[Vec3::new(5.0, 5.0, 2.5)], &bounds).unwrap();
        let bb = measure(&whole).unwrap().bbox;
        assert!((bb.max.x - 10.0).abs() < 1e-9 && (bb.max.z - 10.0).abs() < 1e-9, "{bb:?}");
        // Already there: refused.
        assert!(extend_surface(&whole, &[Vec3::new(10.0, 5.0, 5.0)], &bounds).is_err());

        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.5, 1.0)).unwrap());
        let cut = crate::trim(&sheet, &tool, Vec3::new(0.0, 10.0, 1.0)).unwrap();
        let back = extend_surface(&cut, &[Vec3::new(0.0, 10.0, 10.0)], &bounds).unwrap();
        let a = area(&back);
        assert!(rel(a, 150.0 * PI) < 1e-3, "{a} vs {}", 150.0 * PI); // (measured on meshes)
        assert!((measure(&back).unwrap().bbox.max.z - 15.0).abs() < 1e-6);
    }

    /// Back to the bounds goes the face whose edge is picked, where another lies on it (#34052).
    /// Triangle A, (0, 0) (20, 0) (20, 20), and triangle B, (0, 0) (20, 20) (-6, 20), sewn along their
    /// diagonal. A untrimmed is the square 20 · 20 = 400 over most of B, B untrimmed its span
    /// 26 · 20 = 520 over all of A; the other, extended back to its bounds from an edge only it has
    /// (B's side at (-3, 10), A's diagonal at (10, 10)), makes the two 920, less its own hole of
    /// radius 1, which Extend keeps. The holes change the order of the faces: found by a point inside
    /// it, the face extended was the other one, already on its bounds, and refused.
    #[test]
    fn the_face_picked_goes_back_to_its_bounds_where_another_lies_on_it() {
        let holed = |outer: &[Vec2], hole: Option<Vec2>| {
            let holes = hole.iter().map(|&c| Loop2::circle(c, 1.0).reversed()).collect();
            patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(outer), holes }).unwrap()
        };
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        for (in_a, in_b) in [(false, false), (true, false), (false, true), (true, true)] {
            let a = holed(&[Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0)], in_a.then_some(Vec2::new(17.0, 8.0)));
            let b = holed(&[Vec2::ZERO, Vec2::new(20.0, 20.0), Vec2::new(-6.0, 20.0)], in_b.then_some(Vec2::new(4.0, 17.0)));
            let sheet = crate::stitch(&[&a, &b], 1e-3).unwrap();
            assert_eq!((sheet.is_surface(), sheet.face_count()), (true, 2));
            let (in_first, in_second) = (Vec3::new(15.0, 5.0, 0.0), Vec3::new(5.0, 15.0, 0.0));
            for (untrimmed, edge, hole) in [(in_first, Vec3::new(-3.0, 10.0, 0.0), in_b), (in_second, Vec3::new(10.0, 10.0, 0.0), in_a)] {
                let case = format!("holes in A {in_a}, in B {in_b}, extended at {edge:?}");
                let face = sheet.face_at(untrimmed, 1e-6).unwrap();
                let once = crate::untrim(&sheet, face, crate::UntrimHoles::All, true, true).unwrap();
                let out = extend_surface(&once, &[edge], &bounds).unwrap_or_else(|e| panic!("{case}: {e}"));
                let want = 920.0 - if hole { PI } else { 0.0 };
                assert_eq!(out.face_count(), 2, "{case}");
                assert!(rel(area(&out), want) < 1e-3, "{case}: {} vs {want}", area(&out)); // (measured on meshes)
            }
        }
    }

    /// The two arcs of [`parabola_pair`].
    fn parabola_spans() -> [Seg2; 2] {
        let v = Vec2::new;
        let c = |p0, p1, p2, p3| Seg2::Cubic { p0, p1, p2, p3 };
        [c(v(0.0, 0.0), v(8.0, 4.0), v(16.0, 4.0), v(24.0, 0.0)), c(v(24.0, 0.0), v(28.0, 8.0), v(28.0, 16.0), v(24.0, 24.0))]
    }

    /// The plane square to `n`, `d` along it from the origin, as a trim's tool.
    fn across(n: Vec3, d: f64) -> SplitTool<'static> {
        SplitTool::Plane(Plane::from_normal(n * d, n).unwrap())
    }

    /// The faces of the edges at `at` back on their bounds, with what is said of it.
    fn back(b: &Body, at: &[Vec3]) -> (Body, Vec<ExtendNote>) {
        extend_surface_noted(b, at, &with(ExtendMode::Natural, ExtendLimit::Bounds, true)).unwrap()
    }

    /// The faces, shells and edges of `b`.
    fn counts(b: &Body) -> (usize, usize, usize) {
        (b.face_count(), b.shell_count(), edges(b))
    }

    /// Every order of three things.
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];

    /// #34039's sheet: the parabola y = x (24 − x) / 48 from (0, 0) to (24, 0) (its quadratic
    /// Bézier (0, 0), (12, 6), (24, 0) raised to the cubic (0, 0), (8, 4), (16, 4), (24, 0)), and
    /// the same arc turned a quarter about (24, 0) up to (24, 24), extruded 0…20 along Z and cut
    /// at z = 10: two faces sewn along x = 24, y = 0 from z = 0 to 10. Each arc is
    /// L = ∫₀²⁴ √(1 + (1/2 − x/24)²) dx = 48 ∫₀^½ √(1 + t²) dt = 6√5 + 24 asinh(1/2)
    /// = 24.965491666…; the sheet as cut is 2 · 10 L. Returns it and L.
    fn parabola_pair() -> (Body, f64) {
        let sheet = crate::extrude_sheet(&Plane::XY, &[parabola_spans().to_vec()], 0.0, 20.0).unwrap();
        let half = crate::trim(&sheet, &across(Vec3::Z, 10.0), Vec3::new(12.0, 3.0, 5.0)).unwrap();
        let l = 6.0 * 5f64.sqrt() + 24.0 * 0.5f64.det_asinh();
        assert_eq!((half.face_count(), half.shell_count()), (2, 1));
        assert!(rel(area(&half), 20.0 * l) < 1e-7, "{} vs {}", area(&half), 20.0 * l);
        (half, l)
    }

    /// #34039: both faces' top edges back to the bounds in one feature, each face back on its own
    /// surface's box (0…20 high): 2 · 20 L, the two faces sewn along the whole of x = 24, y = 0
    /// (z 0…20), one shell of 4 + 4 − 1 = 7 edges. Before, refused ("not supported yet"). Both
    /// faces are the faces they were, bounded differently. Picked again, they are refused: already
    /// on their bounds.
    #[test]
    fn two_faces_go_back_to_their_bounds_sewn_along_their_seam() {
        let (half, l) = parabola_pair();
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        let tops = [Vec3::new(12.0, 3.0, 10.0), Vec3::new(27.0, 12.0, 10.0)];
        let back = extend_surface(&half, &tops, &bounds).unwrap();
        assert!(rel(area(&back), 40.0 * l) < 1e-7, "{} vs {}", area(&back), 40.0 * l);
        assert_eq!((back.face_count(), back.shell_count(), edges(&back)), (2, 1, 7));
        assert!(edge_between(&back, Vec3::new(24.0, 0.0, 0.0), Vec3::new(24.0, 0.0, 20.0), 2), "the seam is sewn all along");
        let changes: Vec<Change> = back.history().unwrap().faces.iter().map(|f| f.change).collect();
        assert_eq!(changes, [Change::Modified, Change::Modified]);
        let again = [Vec3::new(12.0, 3.0, 20.0), Vec3::new(27.0, 12.0, 20.0)];
        assert!(extend_surface(&back, &again, &bounds).unwrap_err().to_string().contains("already lies on its surface's bounds"));
    }

    /// One face of #34039's sheet back to its bounds stays sewn to the other: 10 L + 20 L = 30 L,
    /// one shell, the seam shared from z = 0 to 10 and the untrimmed face's side free on from 10
    /// to 20 (its side split at the other face's corner): 4 + 1 + 4 − 1 = 8 edges. Before, the
    /// face was untrimmed apart from the other: two shells. Only the picked face changed.
    #[test]
    fn one_face_back_to_its_bounds_stays_sewn_to_the_face_beside_it() {
        let (half, l) = parabola_pair();
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        let back = extend_surface(&half, &[Vec3::new(12.0, 3.0, 10.0)], &bounds).unwrap();
        assert!(rel(area(&back), 30.0 * l) < 1e-7, "{} vs {}", area(&back), 30.0 * l);
        assert_eq!((back.face_count(), back.shell_count(), edges(&back)), (2, 1, 8));
        let (low, mid, top) = (Vec3::new(24.0, 0.0, 0.0), Vec3::new(24.0, 0.0, 10.0), Vec3::new(24.0, 0.0, 20.0));
        assert!(edge_between(&back, low, mid, 2) && edge_between(&back, mid, top, 1), "sewn up to z = 10, free above");
        let mut changes: Vec<Change> = back.history().unwrap().faces.iter().map(|f| f.change).collect();
        changes.sort_by_key(|c| *c == Change::Modified);
        assert_eq!(changes, [Change::Kept, Change::Modified]);
    }

    /// #34039 on three faces: the spans of [`spline_spans`] are congruent (the second the first
    /// mirrored in x = 15, the third the first moved 30 along x), so each is a third of the sheet
    /// `A`, cut at z = 10 to `A / 2`. The middle one back to its bounds: `A / 2 + A / 6`; the two
    /// ends: `A / 2 + A / 3`. Either way one shell, every seam shared as before.
    #[test]
    fn faces_of_three_go_back_to_their_bounds_sewn_to_the_rest() {
        let whole = area(&spline_spans());
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 10.0), Vec3::Z).unwrap());
        let half = crate::trim(&spline_spans(), &cut, Vec3::new(7.5, 2.5, 5.0)).unwrap();
        assert_eq!((half.face_count(), edges(&half)), (3, 10));
        assert!(rel(area(&half), whole / 2.0) < 1e-7);
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        let middle = extend_surface(&half, &[Vec3::new(22.5, 2.5, 10.0)], &bounds).unwrap();
        assert!(rel(area(&middle), whole * 2.0 / 3.0) < 1e-7, "{} vs {}", area(&middle), whole * 2.0 / 3.0);
        let ends = extend_surface(&half, &[Vec3::new(7.5, 2.5, 10.0), Vec3::new(37.5, 2.5, 10.0)], &bounds).unwrap();
        assert!(rel(area(&ends), whole * 5.0 / 6.0) < 1e-7, "{} vs {}", area(&ends), whole * 5.0 / 6.0);
        // Cut, 3 · 4 edges less the 2 seams: 10. The middle back: its two seams split at z = 10,
        // 6 + 4 + 4 − 2 = 12; the ends back: one seam of each split, 5 + 4 + 5 − 2 = 12.
        for (out, what, modified) in [(&middle, "middle", 1), (&ends, "ends", 2)] {
            assert_eq!((out.face_count(), out.shell_count(), edges(out)), (3, 1, 12), "{what}");
            let changes: Vec<Change> = out.history().unwrap().faces.iter().map(|f| f.change).collect();
            assert_eq!(changes.iter().filter(|c| **c == Change::Modified).count(), modified, "{what}: {changes:?}");
            assert_eq!(changes.iter().filter(|c| **c == Change::Kept).count(), 3 - modified, "{what}: {changes:?}");
            for (x, y) in [(15.0, 5.0), (30.0, 0.0)] {
                assert!(edge_between(out, Vec3::new(x, y, 0.0), Vec3::new(x, y, 10.0), 2), "{what}: the seam at x = {x} is sewn");
            }
        }
    }

    /// A single face that can't be sewn back is untrimmed in place for any failure, a kernel
    /// failure inside included, but not for work stopped: that is passed on.
    #[test]
    fn a_face_not_sewn_back_falls_back_unless_the_work_stopped() {
        assert!(falls_back(&KernelError::Invalid("apart".into())));
        assert!(falls_back(&KernelError::Failed("sew".into())));
        assert!(falls_back(&KernelError::Internal("panic".into())));
        assert!(!falls_back(&KernelError::Stopped("cancelled".into())));
    }

    /// Work that runs out of its allowance going back to the bounds is stopped work, for one face
    /// as for two: neither the untrim in place nor the refusal of faces that can't be sewn. So
    /// from the check of the sewn sheet, which asks the kernel whether the old seam is still
    /// sewn, and from the whole of it at any allowance: stopped, or the sheet it is without one.
    #[test]
    fn work_out_of_fuel_going_back_to_the_bounds_is_stopped() {
        use solidcore_ops::fuel::{Fuel, within};
        let (half, _) = parabola_pair();
        for (faces, edges) in [(vec![0], 8), (vec![0, 1], 7)] {
            let alone = untrimmed_alone(&half, &faces).unwrap();
            let sewn = sewn_back_to_bounds(&half, &faces, &alone).unwrap().unwrap();
            assert_eq!(not_as_before(&half, &sewn, &alone).unwrap(), None, "{faces:?}");
            let spent = within(Fuel::Limit(0), || not_as_before(&half, &sewn, &alone));
            assert!(matches!(&spent, Err(KernelError::Stopped(m)) if m.contains("curve_on_edges_together")), "{faces:?}: {spent:?}");
            let (mut stops, mut built) = (0, false);
            for limit in std::iter::once(0).chain((0..24).map(|n| 1_u64 << n)) {
                let mut notes = Vec::new();
                match within(Fuel::Limit(limit), || back_to_bounds(&half, &faces, &mut notes)) {
                    Ok(out) => {
                        assert_eq!((counts(&out), notes), ((2, 1, edges), vec![]), "{faces:?}, {limit}");
                        built = true;
                        break;
                    }
                    Err(KernelError::Stopped(_)) => stops += 1,
                    Err(e) => panic!("{faces:?}, {limit}: {e}"),
                }
            }
            assert!(built && stops > 0, "{faces:?}: built {built}, stopped {stops} times");
        }
    }

    /// A face whose trim ran across its surface, not along its box: the saddle of
    /// [`extended_back_to_the_surfaces_bounds`] cut at x = 5 into halves sewn along the cut. One
    /// half back on its bounds is the whole saddle, lying over the other half: it can't be sewn
    /// back along the cut, so it is untrimmed apart from it as before (two shells, area the saddle
    /// and the other half) and said to be. Both halves back together would lie on each other:
    /// refused. A face sewn back says nothing.
    #[test]
    fn faces_whose_bounds_part_are_untrimmed_apart_or_refused() {
        let front = (Plane::XZ, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }]);
        let back = (Plane { origin: Vec3::new(0.0, 10.0, 0.0), ..Plane::XZ }, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, -10.0) }]);
        let saddle = crate::loft_sheet(&[front, back]).unwrap();
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(5.0, 0.0, 0.0), Vec3::X).unwrap());
        let a = crate::trim(&saddle, &cut, Vec3::new(1.0, 5.0, 0.5)).unwrap();
        let b = crate::trim(&saddle, &cut, Vec3::new(9.0, 5.0, 4.5)).unwrap();
        let sewn = crate::surfaces::stitch(&[&a, &b], 1e-4).unwrap();
        assert_eq!((sewn.face_count(), sewn.shell_count()), (2, 1));
        let bounds = with(ExtendMode::Natural, ExtendLimit::Bounds, true);
        let (one, said) = extend_surface_noted(&sewn, &[Vec3::new(0.0, 5.0, 0.0)], &bounds).unwrap();
        assert_eq!((one.face_count(), one.shell_count()), (2, 2));
        assert_eq!(said, [ExtendNote::BoundsLeftApart { why: BoundsApart::Parted }]);
        assert_eq!((joining_edges(sewn.record()), joining_edges(one.record())), (1, 0));
        let want = area(&saddle) + area(&b);
        assert!(rel(area(&one), want) < 1e-7, "{} vs {want}", area(&one));
        let both = extend_surface(&sewn, &[Vec3::new(0.0, 5.0, 0.0), Vec3::new(10.0, 5.0, 5.0)], &bounds).unwrap_err();
        assert!(both.to_string().contains("don't meet again along the edges they shared"), "{both}");
        let (half, _) = parabola_pair();
        let (_, said) = extend_surface_noted(&half, &[Vec3::new(12.0, 3.0, 10.0)], &bounds).unwrap();
        assert_eq!(said, Vec::new(), "sewn back");
    }

    /// The two faces of [`parabola_pair`] back on their bounds one after the other, in either
    /// order, are the sheet they are back in one feature: 2 · 20 L, one shell of 4 + 4 − 1 = 7
    /// edges, the seam one edge from z = 0 to 20. The second face meets one that already reaches
    /// to z = 20, its side split at z = 10 where the second one's corner was: the seam runs on past
    /// the edge they shared, and nothing is said of it.
    #[test]
    fn faces_back_on_their_bounds_one_after_the_other_are_sewn_all_along() {
        let (half, l) = parabola_pair();
        let tops = [Vec3::new(12.0, 3.0, 10.0), Vec3::new(27.0, 12.0, 10.0)];
        for [first, second] in [[0, 1], [1, 0]] {
            let (one, said) = back(&half, &[tops[first]]);
            assert_eq!((counts(&one), said), ((2, 1, 8), vec![]), "{first} first");
            let (both, said) = back(&one, &[tops[second]]);
            assert!(rel(area(&both), 40.0 * l) < 1e-7, "{first} first: {} vs {}", area(&both), 40.0 * l);
            assert_eq!((counts(&both), said), ((2, 1, 7), vec![]), "{first} first");
            assert!(edge_between(&both, Vec3::new(24.0, 0.0, 0.0), Vec3::new(24.0, 0.0, 20.0), 2), "{first} first: the seam is one edge");
            let mut changes: Vec<Change> = both.history().unwrap().faces.iter().map(|f| f.change).collect();
            changes.sort_by_key(|c| *c == Change::Modified);
            assert_eq!(changes, [Change::Kept, Change::Modified], "{first} first");
        }
    }

    /// The same beside a face that never was trimmed: the two arcs of [`parabola_pair`] extruded
    /// apart, the first cut at z = 10, stitched (10 L + 20 L, the second one's side split at the
    /// cut: 4 + 5 − 1 = 8 edges). The first back on its bounds: 40 L, one shell, 7 edges.
    #[test]
    fn a_face_goes_back_beside_one_never_trimmed() {
        let l = parabola_pair().1;
        let [a, b] = parabola_spans().map(|arc| crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap());
        let a = crate::trim(&a, &across(Vec3::Z, 10.0), Vec3::new(12.0, 3.0, 5.0)).unwrap();
        let sewn = sewn_up(&a, &b);
        assert!(rel(area(&sewn), 30.0 * l) < 1e-7, "{} vs {}", area(&sewn), 30.0 * l);
        assert_eq!(counts(&sewn), (2, 1, 8));
        let (whole, said) = back(&sewn, &[Vec3::new(12.0, 3.0, 10.0)]);
        assert!(rel(area(&whole), 40.0 * l) < 1e-7, "{} vs {}", area(&whole), 40.0 * l);
        assert_eq!((counts(&whole), said), ((2, 1, 7), vec![]));
    }

    /// The three spans of [`faces_of_three_go_back_to_their_bounds_sewn_to_the_rest`], one after
    /// the other in every order: each adds a sixth of the whole sheet's area, the sheet stays one
    /// shell, and the last leaves the sheet as it was before the cut, 3 · 4 − 2 = 10 edges.
    #[test]
    fn three_spans_go_back_in_every_order() {
        let sheet = spline_spans();
        let whole = area(&sheet);
        let half = crate::trim(&sheet, &across(Vec3::Z, 10.0), Vec3::new(7.5, 2.5, 5.0)).unwrap();
        let tops = [7.5, 22.5, 37.5].map(|x| Vec3::new(x, 2.5, 10.0));
        for order in ORDERS {
            let mut now = half.clone();
            for (k, i) in order.into_iter().enumerate() {
                let (next, said) = back(&now, &[tops[i]]);
                let want = whole * (4.0 + k as f64) / 6.0;
                assert!(rel(area(&next), want) < 1e-7, "{order:?}, {k}: {} vs {want}", area(&next));
                assert_eq!((next.face_count(), next.shell_count(), said), (3, 1, vec![]), "{order:?}, {k}");
                now = next;
            }
            assert_eq!(edges(&now), 10, "{order:?}");
        }
    }

    /// Three squares 10 × 10 round one corner, one in each of the planes z = 0, y = 0 and x = 0,
    /// the corner cut off by x + y + z = 4: each loses a triangle of legs 4, 8 mm², and is still
    /// as wide and as tall, so its own box is the square. 3 · 92 = 276, 3 · 5 − 3 = 12 edges.
    fn cut_corner() -> Body {
        let mut squares = Vec::new();
        for (x, y) in [(Vec3::X, Vec3::Y), (Vec3::Z, Vec3::X), (Vec3::Y, Vec3::Z)] {
            let v = Vec2::new;
            let r = Region2 { outer: Loop2::polygon(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]), holes: vec![] };
            squares.push(patch_region(&Plane { origin: Vec3::ZERO, x, y }, &r).unwrap());
        }
        let sewn = crate::stitch(&squares.iter().collect::<Vec<_>>(), 0.0).unwrap();
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(4.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0)).unwrap());
        let out = crate::trim(&sewn, &cut, Vec3::new(8.0, 8.0, 0.0)).unwrap();
        assert_eq!(counts(&out), (3, 1, 12));
        assert!(rel(area(&out), 276.0) < 1e-9, "{}", area(&out));
        out
    }

    /// Three faces round one corner ([`cut_corner`]) back on their bounds one after the other, in
    /// every order, and two at once with the third before or after: each adds its 8 mm², and the
    /// sheet stays one shell. The first runs free from both its seams' ends to the corner: 13
    /// edges. The second makes the seam between the two one edge again, its other one free past
    /// its end: 12. The third closes the corner: 3 · 4 − 3 = 9 edges, 300 mm². Turned and moved
    /// away, the same.
    #[test]
    fn three_faces_round_a_corner_go_back_in_every_order() {
        let cut = cut_corner();
        let (axis, angle, away) = (Vec3::new(1.0, 2.0, 3.0), 0.7, Vec3::new(300.0, -500.0, 700.0));
        let turned = crate::transform(&cut, away, Vec3::ZERO, axis, angle).unwrap();
        let unit = axis.normalized().unwrap();
        // Rodrigues' turn of a point about the axis through the origin, then the move.
        let there = |p: Vec3| p * angle.det_cos() + unit.cross(p) * angle.det_sin() + unit * (unit.dot(p) * (1.0 - angle.det_cos())) + away;
        let edge = [Vec3::new(2.0, 2.0, 0.0), Vec3::new(2.0, 0.0, 2.0), Vec3::new(0.0, 2.0, 2.0)];
        for (sheet, at) in [(&cut, edge), (&turned, edge.map(there))] {
            let steps = |groups: &[&[usize]]| {
                let (mut now, mut done) = (sheet.clone(), 0);
                for group in groups {
                    let (next, said) = back(&now, &group.iter().map(|i| at[*i]).collect::<Vec<_>>());
                    done += group.len();
                    let want = 276.0 + 8.0 * done as f64;
                    assert!(rel(area(&next), want) < 1e-9, "{groups:?}, {done}: {} vs {want}", area(&next));
                    assert_eq!((counts(&next), said), ((3, 1, [12, 13, 12, 9][done]), vec![]), "{groups:?}, {done}");
                    now = next;
                }
            };
            steps(&[&[0, 1, 2]]);
            for [a, b, c] in ORDERS {
                steps(&[&[a], &[b], &[c]]);
                steps(&[&[a, b], &[c]]);
                steps(&[&[a], &[b, c]]);
            }
        }
    }

    /// A face whose side leaves its neighbour and meets it again: the square 0…20 × 0…20 in y = 0
    /// with the corner at (0, 0, 20) cut off by legs of 8 (400 − 32 = 368 mm²), sewn along x = 0 to
    /// the square in x = 0 that has a notch 5 deep from z = 6 to 14 on that side (400 − 40 = 360).
    /// They share the edge z 0…6. Back on its bounds the first runs on past the notch to z = 20,
    /// where they meet again above it: 400 + 360 = 760 mm², one shell. The first has 3 + 3 edges,
    /// the other 3 + 3 + 2, and they share two: 12.
    #[test]
    fn a_side_that_meets_its_neighbour_again_past_a_notch_is_sewn_there() {
        let v = Vec2::new;
        let flat = |x: Vec3, y: Vec3, points: &[Vec2]| {
            patch_region(&Plane { origin: Vec3::ZERO, x, y }, &Region2 { outer: Loop2::polygon(points), holes: vec![] }).unwrap()
        };
        let cut = flat(Vec3::X, Vec3::Z, &[v(0.0, 0.0), v(20.0, 0.0), v(20.0, 20.0), v(8.0, 20.0), v(0.0, 12.0)]);
        let notched = [v(0.0, 0.0), v(20.0, 0.0), v(20.0, 20.0), v(0.0, 20.0), v(0.0, 14.0), v(5.0, 14.0), v(5.0, 6.0), v(0.0, 6.0)];
        let sewn = sewn_up(&cut, &flat(Vec3::Y, Vec3::Z, &notched));
        assert!(rel(area(&sewn), 368.0 + 360.0) < 1e-9 && sewn.shell_count() == 1, "{}", area(&sewn));
        let (out, said) = back(&sewn, &[Vec3::new(4.0, 0.0, 16.0)]);
        assert!(rel(area(&out), 760.0) < 1e-9, "{}", area(&out));
        assert_eq!((counts(&out), said), ((2, 1, 12), vec![]));
        for (lo, hi) in [(0.0, 6.0), (14.0, 20.0)] {
            assert!(edge_between(&out, Vec3::new(0.0, 0.0, lo), Vec3::new(0.0, 0.0, hi), 2), "sewn from {lo} to {hi}");
        }
    }

    /// Four cubic spans closing smoothly round the origin (the uniform cubic B-spline whose
    /// control points are the square (±10, ±10): its Bézier points are sixths and thirds of
    /// theirs), as one closed wall from z = `from` to `to`, starting at (20/3, 20/3) and drawn on
    /// the plane seen from above or, where `below`, on the one seen from below, so that it runs
    /// round the other way.
    fn round_wall(from: f64, to: f64, below: bool) -> Body {
        let v = Vec2::new;
        let plane = if below { Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y * -1.0 } } else { Plane::XY };
        let (from, to) = if below { (-to, -from) } else { (from, to) };
        let (a, b) = (20.0 / 3.0, 10.0 / 3.0);
        let c = |p0, p1, p2, p3| Seg2::Cubic { p0, p1, p2, p3 };
        let mut chain = vec![
            c(v(a, a), v(b, 10.0), v(-b, 10.0), v(-a, a)),
            c(v(-a, a), v(-10.0, b), v(-10.0, -b), v(-a, -a)),
            c(v(-a, -a), v(-b, -10.0), v(b, -10.0), v(a, -a)),
            c(v(a, -a), v(10.0, -b), v(10.0, b), v(a, a)),
        ];
        if below {
            chain.rotate_right(1);
        }
        let out = crate::extrude_sheet_whole_curves(&plane, &[chain], from, to, &|_, _| true).unwrap();
        assert_eq!(counts(&out), (1, 1, 3), "one wall closed on its seam");
        out
    }

    /// A face of a closed surface gets its seam back: the wall [`round_wall`] 0…20 high cut to its
    /// half x < 0, away from its seam, and sewn to the whole wall below it (−10…0) along half that
    /// one's rim. Back on its bounds it is the whole wall again, its two ends one seam that it
    /// shares with no other face, sewn to the wall below all round: the two walls' areas in one
    /// shell. Edges: two seams, two outer rims and the rim between, one closed edge again: 5.
    /// The same with either wall drawn from below, its rim running the other way round.
    #[test]
    fn a_closed_face_back_on_its_bounds_is_sewn_all_round() {
        for (over, under) in [(false, false), (false, true), (true, false), (true, true)] {
            let (above, below) = (round_wall(0.0, 20.0, over), round_wall(-10.0, 0.0, under));
            let half = crate::trim(&above, &across(Vec3::X, 0.0), Vec3::new(-55.0 / 6.0, 0.0, 5.0)).unwrap();
            assert!(rel(area(&half), 0.5 * area(&above)) < 1e-7, "{} of {}", area(&half), area(&above));
            let sewn = sewn_up(&half, &below);
            assert_eq!(sewn.shell_count(), 1);
            let (out, said) = back(&sewn, &[Vec3::new(-55.0 / 6.0, 0.0, 20.0)]);
            let want = area(&above) + area(&below);
            assert!(rel(area(&out), want) < 1e-7, "{over} {under}: {} vs {want}", area(&out));
            assert_eq!((counts(&out), said), ((2, 1, 5), vec![]), "{over} {under}");
            let own_seams = out.record().edges.iter().filter(|e| matches!(e.uses.as_slice(), [a, b] if a.face == b.face)).count();
            assert_eq!(own_seams, 2, "each wall closes on its own seam");
            // Beside the half of the wall below, the same: sewn along that half, free round the rest.
            let low = crate::trim(&below, &across(Vec3::X, 0.0), Vec3::new(-55.0 / 6.0, 0.0, -5.0)).unwrap();
            let (out, said) = back(&sewn_up(&half, &low), &[Vec3::new(-55.0 / 6.0, 0.0, 20.0)]);
            let want = area(&above) + area(&low);
            assert!(rel(area(&out), want) < 1e-7, "{over} {under}: {} vs {want}", area(&out));
            assert_eq!((out.face_count(), out.shell_count(), said), (2, 1, vec![]), "{over} {under}");
        }
    }

    /// A flat wall standing on the line x = `at`.x, y = `at`.y, its outline the points `outline`
    /// (how far from the line towards `to`, z). Drawn in one of the four ways `drawn` (0 to 3) of
    /// laying the sketch plane's axes: x out from the line or in to it, y up or down.
    fn standing(at: Vec3, to: Vec3, outline: &[(f64, f64)], drawn: u32) -> Body {
        let [x, y] = [drawn & 1, (drawn >> 1) & 1].map(|b| if b == 1 { -1.0 } else { 1.0 });
        let plane = Plane { origin: at, x: to.normalized().unwrap() * x, y: Vec3::Z * y };
        let points: Vec<Vec2> = outline.iter().map(|(u, z)| Vec2::new(u * x, z * y)).collect();
        patch_region(&plane, &Region2 { outer: Loop2::polygon(&points), holes: vec![] }).unwrap()
    }

    /// Three walls standing on the z axis: A in y = 0, 20 wide and 0…30 high, its top slanted down
    /// to z = 28 at the axis (600 − 8 · 2 / 2 = 592 mm²); B, 20 by 0…20 (400 mm²); C in x = 0, 20
    /// wide and 10…30 high, its low corner slanted off up to z = 20 at the axis (400 − 5 · 10 / 2
    /// = 375 mm²). A is sewn to B along z 0…20 and to C along 20…28: 1367 mm², one shell,
    /// (5 + 1) + 4 + (5 + 1) − 2 = 14 edges.
    ///
    /// A and C both back on their bounds, C reaches down to z = 10 and lies on the seam of A and B:
    /// three sides on 10…20, two of which the sewing joins, which two being up to how the walls
    /// were drawn. Whichever they are, it is refused. With A and C sewn there, A and B are sewn along
    /// half of what they were, and that is the reason given; with A and B sewn, C lies along their
    /// seam; and in some drawings the kernel fails to sew them, which is said as a refusal too, not
    /// in the kernel's words alone. Some drawing gives each of the first two, so that both ways are
    /// tried. A alone goes back sewn to both:
    /// 1375 mm² and 5 + 4 + 5 − 2 = 12 edges. C alone is left apart, 1392 mm² in two shells, with
    /// a word, as 0.73.0 built it without.
    #[test]
    fn a_seam_sewn_back_in_part_is_refused_however_the_walls_are_drawn() {
        let (slant_a, slant_c) = (Vec3::new(4.0, 0.0, 29.0), Vec3::new(0.0, 2.5, 15.0));
        let reasons =
            ["don't meet again along the edges they shared", "would lie along an edge of another face", "could not be sewn back on their bounds"];
        let mut given = [0; 3];
        for drawn in 0..64 {
            let a = [(0.0, 0.0), (20.0, 0.0), (20.0, 30.0), (8.0, 30.0), (0.0, 28.0)];
            let b = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
            let c = [(0.0, 20.0), (5.0, 10.0), (20.0, 10.0), (20.0, 30.0), (0.0, 30.0)];
            let a = standing(Vec3::ZERO, Vec3::X, &a, drawn & 3);
            let b = standing(Vec3::ZERO, Vec3::new(-3.0, -4.0, 0.0), &b, (drawn >> 2) & 3);
            let c = standing(Vec3::ZERO, Vec3::Y, &c, drawn >> 4);
            let sewn = crate::stitch(&[&a, &b, &c], 0.0).unwrap();
            assert!(rel(area(&sewn), 1367.0) < 1e-9, "{drawn}: {}", area(&sewn));
            assert_eq!(counts(&sewn), (3, 1, 14), "{drawn}");
            let both = extend_surface(&sewn, &[slant_a, slant_c], &with(ExtendMode::Natural, ExtendLimit::Bounds, true));
            let Err(KernelError::Invalid(why)) = &both else { panic!("{drawn}: {:?}", both.as_ref().map(|b| (area(b), counts(b)))) };
            let which = reasons.iter().position(|r| why.contains(r));
            given[which.unwrap_or_else(|| panic!("{drawn}: {why}"))] += 1;
            let (out, said) = back(&sewn, &[slant_a]);
            assert!(rel(area(&out), 1375.0) < 1e-9, "{drawn}: {}", area(&out));
            assert_eq!((counts(&out), said), ((3, 1, 12), vec![]), "{drawn}");
            let (out, said) = back(&sewn, &[slant_c]);
            assert!(rel(area(&out), 1392.0) < 1e-9, "{drawn}: {}", area(&out));
            assert_eq!((out.face_count(), out.shell_count(), said.len()), (3, 2, 1), "{drawn}: {said:?}");
        }
        assert!(given[0] > 0 && given[1] > 0, "parted, lying along, not sewn: {given:?}");
    }

    /// A wall kept is asked about too. A, 20 wide and 0…20 high in x = 0, its top slanted down to
    /// z = 10 at the axis (400 − 5 · 10 / 2 = 375 mm²); B in y = 0, 20 by 0…20 (400); K from the
    /// axis to (20, 10), 10…20 high (10 √500); M joining the far sides of B and K (10 by 0…20,
    /// 200). Stitched, B is sewn to A along z 0…10 and to K along 10…20; that second seam is
    /// unstitched, so B and K stand open there on one line. A back on its bounds reaches up along
    /// both: whichever two the sewing joins, a third is left open on them, so A is left apart with
    /// a word, 400 + 400 + 200 + 10 √500 mm² in two shells, the same however the walls are drawn.
    #[test]
    fn a_kept_wall_left_open_on_a_new_seam_is_seen_however_the_walls_are_drawn() {
        for drawn in 0..64 {
            let a = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (5.0, 20.0), (0.0, 10.0)];
            let rectangle = |wide: f64, low: f64| [(0.0, low), (wide, low), (wide, 20.0), (0.0, 20.0)];
            let a = standing(Vec3::ZERO, Vec3::Y, &a, drawn & 3);
            let b = standing(Vec3::ZERO, Vec3::X, &rectangle(20.0, 0.0), (drawn >> 2) & 3);
            let k = standing(Vec3::ZERO, Vec3::new(2.0, 1.0, 0.0), &rectangle(500f64.sqrt(), 10.0), drawn >> 4);
            let m = standing(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, &rectangle(10.0, 0.0), 0);
            let sewn = crate::stitch(&[&a, &b, &m, &k], 0.0).unwrap();
            let (cut, left) = crate::unstitch_edges(&sewn, &[Vec3::new(0.0, 0.0, 15.0)]).unwrap();
            let open = left.unwrap();
            assert_eq!((cut.len(), counts(&open)), (0, (4, 1, 16)), "{drawn}");
            let (out, said) = back(&open, &[Vec3::new(0.0, 2.5, 15.0)]);
            let want = 1000.0 + 10.0 * 500f64.sqrt();
            assert!(rel(area(&out), want) < 1e-9, "{drawn}: {} vs {want}", area(&out));
            assert_eq!((counts(&out), said.len()), ((4, 2, 16), 1), "{drawn}: {said:?}");
        }
    }

    /// Two tubes of radius 10 sewn round the rim they share at z = 0, one 0…20 cut by the plane
    /// 0.3 x + z = 12 and one −10…0 cut by 0.3 x + z = −6: heights 12 and 6 on average, 2 π 10 · 18
    /// mm². A cylinder cut so is as high as its cut reaches, 0…15 and −9…0. Both back on their
    /// bounds: 2 π 10 · 24 mm², one shell, and two seams, two free rims and the shared one, 5
    /// edges. Each is drawn on the plane seen from above, from below (its circle runs the other
    /// way round), or turned a quarter, 30° or 45° (where the two circles start at different
    /// places, the shared rim is two edges, 6 in all). One of them alone: 2 π 10 · 21 mm², sewn as
    /// well. The whole sheet turned and moved away, the same.
    #[test]
    fn closed_walls_go_back_sewn_round_their_rim_whichever_way_each_is_drawn() {
        const STARTS: [f64; 5] = [0.0, 0.0, 90.0, 30.0, 45.0];
        let circle = || vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = |from: f64, to: f64, drawn: usize| {
            let start = STARTS[drawn].to_radians();
            let (c, s) = (start.det_cos(), start.det_sin());
            let (x, y) = (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0) * if drawn == 1 { -1.0 } else { 1.0 });
            let (from, to) = if drawn == 1 { (-to, -from) } else { (from, to) };
            crate::extrude_sheet(&Plane { origin: Vec3::ZERO, x, y }, &[circle()], from, to).unwrap()
        };
        let slanted = |z: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, z), Vec3::new(0.3, 0.0, 1.0)).unwrap());
        let (axis, angle, away) = (Vec3::new(1.0, 2.0, 3.0), 0.7, Vec3::new(30.0, -50.0, 70.0));
        let unit = axis.normalized().unwrap();
        // Rodrigues' turn of a point about the axis through the origin, then the move.
        let there = |p: Vec3| p * angle.det_cos() + unit.cross(p) * angle.det_sin() + unit * (unit.dot(p) * (1.0 - angle.det_cos())) + away;
        let ends = [Vec3::new(0.0, -10.0, 12.0), Vec3::new(0.0, -10.0, -6.0)];
        let check = |sewn: &Body, [high, low]: [Vec3; 2], same_start: bool, drawn: &str| {
            assert!(rel(area(sewn), 360.0 * PI) < 1e-7, "{drawn}: {}", area(sewn));
            assert_eq!(sewn.shell_count(), 1, "{drawn}");
            let (out, said) = back(sewn, &[high, low]);
            assert!(rel(area(&out), 480.0 * PI) < 1e-7, "{drawn}: {}", area(&out));
            assert_eq!((counts(&out), said), ((2, 1, if same_start { 5 } else { 6 }), vec![]), "{drawn}");
            for one in [high, low] {
                let (out, said) = back(sewn, &[one]);
                assert!(rel(area(&out), 420.0 * PI) < 1e-7, "{drawn}, {one:?}: {}", area(&out));
                assert_eq!((out.face_count(), out.shell_count(), said), (2, 1, vec![]), "{drawn}, {one:?}");
            }
        };
        let others = [(0, 3), (3, 0), (1, 3), (0, 4), (4, 1), (3, 4)];
        for (over, under) in (0..3).flat_map(|a| (0..3).map(move |b| (a, b))).chain(others) {
            let a = crate::trim(&tube(0.0, 20.0, over), &slanted(12.0), Vec3::new(-10.0, 0.0, 2.0)).unwrap();
            let b = crate::trim(&tube(-10.0, 0.0, under), &slanted(-6.0), Vec3::new(10.0, 0.0, -1.0)).unwrap();
            let sewn = sewn_up(&a, &b);
            let same_start = STARTS[over].to_bits() == STARTS[under].to_bits();
            check(&sewn, ends, same_start, &format!("{over} {under}"));
            let turned = crate::transform(&sewn, away, Vec3::ZERO, axis, angle).unwrap();
            check(&turned, ends.map(there), same_start, &format!("{over} {under}, turned"));
        }
    }

    /// Walls that share a long bent edge are sewn along it again. The edge is a wave: ten cubic
    /// spans 4 long, each from a crest (tangent along x) to the next, 2 to one side and to the
    /// other, so smooth from span to span, one curve and one face to a wall. On it one wall 0…20,
    /// cut at z = 12, and one −10…0, cut at z = −6. Back on their bounds, both or either alone, they
    /// are the walls as they were made: a seam, a free edge above and below, and two sides each, 7
    /// edges in one shell. By its chords alone the kernel proves too little of such an edge at a
    /// time to say that the seam is sewn all along.
    #[test]
    fn walls_on_a_long_wave_go_back_sewn_along_it() {
        let v = Vec2::new;
        let chain: Vec<Seg2> = (0..10)
            .map(|i| {
                let (x, y) = (4.0 * f64::from(i), if i % 2 == 0 { 2.0 } else { -2.0 });
                Seg2::Cubic { p0: v(x, y), p1: v(x + 4.0 / 3.0, y), p2: v(x + 8.0 / 3.0, -y), p3: v(x + 4.0, -y) }
            })
            .collect();
        let wall = |from: f64, to: f64| crate::extrude_sheet_whole_curves(&Plane::XY, std::slice::from_ref(&chain), from, to, &|_, _| true).unwrap();
        let (above, below) = (wall(0.0, 20.0), wall(-10.0, 0.0));
        assert_eq!((counts(&above), counts(&below)), ((1, 1, 4), (1, 1, 4)));
        // The first span is at y = 0 in its middle.
        let high = crate::trim(&above, &across(Vec3::Z, 12.0), Vec3::new(2.0, 0.0, 5.0)).unwrap();
        let low = crate::trim(&below, &across(Vec3::Z, -6.0), Vec3::new(2.0, 0.0, -2.0)).unwrap();
        let sewn = sewn_up(&high, &low);
        assert_eq!(counts(&sewn), (2, 1, 7));
        let (top, foot) = (Vec3::new(2.0, 0.0, 12.0), Vec3::new(2.0, 0.0, -6.0));
        for (at, want) in
            [(vec![top, foot], area(&above) + area(&below)), (vec![top], area(&above) + area(&low)), (vec![foot], area(&high) + area(&below))]
        {
            let (out, said) = back(&sewn, &at);
            assert!(rel(area(&out), want) < 1e-7, "{at:?}: {} vs {want}", area(&out));
            assert_eq!((counts(&out), said), ((2, 1, 7), vec![]), "{at:?}");
        }
    }

    /// A wall held by corners alone is not let go. Three walls 40 by 20 from the z axis, stitched:
    /// two share the edge on it and the third is held by that edge's two ends only (one shell, 11
    /// edges, 8 vertices, whichever two they are). A fourth, 30 by 20, stands on the far side of
    /// the first with its far top corner cut off (600 − 8 · 8 / 2 = 568 mm²): 2968 mm², 11 + 5 − 1
    /// = 15 edges, 8 + 5 − 2 = 11 vertices, one shell. That one back on its bounds (3000 mm²) could
    /// be sewn along its whole side again, but the faces are put side by side in sets that edges
    /// join, and the third wall would come off the axis's ends without a word. So it is left apart
    /// itself, with why, as 0.73.0 built it without: two shells, 11 + 4 = 15 edges, 8 + 4 = 12
    /// vertices. Two faces at once are refused for it.
    ///
    /// The second wall's far top corner cut off too (800 − 32 mm²): 2936 mm², 16 edges, 12
    /// vertices. That wall back alone (2968 mm²) is left apart with the same reason, whether it is
    /// one of the two sewn on the axis or the one held there, which shares no edge to lose: two
    /// shells, 13 vertices, and 16 edges in the first case, 15 in the second.
    ///
    /// The reason does not hide another: beside the walls of
    /// [`a_seam_sewn_back_in_part_is_refused_however_the_walls_are_drawn`], a fourth 10 by 10
    /// touching A's far top corner only (1367 + 100 mm², one shell, 14 + 4 = 18 edges). C back on
    /// its bounds would not be sewn as it was with or without that one, and is told so.
    #[test]
    fn a_wall_held_by_corners_alone_is_not_let_go() {
        let rectangle = [(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)];
        let slanted = [(0.0, 0.0), (40.0, 0.0), (40.0, 12.0), (32.0, 20.0), (0.0, 20.0)];
        let cut = [(0.0, 0.0), (30.0, 0.0), (30.0, 12.0), (22.0, 20.0), (0.0, 20.0)];
        let fourth = standing(Vec3::new(40.0, 0.0, 0.0), Vec3::Y, &cut, 0);
        let corner = Vec3::new(40.0, 26.0, 16.0);
        let shape = |b: &Body| (counts(b), b.vertex_count());
        for order in ORDERS {
            for drawn in 0..4 {
                let to = [Vec3::X, Vec3::Y, Vec3::new(-3.0, -4.0, 0.0)];
                let mut walls: Vec<Body> = order.iter().map(|i| standing(Vec3::ZERO, to[*i], &rectangle, if *i == 1 { drawn } else { 0 })).collect();
                walls.push(fourth.clone());
                let sewn = crate::stitch(&walls.iter().collect::<Vec<_>>(), 0.0).unwrap();
                assert!(rel(area(&sewn), 2968.0) < 1e-9, "{order:?} {drawn}: {}", area(&sewn));
                assert_eq!(shape(&sewn), ((4, 1, 15), 11), "{order:?} {drawn}");
                let (out, said) = back(&sewn, &[corner]);
                assert!(rel(area(&out), 3000.0) < 1e-9, "{order:?} {drawn}: {}", area(&out));
                assert_eq!(shape(&out), ((4, 2, 15), 12), "{order:?} {drawn}");
                assert_eq!(said, [ExtendNote::BoundsLeftApart { why: BoundsApart::HeldByACorner }], "{order:?} {drawn}");
            }
        }
        let far = Vec3::new(0.0, 36.0, 16.0);
        for order in ORDERS {
            let walls = [
                standing(Vec3::ZERO, Vec3::X, &rectangle, 0),
                standing(Vec3::ZERO, Vec3::Y, &slanted, 0),
                standing(Vec3::ZERO, Vec3::new(-3.0, -4.0, 0.0), &rectangle, 0),
            ];
            let in_order: Vec<&Body> = order.iter().filter_map(|i| walls.get(*i)).chain([&fourth]).collect();
            let sewn = crate::stitch(&in_order, 0.0).unwrap();
            assert!(rel(area(&sewn), 2936.0) < 1e-9, "{order:?}: {}", area(&sewn));
            assert_eq!(shape(&sewn), ((4, 1, 16), 12), "{order:?}");
            let (out, said) = back(&sewn, &[far]);
            assert!(rel(area(&out), 2968.0) < 1e-9, "{order:?}: {}", area(&out));
            // The last two listed are the two the kernel sews.
            let edges = if order[0] == 1 { 15 } else { 16 };
            assert_eq!(shape(&out), ((4, 2, edges), 13), "{order:?}");
            assert_eq!(said, [ExtendNote::BoundsLeftApart { why: BoundsApart::HeldByACorner }], "{order:?}");
            let both = extend_surface(&sewn, &[corner, far], &with(ExtendMode::Natural, ExtendLimit::Bounds, true));
            let held = matches!(&both, Err(KernelError::Invalid(m)) if m.contains("held to the others by a corner alone"));
            assert!(held, "{order:?}: {:?}", both.map(|b| shape(&b)));
        }
        let a = [(0.0, 0.0), (20.0, 0.0), (20.0, 30.0), (8.0, 30.0), (0.0, 28.0)];
        let b = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
        let c = [(0.0, 20.0), (5.0, 10.0), (20.0, 10.0), (20.0, 30.0), (0.0, 30.0)];
        let touching = [(0.0, 30.0), (10.0, 30.0), (10.0, 40.0), (0.0, 40.0)];
        for drawn in 0..4 {
            let sewn = crate::stitch(
                &[
                    &standing(Vec3::ZERO, Vec3::X, &a, 0),
                    &standing(Vec3::ZERO, Vec3::new(-3.0, -4.0, 0.0), &b, 0),
                    &standing(Vec3::ZERO, Vec3::Y, &c, drawn),
                    &standing(Vec3::new(20.0, 0.0, 0.0), Vec3::Y, &touching, 0),
                ],
                0.0,
            )
            .unwrap();
            assert!(rel(area(&sewn), 1467.0) < 1e-9, "{drawn}: {}", area(&sewn));
            assert_eq!(shape(&sewn), ((4, 1, 18), 15), "{drawn}");
            let (out, said) = back(&sewn, &[Vec3::new(0.0, 2.5, 15.0)]);
            assert!(rel(area(&out), 1492.0) < 1e-9, "{drawn}: {}", area(&out));
            let [ExtendNote::BoundsLeftApart { why }] = said.as_slice() else { panic!("{drawn}: {said:?}") };
            assert_ne!(*why, BoundsApart::HeldByACorner, "{drawn}");
        }
    }

    /// A seam split before stays split there. A, 20 by 0…20 in y = 0 with its top slanted down to
    /// z = 12 at the axis (400 − 8 · 8 / 2 = 368 mm²), sewn along z 0…12 to B in x = 0, 20 by 0…20,
    /// whose side has a vertex at z = 5: 768 mm², 6 + 6 − 2 = 10 edges. A back on its bounds: 800
    /// mm², sewn along 0…5 and 5…20, the split at A's old corner gone and B's own kept: 5 + 5 − 2
    /// = 8 edges.
    #[test]
    fn a_split_the_seam_had_before_stays() {
        let a = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (8.0, 20.0), (0.0, 12.0)];
        let b = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0), (0.0, 5.0)];
        for drawn in 0..16 {
            let sewn = sewn_up(&standing(Vec3::ZERO, Vec3::X, &a, drawn & 3), &standing(Vec3::ZERO, Vec3::Y, &b, drawn >> 2));
            assert!(rel(area(&sewn), 768.0) < 1e-9, "{drawn}: {}", area(&sewn));
            assert_eq!(counts(&sewn), (2, 1, 10), "{drawn}");
            let (out, said) = back(&sewn, &[Vec3::new(4.0, 0.0, 16.0)]);
            assert!(rel(area(&out), 800.0) < 1e-9, "{drawn}: {}", area(&out));
            assert_eq!((counts(&out), said), ((2, 1, 8), vec![]), "{drawn}");
            for (lo, hi) in [(0.0, 5.0), (5.0, 20.0)] {
                assert!(edge_between(&out, Vec3::new(0.0, 0.0, lo), Vec3::new(0.0, 0.0, hi), 2), "{drawn}: sewn from {lo} to {hi}");
            }
        }
    }

    /// One seam lost and another edge met is not a sheet sewn as before, though the faces share
    /// as many edges: the first arc of [`parabola_pair`] cut to z 0…10, and to z 10…20 between
    /// x = 6 and 18, sewn along that stretch of the cut. The low piece back on its bounds is the
    /// whole 0…20, lying over the other, whose top lies on its top: it is left apart, and said to
    /// be. With t = 1/2 − x/24 the arc from x = 6 to 18 is
    /// 24 ∫ √(1 + t²) dt over ±1/4 = 24 (√17/16 + asinh(1/4)) = 12.1239…: 20 L + 10 times that.
    #[test]
    fn a_face_that_meets_another_edge_instead_of_its_seam_is_left_apart() {
        let l = parabola_pair().1;
        let wall = || crate::extrude_sheet(&Plane::XY, &[vec![parabola_spans()[0]]], 0.0, 20.0).unwrap();
        let cut = |b: &Body, n: Vec3, d: f64, z: f64| crate::trim(b, &across(n, d), Vec3::new(12.0, 3.0, z)).unwrap();
        let low = cut(&wall(), Vec3::Z, 10.0, 5.0);
        let high = cut(&cut(&cut(&wall(), Vec3::Z, 10.0, 15.0), Vec3::X, 6.0, 15.0), Vec3::X, 18.0, 15.0);
        let sewn = sewn_up(&low, &high);
        assert_eq!((sewn.shell_count(), joining_edges(sewn.record())), (1, 1));
        let (out, said) = back(&sewn, &[Vec3::new(12.0, 3.0, 0.0)]);
        let want = 20.0 * l + 240.0 * (17f64.sqrt() / 16.0 + 0.25f64.det_asinh());
        assert!(rel(area(&out), want) < 1e-7, "{} vs {want}", area(&out));
        assert_eq!((counts(&out), said), ((2, 2, 8), vec![ExtendNote::BoundsLeftApart { why: BoundsApart::Parted }]));
    }

    /// A face that comes to lie along an edge of a face it was not sewn to is left apart, with
    /// that reason. The arcs of [`parabola_pair`], the first cut to z 0…10 and the second cut in
    /// two at z = 14, all sewn (10 L + 20 L): back on its bounds the first runs on along the lower
    /// one's side to z = 14, then along the upper one's, which it shared nothing with: 40 L in two
    /// shells. The same where a piece of the first arc, z 14…18 and x 12…24 (4 · L / 2), stands
    /// sewn to a whole second one: the first back on its bounds lies over it, its side open on
    /// the seam of the two: 20 L + 20 L + 2 L in two shells.
    #[test]
    fn a_face_that_comes_to_lie_along_another_is_left_apart() {
        let l = parabola_pair().1;
        let wall = |i: usize| crate::extrude_sheet(&Plane::XY, &[vec![parabola_spans()[i]]], 0.0, 20.0).unwrap();
        let first = crate::trim(&wall(0), &across(Vec3::Z, 10.0), Vec3::new(12.0, 3.0, 5.0)).unwrap();
        let half = |z: f64| crate::trim(&wall(1), &across(Vec3::Z, 14.0), Vec3::new(27.0, 12.0, z)).unwrap();
        let piece = |b: &Body, n: Vec3, d: f64| crate::trim(b, &across(n, d), Vec3::new(18.0, 2.25, 16.0)).unwrap();
        let over = piece(&piece(&piece(&wall(0), Vec3::Z, 14.0), Vec3::Z, 18.0), Vec3::X, 12.0);
        for (rest, faces, want) in [([half(5.0), half(18.0)], 3, 40.0 * l), ([wall(1), over], 3, 42.0 * l)] {
            let sewn = crate::stitch(&[&first, &rest[0], &rest[1]], 0.0).unwrap();
            assert_eq!((sewn.face_count(), sewn.shell_count()), (faces, 1));
            let (out, said) = back(&sewn, &[Vec3::new(6.0, 2.25, 10.0)]);
            assert!(rel(area(&out), want) < 1e-7, "{} vs {want}", area(&out));
            assert_eq!((out.face_count(), out.shell_count(), said), (faces, 2, vec![ExtendNote::BoundsLeftApart { why: BoundsApart::LiesAlong }]));
        }
    }

    /// Three cubic spans of a spline meeting tangent, extruded 0…20 along Z: a sheet of three
    /// faces, as a fit-point spline's surface is (#3830).
    fn spline_spans() -> Body {
        let v = Vec2::new;
        let c = |p0, p1, p2, p3| Seg2::Cubic { p0, p1, p2, p3 };
        let chain = vec![
            c(v(0.0, 0.0), v(5.0, 0.0), v(10.0, 5.0), v(15.0, 5.0)),
            c(v(15.0, 5.0), v(20.0, 5.0), v(25.0, 0.0), v(30.0, 0.0)),
            c(v(30.0, 0.0), v(35.0, 0.0), v(40.0, 5.0), v(45.0, 5.0)),
        ];
        crate::extrude_sheet(&Plane::XY, &[chain], 0.0, 20.0).unwrap()
    }

    /// A sheet of several faces grows face by face (#3830): its end edge (the last span's
    /// generator) 10 further, the last span continued, 10 · 20 more; the middle span's top edge
    /// 5 up takes its tangent neighbours with it, the whole spline 25 tall. The faces stay three,
    /// sewn as before, each the face it was.
    #[test]
    fn a_sheet_of_tangent_faces_grows_face_by_face() {
        let s = spline_spans();
        assert_eq!(s.face_count(), 3);
        let base = area(&s);
        let end = extend_surface(&s, &[Vec3::new(45.0, 5.0, 10.0)], &natural(10.0)).unwrap();
        assert!(rel(area(&end), base + 200.0) < 1e-4, "{} vs {}", area(&end), base + 200.0); // (measured on meshes)
        assert_eq!((end.face_count(), edges(&end)), (3, edges(&s)));
        assert!(measure(&end).unwrap().bbox.max.x > 50.0, "{:?}", measure(&end).unwrap().bbox);
        let h = end.history().unwrap();
        let changes: Vec<Change> = h.faces.iter().map(|f| f.change).collect();
        assert_eq!(changes.iter().filter(|c| **c == Change::Modified).count(), 1, "{changes:?}");

        let up = extend_surface(&s, &[Vec3::new(22.5, 2.5, 20.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&up), base * 25.0 / 20.0) < 1e-4, "{} vs {}", area(&up), base * 25.0 / 20.0); // (measured on meshes)
        assert_eq!((up.face_count(), edges(&up)), (3, edges(&s)));
        assert!((measure(&up).unwrap().bbox.max.z - 25.0).abs() < 1e-6);
    }

    /// A spline wall cut square at half its height, turned any way, grows as the level one does
    /// (#41915): its cut edge is the wall's own cubic, not a curve fitted along it in a hundred
    /// pieces that every later step works through, so the grown sheet's edges have as many
    /// control points as the level one's. By hand its area is the profile's length times 180,
    /// and the uncut wall's is that length times 300.
    #[test]
    fn a_turned_wall_cut_square_grows_with_as_few_points_as_a_level_one() {
        let v = Vec2::new;
        let profile = Seg2::Cubic { p0: v(0.0, -80.0), p1: v(250.0, 260.0), p2: v(350.0, -330.0), p3: v(600.0, -40.0) };
        let grown = |plane: &Plane| -> (usize, f64) {
            let at = |x: f64, y: f64, z: f64| plane.origin + plane.x * x + plane.y * y + plane.normal() * z;
            let wall = crate::extrude_sheet(plane, &[vec![profile]], 0.0, 300.0).unwrap();
            let mut level = *plane;
            level.origin = at(0.0, 0.0, 150.0);
            let half = crate::trim(&wall, &SplitTool::Plane(level), at(0.0, -80.0, 20.0)).unwrap();
            let out = extend_surface(&half, &[at(300.0, -41.25, 150.0)], &natural(30.0)).unwrap();
            let count = |e: &brep::Edge| match &e.curve {
                brep::Curve::Spline { points, .. } => points.len(),
                _ => 0,
            };
            let points = out.record().edges.iter().map(count).sum();
            (points, area(&out) * 300.0 / (area(&wall) * 180.0))
        };
        let (level, share) = grown(&Plane::XY);
        assert!((share - 1.0).abs() < 1e-6, "{share}");
        for normal in [Vec3::new(0.36, -0.07, 0.93), Vec3::new(1.0, 2.0, 3.0), Vec3::new(-0.3, 0.8, -0.1)] {
            let (turned, share) = grown(&Plane::from_normal(Vec3::new(3.0, -7.0, 11.0), normal).unwrap());
            assert!(turned <= level, "{normal:?}: {turned} control points, {level} on the level wall");
            assert!((share - 1.0).abs() < 1e-6, "{normal:?}: {share}");
        }
    }

    /// Across a crease the face next door grows only when its edge is picked too: an L of two
    /// planes, one top edge refused (it would run past the other wall), both 5 up, 25 · 20.
    #[test]
    fn a_crease_grows_only_when_both_edges_are_picked() {
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }, Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let s = crate::extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        assert_eq!(s.face_count(), 2);
        let e = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0)], &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
        let both = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0), Vec3::new(10.0, 5.0, 20.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&both), 500.0) < 1e-9, "{}", area(&both));
        assert_eq!((both.face_count(), edges(&both)), (2, edges(&s)));
    }

    /// The issue's corner (#31079): a floor (the 20 square on XY), wall A on x = 0 and a spline
    /// wall B (the cubic from the origin through y < 0 to (20, 0), its first leg along (5, −4)),
    /// 10 high, sewn into one sheet of three faces meeting at the origin and trimmed by the plane
    /// z = 8 − 0.2x − 0.3y, so both wall tops are trimmed edges. Both tops extended 5 together.
    /// Grown alone, A (its top falling 0.3 a unit of y) carries the edge it shares with B up to
    /// z = 8 + 5√1.09 = 13.22, and B (its top all but level where it leaves the corner: its
    /// tangent (5, −4)/√41 against the plane's slope (0.2, 0.3) falls 0.2·5/√41 − 0.3·4/√41 < 0.04
    /// a unit) to below 13.01: the two part. Grown together A sets the corner and is what it is
    /// alone, its area from 160 − 60 = 100 to 100 + 20 · 5√1.09; B moves on, parallel across its
    /// surface, to meet it there. The floor stays 400 − ½ · 10 · 20/3. One sheet of three faces;
    /// the walls share one edge, the corner line from the origin to (0, 0, 8 + 5√1.09), on A's
    /// plane and on B's surface; every edge of B lies on B's spline surface (the cubic extruded
    /// from z = −10 to 40, which every continuity continues as itself along its straight rulings).
    /// Natural, Tangent and Curvature alike: Tangent's flat strips off the two tops would not
    /// meet, so it grows them along their surfaces and notes that it bends
    /// ([`ExtendNote::TangentFollowsSurface`]). Untrimmed, the same corner still grows face by face
    /// as before (grown alone, the faces meet), with as many edges.
    #[test]
    fn a_trimmed_corner_of_three_faces_grows_together() {
        let v = Vec2::new;
        let cubic = || vec![Seg2::Cubic { p0: v(0.0, 0.0), p1: v(5.0, -4.0), p2: v(14.0, -3.0), p3: v(20.0, 0.0) }];
        let floor =
            patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&[v(0.0, 0.0), v(20.0, 0.0), v(20.0, 20.0), v(0.0, 20.0)]), holes: vec![] })
                .unwrap();
        let wall_a = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: v(0.0, 0.0), b: v(0.0, 20.0) }]], 0.0, 10.0).unwrap();
        let wall_b = crate::extrude_sheet(&Plane::XY, &[cubic()], 0.0, 10.0).unwrap();
        let corner = crate::stitch(&[&floor, &wall_a, &wall_b], 0.0).unwrap();
        assert_eq!(corner.face_count(), 3);
        let reference = crate::extrude_sheet(&Plane::XY, &[cubic()], -10.0, 40.0).unwrap();
        let on_b = |p: Vec3| crate::point_closest(p, &reference, crate::Members::Faces(&[0])).unwrap().unwrap().distance;
        // B's top at the cubic's middle, (9.625, −2.625), where the plane is at 6.8625
        let tops = [Vec3::new(0.0, 10.0, 5.0), Vec3::new(9.625, -2.625, 6.8625)];

        // Untrimmed: grown alone, the faces meet (as before #31079).
        let up = extend_surface(&corner, &[Vec3::new(0.0, 10.0, 10.0), Vec3::new(9.625, -2.625, 10.0)], &natural(5.0)).unwrap();
        assert_eq!((up.face_count(), edges(&up)), (3, edges(&corner)));

        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.2, 0.3, 1.0)).unwrap());
        let cut = crate::trim(&corner, &tool, Vec3::new(10.0, 10.0, 0.0)).unwrap();
        assert_eq!(cut.face_count(), 3);
        let rise = 5.0 * 1.09f64.sqrt();
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let (out, note) =
                extend_surface_noted(&cut, &tops, &with(mode, ExtendLimit::Distance(5.0), true)).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            // Tangent's flat strips off B's slanted top and A's would not meet: it follows the
            // surfaces, and says so.
            let bent = if mode == ExtendMode::Tangent { vec![ExtendNote::TangentFollowsSurface] } else { Vec::new() };
            assert_eq!(note, bent, "{mode:?}");
            assert_eq!(out.face_count(), 3, "{mode:?}");
            let (mut floor_f, mut a_f, mut b_f) = (None, None, None);
            for f in 0..3 {
                let p = crate::surface_untrim::face_point(&out, f).unwrap();
                if p.z.abs() < 1e-9 {
                    floor_f = Some(f);
                } else if p.x.abs() < 1e-9 {
                    a_f = Some(f);
                } else {
                    b_f = Some(f);
                }
            }
            let (floor_f, a_f, b_f) = (floor_f.unwrap(), a_f.unwrap(), b_f.unwrap());
            let a_area = out.face_area(a_f).unwrap().unwrap();
            let want = 100.0 + 20.0 * rise;
            assert!(rel(a_area, want) < 1e-6, "{mode:?}: A {a_area} vs {want}");
            let floor_area = out.face_area(floor_f).unwrap().unwrap();
            let want = 400.0 - 100.0 / 3.0;
            assert!(rel(floor_area, want) < 1e-6, "{mode:?}: floor {floor_area} vs {want}");
            let r = out.record();
            let at = [0.0, 0.0, 8.0 + rise];
            assert!(r.vertices.iter().any(|x| x.point.iter().zip(at).all(|(p, q)| (p - q).abs() < 1e-6)), "{mode:?}: no corner at {at:?}");
            let samples = |e: &brep::Edge| -> Vec<Vec3> {
                let c = ExactCurve::read(e.parameters()).unwrap();
                let [t0, t1] = e.interval;
                (0..=8).map(|i| c.point(t0 + (t1 - t0) * i as f64 / 8.0).unwrap()).collect()
            };
            let uses = |e: &brep::Edge, f: usize| e.uses.iter().any(|u| u.face as usize == f);
            let mut shared = 0;
            for e in &r.edges {
                if uses(e, b_f) {
                    for p in samples(e) {
                        assert!(on_b(p) < 1e-6, "{mode:?}: {p} off B's surface by {}", on_b(p));
                    }
                }
                if uses(e, a_f) && uses(e, b_f) {
                    shared += 1;
                    for p in samples(e) {
                        assert!(p.x.abs() < 1e-6 && p.y.abs() < 1e-6, "{mode:?}: {p} off the corner line");
                    }
                }
            }
            assert_eq!(shared, 1, "{mode:?}: the walls share one edge");
        }
        // Only one top picked: refused, as for any crease (its neighbour's edge is not picked).
        let e = extend_surface(&cut, &tops[..1], &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
    }

    /// A trimmed corner with a closed form on both faces (#31079): a quarter cylinder wall
    /// (radius 10 about Z, from (10, 0) to (0, 10)) cut level at z = 15, and a flat wall on y = 0
    /// from x = 10 to 30 cut by the plane through (10, 0, 15) with normal (0.5, 0, 1), its top
    /// falling from 15 to 5, sewn along the ruling at (10, 0). Both tops extended 5. Alone the
    /// flat wall carries the ruling up 5√1.25 = 2.5√5, the cylinder (its level top moved straight
    /// up its rulings) 5: the flat wall sets the corner, and the cylinder moves on 2.5√5 to meet
    /// it, to 5π (15 + 2.5√5) (a quarter of 2π r h); the flat wall grows from 200 by 20 · 2.5√5.
    /// Two faces, one shared edge up to (10, 0, 15 + 2.5√5). Every continuity alike.
    #[test]
    fn a_trimmed_cylinder_wall_moves_on_to_meet_a_slanted_flat_one() {
        let v = Vec2::new;
        let arc = vec![Seg2::Arc { center: v(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let round = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let level = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::Z).unwrap());
        let mid = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 1.0);
        let round = crate::trim(&round, &level, mid).unwrap();
        let flat = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: v(10.0, 0.0), b: v(30.0, 0.0) }]], 0.0, 20.0).unwrap();
        let slant = SplitTool::Plane(Plane::from_normal(Vec3::new(10.0, 0.0, 15.0), Vec3::new(0.5, 0.0, 1.0)).unwrap());
        let flat = crate::trim(&flat, &slant, Vec3::new(20.0, 0.0, 1.0)).unwrap();
        let corner = crate::stitch(&[&flat, &round], 0.0).unwrap();
        assert_eq!(corner.face_count(), 2);
        let rise = 2.5 * 5f64.sqrt();
        let tops = [Vec3::new(20.0, 0.0, 10.0), Vec3::new(mid.x, mid.y, 15.0)];
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = extend_surface(&corner, &tops, &with(mode, ExtendLimit::Distance(5.0), true)).unwrap_or_else(|e| panic!("{mode:?}: {e}"));
            assert_eq!(out.face_count(), 2, "{mode:?}");
            let mut areas: Vec<f64> = (0..2).map(|f| out.face_area(f).unwrap().unwrap()).collect();
            areas.sort_by(f64::total_cmp);
            let (flat_want, round_want) = (200.0 + 20.0 * rise, 5.0 * PI * (15.0 + rise));
            assert!(rel(areas[0], flat_want) < 1e-6, "{mode:?}: {areas:?} vs {flat_want}");
            assert!(rel(areas[1], round_want) < 1e-6, "{mode:?}: {areas:?} vs {round_want}");
            let r = out.record();
            let at = [10.0, 0.0, 15.0 + rise];
            assert!(r.vertices.iter().any(|x| x.point.iter().zip(at).all(|(p, q)| (p - q).abs() < 1e-6)), "{mode:?}: no corner at {at:?}");
            assert_eq!(r.edges.iter().filter(|e| e.uses.len() == 2).count(), 1, "{mode:?}: the walls share one edge");
        }
    }

    /// Tangent at a corner of faces curved across their grown edges (#31971): two quarter
    /// cylinder strips (radius 10 about Z, from (10, 0) to (0, 10)), one 0…10 high and one
    /// 10…20, sewn along the arc at z = 10, their straight sides at (0, 10) grown 5 together.
    /// Each runs off flat along -x (the plane y = 10 out to x = -5), its surface curved across
    /// that side; the corner is solved for the run-off as it is built, so both carry the arc they
    /// share on straight to (-5, 10, 10) and end on that one point, sharing one edge. Each strip
    /// 50π + 5 · 10. (A trimmed plane next to such a face, a quarter disc capping the strip, is
    /// refused at its corner in every mode: the faces carry their side on along different curves.)
    /// Each grown face is checked against itself as it was, as a one-face sheet is (#35119), and
    /// neither crosses itself, so nothing is said, as for the low strip extended alone. (Both came
    /// with a note that they could not be checked until SMLib's import took the piece the check
    /// splits off, a cylinder over its trims only: #35351.)
    #[test]
    fn tangent_faces_curved_across_their_edges_meet_at_their_corner() {
        let arc = || vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_2 }];
        let low = crate::extrude_sheet(&Plane::XY, &[arc()], 0.0, 10.0).unwrap();
        let high = crate::extrude_sheet(&Plane::XY, &[arc()], 10.0, 20.0).unwrap();
        let stacked = crate::stitch(&[&low, &high], 0.0).unwrap();
        assert_eq!(stacked.face_count(), 2);
        let picks = [Vec3::new(0.0, 10.0, 5.0), Vec3::new(0.0, 10.0, 15.0)];
        let tangent = with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true);
        let (_, alone) = extend_surface_noted(&low, &picks[..1], &tangent).unwrap();
        assert_eq!(alone, Vec::new(), "checked, and nothing to say");
        let (out, note) = extend_surface_noted(&stacked, &picks, &tangent).unwrap();
        assert_eq!(note, Vec::new(), "both checked, and nothing to say");
        assert_eq!(out.face_count(), 2);
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.min.x + 5.0).abs() < 1e-6 && (bb.max.y - 10.0).abs() < 1e-6, "{bb:?}");
        let want = 100.0 * PI + 100.0;
        assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
        let r = out.record();
        let at = [-5.0, 10.0, 10.0];
        assert!(r.vertices.iter().any(|x| x.point.iter().zip(at).all(|(p, q)| (p - q).abs() < 1e-6)), "no corner at {at:?}");
        assert_eq!(r.edges.iter().filter(|e| e.uses.len() == 2).count(), 1, "the strips share one edge");
    }

    /// Tangent off an edge where the surface is flat but bends past it (#31971): the S-shaped
    /// cubic z = 5 (2s³ + 1.5s), s = x/20, from (-10, -5) to (10, 5), its curvature 0 at x = 0,
    /// extruded 0…10 along y, then cut at x = 0 (kept x > 0) and by the plane y + 0.2x = 10, so the
    /// edge on x = 0 (y 0…10) is trimmed within the surface. The surface does not bend across that
    /// edge there, but the line square to it (along x) is not straight past it: the surface
    /// continued naturally would curl down as s³ does. Tangent runs off flat: the strip off the
    /// edge, 5 along the surface's tangent there, (-1, 0, -0.375)/√1.140625, a flat 5 × 10, sewn on.
    #[test]
    fn tangent_runs_off_flat_where_the_surface_bends_only_past_the_edge() {
        let v = Vec2::new;
        let s_curve = vec![Seg2::Cubic { p0: v(-10.0, 5.0), p1: v(-10.0 / 3.0, 0.0), p2: v(10.0 / 3.0, 0.0), p3: v(10.0, -5.0) }];
        let sheet = crate::extrude_sheet(&Plane::XZ, &[s_curve], 0.0, 10.0).unwrap();
        let on = |x: f64, y: f64| {
            let s = x / 20.0;
            Vec3::new(x, y, 5.0 * (2.0 * s * s * s + 1.5 * s))
        };
        let half = SplitTool::Plane(Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap());
        let cut = crate::trim(&sheet, &half, on(5.0, 5.0)).unwrap();
        let slant = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.2, 1.0, 0.0)).unwrap());
        let cut = crate::trim(&cut, &slant, on(5.0, 2.0)).unwrap();
        assert_eq!(cut.face_count(), 1);
        let (out, note) =
            extend_surface_noted(&cut, &[Vec3::new(0.0, 5.0, 0.0)], &with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true)).unwrap();
        assert_eq!(note, Vec::new(), "the flat strip was built");
        assert_eq!(out.face_count(), 2, "the strip sewn on");
        let run = 1.140625f64.sqrt();
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.min.x + 5.0 / run).abs() < 1e-6 && (bb.min.z + 0.375 * 5.0 / run).abs() < 1e-6, "flat: {bb:?}");
        assert!(rel(area(&out), area(&cut) + 50.0) < 1e-4, "{} vs {} + 50", area(&out), area(&cut)); // (measured on meshes)
    }

    /// Asking which of several edges is refused: the first that is; none where none is alone; and
    /// work stopped while asking ends the search as a stop, not as the refusal.
    #[test]
    fn the_search_for_the_refused_edge_stops_when_the_work_does() {
        let points = [1.0, 2.0, 3.0].map(|x| Vec3::new(x, 0.0, 0.0));
        assert_eq!(first_refused(&points, |p| Ok(p.x > 1.5)).unwrap(), Some(points[1]));
        assert_eq!(first_refused(&points, |_| Ok(false)).unwrap(), None);
        let e = first_refused(&points, |p| if p.x < 1.5 { Ok(false) } else { Err(KernelError::Stopped("extend".into())) }).unwrap_err();
        assert!(matches!(e, KernelError::Stopped(_)), "{e:?}");
    }

    /// An L pulled back at two edges, the second ending at its inner corner: refused, naming that
    /// one, and a trace holds the one call that was asked for, not the tries alone that found
    /// which edge it was.
    #[test]
    fn the_search_for_the_refused_edge_is_not_traced() {
        let l = floor(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [10.0, 10.0], [10.0, 20.0], [0.0, 20.0]]);
        let run = solidcraft_smlib::trace::Run::new();
        let at = [Vec3::new(20.0, 5.0, 0.0), Vec3::new(15.0, 10.0, 0.0)];
        let e = run.within(|| extend_surface(&l, &at, &with(ExtendMode::Natural, ExtendLimit::Distance(-2.0), true))).unwrap_err().to_string();
        assert!(e.contains("[15, 10, 0]") && e.contains("inner corner"), "{e}");
        let calls = run.take().into_iter().filter(|e| matches!(e, solidcraft_smlib::trace::Event::Call { op: "shrink_sheet", .. })).count();
        assert_eq!(calls, 1);
    }

    /// The floor of #30988, 0…20 × 0…20 in z = 0.
    const FLOOR: [[f64; 2]; 4] = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]];

    /// The planar region of `points` in z = 0.
    fn floor(points: &[[f64; 2]]) -> Body {
        let pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&pts), holes: vec![] }).unwrap()
    }

    /// A wall 10 tall standing on the line y = 20, z = 0 over x `from`…`to` (one plane face, its
    /// surface's whole box).
    fn wall(from: f64, to: f64) -> Body {
        crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(from, 20.0), b: Vec2::new(to, 20.0) }]], 0.0, 10.0).unwrap()
    }

    /// Two sheets stitched into one body of two faces, the longer edge split where the shorter
    /// one ends.
    fn sewn_up(a: &Body, b: &Body) -> Body {
        let s = crate::stitch(&[a, b], 0.0).unwrap();
        assert_eq!(s.face_count(), 2);
        s
    }

    /// Whether `b` has an edge of `uses` face uses from `p` to `q` (either way).
    fn edge_between(b: &Body, p: Vec3, q: Vec3, uses: usize) -> bool {
        let r = b.record();
        let at = |v: u32| r.vertices.get(v as usize).map(|x| Vec3::new(x.point[0], x.point[1], x.point[2]));
        r.edges.iter().any(|e| {
            e.uses.len() == uses
                && match (at(e.vertices[0]), at(e.vertices[1])) {
                    (Some(a), Some(z)) => (a.dist(p) < 1e-6 && z.dist(q) < 1e-6) || (a.dist(q) < 1e-6 && z.dist(p) < 1e-6),
                    _ => false,
                }
        })
    }

    /// #30988: a wall standing on part of the floor's back edge (x 0…10 of 0…20), its free side
    /// x = 10 pushed 5, grows along that edge: the wall 15 × 10, the floor as it was, 400 + 150 =
    /// 550, two faces and as many edges as before (the floor's back edge split at x = 15 instead
    /// of 10), the wall's bottom sewn to the floor from x = 0 to 15 and the floor's edge free from
    /// 15 to 20. Tangent and curvature continue a plane as itself: the same. Only the wall
    /// changed.
    #[test]
    fn a_wall_on_part_of_an_edge_grows_along_it() {
        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 10.0));
        assert!(rel(area(&s), 500.0) < 1e-9, "{}", area(&s));
        assert_eq!(edges(&s), 8);
        let at = [Vec3::new(10.0, 20.0, 5.0)];
        for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
            let out = extend_surface(&s, &at, &with(mode, ExtendLimit::Distance(5.0), true)).unwrap();
            assert!(rel(area(&out), 550.0) < 1e-9, "{mode:?}: {}", area(&out));
            assert_eq!((out.face_count(), edges(&out)), (2, 8), "{mode:?}");
            assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 0.0), 2), "{mode:?}");
            assert!(edge_between(&out, Vec3::new(15.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), 1), "{mode:?}");
            assert!(edge_between(&out, Vec3::new(15.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 10.0), 1), "{mode:?}");
            let bb = measure(&out).unwrap().bbox;
            assert!(bb.min.dist(Vec3::new(0.0, 0.0, 0.0)) < 1e-9 && bb.max.dist(Vec3::new(20.0, 20.0, 10.0)) < 1e-9, "{mode:?}: {bb:?}");
        }
        let out = extend_surface(&s, &at, &natural(5.0)).unwrap();
        let changes: Vec<Change> = out.history().unwrap().faces.iter().map(|f| f.change).collect();
        assert_eq!(changes.iter().filter(|c| **c == Change::Modified).count(), 1, "{changes:?}");
    }

    /// The same wall pushed 10 reaches the end of the floor's edge: 400 + 200 = 600, its bottom
    /// sewn along the whole of that edge, now one edge (7 edges). Pushed 12 it would run on 2 past
    /// the floor's corner: refused. Up to the plane x = 15 it would be built long and trimmed back,
    /// running past the floor's edge first: not supported yet.
    #[test]
    fn a_wall_grows_along_an_edge_to_its_end_and_no_further() {
        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 10.0));
        let at = [Vec3::new(10.0, 20.0, 5.0)];
        let out = extend_surface(&s, &at, &natural(10.0)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (2, 7));
        assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(20.0, 20.0, 0.0), 2));
        let e = extend_surface(&s, &at, &natural(12.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(15.0, 0.0, 0.0), Vec3::X).unwrap());
        let e = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
    }

    /// A wall over the floor's whole back edge, as before: its side alone is refused (the wall's
    /// bottom would run past the floor's corner, where the floor's edge turns), and with the
    /// floor's side picked too both grow 5: 25 × 20 + 25 × 10 = 750.
    #[test]
    fn a_wall_over_the_whole_edge_still_needs_the_floor_s_edge() {
        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 20.0));
        let e = extend_surface(&s, &[Vec3::new(20.0, 20.0, 5.0)], &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
        let both = extend_surface(&s, &[Vec3::new(20.0, 20.0, 5.0), Vec3::new(20.0, 10.0, 0.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&both), 750.0) < 1e-9, "{}", area(&both));
        assert_eq!((both.face_count(), edges(&both)), (2, edges(&s)));
    }

    /// Trimmed faces: the floor a trapezoid (0, 0), (30, 0), (20, 20), (0, 20), (30 + 20) / 2 · 20
    /// = 500, and the wall a plane face over x 0…10 with a 2 × 2 hole, 96. Its free side pushed
    /// 5 grows its trim within its plane, the hole kept: 146, 646 in all, the faces and edges as
    /// many as before, the wall's bottom sewn to the floor from x = 0 to 15.
    #[test]
    fn a_trimmed_wall_on_part_of_a_trimmed_floor_s_edge_grows_along_it() {
        let trapezoid = floor(&[[0.0, 0.0], [30.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
        // In the plane y = 20, whose sketch y is −z: z 0…10.
        let square = |a: f64, b: f64| Loop2::polygon(&[Vec2::new(a, -a), Vec2::new(b, -a), Vec2::new(b, -b), Vec2::new(a, -b)]);
        let holed = patch_region(
            &Plane { origin: Vec3::new(0.0, 20.0, 0.0), ..Plane::XZ },
            &Region2 { outer: square(0.0, 10.0), holes: vec![square(4.0, 6.0)] },
        )
        .unwrap();
        assert!(rel(area(&holed), 96.0) < 1e-9, "{}", area(&holed));
        let s = sewn_up(&trapezoid, &holed);
        let out = extend_surface(&s, &[Vec3::new(10.0, 20.0, 5.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&out), 646.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 0.0), 2));
    }

    /// A curved floor: the parabolic sheet z = x²/20 (0 ≤ x, y ≤ 10) and a wall in the plane
    /// x = 10 standing on its straight edge there (z = 5) over y 0…5, 10 tall, a crease of 45°.
    /// Its free side y = 5 pushed 3 grows along the floor's edge: 10 · s(10) + 10 · 8, the wall's
    /// bottom sewn to the floor from y = 0 to 8.
    #[test]
    fn a_wall_on_part_of_a_curved_floor_s_edge_grows_along_it() {
        let w = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 5.0) }]], 5.0, 15.0).unwrap();
        let s = sewn_up(&parabola(), &w);
        let out = extend_surface(&s, &[Vec3::new(10.0, 5.0, 10.0)], &natural(3.0)).unwrap();
        let want = 10.0 * parabola_arc(10.0) + 80.0;
        assert!(rel(area(&out), want) < 1e-4, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        assert!(edge_between(&out, Vec3::new(10.0, 0.0, 5.0), Vec3::new(10.0, 8.0, 5.0), 2));
    }

    /// A curved shared edge: a cylinder wall (radius 10, 10 tall) standing on the arc of a half
    /// disc (radius 10, 50π) over angles 0…π/4. Its free side at π/4 pushed 5 round the axis:
    /// the cylinder continues along the disc's arc to π/4 + ½, 10 · 10 (π/4 + ½), 75π + 50 in
    /// all, the faces and edges as many as before. A tangent run-off leaves the arc: refused.
    /// Pushed 25, past the arc's end at π (10 · 3π/4 = 23.56 away): refused.
    #[test]
    fn a_cylinder_wall_grows_along_part_of_an_arc() {
        let disc = patch_region(
            &Plane::XY,
            &Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
                        Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    ],
                },
                holes: vec![],
            },
        )
        .unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: FRAC_PI_4 }];
        let w = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
        let s = sewn_up(&disc, &w);
        let side = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 5.0)];
        let out = extend_surface(&s, &side, &natural(5.0)).unwrap();
        let want = 75.0 * PI + 50.0;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        let e = extend_surface(&s, &side, &with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true)).unwrap_err();
        assert!(e.to_string().contains("leaves the face next to it"), "{e}");
        let e = extend_surface(&s, &side, &natural(25.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
    }

    /// The cylinder wall of [`a_cylinder_wall_grows_along_part_of_an_arc`] over 0…3π/4, so that
    /// the edge it shares with the disc is longer than the arc running on from it (its circle the
    /// curve the join keeps): pushed 5 it continues along the arc to 3π/4 + ½, 50π + 10 · 10
    /// (3π/4 + ½) = 125π + 50; pushed 10, past the arc's end at π (10 · π/4 = 7.85 away): refused.
    #[test]
    fn a_long_cylinder_wall_grows_along_the_rest_of_an_arc() {
        let disc = patch_region(
            &Plane::XY,
            &Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI },
                        Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    ],
                },
                holes: vec![],
            },
        )
        .unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: 3.0 * FRAC_PI_4 }];
        let w = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
        let s = sewn_up(&disc, &w);
        let end = 3.0 * FRAC_PI_4;
        let side = [Vec3::new(10.0 * end.det_cos(), 10.0 * end.det_sin(), 5.0)];
        let out = extend_surface(&s, &side, &natural(5.0)).unwrap();
        let want = 125.0 * PI + 50.0;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        let e = extend_surface(&s, &side, &natural(10.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
    }

    /// Up to a target across a real crease is refused as the crease, as before (#30988 keeps the
    /// L's refusal): the L of two planes, one top edge up to the plane z = 30, and up to a sheet
    /// across the top. Along part of an edge, up to a target is not supported yet: the issue's
    /// wall up to a sheet standing at x = 15.
    #[test]
    fn up_to_a_target_across_a_crease_is_still_the_crease() {
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }, Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let s = crate::extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 30.0), Vec3::Z).unwrap());
        let e = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");
        let lid = patch_region(
            &Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY },
            &Region2 {
                outer: Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(15.0, -5.0), Vec2::new(15.0, 15.0), Vec2::new(-5.0, 15.0)]),
                holes: vec![],
            },
        )
        .unwrap();
        let e = extend_surface(&s, &[Vec3::new(5.0, 0.0, 20.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&lid), true)).unwrap_err();
        assert!(e.to_string().contains("crease"), "{e}");

        let s = sewn_up(&floor(&FLOOR), &wall(0.0, 10.0));
        let stop = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(15.0, 15.0), b: Vec2::new(15.0, 25.0) }]], -5.0, 15.0).unwrap();
        let e = extend_surface(&s, &[Vec3::new(10.0, 20.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), true)).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
    }

    /// A wall whose top edge is two edges (the wall a plane face of five sides, a vertex at
    /// x = 5 on its top): pushed 5 it grows along the floor's edge, 550, its bottom sewn from
    /// x = 0 to 15; pushed 12 it would overhang the floor's corner by 2: refused, though its
    /// face may come out with another number of edges than it had.
    #[test]
    fn a_wall_of_five_sides_grows_along_an_edge_and_no_further() {
        let w = patch_region(
            &Plane { origin: Vec3::new(0.0, 20.0, 0.0), ..Plane::XZ },
            &Region2 {
                outer: Loop2::polygon(&[
                    Vec2::new(0.0, 0.0),
                    Vec2::new(10.0, 0.0),
                    Vec2::new(10.0, -10.0),
                    Vec2::new(5.0, -10.0),
                    Vec2::new(0.0, -10.0),
                ]),
                holes: vec![],
            },
        )
        .unwrap();
        assert_eq!(edges(&w), 5);
        let s = sewn_up(&floor(&FLOOR), &w);
        let at = [Vec3::new(10.0, 20.0, 5.0)];
        let out = extend_surface(&s, &at, &natural(5.0)).unwrap();
        assert!(rel(area(&out), 550.0) < 1e-9, "{}", area(&out));
        assert!(edge_between(&out, Vec3::new(0.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 0.0), 2));
        let e = extend_surface(&s, &at, &natural(12.0)).unwrap_err();
        assert!(e.to_string().contains("past the end"), "{e}");
    }

    /// A wall over the middle of the floor's back edge, x 5…15 of 0…20, both its sides pushed
    /// 3: two sides run along the one floor edge, each joined where it ended and split where it
    /// now ends: the wall 16 × 10, 400 + 160 = 560, as many edges as before (9), its bottom sewn
    /// from x = 2 to 18.
    #[test]
    fn a_wall_in_the_middle_of_an_edge_grows_both_ways_along_it() {
        let s = sewn_up(&floor(&FLOOR), &wall(5.0, 15.0));
        assert_eq!(edges(&s), 9);
        let out = extend_surface(&s, &[Vec3::new(5.0, 20.0, 5.0), Vec3::new(15.0, 20.0, 5.0)], &natural(3.0)).unwrap();
        assert!(rel(area(&out), 560.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (2, 9));
        assert!(edge_between(&out, Vec3::new(2.0, 20.0, 0.0), Vec3::new(18.0, 20.0, 0.0), 2));
    }

    /// A curved face grows along part of a flat face's edge: the parabolic B-spline sheet
    /// z = x²/20 (0 ≤ x, y ≤ 10) lying on the top edge of a wall in the plane x = 0 (y 0…20,
    /// z −10…0), its edge x = 0 on the wall's top over y 0…10, a right-angle crease. Its free
    /// edge y = 10 pushed 5: the spline swept on to y = 15, 15 · s(10), and the wall's 200: its
    /// edge x = 0 sewn to the wall's top from y = 0 to 15.
    #[test]
    fn a_curved_face_grows_along_part_of_a_flat_face_s_edge() {
        let w = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 20.0) }]], -10.0, 0.0).unwrap();
        let s = sewn_up(&parabola(), &w);
        let out = extend_surface(&s, &[Vec3::new(5.0, 10.0, 1.25)], &natural(5.0)).unwrap();
        let want = 15.0 * parabola_arc(10.0) + 200.0;
        assert!(rel(area(&out), want) < 1e-4, "{} vs {want}", area(&out)); // (measured on meshes)
        assert_eq!((out.face_count(), edges(&out)), (2, edges(&s)));
        assert!(edge_between(&out, Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 15.0, 0.0), 2));
    }

    /// Sweep a spline in one face. Each span runs linearly in x with horizontal end tangents,
    /// so its mean height is the average of its two end heights.
    fn wave(plane: Plane, points: &[(f64, f64)]) -> Body {
        wave_from(plane, points, points[0].0, 12.0)
    }

    fn wave_from(plane: Plane, points: &[(f64, f64)], start: f64, depth: f64) -> Body {
        let mut row = vec![points[0]];
        let mut knots = vec![start; 4];
        let mut t = start;
        for pair in points.windows(2) {
            let [(x, y), (u, v)] = [pair[0], pair[1]];
            let dx = (u - x) / 3.0;
            row.extend([(x + dx, y), (u - dx, v), (u, v)]);
            t += u - x;
            knots.extend([t; 3]);
        }
        knots.push(t);
        spline_wall(plane, &row, knots, depth)
    }

    fn spline_wall(plane: Plane, row: &[(f64, f64)], knots: Vec<f64>, depth: f64) -> Body {
        let mut net = Vec::new();
        for d in [-depth, depth] {
            net.extend(row.iter().map(|&(x, y)| plane.offset(d).to_world(Vec2::new(x, y))));
        }
        let knots = [knots, vec![0.0, 0.0, 1.0, 1.0]];
        let surface = solidcraft_geom::bspline::NurbsSurface::new([3, 1], knots, &net, &vec![1.0; net.len()]).unwrap();
        crate::nurbs_sheet(&surface).unwrap()
    }

    const MODES: [ExtendMode; 4] = [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature, ExtendMode::Law];

    #[test]
    fn a_sharp_hump_survives_tilting_the_sheet() {
        let (sin, cos) = 30.0_f64.to_radians().det_sin_cos();
        let rotated = Plane { origin: Vec3::ZERO, x: Vec3::new(cos, sin, 0.0), y: Vec3::new(-sin, cos, 0.0) };
        let (s, c) = 17.3_f64.to_radians().det_sin_cos();
        let tilt = |v: Vec3| Vec3::new(v.x, v.y * c, v.y * s);
        let tilted = Plane { origin: Vec3::ZERO, x: tilt(rotated.x), y: tilt(rotated.y) };
        for (plane, width, overhang, mode) in
            [(tilted, 4.0, 0.0, ExtendMode::Natural), (tilted, 1.0, 0.0, ExtendMode::Natural), (rotated, 1.0, 1.0, ExtendMode::Law)]
        {
            let (a, b) = (13.0 - width / 2.0, 13.0 + width / 2.0);
            // Between a and b the cubic rises by 12t(1-t), averaging 2 mm.
            let mut row = vec![(-overhang, 21.0)];
            let mut knots = vec![0.0; 4];
            for (x, u, y) in [(-overhang, a, 21.0), (a, b, 25.0), (b, 40.0 + overhang, 21.0)] {
                let dx = (u - x) / 3.0;
                row.extend([(x + dx, y), (u - dx, y), (u, 21.0)]);
                knots.extend([u + overhang; 3]);
            }
            knots.push(40.0 + 2.0 * overhang);
            let wall = spline_wall(plane, &row, knots, 12.0);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            let corners = [Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)];
            let sheet = patch_region(&plane, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
            let at = [plane.to_world(Vec2::new(20.0, 20.0))];
            let out = extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)).unwrap();
            let want = 40.0 * 21.0 + 2.0 * width;
            assert!((area(&out) - want).abs() < 1e-5, "{mode:?} width {width}: {}", area(&out));
        }
    }

    fn overhanging_wave(n: i32, high: f64) -> Body {
        let mut points = vec![(-10.0, high)];
        points.extend((0..=2 * n).map(|i| (20.0 * f64::from(i) / f64::from(n), if i % 2 == 0 { 21.0 } else { high })));
        points.push((50.0, high));
        wave(Plane::XY, &points)
    }

    #[test]
    fn every_crest_is_reached_across_a_sheet() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        for (n, high) in [(2, 26.0), (3, 27.0), (5, 30.0), (13, 27.0), (25, 27.0), (40, 27.0), (40, 40.0)] {
            let wall = overhanging_wave(n, high);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            for mode in MODES {
                let out = extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)).unwrap();
                // The mean height is halfway between trough and crest, regardless of their count.
                let want = 40.0 * (21.0 + high) / 2.0;
                let tol = if mode == ExtendMode::Law { 1e-3 } else { 1e-6 };
                assert!((area(&out) - want).abs() < tol, "{mode:?} {n} crests to {high}: {}", area(&out));
                assert_eq!(out.edge_count(), if mode == ExtendMode::Law { 7 } else { 4 });
            }
        }
    }

    #[test]
    fn a_short_far_edge_piece_is_found_even_without_its_edge_origin() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        let edges: Vec<usize> = picked_edges(sheet.record(), sheet.size(), &at).unwrap().into_iter().map(|(e, _)| e).collect();
        let picks = law_chains(sheet.record(), &at, &edges).unwrap();
        let rule = law_rulings(&law(0.0, ExtendLimit::Distance(4.0))).unwrap();
        let long = law_strip(&sheet, &picks, &picks.chains[0], &rule, 4.0).unwrap();
        let wall = wave(Plane::XY, &[(0.0, 21.0), (12.5, 21.0), (13.0, 27.0), (13.5, 21.0), (40.0, 21.0)]);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let cut = cut_law_strip(&long, &tool, &at, &FarPoints::default()).unwrap().unwrap();
        let mut history = cut.history().unwrap().clone();
        for edge in &mut history.edges {
            edge.origins.clear();
        }
        let cut = cut.with_history(history, &[&long]).unwrap();
        assert!(keeps_far_edge(&sheet, &long, None, &cut, far_tolerance(sheet.size(), 4.0)).unwrap());
    }

    #[test]
    fn law_drops_the_uncut_strip_over_tall_waves() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        for (n, high) in [(13, 40.0), (13, 60.0), (25, 60.0), (3, 50.0)] {
            let step = 20.0 / f64::from(n);
            let points: Vec<_> = (-2..=2 * n + 2).map(|i| (step * f64::from(i), if i % 2 == 0 { 21.0 } else { high })).collect();
            let wall = wave_from(Plane::XY, &points, 0.0, 5.0);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            let out = extend_surface(&sheet, &at, &with(ExtendMode::Law, ExtendLimit::UpTo(&tool), true));
            if n == 3 {
                assert!(matches!(out, Err(KernelError::Invalid(_))));
            } else {
                let got = area(&out.unwrap());
                assert!((got - 40.0 * (21.0 + high) / 2.0).abs() < 1e-3, "{n} crests to {high}: {got}");
            }
        }
    }

    #[test]
    fn law_drops_the_uncut_strip_over_a_spike() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        for (width, height) in [(2.0, 6.0), (4.0, 79.0)] {
            let points = [(-1.0, 21.0), (20.0 - width / 2.0, 21.0), (20.0, 21.0 + height), (20.0 + width / 2.0, 21.0), (41.0, 21.0)];
            let wall = wave_from(Plane::XY, &points, 0.0, 5.0);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            let out = extend_surface(&sheet, &at, &with(ExtendMode::Law, ExtendLimit::UpTo(&tool), true)).unwrap();
            let want = 40.0 * 21.0 + width * height / 2.0;
            assert!((area(&out) - want).abs() < 1e-4, "{width} by {height}: {}", area(&out));
        }
    }

    #[test]
    fn a_longer_extension_cannot_lose_a_spike() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        for width in [4.0, 1.0, 0.5] {
            let points = [(0.0, 21.0), (13.0 - 0.4 * width, 21.0), (13.0, 27.0), (13.0 + 0.6 * width, 21.0), (40.0, 21.0)];
            let wall = wave(Plane::XY, &points);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            for mode in MODES {
                match extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)) {
                    Ok(out) => assert!((area(&out) - (840.0 + 3.0 * width)).abs() < 1e-5, "{mode:?} width {width}: {}", area(&out)),
                    Err(KernelError::Invalid(why)) => assert!(why.contains("target face"), "{why}"),
                    Err(e) => panic!("{mode:?} width {width}: {e:?}"),
                }
            }
        }
    }

    #[test]
    fn a_target_just_inside_the_search_cap_is_not_mistaken_for_the_far_edge() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        let y = 20.0 + 50.0 * 40.0_f64.det_hypot(20.0) - 0.005;
        let target = Plane::from_normal(Vec3::new(0.0, y, 0.0), Vec3::Y).unwrap();
        let tool = SplitTool::Plane(target);
        let out = extend_surface(&sheet, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), false)).unwrap();
        assert!((area(&out) - 40.0 * y).abs() < 1e-2, "area={} want={}", area(&out), 40.0 * y);
    }

    #[test]
    fn law_reaches_a_wide_level_crest_just_under_the_trial_length() {
        for scale in [5.0, 50.0] {
            let sheet = flat(0.0, 0.0, 40.0 * scale, 0.0, 20.0 * scale);
            let at = [Vec3::new(20.0 * scale, 20.0 * scale, 0.0)];
            let low = 21.0 * scale;
            let high = 20.0 * scale + FIRST_REACH * sheet.size() - 0.0001;
            let points = [(-60.0, low), (-4.0, low), (1.0, high), (39.0, high), (44.0, low), (100.0, low)];
            let wall = wave_from(Plane::XY, &points.map(|(x, y)| (x * scale, y)), 0.0, 5.0 * scale);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            let out = extend_surface(&sheet, &at, &with(ExtendMode::Law, ExtendLimit::UpTo(&tool), true)).unwrap();
            // Each shoulder includes the last fifth of a cubic rise. The integral of
            // 3t² - 2t³ over [0.8, 1] is 0.1928, in units of one 5-wide span.
            let want = scale * (40.0 * low + (38.0 + 10.0 * 0.1928) * (high - low));
            assert!((area(&out) - want).abs() < 1e-8 * want, "scale {scale}: {} vs {want}", area(&out));
        }
    }

    #[test]
    fn law_reaches_a_level_wall_from_a_two_metre_twisted_sheet() {
        let net = [Vec3::ZERO, Vec3::new(2000.0, 0.0, 300.0), Vec3::new(0.0, 1000.0, 250.0), Vec3::new(2000.0, 1000.0, -200.0)];
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let sheet = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([1, 1], knots, &net, &[1.0; 4]).unwrap()).unwrap();
        let at = edge_middle(sheet.record(), 2).unwrap();
        let bounds = measure(&sheet).unwrap().bbox;
        let y = (at - (bounds.min + bounds.max) * 0.5).normalized().unwrap();
        let frame = Plane { origin: at, x: Vec3::Z.cross(y).normalized().unwrap(), y };
        let high = FIRST_REACH * sheet.size() * 0.91;
        let points = [(-4500.0, 40.0), (-4000.0, 40.0), (-3000.0, high), (3000.0, high), (4000.0, 40.0), (4500.0, 40.0)];
        let wall = wave_from(frame, &points, 0.0, 3000.0);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let out = extend_surface(&sheet, &[at], &with(ExtendMode::Law, ExtendLimit::UpTo(&tool), true)).unwrap();
        let far = far_end_points(&out, &sheet, 1e-4).unwrap();
        assert!(!far.is_empty());
        for p in far {
            assert!(wall.face_at(p, 1e-4).is_some(), "{p:?}");
        }
    }

    #[test]
    fn a_larger_crest_cannot_hide_a_lost_spike() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        for (x, width, high) in [(6.0, 4.0, 32.0), (6.0, 1.0, 32.0), (6.0, 0.5, 32.0), (13.0, 0.5, 26.0)] {
            let points =
                [(0.0, 21.0), (x - 0.4 * width, 21.0), (x, 27.0), (x + 0.6 * width, 21.0), (22.0, 21.0), (28.0, high), (34.0, 21.0), (40.0, 21.0)];
            let wall = wave_from(Plane::XY, &points, 0.0, 5.0);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            for mode in MODES {
                match extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)) {
                    Ok(out) => {
                        let want = 840.0 + width * 6.0 / 2.0 + 12.0 * (high - 21.0) / 2.0;
                        assert!((area(&out) - want).abs() < 1e-5, "{mode:?} spike at {x}: {}", area(&out));
                        let edges: Vec<_> = (0..out.edge_count()).collect();
                        let tip = out.closest_to_point(&[], &edges, [x, 27.0, 0.0]).unwrap().unwrap();
                        assert!(tip.distance < 1e-5, "{mode:?} spike at {x}: {tip:?}");
                    }
                    Err(KernelError::Invalid(why)) => {
                        assert!(why.contains("misses part of the target face"), "{mode:?}: {why}");
                        assert!(!why.contains("fold over itself"), "{mode:?}: {why}");
                    }
                    Err(e) => panic!("{mode:?} spike at {x}: {e:?}"),
                }
            }
        }
    }

    #[test]
    fn a_spike_on_a_two_millimetre_sheet_cannot_disappear() {
        let sheet = flat(0.0, 0.0, 2.0, 0.0, 1.0);
        let at = [Vec3::new(1.0, 1.0, 0.0)];
        let wall = wave_from(Plane::XY, &[(0.0, 1.05), (0.6375, 1.05), (0.65, 1.35), (0.6625, 1.05), (2.0, 1.05)], 0.0, 0.6);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        for mode in MODES {
            match extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)) {
                Ok(out) => assert!((area(&out) - (2.1 + 0.025 * 0.3 / 2.0)).abs() < 1e-6, "{mode:?}: {}", area(&out)),
                Err(KernelError::Invalid(why)) => assert!(why.contains("misses part of the target face"), "{mode:?}: {why}"),
                Err(e) => panic!("{mode:?}: {e:?}"),
            }
        }
    }

    #[test]
    fn picks_just_inside_an_overhanging_wave() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let at = [Vec3::new(20.0, 20.0, 0.0)];
        // Check every mode at 24 mm and the separate ruled strip at 27 mm as well.
        for (high, modes) in [(24.0, &MODES[..]), (27.0, &[ExtendMode::Law][..])] {
            let wall = overhanging_wave(13, high);
            let tool = SplitTool::Face { body: &wall, face: 0 };
            for &mode in modes {
                let out = extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)).unwrap();
                for i in 1..400 {
                    let x = 0.1 * (f64::from(i) + 0.137);
                    let span = x * 13.0 / 20.0;
                    let t = 1.0 - (span % 2.0 - 1.0).abs();
                    let y = 21.0 + (high - 21.0) * t * t * (3.0 - 2.0 * t);
                    for d in [0.1, 0.2, 0.3] {
                        assert!(out.face_at(Vec3::new(x, y - d, 0.0), 1e-6).is_some(), "{mode:?} at {x}, {y} minus {d}");
                    }
                }
            }
        }
    }

    #[test]
    fn an_off_center_crest_is_reached_when_extending_multiple_edges() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        // A single asymmetric peak at x = 13 adds 10 × 6 / 2 to the 40 × 21 rectangle.
        let wall = wave(Plane::XY, &[(-1.0, 21.0), (9.0, 21.0), (13.0, 27.0), (19.0, 21.0), (41.0, 21.0)]);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let divide = SplitTool::Plane(Plane::from_normal(Vec3::new(20.0, 0.0, 0.0), Vec3::X).unwrap());
        let split = crate::split_faces(&sheet, &[0], &divide).unwrap();
        let both = [Vec3::new(10.0, 20.0, 0.0), Vec3::new(30.0, 20.0, 0.0)];
        for mode in MODES {
            let out = extend_surface(&split, &both, &with(mode, ExtendLimit::UpTo(&tool), true)).unwrap();
            assert!((area(&out) - 870.0).abs() < 1e-4, "{mode:?}: {}", area(&out));
        }
    }

    #[test]
    fn a_cylindrical_sheet_reaches_both_crests() {
        let sheet = cylinder_strip(PI);
        let at = [Vec3::new(0.0, 10.0, 20.0)];
        let wall = wave(Plane::XZ, &[(-10.0, -21.0), (-5.0, -27.0), (0.0, -21.0), (5.0, -27.0), (10.0, -21.0)]);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        for mode in MODES {
            let out = extend_surface(&sheet, &at, &with(mode, ExtendLimit::UpTo(&tool), true)).unwrap();
            for x in [-5.0, 5.0] {
                let crest = Vec3::new(x, 75.0_f64.sqrt(), 27.0);
                assert!(out.face_at(crest, 1e-5).is_some(), "{crest}");
            }
        }
    }

    /// A flat strip x −5…5 grown at both its ends, y = ±5, up to a post of radius 10 round it. The
    /// first length that reaches the post on both sides is taken (#36215): cut 8 long, each side of the
    /// strip runs from one far end to the other and is no far edge.
    ///
    /// Both cuts are arcs of the post's own circle, held here to 1e-9. The area is held to 1e-7 of
    /// itself, what the kernel measures an area to: it integrates in a 2D copy of the arc, which it
    /// samples differently for each length of the strip. Cut from a strip y = ±10.6 long the same two
    /// arcs measure 1.5e-5 less than from one that reaches ±10, ±12 or ±707.
    #[test]
    fn extending_opposite_edges_keeps_the_sides_between_them() {
        let sheet = flat(0.0, -5.0, 5.0, -5.0, 5.0);
        let post = crate::cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 10.0, 10.0).unwrap();
        let face = post.face_at(Vec3::new(0.0, 10.0, 0.0), 1e-6).unwrap();
        let tool = SplitTool::Face { body: &post, face };
        let at = [Vec3::new(0.0, -5.0, 0.0), Vec3::new(0.0, 5.0, 0.0)];
        let (long, grown, ..) = continued(&sheet, &at, &[], 8.0, ExtendMode::Natural, false).unwrap();
        let CutBack::Cut(cut) = cut_back(&sheet, &long, &grown, &[], &tool).unwrap() else { panic!("not cut") };
        assert!(!keeps_far_edge(&sheet, &long, Some(&grown), &cut, far_tolerance(sheet.size(), 8.0)).unwrap());
        let out = extend_surface(&sheet, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        let edges = &out.record().edges;
        assert_eq!((out.face_count(), edges.len()), (1, 4));
        let mut arcs = 0;
        for e in edges {
            let c = ExactCurve::read(e.parameters()).unwrap();
            let points: Vec<Vec3> = (0..=16).map(|k| c.at(e.interval, f64::from(k) / 16.0).unwrap().0).collect();
            if points.iter().all(|p| (p.x.abs() - 5.0).abs() < 1e-9) {
                continue; // a side of the strip
            }
            arcs += 1;
            for p in points {
                assert!((p.x.det_hypot(p.y) - 10.0).abs() < 1e-9 && p.z.abs() < 1e-9, "{p:?}");
            }
        }
        assert_eq!(arcs, 2);
        // The strip inside the circle consists of two 60° sectors and two triangles.
        let want = 100.0 * PI / 3.0 + 50.0 * 3.0_f64.sqrt();
        assert!(rel(area(&out), want) < 1e-7, "{}", area(&out));
    }

    /// A half cylinder of radius 10 about Z (heights 0…20) grown at both its generators, x = ±10,
    /// down to one wavy floor: y = −2, with a narrow trough down to y = −6 at z = 5 and at z = 15.
    /// Too short a length on either side is cut at both ends and in the middle of its far edge and
    /// keeps only short pieces of it over the troughs' tips (grown 6 the far edges lie at
    /// y = −10 sin 0.6 = −5.65), so a longer one must be taken, for all that the arcs between the two
    /// far edges are no far edges (#36215). At depth f the sheet spans 10 (π + 2 asin(f/10)): f = 2
    /// over 12 of the 20, and four ramps, 2 each, of the smoothstep from 2 to 6.
    #[test]
    fn both_opposite_sides_reach_a_wavy_floor_all_along() {
        let sheet = cylinder_strip(PI);
        let at = [Vec3::new(10.0, 0.0, 10.0), Vec3::new(-10.0, 0.0, 10.0)];
        let floor = Plane { origin: Vec3::ZERO, x: Vec3::Z, y: Vec3::Y };
        let points = [(-1.0, -2.0), (3.0, -2.0), (5.0, -6.0), (7.0, -2.0), (13.0, -2.0), (15.0, -6.0), (17.0, -2.0), (21.0, -2.0)];
        let wall = wave(floor, &points);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        // Simpson's rule over one ramp, in 100 steps (its error is under 1e-8 in the area).
        let turn = |t: f64| (0.2 + 0.4 * t * t * (3.0 - 2.0 * t)).det_asin();
        let weight = |k: u32| if k == 0 || k == 100 { 1.0 } else { f64::from(2 + 2 * (k % 2)) };
        let ramp = (0..=100).map(|k| weight(k) * turn(f64::from(k) / 100.0)).sum::<f64>() / 300.0;
        let want = 10.0 * (20.0 * PI + 2.0 * (12.0 * 0.2_f64.det_asin() + 8.0 * ramp));
        assert!((want - 743.324_360).abs() < 1e-6, "{want}");
        let out = extend_surface(&sheet, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&out), want) < 1e-6, "{} against {want}", area(&out));
        assert_eq!(out.face_count(), 1);
        for side in [-1.0, 1.0] {
            for (z, depth) in [(5.0, 6.0), (15.0, 6.0), (1.0, 2.0), (10.0, 2.0), (19.0, 2.0)] {
                let on = |d: f64| Vec3::new(side * (100.0 - d * d).sqrt(), -d, z);
                assert!(out.face_at(on(depth), 1e-5).is_some(), "{side} {z}");
                assert!(out.face_at(on(depth + 0.01), 1e-5).is_none(), "{side} {z}");
            }
        }
    }

    /// A round post covers only x = 15…25. Even its complete cylinder cannot stop the whole edge.
    #[test]
    fn a_face_that_cannot_span_the_sheet_is_refused() {
        let sheet = flat(0.0, 0.0, 40.0, 0.0, 20.0);
        let post = crate::cylinder(Vec3::new(20.0, 30.0, -5.0), Vec3::Z, 5.0, 10.0).unwrap();
        let face = post.face_at(Vec3::new(20.0, 25.0, 0.0), 1e-6).unwrap();
        let tool = SplitTool::Face { body: &post, face };
        let behind = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, -5.0, 0.0), Vec3::Y).unwrap());
        for mode in MODES {
            for target in [&tool, &behind] {
                let err = extend_surface(&sheet, &[Vec3::new(20.0, 20.0, 0.0)], &with(mode, ExtendLimit::UpTo(target), true)).unwrap_err();
                assert!(matches!(err, KernelError::Invalid(_)), "{mode:?} {err}");
            }
        }
    }

    /// Up to a whole body: a square sheet extended in x under a stair of two risers, x = 15 for
    /// y < 5 and x = 18 for y > 5, stops on each: 5 * 15 + 5 * 18 = 165. Up to a wall over half of
    /// the edge, the wall's plane x = 15, extended, stops the other half too (#31077): 10 * 15. So
    /// does the plane of a wall wholly beside the extension, whose border the extension passes. A
    /// solid there has no border, is met nowhere, and refused; so are a tangent extension and a body
    /// through the sheet.
    #[test]
    fn extends_up_to_every_face_of_a_whole_body() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let wall = |points: &[[f64; 2]]| {
            let v = |p: &[f64; 2]| Vec2::new(p[0], p[1]);
            let chain = points.windows(2).map(|w| Seg2::Line { a: v(&w[0]), b: v(&w[1]) }).collect::<Vec<_>>();
            crate::extrude_sheet(&Plane::XY, &[chain], -5.0, 5.0).unwrap()
        };
        let to = |body: &Body, mode| extend_surface(&s, &at, &with(mode, ExtendLimit::UpToBody(body), true));
        let stair = wall(&[[15.0, -1.0], [15.0, 5.0], [18.0, 5.0], [18.0, 11.0]]);
        let out = to(&stair, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 165.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!(bb.min.x.abs() < 1e-9 && (bb.max.x - 18.0).abs() < 1e-9, "{bb:?}");
        // A wall far past 50 times the sheet's size is reached: 10 * 1000.
        let distant = wall(&[[1000.0, -1.0], [1000.0, 11.0]]);
        let out = to(&distant, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 10_000.0) < 1e-9, "{}", area(&out));
        let half = wall(&[[15.0, -1.0], [15.0, 5.0]]);
        let out = to(&half, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 150.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 15.0).abs() < 1e-9);
        let aside = wall(&[[15.0, 20.0], [15.0, 30.0]]);
        let out = to(&aside, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 150.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 15.0).abs() < 1e-9);
        let solid_aside = crate::box_solid(Vec3::new(15.0, 20.0, -5.0), Vec3::new(18.0, 30.0, 5.0)).unwrap();
        let e = to(&solid_aside, ExtendMode::Natural).unwrap_err();
        assert!(e.to_string().contains("never meets"), "{e}");
        let through = wall(&[[5.0, -1.0], [5.0, 11.0]]);
        assert!(to(&through, ExtendMode::Natural).is_err());
        assert!(to(&stair, ExtendMode::Tangent).is_err());
    }

    /// The square 0…20 × 0…20 of #31077, its edge x = 20.
    fn square20() -> Body {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        patch_region(&Plane::XY, &r).unwrap()
    }

    /// Up to a whole body smaller than the extension (#31077): the box `Stop` x 30…34, y 5…11,
    /// z −2…2 stands in front of the middle of the square's edge x = 20. Its face x = 30, met
    /// first, has its plane extended across the whole edge: the sheet runs to x = 30, 20 × 30 =
    /// 600, one face, as up to that face alone. A cylinder lying along y (radius 2, axis at
    /// x = 32, z = 1, y 5…11) is met first on its side, which crosses z = 0 at x = 32 − √3: the
    /// side, extended along its axis, stops the whole edge there, 20 (32 − √3).
    #[test]
    fn extends_up_to_a_body_smaller_than_the_extension() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!(bb.min.x.abs() < 1e-9 && (bb.max.x - 30.0).abs() < 1e-9 && bb.min.y.abs() < 1e-9 && (bb.max.y - 20.0).abs() < 1e-9, "{bb:?}");
        assert_eq!(out.face_count(), 1);
        let h = out.history().unwrap();
        assert!(h.faces.iter().all(|f| f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 })), "{h:?}");
        let face = crate::surfaces::nearest_face(&stop, Vec3::new(30.0, 8.0, 0.0)).unwrap();
        let tool = SplitTool::Face { body: &stop, face };
        let one = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&one), area(&out)) < 1e-9, "{} vs {}", area(&one), area(&out));
        // Its sides square to the edge: the same, the square's sides continued.
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), false)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        // Law at 0°: the square and a 20 × 10 strip, 600 in two faces.
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&stop))).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        assert_eq!(out.face_count(), 2);

        let rod = crate::cylinder(Vec3::new(32.0, 5.0, 1.0), Vec3::Y, 2.0, 6.0).unwrap();
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&rod), true)).unwrap();
        let x = 32.0 - 3f64.sqrt();
        assert!(rel(area(&out), 20.0 * x) < 1e-9, "{} vs {}", area(&out), 20.0 * x);
        assert!((measure(&out).unwrap().bbox.max.x - x).abs() < 1e-9, "{:?}", measure(&out).unwrap().bbox);
    }

    /// Up to a body smaller than the extension, off curved and spline bases and a trimmed sheet
    /// (#31077). The quarter cylinder strip (radius 10, heights 0…20) up its axis under a slab
    /// z 30…32 over x −1…5 only (the arc's part past 60°): the slab's underside z = 30, extended,
    /// stops the whole arc, 10 · π/2 · 30. The parabolic sheet z = x²/20 (0 ≤ x, y ≤ 10)
    /// continued past x = 10 into a box x 15…18, z 0…30 over y 4…6 only: its face x = 15, extended,
    /// stops it at x = 15, 10 · s(15) (s the parabola's arc length from x = 0). The square with
    /// its corner (0, 20) cut off 5 × 5 (a trimmed sheet, 400 − 12.5), its edge x = 20 by law at
    /// 0° up to the box of #31077: a 20 × 10 strip, 587.5.
    #[test]
    fn extends_off_curved_spline_and_trimmed_sheets_up_to_a_smaller_body() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let slab = crate::box_solid(Vec3::new(-1.0, 0.0, 30.0), Vec3::new(5.0, 12.0, 32.0)).unwrap();
        let out = extend_surface(&c, &top, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&slab), true)).unwrap();
        let want = 10.0 * FRAC_PI_2 * 30.0;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 30.0).abs() < 1e-6);

        let p = parabola();
        let block = crate::box_solid(Vec3::new(15.0, 4.0, 0.0), Vec3::new(18.0, 6.0, 30.0)).unwrap();
        let out = extend_surface(&p, &[Vec3::new(10.0, 5.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&block), true)).unwrap();
        let want = 10.0 * parabola_arc(15.0);
        assert!(rel(area(&out), want) < 1e-4, "{} vs {want}", area(&out)); // (measured on meshes)
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.x - 15.0).abs() < 1e-6 && (bb.max.z - 11.25).abs() < 1e-6, "{bb:?}");

        let pts = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (5.0, 20.0), (0.0, 15.0)];
        let r = Region2 { outer: Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
        let cut = patch_region(&Plane::XY, &r).unwrap();
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        let out = extend_surface(&cut, &[Vec3::new(20.0, 10.0, 0.0)], &law(0.0, ExtendLimit::UpToBody(&stop))).unwrap();
        assert!(rel(area(&out), 587.5) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-9);
    }

    /// Refused up to a body smaller than the extension (#31077), natural and law alike: a wall
    /// slanting from (30, 5) to (25, 11) in front of the edge, whose plane runs on into the square
    /// (it reaches y = 20 at x = 17.5): stopping there would cut the surface itself. A box beside
    /// the extension is met nowhere. A block x 28…34, y 6…14 with a half-round groove (axis along
    /// z through (28, 10), radius 3) facing the edge: the groove's cylinder, extended, would bite
    /// a half disc out of the sheet in front of the block, where there is no body. A stair
    /// narrower than the edge (x = 25 over y 2…5, x = 28 over y 5…8): the plane x = 25, extended,
    /// would stop the sheet 3 short of the face x = 28 where the sheet meets it. Tangent and
    /// curvature extensions up to a whole body are still not supported.
    #[test]
    fn up_to_a_smaller_body_refused() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let natural_to = |b: &Body| extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(b), true));
        let law_to = |b: &Body| extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(b)));
        let line = vec![Seg2::Line { a: Vec2::new(30.0, 5.0), b: Vec2::new(25.0, 11.0) }];
        let slant = crate::extrude_sheet(&Plane::XY, &[line], -2.0, 2.0).unwrap();
        for e in [natural_to(&slant).unwrap_err(), law_to(&slant).unwrap_err()] {
            assert!(e.to_string().contains("cuts the surface itself"), "{e}");
        }
        let aside = crate::box_solid(Vec3::new(30.0, 25.0, -2.0), Vec3::new(34.0, 31.0, 2.0)).unwrap();
        for e in [natural_to(&aside).unwrap_err(), law_to(&aside).unwrap_err()] {
            assert!(e.to_string().contains("never meets the body"), "{e}");
        }
        let block = crate::box_solid(Vec3::new(28.0, 6.0, -2.0), Vec3::new(34.0, 14.0, 2.0)).unwrap();
        let round = crate::cylinder(Vec3::new(28.0, 10.0, -5.0), Vec3::Z, 3.0, 10.0).unwrap();
        let groove = crate::boolean(&block, &round, crate::BoolOp::Cut).unwrap().unwrap();
        for e in [natural_to(&groove).unwrap_err(), law_to(&groove).unwrap_err()] {
            assert!(e.to_string().contains("don't stop it on those faces"), "{e}");
        }
        let chain = vec![
            Seg2::Line { a: Vec2::new(25.0, 2.0), b: Vec2::new(25.0, 5.0) },
            Seg2::Line { a: Vec2::new(25.0, 5.0), b: Vec2::new(28.0, 5.0) },
            Seg2::Line { a: Vec2::new(28.0, 5.0), b: Vec2::new(28.0, 8.0) },
        ];
        let stair = crate::extrude_sheet(&Plane::XY, &[chain], -2.0, 2.0).unwrap();
        for e in [natural_to(&stair).unwrap_err(), law_to(&stair).unwrap_err()] {
            assert!(e.to_string().contains("don't stop it on those faces"), "{e}");
        }
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        for mode in [ExtendMode::Tangent, ExtendMode::Curvature] {
            let e = extend_surface(&s, &at, &with(mode, ExtendLimit::UpToBody(&stop), true)).unwrap_err();
            assert!(e.to_string().contains("not supported yet"), "{mode:?}: {e}");
        }
    }

    /// Up to a body smaller than the extension where the whole extension folds (CodeRabbit on
    /// #31359): the half cylinder (radius 10, x from 10 over y = 10 to -10) cut by the slanted
    /// plane z = 15 - 0.3 y, its top edge moved up. Unrolled, the top is z = 15 - 3 sin(s/10),
    /// whose radius of curvature at its low point is 33.3, so the extension the body's reach asks
    /// (fifty body sizes) folds or leaves the surface, and shorter ones are built. A lid x -3..3, y 0..12, z 20..22 is narrower than the arc: every
    /// shortened extension misses it in part, and its underside z = 20, extended, stops the whole
    /// top there, as up to that face alone: the half cylinder up to z = 20, 200 pi, ending on the
    /// lid.
    #[test]
    fn a_folding_extension_up_to_a_narrower_lid_stops_on_it() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: 0.0, sweep: PI }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.3, 1.0)).unwrap());
        let cut = crate::trim(&sheet, &tool, Vec3::new(0.0, 10.0, 1.0)).unwrap();
        let at = [Vec3::new(0.0, 10.0, 12.0)];
        let lid = crate::box_solid(Vec3::new(-3.0, 0.0, 20.0), Vec3::new(3.0, 12.0, 22.0)).unwrap();
        let out = extend_surface(&cut, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&lid), true)).unwrap();
        let want = 200.0 * PI;
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.z - 20.0).abs() < 1e-6, "{bb:?}");
        let face = crate::surfaces::nearest_face(&lid, Vec3::new(0.0, 10.0, 20.0)).unwrap();
        let under = SplitTool::Face { body: &lid, face };
        let one = extend_surface(&cut, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&under), true)).unwrap();
        assert!(rel(area(&one), area(&out)) < 1e-6, "{} vs {}", area(&one), area(&out));
    }

    /// A wall that is an arc (radius 100, 1 rad, z 0..40) extended up to a block over the lower half
    /// of its edge stops on the block's front y = 15 all along the edge, also above the block: 40 high,
    /// 100 (1 + asin 0.15) long. The longest extension tried is just short of a full turn, its far
    /// edge back beside the wall's start, and can't be cut there.
    #[test]
    fn an_arc_wall_up_to_a_block_over_part_of_its_edge_stops_on_its_front() {
        let at = [Vec3::new(100.0, 0.0, 20.0)];
        let block = crate::box_solid(Vec3::new(50.0, 15.0, -8.0), Vec3::new(300.0, 25.0, 20.0)).unwrap();
        let out = extend_surface(&arc_wall(), &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&block), true)).unwrap();
        #[allow(clippy::disallowed_methods)] // the test's closed form
        let want = 40.0 * 100.0 * (1.0 + 0.15f64.asin());
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.y - 15.0).abs() < 1e-6, "{bb:?}");
        let face = crate::surfaces::nearest_face(&block, Vec3::new(98.87, 15.0, 10.0)).unwrap();
        let front = SplitTool::Face { body: &block, face };
        let one = extend_surface(&arc_wall(), &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&front), true)).unwrap();
        assert!(rel(area(&one), area(&out)) < 1e-6, "{} vs {}", area(&one), area(&out));
    }

    /// The same block with a second one above it, set back to y = 60 over z 20..30: the wall runs on
    /// there past y = 15 and meets it, so neither front stops all of the edge where it meets the
    /// blocks. It is refused, and not stopped at y = 15 by an extension too short to reach y = 60.
    #[test]
    fn an_arc_wall_up_to_a_stepped_block_is_not_stopped_short_of_the_step() {
        let at = [Vec3::new(100.0, 0.0, 20.0)];
        let low = crate::box_solid(Vec3::new(50.0, 15.0, -8.0), Vec3::new(300.0, 90.0, 20.0)).unwrap();
        let back = crate::box_solid(Vec3::new(50.0, 60.0, 10.0), Vec3::new(300.0, 90.0, 30.0)).unwrap();
        let stepped = crate::boolean(&low, &back, crate::BoolOp::Union).unwrap().unwrap();
        assert!(extend_surface(&arc_wall(), &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stepped), true)).is_err());
    }

    /// The same wall up to a lying cylinder lower than its edge (radius 15 about z = 20): over
    /// z 0..5 and 35..40 the extension passes the cylinder by, and so does the cylinder's surface,
    /// so nothing stops it there. It is refused, never carried round behind the cylinder. So is a
    /// cylinder that leaves 1.5 at each end of an edge 100 high.
    #[test]
    fn an_arc_wall_up_to_a_cylinder_lower_than_its_edge_is_refused() {
        let at = [Vec3::new(100.0, 0.0, 20.0)];
        let low = crate::cylinder(Vec3::new(-300.0, 30.0, 20.0), Vec3::new(1.0, 0.0, 0.0), 15.0, 600.0).unwrap();
        assert!(extend_surface(&arc_wall(), &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&low), true)).is_err());

        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 200.0, start: -1.0, sweep: 1.0 }];
        let high = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 100.0).unwrap();
        let at = [Vec3::new(200.0, 0.0, 50.0)];
        let nearly = crate::cylinder(Vec3::new(-300.0, 92.5, 50.0), Vec3::new(1.0, 0.0, 0.0), 48.5, 600.0).unwrap();
        assert!(extend_surface(&high, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&nearly), true)).is_err());
    }

    fn arc_wall() -> Body {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 100.0, start: -1.0, sweep: 1.0 }];
        crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 40.0).unwrap()
    }

    /// A face met first whose surface, extended, cuts the surface itself is left out while
    /// another stops the extension (#31077): a wall sheet of two faces, x = 30 over y 5…11 and a
    /// side slanting from (30, 5) to (34, 4), whose plane runs back into the square (y = 7.5 at
    /// x = 20). The face x = 30 alone stops the sheet: 20 × 30 = 600. It doesn't run through the
    /// slanting side, which lies past that end, so it stands (#41766); and it is said that the end
    /// goes past the wall: y 0…5 and 11…20 of it are off, (30, 20) the farthest, 9 from the wall.
    #[test]
    fn a_face_whose_surface_cuts_the_sheet_is_left_out() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let chain =
            vec![Seg2::Line { a: Vec2::new(34.0, 4.0), b: Vec2::new(30.0, 5.0) }, Seg2::Line { a: Vec2::new(30.0, 5.0), b: Vec2::new(30.0, 11.0) }];
        let bent = crate::extrude_sheet(&Plane::XY, &[chain], -2.0, 2.0).unwrap();
        assert_eq!(bent.face_count(), 2);
        let out = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&bent), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-9);
        let (a, past) = up_to_whole(&s, at[0], &bent);
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!((p.x - 30.0).abs() < 1e-6 && (p.y < 5.0 || p.y > 11.0) && (far - 9.0).abs() < 1e-6 && edges == 1, "{p:?} {far} {edges}");
        // Its faces don't grow: there are two of them.
        let e = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&bent), true)).unwrap_err();
        assert!(e.to_string().contains("more than one face"), "{e}");
    }

    /// SolidCraft #41766: an extension up to a body never silently runs through a face it meets
    /// first to a wall behind it:
    /// 1. A slanting wedge in front of a narrow wall (natural and law 0°): refused because the
    ///    wedge's extended plane cuts the sheet, instead of running through the wedge to x = 40
    ///    (800 mm²). With a wide wall, both still stop on the wedge and wall (725 mm²).
    /// 2. A wall at x = 40 turning back into a fin at x = 30 over y = 15..20: natural stops on
    ///    the fin (600 mm²) and law 0° refuses running past the fin, instead of running through
    ///    the fin slit to x = 40 (800 mm²).
    /// 3. An open 310° cylinder extended at law 0° to a solid with a block near the sheet's other
    ///    end and a narrow wall behind it: refused instead of running through the block (1482.10 mm²).
    #[test]
    fn up_to_body_never_runs_through_a_face_met_first() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let natural_to = |b: &Body| extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(b), true));
        let law_to = |b: &Body| extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(b)));

        // Case 1: wedge in front of narrow vs wide wall.
        let wedge_region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(30.0, 5.0), Vec2::new(41.0, 5.0), Vec2::new(41.0, 11.0), Vec2::new(25.0, 11.0)]),
            holes: vec![],
        };
        let wedge = crate::extrude(&Plane::XY, &[wedge_region], -2.0, 2.0).unwrap().into_iter().next().unwrap();
        let narrow_wall = crate::box_solid(Vec3::new(40.0, 2.0, -2.0), Vec3::new(45.0, 18.0, 2.0)).unwrap();
        let narrow = crate::boolean(&wedge, &narrow_wall, crate::BoolOp::Union).unwrap().unwrap();
        for e in [natural_to(&narrow).unwrap_err(), law_to(&narrow).unwrap_err()] {
            assert!(e.to_string().contains("cuts the surface itself"), "{e}");
        }
        let wide_wall = crate::box_solid(Vec3::new(40.0, -2.0, -2.0), Vec3::new(45.0, 22.0, 2.0)).unwrap();
        let wide = crate::boolean(&wedge, &wide_wall, crate::BoolOp::Union).unwrap().unwrap();
        for out in [natural_to(&wide).unwrap(), law_to(&wide).unwrap()] {
            assert!(rel(area(&out), 725.0) < 1e-6, "expected 725 mm², got {}", area(&out));
        }

        // Case 2: wall at x = 40 turning back into a fin at x = 30 over y = 15..20.
        let fin_chain = vec![
            Seg2::Line { a: Vec2::new(30.0, 15.0), b: Vec2::new(30.0, 22.0) },
            Seg2::Line { a: Vec2::new(30.0, 22.0), b: Vec2::new(40.0, 22.0) },
            Seg2::Line { a: Vec2::new(40.0, 22.0), b: Vec2::new(40.0, -2.0) },
        ];
        let fin = crate::extrude_sheet(&Plane::XY, &[fin_chain], -2.0, 2.0).unwrap();
        match natural_to(&fin) {
            Ok(out) => {
                assert!(rel(area(&out), 600.0) < 1e-6, "natural fin: expected 600 mm², got {}", area(&out));
                assert!((measure(&out).unwrap().bbox.max.x - 30.0).abs() < 1e-6);
            }
            Err(e) => assert!(e.to_string().contains("runs on past"), "natural fin: {e}"),
        }
        let e = law_to(&fin).unwrap_err();
        assert!(e.to_string().contains("runs on past"), "law fin: {e}");

        // Case 3: open 310° cylinder extended at law 0° past a block near its other end to a narrow wall.
        let start_angle = 140.0_f64.to_radians();
        let sweep = 310.0_f64.to_radians();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: start_angle, sweep }];
        let cyl = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        let b1 = crate::box_solid(Vec3::new(-9.0, 8.0, 2.0), Vec3::new(-7.0, 12.0, 15.0)).unwrap();
        let b2 = crate::box_solid(Vec3::new(-26.0, 11.0, 2.0), Vec3::new(-9.0, 12.0, 15.0)).unwrap();
        let b3 = crate::box_solid(Vec3::new(-26.0, 8.0, 2.0), Vec3::new(-20.0, 12.0, 15.0)).unwrap();
        let b12 = crate::boolean(&b1, &b2, crate::BoolOp::Union).unwrap().unwrap();
        let target = crate::boolean(&b12, &b3, crate::BoolOp::Union).unwrap().unwrap();
        let e = extend_surface(&cyl, &[Vec3::new(0.0, 10.0, 10.0)], &law(0.0, ExtendLimit::UpToBody(&target))).unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("runs through the body") || msg.contains("cuts the surface itself"), "cylinder law: {msg}");
    }

    /// Growing the target (#31077): a wall sheet at x = 30 over y 5…11, z −2…2 (24), in front of
    /// the square's edge x = 20. The sheet stops on its plane, 600; the wall grows past its edges
    /// y = 5 (by 5) and y = 11 (by 9) so the sheet's far edge, x = 30 from y = 0 to 20, lies on
    /// it: 20 × 4 = 80, still one face, the face it was. A wall across the whole edge is met as it
    /// is and stays; the box of #31077, a solid, is refused; so is a limit other than a body.
    #[test]
    fn growing_the_target_to_meet_the_extension() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let wall = |y0: f64, y1: f64| {
            let line = vec![Seg2::Line { a: Vec2::new(30.0, y0), b: Vec2::new(30.0, y1) }];
            crate::extrude_sheet(&Plane::XY, &[line], -2.0, 2.0).unwrap()
        };
        let small = wall(5.0, 11.0);
        assert!(rel(area(&small), 24.0) < 1e-9);
        let opts = with(ExtendMode::Natural, ExtendLimit::UpToBody(&small), true);
        let (out, grown) = extend_surface_growing_target(&s, &at, &opts).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let grown = grown.unwrap();
        assert!(rel(area(&grown), 80.0) < 1e-9, "{}", area(&grown));
        let bb = measure(&grown).unwrap().bbox;
        assert!(bb.min.y.abs() < 1e-9 && (bb.max.y - 20.0).abs() < 1e-9 && (bb.max.z - 2.0).abs() < 1e-9, "{bb:?}");
        assert_eq!(grown.face_count(), 1);
        let h = grown.history().unwrap();
        assert!(h.faces.iter().all(|f| f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 })), "{h:?}");
        // Law at 0°: the same strip, the same wall.
        let (out, grown) = extend_surface_growing_target(&s, &at, &law(0.0, ExtendLimit::UpToBody(&small))).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9 && grown.is_some_and(|g| rel(area(&g), 80.0) < 1e-9), "{}", area(&out));
        let across = wall(-5.0, 25.0);
        let (out, grown) = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&across), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9 && grown.is_none(), "{}", area(&out));
        // A sheet in the plane x = 30 over the polygon `yz` (y, z).
        let upright = |yz: &[(f64, f64)]| {
            let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
            let r = Region2 { outer: Loop2::polygon(&yz.iter().map(|&(y, z)| Vec2::new(y, z)).collect::<Vec<_>>()), holes: vec![] };
            patch_region(&plane, &r).unwrap()
        };
        // A triangle (5, −2), (11, 0), (5, 2) whose apex is nearer the far end's corner (20, 0)
        // than its base: it grows until the whole far edge x = 30, y 0…20, z = 0 lies on it.
        let tri = upright(&[(5.0, -2.0), (11.0, 0.0), (5.0, 2.0)]);
        let (out, grown) = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&tri), true)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let grown = grown.unwrap();
        assert_eq!(grown.face_count(), 1);
        for y in (0..=20).map(f64::from) {
            assert!(grown.face_at(Vec3::new(30.0, y, 0.0), 1e-7).is_some(), "y = {y}: {:?}", measure(&grown).unwrap().bbox);
        }
        // A wall across the whole edge (y −5…25, z −2…2) but for a notch y 13…14 up to z = 1,
        // between the points along the far edge (y = 2.5 k): stopped on its plane, extended, the
        // far end crosses the notch, which growing can't close.
        let notched = upright(&[(-5.0, -2.0), (13.0, -2.0), (13.0, 1.0), (14.0, 1.0), (14.0, -2.0), (25.0, -2.0), (25.0, 2.0), (-5.0, 2.0)]);
        let to_notched = with(ExtendMode::Natural, ExtendLimit::UpToBody(&notched), true);
        assert!(rel(area(&extend_surface(&s, &at, &to_notched).unwrap()), 600.0) < 1e-9);
        let e = extend_surface_growing_target(&s, &at, &to_notched).unwrap_err();
        assert!(e.to_string().contains("gap or notch"), "{e}");
        let stop = crate::box_solid(Vec3::new(30.0, 5.0, -2.0), Vec3::new(34.0, 11.0, 2.0)).unwrap();
        let e = extend_surface_growing_target(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&stop), true)).unwrap_err();
        assert!(e.to_string().contains("solid body"), "{e}");
        assert!(extend_surface_growing_target(&s, &at, &natural(5.0)).is_err());
    }

    /// The sheet over the open chain `xz` of points (x, z), y from `y0` to `y1`.
    fn over_y(xz: &[(f64, f64)], y0: f64, y1: f64) -> Body {
        let chain = xz.windows(2).map(|p| Seg2::Line { a: Vec2::new(p[0].0, p[0].1), b: Vec2::new(p[1].0, p[1].1) }).collect();
        // (its normal is x cross z, against y)
        crate::extrude_sheet(&Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, &[chain], -y1, -y0).unwrap()
    }

    /// The upright sheet on the plane through `at` along x (`Vec3::X`) or y, `len` long, over z.
    fn upright_from(at: Vec3, along: Vec3, len: f64, [z0, z1]: [f64; 2]) -> Body {
        let r = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, z0), Vec2::new(len, z0), Vec2::new(len, z1), Vec2::new(0.0, z1)]), holes: vec![] };
        patch_region(&Plane { origin: at, x: along, y: Vec3::Z }, &r).unwrap()
    }

    /// The natural extension of `s` at `at` up to the whole of `target`: its area, and where it
    /// ends past the target (the point named, the farthest, the edges), all of that end measured.
    fn up_to_whole(s: &Body, at: Vec3, target: &Body) -> (f64, Option<(Vec3, f64, usize)>) {
        let (out, notes) = extend_surface_noted(s, &[at], &with(ExtendMode::Natural, ExtendLimit::UpToBody(target), true)).unwrap();
        assert_eq!(out.face_count(), 1);
        let h = out.history().unwrap();
        assert!(h.faces.iter().all(|f| f.origins.contains(&FaceOrigin::Face { operand: 0, face: 0 })), "{h:?}");
        let past = match notes.as_slice() {
            [] => None,
            [ExtendNote::EndsPastBody { at, farthest, edges, unchecked: None }] => Some((*at, *farthest, *edges)),
            other => panic!("{other:?}"),
        };
        (area(&out), past)
    }

    /// Up to a flat sheet, x 0…40, y 0…30, z = 0, from an upright one whose lower side (z = 4 of
    /// 4…20) stands past the sheet's border: it goes down to the sheet's plane, as up to its face,
    /// and the end that hangs free there is named by its middle and its distance from the sheet.
    /// Across x = X, y 10…25, the sheet is 15 · 20 = 300: wholly past by 5, by 0.01 and by 360; on
    /// the border (X = 40) and inside it nothing is free. Along y = 10, x 20…50, 30 · 20 = 600, a
    /// third of it past the border: of its ends and the points every 30/8 between, 42.5, 46.25
    /// and 50 are off the sheet, 46.25 the middle one, 50 the farthest, 10. In a hole of the sheet,
    /// x 10…20, y 10…20: across x = 15, y 12…18, 6 · 20 = 120, its middle 5 from the hole's sides.
    #[test]
    fn a_side_past_a_flat_sheets_border_goes_to_its_plane() {
        let rect = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let base = patch_region(&Plane::XY, &Region2 { outer: rect(0.0, 0.0, 40.0, 30.0), holes: vec![] }).unwrap();
        let near = |got: Option<(Vec3, f64, usize)>, at: Vec3, far: f64| {
            let (p, farthest, edges) = got.unwrap();
            assert!(p.dist(at) < 1e-6 && (farthest - far).abs() < 1e-6 && edges == 1, "{p:?} {farthest} {edges}: {at:?} {far}");
        };
        for x in [45.0, 40.01, 400.0, 40.0, 30.0] {
            let s = upright_from(Vec3::new(x, 10.0, 0.0), Vec3::Y, 15.0, [4.0, 20.0]);
            let (a, past) = up_to_whole(&s, Vec3::new(x, 17.5, 4.0), &base);
            assert!(rel(a, 300.0) < 1e-9, "x = {x}: {a}");
            if x > 40.0 {
                near(past, Vec3::new(x, 17.5, 0.0), x - 40.0);
            } else {
                assert!(past.is_none(), "x = {x}: {past:?}");
            }
        }
        let s = upright_from(Vec3::new(20.0, 10.0, 0.0), Vec3::X, 30.0, [4.0, 20.0]);
        let (a, past) = up_to_whole(&s, Vec3::new(35.0, 10.0, 4.0), &base);
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        near(past, Vec3::new(46.25, 10.0, 0.0), 10.0);
        let hole = rect(10.0, 10.0, 20.0, 20.0);
        let holed = patch_region(&Plane::XY, &Region2 { outer: rect(0.0, 0.0, 40.0, 30.0), holes: vec![hole] }).unwrap();
        assert!(rel(area(&holed), 1100.0) < 1e-9);
        let s = upright_from(Vec3::new(15.0, 12.0, 0.0), Vec3::Y, 6.0, [4.0, 20.0]);
        let (a, past) = up_to_whole(&s, Vec3::new(15.0, 15.0, 4.0), &holed);
        assert!(rel(a, 120.0) < 1e-9, "{a}");
        near(past, Vec3::new(15.0, 15.0, 0.0), 5.0);
        // An upright sheet under the flat one, its lower side down: it points away, and nothing stops it.
        let below = upright_from(Vec3::new(45.0, 10.0, -30.0), Vec3::Y, 15.0, [4.0, 20.0]);
        let e = extend_surface(&below, &[Vec3::new(45.0, 17.5, -26.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&base), true)).unwrap_err();
        assert!(e.to_string().contains("never meets the body"), "{e}");
    }

    /// Where the extension has to meet the body, one that only passes beside it is a miss before
    /// anything is looked for there. The flat sheet x 0…40, y 0…30 has 65 square holes, so 264 free
    /// edges, more than [`MAX_BORDER_EDGES`]: Surface Extend refuses to look beside it with that
    /// reason, for the sheet across x = 45, natural and as a strip at 0°; for a mutual trim it is the
    /// plain miss, which lets Trim try another side. Stopped work is no miss.
    #[test]
    fn an_extension_that_has_to_meet_a_body_is_not_looked_for_beside_it() {
        let rect = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let holes = (0..13).flat_map(|i| (0..5).map(move |j| (1.0 + 3.0 * f64::from(i), 1.0 + 6.0 * f64::from(j))));
        let holes = holes.map(|(x, y)| rect(x, y, x + 1.0, y + 1.0)).collect();
        let base = patch_region(&Plane::XY, &Region2 { outer: rect(0.0, 0.0, 40.0, 30.0), holes }).unwrap();
        assert_eq!(boundary_edges(&base).len(), 264);
        let s = upright_from(Vec3::new(45.0, 10.0, 0.0), Vec3::Y, 15.0, [4.0, 20.0]);
        let at = [Vec3::new(45.0, 17.5, 4.0)];
        for opts in [with(ExtendMode::Natural, ExtendLimit::UpToBody(&base), true), law(0.0, ExtendLimit::UpToBody(&base))] {
            let e = extend_surface(&s, &at, &opts).unwrap_err();
            assert!(e.to_string().contains("not supported yet: an extension that passes beside"), "{e}");
            let e = extend_onto_body(&s, &at, &opts).unwrap_err();
            assert!(never_meets(&e) && !halts(&e), "{e}");
            let stop = solidcraft_smlib::stop::Stop::new();
            stop.stop();
            assert!(stop.within(|| halts(&extend_onto_body(&s, &at, &opts).unwrap_err())));
        }
    }

    /// A wall exactly as wide as the left leg of a U whose lower border stands 1 above the sheet: both
    /// legs' extensions pass under it, and its surface, extended, stops them. It ends on the rim of the
    /// left one and is continued to the right one only because that has to be parted too: 10 × 15 and
    /// 10 × 22.5 more, 1375, as up to the same wall through the sheet
    /// ([`extend_of_two_legs_up_to_a_spline_wall_over_one_or_between_them_reaches_both`]). Extended
    /// alone past a longer right leg, the left one stops there and the right one stays whole, 1450, natural
    /// and as a strip at 0°. The ends are 1 below the wall or, on the right, farther from it.
    #[test]
    fn legs_past_the_border_of_a_spline_wall_as_wide_as_one_of_them_end_on_its_surface() {
        let third = 10.0 / 3.0;
        let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 45.0), p1: Vec2::new(third, 46.0), p2: Vec2::new(2.0 * third, 44.0), p3: Vec2::new(10.0, 45.0) };
        let through = crate::extrude_sheet(&Plane::XY, &[vec![cubic]], -5.0, 5.0).unwrap();
        let at = Plane::from_normal(Vec3::new(0.0, 0.0, 1.0), Vec3::Z).unwrap();
        let wall = crate::surface_trim::trim_keep(&through, &SplitTool::Plane(at), TrimKeep::Side(Vec3::new(5.0, 45.0, 3.0))).unwrap();
        let picks = [Vec3::new(5.0, 30.0, 0.0), Vec3::new(35.0, 30.0, 0.0)];
        for (right, at, want, ends) in [(30.0, &picks[..], 1375.0, 2), (60.0, &picks[..1], 1450.0, 1)] {
            // (a strip's surface is fitted to a tolerance)
            let ways = [(with(ExtendMode::Natural, ExtendLimit::UpToBody(&wall), true), 1e-6), (law(0.0, ExtendLimit::UpToBody(&wall)), 1e-5)];
            // One strip takes one chain of edges, so only the leg alone is extended both ways.
            for (opts, close) in ways.into_iter().take(if at.len() == 1 { 2 } else { 1 }) {
                let (out, notes) = extend_surface_noted(&u_sheet(right), at, &opts).unwrap();
                assert!(rel(area(&out), want) < close, "{right}: {}", area(&out));
                let [ExtendNote::EndsPastBody { edges, unchecked: None, .. }] = notes.as_slice() else { panic!("{right}: {notes:?}") };
                assert_eq!(*edges, ends, "{right}");
            }
        }
    }

    /// Beside a sheet of several faces each part goes to the face nearest it, continued. The sheet
    /// over (x, z) = (0, 0), (20, 0), (40, 10), y 0…30, from an upright sheet with z 20…30:
    /// - past the raised end, across x = 45, y 10…25: the plane of the raised face is at
    ///   10 + 5/2 = 12.5 there, 15 · 17.5 = 262.5, and (45, 12.5) lies √(5² + 2.5²) from its end;
    /// - past the side, along y = 40 over all of x: 40 · 30 less the triangle 20 · 10 / 2 under the
    ///   raised face, 1100, on two edges, each 10 from the sheet.
    ///
    /// Two faces in one plane are one: across x = 45 over the joint at y = 30, y 20…40, 20 · 30;
    /// and right along their joint, y = 30, x 20…50, 30 · 30. Where the second face falls away
    /// ((40, −10)) its plane continued would stop the first part above the first face: refused.
    #[test]
    fn a_side_past_a_sheet_of_several_faces_goes_to_the_nearest_ones() {
        let bent = over_y(&[(0.0, 0.0), (20.0, 0.0), (40.0, 10.0)], 0.0, 30.0);
        assert_eq!(bent.face_count(), 2);
        let end = upright_from(Vec3::new(45.0, 10.0, 0.0), Vec3::Y, 15.0, [20.0, 30.0]);
        let (a, past) = up_to_whole(&end, Vec3::new(45.0, 17.5, 20.0), &bent);
        assert!(rel(a, 262.5) < 1e-9, "{a}");
        let (at, far, edges) = past.unwrap();
        assert!(at.dist(Vec3::new(45.0, 17.5, 12.5)) < 1e-6 && (far - 5.5901699437494745).abs() < 1e-6 && edges == 1, "{at:?} {far} {edges}");
        let side = upright_from(Vec3::new(0.0, 40.0, 0.0), Vec3::X, 40.0, [20.0, 30.0]);
        let (a, past) = up_to_whole(&side, Vec3::new(20.0, 40.0, 20.0), &bent);
        assert!(rel(a, 1100.0) < 1e-9, "{a}");
        let (_, far, edges) = past.unwrap();
        assert!((far - 10.0).abs() < 1e-6 && edges == 2, "{far} {edges}");

        let two = crate::stitch(
            &[&floor(&[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]]), &floor(&[[0.0, 30.0], [40.0, 30.0], [40.0, 60.0], [0.0, 60.0]])],
            0.0,
        )
        .unwrap();
        assert_eq!(two.face_count(), 2);
        let across = upright_from(Vec3::new(45.0, 20.0, 0.0), Vec3::Y, 20.0, [20.0, 30.0]);
        let (a, past) = up_to_whole(&across, Vec3::new(45.0, 30.0, 20.0), &two);
        assert!(rel(a, 600.0) < 1e-9 && past.is_some_and(|(_, far, _)| (far - 5.0).abs() < 1e-6), "{a} {past:?}");
        let joint = upright_from(Vec3::new(20.0, 30.0, 0.0), Vec3::X, 30.0, [20.0, 30.0]);
        let (a, past) = up_to_whole(&joint, Vec3::new(35.0, 30.0, 20.0), &two);
        assert!(rel(a, 900.0) < 1e-9 && past.is_some_and(|(_, far, _)| (far - 10.0).abs() < 1e-6), "{a} {past:?}");

        let ridge = over_y(&[(0.0, 0.0), (20.0, 0.0), (40.0, -10.0)], 0.0, 30.0);
        let e = extend_surface(&side, &[Vec3::new(20.0, 40.0, 20.0)], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&ridge), true)).unwrap_err();
        assert!(e.to_string().contains("on the face nearest there"), "{e}");
    }

    /// Past a corner of a sheet of two faces every place is as near one face as the other, and the
    /// extension ends on the first of their planes it meets, whichever face the sheet names first:
    /// - faces from (30, 25) at 60° and at 110°, up to them the sheet x 0…10, y 0…20: the plane at
    ///   60° is at x = 30 − (25 − y) / √3, 20 · (30 − 15 / √3) = 426.795 in all, its end up to
    ///   25 / sin 60° = 50 / √3 from the corner; the plane at 110° is farther, 709.192;
    /// - faces x = 30, y 25…35, and y = 25, x 30…40, up to them the 20 × 20 square: 20 · 30 = 600,
    ///   25 from the corner (the second plane runs along the extension and never meets it).
    ///
    /// The first the same turned about a slanted axis and moved away, where rounding decides which of
    /// the two is nearer.
    #[test]
    fn a_side_past_a_sheets_corner_does_not_depend_on_the_order_of_its_faces() {
        let short = floor(&[[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]]);
        let faces = |a: Vec3, b: Vec3| [a, b].map(|along| upright_from(Vec3::new(30.0, 25.0, 0.0), along, 10.0, [-2.0, 2.0]));
        let turned =
            |b: &Body| crate::transform(b, Vec3::new(400.0, -300.0, 250.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 2.0) * (1.0 / 3.0), 0.7).unwrap();
        // A sheet on the extended side's middle, turned along with the rest to find the pick.
        let marker = upright_from(Vec3::new(10.0, 10.0, 0.0), Vec3::X, 1.0, [0.0, 1.0]);
        let turned_short = turned(&short);
        let pick = turned(&marker)
            .record()
            .vertices
            .iter()
            .map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]))
            .find(|p| turned_short.face_at(*p, 1e-6).is_some())
            .unwrap();
        let x = 21.33974596215561; // 30 − 15 / √3
        // 60° and 110° from x toward y
        let [a, b] = faces(Vec3::new(0.5, 0.8660254037844386, 0.0), Vec3::new(-0.3420201433256687, 0.9396926207859084, 0.0));
        for pair in [[&a, &b], [&b, &a]] {
            let v = crate::stitch(&pair, 0.0).unwrap();
            assert_eq!(v.face_count(), 2);
            let (got, past) = up_to_whole(&short, Vec3::new(10.0, 10.0, 0.0), &v);
            assert!(rel(got, 20.0 * x) < 1e-9, "{got}");
            let (at, far, edges) = past.unwrap();
            assert!(at.dist(Vec3::new(x, 10.0, 0.0)) < 1e-6 && (far - 28.86751345948129).abs() < 1e-6 && edges == 1, "{at:?} {far} {edges}");
            let (got, _) = up_to_whole(&turned_short, pick, &turned(&v));
            assert!(rel(got, 20.0 * x) < 1e-9, "turned: {got}");
        }
        let [a, b] = faces(Vec3::Y, Vec3::X);
        for pair in [[&a, &b], [&b, &a]] {
            let l = crate::stitch(&pair, 0.0).unwrap();
            assert_eq!(l.face_count(), 2);
            let (got, past) = up_to_whole(&square20(), Vec3::new(20.0, 10.0, 0.0), &l);
            assert!(rel(got, 600.0) < 1e-9, "{got}");
            let (at, far, edges) = past.unwrap();
            assert!(at.dist(Vec3::new(30.0, 10.0, 0.0)) < 1e-6 && (far - 25.0).abs() < 1e-6 && edges == 1, "{at:?} {far} {edges}");
        }
    }

    /// Beside a sheet whose faces rise, y 0…30, an upright one along y = 40 over x 0…40 goes down
    /// from z = 30 to it:
    /// - two faces at a right angle, (0, 20), (20, 0), (40, 20): 40 · 30 less the triangles under them,
    ///   20 · 20 / 2 each, 800, though past the joint each plane is as near one face as the other;
    /// - a face 1 wide between two others, narrower than the points an edge is asked at lie apart,
    ///   (0, 0), (20, 0), (21, 0.25), (40, 9.75): 1200 less 1 · 0.25 / 2 and 19 · 10 / 2, 1104.875,
    ///   on three edges;
    /// - (0, 0), (20, 0), (40, 10) with its bend rounded by 5: 1099.894 on the bend. The bend's
    ///   cylinder meets the extension at its top, off the sheet, so it can't be stopped on the bend:
    ///   refused, not built to the sharp corner at (20, 0), 0.137 off the bend (1100).
    #[test]
    fn a_side_past_a_sheet_ends_on_its_narrow_faces_too_or_is_refused() {
        let side = upright_from(Vec3::new(0.0, 40.0, 0.0), Vec3::X, 40.0, [25.0, 30.0]);
        let at = Vec3::new(20.0, 40.0, 25.0);
        for (chain, want, count) in
            [(vec![(0.0, 20.0), (20.0, 0.0), (40.0, 20.0)], 800.0, 2), (vec![(0.0, 0.0), (20.0, 0.0), (21.0, 0.25), (40.0, 9.75)], 1104.875, 3)]
        {
            let (a, past) = up_to_whole(&side, at, &over_y(&chain, 0.0, 30.0));
            assert!(rel(a, want) < 1e-9, "{want}: {a}");
            assert!(past.is_some_and(|(_, far, edges)| (far - 10.0).abs() < 1e-6 && edges == count), "{want}: {past:?}");
        }
        // The bend turns by atan(1/2), so it starts 5 · tan(atan(1/2) / 2) = 5 · (√5 − 2) short of the corner.
        let five = 2.23606797749979; // √5
        let x = 20.0 - 5.0 * (five - 2.0);
        let chain = vec![
            Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(x, 0.0) },
            Seg2::Arc { center: Vec2::new(x, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: 0.5f64.det_atan() },
            Seg2::Line { a: Vec2::new(x + five, 5.0 - 2.0 * five), b: Vec2::new(40.0, 10.0) },
        ];
        let bend = crate::extrude_sheet(&Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, &[chain], -30.0, 0.0).unwrap();
        assert_eq!(bend.face_count(), 3);
        let e = extend_surface(&side, &[at], &with(ExtendMode::Natural, ExtendLimit::UpToBody(&bend), true)).unwrap_err();
        assert!(matches!(&e, KernelError::Invalid(m) if m.contains("extended")), "{e}");
    }

    /// What an extension that meets the body in part says of the rest of its end, the 20 × 20 square
    /// up to an upright sheet:
    /// - at x = 30, y −5…25, z −5…5, with a slot y 13…14, z −3…3, narrower than the points an edge is
    ///   asked at lie apart: 600, open across the slot, 0.5 from its sides at the middle;
    /// - the same wall only to y = 19.9: the corner (30, 20) is off it as well, by 0.1, and is the one
    ///   named, while the farthest is still the slot's 0.5;
    /// - on the plane from the square's own corner (20, 0) along (1, 2), there only from 8 to 14 of the
    ///   √500 to (30, 20): 400 + 10 · 20 / 2 = 500. Of its points every eighth, those at 1, 2, 6 and 7
    ///   eighths and the end are off the sheet: 6 is the middle one, (27.5, 15), the end the
    ///   farthest, √500 − 14.
    #[test]
    fn an_end_that_leaves_the_body_between_two_points_or_starts_on_the_sheet_is_said() {
        let (s, at) = (square20(), Vec3::new(20.0, 10.0, 0.0));
        let rect = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let wall = |to: f64, holes| {
            let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
            patch_region(&plane, &Region2 { outer: rect(-5.0, -5.0, to, 5.0), holes }).unwrap()
        };
        let slot = || vec![rect(13.0, -3.0, 14.0, 3.0)];
        let (a, past) = up_to_whole(&s, at, &wall(25.0, slot()));
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!(p.dist(Vec3::new(30.0, 13.5, 0.0)) < 1e-6 && (far - 0.5).abs() < 1e-6 && edges == 1, "{p:?} {far} {edges}");
        assert!(up_to_whole(&s, at, &wall(25.0, vec![])).1.is_none());
        let (a, past) = up_to_whole(&s, at, &wall(19.9, slot()));
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!(p.dist(Vec3::new(30.0, 20.0, 0.0)) < 1e-6 && (far - 0.5).abs() < 1e-6 && edges == 1, "{p:?} {far} {edges}");

        // With 70 square holes beside the slot, none of which the end comes near, it says the same,
        // however many free edges they make.
        let holes: Vec<Loop2> = (0..14)
            .flat_map(|i| (0..5).map(move |j| (-4.0 + 2.0 * f64::from(i), 10.0 + 2.0 * f64::from(j))))
            .map(|(y, z)| rect(y, z, y + 1.0, z + 1.0))
            .chain(slot())
            .collect();
        let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let many = patch_region(&plane, &Region2 { outer: rect(-5.0, -5.0, 25.0, 20.0), holes }).unwrap();
        assert_eq!(boundary_edges(&many).len(), 4 * 72);
        let (a, past) = up_to_whole(&s, at, &many);
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!(p.dist(Vec3::new(30.0, 13.5, 0.0)) < 1e-6 && (far - 0.5).abs() < 1e-6 && edges == 1, "{p:?} {far} {edges}");

        let along = Vec3::new(0.4472135954999579, 0.8944271909999159, 0.0); // (1, 2) / √5
        let part = upright_from(Vec3::new(20.0, 0.0, 0.0) + along * 8.0, along, 6.0, [-2.0, 2.0]);
        let (a, past) = up_to_whole(&s, at, &part);
        assert!(rel(a, 500.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!(p.dist(Vec3::new(27.5, 15.0, 0.0)) < 1e-6 && (far - 8.360679774997898).abs() < 1e-6 && edges == 1, "{p:?} {far} {edges}");
    }

    /// The distance said is the farthest of the places measured, not of the whole open end. The
    /// square up to an upright sheet at x = 30, y −5…25, z −5…5, with a triangular hole, corners
    /// (y, z) = (13, −1), (15, −1) and (13, 1): the end (z = 0) is open from y = 13 to the hole's
    /// slanting side y + z = 14 at y = 14. The place measured there, the middle 13.5, is 0.5 / √2 =
    /// 0.353553 from the slanting side. The end's farthest is where it is as far from y = 13 as from
    /// that side, y − 13 = (14 − y) / √2: y − 13 = 1 / (1 + √2) = 0.414214, more than what was
    /// measured, so that is said as the least it can be ([`ExtendNote::EndsPastBody`]).
    #[test]
    fn the_distance_of_an_open_end_is_the_farthest_measured() {
        let hole = Loop2::polygon(&[Vec2::new(13.0, -1.0), Vec2::new(15.0, -1.0), Vec2::new(13.0, 1.0)]);
        let outer = Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(25.0, -5.0), Vec2::new(25.0, 5.0), Vec2::new(-5.0, 5.0)]);
        let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let wall = patch_region(&plane, &Region2 { outer, holes: vec![hole] }).unwrap();
        let (a, past) = up_to_whole(&square20(), Vec3::new(20.0, 10.0, 0.0), &wall);
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!(p.dist(Vec3::new(30.0, 13.5, 0.0)) < 1e-6 && edges == 1, "{p:?} {edges}");
        assert!((far - 0.353553).abs() < 1e-6, "{far}");
        // The end's farthest place, by the kernel's own distance to the sheet, lies farther.
        let to_wall = wall.closest_to_points(&[0], &[[30.0, 13.414214, 0.0]]).unwrap();
        assert!((to_wall[0].as_ref().unwrap().distance - 0.414214).abs() < 1e-6);
    }

    /// One free edge that crosses the end twice opens it between: the square up to an upright sheet at
    /// x = 30, y −150…100, z −30…30, whose hole is a single closed cubic in (y, z) from (0, 72/35)
    /// back to it. Its z = −100t³ + (930/7)t² − (230/7)t + 72/35 is 0 at t = 1/10, 1/5 and 36/35, so
    /// the hole reaches the end (z = 0) at y = 13 and 14 only. The hole's ends and its middle
    /// (y = −125/6) are nearest the end's own corner y = 0, and the evenly spaced points lie at
    /// 12.5 and 15. The point between the two, (30, 13.5), is √((y(t) − 13.5)² + z(t)²) from the
    /// hole's edge, least at t = 0.108255: 0.070376. The area is 600 as without the hole.
    #[test]
    fn an_end_that_one_free_edge_crosses_twice_is_open_between() {
        let closed = Vec2::new(0.0, 72.0 / 35.0);
        let hole = Loop2 {
            segs: vec![Seg2::Cubic {
                p0: closed,
                p1: Vec2::new(3625.0 / 54.0, -934.0 / 105.0),
                p2: Vec2::new(-6625.0 / 54.0, 2566.0 / 105.0),
                p3: closed,
            }],
        };
        let outer = Loop2::polygon(&[Vec2::new(-150.0, -30.0), Vec2::new(100.0, -30.0), Vec2::new(100.0, 30.0), Vec2::new(-150.0, 30.0)]);
        let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let wall = patch_region(&plane, &Region2 { outer, holes: vec![hole] }).unwrap();
        assert_eq!(boundary_edges(&wall).len(), 5);
        let (a, past) = up_to_whole(&square20(), Vec3::new(20.0, 10.0, 0.0), &wall);
        assert!(rel(a, 600.0) < 1e-9, "{a}");
        let (p, far, edges) = past.unwrap();
        assert!(p.dist(Vec3::new(30.0, 13.5, 0.0)) < 1e-3 && (far - 0.070376).abs() < 1e-3 && edges == 1, "{p:?} {far} {edges}");
    }

    /// The look at an extension's end only finds words: whatever it fails with (an internal error,
    /// a stop with no cancel), the extension stands, with what the look had seen past the body and why
    /// it saw no more or, where it saw nothing, the note that the end is unchecked. A cancel ends the work. Work with
    /// all its kernel checks spent keeps the extension it built, too.
    #[test]
    fn a_failed_look_at_the_end_keeps_the_extension() {
        let failures = || [KernelError::Internal("panic".into()), KernelError::Failed("no point".into()), KernelError::Stopped("stop".into())];
        for e in failures() {
            let got = said_of_the_end(|_| Err(e.clone()));
            assert!(matches!(&got, Ok(Some(ExtendNote::EndUnchecked { .. }))), "{got:?}");
            let seen = said_of_the_end(|past| {
                *past = Some(Past { at: Vec3::X, farthest: 2.0, edges: 1 });
                Err(e.clone())
            });
            let Ok(Some(ExtendNote::EndsPastBody { at, farthest, edges: 1, unchecked: Some(why) })) = &seen else { panic!("{seen:?}") };
            assert!(*at == Vec3::X && (farthest - 2.0).abs() < 1e-12 && !why.is_empty(), "{seen:?}");
            let stop = solidcraft_smlib::stop::Stop::new();
            let cancelled = stop.within(|| {
                said_of_the_end(|_| {
                    stop.stop();
                    assert!(stopped());
                    Err(e.clone())
                })
            });
            assert_eq!(cancelled, Err(e));
        }
        assert_eq!(said_of_the_end(|_| Ok(())), Ok(None));
        let whole = said_of_the_end(|past| {
            *past = Some(Past { at: Vec3::X, farthest: 2.0, edges: 1 });
            Ok(())
        });
        assert_eq!(whole, Ok(Some(ExtendNote::EndsPastBody { at: Vec3::X, farthest: 2.0, edges: 1, unchecked: None })));
        let look = |_: &mut Option<Past>| if stopped() { Err(KernelError::Stopped("stop".into())) } else { Ok(()) };
        let (spent, _) = solidcraft_smlib::stop::within_polls(1, || said_of_the_end(look));
        assert!(matches!(&spent, Ok(Some(ExtendNote::EndUnchecked { .. }))), "{spent:?}");
    }

    /// The look at the end has an allowance of its own, [`LOOK_CHECKS`], which its calls to
    /// solidcore-ops spend: one that would never finish is stopped there, with none over the work
    /// itself, and says the end is unchecked, or the rest of it where it had seen an open edge. The wall with 72 loops of 4 edges each (the square's
    /// end at x = 30 crosses the narrow slot) takes less than a tenth of it.
    #[test]
    fn the_look_at_the_end_has_an_allowance_of_its_own() {
        let until_stopped = || {
            let mut asked = 0;
            let token = solidcore_ops::cancel::current().unwrap();
            while !token.is_cancelled() {
                asked += 1;
                assert!(asked <= LOOK_CHECKS, "not stopped");
            }
            assert_eq!(asked, LOOK_CHECKS - 1);
            Err(KernelError::Stopped("stop".into()))
        };
        let got = said_of_the_end(|_| until_stopped());
        assert!(matches!(&got, Ok(Some(ExtendNote::EndUnchecked { .. }))), "{got:?}");
        let got = said_of_the_end(|past| {
            *past = Some(Past { at: Vec3::X, farthest: 2.0, edges: 1 });
            until_stopped()
        });
        assert!(matches!(&got, Ok(Some(ExtendNote::EndsPastBody { edges: 1, unchecked: Some(_), .. }))), "{got:?}");

        let rect = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let holes = (0..14).flat_map(|i| (0..5).map(move |j| (-4.0 + 2.0 * f64::from(i), 10.0 + 2.0 * f64::from(j))));
        let holes = holes.map(|(y, z)| rect(y, z, y + 1.0, z + 1.0)).chain([rect(13.0, -3.0, 14.0, 3.0)]).collect();
        let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let wall = patch_region(&plane, &Region2 { outer: rect(-5.0, -5.0, 25.0, 20.0), holes }).unwrap();
        let (s, at) = (square20(), [Vec3::new(20.0, 10.0, 0.0)]);
        let opts = with(ExtendMode::Natural, ExtendLimit::UpToBody(&wall), true);
        let (out, stopped) = extend_meeting(&s, &at, &opts, Beside::Stops, None, &mut Vec::new()).unwrap();
        let mut spent = 0;
        let said = said_of_the_end(|past| {
            ends_past(&s, &out, stopped.ends.first().unwrap(), &wall, past)?;
            spent = solidcraft_smlib::stop::token().and_then(|t| t.polls()).unwrap();
            Ok(())
        });
        assert!(matches!(&said, Ok(Some(ExtendNote::EndsPastBody { edges: 1, unchecked: None, .. }))), "{said:?}");
        assert!(spent > 0 && spent < LOOK_CHECKS / 10, "{spent}");
    }

    thread_local! {
        /// The failure of every measure of a border edge on this thread ([`super::places_between`]).
        static BORDER_UNMEASURED: std::cell::RefCell<Option<KernelError>> = const { std::cell::RefCell::new(None) };
    }

    /// The forced failure to measure a border edge, where a test set one.
    pub(super) fn unmeasured_border() -> Option<KernelError> {
        BORDER_UNMEASURED.with(|e| e.borrow().clone())
    }

    /// `run` with every measure of a border edge failing.
    fn with_border_unmeasured<R>(run: impl FnOnce() -> R) -> R {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                BORDER_UNMEASURED.with(|e| *e.borrow_mut() = None);
            }
        }
        BORDER_UNMEASURED.with(|e| *e.borrow_mut() = Some(KernelError::Failed("no nearest point of the border".into())));
        let _reset = Reset;
        run()
    }

    /// A border edge that can't be measured may hide a place where the end lies on another face, so
    /// beside a sheet, where those places decide which faces stop the extension and whether it ends
    /// on them, the failure is the answer, natural and as a strip at 0°. The two faces are those of
    /// [`a_side_past_a_sheet_of_several_faces_goes_to_the_nearest_ones`], and the area there, 262.5,
    /// is built when all is measured (the strip adds 15 · 7.5 to the sheet's 15 · 10, one more
    /// face). Up to a wall that stops the extension from in front, the places only find words: it is
    /// built, 600, and the open end said, with the reason why the rest of it was not measured.
    #[test]
    fn a_border_that_cannot_be_measured_decides_no_stop() {
        let bent = over_y(&[(0.0, 0.0), (20.0, 0.0), (40.0, 10.0)], 0.0, 30.0);
        let side = upright_from(Vec3::new(45.0, 10.0, 0.0), Vec3::Y, 15.0, [20.0, 30.0]);
        let at = [Vec3::new(45.0, 17.5, 20.0)];
        for opts in [with(ExtendMode::Natural, ExtendLimit::UpToBody(&bent), true), law(0.0, ExtendLimit::UpToBody(&bent))] {
            assert!(rel(area(&extend_surface(&side, &at, &opts).unwrap()), 262.5) < 1e-9);
            let e = with_border_unmeasured(|| extend_surface(&side, &at, &opts)).unwrap_err();
            assert!(e.to_string().contains("no nearest point of the border"), "{e}");
            // The check of the end alone, with the faces that stop it given.
            let (_, stopped) = extend_meeting(&side, &at, &opts, Beside::Stops, None, &mut Vec::new()).unwrap();
            let end = stopped.ends.into_iter().next().unwrap();
            let tol = on_tolerance(&end.on, &bent);
            assert_eq!(ends_on_the_nearest(&side, (&end.on, &FarPoints::default()), &end, &bent, tol), Ok(true));
            let e = with_border_unmeasured(|| ends_on_the_nearest(&side, (&end.on, &FarPoints::default()), &end, &bent, tol)).unwrap_err();
            assert!(e.to_string().contains("no nearest point of the border"), "{e}");
        }
        let wall = upright_from(Vec3::new(30.0, 5.0, 0.0), Vec3::Y, 6.0, [-2.0, 2.0]);
        let opts = with(ExtendMode::Natural, ExtendLimit::UpToBody(&wall), true);
        let (out, notes) = with_border_unmeasured(|| extend_surface_noted(&square20(), &[Vec3::new(20.0, 10.0, 0.0)], &opts)).unwrap();
        assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
        let [ExtendNote::EndsPastBody { farthest, edges: 1, unchecked: Some(why), .. }] = notes.as_slice() else { panic!("{notes:?}") };
        assert!((farthest - 9.0).abs() < 1e-6 && why.contains("no nearest point of the border"), "{farthest} {why}");
    }

    /// A side of the extension is no end of it, also where a cut leaves a piece of the side with
    /// neither end on the surface. The 20 × 20 square goes up to one solid: a round post of radius 2
    /// about (25, 0), right on the line of the square's side y = 0, and behind it a wall x 40…42,
    /// y 5…15, both standing on a plate whose top is 12 below. The post takes half its circle off:
    /// 40 · 20 − 2π. The end is that half circle, on the post, and x = 40, y 0…20, which runs past
    /// the wall by 5 at either side; of its points every 2.5, those at y = 0, 2.5, 17.5 and 20 are
    /// off it, 2.5 or 17.5 the middle one. What is left of the side y = 0, x 27…40, is no end: its
    /// points lie up to √((40 − 35.125)² + 5²) = 6.98 from the solid. Natural, and as a strip at 0°.
    #[test]
    fn a_side_left_between_two_cuts_is_no_end() {
        let post = crate::cylinder(Vec3::new(25.0, 0.0, -13.0), Vec3::Z, 2.0, 15.0).unwrap();
        let wall = crate::box_solid(Vec3::new(40.0, 5.0, -13.0), Vec3::new(42.0, 15.0, 2.0)).unwrap();
        let plate = crate::box_solid(Vec3::new(21.0, -4.0, -14.0), Vec3::new(44.0, 17.0, -12.0)).unwrap();
        let both = [post, wall].iter().fold(plate, |all, b| crate::boolean(&all, b, crate::BoolOp::Union).unwrap().unwrap());
        let (s, at) = (square20(), [Vec3::new(20.0, 10.0, 0.0)]);
        for opts in [with(ExtendMode::Natural, ExtendLimit::UpToBody(&both), true), law(0.0, ExtendLimit::UpToBody(&both))] {
            let (out, notes) = extend_surface_noted(&s, &at, &opts).unwrap();
            assert!(rel(area(&out), 800.0 - 2.0 * PI) < 1e-6, "{}", area(&out));
            let [ExtendNote::EndsPastBody { at: p, farthest, edges: 1, unchecked: None }] = notes.as_slice() else { panic!("{notes:?}") };
            assert!((p.x - 40.0).abs() < 1e-6 && ((p.y - 10.0).abs() - 7.5).abs() < 1e-6 && p.z.abs() < 1e-6, "{p:?}");
            assert!((farthest - 5.0).abs() < 1e-6, "{farthest}");
        }
    }

    /// The look at the end takes no part of the kernel checks the work is allowed: with as many as
    /// the extension alone takes, and three more (whether the work was stopped is asked as the look
    /// begins and as it ends), the square extended up to the narrow slot of a wall
    /// is still built, and the slot said.
    #[test]
    fn the_look_at_the_end_spends_none_of_the_works_allowance() {
        let (s, at) = (square20(), [Vec3::new(20.0, 10.0, 0.0)]);
        let rect = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let plane = Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let wall = patch_region(&plane, &Region2 { outer: rect(-5.0, -5.0, 25.0, 5.0), holes: vec![rect(13.0, -3.0, 14.0, 3.0)] }).unwrap();
        let opts = with(ExtendMode::Natural, ExtendLimit::UpToBody(&wall), true);
        // Once before, so that what the bodies keep of their own shape is there each time.
        extend_surface_noted(&s, &at, &opts).unwrap();
        let (alone, _) = solidcraft_smlib::stop::within_polls(u64::MAX, || {
            extend_surface(&s, &at, &opts).unwrap();
            solidcraft_smlib::stop::token().and_then(|t| t.polls()).unwrap()
        });
        assert!(alone > 0);
        let (got, spent) = solidcraft_smlib::stop::within_polls(alone + 3, || extend_surface_noted(&s, &at, &opts));
        let (out, notes) = got.unwrap();
        assert!(!spent && rel(area(&out), 600.0) < 1e-9, "{spent} {}", area(&out));
        assert!(matches!(notes.as_slice(), [ExtendNote::EndsPastBody { edges: 1, unchecked: None, .. }]), "{notes:?}");
    }

    /// Past the end of a round sheet, the round goes on: a quarter of a cylinder of radius 10
    /// about y, from 45° to 135°, so out to x = 5√2, y 0…30. An upright sheet across x = 8, y 10…20,
    /// z 12…20 goes down to z = √(10² − 8²) = 6: 10 · 14 = 140, that far from the sheet's end at
    /// (5√2, 5√2).
    #[test]
    fn a_side_past_the_end_of_a_round_sheet_goes_to_its_cylinder() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: FRAC_PI_4, sweep: FRAC_PI_2 }];
        let round = crate::extrude_sheet(&Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }, &[arc], -30.0, 0.0).unwrap();
        let s = upright_from(Vec3::new(8.0, 10.0, 0.0), Vec3::Y, 10.0, [12.0, 20.0]);
        let (a, past) = up_to_whole(&s, Vec3::new(8.0, 15.0, 12.0), &round);
        assert!(rel(a, 140.0) < 1e-6, "{a}");
        let (at, far, edges) = past.unwrap();
        let end = Vec3::new(5.0 * SQRT_2, 15.0, 5.0 * SQRT_2);
        assert!(at.dist(Vec3::new(8.0, 15.0, 6.0)) < 1e-6 && (far - at.dist(end)).abs() < 1e-6 && edges == 1, "{at:?} {far} {edges}");
    }

    /// The square's edge x = 20 up to an upright sheet at x = 30 that stands beside it, y 25…31,
    /// z −2…2: 20 · 30 = 600, natural and as a strip at 0°, its end up to 25 from the sheet; grown to
    /// meet it, the sheet reaches from y = 0 to 31, 4 · 31 = 124. As a box there, it has no border to
    /// go on past: refused, as before.
    #[test]
    fn a_strip_past_a_sheets_border_and_the_sheet_grown_to_it() {
        let s = square20();
        let at = [Vec3::new(20.0, 10.0, 0.0)];
        let beside = upright_from(Vec3::new(30.0, 25.0, 0.0), Vec3::Y, 6.0, [-2.0, 2.0]);
        for opts in [with(ExtendMode::Natural, ExtendLimit::UpToBody(&beside), true), law(0.0, ExtendLimit::UpToBody(&beside))] {
            let (out, notes) = extend_surface_noted(&s, &at, &opts).unwrap();
            assert!(rel(area(&out), 600.0) < 1e-9, "{}", area(&out));
            let [ExtendNote::EndsPastBody { at: p, farthest, edges: 1, unchecked: None }] = notes.as_slice() else { panic!("{notes:?}") };
            assert!(p.dist(Vec3::new(30.0, 10.0, 0.0)) < 1e-6 && (farthest - 25.0).abs() < 1e-6, "{p:?} {farthest}");
            let (out, grown) = extend_surface_growing_target(&s, &at, &opts).unwrap();
            let grown = grown.unwrap();
            assert!(rel(area(&out), 600.0) < 1e-9 && rel(area(&grown), 124.0) < 1e-9, "{} {}", area(&out), area(&grown));
        }
        let block = crate::box_solid(Vec3::new(30.0, 25.0, -2.0), Vec3::new(34.0, 31.0, 2.0)).unwrap();
        let e = extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpToBody(&block), true)).unwrap_err();
        assert!(e.to_string().contains("never meets the body"), "{e}");
    }

    /// Two surfaces that trim each other have to meet: one that would only pass beside a sheet of
    /// two faces is refused, though an extension up to that sheet builds. A guard: it was refused in
    /// these words before an extension went beside a sheet, too.
    #[test]
    fn a_mutual_trim_does_not_reach_beside_a_sheet() {
        let bent = over_y(&[(0.0, 0.0), (20.0, 0.0), (40.0, 10.0)], 0.0, 30.0);
        let side = upright_from(Vec3::new(5.0, 40.0, 0.0), Vec3::X, 30.0, [20.0, 30.0]);
        let (a, _) = up_to_whole(&side, Vec3::new(20.0, 40.0, 20.0), &bent);
        // 30 · 30 less the triangle under the raised face from x = 20 to 35: 15 · 7.5 / 2.
        assert!(rel(a, 900.0 - 56.25) < 1e-9, "{a}");
        let keep = (TrimKeep::Side(Vec3::new(10.0, 15.0, 0.0)), TrimKeep::Side(Vec3::new(20.0, 40.0, 25.0)));
        let e = crate::mutual_trim(&bent, &side, keep.0, keep.1, true).unwrap_err();
        assert!(e.to_string().contains("never meets the body"), "{e}");
    }

    fn law(angle_deg: f64, limit: ExtendLimit) -> ExtendOptions {
        ExtendOptions {
            mode: ExtendMode::Law,
            limit,
            neighbours: true,
            angle: angle_deg.to_radians(),
            face: None,
            corners: RuledCorners::Mitre,
            direction: None,
        }
    }

    /// Law at 0° off the square's edge x = 10, 5 long: the natural extension's 15 × 10 (area
    /// 150, box 0…15 × 0…10 in z = 0), as the square and a 10 × 5 strip sewn along the edge (two
    /// faces, 4 + 4 − 1 edges). The square is kept as it was; the strip is made from the edge.
    #[test]
    fn a_law_extension_at_zero_is_the_natural_one() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let nat = extend_surface(&s, &at, &natural(5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&out), 150.0) < 1e-9, "{}", area(&out));
        assert!(rel(area(&out), area(&nat)) < 1e-9);
        let (bb, nb) = (measure(&out).unwrap().bbox, measure(&nat).unwrap().bbox);
        assert!(bb.min.dist(nb.min) < 1e-9 && bb.max.dist(nb.max) < 1e-9, "{bb:?} vs {nb:?}");
        assert!(bb.max.dist(Vec3::new(15.0, 10.0, 0.0)) < 1e-9, "{bb:?}");
        assert_eq!((out.face_count(), edges(&out)), (2, 7));
        let h = out.history().unwrap();
        let kept = h.faces.iter().filter(|f| f.change == Change::Kept && f.origins == [FaceOrigin::Face { operand: 0, face: 0 }]).count();
        let made =
            h.faces.iter().filter(|f| f.change == Change::Generated && matches!(f.origins.as_slice(), [FaceOrigin::Edge { operand: 0, .. }])).count();
        assert_eq!((kept, made), (1, 1), "{h:?}");
    }

    /// At 30° the strip leaves the edge tilted 30° toward the square's normal (+z): its far
    /// edge at x = 10 + 5 cos 30°, z = 5 sin 30° = 2.5, its area still 10 × 5 (100 + 50). At
    /// −30° it tilts the other way, down to z = −2.5.
    #[test]
    fn a_law_extension_on_a_plane_at_30_degrees() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for (deg, z) in [(30.0, 2.5), (-30.0, -2.5)] {
            let out = extend_surface(&s, &at, &law(deg, ExtendLimit::Distance(5.0))).unwrap();
            assert!(rel(area(&out), 150.0) < 1e-9, "{deg}: {}", area(&out));
            let bb = measure(&out).unwrap().bbox;
            let x = 10.0 + 5.0 * 30f64.to_radians().det_cos();
            assert!((bb.max.x - x).abs() < 1e-9 && (bb.max.y - 10.0).abs() < 1e-9, "{deg}: {bb:?}");
            assert!((bb.max.z.max(0.0) + bb.min.z.min(0.0) - z).abs() < 1e-9 && (bb.max.z - bb.min.z - 2.5).abs() < 1e-9, "{deg}: {bb:?}");
            assert_eq!(out.face_count(), 2);
        }
    }

    /// The quarter cylinder strip (radius 10, heights 0…20, area 100π), its top arc extended 5:
    /// at 0° the cylinder continued, 10 · π/2 · 25 = 125π, up to z = 25, the strip a cylinder;
    /// at 30° (toward the outward normal) a quarter of the cone frustum from radius 10 to
    /// 10 + 5 sin 30° = 12.5 with slant 5, π/4 · (10 + 12.5) · 5 more, up to z = 20 + 5 cos 30°.
    /// A straight edge (the generator at angle 0) 5 out at 0°: a 20 × 5 plane, 100π + 100.
    #[test]
    fn a_law_extension_off_a_cylinder() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let up = extend_surface(&c, &top, &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&up), 125.0 * PI) < 1e-3, "{} vs {}", area(&up), 125.0 * PI); // (measured on meshes)
        assert!((measure(&up).unwrap().bbox.max.z - 25.0).abs() < 1e-6);
        assert!(
            matches!(crate::face_surface(&up, 1), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6)
                || matches!(crate::face_surface(&up, 0), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 10.0).abs() < 1e-6)
        );
        assert_eq!(up.face_count(), 2);

        let cone = extend_surface(&c, &top, &law(30.0, ExtendLimit::Distance(5.0))).unwrap();
        let want = 100.0 * PI + FRAC_PI_4 * 22.5 * 5.0;
        assert!(rel(area(&cone), want) < 1e-3, "{} vs {want}", area(&cone)); // (measured on meshes)
        let bb = measure(&cone).unwrap().bbox;
        assert!((bb.max.z - (20.0 + 5.0 * 30f64.to_radians().det_cos())).abs() < 1e-6, "{bb:?}");
        assert!((bb.max.x - 12.5).abs() < 1e-6 && (bb.max.y - 12.5).abs() < 1e-6, "{bb:?}");
        let half = (0..2).find_map(|f| match crate::face_surface(&cone, f) {
            Some(crate::FaceSurface::Cone { half_angle, .. }) => Some(half_angle),
            _ => None,
        });
        assert!(half.is_some_and(|h| (h - 30f64.to_radians()).abs() < 1e-6), "{half:?}");

        let side = extend_surface(&c, &[Vec3::new(10.0, 0.0, 10.0)], &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&side), 100.0 * PI + 100.0) < 1e-3, "{}", area(&side)); // (measured on meshes)
        assert!((measure(&side).unwrap().bbox.min.y + 5.0).abs() < 1e-6, "{:?}", measure(&side).unwrap().bbox);
    }

    /// A flat sheet trimmed by a sketch arc and offset (a Surface Offset sheet): the square 0…10
    /// cut to the quarter disc of radius 8, offset 2 (z = ±2). The law extension builds from the
    /// arc: at 0° the quarter ring from radius 8 to 10 (the quarter disc of radius 10, 25π); at
    /// 30° a quarter of the cone frustum from radius 8 to 8 + 2 cos 30°, slant 2,
    /// π/4 · (16 + 2 cos 30°) · 2 more, rising 2 sin 30° = 1.
    #[test]
    fn a_law_extension_of_an_offset_sheets_arc() {
        let s = square();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 8.0, start: 0.0, sweep: FRAC_PI_2 }];
        let cut = SplitTool::Curves { plane: Plane::XY, curves: vec![arc], along: None, one_curve: Vec::new() };
        let disc = crate::trim(&s, &cut, Vec3::new(1.0, 1.0, 0.0)).unwrap();
        assert!(rel(area(&disc), 16.0 * PI) < 1e-6, "{}", area(&disc));
        let off = crate::offset_surface(&disc, &[0], 2.0, 1e-3).unwrap();
        let bb = measure(&off).unwrap().bbox;
        assert!((bb.max.z.abs() - 2.0).abs() < 1e-9 && (bb.max.x - 8.0).abs() < 1e-6, "{bb:?}");
        let z = bb.max.z;
        let rim = [Vec3::new(8.0 * FRAC_PI_4.det_cos(), 8.0 * FRAC_PI_4.det_sin(), z)];
        let flat = extend_surface(&off, &rim, &law(0.0, ExtendLimit::Distance(2.0))).unwrap();
        assert!(rel(area(&flat), 25.0 * PI) < 1e-3, "{} vs {}", area(&flat), 25.0 * PI); // (measured on meshes)
        let bb = measure(&flat).unwrap().bbox;
        assert!((bb.max.x - 10.0).abs() < 1e-6 && (bb.max.y - 10.0).abs() < 1e-6 && (bb.max.z - bb.min.z).abs() < 1e-9, "{bb:?}");
        assert_eq!(flat.face_count(), 2);
        let tilted = extend_surface(&off, &rim, &law(30.0, ExtendLimit::Distance(2.0))).unwrap();
        let c30 = 30f64.to_radians().det_cos();
        let want = 16.0 * PI + FRAC_PI_4 * (16.0 + 2.0 * c30) * 2.0;
        assert!(rel(area(&tilted), want) < 1e-3, "{} vs {want}", area(&tilted)); // (measured on meshes)
        let bb = measure(&tilted).unwrap().bbox;
        assert!((bb.max.x - (8.0 + 2.0 * c30)).abs() < 1e-6 && (bb.max.z - bb.min.z - 1.0).abs() < 1e-6, "{bb:?}");
    }

    /// A trimmed edge of a curved Surface Offset sheet, the #17384 case: the quarter cylinder
    /// strip (radius 10) cut by the slanted plane z = 15 − y/2 and offset 2 outward. The offset is
    /// the cylinder of radius 12 under the edge C(φ) = (12 cos φ, 12 sin φ, 15 − 5 sin φ),
    /// 0 ≤ φ ≤ π/2, area ∫ 12 (15 − 5 sin φ) dφ = 90π − 60. The edge is no side of the surface's
    /// box: the other modes grow its trim across the cylinder (#30989). Unrolled (s = 12φ) the
    /// edge is z = 15 − 5 sin(s/12), s from 0 to 6π, and moved 3 it is its parallel curve 3
    /// above: at φ = 0 (slope −5/12, normal (5, 12)/13) it ends at s = 15/13 and is carried on
    /// along its tangent to the side s = 0, at z = 15 + 36/13 + 25/52 = 18.25; at φ = π/2 (slope
    /// 0) it meets the side itself, at z = 13. Area: 90π − 60 under the edge, plus the band
    /// 3L − (9/2) atan(5/12) (L the edge's length, the band turning atan(5/12) toward its far
    /// side), less what lies before the end normal at φ = 0 (15 · 15/13 + (6/5)(15/13)²), plus
    /// the carried end's trapezoid under it: 281.7702. The surface is left nowhere, so every mode
    /// gives it. The law extension at 0°, 3 long, is the ruled surface
    /// C(φ) + v D(φ), 0 ≤ v ≤ 3, D the unit direction tangent to the cylinder, square to the edge
    /// and away from the face; its area ∫∫ |C' × D + v D' × D| dv dφ is integrated here from those
    /// formulas (the far edge is the kernel's fair curve through the rulings' ends, so 1e-3).
    #[test]
    fn a_law_extension_of_a_trimmed_curved_edge() {
        let c = cylinder_strip(FRAC_PI_2);
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.5, 1.0)).unwrap());
        let trimmed = crate::trim(&c, &cut, Vec3::new(7.0, 7.0, 1.0)).unwrap();
        let off = crate::offset_surface(&trimmed, &[0], 2.0, 1e-3).unwrap();
        let base = 90.0 * PI - 60.0;
        assert!(rel(area(&off), base) < 1e-3, "{} vs {base}", area(&off)); // (measured on meshes)
        let on_edge = |phi: f64| Vec3::new(12.0 * phi.det_cos(), 12.0 * phi.det_sin(), 15.0 - 5.0 * phi.det_sin());
        let at = [on_edge(FRAC_PI_4)];
        let n = 4000;
        let length = (0..n)
            .map(|i| FRAC_PI_2 * (i as f64 + 0.5) / n as f64)
            .map(|phi| 12.0 * (1.0 + (5.0 / 12.0 * phi.det_cos()).det_powi(2)).sqrt())
            .sum::<f64>()
            * (FRAC_PI_2 / n as f64);
        let s0: f64 = 15.0 / 13.0;
        let corner: f64 = 15.0 + 36.0 / 13.0 + 5.0 / 12.0 * s0;
        assert!((corner - 18.25).abs() < 1e-12);
        let grown = base + 3.0 * length - 4.5 * (5.0f64 / 12.0).det_atan() - (15.0 * s0 + 1.2 * s0 * s0) + s0 * (corner + 15.0 + 36.0 / 13.0) / 2.0;
        // Natural and curvature grow the trim along the bending surface; tangent runs off flat,
        // as the 0° strip below.
        for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
            let out = extend_surface(&off, &at, &with(mode, ExtendLimit::Distance(3.0), true)).unwrap();
            assert_eq!(out.face_count(), 1, "{mode:?}");
            assert!(rel(area(&out), grown) < 1e-3, "{mode:?}: {} vs {grown}", area(&out)); // (measured on meshes)
        }
        let out = extend_surface(&off, &at, &law(0.0, ExtendLimit::Distance(3.0))).unwrap();
        // The strip by its formulas.
        let dc = |phi: f64| Vec3::new(-12.0 * phi.det_sin(), 12.0 * phi.det_cos(), -5.0 * phi.det_cos());
        let dir = |phi: f64| {
            let n = Vec3::new(phi.det_cos(), phi.det_sin(), 0.0);
            let d = n.cross(dc(phi)).normalized().unwrap();
            if d.z < 0.0 { d * -1.0 } else { d }
        };
        let (m, k) = (4000, 60);
        let mut strip = 0.0;
        for i in 0..m {
            let phi = FRAC_PI_2 * (i as f64 + 0.5) / m as f64;
            let h = 1e-6;
            let (d, dd) = (dir(phi), (dir(phi + h) - dir(phi - h)) * (0.5 / h));
            for j in 0..k {
                let v = 3.0 * (j as f64 + 0.5) / k as f64;
                strip += (dc(phi).cross(d) + dd.cross(d) * v).len() * (FRAC_PI_2 / m as f64) * (3.0 / k as f64);
            }
        }
        let worst = (0..=64)
            .map(|i| FRAC_PI_2 * i as f64 / 64.0)
            .map(|phi| out.nearest_edge(on_edge(phi) + dir(phi) * 3.0, 1e-4).unwrap().unwrap().1)
            .fold(0.0, f64::max);
        // The far edge follows the rulings' ends (to the law tolerance, 1e-5 of size + length).
        assert!(worst < 1e-5 * (off.size() + 3.0) + 1e-4, "{worst}");
        assert!(rel(area(&out), base + strip) < 1e-3, "{} vs {} (strip {strip})", area(&out), base + strip); // (measured on meshes)
        // The strip's corner over φ = 0: the edge's end (12, 0, 15) plus 3 D(0) = 3 (0, 5, 12) / 13.
        let top = measure(&out).unwrap().bbox.max.z;
        let want = (0..=1000).map(|i| FRAC_PI_2 * i as f64 / 1000.0).map(|phi| on_edge(phi).z + 3.0 * dir(phi).z).fold(f64::MIN, f64::max);
        assert!((want - (15.0 + 36.0 / 13.0)).abs() < 1e-9, "{want}");
        assert!((top - want).abs() < 1e-3, "{top} vs {want}");
        assert_eq!(out.face_count(), 2);
        let flat = extend_surface(&off, &at, &with(ExtendMode::Tangent, ExtendLimit::Distance(3.0), true)).unwrap();
        assert_eq!(flat.face_count(), 2);
        assert!(rel(area(&flat), area(&out)) < 1e-6, "{} vs {}", area(&flat), area(&out));
        assert!((measure(&flat).unwrap().bbox.max.z - top).abs() < 1e-6);
    }

    /// A wall standing on the plan curve `on`, z −5…5.
    fn wall_on(on: Seg2) -> Body {
        crate::extrude_sheet(&Plane::XY, &[vec![on]], -5.0, 5.0).unwrap()
    }

    /// The flat sheet of the outline `pts` on `plane`.
    fn flat_outline(plane: &Plane, pts: &[[f64; 2]]) -> Body {
        let pts: Vec<Vec2> = pts.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        patch_region(plane, &Region2 { outer: Loop2::polygon(&pts), holes: vec![] }).unwrap()
    }

    /// A channel, y 0…20: a lip at z = 0 from x = 10 to 0, down to z = −20, along to x = 60 and up
    /// to z = 0. Its area is 20 (10 + 20 + 60 + 20) = 2200.
    fn channel() -> Body {
        let pts = [[10.0, 0.0], [0.0, 0.0], [0.0, -20.0], [60.0, -20.0], [60.0, 0.0]].map(|p| Vec2::new(p[0], p[1]));
        let chain: Vec<Seg2> = pts.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
        let c = crate::extrude_sheet(&Plane { origin: Vec3::new(0.0, 20.0, 0.0), x: Vec3::X, y: Vec3::Z }, &[chain], 0.0, 20.0).unwrap();
        assert!(rel(area(&c), 2200.0) < 1e-9, "{}", area(&c));
        c
    }

    /// #38955: a law strip off the edge x = 10, y 0…20, up to a wall over the line from (12, 0) to
    /// (28, 20) reaches all of it: 2 wide at y = 0 and 18 at y = 20, 200 more. The wall passes by
    /// another part of the sheet that lies in the strip's plane, x from 22.5 and y up to 12, where
    /// the wall is at x = 21.6. A strip tried 13 to 15 long is short of the wall for the highest y
    /// and has a corner on that part, which passed for a strip that reaches the wall.
    ///
    /// That part is a second lip of a channel, 37.5 × 12 (2200 + 450), or lies across a slot in the
    /// very face the strip leaves (60 × 10 below the slot, 5 × 10 and 10 × 20 left of it, 37.5 × 22
    /// right of it: 1675). Up to a post that crosses only part of the strip's way (a cylinder of
    /// radius 3 about (22, 19)) no strip reaches, with or without that part beside it.
    #[test]
    fn a_law_strip_reaches_its_wall_past_another_part_of_the_sheet() {
        let lip = flat_outline(&Plane::XY, &[[22.5, 0.0], [60.0, 0.0], [60.0, 12.0], [22.5, 12.0]]);
        let lipped = crate::stitch(&[&channel(), &lip], 0.0).unwrap();
        let slotted = flat_outline(
            &Plane::XY,
            &[
                [0.0, -20.0],
                [60.0, -20.0],
                [60.0, 12.0],
                [22.5, 12.0],
                [22.5, -10.0],
                [5.0, -10.0],
                [5.0, 0.0],
                [10.0, 0.0],
                [10.0, 20.0],
                [0.0, 20.0],
            ],
        );
        let at = [Vec3::new(10.0, 10.0, 0.0)];
        let slant = wall_on(Seg2::Line { a: Vec2::new(12.0, 0.0), b: Vec2::new(28.0, 20.0) });
        let up_to = SplitTool::Face { body: &slant, face: 0 };
        for (s, was) in [(&lipped, 2650.0), (&slotted, 1675.0)] {
            assert!(rel(area(s), was) < 1e-9, "{} against {was}", area(s));
            let out = extend_surface(s, &at, &law(0.0, ExtendLimit::UpTo(&up_to))).unwrap();
            assert!(rel(area(&out), was + 200.0) < 1e-9, "{} against {}", area(&out), was + 200.0);
            assert_eq!(out.face_count(), s.face_count() + 1);
        }
        let post = wall_on(Seg2::Arc { center: Vec2::new(22.0, 19.0), radius: 3.0, start: 0.0, sweep: PI });
        let up_to = SplitTool::Face { body: &post, face: 0 };
        for s in [&channel(), &slotted] {
            let e = extend_surface(s, &at, &law(0.0, ExtendLimit::UpTo(&up_to))).unwrap_err().to_string();
            assert!(e.contains("never reaches the face"), "{e}");
        }
    }

    /// #38955 for a face continued in its own surface as for a law strip: the channel's lip up to a
    /// round wall, whose arc runs from (22, 0) over (25.5, 10) to (22, 20), so its radius is
    /// (10² + 3.5²) / 7. The lip gains 12 × 20 and the arc's segment, r² asin(10 / r) − 10 √(r² − 10²).
    /// The first length tried is 1.25 times the 12 to the wall, to x = 25: both far corners are past
    /// the wall and only the middle is short of it. A panel in the plane y = 0 holds one of those
    /// corners, and the lip came out cut off square at x = 25. Twice as long, a corner lies on the
    /// panel at x = 40, past the wall: that is the panel's, not a part of the strip kept. The same holds
    /// up to the slanted wall of the test above, 200 more.
    ///
    /// The panel stands on the channel's floor and passes the lip by: (60 + 44) / 2 × 10 + 44 × 30 on
    /// the outline below.
    #[test]
    fn a_strip_reaches_a_round_wall_beside_a_panel_of_the_sheet() {
        let side = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let outline = [[0.0, -20.0], [60.0, -20.0], [55.0, -10.0], [55.0, 20.0], [11.0, 20.0], [11.0, -10.0]];
        let sheet = crate::stitch(&[&channel(), &flat_outline(&side, &outline)], 0.0).unwrap();
        let was = 2200.0 + (60.0 + 44.0) / 2.0 * 10.0 + 44.0 * 30.0;
        assert!(rel(area(&sheet), was) < 1e-9, "{} against {was}", area(&sheet));
        let r: f64 = (100.0 + 3.5 * 3.5) / 7.0;
        let half = (10.0 / r).det_asin();
        let round = wall_on(Seg2::Arc { center: Vec2::new(25.5 - r, 10.0), radius: r, start: -half, sweep: 2.0 * half });
        let up_to = SplitTool::Face { body: &round, face: 0 };
        let slant = wall_on(Seg2::Line { a: Vec2::new(12.0, 0.0), b: Vec2::new(28.0, 20.0) });
        let to_slant = SplitTool::Face { body: &slant, face: 0 };
        for (tool, more) in [(&up_to, 240.0 + r * r * half - 10.0 * (r * r - 100.0).sqrt()), (&to_slant, 200.0)] {
            for opts in [with(ExtendMode::Natural, ExtendLimit::UpTo(tool), true), law(0.0, ExtendLimit::UpTo(tool))] {
                let out = extend_surface(&sheet, &[Vec3::new(10.0, 10.0, 0.0)], &opts).unwrap();
                assert!(rel(area(&out), was + more) < 1e-6, "{:?}: {} against {}", opts.mode, area(&out), was + more);
            }
        }
    }

    /// Two faces grown at once, each past an edge of its own, up to one round wall (#38955): the lip as
    /// in the test above, and a panel in the plane y = 0 whose edge at x = 23 is carried back to the
    /// wall, which is at x = 22 there. The arc runs on 1 past the sheet at both sides. A strip tried 14
    /// long has the lip's far corner at (24, 0, 0), on the panel, which grows too: the lip came out cut
    /// off square there. The lip gains 240 and the segment as above, the panel 1 × 32.
    ///
    /// The panel is 32 × 32 from x = 23 to 55, 25 × 4 under it, and (60 + 25) / 2 × 4 on the floor.
    #[test]
    fn two_faces_grown_at_once_both_reach_a_round_wall() {
        let side = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let outline = [[0.0, -20.0], [60.0, -20.0], [55.0, -16.0], [55.0, 20.0], [23.0, 20.0], [23.0, -12.0], [30.0, -12.0], [30.0, -16.0]];
        let sheet = crate::stitch(&[&channel(), &flat_outline(&side, &outline)], 0.0).unwrap();
        let was = 2200.0 + 1024.0 + 100.0 + 170.0;
        assert!(rel(area(&sheet), was) < 1e-9, "{} against {was}", area(&sheet));
        let r: f64 = (100.0 + 3.5 * 3.5) / 7.0;
        let half = (11.0 / r).det_asin();
        let arc = Seg2::Arc { center: Vec2::new(25.5 - r, 10.0), radius: r, start: -half, sweep: 2.0 * half };
        let round = crate::extrude_sheet(&Plane::XY, &[vec![arc]], -13.0, 27.0).unwrap();
        let up_to = SplitTool::Face { body: &round, face: 0 };
        let at = [Vec3::new(10.0, 10.0, 0.0), Vec3::new(23.0, 0.0, 17.0)];
        let out = extend_surface(&sheet, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&up_to), true)).unwrap();
        let want = was + 240.0 + r * r * (10.0 / r).det_asin() - 10.0 * (r * r - 100.0).sqrt() + 32.0;
        assert!(rel(area(&out), want) < 1e-6, "{} against {want}", area(&out));
    }

    /// A lip sewn over a gap of 1e-4 to a channel, y 0…2, reaches a wall 0.8 out: the edge they share
    /// keeps the channel's curve, off the lip by more than the far edge is told by (1e-5 of the size,
    /// 6.6, and the length together). It is still the lip's own edge, not a far edge the wall missed.
    /// 2 (1 + 2 + 4 + 2 + 2 + 0.8) = 23.6.
    #[test]
    fn a_lip_sewn_over_a_gap_reaches_its_wall() {
        let sheet = |z: f64, pts: &[[f64; 2]]| {
            let chain: Vec<Seg2> = pts.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0][0], w[0][1]), b: Vec2::new(w[1][0], w[1][1]) }).collect();
            crate::extrude_sheet(&Plane { origin: Vec3::new(0.0, 2.0, z), x: Vec3::X, y: Vec3::Z }, &[chain], 0.0, 2.0).unwrap()
        };
        let lip = sheet(1e-4, &[[0.0, 0.0], [1.0, 0.0]]);
        let channel = sheet(0.0, &[[0.0, 0.0], [0.0, -2.0], [4.0, -2.0], [4.0, 0.0], [6.0, 0.0]]);
        let sewn = crate::stitch(&[&lip, &channel], 3e-4).unwrap();
        assert_eq!((sewn.face_count(), edges(&sewn)), (5, 16));
        let line = Seg2::Line { a: Vec2::new(1.8, 0.0), b: Vec2::new(1.8, 2.0) };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![line]], -0.5, 0.5).unwrap();
        let up_to = SplitTool::Face { body: &wall, face: 0 };
        for opts in [with(ExtendMode::Natural, ExtendLimit::UpTo(&up_to), true), law(0.0, ExtendLimit::UpTo(&up_to))] {
            let out = extend_surface(&sewn, &[Vec3::new(1.0, 1.0, 1e-4)], &opts).unwrap();
            assert!(rel(area(&out), 23.6) < 1e-6, "{:?}: {}", opts.mode, area(&out));
        }
    }

    /// Up to a target: at 0° up to the plane x = 17, the strip cut there: 170, to x = 17; at 30°
    /// up to the plane z = 2, the strip 2 / sin 30° = 4 long: 100 + 40; up to the face x = 13
    /// of a box standing across the edge: 130. The square itself is never cut, even where the
    /// target crosses it.
    #[test]
    fn a_law_extension_up_to_a_face() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let plane = |o: Vec3, n: Vec3| SplitTool::Plane(Plane::from_normal(o, n).unwrap());
        let x17 = plane(Vec3::new(17.0, 0.0, 0.0), Vec3::X);
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&x17))).unwrap();
        assert!(rel(area(&out), 170.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 17.0).abs() < 1e-9);
        let z2 = plane(Vec3::new(0.0, 0.0, 2.0), Vec3::Z);
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpTo(&z2))).unwrap();
        assert!(rel(area(&out), 140.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.max.z - 2.0).abs() < 1e-9 && (bb.max.x - (10.0 + 4.0 * 30f64.to_radians().det_cos())).abs() < 1e-9, "{bb:?}");
        let wall = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let face = crate::surfaces::nearest_face(&wall, Vec3::new(13.0, 5.0, 0.0)).unwrap();
        let tool = SplitTool::Face { body: &wall, face };
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&tool))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        // The plane x − 3z = 5 crosses the square (along x = 5) and the strip at 30° (where
        // 10 + t cos 30° − 3 t sin 30° = 5, t = 5 / (1.5 − cos 30°)): only the strip is cut, the
        // square stays whole: 100 + 10 t.
        let slant = plane(Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 0.0, -3.0));
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpTo(&slant))).unwrap();
        let t = 5.0 / (1.5 - 30f64.to_radians().det_cos());
        assert!(rel(area(&out), 100.0 + 10.0 * t) < 1e-9, "{} vs {}", area(&out), 100.0 + 10.0 * t);
        assert!(measure(&out).unwrap().bbox.min.x.abs() < 1e-9);
    }

    /// Up to sketch curves (a sketch line at x = 17 on the square's plane, cutting along the
    /// sketch's normal): the strip is cut along them as a natural extension is, the square left
    /// whole. At 0° the strip runs in the plane to x = 17, 100 + 10 × 7 = 170; at 30° it rises
    /// toward +z and meets the curves' sweep (the plane x = 17) 7 / cos 30° out along it,
    /// 100 + 10 × 7 / cos 30°. The plane x = 17 (170) and the box face x = 13 (130) still extend.
    #[test]
    fn a_law_extension_up_to_sketch_curves() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let line = vec![Seg2::Line { a: Vec2::new(17.0, -5.0), b: Vec2::new(17.0, 15.0) }];
        let curves = SplitTool::Curves { plane: Plane::XY, curves: vec![line], along: None, one_curve: Vec::new() };
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&curves))).unwrap();
        assert!(rel(area(&out), 170.0) < 1e-9, "{}", area(&out));
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpTo(&curves))).unwrap();
        let want = 100.0 + 10.0 * 7.0 / 30f64.to_radians().det_cos();
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
        assert!(out.face_count() == 2 && measure(&out).unwrap().bbox.min.x.abs() < 1e-9, "{:?}", measure(&out));
        let x17 = SplitTool::Plane(Plane::from_normal(Vec3::new(17.0, 0.0, 0.0), Vec3::X).unwrap());
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&x17))).unwrap();
        assert!(rel(area(&out), 170.0) < 1e-9, "{}", area(&out));
        let wall = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let face = crate::surfaces::nearest_face(&wall, Vec3::new(13.0, 5.0, 0.0)).unwrap();
        let tool = SplitTool::Face { body: &wall, face };
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&tool))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
    }

    /// A law extension up to a body that the stop refused a strip for says why, not that the
    /// strip folds: the search that lengthens a strip again takes any failure as a fold.
    #[test]
    fn a_law_extension_up_to_a_body_tells_the_stops_refusal() {
        let past = || KernelError::Invalid("the extension runs on past the side of the body".into());
        for reach in [Reach::<()>::Folded, Reach::Missed] {
            assert_eq!(reached_body(reach, Some(past())).unwrap_err().to_string(), past().to_string());
        }
        assert!(reached_body(Reach::<()>::Folded, None).unwrap_err().to_string().contains("fold"));
        assert!(reached_body(Reach::<()>::Missed, None).unwrap_err().to_string().contains("never meets"));
        assert_eq!(reached_body(Reach::Cut(7), Some(past())).unwrap(), 7);
        // A probe the stop failed on internally, then a shorter strip that reached the body:
        // the failure is told, not hidden behind the cut.
        let internal = KernelError::Internal("a piece that comes from no face of the extension".into());
        assert_eq!(reached_body(Reach::Cut(7), Some(internal.clone())), Err(internal.clone()));
        // An internal failure after an ordinary refusal is kept over it; the first of each kind
        // is kept over a later one of the same kind.
        let other = KernelError::Internal("a point inside that is on no piece".into());
        assert_eq!(kept_refusal(Some(past()), &internal), Some(internal.clone()));
        assert_eq!(kept_refusal(Some(internal.clone()), &past()), Some(internal.clone()));
        assert_eq!(kept_refusal(Some(internal.clone()), &other), Some(internal.clone()));
        assert_eq!(kept_refusal(None, &past()), Some(past()));
        let first = KernelError::Invalid("the body already meets the surface".into());
        assert_eq!(kept_refusal(Some(first.clone()), &past()), Some(first));
        // Building a strip: an internal failure is noted (over a refusal of the stop), one that
        // can't be built near its fold is not; every refusal of the stop is.
        let near_fold = KernelError::Invalid("the strip's far edge shrinks to a point".into());
        let mut refused = None;
        assert_eq!(noted(&mut refused, near_fold.clone(), false), near_fold);
        assert_eq!(refused, None);
        noted(&mut refused, past(), true);
        assert_eq!(refused, Some(past()));
        noted(&mut refused, internal.clone(), false);
        assert_eq!(refused, Some(internal.clone()));
        assert_eq!(reached_body(Reach::Cut(7), refused), Err(internal));
    }

    /// Up to a whole body (a box from x = 13 to 20 covering the edge's whole length, z −5 to 5):
    /// the strip stops where it first runs into the box's faces as they are. At 0° that is the
    /// face x = 13, 100 + 10 × 3 = 130; at 30° the strip rises 3 tan 30° = 1.73 by then, still on
    /// that face (it reaches z = 5 only past it), 100 + 10 × 3 / cos 30°. The square stays whole.
    /// A box over only half the edge (y −5 to 5) leaves part of the strip that never meets it: the
    /// plane of the face it meets first, x = 13, extended, stops the rest (#31077), 130 again. A
    /// box beside the strip is refused. A natural extension whose sides run square to the
    /// edge (`neighbours: false`) stops at the same face, 130: its sides, from the square's
    /// corners, are no far end.
    #[test]
    fn a_law_extension_up_to_a_whole_body() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let wall = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 15.0, 5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&wall))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        let out = extend_surface(&s, &at, &law(30.0, ExtendLimit::UpToBody(&wall))).unwrap();
        let want = 100.0 + 10.0 * 3.0 / 30f64.to_radians().det_cos();
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
        assert!(out.face_count() == 2 && measure(&out).unwrap().bbox.min.x.abs() < 1e-9, "{:?}", measure(&out));
        let half = crate::box_solid(Vec3::new(13.0, -5.0, -5.0), Vec3::new(20.0, 5.0, 5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&half))).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        assert_eq!(out.face_count(), 2);
        let aside = crate::box_solid(Vec3::new(13.0, 15.0, -5.0), Vec3::new(20.0, 25.0, 5.0)).unwrap();
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&aside))).unwrap_err();
        assert!(e.to_string().contains("never meets the body"), "{e}");
        let square_sides = with(ExtendMode::Natural, ExtendLimit::UpToBody(&wall), false);
        let out = extend_surface(&s, &at, &square_sides).unwrap();
        assert!(rel(area(&out), 130.0) < 1e-9, "{}", area(&out));
        // The tangent and curvature modes still refuse a whole body.
        let tangent = with(ExtendMode::Tangent, ExtendLimit::UpToBody(&wall), true);
        assert!(extend_surface(&s, &at, &tangent).unwrap_err().to_string().contains("not supported yet"));
        // Back to the bounds stays a natural extension's alone.
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::Bounds)).unwrap_err();
        assert!(e.to_string().contains("only a natural extension goes back to the surface's bounds"), "{e}");
    }

    /// Up to a target the long strip would fold before or reach only far out: the cylinder strip's
    /// top arc leaning 60° in folds 10 / sin 60° = 11.547 out (its rulings meet on the axis); up
    /// to the plane z = 22 its rulings are 2 / cos 60° = 4 long, a quarter of the cone frustum from
    /// radius 10 to 10 − 4 sin 60° = 10 − 2√3 with slant 4, π/4 · (20 − 2√3) · 4 more: π (120 − 2√3).
    /// Up to z = 26 (rulings 12 long, past the fold) it is refused as a fold; so is a whole body
    /// there. The square at 0° up to
    /// the plane x = 500 (far out, but short of the long strip's end): 10 × 500 = 5000.
    #[test]
    fn a_law_extension_up_to_a_target_short_of_a_fold_or_far_out() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let plane = |o: Vec3, n: Vec3| SplitTool::Plane(Plane::from_normal(o, n).unwrap());
        let z22 = plane(Vec3::new(0.0, 0.0, 22.0), Vec3::Z);
        let out = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpTo(&z22))).unwrap();
        let want = PI * (120.0 - 2.0 * 3f64.sqrt());
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 22.0).abs() < 1e-6, "{:?}", measure(&out).unwrap().bbox);
        let z26 = plane(Vec3::new(0.0, 0.0, 26.0), Vec3::Z);
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpTo(&z26))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
        // Up to a whole slab z 22…22.2 over the whole frustum (x, y −1…12): its underside stops
        // it, the same. Over x −1…3 only (part of the arc, #31077) the long strip folds and each
        // shorter one misses the slab in part: the underside's plane, extended, stops the rest at
        // a strip that was built short of the fold, the same again. A slab z 26…26.2 over
        // x −1…3 lies past the fold: refused as one.
        let slab = |x1: f64, z: f64| crate::box_solid(Vec3::new(-1.0, -1.0, z), Vec3::new(x1, 12.0, z + 0.2)).unwrap();
        for (x1, what) in [(12.0, "whole"), (3.0, "part")] {
            let out = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(x1, 22.0)))).unwrap();
            assert!(rel(area(&out), want) < 1e-3, "{what}: {} vs {want}", area(&out)); // (measured on meshes)
            assert!((measure(&out).unwrap().bbox.max.z - 22.0).abs() < 1e-6, "{what}: {:?}", measure(&out).unwrap().bbox);
        }
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(3.0, 26.0)))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
        let s = square();
        let x500 = plane(Vec3::new(500.0, 0.0, 0.0), Vec3::X);
        let out = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &law(0.0, ExtendLimit::UpTo(&x500))).unwrap();
        assert!(rel(area(&out), 5000.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 500.0).abs() < 1e-9);
    }

    /// The square with the notch [2, 10] × (4, 6) cut out, its three notch edges extended at 30°
    /// into the notch: the strips' corners at (2, 4) and (2, 6) are mitred, and the strip on the
    /// short edge x = 2 (2 long) is cut away where its rulings reach 1 across, 1 / cos 30° = 1.155
    /// long (a strip 1.5 long is refused). Up to the plane z = 0.5 the rulings are 0.5 / sin 30°
    /// = 1 long, short of that, so the long strip (whose corners cut the short strip away) is
    /// shortened as a folding one is and the target is reached: each strip loses
    /// c = 1² cos 30° / 2 per mitred corner, 84 + 1 · (8 + 2 + 8) − 4c = 102 − 2 cos 30°. Up to
    /// z = 0.7 (rulings 1.4 long, past the corners meeting) it is refused as a fold.
    #[test]
    fn a_law_extension_up_to_a_target_short_of_its_corners_meeting() {
        let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (2.0, 4.0), (2.0, 6.0), (10.0, 6.0), (10.0, 10.0), (0.0, 10.0)];
        let r = Region2 { outer: Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
        let notched = patch_region(&Plane::XY, &r).unwrap();
        let at = [Vec3::new(6.0, 4.0, 0.0), Vec3::new(2.0, 5.0, 0.0), Vec3::new(6.0, 6.0, 0.0)];
        let e = extend_surface(&notched, &at, &law(30.0, ExtendLimit::Distance(1.5))).unwrap_err();
        assert!(e.to_string().contains("cut a strip away"), "{e}");
        let plane = |z: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, z), Vec3::Z).unwrap());
        let out = extend_surface(&notched, &at, &law(30.0, ExtendLimit::UpTo(&plane(0.5)))).unwrap();
        let want = 102.0 - 2.0 * 30f64.to_radians().det_cos();
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.z - 0.5).abs() < 1e-9);
        let e = extend_surface(&notched, &at, &law(30.0, ExtendLimit::UpTo(&plane(0.7)))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
    }

    // ---- Several chains, round corners, a fixed direction (#34043) ----

    /// A law extension at `angle_deg` with round corners.
    fn law_round(angle_deg: f64, limit: ExtendLimit) -> ExtendOptions {
        ExtendOptions { corners: RuledCorners::Round, ..law(angle_deg, limit) }
    }

    /// A law extension along the direction `v`.
    fn law_along(v: Vec3, limit: ExtendLimit) -> ExtendOptions {
        ExtendOptions { direction: Some(v), ..law(0.0, limit) }
    }

    /// The middles of the 20 mm square's edges x = 20 and x = 0: two chains.
    const OPPOSITE: [Vec3; 2] = [Vec3::new(20.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 0.0)];

    /// The issue's (a): 10 mm at 30° off two opposite edges of the 20 mm square, two strips of
    /// 20 × 10: 400 + 200 + 200 = 800 mm², from x = −10 cos 30° to 20 + 10 cos 30°, 10 sin 30° =
    /// 5 high. One sheet of three faces, the square kept and each strip made from its edge. Each
    /// chain goes to a target by its own length: up to the plane z = 2 + 0.1x, the strip off
    /// x = 20, s long, ends at x = 20 + s cos 30°, z = s/2, so s/2 = 4 + 0.1 s cos 30°; the one
    /// off x = 0 at s/2 = 2 − 0.1 s cos 30°: 4/(0.5 − 0.1 cos 30°) and 2/(0.5 + 0.1 cos 30°) long.
    #[test]
    fn law_strips_off_two_opposite_edges() {
        let s = square20();
        let c30 = 30f64.to_radians().det_cos();
        let (out, notes) = extend_surface_noted(&s, &OPPOSITE, &law(30.0, ExtendLimit::Distance(10.0))).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((out.face_count(), edges(&out)), (3, 10));
        assert!(rel(area(&out), 800.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.min.x + 10.0 * c30).abs() < 1e-9 && (bb.max.x - 20.0 - 10.0 * c30).abs() < 1e-9, "{bb:?}");
        assert!((bb.max.z - 5.0).abs() < 1e-9 && bb.min.z.abs() < 1e-9, "{bb:?}");
        let h = out.history().unwrap();
        let made = h.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Edge { operand: 0, .. }])).count();
        assert_eq!(made, 2, "{h:?}");

        let slant = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 2.0), Vec3::new(-0.1, 0.0, 1.0)).unwrap());
        let out = extend_surface(&s, &OPPOSITE, &law(30.0, ExtendLimit::UpTo(&slant))).unwrap();
        let want = 400.0 + 20.0 * (4.0 / (0.5 - 0.1 * c30) + 2.0 / (0.5 + 0.1 * c30));
        assert!(rel(area(&out), want) < 1e-9, "{} vs {want}", area(&out));
    }

    /// Two chains up to a whole body, each stopped where it meets it: under a slab whose bottom is
    /// z = 4 both strips at 30° are 8 long, 400 + 2 · 160 = 720 mm². So they are where the body
    /// passes only the middle of both (y 5…11: its bottom's plane extended cuts them), which one
    /// note says of both ends: 9 past it at y = 20, two edges. A sheet there that may grow grows
    /// once, until both far edges (y 0…20) lie on it.
    #[test]
    fn law_strips_of_two_chains_go_up_to_a_body() {
        let s = square20();
        let slab = |y0: f64, y1: f64| crate::box_solid(Vec3::new(-20.0, y0, 4.0), Vec3::new(40.0, y1, 5.0)).unwrap();
        for (y0, y1) in [(-5.0, 25.0), (5.0, 11.0)] {
            let (out, notes) = extend_surface_noted(&s, &OPPOSITE, &law(30.0, ExtendLimit::UpToBody(&slab(y0, y1)))).unwrap();
            assert_eq!(out.face_count(), 3, "{y0}");
            match notes.as_slice() {
                [] => assert!(y0 < 0.0, "the ends past the body are not said"),
                [ExtendNote::EndsPastBody { farthest, edges: 2, unchecked: None, .. }] => {
                    assert!(y0 > 0.0 && (farthest - 9.0).abs() < 1e-6, "{y0}: {farthest}");
                }
                _ => panic!("{y0}: {notes:?}"),
            }
            assert!(rel(area(&out), 720.0) < 1e-9, "{y0}: {}", area(&out));
            assert!((measure(&out).unwrap().bbox.max.z - 4.0).abs() < 1e-9, "{y0}");
        }
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(-20.0, 5.0), Vec2::new(40.0, 5.0), Vec2::new(40.0, 11.0), Vec2::new(-20.0, 11.0)]),
            holes: vec![],
        };
        let sheet = patch_region(&Plane { origin: Vec3::new(0.0, 0.0, 4.0), x: Vec3::X, y: Vec3::Y }, &r).unwrap();
        let (out, grown) = extend_surface_growing_target(&s, &OPPOSITE, &law(30.0, ExtendLimit::UpToBody(&sheet))).unwrap();
        assert!(rel(area(&out), 720.0) < 1e-9, "{}", area(&out));
        let bb = measure(&grown.unwrap()).unwrap().bbox;
        assert!(bb.min.y < 1e-9 && bb.max.y > 20.0 - 1e-9, "{bb:?}");
    }

    /// Several chains, and strips along a direction, never run through a face they meet first
    /// (#41766), as one chain at an angle never does: a body with a wedge in front of its wall
    /// x = 40, the wedge's face from (30, 5) to (25, 11), whose plane crosses the picked edge x = 20
    /// itself (at y = 17), and an arm round to a wall x = −10 on the square's other side.
    /// - The wall up to y = 22 stops all of the strip off x = 20, on the wedge where that is nearer:
    ///   6 × 7.5 + 14 × 20 = 325 seen from above. At 0° off both edges, with 20 × 10 on the other
    ///   side: 400 + 325 + 200 = 925. Along (1, 0, 1), at 45° to the sheet: 400 + 325 √2.
    /// - The wall up to y = 18 leaves part of the strip to run past, so its plane would stop it, behind
    ///   the wedge: refused, not 1000 and 400 + 400 √2 through the wedge.
    #[test]
    fn strips_of_two_chains_or_along_a_direction_never_run_through_a_face_met_first() {
        let s = square20();
        let round_to = |top: f64| {
            let outer = [
                (-15.0, -40.0),
                (45.0, -40.0),
                (45.0, top),
                (40.0, top),
                (40.0, 11.0),
                (25.0, 11.0),
                (30.0, 5.0),
                (40.0, 5.0),
                (40.0, -35.0),
                (-10.0, -35.0),
                (-10.0, 22.0),
                (-15.0, 22.0),
            ];
            let r = Region2 { outer: Loop2::polygon(&outer.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
            crate::extrude(&Plane::XY, &[r], -2.0, 60.0).unwrap().remove(0)
        };
        let two_chains = |b: &Body| extend_surface(&s, &OPPOSITE, &law(0.0, ExtendLimit::UpToBody(b)));
        let along = |b: &Body| extend_surface(&s, &OPPOSITE[..1], &law_along(Vec3::new(1.0, 0.0, 1.0), ExtendLimit::UpToBody(b)));
        let (whole, part) = (round_to(22.0), round_to(18.0));
        for (out, want) in [(two_chains(&whole).unwrap(), 925.0), (along(&whole).unwrap(), 400.0 + 325.0 * std::f64::consts::SQRT_2)] {
            assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
        }
        for refused in [two_chains(&part), along(&part)] {
            let e = refused.map(|out| area(&out)).unwrap_err();
            assert!(e.to_string().contains("cuts the surface itself"), "{e}");
        }
    }

    /// The issue's (b): 10 mm at 30° off the adjacent edges x = 20 and y = 20 with round corners:
    /// the square, two strips and a quarter cone (its apex the corner, its slant 10, its radius
    /// 10 cos 30°): 400 + 2 · 200 + π · 10 cos 30° · 10 / 4 = 868.017 mm², four faces. Up to the
    /// plane z = 5 the strips and the cone are cut 10 long: the same. Mitred (the default) it is
    /// 886.603, as before. All four edges at 0°: the square, four strips and four quarter discs,
    /// 400 + 800 + 100π. An inside corner is cut back as a mitre is: the notch of
    /// [`a_law_extension_up_to_a_target_short_of_its_corners_meeting`], strips 1 long, 102 −
    /// 2 cos 30°.
    #[test]
    fn law_strips_with_round_corners() {
        let s = square20();
        let c30 = 30f64.to_radians().det_cos();
        let corner = [Vec3::new(20.0, 10.0, 0.0), Vec3::new(10.0, 20.0, 0.0)];
        let want = 800.0 + PI * 100.0 * c30 / 4.0;
        let out = extend_surface(&s, &corner, &law_round(30.0, ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(out.face_count(), 4);
        assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.z - 5.0).abs() < 1e-9);
        let z5 = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap());
        let cut = extend_surface(&s, &corner, &law_round(30.0, ExtendLimit::UpTo(&z5))).unwrap();
        assert_eq!(cut.face_count(), 4);
        assert!(rel(area(&cut), want) < 1e-6, "{} vs {want}", area(&cut));
        // Each strip mitred on to where the far edges meet, 10 cos 30° along each: 10 · 10 cos 30° / 2 more.
        let mitred = extend_surface(&s, &corner, &law(30.0, ExtendLimit::Distance(10.0))).unwrap();
        assert!(rel(area(&mitred), 800.0 + 100.0 * c30) < 1e-9, "{}", area(&mitred));

        let round = [corner[0], corner[1], Vec3::new(0.0, 10.0, 0.0), Vec3::new(10.0, 0.0, 0.0)];
        let out = extend_surface(&s, &round, &law_round(0.0, ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(out.face_count(), 9);
        assert!(rel(area(&out), 1200.0 + 100.0 * PI) < 1e-6, "{}", area(&out));

        let out = extend_surface(&notch(), &NOTCH, &law_round(30.0, ExtendLimit::Distance(1.0))).unwrap();
        assert!(rel(area(&out), 102.0 - 2.0 * c30) < 1e-9, "{}", area(&out));
    }

    /// The 10 mm square with a notch 2 wide (y 4…6) cut in from x = 10 to x = 2.
    fn notch() -> Body {
        floor(&[[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [2.0, 4.0], [2.0, 6.0], [10.0, 6.0], [10.0, 10.0], [0.0, 10.0]])
    }

    /// The middles of the notch's lower side, end and upper side.
    const NOTCH: [Vec3; 3] = [Vec3::new(6.0, 4.0, 0.0), Vec3::new(2.0, 5.0, 0.0), Vec3::new(6.0, 6.0, 0.0)];

    /// Strips of two chains that would cross are refused: off the notch's two long sides, 8 long
    /// and 2 apart, at 30°, they meet in its middle plane 1 / cos 30° = 1.155 out. 1.5 long they
    /// cross; 1 long they build, 84 + 2 · 8 = 100 mm². So do strips in one plane that overlap (at
    /// 0°, 1.5 long).
    #[test]
    fn law_strips_of_two_chains_that_cross_refused() {
        let sides = [NOTCH[0], NOTCH[2]];
        for deg in [30.0, 0.0] {
            let e = extend_surface(&notch(), &sides, &law(deg, ExtendLimit::Distance(1.5))).unwrap_err();
            assert!(e.to_string().contains("cross each other"), "{deg}: {e}");
        }
        let out = extend_surface(&notch(), &sides, &law(30.0, ExtendLimit::Distance(1.0))).unwrap();
        assert!(rel(area(&out), 100.0) < 1e-9, "{}", area(&out));
    }

    /// The same sides at 0°, 1 mm long: the strips meet edge to edge on y = 5, a joint nobody
    /// picked: refused, sewn to the square or alone off the top (z = 10) of the prism on it. So are
    /// they where the notch's upper side is 5 long, not 8, and only part of the lower strip's side
    /// is met. 0.9 long they stay 0.2 apart and build: the strips are 0.9 · (8 + 8) = 14.4 and
    /// 0.9 · (8 + 5) = 11.7 mm², the sheets 100 − 16 = 84 and 84 − 3 · 4 = 72. At 30° and 1 mm the
    /// prism's strips end 1 − cos 30° short of y = 5: 8 + 8 = 16 and 8 + 5 = 13 mm².
    #[test]
    fn law_strips_of_two_chains_that_touch_refused() {
        let even = [[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [2.0, 4.0], [2.0, 6.0], [10.0, 6.0], [10.0, 10.0], [0.0, 10.0]];
        let mut uneven = even;
        (uneven[5][0], uneven[6][0]) = (7.0, 7.0);
        for (outline, upper, sheet_area, strips, leaning) in [(even, 6.0, 84.0, 14.4, 16.0), (uneven, 4.5, 72.0, 11.7, 13.0)] {
            let sheet = floor(&outline);
            let region = Region2 { outer: Loop2::polygon(&outline.map(|[x, y]| Vec2::new(x, y))), holes: vec![] };
            let prism = crate::extrude(&Plane::XY, &[region], 0.0, 10.0).unwrap().remove(0);
            for (body, z, alone) in [(&sheet, 0.0, false), (&prism, 10.0, true)] {
                let sides = [Vec3::new(6.0, 4.0, z), Vec3::new(upper, 6.0, z)];
                let strip = |deg: f64, d: f64| extend_surface_noted(body, &sides, &law(deg, ExtendLimit::Distance(d)));
                let e = strip(0.0, 1.0).map(|(out, _)| area(&out)).unwrap_err();
                assert!(e.to_string().contains("would touch each other"), "{upper} {z}: {e}");
                let want = if alone { strips } else { sheet_area + strips };
                let (out, _) = strip(0.0, 0.9).unwrap();
                assert!(rel(area(&out), want) < 1e-9, "{upper} {z}: {} vs {want}", area(&out));
                if alone {
                    let (out, _) = strip(30.0, 1.0).unwrap();
                    assert!(out.face_count() == 2 && rel(area(&out), leaning) < 1e-9, "{upper}: {}", area(&out));
                }
            }
        }
    }

    /// One chain's own strips along a direction may cover each other: a floor and a wall on its
    /// edge x = 0, their front edges (y = 0) a chain of two, along (−1, 0, 1): both strips lie in
    /// the plane y = 0, the floor's over x from −z and the wall's from x = 0 on, both over the
    /// triangle between: refused. Straight out of that plane, along −y, they are the floor and
    /// the wall continued: 2 · 400 + 2 · 20 · 10 = 1200 mm². Off the outer edges x = 20 of the
    /// floor and z = 20 of the wall (two chains) along (1, 0, 1), 10 long: 800 + 400.
    #[test]
    fn law_strips_of_one_chain_along_a_direction_that_cover_each_other_refused() {
        let side = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 20.0) }]], 0.0, 20.0).unwrap();
        let sheet = sewn_up(&floor(&FLOOR), &side);
        let front = [Vec3::new(10.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0)];
        let e = extend_surface(&sheet, &front, &law_along(Vec3::new(-1.0, 0.0, 1.0), ExtendLimit::Distance(10.0))).unwrap_err();
        assert!(e.to_string().contains("cross or cover each other"), "{e}");
        let out = extend_surface(&sheet, &front, &law_along(Vec3::new(0.0, -1.0, 0.0), ExtendLimit::Distance(10.0))).unwrap();
        assert!(rel(area(&out), 1200.0) < 1e-9, "{}", area(&out));
        let outer = [Vec3::new(20.0, 10.0, 0.0), Vec3::new(0.0, 10.0, 20.0)];
        let out = extend_surface(&sheet, &outer, &law_along(Vec3::new(1.0, 0.0, 1.0), ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(out.face_count(), 4);
        assert!(rel(area(&out), 1200.0) < 1e-9, "{}", area(&out));
    }

    /// An edge on a cylinder along the direction that turns back past it, not in a plane: the
    /// curve (12t − 20t², (12t − 20t²)² / 10, 10t), whose x turns back at t = 0.3, swept 10 along
    /// −y. Along z its strip would run up and back over itself: refused. Along +y the strip is
    /// the sheet's own sweep, 10 the other way, so the area doubles, though the edge as seen
    /// along y turns by atan 1.2 + atan 2.8 = 120.6°.
    #[test]
    fn a_law_strip_along_a_direction_its_edge_turns_past_refused() {
        // Degree 4: t is i/4, t² i(i − 1)/12, t³ 0, 0, 0, 1/4, 1 and t⁴ 0, 0, 0, 0, 1; with
        // y = 14.4t² − 48t³ + 40t⁴.
        let curve = [[0.0, 0.0, 0.0], [3.0, 0.0, 2.5], [8.0 / 3.0, 2.4, 5.0], [-1.0, -4.8, 7.5], [-8.0, 6.4, 10.0]];
        let points: Vec<Vec3> = [0.0, 10.0].iter().flat_map(|d| curve.iter().map(move |p| Vec3::new(p[0], p[1] - d, p[2]))).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let sheet = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([4, 1], knots, &points, &[1.0; 10]).unwrap()).unwrap();
        let at = [Vec3::new(1.0, 0.1, 5.0)];
        let e = extend_surface(&sheet, &at, &law_along(Vec3::Z, ExtendLimit::Distance(5.0))).unwrap_err();
        assert!(e.to_string().contains("fold back over itself"), "{e}");
        let out = extend_surface(&sheet, &at, &law_along(Vec3::Y, ExtendLimit::Distance(10.0))).unwrap();
        assert!(rel(area(&out), 2.0 * area(&sheet)) < 1e-6, "{} vs {}", area(&out), area(&sheet));
    }

    /// Up to a whole body, the slab whose bottom is z = 4: along +z off the adjacent edges x = 20
    /// and y = 20, two strips 4 high, 400 + 2 · 80 = 560 mm²; along (0.6, 0, 0.8) the strip off x = 20 is
    /// 5 long: 400 + 100 alone. At 30° with round corners both strips and the quarter
    /// cone are 8 long: 400 + 320 + π · 8 cos 30° · 8 / 4. The slab over the middle of the strips
    /// only (its bottom's plane extended) cuts them alike; the strips it cuts are 50 body sizes
    /// long, the cone's side rulings then ending at the cut nearer it than a five-hundredth of
    /// that, and the cone stays.
    #[test]
    fn law_strips_along_a_direction_and_with_round_corners_go_up_to_a_body() {
        let s = square20();
        let corner = [Vec3::new(20.0, 10.0, 0.0), Vec3::new(10.0, 20.0, 0.0)];
        let cone = 720.0 + PI * 16.0 * 30f64.to_radians().det_cos();
        for (lo, hi) in [(-20.0, 40.0), (8.0, 40.0)] {
            let slab = crate::box_solid(Vec3::new(lo, lo, 4.0), Vec3::new(hi, hi, 5.0)).unwrap();
            let to = ExtendLimit::UpToBody(&slab);
            let up = extend_surface(&s, &corner, &law_along(Vec3::Z, to)).unwrap();
            assert!(rel(area(&up), 560.0) < 1e-9, "{lo}: {}", area(&up));
            let lean = extend_surface(&s, &corner[..1], &law_along(Vec3::new(0.6, 0.0, 0.8), to)).unwrap();
            assert!(rel(area(&lean), 500.0) < 1e-9, "{lo}: {}", area(&lean));
            let round = extend_surface(&s, &corner, &law_round(30.0, to)).unwrap();
            assert_eq!(round.face_count(), 4, "{lo}");
            assert!(rel(area(&round), cone) < 1e-6, "{lo}: {} vs {cone}", area(&round));
        }
    }

    /// The round corner between two long edges, cut 4 mm up: the 2000 mm square's corner at 30° up
    /// to z = 4, by the plane, by a face on it and by a slab whose bottom it is, is 8 long:
    /// 4 000 000 + 2 · 2000 · 8 + π · 8 cos 30° · 8 / 4 = 4 032 043.531 mm², four faces. The cone
    /// stands on no picked edge, and its side rulings all lie within 0.002 of the size of the
    /// target.
    #[test]
    fn a_round_corner_off_long_edges_up_to_a_near_target_is_kept() {
        let l = 2000.0;
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(l, 0.0), Vec2::new(l, l), Vec2::new(0.0, l)]);
        let sheet = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
        let corner = [Vec3::new(l, l / 2.0, 0.0), Vec3::new(l / 2.0, l, 0.0)];
        let slab = crate::box_solid(Vec3::new(-20.0, -20.0, 4.0), Vec3::new(l + 40.0, l + 40.0, 5.0)).unwrap();
        let bottom = slab.face_at(Vec3::new(l / 2.0, l / 2.0, 4.0), 1e-6).unwrap();
        let (plane, face) =
            (SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 4.0), Vec3::Z).unwrap()), SplitTool::Face { body: &slab, face: bottom });
        let want = l * l + 2.0 * l * 8.0 + PI * 16.0 * 30f64.to_radians().det_cos();
        for (name, to) in [("plane", ExtendLimit::UpTo(&plane)), ("face", ExtendLimit::UpTo(&face)), ("body", ExtendLimit::UpToBody(&slab))] {
            let out = extend_surface(&sheet, &corner, &law_round(30.0, to)).unwrap();
            assert_eq!(out.face_count(), 4, "{name}");
            assert!((area(&out) - want).abs() < 1e-3, "{name}: {} vs {want}", area(&out));
        }
    }

    /// On a face narrower than the probe: off the top edge y = 20 of a plate 20 × 20 × 0.01, 0.005
    /// long, at −90° from the top, or straight down: on the side face, refused, and so is one 0.1
    /// long, past the side face. At 90° it stands up off the plate, 20 × 0.005 = 0.1 mm²; at −89°
    /// it leaves the side face, the same area, its far edge 0.005 sin 1° = 8.7e-5 off it, over
    /// four times the plate's tolerance (2e-5).
    #[test]
    fn a_law_strip_on_a_face_narrower_than_the_probe_refused() {
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 0.01)).unwrap();
        let at = [Vec3::new(10.0, 20.0, 0.01)];
        let top = Some(Vec3::new(10.0, 10.0, 0.01));
        let short = ExtendLimit::Distance(0.005);
        for opts in [law_from(-90.0, short, top), law_along(Vec3::new(0.0, 0.0, -1.0), short), law_from(-90.0, ExtendLimit::Distance(0.1), top)] {
            let e = extend_surface_noted(&plate, &at, &opts).unwrap_err();
            assert!(e.to_string().contains("would lie on a face"), "{e}");
        }
        for deg in [90.0, -89.0] {
            let (out, _) = extend_surface_noted(&plate, &at, &law_from(deg, short, top)).unwrap();
            assert!(rel(area(&out), 0.1) < 1e-6, "{deg}: {}", area(&out));
        }
    }

    /// The strip asked of a body is halved from 1 long while it lies on it: one that lies there only
    /// past 0.3 is clear at 0.25, one that always does lies at the last of the halvings (1/256) or
    /// at the last length twice its half's clearance (0.5, the tolerance 0.05: 0.25 is under
    /// 8 · 0.05). One that never builds lies on nothing.
    #[test]
    fn a_strip_lies_on_the_body_only_if_it_does_however_short() {
        let built = |_: f64| Ok(square());
        let asked = |tol: f64, past: f64| lies_however_short(1.0, tol, true, built, |_, r| Ok(r > past)).unwrap();
        assert_eq!(asked(1e-9, 0.3), (false, 0.25));
        assert_eq!(asked(1e-9, 0.0), (true, 1.0 / 256.0));
        assert_eq!(asked(0.05, 0.0), (true, 0.5));
        let never = lies_however_short(1.0, 1e-9, true, |_| Err(two_edges()), |_, _| Ok(true)).unwrap();
        assert_eq!(never, (false, 1.0 / 256.0));
        // One that builds only up to 0.3 lies on the body only where shorter strips stand for it.
        let short = |r: f64| if r > 0.3 { Err(two_edges()) } else { Ok(square()) };
        assert_eq!(lies_however_short(1.0, 1e-9, true, short, |_, _| Ok(true)).unwrap(), (true, 1.0 / 256.0));
        assert_eq!(lies_however_short(1.0, 1e-9, false, short, |_, _| Ok(true)).unwrap(), (false, 1.0));
        // Work stopped, or a defect, while a strip is built is that, no answer about the body.
        for e in [KernelError::Stopped("extend: cancelled".into()), KernelError::Internal("extend".into())] {
            let halted = lies_however_short(1.0, 1e-9, true, |r| if r < 1.0 { Err(e.clone()) } else { Ok(square()) }, |_, _| Ok(true));
            assert_eq!(halted.unwrap_err(), e);
        }
    }

    /// The issue's fixed direction: 10 mm along +Z off the adjacent edges x = 20 and y = 20, two
    /// upright strips of 20 × 10 meeting at the corner: 400 + 200 + 200 = 800 mm², the square's
    /// own outline, 10 high. The direction's length is not read, nor is an angle beside it. Up to z = 7: 680. On a curve: the
    /// half cylinder's top rim (radius 10, 20 high) up by 5 is the cylinder on, 10π · 25.
    #[test]
    fn law_strips_along_a_direction() {
        let s = square20();
        let corner = [Vec3::new(20.0, 10.0, 0.0), Vec3::new(10.0, 20.0, 0.0)];
        for (up, angle) in [(Vec3::Z, 0.0), (Vec3::new(0.0, 0.0, 3.0), f64::NAN)] {
            let out = extend_surface(&s, &corner, &ExtendOptions { angle, ..law_along(up, ExtendLimit::Distance(10.0)) }).unwrap();
            assert_eq!(out.face_count(), 3);
            assert!(rel(area(&out), 800.0) < 1e-9, "{}", area(&out));
            let bb = measure(&out).unwrap().bbox;
            assert!((bb.max - Vec3::new(20.0, 20.0, 10.0)).len() < 1e-9 && bb.min.len() < 1e-9, "{bb:?}");
        }
        let z7 = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 7.0), Vec3::Z).unwrap());
        let out = extend_surface(&s, &corner, &law_along(Vec3::Z, ExtendLimit::UpTo(&z7))).unwrap();
        assert!(rel(area(&out), 680.0) < 1e-9, "{}", area(&out));
        let c = cylinder_strip(PI);
        let out = extend_surface(&c, &[Vec3::new(0.0, 10.0, 20.0)], &law_along(Vec3::Z, ExtendLimit::Distance(5.0))).unwrap();
        assert!(rel(area(&out), 250.0 * PI) < 1e-3, "{}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 25.0).abs() < 1e-9);
    }

    /// A direction back into the sheet is refused: along the floor (the strip would lie on it);
    /// along (0, 1, 0.1) from the floor's front edge into the wall on its back edge, 30 long, which
    /// it crosses at z = 2. 10 long it ends short of the wall: 400 + 200 + 20 · 10 = 800 mm². So is
    /// a direction along a picked edge, one of no length or not finite, one in the plane of a rim
    /// that turns back along it (the half circle, along its tangent a quarter of the way round),
    /// and one given with another mode, as round corners are.
    #[test]
    fn law_strips_along_a_direction_refused() {
        let sheet = sewn_up(&floor(&FLOOR), &wall(0.0, 20.0));
        let front = [Vec3::new(10.0, 0.0, 0.0)];
        let into = |v: Vec3, d: f64| extend_surface(&sheet, &front, &law_along(v, ExtendLimit::Distance(d)));
        let lean = Vec3::new(0.0, 1.0, 0.1);
        for (v, d, why) in [
            (Vec3::Y, 10.0, "would lie on a face"),
            (lean, 30.0, "would cross the surface's face at"),
            (Vec3::X, 10.0, "run along an edge"),
            (Vec3::ZERO, 10.0, "has no length"),
            (Vec3::new(0.0, f64::NAN, 1.0), 10.0, "not finite"),
        ] {
            let e = into(v, d).unwrap_err();
            assert!(e.to_string().contains(why), "{v}: {e}");
        }
        let out = into(lean, 10.0).unwrap();
        assert!(rel(area(&out), 800.0) < 1e-9, "{}", area(&out));

        let c = cylinder_strip(PI);
        let e = extend_surface(&c, &[Vec3::new(0.0, 10.0, 20.0)], &law_along(Vec3::new(-1.0, 1.0, 0.0), ExtendLimit::Distance(5.0))).unwrap_err();
        assert!(e.to_string().contains("fold back over itself"), "{e}");
        // A quarter of the rim ends along the direction, where a ruling would run along the rim:
        // refused, as Ruled Surface refuses it.
        let along_x = law_along(Vec3::X, ExtendLimit::Distance(5.0));
        let rim = |sweep: f64| [Vec3::new(10.0 * (sweep / 2.0).det_cos(), 10.0 * (sweep / 2.0).det_sin(), 20.0)];
        let e = extend_surface(&cylinder_strip(PI / 2.0), &rim(PI / 2.0), &along_x).unwrap_err();
        assert!(e.to_string().contains("run along an edge"), "{e}");
        // 80° of it stops short of that: the strip covers 5 times its rise of 10 sin 80°.
        let sweep = 80f64.to_radians();
        let out = extend_surface(&cylinder_strip(sweep), &rim(sweep), &along_x).unwrap();
        let want = 200.0 * sweep + 50.0 * sweep.det_sin();
        assert!(rel(area(&out), want) < 1e-3, "{} not {want}", area(&out)); // (measured on meshes)
        // The strips meet at every corner along a direction: nothing to round.
        let e =
            extend_surface(&square20(), &OPPOSITE, &ExtendOptions { corners: RuledCorners::Round, ..law_along(Vec3::Z, ExtendLimit::Distance(5.0)) })
                .unwrap_err();
        assert!(e.to_string().contains("no corner to round"), "{e}");
        for opts in [
            ExtendOptions { direction: Some(Vec3::Z), ..natural(5.0) },
            ExtendOptions { corners: RuledCorners::Round, ..with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true) },
        ] {
            let e = extend_surface(&square20(), &OPPOSITE, &opts).unwrap_err();
            assert!(e.to_string().contains("belong to an Angle extension"), "{e}");
        }
    }

    /// The sheet 0.5 wide below the edge C(t) = (t² − 1, t³ − t, t), t from −1.5 to 1.5: seen along
    /// z the edge passes (0, 0) at t = −1 and again at t = 1, 2 higher. And a point of the edge.
    fn below_a_loop() -> (Body, Vec3) {
        let edge = [(1.25, -1.875, -1.5), (-1.75, 3.875, -0.5), (-1.75, -3.875, 0.5), (1.25, 1.875, 1.5)];
        let net: Vec<Vec3> = [-0.5, 0.0].iter().flat_map(|up| edge.map(|(x, y, z)| Vec3::new(x, y, z + up))).collect();
        let knots = [vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        (crate::nurbs_sheet(&NurbsSurface::new([3, 1], knots, &net, &[1.0; 8]).unwrap()).unwrap(), Vec3::new(-1.0, 0.0, 0.0))
    }

    /// Along z off [`below_a_loop`] the strip stands on the sheet, each 1 of it twice the sheet's
    /// 0.5. 1 long it ends below the edge's second pass: it is built, and with the sheet has three
    /// times the sheet's area. 3 long it runs through its own edge at (0, 0, 1), and so it does up to
    /// a level plane over the whole edge, at z = 1.6, and up to one leaning over it: refused.
    #[test]
    fn a_strip_along_a_direction_that_crosses_itself_is_refused() {
        let (sheet, at) = below_a_loop();
        let along = |limit: ExtendLimit| extend_surface(&sheet, &[at], &law_along(Vec3::Z, limit));
        let out = along(ExtendLimit::Distance(1.0)).unwrap();
        assert!(rel(area(&out), 3.0 * area(&sheet)) < 1e-6, "{} of {}", area(&out), area(&sheet));
        let why = "would cross or cover itself";
        let e = along(ExtendLimit::Distance(3.0)).unwrap_err();
        assert!(e.to_string().contains(why), "{e}");
        for normal in [Vec3::Z, Vec3::new(-0.9, 0.0, 1.0)] {
            let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(-1.0, 0.0, 1.6), normal).unwrap());
            let e = along(ExtendLimit::UpTo(&tool)).unwrap_err();
            assert!(e.to_string().contains(why), "{normal}: {e}");
        }
    }

    /// An edge the search for a crossing gives up on is refused in words of its own, not built: the
    /// square's strip, asked with a zigzag of 1,000 strokes, 15 long and 0.01 apart, in the place of
    /// its edge. With 100 strokes the search comes to its end, and nothing is refused.
    #[test]
    fn an_angle_strip_whose_edge_cannot_be_checked_is_refused() {
        let sheet = square20();
        let (_, e) = nearest_record_edge(sheet.record(), OPPOSITE[0], 1e-6).unwrap();
        let chain = Chain { at: vec![OPPOSITE[0]], edges: BTreeSet::from([e]) };
        let strip = extend_surface(&sheet, &OPPOSITE[..1], &law_along(Vec3::Z, ExtendLimit::Distance(5.0))).unwrap();
        let asked = |strokes: u32| {
            let at = |i: u32| {
                let (x, y) = (f64::from(i % 2) * 15.0, f64::from(i) * 0.01);
                [0.8 * x - 0.6 * y, 0.6 * x + 0.8 * y, 0.0]
            };
            let mut record = sheet.record().clone();
            let edge = &mut record.edges[e];
            edge.curve = brep::Curve::Polyline { points: (0..=strokes).map(at).collect() };
            edge.nurbs = None;
            edge.interval = [0.0, f64::from(strokes)];
            passes_no_place_twice(&sheet, &record, &chain, &strip, Vec3::Z, Some(5.0))
        };
        asked(100).unwrap();
        let e = asked(1000).unwrap_err().to_string();
        assert!(e.contains("could not be checked for crossing itself"), "{e}");
    }

    /// Whether a strip whose length is not told reaches its edge again is read on the strip: one 1
    /// long off [`below_a_loop`] ends 1 below the upper place, one 3 long passes it.
    #[test]
    fn a_strip_reaches_the_place_its_edge_comes_back_to_or_ends_below_it() {
        let (sheet, at) = below_a_loop();
        let (_, e) = nearest_record_edge(sheet.record(), at, 1e-6).unwrap();
        let places = [[[0.0, 0.0, -1.0], [0.0, 0.0, 1.0]]];
        for (distance, reached) in [(1.0, 0), (1.9, 0), (3.0, 1)] {
            let rule =
                Ruled { distance, mode: RuledMode::Direction(Vec3::Z), flip: false, corners: RuledCorners::Mitre, face: None, chain_side: None };
            let strip = crate::ruled_surface(&sheet, &[at], &rule).unwrap();
            assert_eq!(reached_from_below(&sheet, &strip, e, &places, 1e-6).unwrap().len(), reached, "{distance}");
        }
    }

    /// Off a solid's edges the strips of several chains are one new body: the 20 mm box's opposite
    /// top edges x = 20 and x = 0, 10 long at 0°. The top is beside both, so it is the face both
    /// leave by default, whichever face of each edge comes first: level strips from x = −10 to 30
    /// at z = 20, 2 · 200 = 400 mm², two faces. A reference face must lie beside each chain: the
    /// top is not beside the bottom edge. Rounded at the top's corner: 2 · 200 + 25π. Along
    /// (1, 0, 1), off the top edge x = 20: 200 mm².
    #[test]
    fn law_strips_of_several_chains_off_a_solid() {
        let b = cube20();
        let tops = [Vec3::new(20.0, 10.0, 20.0), Vec3::new(0.0, 10.0, 20.0)];
        let (out, notes) = extend_surface_noted(&b, &tops, &law(0.0, ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert_eq!(out.face_count(), 2);
        assert!(rel(area(&out), 400.0) < 1e-9, "{}", area(&out));
        let bb = measure(&out).unwrap().bbox;
        assert!((bb.min - Vec3::new(-10.0, 0.0, 20.0)).len() < 1e-9 && (bb.max - Vec3::new(30.0, 20.0, 20.0)).len() < 1e-9, "{bb:?}");
        assert!(out.history().is_some());

        let mixed = [tops[0], Vec3::new(0.0, 10.0, 0.0)];
        let e = extend_surface_noted(&b, &mixed, &law_from(0.0, ExtendLimit::Distance(10.0), Some(Vec3::new(10.0, 10.0, 20.0)))).unwrap_err();
        assert!(e.to_string().contains("beside the picked edges") && e.to_string().contains("the strip off the edges at"), "{e}");

        let corner = [tops[0], Vec3::new(10.0, 20.0, 20.0)];
        let (out, _) = extend_surface_noted(&b, &corner, &law_round(0.0, ExtendLimit::Distance(10.0))).unwrap();
        assert!(rel(area(&out), 400.0 + 25.0 * PI) < 1e-6, "{}", area(&out));
        // Along a direction the face makes no difference: nothing is said of it.
        let (out, notes) = extend_surface_noted(&b, &tops[..1], &law_along(Vec3::new(1.0, 0.0, 1.0), ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
    }

    /// Refused: an angle at or past ±90° or not finite; a strip folding over itself (the cylinder
    /// strip's top arc leaning 60° in, 15 long: 13 mm in at a radius of 10); a target the strip
    /// never reaches (behind the edge, or parallel to the strip); up to a whole body or back to the
    /// bounds; hole edges, as the other modes; and, by [`extend_surface`], a solid's edge, whose
    /// strip stands alone as a new body ([`extend_surface_noted`] builds it).
    #[test]
    fn law_extensions_refused() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for deg in [120.0, -91.0, f64::NAN, f64::INFINITY] {
            assert!(extend_surface(&s, &at, &law(deg, ExtendLimit::Distance(5.0))).is_err(), "{deg}");
        }
        // A right angle either way is the perpendicular strip.
        for deg in [89.0, 90.0, -90.0] {
            assert!(extend_surface(&s, &at, &law(deg, ExtendLimit::Distance(5.0))).is_ok(), "{deg}");
        }
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::Distance(15.0))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
        assert!(extend_surface(&c, &top, &law(-60.0, ExtendLimit::Distance(5.0))).is_ok());
        let behind = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&behind))).unwrap_err();
        assert!(e.to_string().contains("never reaches"), "{e}");
        let level = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 3.0), Vec3::Z).unwrap());
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&level))).unwrap_err();
        assert!(e.to_string().contains("never reaches"), "{e}");
        // Up to a whole body a law extension is taken now (the box from x = 20, past the edge's
        // whole length: 100 + 10 × 10); back to the bounds it is still refused.
        let b = crate::box_solid(Vec3::new(20.0, -5.0, -5.0), Vec3::new(30.0, 15.0, 5.0)).unwrap();
        let out = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpToBody(&b))).unwrap();
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        assert!(extend_surface(&s, &at, &law(0.0, ExtendLimit::Bounds)).is_err());
        let solid = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let e = extend_surface(&solid, &[Vec3::new(10.0, 5.0, 10.0)], &law(0.0, ExtendLimit::Distance(1.0))).unwrap_err();
        assert!(e.to_string().contains("new body"), "{e}");
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0).reversed()],
        };
        let holed = patch_region(&Plane::XY, &r).unwrap();
        let e = extend_surface(&holed, &[Vec3::new(13.0, 10.0, 0.0)], &law(0.0, ExtendLimit::Distance(1.0))).unwrap_err();
        assert!(e.to_string().contains("hole"), "{e}");
    }

    // ---- Law off edges between two faces (#35407) ---------------------------------------------

    /// The 20 mm box from the origin, the issue's solid.
    fn cube20() -> Body {
        crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap()
    }

    /// A law extension of `body` with the reference face at `face`.
    fn law_from(angle_deg: f64, limit: ExtendLimit, face: Option<Vec3>) -> ExtendOptions {
        ExtendOptions { face, ..law(angle_deg, limit) }
    }

    /// The top face the reference and -90° on the box's top back edge (y = z = 20) lays the strip
    /// down the back face (y = 20): refused by a distance and up to a plane (z = 14 + 0.4x) alike,
    /// whose stop could not tell the strip's far edge from the box's. +90° stands it up off the
    /// box (the back face continued, 20 × 10 = 200 mm²); a strip off it shorter than the tolerance
    /// (0.0003 tangent off the top) is not taken for one on the box.
    #[test]
    fn a_law_strip_along_a_face_of_its_own_body_refused() {
        let b = cube20();
        let at = [Vec3::new(10.0, 20.0, 20.0)];
        let top = Some(Vec3::new(10.0, 10.0, 20.0));
        let tilted = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 14.0), Vec3::new(-0.4, 0.0, 1.0)).unwrap());
        for limit in [ExtendLimit::Distance(10.0), ExtendLimit::UpTo(&tilted)] {
            let e = extend_surface_noted(&b, &at, &law_from(-90.0, limit, top)).unwrap_err();
            assert!(e.to_string().contains("would lie on a face of the body"), "{e}");
        }
        let (out, _) = extend_surface_noted(&b, &at, &law_from(90.0, ExtendLimit::Distance(10.0), top)).unwrap();
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        assert!(has_vertex(&out, Vec3::new(0.0, 20.0, 30.0), 1e-6));
        // A strip shorter than the tolerance, tangent off the top: the probe keeps its own length,
        // so it is never taken for one on the box (SMLib's stitch refuses a strip 0.0003 long for
        // its own reasons, which are not this check's).
        let edges = edges_at(b.record(), b.size(), &at).unwrap();
        let picks = law_chains(b.record(), &at, &edges).unwrap();
        let rule = law_rulings(&law_from(0.0, ExtendLimit::Distance(1.0), top)).unwrap();
        off_the_body(&b, &picks, &picks.chains[0], &rule, |_, _| 3e-4, None).unwrap();
        if let Err(e) = extend_surface_noted(&b, &at, &law_from(0.0, ExtendLimit::Distance(3e-4), top)) {
            assert!(!e.to_string().contains("would lie on a face of the body"), "{e}");
        }
    }

    /// A floor 20 wide (z = 0, y 0…20) with a wall 10 tall at y = 20, and a shelf in the floor's
    /// plane past a gap (y 20.4…22), hung from the wall's top. A strip tangent off the floor over
    /// their edge clears the shelf at 0.1 long (20 × 0.1 = 2 mm²) and up to y = 20.2 (4 mm²),
    /// though a longer one would run over it: it builds. One turned onto the wall is a copy of
    /// it: still refused.
    #[test]
    fn a_law_strip_that_stops_short_of_a_face_farther_off_is_not_refused() {
        let path = [[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [20.4, 10.0], [20.4, 0.0], [22.0, 0.0]].map(|p| Vec2::new(p[0], p[1]));
        let segs: Vec<Seg2> = path.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
        let b = crate::extrude_sheet(&Plane::YZ, &[segs], 0.0, 20.0).unwrap();
        assert_eq!(b.face_count(), 5);
        let at = [Vec3::new(10.0, 20.0, 0.0)];
        let floor = Some(Vec3::new(10.0, 10.0, 0.0));
        let near = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 20.2, 0.0), Vec3::Y).unwrap());
        for (limit, want) in [(ExtendLimit::Distance(0.1), 2.0), (ExtendLimit::UpTo(&near), 4.0)] {
            let (out, _) = extend_surface_noted(&b, &at, &law_from(0.0, limit, floor)).unwrap();
            assert!(rel(area(&out), want) < 1e-9, "{} not {want}", area(&out));
        }
        let turned = [-90.0, 90.0].map(|a| extend_surface_noted(&b, &at, &law_from(a, ExtendLimit::Distance(0.1), floor)));
        let refused = turned.iter().filter(|r| r.as_ref().is_err_and(|e| e.to_string().contains("would lie on a face of the body"))).count();
        assert_eq!((refused, turned.iter().filter(|r| r.is_ok()).count()), (1, 1));
    }

    /// A box from the origin with its long top edge at its greatest x rounded.
    fn rounded_box(size: Vec3, radius: f64) -> Body {
        let b = crate::box_solid(Vec3::ZERO, size).unwrap();
        crate::fillet(&b, &[Vec3::new(size.x, size.y / 2.0, size.z)], radius).unwrap()
    }

    /// A wall 12 tall (y = 0, x 0…`width`) going over into a quarter round of `radius` that bends
    /// toward +y from z = 12 on: a sheet of two faces, tangent at y = 0, z = 12.
    fn wall_into_arc(width: f64, radius: f64) -> Body {
        let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 12.0) };
        let arc = Seg2::Arc { center: Vec2::new(radius, 12.0), radius, start: PI, sweep: -FRAC_PI_2 };
        let b = crate::extrude_sheet(&Plane::YZ, &[vec![line, arc]], 0.0, width).unwrap();
        assert_eq!(b.face_count(), 2);
        b
    }

    fn on_the_body(r: Result<(Body, Vec<ExtendNote>)>) -> bool {
        r.is_err_and(|e| e.to_string().contains("would lie on a face of the body"))
    }

    /// Where a round meets the top face it leaves, the strip off the top at 0° goes straight on
    /// while the round falls away below it, by d² / 2R: no copy of it, whatever the sizes. Its
    /// area is the box's width times the length (the reported box: 34.58 × 15.16 = 524.23), also
    /// 0.1 long (off the round by 0.0003 only) and up to a plane that far on.
    #[test]
    fn a_law_strip_straight_on_where_a_round_falls_away_is_built() {
        for (x, y, z, radius, d) in [
            (37.89, 34.58, 24.36, 20.14, 15.16),
            (37.89, 34.58, 24.36, 20.14, 0.1),
            (20.0, 20.0, 20.0, 5.0, 10.0),
            (60.0, 25.0, 30.0, 18.0, 7.0),
            (100.0, 60.0, 40.0, 12.0, 30.0),
            (200.0, 150.0, 50.0, 45.0, 80.0),
            (31.0, 47.0, 29.0, 27.0, 3.0),
        ] {
            let b = rounded_box(Vec3::new(x, y, z), radius);
            let at = [Vec3::new(x - radius, y / 2.0, z)];
            let top = Some(Vec3::new((x - radius) / 2.0, y / 2.0, z));
            let to = SplitTool::Plane(Plane::from_normal(Vec3::new(x - radius + d, 0.0, 0.0), Vec3::X).unwrap());
            for limit in [ExtendLimit::Distance(d), ExtendLimit::UpTo(&to)] {
                let (out, _) = extend_surface_noted(&b, &at, &law_from(0.0, limit, top)).unwrap();
                assert!(rel(area(&out), y * d) < 1e-9, "{x} x {y} x {z}, radius {radius}: {} not {}", area(&out), y * d);
                assert!(has_vertex(&out, Vec3::new(x - radius + d, 0.0, z), 1e-6));
            }
        }
    }

    /// A flat wall going over into an arc, off the wall at 0° and a few degrees either side: the
    /// strip is a plane rectangle, the sheet's width times its length, its far edge at
    /// 12 + d cos θ, however large the arc.
    #[test]
    fn a_law_strip_off_a_wall_going_over_into_an_arc_is_built() {
        for (width, radius, d) in [(20.0, 8.0, 10.0), (35.0, 25.0, 12.0), (17.0, 60.0, 9.0), (50.0, 140.0, 25.0)] {
            let b = wall_into_arc(width, radius);
            let at = [Vec3::new(width / 2.0, 0.0, 12.0)];
            let wall = Some(Vec3::new(width / 2.0, 0.0, 6.0));
            for deg in [0.0f64, 0.5, 1.0, 3.0, -0.5, -1.0, -3.0] {
                let (out, _) = extend_surface_noted(&b, &at, &law_from(deg, ExtendLimit::Distance(d), wall)).unwrap();
                assert!(rel(area(&out), width * d) < 1e-9, "radius {radius}, {deg}°: {} not {}", area(&out), width * d);
                let top = measure(&out).unwrap().bbox.max.z;
                assert!((top - 12.0 - d * deg.to_radians().det_cos()).abs() < 1e-6, "radius {radius}, {deg}°: {top}");
            }
        }
    }

    /// Strips that do lie on the face across their edge stay refused, however short, and also
    /// longer than that face: down a box's side (20 tall), down a cylinder's wall from its top
    /// disc, back down the wall from the arc it goes over into (12 tall), and off two edges of a
    /// rounded box's top where only the one at the flat end is a copy (the other stands inside the
    /// box, square to the top).
    #[test]
    fn a_law_strip_that_is_a_copy_of_a_face_is_refused_however_long() {
        let refused = |b: &Body, at: &[Vec3], face: Vec3, deg: f64, lengths: &[f64]| {
            for d in lengths {
                assert!(on_the_body(extend_surface_noted(b, at, &law_from(deg, ExtendLimit::Distance(*d), Some(face)))), "{deg}°, {d}");
            }
        };
        refused(&cube20(), &[Vec3::new(10.0, 20.0, 20.0)], Vec3::new(10.0, 10.0, 20.0), -90.0, &[0.5, 10.0, 25.0, 300.0]);
        let can = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        refused(&can, &[Vec3::new(10.0, 0.0, 20.0)], Vec3::new(0.0, 0.0, 20.0), -90.0, &[0.5, 10.0, 30.0]);
        let on_arc = Vec3::new(10.0, 25.0 - 25.0 * FRAC_PI_4.det_cos(), 12.0 + 25.0 * FRAC_PI_4.det_sin());
        refused(&wall_into_arc(20.0, 25.0), &[Vec3::new(10.0, 0.0, 12.0)], on_arc, 0.0, &[0.5, 5.0, 20.0]);
        let b = rounded_box(Vec3::new(40.0, 30.0, 24.0), 20.0);
        refused(&b, &[Vec3::new(10.0, 0.0, 24.0), Vec3::new(20.0, 15.0, 24.0)], Vec3::new(10.0, 15.0, 24.0), -90.0, &[5.0]);
    }

    /// A floor with a wall of one spline face on its back edge: flat (y = 20) to z = 10, then
    /// y = 20 + 5t², z = 10 + 10t. Up the wall 6 or 10 the strip is a copy of it, by a distance or
    /// up to a plane; 18 long it has left the wall (3.2 off it) and is built, 20 × 18 = 360. On a
    /// wall that starts with no curvature at the edge (y = 20 + 5 (z / 20)³), 15 long: 300.
    #[test]
    fn a_law_strip_up_a_face_that_bends_away_later() {
        let wall = |knots: Vec<f64>, degree: usize, rows: &[[f64; 2]]| {
            let points: Vec<Vec3> = rows.iter().flat_map(|r| [Vec3::new(0.0, r[0], r[1]), Vec3::new(20.0, r[0], r[1])]).collect();
            let s = NurbsSurface::new([1, degree], [vec![0.0, 0.0, 1.0, 1.0], knots], &points, &vec![1.0; points.len()]).unwrap();
            sewn_up(&floor(&FLOOR), &crate::surfaces::tensor_sheet(&s).unwrap())
        };
        let at = [Vec3::new(10.0, 20.0, 0.0)];
        // Which way is up from the floor depends on its normal.
        let up = |b: &Body, limit: ExtendLimit| {
            let f = crate::surfaces::nearest_face(b, Vec3::new(10.0, 10.0, 0.0)).unwrap();
            let n = b.face_normal_at(f, Vec3::new(10.0, 10.0, 0.0)).unwrap().unwrap();
            extend_surface_noted(b, &at, &law_from(90.0 * n.z.signum(), limit, Some(Vec3::new(10.0, 10.0, 0.0))))
        };
        let level = |z: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, z), Vec3::Z).unwrap());
        let bent = wall(vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0], 2, &[[20.0, 0.0], [20.0, 5.0], [20.0, 10.0], [20.0, 15.0], [25.0, 20.0]]);
        for z in [6.0, 10.0] {
            assert!(on_the_body(up(&bent, ExtendLimit::Distance(z))), "{z}");
            assert!(on_the_body(up(&bent, ExtendLimit::UpTo(&level(z)))), "up to {z}");
        }
        let third = 20.0 / 3.0;
        let eased = wall(vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], 3, &[[20.0, 0.0], [20.0, third], [20.0, 2.0 * third], [25.0, 20.0]]);
        for (b, z) in [(&bent, 18.0), (&eased, 15.0)] {
            for limit in [ExtendLimit::Distance(z), ExtendLimit::UpTo(&level(z))] {
                let (out, _) = up(b, limit).unwrap();
                assert!(rel(area(&out), 20.0 * z) < 1e-9, "{} not {}", area(&out), 20.0 * z);
                assert!(has_vertex(&out, Vec3::new(20.0, 20.0, z), 1e-6));
            }
        }
    }

    /// Up a wall of one spline face, 20 tall, that is flat (y = 20) but for a smooth bump from
    /// z = 4.4 to 6, 0.67 high: 16 long the strip leaves the wall at the bump, between the points
    /// 2 apart it is read at, and is built, 20 × 16 = 320. 4 long it is a copy of the flat part.
    #[test]
    fn a_law_strip_up_a_wall_with_a_bump_is_built() {
        let knots: Vec<f64> = [0.0; 3].into_iter().chain((0..=50).map(|k| f64::from(k) * 0.4)).chain([20.0; 3]).collect();
        let rows = (0..knots.len() - 4).map(|i| [if i == 14 { 21.0 } else { 20.0 }, (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0]);
        let points: Vec<Vec3> = rows.flat_map(|[y, z]| [Vec3::new(0.0, y, z), Vec3::new(20.0, y, z)]).collect();
        let s = NurbsSurface::new([1, 3], [vec![0.0, 0.0, 1.0, 1.0], knots], &points, &vec![1.0; points.len()]).unwrap();
        let b = sewn_up(&floor(&FLOOR), &crate::surfaces::tensor_sheet(&s).unwrap());
        let on_floor = Vec3::new(10.0, 10.0, 0.0);
        let f = crate::surfaces::nearest_face(&b, on_floor).unwrap();
        let deg = 90.0 * b.face_normal_at(f, on_floor).unwrap().unwrap().z.signum();
        let up = |d: f64| extend_surface_noted(&b, &[Vec3::new(10.0, 20.0, 0.0)], &law_from(deg, ExtendLimit::Distance(d), Some(on_floor)));
        let (out, _) = up(16.0).unwrap();
        assert!(rel(area(&out), 320.0) < 1e-9, "{}", area(&out));
        assert!(on_the_body(up(4.0)));
    }

    /// The reported box at a hundredth and a hundred times its size, and 25 m from the origin:
    /// the strip off its round is built (its area by the square of the scale), and the one down
    /// its flat end is still refused.
    #[test]
    fn the_check_for_a_copy_goes_with_the_size_and_place_of_the_body() {
        for (k, from) in [(0.01, Vec3::ZERO), (100.0, Vec3::ZERO), (1.0, Vec3::new(2e4, -1.5e4, 5e3))] {
            let (size, radius, d) = (Vec3::new(37.89, 34.58, 24.36) * k, 20.14 * k, 15.16 * k);
            let b = crate::box_solid(from, from + size).unwrap();
            let b = crate::fillet(&b, &[from + Vec3::new(size.x, size.y / 2.0, size.z)], radius).unwrap();
            let top = Some(from + Vec3::new((size.x - radius) / 2.0, size.y / 2.0, size.z));
            let at = [from + Vec3::new(size.x - radius, size.y / 2.0, size.z)];
            let (out, _) = extend_surface_noted(&b, &at, &law_from(0.0, ExtendLimit::Distance(d), top)).unwrap();
            assert!(rel(area(&out), 524.2328 * k * k) < 1e-6, "x{k} at {from}: {}", area(&out));
            let end = [from + Vec3::new((size.x - radius) / 2.0, 0.0, size.z)];
            assert!(on_the_body(extend_surface_noted(&b, &end, &law_from(-90.0, ExtendLimit::Distance(d), top))), "x{k} at {from}");
        }
    }

    /// A law extension along `v` with the reference face at `face`.
    fn along_from(v: Vec3, limit: ExtendLimit, face: Vec3) -> ExtendOptions {
        ExtendOptions { face: Some(face), ..law_along(v, limit) }
    }

    /// The same smooth bends along a fixed direction, whichever face beside the edge is named: the
    /// reported box straight on from its top (+x) where its round starts, and straight up from the
    /// side where the round ends (34.58 × 15.16 = 524.23 both), and a wall going over into an arc
    /// straight up (its width times the length). By a distance, 0.1 long too, and up to a plane.
    #[test]
    fn a_strip_along_a_direction_off_a_smooth_bend_is_built() {
        let (x, y, z, r) = (37.89, 34.58, 24.36, 20.14);
        let b = rounded_box(Vec3::new(x, y, z), r);
        let on_round = Vec3::new(x - r + r * FRAC_PI_4.det_sin(), y / 2.0, z - r + r * FRAC_PI_4.det_cos());
        let (top, side) = (Vec3::new(5.0, y / 2.0, z), Vec3::new(x, y / 2.0, 2.0));
        let (width, radius) = (20.0, 25.0);
        let wall = wall_into_arc(width, radius);
        let on_arc = Vec3::new(width / 2.0, radius * (1.0 - FRAC_PI_4.det_cos()), 12.0 + radius * FRAC_PI_4.det_sin());
        for (b, at, v, faces, w) in [
            (&b, Vec3::new(x - r, y / 2.0, z), Vec3::X, [top, on_round], y),
            (&b, Vec3::new(x, y / 2.0, z - r), Vec3::Z, [side, on_round], y),
            (&wall, Vec3::new(width / 2.0, 0.0, 12.0), Vec3::Z, [Vec3::new(width / 2.0, 0.0, 6.0), on_arc], width),
        ] {
            for (face, d) in faces.into_iter().flat_map(|f| [15.16, 3.0, 0.1].map(|d| (f, d))) {
                let to = SplitTool::Plane(Plane::from_normal(at + v * d, v).unwrap());
                for limit in [ExtendLimit::Distance(d), ExtendLimit::UpTo(&to)] {
                    let (out, _) = extend_surface_noted(b, &[at], &along_from(v, limit, face)).unwrap_or_else(|e| panic!("{at} along {v}, {d}: {e}"));
                    assert!(rel(area(&out), w * d) < 1e-9, "{at} along {v}, {d}: {} not {}", area(&out), w * d);
                }
            }
        }
    }

    /// Along a direction a strip may be a copy of either face beside its edge, the one it leaves as
    /// well as the one across, whichever of them is named or none: back along a box's top, down its
    /// side, down a cylinder's wall, back along the top a round starts from and down the wall an arc
    /// starts from. Refused, also longer than that face, and up to a plane 5 on.
    #[test]
    fn a_strip_along_a_direction_back_along_a_face_beside_it_is_refused() {
        let cube = cube20();
        let can = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let round = rounded_box(Vec3::new(40.0, 30.0, 24.0), 20.0);
        let wall = wall_into_arc(20.0, 25.0);
        let (edge, top, back) = (Vec3::new(10.0, 20.0, 20.0), Vec3::new(10.0, 10.0, 20.0), Vec3::new(10.0, 20.0, 10.0));
        let sin = FRAC_PI_4.det_sin();
        for (b, at, v, faces) in [
            (&cube, edge, -Vec3::Y, [top, back]),
            (&cube, edge, -Vec3::Z, [top, back]),
            (&can, Vec3::new(10.0, 0.0, 20.0), -Vec3::Z, [Vec3::new(0.0, 0.0, 20.0), Vec3::new(10.0 * sin, 10.0 * sin, 10.0)]),
            (&round, Vec3::new(20.0, 15.0, 24.0), -Vec3::X, [Vec3::new(10.0, 15.0, 24.0), Vec3::new(20.0 + 20.0 * sin, 15.0, 4.0 + 20.0 * sin)]),
            (&wall, Vec3::new(10.0, 0.0, 12.0), -Vec3::Z, [Vec3::new(10.0, 0.0, 6.0), Vec3::new(10.0, 25.0 * (1.0 - sin), 12.0 + 25.0 * sin)]),
        ] {
            let to = SplitTool::Plane(Plane::from_normal(at + v * 5.0, v).unwrap());
            let limits = [ExtendLimit::Distance(0.5), ExtendLimit::Distance(5.0), ExtendLimit::Distance(30.0), ExtendLimit::UpTo(&to)];
            for (face, limit) in [Some(faces[0]), Some(faces[1]), None].into_iter().flat_map(|f| limits.map(|l| (f, l))) {
                let opts = ExtendOptions { face, ..law_along(v, limit) };
                assert!(on_the_body(extend_surface_noted(b, &[at], &opts)), "{at} along {v}, face {face:?}, {limit:?}");
            }
        }
    }

    /// Off a sheet's own edge, sewn to it. A quarter round (radius 25, 20 wide) from its lower edge
    /// straight up its tangent: the round bends away from the strip, which is built,
    /// 20 · (25π/2 + d). The same way up the flat wall below such a round it is a copy of the wall
    /// (12 tall), also where it runs on past it.
    #[test]
    fn a_strip_along_a_direction_off_a_sheets_edge_beside_its_own_face() {
        let arc = Seg2::Arc { center: Vec2::new(25.0, 12.0), radius: 25.0, start: PI, sweep: -FRAC_PI_2 };
        let round = crate::extrude_sheet(&Plane::YZ, &[vec![arc]], 0.0, 20.0).unwrap();
        for d in [1.0, 10.0, 30.0] {
            let out = extend_surface(&round, &[Vec3::new(10.0, 0.0, 12.0)], &law_along(Vec3::Z, ExtendLimit::Distance(d))).unwrap();
            let want = 20.0 * (12.5 * PI + d);
            assert!(rel(area(&out), want) < 1e-4, "{d}: {} not {want}", area(&out)); // (measured on meshes)
            assert_eq!(out.face_count(), 2);
        }
        for d in [0.5, 5.0, 30.0] {
            let up = law_along(Vec3::Z, ExtendLimit::Distance(d));
            assert!(on_the_body(extend_surface_noted(&wall_into_arc(20.0, 25.0), &[Vec3::new(10.0, 0.0, 0.0)], &up)), "{d}");
        }
    }

    /// Strips much shorter than the probe, which clears the bend itself: off a round of radius 5
    /// one 0.05 long is 0.05² / 10 = 2.5e-4 off it at its far edge, 0.03 long 9e-5, both more than
    /// the box's tolerance (2e-5). At an angle and along a direction: 20 × d.
    #[test]
    fn a_strip_much_shorter_than_the_probe_off_a_round_is_built() {
        let b = rounded_box(Vec3::new(20.0, 20.0, 20.0), 5.0);
        let (at, top) = ([Vec3::new(15.0, 10.0, 20.0)], Vec3::new(7.0, 10.0, 20.0));
        for d in [0.05, 0.03] {
            let by = ExtendLimit::Distance(d);
            for opts in [law_from(0.0, by, Some(top)), along_from(Vec3::X, by, top)] {
                let (out, _) = extend_surface_noted(&b, &at, &opts).unwrap_or_else(|e| panic!("{d}: {e}"));
                assert!(rel(area(&out), 20.0 * d) < 1e-6, "{d}: {} not {}", area(&out), 20.0 * d);
            }
        }
    }

    /// The reported box, one smooth bend among the picks, the top the reference, 0°. Two edges at a
    /// corner with a round corner between: the end edge 17.75 long, the one at the round 34.58, and
    /// a quarter disc, (17.75 + 34.58) d + π d² / 4. Two chains, the box's square edge x = 0 and the
    /// one at the round: 2 · 34.58 d, two faces. At −90° the strip off the square edge is a copy of
    /// the side below it, and the refusal names it by its pick.
    #[test]
    fn several_law_strips_with_one_at_a_smooth_bend() {
        let (x, y, z, r) = (37.89, 34.58, 24.36, 20.14);
        let b = rounded_box(Vec3::new(x, y, z), r);
        let top = Some(Vec3::new(5.0, y / 2.0, z));
        let bend = Vec3::new(x - r, y / 2.0, z);
        for d in [15.16, 4.0] {
            let by = ExtendLimit::Distance(d);
            let corner = [bend, Vec3::new((x - r) / 2.0, y, z)];
            let (out, _) = extend_surface_noted(&b, &corner, &ExtendOptions { corners: RuledCorners::Round, ..law_from(0.0, by, top) }).unwrap();
            let want = (x - r + y) * d + PI * d * d / 4.0;
            assert_eq!(out.face_count(), 3);
            assert!(rel(area(&out), want) < 1e-6, "{d}: {} not {want}", area(&out));
            let chains = [Vec3::new(0.0, y / 2.0, z), bend];
            let (out, _) = extend_surface_noted(&b, &chains, &law_from(0.0, by, top)).unwrap();
            assert_eq!(out.face_count(), 2);
            assert!(rel(area(&out), 2.0 * y * d) < 1e-9, "{d}: {} not {}", area(&out), 2.0 * y * d);
            let e = extend_surface_noted(&b, &chains, &law_from(-90.0, by, top)).unwrap_err().to_string();
            assert!(e.contains("would lie on a face of the body") && e.contains("the strip off the edges at"), "{e}");
        }
    }

    /// A tall thin cylinder (radius 1, 1000 tall), its top rim, the wall the reference, -60°: the
    /// strip leaves the rim up the wall's line (+z) turned 60° away from the wall's normal (in,
    /// toward the axis), so its rulings meet on the axis 1 / sin 60° = 1.155 from the rim and a
    /// probe of a twentieth of the body would fold. 0.5 builds: the cone from radius 1 in to
    /// r₁ = 1 − 0.5 sin 60° at z = 1000 + 0.5 cos 60°, its area π (1 + r₁) · 0.5 =
    /// π (2 − 0.25 √3) · 0.5; up to the plane z = 1000.25 the same.
    #[test]
    fn a_short_law_strip_off_a_tight_rim_is_not_refused_for_a_longer_probe() {
        let c = crate::cylinder(Vec3::ZERO, Vec3::Z, 1.0, 1000.0).unwrap();
        let wall = Some(Vec3::new(1.0, 0.0, 500.0));
        let (out, notes) = extend_surface_noted(&c, &[Vec3::new(1.0, 0.0, 1000.0)], &law_from(-60.0, ExtendLimit::Distance(0.5), wall)).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        let want = PI * (2.0 - 0.25 * 3.0f64.sqrt()) * 0.5;
        assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
        // Up to the plane z = 1000.25 the same strip: 0.5 cos 60° = 0.25 above the rim.
        let to = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 1000.25), Vec3::Z).unwrap());
        let (out, _) = extend_surface_noted(&c, &[Vec3::new(1.0, 0.0, 1000.0)], &law_from(-60.0, ExtendLimit::UpTo(&to), wall)).unwrap();
        assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
    }

    /// The issue's case 1: the box's top back edge (y = z = 20), the top face the reference, 30°,
    /// 10 mm. The strip leaves the edge away from the top face (+y) turned 30° toward its normal
    /// (+z): the plane rectangle 20 × 10 = 200 mm², its far corners at x = 0 and 20,
    /// y = 20 + 10 cos 30°, z = 20 + 10 sin 30° = 25. It is the strip alone (one face), said so,
    /// and the box is not part of it. With the back face (y = 20) the reference instead, the strip
    /// leaves away from it (+z) turned toward its normal (+y): the corners at y = 20 + 10 sin 30° =
    /// 25, z = 20 + 10 cos 30°.
    #[test]
    fn a_law_strip_off_a_solids_edge_stands_alone() {
        let b = cube20();
        let at = [Vec3::new(10.0, 20.0, 20.0)];
        let (c, s) = (10.0 * 30f64.to_radians().det_cos(), 10.0 * 30f64.to_radians().det_sin());
        assert!((s - 5.0).abs() < 1e-12);
        let (out, notes) = extend_surface_noted(&b, &at, &law_from(30.0, ExtendLimit::Distance(10.0), Some(Vec3::new(10.0, 10.0, 20.0)))).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert_eq!(out.face_count(), 1);
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        for x in [0.0, 20.0] {
            assert!(has_vertex(&out, Vec3::new(x, 20.0 + c, 20.0 + s), 1e-6), "top reference, x = {x}");
            assert!(has_vertex(&out, Vec3::new(x, 20.0, 20.0), 1e-6), "on the edge, x = {x}");
        }
        let (out, _) = extend_surface_noted(&b, &at, &law_from(30.0, ExtendLimit::Distance(10.0), Some(Vec3::new(10.0, 20.0, 10.0)))).unwrap();
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        for x in [0.0, 20.0] {
            assert!(has_vertex(&out, Vec3::new(x, 20.0 + s, 20.0 + c), 1e-6), "back reference, x = {x}");
        }
    }

    /// One edge between two faces, no reference face given: the strip is the one that leaves the
    /// face the note names first, and `face` at the note's other point gives the other one. The
    /// box's top back edge at 30°, 10 mm: off the top its far edge is at y = 20 + 10 cos 30°,
    /// z = 25; off the back at y = 25, z = 20 + 10 cos 30°. Either way 200 mm². Given a face,
    /// nothing is said of it; nor where the two top edges at a corner settle on the top. A
    /// cylinder's rim, between its top and its wall, says so too, its points on the two faces.
    #[test]
    fn a_law_strip_with_no_reference_face_says_which_it_took() {
        let b = cube20();
        let at = [Vec3::new(10.0, 20.0, 20.0)];
        let c = 10.0 * 30f64.to_radians().det_cos();
        let (top, back) = (Vec3::new(20.0, 20.0 + c, 25.0), Vec3::new(20.0, 25.0, 20.0 + c));
        let taken_and_other = |notes: &[ExtendNote]| match notes {
            [ExtendNote::StandsAlone, ExtendNote::ReferenceFaceTaken { points: Some(points) }] => *points,
            n => panic!("{n:?}"),
        };
        let (out, notes) = extend_surface_noted(&b, &at, &law(30.0, ExtendLimit::Distance(10.0))).unwrap();
        let (taken, other) = taken_and_other(&notes);
        let on_top = |p: Vec3| (p.z - 20.0).abs() < 1e-9 && p.y < 19.0 && p.x > 1.0 && p.x < 19.0;
        let on_back = |p: Vec3| (p.y - 20.0).abs() < 1e-9 && p.z < 19.0 && p.x > 1.0 && p.x < 19.0;
        assert!((on_top(taken) && on_back(other)) || (on_back(taken) && on_top(other)), "{taken} {other}");
        let corner = |p: Vec3| if on_top(p) { top } else { back };
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        assert!(has_vertex(&out, corner(taken), 1e-6), "the strip leaves the face named: {taken}");
        for p in [taken, other] {
            let (out, notes) = extend_surface_noted(&b, &at, &law_from(30.0, ExtendLimit::Distance(10.0), Some(p))).unwrap();
            assert_eq!(notes, vec![ExtendNote::StandsAlone]);
            assert!(has_vertex(&out, corner(p), 1e-6), "the face at {p}");
        }
        let two = [Vec3::new(10.0, 20.0, 20.0), Vec3::new(20.0, 10.0, 20.0)];
        let (_, notes) = extend_surface_noted(&b, &two, &law(0.0, ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        // Up to a plane it is said too: y + z = 46, 6 past the edge's 40, which either strip meets
        // after 6 / (cos 30° + sin 30°).
        let to = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 46.0), Vec3::new(0.0, 1.0, 1.0)).unwrap());
        let (out, notes) = extend_surface_noted(&b, &at, &law(30.0, ExtendLimit::UpTo(&to))).unwrap();
        taken_and_other(&notes);
        assert!(rel(area(&out), 20.0 * 60.0 / (c + 5.0)) < 1e-9, "{}", area(&out));
        let can = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let (_, notes) = extend_surface_noted(&can, &[Vec3::new(10.0, 0.0, 20.0)], &law(0.0, ExtendLimit::Distance(5.0))).unwrap();
        let (taken, other) = taken_and_other(&notes);
        let on_wall = |p: Vec3| (p.x.det_hypot(p.y) - 10.0).abs() < 1e-6 && p.z < 19.5;
        let on_disc = |p: Vec3| (p.z - 20.0).abs() < 1e-9 && p.x.det_hypot(p.y) < 9.5;
        assert!((on_wall(taken) && on_disc(other)) || (on_disc(taken) && on_wall(other)), "{taken} {other}");
    }

    /// Two walls of one sheet, meeting at the seam x = 20, y = 0: a pick along the seam takes the
    /// seam, between two faces; one at its end, where the outline's edges end too, takes one of
    /// those, as for every other mode.
    #[test]
    fn a_law_pick_at_the_end_of_a_seam_takes_the_outline() {
        let path = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0]].map(|p| Vec2::new(p[0], p[1]));
        let segs: Vec<Seg2> = path.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
        let sheet = crate::extrude_sheet(&Plane::XY, &[segs], 0.0, 20.0).unwrap();
        let record = crate::native::brep_record(&sheet).unwrap();
        let picks = |p: Vec3| law_picks(&record, sheet.size(), &off_seams(&record, sheet.size(), &[p]).unwrap()).unwrap();
        assert!(matches!(picks(Vec3::new(20.0, 0.0, 10.0)), LawPicks::Between(edges) if edges.len() == 1));
        assert!(matches!(picks(Vec3::new(20.0, 0.0, 0.0)), LawPicks::Boundary(edges) if edges.len() == 1));
    }

    /// The box's two top edges at its corner (20, 20, 20), tangent (0°), 10 mm, no reference
    /// given: the top face lies beside both, so it is the reference (as Surface › Ruled takes
    /// it). The strips lie in z = 20 and are mitred on the diagonal from (20, 20) to (30, 30):
    /// each 20 × 10 plus the half square 10 × 10 / 2, 500 mm² in all.
    #[test]
    fn law_strips_off_a_solids_top_corner_are_mitred_off_the_top_face() {
        let at = [Vec3::new(10.0, 20.0, 20.0), Vec3::new(20.0, 10.0, 20.0)];
        let (out, notes) = extend_surface_noted(&cube20(), &at, &law(0.0, ExtendLimit::Distance(10.0))).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert!(rel(area(&out), 500.0) < 1e-9, "{}", area(&out));
        assert!(has_vertex(&out, Vec3::new(30.0, 30.0, 20.0), 1e-6));
        assert!(has_vertex(&out, Vec3::new(0.0, 30.0, 20.0), 1e-6) && has_vertex(&out, Vec3::new(30.0, 0.0, 20.0), 1e-6));
    }

    /// The issue's case 2: a floor (z = 0, 0…20 square) and a wall on its back edge (y = 20,
    /// 10 tall) stitched into one sheet; their seam y = 20, z = 0 picked. Off the wall, tangent:
    /// the wall continued down past the seam, z from 0 to −10 at y = 20, 200 mm². Off the floor at
    /// 30°: the strip leaves the seam away from the floor (+y), its far edge at
    /// y = 20 + 10 cos 30° and 5 off the floor's plane, on the side its normal points to, 200 mm².
    /// Either way the sheet is left as it is.
    #[test]
    fn a_law_strip_off_a_sheets_seam_stands_alone() {
        let sheet = sewn_up(&floor(&FLOOR), &wall(0.0, 20.0));
        let at = [Vec3::new(10.0, 20.0, 0.0)];
        let (out, notes) = extend_surface_noted(&sheet, &at, &law_from(0.0, ExtendLimit::Distance(10.0), Some(Vec3::new(10.0, 20.0, 5.0)))).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        assert!(has_vertex(&out, Vec3::new(0.0, 20.0, -10.0), 1e-6) && has_vertex(&out, Vec3::new(20.0, 20.0, -10.0), 1e-6));
        let c = 10.0 * 30f64.to_radians().det_cos();
        let (out, _) = extend_surface_noted(&sheet, &at, &law_from(30.0, ExtendLimit::Distance(10.0), Some(Vec3::new(10.0, 10.0, 0.0)))).unwrap();
        assert!(rel(area(&out), 200.0) < 1e-9, "{}", area(&out));
        let up = has_vertex(&out, Vec3::new(0.0, 20.0 + c, 5.0), 1e-6) && has_vertex(&out, Vec3::new(20.0, 20.0 + c, 5.0), 1e-6);
        let down = has_vertex(&out, Vec3::new(0.0, 20.0 + c, -5.0), 1e-6) && has_vertex(&out, Vec3::new(20.0, 20.0 + c, -5.0), 1e-6);
        assert!(up != down, "up {up}, down {down}");
        // The side the floor's normal points to, as the sheet keeps it.
        let f = crate::surfaces::nearest_face(&sheet, Vec3::new(10.0, 10.0, 0.0)).unwrap();
        let n = sheet.face_normal_at(f, Vec3::new(10.0, 10.0, 0.0)).unwrap().unwrap();
        assert!((n.z.abs() - 1.0).abs() < 1e-12, "{n:?}");
        assert_eq!(up, n.z > 0.0);
        assert_eq!(sheet.face_count(), 2);
    }

    /// Up to a plane off a solid's edge: the top back edge tangent to the top (0°) up to y = 26,
    /// the strip alone, cut there: 20 × 6 = 120 mm², its far corners at (0 | 20, 26, 20).
    #[test]
    fn a_law_strip_off_a_solids_edge_goes_up_to_a_plane() {
        let to = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 26.0, 0.0), Vec3::Y).unwrap());
        let face = Some(Vec3::new(10.0, 10.0, 20.0));
        let (out, notes) = extend_surface_noted(&cube20(), &[Vec3::new(10.0, 20.0, 20.0)], &law_from(0.0, ExtendLimit::UpTo(&to), face)).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert!(rel(area(&out), 120.0) < 1e-9, "{}", area(&out));
        assert!(has_vertex(&out, Vec3::new(0.0, 26.0, 20.0), 1e-6) && has_vertex(&out, Vec3::new(20.0, 26.0, 20.0), 1e-6));
    }

    /// A solid cylinder's top rim (radius 10 at z = 20), between the top disc and the wall, the
    /// top the reference, tangent (0°), 10 mm: the plane ring from radius 10 to 20 in z = 20,
    /// π (20² − 10²) = 300π mm². Turned 90° toward the top's normal (+z), the strip stands on the
    /// rim as the wall continued: the cylinder from z = 20 to 30, 2π · 10 · 10 = 200π mm².
    #[test]
    fn a_law_strip_off_a_cylinders_rim_is_a_ring_or_its_wall_continued() {
        let c = crate::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let at = [Vec3::new(10.0, 0.0, 20.0)];
        let top = Some(Vec3::new(0.0, 0.0, 20.0));
        let (out, notes) = extend_surface_noted(&c, &at, &law_from(0.0, ExtendLimit::Distance(10.0), top)).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert!(rel(area(&out), 300.0 * PI) < 1e-9, "{}", area(&out));
        let (out, _) = extend_surface_noted(&c, &at, &law_from(90.0, ExtendLimit::Distance(10.0), top)).unwrap();
        assert!(rel(area(&out), 200.0 * PI) < 1e-9, "{}", area(&out));
    }

    /// Up to a face off a sheet's seam: the floor-and-wall sheet's seam, the wall continued down
    /// (the wall the reference, 0°) up to the top face (z = −6) of a box below it: 20 × 6 =
    /// 120 mm², its far corners at (0 | 20, 20, −6).
    #[test]
    fn a_law_strip_off_a_sheets_seam_goes_up_to_a_face() {
        let sheet = sewn_up(&floor(&FLOOR), &wall(0.0, 20.0));
        let below = crate::box_solid(Vec3::new(-5.0, 10.0, -20.0), Vec3::new(25.0, 30.0, -6.0)).unwrap();
        let face = crate::surfaces::nearest_face(&below, Vec3::new(10.0, 20.0, -6.0)).unwrap();
        let to = SplitTool::Face { body: &below, face };
        let wall_face = Some(Vec3::new(10.0, 20.0, 5.0));
        let (out, notes) = extend_surface_noted(&sheet, &[Vec3::new(10.0, 20.0, 0.0)], &law_from(0.0, ExtendLimit::UpTo(&to), wall_face)).unwrap();
        assert_eq!(notes, vec![ExtendNote::StandsAlone]);
        assert!(rel(area(&out), 120.0) < 1e-9, "{}", area(&out));
        assert!(has_vertex(&out, Vec3::new(0.0, 20.0, -6.0), 1e-6) && has_vertex(&out, Vec3::new(20.0, 20.0, -6.0), 1e-6));
    }

    /// On boundary edges the reference face is the only face there: given, the strip is the same
    /// as without it (the 10 mm square's edge x = 10 at 30°, 10 mm: 100 + 10 · 10 = 200 mm² either
    /// way), sewn on, with nothing said.
    #[test]
    fn a_reference_face_on_boundary_edges_changes_nothing() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let (plain, said) = extend_surface_noted(&s, &at, &law(30.0, ExtendLimit::Distance(10.0))).unwrap();
        let (with, said_with) = extend_surface_noted(&s, &at, &law_from(30.0, ExtendLimit::Distance(10.0), Some(Vec3::new(5.0, 5.0, 0.0)))).unwrap();
        assert!(said.is_empty() && said_with.is_empty(), "{said:?} {said_with:?}");
        assert_eq!(with.face_count(), plain.face_count());
        assert!(rel(area(&plain), 200.0) < 1e-9 && rel(area(&with), 200.0) < 1e-9, "{} {}", area(&with), area(&plain));
    }

    /// Refused off edges between two faces, each with its reason: a reference face beside none of
    /// the picked edges (the box's bottom); boundary edges and a seam picked together; up to a
    /// whole body (not supported yet); the surface-continuing modes, as before; a reference face
    /// outside law; and, by [`extend_surface`] and [`extend_surface_growing_target`], the strip
    /// that would stand alone.
    #[test]
    fn law_strips_off_edges_between_faces_refused() {
        let b = cube20();
        let at = [Vec3::new(10.0, 20.0, 20.0)];
        let bottom = Some(Vec3::new(10.0, 10.0, 0.0));
        let e = extend_surface_noted(&b, &at, &law_from(0.0, ExtendLimit::Distance(5.0), bottom)).unwrap_err();
        assert!(e.to_string().contains("beside the picked edges"), "{e}");
        let sheet = sewn_up(&floor(&FLOOR), &wall(0.0, 20.0));
        let mixed = [Vec3::new(10.0, 20.0, 0.0), Vec3::new(20.0, 10.0, 0.0)];
        let e = extend_surface_noted(&sheet, &mixed, &law(0.0, ExtendLimit::Distance(5.0))).unwrap_err();
        assert!(e.to_string().contains("mix"), "{e}");
        let target = crate::box_solid(Vec3::new(0.0, 30.0, 0.0), Vec3::new(20.0, 40.0, 40.0)).unwrap();
        let e = extend_surface_noted(&b, &at, &law(0.0, ExtendLimit::UpToBody(&target))).unwrap_err();
        assert!(e.to_string().contains("not supported yet"), "{e}");
        let e = extend_surface_noted(&b, &at, &natural(5.0)).unwrap_err();
        assert!(e.to_string().contains("between two faces"), "{e}");
        let e = extend_surface_noted(&b, &at, &ExtendOptions { face: Some(Vec3::new(10.0, 10.0, 20.0)), ..natural(5.0) }).unwrap_err();
        assert!(e.to_string().contains("belongs to an Angle"), "{e}");
        let e = extend_surface(&b, &at, &law(0.0, ExtendLimit::Distance(5.0))).unwrap_err();
        assert!(e.to_string().contains("new body"), "{e}");
        // Up to each other too, whatever the edges.
        let two = [Vec3::new(10.0, 20.0, 0.0), Vec3::new(20.0, 10.0, 0.0)];
        let each = ExtendOptions { face: Some(Vec3::new(10.0, 10.0, 0.0)), ..with(ExtendMode::Natural, ExtendLimit::EachOther, true) };
        let e = extend_surface(&sheet, &two, &each).unwrap_err();
        assert!(e.to_string().contains("belongs to an Angle"), "{e}");
    }

    // ---- Two strips at a base's corner (#31078) ----------------------------------------------

    /// The square 0…20 × 0…20 on XY (its normal +z), the issue's base.
    fn plate() -> Body {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        patch_region(&Plane::XY, &r).unwrap()
    }

    /// The plate with the quarter disc of radius 5 about (0, 0) cut away by a sketch arc: a
    /// trimmed face, 400 − 25π/4, its corner (20, 20) and the edges there as the plate's.
    fn bitten_plate() -> Body {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: FRAC_PI_2 }];
        let cut = SplitTool::Curves { plane: Plane::XY, curves: vec![arc], along: None, one_curve: Vec::new() };
        let out = crate::trim(&plate(), &cut, Vec3::new(15.0, 15.0, 0.0)).unwrap();
        assert!(rel(area(&out), 400.0 - 6.25 * PI) < 1e-6, "{}", area(&out));
        out
    }

    /// `base` with law strips off its edges x = 20 (`a`°, `la` long) and y = 20 (`b`°, `lb`
    /// long), leaving a gap between them at the corner (20, 20, 0).
    fn with_strips(base: &Body, a: f64, la: f64, b: f64, lb: f64) -> Body {
        let one = extend_surface(base, &[Vec3::new(20.0, 10.0, 0.0)], &law(a, ExtendLimit::Distance(la))).unwrap();
        extend_surface(&one, &[Vec3::new(10.0, 20.0, 0.0)], &law(b, ExtendLimit::Distance(lb))).unwrap()
    }

    /// The middle of the end edge at (20, 20, 0) of the strip off x = 20 (`deg`°, `len` long).
    fn end_on_x(deg: f64, len: f64) -> Vec3 {
        let t = deg.to_radians();
        Vec3::new(20.0 + 0.5 * len * t.det_cos(), 20.0, 0.5 * len * t.det_sin())
    }

    /// The middle of the end edge at (20, 20, 0) of the strip off y = 20 (`deg`°, `len` long).
    fn end_on_y(deg: f64, len: f64) -> Vec3 {
        let t = deg.to_radians();
        Vec3::new(20.0, 20.0 + 0.5 * len * t.det_cos(), 0.5 * len * t.det_sin())
    }

    fn at_each_other() -> ExtendOptions<'static> {
        at_each_other_in(ExtendMode::Natural)
    }

    fn at_each_other_in(mode: ExtendMode) -> ExtendOptions<'static> {
        with(mode, ExtendLimit::EachOther, true)
    }

    /// The continuations that keep a plane on itself (all but law).
    const CONTINUED: [ExtendMode; 3] = [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature];

    /// The issue's sheet with a third strip off y = 0 (15°, 8 long), the 30° strip between the
    /// two others: 400 + 100 + 160 + 160.
    fn three_strips() -> Body {
        let s = with_strips(&plate(), 30.0, 5.0, 15.0, 8.0);
        extend_surface(&s, &[Vec3::new(10.0, 0.0, 0.0)], &law(15.0, ExtendLimit::Distance(8.0))).unwrap()
    }

    /// The area of face `f` of `b` alone.
    fn face_area(b: &Body, f: usize) -> f64 {
        area(&crate::surfaces::taken(b, b.record(), &[(f, false)]).unwrap())
    }

    fn point_of(v: &brep::Vertex) -> Vec3 {
        Vec3::new(v.point[0], v.point[1], v.point[2])
    }

    /// The edges faces `f` and `g` of `b` share, each with its two ends.
    fn joints(b: &Body, f: usize, g: usize) -> Vec<(usize, [Vec3; 2])> {
        let r = b.record();
        r.edges.iter().enumerate().filter(|(_, e)| meets(e, f, g)).map(|(i, e)| (i, e.vertices.map(|v| point_of(&r.vertices[v as usize])))).collect()
    }

    /// The edges of face `f`'s loops (record indices), each once.
    fn face_edges(r: &brep::Brep, f: usize) -> BTreeSet<usize> {
        r.faces[f]
            .loops
            .iter()
            .filter_map(|l| match l {
                brep::Loop::Edges { edges } => Some(edges.iter().map(|u| u.edge as usize)),
                brep::Loop::Vertex { .. } => None,
            })
            .flatten()
            .collect()
    }

    fn has_vertex(b: &Body, p: Vec3, tol: f64) -> bool {
        b.record().vertices.iter().any(|v| point_of(v).dist(p) < tol)
    }

    /// The middles of the boundary edges of `b` that end at `corner`: two strips' end edges there.
    fn ends_at(b: &Body, corner: Vec3) -> Vec<Vec3> {
        let r = b.record();
        (0..r.edges.len())
            .filter(|&i| {
                let e = &r.edges[i];
                e.uses.len() == 1 && e.vertices.iter().any(|v| point_of(&r.vertices[*v as usize]).dist(corner) < 1e-6)
            })
            .map(|i| edge_middle(r, i).unwrap())
            .collect()
    }

    /// The issue's sheet: the end edge of the 30° strip at the base's corner (20, 20) pushed 5
    /// by a distance. The base can't grow past its edge y = 20 (the 15° strip stands on it), and
    /// its corner there (90°) turns away from the strip's side: the strip grows alone, its plane
    /// continued 5 in y, 5 × 5 more, its seam side running on free along the base's edge line
    /// x = 20, z = 0 to y = 25: one edge more (the side past the corner). The base and the 15°
    /// strip are untouched. Untrimmed and trimmed bases alike.
    #[test]
    fn a_strips_end_edge_at_the_base_corner_extends_alone() {
        let (c30, c15, s15) = (30f64.to_radians().det_cos(), 15f64.to_radians().det_cos(), 15f64.to_radians().det_sin());
        for (base, base_area) in [(plate(), 400.0), (bitten_plate(), 400.0 - 6.25 * PI)] {
            let s = with_strips(&base, 30.0, 5.0, 15.0, 8.0);
            assert_eq!(s.face_count(), 3);
            let before = base_area + 100.0 + 160.0;
            assert!(rel(area(&s), before) < 1e-6, "{}", area(&s));
            for mode in CONTINUED {
                // A plane continues as itself in every mode.
                let out = extend_surface(&s, &[end_on_x(30.0, 5.0)], &with(mode, ExtendLimit::Distance(5.0), true)).unwrap();
                assert!(rel(area(&out), before + 25.0) < 1e-6, "{mode:?}: {}", area(&out));
            }
            let out = extend_surface(&s, &[end_on_x(30.0, 5.0)], &natural(5.0)).unwrap();
            assert!(rel(area(&out), before + 25.0) < 1e-6, "{} vs {}", area(&out), before + 25.0);
            assert_eq!((out.face_count(), edges(&out)), (3, edges(&s) + 1));
            // The side past the corner, on the base's edge line, is the strip's.
            let strip = out.face_at(Vec3::new(20.0 + 2.5 * c30, 22.5, 1.25), 1e-6).unwrap();
            assert_eq!(out.face_at(Vec3::new(20.0, 22.5, 0.0), 1e-6), Some(strip));
            assert!(rel(face_area(&out, strip), 125.0) < 1e-9, "{}", face_area(&out, strip));
            let floor = out.face_at(Vec3::new(10.0, 10.0, 0.0), 1e-6).unwrap();
            assert!(rel(face_area(&out, floor), base_area) < 1e-6);
            let other = out.face_at(Vec3::new(10.0, 20.0 + 4.0 * c15, 4.0 * s15), 1e-6).unwrap();
            assert!(rel(face_area(&out, other), 160.0) < 1e-9);
            let bb = measure(&out).unwrap().bbox;
            assert!(bb.min.z.abs() < 1e-9 && (bb.max.z - 2.5).abs() < 1e-9, "{bb:?}");
        }
    }

    /// Refused by a distance, each with its reason:
    /// - past a re-entrant corner of the base (an L, strips off the two edges at its inner corner
    ///   (10, 10), one 30° up and one 30° down so they don't cross): the side would run on across
    ///   the base;
    /// - a 0° strip, tangent to the base, which would have to grow with it past its edge under the
    ///   other strip;
    /// - the second strip flat (0°, in the base's plane): the side would run on along its end edge;
    /// - a face in the base's plane beyond the corner (the square 0…30 × 20…40 sewn to the base's
    ///   edge y = 20 in place of the second strip): the base turns away, but the side would run on
    ///   across that face (the corner lies on its edge);
    /// - both strips' end edges at the corner at once, or one after the other: their extensions
    ///   cross (that is extending them at each other).
    #[test]
    fn a_strips_end_edge_past_a_corner_refused() {
        let refused = |b: &Body, at: &[Vec3], why: &str| {
            let e = extend_surface(b, at, &natural(5.0)).unwrap_err().to_string();
            assert!(e.contains(why), "{why}: {e}");
        };
        let (l, inner) = l_with_strips();
        refused(&l, &[inner[0]], "re-entrant");
        refused(&with_strips(&plate(), 0.0, 5.0, 15.0, 8.0), &[Vec3::new(22.5, 20.0, 0.0)], "tangent");
        refused(&with_strips(&plate(), 30.0, 5.0, 0.0, 8.0), &[end_on_x(30.0, 5.0)], "along an edge");
        let far = {
            let r = Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 20.0), Vec2::new(30.0, 20.0), Vec2::new(30.0, 40.0), Vec2::new(0.0, 40.0)]),
                holes: vec![],
            };
            let h = patch_region(&Plane::XY, &r).unwrap();
            let both = crate::stitch(&[&plate(), &h], 0.0).unwrap();
            assert_eq!(both.face_count(), 2);
            extend_surface(&both, &[Vec3::new(20.0, 10.0, 0.0)], &law(30.0, ExtendLimit::Distance(5.0))).unwrap()
        };
        refused(&far, &[end_on_x(30.0, 5.0)], "across");
        let s = with_strips(&plate(), 30.0, 5.0, 15.0, 8.0);
        refused(&s, &[end_on_x(30.0, 5.0), end_on_y(15.0, 8.0)], "each_other");
        // The 15° strip first: it grows alone (5 × 8 more), its side running on along y = 20.
        let first = extend_surface(&s, &[end_on_y(15.0, 8.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&first), 700.0) < 1e-6, "{}", area(&first));
        refused(&first, &[end_on_x(30.0, 5.0)], "cross");
    }

    /// The 30° strip between two others (off y = 0 and y = 20, 15° each), both its end edges
    /// pushed 5 in one go: its side runs on free past both corners, two edges more, 5 × 5 more at
    /// each end: 820 + 50.
    #[test]
    fn a_strip_between_two_others_extends_past_both_corners() {
        let s = three_strips();
        assert!(rel(area(&s), 820.0) < 1e-6, "{}", area(&s));
        let c30 = 30f64.to_radians().det_cos();
        let ends = [end_on_x(30.0, 5.0), Vec3::new(20.0 + 2.5 * c30, 0.0, 1.25)];
        let out = extend_surface(&s, &ends, &natural(5.0)).unwrap();
        assert!(rel(area(&out), 870.0) < 1e-6, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (4, edges(&s) + 2));
        assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
    }

    /// The L 0…20 with the quarter 10…20 × 10…20 left out, strips off its edges at the inner
    /// corner (10, 10): y = 10 (x 10…20) at 30°, x = 10 (y 10…20) at −30°, 5 long each, and the
    /// middles of their end edges at that corner.
    fn l_with_strips() -> (Body, [Vec3; 2]) {
        let pts = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0), (10.0, 20.0), (0.0, 20.0)];
        let r = Region2 { outer: Loop2::polygon(&pts.map(|(x, y)| Vec2::new(x, y))), holes: vec![] };
        let l = patch_region(&Plane::XY, &r).unwrap();
        let one = extend_surface(&l, &[Vec3::new(15.0, 10.0, 0.0)], &law(30.0, ExtendLimit::Distance(5.0))).unwrap();
        let two = extend_surface(&one, &[Vec3::new(10.0, 15.0, 0.0)], &law(-30.0, ExtendLimit::Distance(5.0))).unwrap();
        let c30 = 30f64.to_radians().det_cos();
        (two, [Vec3::new(10.0, 10.0 + 2.5 * c30, 1.25), Vec3::new(10.0 + 2.5 * c30, 10.0, -1.25)])
    }

    /// Up to each other: the 30° strip (5 long) and the 15° strip (8 long) at V = (20, 20, 0).
    /// Their planes z = tan 30° (x − 20) and z = tan 15° (y − 20) meet on the line through V along
    /// (cot 30°, cot 15°, 1). Each strip runs on in its plane past its end edge to that line: the
    /// 30° strip by the triangle between its end edge (5 long), its far edge continued
    /// (z = 2.5) and the line, 5² sin 30° / (2 tan 15°); the 15° strip by 8² sin 15° / (2 tan 30°).
    /// The 15° strip is the shorter (its top 8 sin 15° = 2.07 < 2.5): the joint runs from V up to
    /// P = (20 + 8 sin 15° / tan 30°, 20 + 8 cos 15°, 8 sin 15°), where the shorter strip's top
    /// meets the line, and the taller runs on along the line to its own top
    /// Q = (20 + 5 cos 30°, 20 + 2.5 / tan 15°, 2.5), a free edge from P. Three faces, ten edges and
    /// eight vertices as before (each end edge gone; the joint and the free part of the line
    /// new), the base unchanged. Either order of the picks; the bitten (trimmed) plate alike.
    #[test]
    fn two_strips_extended_at_each_other_meet_on_their_planes_line() {
        let (a, b) = (30f64.to_radians(), 15f64.to_radians());
        let grow_a = 25.0 * a.det_sin() / (2.0 * b.det_tan());
        let grow_b = 64.0 * b.det_sin() / (2.0 * a.det_tan());
        let v = Vec3::new(20.0, 20.0, 0.0);
        let p = Vec3::new(20.0 + 8.0 * b.det_sin() / a.det_tan(), 20.0 + 8.0 * b.det_cos(), 8.0 * b.det_sin());
        let q = Vec3::new(20.0 + 5.0 * a.det_cos(), 20.0 + 2.5 / b.det_tan(), 2.5);
        for (base, base_area) in [(plate(), 400.0), (bitten_plate(), 400.0 - 6.25 * PI)] {
            let s = with_strips(&base, 30.0, 5.0, 15.0, 8.0);
            let picks = [end_on_x(30.0, 5.0), end_on_y(15.0, 8.0)];
            let want = base_area + 260.0 + grow_a + grow_b;
            // A plane continues as itself in every mode, and so does the cutting surface.
            for mode in CONTINUED {
                let out = extend_surface(&s, &picks, &at_each_other_in(mode)).unwrap();
                assert!(rel(area(&out), want) < 1e-6, "{mode:?}: {} vs {want}", area(&out));
            }
            let out = extend_surface(&s, &picks, &at_each_other()).unwrap();
            assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
            assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
            assert_eq!((out.face_count(), edges(&out), out.vertex_count()), (3, edges(&s), s.vertex_count()));
            let fa = out.face_at(Vec3::new(20.0 + 2.5 * a.det_cos(), 10.0, 1.25), 1e-6).unwrap();
            let fb = out.face_at(Vec3::new(10.0, 20.0 + 4.0 * b.det_cos(), 4.0 * b.det_sin()), 1e-6).unwrap();
            let floor = out.face_at(Vec3::new(10.0, 10.0, 0.0), 1e-6).unwrap();
            assert!(rel(face_area(&out, fa), 100.0 + grow_a) < 1e-9, "{}", face_area(&out, fa));
            assert!(rel(face_area(&out, fb), 160.0 + grow_b) < 1e-9, "{}", face_area(&out, fb));
            assert!(rel(face_area(&out, floor), base_area) < 1e-6);
            let joint = joints(&out, fa, fb);
            let [(_, [x, y])] = joint.as_slice() else { panic!("{joint:?}") };
            assert!((x.dist(v) < 1e-9 && y.dist(p) < 1e-9) || (x.dist(p) < 1e-9 && y.dist(v) < 1e-9), "{x:?} {y:?}");
            assert!(has_vertex(&out, q, 1e-9));
            let bb = measure(&out).unwrap().bbox;
            assert!((bb.max.y - q.y).abs() < 1e-9 && (bb.max.x - q.x).abs() < 1e-9 && (bb.max.z - 2.5).abs() < 1e-9, "{bb:?}");
            // The strips are the faces they were, the base kept.
            let h = out.history().unwrap();
            assert_eq!(h.faces.iter().filter(|f| f.change == Change::Modified).count(), 2, "{h:?}");
            assert_eq!(h.faces.iter().filter(|f| f.change == Change::Kept).count(), 1, "{h:?}");
            let swapped = extend_surface(&s, &[picks[1], picks[0]], &at_each_other()).unwrap();
            assert!(rel(area(&swapped), want) < 1e-6, "{}", area(&swapped));
        }
    }

    /// Two strips of one height (30°, 5 long each) meet on the line x = y through V, the joint
    /// running all the way from V to both tops, (20 + 5 cos 30°, 20 + 5 cos 30°, 2.5): each grows by
    /// 5² sin 30° / (2 tan 30°), and the sheet has one edge and one vertex fewer (the two end edges
    /// become the one joint).
    #[test]
    fn two_strips_of_one_height_meet_top_to_top() {
        let a = 30f64.to_radians();
        let s = with_strips(&plate(), 30.0, 5.0, 30.0, 5.0);
        let out = extend_surface(&s, &[end_on_x(30.0, 5.0), end_on_y(30.0, 5.0)], &at_each_other()).unwrap();
        let grow = 25.0 * a.det_sin() / (2.0 * a.det_tan());
        assert!(rel(area(&out), 600.0 + 2.0 * grow) < 1e-6, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out), out.vertex_count()), (3, edges(&s) - 1, s.vertex_count() - 1));
        let top = Vec3::new(20.0 + 5.0 * a.det_cos(), 20.0 + 5.0 * a.det_cos(), 2.5);
        assert!(has_vertex(&out, top, 1e-9));
    }

    /// Refused up to each other: one edge; the two end edges of one strip; end edges at different
    /// corners; two faces that already meet at that corner (the walls of an L, their top edges
    /// meeting at the crease); strips at a re-entrant corner of the base; strips whose planes
    /// meet only behind their end edges (the 15° strip turned to −30°, down: its plane
    /// z = −tan 30° (y − 20) meets the 30° strip's on x − 20 = 20 − y, inside the 30° strip, where
    /// the −30° strip, continued past its end and far edges, never is: they don't meet); a
    /// 0° strip (tangent to the base, which would have to grow with it); the second strip flat
    /// (0°: the first strip's side would run on along its end edge); a strip whose far edge
    /// carries another strip (at the far end of its end edge, that strip would have to grow with
    /// it); a law extension.
    #[test]
    fn extending_at_each_other_refused() {
        let s = with_strips(&plate(), 30.0, 5.0, 15.0, 8.0);
        let refused = |b: &Body, at: &[Vec3], opts: &ExtendOptions, why: &str| {
            let e = extend_surface(b, at, opts).unwrap_err().to_string();
            assert!(e.contains(why), "{why}: {e}");
        };
        let (x_end, y_end) = (end_on_x(30.0, 5.0), end_on_y(15.0, 8.0));
        refused(&s, &[x_end], &at_each_other(), "takes two edges");
        let x_start = Vec3::new(x_end.x, 0.0, x_end.z);
        refused(&s, &[x_end, x_start], &at_each_other(), "on one face");
        let y_start = Vec3::new(0.0, y_end.y, y_end.z);
        refused(&s, &[x_start, y_start], &at_each_other(), "don't meet at a corner");
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }, Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) }];
        let walls = crate::extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        refused(&walls, &[Vec3::new(5.0, 0.0, 20.0), Vec3::new(10.0, 5.0, 20.0)], &at_each_other(), "already meet");
        let (l, inner) = l_with_strips();
        refused(&l, &inner, &at_each_other(), "re-entrant");
        let apart = with_strips(&plate(), 30.0, 5.0, -30.0, 8.0);
        refused(&apart, &[x_end, end_on_y(-30.0, 8.0)], &at_each_other(), "don't meet within");
        refused(&with_strips(&plate(), 0.0, 5.0, 15.0, 8.0), &[Vec3::new(22.5, 20.0, 0.0), y_end], &at_each_other(), "tangent");
        refused(&with_strips(&plate(), 30.0, 5.0, 0.0, 8.0), &[x_end, end_on_y(0.0, 8.0)], &at_each_other(), "along an edge");
        let c30 = 30f64.to_radians().det_cos();
        let topped = extend_surface(&s, &[Vec3::new(20.0 + 5.0 * c30, 10.0, 2.5)], &law(0.0, ExtendLimit::Distance(3.0))).unwrap();
        refused(&topped, &[x_end, y_end], &at_each_other(), "grow with it");
        let by_law = ExtendOptions {
            mode: ExtendMode::Law,
            limit: ExtendLimit::EachOther,
            neighbours: true,
            angle: 0.0,
            face: None,
            corners: RuledCorners::Mitre,
            direction: None,
        };
        refused(&s, &[x_end, y_end], &by_law, "law extension");
    }

    /// A strip met at both its corners: the 30° strip between the 15° strips off y = 20 and
    /// y = 0, extended at each other with the one, then (trimmed now, along the first meeting
    /// line) with the other at its second corner (20, 0, 0). By the symmetry y → 20 − y each
    /// corner adds the same two triangles: 820 + 2 (5² sin 30° / (2 tan 15°) + 8² sin 15° /
    /// (2 tan 30°)), four faces.
    #[test]
    fn a_strip_meets_two_others_at_both_its_corners() {
        let (a, b) = (30f64.to_radians(), 15f64.to_radians());
        let grow = 25.0 * a.det_sin() / (2.0 * b.det_tan()) + 64.0 * b.det_sin() / (2.0 * a.det_tan());
        let s = three_strips();
        let one = extend_surface(&s, &[end_on_x(30.0, 5.0), end_on_y(15.0, 8.0)], &at_each_other()).unwrap();
        assert!(rel(area(&one), 820.0 + grow) < 1e-6, "{}", area(&one));
        let second = [Vec3::new(20.0 + 2.5 * a.det_cos(), 0.0, 1.25), Vec3::new(20.0, -4.0 * b.det_cos(), 4.0 * b.det_sin())];
        let two = extend_surface(&one, &second, &at_each_other()).unwrap();
        assert!(rel(area(&two), 820.0 + 2.0 * grow) < 1e-6, "{}", area(&two));
        assert_eq!(two.face_count(), 4);
        assert!(crate::validity(&two).ok(), "{:?}", crate::validity(&two));
    }

    /// The issue's sheet with a part apart from it: `other` (built alone), the two not sewn.
    fn with_apart(other: &Body) -> Body {
        let s = with_strips(&plate(), 30.0, 5.0, 15.0, 8.0);
        let both = crate::stitch(&[&s, other], 0.0).unwrap();
        assert_eq!(both.face_count(), 3 + other.face_count());
        both
    }

    /// The upright rectangle in the plane y = `y`, x = `x0`…`x1`, z = `z0`…`z1`.
    fn upright(y: f64, x0: f64, x1: f64, z0: f64, z1: f64) -> Body {
        crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(x0, y), b: Vec2::new(x1, y) }]], z0, z1).unwrap()
    }

    fn opts_err(b: &Body, at: &[Vec3], opts: &ExtendOptions) -> String {
        extend_surface(b, at, opts).unwrap_err().to_string()
    }

    /// A side run on free is checked against the faces as they end up. With an upright rectangle
    /// apart from the sheet in the plane y = 24 (x = 27…32, z = 0.5…2), the 30° strip pushed 5
    /// alone (to y = 25) passes beside it (the strip ends at x = 20 + 5 cos 30° = 24.33): 25
    /// more, the rectangle as it was. Pushed together with the rectangle's edge x = 27 (5 back
    /// along −x, to x = 22), the two grown faces cross (at y = 24 the strip stands z = (x − 20)
    /// tan 30° high, 1.15…2.5 over x = 22…24.33, the rectangle 0.5…2): refused, though neither
    /// crosses the other as it was.
    #[test]
    fn a_free_side_is_checked_against_the_faces_grown_with_it() {
        let wall = upright(24.0, 27.0, 32.0, 0.5, 2.0);
        let s = with_apart(&wall);
        let before = area(&s);
        assert!(rel(before, 660.0 + 7.5) < 1e-9, "{before}");
        let out = extend_surface(&s, &[end_on_x(30.0, 5.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&out), before + 25.0) < 1e-6, "{}", area(&out));
        let at_wall = out.face_at(Vec3::new(29.5, 24.0, 1.25), 1e-6).unwrap();
        assert!(rel(face_area(&out, at_wall), 7.5) < 1e-9);
        let e = opts_err(&s, &[end_on_x(30.0, 5.0), Vec3::new(27.0, 24.0, 1.25)], &natural(5.0));
        assert!(e.contains("cross"), "{e}");
    }

    /// A side run on free up to a target is checked as it is kept, after the trim back to the
    /// target. An upright rectangle apart from the sheet in the plane y = 30 (x = 22…23, z = 1…2)
    /// stands across the 30° strip's way (there the strip is (x − 20) tan 30° = 1.15…1.73 high).
    /// Up to the plane y = 28.5 (past the 15° strip, which ends at y = 20 + 8 cos 15° = 27.73) the
    /// strip stops short of it: 5 × 8.5 more, the rectangle kept as it was (before, the strip
    /// continued past the target to be trimmed was refused as crossing it). Up to y = 35 the
    /// strip kept runs through it: refused.
    #[test]
    fn a_free_side_up_to_a_target_is_checked_as_kept() {
        let post = upright(30.0, 22.0, 23.0, 1.0, 2.0);
        let s = with_apart(&post);
        let before = area(&s);
        let plane = |y: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, y, 0.0), Vec3::Y).unwrap());
        let (near, far) = (plane(28.5), plane(35.0));
        let out = extend_surface(&s, &[end_on_x(30.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&near), true)).unwrap();
        assert!(rel(area(&out), before + 42.5) < 1e-6, "{} vs {}", area(&out), before + 42.5);
        assert_eq!(out.face_count(), 4);
        let e = opts_err(&s, &[end_on_x(30.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&far), true));
        assert!(e.contains("cross"), "{e}");
    }

    /// A side run on free that ends on a face apart from it is refused, as one crossing it is.
    /// The upright rectangle in the plane y = 25 (x = 22…23, z = 1…2), apart from the sheet: the
    /// 30° strip pushed 5 alone (to y = 25) ends on it, its end edge z = (x − 20) tan 30° (1.15…1.73
    /// over x = 22…23) lying inside the rectangle. Where the two meet is the strip's own edge, which
    /// the imprint of the strip by the rectangle doesn't count as made; the imprint of the
    /// rectangle by the strip does.
    #[test]
    fn a_free_side_ending_on_a_face_apart_is_refused() {
        let s = with_apart(&upright(25.0, 22.0, 23.0, 1.0, 2.0));
        let e = opts_err(&s, &[end_on_x(30.0, 5.0)], &natural(5.0));
        assert!(e.contains("cross"), "{e}");
    }

    /// The flat rectangle at height `z` over x = `x0`…`x1`, y = `y0`…`y1`.
    fn flat(z: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> Body {
        let r = Region2 { outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]), holes: vec![] };
        patch_region(&Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y }, &r).unwrap()
    }

    /// Up to a target, a part of the sheet apart from the faces that grow is kept whole, the
    /// target crossing it or not: it isn't extended. The flat rectangle at z = 1, x = 40…44,
    /// y = 24…34, apart from the sheet, which the plane y = 28.5 crosses: the 30° strip grows
    /// 5 × 8.5 up to the plane, the rectangle stays 40 (cut with the rest, only its piece past
    /// the plane, where its middle lies, would be kept).
    #[test]
    fn a_part_apart_crossed_by_the_target_is_kept_whole() {
        let s = with_apart(&flat(1.0, 40.0, 44.0, 24.0, 34.0));
        let before = area(&s);
        assert!(rel(before, 660.0 + 40.0) < 1e-9, "{before}");
        let near = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 28.5, 0.0), Vec3::Y).unwrap());
        let out = extend_surface(&s, &[end_on_x(30.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&near), true)).unwrap();
        assert!(rel(area(&out), before + 42.5) < 1e-6, "{} vs {}", area(&out), before + 42.5);
        assert_eq!(out.face_count(), 4);
        let apart = out.face_at(Vec3::new(42.0, 26.0, 1.0), 1e-6).unwrap();
        assert!(rel(face_area(&out, apart), 40.0) < 1e-9, "{}", face_area(&out, apart));
    }

    /// Between a length that missed and one too long, no length is tried once the sheet is farther
    /// from the far edge than the lengths left can run (#42489: 50 built 30 off, 100 folds, then 75
    /// built 55 off).
    #[test]
    fn a_length_that_cannot_come_down_on_the_sheet_is_not_tried() {
        let folds = Refusal::TooFar { at: None, distance: 100.0, why: ExtendRefusal::OverATurn, largest: None };
        let mut landing = Landing::default();
        landing.built(50.0, 30.0);
        assert_eq!(landing.passed_by(100.0), None);
        landing.refused(100.0, &folds);
        assert_eq!(landing.passed_by(75.0), None);
        landing.built(75.0, 55.0);
        assert_eq!(landing.passed_by(87.5), Some(folds.clone()));
        // what was not between the two is still tried, and a sheet near by always
        assert_eq!(landing.passed_by(60.0), None);
        assert_eq!(landing.passed_by(120.0), None);
        let mut near = Landing::default();
        near.built(75.0, 0.0);
        near.refused(100.0, &folds);
        assert_eq!(near.passed_by(99.0), None);
    }

    /// Up to a target that misses the face grown, the extension is refused, not kept at the
    /// length it was continued to be cut back. The 30° strip pushed along +y: up to the plane
    /// x = 35, which crosses only a rectangle apart from the sheet (z = 1, x = 32…38, y =
    /// 22…24; the strip stays within x ≤ 24.33), and up to the plane x = 10, which crosses the
    /// base and the 15° strip but not the 30° strip.
    #[test]
    fn up_to_a_target_missing_the_grown_face_is_refused() {
        let s = with_apart(&flat(1.0, 32.0, 38.0, 22.0, 24.0));
        let across = |x: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(x, 0.0, 0.0), Vec3::X).unwrap());
        let (apart, base) = (across(35.0), across(10.0));
        let e = opts_err(&s, &[end_on_x(30.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&apart), true));
        assert!(e.contains("never meets the extension"), "{e}");
        let e = opts_err(&s, &[end_on_x(30.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&base), true));
        assert!(e.contains("the target crosses the sheet itself"), "{e}");
    }

    /// A side run on free past a corner and back into the face it stands on is refused. The base
    /// is a U, one face of 1,100: the polygon (−10, 0), (20, 0), (20, 20), (0, 20), (0, 30),
    /// (30, 30), (30, 40), (−10, 40), its arms y = 0…20 and y = 30…40 joined at x = −10…0, with
    /// the issue's strips on its edges x = 20 and y = 20 (1,100 + 100 + 160). The 30° strip's end
    /// edge pushed 5 runs its side on along x = 20 to y = 25, short of the far arm: 25 more, as on
    /// the square. Pushed 15, the side runs on to y = 35, across the far arm (y = 30…40 at
    /// x = 20): refused. The base shares the strip's edge x = 20, y = 0…20, so it was skipped as
    /// a neighbour; it is read off that edge now.
    #[test]
    fn a_free_side_running_back_into_its_own_base_is_refused() {
        let r = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(-10.0, 0.0),
                Vec2::new(20.0, 0.0),
                Vec2::new(20.0, 20.0),
                Vec2::new(0.0, 20.0),
                Vec2::new(0.0, 30.0),
                Vec2::new(30.0, 30.0),
                Vec2::new(30.0, 40.0),
                Vec2::new(-10.0, 40.0),
            ]),
            holes: vec![],
        };
        let u = patch_region(&Plane::XY, &r).unwrap();
        assert!(rel(area(&u), 1100.0) < 1e-9, "{}", area(&u));
        let s = with_strips(&u, 30.0, 5.0, 15.0, 8.0);
        let before = area(&s);
        assert!(rel(before, 1360.0) < 1e-9, "{before}");
        let short = extend_surface(&s, &[end_on_x(30.0, 5.0)], &natural(5.0)).unwrap();
        assert!(rel(area(&short), before + 25.0) < 1e-6, "{}", area(&short));
        let e = opts_err(&s, &[end_on_x(30.0, 5.0)], &natural(15.0));
        assert!(e.contains("cross"), "{e}");
    }

    /// The ends of a diameter lie on the disk's rim, but the diameter goes through its centre.
    #[test]
    fn a_crossing_between_points_on_a_shared_rim_is_off_the_rim() {
        let disk = patch_region(&Plane::XY, &Region2 { outer: Loop2::circle(Vec2::new(0.0, 0.0), 10.0), holes: vec![] }).unwrap();
        let line = Seg2::Line { a: Vec2::new(-12.0, 0.0), b: Vec2::new(12.0, 0.0) };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![line]], -2.0, 2.0).unwrap();
        let rim: Vec<usize> = (0..disk.record().edges.len()).collect();

        assert_eq!(disk.face_count(), 1);
        assert_eq!(wall.face_count(), 1);
        assert_eq!(meets_off_shared(&wall, &disk, 0, &rim, 0.0).unwrap(), Some(true));
    }

    /// Up to a target running along the face grown, not across it, the extension is refused, not
    /// kept at the length it was continued to be cut back. The 30° strip (x = 20…24.33) pushed
    /// along +y up to the plane x = 22, which cuts the strip lengthwise, through the face as it
    /// was and its extension both: the piece kept, holding the strip's inside, still runs to the
    /// extension's far end. The plane x = 22 meets no other face.
    #[test]
    fn up_to_a_target_along_the_grown_face_is_refused() {
        let s = with_strips(&plate(), 30.0, 5.0, 15.0, 8.0);
        let along = SplitTool::Plane(Plane::from_normal(Vec3::new(22.0, 0.0, 0.0), Vec3::X).unwrap());
        let e = opts_err(&s, &[end_on_x(30.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&along), true));
        assert!(e.contains("doesn't cut the extension"), "{e}");
    }

    /// A target that crosses the picked edge itself ends the sheet there, longer on one side and
    /// trimmed on the other, and a face beside it stays whole (#38413). The walls over (0, 0)–(10,
    /// 0)–(−10, 10), 10 high: 10 · (10 + √500). The plane x = −0.5 − 0.2 (z − 5) meets the first
    /// wall's free edge x = 0 at z = 2.5: the wall ends at x = 0.5 at the bottom and at −1.5 at the
    /// top, so 10 · 0.5 more in all. The plane crosses the second wall too, near y = 5.
    ///
    /// The plate 0…20 × 0…20, its edge x = 20 up to the plane x = 20 + 0.1 (y − 10), gains on one
    /// half what it loses on the other: 400. With its edge x = 0 picked as well it is refused, for
    /// the plane never cuts what grows past that one.
    #[test]
    fn a_target_crossing_the_picked_edge_ends_the_sheet_on_it() {
        let corner = Vec2::new(10.0, 0.0);
        let walls = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: corner }, Seg2::Line { a: corner, b: Vec2::new(-10.0, 10.0) }];
        let s = crate::extrude_sheet(&Plane::XY, &[walls], 0.0, 10.0).unwrap();
        let before = 10.0 * (10.0 + 500f64.sqrt());
        let target = SplitTool::Plane(Plane::from_normal(Vec3::new(-0.5, 0.0, 5.0), Vec3::new(1.0, 0.0, 0.2)).unwrap());
        let out = extend_surface(&s, &[Vec3::new(0.0, 0.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&target), true)).unwrap();
        assert!(rel(area(&out), before + 5.0) < 1e-9, "{} vs {}", area(&out), before + 5.0);
        assert_eq!(out.face_count(), 2);

        let slanted = SplitTool::Plane(Plane::from_normal(Vec3::new(20.0, 10.0, 0.0), Vec3::new(1.0, -0.1, 0.0)).unwrap());
        let edge = Vec3::new(20.0, 10.0, 0.0);
        let out = extend_surface(&plate(), &[edge], &with(ExtendMode::Natural, ExtendLimit::UpTo(&slanted), true)).unwrap();
        assert!(rel(area(&out), 400.0) < 1e-9, "{}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (1, 4));
        let both = [edge, Vec3::new(0.0, 10.0, 0.0)];
        let e = opts_err(&plate(), &both, &with(ExtendMode::Natural, ExtendLimit::UpTo(&slanted), true));
        assert!(e.contains(CUTS_ANOTHER_PART), "{e}");
    }

    /// Edges picked end to end are one rim (#38413): where the target crosses it, every wall ends on
    /// the target, one that lies wholly past it too.
    ///
    /// The square tube 10 x 10, 10 high, its four top edges up to z = 10 + 0.2 (x - 5): the walls
    /// come out 9 and 11 high at x = 0 and x = 10, and 10 on average between them, 10 · 40 = 400.
    ///
    /// The L of walls (0, 0)-(10, 0)-(10, 10), 10 high, up to z = 10 + 0.2 (x + y - 15): 7 to 9 and
    /// 9 to 11 high, 10 · (8 + 10) = 180. Up to z = 10 + 0.2 (x + y - 10), through the rim's corner:
    /// 8 to 10 and 10 to 12, 10 · (9 + 11) = 200.
    ///
    /// A rim that lies wholly past the target is refused: a wall at x = 0 alone, whose end is at
    /// z = 10 where the tube's plane is at 9, and the L up to z = 9.
    #[test]
    fn a_target_crossing_the_picked_rim_ends_every_wall_on_it() {
        let v = Vec2::new;
        let walls = |points: &[Vec2]| {
            let lines: Vec<Seg2> = points.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect();
            crate::extrude_sheet(&Plane::XY, &[lines], 0.0, 10.0).unwrap()
        };
        let slope = |at: Vec3, x: f64, y: f64| SplitTool::Plane(Plane::from_normal(at, Vec3::new(-x, -y, 1.0)).unwrap());
        let tube = walls(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0), v(0.0, 0.0)]);
        let ell = walls(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0)]);
        let tops = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
        let across = slope(Vec3::new(5.0, 5.0, 10.0), 0.2, 0.0);
        for (label, sheet, at, target, want) in [
            ("tube", &tube, &tops[..], &across, 400.0),
            ("L", &ell, &tops[..2], &slope(Vec3::new(10.0, 5.0, 10.0), 0.2, 0.2), 180.0),
            ("L through the corner", &ell, &tops[..2], &slope(Vec3::new(10.0, 0.0, 10.0), 0.2, 0.2), 200.0),
        ] {
            let out =
                extend_surface(sheet, at, &with(ExtendMode::Natural, ExtendLimit::UpTo(target), true)).unwrap_or_else(|e| panic!("{label}: {e:?}"));
            assert!(rel(area(&out), want) < 1e-9, "{label}: {} vs {want}", area(&out));
            assert_eq!(out.face_count(), sheet.face_count(), "{label}");
        }
        let low = walls(&[v(0.0, 0.0), v(0.0, 10.0)]);
        let level = slope(Vec3::new(0.0, 0.0, 9.0), 0.0, 0.0);
        for (label, sheet, at, target) in [("one wall", &low, &tops[3..], &across), ("a whole L", &ell, &tops[..2], &level)] {
            let e = opts_err(sheet, at, &with(ExtendMode::Natural, ExtendLimit::UpTo(target), true));
            assert!(e.contains("the target crosses the sheet itself"), "{label}: {e}");
        }
    }

    /// Up to a target that crosses the sheet itself, an extension never makes the sheet shorter
    /// (#38413). The plate 0…20 × 0…20, its edge x = 20 pushed out: up to x = 25 it is 25 × 20 =
    /// 500; the planes x = 15 and x = 10.1 cross the plate and meet nothing past its edge, a flat
    /// sheet meeting a plane once, so each is refused, where the plate came out 15 × 20 = 300 and
    /// 10.1 × 20 = 202.
    #[test]
    fn a_target_crossing_only_the_sheet_is_refused() {
        let across = |x: f64| SplitTool::Plane(Plane::from_normal(Vec3::new(x, 0.0, 0.0), Vec3::X).unwrap());
        let edge = [Vec3::new(20.0, 10.0, 0.0)];
        let past = across(25.0);
        let out = extend_surface(&plate(), &edge, &with(ExtendMode::Natural, ExtendLimit::UpTo(&past), true)).unwrap();
        assert!(rel(area(&out), 500.0) < 1e-9, "{}", area(&out));
        for x in [15.0, 10.1] {
            let inside = across(x);
            let e = opts_err(&plate(), &edge, &with(ExtendMode::Natural, ExtendLimit::UpTo(&inside), true));
            assert!(e.contains("the target crosses the sheet itself"), "x = {x}: {e}");
        }
    }

    /// Up to a target that crosses the sheet and meets its extension too, the extension is cut
    /// past the picked edge and the sheet stays whole, one face with no line across it (#38413).
    ///
    /// The half cylinder of radius 10 and height 20 from −90° to 90°, its edge at (0, −10) pushed
    /// round to the plane y = −9: the plane meets the cylinder acos 0.9 = 25.842° either side of
    /// −90°, once in the sheet and once past the edge. The sheet kept whole turns π + acos 0.9:
    /// 10 · 20 · (π + acos 0.9) = 718.524 (it came out 10 · 20 · (π − acos 0.9) = 538.113).
    ///
    /// The parabolic sheet z = x²/20, x = 0…10, its edge x = 0 pushed on along the parabola to the
    /// plane z = 0.45, which it meets at x = ±3: 10 · (arc(10) + arc(3)), a spline's face.
    #[test]
    fn a_target_crossing_the_sheet_cuts_the_extension_past_the_edge() {
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: -FRAC_PI_2, sweep: PI }];
        let half = crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap();
        assert!(rel(area(&half), 200.0 * PI) < 1e-6, "{}", area(&half));
        let low = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, -9.0, 0.0), Vec3::Y).unwrap());
        let out = extend_surface(&half, &[Vec3::new(0.0, -10.0, 10.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&low), true)).unwrap();
        let want = 200.0 * (PI + 0.9f64.det_acos());
        assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (1, 4));

        let level = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 0.45), Vec3::Z).unwrap());
        let out = extend_surface(&parabola(), &[Vec3::new(0.0, 5.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&level), true)).unwrap();
        let want = 10.0 * (parabola_arc(10.0) + parabola_arc(3.0));
        assert!(rel(area(&out), want) < 1e-6, "{} vs {want}", area(&out));
        assert_eq!((out.face_count(), edges(&out)), (1, 4));
    }

    /// Round a cylinder the extension goes on until just short of closing on the sheet itself
    /// (#38413). Radius 10, 20 high, so 200 a radian; the lengths tried double from 1.25 times the
    /// straight distance to the plane.
    ///
    /// The sheet 0°…100°, its edge at 100° pushed on, 260° = 45.38 left open. The plane 10 cos 140°
    /// = −7.660 along the direction 170° crosses at 170° ± 140°: 30°, in the sheet, and 310°, 210° =
    /// 36.65 past the edge. The edge stands 10 cos 70° = 3.420 along it, 11.081 away, so 13.9, 27.7
    /// and 55.4 are tried, the second short of the crossing, the third past the full turn. The sheet
    /// goes on to 310°: 200 · 310° = 1082.104.
    ///
    /// The same sheet up to the plane 10 cos 30° = 8.660 along 280°, which crosses at 250° and
    /// 310°, both past the edge: 18.660 away, so 23.3 and 46.7 are tried, the first short of 150°
    /// = 26.18, the second past 45.38. The sheet goes on to 250°, the first crossing: 200 · 250°
    /// = 872.665, one face, nothing of the part past 310°.
    ///
    /// The half cylinder −90°…90° up to x = 9 is crossed at ±25.84° only: past its edge at −90°
    /// the plane comes again 244° on, past the 180° left open. Refused, saying so.
    #[test]
    fn a_target_far_round_is_reached_short_of_closing_on_the_sheet() {
        let sheet = |start: f64, sweep: f64| {
            let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start, sweep }];
            crate::extrude_sheet(&Plane::XY, &[arc], 0.0, 20.0).unwrap()
        };
        let across = |normal: f64, half: f64| {
            let n = Vec3::new(normal.to_radians().det_cos(), normal.to_radians().det_sin(), 0.0);
            SplitTool::Plane(Plane::from_normal(n * (10.0 * half.to_radians().det_cos()), n).unwrap())
        };
        let s = sheet(0.0, 100f64.to_radians());
        let edge = [Vec3::new(10.0 * 100f64.to_radians().det_cos(), 10.0 * 100f64.to_radians().det_sin(), 10.0)];
        for (target, turned) in [(across(170.0, 140.0), 310f64), (across(280.0, 30.0), 250f64)] {
            let out = extend_surface(&s, &edge, &with(ExtendMode::Natural, ExtendLimit::UpTo(&target), true)).unwrap();
            let want = 200.0 * turned.to_radians();
            assert!(rel(area(&out), want) < 1e-6, "{turned}°: {} vs {want}", area(&out));
            assert_eq!((out.face_count(), edges(&out)), (1, 4), "{turned}°");
        }
        let twice = SplitTool::Plane(Plane::from_normal(Vec3::new(9.0, 0.0, 0.0), Vec3::X).unwrap());
        let half = sheet(-FRAC_PI_2, PI);
        let e = opts_err(&half, &[Vec3::new(0.0, -10.0, 10.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&twice), true));
        assert!(e.contains("crosses the sheet itself") && e.contains("doesn't reach a crossing past the picked edge"), "{e}");
    }

    /// A face beside the one that grows, crossed by the target, stays whole too (#38413). The walls
    /// over (0, 0)–(10, 0)–(−10, 10), 10 high: 10 · (10 + √500). The first wall's free edge at
    /// (0, 0) pushed along −x up to the plane x = −5 adds 10 · 5; the plane also crosses the second
    /// wall, at y = 7.5, which came out cut there.
    #[test]
    fn a_face_beside_crossed_by_the_target_is_kept_whole() {
        let corner = Vec2::new(10.0, 0.0);
        let walls = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: corner }, Seg2::Line { a: corner, b: Vec2::new(-10.0, 10.0) }];
        let s = crate::extrude_sheet(&Plane::XY, &[walls], 0.0, 10.0).unwrap();
        let before = 10.0 * (10.0 + 500f64.sqrt());
        assert!(rel(area(&s), before) < 1e-9, "{}", area(&s));
        let target = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
        let out = extend_surface(&s, &[Vec3::new(0.0, 0.0, 5.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&target), true)).unwrap();
        assert!(rel(area(&out), before + 50.0) < 1e-9, "{} vs {}", area(&out), before + 50.0);
        assert_eq!(out.face_count(), 2);
    }

    /// Up to a target, the faces kept are told by the face each piece is of, not by a Trim's
    /// picks: a sheet with more faces than a Trim takes points (10,000) still extends. The plate
    /// with three zigzag walls apart from it, 3,334 faces each (the polylines (100 + i, 10 r +
    /// i mod 2) for i = 0…3,334, r = 0, 1, 2, swept z = 0…1, each face √2), its edge x = 20 up
    /// to the plane x = 25: 20 × 5 more, the walls kept as they were.
    #[test]
    fn up_to_a_target_on_a_sheet_of_many_faces() {
        let zigzag = |r: usize| -> Vec<Seg2> {
            let y = |i: usize| (10 * r + i % 2) as f64;
            (0..3_334).map(|i| Seg2::Line { a: Vec2::new(100.0 + i as f64, y(i)), b: Vec2::new(101.0 + i as f64, y(i + 1)) }).collect()
        };
        let walls = crate::extrude_sheet(&Plane::XY, &[zigzag(0), zigzag(1), zigzag(2)], 0.0, 1.0).unwrap();
        assert_eq!(walls.face_count(), 10_002);
        let sheet = crate::stitch(&[&plate(), &walls], 0.0).unwrap();
        let before = area(&sheet);
        assert!(rel(before, 400.0 + 10_002.0 * SQRT_2) < 1e-9, "{before}");
        let near = SplitTool::Plane(Plane::from_normal(Vec3::new(25.0, 0.0, 0.0), Vec3::X).unwrap());
        let out = extend_surface(&sheet, &[Vec3::new(20.0, 10.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&near), true)).unwrap();
        assert!(rel(area(&out), before + 100.0) < 1e-6, "{} vs {}", area(&out), before + 100.0);
        assert_eq!(out.face_count(), 10_003);
    }

    /// Two strips extended at each other with a part of the sheet apart from them whose edge lies
    /// on the 30° strip's top edge as it grows: the flat rectangle at z = 2.5, x = 20 + 5 cos 30°
    /// … + 5, y = 22…28, its edge x = 20 + 5 cos 30° on the line of that strip's top, which runs on
    /// to y = 20 + 2.5 / tan 15° = 29.33. The strips meet as without it (660 + 30 + the two
    /// triangles) and the rectangle stays apart: no edge of it is sewn to the strip.
    #[test]
    fn a_part_apart_stays_apart_when_two_strips_meet() {
        let (a, b) = (30f64.to_radians(), 15f64.to_radians());
        let x = 20.0 + 5.0 * a.det_cos();
        let shelf = flat(2.5, x, x + 5.0, 22.0, 28.0);
        let s = with_apart(&shelf);
        let grow = 25.0 * a.det_sin() / (2.0 * b.det_tan()) + 64.0 * b.det_sin() / (2.0 * a.det_tan());
        let out = extend_surface(&s, &[end_on_x(30.0, 5.0), end_on_y(15.0, 8.0)], &at_each_other()).unwrap();
        assert!(rel(area(&out), 690.0 + grow) < 1e-6, "{} vs {}", area(&out), 690.0 + grow);
        assert_eq!(out.face_count(), 4);
        let strip = out.face_at(Vec3::new(20.0 + 2.5 * a.det_cos(), 10.0, 1.25), 1e-6).unwrap();
        let shelf_now = out.face_at(Vec3::new(x + 2.5, 25.0, 2.5), 1e-6).unwrap();
        assert!(joints(&out, strip, shelf_now).is_empty(), "{:?}", joints(&out, strip, shelf_now));
        assert!(rel(face_area(&out, shelf_now), 30.0) < 1e-9);
    }

    /// How far two faces are continued at each other goes by their own size, not the sheet's: the
    /// issue's sheet with a rectangle apart from it 20,000 km off (x = 2·10⁷…+10, y = 0…10)
    /// still meets as without it (660 + the two triangles), the rectangle as it was. By the
    /// sheet's size the first reach alone would be past the most an extension goes.
    #[test]
    fn a_far_part_apart_does_not_stop_two_strips_meeting() {
        let (a, b) = (30f64.to_radians(), 15f64.to_radians());
        let far = 2e7;
        let s = with_apart(&flat(0.0, far, far + 10.0, 0.0, 10.0));
        let grow = 25.0 * a.det_sin() / (2.0 * b.det_tan()) + 64.0 * b.det_sin() / (2.0 * a.det_tan());
        let out = extend_surface(&s, &[end_on_x(30.0, 5.0), end_on_y(15.0, 8.0)], &at_each_other()).unwrap();
        assert!(rel(area(&out), 760.0 + grow) < 1e-6, "{} vs {}", area(&out), 760.0 + grow);
        assert_eq!(out.face_count(), 4);
        let apart = out.face_at(Vec3::new(far + 5.0, 5.0, 0.0), 1e-6).unwrap();
        assert!(rel(face_area(&out, apart), 100.0) < 1e-9);
    }

    /// The biquadratic sheet over 0…20 × 0…20 with heights z_ij = [[0, 1, 0], [1, 4, 1],
    /// [0, 1, 0]] at (10 i, 10 j): 1.5 high in the middle, its edges x = 20 and y = 20 the arcs
    /// z = 2t(1 − t) (t = y / 20 and x / 20), its corner (20, 20, 0).
    fn dome() -> Body {
        let z = [[0.0, 1.0, 0.0], [1.0, 4.0, 1.0], [0.0, 1.0, 0.0]];
        let mut points = Vec::new();
        for j in 0..3 {
            for (i, row) in z.iter().enumerate() {
                points.push(Vec3::new(10.0 * i as f64, 10.0 * j as f64, row[j]));
            }
        }
        let knots = [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        let surface = solidcraft_geom::bspline::NurbsSurface::new([2, 2], knots, &points, &[1.0; 9]).unwrap();
        crate::nurbs_sheet(&surface).unwrap()
    }

    /// The dome's height at (x, y) (its Bernstein form).
    fn dome_z(x: f64, y: f64) -> f64 {
        let z = [[0.0, 1.0, 0.0], [1.0, 4.0, 1.0], [0.0, 1.0, 0.0]];
        let bern = |t: f64| [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
        let (bu, bv) = (bern(x / 20.0), bern(y / 20.0));
        (0..3).flat_map(|i| (0..3).map(move |j| (i, j))).map(|(i, j)| bu[i] * bv[j] * z[i][j]).sum()
    }

    /// Curved strips at each other on a curved base: law strips (30°, 5 long; 15°, 8 long) off
    /// the edges `x_edge` and `y_edge` of `base`, which meet at `corner`, extended at each other.
    /// The sheet is valid, three faces, larger than before; the two strips share one edge, ending
    /// at the corner, every point of which lies on both strips and on each strip's own surface
    /// continued (the strip alone extended 20 past its end edge, or as near that as `mode`
    /// continues it), and every point of the strips' edges lies on its own surface continued.
    /// By a distance, the
    /// first strip's end edge alone grows that strip, one edge more.
    fn curved_strips_meet(base: &Body, x_edge: Vec3, y_edge: Vec3, corner: Vec3, mode: ExtendMode) {
        let one = extend_surface(base, &[x_edge], &law(30.0, ExtendLimit::Distance(5.0))).unwrap();
        let s = extend_surface(&one, &[y_edge], &law(15.0, ExtendLimit::Distance(8.0))).unwrap();
        let picks = ends_at(&s, corner);
        assert_eq!(picks.len(), 2, "{picks:?}");
        // By a distance, the first strip's end edge alone: it grows, its side free past the corner.
        let alone = extend_surface(&s, &picks[..1], &with(mode, ExtendLimit::Distance(2.0), true)).unwrap();
        assert_eq!((alone.face_count(), edges(&alone)), (3, edges(&s) + 1));
        assert!(area(&alone) > area(&s) && crate::validity(&alone).ok(), "{:?}", crate::validity(&alone));
        let out = extend_surface(&s, &picks, &at_each_other_in(mode)).unwrap();
        assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
        assert_eq!(out.face_count(), 3);
        assert!(area(&out) > area(&s), "{} vs {}", area(&out), area(&s));
        let tol = 10.0 * out.tolerance();
        let mut now = Vec::new();
        let mut own = Vec::new();
        for pick in &picks {
            let f = s.face_at(*pick, 1e-6).unwrap();
            let inside = crate::surface_untrim::face_point(&s, f).unwrap();
            now.push(out.face_at(inside, 1e-6).unwrap());
            let alone = crate::surfaces::taken(&s, s.record(), &[(f, false)]).unwrap();
            // As far as the mode continues it, up to 20.
            let ext =
                [20.0, 15.0, 12.0, 10.0].into_iter().find_map(|d| extend_surface(&alone, &[*pick], &with(mode, ExtendLimit::Distance(d), true)).ok());
            own.push(ext.unwrap());
        }
        let joint = joints(&out, now[0], now[1]);
        let [(j, ends)] = joint.as_slice() else { panic!("{joint:?}") };
        assert!(ends.iter().any(|e| e.dist(corner) < tol), "{ends:?} vs {corner:?}");
        let r = out.record();
        let edge = &r.edges[*j];
        let curve = ExactCurve::read(edge.parameters()).unwrap();
        let [t0, t1] = edge.interval;
        let alone = |f: usize| crate::surfaces::taken(&out, r, &[(f, false)]).unwrap();
        let (a, b) = (alone(now[0]), alone(now[1]));
        for k in 0..=16 {
            let p = curve.point(t0 + (t1 - t0) * k as f64 / 16.0).unwrap();
            assert!(a.face_at(p, tol).is_some() && b.face_at(p, tol).is_some(), "{p:?}");
            assert!(own[0].face_at(p, tol).is_some() && own[1].face_at(p, tol).is_some(), "{p:?}");
        }
        for (f, ext) in now.iter().zip(&own) {
            for e in face_edges(r, *f) {
                let edge = &r.edges[e];
                let c = ExactCurve::read(edge.parameters()).unwrap();
                let [t0, t1] = edge.interval;
                for k in 0..=8 {
                    let p = c.point(t0 + (t1 - t0) * k as f64 / 8.0).unwrap();
                    assert!(ext.face_at(p, tol).is_some(), "face {f}, edge {e}: {p:?}");
                }
            }
        }
    }

    /// The dome untrimmed: strips off its arcs x = 20 and y = 20, meeting at (20, 20, 0), each
    /// continued naturally and tangent. Keeping its curvature they meet too (#32920; they were
    /// refused while a strip's rounding bound stopped it near 5 mm): a valid sheet of three faces,
    /// larger than before, the strips sharing one edge that ends at the corner. A strip continued
    /// with its curvature is another surface for each distance, so the strips are not compared
    /// with one continued alone, as [`curved_strips_meet`] compares the other two.
    #[test]
    fn curved_strips_on_a_spline_base_meet_at_each_other() {
        let (x_edge, y_edge, corner) = (Vec3::new(20.0, 10.0, 0.5), Vec3::new(10.0, 20.0, 0.5), Vec3::new(20.0, 20.0, 0.0));
        for mode in [ExtendMode::Natural, ExtendMode::Tangent] {
            curved_strips_meet(&dome(), x_edge, y_edge, corner, mode);
        }
        let one = extend_surface(&dome(), &[x_edge], &law(30.0, ExtendLimit::Distance(5.0))).unwrap();
        let s = extend_surface(&one, &[y_edge], &law(15.0, ExtendLimit::Distance(8.0))).unwrap();
        let picks = ends_at(&s, corner);
        let out = extend_surface(&s, &picks, &at_each_other_in(ExtendMode::Curvature)).unwrap();
        assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
        assert_eq!(out.face_count(), 3);
        assert!(area(&out) > area(&s), "{} vs {}", area(&out), area(&s));
        let now: Vec<usize> = picks
            .iter()
            .map(|pick| out.face_at(crate::surface_untrim::face_point(&s, s.face_at(*pick, 1e-6).unwrap()).unwrap(), 1e-6).unwrap())
            .collect();
        let joint = joints(&out, now[0], now[1]);
        let [(_, ends)] = joint.as_slice() else { panic!("{joint:?}") };
        assert!(ends.iter().any(|e| e.dist(corner) < 10.0 * out.tolerance()), "{ends:?} vs {corner:?}");
    }

    /// The quarter cylinder strip (radius 10, heights 0…20): a cone strip off its top arc and a
    /// plane strip off its straight side at 90°, meeting at (0, 10, 20).
    #[test]
    fn strips_on_a_cylinder_meet_at_each_other() {
        let top = Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0);
        for mode in CONTINUED {
            curved_strips_meet(&cylinder_strip(FRAC_PI_2), top, Vec3::new(0.0, 10.0, 10.0), Vec3::new(0.0, 10.0, 20.0), mode);
        }
    }

    /// The dome trimmed at x = 17 (a trimmed edge, no side of its surface's box): strips off that
    /// edge and off y = 20, meeting at (17, 20, 2 · 0.85 · 0.15).
    #[test]
    fn curved_strips_on_a_trimmed_spline_base_meet_at_each_other() {
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(17.0, 0.0, 0.0), Vec3::X).unwrap());
        let trimmed = crate::trim(&dome(), &cut, Vec3::new(5.0, 10.0, dome_z(5.0, 10.0))).unwrap();
        let corner = Vec3::new(17.0, 20.0, dome_z(17.0, 20.0));
        assert!((corner.z - 2.0 * 0.85 * 0.15).abs() < 1e-12);
        curved_strips_meet(&trimmed, Vec3::new(17.0, 10.0, dome_z(17.0, 10.0)), Vec3::new(8.5, 20.0, dome_z(8.5, 20.0)), corner, ExtendMode::Natural);
    }

    /// Hostile and unsupported requests are refused, never panic.
    #[test]
    fn hostile_requests_are_refused() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for d in [0.0, f64::NAN, f64::INFINITY, 1e9, -1e9, -10.0] {
            assert!(extend_surface(&s, &at, &natural(d)).is_err(), "{d}");
        }
        // -1 is valid: the edge x = 10 pulled back to x = 9, 9 by 10
        let pulled = extend_surface(&s, &at, &natural(-1.0)).unwrap();
        assert!((area(&pulled) - 90.0).abs() < 1e-9, "{}", area(&pulled));
        assert!(extend_surface(&s, &[], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &[Vec3::new(f64::NAN, 0.0, 0.0)], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &vec![Vec3::ZERO; MAX_PICKS + 1], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &[Vec3::new(50.0, 50.0, 0.0)], &natural(1.0)).is_err());
        assert!(extend_surface(&s, &at, &with(ExtendMode::Tangent, ExtendLimit::Bounds, true)).is_err());
        // A solid's edges lie between two faces.
        let b = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert!(extend_surface(&b, &[Vec3::new(10.0, 5.0, 10.0)], &natural(1.0)).is_err());
        // A hole's edge.
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0).reversed()],
        };
        let holed = patch_region(&Plane::XY, &r).unwrap();
        let e = extend_surface(&holed, &[Vec3::new(13.0, 10.0, 0.0)], &with(ExtendMode::Tangent, ExtendLimit::Distance(1.0), true)).unwrap_err();
        assert!(e.to_string().contains("hole"), "{e}");
        // A target the extension never reaches (behind the edge).
        let behind = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
        assert!(extend_surface(&s, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&behind), true)).is_err());
    }

    /// Matrix 15 (#32917): a flat strip z = 0 (x 0…10, y −10…130) extended along +x up to a
    /// flat B-spline wall on x = 25 that spans only y 0…120: the extension overruns the wall's
    /// box, so the wall's surface is continued past y = 0 and y = 120 (straight, in its plane),
    /// and the strip ends on it across its whole width: 140 × 25 = 3500.
    #[test]
    fn extend_up_to_a_short_spline_face_continues_it() {
        let outer = Loop2::polygon(&[Vec2::new(0.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 130.0), Vec2::new(0.0, 130.0)]);
        let strip = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
        let corners = [[25.0, 0.0, -30.0], [25.0, 120.0, -30.0], [25.0, 0.0, 30.0], [25.0, 120.0, 30.0]];
        let points: Vec<Vec3> = corners.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
        let knots = [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]];
        let wall = crate::nurbs_sheet(&solidcraft_geom::bspline::NurbsSurface::new([1, 1], knots, &points, &[1.0; 4]).unwrap()).unwrap();
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let up = extend_surface(&strip, &[Vec3::new(10.0, 60.0, 0.0)], &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        assert!(rel(area(&up), 3500.0) < 1e-9, "{}", area(&up));
        let bb = measure(&up).unwrap().bbox;
        assert!((bb.max.x - 25.0).abs() < 1e-9, "{bb:?}");
    }

    /// A flat U on z = 0: legs x 0…10 and 30…40 up from a base x 0…40, y −10…0, the left one to y = 30
    /// and the right one to y = `right`.
    fn u_sheet(right: f64) -> Body {
        let corners = [[0.0, -10.0], [40.0, -10.0], [40.0, right], [30.0, right], [30.0, 0.0], [10.0, 0.0], [10.0, 30.0], [0.0, 30.0]];
        let outer = Loop2::polygon(&corners.map(|c| Vec2::new(c[0], c[1])));
        patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
    }

    /// `sheet` extended past the edges at `at` up to the wall z −5…5 on the cubic from (`x0`, 45) to
    /// (`x1`, 45), its inner points 1 above and 1 below, by its face or as a `whole` body: the area. The
    /// wall's mean height over its own width is 45, and it leaves each end rising by 3 / (`x1` − `x0`).
    fn up_to_s_wall(sheet: &Body, at: &[[f64; 2]], x0: f64, x1: f64, whole: bool) -> f64 {
        let third = (x1 - x0) / 3.0;
        let cubic =
            Seg2::Cubic { p0: Vec2::new(x0, 45.0), p1: Vec2::new(x0 + third, 46.0), p2: Vec2::new(x1 - third, 44.0), p3: Vec2::new(x1, 45.0) };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![cubic]], -5.0, 5.0).unwrap();
        let at: Vec<Vec3> = at.iter().map(|p| Vec3::new(p[0], p[1], 0.0)).collect();
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let to = if whole { ExtendLimit::UpToBody(&wall) } else { ExtendLimit::UpTo(&tool) };
        area(&extend_surface(sheet, &at, &with(ExtendMode::Natural, to, true)).unwrap())
    }

    /// The left leg of a U (base 400, legs 300 and 600: the right one reaches y = 60) extended up to a
    /// wall exactly as wide as it at y = 45 in the mean (#42540): 10 × 15 more, 1450. The wall parts the
    /// extension from the leg as it is; continued, it would cut the right leg too, at 45 + 0.3 × 25 =
    /// 52.5 in the mean, 75 off.
    #[test]
    fn extend_up_to_a_spline_wall_as_wide_as_the_leg_leaves_the_other_leg_whole() {
        for whole in [false, true] {
            let a = up_to_s_wall(&u_sheet(60.0), &[[5.0, 30.0]], 0.0, 10.0, whole);
            assert!(rel(a, 1450.0) < 1e-6, "{a}");
        }
    }

    /// The same with a square of 100 apart from it in the same body: it doesn't grow, and the wall has
    /// nothing to part it from, 1550.
    #[test]
    fn extend_up_to_a_spline_wall_as_wide_as_the_leg_with_a_sheet_apart_in_the_body() {
        let square =
            Region2 { outer: Loop2::polygon(&[[60.0, 0.0], [70.0, 0.0], [70.0, 10.0], [60.0, 10.0]].map(|c| Vec2::new(c[0], c[1]))), holes: vec![] };
        let both = crate::stitch(&[&u_sheet(60.0), &patch_region(&Plane::XY, &square).unwrap()], 0.0).unwrap();
        assert_eq!(both.face_count(), 2);
        for whole in [false, true] {
            let a = up_to_s_wall(&both, &[[5.0, 30.0]], 0.0, 10.0, whole);
            assert!(rel(a, 1550.0) < 1e-6, "{a}");
        }
    }

    /// An Angle strip on the left leg up to a wall exactly as wide: flat, 10 × 15 more, 1450; at 30° the
    /// same 15 in y along the slope, 1300 + 150 / cos 30° = 1473.205. The strip's surface is fitted to a
    /// tolerance, so to 1e-5.
    #[test]
    fn an_angle_strip_up_to_a_spline_wall_as_wide_as_the_edge() {
        let third = 10.0 / 3.0;
        let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 45.0), p1: Vec2::new(third, 46.0), p2: Vec2::new(2.0 * third, 44.0), p3: Vec2::new(10.0, 45.0) };
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![cubic]], -20.0, 20.0).unwrap();
        let tool = SplitTool::Face { body: &wall, face: 0 };
        for (angle, want) in [(0.0, 1450.0), (30.0, 1300.0 + 300.0 / 3.0_f64.sqrt())] {
            let a = area(&extend_surface(&u_sheet(60.0), &[Vec3::new(5.0, 30.0, 0.0)], &law(angle, ExtendLimit::UpTo(&tool))).unwrap());
            assert!(rel(a, want) < 1e-5, "{angle}: {a}");
        }
    }

    /// Both legs of the U of 1000, each to y = 30, extended at once. The wall over the left one alone
    /// parts that extension, but not the other, so it is continued to it: 10 × 15 and 10 × 22.5 more,
    /// 1375. The wall over the gap alone ends on the inner sides of both and is continued both ways, at
    /// 45 − 0.15 × 5 and 45 + 0.15 × 5 in the mean: 142.5 and 157.5 more, 1300.
    #[test]
    fn extend_of_two_legs_up_to_a_spline_wall_over_one_or_between_them_reaches_both() {
        let both = [[5.0, 30.0], [35.0, 30.0]];
        for whole in [false, true] {
            let a = up_to_s_wall(&u_sheet(30.0), &both, 0.0, 10.0, whole);
            assert!(rel(a, 1375.0) < 1e-6, "{a}");
        }
        let a = up_to_s_wall(&u_sheet(30.0), &both, 10.0, 30.0, false);
        assert!(rel(a, 1300.0) < 1e-6, "{a}");
    }

    /// Issue #34349: an imported STEP full-turn cylinder wall whose opposite rim vertex lies at a
    /// different angle from its free rim vertex gets its seam inserted across the opposite rim,
    /// splitting that rim into two edges (4 edges on the cylinder face instead of 3). Extending
    /// the free rim by 1 mm must succeed both when an unrelated face sits in the same surface
    /// body and when stitched to a cap on the split opposite rim, growing the area by
    /// `2 * pi * r * d`.
    #[test]
    fn issue_34349_full_turn_cylinder_with_split_opposite_rim_extends_in_multi_face_body() {
        // STEP open shell: full-turn cylinder r = 5 over z in [0, 10] stitched to a top cap at
        // z = 10, with the bottom free rim's vertex at (-5, 0, 0) and the top rim's vertex at
        // (5, 0, 10). Seam insertion starts at (-5, 0, 0) and splits the top rim into two edges
        // (4 edges on the cylinder face).
        let step = concat!(
            "ISO-10303-21;\nHEADER;\n",
            "FILE_DESCRIPTION((''),'2;1');\n",
            "FILE_NAME('hole.step','2026-01-01',(''),(''),'','','');\n",
            "FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\n",
            "ENDSEC;\nDATA;\n",
            "#1=CARTESIAN_POINT('',(0.,0.,0.));\n",
            "#2=DIRECTION('',(0.,0.,1.));\n",
            "#3=DIRECTION('',(1.,0.,0.));\n",
            "#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n",
            "#5=CYLINDRICAL_SURFACE('',#4,5.);\n",
            "#6=CARTESIAN_POINT('',(0.,0.,10.));\n",
            "#7=AXIS2_PLACEMENT_3D('',#6,#2,#3);\n",
            "#8=PLANE('',#7);\n",
            "#11=CARTESIAN_POINT('',(5.,0.,10.));\n",
            "#12=VERTEX_POINT('',#11);\n",
            "#13=CARTESIAN_POINT('',(-5.,0.,0.));\n",
            "#14=VERTEX_POINT('',#13);\n",
            "#15=CIRCLE('',#7,5.);\n",
            "#16=CIRCLE('',#4,5.);\n",
            "#17=EDGE_CURVE('',#12,#12,#15,.T.);\n",
            "#18=EDGE_CURVE('',#14,#14,#16,.T.);\n",
            "#19=ORIENTED_EDGE('',*,*,#17,.F.);\n",
            "#20=EDGE_LOOP('',(#19));\n",
            "#21=FACE_BOUND('',#20,.T.);\n",
            "#22=ORIENTED_EDGE('',*,*,#18,.T.);\n",
            "#23=EDGE_LOOP('',(#22));\n",
            "#24=FACE_BOUND('',#23,.T.);\n",
            "#25=ADVANCED_FACE('',(#21,#24),#5,.T.);\n",
            "#26=ORIENTED_EDGE('',*,*,#17,.T.);\n",
            "#27=EDGE_LOOP('',(#26));\n",
            "#28=FACE_OUTER_BOUND('',#27,.T.);\n",
            "#29=ADVANCED_FACE('',(#28),#8,.T.);\n",
            "#30=OPEN_SHELL('',(#25,#29));\n",
            "#31=SHELL_BASED_SURFACE_MODEL('Hole',(#30));\n",
            "#32=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#31),#40);\n",
            "#40=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#41))GLOBAL_UNIT_ASSIGNED_CONTEXT((#42,#43,#44))REPRESENTATION_CONTEXT('',''));\n",
            "#41=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#42,'','');\n",
            "#42=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n",
            "#43=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n",
            "#44=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n",
            "ENDSEC;\nEND-ISO-10303-21;\n",
        );
        let imp = crate::step_import(step).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let stitched = &imp.bodies[0].body;
        assert_eq!(stitched.face_count(), 2);

        let cyl_face = stitched.face_at(Vec3::new(0.0, 5.0, 5.0), 1e-4).unwrap();
        let alone = crate::surfaces::taken(stitched, stitched.record(), &[(cyl_face, false)]).unwrap();
        assert_eq!(alone.edge_count(), 4, "STEP seam insertion should split the opposite rim");
        let free_rim = Vec3::new(0.0, 5.0, 0.0);

        // Control: unstitched alone succeeds.
        let grown_alone = extend_surface(&alone, &[free_rim], &natural(1.0)).unwrap();
        assert!(rel(area(&grown_alone) - area(&alone), 10.0 * PI) < 1e-3);

        // 1. Disconnected body: the imported cylinder plus an unrelated planar face.
        let other = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(30.0, 0.0) }]], 0.0, 10.0).unwrap();
        let with_unrelated = crate::surfaces::sheet_of(
            vec![
                (alone.record().clone(), vec![record::from_face(0, 0, Change::Kept)]),
                (other.record().clone(), vec![record::from_face(1, 0, Change::Kept)]),
            ],
            false,
            &[&alone, &other],
        )
        .unwrap();
        for (d, opts) in [
            (1.0, natural(1.0)),
            (0.1, with(ExtendMode::Natural, ExtendLimit::Distance(0.1), false)),
            (1.0, with(ExtendMode::Tangent, ExtendLimit::Distance(1.0), false)),
        ] {
            let out = extend_surface(&with_unrelated, &[free_rim], &opts).unwrap_or_else(|e| panic!("unrelated-face extend ({opts:?}) failed: {e}"));
            assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
            assert_eq!(out.face_count(), 2);
            // The far rim keeps its two pieces: the wall's 4 edges and the flat face's 4.
            assert_eq!(out.edge_count(), 8);
            assert!(rel(area(&out) - area(&with_unrelated), 10.0 * PI * d) < 1e-3);
        }

        // 2. Connected body: the imported cylinder stitched to its split top cap at z = 10.
        let out = extend_surface(stitched, &[free_rim], &natural(1.0)).unwrap_or_else(|e| panic!("stitched-cap extend failed: {e}"));
        assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
        assert_eq!(out.face_count(), 2);
        assert!(rel(area(&out) - area(stitched), 10.0 * PI) < 1e-3);
        // Top rim at z = 10 must remain sewn to the cap (no free boundary at z = 10).
        let free_top = out
            .record()
            .edges
            .iter()
            .filter(|e| e.uses.len() == 1)
            .filter(|e| e.vertices.iter().filter_map(|&v| out.record().vertices.get(v as usize)).all(|v| (v.point[2] - 10.0).abs() < 1e-6))
            .count();
        assert_eq!(free_top, 0, "split top rim parted from its cap");
    }

    /// Issue #34349 review: a lone imported cylinder wall whose far rim was split by STEP seam
    /// insertion must keep its far rim as one closed circle (3 edges total) after extending its
    /// near rim, so a later Extend and Patch on the far rim both build as on `main`.
    #[test]
    fn issue_34349_lone_imported_wall_with_split_far_rim_keeps_whole_far_rim() {
        let step = concat!(
            "ISO-10303-21;\nHEADER;\n",
            "FILE_DESCRIPTION((''),'2;1');\n",
            "FILE_NAME('wall.step','2026-01-01',(''),(''),'','','');\n",
            "FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\n",
            "ENDSEC;\nDATA;\n",
            "#1=CARTESIAN_POINT('',(0.,0.,0.));\n",
            "#2=DIRECTION('',(0.,0.,1.));\n",
            "#3=DIRECTION('',(1.,0.,0.));\n",
            "#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n",
            "#5=CYLINDRICAL_SURFACE('',#4,5.);\n",
            "#6=CARTESIAN_POINT('',(0.,0.,10.));\n",
            "#7=AXIS2_PLACEMENT_3D('',#6,#2,#3);\n",
            "#11=CARTESIAN_POINT('',(5.,0.,10.));\n",
            "#12=VERTEX_POINT('',#11);\n",
            "#13=CARTESIAN_POINT('',(-5.,0.,0.));\n",
            "#14=VERTEX_POINT('',#13);\n",
            "#15=CIRCLE('',#7,5.);\n",
            "#16=CIRCLE('',#4,5.);\n",
            "#17=EDGE_CURVE('',#12,#12,#15,.T.);\n",
            "#18=EDGE_CURVE('',#14,#14,#16,.T.);\n",
            "#19=ORIENTED_EDGE('',*,*,#17,.F.);\n",
            "#20=EDGE_LOOP('',(#19));\n",
            "#21=FACE_BOUND('',#20,.T.);\n",
            "#22=ORIENTED_EDGE('',*,*,#18,.T.);\n",
            "#23=EDGE_LOOP('',(#22));\n",
            "#24=FACE_BOUND('',#23,.T.);\n",
            "#25=ADVANCED_FACE('',(#21,#24),#5,.T.);\n",
            "#30=OPEN_SHELL('',(#25));\n",
            "#31=SHELL_BASED_SURFACE_MODEL('Wall',(#30));\n",
            "#32=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#31),#40);\n",
            "#40=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#41))GLOBAL_UNIT_ASSIGNED_CONTEXT((#42,#43,#44))REPRESENTATION_CONTEXT('',''));\n",
            "#41=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#42,'','');\n",
            "#42=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n",
            "#43=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n",
            "#44=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n",
            "ENDSEC;\nEND-ISO-10303-21;\n",
        );
        let imp = crate::step_import(step).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let wall = &imp.bodies[0].body;
        assert_eq!(wall.face_count(), 1);
        assert_eq!(wall.edge_count(), 4, "STEP seam insertion should split the far rim");

        // 1. Extend on the near rim: lone wall rebuilds with 3 edges (far rim one closed circle).
        let near_rim = Vec3::new(0.0, 5.0, 0.0);
        let far_rim = Vec3::new(0.0, 5.0, 10.0);
        let grown = extend_surface(wall, &[near_rim], &natural(1.0)).unwrap();
        assert!(crate::validity(&grown).ok(), "{:?}", crate::validity(&grown));
        assert_eq!(grown.face_count(), 1);
        assert_eq!(grown.edge_count(), 3, "lone wall must keep its far rim whole (3 edges)");
        assert!(rel(area(&grown) - area(wall), 10.0 * PI) < 1e-3);

        // Both rims at once, the far one picked on either of its two pieces, which the near rim's
        // extension joins: each rim moves by 1, so the wall is 12 high.
        for y in [5.0, -5.0] {
            let both = extend_surface(wall, &[near_rim, Vec3::new(0.0, y, 10.0)], &natural(1.0)).unwrap();
            assert!(rel(area(&both), 120.0 * PI) < 1e-9, "far rim at y = {y}: {}", area(&both));
        }

        // 2. Extend on the far rim builds cleanly with one whole rim edge.
        let extended_far = extend_surface(&grown, &[far_rim], &natural(1.0)).unwrap();
        assert!(crate::validity(&extended_far).ok(), "{:?}", crate::validity(&extended_far));
        assert_eq!(extended_far.edge_count(), 3);
        assert!(rel(area(&extended_far) - area(&grown), 10.0 * PI) < 1e-3);

        // 3. Patch on the far rim builds a closed disc cap from the single circle edge.
        let cap = crate::surfaces::patch_edges(&grown, &[far_rim]).unwrap();
        assert!(crate::validity(&cap).ok(), "{:?}", crate::validity(&cap));
        assert_eq!(cap.face_count(), 1);
        assert!(rel(area(&cap), 25.0 * PI) < 1e-3);
    }

    #[test]
    fn issue_34349_lidded_wall_curvature_extend_keeps_main_face_order() {
        let r = 5.3248_f64;
        let h = 19.609_f64;
        let a_free = (-25.1_f64).to_radians();
        let a_lid = (-26.1_f64).to_radians();
        let (xf, yf) = (r * a_free.det_cos(), r * a_free.det_sin());
        let (xl, yl) = (r * a_lid.det_cos(), r * a_lid.det_sin());
        let step = format!(
            "ISO-10303-21;\nHEADER;\n\
             FILE_DESCRIPTION((''),'2;1');\n\
             FILE_NAME('lidded.step','2026-01-01',(''),(''),'','','');\n\
             FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\n\
             ENDSEC;\nDATA;\n\
             #1=CARTESIAN_POINT('',(0.,0.,0.));\n\
             #2=DIRECTION('',(0.,0.,1.));\n\
             #3=DIRECTION('',(1.,0.,0.));\n\
             #4=AXIS2_PLACEMENT_3D('',#1,#2,#3);\n\
             #5=CYLINDRICAL_SURFACE('',#4,{r});\n\
             #6=CARTESIAN_POINT('',(0.,0.,{h}));\n\
             #7=AXIS2_PLACEMENT_3D('',#6,#2,#3);\n\
             #8=PLANE('',#7);\n\
             #11=CARTESIAN_POINT('',({xl:.12},{yl:.12},{h}));\n\
             #12=VERTEX_POINT('',#11);\n\
             #13=CARTESIAN_POINT('',({xf:.12},{yf:.12},0.));\n\
             #14=VERTEX_POINT('',#13);\n\
             #15=CIRCLE('',#7,{r});\n\
             #16=CIRCLE('',#4,{r});\n\
             #17=EDGE_CURVE('',#12,#12,#15,.T.);\n\
             #18=EDGE_CURVE('',#14,#14,#16,.T.);\n\
             #19=ORIENTED_EDGE('',*,*,#17,.F.);\n\
             #20=EDGE_LOOP('',(#19));\n\
             #21=FACE_BOUND('',#20,.T.);\n\
             #22=ORIENTED_EDGE('',*,*,#18,.T.);\n\
             #23=EDGE_LOOP('',(#22));\n\
             #24=FACE_BOUND('',#23,.T.);\n\
             #25=ADVANCED_FACE('',(#21,#24),#5,.T.);\n\
             #26=ORIENTED_EDGE('',*,*,#17,.T.);\n\
             #27=EDGE_LOOP('',(#26));\n\
             #28=FACE_OUTER_BOUND('',#27,.T.);\n\
             #29=ADVANCED_FACE('',(#28),#8,.T.);\n\
             #30=OPEN_SHELL('',(#25,#29));\n\
             #31=SHELL_BASED_SURFACE_MODEL('Shell',(#30));\n\
             #32=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#31),#40);\n\
             #40=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#41))GLOBAL_UNIT_ASSIGNED_CONTEXT((#42,#43,#44))REPRESENTATION_CONTEXT('',''));\n\
             #41=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#42,'','');\n\
             #42=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n\
             #43=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n\
             #44=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n\
             ENDSEC;\nEND-ISO-10303-21;\n"
        );
        let imp = crate::step_import(&step).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        let stitched = &imp.bodies[0].body;
        assert_eq!(stitched.face_count(), 2);
        let opp = (154.9_f64).to_radians();
        let free_rim = Vec3::new(r * opp.det_cos(), r * opp.det_sin(), 0.0);
        let wall_pt = Vec3::new(r * opp.det_cos(), r * opp.det_sin(), h * 0.5);
        let lid_pt = Vec3::new(0.0, 0.0, h);
        let d = 7.8436_f64;
        let opts = with(ExtendMode::Curvature, ExtendLimit::Distance(d), false);
        let out = extend_surface(stitched, &[free_rim], &opts).unwrap();
        assert!(crate::validity(&out).ok(), "{:?}", crate::validity(&out));
        assert_eq!(out.face_count(), 2);
        assert_eq!(out.edge_count(), 4);
        assert!(rel(area(&out) - area(stitched), 2.0 * PI * r * d) < 1e-3);

        // Compare directly against `main`'s no-split assembly: the wall and lid must stay at the
        // exact same face indices (and not flip order as unconditional `keep_side_splits = true` did).
        let cyl_in = stitched.face_at(wall_pt, 1e-3).unwrap();
        let lid_in = stitched.face_at(lid_pt, 1e-3).unwrap();
        let alone = crate::surfaces::taken(stitched, stitched.record(), &[(cyl_in, false)]).unwrap();
        let (longer_main, ..) = one_face(&alone, &[free_rim], d, ExtendMode::Curvature, Measure::AtMiddle, false).unwrap();
        let kept = kept_piece(stitched.record(), &[(lid_in, false)]).unwrap();
        let expected = crate::surfaces::sheet_of(
            vec![(longer_main.record().clone(), vec![record::from_face(0, cyl_in, Change::Modified)]), kept],
            true,
            &[stitched],
        )
        .unwrap();
        assert_eq!(
            out.face_at(wall_pt, 1e-3).unwrap(),
            expected.face_at(wall_pt, 1e-3).unwrap(),
            "lidded cylinder wall face index must match main's no-split extend"
        );
        assert_eq!(
            out.face_at(lid_pt, 1e-3).unwrap(),
            expected.face_at(lid_pt, 1e-3).unwrap(),
            "lidded cylinder lid face index must match main's no-split extend"
        );
    }
}
