//! The swept volume of a solid under a rigid motion: everything the solid passes through as it
//! slides along a straight line, turns about a fixed axis or is screwed along one (the kernel's
//! `solidcore::sweep::swept_volume`, which holds the geometry and its derivation), and of a ball
//! carried along any curve ([`swept_volume_along_curve`], its canal).
//!
//! The workflow, as kernel calls:
//! 1. each face is cut where the motion's characteristic crosses it (the kernel's tools, by
//!    [`split_faces`]), so every face then moves out of the solid, into it, or along itself;
//! 2. each face is sorted by the kernel's [`Side`] at an interior point and its outward normal;
//! 3. the envelope shell is put together: the faces that are not front faces as they are, the
//!    front faces from a copy of the cut body moved to the motion's end (the body's own
//!    transform), and on each edge between a front face and one that is not, the kernel's wall
//!    of that edge, bounded by the edge, its moved copy and the kernel's paths of its two
//!    vertices. Where the kernel does not certify that shell embedded, the solid is united
//!    instead with each front face's prism, put together the same way.
//!
//! Ops sequences the kernel's calls and puts the record together; it computes nothing.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};

use solidcore::sweep::swept_volume::{self as kernel, Characteristic, Reach, Refusal, Side};
use solidcore_record::brep::sweep::{SweepDefinition, SweepMap, SweepMotion};
use solidcore_record::brep::Budget;
use solidcore_record::brep::{
    Brep as Record, Curve2, Edge, Face, Frame, Loop, OrientedEdge, OrientedFace, Region, Shell,
    Surface, Vertex,
};

use crate::body::Body;
use crate::edge_convexity::{convex_at_middle, face_sides};
use crate::face_surface::{Exact, FaceSurface};
use crate::split::{split_faces, Tool};
use crate::{Error, Result};

pub use solidcore::sweep::swept_volume::moves::Moves;
pub use solidcore::sweep::swept_volume::Motion;

/// The most tools the cut takes in turn before it is refused.
const MAX_CUTS: usize = 256;

/// Why a face's prism is refused.
const ACROSS_ITSELF: &str =
    "swept volume: a face this motion may carry across itself is not swept yet";

/// Why a swept volume put together from its parts is refused.
const NOT_JOINED: &str = "swept volume: what the tool's faces pass through could not be joined into one solid; try a longer move or a larger angle, or turn the tool a little";

/// No reach: for asking only what kind of characteristic a surface has.
const NO_REACH: Reach<'static> = Reach {
    points: &[],
    bulge: 0.0,
};

fn refused(r: Refusal) -> Error {
    if r == Refusal::Cancelled {
        return stopped();
    }
    Error::Unsupported(r.reason())
}

/// What stopped this thread's work: its fuel, or a cancel.
fn stopped() -> Error {
    match crate::cancel::current() {
        Some(token) if !token.is_explicitly_cancelled() => {
            token
                .out_of_fuel()
                .map_or(Error::Cancelled, |(spent, limit)| Error::OutOfFuel {
                    op: "swept_volume",
                    spent,
                    limit,
                })
        }
        _ => Error::Cancelled,
    }
}

/// Why a body with an open side, or of several solids, is refused.
const NOT_ONE_SOLID: &str =
    "swept volume: the body is not one closed solid (as where a face of it is missing)";

/// Why the kernel's extrusion of a swept region is refused, where it gives no reason itself.
const NOT_EXTRUDED: &str = "swept volume: the kernel does not extrude the region the section sweeps (as where a hole or a gap in it is close to the tolerance)";

#[allow(clippy::needless_pass_by_value)] // a `map_err` callback
fn invalid(e: solidcore_record::brep::Invalid) -> Error {
    Error::Record(e.to_string())
}

/// Whether a turn or a screw whose parts do not join goes [`another_way`] round.
#[derive(Clone, Copy)]
enum Turned<'a> {
    /// It is refused, and that one was is noted here.
    Refused(&'a AtomicBool),
    /// It does, where it is refused.
    Taken,
    /// It does at once: that it is refused is known.
    Only,
}

/// What [`swept_volume`] refuses because a turn or a screw did not go [`another_way`] round.
#[derive(Default)]
struct Skipped {
    /// The motion taken whole.
    whole: AtomicBool,
    /// A part of it ([`in_parts`]).
    part: AtomicBool,
}

/// The swept volume of `body` under `motion`: the solid of every point the body passes
/// through. `body` is unchanged.
///
/// The result is exact: the envelope shell (the body's faces that do not leave it, the faces that
/// do moved to the motion's end, and the walls the edges between them sweep) where the kernel
/// certifies it embedded, otherwise the body united with each front face's prism, or, where that
/// does not join, another way round to the same solid ([`another_way`]). A turn or a screw of more
/// than half a turn that does not build so is the union of what its half turns sweep, and a turn
/// of a whole revolution or more always is.
///
/// Refused with a crossing the kernel added, it is done once more without
/// ([`crate::session::settling_crossings`]). A turn or a screw goes another way round only after
/// that: the solid is the same, but its faces are divided differently, and a design that builds
/// without keeps the faces it was saved with.
///
/// # Errors
/// - [`Error::Unsupported`] with the reason: a motion that moves nothing, a screw past the
///   kernel's bounds, a face whose characteristic has no closed form and cannot be traced within
///   the tolerance ([`kernel::traced::traced`]), a vertex on a turn's axis, a face whose prism the
///   motion may carry across itself, parts that do not join;
/// - [`Error::Record`] for geometry the record refuses;
/// - those of [`split_faces`], [`Body::to_record`], [`Body::from_record_bare`], the body's
///   transform and [`crate::boolean::union_all`].
pub fn swept_volume(body: &Body, motion: &Motion) -> Result<Body> {
    let skipped = Skipped::default();
    let settled = |after| crate::session::settling_crossings(|| swept_whole(body, motion, after));
    let why = match settled(Err(&skipped)) {
        Err(why) if !stops(&why) => why,
        swept => return swept,
    };
    let [whole, part] = [&skipped.whole, &skipped.part].map(|s| s.load(Ordering::Relaxed));
    if !whole && !part {
        return Err(why);
    }
    let failed = crate::session::failed_so_far();
    match settled(Ok(whole)) {
        Err(e) if !stops(&e) => {
            crate::session::failure_back(failed);
            Err(why)
        }
        swept => swept,
    }
}

/// [`swept_volume`] by one reading of the crossings. `after` is `Err` for the first time, when no
/// turn or screw goes [`another_way`] round and the refusals that leaves are noted, and `Ok` for the
/// time after that was refused, when they do: then the motion taken whole is not tried from the
/// body's faces once more, and goes another way round where the `Ok` says that it was skipped.
fn swept_whole(
    body: &Body,
    motion: &Motion,
    after: std::result::Result<bool, &Skipped>,
) -> Result<Body> {
    let (checked, whole) = match (motion.checked(), motion.whole_turn()) {
        (Ok(m), _) => (m, None),
        // a whole turn is taken as two half turns
        (Err(why), Some(whole)) => (whole, Some(refused(why))),
        (Err(why), None) => return Err(refused(why)),
    };
    let read = rounds_read(body)?;
    let body = read.as_ref().unwrap_or(body);
    let parts = match after {
        Err(skipped) => Turned::Refused(&skipped.part),
        Ok(_) => Turned::Taken,
    };
    if let Some(why) = whole {
        return in_parts(body, &checked, why, true, parts);
    }
    let at_once = match after {
        Err(skipped) => swept_at_once(body, &checked, Turned::Refused(&skipped.whole)),
        Ok(true) => swept_at_once(body, &checked, Turned::Only),
        Ok(false) => Err(Error::Unsupported(NOT_JOINED)),
    };
    match at_once {
        // turns that overlap can also leave the union of the whole not a solid
        Err(why) if !stops(&why) => in_parts(body, &checked, why, false, parts),
        swept => swept,
    }
}

/// The swept volume under a motion of more than a half turn, one half turn or less at a time
/// ([`Motion::half_turns`]), the parts united; `why`, the refusal of the whole, where a part or
/// their union does not build. With `by_the_part` a part that is refused says why itself: a whole
/// turn is refused as one, and less than one is no way round what stops a half.
fn in_parts(
    body: &Body,
    motion: &Motion,
    why: Error,
    by_the_part: bool,
    turned: Turned,
) -> Result<Body> {
    let Some((part, count)) = motion.half_turns() else {
        return Err(why);
    };
    let parts = || -> Result<Vec<Body>> {
        let at = body.copy()?;
        let mut placed = Vec::with_capacity(count);
        for _ in 0..count {
            placed.push(at.copy()?);
            carry(&at, &part)?;
        }
        crate::session::map_parallel(placed, |b| swept_at_once(&b, &part, turned))
    };
    let parts = match parts() {
        Err(e) if stops(&e) || (by_the_part && matches!(e, Error::Unsupported(_))) => {
            return Err(e)
        }
        Err(_) => return Err(why),
        Ok(parts) => parts,
    };
    whole_union(parts).map_err(|e| if stops(&e) { e } else { why })
}

/// `body` moved to the motion's end.
fn carry(body: &Body, motion: &Motion) -> Result<()> {
    let (Motion::Turn { point, axis, angle }
    | Motion::Screw {
        point, axis, angle, ..
    }) = *motion
    else {
        body.transform(&crate::affine::translation(motion.shift([0.0; 3]))?)?;
        return Ok(());
    };
    body.transform(&crate::affine::rotation(point, axis, angle)?)?;
    // a point of the axis moves by the rise alone
    body.transform(&crate::affine::translation(motion.shift(point))?)?;
    Ok(())
}

/// [`swept_volume`] for a checked motion, taken whole.
fn swept_at_once(body: &Body, motion: &Motion, turned: Turned) -> Result<Body> {
    match swept_by_faces(body, motion, Some(turned)) {
        Err(e) if !stops(&e) => {
            // a ball turned about an axis through it: its faces are not sorted by the turn
            match ball_about_axis(body, motion) {
                Err(stop) if stops(&stop) => Err(stop),
                Ok(Some(swept)) => Ok(swept),
                Ok(None) | Err(_) => Err(e),
            }
        }
        swept => swept,
    }
}

/// The centre and radius of `body` and how the axis of the turn `motion` passes through it, where
/// it is a ball and the axis does ([`kernel::ball_through_axis`]).
fn ball_on_axis(
    body: &Body,
    motion: &Motion,
) -> Result<Option<([f64; 3], f64, kernel::BallOnAxis)>> {
    if !matches!(motion, Motion::Turn { .. }) {
        return Ok(None);
    }
    let (record, _) = body.to_record()?;
    Ok(ball_of(&record).and_then(|(centre, radius)| {
        let on = kernel::ball_through_axis(centre, radius, record.tolerance, motion)?;
        Some((centre, radius, on))
    }))
}

/// The swept volume of a ball turned about an axis that passes through it, put together as
/// [`kernel::ball_through_axis`] shows it to be; `None` for any other body or motion.
fn ball_about_axis(body: &Body, motion: &Motion) -> Result<Option<Body>> {
    use crate::sweep::{revolve, Curve};
    let Motion::Turn { point, axis, angle } = *motion else {
        return Ok(None);
    };
    let Some((centre, radius, on)) = ball_on_axis(body, motion)? else {
        return Ok(None);
    };
    let (ahead, behind, out, [top, bottom], [from, to]) = match on {
        kernel::BallOnAxis::Centred => return body.copy().map(Some),
        kernel::BallOnAxis::Beside {
            ahead,
            behind,
            out,
            poles,
            arc,
        } => (ahead, behind, out, poles, arc),
    };
    let section = [
        Curve::Line {
            start: top,
            end: bottom,
        },
        Curve::Arc {
            center: centre,
            axis: behind,
            reference: out,
            radius,
            start: from,
            end: to,
        },
    ];
    let between = revolve(&section, point, axis, angle, true)?;
    let first = half_ball(centre, radius, [axis, out, ahead], false)?;
    let last = half_ball(centre, radius, [axis, out, ahead], true)?;
    last.transform(&crate::affine::rotation(point, axis, angle)?)?;
    whole_union(vec![between, first, last]).map(Some)
}

/// [`swept_volume`] where the body's own faces make it, without [`another_way`] round where they
/// do not join, or a wall on its sphere where it folds ([`swept_with_spheres`]). For a caller that
/// can use [`swept_parts`] as well as the solid: the other ways take several unions each, the
/// parts none.
///
/// # Errors
/// Those of [`swept_volume`].
pub fn swept_volume_direct(body: &Body, motion: &Motion) -> Result<Body> {
    let motion = motion.checked().map_err(refused)?;
    let read = rounds_read(body)?;
    swept_by_faces(read.as_ref().unwrap_or(body), &motion, None)
}

/// The union of `parts`, refused where it lost one (a point under each face of each part has to be
/// in it), did not make a solid or does not read back ([`read_back`]).
///
/// # Errors
/// [`Error::Unsupported`] ([`NOT_JOINED`]) for such a union; the others of
/// [`crate::boolean::union_all`].
fn whole_union(parts: Vec<Body>) -> Result<Body> {
    let mut within = Vec::new();
    for part in &parts {
        within.extend(part.material_points(usize::MAX)?);
    }
    let whole = crate::boolean::union_all(parts).map_err(named)?;
    if holds(&whole, &within)? {
        read_back(whole)
    } else {
        Err(Error::Unsupported(NOT_JOINED))
    }
}

/// [`swept_volume`] from the body's faces, for a checked motion, with the other ways round to it
/// (`other_ways`, and whether a turn or a screw takes [`another_way`]) or without.
fn swept_by_faces(body: &Body, motion: &Motion, other_ways: Option<Turned>) -> Result<Body> {
    let (cut, traced) = cut_at_characteristics(body, motion)?;
    let from_faces = match other_ways {
        Some(Turned::Only) => Err(Error::Unsupported(NOT_JOINED)),
        _ => swept_from_cut(body, &cut, motion, false),
    };
    let swept = from_faces.or_else(|e| {
        let Some(turned) = other_ways else {
            return Err(e);
        };
        if stops(&e) {
            return Err(e);
        }
        if matches!(turned, Turned::Only) {
            return another_way(body, &cut, motion);
        }
        // a turn's folded walls on their spheres, whatever the refusal: a fold can fail anywhere
        match swept_with_spheres(body, &cut, motion) {
            Ok(Some(swept)) => return Ok(swept),
            Err(stop) if stops(&stop) => return Err(stop),
            // the first refusal says why, as before
            Ok(None) | Err(_) => {}
        }
        // a prism's section, which has no slivers to join
        match turned_prism(body, motion) {
            Ok(Some(swept)) => return Ok(swept),
            Err(stop) if stops(&stop) => return Err(stop),
            Ok(None) | Err(_) => {}
        }
        if !unjoined(&e) {
            return Err(e);
        }
        if let (Turned::Refused(noted), false) = (turned, matches!(motion, Motion::Slide { .. })) {
            noted.store(true, Ordering::Relaxed);
            return Err(e);
        }
        match another_way(body, &cut, motion) {
            Err(other) if !stops(&other) => Err(e),
            swept => swept,
        }
    });
    // a face cut along a traced characteristic that the rest cannot build is refused by the
    // reason it has no closed form, as before it was traced
    swept.map_err(|e| match (e, traced) {
        // a cancel or a spent budget is the caller's to act on, never a geometric refusal
        (e, _) if stops(&e) => e,
        (Error::Unsupported(why), _) if why.starts_with("swept volume") => Error::Unsupported(why),
        (_, Some(r)) => refused(r),
        (e, None) => named(e),
    })
}

/// The sphere on which `edge` sweeps a wall that folds at an end ([`kernel::sphere_wall`]).
fn sphere_of(edge: &Edge, motion: &Motion) -> Result<Option<kernel::SphereWall>> {
    let circle = solidcore_convert::curve(&edge.curve).map_err(invalid)?;
    let along =
        solidcore_convert::curve(edge.nurbs.as_deref().unwrap_or(&edge.curve)).map_err(invalid)?;
    kernel::sphere_wall(motion, &circle, &along, edge.interval).map_err(refused)
}

/// [`swept_from_cut`] with each wall that folds at an end on its sphere ([`sphere_of`]), for a
/// body whose walls as they are did not make a solid; `None` where no wall has one.
fn swept_with_spheres(body: &Body, cut: &Body, motion: &Motion) -> Result<Option<Body>> {
    let (record, _) = cut.to_record()?;
    for edge in &record.edges {
        if sphere_of(edge, motion)?.is_some() {
            return swept_from_cut(body, cut, motion, true).map(Some);
        }
    }
    Ok(None)
}

/// `body` with each face held by its definition (a fillet's round, a screw-swept wall), which has
/// no surface kind of its own, on the surface it is: the torus a round between coaxial faces is
/// (the round of a mill's rim), which the kernel certifies the face's NURBS form on
/// ([`FaceSurface::exact`]), or else that NURBS form. `None` where no face is so held.
///
/// # Errors
/// [`Error::Unsupported`] with the reason where a face cannot be so read; a cancel or a spent
/// budget as it comes.
fn rounds_read(body: &Body) -> Result<Option<Body>> {
    try_rounds_read(body).map_err(|e| match e {
        Error::Cancelled | Error::OutOfFuel { .. } => e,
        _ => Error::Unsupported(
            "swept volume: a rounded face of the tool has no surface the sweep can read; sweep the tool with that edge left sharp, or draw the round in its profile",
        ),
    })
}

/// [`rounds_read`], its errors as they come.
///
/// # Errors
/// Those of [`Body::to_record`], [`FaceSurface::of`] and [`Body::from_record_bare`].
fn try_rounds_read(body: &Body) -> Result<Option<Body>> {
    let (mut record, _) = body.to_record()?;
    let mut read = Vec::new();
    for (i, face) in record.faces.iter().enumerate() {
        let (Surface::Blend { .. } | Surface::Sweep { .. }, Some(form)) =
            (&face.surface, &face.nurbs)
        else {
            continue;
        };
        let tori = torus_labels(FaceSurface::of(&record, i)?.exact(), form);
        read.push((i, tori, form.clone()));
    }
    if read.is_empty() {
        return Ok(None);
    }
    let mut over = Vec::new();
    for (i, tori, form) in read {
        let face = record.faces.get_mut(i).ok_or(Error::Exception)?;
        (face.surface, face.nurbs) = match tori {
            Some([with, against]) => {
                over.push((i, against));
                (with, Some(form))
            }
            None => (form.into_inner(), None),
        };
    }
    let (read, _) = Body::from_record_bare(&record, false, &[])?;
    // a torus is kept only where it turns the way its form does: the others are turned over
    let (kept, _) = read.to_record()?;
    over.retain(|&(i, _)| !kept.faces.get(i).is_some_and(is_torus));
    if over.is_empty() {
        return Ok(Some(read));
    }
    for (i, against) in over {
        record.faces.get_mut(i).ok_or(Error::Exception)?.surface = against;
    }
    let (turned, _) = Body::from_record_bare(&record, false, &[])?;
    let tori = |r: &Record| r.faces.iter().filter(|f| is_torus(f)).count();
    if tori(&turned.to_record()?.0) < tori(&kept) {
        return Ok(Some(read));
    }
    Ok(Some(turned))
}

