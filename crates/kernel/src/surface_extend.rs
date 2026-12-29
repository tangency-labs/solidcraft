//! Extend (Surface › Extend): boundary edges of a surface body pushed outward across their
//! face, by a distance, up to a plane, a face or a whole body (natural or law), or (natural only)
//! back to the surface's own bounds. Three ways to continue past an edge, each scx's extension of
//! the sheet (`scx_local::extend_sheet`):
//!
//! - natural: the surface itself continued (a B-spline's end spans as their own polynomials,
//!   which keeps a plane, a cylinder or any conic section on itself);
//! - tangent: straight on along the surface's tangent across the edge (G1), never bending (scx's
//!   `Continuation::Ruled`, main #31971);
//! - curvature: continued keeping the surface's curvature across the edge too (G2).
//!
//! The face is extended where it is its surface's whole parameter box and the edge is a whole
//! side of it: the box grows past that side, the sides next to it continue along the surface's
//! parameter lines, and the face stays one face on the extended surface. Edges picked on two
//! sides grow the box on both, meeting at the box's corner.
//!
//! A body of several faces grows as scx grows it, the sides next to a picked edge (a seam shared
//! with the face beside it, a straight or conic neighbour) carried along. Up to a target, the face is extended
//! past it and trimmed back where the target meets it ([`crate::trim_keep`]: scx's exact
//! intersection). Up to a whole body, it is cut where it first runs into the body's faces as they
//! are, bounded where they end ([`crate::surface_trim::stop_extension`]). Back to the bounds is the face untrimmed to its surface's box
//! ([`crate::untrim`]). A plane's straight edges pushed out with their neighbours lengthened
//! keep the exact planar extension ([`crate::surfaces::extend`]).
//!
//! Refused rather than built: edges between two faces, edges of holes, and (not supported yet)
//! an edge that is not a whole side of its surface's box (a trimmed edge, whose extension is no
//! curve scx holds exactly).
//!
//! A fourth mode, law, builds the extension from the picked edges themselves, not from the
//! surface's box, so a trimmed edge extends too: a ruled strip leaving the edge at a constant
//! angle to the surface (0: tangent), by a distance, up to a plane, a face or sketch curves (the
//! strip alone cut there, the surface never) or up to a whole body (the strip stopped where it
//! first runs into the body's faces), sewn to the surface along the edge. Not back to the
//! surface's bounds: a strip that leaves the surface has no point of them to stop at. See [`ExtendMode::Law`] and the
//! notes at [`law_strip`].

use std::collections::BTreeSet;

use scx_brep::{EdgeId, EdgeShape};
use scx_curve::Curve;
use scx_local::Measure;
use scx_num::units::Length;
use scx_num::vector3d::Point3;
use scx_surface::Surface;
use scx_surface::ruled_strip::{Reach, Refused, Toward, far_tolerance, first_length, ruling_angle};
use solidcraft_geom::PlaneGeom;
use solidcraft_math::Vec3Geom as _;
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::history::{EdgeOrigin, FaceOrigin};
use crate::scx::{made, point, vector, with_cx};
use crate::splitface::CutFailed;
use crate::surface_trim::{TrimKeep, never_meets};
use crate::{KernelError, Result, SplitTool};

/// Most edge picks.
const MAX_PICKS: usize = 10_000;
/// The longest extension by a distance, in mm (a kilometre).
const MAX_DISTANCE: f64 = 1e6;
/// How far past its edge, in body sizes, an extension up to a target runs before it is trimmed
/// back to the target: a target farther than that is not reached.
const REACH: f64 = 50.0;

/// How a surface continues past its edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExtendMode {
    /// The surface itself, continued.
    #[default]
    Natural,
    /// Straight on along the surface's tangent across the edge (G1), never bending.
    Tangent,
    /// Continued keeping the surface's curvature across the edge (G2).
    Curvature,
    /// A strip built from the picked edges themselves, ruled by straight lines leaving each edge
    /// at [`ExtendOptions::angle`] to the surface (0: tangent to it, square to the edge), so a
    /// trimmed edge extends too.
    Law,
}

/// The largest law-extension angle (radians, either way): a right angle, where the strip stands
/// square to the surface along its normal (main #31971, scx repin-c19-3;
/// [`scx_surface::ruled_strip::ANGLE_LIMIT`]).
pub const LAW_ANGLE_LIMIT: f64 = scx_surface::ruled_strip::ANGLE_LIMIT;

/// How far an extension goes.
#[derive(Clone, Copy, Debug)]
pub enum ExtendLimit<'a> {
    /// This far from the edge, measured across the surface.
    Distance(f64),
    /// To where it meets a plane, or the surface of a face (extended).
    UpTo(&'a SplitTool<'a>),
    /// To where it first runs into a whole body, any face of it as it is, never extended (natural
    /// or law). An extension part of which never meets the body is refused.
    UpToBody(&'a Body),
    /// Back to the surface's own bounds (natural only), undoing a trim: a free-form surface's
    /// parameter box, an analytic surface's the box of the face's own span.
    Bounds,
    /// Two faces at a corner they share, each continued until it reaches the other's surface,
    /// both cut and sewn where they meet (main #31078; scx_local::extend_each_other).
    EachOther,
}

/// What [`extend_surface`] does.
#[derive(Clone, Copy, Debug)]
pub struct ExtendOptions<'a> {
    pub mode: ExtendMode,
    pub limit: ExtendLimit<'a>,
    /// Lengthen the edges next to an extended edge to meet the extension. On a face that is its
    /// surface's whole box those edges are parameter lines, which the extension continues.
    pub neighbours: bool,
    /// The law extension's angle to the surface at the edge (radians, from −90° to 90°): 0 continues the surface tangent to it; positive turns the strip toward the
    /// side the face's normal points to, negative away. The other modes ignore it.
    pub angle: f64,
}

/// The boundary edges of `body` picked by points on them, extended as `opts` says. The result is
/// a surface body whose history is over `[body]`: an extended face is the face it was (bounded
/// differently) and its edges the edges they continue.
pub fn extend_surface(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<Body> {
    extend_surface_noted(body, at, opts).map(|(out, _)| out)
}

/// What a caller may want to say about a surface extension that built ([`extend_surface_noted`]).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ExtendNote {
    /// The distance is met at the middle of the side the edge runs along only, not all along the
    /// edge (main: the edge's offset across the surface could not be built at that distance, so
    /// the surface grew past the side by one step).
    MiddleOnly {
        /// The picked point of the edge.
        at: Vec3,
        /// The longest distance the offset is built to, where the kernel names one.
        uniform_up_to: Option<f64>,
        /// Why the offset across the surface was not built, in the kernel's words.
        why: String,
    },
    /// The extension of a one-face sheet could not be checked for running back through the face
    /// it extends (main #34464): built all the same. scx marks such a result as sampled, not
    /// proved ([`scx_num::cert::Owed::RunsBack`]).
    SelfCrossingUnchecked {
        /// Why the check could not be made, in the kernel's words.
        why: String,
    },
    /// A tangent extension of an edge trimmed within a curved surface could not run off flat, so
    /// the trim grew along the surface and the extension bends with it (main #31971).
    TangentFollowsSurface,
}

/// What is said of [`ExtendNote::TangentFollowsSurface`]: a tangent extension that could not run
/// off flat and follows the surface instead, bending with it.
pub const TANGENT_FOLLOWS_THE_SURFACE: &str =
    "Tangent could not run off flat from these edges (flat strips off them would not meet), so the extension follows the surface and bends with it";

/// [`extend_surface`], with what the caller may want to say about the extension: a distance met at
/// the side's middle only, where it could not be met all along the edge ([`all_along`]).
///
/// # Errors
/// Those of [`extend_surface`].
pub fn extend_surface_noted(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Vec<ExtendNote>)> {
    let mut notes = Vec::new();
    let (out, _) = extend_meeting(body, at, opts, &mut notes)?;
    Ok((out, notes))
}

/// [`extend_surface`], and the faces of the target body whose surfaces, extended, cut the
/// extension (up to a whole body smaller than the extension, [`past_the_body`]; none otherwise).
/// What is to be said of it goes to `notes`.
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
    let at = &off_seams(body, at)?;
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
        _ => {}
    }
    if opts.mode == ExtendMode::Law && ruling_angle(opts.angle).is_err() {
        return Err(KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()));
    }
    if opts.mode == ExtendMode::Law {
        // The usual refusals: edges between two faces, edges of holes.
        let picked = picked_edges(body, at)?;
        let edges: BTreeSet<usize> = picked.iter().map(|(e, _)| *e).collect();
        return match opts.limit {
            ExtendLimit::Distance(d) => law(body, at, edges.len(), opts.angle, d).map(alone),
            ExtendLimit::UpTo(tool) => law_up_to(body, at, &edges, opts.angle, tool).map(alone),
            ExtendLimit::UpToBody(target) => law_up_to_body(body, at, &edges, opts.angle, target),
            // Refused above: a strip leaving the surface has no point of its bounds to stop at.
            ExtendLimit::Bounds => Err(KernelError::Invalid("only a natural extension goes back to the surface's bounds".into())),
            // A strip leaving the surface has no corner to continue to the other face's surface.
            ExtendLimit::EachOther => Err(KernelError::Invalid("extending at each other continues each face in its own surface (natural, tangent or curvature): a law extension builds a new strip off the edges".into())),
        };
    }
    // A plane's straight edges pushed out with their neighbours lengthened: the exact planar
    // extension (what designs saved before the other modes build).
    if let (ExtendMode::Natural, ExtendLimit::Distance(d), true) = (opts.mode, opts.limit, opts.neighbours)
        && plain_planar(body)?
    {
        return crate::surfaces::extend(body, at, d).map(alone);
    }
    let picked = picked_edges(body, at)?;
    let out = match opts.limit {
        ExtendLimit::Bounds => {
            let faces: BTreeSet<usize> = picked.iter().map(|(_, f)| *f).collect();
            back_to_bounds(body, &faces.into_iter().collect::<Vec<_>>()).map(alone)
        }
        ExtendLimit::Distance(d) => {
            picked_once(at, &picked)?;
            all_along(body, at, &picked, d, opts.mode, notes).map(alone)
        }
        ExtendLimit::UpTo(tool) => up_to(body, &picked, tool, opts.mode).map(alone),
        ExtendLimit::UpToBody(target) => up_to_body(body, at, &picked, target, opts.mode),
        ExtendLimit::EachOther => each_other(body, &picked, opts.mode).map(alone),
    };
    match out {
        Err(KernelError::Invalid(m)) if opts.mode == ExtendMode::Tangent && no_flat_run_off(body, &picked, &m)? => {
            flat_from_edges(body, at, &picked, opts.limit, m, notes)
        }
        out => out,
    }
}

/// Whether `m` is [`refusal`]'s of a flat run-off that is not on the surface past one of the
/// picked edges (`ExtendUnsupported::FlatRunOff`).
fn no_flat_run_off(body: &Body, picked: &[(usize, usize)], m: &str) -> Result<bool> {
    let Some((e, _)) = picked.first() else { return Ok(false) };
    Ok(m.contains(&scx_local::ExtendUnsupported::FlatRunOff(body.edge_id(*e)?).to_string()))
}

/// Tangent off an edge the surface bends across (`m`: scx's refusal of it), as main builds it
/// (#31971): the flat run-off made from the edges themselves, the law strip at 0° (tangent to the
/// surface, square to the edge), sewn on. Where no such strip can be built (strips off a corner
/// whose far edges don't meet), the trim is grown along the surface, as it was before tangent ran
/// off flat, so a design that built then still builds, and `notes` says that it bends.
fn flat_from_edges(
    body: &Body,
    at: &[Vec3],
    picked: &[(usize, usize)],
    limit: ExtendLimit,
    m: String,
    notes: &mut Vec<ExtendNote>,
) -> Result<(Body, Vec<usize>)> {
    let edges: BTreeSet<usize> = picked.iter().map(|(e, _)| *e).collect();
    let strip = match limit {
        ExtendLimit::Distance(d) => law(body, at, edges.len(), 0.0, d),
        ExtendLimit::UpTo(tool) => law_up_to(body, at, &edges, 0.0, tool),
        _ => return Err(KernelError::Invalid(m)),
    };
    let grown = match (strip, limit) {
        (Ok(out), _) => return Ok(alone(out)),
        (Err(e), _) if halts(&e) => return Err(e),
        (Err(_), ExtendLimit::Distance(d)) => all_along(body, at, picked, d, ExtendMode::Natural, notes)?,
        (Err(_), ExtendLimit::UpTo(tool)) => up_to(body, picked, tool, ExtendMode::Natural)?,
        (Err(e), _) => return Err(e),
    };
    notes.push(ExtendNote::TangentFollowsSurface);
    Ok(alone(grown))
}

