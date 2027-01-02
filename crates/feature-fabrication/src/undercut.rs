//! Which areas of a body can't come free along a pull direction, how large they are and which
//! faces block them.
//!
//! The areas come from [`cad_geom::shadow_strips`]. This module reads the body's faces for it,
//! and chooses the tolerances and what to say of each face. A face that can't be read or
//! trusted is never called free: its area is unchecked, and so is what it may block.
//!
//! Planes and round cylinders are measured by their outlines. Every other face that can be read
//! and isn't sealed is read from its exact surface as small flat pieces, so its areas are close
//! approximations.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::Aabb3;
use cad_geom::constraint::values::distinct_points;
use cad_geom::shadow_strips::{
    Halt, Part, Patch, Poll, Reading, Shade, Shaded, Shades, Shape, Tolerances, Trimmed, faces_away, outline_area, outline_offset, patches, shade,
    triangles,
};
use cad_values::Vec3;
use solidcraft_kernel::query::Query;
use solidcraft_kernel::runtime::{CancelToken, stop_token};
use solidcraft_kernel::{Body, FaceSurface, KernelError, Result, face_surface, guard};
use solidcraft_kernel_api::TrimmedFace;
use solidcraft_kernel_api::topology::{BodyTopology, TopoLoop, TopoShell};
use solidcraft_kernel_api::watch;

/// The angle, in radians, within which a face runs along the pull.
const BACK: f64 = 1e-6;
/// How far, in mm, an outline drawn in short lines may lie from the edge.
const SAG: f64 = 1e-3;
/// How much further along the pull, in mm, a face must lie to block another.
const HEIGHT: f64 = 1e-6;
/// How wide, in mm, an overlap must be to count.
const MIN_OVERLAP: f64 = 2e-3;
/// How far off the kernel's area an outline's may be: this part of it, and [`AREA_FLOOR`].
const AREA_OFF: f64 = 1e-3;
/// An area, in mm², too small to matter.
const AREA_FLOOR: f64 = 0.01;
/// How far, in mm, an outline may lie beside its surface. A wall is looked up 3 × [`SAG`] off
/// its outline and a blocker's outline may end [`SAG`] short, which leaves 2.
const BESIDE: f64 = 2.0 * SAG;
/// The parts a sloping stretch of wall is divided into.
const STEPS: usize = 16;
/// The same in the coarser pass.
const COARSE_STEPS: usize = 4;
/// How much coarser the outlines are in the pass that tells how far off the areas are.
const COARSER: f64 = 4.0;
/// The part of a face's area that is taken for rounding.
const ROUNDING: f64 = 1e-9;
/// The steps that opening the whole body for [`inner_normal`] counts as, for each of its faces.
const OPEN_STEPS: u32 = 150;
/// The lines across a round face that are tried for a point inside it.
const LINES: usize = 16;
/// How far, in mm, the flat pieces of a curved face may lie from it.
const PIECE_CHORD: f64 = 0.05;
/// How far, in degrees, a curved face may turn over one piece.
const PIECE_TURN: f64 = 10.0;
/// The same in the coarser pass. On a round face a piece that turns twice as far lies 4 times
/// ([`COARSER`]) as far off.
const COARSE_TURN: f64 = 2.0 * PIECE_TURN;
/// How much further along the pull a face must lie to block another where one of them is a piece,
/// as a part of how far the pieces may lie off.
const PIECE_HEIGHT: f64 = 0.1;
/// The most pieces a curved face is read in, and the most triangles they are cut from: 57 MB of them, with
/// 28 MB more for a moment as their list grows for the last time. While they are made the lines they are cut
/// from are held too, 40 MB for a ball and 150 MB at the worst, where each line has a step or a column of its
/// own. That is before the body is shaded, which takes more. A ball takes about 4,000, and one of 2.2 m radius
/// not yet more than this.
const MOST_PIECES: usize = 262_144;
/// The most pieces of all curved faces of a body together, which are held at once. Each takes about
/// 250 bytes, and 500 more while the body is shaded, for how it is seen and its place in the grid:
/// about 0.8 GB for as many as this. In the coarser pass the finer pieces are still held, so with as
/// many again there it is about 1 GB.
const MOST_PIECES_BODY: usize = 1_048_576;
/// The steps that a line across a curved face counts as. The kernel takes 0.06 to 0.3 ms to cut
/// one to the face's outline, where a million steps take about 6 ms: this counts each as the slowest.
const LINE_STEPS: u32 = 50_000;
/// The part of a curved face that its pieces must cover; they may cover as much too much.
const COVERED: f64 = 0.98;
/// An undercut under this part of a curved face is only a possible one.
const TOO_SMALL: f64 = 0.01;
/// How far off its surface "free" is looked for, in outline errors: a wall is looked up 3 off,
/// and an outline may lie 1 inside.
const FREE: f64 = 4.0;

/// "Free" means free down to this size, in mm, but for the faces whose
/// [`free_tolerance`](FaceUndercut::free_tolerance) is coarser. Beside a sharp inner corner or a
/// round face a wider strip of a wall can be missed.
pub const FREE_TOLERANCE: f64 = FREE * SAG;

/// Why some of a face is unchecked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The kernel can't read the face or one of its edges, or its outline has a gap.
    Unreadable,
    /// Its outline doesn't match its surface or its area, or the pieces read of a curved face
    /// don't add up to it.
    NotCovered,
    /// A face that is itself unchecked may block it.
    BehindUnchecked,
    /// The limit on the work ran out first.
    WorkLimit,
}

/// What was found of one face. The areas are in mm², and those from `side_a` to `unchecked` add
/// up to `area`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceUndercut {
    /// Comes free along the pull.
    pub side_a: f64,
    /// Comes free against the pull.
    pub side_b: f64,
    /// Runs along the pull and comes free at least one way.
    pub straight: f64,
    /// Can't come free.
    pub undercut: f64,
    /// An undercut no larger than its `error`, or under 1% of a face that is neither flat nor a
    /// round cylinder: it may be real or the method's own error.
    pub possible: f64,
    /// Lies in a hollow without a way out.
    pub sealed: f64,
    /// Not known, for `reason`.
    pub unchecked: f64,
    /// The face's area as the kernel gives it; `None` where it can't, and then every other
    /// area is 0.
    pub area: Option<f64>,
    /// Why some of it is unchecked.
    pub reason: Option<Reason>,
    /// Whether the areas are approximate. A face that is all one thing has the kernel's own area,
    /// unless it is a wall that was looked at in steps.
    pub approximate: bool,
    /// An estimate of how far off the undercut area is, in mm², not a bound: 0 when the areas
    /// are exact, `None` when it isn't known, as on every face that is neither flat nor a round
    /// cylinder.
    pub error: Option<f64>,
    /// A point of the largest undercut or possible one.
    pub at: Option<[f64; 3]>,
    /// The faces that block it, in order.
    pub blocked_by: Vec<usize>,
    /// "Free" means free down to this size here, in mm; 0 where nothing was measured. It is
    /// [`FREE_TOLERANCE`], coarser on and near a face that is neither flat nor a round cylinder,
    /// and on a tall wall that leans a little off the pull.
    pub free_tolerance: f64,
}

/// What [`report_body`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Undercuts {
    /// One entry a face, in the body's order.
    pub faces: Vec<FaceUndercut>,
    /// The steps the work took.
    pub steps: u64,
    /// The limit ran out, while the areas or while their errors were measured.
    pub limit_reached: bool,
}