/// Whether `face` is on a torus.
fn is_torus(face: &Face) -> bool {
    matches!(face.surface, Surface::Torus { .. })
}

/// The record's torus a round is ([`Exact::Torus`]), turning about its axis and against it, its
/// longitude from the seam of `form`, its NURBS form ([`kernel::torus_frames_from_seam`]); `None`
/// for a face that is no torus.
fn torus_labels(exact: &Exact, form: &Surface) -> Option<[Surface; 2]> {
    let (
        &Exact::Torus {
            centre,
            axis,
            major,
            minor,
        },
        Surface::RationalSpline { homogeneous, .. },
    ) = (exact, form)
    else {
        return None;
    };
    let corner = *homogeneous.first()?.first()?;
    let frames = kernel::torus_frames_from_seam(centre, axis, corner)?;
    Some(frames.map(|f| Surface::Torus {
        frame: Frame {
            origin: f.origin,
            x_axis: f.x_axis,
            y_axis: f.y_axis,
        },
        major_radius: major,
        minor_radius: minor,
        tube_start: 0.0,
    }))
}

/// Whether `e` says the parts of a sweep did not join into one solid: the kernel failed on them,
/// what it made is no solid, the curves where they meet do not close, or it lost a part
/// ([`NOT_JOINED`]). The other refusals name what a
/// face or the motion is, which cutting the tool does not change.
fn unjoined(e: &Error) -> bool {
    match e {
        Error::Unsupported(why) => *why == NOT_JOINED,
        Error::NotSolid | Error::NotSolidBecause(..) | Error::LoopLeftOpen(_) | Error::Empty => {
            true
        }
        e => e.is_generic_kernel_failure(),
    }
}

/// `e` in words: [`NOT_JOINED`] where the parts did not join ([`unjoined`]), which a boolean may
/// say with a status alone.
fn named(e: Error) -> Error {
    if unjoined(&e) {
        Error::Unsupported(NOT_JOINED)
    } else {
        e
    }
}

/// The swept volume of `body` under a motion whose parts did not join, by the other ways round to
/// the same solid: the halves a slide's body is cut into ([`in_halves`]), then the motion taken
/// back from where it ends ([`Motion::back`]), whole and in halves, and for a turn or a screw then
/// in two halves of the motion ([`in_two`]). A tool sweeps the same points either way, and going
/// back it is the faces behind that are swept: a torus with its seam on the one side has none on
/// the other, and a wall that leaves a turned box's side at so small an angle that the union loses
/// the sliver between them is not one of the walls the way back unites. Last, a slide as it is
/// with one prism for the faces side by side on one surface ([`fronts_together`]).
///
/// `cut` is `body` cut at its characteristics.
///
/// # Errors
/// Those of the last way tried. [`Error::Unsupported`] ([`NOT_JOINED`]) at once for a ball turned
/// about an axis through it: each way costs several unions, and [`ball_about_axis`], which comes
/// next, needs none of them.
fn another_way(body: &Body, cut: &Body, motion: &Motion) -> Result<Body> {
    if ball_on_axis(body, motion)?.is_some() {
        return Err(Error::Unsupported(NOT_JOINED));
    }
    match in_halves(body, cut, motion) {
        Err(e) if !stops(&e) => {}
        swept => return swept,
    }
    let ended = body.copy()?;
    carry(&ended, motion)?;
    let back = motion.back();
    let (ended_cut, _) = cut_at_characteristics(&ended, &back)?;
    match swept_from_cut(&ended, &ended_cut, &back, false) {
        Err(e) if !stops(&e) => {}
        swept => return swept,
    }
    if !matches!(motion, Motion::Slide { .. }) {
        return in_two(body, cut, motion);
    }
    match in_halves(&ended, &ended_cut, &back) {
        Err(e) if !stops(&e) => with_fronts_together(cut, motion),
        swept => swept,
    }
}

/// The swept volume of `body` under a turn or a screw as the union of what each half of the
/// motion sweeps ([`Motion::half`]), the first of them made there or taken back.
///
/// `cut` is `body` cut at its characteristics: where the boundary moves along itself does not
/// depend on how far the motion goes.
///
/// # Errors
/// Those of [`swept_from_cut`] and [`whole_union`], and [`Error::Unsupported`] ([`NOT_JOINED`])
/// for a union that [`bounds_the_sweep`] does not pass.
fn in_two(body: &Body, cut: &Body, motion: &Motion) -> Result<Body> {
    let half = motion.half();
    let first = match swept_from_cut(body, cut, &half, false) {
        Err(e) if !stops(&e) => {
            let ended = body.copy()?;
            carry(&ended, &half)?;
            let back = half.back();
            let (ended_cut, _) = cut_at_characteristics(&ended, &back)?;
            swept_from_cut(&ended, &ended_cut, &back, false)?
        }
        first => first?,
    };
    let second = first.copy()?;
    carry(&second, &half)?;
    let swept = whole_union(vec![first, second])?;
    if bounds_the_sweep(&swept, cut, motion)? {
        Ok(swept)
    } else {
        Err(Error::Unsupported(NOT_JOINED))
    }
}

/// The body united with one prism for each group of [`fronts_together`]: prisms that share a wall
/// along one surface may not unite where the one prism of their faces does.
///
/// `cut` is the body cut at its characteristics.
///
/// # Errors
/// [`Error::Unsupported`] where no two front faces go together, and for parts that do not join;
/// those of [`parts_from_cut`].
fn with_fronts_together(cut: &Body, motion: &Motion) -> Result<Body> {
    let sorted = sort(cut, motion, true)?;
    let groups = fronts_together(&sorted, motion);
    if groups.iter().all(|g| g.len() == 1) {
        return Err(Error::Unsupported(NOT_JOINED));
    }
    // a slide folds no wall, so none lies on a sphere
    let bodies = parts_from_cut(cut, &sorted, motion, &groups, false)?;
    joined(&bodies, cut, motion)
}

/// The front faces of `s` in groups that each sweep one prism: under a slide, the faces on one
/// surface joined edge to edge (as the seams of a torus and the cuts of its characteristic leave
/// them); under any other motion, each face alone.
///
/// A slide's prism is embedded where every line along the slide leaves its faces at most once.
/// A line leaves a plane, a cylinder, a cone or a sphere at most once, so all the front faces on
/// it together are left at most once. A torus slid along or square to its axis is left at most
/// once on each piece its characteristic cuts it into ([`kernel::prism_embeds`]), and two front
/// faces with an edge between them lie on one such piece: across an edge between two pieces the
/// side changes.
fn fronts_together(s: &Sorted, motion: &Motion) -> Vec<Vec<usize>> {
    let faces = &s.record.faces;
    let front = |f: usize| s.front.get(f) == Some(&true);
    let mut group: Vec<usize> = (0..faces.len()).collect();
    if matches!(motion, Motion::Slide { .. }) {
        for edge in &s.record.edges {
            let [a, b] = edge.uses.as_slice() else {
                continue;
            };
            let (a, b) = (a.face as usize, b.face as usize);
            let on_one = matches!((faces.get(a), faces.get(b)), (Some(x), Some(y)) if x.surface == y.surface);
            if a == b || !front(a) || !front(b) || !on_one {
                continue;
            }
            let (Some(&from), Some(&to)) = (group.get(a), group.get(b)) else {
                continue;
            };
            for g in &mut group {
                if *g == from {
                    *g = to;
                }
            }
        }
    }
    let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (f, &g) in group.iter().enumerate() {
        if front(f) {
            out.entry(g).or_default().push(f);
        }
    }
    out.into_values().collect()
}

/// The swept volume of `body` under a turn as the outline of what its section sweeps
/// ([`kernel::turned::outline`]), extruded: for a convex prism of lines and arcs whose ends are
/// square to the turn's axis, and `None` for any other.
///
/// A box turned by a thousandth of a degree sweeps slivers along its own sides, some of them
/// thinner than the tolerance, which no union tells from the sides. Here none is built. Nor does
/// it matter what surfaces the walls are written as: the section is read off the body.
///
/// # Errors
/// Those of [`crate::prism::prism_section_extruded`], [`read_back`] and
/// [`crate::prism::extrude_section`], which gives a valid solid or none. The outline is the kernel's, shown to bound what is swept, so
/// what a union can lose ([`bounds_the_sweep`]) is not looked for.
fn turned_prism(body: &Body, motion: &Motion) -> Result<Option<Body>> {
    let (&Motion::Turn { angle, .. }, Some(frame)) = (motion, kernel::turned::frame(motion)) else {
        return Ok(None);
    };
    let [origin, x, y] = frame.map(|[x, y, z]| solidcore_record::Vec3 { x, y, z });
    let plane = solidcore_record::Plane { origin, x, y };
    let Some(section) = crate::prism::prism_section_extruded(body, &plane)? else {
        return Ok(None);
    };
    if !section.region.holes.is_empty() {
        return Ok(None);
    }
    let region = crate::prism::outline_turned(&section.region, angle, section.tolerance);
    let Some(region) = region else {
        return Ok(None);
    };
    let swept = crate::prism::extrude_section(&plane, &region, [section.lo, section.hi])?;
    read_back(swept).map(Some)
}

/// The swept volume of `body` under a slide as the union of what its two halves sweep, `body`
/// cut across the slide through its centroid. What a solid sweeps is the union of what the parts
/// of it sweep, wherever it is cut.
///
/// A tool with a hole moved a little sweeps slivers that lie along it and along each other,
/// which a union loses or fails on. Its halves have the hole open to one side, and what they
/// sweep overlaps by the whole move.
///
/// `cut` is `body` cut at its characteristics, which the joined solid is checked against
/// ([`bounds_the_sweep`]).
///
/// # Errors
/// [`Error::Unsupported`] for a turn or a screw, a body the plane does not halve, and halves
/// that do not join; those of the split and of [`swept_from_cut`].
fn in_halves(body: &Body, cut: &Body, motion: &Motion) -> Result<Body> {
    let Motion::Slide { by } = motion else {
        return Err(Error::Unsupported(NOT_JOINED));
    };
    let (record, _) = body.to_record()?;
    let surfaces = record
        .faces
        .iter()
        .map(|f| surface_of(&f.surface))
        .collect::<Result<Vec<_>>>()?;
    let corners: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    let reach = Reach {
        points: &corners,
        bulge: kernel::bulge(&surfaces),
    };
    // the plane only has to pass inside the body: where it does decides nothing else
    let centre = body.mass_properties(1e-6)?.centroid;
    let (plane, domain) = kernel::axial_section(centre, *by, reach).ok_or(Error::Argument)?;
    let section = Tool {
        surface: solidcore_convert::record_surface(plane).map_err(invalid)?,
        domain,
    };
    let (behind, ahead) =
        crate::split::split_body(body, &section)?.ok_or(Error::Unsupported(NOT_JOINED))?;
    let mut parts = Vec::new();
    for half in [behind, ahead] {
        let (half_cut, _) = cut_at_characteristics(&half, motion)?;
        parts.push(swept_from_cut(&half, &half_cut, motion, false)?);
    }
    let swept = whole_union(parts)?;
    if bounds_the_sweep(&swept, cut, motion)? {
        Ok(swept)
    } else {
        Err(Error::Unsupported(NOT_JOINED))
    }
}

/// Whether each of `points` is inside `swept`. One that cannot be placed is not: a union that lost
/// a half leaves a body whose faces say nothing of it.
///
/// # Errors
/// A cancel and spent fuel.
fn holds(swept: &Body, points: &[[f64; 3]]) -> Result<bool> {
    use crate::measure::PointClass;
    for at in swept.classify_points(points)? {
        match at {
            Ok(PointClass::Inside) => {}
            Err(e) if stops(&e) => return Err(e),
            _ => return Ok(false),
        }
    }
    Ok(!points.is_empty())
}

/// The parts [`swept_volume`] joins, apart: the body where it starts and the prism of each face
/// that leaves it. Together they are every point the body passes through, whether or not the
/// kernel can join them into one solid, so what the sweep meets is what one of them meets.
/// `body` is unchanged.
///
/// # Errors
/// Those of [`swept_volume`] but the ones of joining the parts.
pub fn swept_parts(body: &Body, motion: &Motion) -> Result<Vec<Body>> {
    let motion = motion.checked().map_err(refused)?;
    let read = rounds_read(body)?;
    let body = read.as_ref().unwrap_or(body);
    let (cut, _) = cut_at_characteristics(body, &motion)?;
    let sorted = sort(&cut, &motion, true)?;
    // a wall that folds at an end closes its own part as it is: only the joined shell needs the
    // sphere it lies on
    parts_from_cut(&cut, &sorted, &motion, &one_each(&sorted), false)
}

/// [`swept_volume`] of `body`, given as `cut` at its characteristics, under the checked `motion`;
/// `spheres` as [`assemble`]'s.
fn swept_from_cut(body: &Body, cut: &Body, motion: &Motion, spheres: bool) -> Result<Body> {
    let sorted = sort(cut, motion, true)?;
    if !sorted.front.contains(&true) {
        // only of a solid: a sheet that runs along itself still sweeps the sheet beyond it
        // and only where no face moves in either: as much of a solid moves out through its
        // boundary as moves in (the motion keeps volumes), so a face that does was sorted wrong
        if sorted.enters || !encloses(&sorted.record) {
            return Err(Error::Exception);
        }
        // the boundary moves along itself: the motion carries the solid onto itself throughout
        return body.copy();
    }
    if envelope_embeds(cut, &sorted, motion)? {
        // the envelope shell bounds the swept volume
        let kept: Vec<bool> = sorted.front.iter().map(|f| !f).collect();
        let swept = assemble(&sorted, motion, &kept, false, &sorted.front, false, spheres)?;
        // the certificate is of the walls as they are, so one with spheres is judged by its result
        if reads_back(&swept)? && (!spheres || bounds_the_sweep(&swept, cut, motion)?) {
            return Ok(swept);
        }
    }
    // otherwise the solid united with the prism of each front face
    let bodies = parts_from_cut(cut, &sorted, motion, &one_each(&sorted), spheres)?;
    joined(&bodies, cut, motion)
}

/// The front faces of `s`, each a group of its own.
fn one_each(s: &Sorted) -> Vec<Vec<usize>> {
    let front = s.front.iter().enumerate().filter(|(_, &front)| front);
    front.map(|(f, _)| vec![f]).collect()
}

/// `bodies`, the parts `cut` sweeps under `motion`, united and checked ([`united_parts`]).
fn joined(bodies: &[Body], cut: &Body, motion: &Motion) -> Result<Body> {
    // near a corner of a part the union may build by one reading of a curve's end and not by the
    // other (#38274)
    crate::session::settling_corners(
        || united_parts(bodies, cut, motion),
        |swept| swept.as_ref().err().is_none_or(stops),
    )
}

/// The union of `bodies`, [`parts_from_cut`]'s of `cut`, in their order or else backwards: the
/// first that bounds what `cut` sweeps and that the kernel can read back.
///
/// # Errors
/// [`Error::Unsupported`] ([`NOT_JOINED`]); those of [`crate::boolean::union_all`] and of the
/// tests of its result.
fn united_parts(bodies: &[Body], cut: &Body, motion: &Motion) -> Result<Body> {
    // a union can lose a piece that lies along another within its tolerance and say nothing
    let mut why = Error::Unsupported(NOT_JOINED);
    for backwards in [false, true] {
        let mut order = bodies.iter().map(Body::copy).collect::<Result<Vec<_>>>()?;
        if backwards {
            order.reverse();
        }
        match crate::boolean::union_all(order).and_then(|swept| {
            let whole = bounds_the_sweep(&swept, cut, motion)? && reads_back(&swept)?;
            Ok(whole.then_some(swept))
        }) {
            Ok(Some(swept)) => return Ok(swept),
            Ok(None) => {}
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(e) => why = e,
        }
    }
    Err(why)
}

/// The cut body and the prism each of `groups` of its front faces sweeps ([`swept_parts`]);
/// `spheres` as [`assemble`]'s.
fn parts_from_cut(
    cut: &Body,
    sorted: &Sorted,
    motion: &Motion,
    groups: &[Vec<usize>],
    spheres: bool,
) -> Result<Vec<Body>> {
    let mut bodies = vec![cut.copy()?];
    for group in groups {
        let mut mark = vec![false; sorted.front.len()];
        for &fi in group {
            let face = sorted.record.faces.get(fi).ok_or(Error::Exception)?;
            let surface = surface_of(&face.surface)?;
            let edges = face_curves(&sorted.record, face)?;
            // the prism's certificate holds for faces cut where the closed forms say
            if let Err(why) = kernel::characteristic(&surface, motion, NO_REACH) {
                if !kernel::prism_embeds(&surface, motion, &edges) {
                    return Err(Error::Unsupported(ACROSS_ITSELF));
                }
                return Err(refused(why));
            }
            if !kernel::prism_embeds(&surface, motion, &edges) {
                return Err(Error::Unsupported(ACROSS_ITSELF));
            }
            if let Some(m) = mark.get_mut(fi) {
                *m = true;
            }
        }
        bodies.push(assemble(sorted, motion, &mark, true, &mark, true, spheres)?);
    }
    Ok(bodies)
}

/// Whether the kernel can read `swept` back from its own record: the record passes its checks,
/// each pcurve covers its edge ([`crate::record_check::pcurves_cover_edges`]) and the kernel
/// builds it. A body that fails is held here but not once it is recorded, where a measure or the
/// next operation would be the first to say so.
///
/// # Errors
/// A cancel and spent fuel.
fn reads_back(swept: &Body) -> Result<bool> {
    use crate::record_check::{pcurves_cover_edges, validate_built};
    let read = swept.to_record().and_then(|(record, _)| {
        if validate_built(&record).is_err() || !pcurves_cover_edges(&record) {
            return Ok(false);
        }
        Body::from_record(&record, true).map(|_| true)
    });
    match read {
        Err(e) if stops(&e) => Err(e),
        read => Ok(read.unwrap_or(false)),
    }
}