/// An extension that extends no face of the target.
fn alone(out: Body) -> (Body, Vec<usize>) {
    (out, Vec::new())
}

/// [`extend_surface`] up to a whole body (`opts.limit` [`ExtendLimit::UpToBody`]), with the target
/// body's face grown to meet it where it is smaller than the extension (#31077): the extended
/// surface, and the grown target (its history over `[target]`), or `None` where the extension
/// stops on the target's faces as they are and nothing need grow ([`grown_target`]).
///
/// # Errors
/// A limit other than a whole body; [`extend_surface`]'s refusals; [`grown_target`]'s.
pub fn extend_surface_growing_target(body: &Body, at: &[Vec3], opts: &ExtendOptions) -> Result<(Body, Option<Body>)> {
    let ExtendLimit::UpToBody(target) = opts.limit else {
        return Err(KernelError::Invalid("only an extension up to a whole body grows the body it extends up to".into()));
    };
    let (out, faces) = extend_meeting(body, at, opts, &mut Vec::new())?;
    if faces.is_empty() {
        return Ok((out, None));
    }
    let grown = grown_target(target, &faces, &out, body, at, opts)?;
    Ok((out, Some(grown)))
}

/// How scx continues a surface in `mode`; none for a law extension, which is built from its edges.
/// Tangent goes on flat, as main's does since #31971, in every design: the mirrored run-off of
/// earlier builds curled back the way the surface came.
fn continuation(mode: ExtendMode) -> Option<scx_local::Continuation> {
    match mode {
        ExtendMode::Natural => Some(scx_local::Continuation::Natural),
        ExtendMode::Tangent => Some(scx_local::Continuation::Ruled),
        ExtendMode::Curvature => Some(scx_local::Continuation::Curvature),
        ExtendMode::Law => None,
    }
}

/// Two faces at a corner they share, each continued until it reaches the other's surface, both
/// cut and sewn where they meet (`scx_local::extend_each_other`; main #31078). `picked` is the
/// two picked edges, each with its face. The refusals keep the pin's wording. The history is
/// scx's: a face cut where it met is the face it was, bounded differently; a face scx did not
/// touch is kept.
fn each_other(body: &Body, picked: &[(usize, usize)], mode: ExtendMode) -> Result<Body> {
    let how = match continuation(mode) {
        Some(how) => how,
        None => return Err(KernelError::Invalid("extending at each other continues each face in its own surface (natural, tangent or curvature): a law extension builds a new strip off the edges".into())),
    };
    let mut picks = Vec::with_capacity(picked.len());
    for &(e, f) in picked {
        picks.push((body.edge_id(e)?, body.face_id(f)?));
    }
    let done = with_cx(|cx| {
        scx_local::extend_each_other(body.scx()?, &picks, how, cx).map_err(|e| match e {
            scx_local::LocalError::Refused(scx_local::LocalRefusal::Meet(why)) => KernelError::Invalid(why.to_string()),
            scx_local::LocalError::Unsupported(scx_local::LocalCause::Meet(why)) => KernelError::Invalid(format!("not supported yet: {why}")),
            e => failed("each other", e),
        })
    })?;
    crate::scx::warned::say_all("extend", Some(body), &done.report.warnings);
    Ok(Body::held(made(done.body, &done.changes, &[body.scx_held()?])?))
}

/// Whether `body` is one plane face of one loop of straight edges.
fn plain_planar(body: &Body) -> Result<bool> {
    let brep = body.scx()?;
    let mut faces = brep.faces();
    let (Some(face), None) = (faces.next(), faces.next()) else { return Ok(false) };
    Ok(matches!(face.surface(), Surface::Plane(_))
        && face.loops().len() == 1
        && face.uses().all(|u| matches!(u.edge().shape(), EdgeShape::Curve { curve: Curve::Line(_), .. })))
}

/// The edge of `brep` nearest `p` (its place in `edges`) and its exact distance: the first of
/// equals.
fn nearest_edge(brep: &scx_brep::Brep, edges: &[scx_brep::EdgeId], p: Vec3) -> Result<Option<(f64, usize)>> {
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    let mut best: Option<(f64, usize)> = None;
    for (i, &e) in edges.iter().enumerate() {
        let d = scx_bodyq::edge_distance(brep, e, point([p.x, p.y, p.z]), &mut budget, &stop).map_err(|err| failed("pick", err))?.mm();
        if best.is_none_or(|(b, _)| d < b) {
            best = Some((d, i));
        }
    }
    Ok(best)
}

/// The picks `at`, one moved where [`picked_edges`] would take an edge that can't be extended at a
/// point where an outline edge ends too (where a full cylinder's seam meets its rim, [r, 0, h]):
/// to the middle of that outline edge, so that every later pick from the point finds it (#37010).
pub(crate) fn off_seams(body: &Body, at: &[Vec3]) -> Result<Vec<Vec3>> {
    let brep = body.scx()?;
    let ids = body.ids().ok_or_else(|| failed("pick", "the body has no edges"))?;
    let on = body.size() * 1e-9 + 1e-9;
    // Whether an extension can grow the edge: one face's, on its outer loop (its first).
    let on_an_outline = |i: usize| {
        let uses: Vec<_> = ids.edges.get(i).and_then(|&e| brep.edge(e)).map(|e| e.uses().collect()).unwrap_or_default();
        matches!(uses.as_slice(), [only] if only.lp().index() == 0)
    };
    let mut out = at.to_vec();
    for p in &mut out {
        let ends_here = |i: usize| {
            ids.edges
                .get(i)
                .and_then(|&e| brep.edge(e))
                .is_some_and(|e| [e.start().point(), e.end().point()].into_iter().any(|q| Vec3::new(q.x, q.y, q.z).dist(*p) <= on))
        };
        // Only a pick at an end moves: one along an edge's middle is on it. A closed rim moves too
        // where an edge that can't be extended ends on it (#37398): a later pick there can take
        // that one.
        let Some((d, taken)) = nearest_edge(brep, &ids.edges, *p)? else { continue };
        let closed = |i: usize| ids.edges.get(i).and_then(|&e| brep.edge(e)).is_some_and(|e| e.start().id() == e.end().id());
        let seam_ends_here = || (0..ids.edges.len()).any(|i| !on_an_outline(i) && ends_here(i));
        if d > on || !ends_here(taken) || (on_an_outline(taken) && !(closed(taken) && seam_ends_here())) {
            continue;
        }
        let rim = (0..ids.edges.len()).find(|&i| ends_here(i) && on_an_outline(i));
        if let Some(rim) = rim
            && let Some(middle) = crate::edge_middle(body, rim)?
        {
            *p = middle;
        }
    }
    Ok(out)
}

/// The boundary edges the points pick, each with its face (indices): for each point, the edge
/// nearest it, within a twentieth of the body's size. An edge two faces share, or one of a
/// hole, is refused.
pub(crate) fn picked_edges(body: &Body, at: &[Vec3]) -> Result<Vec<(usize, usize)>> {
    let brep = body.scx()?;
    let ids = body.ids().ok_or_else(|| failed("pick", "the body has no edges"))?;
    let reach = body.size() * 0.05 + 1e-6;
    let mut picked = Vec::with_capacity(at.len());
    for p in at {
        let index = match nearest_edge(brep, &ids.edges, *p)? {
            Some((d, i)) if d <= reach => i,
            _ => return Err(KernelError::Invalid(format!("no edge at {p}"))),
        };
        let edge = brep.edge(ids.edges[index]).ok_or_else(|| failed("pick", "a picked edge is missing"))?;
        if let Some(faces) = crate::scx::many_faces::on(brep, edge.id()) {
            return Err(KernelError::Invalid(format!("this edge joins {faces} and can't be extended: pick edges on the surface's boundary")));
        }
        let uses: Vec<_> = edge.uses().collect();
        let [only] = uses.as_slice() else {
            return Err(KernelError::Invalid("an edge between two faces can't be extended: pick edges on the surface's boundary".into()));
        };
        // A face's first loop is its outer one.
        if only.lp().index() != 0 {
            return Err(KernelError::Invalid("not supported yet: extending an edge of a hole (Untrim takes holes away)".into()));
        }
        let face = ids.face_index(only.face().id()).ok_or_else(|| failed("pick", "a picked edge's face is missing"))?;
        picked.push((index, face));
    }
    Ok(picked)
}

/// Refuses a point that picks an edge an earlier point picked (`picked`, each point's edge and
/// face, in the order of `at`): the pin extends the edges one pick at a time, so its first pick
/// moves the edge and the second finds no edge there (PF5181). The pin's second pick finds the
/// moved edge again where the distance is within the pick's reach and extends it twice; here a
/// repeated pick is refused at any distance (one behaviour: an edge is extended once).
fn picked_once(at: &[Vec3], picked: &[(usize, usize)]) -> Result<()> {
    for (k, ((edge, _), p)) in picked.iter().zip(at).enumerate() {
        if picked.iter().take(k).any(|(e, _)| e == edge) {
            return Err(KernelError::Invalid(format!("no edge at {p}: its edge is picked already, and the first pick moves it")));
        }
    }
    Ok(())
}

/// `body` extended by its own `distance` past the edges picked at `at` (`picked`, edge and face):
/// met all along each edge ([`Measure::AllAlong`]) or, where scx refuses that and the middle of the
/// side can meet it ([`Measure::AtMiddle`]), at the middle, said in `notes` with scx's reason, as
/// main does. Where neither builds, the refusal is the middle's. An extension that would run back
/// through its own face, or a flat run-off that is not on the surface, is refused as it is: the
/// middle is no way round either.
fn all_along(body: &Body, at: &[Vec3], picked: &[(usize, usize)], distance: f64, mode: ExtendMode, notes: &mut Vec<ExtendNote>) -> Result<Body> {
    use scx_local::{ExtendRefusal, ExtendUnsupported, LocalCause, LocalError, LocalRefusal};

    let why = match grown(body, picked, distance, mode, Measure::AllAlong, Use::Result)? {
        Ok(out) => {
            notes.extend(self_crossing_unchecked(body, &out));
            return Ok(out);
        }
        Err(e) => match &e {
            LocalError::Refused(LocalRefusal::Extend(ExtendRefusal::RunsBack(_)))
            | LocalError::Unsupported(LocalCause::Extend(ExtendUnsupported::RunBackUndecided(_) | ExtendUnsupported::FlatRunOff(_))) => {
                return Err(refusal(e, distance));
            }
            scx_local::LocalError::Refused(scx_local::LocalRefusal::Extend(why)) => offset_refusal(why),
            scx_local::LocalError::Unsupported(scx_local::LocalCause::Extend(why)) => format!("not supported yet: {why}"),
            _ => return Err(refusal(e, distance)),
        },
    };
    let out = grown(body, picked, distance, mode, Measure::AtMiddle, Use::Result)?.map_err(|e| refusal(e, distance))?;
    notes.extend(self_crossing_unchecked(body, &out));
    // scx names no distance the whole edge is sure to move by (`reach` is measured, no promise).
    notes.extend(at.iter().map(|p| ExtendNote::MiddleOnly { at: *p, uniform_up_to: None, why: why.clone() }));
    Ok(out)
}

/// The note of an extension `out` of `body` that scx built without settling whether it runs back
/// through the face it extends (`Owed::RunsBack`, new on `out`).
fn self_crossing_unchecked(body: &Body, out: &Body) -> Option<ExtendNote> {
    let owed = format!("{:?}", scx_num::cert::Owed::RunsBack);
    let owes = |b: &Body| b.sampled_not_proved().contains(&owed);
    (owes(out) && !owes(body))
        .then(|| ExtendNote::SelfCrossingUnchecked { why: "scx did not settle whether the grown face crosses itself (Owed::RunsBack)".into() })
}

/// Why the distance is not met all along an edge, inside the note's brackets: main's words where it
/// has the reason, else scx's.
fn offset_refusal(why: &scx_local::ExtendRefusal) -> String {
    use scx_local::ExtendRefusal as R;
    match why {
        R::Folds(_) => "the moved edge's offset folds over itself, past its radius of curvature on the surface".into(),
        R::SurfaceEnds { .. } | R::NeighbourEnds { .. } | R::TooFar(_) => "the moved edge's offset leaves the surface".into(),
        R::Crosses(_) => "the grown trim crosses the face's own outline".into(),
        R::Wraps(_) => "it would wrap round its surface past a full turn".into(),
        R::UnevenInSheet(_) => "the surface has several faces, and past this edge one of them does not grow the same distance all along".into(),
        R::SeveralUneven(_) => "two of the picked edges meet at a corner of a face that does not grow the same distance all along them".into(),
        why => why.to_string(),
    }
}