/// Which areas of `body` can't come free along `direction` or against it. `limit` is the most
/// steps the work may take. The kernel's area of each face is read before and isn't counted: it
/// takes about half a millisecond a face, once for each body. The faces the work doesn't reach
/// are unchecked, and those it finished keep their result.
///
/// # Errors
/// [`KernelError::Invalid`] for a direction without a length or not finite, a mesh, a surface
/// body, a body with an open shell or without faces. [`KernelError::Stopped`] when the work was
/// asked to stop.
pub fn report_body(body: &Body, direction: [f64; 3], limit: Option<u64>) -> Result<Undercuts> {
    body.require_brep("an undercut check")?;
    // Scaled first, so that a huge or a tiny pull keeps its direction.
    let Some((_, up)) = cad_geom::vector::length_and_unit(direction) else {
        return Err(KernelError::Invalid("an undercut check needs a pull direction that is finite and not zero".into()));
    };
    if body.is_surface() || !body.topology().open_face_shells().is_empty() {
        return Err(KernelError::Invalid("an undercut check needs a solid body; a surface body has no inside".into()));
    }
    if body.face_count() == 0 {
        return Err(KernelError::Invalid("an undercut check needs a body with faces".into()));
    }
    guard("undercut check", || {
        let token = stop_token();
        let stopped = || token.as_ref().is_some_and(CancelToken::is_cancelled) || watch::cancelled();
        measure(body, up.into(), limit, &stopped)
    })
}

fn stop() -> KernelError {
    KernelError::Stopped("the undercut check was stopped".into())
}

/// The tolerances of a pass whose outlines are `coarser` times as far off as the finest.
fn tolerances(steps: usize, coarser: f64) -> Tolerances {
    Tolerances { angle: BACK, height: HEIGHT, piece_height: PIECE_HEIGHT * coarser * PIECE_CHORD, overlap: coarser * MIN_OVERLAP, steps }
}

/// Whether two areas of one face disagree. True for one that is not a number.
fn off(found: f64, area: f64) -> bool {
    !((found - area).abs() <= AREA_OFF * area + AREA_FLOOR)
}

/// The same for the pieces of a curved face. A place that was left out makes them too small, and
/// a hole that no line met too large.
fn uncovered(found: f64, area: f64) -> bool {
    !((found - area).abs() <= (1.0 - COVERED) * area)
}

/// What is known of a face before it is judged.
struct Face {
    area: Option<f64>,
    /// Which of the body's solids it belongs to.
    solid: usize,
    /// It lies in a closed hollow.
    sealed: bool,
    /// A plane whose edges are all straight.
    flat: bool,
    /// Neither a plane nor a round cylinder: if it is measured, then in pieces.
    curved: bool,
    /// Why it isn't measured.
    reason: Option<Reason>,
}

fn measure(body: &Body, up: Vec3, limit: Option<u64>, stopped: &dyn Fn() -> bool) -> Result<Undercuts> {
    let mut faces = Vec::with_capacity(body.face_count());
    for (f, (solid, sealed)) in places(body).into_iter().enumerate() {
        if stopped() {
            return Err(stop());
        }
        let area = body.face_area(f).ok().flatten().filter(|a| a.is_finite() && *a > 0.0);
        let reason = area.is_none().then_some(Reason::Unreadable);
        let curved = !matches!(face_surface(body, f), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }));
        faces.push(Face { area, solid, sealed, flat: false, curved, reason });
    }
    let mut poll = Poll::new(stopped, limit);
    let Some(boxes) = body.face_boxes() else {
        // Nothing can stand in for a face that isn't read.
        if stopped() {
            return Err(stop());
        }
        return Ok(finish(faces.iter().map(|f| unmeasured(f, Reason::Unreadable)).collect(), &poll, false));
    };

    let scene = read(body, &mut faces, &boxes, up, &mut poll);
    // A kernel that was told to stop answers nothing, which must not pass for a face it can't read.
    if stopped() {
        return Err(stop());
    }
    let mut parts = match scene {
        Ok(parts) => parts,
        Err(Halt::Stopped) => return Err(stop()),
        // Not every face that may block another is known, so none is judged.
        Err(Halt::Spent) => return Ok(finish(faces.iter().map(|f| unmeasured(f, Reason::WorkLimit)).collect(), &poll, true)),
    };
    let shades = loop {
        let shades = shade(&parts, up, &tolerances(STEPS, 1.0), &mut poll).map_err(|_| stop())?;
        if !distrust(&mut parts, &shades, &mut faces, &boxes) {
            break shades;
        }
        // The shadow of a face that can't be trusted has fallen on the others too: once more
        // without it. Each time there is one face less to trust. After a spent limit this marks
        // the finished faces `WorkLimit` too, on purpose: a shadow that can't be trusted fell on
        // them.
    };

    let mut found: Vec<FaceUndercut> = faces.iter().map(|f| unmeasured(f, Reason::Unreadable)).collect();
    for (part, shade) in parts.iter().zip(&shades.parts) {
        let Some(f) = face_of(part) else { continue };
        let (Some(face), Some(entry)) = (faces.get(f), found.get_mut(f)) else { continue };
        match (shade, face.area) {
            (Shade::Measured(shaded), Some(area)) => *entry = judged(shaded, area, &faces, face),
            (Shade::NotReached, _) => *entry = unmeasured(face, Reason::WorkLimit),
            _ => {}
        }
    }
    let mut spent = shades.spent;
    if !spent && found.iter().any(|f| f.approximate) {
        spent = !estimate(body, &parts, &shades.parts, &faces, &boxes, up, &mut found, &mut poll)?;
    }
    for (entry, _) in found.iter_mut().zip(&faces).filter(|(_, face)| face.curved) {
        doubt(entry);
    }
    if stopped() {
        return Err(stop());
    }
    Ok(finish(found, &poll, spent))
}

fn finish(faces: Vec<FaceUndercut>, poll: &Poll<'_>, limit_reached: bool) -> Undercuts {
    Undercuts { faces, steps: poll.used(), limit_reached }
}

/// Of each face, the solid it belongs to and whether it lies in a closed hollow.
fn places(body: &Body) -> Vec<(usize, bool)> {
    let topology = body.topology();
    // The bounded regions: whether each is empty, and its shells. The first one is outside.
    let regions: Vec<(bool, &[u32])> = match topology {
        BodyTopology::Record(r) => r.regions.iter().skip(1).map(|r| (r.void, r.shells.as_slice())).collect(),
        BodyTopology::Held(t) => t.regions.iter().skip(1).map(|r| (r.void, r.shells.as_slice())).collect(),
    };
    let shells = topology.shells();
    // A face of no solid counts as one of its own, which everything may block.
    let mut places: Vec<(usize, bool)> = (0..body.face_count()).map(|f| (regions.len() + f, false)).collect();
    for (region, (void, members)) in regions.iter().enumerate() {
        for shell in members.iter().filter_map(|&s| shells.get(s as usize)) {
            let TopoShell::Faces { faces, .. } = shell else { continue };
            for &(face, _) in faces {
                let Some((solid, sealed)) = places.get_mut(face as usize) else { continue };
                if *void {
                    *sealed = true;
                } else {
                    *solid = region;
                }
            }
        }
    }
    places
}

