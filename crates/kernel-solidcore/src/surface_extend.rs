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
//! `extend_trim_on_surface`; a plane's trim grows within its plane the same way).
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
//! ([`past_the_body`]). [`extend_surface_growing_target`] grows those faces of a surface body
//! too, so the two meet. Back to the bounds is the face untrimmed to its surface's box
//! ([`crate::untrim`]). A plane's straight edges pushed out with their neighbours lengthened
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
use std::collections::{BTreeMap, BTreeSet, HashMap};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::extend::{ExtendRefusal, PastCorner};
use solidcore_ops::measure::Toward;
use solidcore_ops::ruled_strip::{Look, Reach, Refused, far_tolerance, ruling_angle};
use solidcore_record::Vec3;
use solidcore_record::brep::{self};
use solidcraft_smlib::trim::{Continuation, Measure};

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, FaceOrigin, FaceProv};
use crate::native::{body_from_smlib_ordered, smlib_body_ordered, smlib_operand_ordered};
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
/// The boundary edges of `body` picked by points on them, extended as `opts` says. The result is
/// a surface body whose history is over `[body]`: an extended face is the face it was (bounded
/// differently) and its edges the edges they continue.
///
/// A law extension off edges between two faces is the strip alone, not the body extended
/// ([`ExtendNote::StandsAlone`]): only [`extend_surface_noted`] builds it, and this refuses it.
pub fn extend_surface(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    let mut notes = Vec::new();
    let (out, _) = extend_meeting(body, at, opts, &mut notes)?;
    if notes.contains(&ExtendNote::StandsAlone) {
        return Err(stands_alone());
    }
    Ok(out)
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
/// ([`ExtendNote::TangentFollowsSurface`]); and an extension by a distance of a face (of a sheet
/// of one face or of several) that could not be checked for running back through the face it extends
/// ([`ExtendNote::SelfCrossingUnchecked`]). A law extension off edges between two faces (a
/// solid's, or a sheet's seams) is the strip alone, its history over `[body]`, which is left as
/// it is ([`ExtendNote::StandsAlone`]: the caller keeps it as a new body). Otherwise the limits
/// stop where they are asked to (a target, the bounds, each other), and say nothing.
pub fn extend_surface_noted(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Vec<ExtendNote>)> {
    let mut notes = Vec::new();
    let (out, _) = extend_meeting(body, at, opts, &mut notes)?;
    Ok((out, notes))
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
    let (out, faces) = extend_meeting(body, at, opts, &mut notes)?;
    if notes.contains(&ExtendNote::StandsAlone) {
        return Err(stands_alone());
    }
    if faces.is_empty() {
        return Ok((out, None));
    }
    let grown = grown_target(target, &faces, &out, body, at, opts)?;
    Ok((out, Some(grown)))
}

/// [`extend_surface`], and the faces of the target body whose surfaces, extended, cut the
/// extension (up to a whole body smaller than the extension, [`past_the_body`]; none otherwise).
fn extend_meeting(body: &Body, at: &[Vec3], opts: &ExtendOptions, notes: &mut Vec<ExtendNote>) -> Result<(Body, Vec<usize>)> {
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
        ExtendLimit::Distance(d) if !(d.is_finite() && d > 0.0) => {
            return Err(KernelError::Invalid("the extension distance must be positive".into()));
        }
        ExtendLimit::Distance(d) if d > MAX_DISTANCE => {
            return Err(KernelError::Invalid(format!("the extension distance must be at most {MAX_DISTANCE} mm")));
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
                law_on_boundary(body, &record, &picks, &Ruled { face: None, ..rule }, opts.limit)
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
    let out = match opts.limit {
        ExtendLimit::Bounds => {
            let faces: BTreeSet<usize> = picked.iter().map(|(_, f)| *f).collect();
            back_to_bounds(body, &faces.into_iter().collect::<Vec<_>>()).map(alone)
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
        ExtendLimit::UpTo(tool) => up_to(body, at, &picked, tool, opts.mode).map(alone),
        ExtendLimit::UpToBody(target) => up_to_body(body, at, &picked, target, opts.mode),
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
///    at 0° (tangent to the surface, square to the edge), sewn on;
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
) -> Result<(Body, Vec<usize>)> {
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
        ExtendLimit::UpTo(tool) => up_to(body, at, picked, tool, ExtendMode::Natural).map(alone),
        _ => Err(KernelError::Invalid(refused.to_owned())),
    };
    if straight_across(record, picked, reach, far_tolerance(body.size(), reach))? {
        return grown(notes);
    }
    // One chain only, as designs saved before law took several: several grow along the surface as
    // they did.
    let on: Vec<usize> = picked.iter().map(|(e, _)| *e).collect();
    let picks = law_chains(record, at, &on)?;
    let flat = Ruled { distance: 0.0, mode: law_angle(0.0)?, flip: false, corners: RuledCorners::Mitre, face: None };
    let strip = match (opts.limit, picks.chains.as_slice()) {
        (ExtendLimit::Distance(_) | ExtendLimit::UpTo(_), [_]) => law_on_boundary(body, record, &picks, &flat, opts.limit),
        _ => Err(KernelError::Invalid(refused.to_owned())),
    };
    strip.or_else(|_| {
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
fn alone(out: Body) -> (Body, Vec<usize>) {
    (out, Vec::new())
}

/// One planar face, one loop of straight edges: what [`crate::surfaces::extend`] takes.
fn plain_planar(record: &brep::Brep) -> bool {
    let [face] = record.faces.as_slice() else { return false };
    let [brep::Loop::Edges { edges }] = face.loops.as_slice() else { return false };
    matches!(face.surface, brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. })
        && edges.iter().all(|u| record.edges.get(u.edge as usize).is_some_and(|e| matches!(e.curve, brep::Curve::Line { .. })))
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
/// trimmed back, and each of several faces, meets its length at the middle of its side
/// ([`Measure::AtMiddle`]), with no note.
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
        if mode == ExtendMode::Natural {
            within_a_turn(body, at, distance)?;
        }
        // one built long to be trimmed back to a target is measured at the middle, as before:
        // the target, not the length, sets where it ends
        let measure = if exact { Measure::AllAlong } else { Measure::AtMiddle };
        let (out, notes, moved) = one_face(body, &past_seams(body, at)?, distance, mode, measure, false)?;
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
                let extended = |keep_side_splits: bool| match distances.get(&f) {
                    // a face moved on to meet its neighbour at a corner: refused as too far, it is
                    // refused at the distance asked, naming no distance of its own to build at
                    Some(&d) => one_face(&alone, &points, d, mode, Measure::AtMiddle, keep_side_splits).map_err(|r| match r {
                        Refusal::TooFar { at, why, .. } => Refusal::TooFar { at, distance, why, largest: None },
                        r => r,
                    }),
                    None => one_face(&alone, &points, distance, mode, Measure::AtMiddle, keep_side_splits),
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
            crate::surfaces::sheet_of_split(shells.into_iter().flat_map(|(pieces, _)| pieces).collect(), &[body]).map_err(|e| (e.into(), true))?
        } else {
            let (mut joined, mut splits) = (Vec::new(), Vec::new());
            for (pieces, _) in shells {
                if pieces.len() > 1 {
                    let (piece, made) = crate::surfaces::sewn_split(pieces).map_err(|e| (e.into(), true))?;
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
type Piece = (brep::Brep, Vec<FaceProv>);

/// The faces `rest` of `r` (each with whether to turn it over) as one piece, each face kept.
fn kept_piece(r: &brep::Brep, rest: &[(usize, bool)]) -> Result<Piece> {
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
    let faces = edit
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [solidcore_ops::history::FaceOrigin::Face(i)] => kept.get(*i).cloned(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| joining("a face beside the extension is no longer the face it was"))?;
    Ok(Ok((record, faces)))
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
    const WHAT: &str = "extend: joining the edges beside the extension";
    let form = body.ops_body_result(WHAT, || KernelError::Failed(format!("{WHAT}: the piece has no exact form")))?;
    let (ops, order) = &*form;
    match solidcore_ops::stitch::join_edges_at(ops, order, vertices) {
        Ok((joined, edit)) => {
            let (record, _) = joined.to_record().map_err(|e| joining(e.to_string()))?;
            Ok(Ok((record, edit)))
        }
        Err(e) => join_refusal(e).map(Err),
    }
}

/// A failure joining the edges beside an extension.
/// [`joined_at`]'s answer to the join's error: a geometric refusal is the crease (`Ok`); a
/// cancelled, re-entered or out-of-fuel join fails the extension, and a kernel defect is
/// [`KernelError::Internal`], so the caller tells it from a modelling failure.
fn join_refusal(e: solidcore_ops::Error) -> Result<()> {
    match e {
        solidcore_ops::Error::Internal(m) => Err(KernelError::Internal(format!("extend: joining the edges beside the extension: {m}"))),
        e @ (solidcore_ops::Error::Cancelled | solidcore_ops::Error::Reentered | solidcore_ops::Error::OutOfFuel { .. }) => Err(joining(e)),
        _ => Ok(()),
    }
}

fn joining(e: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("extend: joining the edges beside the extension: {e}"))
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
    let mut group: Vec<usize> = (0..r.faces.len()).collect();
    for e in &r.edges {
        let mut uses = e.uses.iter().map(|u| u.face as usize);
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
fn neighbours(r: &brep::Brep, f: usize) -> BTreeSet<usize> {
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
    let near = neighbours(r, f);
    for h in 0..r.faces.len() {
        if h == f || skip.contains(&h) {
            continue;
        }
        let crosses =
            if near.contains(&h) { meets_off_shared(piece, body, h, &shared_edges(r, f, h))? } else { meet(piece, None, body, Some(&[h]))? };
        if crosses {
            return Err(KernelError::Invalid(format!("the extended face would cross face {h} of the surface")));
        }
    }
    Ok(())
}

/// The edges of `r` faces `f` and `g` both use.
fn shared_edges(r: &brep::Brep, f: usize, g: usize) -> Vec<usize> {
    let uses = |e: &brep::Edge, x: usize| e.uses.iter().any(|u| u.face as usize == x);
    r.edges.iter().enumerate().filter(|(_, e)| uses(e, f) && uses(e, g)).map(|(i, _)| i).collect()
}

/// Whether `piece` meets face `g` of `body`, a face it is sewn to along `body`'s edges `shared`,
/// anywhere but along those edges: SMLib's imprint each way, less every meeting curve proved to
/// lie on one of `shared` over its whole interval (within [`on_tolerance`]). The imprint splits
/// curves at the operands' edge boundaries. A side run on past a corner and back into another
/// part of the face it stands on (the far arm of a U) meets it off the edges they share.
fn meets_off_shared(piece: &Body, body: &Body, g: usize, shared: &[usize]) -> Result<bool> {
    let [cut_piece, cut_body] = crate::intersection::imprinted_both_ways(piece, body, g);
    let met = [cut_piece?, cut_body?];
    if met.iter().all(Option::is_none) {
        return Ok(false);
    }
    let form = body.ops_body().ok_or_else(|| failed("crossing", "the surface has no solidcore form"))?;
    let (ops, order) = &*form;
    let tol = on_tolerance(piece, body);
    for (cut, indices) in met.into_iter().flatten() {
        for i in indices {
            let e = cut.record().edges.get(i).ok_or_else(|| failed("crossing", "the imprint edge is missing"))?;
            let on = ops.curve_on_edges(order, shared, e.parameters(), e.interval, tol).map_err(|err| failed("crossing", err.to_string()))?;
            if !on {
                return Ok(true);
            }
        }
    }
    Ok(false)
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
/// face of `out`, or ends on one: read on the result as kept (each face at its final size, those
/// grown with it included, after any trim back to a target), SMLib's imprint of each face by the
/// other ([`meet`]); a face it shares edges with, off those edges ([`meets_off_shared`]).
fn crosses_nothing_now(out: &Body, free: &BTreeSet<usize>) -> Result<()> {
    if free.is_empty() {
        return Ok(());
    }
    let h = out.history().ok_or_else(|| failed("crossing", "the result has no history"))?;
    let o = out.record();
    for (i, fp) in h.faces.iter().enumerate() {
        if !matches!(fp.origins.as_slice(), [FaceOrigin::Face { operand: 0, face }] if free.contains(face)) {
            continue;
        }
        let piece = crate::surfaces::taken(out, o, &[(i, false)])?;
        let near = neighbours(o, i);
        for g in (0..o.faces.len()).filter(|g| *g != i) {
            let crosses =
                if near.contains(&g) { meets_off_shared(&piece, out, g, &shared_edges(o, i, g))? } else { meet(&piece, None, out, Some(&[g]))? };
            if crosses {
                return Err(KernelError::Invalid(format!("the extended face would cross face {g} of the surface")));
            }
        }
    }
    Ok(())
}

/// Refuses `out` (`body`, one face, continued past its edges `picked` as `mode` says) where the
/// extension runs back through the face it continues (#34464). The result is still one face, so
/// [`crosses_nothing_now`] has no other face to test it against; on a body of several faces it
/// tests a face against the others only, so each face grown is tested here too, alone as it was
/// against itself extended ([`Grew`], #35119). Yet a continuation can pass through the face as
/// it was: a sheet that hooks back across its own flat Tangent run-off. The extended
/// face is split along the picked edges as they were ([`extension_pieces`]); each piece of the
/// extension is tested against `body`'s face off the picked edges, along which it continues the
/// face ([`crosses_the_face`]). A plane's continuation, and an analytic surface's natural one,
/// stay on the surface, which never passes through itself: neither is split, nor is any
/// continuation found on the face's analytic surface (a cylinder's Tangent one along its
/// rulings): those need no check and say nothing. Where the test cannot be made (a split
/// refused), the result stands as it did, that being no proof of a crossing, and says so
/// ([`ExtendNote::SelfCrossingUnchecked`], [`crossing_verdict`]). A stop, or what `halts` says
/// ends the work, still ends it: on a one-face body [`halts`] (the kernel failing inside too, as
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
    let crosses = || -> Result<bool> {
        for piece in extension_pieces(body, out, &edges)? {
            if crosses_the_face(&piece, body)? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    crossing_verdict(crosses(), halts)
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
    // Clear of the edges by a share of the face's least extent (a tall narrow face's width, not
    // its height), at least a hundred times the tolerance the points lie on it within.
    let clear = (ops.face_box_least_side(order, 0).map_err(ops_failed)? * 1e-3).max(100.0 * tol);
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

/// Grid lines across [`sampled_meetings`]' piece each way.
const MEETING_GRID: usize = 17;

/// Where one-face `piece` (its face `other`) crosses face `face`, read on the piece's own
/// surface with no imprint and no split, for where SMLib refuses both: solidcore's grid read
/// ([`solidcore_ops::Body::crossings_on_grid`], on a [`MEETING_GRID`] grid of the piece's
/// parameter box), clear of the face's body's edges `edges` by `clear`, normals apart by more
/// than 1° ([`CROSSING_COS`]). The piece's normal there comes from its own parameters, not from
/// a point dropped onto its surface, which a piece of a surface that curls back through the face
/// carries twice ([`solidcore_ops::Body::edge_crosses_face_at_middle`]).
fn sampled_meetings(
    piece: &Body,
    other: solidcore_ops::FaceIn<'_>,
    face: solidcore_ops::FaceIn<'_>,
    edges: &[usize],
    clear: f64,
    tolerance: f64,
) -> Result<Vec<[f64; 3]>> {
    let Some(f) = piece.record().faces.first() else { return Ok(Vec::new()) };
    solidcore_ops::Body::crossings_on_grid(other, f.parameters(), f.domain, face, edges, clear, tolerance, CROSSING_COS, MEETING_GRID)
        .map_err(|e| crate::body::ops_failure("reading where the extension meets the face", e))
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

/// The one face of `body` continued `distance` past each picked edge, as `mode` says, the
/// distance met where `measure` says ([`Measure::AllAlong`]: every point of the new edge the
/// distance from the old; [`Measure::AtMiddle`]: at the middle of the side of its surface's box
/// the edge runs along, for a face that is that whole box). With a note for each edge whose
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
    for (i, p) in at.iter().enumerate() {
        let edge = picks.get(i).copied().flatten().filter(|e| !picks.iter().take(i).any(|ahead| *ahead == Some(*e)));
        let on = match (i, edge) {
            (1.., Some(edge)) => still_there(body, &sheet, ob.as_ref(), edge, *p)?,
            _ => *p,
        };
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
        let (next, note) = extended.map_err(|e| match e {
            // too far for the surface: the kernel's reason and the longest that works, kept
            // whole for a search for a length, worded where it is said ([`Refusal::error`])
            solidcraft_smlib::Error::ExtendTooFar { largest, why } => Refusal::TooFar { at: Some(*p), distance, why, largest },
            e => Refusal::Other(one_face_error(e, *p, distance)),
        })?;
        sheet = next;
        notes.extend(note.and_then(|n| said(n, *p)));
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

/// SMLib's refusal `e` of the edge at `p` continued `distance`, other than too far for its
/// surface ([`one_face`]), as this command says it.
fn one_face_error(e: solidcraft_smlib::Error, p: Vec3, distance: f64) -> KernelError {
    match e {
        solidcraft_smlib::Error::Unsupported => KernelError::Invalid("not supported yet: extending this edge".into()),
        // solidcore-ops' reason for a sheet it cannot extend yet (a trimmed edge whose trim
        // cannot grow, a sheet no route takes), kept rather than dropped
        solidcraft_smlib::Error::Unported(why) => KernelError::Invalid(format!("not supported yet: extending this edge: {why}")),
        solidcraft_smlib::Error::NotExact => KernelError::Invalid(format!(
            "the surface cannot be extended exactly {distance} mm there: the extension would run past a pole of its surface, wrap round it, or not reach that length"
        )),
        solidcraft_smlib::Error::NoMatch { .. } => KernelError::Invalid(format!("no edge at {p}")),
        solidcraft_smlib::Error::NoEffect => KernelError::Invalid(format!(
            "the extension distance {distance} mm is too short to move the edge: within the body's tolerance or below what the surface's side can carry"
        )),
        // the kernel's refusal of this edge at this distance, in its words (the surface is
        // singular there; an offset that folds or leaves the surface is too far, typed)
        solidcraft_smlib::Error::Rejected { reason, .. } => {
            KernelError::Invalid(format!("the edge at {p} cannot be extended {distance} mm: {reason}"))
        }
        solidcraft_smlib::Error::Argument => {
            KernelError::Invalid(format!("the edge at {p} cannot be extended: it is not an edge of its face's outer boundary"))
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
fn up_to(body: &Body, at: &[Vec3], picked: &[(usize, usize)], tool: &SplitTool, mode: ExtendMode) -> Result<Body> {
    let longest = body.size().max(1e-6) * REACH;
    let first = first_length(body, body.record(), picked.iter().map(|(e, _)| *e), toward_tool(tool), longest);
    // the cut's first refusal (the target misses the extension), said where no length reaches it
    let mut missed = None;
    let mut reached = Vec::new();
    let attempt = |length: f64| -> Attempted<_> {
        // built long to be cut back to the target: no distance to say anything about
        let (long, grown, free, _, _) = continued(body, at, picked, length, mode, false)?;
        let cut = match cut_back(body, &long, &grown, tool) {
            Ok(cut) => cut,
            Err(e @ KernelError::Invalid(_)) => {
                missed.get_or_insert(e);
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let tol = far_tolerance(body.size(), length);
        if keeps_far_edge(body, &long, Some(&grown), &cut, tol, length >= longest)? {
            if matches!(tool, SplitTool::Face { .. }) {
                remember_cut(&cut, &mut reached)?;
            }
            return Ok(None);
        }
        Ok(Some((long, cut, free, tol)))
    };
    let (long, cut, free, tol) = match searched(first, longest, "target", attempt)? {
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

/// `long` (`body` with its faces `grown` continued past their edges, [`continued`]) cut where the
/// tool meets the shells that grew (the faces edges join to a grown one), keeping the pieces the
/// faces of `body` lie in: of a face the tool cuts, the region holding a point inside the face as
/// it was ([`crate::surface_untrim::face_point`]), or, past a side that ends on the one beside it
/// ([`ended_on`]), the region holding the middle of that side as it was (the face goes on past the
/// target there, on the far side of its neighbour, and a point inside it can lie there); of one it
/// misses, the face whole. A shell apart
/// from those is kept whole, the tool crossing it or not: it isn't extended, so there is nothing
/// to cut back. The pieces are told by the face each is a piece of, not by picks as a Trim's are,
/// so no pick limit applies. Refused where the tool misses a grown face's extension, wholly or in
/// part (every piece of that face is kept, its extension with them), or runs along it (a piece
/// kept still reaches a corner the extension added, or holds part of a moved side that ends on the
/// side beside it, whose ends are no such corners: [`sides_ending_on`]). The history is over
/// `[long]`.
fn cut_back(body: &Body, long: &Body, grown: &GrownPast, tool: &SplitTool) -> Result<Body> {
    let origin = face_origins(long)?;
    let grows = |f: &usize| origin.get(*f).is_some_and(|o| grown.contains_key(o));
    let faces: Vec<usize> = connected_faces(long.record()).into_iter().filter(|s| s.iter().any(grows)).flatten().collect();
    let listed: BTreeSet<usize> = faces.iter().copied().collect();
    let missed = || KernelError::Invalid("the target never meets the extension: it doesn't cross the faces grown past the picked edges".into());
    let (split, map, made) = crate::splitface::split_counted_if_crossed(long, &faces, tool)?.ok_or_else(missed)?;
    let uncut: BTreeSet<usize> = faces.iter().zip(&made).filter(|(_, m)| **m == 0).map(|(f, _)| *f).collect();
    let (region, count) = crate::splitface::regions(&split, tool)?;
    let mut wanted = vec![false; count];
    let mut want = |piece: usize| {
        if let Some(w) = region.get(piece).and_then(|r| wanted.get_mut(*r)) {
            *w = true;
        }
    };
    // Faces not cut, those of the shells apart included, are kept whole.
    for (piece, f) in map.iter().enumerate() {
        if uncut.contains(f) || !listed.contains(f) {
            want(piece);
        }
    }
    // Of a face cut, the piece holding the face's inside as it was, by its exact distance (the
    // points inside the faces of `body` read once, for all of them).
    let reach = split.size().max(1e-6) * 1e-3;
    let cut: Vec<usize> = faces.iter().copied().filter(|f| !uncut.contains(f)).collect();
    let points = if cut.is_empty() { Vec::new() } else { crate::surface_untrim::face_points(body)? };
    let ended = ended_on(body, long, grown)?;
    for &f in &cut {
        let was = origin.get(f).copied().ok_or_else(|| failed("cut back", format!("face {f} comes from no face")))?;
        let past = grown.get(&was).into_iter().flatten().filter(|e| ended.contains_key(e));
        let mut held = past.map(|e| edge_middle(body.record(), *e)).collect::<Result<Vec<_>>>()?;
        if held.is_empty() {
            held.push(points.get(was).copied().ok_or_else(|| failed("cut back", format!("face {was} has no point inside")))?);
        }
        for p in held {
            let piece = split
                .faces_within(p, reach)?
                .into_iter()
                .filter(|(piece, _)| map.get(*piece) == Some(&f))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .ok_or_else(|| failed("cut back", format!("no piece of face {was} holds its inside")))?;
            want(piece.0);
        }
    }
    let kept: Vec<bool> = region.iter().map(|r| wanted.get(*r).copied().unwrap_or(false)).collect();
    // A grown face is cut back where a piece is dropped and no piece kept reaches a corner its
    // extension added (one off the face as it was): a target running along the extension, or
    // across only part of it, keeps a piece that still runs to the far end.
    let (off, on) = (near_the_surface(body), split.size().max(1e-6) * 1e-9);
    let not_cut = |was: usize| {
        KernelError::Invalid(format!("the target doesn't cut the extension of face {was} off: it misses it, or crosses only part of it"))
    };
    for &f in faces.iter().filter(|f| grows(f)) {
        let was = origin.get(f).copied().unwrap_or(f);
        if map.iter().zip(&kept).all(|(of, k)| *of != f || *k) {
            return Err(not_cut(was));
        }
        for p in added_corners(body, long.record(), f, was, off)? {
            let reached = split.faces_within(p, on)?.iter().any(|(piece, _)| map.get(*piece) == Some(&f) && kept.get(*piece) == Some(&true));
            if reached {
                return Err(not_cut(was));
            }
        }
    }
    let dropped: Vec<usize> = kept.iter().enumerate().filter(|(_, k)| !**k).map(|(i, _)| i).collect();
    // The split's lines are the cut back, which the pieces kept do not keep.
    let trimmed = if dropped.is_empty() { split.clone() } else { crate::surfaces::faces_taken_away(&split, &dropped)? };
    let cut = crate::record::after(trimmed, &split, &crate::record::counts(&[long]));
    for side in ended.into_values().flatten() {
        if !edges_from(&cut, &BTreeSet::from([side]))?.is_empty() {
            let face = record_edge(long.record(), side)?.uses.first().map(|u| u.face as usize);
            return Err(not_cut(face.and_then(|f| origin.get(f).copied()).ok_or_else(|| failed("cut back", format!("edge {side} has no face")))?));
        }
    }
    Ok(cut)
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

/// Whether `e` is the stop's refusal of an extension part of which never meets the body
/// ([`crate::surface_trim::stop_extension`]).
fn never_meets(e: &KernelError) -> bool {
    matches!(e, KernelError::Invalid(m) if m.contains("never meets the body"))
}

/// The faces extended past the target body and cut where they first run into it, keeping the
/// pieces the surface's own faces lie in, and the faces of the target whose surfaces, extended,
/// cut them. Where the target's faces as they are stop all of the extension, they cut it and no
/// face is extended. Where the target is smaller than the extension (part of it never meets the
/// target as it is), the surfaces of the faces it meets first cut it, each extended
/// ([`past_the_body`]). The extension is first built a little past the least length that can
/// reach the body's bounds ([`first_length`]), at most long enough to pass the whole body
/// ([`reach_of`]); one part of which never meets the body short of that is lengthened, one too
/// long ([`too_long`]) shortened, as [`up_to`] does: only a body the extension reaches before it
/// is too long is accepted (the stop says where part of it never meets the body). Where no
/// shorter length is stopped whole by the body as it is, the longest one is stopped by the faces
/// it meets first, as the whole extension is: a body smaller than the extension (a lid narrower
/// than the edge) is still reached.
fn up_to_body(body: &Body, at: &[Vec3], picked: &[(usize, usize)], target: &Body, mode: ExtendMode) -> Result<(Body, Vec<usize>)> {
    let inside = inside_points(body)?;
    let reach = reach_of(body, at, target)?;
    let first = first_length(body, body.record(), picked.iter().map(|(e, _)| *e), toward_body(target), reach);
    let mut missed = None;
    let mut shortened = false;
    // the longest shortened extension that missed part of the body, with its sides run on free
    // and the stop's refusal: where no length is cut whole, the faces it meets first may still
    // stop it
    let mut longest: Option<(f64, Body, GrownPast, BTreeSet<usize>, KernelError)> = None;
    let attempt = |length: f64| -> Attempted<Option<((Body, Vec<usize>), BTreeSet<usize>)>> {
        let (long, grown, free, _, _) = continued(body, at, picked, length, mode, false).inspect_err(|r| shortened |= too_long(r))?;
        match crate::surface_trim::stop_extension(&long, &sides_ending_on(body, &long, &grown)?, body, &inside, target) {
            Ok(cut) => Ok(Some(((crate::record::after(cut, &long, &crate::record::counts(&[body])), Vec::new()), free))),
            // a shortened extension, or one short of the longest, that misses part of the body
            // may be too short: the search goes on, the longest such kept
            Err(e) if (shortened || length < reach) && never_meets(&e) => {
                missed.get_or_insert(e.clone());
                if longest.as_ref().is_none_or(|(l, ..)| length > *l) {
                    longest = Some((length, long, grown, free, e));
                }
                Ok(None)
            }
            // the whole extension passes the body by in part: the faces it meets first stop it
            Err(e) if never_meets(&e) => Ok(met_first(body, &long, &grown, &inside, target, e).map(|cut| Some((cut, free)))?),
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
            if let Some((_, long, grown, free, e)) = longest {
                match met_first(body, &long, &grown, &inside, target, e) {
                    Ok(cut) => {
                        // A side run on free is checked as it is kept, after the cut.
                        crosses_nothing_now(&cut.0, &free)?;
                        return Ok(cut);
                    }
                    Err(e) if halts(&e) => return Err(e),
                    Err(_) => {}
                }
            }
        }
    }
    let (out, free) = match found? {
        Reach::Cut(cut) => cut,
        Reach::Missed => {
            return Err(missed.unwrap_or_else(|| KernelError::Invalid("part of the extension never meets the body it would extend up to".into())));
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

/// `long`, an extension of `body` (its faces `grown` continued) that passes `target` by in part
/// (`missed`, the stop's refusal), stopped by the surfaces of the target's faces it meets first
/// ([`stopping_faces`], [`past_the_body`]), with those faces.
fn met_first(body: &Body, long: &Body, grown: &GrownPast, inside: &[Vec3], target: &Body, missed: KernelError) -> Result<(Body, Vec<usize>)> {
    let met = crate::surface_trim::faces_met_first(long, body, inside, target)?;
    let StoppingFaces { kept, dropped } = stopping_faces(body, target, met, missed)?;
    let cut = past_the_body(body, long, grown, inside, target, &kept, &dropped)?;
    Ok((cut, kept.into_iter().map(|(f, _)| f).collect()))
}

/// The most faces of a target whose surfaces, extended, cut an extension past it.
const MAX_STOP_FACES: usize = 64;

/// Faces a target body met first, split into those whose extended surface passes the original
/// surface by (`kept`) and those left out because their extended surface cuts the original
/// surface (`dropped`).
struct StoppingFaces {
    kept: Vec<(usize, Vec<Vec3>)>,
    dropped: Vec<(usize, Vec<Vec3>)>,
}

/// Of the faces of `target` an extension of `body` meets first (`met`, each with points along
/// where it does: [`crate::surface_trim::faces_met_first`]), splits out those whose surfaces,
/// extended, pass the surface itself by (`kept`) from those that cut or run into it (`dropped`).
/// A face in `dropped` (a side the extension runs nearly along, a face slanting back over the
/// edge) is left out while others stop the extension in front of it; where none is left, that is
/// refused, and where the kept faces leave the extension running through a dropped face,
/// [`check_dropped_not_crossed`] refuses it. `missed` (the stop's refusal) is told where no face
/// is met from in front at all.
fn stopping_faces(body: &Body, target: &Body, met: Vec<(usize, Vec<Vec3>)>, missed: KernelError) -> Result<StoppingFaces> {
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
    Ok(StoppingFaces { kept, dropped })
}

/// The refusal of a face met first whose extended surface cuts the original surface itself.
fn cuts_the_surface_itself(face: usize) -> KernelError {
    KernelError::Invalid(format!(
        "the surface of face {face} of the body it extends up to, extended, cuts the surface itself: extend up to a face that passes it by instead"
    ))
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
/// the target's faces `met` (those it meets first whose surfaces pass the surface by:
/// [`stopping_faces`]), each extended as up to one face ([`SplitTool::Face`]), keeping the pieces
/// the surface's own faces lie in (`inside`): so the extension stops where it first meets one of
/// them, all along its edges. Its history is over `[body]`. Refused where part of the extension
/// still runs on past them all ([`keeps_far_edge`], and for a moved side that ends on the side beside
/// it, [`sides_ending_on`]), where the cut does not end on the faces where the extension meets
/// them ([`ends_on`]: a face set back behind another's surface, or a curved face's surface cutting
/// where there is no body), or where the cut runs through a face left out by [`stopping_faces`]
/// (`dropped`, [`check_dropped_not_crossed`]).
fn past_the_body(
    body: &Body,
    long: &Body,
    grown: &GrownPast,
    inside: &[Vec3],
    target: &Body,
    met: &[(usize, Vec<Vec3>)],
    dropped: &[(usize, Vec<Vec3>)],
) -> Result<Body> {
    let counts = crate::record::counts(&[long]);
    // What is left of the moved sides that end on the side beside them, as each face cuts.
    let mut sides = sides_ending_on(body, long, grown)?;
    let mut cut = crate::boolean_record::operand(long, 0, &counts);
    for (face, _) in met {
        let tool = SplitTool::Face { body: target, face: *face };
        cut = match crate::surface_trim::trim_keep_if_crossed(&cut, &tool, TrimKeep::Regions(inside)) {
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
    if !sides.is_empty() || keeps_far_edge(body, long, Some(grown), &cut, far_tolerance(body.size(), long.size()), true)? {
        return Err(runs_past_the_body());
    }
    let tol = on_tolerance(&cut, target);
    let points: Vec<Vec3> = met.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    if !ends_on(&cut, &points, tol)? {
        return Err(stops_off_the_body());
    }
    check_dropped_not_crossed(&cut, dropped, tol)?;
    if crate::surface_trim::crosses_body_interior(&cut, target)? {
        return Err(runs_through_the_body());
    }
    Ok(crate::record::after(cut, long, &crate::record::counts(&[body])))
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
            let (_, extended) = extend_meeting(body, at, &met, &mut Vec::new()).map_err(|e| cant(e.to_string()))?;
            if !extended.is_empty() {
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

/// The faces of the picked edges back on their surfaces' bounds: each untrimmed in place, its
/// holes kept. One already there is refused.
fn back_to_bounds(body: &Body, faces: &[usize]) -> Result<Body> {
    let [face] = faces else {
        return Err(KernelError::Invalid("not supported yet: going back to the bounds of more than one face at a time".into()));
    };
    let before = crate::measure(body)?.area;
    let back = crate::untrim(body, *face, crate::UntrimHoles::At(&[]), true, true)?;
    let after = crate::measure(&back)?.area;
    if (after - before).abs() <= 1e-9 * before.abs().max(1e-12) {
        return Err(KernelError::Invalid("the edge already lies on its surface's bounds".into()));
    }
    Ok(back)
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

/// One chain of the picked edges: the points that pick it, in the order given, and its edges.
struct LawChain {
    at: Vec<Vec3>,
    edges: BTreeSet<usize>,
}

/// The chains a law extension's picks form ([`law_chains`]).
struct LawChains {
    chains: Vec<LawChain>,
    /// With several chains: how many picked edges, of them all, lie beside each face (an edge
    /// counted for each of its uses), so that every strip leaves the face beside the most picked
    /// edges where the picks name no face ([`crate::surface_ruled::ruled_surface_close`]).
    beside: Option<HashMap<usize, usize>>,
}

/// The vertex that stands for the set `v` belongs to in `parent` (each vertex to one nearer the
/// set's root, the root to itself or missing), every vertex passed pointed at it.
fn set_root(parent: &mut BTreeMap<u32, u32>, v: u32) -> u32 {
    let mut top = v;
    while let Some(&p) = parent.get(&top).filter(|p| **p != top) {
        top = p;
    }
    let mut at = v;
    while let Some(p) = parent.insert(at, top).filter(|p| *p != top && *p != at) {
        at = p;
    }
    top
}

/// The chains the picked `edges` of `record` form (`at` the points picking them, one each): the
/// edges that hang together by the vertices they share, in the order they are first picked. An
/// edge's strip is one with the strips of the edges it meets, and apart from every other.
fn law_chains(record: &brep::Brep, at: &[Vec3], edges: &[usize]) -> Result<LawChains> {
    let mut parent: BTreeMap<u32, u32> = BTreeMap::new();
    let picked: BTreeSet<usize> = edges.iter().copied().collect();
    for &e in &picked {
        let [a, b] = record_edge(record, e)?.vertices;
        let (a, b) = (set_root(&mut parent, a), set_root(&mut parent, b));
        parent.insert(b, a);
    }
    let mut chains: Vec<LawChain> = Vec::new();
    let mut of_root: BTreeMap<u32, usize> = BTreeMap::new();
    for (p, &e) in at.iter().zip(edges) {
        let [v, _] = record_edge(record, e)?.vertices;
        let k = *of_root.entry(set_root(&mut parent, v)).or_insert(chains.len());
        if k == chains.len() {
            chains.push(LawChain { at: Vec::new(), edges: BTreeSet::new() });
        }
        if let Some(chain) = chains.get_mut(k) {
            chain.at.push(*p);
            chain.edges.insert(e);
        }
    }
    let beside = if chains.len() > 1 {
        let mut faces = Vec::new();
        for &e in &picked {
            faces.extend(record_edge(record, e)?.uses.iter().map(|u| u.face as usize));
        }
        Some(crate::surface_ruled::edges_beside(faces.into_iter()))
    } else {
        None
    };
    Ok(LawChains { chains, beside })
}

/// What `build` makes of each chain in turn. With several chains a refusal says which one it is
/// of, by its first pick.
fn each_chain<T>(picks: &LawChains, mut build: impl FnMut(&LawChain) -> Result<T>) -> Result<Vec<T>> {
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
/// plane, a face or sketch curves as [`law_up_to`] cuts a boundary strip; never sewn, since every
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
            ExtendLimit::UpTo(tool) => law_up_to(body, record, picks, chain, rule, tool),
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
fn law_on_boundary(body: &Body, record: &brep::Brep, picks: &LawChains, rule: &Ruled, limit: ExtendLimit) -> Result<(Body, Vec<usize>)> {
    let along = matches!(rule.mode, RuledMode::Direction(_));
    if along {
        each_chain(picks, |chain| off_the_body(body, picks, chain, rule, runs_for(limit), None))?;
    }
    let mut met = BTreeSet::new();
    let strips = match limit {
        ExtendLimit::Distance(d) => each_chain(picks, |chain| law_strip(body, picks, chain, rule, d))?,
        ExtendLimit::UpTo(tool) => each_chain(picks, |chain| law_up_to(body, record, picks, chain, rule, tool))?,
        ExtendLimit::UpToBody(target) => {
            // The stop cuts a strip where it is sewn to the surface: one strip is the result as
            // it stands, several are taken off their results to be sewn on together.
            if let ([chain], false) = (picks.chains.as_slice(), along) {
                return law_up_to_body(body, record, picks, chain, rule, target);
            }
            each_chain(picks, |chain| {
                let (out, faces) = law_up_to_body(body, record, picks, chain, rule, target)?;
                met.extend(faces);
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
    strips_apart(&strips, along)?;
    if along {
        let faces = single_faces(body)?;
        for (chain, strip) in picks.chains.iter().zip(&strips) {
            clear_of_the_surface(body, record, &faces, chain, strip)?;
        }
    }
    let count = picks.chains.iter().map(|c| c.edges.len()).sum();
    Ok((sewn_to(body, &strips, count)?, met.into_iter().collect()))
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
            let crosses = if shared.is_empty() { meet(a, None, b, None)? } else { meets_off_shared(a, strip, j, &shared)? };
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
fn clear_of_the_surface(body: &Body, record: &brep::Brep, faces: &[Body], chain: &LawChain, strip: &Body) -> Result<()> {
    for (g, face) in faces.iter().enumerate() {
        if crate::apart(strip, face)? {
            continue;
        }
        let shared: Vec<usize> =
            chain.edges.iter().copied().filter(|e| record.edges.get(*e).is_some_and(|x| x.uses.iter().any(|u| u.face as usize == g))).collect();
        let crosses = if shared.is_empty() { meet(strip, None, body, Some(&[g]))? } else { meets_off_shared(strip, body, g, &shared)? };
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
    chain: &LawChain,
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
fn runs_along(body: &Body, chain: &LawChain, p: Vec3, length: f64, tol: f64) -> Result<bool> {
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
    Ok(Ruled { distance: 0.0, mode, flip: false, corners: opts.corners, face: opts.face })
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
fn law_strip(body: &Body, picks: &LawChains, chain: &LawChain, rule: &Ruled, distance: f64) -> Result<Body> {
    law_strip_within(body, picks, chain, rule, distance, far_tolerance(body.size(), distance))
}

/// [`law_strip`] whose far edge passes within `tol` of the rulings' ends.
fn law_strip_within(body: &Body, picks: &LawChains, chain: &LawChain, rule: &Ruled, distance: f64, tol: f64) -> Result<Body> {
    let branches = |e: KernelError| match e {
        KernelError::Invalid(m) if m.contains("chain") || m.contains("branch") || m.contains("loop") => {
            KernelError::Invalid(format!("an Angle extension takes chains of edges, open or closed: {m}"))
        }
        e => e,
    };
    crate::surface_ruled::ruled_surface_close(body, &chain.at, &Ruled { distance, ..*rule }, tol, picks.beside.as_ref()).map_err(branches)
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
fn law(body: &Body, picks: &LawChains, chain: &LawChain, rule: &Ruled, distance: f64) -> Result<Body> {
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
fn law_up_to(body: &Body, record: &brep::Brep, picks: &LawChains, chain: &LawChain, rule: &Ruled, tool: &SplitTool) -> Result<Body> {
    let longest = body.size().max(1e-6) * REACH;
    let first = first_length(body, record, chain.edges.iter().copied(), toward_tool(tool), longest);
    law_up_to_tools(body, record, picks, chain, rule, std::slice::from_ref(tool), first, longest)
}

/// Cut a law strip back to the regions touching its starting edges. If all pieces
/// belong to those regions the tool missed: there is no removal whose history
/// could be composed with the split's.
fn cut_law_strip(strip: &Body, tool: &SplitTool, on_edges: &[Vec3]) -> Result<Option<Body>> {
    let all: Vec<_> = (0..strip.face_count()).collect();
    let Some((split, _)) = crate::splitface::split_if_crossed(strip, &all, tool)? else { return Ok(None) };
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

/// The strip of [`law_up_to`], built
/// first `first` long, up to `reach` long, and cut by each of `tools` in turn, keeping the piece
/// on the edges: it stops where it first meets one of them. Not sewn: the caller sews it on, or
/// keeps it alone. A tool that no longer crosses the strip (another cut it shorter) cuts nothing;
/// a strip one of them misses in part, after all the cuts, is refused as [`law_up_to`] refuses
/// it.
#[allow(clippy::too_many_arguments)]
fn law_up_to_tools(
    body: &Body,
    record: &brep::Brep,
    picks: &LawChains,
    chain: &LawChain,
    rule: &Ruled,
    tools: &[SplitTool],
    first: f64,
    reach: f64,
) -> Result<Body> {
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
        for tool in tools {
            // A round corner has no picked edge of its own: it is kept as joined to its strips.
            cut = match cut_law_strip(&cut, tool, &on_edges) {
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
                Err(e) => return Err(e),
            };
        }
        let tol = far_tolerance(body.size(), length);
        if keeps_far_edge(body, &long, None, &cut, tol, length >= reach)? {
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
    Ok(crate::record::after(cut, &long, &crate::record::counts(&[body])))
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
fn law_up_to_body(body: &Body, record: &brep::Brep, picks: &LawChains, chain: &LawChain, rule: &Ruled, target: &Body) -> Result<(Body, Vec<usize>)> {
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
            Err(e) => Err(noted(&mut refused, e, true)),
        }
    };
    let found = solidcore_ops::ruled_strip::up_to_target(first, reach, attempt, folds)?;
    // Missed, or folded past a strip the body missed in part, the stop refusing none.
    let short = matches!(found, Reach::Missed | Reach::Folded) && refused.is_none();
    match (reached_body(found, refused), longest_missed) {
        (Ok(cut), _) => Ok((cut, Vec::new())),
        (Err(missed), Some(length)) if short => law_past_the_body(body, record, picks, chain, rule, target, length, &inside, missed),
        (Err(e), _) => Err(e),
    }
}

/// A law extension up to a whole body smaller than it ([`law_up_to_body`] found part of the strip
/// that never meets it): the strip `reach` long (one that was built and that the body missed in
/// part, so short of any fold), sewn to the surface, meets the target first on
/// some faces ([`crate::surface_trim::faces_met_first`]); of those whose surfaces pass the surface
/// by ([`stopping_faces`]), the strip is cut by the surfaces, each extended, as up to one face,
/// and sewn to the surface ([`law_up_to_tools`]). With those faces. `missed` (the search's miss
/// or fold) is told where the strip can't be built or meets no face from in front. Refused, as [`past_the_body`]
/// refuses it, where the cut does not end on those faces where the strip meets them.
#[allow(clippy::too_many_arguments)]
fn law_past_the_body(
    body: &Body,
    record: &brep::Brep,
    picks: &LawChains,
    chain: &LawChain,
    rule: &Ruled,
    target: &Body,
    reach: f64,
    inside: &[Vec3],
    missed: KernelError,
) -> Result<(Body, Vec<usize>)> {
    let Ok(long) = law(body, picks, chain, rule, reach) else { return Err(missed) };
    let met = crate::surface_trim::faces_met_first(&long, body, inside, target)?;
    let StoppingFaces { kept, dropped } = stopping_faces(body, target, met, missed)?;
    let tools: Vec<SplitTool> = kept.iter().map(|(face, _)| SplitTool::Face { body: target, face: *face }).collect();
    let cut = law_up_to_tools(body, record, picks, chain, rule, &tools, reach, reach).map_err(|e| match e {
        KernelError::Invalid(m) if m.contains("never reaches") => runs_past_the_body(),
        e => e,
    })?;
    let out = sewn_to(body, std::slice::from_ref(&cut), chain.edges.len())?;
    let tol = on_tolerance(&out, target);
    let points: Vec<Vec3> = kept.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    if !ends_on(&out, &points, tol)? {
        return Err(stops_off_the_body());
    }
    check_dropped_not_crossed(&out, &dropped, tol)?;
    if crate::surface_trim::crosses_body_interior(&out, target)? {
        return Err(runs_through_the_body());
    }
    Ok((out, kept.into_iter().map(|(f, _)| f).collect()))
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
        (Reach::Missed, None) => Err(KernelError::Invalid("part of the extension never meets the body it would extend up to".into())),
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
/// off the original face can be far edges. A law strip (`grown` absent) stands on the
/// sheet along its near edges and has no sides carried over from the sheet. A moved side that
/// ends on the side beside it has an end on the face: [`sides_ending_on`] finds it and the caller
/// asks.
///
/// Keep the existing search for opposite edges: while there is room, grow past
/// any retained boundary between two moved corners. At full reach only a side
/// continuing an original edge is allowed to remain between such corners.
fn keeps_far_edge(body: &Body, long: &Body, grown: Option<&GrownPast>, cut: &Body, tol: f64, at_limit: bool) -> Result<bool> {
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
    let mut far = BTreeMap::<usize, Vec<usize>>::new();
    for (edge, e) in r.edges.iter().enumerate() {
        let [u] = e.uses.as_slice() else { continue };
        let was = origins.as_ref().and_then(|faces| faces.get(u.face as usize)).copied();
        if let Some(grown) = grown
            && !was.is_some_and(|f| grown.contains_key(&f))
        {
            continue;
        }
        let on_sheet = |v: u32| -> Result<bool> {
            let w = r.vertices.get(v as usize).ok_or_else(|| failed("cut back", format!("no vertex {v}")))?;
            Ok(body.faces_within(w.point.into(), tol)?.iter().any(|(f, _)| was.is_none_or(|face| face == *f)))
        };
        let [a, b] = e.vertices;
        if on_sheet(a)? || on_sheet(b)? {
            continue;
        }
        if at_limit
            && let Some(face) = was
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

pub(crate) fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    crate::smlib_error(format!("SMLib extend: {what}"), e)
}

#[cfg(test)]
mod tests {
    use super::*;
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
    /// [`KernelError::Internal`]; a cancelled join fails the extension; a refusal, the edges
    /// turning there, is the crease.
    #[test]
    fn a_kernel_defect_joining_the_edges_is_internal() {
        assert!(matches!(
            join_refusal(solidcore_ops::Error::Internal("boom".into())),
            Err(KernelError::Internal(m)) if m.contains("boom")
        ));
        assert!(matches!(join_refusal(solidcore_ops::Error::Cancelled), Err(KernelError::Failed(_))));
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
            let out = up_to(&tube, &at, &[(top, 0)], &tool, ExtendMode::Natural).unwrap();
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
        let cut = cut_law_strip(&long, &tool, &at).unwrap().unwrap();
        let mut history = cut.history().unwrap().clone();
        for edge in &mut history.edges {
            edge.origins.clear();
        }
        let cut = cut.with_history(history, &[&long]).unwrap();
        assert!(keeps_far_edge(&sheet, &long, None, &cut, far_tolerance(sheet.size(), 4.0), false).unwrap());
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

    #[test]
    fn extending_opposite_edges_keeps_the_sides_between_them() {
        let sheet = flat(0.0, -5.0, 5.0, -5.0, 5.0);
        let post = crate::cylinder(Vec3::new(0.0, 0.0, -5.0), Vec3::Z, 10.0, 10.0).unwrap();
        let face = post.face_at(Vec3::new(0.0, 10.0, 0.0), 1e-6).unwrap();
        let tool = SplitTool::Face { body: &post, face };
        let at = [Vec3::new(0.0, -5.0, 0.0), Vec3::new(0.0, 5.0, 0.0)];
        let out = extend_surface(&sheet, &at, &with(ExtendMode::Natural, ExtendLimit::UpTo(&tool), true)).unwrap();
        // The strip inside the circle consists of two 60° sectors and two triangles.
        let want = 100.0 * PI / 3.0 + 50.0 * 3.0_f64.sqrt();
        assert!((area(&out) - want).abs() < 1e-5, "{}", area(&out));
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
    /// the edge, the wall's plane x = 15, extended, stops the other half too (#31077): 10 * 15. A
    /// wall beside the extension is met nowhere, and refused; so are a tangent extension and a
    /// body through the sheet.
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
        let e = to(&aside, ExtendMode::Natural).unwrap_err();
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

    /// A face met first whose surface, extended, cuts the surface itself is left out while
    /// another stops the extension (#31077): a wall sheet of two faces, x = 30 over y 5…11 and a
    /// side slanting from (30, 5) to (34, 4), whose plane runs back into the square (y = 7.5 at
    /// x = 20). The face x = 30 alone stops the sheet: 20 × 30 = 600.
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
    /// passes only the middle of both (y 5…11: its bottom's plane extended cuts them), and a
    /// sheet there that may grow grows once, until both far edges (y 0…20) lie on it.
    #[test]
    fn law_strips_of_two_chains_go_up_to_a_body() {
        let s = square20();
        let slab = |y0: f64, y1: f64| crate::box_solid(Vec3::new(-20.0, y0, 4.0), Vec3::new(40.0, y1, 5.0)).unwrap();
        for (y0, y1) in [(-5.0, 25.0), (5.0, 11.0)] {
            let out = extend_surface(&s, &OPPOSITE, &law(30.0, ExtendLimit::UpToBody(&slab(y0, y1)))).unwrap();
            assert_eq!(out.face_count(), 3, "{y0}");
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

    /// Tangent off trimmed edges of a curved sheet runs off flat on a law strip for one chain, and
    /// for several grows along the surface, saying so, as it did when law took one chain only:
    /// designs saved then keep their sheets. The dome trimmed at x = 3 and x = 17: off one edge a
    /// second face; off both, still one face, what Natural builds.
    #[test]
    fn a_tangent_extension_of_two_trimmed_chains_still_follows_the_surface() {
        let cut_at = |b: &Body, x: f64| {
            let tool = SplitTool::Plane(Plane::from_normal(Vec3::new(x, 0.0, 0.0), Vec3::X).unwrap());
            crate::trim(b, &tool, Vec3::new(10.0, 10.0, dome_z(10.0, 10.0))).unwrap()
        };
        let s = cut_at(&cut_at(&dome(), 3.0), 17.0);
        let at = [3.0, 17.0].map(|x| Vec3::new(x, 10.0, dome_z(x, 10.0)));
        let tangent = with(ExtendMode::Tangent, ExtendLimit::Distance(1.0), true);
        let (one, notes) = extend_surface_noted(&s, &at[..1], &tangent).unwrap();
        assert_eq!((one.face_count(), notes), (2, vec![]));
        let (both, notes) = extend_surface_noted(&s, &at, &tangent).unwrap();
        assert!(notes.contains(&ExtendNote::TangentFollowsSurface), "{notes:?}");
        assert_eq!(both.face_count(), 1);
        let grown = extend_surface(&s, &at, &natural(1.0)).unwrap();
        assert!(rel(area(&both), area(&grown)) < 1e-12, "{} vs {}", area(&both), area(&grown));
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
        assert!(e.contains("doesn't cut the extension"), "{e}");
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
        assert!(meets_off_shared(&wall, &disk, 0, &rim).unwrap());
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
        for d in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e9] {
            assert!(extend_surface(&s, &at, &natural(d)).is_err(), "{d}");
        }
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