/// The faces of `body` continued `distance` past the picked edges (`picked`, edge and face), to be
/// trimmed back to a target: the distance is a reach, met at the middle of each side
/// ([`Measure::AtMiddle`]). With the faces of the picked edges.
fn continued(body: &Body, picked: &[(usize, usize)], distance: f64, mode: ExtendMode) -> Result<(Body, Vec<usize>)> {
    let out = grown(body, picked, distance, mode, Measure::AtMiddle, Use::CutBack)?.map_err(|e| refusal(e, distance))?;
    let mut faces: Vec<usize> = picked.iter().map(|(_, f)| *f).collect();
    faces.sort_unstable();
    faces.dedup();
    Ok((out, faces))
}

/// What an extension is for ([`grown`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// It is the result, so it must not run back through its own face (`scx_local::extend_sheet`).
    Result,
    /// It is a reach, cut back to a target afterwards: what runs back out there may be cut off
    /// (`scx_local::extend_sheet_to_cut`).
    CutBack,
}

/// The faces of `body` continued `distance` past the picked edges as `mode` says
/// (`scx_local::extend_sheet`, the sides next to them carried along), the distance met where
/// `measure` says; or scx's refusal.
fn grown(
    body: &Body,
    picked: &[(usize, usize)],
    distance: f64,
    mode: ExtendMode,
    measure: Measure,
    used: Use,
) -> Result<std::result::Result<Body, scx_local::LocalError>> {
    let how = continuation(mode).ok_or_else(|| failed("extend", "a law extension is built from its edges, not by scx's continuation"))?;
    let mut edges: Vec<EdgeId> = Vec::with_capacity(picked.len());
    for (e, _) in picked {
        let id = body.edge_id(*e)?;
        if !edges.contains(&id) {
            edges.push(id);
        }
    }
    let brep = body.scx()?;
    let extend = match used {
        Use::Result => scx_local::extend_sheet,
        Use::CutBack => scx_local::extend_sheet_to_cut,
    };
    match with_cx(|cx| extend(brep, &edges, Length::from_mm(distance), how, measure, cx)) {
        Ok(done) => {
            crate::scx::warned::say_all("extend", Some(body), &done.report.warnings);
            Ok(Ok(Body::held(made(done.body, &done.changes, &[body.scx_held()?])?)))
        }
        Err(e) => Ok(Err(e)),
    }
}

/// scx's refusal of an extension by `distance`, as this command says it.
fn refusal(e: scx_local::LocalError, distance: f64) -> KernelError {
    use scx_local::{ExtendRefusal, ExtendUnsupported};
    match e {
        scx_local::LocalError::Refused(scx_local::LocalRefusal::Extend(ExtendRefusal::RunsBack(_))) => {
            KernelError::Invalid("the extension would run back through the face it extends: extend it a shorter distance, or in another mode".into())
        }
        scx_local::LocalError::Unsupported(scx_local::LocalCause::Extend(ExtendUnsupported::RunBackUndecided(_))) => KernelError::Invalid(
            "it could not be proved that the extension stays clear of the face it extends: extend it a shorter distance, or in another mode".into(),
        ),
        // scx's extend causes carry the pin's words in their Display.
        scx_local::LocalError::Unsupported(scx_local::LocalCause::Extend(why)) => {
            KernelError::Invalid(format!("not supported yet: extending this edge: {why}"))
        }
        // Too long to build (the pin's `too_long`): a shorter extension may build, so an
        // up-to search shortens it ([`too_long`]).
        scx_local::LocalError::Refused(scx_local::LocalRefusal::Extend(why)) if too_far(&why) => {
            KernelError::TooLarge(format!("{TOO_LONG} {distance} mm there: {}", too_far_words(&why)).into())
        }
        // The distance can be one an extension up to a face tried, so it is not said here.
        scx_local::LocalError::Refused(scx_local::LocalRefusal::Extend(ExtendRefusal::NeverMeets(_))) => {
            KernelError::Invalid("the surface cannot be extended there: an edge beside the picked one, carried on, never meets the moved edge".into())
        }
        scx_local::LocalError::Refused(scx_local::LocalRefusal::Extend(why)) => {
            KernelError::Invalid(format!("the surface cannot be extended {distance} mm there: {why}"))
        }
        scx_local::LocalError::Unsupported(why) => KernelError::Invalid(format!("not supported yet: extending this edge: {why:?}")),
        scx_local::LocalError::Refused(why) => KernelError::Invalid(format!("the surface cannot be extended {distance} mm there: {why:?}")),
        e => failed("extend", e),
    }
}

/// The point halfway along edge `e` (an index) of `body`.
fn edge_middle(body: &Body, e: usize) -> Result<Vec3> {
    let brep = body.scx()?;
    let edge = brep.edge(body.edge_id(e)?).ok_or_else(|| failed("edge", format!("no edge {e}")))?;
    let EdgeShape::Curve { curve, interval } = edge.shape() else { return Err(failed("edge", format!("edge {e} has no curve"))) };
    let q = curve.point(0.5 * (interval.min() + interval.max()));
    Ok(Vec3::new(q.x, q.y, q.z))
}

/// The faces extended past the target and trimmed back where the target meets them, keeping the
/// pieces the faces themselves lie in. Where the extension long enough to pass the target is too
/// long to build ([`too_long`]: a curved edge's offset folds first), a shorter one is built
/// ([`scx_surface::ruled_strip::up_to_target`] picks the lengths, as a law extension's): only a
/// target the extension reaches before it is too long is accepted, the target cutting it all along
/// ([`keeps_far_edge`]), and none that loses what a shorter one reached ([`check_cut_coverage`]).
fn up_to(body: &Body, picked: &[(usize, usize)], tool: &SplitTool, mode: ExtendMode) -> Result<Body> {
    let reach = body.size().max(1e-6) * REACH;
    let mut faces: Vec<usize> = picked.iter().map(|(_, f)| *f).collect();
    faces.sort_unstable();
    faces.dedup();
    let inside = faces.iter().map(|f| crate::surface_untrim::face_point(body, *f)).collect::<Result<Vec<_>>>()?;
    let mut reached = Vec::new();
    // Why the last length refused as too long was: the search closes in on the longest that builds,
    // so it is what stops the extension there.
    let mut folded: Option<String> = None;
    // The extension `length` long cut at the target, or `None` where a target it never reaches
    // (behind the edge, or beside it) leaves its far end on what is kept.
    let attempt = |length: f64| -> Result<Option<(Body, Body, f64)>> {
        let (long, _) = continued(body, picked, length, mode).inspect_err(|e| {
            if let Some(why) = too_long_cause(e) {
                folded = Some(why);
            }
        })?;
        let cut = match crate::surface_trim::trim_keep_if_crossed(&long, tool, TrimKeep::Regions(&inside))? {
            Some(cut) => cut,
            // a shortened extension the target does not cross yet: too short
            None if length < reach => return Ok(None),
            None => return Err(crate::splitface::misses_the_faces()),
        };
        let tol = far_tolerance(body.size(), length);
        if keeps_far_edge(body, &long, false, &cut, tol)? {
            if matches!(tool, SplitTool::Face { .. }) {
                remember_cut(&cut, &mut reached)?;
            }
            return Ok(None);
        }
        Ok(Some((long, cut, tol)))
    };
    match scx_surface::ruled_strip::up_to_target(reach, reach, attempt, |e| refused_as(e, too_long, Refused::Ends))? {
        Reach::Cut((long, cut, tol)) => {
            check_cut_coverage(&long, &cut, std::slice::from_ref(tool), &reached, tol)?;
            Ok(crate::record::after(cut, &long, &crate::record::counts(&[body])))
        }
        Reach::Missed => Err(KernelError::Invalid("part of the extension never reaches the face it extends up to".into())),
        Reach::Folded => {
            let why = folded.unwrap_or_else(|| "it is too long to build before it gets there".to_owned());
            Err(KernelError::TooLarge(format!("the surface cannot be extended up to that face: {why}").into()))
        }
    }
}

/// How far past its edges (picked at `at`) `body` extends to reach past all of `target`: its own
/// reach ([`REACH`]), or past the farthest corner of the target's box from a pick, with room for the
/// body's other points, when that is farther.
fn reach_of(body: &Body, at: &[Vec3], target: &Body) -> Result<f64> {
    let size = body.size().max(1e-6);
    let own = size * REACH;
    // A target with no exact form (a mesh) is refused where it would cut.
    let (Some(p), false) = (at.first(), target.is_mesh()) else { return Ok(own) };
    let bb = target.exact_bounds()?;
    let far = |lo: f64, hi: f64, q: f64| (q - lo).abs().max((hi - q).abs());
    let (dx, dy, dz) = (far(bb.min.x, bb.max.x, p.x), far(bb.min.y, bb.max.y, p.y), far(bb.min.z, bb.max.z, p.z));
    let farthest = (dx * dx + dy * dy + dz * dz).sqrt();
    if !farthest.is_finite() {
        return Err(failed("target distance", "the target's box is not finite"));
    }
    Ok(own.max(farthest + 2.0 * size))
}

/// Whether scx refuses an extension as too long to build (the pin's `too_long`): a trimmed edge
/// of a curved face whose offset folds past its radius of curvature (an arc shrinking past its
/// centre, moved ends crossing, grown loops crossing, the offset folding over itself), or one that
/// leaves the surface (wraps onto itself, or past where it can be continued).
fn too_far(why: &scx_local::ExtendRefusal) -> bool {
    use scx_local::ExtendRefusal as R;
    matches!(
        why,
        R::PastCentre(_)
            | R::Flips(_)
            | R::Crosses(_)
            | R::Wraps(_)
            | R::Laps(_)
            | R::TooFar(_)
            | R::Folds(_)
            | R::SurfaceEnds { .. }
            | R::NeighbourEnds { .. }
    )
}

/// Why an extension is too long to build ([`too_far`]): scx's words, but of moved ends that cross
/// SolidCraft's own, which say what crosses.
fn too_far_words(why: &scx_local::ExtendRefusal) -> String {
    match why {
        scx_local::ExtendRefusal::Flips(_) => "the neighbours cross before the distance".to_owned(),
        why => why.to_string(),
    }
}

/// The reason in a refusal of an extension too long to build ([`too_long`]), without its length.
fn too_long_cause(e: &KernelError) -> Option<String> {
    let KernelError::TooLarge(m) = e else { return None };
    m.strip_prefix(TOO_LONG)?.split_once(" mm there: ").map(|(_, why)| why.to_owned())
}

/// How [`continued`] begins its refusal of an extension too long to build ([`too_far`]), read
/// back by [`too_long`].
const TOO_LONG: &str = "the surface cannot be extended";

/// Whether `e` is an extension too long to build ([`too_far`]), as [`continued`] reports it.
fn too_long(e: &KernelError) -> bool {
    matches!(e, KernelError::TooLarge(m) if m.starts_with(TOO_LONG))
}