/// A face nothing was measured of: sealed, or unchecked for `reason` unless it has its own. One
/// whose area the kernel can't tell is unreadable, whatever else.
fn unmeasured(face: &Face, reason: Reason) -> FaceUndercut {
    let Some(area) = face.area else {
        return FaceUndercut { reason: Some(Reason::Unreadable), ..FaceUndercut::default() };
    };
    let entry = FaceUndercut { area: Some(area), error: (!face.curved).then_some(0.0), ..FaceUndercut::default() };
    if face.sealed {
        FaceUndercut { sealed: area, ..entry }
    } else {
        FaceUndercut { unchecked: area, reason: Some(face.reason.unwrap_or(reason)), ..entry }
    }
}

fn face_of(part: &Part) -> Option<usize> {
    match part {
        Part::Exact(patch) => Some(patch.face),
        Part::Pieces(pieces) => pieces.first().map(|piece| piece.face),
        Part::Unread { face, .. } => Some(*face),
    }
}

/// The stand-in for a face that isn't measured. A face without a box may be anywhere.
fn stand_in(f: usize, face: &Face, boxes: &[Aabb3]) -> Part {
    let nowhere = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
    let [low, high] = boxes.get(f).map_or([nowhere; 2], |b| [b.min, b.max]);
    Part::Unread { face: f, solid: face.solid, low, high }
}

/// Every face that isn't sealed, as a part of the scene, each checked by itself.
fn read(body: &Body, faces: &mut [Face], boxes: &[Aabb3], up: Vec3, poll: &mut Poll<'_>) -> std::result::Result<Vec<Part>, Halt> {
    let mut edges = Edges::new(body, SAG);
    let mut parts = Vec::with_capacity(faces.len());
    let mut cutter = Cutter::fine(up);
    for (f, face) in faces.iter_mut().enumerate().filter(|(_, face)| !face.sealed) {
        poll.tick(1)?;
        let found = match face.area {
            Some(area) => read_face(body, f, face.solid, area, &mut cutter, &mut edges, poll)?,
            None => Err(Reason::Unreadable),
        };
        parts.push(match found {
            Ok((part, flat)) => {
                face.flat = flat;
                part
            }
            Err(reason) => {
                face.reason = Some(reason);
                stand_in(f, face, boxes)
            }
        });
    }
    // Seen along the pull a face may look too thin to be measured. Finding that out here keeps
    // its shadow off the others, also when the limit ends the work before its turn. The pieces of
    // a curved face were measured one by one, and a piece that looks thin has its neighbours.
    for one in parts.chunks_mut(1).filter(|one| matches!(one, [Part::Exact(_)])) {
        let alone = shade(one, up, &tolerances(STEPS, 1.0), poll)?;
        if alone.spent {
            return Err(Halt::Spent);
        }
        distrust(one, &alone, faces, boxes);
    }
    Ok(parts)
}

/// Replaces each part whose areas don't add up to its face's by a stand-in, and says whether
/// there was one.
fn distrust(parts: &mut [Part], shades: &Shades, faces: &mut [Face], boxes: &[Aabb3]) -> bool {
    let mut any = false;
    for (part, shade) in parts.iter_mut().zip(&shades.parts) {
        let too_far = match part {
            Part::Exact(_) => off,
            Part::Pieces(_) => uncovered,
            Part::Unread { .. } => continue,
        };
        let Some((f, face)) = face_of(part).and_then(|f| Some((f, faces.get_mut(f)?))) else { continue };
        let trusted = match shade {
            Shade::Measured(s) => {
                let sum = total(s);
                sum > 0.0 && face.area.is_some_and(|area| !too_far(sum, area))
            }
            Shade::Unread => false,
            Shade::NotReached => true,
        };
        if !trusted {
            face.reason = Some(Reason::NotCovered);
            *part = stand_in(f, face, boxes);
            any = true;
        }
    }
    any
}

fn total(s: &Shaded) -> f64 {
    s.up + s.down + s.edge_on + s.blocked + s.unsure
}

/// What a face is read as, or why it isn't.
type Read<T> = std::result::Result<std::result::Result<T, Reason>, Halt>;

/// Face `f` as a patch whose outline agrees with its surface and its area, or as pieces that add
/// up to it, and whether it is flat with straight edges only; or why there is none.
fn read_face(body: &Body, f: usize, solid: usize, area: f64, cutter: &mut Cutter, edges: &mut Edges<'_>, poll: &mut Poll<'_>) -> Read<(Part, bool)> {
    let surface = face_surface(body, f);
    if surface.is_some_and(|s| !s.well_formed()) {
        return Ok(Err(Reason::Unreadable));
    }
    let shape = match surface {
        Some(FaceSurface::Plane { normal, point }) => Shape::Plane { normal: normal.vec(), on: point },
        // Which way it faces is found out further down.
        Some(FaceSurface::Cylinder { origin, axis, radius }) => Shape::Cylinder { origin, axis: axis.vec(), radius, outward: 1.0 },
        _ => return Ok(cutter.read(body, f, solid, area, poll)?.map(|part| (part, false))),
    };
    let Some(mut outline) = edges.outline(f, poll)? else { return Ok(Err(Reason::Unreadable)) };
    let shape = match shape {
        Shape::Cylinder { origin, axis, radius, .. } => {
            // Told first, whichever way it faces: finding that out can take long.
            let either = Patch { face: f, solid, shape, rings: outline.rings, error: SAG };
            if off_either_way(&either) {
                return Ok(Err(Reason::NotCovered));
            }
            outline.rings = either.rings;
            let place = match edges.corner_normal(f, &outline) {
                None => {
                    poll.tick(OPEN_STEPS.saturating_mul(u32::try_from(body.face_count()).unwrap_or(u32::MAX)))?;
                    inner_normal(body, f)
                }
                place => place,
            };
            let Some(away) = place.and_then(|[point, normal]| faces_away(origin, axis, point, normal)) else {
                return Ok(Err(Reason::Unreadable));
            };
            Shape::Cylinder { origin, axis, radius, outward: if away { 1.0 } else { -1.0 } }
        }
        flat => flat,
    };
    let patch = Patch { face: f, solid, shape, rings: outline.rings, error: SAG };
    if let Some(reason) = mismatch(&patch, area, outline.gap, poll)? {
        return Ok(Err(reason));
    }
    let flat = matches!(shape, Shape::Plane { .. }) && outline.straight;
    Ok(Ok((Part::Exact(patch), flat)))
}

/// A face opened in the kernel, for [`triangles`]. What the kernel can't tell stays `None`.
struct Opened<'a>(&'a mut dyn TrimmedFace);

impl Trimmed for Opened<'_> {
    fn bounds(&self) -> [[f64; 2]; 2] {
        self.0.uv_bounds()
    }

    fn spans(&mut self, u: f64) -> Option<Vec<[f64; 2]>> {
        self.0.v_spans(u)
    }

    fn read(&self, uv: [f64; 2]) -> Option<Reading> {
        let sample = self.0.sample(uv)?;
        Some(Reading { at: sample.point.into(), normal: sample.normal.into(), scale: sample.jacobian })
    }

    fn line_steps(&self) -> u32 {
        LINE_STEPS
    }
}

/// Cuts the curved faces of a body into flat pieces.
struct Cutter {
    up: Vec3,
    /// How far, in mm, a piece may lie from its face.
    chord: f64,
    /// How far, in degrees, a face may turn over one piece.
    turn: f64,
    /// The pieces that the rest of the body may still take.
    left: usize,
}

impl Cutter {
    /// For the pass whose outlines are the finest.
    fn fine(up: Vec3) -> Cutter {
        Cutter { up, chord: PIECE_CHORD, turn: PIECE_TURN, left: MOST_PIECES_BODY }
    }