/// `swept`, refused by name where the kernel cannot read it back ([`reads_back`]).
///
/// # Errors
/// [`Error::Unsupported`] ([`NOT_JOINED`]); those of [`reads_back`].
fn read_back(swept: Body) -> Result<Body> {
    if reads_back(&swept)? {
        Ok(swept)
    } else {
        Err(Error::Unsupported(NOT_JOINED))
    }
}

/// Whether the boundary of `swept` is free of what the swept volume of `solid` under `motion`
/// cannot have, judged at a point inside each of its faces. The motion is steady, so:
///
/// - a face of the solid where it starts that moves out of it is inside what it sweeps: one left
///   in the boundary is a face whose sweep the union lost;
/// - so is a face of the solid where it ends that moves into it;
/// - no point of the boundary is inside the solid, where it starts or where it ends.
///
/// A sliver beside a characteristic can leave the solid by less than the tolerance before it
/// turns back: a union that left that out lost nothing ([`left_within_tolerance`]).
///
/// Every face of the union lies in one face of its operands, so which of them it lies in is the
/// same all over it, and one point tells. The walls the edges sweep are on neither boundary
/// between their ends, though a wall next to where the motion runs along a face stays within
/// tolerance of that face for a while: a screw's wall is known by its definition ([`screw_wall`]),
/// since the normal of its fitted net is not exact enough to say it runs along the motion.
///
/// # Errors
/// Those of [`Body::to_record`] and of finding a face's side, a cancel and spent fuel. Points
/// that cannot be found or placed are passed over: they show no fault.
fn bounds_the_sweep(swept: &Body, solid: &Body, motion: &Motion) -> Result<bool> {
    use crate::measure::PointClass;
    // a body with no volume, or inside out, bounds nothing
    match swept.volume(1e-6) {
        Ok(v) if v > 0.0 => {}
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        _ => return Ok(false),
    }
    let (record, order) = swept.to_record()?;
    let sides = face_sides(&record);
    let placed = swept.face_internal_points(&order).and_then(|points| {
        let started = solid.classify_points(&points)?;
        let back: Vec<[f64; 3]> = points.iter().map(|&p| motion.at(p, -1.0)).collect();
        let ended = solid.classify_points(&back)?;
        Ok((points, started, ended))
    });
    let (points, started, ended) = match placed {
        Ok(placed) => placed,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        // points the kernel cannot find or place show nothing
        Err(_) => return Ok(true),
    };
    for (i, ((&p, start), end)) in points.iter().zip(started).zip(ended).enumerate() {
        // a point the kernel cannot place shows nothing
        let (Ok(start), Ok(end)) = (start, end) else {
            continue;
        };
        if start == PointClass::Inside || end == PointClass::Inside {
            return Ok(false);
        }
        let on = |at: PointClass| at == PointClass::OnBoundary;
        if on(start) == on(end) || record.faces.get(i).is_some_and(|f| screw_wall(f, motion)) {
            continue;
        }
        let mut normal = None;
        let side = match swept.face_normal_at_point(&order, i, p) {
            Ok(Some(n)) => {
                normal = Some(n.value);
                motion.side(p, n.value)
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            // the point is singular (a cone's apex): another of the face's tells
            Ok(None) | Err(_) => {
                let face = record.faces.get(i).ok_or(Error::Exception)?;
                let &(_, outward) = sides.get(&i).ok_or(Error::Exception)?;
                match side_inside(swept, &order, i, face, outward, motion) {
                    Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                    side => side.unwrap_or(Side::Along),
                }
            }
        };
        let left = match side {
            Side::Front => on(start),
            Side::Back => on(end),
            Side::Along => false,
        };
        if left {
            let face = record.faces.get(i).ok_or(Error::Exception)?;
            let &(_, outward) = sides.get(&i).ok_or(Error::Exception)?;
            let face = (i, face, outward);
            let at = normal.map(|n| (p, n));
            match left_within_tolerance(swept, &order, face, at, solid, motion, side) {
                Ok(true) => {}
                Err(e) if stops(&e) => return Err(e),
                // deeper, or not to be measured
                _ => return Ok(false),
            }
        }
    }
    Ok(true)
}

/// Whether what the sweep of `solid` under `motion` holds over a face of `swept` is nowhere
/// deeper than the tolerance of `swept`. The face `(i, face, outward)` is one of the solid's own
/// that moves to `side`: a front face where the solid starts, a back face where it ends. Judged
/// at `at`, a point of it with its outward normal, and at the points of a grid over it: a point
/// the tolerance off the face there must stay clear of the solid all along the motion.
///
/// A point that cannot be placed counts as deeper, and so does a face with no point to judge at.
///
/// # Errors
/// Those of finding the grid's points, a cancel and spent fuel.
fn left_within_tolerance(
    swept: &Body,
    order: &solidcore_convert::brep::Order,
    (i, face, outward): (usize, &Face, bool),
    at: Option<([f64; 3], [f64; 3])>,
    solid: &Body,
    motion: &Motion,
    side: Side,
) -> Result<bool> {
    use crate::measure::PointClass;
    let tolerance = swept.to_record()?.0.tolerance;
    let clear = |points: &[([f64; 3], [f64; 3])]| -> Result<bool> {
        let met: Vec<[f64; 3]> = points
            .iter()
            .flat_map(|&(p, n)| kernel::met_beyond(motion, p, n, tolerance, side == Side::Back))
            .collect();
        match solid.classify_points(&met) {
            Err(e) if stops(&e) => Err(e),
            Err(_) => Ok(false),
            Ok(placed) => Ok(placed
                .iter()
                .all(|at| matches!(at, Ok(PointClass::Outside | PointClass::OnBoundary)))),
        }
    };
    // a real dent mostly shows at the first point, which spares it the grid
    if !at.map_or(Ok(true), |at| clear(&[at]))? {
        return Ok(false);
    }
    let id = *order.faces.get(i).ok_or(Error::Exception)?;
    let surface = surface_of(face.nurbs.as_deref().unwrap_or(&face.surface))?;
    let found = crate::session::with_body("swept_volume::left", swept, |k, b| {
        let mut points = Vec::new();
        for uv in kernel::grid(face.domain) {
            let class = solidcore::query::api_queries::face_classify_uv(
                k,
                b,
                id,
                solidcore::math::Point2::new(uv[0], uv[1]),
            )?;
            if class == solidcore::intersect::point_class::PointClassType::Face {
                points.extend(
                    kernel::point_and_normal(&surface, uv, outward)
                        .filter(|&(p, n)| motion.side(p, n) == side),
                );
            }
        }
        Ok(Some(points))
    })?;
    let mut points = found.unwrap_or_default();
    points.extend(at);
    Ok(!points.is_empty() && clear(&points)?)
}

/// Whether `face` lies on a surface the screw `motion` itself sweeps, so that it moves along itself
/// and is no front or back face.
fn screw_wall(face: &Face, motion: &Motion) -> bool {
    let Surface::Sweep { definition } = &face.surface else {
        return false;
    };
    let SweepMotion::Screw {
        origin,
        axis,
        pitch,
        law,
    } = &definition.motion;
    law.is_none() && definition.normal_offset.is_none() && motion.is_screw(*origin, *axis, *pitch)
}

/// Whether the envelope shell of the cut body is certified embedded: a convex solid slid, or
/// turned where each circle meets it once ([`kernel::turn_meets_once`], or slice by slice off its
/// silhouette, [`kernel::turn_meets_once_by_slices`]).
fn envelope_embeds(cut: &Body, s: &Sorted, motion: &Motion) -> Result<bool> {
    if !convex(cut, s)? {
        return Ok(false);
    }
    match motion {
        Motion::Slide { .. } => Ok(true),
        Motion::Screw { .. } => Ok(false),
        Motion::Turn { .. } => {
            let surfaces = s
                .record
                .faces
                .iter()
                .map(|f| surface_of(&f.surface))
                .collect::<Result<Vec<_>>>()?;
            let points: Vec<[f64; 3]> = s.record.vertices.iter().map(|v| v.point).collect();
            if kernel::turn_meets_once(&surfaces, &points, motion) {
                return Ok(true);
            }
            // otherwise slice by slice, off the edges between front and back faces
            let Ok(curves) = s
                .record
                .edges
                .iter()
                .map(|e| solidcore_convert::curve(e.nurbs.as_deref().unwrap_or(&e.curve)))
                .collect::<std::result::Result<Vec<_>, _>>()
            else {
                return Ok(false);
            };
            let front = |f: u32| s.front.get(f as usize).copied().ok_or(Error::Exception);
            let mut edges = Vec::new();
            for (e, curve) in s.record.edges.iter().zip(&curves) {
                let [a, b] = e.uses.as_slice() else {
                    return Ok(false);
                };
                edges.push(kernel::SliceEdge {
                    curve,
                    interval: e.interval,
                    vertices: [e.vertices[0] as usize, e.vertices[1] as usize],
                    silhouette: front(a.face)? != front(b.face)?,
                });
            }
            Ok(kernel::turn_meets_once_by_slices(
                &surfaces, &points, &edges, motion,
            ))
        }
    }
}

/// Whether the cut body is certified convex: one lump of one shell, every face bulging out
/// ([`kernel::face_bulges_out`]), and every edge between two faces convex at its middle and turning
/// the same all along ([`kernel::edge_turn_constant`], [`kernel::edge_convex`]). A closed,
/// connected set that is locally convex everywhere is convex.
fn convex(cut: &Body, s: &Sorted) -> Result<bool> {
    let record = &s.record;
    if record.regions.len() != 2 || record.shells.len() != 1 {
        return Ok(false);
    }
    for (face, &(p, n)) in record.faces.iter().zip(&s.inside) {
        let surface = surface_of(&face.surface)?;
        let carrier = face.nurbs.as_deref().map(surface_of).transpose()?;
        if !kernel::face_bulges_out(&surface, carrier.as_ref(), face.domain, p, n) {
            return Ok(false);
        }
    }
    let order = &s.order;
    for edge in &record.edges {
        let [a, b] = edge.uses.as_slice() else {
            return Ok(false);
        };
        if a.face == b.face {
            continue;
        }
        let (fa, fb) = (
            record.faces.get(a.face as usize).ok_or(Error::Exception)?,
            record.faces.get(b.face as usize).ok_or(Error::Exception)?,
        );
        // an edge inside one surface (a seam, a characteristic cut) is smooth
        if fa.surface == fb.surface {
            continue;
        }
        let label = solidcore_convert::curve(&edge.curve).map_err(invalid)?;
        let sa = surface_of(&fa.surface)?;
        let sb = surface_of(&fb.surface)?;
        if !kernel::edge_turn_constant(&label, [&sa, &sb]) {
            return Ok(false);
        }
        if convex_at_middle(cut, record, order, &s.shell_side, edge)? != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What cuts a body's faces at their characteristics under a motion: the tools of the faces
/// with a closed form, each with its face, and the curves traced on the faces without one
/// (the faces' indices, the curves on them and the tolerance they lie within).
struct Cuts {
    tools: Vec<(Tool, usize)>,
    traced: Vec<(usize, Vec<crate::sweep::Curve>)>,
    tolerance: f64,
    /// Why the first traced face has no closed form.
    why: Option<Refusal>,
}

/// What cuts each face of `record` at its characteristic: the closed-form tools, each with its
/// face's index, and the traced curves.
fn tools(record: &Record, motion: &Motion, trace: bool) -> Result<Cuts> {
    let points: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    let surfaces = record
        .faces
        .iter()
        .map(|f| surface_of(&f.surface))
        .collect::<Result<Vec<_>>>()?;
    let reach = Reach {
        points: &points,
        bulge: kernel::bulge(&surfaces),
    };
    let tolerance = kernel::traced::tolerance(reach);
    let mut out = Cuts {
        tools: Vec::new(),
        traced: Vec::new(),
        tolerance,
        why: None,
    };
    for (i, surface) in surfaces.iter().enumerate() {
        match kernel::characteristic(surface, motion, reach) {
            Ok(Characteristic::None | Characteristic::Along) => {}
            Ok(Characteristic::Cut(cuts)) => {
                for (s, domain) in cuts {
                    let surface = solidcore_convert::record_surface(s).map_err(invalid)?;
                    out.tools.push((Tool { surface, domain }, i));
                }
            }
            // no closed form: the characteristic traced on the surface
            Err(
                why @ (Refusal::SurfaceKind
                | Refusal::SkewAxes
                | Refusal::ScrewOffAxis
                | Refusal::TorusSlidAslant),
            ) => {
                out.why = out.why.or(Some(why));
                if !trace {
                    continue;
                }
                // traced over the face's own box, on the NURBS it is parameterised on where it
                // has one (its box is in that NURBS's parameters)
                let face = record.faces.get(i).ok_or(Error::Exception)?;
                let carrier = face.nurbs.as_deref().map(surface_of).transpose()?;
                let on = carrier.as_ref().unwrap_or(surface);
                // a characteristic that cannot be traced keeps the reason it has no closed form
                let traced =
                    kernel::traced::traced(on, motion, reach, tolerance, Some(face.domain))
                        .map_err(|_| refused(why))?;
                // the split's edges carry the fit's measured error as their tolerance
                out.tolerance = out.tolerance.max(traced.error);
                if !traced.curves.is_empty() {
                    let curves = traced
                        .curves
                        .iter()
                        .map(sweep_curve)
                        .collect::<Result<_>>()?;
                    out.traced.push((i, curves));
                }
            }
            Err(r) => return Err(refused(r)),
        }
    }
    Ok(out)
}

/// A kernel curve as a sweep curve: a B-spline's homogeneous points at weight one.
fn sweep_curve(c: &solidcore::eval::geometry::Curve) -> Result<crate::sweep::Curve> {
    let solidcore::eval::geometry::Curve::Spline { knots, points } = c else {
        return Err(Error::Exception);
    };
    let degree = knots
        .len()
        .checked_sub(points.len() + 1)
        .ok_or(Error::Exception)?;
    Ok(crate::sweep::Curve::Nurbs {
        degree,
        points: points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
        knots: knots.clone(),
    })
}

/// A copy of `body` with every face cut along its characteristic: each tool in turn on the
/// faces that need it, until no face needs one it has not had.
/// Also why the first face cut along a traced characteristic has no closed form, `None` where
/// every cut is closed-form.
fn cut_at_characteristics(body: &Body, motion: &Motion) -> Result<(Body, Option<Refusal>)> {
    let mut current = body.copy()?;
    let mut done: Vec<Surface> = Vec::new();
    for _ in 0..MAX_CUTS {
        let (record, order) = current.to_record()?;
        let wanted = tools(&record, motion, false)?.tools;
        let Some((next, _)) = wanted.iter().find(|(t, _)| !done.contains(&t.surface)) else {
            return cut_at_traced(current, motion);
        };
        let next = next.clone();
        let faces: Vec<usize> = wanted
            .iter()
            .filter(|(t, _)| t.surface == next.surface)
            .map(|&(_, f)| f)
            .fold(Vec::new(), |mut v, f| {
                if !v.contains(&f) {
                    v.push(f);
                }
                v
            });
        done.push(next.surface.clone());
        if let Some((split, _)) = split_faces(&current, &order, &faces, &[next])? {
            current = split;
        }
    }
    Err(Error::Unsupported(
        "swept volume: more characteristic cuts than the limit",
    ))
}

/// `body` with each face that has no closed-form characteristic cut along its traced one. The
/// characteristics are traced once, on the body as it comes; each set of curves then cuts the
/// faces on its surface, one at a time, until no face it has not tried is left (the pieces of
/// a face it has cut are tried too, and pass: the curves lie along their edges). A face the
/// curves do not cut (one the characteristic misses) is passed by.
fn cut_at_traced(body: Body, motion: &Motion) -> Result<(Body, Option<Refusal>)> {
    let (record, _) = body.to_record()?;
    let cuts = tools(&record, motion, true)?;
    let why = cuts.why;
    // a traced cut that fails keeps the reason the face has no closed form
    let failed = |e: Error| match e {
        Error::Cancelled | Error::OutOfFuel { .. } => e,
        e => why.map_or(e, refused),
    };
    let mut sets = Vec::new();
    for (face, curves) in &cuts.traced {
        let surface = &record.faces.get(*face).ok_or(Error::Exception)?.surface;
        sets.push((surface.clone(), curves));
    }
    let mut current = body;
    let mut tried: Vec<([f64; 3], usize)> = Vec::new();
    for _ in 0..MAX_CUTS {
        let (record, order) = current.to_record()?;
        let inside = current.face_internal_points(&order)?;
        let mut next = None;
        'sets: for (k, (surface, curves)) in sets.iter().enumerate() {
            for (fi, face) in record.faces.iter().enumerate() {
                if &face.surface != surface {
                    continue;
                }
                let key = (*inside.get(fi).ok_or(Error::Exception)?, k);
                if tried.contains(&key) {
                    continue;
                }
                tried.push(key);
                match crate::trim::split_face_by_curves(
                    &current,
                    &order,
                    fi,
                    curves,
                    cuts.tolerance,
                ) {
                    Ok((split, _)) => {
                        next = Some(split);
                        break 'sets;
                    }
                    Err(Error::CurveDoesNotCut) => {}
                    Err(e) => return Err(failed(e)),
                }
            }
        }
        match next {
            Some(split) => current = split,
            None => return Ok((current, why)),
        }
    }
    Err(Error::Unsupported(
        "swept volume: more characteristic cuts than the limit",
    ))
}

/// The curves of `face`'s edges, each in its own parameter (its NURBS form when it has one).
fn face_curves(record: &Record, face: &Face) -> Result<Vec<solidcore::eval::geometry::Curve>> {
    face_edges(face)
        .map(|oe| {
            let edge = record.edges.get(oe.edge as usize).ok_or(Error::Exception)?;
            solidcore_convert::curve(edge.nurbs.as_deref().unwrap_or(&edge.curve)).map_err(invalid)
        })
        .collect()
}

/// The kernel's surface of a record surface, a cone of no half angle read as the cylinder it is
/// ([`kernel::as_cylinder`]).
fn surface_of(s: &Surface) -> Result<solidcore::eval::geometry::Surface> {
    solidcore_convert::surface(s)
        .map(kernel::as_cylinder)
        .map_err(invalid)
}

/// A straight pcurve from `a` to `b` over `[t0, t1]`.
fn segment(t: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Curve2 {
    Curve2::Spline {
        knots: vec![t[0], t[0], t[1], t[1]],
        points: vec![a, b],
    }
}

/// A cut body sorted by the way each face moves.
struct Sorted {
    /// The cut body's record.
    record: Record,
    /// The same body moved to the motion's end, in the same order, where it was asked for
    /// (only [`assemble`] reads it).
    moved: Option<Record>,
    /// Whether each face leaves the solid.
    front: Vec<bool>,
    /// Whether any face enters it.
    enters: bool,
    /// Each face's shell and side in it.
    shell_side: BTreeMap<usize, (usize, bool)>,
    /// A point inside each face, and the outward normal there.
    inside: Vec<([f64; 3], [f64; 3])>,
    /// The record's order of the cut body's entities.
    order: solidcore_convert::brep::Order,
}

/// `cut` (every face moving one way) sorted under `motion`; with the body moved to the
/// motion's end when `with_moved` (what [`assemble`] builds from). Moving a body proves its
/// trims again after the move, so a caller that never assembles (the screw cut by the
/// shadow) does not ask for it.
fn sort(cut: &Body, motion: &Motion, with_moved: bool) -> Result<Sorted> {
    let (record, order) = cut.to_record()?;
    let moved = if with_moved {
        let moved_body = cut.copy()?;
        moved_body.transform(&motion.end_matrix())?;
        let (moved, _) = moved_body.to_record()?;
        if moved.faces.len() != record.faces.len()
            || moved.edges.len() != record.edges.len()
            || moved.vertices.len() != record.vertices.len()
        {
            return Err(Error::Exception);
        }
        Some(moved)
    } else {
        None
    };
    // each face's side, at an interior point by its outward normal
    let points = cut.face_internal_points(&order)?;
    let shell_side = face_sides(&record);
    let mut front = Vec::new();
    let mut enters = false;
    let mut inside = Vec::new();
    for (i, p) in points.iter().enumerate() {
        // the outward normal at the interior point; none where the point is singular (a cone's
        // apex)
        let normal = cut.face_normal_at_point(&order, i, *p).ok().flatten();
        let mut side = normal
            .as_ref()
            .map_or(Side::Along, |n| motion.side(*p, n.value));
        if side == Side::Along {
            // the interior point may lie on the characteristic (a pole on it): unless the whole
            // surface moves along itself, look inside the face for a point off it
            let face = record.faces.get(i).ok_or(Error::Exception)?;
            let surface = surface_of(&face.surface)?;
            if kernel::characteristic(
                &surface,
                motion,
                Reach {
                    points: &[],
                    bulge: 0.0,
                },
            ) != Ok(Characteristic::Along)
            {
                let &(_, outward) = shell_side.get(&i).ok_or(Error::Exception)?;
                side = side_inside(cut, &order, i, face, outward, motion)?;
            }
        }
        let n = normal.map_or([0.0; 3], |n| n.value);
        front.push(side == Side::Front);
        enters |= side == Side::Back;
        inside.push((*p, n));
    }
    prove_one_sided(cut, &record, &order, &front, &shell_side, motion)?;
    Ok(Sorted {
        record,
        moved,
        front,
        enters,
        shell_side,
        inside,
        order,
    })
}

/// Proves that each face of `cut` on a surface with no closed-form characteristic moves one way
/// all over, the way `front` sorts it from one point: its cuts were traced, and nothing but the
/// result shows that the trace missed none ([`kernel::one_sided`]). The faces with a closed form
/// are cut where it says.
///
/// # Errors
/// [`Error::Unsupported`] with the reason the surface has no closed form, for a face not proved;
/// a cancel or a spent budget as it comes.
fn prove_one_sided(
    cut: &Body,
    record: &Record,
    order: &solidcore_convert::brep::Order,
    front: &[bool],
    shell_side: &BTreeMap<usize, (usize, bool)>,
    motion: &Motion,
) -> Result<()> {
    let surfaces = record
        .faces
        .iter()
        .map(|f| surface_of(&f.surface))
        .collect::<Result<Vec<_>>>()?;
    let points: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    let reach = Reach {
        points: &points,
        bulge: kernel::bulge(&surfaces),
    };
    let length = kernel::one_sided::length(kernel::traced::tolerance(reach));
    // the pieces of one cut face: the faces on one surface in the same parameters
    let mut sets: Vec<(Refusal, Vec<usize>)> = Vec::new();
    for (i, surface) in surfaces.iter().enumerate() {
        let Err(why) = kernel::characteristic(surface, motion, reach) else {
            continue;
        };
        let face = record.faces.get(i).ok_or(Error::Exception)?;
        let same = |set: &&mut (Refusal, Vec<usize>)| {
            set.1
                .first()
                .and_then(|&j| record.faces.get(j))
                .is_some_and(|f| f.surface == face.surface && f.nurbs == face.nurbs)
        };
        match sets.iter_mut().find(same) {
            Some((_, set)) => set.push(i),
            None => sets.push((why, vec![i])),
        }
    }
    for (why, set) in sets {
        let mut pieces = Vec::new();
        let mut ids = Vec::new();
        for &i in &set {
            let face = record.faces.get(i).ok_or(Error::Exception)?;
            let &(_, forward) = shell_side.get(&i).ok_or(Error::Exception)?;
            pieces.push(kernel::one_sided::Piece {
                // leaving the solid is moving along the outward normal
                along_normal: front.get(i) == Some(&forward),
                trims: face_edges(face)
                    .map(|oe| solidcore_convert::curve2(&oe.pcurve))
                    .collect(),
            });
            ids.push(*order.faces.get(i).ok_or(Error::Exception)?);
        }
        let face = set
            .first()
            .and_then(|&i| record.faces.get(i))
            .ok_or(Error::Exception)?;
        let on = surface_of(face.nurbs.as_deref().unwrap_or(&face.surface))?;
        let proved = crate::session::with_body("swept_volume::one_sided", cut, |k, b| {
            use solidcore::intersect::point_class::PointClassType;
            let r = kernel::one_sided::one_sided(&on, motion, &pieces, length, |at| {
                k.check_cancelled("swept_volume::one_sided")?;
                let Some([u, v]) = at else { return Ok(None) };
                for (n, id) in ids.iter().enumerate() {
                    let at = solidcore::math::Point2::new(u, v);
                    let class = solidcore::query::api_queries::face_classify_uv(k, b, *id, at)?;
                    if class == PointClassType::Face {
                        return Ok(Some(n));
                    }
                }
                Ok(None)
            });
            match r {
                Ok(_) => Ok(true),
                Err(kernel::one_sided::Failed::Unproved(_)) => Ok(false),
                Err(kernel::one_sided::Failed::Caller(e)) => Err(e),
            }
        })?;
        if !proved {
            return Err(refused(why));
        }
    }
    Ok(())
}

/// The side of face `i` of `cut` at the first point of a grid over its parameters that lies
/// inside it and off the characteristic.
///
/// # Errors
/// [`Error::Unsupported`] when no point of the grid is.
fn side_inside(
    cut: &Body,
    order: &solidcore_convert::brep::Order,
    i: usize,
    face: &Face,
    outward: bool,
    motion: &Motion,
) -> Result<Side> {
    let id = *order.faces.get(i).ok_or(Error::Exception)?;
    let surface = surface_of(face.nurbs.as_deref().unwrap_or(&face.surface))?;
    let grid = kernel::grid(face.domain);
    let found = crate::session::with_body("swept_volume::side", cut, |k, b| {
        for &uv in &grid {
            {
                let class = solidcore::query::api_queries::face_classify_uv(
                    k,
                    b,
                    id,
                    solidcore::math::Point2::new(uv[0], uv[1]),
                )?;
                if class != solidcore::intersect::point_class::PointClassType::Face {
                    continue;
                }
                match kernel::side_at(motion, &surface, uv, outward) {
                    Some(Side::Along) | None => {}
                    Some(side) => return Ok(Some(side)),
                }
            }
        }
        Ok(None)
    })?;
    found.ok_or(Error::Unsupported(
        "swept volume: no point of a face tells which way it moves",
    ))
}

/// The oriented edges of `face`'s edge loops.
fn face_edges(face: &Face) -> impl Iterator<Item = &OrientedEdge> {
    face.loops.iter().flat_map(|l| match l {
        Loop::Edges { edges } => edges.as_slice(),
        Loop::Vertex { .. } => &[],
    })
}

/// The shell put together from `s`: the faces `kept` where they are (turned over when `flip`),
/// the faces `carried` at the motion's end, and a wall on each boundary edge of a carried face.
/// `one_shell`: all of them in one closed shell (a prism); otherwise in the body's own shells
/// (the envelope). `spheres`: a wall that folds at an end lies on its sphere, where it has one
/// ([`sphere_of`]).
fn assemble(
    s: &Sorted,
    motion: &Motion,
    kept: &[bool],
    flip: bool,
    carried: &[bool],
    one_shell: bool,
    spheres: bool,
) -> Result<Body> {
    let record = &s.record;
    let moved = s.moved.as_ref().ok_or(Error::Exception)?;
    let ne = record.edges.len();
    let nv = record.vertices.len();
    let (mut edge_kept, mut edge_carried) = (vec![false; ne], vec![false; ne]);
    let (mut vertex_kept, mut vertex_carried) = (vec![false; nv], vec![false; nv]);
    for (fi, face) in record.faces.iter().enumerate() {
        for (use_it, edges, vertices) in [
            (
                kept.get(fi) == Some(&true),
                &mut edge_kept,
                &mut vertex_kept,
            ),
            (
                carried.get(fi) == Some(&true),
                &mut edge_carried,
                &mut vertex_carried,
            ),
        ] {
            if !use_it {
                continue;
            }
            for l in &face.loops {
                match l {
                    Loop::Edges { edges: list } => {
                        for oe in list {
                            let e = oe.edge as usize;
                            *edges.get_mut(e).ok_or(Error::Exception)? = true;
                            let edge = record.edges.get(e).ok_or(Error::Exception)?;
                            for v in edge.vertices {
                                *vertices.get_mut(v as usize).ok_or(Error::Exception)? = true;
                            }
                        }
                    }
                    Loop::Vertex { vertex } => {
                        *vertices.get_mut(*vertex as usize).ok_or(Error::Exception)? = true;
                    }
                }
            }
        }
    }
    // the walls: on each edge the carried faces use once (a seam, or an edge between two
    // carried faces, is used twice), with that use
    let mut carried_uses: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
    for (fi, face) in record.faces.iter().enumerate() {
        if carried.get(fi) == Some(&true) {
            for oe in face_edges(face) {
                carried_uses
                    .entry(oe.edge as usize)
                    .or_default()
                    .push((fi, oe.forward));
            }
        }
    }
    // what a turn leaves in place: the vertices on its axis, and the straight edges along it.
    // Such an edge sweeps no wall, and the carried face has it, and the vertices, in common with
    // what is kept
    let still: Vec<bool> = record
        .vertices
        .iter()
        .map(|v| kernel::stays(motion, v.point, record.tolerance))
        .collect();
    let stays = |v: u32| still.get(v as usize) == Some(&true);
    let edge_stays: Vec<bool> = record
        .edges
        .iter()
        .map(|e| {
            matches!(e.curve, solidcore_record::brep::Curve::Line { .. })
                && e.vertices.into_iter().all(stays)
        })
        .collect();
    let walled: Vec<(usize, (usize, bool))> = carried_uses
        .iter()
        .filter_map(|(&e, uses)| match uses.as_slice() {
            [one] if edge_stays.get(e) != Some(&true) => Some((e, *one)),
            _ => None,
        })
        .collect();
    let mut on_wall = vec![false; nv];
    for &(e, _) in &walled {
        for v in record.edges.get(e).ok_or(Error::Exception)?.vertices {
            *on_wall.get_mut(v as usize).ok_or(Error::Exception)? = true;
        }
    }

    let mut out = Record {
        version: record.version,
        tolerance: record.tolerance,
        regions: record.regions.clone(),
        shells: Vec::new(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
    };
    let index = |n: usize| u32::try_from(n).map_err(|_| Error::Exception);
    let mut kept_vertex = vec![None; nv];
    let mut moved_vertex = vec![None; nv];
    for (carry, marks, source) in [
        (false, &vertex_kept, record),
        (true, &vertex_carried, moved),
    ] {
        for (v, (&mark, vertex)) in marks.iter().zip(&source.vertices).enumerate() {
            if !mark {
                continue;
            }
            let shared = kept_vertex
                .get(v)
                .copied()
                .flatten()
                .filter(|_| still.get(v) == Some(&true));
            let at = if let Some(at) = shared {
                at
            } else {
                out.vertices.push(vertex.clone());
                index(out.vertices.len() - 1)?
            };
            let map = if carry {
                &mut moved_vertex
            } else {
                &mut kept_vertex
            };
            *map.get_mut(v).ok_or(Error::Exception)? = Some(at);
        }
    }
    let lookup = |map: &[Option<u32>], i: u32| -> Result<u32> {
        map.get(i as usize)
            .copied()
            .flatten()
            .ok_or(Error::Exception)
    };
    let mut kept_edge = vec![None; ne];
    let mut moved_edge = vec![None; ne];
    for (marks, source, edge_map, vertex_map, shared) in [
        (&edge_kept, record, &mut kept_edge, &kept_vertex, None),
        (
            &edge_carried,
            moved,
            &mut moved_edge,
            &moved_vertex,
            Some(&edge_kept),
        ),
    ] {
        for (e, ((slot, &mark), source_edge)) in edge_map
            .iter_mut()
            .zip(marks)
            .zip(&source.edges)
            .enumerate()
        {
            // an edge that stays is the kept one, below
            let shared = edge_stays.get(e) == Some(&true)
                && shared.is_some_and(|kept| kept.get(e) == Some(&true));
            if mark && !shared {
                let mut edge = source_edge.clone();
                let [a, b] = edge.vertices;
                edge.vertices = [lookup(vertex_map, a)?, lookup(vertex_map, b)?];
                edge.uses.clear();
                *slot = Some(index(out.edges.len())?);
                out.edges.push(edge);
            }
        }
    }
    for (e, slot) in moved_edge.iter_mut().enumerate() {
        if slot.is_none() && edge_stays.get(e) == Some(&true) {
            *slot = kept_edge.get(e).copied().flatten();
        }
    }
    let mut path_edge = vec![None; nv];
    for (v, ((slot, &on), vertex)) in path_edge
        .iter_mut()
        .zip(&on_wall)
        .zip(&record.vertices)
        .enumerate()
    {
        if on && still.get(v) != Some(&true) {
            let path = kernel::path(motion, vertex.point, record.tolerance, record.tolerance)
                .map_err(refused)?;
            let curve = solidcore_convert::record_curve(path).map_err(invalid)?;
            *slot = Some(index(out.edges.len())?);
            out.edges.push(Edge {
                curve,
                nurbs: None,
                interval: [0.0, 1.0],
                vertices: [
                    lookup(&kept_vertex, index(v)?)?,
                    lookup(&moved_vertex, index(v)?)?,
                ],
                tolerance: vertex.tolerance.max(record.tolerance),
                uses: Vec::new(),
            });
        }
    }
    // faces: kept, then carried, then the walls; each with its shell and side
    let mut placed: Vec<(usize, OrientedFace)> = Vec::new();
    for (pass, marks) in [(false, kept), (true, carried)] {
        for (fi, face) in record.faces.iter().enumerate() {
            if marks.get(fi) != Some(&true) {
                continue;
            }
            let (source, edge_map, vertex_map) = if pass {
                (
                    moved.faces.get(fi).ok_or(Error::Exception)?,
                    &moved_edge,
                    &moved_vertex,
                )
            } else {
                (face, &kept_edge, &kept_vertex)
            };
            let mut f = source.clone();
            for l in &mut f.loops {
                match l {
                    Loop::Edges { edges } => {
                        for oe in edges {
                            oe.edge = lookup(edge_map, oe.edge)?;
                        }
                    }
                    Loop::Vertex { vertex } => *vertex = lookup(vertex_map, *vertex)?,
                }
            }
            let &(shell, forward) = s.shell_side.get(&fi).ok_or(Error::Exception)?;
            let turned = !pass && flip;
            placed.push((
                shell,
                OrientedFace {
                    face: index(out.faces.len())?,
                    forward: forward != turned,
                },
            ));
            out.faces.push(f);
        }
    }
    let mut flat: Vec<u32> = Vec::new();
    for &(e, (fi, forward)) in &walled {
        let source = record.edges.get(e).ok_or(Error::Exception)?;
        let &(shell, face_forward) = s.shell_side.get(&fi).ok_or(Error::Exception)?;
        let along = solidcore_convert::curve(source.nurbs.as_deref().unwrap_or(&source.curve))
            .map_err(invalid)?;
        let t = source.interval;
        let unit = [0.0, 1.0];
        // a wall whose corner runs along the motion is built on its curve continued past the
        // edge, so the corner of its surface is not that one (the face stays the edge's); a
        // slide's curve is carried on by its own construction, which also takes a corner that
        // runs almost along the slide
        let along = match motion {
            Motion::Slide { by } => kernel::slide_wall_curve(*by, &along, t)
                .unwrap_or_else(|| kernel::wall_carrier(motion, &along, t)),
            _ => kernel::wall_carrier(motion, &along, t),
        };
        let wall = kernel::wall(motion, &along, t, record.tolerance).map_err(refused)?;
        let [start, end] = source.vertices;
        let meets_axis = stays(start) || stays(end);
        // a flat wall is the plane it lies in, its trims the kernel's
        let sphere = if spheres {
            sphere_of(source, motion)?
        } else {
            None
        };
        let (surface, domain, plane, natural) = match (sphere, kernel::flat_wall(&wall, [t, unit]))
        {
            // a sphere's trims are the kernel's too
            (Some(ball), _) => {
                flat.push(index(out.faces.len())?);
                (ball.surface, ball.domain, true, ball.natural)
            }
            (None, Some((plane, domain))) => {
                flat.push(index(out.faces.len())?);
                (plane, domain, true, true)
            }
            // a wall that closes to a point on the axis is built only flat: a sector
            (None, None) if meets_axis => return Err(refused(Refusal::OnAxis)),
            (None, None) => (wall, [t, unit], false, true),
        };
        let surface = solidcore_convert::record_surface(surface).map_err(invalid)?;
        // a screw wall keeps its procedural definition, its net as the face's NURBS, so the
        // kernel's intersections take the definition's closed forms
        let label = if plane {
            None
        } else {
            screw_label(motion, &along, t, record.tolerance)
        };
        let (surface, nurbs) = match label {
            Some(definition) => (
                Surface::Sweep {
                    definition: Box::new(definition),
                },
                Some(surface),
            ),
            None => (surface, None),
        };
        let mut edges = vec![OrientedEdge {
            edge: lookup(&kept_edge, index(e)?)?,
            forward: true,
            pcurve: segment(t, [t[0], 0.0], [t[1], 0.0]).into(),
        }];
        // an end on the axis has no path: the wall comes to a point there
        if !stays(end) {
            edges.push(OrientedEdge {
                edge: lookup(&path_edge, end)?,
                forward: true,
                pcurve: segment(unit, [t[1], 0.0], [t[1], 1.0]).into(),
            });
        }
        edges.push(OrientedEdge {
            edge: lookup(&moved_edge, index(e)?)?,
            forward: false,
            pcurve: segment(t, [t[0], 1.0], [t[1], 1.0]).into(),
        });
        if !stays(start) {
            edges.push(OrientedEdge {
                edge: lookup(&path_edge, start)?,
                forward: false,
                pcurve: segment(unit, [t[0], 0.0], [t[0], 1.0]).into(),
            });
        }
        // a sphere whose normal is the other way: its loop runs the other way round
        if !natural {
            edges.reverse();
            for oe in &mut edges {
                oe.forward = !oe.forward;
            }
        }
        // the wall takes the front face's place along the edge, so it runs the edge the same
        // way seen from outside
        placed.push((
            shell,
            OrientedFace {
                face: index(out.faces.len())?,
                forward: (forward == face_forward) == natural,
            },
        ));
        out.faces.push(Face {
            surface,
            nurbs: nurbs.map(Into::into),
            domain,
            loops: vec![Loop::Edges { edges }],
        });
    }
    if one_shell {
        out.shells.push(Shell::Faces {
            faces: placed.into_iter().map(|(_, of)| of).collect(),
            wires: Vec::new(),
        });
        out.regions = vec![
            Region {
                shells: vec![0],
                void: false,
            },
            Region {
                shells: vec![0],
                void: false,
            },
        ];
    } else {
        for (si, shell) in record.shells.iter().enumerate() {
            let Shell::Faces { wires, .. } = shell else {
                return Err(Error::Unsupported(
                    "swept volume: a body with wire or vertex shells is not swept",
                ));
            };
            if !wires.is_empty() {
                return Err(Error::Unsupported(
                    "swept volume: a body with wire edges is not swept",
                ));
            }
            out.shells.push(Shell::Faces {
                faces: placed
                    .iter()
                    .filter(|(s, _)| *s == si)
                    .map(|(_, of)| *of)
                    .collect(),
                wires: Vec::new(),
            });
        }
    }
    let part = out.canonical().map_err(invalid)?;
    // the flat walls' uses go without pcurves: the kernel trims each in its plane
    let mut bare = Vec::new();
    for (now, was) in part.faces.iter().enumerate() {
        if flat.contains(was) {
            let face = part.brep.faces.get(now).ok_or(Error::Exception)?;
            for (l, lp) in face.loops.iter().enumerate() {
                if let Loop::Edges { edges } = lp {
                    for p in 0..edges.len() {
                        bare.push((index(now)?, index(l)?, index(p)?));
                    }
                }
            }
        }
    }
    bare.sort_unstable();
    // A screw's prism (never the envelope: `envelope_embeds` takes no screw) of a planar face
    // bounded by one loop of straight edges is a body the kernel's rules already hold: its walls
    // carry their exact rectangular pcurves, its caps the face's own trims, so it is not healed
    // again; `union_all` then joins it to the body. Any other prism is healed as before.
    let straight = |e: usize| {
        record
            .edges
            .get(e)
            .is_some_and(|ed| matches!(ed.curve, solidcore_record::brep::Curve::Line { .. }))
    };
    let plain_caps = [kept, carried].into_iter().all(|marks| {
        marks.iter().enumerate().all(|(fi, &on)| {
            !on || record.faces.get(fi).is_some_and(|f| {
                matches!(f.surface, Surface::Plane { .. })
                    && matches!(f.loops.as_slice(), [Loop::Edges { edges }]
                        if edges.iter().all(|oe| usize::try_from(oe.edge).is_ok_and(straight)))
            })
        })
    });
    let trusted = one_shell
        && matches!(motion, Motion::Screw { .. })
        && bare.is_empty()
        && walled.iter().all(|&(e, _)| straight(e))
        && plain_caps;
    let (body, _) = Body::from_record_bare(&part.brep, trusted, &bare)?;
    Ok(body)
}

/// The procedural definition of the screw wall [`kernel::wall`] builds for `along` over `t`, as
/// the record's label, its bound the one the kernel certifies for it
/// ([`solidcore::surface::procedural_sweep::ProceduralSweep::certify`]); `None` for another
/// motion, or a definition the kernel or the record would refuse (then the wall is its net alone,
/// as before).
fn screw_label(
    motion: &Motion,
    along: &solidcore::eval::geometry::Curve,
    t: [f64; 2],
    fit: f64,
) -> Option<SweepDefinition> {
    let spec = kernel::screw_wall_spec(motion, along, t, fit)?;
    let mut definition = SweepDefinition {
        profile: solidcore_convert::record_curve(spec.profile).ok()?,
        motion: SweepMotion::Screw {
            origin: spec.origin,
            axis: spec.axis,
            pitch: spec.pitch,
            law: None,
        },
        stations: spec.stations,
        half_angles: spec.half_angles,
        map: SweepMap {
            a: [0.0, 0.0],
            b: [1.0, spec.angle],
            swapped: false,
        },
        bound: 0.0,
        normal_offset: None,
    };
    let held = solidcore_convert::sweep::sweep(&definition)?;
    definition.bound = solidcore::surface::procedural_sweep::record::sweep_of(&held)
        .and_then(|d| d.certify())
        .ok()?;
    definition.validate(&mut Budget::input()).ok()?;
    Some(definition)
}

/// One piece of a tool path ([`swept_volume_along`]): the body slides without turning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathPiece {
    /// A straight slide by `by`.
    Line {
        /// The move.
        by: [f64; 3],
    },
    /// A slide round an arc: the body's own line (it is a solid of revolution about a line along
    /// `axis`) carried by `angle` radians right-handed about the line through `center` along
    /// `axis`, the body never turning.
    Arc {
        /// A point on the arc's axis.
        center: [f64; 3],
        /// The arc's axis.
        axis: [f64; 3],
        /// The angle, radians, in `(0, 2π)`.
        angle: f64,
    },
}

/// The swept volume of `body` along a tool path of straight slides and arcs, end to end, the body
/// never turning: each piece's swept volume ([`swept_volume`]) from where the last one ended,
/// the pieces swept side by side on the session's threads, then united. An arc is swept exactly as the turn about its centre, which fills the same sets for a
/// solid of revolution about a line along the arc's axis ([`kernel::slides_round_as_turned`]);
/// an arc of any other body is refused by name. `body` is unchanged.
///
/// # Errors
/// [`Error::Argument`] for no piece; [`Error::Unsupported`] for an arc of a body that is not such
/// a solid of revolution; those of [`swept_volume`] and [`crate::boolean::union_all`].
pub fn swept_volume_along(body: &Body, path: &[PathPiece]) -> Result<Body> {
    let read = rounds_read(body)?;
    let body = read.as_ref().unwrap_or(body);
    crate::boolean::union_all(swept_pieces(body, path)?).and_then(read_back)
}

/// What each piece of `path` sweeps, from where the last one ended ([`swept_volume_along`]).
fn swept_pieces(body: &Body, path: &[PathPiece]) -> Result<Vec<Body>> {
    if path.is_empty() {
        return Err(Error::Argument);
    }
    let at = body.copy()?;
    let mut pieces = Vec::new();
    for piece in path {
        // where the body's reference point goes: for an arc, its own line's point, so the body is
        // moved (never turned) to where the turn leaves it, its faces as they were
        let mut reference = [0.0; 3];
        let motion = match *piece {
            PathPiece::Line { by } => Motion::Slide { by },
            PathPiece::Arc {
                center,
                axis,
                angle,
            } => {
                let (record, _) = at.to_record()?;
                let surfaces = record
                    .faces
                    .iter()
                    .map(|f| surface_of(&f.surface))
                    .collect::<Result<Vec<_>>>()?;
                reference = kernel::slides_round_as_turned(&surfaces, axis).ok_or(
                    Error::Unsupported(
                        "swept volume: a body slid round an arc that is not a solid of revolution about a line along the arc's axis is not swept yet",
                    ),
                )?;
                Motion::Turn {
                    point: center,
                    axis,
                    angle,
                }
            }
        };
        let checked = motion.checked().map_err(refused)?;
        pieces.push((at.copy()?, checked.clone()));
        at.transform(&crate::affine::translation(checked.shift(reference))?)?;
    }
    // each piece from where the last left the body: independent once placed, so swept side by
    // side, then united at once
    crate::session::map_parallel(pieces, |(placed, motion)| swept_volume(&placed, &motion))
}

/// Whether `e` stops the work (a cancel, spent fuel) and must pass up whatever else was tried.
fn stops(e: &Error) -> bool {
    matches!(e, Error::Cancelled | Error::OutOfFuel { .. })
}

/// Whether every face of `record` bounds material on one side and none on the other: a solid,
/// with no sheet hanging from it or beside it.
fn encloses(record: &Record) -> bool {
    let mut sides = vec![0_usize; record.faces.len()];
    for region in record.regions.iter().skip(1).filter(|r| !r.void) {
        for &shell in &region.shells {
            let Some(Shell::Faces { faces, .. }) = record.shells.get(shell as usize) else {
                return false;
            };
            for of in faces {
                if let Some(n) = sides.get_mut(of.face as usize) {
                    *n = n.saturating_add(1);
                }
            }
        }
    }
    !sides.is_empty() && sides.iter().all(|&n| n == 1)
}

/// Whether `record` holds one bounded region of material (a sheet bounds none).
fn one_material(record: &Record) -> bool {
    record.regions.iter().skip(1).filter(|r| !r.void).count() == 1
}

/// The ball a body is, if it is one: a solid (one bounded region of material) whose every face
/// is on one sphere (the same centre and radius in the record), as its `(centre, radius)`.
fn ball_of(record: &Record) -> Option<([f64; 3], f64)> {
    if !one_material(record) {
        return None;
    }
    let mut found: Option<([f64; 3], f64)> = None;
    for face in &record.faces {
        let Surface::Sphere { frame, radius } = &face.surface else {
            return None;
        };
        match found {
            None => found = Some((frame.origin, *radius)),
            Some((c, r)) if c == frame.origin && r == *radius => {}
            Some(_) => return None,
        }
    }
    found
}

/// Where `path` starts and its unit direction there: the kernel's evaluation of its first
/// curve's record.
fn path_start(path: &[crate::sweep::Curve]) -> Result<([f64; 3], [f64; 3])> {
    let first = path.first().ok_or(Error::Argument)?;
    let held = first.to_record()?;
    let on = held.nurbs.as_ref().unwrap_or(&held.curve);
    let (start, along) = crate::eval_curve::ExactCurve::new(on)?
        .at(held.interval, 0.0)
        .ok_or(Error::Argument)?;
    let tangent =
        crate::affine::directed_unit([along.x, along.y, along.z]).ok_or(Error::Argument)?;
    Ok(([start.x, start.y, start.z], tangent))
}

/// `affine` as the 4 by 4 matrix a body's transform takes.
fn matrix(affine: &crate::sweep::Affine) -> [[f64; 4]; 4] {
    let [x, y, z] = affine.m;
    let t = affine.t;
    [
        [x[0], x[1], x[2], 0.0],
        [y[0], y[1], y[2], 0.0],
        [z[0], z[1], z[2], 0.0],
        [t[0], t[1], t[2], 1.0],
    ]
}

/// The swept volume of `body` carried along `path` without turning: everything it passes
/// through. `path` is the motion of the body's points, a chain of curves end to end (lines,
/// arcs, NURBS); the body is carried so that a point of it at the path's start runs along the
/// path. `body` is unchanged. Two kinds of tool, each exact:
///
/// - **A ball**, along any path: its canal (pipe), the kernel's pipe of the ball's radius in the
///   path's rotation-minimising frame, capped, with the half ball beyond each cap.
/// - **A solid of revolution** (a flat, ball-end or bull-nose mill, a drill) along a path in one
///   plane square to its axis, as a 2.5-axis tool path moves an upright cutter: every slice of it
///   square to the axis is a disc, so what it sweeps is its section through the axis swept
///   upright along the path ([`crate::sweep::curve_sweep`], [`crate::sweep::SweepFrame::Upright`]),
///   with the half of the tool behind the section where the path starts and the half ahead of it
///   where the path ends. The halves are the tool cut by its section ([`crate::split::split_body`]),
///   so they meet the sweep's caps face to face.
///
/// The pieces are united on their shared faces ([`crate::boolean::union_all`]).
///
/// A path of one line is a slide, so any other solid is swept along it as [`swept_volume`]
/// slides it.
///
/// # Errors
/// - [`Error::Unsupported`] with the reason, along any other path: a body that is neither
///   (another solid along a curve needs its envelope, not built yet); a solid of revolution along a path that leaves the
///   plane square to its axis (a ramp) or a section with a free-form edge; a path that bends
///   tighter than the tool (its tube folds through itself: the kernel's sweep refuses it);
/// - [`Error::Argument`] for an empty path or a path whose start gives no tangent;
/// - those of [`Body::to_record`], [`crate::sweep::Curve::to_record`],
///   [`crate::sweep::curve_sweep`], [`crate::sweep::revolve`], [`crate::split::split_body`], the
///   bodies' transforms and [`crate::boolean::union_all`].
pub fn swept_volume_along_curve(body: &Body, path: &[crate::sweep::Curve]) -> Result<Body> {
    let read = rounds_read(body)?;
    let body = read.as_ref().unwrap_or(body);
    match along_curve_at_once(body, path).and_then(read_back) {
        Err(e @ Error::Unsupported(_)) => match along_pieces(body, path) {
            Err(stop) if stops(&stop) => Err(stop),
            // it is a slide the kernel takes, and what may build instead is another length
            Err(lost) if unjoined(&lost) => Err(named(lost)),
            Ok(Some(swept)) => Ok(swept),
            Ok(None) | Err(_) => Err(e),
        },
        swept => swept,
    }
}

/// [`swept_volume_along_curve`] one piece of `path` at a time ([`swept_volume_along`]), which
/// takes corners between the pieces, any body [`swept_volume`] slides along a line, and arcs
/// tighter than a ball; `None` where the path is not lines and arcs end to end.
fn along_pieces(body: &Body, path: &[crate::sweep::Curve]) -> Result<Option<Body>> {
    use crate::sweep::Curve;
    let (record, _) = body.to_record()?;
    let mut ends = Vec::with_capacity(path.len());
    for piece in path {
        let held = piece.to_record()?;
        let on = crate::eval_curve::ExactCurve::new(held.nurbs.as_ref().unwrap_or(&held.curve))?;
        let (Some((a, _)), Some((b, _))) = (on.at(held.interval, 0.0), on.at(held.interval, 1.0))
        else {
            return Ok(None);
        };
        ends.push([[a.x, a.y, a.z], [b.x, b.y, b.z]]);
    }
    if !kernel::end_to_end(&ends, record.tolerance) {
        return Ok(None);
    }
    let Some(&[start, _]) = ends.first() else {
        return Ok(None);
    };
    let mut pieces = Vec::with_capacity(path.len());
    for (piece, &[from, to]) in path.iter().zip(&ends) {
        pieces.push(match piece {
            Curve::Line { .. } => PathPiece::Line {
                by: kernel::slide_onto(from, to),
            },
            Curve::Arc {
                center,
                axis,
                start: a,
                end: b,
                ..
            } => {
                let surfaces = record
                    .faces
                    .iter()
                    .map(|f| surface_of(&f.surface))
                    .collect::<Result<Vec<_>>>()?;
                let Some(own) = kernel::slides_round_as_turned(&surfaces, *axis) else {
                    return Ok(None);
                };
                // the path is drawn from its own start; the body's line starts where it is
                PathPiece::Arc {
                    center: crate::affine::translated_point(
                        *center,
                        kernel::slide_onto(start, own),
                    ),
                    axis: *axis,
                    angle: kernel::arc_turn(*a, *b),
                }
            }
            Curve::Nurbs { .. } => return Ok(None),
        });
    }
    whole_union(swept_pieces(body, &pieces)?).map(Some)
}

/// [`swept_volume_along_curve`] along the whole path at once.
fn along_curve_at_once(body: &Body, path: &[crate::sweep::Curve]) -> Result<Body> {
    let (record, _) = body.to_record()?;
    let (start, tangent) = path_start(path)?;
    if let Some((centre, radius)) = ball_of(&record) {
        canal_clear(path, radius, record.tolerance)?;
        return ball_along(centre, radius, start, tangent, path);
    }
    let surfaces = record
        .faces
        .iter()
        .map(|f| surface_of(&f.surface))
        .collect::<Result<Vec<_>>>()?;
    let Some((point, axis)) = kernel::revolution_axis(&surfaces) else {
        return Err(Error::Unsupported(
            "swept volume along a curve: only a ball or a solid of revolution is carried along a curve yet; another solid needs its envelope, not built yet",
        ));
    };
    // every slice of the mill square to its axis is a disc no wider than its widest radius
    // (its farthest corner, edge or face from its axis):
    // the canal of that radius along the path holds what it sweeps, so where that canal is
    // certified clear of itself the mill's sweep is too
    let curves = record
        .edges
        .iter()
        .map(|e| solidcore_convert::curve(e.nurbs.as_deref().unwrap_or(&e.curve)).map_err(invalid))
        .collect::<Result<Vec<_>>>()?;
    let corners: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    let reach = kernel::revolution_reach(point, axis, &surfaces, &curves, &corners);
    canal_clear(path, reach, record.tolerance)?;
    upright_along(body, &surfaces, point, axis, start, tangent, path)
}

/// What [`swept_volume_moved`] and [`swept_volume_framed`] make.
#[derive(Debug)]
pub struct Swept {
    /// The swept solid.
    pub body: Body,
    /// The narrow slits of the swept volume that `body` may have filled. Empty where none is.
    pub closed: Vec<ClosedSlit>,
}

/// A narrow slit of a swept volume that the solid may have filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosedSlit {
    /// A point in it, in the plane the prism's section is read in (the slit runs the prism's
    /// height); `None` where the look gave up, and it may be anywhere along the section's outline.
    pub at: Option<[f64; 3]>,
    /// How far the solid's outline may be off there. A slit deeper than this is at most twice this
    /// wide; a shallower one can be of any width.
    pub off: f64,
}

/// The swept volume of `body` under `moves`, a motion made of simple ones done together
/// ([`Moves`]: a turn and a slide that roll a wheel, a turn carried round by another turn):
/// everything it passes through. `body` is unchanged.
///
/// Moves that are one simple motion ([`Moves::single`]: a single step, or slides alone) are swept
/// as that motion, with its exact surfaces ([`swept_volume`]); what follows is for the rest, for a
/// body that motion refuses, and for a turn of a revolution or more, whose narrow slits the region
/// below reports ([`Swept::closed`]).
///
/// A ball keeps no orientation, so what it sweeps is its canal along its centre's path: that
/// path (a trochoid, transcendental) is the kernel's fit, shown by a bound on the motion's
/// derivatives to lie within a ten-millionth of the motion's size of it
/// ([`kernel::moves::path`]), and the canal is [`swept_volume_along_curve`]'s.
///
/// A prism (two parallel flat ends and flat sides along their normal) moved in the plane of its
/// ends (every turn about an axis along their normal, every slide square to it) sweeps its
/// section's region extruded between its ends: the region's loops are the kernel's
/// ([`kernel::planar::region_loops`]), from its corners' paths and its edges' envelopes fitted
/// to a ten-millionth of the motion's size, and extruded ([`crate::prism::extrude_planar_regions`]).
///
/// A slit in that region narrower than 40 ten-millionths of the motion's size and no deeper than
/// about twice that may be closed up (on a 10 mm part, some 1e-4 mm wide and 2e-4 mm deep), and so
/// may one of any width that is no deeper than 20 ten-millionths. Where it may have been,
/// [`Swept::closed`] says so ([`kernel::planar::closed_slits`]): only what lies
/// within 10 ten-millionths of the motion's size of the outline goes unsaid.
///
/// Any other convex polyhedron sweeps the solid within its envelope: one closed shell of the
/// faces it leaves and arrives by, its edges' walls and its faces' characteristics, cut where it
/// passes through itself and proved to be the boundary ([`kernel::tumbled::envelope`]).
///
/// # Errors
/// - [`Error::Unsupported`] with the reason: a body that is not one closed solid, one other than
///   a ball or a convex polyhedron (its envelope under such a motion is not built yet), a
///   polyhedron whose envelope is not built or not proved, a motion that does not move a ball, a
///   path that does not fit, a section the kernel refuses, loops not shown to bound what the
///   section sweeps, a region the kernel does not extrude (a hole in it close to the
///   tolerance), a result the kernel cannot read back ([`read_back`]), and those of [`swept_volume_along_curve`] (a prism the motion does not
///   move sweeps only itself, and is returned as itself);
/// - [`Error::Cancelled`] and [`Error::OutOfFuel`], asked for all the while the region is built;
/// - those of [`Body::to_record`].
pub fn swept_volume_moved(body: &Body, moves: &Moves) -> Result<Swept> {
    let rigid = moves.rigid().map_err(refused)?;
    let (record, _) = body.to_record()?;
    // an open body would be swept as if it were filled, or as its walls alone
    if !(one_material(&record) && body.is_manifold_solid()?) {
        return Err(Error::Unsupported(NOT_ONE_SOLID));
    }
    let single = moves.single().filter(|m| m.checked().is_ok());
    if let Some(motion) = single {
        match swept_volume(body, &motion) {
            Ok(body) => {
                return Ok(Swept {
                    body,
                    closed: Vec::new(),
                })
            }
            Err(stop @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(stop),
            Err(_) if crate::cancel::is_cancelled() => return Err(stopped()),
            Err(_) => {}
        }
    }
    if let Some((centre, radius)) = ball_of(&record) {
        let tolerance = kernel::moves::tolerance(&rigid, centre, radius);
        let (path, _error) =
            kernel::moves::path(rigid.moves(), centre, tolerance).map_err(refused)?;
        return Ok(Swept {
            body: swept_volume_along_curve(body, &[sweep_curve(&path)?])?,
            closed: Vec::new(),
        });
    }
    // a prism moved in the plane of its section: that section's swept region, extruded;
    // otherwise a convex polyhedron's envelope
    let why = match swept_prism(body, &record, &rigid, unsupported_moved) {
        Err(Error::Unsupported(why)) => why,
        other => return other,
    };
    let swept = swept_polyhedron(&record, &rigid);
    if crate::cancel::is_cancelled() {
        return Err(stopped());
    }
    if swept.is_ok() || polyhedron_of(&record).is_some() {
        Ok(Swept {
            body: swept?,
            closed: Vec::new(),
        })
    } else {
        Err(Error::Unsupported(why))
    }
}

/// The swept volume of `body` carried rigidly by a frame along the plane curve `path` from its
/// start to its end: the frame's origin on the curve, its x axis the curve's tangent, its z axis
/// `up` (square to the curve's plane), its y axis `up × x`, and `body` drawn where the frame
/// starts. So the body turns about `up` as the curve turns, as a key or cutter is carried along
/// a spline (brep-bench's tools carried along a spline).
///
/// A prism whose ends are square to `up` (two parallel flat ends, flat sides along their
/// normal) sweeps its section's region, extruded between its ends, as under
/// [`swept_volume_moved`]: the region's loops built from its corners' paths and its edges'
/// envelopes, fitted to a ten-millionth of the motion's size. A very thin, shallow slit in that
/// region may be closed up, and [`Swept::closed`] then says so, as there.
///
/// # Errors
/// - [`Error::Unsupported`] with the reason: a body that is not one closed solid, one other than
///   such a prism, a curve that is not
///   a line or NURBS, does not lie in a plane square to `up` or whose tangent vanishes, loops
///   that do not close;
/// - those of [`Body::to_record`] and [`crate::prism::extrude_planar_regions`].
pub fn swept_volume_framed(body: &Body, path: &crate::sweep::Curve, up: [f64; 3]) -> Result<Swept> {
    let (degree, knots, points) = match path {
        crate::sweep::Curve::Line { start, end } => (
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                [start[0], start[1], start[2], 1.0],
                [end[0], end[1], end[2], 1.0],
            ],
        ),
        crate::sweep::Curve::Nurbs {
            degree,
            points,
            knots,
        } => (*degree, knots.clone(), points.clone()),
        crate::sweep::Curve::Arc { .. } => return Err(unsupported_framed()),
    };
    let framed = kernel::moves::Framed::new(degree, &knots, &points, up).map_err(refused)?;
    let (record, _) = body.to_record()?;
    swept_prism(body, &record, &framed, unsupported_framed)
}

/// The convex polyhedron `record` is, if it is one as far as its record shows: every face
/// flat, bounded by one loop of straight edges. Its corners are the record's vertices and each
/// face its loop's corners in order; the kernel checks it closed and convex and turns each face
/// to face out ([`kernel::tumbled::envelope`]).
fn polyhedron_of(record: &Record) -> Option<kernel::tumbled::Polyhedron> {
    let material = record.regions.iter().skip(1).filter(|r| !r.void).count();
    if material != 1 || record.shells.len() != 1 {
        return None;
    }
    let mut faces = Vec::new();
    for face in &record.faces {
        if !matches!(
            face.surface,
            Surface::Plane { .. } | Surface::PlaneThrough { .. }
        ) {
            return None;
        }
        let [Loop::Edges { edges }] = face.loops.as_slice() else {
            return None;
        };
        let mut corners = Vec::new();
        for oe in edges {
            let edge = record.edges.get(oe.edge as usize)?;
            if !matches!(edge.curve, solidcore_record::brep::Curve::Line { .. }) {
                return None;
            }
            let [a, b] = edge.vertices;
            corners.push(if oe.forward { a } else { b } as usize);
        }
        faces.push(corners);
    }
    Some(kernel::tumbled::Polyhedron {
        vertices: record.vertices.iter().map(|v| v.point).collect(),
        faces,
    })
}

/// The swept volume of the convex polyhedron `record` under the rigid motion `moves`: the one
/// closed shell the kernel builds of it and proves to be its boundary
/// ([`kernel::tumbled::envelope`]), its paths fitted to a billionth of the motion's size.
///
/// # Errors
/// [`Error::Unsupported`] with the kernel's reason for a body that is no convex polyhedron, or a
/// motion whose envelope is not built or not proved; [`Error::Cancelled`]; those of
/// [`Body::from_record_bare`].
fn swept_polyhedron(record: &Record, moves: &dyn kernel::moves::Rigid) -> Result<Body> {
    let poly = polyhedron_of(record).ok_or_else(|| refused(Refusal::NotConvex))?;
    let fit = kernel::tumbled::tolerance(&poly, moves);
    let swept = kernel::tumbled::envelope(&poly, moves, fit, &crate::cancel::is_cancelled)
        .map_err(refused)?;
    let tolerance = record.tolerance.max(swept.edge_tolerance());
    piece_body(&swept.shell, record.version, tolerance)
}

/// A closed shell of the kernel's as a body.
fn piece_body(piece: &kernel::tumbled::Piece, version: u32, tolerance: f64) -> Result<Body> {
    let index = |n: usize| u32::try_from(n).map_err(|_| Error::Exception);
    let vertices = piece
        .vertices
        .iter()
        .map(|p| Vertex {
            point: *p,
            tolerance,
        })
        .collect();
    let mut edges = Vec::new();
    for e in &piece.edges {
        let [a, b] = e.vertices;
        edges.push(Edge {
            curve: solidcore_convert::record_curve(e.curve.clone()).map_err(invalid)?,
            nurbs: None,
            interval: e.interval,
            vertices: [index(a)?, index(b)?],
            tolerance,
            uses: Vec::new(),
        });
    }
    let mut faces = Vec::new();
    let mut placed = Vec::new();
    for (i, f) in piece.faces.iter().enumerate() {
        let mut loops = Vec::new();
        for l in &f.loops {
            let mut edges = Vec::new();
            for u in l {
                edges.push(OrientedEdge {
                    edge: index(u.edge)?,
                    forward: u.forward,
                    pcurve: solidcore_convert::record_curve2(u.pcurve.clone()).into(),
                });
            }
            loops.push(Loop::Edges { edges });
        }
        faces.push(Face {
            surface: solidcore_convert::record_surface(f.surface.clone()).map_err(invalid)?,
            nurbs: None,
            domain: f.domain,
            loops,
        });
        placed.push(OrientedFace {
            face: index(i)?,
            forward: f.outward,
        });
    }
    let out = Record {
        version,
        tolerance,
        regions: vec![
            Region {
                shells: vec![0],
                void: false,
            },
            Region {
                shells: vec![0],
                void: false,
            },
        ],
        shells: vec![Shell::Faces {
            faces: placed,
            wires: Vec::new(),
        }],
        faces,
        edges,
        vertices,
    };
    let part = out.canonical().map_err(invalid)?;
    let (body, _) = Body::from_record_bare(&part.brep, false, &[])?;
    Ok(body)
}

fn unsupported_framed() -> Error {
    Error::Unsupported(
        "swept volume carried along a curve: only a prism whose ends are square to the frame's z axis, carried along a line or NURBS in a plane square to it, is swept yet",
    )
}

/// The swept volume of the prism `body`, its record `record`, moved in the plane of its section by `moves`: the
/// section's swept region, its loops the kernel's ([`kernel::planar::region_loops_of`]),
/// extruded between the prism's ends. `unsupported` for a solid that is no such prism; a body that
/// is not one closed solid is refused as that.
fn swept_prism(
    body: &Body,
    record: &Record,
    moves: &dyn kernel::moves::Rigid,
    unsupported: fn() -> Error,
) -> Result<Swept> {
    // the prism is read from its planes and one end's corners: with a wall missing they are the
    // same, and it would be swept as if it were filled
    if !(one_material(record) && body.is_manifold_solid()?) {
        return Err(Error::Unsupported(NOT_ONE_SOLID));
    }
    let mut faces = Vec::with_capacity(record.faces.len());
    for face in &record.faces {
        let Some(Loop::Edges { edges }) = face.loops.first() else {
            return Err(unsupported());
        };
        if face.loops.len() != 1 {
            return Err(unsupported());
        }
        let mut corners = Vec::new();
        for oe in edges {
            let edge = record.edges.get(oe.edge as usize).ok_or(Error::Exception)?;
            let [a, b] = edge.vertices;
            let v = if oe.forward { a } else { b };
            corners.push(
                record
                    .vertices
                    .get(v as usize)
                    .ok_or(Error::Exception)?
                    .point,
            );
        }
        faces.push((surface_of(&face.surface)?, corners));
    }
    let Some((plane, polygon, [low, high])) = kernel::planar::prism_of(&faces, moves) else {
        return Err(unsupported());
    };
    // measured at the section's corners, not the plane's origin (the face's surface origin,
    // which may lie far from the body and loosen it); the corner that reaches or moves furthest,
    // so the same body gives the same tolerance whichever corner its section starts at
    let tolerance = polygon
        .iter()
        .map(|&c| {
            kernel::moves::tolerance(moves, plane.lift(c), kernel::planar::reach(&polygon, c))
        })
        .fold(0.0, f64::max);
    let (loops, _error) =
        kernel::planar::region_loops_of(moves, plane, &polygon, tolerance, &|| {
            crate::cancel::is_cancelled()
        })
        .map_err(refused)?;
    let closed = kernel::planar::closed_slits(moves, plane, &polygon, tolerance, &loops, &|| {
        crate::cancel::is_cancelled()
    })
    .map_err(refused)?
    .into_iter()
    .map(|s| ClosedSlit {
        at: s.at.map(|q| plane.lift(q)),
        off: s.off,
    })
    .collect();
    let v2 = |p: [f64; 2]| solidcore_record::Vec2 { x: p[0], y: p[1] };
    let loop2 = |lp: &[kernel::planar::Seg]| solidcore_record::Loop2 {
        segs: lp
            .iter()
            .map(|s| match *s {
                kernel::planar::Seg::Line(a, b) => {
                    solidcore_record::Seg2::Line { a: v2(a), b: v2(b) }
                }
                kernel::planar::Seg::Cubic([p0, p1, p2, p3]) => solidcore_record::Seg2::Cubic {
                    p0: v2(p0),
                    p1: v2(p1),
                    p2: v2(p2),
                    p3: v2(p3),
                },
            })
            .collect(),
    };
    let mut regions = Vec::new();
    for (outer, holes) in kernel::planar::regions_of(&loops).map_err(refused)? {
        regions.push(solidcore_record::Region2 {
            outer: loop2(loops.get(outer).ok_or(Error::Exception)?),
            holes: holes
                .iter()
                .map(|&h| loops.get(h).map(|l| loop2(l)).ok_or(Error::Exception))
                .collect::<Result<_>>()?,
        });
    }
    let v3 = |p: [f64; 3]| solidcore_record::Vec3 {
        x: p[0],
        y: p[1],
        z: p[2],
    };
    let sketch = solidcore_record::Plane {
        origin: v3(plane.origin),
        x: v3(plane.x),
        y: v3(plane.y),
    };
    let swept = crate::prism::extrude_planar_regions(&sketch, &regions, low, high).map_err(
        |e| match e {
            e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::Unsupported(_)) => e,
            _ => Error::Unsupported(NOT_EXTRUDED),
        },
    )?;
    // every loop is on both ends: the extrusion's own joins and booleans let go of none
    let (made, _) = swept.to_record()?;
    let mut on_ends = 0;
    for face in &made.faces {
        if kernel::planar::is_end(&surface_of(&face.surface)?, plane) {
            on_ends += face.loops.len();
        }
    }
    if on_ends != 2 * loops.len() {
        return Err(Error::Unsupported(NOT_EXTRUDED));
    }
    Ok(Swept {
        body: read_back(swept)?,
        closed,
    })
}

fn unsupported_moved() -> Error {
    Error::Unsupported(
        "swept volume under moves done together: only a ball, or a prism moved in the plane of its section, is swept yet; another solid needs its envelope, not built yet",
    )
}

/// The kernel's certificate that the canal of a ball of `radius` along `path` is embedded: the
/// path bends nowhere as tight as the ball and comes nowhere back within its diameter of itself
/// ([`solidcore::sweep::canal::canal_clear`], nothing sampled).
///
/// # Errors
/// [`Error::Unsupported`] with the kernel's reason; those of
/// [`crate::sweep::Curve::to_record`].
fn canal_clear(path: &[crate::sweep::Curve], radius: f64, tolerance: f64) -> Result<()> {
    let mut pieces = Vec::with_capacity(path.len());
    for piece in path {
        let held = piece.to_record()?;
        // the curve its interval is in: its NURBS when it has one (an arc's is exact)
        let curve = solidcore_convert::curve(held.nurbs.as_ref().unwrap_or(&held.curve))
            .map_err(invalid)?;
        pieces.push((curve, held.interval));
    }
    solidcore::sweep::canal::canal_clear(&pieces, radius, tolerance)
        .map(|_| ())
        .map_err(|r| Error::Unsupported(r.reason()))
}

/// [`swept_volume_along_curve`] of the ball about `centre` of `radius`.
fn ball_along(
    centre: [f64; 3],
    radius: f64,
    start: [f64; 3],
    tangent: [f64; 3],
    path: &[crate::sweep::Curve],
) -> Result<Body> {
    use crate::sweep::{curve_sweep, Curve, SweepFrame};
    let [x, y] = crate::affine::frame_axes(tangent, [0.0, 0.0, 1.0])
        .or_else(|_| crate::affine::frame_axes(tangent, [1.0, 0.0, 0.0]))?;
    // the profile: the ball's great circle square to the path where it starts
    let circle = Curve::Arc {
        center: start,
        axis: tangent,
        reference: x,
        radius,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    let (pipe, placed) = curve_sweep(
        &[circle],
        path,
        SweepFrame::Follow,
        true,
        crate::body::Contract::Closed,
    )?;
    let behind = half_ball(start, radius, [x, y, tangent], false)?;
    let ahead = half_ball(start, radius, [x, y, tangent], true)?;
    // carried to the path's end by the sweep's own placement of the profile there
    let [_, _, end] = placed;
    ahead.transform(&matrix(&end))?;
    let swept = crate::boolean::union_all(vec![pipe, behind, ahead])?;
    // the path as given moves the body's points: the centre starts where the ball is
    swept.transform(&crate::affine::translation(kernel::slide_onto(
        start, centre,
    ))?)?;
    Ok(swept)
}

/// Half the ball about `centre` of `radius`, cut square to the third of the right-handed `axes`:
/// the half `ahead` along it, or the one behind.
fn half_ball(centre: [f64; 3], radius: f64, axes: [[f64; 3]; 3], ahead: bool) -> Result<Body> {
    use crate::sweep::{revolve, Curve};
    // the half ball about the origin on the side of +z, revolved from a quarter disc in the xz
    // plane; the one behind is it turned a half turn about x
    let quarter = [
        Curve::Line {
            start: [0.0; 3],
            end: [radius, 0.0, 0.0],
        },
        Curve::Arc {
            center: [0.0; 3],
            axis: [0.0, -1.0, 0.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.0,
            end: std::f64::consts::FRAC_PI_2,
        },
        Curve::Line {
            start: [0.0, 0.0, radius],
            end: [0.0; 3],
        },
    ];
    let b = revolve(
        &quarter,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        std::f64::consts::TAU,
        true,
    )?;
    if !ahead {
        b.transform(&crate::affine::rotation(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            std::f64::consts::PI,
        )?)?;
    }
    let [x, y, z] = axes;
    b.transform(&[
        [x[0], x[1], x[2], 0.0],
        [y[0], y[1], y[2], 0.0],
        [z[0], z[1], z[2], 0.0],
        [centre[0], centre[1], centre[2], 1.0],
    ])?;
    Ok(b)
}

/// The edges of the section face `face` of `record` as sweep curves: lines between their
/// vertices, circles as arcs through their middles ([`kernel::section_arc`]).
fn section_profile(record: &Record, face: &Face) -> Result<Vec<crate::sweep::Curve>> {
    use crate::sweep::Curve;
    let point = |v: u32| {
        record
            .vertices
            .get(v as usize)
            .map(|v| v.point)
            .ok_or(Error::Exception)
    };
    face_edges(face)
        .map(|oe| {
            let edge = record.edges.get(oe.edge as usize).ok_or(Error::Exception)?;
            let [first, last] = edge.vertices;
            let ends = [point(first)?, point(last)?];
            match &edge.curve {
                solidcore_record::brep::Curve::Line { .. } => Ok(Curve::Line {
                    start: ends[0],
                    end: ends[1],
                }),
                solidcore_record::brep::Curve::Circle { frame, radius } => {
                    let on = edge.nurbs.as_deref().unwrap_or(&edge.curve);
                    let (middle, _) = crate::eval_curve::ExactCurve::new(on)?
                        .at(edge.interval, 0.5)
                        .ok_or(Error::Argument)?;
                    let (axis, start, end) = kernel::section_arc(
                        frame.origin,
                        frame.x_axis,
                        frame.y_axis,
                        ends,
                        [middle.x, middle.y, middle.z],
                    )
                    .ok_or(Error::Argument)?;
                    Ok(Curve::Arc {
                        center: frame.origin,
                        axis,
                        reference: frame.x_axis,
                        radius: *radius,
                        start,
                        end,
                    })
                }
                _ => Err(Error::Unsupported(
                    "swept volume along a curve: a tool whose section has an edge that is not a line or circle is not swept yet",
                )),
            }
        })
        .collect()
}

/// [`swept_volume_along_curve`] of a solid of revolution about the line through `point` along
/// the unit `axis`, carried upright along a path square to it.
#[allow(clippy::too_many_arguments)]
fn upright_along(
    body: &Body,
    surfaces: &[solidcore::eval::geometry::Surface],
    point: [f64; 3],
    axis: [f64; 3],
    start: [f64; 3],
    tangent: [f64; 3],
    path: &[crate::sweep::Curve],
) -> Result<Body> {
    use crate::sweep::{curve_sweep, Curve, SweepFrame};
    let mut points = Vec::new();
    let mut arc_axes = Vec::new();
    for c in path {
        match c {
            Curve::Line { start, end } => points.extend([*start, *end]),
            Curve::Arc { center, axis, .. } => {
                points.push(*center);
                arc_axes.push(*axis);
            }
            Curve::Nurbs { points: p, .. } => points.extend(p.iter().map(|q| [q[0], q[1], q[2]])),
        }
    }
    if !kernel::square_to_axis(axis, &points, &arc_axes) {
        return Err(Error::Unsupported(
            "swept volume along a curve: a solid of revolution along a path that leaves the plane square to its axis (a ramp) is not swept yet",
        ));
    }
    // every slice square to the axis must be a whole disc: a tool with a bore has slices that
    // are rings, and its section swept along would leave the bore's track uncut
    let (whole, order) = body.to_record()?;
    let inside = body.face_internal_points(&order)?;
    for (i, (face, at)) in whole.faces.iter().zip(&inside).enumerate() {
        let Some(normal) = body.face_normal_at_point(&order, i, *at)? else {
            return Err(Error::Unsupported(
                "swept volume along a curve: a face of the tool has no normal inside it to judge",
            ));
        };
        let carrier = face.nurbs.as_deref().map(surface_of).transpose()?;
        if !kernel::faces_off_axis(
            &surface_of(&face.surface)?,
            carrier.as_ref(),
            face.domain,
            *at,
            normal.value,
            point,
            axis,
            whole.tolerance,
        ) {
            return Err(Error::Unsupported(
                "swept volume along a curve: a tool with a bore (its slices rings, not discs) is not swept yet",
            ));
        }
    }
    // the tool moved across, so its axis runs through the path's start
    let foot = kernel::axis_foot(point, axis, start);
    let tool = body.copy()?;
    tool.transform(&crate::affine::translation(kernel::slide_onto(
        foot, start,
    ))?)?;
    // cut through its axis square to the path: the half behind, the half ahead
    let (moved, _) = tool.to_record()?;
    let corners: Vec<[f64; 3]> = moved.vertices.iter().map(|v| v.point).collect();
    let reach = Reach {
        points: &corners,
        bulge: kernel::bulge(surfaces),
    };
    let (plane, domain) = kernel::axial_section(start, tangent, reach).ok_or(Error::Argument)?;
    let section = Tool {
        surface: solidcore_convert::record_surface(plane).map_err(invalid)?,
        domain,
    };
    let (behind, ahead) = crate::split::split_body(&tool, &section)?.ok_or(Error::Unsupported(
        "swept volume along a curve: the tool's section through its axis leaves a side empty",
    ))?;
    // each section face of the half ahead swept upright along the path
    let (half, _) = ahead.to_record()?;
    let mut pieces = Vec::new();
    let mut end = None;
    for face in &half.faces {
        let s = surface_of(&face.surface)?;
        if !kernel::along_axis(&s, axis) {
            continue;
        }
        let profile = section_profile(&half, face)?;
        let (swept, placed) = curve_sweep(
            &profile,
            path,
            SweepFrame::Upright(axis),
            true,
            crate::body::Contract::Closed,
        )?;
        end = Some(placed[2]);
        pieces.push(swept);
    }
    let end = end.ok_or(Error::Exception)?;
    ahead.transform(&matrix(&end))?;
    pieces.push(behind);
    pieces.push(ahead);
    let swept = crate::boolean::union_all(pieces)?;
    swept.transform(&crate::affine::translation(kernel::slide_onto(
        start, foot,
    ))?)?;
    Ok(swept)
}

/// The most points [`shadow_curve`] takes along one edge before giving up on the shadow route.
const SHADOW_MOST_POINTS: usize = 1024;

/// The degree of the spline [`shadow_curve`] fits through an edge's shadow: a helical shadow is
/// smooth along a straight edge, so a quintic holds it within the tolerance on few points, and
/// few points are few spans for the screw sweep's walls.
const SHADOW_DEGREE: usize = 5;

/// `stock` less everything `tool` passes through under `motion`: a thread, a worm or a groove
/// cut by a tool screwed past the stock, as a lathe cuts a thread. `stock` and `tool` are
/// unchanged.
///
/// The result is `stock` less [`swept_volume`], built faster where it can be exactly: a screw
/// is a slide in its own coordinates ([`kernel::ScrewFrame`]), so the swept volume lies within
/// the screw sweep of the tool's **helical shadow** (the tool projected along the helices into
/// one half-plane) from the tool's first angle to its last angle at the end, and differs from
/// it only behind the tool where it starts and beyond it where it ends. Where the tool starts
/// wholly before the stock along the screw and ends wholly past it (it runs in from beyond one
/// end and out past the other, as a thread is cut), the stock meets the two alike.
/// The shadow's outline is the projection of the edges between the faces the screw carries out
/// of the tool and the others; turns of it that meet (a fine thread's crests) are united in the
/// half-plane by the screw sweep itself ([`crate::sweep::screw_sweep_with`]), so no screw walls
/// are united in space. That route is taken for a tool whose outline is one loop in the
/// half-plane (its faces of any kind: a face whose characteristic has no closed form is cut along
/// its traced one first), each outline curve fitted through the exact projection and proved to
/// lie along it everywhere ([`kernel::shadow`]); any other tool, motion or stock takes `stock` less
/// [`swept_volume`].
///
/// # Errors
/// Those of [`swept_volume`] and [`crate::boolean::boolean`]; [`Error::Empty`] when nothing of
/// the stock is left.
pub fn screw_cut(stock: &Body, tool: &Body, motion: &Motion) -> Result<Body> {
    // the shadow's failure is not the cut's: the whole swept volume is tried next, as it is
    // where the shadow route does not apply
    let shadow = screw_cut_by_shadow(stock, tool, motion);
    match shadow {
        Ok(Some(cut)) => return Ok(cut),
        // a cancel or a spent budget stops the cut, as it stopped the shadow route
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        _ => {}
    }
    // (the caller does the whole cut again without added crossings, so not the sweep alone here)
    let swept = match swept_whole(tool, motion, Err(&Skipped::default())) {
        Ok(swept) => swept,
        // where neither builds: a tool of flat faces gives the shadow route's error (that route
        // was always its), any other tool the swept volume's
        Err(e) => {
            let (record, _) = tool.to_record()?;
            let flat = record
                .faces
                .iter()
                .all(|f| matches!(f.surface, Surface::Plane { .. }));
            return Err(match shadow {
                Err(s) if flat => s,
                _ => e,
            });
        }
    };
    crate::boolean::boolean(stock.copy()?, swept, crate::boolean::BooleanOp::Subtract)?
        .ok_or(Error::Empty)
}

/// [`screw_cut`] by the tool's helical shadow, or `None` where that route does not apply.
fn screw_cut_by_shadow(stock: &Body, tool: &Body, motion: &Motion) -> Result<Option<Body>> {
    let Some(frame) = kernel::ScrewFrame::of(motion) else {
        return Ok(None);
    };
    let Ok(Motion::Screw { angle, .. }) = motion.checked() else {
        return Ok(None);
    };
    let read = rounds_read(tool)?;
    let tool = read.as_ref().unwrap_or(tool);
    let (cut, _) = cut_at_characteristics(tool, motion)?;
    let sorted = sort(&cut, motion, false)?;
    let record = &sorted.record;
    // the angles the tool spans, from one of its points on
    let Some(first) = record
        .vertices
        .first()
        .map(|v| v.point)
        .or_else(|| sorted.inside.first().map(|(p, _)| *p))
    else {
        return Ok(None);
    };
    let Some((_, start_angle, _)) = frame.coordinates(first, 0.0) else {
        return Ok(None);
    };
    // only the stock's reach about the axis matters: the screw keeps every cylinder about it,
    // so the tool beyond the stock's farthest point cuts nothing of it
    let (lo, hi) = stock.bounds()?;
    let stock_heights = stock_heights(&frame, stock)?.unwrap_or_else(|| frame.box_heights(lo, hi));
    let reach =
        kernel::clip_reach(stock_reach(&frame, stock)?.unwrap_or_else(|| frame.box_reach(lo, hi)));
    let corners: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    let tolerance = frame.shadow_tolerance(&corners);
    let Some(outline) = outline_edges(&sorted)? else {
        return Ok(None);
    };
    // each outline edge's shadow within the reach, and the angles spanned
    let mut pieces: Vec<Piece> = Vec::new();
    let mut theta = [f64::INFINITY, f64::NEG_INFINITY];
    for &(edge_index, reversed) in &outline {
        let edge = record.edges.get(edge_index).ok_or(Error::Exception)?;
        let Some(ranges) = edge_within_reach(&frame, edge, reversed, reach)? else {
            return Ok(None);
        };
        for range in ranges {
            let Some(shadow) = shadow_curve(&frame, edge, reversed, range, start_angle, tolerance)?
            else {
                return Ok(None);
            };
            theta = [
                theta[0].min(shadow.held.theta[0]),
                theta[1].max(shadow.held.theta[1]),
            ];
            let [enters, leaves] = kernel::clipped_ends(range);
            let [start, end] = edge.vertices;
            let (start, end) = if reversed { (end, start) } else { (start, end) };
            pieces.push(Piece {
                shadow,
                from: (!enters).then_some(start),
                to: (!leaves).then_some(end),
            });
        }
    }
    // points off the outline may reach further round
    for p in corners.iter().chain(sorted.inside.iter().map(|(p, _)| p)) {
        if let Some((_, t, _)) = frame.coordinates(*p, start_angle) {
            theta = [theta[0].min(t), theta[1].max(t)];
        }
    }
    // and what lies between them: the faces' and edges' own control points hold every angle
    let mut faces = Vec::new();
    for face in &record.faces {
        if !matches!(face.surface, Surface::Plane { .. }) {
            let on = surface_of(face.nurbs.as_deref().unwrap_or(&face.surface))?;
            faces.push((on, face.domain));
        }
    }
    let edges = record
        .edges
        .iter()
        .map(|e| Ok((edge_curve(e)?, e.interval)))
        .collect::<Result<Vec<_>>>()?;
    let straight = record
        .edges
        .iter()
        .all(|e| matches!(e.curve, solidcore_record::brep::Curve::Line { .. }));
    match kernel::shadow::angles_held(&frame, &faces, &edges, &corners, theta, reach) {
        Some(held) => theta = held,
        // flat faces and straight edges span the angles of their corners, all looked at
        None if faces.is_empty() && straight => {}
        None => return Ok(None),
    }
    let Some(turns) = frame.shadow_turns(theta, angle) else {
        return Ok(None);
    };
    // the tool's part within the reach starts wholly before the stock and ends wholly past it
    let mut zeta = [f64::INFINITY, f64::NEG_INFINITY];
    for piece in &pieces {
        let [lo, hi] = piece.shadow.held.zeta;
        zeta = [zeta[0].min(lo), zeta[1].max(hi)];
    }
    // two bounds on its heights, its box's and its shadow's within the reach: the closer holds
    let (tool_lo, tool_hi) = tool.bounds()?;
    let boxed = frame.box_heights(tool_lo, tool_hi);
    let within = frame.heights_within(zeta, theta);
    let tool_heights = [boxed[0].max(within[0]), boxed[1].min(within[1])];
    if !frame.stock_between(stock_heights, tool_heights, angle) {
        return Ok(None);
    }
    // the shadow placed in the half-plane at the tool's first angle, swept to its last angle
    // at the end; where the outline leaves the reach, a straight piece beyond it to where the
    // outline comes back
    let Some(ends) = pieces.iter().map(Piece::ends).collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    let Some(loops) = kernel::link_shadow_pieces(&ends) else {
        return Ok(None);
    };
    let Some(curves) = placed_loops(&frame, &pieces, &loops, theta[0])? else {
        return Ok(None);
    };
    if curves.is_empty() {
        return Ok(None);
    }
    let groove = crate::sweep::screw_sweep_with(
        &curves,
        frame.origin,
        frame.axis,
        frame.pitch(),
        turns,
        &crate::sweep::ScrewSweepOptions {
            law: None,
            tolerance: 1e-6,
            walls: crate::sweep::ScrewWalls::Joined,
        },
    )?;
    crate::boolean::boolean(stock.copy()?, groove, crate::boolean::BooleanOp::Subtract)?
        .ok_or(Error::Empty)
        .map(Some)
}

/// How far `stock` reaches from the frame's axis, where its faces and edges let that be known
/// exactly ([`kernel::ScrewFrame::exact_reach`]).
fn stock_reach(frame: &kernel::ScrewFrame, stock: &Body) -> Result<Option<f64>> {
    let (record, _) = stock.to_record()?;
    let surfaces = record
        .faces
        .iter()
        .map(|f| surface_of(&f.surface))
        .collect::<Result<Vec<_>>>()?;
    let curves = record
        .edges
        .iter()
        .map(|e| solidcore_convert::curve(&e.curve).map_err(invalid))
        .collect::<Result<Vec<_>>>()?;
    let points: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    Ok(frame.exact_reach(&surfaces, &curves, &points))
}

/// The lowest and highest heights of `stock` along the frame's axis, where its faces and edges
/// let them be known exactly ([`kernel::ScrewFrame::exact_heights`]).
fn stock_heights(frame: &kernel::ScrewFrame, stock: &Body) -> Result<Option<[f64; 2]>> {
    let (record, _) = stock.to_record()?;
    let surfaces = record
        .faces
        .iter()
        .map(|f| surface_of(&f.surface))
        .collect::<Result<Vec<_>>>()?;
    let curves = record
        .edges
        .iter()
        .map(|e| solidcore_convert::curve(&e.curve).map_err(invalid))
        .collect::<Result<Vec<_>>>()?;
    let points: Vec<[f64; 3]> = record.vertices.iter().map(|v| v.point).collect();
    Ok(frame.exact_heights(&surfaces, &curves, &points))
}

/// The outline: each edge between a face the screw carries out of the tool and one it does
/// not, with whether it runs backwards along the boundary of the face that leaves (that
/// boundary taken round the face's outward normal). `None` for an edge with other than two uses.
fn outline_edges(s: &Sorted) -> Result<Option<Vec<(usize, bool)>>> {
    let record = &s.record;
    let mut out = Vec::new();
    for (i, edge) in record.edges.iter().enumerate() {
        let sides: Vec<bool> = edge
            .uses
            .iter()
            .filter_map(|u| s.front.get(u.face as usize).copied())
            .collect();
        if !(sides.contains(&true) && sides.contains(&false)) {
            continue;
        }
        if edge.uses.len() != 2 {
            return Ok(None);
        }
        let Some(u) = edge
            .uses
            .iter()
            .find(|u| s.front.get(u.face as usize) == Some(&true))
        else {
            return Ok(None);
        };
        let face = record.faces.get(u.face as usize).ok_or(Error::Exception)?;
        let Some(Loop::Edges { edges }) = face.loops.get(u.r#loop as usize) else {
            return Err(Error::Exception);
        };
        let oriented = edges.get(u.position as usize).ok_or(Error::Exception)?;
        let &(_, outward) = s
            .shell_side
            .get(&(u.face as usize))
            .ok_or(Error::Exception)?;
        // a loop runs round the surface's natural normal: forward along the face's boundary
        // round its outward normal when the two agree
        let along = oriented.forward == outward;
        out.push((i, !along));
    }
    Ok((!out.is_empty()).then_some(out))
}

/// The kernel's curve of `edge`, in the parameter its interval is in.
fn edge_curve(edge: &Edge) -> Result<solidcore::eval::geometry::Curve> {
    solidcore_convert::curve(edge.nurbs.as_deref().unwrap_or(&edge.curve)).map_err(invalid)
}

/// The parts of `edge` (as fractions along the outline, the edge running backwards along it
/// when `reversed`) within `reach` of the frame's axis: a line's in closed form
/// ([`kernel::ScrewFrame::within_reach`]), a curve's by its crossings, all of them isolated
/// ([`kernel::shadow::EdgePath::within_reach`]). `None` for a curve the kernel does not take.
fn edge_within_reach(
    frame: &kernel::ScrewFrame,
    edge: &Edge,
    reversed: bool,
    reach: f64,
) -> Result<Option<Vec<[f64; 2]>>> {
    if matches!(edge.curve, solidcore_record::brep::Curve::Line { .. }) {
        let exact =
            crate::eval_curve::ExactCurve::new(edge.nurbs.as_deref().unwrap_or(&edge.curve))?;
        let point = |f: f64| -> Option<[f64; 3]> {
            exact.at(edge.interval, f).map(|(p, _)| [p.x, p.y, p.z])
        };
        let (Some(a), Some(b)) = (point(0.0), point(1.0)) else {
            return Ok(None);
        };
        let (p0, p1) = if reversed { (b, a) } else { (a, b) };
        return Ok(Some(
            frame.within_reach(p0, p1, reach).into_iter().collect(),
        ));
    }
    Ok(
        kernel::shadow::EdgePath::new(frame, &edge_curve(edge)?, edge.interval)
            .and_then(|path| path.within_reach(reversed, reach)),
    )
}

/// One outline edge's shadow within the reach, and the corners it runs between: none where it comes
/// into the reach at its start, or leaves it at its end.
struct Piece {
    shadow: Shadow,
    from: Option<u32>,
    to: Option<u32>,
}

impl Piece {
    fn ends(&self) -> Option<kernel::ShadowEnds> {
        Some(kernel::ShadowEnds {
            first: self.first()?[1],
            last: self.last()?[1],
            from: self.from,
            to: self.to,
        })
    }
    fn first(&self) -> Option<[f64; 2]> {
        self.shadow.samples.first().map(|&(r, _, z)| [r, z])
    }
    fn last(&self) -> Option<[f64; 2]> {
        self.shadow.samples.last().map(|&(r, _, z)| [r, z])
    }
}

/// The loops placed in the half-plane at angle `theta` as one closed profile, with a straight
/// piece beyond the reach wherever the outline leaves it. `None` for more than one loop (a
/// shadow of separate parts, or with holes, is not swept here yet).
fn placed_loops(
    frame: &kernel::ScrewFrame,
    pieces: &[Piece],
    loops: &[Vec<usize>],
    theta: f64,
) -> Result<Option<Vec<crate::sweep::Curve>>> {
    let [lp] = loops else {
        return Ok(None);
    };
    let mut curves = Vec::new();
    for (k, &i) in lp.iter().enumerate() {
        let p = pieces.get(i).ok_or(Error::Exception)?;
        curves.push(p.shadow.placed(frame, theta)?);
        if p.to.is_none() {
            let next = lp
                .get((k + 1) % lp.len())
                .and_then(|&j| pieces.get(j))
                .ok_or(Error::Exception)?;
            let (Some([r0, z0]), Some([r1, z1])) = (p.last(), next.first()) else {
                return Ok(None);
            };
            curves.push(crate::sweep::Curve::Line {
                start: frame.point(r0, theta, z0),
                end: frame.point(r1, theta, z1),
            });
        }
    }
    Ok(Some(curves))
}

/// One outline edge's helical shadow: its exact points' screw coordinates and the cubic fitted
/// through them.
struct Shadow {
    /// `(ρ, θ, ζ)` of each point fitted through, along the loop.
    samples: Vec<(f64, f64, f64)>,
    /// The fit, in the plane of ρ and ζ (x = ρ, y = 0, z = ζ).
    fit: solidcore_record::brep::Curve,
    /// Whether the shadow is the straight segment between its ends.
    straight: bool,
    /// Every angle and height it takes, by the proof that it lies along the fit or the segment.
    held: kernel::shadow::Held,
}

impl Shadow {
    /// The fit placed in the half-plane at angle `theta`, as a sweep curve: the straight line
    /// between its ends where the shadow is straight ([`kernel::shadow_straight`]).
    fn placed(&self, frame: &kernel::ScrewFrame, theta: f64) -> Result<crate::sweep::Curve> {
        if self.straight {
            let (Some(&(r0, _, z0)), Some(&(r1, _, z1))) =
                (self.samples.first(), self.samples.last())
            else {
                return Err(Error::Exception);
            };
            return Ok(crate::sweep::Curve::Line {
                start: frame.point(r0, theta, z0),
                end: frame.point(r1, theta, z1),
            });
        }
        let solidcore_record::brep::Curve::Spline { knots, points } = &self.fit else {
            return Err(Error::Exception);
        };
        let degree = knots
            .len()
            .checked_sub(points.len() + 1)
            .ok_or(Error::Exception)?;
        Ok(crate::sweep::Curve::Nurbs {
            degree,
            points: points
                .iter()
                .map(|&[rho, _, zeta]| {
                    let [x, y, z] = frame.point(rho, theta, zeta);
                    [x, y, z, 1.0]
                })
                .collect(),
            knots: knots.clone(),
        })
    }
}

/// The helical shadow of `range` of `edge` (fractions along the loop; the edge runs backwards
/// along it when `reversed`), fitted through more points until the exact points halfway between
/// them lie within `tolerance` of the fit, and the whole shadow is then proved to lie along it
/// ([`kernel::shadow::EdgePath::held`]); `None` past [`SHADOW_MOST_POINTS`] or for a point on the
/// axis.
fn shadow_curve(
    frame: &kernel::ScrewFrame,
    edge: &Edge,
    reversed: bool,
    range: [f64; 2],
    near: f64,
    tolerance: f64,
) -> Result<Option<Shadow>> {
    let Some(path) = kernel::shadow::EdgePath::new(frame, &edge_curve(edge)?, edge.interval) else {
        return Ok(None);
    };
    let exact = crate::eval_curve::ExactCurve::new(edge.nurbs.as_deref().unwrap_or(&edge.curve))?;
    let at = |fraction: f64, near: f64| -> Option<(f64, f64, f64)> {
        let (p, _) = exact.at(edge.interval, fraction)?;
        frame.coordinates([p.x, p.y, p.z], near)
    };
    let proved = |against: kernel::shadow::Against<'_>| {
        path.held(
            range,
            reversed,
            against,
            near,
            kernel::shadow::proof_tolerance(tolerance),
        )
    };
    let mut n = 8usize;
    while n <= SHADOW_MOST_POINTS {
        let (nodes, halves) = kernel::shadow_stations(n, reversed, range);
        n = n.saturating_mul(2);
        let mut samples = Vec::with_capacity(nodes.len());
        let mut last = near;
        for &f in &nodes {
            let Some(s) = at(f, last) else {
                return Ok(None);
            };
            last = s.1;
            samples.push(s);
        }
        let points: Vec<[f64; 3]> = samples.iter().map(|&(r, _, z)| [r, 0.0, z]).collect();
        let (fit, _) = crate::curve_fit::ep_curve_uniform(&points, SHADOW_DEGREE)?;
        let mut within = true;
        for (&f, &(_, t, _)) in halves.iter().zip(&samples) {
            let Some((r, _, z)) = at(f, t) else {
                return Ok(None);
            };
            // solved well inside the tolerance, so its own error cannot decide the check
            match crate::curve::closest_point(
                &fit,
                [r, 0.0, z],
                kernel::solve_tolerance(tolerance),
            )? {
                Some(c) if c.distance <= tolerance => {}
                _ => {
                    within = false;
                    break;
                }
            }
        }
        if !within {
            continue;
        }
        let flat: Vec<[f64; 2]> = samples.iter().map(|&(r, _, z)| [r, z]).collect();
        let (Some(&first), Some(&last)) = (flat.first(), flat.last()) else {
            return Err(Error::Exception);
        };
        let segment = kernel::shadow_straight(&flat, tolerance)
            .then(|| proved(kernel::shadow::Against::Segment(first, last)))
            .flatten();
        let straight = segment.is_some();
        let held = match (segment, &fit) {
            (Some(held), _) => Some(held),
            (None, solidcore_record::brep::Curve::Spline { knots, points }) => {
                proved(kernel::shadow::Against::Fit(knots, points))
            }
            _ => None,
        };
        if let Some(held) = held {
            return Ok(Some(Shadow {
                samples,
                fit,
                straight,
                held,
            }));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::float_arithmetic,
    clippy::disallowed_methods // the test's closed forms, not ops computing geometry
)]
mod tests {
    use super::*;
    use crate::sweep::{extrude, Curve, DraftCorner};

    fn line(a: [f64; 2], b: [f64; 2]) -> Curve {
        Curve::Line {
            start: [a[0], a[1], 0.0],
            end: [b[0], b[1], 0.0],
        }
    }

    fn arc(center: [f64; 2], radius: f64, from: f64, to: f64) -> Curve {
        Curve::Arc {
            center: [center[0], center[1], 0.0],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: from.to_radians(),
            end: to.to_radians(),
        }
    }

    fn polygon(points: &[[f64; 2]]) -> Vec<Curve> {
        let next = points.iter().cycle().skip(1);
        points.iter().zip(next).map(|(a, b)| line(*a, *b)).collect()
    }

    /// Whether the check lets the sweep of a 4 by 4 by 4 box, slid 1,000 along X while it rises
    /// `rise`, be the box alone, seen at its top where it starts or its bottom where it ends.
    ///
    /// A point `x` in from the box's trailing side is under the box until it has moved `x`, so
    /// the sweep covers it `x · rise / 1000` deep: at most `rise / 250` anywhere on the face.
    fn left_as_it_is(rise: f64, at_end: bool) -> bool {
        let by = [1000.0, 0.0, rise];
        let solid = crate::body::make_box([0.0; 3], [4.0; 3]).unwrap();
        let swept = solid.copy().unwrap();
        if at_end {
            swept
                .transform(&crate::affine::translation(by).unwrap())
                .unwrap();
        }
        let (record, order) = swept.to_record().unwrap();
        let up = if at_end { -1.0 } else { 1.0 };
        let points = swept.face_internal_points(&order).unwrap();
        let normal = |i: usize| {
            let n = swept.face_normal_at_point(&order, i, points[i]).unwrap();
            n.unwrap().value
        };
        let i = (0..6).find(|&i| normal(i)[2] * up > 0.9).unwrap();
        let outward = face_sides(&record)[&i].1;
        left_within_tolerance(
            &swept,
            &order,
            (i, &record.faces[i], outward),
            Some((points[i], normal(i))),
            &solid,
            &Motion::Slide { by },
            if at_end { Side::Back } else { Side::Front },
        )
        .unwrap()
    }

    /// The check of a swept volume passes over what is thinner than the tolerance, 2e-5, and
    /// nothing else: 4e-6 deep it is left, 4e-3 and 4e-4 deep it is a dent (issue 40583).
    #[test]
    fn only_a_dent_deeper_than_the_tolerance_counts() {
        for at_end in [false, true] {
            assert!(left_as_it_is(1e-3, at_end), "at the end: {at_end}");
            for rise in [1.0, 0.1] {
                assert!(!left_as_it_is(rise, at_end), "{rise}, at the end: {at_end}");
            }
        }
    }

    /// A section's area, the squares of the radii its arcs run between, and the distances of its
    /// straight sides that face away.
    type Form = (f64, Vec<[f64; 2]>, Vec<f64>);

    /// Sections turned about the origin, each against its closed form: a circle of radius `r`
    /// about the origin meets the section in arcs, each `angle` longer for the turn, less what a
    /// gap over a side facing away saves where it closes. That is the integral of
    /// `r (angle - 2 acos(d / r))` from the side's distance `d` to where it is nothing,
    /// `d^2 (tan(angle / 2) - angle / 2)`. And wherever the parts join, they make the same solid.
    #[test]
    fn a_turned_prism_is_its_sections_closed_form() {
        // the box of 8 by 6 with corners rounded to 1
        let rounded = vec![
            line([11.0, -3.0], [17.0, -3.0]),
            arc([17.0, -2.0], 1.0, -90.0, 0.0),
            line([18.0, -2.0], [18.0, 2.0]),
            arc([17.0, 2.0], 1.0, 0.0, 90.0),
            line([17.0, 3.0], [11.0, 3.0]),
            arc([11.0, 2.0], 1.0, 90.0, 180.0),
            line([10.0, 2.0], [10.0, -2.0]),
            arc([11.0, -2.0], 1.0, 180.0, 270.0),
        ];
        // discs of radius 5 about (20, 0) less what is past a chord 3 from the centre
        let (wide, narrow) = (126.869_897_645_844_02, 53.130_102_354_155_98);
        let flat_out = vec![
            arc([20.0, 0.0], 5.0, narrow, 360.0 - narrow),
            line([23.0, -4.0], [23.0, 4.0]),
        ];
        let flat_in = vec![
            arc([20.0, 0.0], 5.0, -wide, wide),
            line([17.0, 4.0], [17.0, -4.0]),
        ];
        // a side bowed out: by 10 about (8, 0), and by 50 about (-32, 0), flatter than the turn
        let bowed = vec![
            arc(
                [8.0, 0.0],
                10.0,
                wide - 163.739_795_291_688_04,
                163.739_795_291_688_04 - wide,
            ),
            line([16.0, 6.0], [12.0, 6.0]),
            line([12.0, 6.0], [12.0, -6.0]),
            line([12.0, -6.0], [16.0, -6.0]),
        ];
        let sixteen = 16.260_204_708_311_957;
        let flatter = vec![
            arc([-32.0, 0.0], 50.0, -sixteen, sixteen),
            line([16.0, 14.0], [12.0, 14.0]),
            line([12.0, 14.0], [12.0, -14.0]),
            line([12.0, -14.0], [16.0, -14.0]),
        ];
        let segment = |r: f64, half: f64| {
            let a = half.to_radians();
            r * r * (a - a.sin() * a.cos())
        };
        let disc = 25.0 * std::f64::consts::PI;
        let far = {
            let r = 293.0_f64.sqrt() + 1.0;
            r * r
        };
        let cases: [(&str, Vec<Curve>, Form); 8] = [
            (
                "box",
                polygon(&[[10.0, -3.0], [18.0, -3.0], [18.0, 3.0], [10.0, 3.0]]),
                (48.0, vec![[333.0, 100.0], [333.0, 324.0]], vec![18.0]),
            ),
            (
                "around",
                polygon(&[[-2.0, -3.0], [6.0, -3.0], [6.0, 3.0], [-2.0, 3.0]]),
                (
                    48.0,
                    vec![[45.0, 9.0], [45.0, 36.0], [13.0, 9.0], [13.0, 4.0]],
                    vec![2.0, 3.0, 3.0, 6.0],
                ),
            ),
            (
                "rounded",
                rounded,
                (
                    44.0 + std::f64::consts::PI,
                    vec![[far, 100.0], [far, 324.0]],
                    vec![18.0],
                ),
            ),
            (
                "flat out",
                flat_out,
                (
                    disc - segment(5.0, narrow),
                    vec![[545.0, 225.0], [545.0, 529.0]],
                    vec![23.0],
                ),
            ),
            (
                "flat in",
                flat_in,
                (disc - segment(5.0, narrow), vec![[625.0, 289.0]], vec![]),
            ),
            (
                "bowed",
                bowed,
                (
                    48.0 + segment(10.0, 90.0 - narrow),
                    vec![[324.0, 144.0]],
                    vec![],
                ),
            ),
            (
                "disc round it",
                vec![arc([2.0, 0.0], 5.0, 0.0, 360.0)],
                // one arc whose gap is nothing at 3 and all round at 7; what closes is below
                (disc, vec![[49.0, 9.0]], vec![]),
            ),
            (
                "flatter",
                flatter,
                (
                    112.0 + segment(50.0, sixteen),
                    vec![[452.0, 144.0], [452.0, 324.0]],
                    vec![],
                ),
            ),
        ];
        let mut faults = Vec::new();
        for (name, section, (area, arcs, away)) in cases {
            let body = extrude(
                &section,
                [0.0, 0.0, 1.0],
                4.0,
                0.0,
                DraftCorner::default(),
                true,
            )
            .unwrap();
            for degrees in [0.001, 0.02, 0.5, 3.0, 10.0] {
                let angle = f64::to_radians(degrees);
                let turn = Motion::Turn {
                    point: [0.0; 3],
                    axis: [0.0, 0.0, 1.0],
                    angle,
                };
                let longer: f64 = arcs.iter().map(|[r, s]| 0.5 * angle * (r - s)).sum();
                let half = 0.5 * angle;
                let mut closed: f64 = away.iter().map(|d| d * d * (half.tan() - half)).sum();
                // a round side facing away, radius `r` about a centre `c` behind the origin: the
                // gap's half at radius `q` is acos((r^2 - c^2 - q^2) / (2 c q))
                if let Some((r, c)) = match name {
                    "flatter" => Some((50.0_f64, 32.0_f64)),
                    "disc round it" => Some((5.0, 2.0)),
                    _ => None,
                } {
                    let near = r - c;
                    let gap = |q: f64| ((r * r - c * c - q * q) / (2.0 * c * q)).min(1.0).acos();
                    // to where the gap's half is `half`, by q = near + s^2
                    let end = (r * r - c * c * half.sin().powi(2)).sqrt() - c * half.cos();
                    let (steps, width) = (20_000, (end - near).sqrt() / 20_000.0);
                    closed += (0..steps)
                        .map(|k| {
                            let s = (f64::from(k) + 0.5) * width;
                            let q = near + s * s;
                            2.0 * q * (half - gap(q)) * 2.0 * s * width
                        })
                        .sum::<f64>();
                }
                let exact = 4.0 * (area + longer - closed);
                let (cut, _) = cut_at_characteristics(&body, &turn).unwrap();
                let measured = |b: Body| {
                    let faces = b.to_record().unwrap().0.faces.len();
                    (b.volume(1e-10).unwrap(), b.area(1e-10).unwrap(), faces)
                };
                let joined = swept_from_cut(&body, &cut, &turn, false).map(measured);
                let drawn = turned_prism(&body, &turn).map(|b| b.map(measured));
                let ok = match (&joined, &drawn) {
                    (joined, Ok(Some((w, b, _)))) => {
                        (exact - w).abs() <= 1e-8 * exact
                            && joined.as_ref().map_or(true, |(v, a, _)| {
                                (v - w).abs() <= 1e-9 * v && (a - b).abs() <= 1e-9 * a
                            })
                    }
                    _ => false,
                };
                if !ok {
                    faults.push(format!("{name} {degrees}: {exact} {joined:?} {drawn:?}"));
                }
            }
        }
        assert!(faults.is_empty(), "{faults:#?}");
    }
}