/// The faces extended past the target body and cut where they first run into it, keeping the
/// pieces the surface's own faces lie in, and the faces of the target whose surfaces, extended,
/// cut them. Where the target's faces as they are stop all of the extension, they cut it and no
/// face is extended. Where the target is smaller than the extension (part of it never meets the
/// target as it is), the surfaces of the faces it meets first cut it, each extended
/// ([`met_first`], #31077). Where the extension long enough to pass the whole body ([`reach_of`])
/// is too long ([`too_long`]), a shorter one is built ([`scx_surface::ruled_strip::up_to_target`]
/// picks the lengths, as a law extension's): only a body the extension reaches before it is too
/// long is accepted (the stop says where part of it never meets the body). Where no shortened
/// length is stopped whole by the body as it is, the longest one is stopped by the faces it meets
/// first, as the whole extension is: a body smaller than the extension (a lid narrower than the
/// edge) is still reached.
fn up_to_body(body: &Body, at: &[Vec3], picked: &[(usize, usize)], target: &Body, mode: ExtendMode) -> Result<(Body, Vec<usize>)> {
    let inside = (0..body.face_count()).map(|f| crate::surface_untrim::face_point(body, f)).collect::<Result<Vec<_>>>()?;
    let along = one_way(body, picked)?;
    let mut shortened = false;
    // the longest shortened extension that missed part of the body:
    // where no length is cut whole, the faces it meets first may still stop it
    let mut longest: Option<(f64, Body)> = None;
    let attempt = |length: f64| -> Result<Option<(Body, Vec<usize>)>> {
        let (long, _) = continued(body, picked, length, mode).inspect_err(|e| shortened |= too_long(e))?;
        let stopped = match along {
            Some(along) => crate::surface_trim::stop_extension_along(&long, body, target, along),
            None => crate::surface_trim::stop_extension(&long, body, &inside, target),
        };
        match stopped {
            Ok(Some(cut)) => Ok(Some((crate::record::after(cut, &long, &crate::record::counts(&[body])), Vec::new()))),
            // a shortened extension that misses part of the body may be too short: the search
            // goes on, the longest such kept
            Ok(None) if shortened => {
                if longest.as_ref().is_none_or(|(l, _)| length > *l) {
                    longest = Some((length, long));
                }
                Ok(None)
            }
            // the whole extension passes the body by in part: the faces it meets first stop it
            Ok(None) => met_first(body, &long, &inside, target, never_meets()).map(Some),
            Err(e) => Err(e),
        }
    };
    let reach = reach_of(body, at, target)?;
    let found = scx_surface::ruled_strip::up_to_target(reach, reach, attempt, |e| refused_as(e, too_long, Refused::Ends));
    match &found {
        Ok(Reach::Cut(_)) => {}
        Err(e) if halts(e) => {}
        // No length was stopped whole by the body as it is: a body smaller than the extension
        // (part of the longest shortened one never meets it) is stopped by the faces it meets
        // first, as where the whole extension builds ([`past_the_body`]'s checks guard it).
        // Where that refuses too, the search's own answer is said.
        _ => {
            if let Some((_, long)) = longest {
                match met_first(body, &long, &inside, target, never_meets()) {
                    Ok(cut) => return Ok(cut),
                    Err(e) if halts(&e) => return Err(e),
                    Err(_) => {}
                }
            }
        }
    }
    match found? {
        Reach::Cut(cut) => Ok(cut),
        Reach::Missed => Err(never_meets()),
        Reach::Folded => {
            Err(KernelError::Invalid("the extension folds over itself or leaves its surface before it reaches the body it extends up to".into()))
        }
    }
}

/// Whether failure `e` is the work's own rather than the extension's answer: the kernel failed
/// inside, or the work on this thread was stopped (cancelled, or its allowance spent).
pub(crate) fn halts(e: &KernelError) -> bool {
    matches!(e, KernelError::Internal(_)) || crate::stop::current().is_some_and(|s| s.is_stopped()) || crate::watch::cancelled()
}

/// How failure `e` of an extension moves the search for its length
/// ([`scx_surface::ruled_strip::up_to_target`]): the work's own failure ([`halts`]) ends it
/// wherever it is met, one too long to build (`long`) is shortened, any other is `other`.
fn refused_as(e: &KernelError, long: impl Fn(&KernelError) -> bool, other: Refused) -> Refused {
    if halts(e) {
        Refused::Ends
    } else if long(e) {
        Refused::TooLong { largest: None }
    } else {
        other
    }
}

/// Where an extension up to `tool` is measured to for its first length ([`first_strip`]): a plane
/// itself, a face by its body's bounds; `None` for a tool of curves, built at the longest first.
fn toward_tool(tool: &SplitTool) -> Option<Toward> {
    match tool {
        SplitTool::Plane(plane) => {
            let (o, n) = (plane.origin, plane.normal());
            Some(Toward::Plane { origin: point([o.x, o.y, o.z]), normal: vector([n.x, n.y, n.z]) })
        }
        SplitTool::Face { body, .. } => toward_body(body),
        _ => None,
    }
}

/// Where an extension up to the whole of `target` is measured to: its bounds; `None` where it has
/// none (a mesh, refused where it would cut).
fn toward_body(target: &Body) -> Option<Toward> {
    if target.is_mesh() {
        return None;
    }
    let bb = target.exact_bounds().ok()?;
    let corner = |p: Vec3| point([p.x, p.y, p.z]);
    scx_num::extent3d::Extent3d::from_corners(corner(bb.min), corner(bb.max)).map(Toward::Box)
}

/// The length of the first strip off `edges` up to a target at `toward`, at most `longest`: a
/// little past the least that can reach it from the edges' middles
/// ([`scx_surface::ruled_strip::first_length`]).
fn first_strip(body: &Body, edges: &BTreeSet<usize>, toward: Option<Toward>, longest: f64) -> Result<f64> {
    let from = edges.iter().map(|e| edge_middle(body, *e).map(|p| point([p.x, p.y, p.z]))).collect::<Result<Vec<_>>>()?;
    Ok(first_length(&from, toward, body.size().max(1e-6), longest))
}

/// `long`, an extension of `body` that passes `target` by in part (`missed`, the stop's refusal),
/// stopped by the surfaces of the target's faces it meets first ([`stopping_faces`],
/// [`past_the_body`]), with those faces.
fn met_first(body: &Body, long: &Body, inside: &[Vec3], target: &Body, missed: KernelError) -> Result<(Body, Vec<usize>)> {
    let met = crate::surface_trim::faces_met_first(long, body, inside, target)?;
    let StoppingFaces { kept, dropped } = stopping_faces(body, target, met, missed)?;
    let cut = past_the_body(body, long, inside, target, &kept, &dropped)?;
    Ok((cut, kept.into_iter().map(|(f, _)| f).collect()))
}

/// The most faces of a target whose surfaces, extended, cut an extension past it.
const MAX_STOP_FACES: usize = 64;

/// The faces of a target an extension meets first, each with points along where it does.
struct StoppingFaces {
    /// Those whose surfaces, extended, pass the original surface by: they stop the extension.
    kept: Vec<(usize, Vec<Vec3>)>,
    /// Those left out because their surfaces, extended, cut the original surface.
    dropped: Vec<(usize, Vec<Vec3>)>,
}

/// Of the faces of `target` an extension of `body` meets first (`met`, each with points along
/// where it does: [`crate::surface_trim::faces_met_first`]), those whose surfaces, extended, pass
/// the surface itself by. A face whose extended surface cuts or runs into the surface (a side the
/// extension runs nearly along, a face slanting back over the edge) is left out while others stop
/// the extension in front of it ([`check_dropped_not_crossed`] refuses the rest); where none is
/// left, that is refused. `missed` (the stop's refusal) is told where no face is met from in front
/// at all.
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
        match crate::splitface::split_if_crossed(body, &all, &tool).map_err(KernelError::from) {
            Ok(None) => kept.push((face, points)),
            // It crosses the surface, or runs into it and ends there.
            Ok(Some(_)) | Err(KernelError::Invalid(_)) => dropped.push((face, points)),
            Err(e) => return Err(e),
        }
    }
    match dropped.first() {
        Some((face, _)) if kept.is_empty() => Err(cuts_the_surface_itself(*face)),
        _ => Ok(StoppingFaces { kept, dropped }),
    }
}

/// The refusal of a face met first whose extended surface cuts the original surface itself.
fn cuts_the_surface_itself(face: usize) -> KernelError {
    KernelError::Invalid(format!(
        "the surface of face {} of the body it extends up to, extended, cuts the surface itself: extend up to a face that passes it by instead",
        solidcraft_values::numbering::shown(face)
    ))
}

/// The refusal of an extension stopped on extended surfaces of the body that still passes through
/// another part of it (main's #41766).
fn runs_through_the_body() -> KernelError {
    KernelError::Invalid("part of the extension runs through the body it would extend up to: extend up to one face instead".into())
}