    /// For the pass that tells how far off the areas are.
    fn coarse(up: Vec3) -> Cutter {
        Cutter { up, chord: COARSER * PIECE_CHORD, turn: COARSE_TURN, left: MOST_PIECES_BODY }
    }

    /// Face `f`, neither a plane nor a cylinder, as pieces that add up to its area. One that takes
    /// more than are left, or than [`MOST_PIECES`], is unreadable.
    fn read(&mut self, body: &Body, f: usize, solid: usize, area: f64, poll: &mut Poll<'_>) -> Read<Part> {
        let most = MOST_PIECES.min(self.left);
        let found = body.with_trimmed_face(f, |surface| triangles(&mut Opened(surface), self.chord, self.turn.to_radians(), most, poll));
        let Ok(Some(found)) = found else { return Ok(Err(Reason::Unreadable)) };
        let Some(found) = found? else { return Ok(Err(Reason::Unreadable)) };
        // One cut where the face turns over makes two.
        let pieces = patches(f, solid, &found, self.up, self.chord, BACK);
        if pieces.len() > most {
            return Ok(Err(Reason::Unreadable));
        }
        let mut found = 0.0;
        for piece in &pieces {
            // One without an area adds nothing, so that the face comes out uncovered if it matters.
            found += outline_area(piece, poll)?.unwrap_or(0.0);
        }
        if pieces.is_empty() || uncovered(found, area) {
            return Ok(Err(Reason::NotCovered));
        }
        self.left = self.left.saturating_sub(pieces.len());
        Ok(Ok(Part::Pieces(pieces)))
    }
}

/// Whether a round face's outline lies too far off its surface for [`mismatch`], both as a boss
/// and as a hole.
fn off_either_way(patch: &Patch) -> bool {
    outline_offset(patch).is_some_and(|ends| ends.iter().all(|off| off.abs() > BESIDE))
}

/// Why the outline of a patch can't be this face's, if it can't. `area` is the kernel's area, and
/// `gap` says that the outline has a gap.
fn mismatch(patch: &Patch, area: f64, gap: bool, poll: &mut Poll<'_>) -> std::result::Result<Option<Reason>, Halt> {
    let Some([_, outermost]) = outline_offset(patch) else { return Ok(Some(Reason::Unreadable)) };
    // A flat wall is looked up from its outermost corner, a round one from its radius: with that
    // corner further out, what ends at the wall is missed, and with every corner further in, the
    // outline is not this surface's. Corners that lie in the material do no harm while another
    // is on the surface. Imports have such loose edges, 0.008 mm off.
    if outermost.abs() > BESIDE || outline_area(patch, poll)?.is_none_or(|found| off(found, area)) {
        return Ok(Some(Reason::NotCovered));
    }
    Ok(gap.then_some(Reason::Unreadable))
}

/// A point inside face `f` and the normal there, out of the material. It opens the whole body
/// each time, which takes milliseconds on a body of a thousand faces, so
/// [`Edges::corner_normal`] is asked first.
fn inner_normal(body: &Body, f: usize) -> Option<[Vec3; 2]> {
    let found = body.with_trimmed_face(f, |surface| {
        let [[u0, u1], _] = surface.uv_bounds();
        for line in 0..LINES {
            let u = u0 + (u1 - u0) * (line as f64 + 0.5) / LINES as f64;
            if let Some(&[from, to]) = surface.v_spans(u)?.first() {
                let sample = surface.sample([u, from.midpoint(to)])?;
                return Some([sample.point.into(), sample.normal.into()]);
            }
        }
        None
    });
    found.ok().flatten().flatten()
}

/// A face's outline.
struct Outline {
    rings: Vec<Vec<Vec3>>,
    /// Every edge is a straight line.
    straight: bool,
    /// Two edges that follow each other don't meet.
    gap: bool,
}

/// The ring made of a loop's edges, each once and in the loop's order, and whether two that
/// follow each other lie further than `join` apart.
fn closed(runs: Vec<Vec<Vec3>>, join: f64) -> (Vec<Vec3>, bool) {
    let (mut ring, mut gap) = (Vec::new(), false);
    for run in runs {
        // The end of the last edge stands for the start of this one.
        let mut points = run.into_iter();
        if let Some(&end) = ring.last()
            && let Some(start) = points.next()
        {
            gap |= distinct_points(end, start, join);
        }
        ring.extend(points);
    }
    // The first point closes the ring.
    if let (Some(end), Some(&start)) = (ring.pop(), ring.first()) {
        gap |= distinct_points(end, start, join);
    }
    (ring, gap)
}

/// The body's edges as short lines, each read once.
struct Edges<'a> {
    query: Query<'a>,
    /// How far the lines may lie from the edge.
    sag: f64,
    /// The widest gap between two edges that still meet.
    join: f64,
    read: BTreeMap<u32, Option<Vec<Vec3>>>,
}