/// Refuses `cut` where it runs through the body it extends up to (main's #41766): where a point at
/// which the extension met a face left out ([`StoppingFaces::dropped`]) lies inside `cut`, off its
/// boundary edges, so the kept faces stopped it behind that face; or where `target` still parts it.
fn check_dropped_not_crossed(cut: &Body, target: &Body, dropped: &[(usize, Vec<Vec3>)], tol: f64) -> Result<()> {
    for (face, points) in dropped {
        for p in points {
            if cut.face_at(*p, tol).is_some() && !ends_on(cut, std::slice::from_ref(p), tol)? {
                return Err(cuts_the_surface_itself(*face));
            }
        }
    }
    if crate::surface_trim::crosses_body_interior(cut, target)? { Err(runs_through_the_body()) } else { Ok(()) }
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

/// The boundary edges of `b` (used by one face), by index.
fn open_edges(b: &Body) -> Result<Vec<usize>> {
    let brep = b.scx()?;
    let ids = b.ids().ok_or_else(|| failed("edges", "the body has no edges"))?;
    Ok(ids.edges.iter().enumerate().filter(|(_, e)| brep.edge(**e).is_some_and(|e| e.uses().count() == 1)).map(|(i, _)| i).collect())
}

/// Whether every one of `points` lies on a boundary edge of `cut` within `tol` (scx's distance to
/// each edge): where the extension meets the faces it was cut by, it ends there, neither short of
/// them (a face set back behind another's extended surface) nor past them (a curved face's
/// surface, extended, cutting where there is no body).
fn ends_on(cut: &Body, points: &[Vec3], tol: f64) -> Result<bool> {
    let brep = cut.scx()?;
    let edges = open_edges(cut)?.into_iter().map(|i| cut.edge_id(i)).collect::<Result<Vec<_>>>()?;
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    for p in points {
        let mut on = false;
        for &e in &edges {
            let d = scx_bodyq::edge_distance(brep, e, point([p.x, p.y, p.z]), &mut budget, &stop).map_err(|err| failed("stop", err))?.mm();
            if d <= tol {
                on = true;
                break;
            }
        }
        if !on {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `long`, the faces of `body` extended past the whole of `target`, cut by the surfaces of the
/// target's faces `met` (those it meets first whose surfaces pass the surface by:
/// [`stopping_faces`]), each extended as up to one face ([`SplitTool::Face`]), keeping the pieces
/// the surface's own faces lie in (`inside`): so the extension stops where it first meets one of
/// them, all along its edges. Its history is over `[body]`. Refused where part of the extension
/// still runs on past them all, where the cut does not end on the faces where the extension
/// meets them ([`ends_on`]), and where it runs through the target ([`check_dropped_not_crossed`]).
fn past_the_body(
    body: &Body,
    long: &Body,
    inside: &[Vec3],
    target: &Body,
    met: &[(usize, Vec<Vec3>)],
    dropped: &[(usize, Vec<Vec3>)],
) -> Result<Body> {
    let counts = crate::record::counts(&[long]);
    let mut cut = long.unchanged_step();
    for (face, _) in met {
        let tool = SplitTool::Face { body: target, face: *face };
        cut = match crate::surface_trim::trim_keep_if_crossed(&cut, &tool, TrimKeep::Regions(inside)).map_err(KernelError::from) {
            Ok(Some(next)) => crate::record::after(next, &cut, &counts),
            // Already cut short of this face's surface by another's.
            Ok(None) => cut,
            Err(KernelError::Invalid(_)) => return Err(runs_past_the_body()),
            Err(e) => return Err(e),
        };
    }
    if keeps_far_edge(body, long, false, &cut, far_tolerance(body.size(), long.size()))? {
        return Err(runs_past_the_body());
    }
    let points: Vec<Vec3> = met.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    let tol = on_tolerance(&cut, target);
    if !ends_on(&cut, &points, tol)? {
        return Err(stops_off_the_body());
    }
    check_dropped_not_crossed(&cut, target, dropped, tol)?;
    Ok(crate::record::after(cut, long, &crate::record::counts(&[body])))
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
/// the face's surface continued naturally ([`extend_surface`], its neighbours lengthened). Once
/// every point lies on it, the grown target is checked whole: `body` extended (at `at`, as `opts`
/// says) up to it as it is must stop on its faces ([`extend_meeting`] extends none), so a far end
/// that crosses a gap or notch in it between the points is refused. The history is over
/// `[target]`. A solid target, one of several faces, a face that can't be extended there, a far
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
        let mut past: std::collections::BTreeMap<usize, f64> = std::collections::BTreeMap::new();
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
        let picks = past.iter().map(|(e, d)| Ok((edge_middle(cur, *e)?, *d))).collect::<Result<Vec<_>>>()?;
        for (at, d) in picks {
            let opts = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(d), neighbours: true, angle: 0.0 };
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
/// (at `i / (GROW_SAMPLES + 1)` of its interval, as the pin's points along an edge).
fn far_end_points(out: &Body, body: &Body, tol: f64) -> Result<Vec<Vec3>> {
    let brep = out.scx()?;
    let off = |q: Point3| -> Option<Vec3> {
        let p = Vec3::new(q.x, q.y, q.z);
        body.face_at(p, tol).is_none().then_some(p)
    };
    let mut points: Vec<Vec3> = brep.vertices().filter_map(|v| off(v.point())).collect();
    for e in brep.edges() {
        if off(e.start().point()).is_none() || off(e.end().point()).is_none() {
            continue;
        }
        let EdgeShape::Curve { curve, interval } = e.shape() else { continue };
        let (lo, hi) = (interval.min(), interval.max());
        let n = GROW_SAMPLES as f64 + 1.0;
        points.extend((1..=GROW_SAMPLES).map(|i| {
            let q = curve.point(lo + (hi - lo) * i as f64 / n);
            Vec3::new(q.x, q.y, q.z)
        }));
    }
    Ok(points)
}

/// The boundary edge of `b` nearest `p`, and how far (scx's nearest point of each edge), the
/// nearest first: of edges as near (within a billionth), one whose nearest point lies inside it,
/// square across from `p`, before one whose nearest point is an end (within a billionth of the
/// edge's length of it). Moved out that far along its surface, an edge square across from `p`
/// reaches it; one through the corner nearest `p` brings `p` at least onto its side.
pub(crate) fn nearest_boundary_edge(b: &Body, p: Vec3) -> Result<Option<(usize, f64)>> {
    let brep = b.scx()?;
    let mut budget = crate::scx::budget();
    let stop = crate::scx::call_stop();
    let mut best: Option<(usize, f64, bool)> = None;
    for i in open_edges(b)? {
        let id = b.edge_id(i)?;
        let Some(c) = scx_bodyq::closest_to_point(brep, &[], &[id], point([p.x, p.y, p.z]), &mut budget, &stop).map_err(|err| failed("grow", err))?
        else {
            continue;
        };
        let Some(edge) = brep.edge(id) else { continue };
        let (s, e) = (edge.start().point(), edge.end().point());
        let length = (e - s).length().max(1e-300);
        let margin = 1e-9 * length;
        let square = (c.point - s).length() > margin && (c.point - e).length() > margin;
        let d = c.distance.mm();
        let better = match best {
            None => true,
            Some((_, bd, was)) if (d - bd).abs() <= 1e-9 * bd.max(d) => square && !was,
            Some((_, bd, _)) => d < bd,
        };
        if better {
            best = Some((i, d, square));
        }
    }
    Ok(best.map(|(i, d, _)| (i, d)))
}

/// The one direction a natural extension past `picked` (edge and face indices) runs, where it
/// has one: every picked edge a straight edge of a plane face, each leaving its face the same
/// way (square to the edge, in the plane, away from the face). `None` otherwise.
fn one_way(body: &Body, picked: &[(usize, usize)]) -> Result<Option<Vec3>> {
    use solidcraft_geom::prelude::*;
    let brep = body.scx()?;
    let mut way: Option<Vec3> = None;
    for &(e, f) in picked {
        let face = brep.face(body.face_id(f)?).ok_or_else(|| failed("pick", "a picked face is missing"))?;
        let edge = brep.edge(body.edge_id(e)?).ok_or_else(|| failed("pick", "a picked edge is missing"))?;
        let (Surface::Plane(plane), EdgeShape::Curve { curve: Curve::Line(line), .. }) = (face.surface(), edge.shape()) else { return Ok(None) };
        let (n, t) = (plane.frame().z().as_vec(), line.direction());
        let Some(out) = Vec3::new(t.y * n.z - t.z * n.y, t.z * n.x - t.x * n.z, t.x * n.y - t.y * n.x).normalized() else { return Ok(None) };
        let inside = crate::surface_untrim::face_point(body, f)?;
        let out = if out.dot(edge_middle(body, e)? - inside) < 0.0 { out * -1.0 } else { out };
        match way {
            None => way = Some(out),
            Some(w) if w.dot(out) >= 1.0 - 1e-12 => {}
            Some(_) => return Ok(None),
        }
    }
    Ok(way)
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

/// The ruled settings of a law extension at `angle` (0: tangent) reaching `distance`: the ruled
/// surface measures its angle from the face's normal, turned away from the face
/// ([`scx_surface::ruled_strip::ruling_angle`]).
fn law_rulings(angle: f64, distance: f64) -> Result<crate::surface_ruled::Ruled> {
    use crate::surface_ruled::{Ruled, RuledCorners, RuledMode};
    let angle = ruling_angle(angle).map_err(|_| KernelError::Invalid("the law extension's angle must lie between -90° and 90°".into()))?;
    let mode = RuledMode::Angle { angle, reference: None };
    Ok(Ruled { distance, mode, flip: false, corners: RuledCorners::Mitre, face: None })
}

/// The law strip alone on the edges `at` pick (one chain), as its own surface body whose history
/// is over `[body]`; a strip that would fold over itself is refused. Where the rulings turn
/// freely along an edge, the far edge is a fair curve of the ruled surface, refined until it
/// passes within [`far_tolerance`] of the rulings' ends.
fn law_strip(body: &Body, at: &[Vec3], angle: f64, distance: f64) -> Result<Body> {
    let r = law_rulings(angle, distance)?;
    let chain = |e: KernelError| match e {
        KernelError::Invalid(m) if m.contains("chain") || m.contains("branch") || m.contains("loop") => {
            KernelError::Invalid(format!("a law extension takes one chain of edges: {m}"))
        }
        e => e,
    };
    let tol = far_tolerance(body.size(), distance);
    crate::surface_ruled::ruled_surface_close(body, at, &r, tol).map_err(chain)
}

/// `strip` sewn to `body` along the `count` edges it stands on: one surface body whose history is
/// over `[body]`, the body's faces kept, the strip's faces as its own history says. A strip that
/// does not sew along every picked edge is refused.
fn sewn_to(body: &Body, strip: &Body, count: usize) -> Result<Body> {
    let tol = (body.size() * 1e-6).clamp(1e-9, 1e-3);
    let out = crate::stitch_split(&[body, strip], tol)?;
    if out.face_count() != body.face_count() + strip.face_count() || out.edge_count() + count != body.edge_count() + strip.edge_count() {
        return Err(KernelError::Invalid("the extension can't be sewn to the surface along the picked edges".into()));
    }
    // The sewing's history is over `[body, strip]`; the strip's own is over `[body]`.
    let kept = <crate::history::History as crate::history::BodyHistory>::identity(body);
    let history = (|| crate::boolean_record::composed(out.history()?.clone().over(&[&kept, strip.history()?])))();
    Ok(out.with_checked_history(history, &crate::record::counts(&[body])))
}

/// The law extension of the picked edges (`count` of them, picked by `at`) by `distance`.
fn law(body: &Body, at: &[Vec3], count: usize, angle: f64, distance: f64) -> Result<Body> {
    let strip = law_strip(body, at, angle, distance)?;
    sewn_to(body, &strip, count)
}

/// Whether a law strip's failure is its folding ([`scx_surface::ruled_strip::up_to_target`]
/// takes only the failures named so as folds): one that folds over itself or runs into itself, one whose corners
/// cut a strip away, and one so near the fold its far edge has a piece shrunk under the
/// resolution, which scx's region refuses rather than folds.
///
/// Only an extension up to a target asks this. The length there is the search's own, never one the
/// user typed, and a strip is taken only where the target cuts it along the whole of the picked
/// edges ([`keeps_far_edge`], and for a body the stop's own answer), so a shorter one that builds
/// ends where the user asked; one that falls short anywhere is refused. A typed distance goes to
/// [`law`] once and is refused, never shortened.
fn strip_folds(e: &KernelError) -> bool {
    match e.peeled() {
        KernelError::Invalid(m) => ["fold over itself", "run into itself", "cut a strip away entirely"].iter().any(|why| m.contains(why)),
        e if e.failed_or_refused() => {
            let m = e.to_string();
            m.contains("ruled strip") && m.contains("not longer than the resolution")
        }
        _ => false,
    }
}

/// The law extension of the picked `edges` (picked by `at`) up to a plane, a face or
/// sketch curves (swept along the sketch's normal, or their own `along`, as a natural extension
/// is cut by them): the strip built first a little past the least length that can reach the
/// target ([`first_strip`]), at most [`REACH`] body sizes long, cut where the target meets it
/// keeping the piece on the edges, and sewn to the surface. The surface itself is never cut. A strip the target
/// misses, wholly or in part (the piece kept still holds part of the strip's far edge), is
/// lengthened, and refused at the longest. Where the strip folds over itself (or its corners cut
/// one of its strips away), a shorter one is built
/// ([`scx_surface::ruled_strip::up_to_target`] picks the lengths): only a target the strip
/// reaches before it folds is accepted; one past the fold (or so near it the strip can't be
/// built) is refused as a fold.
fn law_up_to(body: &Body, at: &[Vec3], edges: &BTreeSet<usize>, angle: f64, tool: &SplitTool) -> Result<Body> {
    let longest = body.size().max(1e-6) * REACH;
    let first = first_strip(body, edges, toward_tool(tool), longest)?;
    law_up_to_tools(body, at, edges, angle, std::slice::from_ref(tool), (first, longest))
}

/// [`law_up_to`] with the strip built `first` long first, at most `longest`, and cut by each of
/// `tools` in turn, keeping the piece on the edges: it stops where it first meets one of them. A tool that no
/// longer crosses the strip (another cut it shorter) cuts nothing; a strip one of them misses in
/// part, after all the cuts, is refused as [`law_up_to`] refuses it.
fn law_up_to_tools(body: &Body, at: &[Vec3], edges: &BTreeSet<usize>, angle: f64, tools: &[SplitTool], (first, longest): (f64, f64)) -> Result<Body> {
    let on_edges = edges.iter().map(|e| edge_middle(body, *e)).collect::<Result<Vec<_>>>()?;
    let missed = || KernelError::Invalid("the extension never reaches the face it extends up to (all along the edges)".into());
    let mut reached = Vec::new();
    // The strip `length` long cut at the targets, or `None` where they miss it (wholly or in
    // part); `Err` with the fold's message where that strip folds.
    let attempt = |length: f64| -> Result<Option<(Body, Body, f64)>> {
        let long = law_strip(body, at, angle, length)?;
        let counts = crate::record::counts(&[&long]);
        let mut cut = long.unchanged_step();
        for tool in tools {
            cut = match crate::surface_trim::trim_keep_if_crossed(&cut, tool, TrimKeep::Regions(&on_edges)) {
                Ok(Some(next)) => crate::record::after(next, &cut, &counts),
                // One of several tools misses the strip: another cut it shorter.
                Ok(None) if tools.len() > 1 => cut,
                Ok(None) | Err(CutFailed::Where(_)) => return Ok(None),
                Err(CutFailed::Otherwise(e)) => return Err(e),
            };
        }
        let tol = far_tolerance(body.size(), length);
        if keeps_far_edge(body, &long, true, &cut, tol)? {
            if matches!(tools, [SplitTool::Face { .. }]) {
                remember_cut(&cut, &mut reached)?;
            }
            return Ok(None);
        }
        Ok(Some((long, cut, tol)))
    };
    let folded = || {
        KernelError::Invalid(
            "the strip would fold over itself or run into itself before it reaches the face it extends up to: use a smaller angle".into(),
        )
    };
    // Any failure but a fold is told as it is, wherever the search meets it.
    let (long, cut, tol) = match scx_surface::ruled_strip::up_to_target(first, longest, attempt, |e| refused_as(e, strip_folds, Refused::Ends))? {
        Reach::Cut(cut) => cut,
        Reach::Missed => return Err(missed()),
        Reach::Folded => return Err(folded()),
    };
    // The length search takes an error near a fold for the fold, so the cut it settles on is
    // checked here, where losing part of the target keeps its own refusal.
    check_cut_coverage(&long, &cut, tools, &reached, tol)?;
    let cut = crate::record::after(cut, &long, &crate::record::counts(&[body]));
    sewn_to(body, &cut, edges.len())
}

/// The law extension of the picked `edges` (of `record`, picked by `at`) up to a whole body: the
/// strip built first a little past the least length that can reach `target`'s bounds
/// ([`first_strip`]), at most long enough to pass the whole of it ([`reach_of`]), and sewn to the surface,
/// then stopped where it first runs into the body's faces as they are, never extended
/// ([`crate::surface_trim::stop_extension`], as a natural extension up to a body is), keeping the
/// pieces the surface's own faces lie in. The surface itself is never cut (the stop cuts only
/// what the extension added). A strip part of which never meets the body, or that runs on past a
/// side of it, is refused, as the stop refuses it. Where the long strip folds over itself (or its
/// corners cut one of its strips away), a shorter one is built
/// ([`scx_surface::ruled_strip::up_to_target`]): only a body the strip reaches before it folds
/// is accepted.
fn law_up_to_body(body: &Body, at: &[Vec3], edges: &BTreeSet<usize>, angle: f64, target: &Body) -> Result<(Body, Vec<usize>)> {
    let reach = reach_of(body, at, target)?;
    let inside = (0..body.face_count()).map(|f| crate::surface_untrim::face_point(body, f)).collect::<Result<Vec<_>>>()?;
    let first = first_strip(body, edges, toward_body(target), reach)?;
    // The stop's own refusal of a strip that was built (it runs on past a side of the body, or
    // the body cuts the surface), or an internal failure building one, the first internal
    // failure over any other ([`noted`]): the search takes any failure as a fold while it
    // lengthens a strip again, and this says why instead.
    let mut refused = None;
    // The longest strip that was built and that the body missed in part.
    let mut longest_missed: Option<f64> = None;
    // The extension `length` long stopped at the body, or `None` where part of it never meets
    // the body (a shorter strip may still reach it before folding: the stop says which).
    let attempt = |length: f64| -> Result<Option<Body>> {
        let long = law(body, at, edges.len(), angle, length).map_err(|e| noted(&mut refused, e, false))?;
        match crate::surface_trim::stop_extension(&long, body, &inside, target) {
            Ok(Some(cut)) => Ok(Some(crate::record::after(cut, &long, &crate::record::counts(&[body])))),
            Ok(None) => {
                longest_missed = Some(longest_missed.map_or(length, |l| l.max(length)));
                Ok(None)
            }
            Err(e) => Err(noted(&mut refused, e, true)),
        }
    };
    let found = scx_surface::ruled_strip::up_to_target(first, reach, attempt, |e| refused_as(e, strip_folds, Refused::Other))?;
    // Missed, or folded past a strip the body missed in part, the stop refusing none.
    let short = matches!(found, Reach::Missed | Reach::Folded) && refused.is_none();
    match (reached_body(found, refused), longest_missed) {
        (Ok(cut), _) => Ok((cut, Vec::new())),
        (Err(missed), Some(length)) if short => law_past_the_body(body, at, edges, angle, target, length, &inside, missed),
        (Err(e), _) => Err(e),
    }
}

/// A law extension up to a whole body smaller than it ([`law_up_to_body`] found part of the strip
/// that never meets it): the strip `reach` long (one that was built and that the body missed in
/// part, so short of any fold), sewn to the surface, meets the target first on some faces
/// ([`crate::surface_trim::faces_met_first`]); of those whose surfaces pass the surface by
/// ([`stopping_faces`]), the strip is cut by the surfaces, each extended, as up to one face, and
/// sewn to the surface ([`law_up_to_tools`]). With those faces. `missed` (the search's miss or
/// fold) is told where the strip can't be built or meets no face from in front. Refused, as
/// [`past_the_body`] refuses it, where the cut does not end on those faces where the strip meets
/// them.
#[allow(clippy::too_many_arguments)]
fn law_past_the_body(
    body: &Body,
    at: &[Vec3],
    edges: &BTreeSet<usize>,
    angle: f64,
    target: &Body,
    reach: f64,
    inside: &[Vec3],
    missed: KernelError,
) -> Result<(Body, Vec<usize>)> {
    let Ok(long) = law(body, at, edges.len(), angle, reach) else { return Err(missed) };
    let met = crate::surface_trim::faces_met_first(&long, body, inside, target)?;
    let StoppingFaces { kept, dropped } = stopping_faces(body, target, met, missed)?;
    let tools: Vec<SplitTool> = kept.iter().map(|(face, _)| SplitTool::Face { body: target, face: *face }).collect();
    // Already sewn to the surface.
    let out = law_up_to_tools(body, at, edges, angle, &tools, (reach, reach)).map_err(|e| match e {
        KernelError::Invalid(m) if m.contains("never reaches") => runs_past_the_body(),
        e => e,
    })?;
    let points: Vec<Vec3> = kept.iter().flat_map(|(_, p)| p.iter().copied()).collect();
    let tol = on_tolerance(&out, target);
    if !ends_on(&out, &points, tol)? {
        return Err(stops_off_the_body());
    }
    check_dropped_not_crossed(&out, target, &dropped, tol)?;
    Ok((out, kept.into_iter().map(|(f, _)| f).collect()))
}

/// `e`, a failure of a law strip up to a body (`stopped`: the stop's, else building the strip),
/// noted in `refused` ([`kept_refusal`]) unless it is a strip that could not be built short of
/// an internal failure: one so near its fold it can't be built is a fold
/// ([`scx_surface::ruled_strip::up_to_target`]), never told.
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
        (Reach::Missed, None) => Err(never_meets()),
        (Reach::Folded, None) => Err(KernelError::Invalid(
            "the strip would fold over itself or run into itself before it reaches the body it extends up to: use a smaller angle".into(),
        )),
    }
}

/// The ends of edge `e` of `b` and its middle; `None` for a collapsed edge.
fn edge_marks(b: &Body, e: usize) -> Result<Option<([Vec3; 2], Vec3)>> {
    let edge = b.scx()?.edge(b.edge_id(e)?).ok_or_else(|| failed("cut back", format!("no edge {e}")))?;
    if !matches!(edge.shape(), EdgeShape::Curve { .. }) {
        return Ok(None);
    }
    let ends = [edge.start(), edge.end()].map(|v| v.point()).map(|p| Vec3::new(p.x, p.y, p.z));
    Ok(Some((ends, edge_middle(b, e)?)))
}

/// The edge of the uncut body edge `e` of `cut` is a piece of, by the cut's history (over the
/// uncut body); `Some(None)` for one the cut made, `None` where the history names no edge at all.
fn cut_from(cut: &Body, e: usize) -> Option<Option<usize>> {
    let edges = &cut.history()?.edges;
    let source = |origins: &[EdgeOrigin]| {
        origins.iter().find_map(|o| match o {
            EdgeOrigin::Edge { operand: 0, edge } => Some(*edge),
            _ => None,
        })
    };
    edges.iter().any(|e| source(&e.origins).is_some()).then(|| edges.get(e).and_then(|e| source(&e.origins)))
}

/// Points of the edges a target's cut made in `cut`, whose history is over the uncut extension:
/// where a cut that keeps part of the far edge did reach the target ([`check_cut_coverage`]).
fn remember_cut(cut: &Body, points: &mut Vec<[f64; 3]>) -> Result<()> {
    for e in open_edges(cut)? {
        if cut_from(cut, e) != Some(None) {
            continue;
        }
        let (curve, [lo, hi]) = crate::bridge::edge_curve(cut, e)?;
        // A narrow crest can meet the extension's boundary very near either end of a long cut.
        for fraction in [0.001, 0.5, 0.999] {
            let p =
                crate::bridge::curve_point(&curve, lo + (hi - lo) * fraction).ok_or_else(|| failed("cut back", "cannot evaluate the cut edge"))?;
            points.push([p.x, p.y, p.z]);
        }
    }
    Ok(())
}

/// Refuses `cut`, the extension `long` cut at the one face of `tools`, where it leaves out part of
/// the face a shorter extension reached (`points`, [`remember_cut`]; main's #41720): a spike of the
/// face the longer one passes. A longer curvature extension can bend away from a shorter one, so
/// only the distance the cut itself puts between a point and the extension tells.
fn check_cut_coverage(long: &Body, cut: &Body, tools: &[SplitTool], points: &[[f64; 3]], tol: f64) -> Result<()> {
    let [SplitTool::Face { body: target, face }] = tools else { return Ok(()) };
    if points.is_empty() {
        return Ok(());
    }
    let distances = |b: &Body| b.closest_to_points(&(0..b.face_count()).collect::<Vec<_>>(), points);
    let (trimmed, untrimmed) = (distances(cut)?, distances(long)?);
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
            // The extension moved: at an oblique crossing its nearest point may now lie past the
            // cut. The nearest point kept must then lie on the target too, for the cut to have
            // followed the crossing.
            moved.push(kept.to);
        }
    }
    if moved.is_empty() {
        return Ok(());
    }
    let made: Vec<usize> = open_edges(cut)?.into_iter().filter(|e| cut_from(cut, *e) == Some(None)).collect();
    let border: Vec<usize> = (0..target.edge_count()).filter(|e| target.topology().edge_faces(*e).contains(face)).collect();
    let near = |b: &Body, edges: &[usize], p: [f64; 3]| -> Result<bool> {
        Ok(!edges.is_empty() && b.closest_to_point(&[], edges, p)?.is_some_and(|c| c.distance <= tol))
    };
    for (to, hit) in moved.iter().zip(target.closest_to_points(&[*face], &moved)?) {
        let hit = hit.ok_or_else(unknown)?;
        // Past the target's own edge the cut follows its surface, continued.
        if hit.distance > tol && !(near(target, &border, hit.to)? && near(cut, &made, *to)?) {
            return Err(missed());
        }
    }
    Ok(())
}

/// Whether edge `edge` of `long` (`body` extended) is a side of face `was` of `body`, made longer:
/// extending opposite edges moves both ends of the side between them, and it still holds the
/// middle of the edge it was.
fn continues_side(body: &Body, was: usize, long: &Body, edge: usize, on: f64) -> Result<bool> {
    for original in body.rim_edges(&[was])? {
        let p = edge_middle(body, original)?;
        if long.closest_to_point(&[], &[edge], [p.x, p.y, p.z])?.is_some_and(|c| c.distance <= on) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `cut`, the law strip (`strip`) or the extension `long` of `body` cut at a target (its history over
/// `[long]`), still holds part of the far edge: the target missed it there. A wave can cut away both
/// ends and the middle of a far edge and leave short pieces between them, so every boundary edge
/// of `cut` is asked, not points of the far edge (main's #41720).
///
/// A far edge is a boundary edge of `long` with neither end on the face it was extended from (a law
/// strip's, on none of `body`'s: another face near its end says nothing), but for a side
/// between two extended edges ([`continues_side`]).
fn keeps_far_edge(body: &Body, long: &Body, strip: bool, cut: &Body, tol: f64) -> Result<bool> {
    let face_was = |f: usize| {
        if strip {
            return None;
        }
        long.history()?.faces.get(f)?.origins.iter().find_map(|o| match o {
            FaceOrigin::Face { operand: 0, face } => Some(*face),
            _ => None,
        })
    };
    let mut far: BTreeSet<usize> = BTreeSet::new();
    for e in open_edges(long)? {
        let Some((ends, _)) = edge_marks(long, e)? else { continue };
        let was = long.topology().edge_faces(e).first().and_then(|f| face_was(*f));
        let on_sheet = |p: Vec3| -> Result<bool> { Ok(body.faces_within(p, tol)?.iter().any(|(f, _)| was.is_none_or(|face| face == *f))) };
        if on_sheet(ends[0])? || on_sheet(ends[1])? {
            continue;
        }
        if let Some(face) = was
            && continues_side(body, face, long, e, tol)?
        {
            continue;
        }
        far.insert(e);
    }
    if far.is_empty() {
        return Ok(false);
    }
    let edges: Vec<usize> = far.iter().copied().collect();
    let on = on_tolerance(long, cut).min(tol);
    for e in open_edges(cut)? {
        match cut_from(cut, e) {
            Some(Some(source)) if far.contains(&source) => return Ok(true),
            // Made by the cut: one just inside the far edge is the target's, not a piece of it.
            Some(None) => continue,
            // A piece may be laid to another edge, or to none: asked by where it lies.
            _ => {}
        }
        let Some((ends, middle)) = edge_marks(cut, e)? else { continue };
        let mut all = true;
        for p in [ends[0], ends[1], middle] {
            all = all && long.closest_to_point(&[], &edges, [p.x, p.y, p.z])?.is_some_and(|c| c.distance <= on);
        }
        if all {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn failed(what: &str, e: impl std::fmt::Display) -> KernelError {
    KernelError::Failed(format!("extend: {what}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Change;
    use crate::{measure, patch_region};
    use scx_surface::ruled_strip::FIRST_REACH;
    use solidcraft_geom::prelude::*;
    use solidcraft_math::det::DetMath;
    use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2};
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    /// A pick where a tube's seam meets a rim is the rim's (#37010); one along the middle of the
    /// seam stays on the seam, whose extension is refused.
    #[test]
    fn a_pick_where_a_seam_meets_a_rim_is_the_rims() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        for z in [0.0, 10.0] {
            let moved = off_seams(&tube, &[Vec3::new(5.0, 0.0, z)]).unwrap();
            let picked = picked_edges(&tube, &moved).unwrap();
            let middle = crate::edge_middle(&tube, picked[0].0).unwrap().unwrap();
            assert!((middle.z - z).abs() < 1e-9, "{middle:?} is on the rim at {z}");
        }
        let mid = Vec3::new(5.0, 0.0, 5.0);
        assert_eq!(off_seams(&tube, &[mid]).unwrap(), vec![mid]);
        assert!(picked_edges(&tube, &[mid]).is_err());
    }

    /// Both rims of a tube of radius 5 and height 10 extended by 2 at once, picked away from its seam:
    /// each rim is a closed edge, still there once the other is extended. 14 high, 2π·5 round.
    #[test]
    fn both_rims_of_a_tube_extend_at_once() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        for at in [[10.0, 0.0], [0.0, 10.0]] {
            let at = at.map(|z| Vec3::new(-5.0, 0.0, z));
            for mode in [ExtendMode::Natural, ExtendMode::Tangent, ExtendMode::Curvature] {
                let out =
                    extend_surface(&tube, &at, &ExtendOptions { mode, limit: ExtendLimit::Distance(2.0), neighbours: true, angle: 0.0 }).unwrap();
                assert!(rel(area(&out), 140.0 * PI) < 1e-7, "{mode:?}: {}", area(&out));
            }
        }
    }

    fn area(b: &Body) -> f64 {
        measure(b).unwrap().area
    }
    fn with(mode: ExtendMode, limit: ExtendLimit, neighbours: bool) -> ExtendOptions {
        ExtendOptions { mode, limit, neighbours, angle: 0.0 }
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

    /// The parabolic B-spline sheet z = x²/20 (0 ≤ x, y ≤ 10) extended 5 past its edge x = 10,
    /// naturally: the parabola itself continues, 5 mm of arc further (to x* where its arc
    /// length grows by 5): area 10 · (s(10) + 5), reaching z = x*²/20.
    #[test]
    fn a_bspline_extended_naturally() {
        let p = parabola();
        let base = 10.0 * parabola_arc(10.0);
        assert!(rel(area(&p), base) < 1e-4, "{} vs {base}", area(&p)); // (measured on meshes)
        let edge = [Vec3::new(10.0, 5.0, 5.0)];
        let case = "extend_sheet_parabola";
        crate::test_repro::dump(case, &[("parabola_sheet", &p)]);
        let nat = extend_surface(&p, &edge, &natural(5.0));
        crate::test_repro::note(case, &format!("extend_sheet Natural 5 at edge picked {edge:?}: {:?}", nat.as_ref().map(|b| b.face_count())));
        let nat = nat.unwrap();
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

    /// Curved sheets whose extensions run away from their faces build as one face with
    /// nothing said (main's #35353): the parabola z = x²/20 past x = 10, which opens upward, and an S-shaped cubic
    /// past either end, which bends away from the rest of the S.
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

    fn flat(z: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> Body {
        let r = Region2 { outer: Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]), holes: vec![] };
        patch_region(&Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y }, &r).unwrap()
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
        let long = law_strip(&sheet, &at, 0.0, 4.0).unwrap();
        let wall = wave(Plane::XY, &[(0.0, 21.0), (12.5, 21.0), (13.0, 27.0), (13.5, 21.0), (40.0, 21.0)]);
        let tool = SplitTool::Face { body: &wall, face: 0 };
        let cut = crate::surface_trim::trim_keep_if_crossed(&long, &tool, TrimKeep::Regions(&at)).map_err(KernelError::from).unwrap().unwrap();
        let mut history = cut.history().unwrap().clone();
        for edge in &mut history.edges {
            edge.origins.clear();
        }
        let cut = cut.with_history(history, &[&long]).unwrap();
        assert!(keeps_far_edge(&sheet, &long, true, &cut, far_tolerance(sheet.size(), 4.0)).unwrap());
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
        let at = edge_middle(&sheet, 2).unwrap();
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
    /// the edge it is refused, and so are a tangent extension and a body through the sheet.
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
        // A wall across half the edge (#31077): the faces the extension meets first stop it, so
        // the 10 x 10 sheet grows to x = 15 all along its edge, 15 x 10 = 150.
        let half = wall(&[[15.0, -1.0], [15.0, 5.0]]);
        let out = to(&half, ExtendMode::Natural).unwrap();
        assert!(rel(area(&out), 150.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 15.0).abs() < 1e-9);
        // A wall beside the edge, which the extension never meets, is refused.
        let aside = wall(&[[15.0, 20.0], [15.0, 30.0]]);
        let e = to(&aside, ExtendMode::Natural).unwrap_err();
        assert!(e.to_string().contains("never meets"), "{e}");
        let through = wall(&[[5.0, -1.0], [5.0, 11.0]]);
        assert!(to(&through, ExtendMode::Natural).is_err());
        assert!(to(&stair, ExtendMode::Tangent).is_err());
    }

    fn law(angle_deg: f64, limit: ExtendLimit) -> ExtendOptions {
        ExtendOptions { mode: ExtendMode::Law, limit, neighbours: true, angle: angle_deg.to_radians() }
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
    /// box: the other modes refuse it. The law extension at 0°, 3 long, is the ruled surface
    /// C(φ) + v D(φ), 0 ≤ v ≤ 3, D the unit direction tangent to the cylinder, square to the edge
    /// and away from the face; its area ∫∫ |C' × D + v D' × D| dv dφ is integrated here from those
    /// formulas (the far edge is the kernel's fair curve through the rulings' ends, so 1e-3).
    #[test]
    #[ignore = "scx PF4939: law extension of a trimmed curved edge (was: scx gap: Offsets — scx_offset::offset_sheets has no closed-form image of an ellipse edge (a cylinder face trimmed by a slanted plane, off...)"]
    fn a_law_extension_of_a_trimmed_curved_edge() {
        let c = cylinder_strip(FRAC_PI_2);
        let cut = SplitTool::Plane(Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), Vec3::new(0.0, 0.5, 1.0)).unwrap());
        let trimmed = crate::trim(&c, &cut, Vec3::new(7.0, 7.0, 1.0)).unwrap();
        let off = crate::offset_surface(&trimmed, &[0], 2.0, 1e-3).unwrap();
        let base = 90.0 * PI - 60.0;
        assert!(rel(area(&off), base) < 1e-3, "{} vs {base}", area(&off)); // (measured on meshes)
        let on_edge = |phi: f64| Vec3::new(12.0 * phi.det_cos(), 12.0 * phi.det_sin(), 15.0 - 5.0 * phi.det_sin());
        let at = [on_edge(FRAC_PI_4)];
        // Natural and curvature grow the trim along the bending surface; tangent runs off flat,
        // as the 0° strip below (main #31971).
        for mode in [ExtendMode::Natural, ExtendMode::Curvature] {
            let e = extend_surface(&off, &at, &with(mode, ExtendLimit::Distance(3.0), true)).unwrap_err();
            assert!(e.to_string().contains("trimmed"), "{mode:?}: {e}");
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
    /// A box over only half the edge (y −5 to 5) leaves part of the strip that never meets it:
    /// refused, as a natural extension is. A natural extension whose sides run square to the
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

    /// A target the strip never meets is a miss; a tool that can't be used is told for what is
    /// wrong with it, not as a miss.
    #[test]
    fn a_law_extension_tells_a_tool_it_cannot_use_from_a_miss() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        let behind = SplitTool::Plane(Plane::from_normal(Vec3::new(-5.0, 0.0, 0.0), Vec3::X).unwrap());
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&behind))).unwrap_err();
        assert!(matches!(&e, KernelError::Invalid(m) if m.contains("never reaches")), "{e}");
        let line = vec![Seg2::Line { a: Vec2::new(17.0, -5.0), b: Vec2::new(17.0, 15.0) }];
        let curves = SplitTool::Curves { plane: Plane::XY, curves: vec![line, vec![]], along: None, one_curve: Vec::new() };
        let e = extend_surface(&s, &at, &law(0.0, ExtendLimit::UpTo(&curves))).unwrap_err();
        assert!(matches!(&e, KernelError::Invalid(m) if m.contains("empty split curve")), "{e}");
    }

    /// Up to a target the long strip would fold before or reach only far out: the cylinder strip's
    /// top arc leaning 60° in folds 10 / sin 60° = 11.547 out (its rulings meet on the axis); up
    /// to the plane z = 22 its rulings are 2 / cos 60° = 4 long, a quarter of the cone frustum from
    /// radius 10 to 10 − 4 sin 60° = 10 − 2√3 with slant 4, π/4 · (20 − 2√3) · 4 more: π (120 − 2√3).
    /// Up to z = 26 (rulings 12 long, past the fold) it is refused as a fold. The square at 0° up to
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
        // it, the same.
        let slab = |x1: f64, z: f64| crate::box_solid(Vec3::new(-1.0, -1.0, z), Vec3::new(x1, 12.0, z + 0.2)).unwrap();
        let out = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(12.0, 22.0)))).unwrap();
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 22.0).abs() < 1e-6, "{:?}", measure(&out).unwrap().bbox);
        let s = square();
        let x500 = plane(Vec3::new(500.0, 0.0, 0.0), Vec3::X);
        let out = extend_surface(&s, &[Vec3::new(10.0, 5.0, 0.0)], &law(0.0, ExtendLimit::UpTo(&x500))).unwrap();
        assert!(rel(area(&out), 5000.0) < 1e-9, "{}", area(&out));
        assert!((measure(&out).unwrap().bbox.max.x - 500.0).abs() < 1e-9);
    }

    /// A wall 25 high along the cubic Bezier (-2, 0), (-12, 20), (12, 20), (2, 0), a bulb whose
    /// mouth is 4 wide, extended leaning 60 degrees inward up to a line at z = 26: rulings 2 long
    /// (cos 60 = 1/2). A strip s long comes in by s · sin 60 and runs into itself at the mouth past
    /// s · sin 60 = √5 (2.58 long), before it folds (past the least radius 3.675: 4.24 long), so the
    /// search meets strips that cross before the one that fits. The strip covers
    /// 2 · length - 2 · sin 60 · turn, the edge turning by π + 2 atan(1/2).
    #[test]
    fn a_law_extension_up_to_a_target_short_of_running_into_itself() {
        let v = Vec2::new;
        let mut p = [v(2.0, 0.0); 10];
        p[..3].copy_from_slice(&[v(-2.0, 0.0), v(-12.0, 20.0), v(12.0, 20.0)]);
        let wall = crate::extrude_sheet(&Plane::XY, &[vec![Seg2::Bezier { n: 3, p }]], 0.0, 25.0).unwrap();
        let top = [Vec3::new(0.0, 15.0, 25.0)];
        let length = area(&wall) / 25.0;
        let covers = |b: &Body| area(b) - 25.0 * length;
        let short = |deg: f64| covers(&extend_surface(&wall, &top, &law(deg, ExtendLimit::Distance(1.0))).unwrap());
        let into = if short(60.0) < length { 60.0 } else { -60.0 };
        let e = extend_surface(&wall, &top, &law(into, ExtendLimit::Distance(3.0))).unwrap_err();
        assert!(e.to_string().contains("run into itself") && strip_folds(&e), "{e}");
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let line = vec![Seg2::Line { a: v(-50.0, 26.0), b: v(50.0, 26.0) }];
        let up = SplitTool::Curves { plane: xz, curves: vec![line], along: None, one_curve: Vec::new() };
        let out = extend_surface(&wall, &top, &law(into, ExtendLimit::UpTo(&up))).unwrap();
        let want = 2.0 * length - 2.0 * 60f64.to_radians().det_sin() * (PI + 2.0 * 0.5f64.det_atan());
        assert!((covers(&out) - want).abs() < 1e-2, "{} for {want}", covers(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 26.0).abs() < 1e-6, "{:?}", measure(&out).unwrap().bbox);
        // Up to a slab over the whole wall, z 26 to 27: its underside stops the strip there too.
        let slab = |z: f64| crate::box_solid(Vec3::new(-20.0, -10.0, z), Vec3::new(20.0, 30.0, 27.0)).unwrap();
        let out = extend_surface(&wall, &top, &law(into, ExtendLimit::UpToBody(&slab(26.0)))).unwrap();
        assert!((covers(&out) - want).abs() < 1e-2, "{} for {want}", covers(&out)); // (measured on meshes)
        // A strip that clears itself rises to 25 + 2.58 / 2 = 26.29 at most. The line z = 26.2 + x / 15
        // lies lower on the left (25.8 at x = -6) and higher on the right (26.6 at x = 6), so a shorter
        // strip meets it at one end only: refused, never left short there. So is a slab at z = 26.4.
        let slant = vec![Seg2::Line { a: v(-30.0, 24.2), b: v(30.0, 28.2) }];
        let slant = SplitTool::Curves { plane: xz, curves: vec![slant], along: None, one_curve: Vec::new() };
        for limit in [ExtendLimit::UpTo(&slant), ExtendLimit::UpToBody(&slab(26.4))] {
            let e = extend_surface(&wall, &top, &law(into, limit)).expect_err("short of the target").to_string();
            assert!(e.contains("run into itself before it reaches"), "{e}");
        }
    }

    /// The pin's part of [`a_law_extension_up_to_a_target_short_of_a_fold_or_far_out`] over a
    /// slab across part of the arc (#31077): over x −1…3 only, the long strip folds and each
    /// shorter one misses the slab in part: the underside's plane, extended, stops the rest at a
    /// strip that was built short of the fold, π (120 − 2√3) again. A slab z 26…26.2 over
    /// x −1…3 lies past the fold: refused as one.
    #[test]
    fn a_law_extension_up_to_a_slab_over_part_of_the_arc() {
        let c = cylinder_strip(FRAC_PI_2);
        let top = [Vec3::new(10.0 * FRAC_PI_4.det_cos(), 10.0 * FRAC_PI_4.det_sin(), 20.0)];
        let want = PI * (120.0 - 2.0 * 3f64.sqrt());
        let slab = |x1: f64, z: f64| crate::box_solid(Vec3::new(-1.0, -1.0, z), Vec3::new(x1, 12.0, z + 0.2)).unwrap();
        let out = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(3.0, 22.0)))).unwrap();
        assert!(rel(area(&out), want) < 1e-3, "{} vs {want}", area(&out)); // (measured on meshes)
        assert!((measure(&out).unwrap().bbox.max.z - 22.0).abs() < 1e-6, "{:?}", measure(&out).unwrap().bbox);
        let e = extend_surface(&c, &top, &law(-60.0, ExtendLimit::UpToBody(&slab(3.0, 26.0)))).unwrap_err();
        assert!(e.to_string().contains("fold"), "{e}");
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

    /// Refused: an angle at or past ±90° or not finite; a strip folding over itself (the cylinder
    /// strip's top arc leaning 60° in, 15 long: 13 mm in at a radius of 10); a target the strip
    /// never reaches (behind the edge, or parallel to the strip); up to a whole body or back to the
    /// bounds; edges between two faces and hole edges, as the other modes.
    #[test]
    fn law_extensions_refused() {
        let s = square();
        let at = [Vec3::new(10.0, 5.0, 0.0)];
        for deg in [120.0, -91.0, f64::NAN, f64::INFINITY] {
            assert!(extend_surface(&s, &at, &law(deg, ExtendLimit::Distance(5.0))).is_err(), "{deg}");
        }
        // A right angle either way is the perpendicular strip (main #31971, scx repin-c19-3).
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
        assert!(extend_surface(&solid, &[Vec3::new(10.0, 5.0, 10.0)], &law(0.0, ExtendLimit::Distance(1.0))).is_err());
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 3.0).reversed()],
        };
        let holed = patch_region(&Plane::XY, &r).unwrap();
        let e = extend_surface(&holed, &[Vec3::new(13.0, 10.0, 0.0)], &law(0.0, ExtendLimit::Distance(1.0))).unwrap_err();
        assert!(e.to_string().contains("hole"), "{e}");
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
            let fits = crate::blend::named_fit(&e).unwrap_or_else(|| panic!("{e}"));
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
        let fits = crate::blend::named_fit(&e).unwrap_or_else(|| panic!("{e}"));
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
        let fits = crate::blend::named_fit(&e).unwrap_or_else(|| panic!("{e}"));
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

    /// The cylinder strip run off a short way (#35351): nothing crosses the face at any distance
    /// (the run-off is tangent to the circle), so each builds as one face, of area
    /// 5π · 20 + d · 20, with nothing said.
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

    /// The strip run off 5 mm, then split by the plane x = 0, which runs along the old edge, and
    /// thickened 1 mm: what the unsplit sheet thickens to, the quarter annulus from radius 10 to
    /// 11 and the 5 × 1 slab off the run-off, 20 tall: 20 · (π/4 · (11² − 10²) + 5).
    #[test]
    fn a_short_run_off_split_along_the_old_edge_still_thickens() {
        let c = cylinder_strip(FRAC_PI_2);
        let (out, _) = extend_surface_noted(&c, &[Vec3::new(0.0, 10.0, 10.0)], &with(ExtendMode::Tangent, ExtendLimit::Distance(5.0), true)).unwrap();
        let along = SplitTool::Plane(Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap());
        let split = crate::split_faces(&out, &[0], &along).unwrap();
        assert_eq!(split.face_count(), 2);
        let thick = crate::thicken(&split, 1.0, false).unwrap();
        let want = 20.0 * (FRAC_PI_4 * (121.0 - 100.0) + 5.0);
        let got = measure(&thick).unwrap().volume;
        assert!((got - want).abs() < want * 1e-6, "{got} vs {want}");
    }

    /// A pick along the middle of a tube's seam stays there, though an outline edge ends at it: the
    /// edge of another sheet of the same body, a square whose corner is on the seam. A pick at the
    /// seam's end, where the tube's rim ends too, goes to the rim (#37010).
    #[test]
    fn a_pick_along_a_seam_stays_where_an_outline_edge_ends_on_it() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: 2.0 * PI }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let mid = Vec3::new(5.0, 0.0, 5.0);
        assert_eq!(off_seams(&tube, &[mid]).unwrap(), vec![mid]);
        let square = Loop2::polygon(&[Vec2::new(5.0, 0.0), Vec2::new(8.0, 0.0), Vec2::new(8.0, 3.0), Vec2::new(5.0, 3.0)]);
        let plane = Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY };
        let fin = patch_region(&plane, &Region2 { outer: square, holes: vec![] }).unwrap();
        let (both, _) = scx_brep::compound(&[tube.scx().unwrap(), fin.scx().unwrap()], &scx_brep::Document::default()).unwrap();
        let both = Body::of_brep(both);
        assert_eq!(both.face_count(), 2, "the tube and the square, not sewn");
        assert_eq!(off_seams(&both, &[mid]).unwrap(), vec![mid]);
        let end = Vec3::new(5.0, 0.0, 10.0);
        let picked = picked_edges(&both, &off_seams(&both, &[end]).unwrap()).unwrap();
        let middle = crate::edge_middle(&both, picked[0].0).unwrap().unwrap();
        assert!((middle.x.det_hypot(middle.y) - 5.0).abs() < 1e-9 && (middle.z - 10.0).abs() < 1e-9 && middle.dist(end) > 1.0, "{middle:?}");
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
        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
        let s = patch_region(&Plane::XY, &Region2 { outer: square, holes: vec![] }).unwrap();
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

    /// A flat disc about the origin whose rim is in arcs of `sweeps`, with `holes`.
    fn split_disc(radius: f64, sweeps: &[f64], holes: Vec<Loop2>) -> Body {
        let mut start = 0.0;
        let mut segs = Vec::new();
        for &sweep in sweeps {
            segs.push(Seg2::Arc { center: Vec2::ZERO, radius, start, sweep });
            start += sweep;
        }
        patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes }).unwrap()
    }

    /// Every arc of a disc's rim of radius `r` extended by `d`, picked in either order: the disc of
    /// radius `r + d`, however the rim was split, each arc of it from the one it was.
    fn check_circular_rim(r: f64, d: f64, sweeps: &[f64]) {
        let disc = split_disc(r, sweeps, vec![]);
        assert_eq!(edges(&disc), sweeps.len());
        let middle = |e: usize| crate::edge_middle(&disc, e).unwrap().unwrap();
        let mut picks: Vec<Vec3> = (0..edges(&disc)).map(middle).collect();
        let radius = r + d;
        for neighbours in [true, false] {
            for _ in 0..2 {
                picks.reverse();
                let what = format!("{sweeps:?}, {picks:?}, neighbours {neighbours}");
                let out = extend_surface(&disc, &picks, &ExtendOptions { neighbours, ..natural(d) }).unwrap_or_else(|e| panic!("{what}: {e}"));
                let m = measure(&out).unwrap();
                assert!(rel(m.area, PI * radius * radius) < 1e-6, "{what}: {}", m.area);
                assert_eq!((m.faces, m.edges), (1, sweeps.len()), "{what}");
                assert!((m.bbox.min.x + radius).abs() < 1e-6 && (m.bbox.max.x - radius).abs() < 1e-6, "{what}: {:?}", m.bbox);
                let history = out.history().unwrap();
                assert_eq!(history.faces[0].change, Change::Modified, "{what}");
                assert_eq!(history.faces[0].origins, [crate::history::FaceOrigin::Face { operand: 0, face: 0 }], "{what}");
                for old in 0..edges(&disc) {
                    let moved = middle(old) * (radius / r);
                    let new = (0..edges(&out)).find(|e| crate::edge_middle(&out, *e).unwrap().unwrap().dist(moved) < 1e-6);
                    let new = new.unwrap_or_else(|| panic!("{what}: no edge through {moved:?}"));
                    assert_eq!(history.edges[new].origins, [crate::history::EdgeOrigin::Edge { operand: 0, edge: old }], "{what}");
                    let arc = crate::edge_circle(&out, new).unwrap();
                    assert!(arc.center.dist(Vec3::ZERO) < 1e-6 && (arc.radius - radius).abs() < 1e-6, "{what}");
                    assert!((arc.angle - crate::edge_circle(&disc, old).unwrap().angle).abs() < 1e-6, "{what}");
                }
            }
        }
    }

    /// #40427: a whole circular rim stored as several arcs extends concentrically: two halves, two
    /// arcs that are not alike, thirds, and one with an arc of 0.005 mm.
    #[test]
    fn a_circular_rim_in_arcs_extends_to_a_larger_disc() {
        let short = 0.0005;
        for (r, d, sweeps) in [
            (10.0, 5.0, vec![PI, PI]),
            (8.0, 3.0, vec![PI, PI]),
            (8.0, 3.0, vec![FRAC_PI_2, 3.0 * FRAC_PI_2]),
            (8.0, 3.0, vec![2.0 * PI / 3.0; 3]),
            (10.0, 5.0, vec![short, PI - short, PI]),
        ] {
            check_circular_rim(r, d, &sweeps);
        }
    }

    #[test]
    fn circular_rim_keeps_the_hole() {
        let hole = Loop2::circle(Vec2::new(2.0, 0.0), 1.0);
        let sheet = split_disc(10.0, &[PI, PI], vec![hole]);
        let picks = [Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, -10.0, 0.0)];
        let full = extend_surface(&sheet, &picks, &natural(5.0)).unwrap();
        assert!(rel(area(&full), PI * (15.0 * 15.0 - 1.0)) < 1e-6, "{}", area(&full));
        assert_eq!(edges(&full), edges(&sheet));
    }

    #[test]
    fn circular_rim_one_closed_edge_or_one_of_two_halves() {
        let top = [Vec3::new(0.0, 10.0, 0.0)];
        let whole = split_disc(10.0, &[2.0 * PI], vec![]);
        let full = extend_surface(&whole, &top, &natural(5.0)).unwrap();
        assert!(rel(area(&full), PI * 15.0 * 15.0) < 1e-6, "{}", area(&full));
        let sheet = split_disc(10.0, &[PI, PI], vec![]);
        let partial = extend_surface(&sheet, &top, &natural(5.0)).unwrap();
        // Only the upper half grows. The two sides follow the lower half's end tangents.
        let bb = measure(&partial).unwrap().bbox;
        assert!((bb.min.y + 10.0).abs() < 1e-6 && (bb.max.y - 15.0).abs() < 1e-6, "{bb:?}");
        assert_eq!(edges(&partial), edges(&sheet) + 2);
    }
}