impl<'a> Edges<'a> {
    fn new(body: &'a Body, sag: f64) -> Edges<'a> {
        let query = Query::of(body);
        let join = query.tolerance().max(SAG);
        Edges { query, sag, join, read: BTreeMap::new() }
    }

    /// The points of edge `e` from its start to its end.
    fn points(&mut self, e: u32, poll: &mut Poll<'_>) -> std::result::Result<Option<&[Vec3]>, Halt> {
        if !self.read.contains_key(&e) {
            poll.tick(1)?;
            let points = self.query.edge_points(e as usize, self.sag).filter(|p| p.len() > 1);
            let points: Option<Vec<Vec3>> = points.map(|points| points.into_iter().map(|(_, p)| p).collect());
            poll.tick(points.as_ref().map_or(0, |p| u32::try_from(p.len()).unwrap_or(u32::MAX)))?;
            self.read.insert(e, points);
        }
        Ok(self.read.get(&e).and_then(Option::as_deref))
    }

    /// A corner of the outline of face `f` and the face's normal there, out of the material;
    /// `None` when the corner lies too far off the surface.
    fn corner_normal(&self, f: usize, outline: &Outline) -> Option<[Vec3; 2]> {
        let corner = *outline.rings.first()?.first()?;
        let uv = self.query.face_uv(f, corner, BESIDE)?;
        Some([corner, self.query.face_normal(f, uv)?])
    }

    /// The outline of face `f`; `None` when it has none or an edge can't be read.
    fn outline(&mut self, f: usize, poll: &mut Poll<'_>) -> std::result::Result<Option<Outline>, Halt> {
        let Some(loops) = self.query.face_loops(f) else { return Ok(None) };
        let mut outline = Outline { rings: Vec::with_capacity(loops.len()), straight: true, gap: false };
        for l in loops {
            // A loop of one vertex bounds nothing.
            let TopoLoop::Edges(uses) = l else { continue };
            let mut runs = Vec::with_capacity(uses.len());
            for (e, forward) in uses {
                outline.straight &= self.query.edge_is_line(e as usize);
                let Some(points) = self.points(e, poll)? else { return Ok(None) };
                let mut points = points.to_vec();
                if !forward {
                    points.reverse();
                }
                runs.push(points);
            }
            let (ring, gap) = closed(runs, self.join);
            outline.gap |= gap;
            outline.rings.push(ring);
        }
        Ok((!outline.rings.is_empty()).then_some(outline))
    }
}

/// The areas of a face that was measured, scaled to add up to `area`: undercut, unchecked and
/// the free ones on side A, side B and straight.
fn scaled(s: &Shaded, area: f64) -> [f64; 5] {
    if s.whole {
        return [area, 0.0, 0.0, 0.0, 0.0];
    }
    let unsure = if s.unsure > ROUNDING * total(s) { s.unsure } else { 0.0 };
    let groups = [s.blocked, unsure, s.up, s.down, s.edge_on];
    if groups.iter().filter(|g| **g > 0.0).count() == 1 {
        return groups.map(|g| if g > 0.0 { area } else { 0.0 });
    }
    let sum: f64 = groups.iter().sum();
    groups.map(|g| g / sum * area)
}

/// The entry of a face that was measured.
fn judged(s: &Shaded, area: f64, faces: &[Face], face: &Face) -> FaceUndercut {
    let groups = scaled(s, area);
    let [undercut, unchecked, side_a, side_b, straight] = groups;
    let all_flat = face.flat && s.blocked_by.iter().all(|&b| faces.get(b).is_some_and(|f| f.flat));
    // All of it one thing: its area is the kernel's own. A wall that was looked at in steps may
    // hold something else between two of them. The pieces of a curved face only come close to it.
    let exact = !face.curved && s.level && (all_flat || groups.contains(&area));
    let blocked = undercut > 0.0;
    FaceUndercut {
        side_a,
        side_b,
        straight,
        undercut,
        unchecked,
        area: Some(area),
        reason: (unchecked > 0.0).then_some(Reason::BehindUnchecked),
        approximate: !exact,
        error: exact.then_some(0.0),
        at: s.at.filter(|_| blocked).map(Into::into),
        blocked_by: if blocked { s.blocked_by.clone() } else { Vec::new() },
        free_tolerance: FREE * s.error + s.lean,
        ..FaceUndercut::default()
    }
}

/// Gives an approximate face its error. An undercut no larger than that is only a possible one.
fn weigh(entry: &mut FaceUndercut, error: f64) {
    entry.error = Some(error);
    if entry.undercut <= error {
        entry.possible += std::mem::take(&mut entry.undercut);
    }
}

/// An undercut that is a small part of a curved face is only a possible one, whatever its error:
/// its pieces lie a little beside the face. The error itself isn't told: where the face turns over
/// it goes by how the pieces happen to lie there, which a coarser pass doesn't show. In a round
/// cavity it came out 2 mm² where 14 of 1,005 were missing.
fn doubt(entry: &mut FaceUndercut) {
    if entry.approximate {
        entry.error = None;
    }
    if entry.area.is_some_and(|area| entry.undercut < TOO_SMALL * area) {
        entry.possible += std::mem::take(&mut entry.undercut);
    }
}

/// Measures the body again with coarser outlines and pieces, and gives every approximate face the
/// difference as its error. `false` when the limit ran out: then no error is known.
///
/// A curved face may be too small for the coarser pieces. In that pass its box stands for it, and
/// nothing is learned there of the face, nor of those that have it near in either pass: they keep
/// what the finer pass found, and their error stays unknown.
fn estimate(
    body: &Body,
    parts: &[Part],
    fine: &[Shade],
    faces: &[Face],
    boxes: &[Aabb3],
    up: Vec3,
    found: &mut [FaceUndercut],
    poll: &mut Poll<'_>,
) -> Result<bool> {
    let (shades, lost) = match coarser(body, parts, faces, boxes, up, poll) {
        Ok((shades, lost)) if !shades.spent => (shades, lost),
        Ok(_) | Err(Halt::Spent) => return Ok(false),
        Err(Halt::Stopped) => return Err(stop()),
    };
    let by_a_lost_one = |shade: &Shade| matches!(shade, Shade::Measured(s) if s.near.iter().any(|f| lost.contains(f)));
    for ((part, shade), fine) in parts.iter().zip(&shades.parts).zip(fine) {
        let Some(f) = face_of(part) else { continue };
        if lost.contains(&f) || by_a_lost_one(shade) || by_a_lost_one(fine) {
            continue;
        }
        if let Some(entry) = found.get_mut(f).filter(|entry| entry.approximate) {
            settle(entry, shade);
        }
    }
    Ok(true)
}

/// Gives an approximate face its error, from what the coarser pass found of it. A face with no
/// undercut is only free when the coarser pass could measure it, and wholly free only when both
/// passes say so. What only the coarser one finds stuck is a possible undercut.
fn settle(entry: &mut FaceUndercut, shade: &Shade) {
    let coarse = match (shade, entry.area) {
        (Shade::Measured(s), Some(area)) if total(s) > 0.0 => Some((s, scaled(s, area))),
        _ => None,
    };
    // With another part of the face unknown, the undercut areas can't be compared, and no error
    // is known.
    let same = |unchecked: f64| (unchecked - entry.unchecked).abs() <= AREA_FLOOR;
    match coarse.map(|(s, [undercut, unchecked, ..])| (s, undercut, same(unchecked))) {
        Some((s, undercut, same)) if undercut > 0.0 && !(entry.undercut > 0.0) && (same || entry.unchecked > 0.0) => {
            let free = entry.side_a + entry.side_b + entry.straight;
            let possible = undercut.min(free);
            if possible > 0.0 {
                let left = 1.0 - possible / free;
                for group in [&mut entry.side_a, &mut entry.side_b, &mut entry.straight] {
                    *group *= left;
                }
                entry.possible = possible;
                entry.at = s.at.map(Into::into);
                entry.blocked_by.clone_from(&s.blocked_by);
            }
            entry.error = same.then_some(possible);
        }
        Some((_, undercut, true)) => weigh(entry, (undercut - entry.undercut).abs()),
        // Told as partly unchecked or undercut already: only its error stays unknown.
        Some(_) if entry.undercut > 0.0 || entry.unchecked > 0.0 => {}
        // Nothing says how far off "free" is here.
        _ if !(entry.undercut > 0.0) => {
            *entry = FaceUndercut {
                unchecked: entry.area.unwrap_or(0.0),
                area: entry.area,
                reason: Some(Reason::NotCovered),
                approximate: true,
                ..FaceUndercut::default()
            };
        }
        _ => {}
    }
}

/// The body measured with coarser outlines and pieces, and the curved faces that a box stands for
/// there because the coarser pieces can't.
fn coarser(
    body: &Body,
    parts: &[Part],
    faces: &[Face],
    boxes: &[Aabb3],
    up: Vec3,
    poll: &mut Poll<'_>,
) -> std::result::Result<(Shades, BTreeSet<usize>), Halt> {
    let sag = COARSER * SAG;
    let mut edges = Edges::new(body, sag);
    let mut coarse = Vec::with_capacity(parts.len());
    let mut cutter = Cutter::coarse(up);
    let mut lost = BTreeSet::new();
    for part in parts {
        poll.tick(1)?;
        coarse.push(match part {
            Part::Exact(patch) => match (edges.outline(patch.face, poll)?, faces.get(patch.face)) {
                (None, Some(face)) => stand_in(patch.face, face, boxes),
                (Some(outline), _) => Part::Exact(Patch { rings: outline.rings, error: sag, ..patch.clone() }),
                (None, None) => part.clone(),
            },
            Part::Pieces(_) => {
                let found = face_of(part).and_then(|f| Some((f, faces.get(f)?)));
                let Some((f, face, area)) = found.and_then(|(f, face)| Some((f, face, face.area?))) else {
                    coarse.push(part.clone());
                    continue;
                };
                cutter.read(body, f, face.solid, area, poll)?.unwrap_or_else(|_| {
                    lost.insert(f);
                    stand_in(f, face, boxes)
                })
            }
            Part::Unread { .. } => part.clone(),
        });
    }
    Ok((shade(&coarse, up, &tolerances(COARSE_STEPS, COARSER), poll)?, lost))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A flat face of solid 0 with these corners, the first of them in its plane.
    fn flat(face: usize, normal: Vec3, corners: &[Vec3]) -> Patch {
        let on = corners.first().copied().unwrap_or_default();
        Patch { face, solid: 0, shape: Shape::Plane { normal, on }, rings: vec![corners.to_vec()], error: SAG }
    }

    /// The wall x = 10, y 0..30, z 10..20, with its last corner at `x`.
    fn wall(x: f64) -> Patch {
        flat(0, Vec3::X, &[v(10.0, 0.0, 10.0), v(10.0, 30.0, 10.0), v(10.0, 30.0, 20.0), v(x, 0.0, 20.0)])
    }

    fn told(patch: &Patch, area: f64, gap: bool) -> Option<Reason> {
        let stopped = || false;
        mismatch(patch, area, gap, &mut Poll::new(&stopped, None)).ok().flatten()
    }

    /// The whole body is opened to see which way a round face faces, unless it is refused anyway.
    #[test]
    fn a_round_outline_off_its_surface_is_told_whichever_way_it_faces() {
        // Around the axis Z at these distances, on a surface of radius 10.
        let round = |far: [f64; 2]| {
            let corner = |i: usize| v(far[i % 2] * [1.0, 0.0, -1.0, 0.0][i], far[i % 2] * [0.0, 1.0, 0.0, -1.0][i], 5.0);
            let shape = Shape::Cylinder { origin: v(0.0, 0.0, 0.0), axis: Vec3::Z, radius: 10.0, outward: 1.0 };
            Patch { face: 0, solid: 0, shape, rings: vec![(0..4).map(corner).collect()], error: SAG }
        };
        for (far, off) in [
            ([10.0, 10.0], false),
            ([10.01, 10.01], true),
            ([9.99, 9.99], true),
            ([9.99, 10.01], true),
            ([10.0, 10.01], false),
            ([9.99, 10.0], false),
        ] {
            let patch = round(far);
            assert_eq!(off_either_way(&patch), off, "{far:?}");
            // Refused only where both ways would be.
            let refused = |outward: f64| {
                let Shape::Cylinder { origin, axis, radius, .. } = patch.shape else { panic!("no cylinder") };
                outline_offset(&Patch { shape: Shape::Cylinder { origin, axis, radius, outward }, ..patch.clone() }).unwrap()[1].abs() > BESIDE
            };
            assert_eq!(refused(1.0) && refused(-1.0), off, "{far:?}");
        }
    }

    /// Side A 9 and 1 unchecked, against what the coarser pass finds.
    #[test]
    fn a_partly_unchecked_face_is_settled_too() {
        let shaded = |up: f64, blocked: f64, unsure: f64| {
            let blocked_by = if blocked > 0.0 { vec![3] } else { Vec::new() };
            let at = (blocked > 0.0).then(|| v(1.0, 2.0, 3.0));
            Shade::Measured(Shaded {
                up,
                down: 0.0,
                edge_on: 0.0,
                blocked,
                unsure,
                whole: false,
                level: false,
                lean: 0.0,
                at,
                blocked_by,
                near: Vec::new(),
                error: SAG,
            })
        };
        let settled = |shade: &Shade| {
            let mut entry = FaceUndercut {
                side_a: 9.0,
                unchecked: 1.0,
                area: Some(10.0),
                reason: Some(Reason::BehindUnchecked),
                approximate: true,
                ..FaceUndercut::default()
            };
            settle(&mut entry, shade);
            (entry.side_a, entry.possible, entry.unchecked, entry.error, entry.reason)
        };
        let behind = Some(Reason::BehindUnchecked);
        assert_eq!(settled(&shaded(9.0, 0.0, 1.0)), (9.0, 0.0, 1.0, Some(0.0), behind));
        // The unchecked part differs: no error is known, and what is stuck is still told.
        assert_eq!(settled(&shaded(8.0, 0.0, 2.0)), (9.0, 0.0, 1.0, None, behind));
        assert_eq!(settled(&shaded(6.0, 2.0, 2.0)), (7.0, 2.0, 1.0, None, behind));
        // It can't be measured at all.
        assert_eq!(settled(&Shade::Unread), (0.0, 0.0, 10.0, None, Some(Reason::NotCovered)));
    }

    /// A wall is looked up from its outermost corner. With one corner at x = 11 a roof that ends
    /// at 10.5 is missed, and all 300 mm² of a stuck wall read as free.
    #[test]
    fn one_corner_out_of_its_plane_is_enough() {
        let level = |face: usize, z: f64, up: f64| flat(face, Vec3::Z * up, &[v(10.0, 0.0, z), v(10.5, 0.0, z), v(10.5, 30.0, z), v(10.0, 30.0, z)]);
        let stuck = |x: f64| {
            let parts = [wall(x), level(1, 20.0, -1.0), level(2, 10.0, 1.0)].map(Part::Exact);
            let stopped = || false;
            let shades = shade(&parts, Vec3::Z, &tolerances(STEPS, 1.0), &mut Poll::new(&stopped, None));
            match shades.map(|s| s.parts.into_iter().next()) {
                Ok(Some(Shade::Measured(s))) => s.blocked,
                other => panic!("{other:?}"),
            }
        };
        assert!((stuck(10.0) - 300.0).abs() < 1e-6 && stuck(11.0) == 0.0);

        // The outline's area is 300 wherever that corner lies.
        assert_eq!(told(&wall(10.0), 300.0, false), None);
        assert_eq!(told(&wall(11.0), 300.0, false), Some(Reason::NotCovered));
        // Up to 0.002 out; inwards one corner may lie anywhere, but not all of them.
        assert_eq!(told(&wall(10.0019), 300.0, false), None);
        assert_eq!(told(&wall(10.0021), 300.0, false), Some(Reason::NotCovered));
        assert_eq!(told(&wall(9.0), 300.0, false), None);
        let mut inside = wall(9.9);
        inside.rings.iter_mut().flatten().for_each(|p| p.x = 9.9);
        assert_eq!(told(&inside, 300.0, false), Some(Reason::NotCovered));
    }

    #[test]
    fn an_outline_with_a_gap_is_unreadable() {
        // Its area and its corners are right: the gap alone tells. A wrong area is told first.
        assert_eq!(told(&wall(10.0), 300.0, true), Some(Reason::Unreadable));
        assert_eq!(told(&wall(10.0), 310.0, true), Some(Reason::NotCovered));

        // A triangle of three edges, the second starting a little off the first's end: up to 0.001 they meet.
        let [a, b, c] = [v(0.0, 0.0, 0.0), v(4.0, 0.0, 0.0), v(0.0, 3.0, 0.0)];
        for (gap, wide) in [(0.0, false), (0.0009, false), (0.0011, true)] {
            let start = b + Vec3::Y * gap;
            assert_eq!(closed(vec![vec![a, b], vec![start, c], vec![c, a]], SAG), (vec![a, b, c], wide));
            // The same gap where the loop closes.
            assert_eq!(closed(vec![vec![start, c], vec![c, a], vec![a, b]], SAG), (vec![start, c, a], wide));
        }
        // One edge that ends where it starts.
        assert_eq!(closed(vec![vec![a, b, c, a]], SAG), (vec![a, b, c], false));
    }

    #[test]
    fn an_undercut_within_its_error_is_only_possible() {
        let entry = |undercut: f64| FaceUndercut {
            undercut,
            side_a: 5.0,
            approximate: true,
            at: Some([1.0, 2.0, 3.0]),
            blocked_by: vec![4, 7],
            ..FaceUndercut::default()
        };
        for (undercut, possible) in [(0.2, true), (0.3, true), (0.300_001, false), (0.0, false)] {
            let mut got = entry(undercut);
            weigh(&mut got, 0.3);
            let (real, maybe) = if possible { (0.0, undercut) } else { (undercut, 0.0) };
            assert_eq!(got, FaceUndercut { undercut: real, possible: maybe, error: Some(0.3), ..entry(undercut) });
        }
        // What was possible before stays so. Both are told by the one place and the same faces.
        let before = || FaceUndercut { possible: 1.0, ..entry(0.25) };
        let mut got = before();
        weigh(&mut got, 0.3);
        assert_eq!(got, FaceUndercut { undercut: 0.0, possible: 1.25, error: Some(0.3), ..before() });
    }

    /// What the two passes said of one face of 10 mm²: free on side A over `free`, the rest
    /// blocked by face 3 or unsure.
    fn shaded(free: f64, blocked: f64, unsure: f64) -> Shaded {
        Shaded {
            up: free,
            down: 0.0,
            edge_on: 0.0,
            blocked,
            unsure,
            level: false,
            lean: 0.0,
            whole: false,
            at: (blocked > 0.0).then(|| v(1.0, 2.0, 3.0)),
            blocked_by: if blocked > 0.0 { vec![3] } else { Vec::new() },
            near: Vec::new(),
            error: SAG,
        }
    }

    /// A face of solid 0 with this area, neither flat nor curved.
    fn some_face(area: f64) -> Face {
        Face { area: Some(area), solid: 0, sealed: false, flat: false, curved: false, reason: None }
    }

    fn free_but_approximate() -> FaceUndercut {
        FaceUndercut { side_a: 6.0, straight: 4.0, area: Some(10.0), approximate: true, ..FaceUndercut::default() }
    }

    #[test]
    fn an_undercut_that_only_the_coarser_pass_finds_is_possible() {
        let mut got = free_but_approximate();
        settle(&mut got, &Shade::Measured(shaded(5.0, 5.0, 0.0)));
        // 5 of the 10 free mm², taken from both groups alike.
        let want = FaceUndercut {
            side_a: 3.0,
            straight: 2.0,
            possible: 5.0,
            error: Some(5.0),
            at: Some([1.0, 2.0, 3.0]),
            blocked_by: vec![3],
            ..free_but_approximate()
        };
        assert_eq!(got, want);

        // No more than is free: 1 of 10, the rest unchecked in both passes.
        let part = || FaceUndercut {
            side_a: 1.0,
            unchecked: 9.0,
            reason: Some(Reason::BehindUnchecked),
            ..FaceUndercut { straight: 0.0, ..free_but_approximate() }
        };
        let mut got = part();
        settle(&mut got, &Shade::Measured(shaded(0.0, 1.005, 8.995)));
        assert_eq!(got, FaceUndercut { side_a: 0.0, possible: 1.0, error: Some(1.0), at: Some([1.0, 2.0, 3.0]), blocked_by: vec![3], ..part() });
    }

    #[test]
    fn a_free_face_whose_error_cannot_be_told_is_unchecked() {
        // The coarser pass couldn't read it, didn't know part of it, or found it free too.
        for (shade, known) in [
            (Shade::Unread, false),
            (Shade::Measured(shaded(8.0, 0.0, 2.0)), false),
            (Shade::Measured(shaded(0.0, 0.0, 0.0)), false),
            (Shade::Measured(shaded(10.0, 0.0, 0.0)), true),
        ] {
            let mut got = free_but_approximate();
            settle(&mut got, &shade);
            let want = if known {
                FaceUndercut { error: Some(0.0), ..free_but_approximate() }
            } else {
                FaceUndercut { side_a: 0.0, straight: 0.0, unchecked: 10.0, reason: Some(Reason::NotCovered), ..free_but_approximate() }
            };
            assert_eq!(got, want, "{shade:?}");
        }
        // One with an undercut keeps it, its error unknown.
        let stuck = || FaceUndercut { side_a: 0.0, undercut: 6.0, ..free_but_approximate() };
        let mut got = stuck();
        settle(&mut got, &Shade::Unread);
        assert_eq!(got, stuck());
    }

    /// A face stuck all over is exact, but not when that was found by looking here and there.
    #[test]
    fn a_wall_read_in_steps_is_never_exact() {
        for (level, whole, blocked) in [(true, true, 10.0), (false, true, 10.0), (true, false, 0.0), (false, false, 0.0)] {
            let s = Shaded { level, whole, ..shaded(10.0 - blocked, blocked, 0.0) };
            let got = judged(&s, 10.0, &[], &some_face(10.0));
            assert_eq!((got.approximate, got.error), (!level, level.then_some(0.0)));
            // One in pieces never is.
            let got = judged(&s, 10.0, &[], &Face { curved: true, ..some_face(10.0) });
            assert_eq!((got.approximate, got.error), (true, None));
        }
    }

    /// The pieces of a curved face lie a little beside it, so under 1% of it may be their error.
    #[test]
    fn a_tiny_undercut_on_a_curved_face_is_only_possible() {
        let entry = |undercut: f64| FaceUndercut {
            undercut,
            side_a: 100.0 - undercut,
            area: Some(100.0),
            approximate: true,
            at: Some([1.0, 2.0, 3.0]),
            blocked_by: vec![4],
            ..FaceUndercut::default()
        };
        for (undercut, want) in [(0.5, [0.0, 0.5]), (0.999, [0.0, 0.999]), (1.0, [1.0, 0.0]), (2.0, [2.0, 0.0])] {
            let mut got = entry(undercut);
            weigh(&mut got, 0.1);
            assert_eq!([got.undercut, got.possible], [undercut, 0.0]);
            doubt(&mut got);
            assert_eq!(got, FaceUndercut { undercut: want[0], possible: want[1], error: None, ..entry(undercut) });
        }
        // With an error larger than it, it was possible already.
        let mut got = entry(2.0);
        weigh(&mut got, 3.0);
        doubt(&mut got);
        assert_eq!([got.undercut, got.possible], [0.0, 2.0]);
    }

    /// All curved faces of a body share one count of pieces, and one that is over it isn't read.
    #[test]
    fn the_pieces_of_a_body_are_counted_together() -> Result<()> {
        let ball = solidcraft_kernel::sphere(v(0.0, 0.0, 0.0), 10.0)?;
        let area = 400.0 * std::f64::consts::PI;
        let stopped = || false;
        let read = |cutter: &mut Cutter| match cutter.read(&ball, 0, 0, area, &mut Poll::new(&stopped, None)) {
            Ok(Ok(Part::Pieces(pieces))) => Ok(pieces.len()),
            Ok(Err(reason)) => Err(reason),
            other => panic!("{other:?}"),
        };
        let mut cutter = Cutter::fine(Vec3::Z);
        let one = read(&mut cutter).unwrap_or_default();
        assert!(one > 0 && cutter.left == MOST_PIECES_BODY - one);
        // Room for two, and a little more: those too narrow to keep are counted before they go.
        cutter.left = 2 * one + 500;
        assert_eq!([read(&mut cutter), read(&mut cutter), read(&mut cutter)], [Ok(one), Ok(one), Err(Reason::Unreadable)]);
        assert_eq!(cutter.left, 500);
        // Those cut where the ball turns over are more than its triangles, 4,096.
        let mut cutter = Cutter { left: 4096, ..Cutter::fine(Vec3::new(1.0, 2.0, 3.0)) };
        assert_eq!((read(&mut cutter), cutter.left), (Err(Reason::Unreadable), 4096));
        // Pieces that don't add up to the face are not taken, in either pass.
        for mut cutter in [Cutter::fine(Vec3::Z), Cutter::coarse(Vec3::Z)] {
            let off = cutter.read(&ball, 0, 0, 1.05 * area, &mut Poll::new(&stopped, None));
            assert!(matches!(off, Ok(Err(Reason::NotCovered))));
            // They leave as much room for the others as before.
            assert_eq!(cutter.left, MOST_PIECES_BODY);
        }
        Ok(())
    }

    #[test]
    fn pieces_that_do_not_add_up_are_told() {
        for (found, told) in [(100.0, false), (98.1, false), (97.9, true), (101.9, false), (102.1, true), (0.0, true), (f64::NAN, true)] {
            assert_eq!(uncovered(found, 100.0), told, "{found}");
        }
    }

    /// A roof whose areas, seen along the pull, are half of the kernel's: nothing it covers is
    /// free, or blocked by it.
    #[test]
    fn a_face_that_does_not_add_up_is_not_covered_nor_what_lies_behind_it() {
        let level = |face: usize, z: f64, up: f64, x: f64| flat(face, Vec3::Z * up, &[v(0.0, 0.0, z), v(x, 0.0, z), v(x, 10.0, z), v(0.0, 10.0, z)]);
        let face = |area: f64| Face { flat: true, ..some_face(area) };
        // The floor 10 × 10, the roof 4 × 10 over it.
        let mut parts = [level(0, 0.0, 1.0, 10.0), level(1, 5.0, -1.0, 4.0)].map(Part::Exact);
        let mut faces = [face(100.0), face(80.0)];
        let boxes = [0.0, 5.0].map(|z| Aabb3 { min: v(0.0, 0.0, z), max: v(if z > 0.0 { 4.0 } else { 10.0 }, 10.0, z) });
        let stopped = || false;
        let look = |parts: &[Part]| shade(parts, Vec3::Z, &tolerances(STEPS, 1.0), &mut Poll::new(&stopped, None)).ok();
        let Some(shades) = look(&parts) else { panic!("it was stopped") };
        assert!(distrust(&mut parts, &shades, &mut faces, &boxes));
        assert!(matches!(parts, [Part::Exact(_), Part::Unread { face: 1, .. }]));
        let roof = unmeasured(&faces[1], Reason::Unreadable);
        assert_eq!((roof.unchecked, roof.reason), (80.0, Some(Reason::NotCovered)));

        let Some(shades) = look(&parts) else { panic!("it was stopped") };
        assert!(!distrust(&mut parts, &shades, &mut faces, &boxes));
        let [Shade::Measured(floor), Shade::Unread] = &shades.parts[..] else { panic!("{shades:?}") };
        let floor = judged(floor, 100.0, &faces, &faces[0]);
        assert!((floor.unchecked - 40.0).abs() < 1e-9 && (floor.side_a - 60.0).abs() < 1e-9 && floor.undercut == 0.0);
        assert_eq!(floor.reason, Some(Reason::BehindUnchecked));
    }

    /// The same for a curved face, whose pieces may be further off: by 2% of its area.
    #[test]
    fn pieces_that_do_not_add_up_when_shaded_are_not_trusted() {
        let level = |face: usize, z: f64, up: f64, x: f64| flat(face, Vec3::Z * up, &[v(0.0, 0.0, z), v(x, 0.0, z), v(x, 10.0, z), v(0.0, 10.0, z)]);
        let roof = || {
            let shape = Shape::Piece { normal: Vec3::Z * -1.0, faces: Vec3::Z * -1.0 };
            Part::Pieces(vec![Patch { shape, error: PIECE_CHORD, ..level(1, 5.0, -1.0, 4.0) }])
        };
        let boxes = [0.0, 5.0].map(|z| Aabb3 { min: v(0.0, 0.0, z), max: v(if z > 0.0 { 4.0 } else { 10.0 }, 10.0, z) });
        let stopped = || false;
        let look = |parts: &[Part]| shade(parts, Vec3::Z, &tolerances(STEPS, 1.0), &mut Poll::new(&stopped, None)).ok();
        // The pieces hold 4 × 10.
        for (area, trusted) in [(40.5, true), (39.5, true), (41.0, false), (39.0, false)] {
            let mut parts = [Part::Exact(level(0, 0.0, 1.0, 10.0)), roof()];
            let mut faces = [some_face(100.0), Face { curved: true, ..some_face(area) }];
            let Some(shades) = look(&parts) else { panic!("it was stopped") };
            assert_eq!(distrust(&mut parts, &shades, &mut faces, &boxes), !trusted, "{area}");
            let Some(shades) = look(&parts) else { panic!("it was stopped") };
            let [Shade::Measured(floor), shaded] = &shades.parts[..] else { panic!("{shades:?}") };
            let floor = judged(floor, 100.0, &faces, &faces[0]);
            let (stuck, unknown) = if trusted { (40.0, 0.0) } else { (0.0, 40.0) };
            assert!((floor.undercut - stuck).abs() < 1e-9 && (floor.unchecked - unknown).abs() < 1e-9, "{area}: {floor:?}");
            assert_eq!(floor.reason, (!trusted).then_some(Reason::BehindUnchecked));
            assert_eq!((faces[1].reason, matches!(shaded, Shade::Unread)), ((!trusted).then_some(Reason::NotCovered), !trusted));
        }
    }

    /// A face without an area is one the kernel can't read, whatever else ended the check.
    #[test]
    fn a_face_of_unknown_area_stays_unreadable() {
        for sealed in [false, true] {
            let face = |area: Option<f64>| Face { area, solid: 0, sealed, flat: false, curved: false, reason: None };
            let unknown = unmeasured(&face(None), Reason::WorkLimit);
            assert_eq!((unknown.reason, unknown.area, unknown.error), (Some(Reason::Unreadable), None, None));
            let known = unmeasured(&face(Some(2.0)), Reason::WorkLimit);
            assert_eq!(known.reason, (!sealed).then_some(Reason::WorkLimit));
            assert_eq!([known.sealed, known.unchecked], if sealed { [2.0, 0.0] } else { [0.0, 2.0] });
        }
    }

    /// An outline's area may be off by a thousandth of the face's and 0.01 mm² together.
    #[test]
    fn an_area_further_off_than_the_limit_is_told() {
        // 0.1 + 0.01 of 100, 1 + 0.01 of 1000, and next to nothing of a tiny face.
        for (area, limit) in [(100.0, 0.11), (1000.0, 1.01), (1e-3, 0.010_001)] {
            for side in [1.0, -1.0] {
                assert!(!off(area + side * (limit - 1e-6), area), "{area}");
                assert!(off(area + side * (limit + 1e-6), area), "{area}");
            }
        }
        assert!(off(f64::NAN, 100.0) && off(100.0, f64::NAN) && off(f64::INFINITY, 100.0));
    }
}
