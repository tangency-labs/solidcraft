//! The open faces of a shell that are pieces of one surface, joined into one face where a
//! wall's offset ends on that surface (solidcraft#33991).
//!
//! Not upstream. A wall that runs smoothly into an open face, and whose offset run straight on
//! crosses that face's surface a way in, ends on the open face there (`reach/opening.rs`). The
//! wall's offset is mated to the one open face beside it, so that face has to reach the
//! crossing. A dome split at some height into a band and a cap does not: the band ends at the
//! split, the crossing lies on the cap, and the wall was cut off square where the band begins,
//! without a word. A dome split upright into two halves was refused: each half ends at the
//! split, and the wall's offset runs past it. The same dome in one piece kept its rim.
//!
//! An edge between two open faces on one surface bounds nothing in the cavity: both faces are
//! copied where they are, and neither has a wall behind it. So the two are joined on the
//! private copy the cavity is made from, and the split dome is the whole one. The body the
//! cavity is taken from keeps its split, so the faces of the result are the input's.
//!
//! The rule: where a wall's offset is certified to cross the surface of the open face beside it
//! ([`opening_crossing`]), the open faces on that surface that follow each other edge to edge are
//! joined. The joined copy stands only where the open faces then hold the crossings ([`improves`]):
//! otherwise the faces stay as they were. It is decided from the input's geometry, before
//! anything is offset.
//!
//! A shell refused with the pieces joined is made again with them apart
//! (`shell_brep_simple_reporting`).
//!
//! A sphere read back from a record can end a rounding short of its poles (at 89.99999999999997
//! degrees). Two pieces of a dome split through or near the pole are not merged on it, though they
//! are on the exact sphere. Where a wall still lacks its crossing, the pieces are given the exact
//! sphere and tried once more, last (solidcraft#36820), where the kernel says so
//! ([`crate::kernel::WholeRims`]): a shell refused with that join is made again without it, as it
//! was before.
//!
//! Where only some pieces of the dome are open, they keep their part of the rim as it ends at the
//! splits ([`Held::BySplits`]), all of them or none ([`kept_to_splits`]). A try at the shell that
//! holds every rim without that comes first, and is made as it was before
//! ([`SplitRim::Unneeded`]). Where a shell of the dome as it lies is refused, its pieces are placed
//! about the wall's axis too ([`place`]), as pieces that are joined are.
//!
//! Bounds: no recursion; each open face belongs to at most one group of pieces that is tried,
//! and a group is tried on the surface of each of its pieces at most once, and on the whole
//! sphere at most once.

use std::collections::{BTreeMap, BTreeSet};

use super::p2::{cone_equation, inset_surface};
use super::reach::{opening_crossing, smooth_openings, Held};
use crate::error::offset::{OffsetFailure, Unsoundness};
use crate::error::{ignored, Failure, Result, SolidError};
use crate::kernel::{Kernel, SplitRim};
use crate::math::Vec3;
use crate::offset::offset_geometry_creation::OffsetGeometryCreation;
use crate::offset::shell_seams::{sphere_about, turn_on_copy};
use crate::query::face::p1::surface_comparison_extent;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{sphere_placed, turn_seam};
use crate::topology::brep::{p1 as bp1, p5};
use crate::topology::trimming_tools::check_face;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::open_splits";

/// How many times the body's tolerance an edge of the copy may grow to in a join: the trims
/// made again on the joined surface can lie a little farther from a rim than those before.
const GROWTH: f64 = 10.0;

/// What a shell does with open faces that are pieces of one surface.
#[derive(Clone, Copy)]
pub(super) enum OpenSplits<'a> {
    /// Makes them one face where a wall ends on their surface ([`join`]).
    Joined,
    /// Makes the cavity of this body, the input with the pieces already one face and its seams turned
    /// clear after that, and of its open faces. The body the cavity is taken from is the input
    /// (solidcraft#46240).
    Of(&'a Brep, &'a [FaceId]),
    /// Takes them as they were picked.
    Apart,
    /// As [`Self::Joined`], the body completed first past the open faces its hollow does not reach
    /// ([`super::closed_short`]).
    Completed,
}

/// An edge between two open faces on one surface, and the two faces.
type Split = (EdgeId, [FaceId; 2]);

/// Open faces, each with how it holds a crossing, and the walls of those crossings.
type HeldCrossings = (Vec<(FaceId, Held)>, Vec<FaceId>);

/// A wall whose offset is certified to cross the surface of an open face beside it.
struct Met {
    open: FaceId,
    wall: FaceId,
    /// Whether the open face holds the strip up to the crossing.
    held: bool,
}

/// Joins the faces of `open` (the faces an inward shell of `source` with the wall `wall` > 0
/// keeps open) that the module's rule makes one, in `source`, and takes the faces that went out
/// of `open`. Whether any did.
///
/// # Errors
///
/// Those of listing `source`'s edges and copying it, of the tangency test and of the surfaces'
/// comparison; a cancellation, or an unported step, of a join, whose other failures leave the
/// faces as they were; [`not_kept`] where the joined face's own seam parts it again, in a dome that
/// goes on closed, and the kernel has another way to make the shell ([`SplitRim::Unneeded`]).
pub(super) fn join(
    k: &mut Kernel,
    source: &mut Brep,
    open: &mut Vec<FaceId>,
    wall: f64,
) -> Result<bool> {
    if splits(k, source, open)?.is_empty() {
        return Ok(false);
    }
    let mut tried: BTreeSet<FaceId> = BTreeSet::new();
    let mut changed = false;
    let before = crossings(k, source, open, wall)?;
    for met in &before {
        k.check_cancelled(OP)?;
        // a face tried with another wall or another piece is not tried again
        if tried.contains(&met.open) {
            continue;
        }
        let (pieces, edges) = piece(&splits(k, source, open)?, met.open);
        tried.extend(&pieces);
        if edges.is_empty() {
            continue;
        }
        let axis = source
            .face(met.wall)?
            .surface
            .as_ref()
            .and_then(cone_equation)
            .map(|cone| cone.axis);
        // the pieces are joined on the surface of one of them, and which one decides where the
        // joined face's seam runs: another's is tried while a wall still lacks its crossing, so
        // the order the pieces were picked in decides nothing. Last, where rims are kept up to
        // their splits, the seam goes to a split (solidcraft#46125)
        let others = pieces.iter().copied().filter(|&f| f != met.open);
        let mut best: Option<(usize, Brep, Vec<FaceId>, bool)> = None;
        let own: Vec<FaceId> = std::iter::once(met.open).chain(others).collect();
        let usual = own.iter().map(|&on| (on, false)).chain([(met.open, true)]);
        let at_a_split = usual.clone().filter(|_| k.split_rims.taken());
        let tries: Vec<((FaceId, bool), bool)> = usual
            .map(|at| (at, false))
            .chain(at_a_split.map(|at| (at, true)))
            .collect();
        let exact = k.whole_rims.taken() && !lacking(&before, &pieces).is_empty();
        for ((on, whole), to_split) in tries {
            k.check_cancelled(OP)?;
            // where the pieces hold every crossing apart, nothing asks for the exact sphere
            if whole && !exact {
                continue;
            }
            let mut trial = source.clone_standing_for_self_keeping_definitions()?;
            let made = joined(k, &mut trial, open, on, whole, axis, to_split);
            if !ignored(made)?.unwrap_or(false) {
                continue;
            }
            let now: Vec<FaceId> = open
                .iter()
                .copied()
                .filter(|&f| trial.face(f).is_ok())
                .collect();
            // (solidcraft#46125) a seam turned into the joined face of a dome that goes on closed
            // parts it again, and the part past the seam is in no list of open faces
            let gone = open.len() - now.len();
            let parted = trial.face_list().len() + gone > source.face_list().len();
            if parted && k.split_rims.taken() {
                continue;
            }
            let after = crossings(k, &mut trial, &now, wall)?;
            if !improves(&before, &after, &pieces) {
                continue;
            }
            let lack = lacking(&after, &pieces).len();
            if to_split && lack > 0 {
                continue;
            }
            if best.as_ref().is_none_or(|&(least, ..)| lack < least) {
                if whole {
                    k.whole_rims.note();
                }
                best = Some((lack, trial, now, parted));
            }
            if lack == 0 {
                if to_split {
                    k.split_rims.keep();
                }
                break;
            }
        }
        if let Some((_, trial, now, parted)) = best {
            if parted && k.split_rims.way() == SplitRim::Unneeded {
                k.split_rims.meet();
                return Err(not_kept());
            }
            *source = trial;
            *open = now;
            changed = true;
        }
    }
    Ok(changed)
}

/// The open faces of `held` (each open face beside a wall it crosses, with how it holds that wall's
/// crossing) whose rims are kept up to their splits: those with a crossing held so
/// ([`Held::BySplits`]), but for the pieces of a dome of which one does not hold a crossing of its
/// own, by [`Held::No`]. The open faces of `open` that follow each other on one surface are such
/// pieces. With the rim kept beside one of them and cut off flat beside the next, the two do not
/// close, and the tries to make them took several times as long as the shell with all of it flat.
///
/// # Errors
///
/// Those of listing `b`'s edges and of the surfaces' comparison; a cancellation.
fn kept_to_splits(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    held: &[(FaceId, Held)],
) -> Result<BTreeSet<FaceId>> {
    held_together(k, b, open, held, &[Held::BySplits])
}

/// [`kept_to_splits`] with a crossing held in one of the ways `by`.
///
/// # Errors
///
/// Those of [`kept_to_splits`].
fn held_together(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    held: &[(FaceId, Held)],
    by: &[Held],
) -> Result<BTreeSet<FaceId>> {
    let (mut kept, mut cut) = (BTreeSet::new(), BTreeSet::new());
    for &(face, how) in held {
        if how == Held::No {
            cut.insert(face);
        } else if by.contains(&how) {
            kept.insert(face);
        }
    }
    if kept.is_empty() || cut.is_empty() {
        return Ok(kept);
    }
    let splits = splits(k, b, open)?;
    for face in cut {
        for beside in piece(&splits, face).0 {
            kept.remove(&beside);
        }
    }
    Ok(kept)
}

/// Every way an open face can hold a crossing.
const HELD: &[Held] = &[Held::Clear, Held::CutOff, Held::BySplits];

/// [`kept_to_splits`] of the shell at hand, and what it says of the way the kernel makes that shell
/// ([`SplitRim`]), noted there.
///
/// # Errors
///
/// Those of [`kept_to_splits`]; [`not_kept`], before anything is built, where the shell is no answer
/// by that way: it needs such a rim kept and is to have none, or cuts one off that an earlier try
/// needed kept, or it is to keep one and has none to keep, as another way made it. Nor is it one
/// where the join before this try kept the rim and a seam turned since cuts it off: the ball's poles
/// can have been moved off the wall's axis ([`crate::offset::shell_seams`]).
pub(super) fn keep_to_splits(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    held: &[(FaceId, Held)],
) -> Result<BTreeSet<FaceId>> {
    let rims = &k.split_rims;
    if !rims.sought() {
        return Ok(BTreeSet::new());
    }
    let kept = kept_to_splits(k, b, open, held)?;
    // (a dome is placed for a rim that no split is in the way of too)
    let placed = rims.placed() && {
        let whole = held_together(k, b, open, held, HELD)?;
        on_a_parted_dome(k, b, whole.into_iter())?
    };
    if placed || !kept.is_empty() {
        rims.keep();
    }
    let beside = held.iter().map(|&(face, _)| face);
    let cut = held.iter().filter(|&&(_, how)| how == Held::No);
    let cut = cut.map(|&(face, _)| face);
    let answers = if !rims.taken() {
        kept.is_empty() && !(rims.met() && on_a_parted_dome(k, b, cut)?)
    } else if rims.kept_by_join() {
        // (a part of the body without the dome has no rim to lose)
        !on_a_parted_dome(k, b, cut)?
            && (on_a_parted_dome(k, b, beside)? || !on_a_parted_dome(k, b, open.iter().copied())?)
    } else {
        !rims.given_up() || !on_a_parted_dome(k, b, beside)?
    };
    if answers {
        return Ok(kept);
    }
    if !rims.taken() {
        // what this try was made for before notes the rim it cuts off, and a later try stands by it
        // (`broken_pocket`)
        k.flat_rims.note();
    }
    Err(not_kept())
}

/// Whether the surface of any of `faces` goes on past one of the face's edges, in another face.
/// Where that of no open face does, no rim ends at a split of its dome ([`Held::BySplits`]).
///
/// # Errors
///
/// Those of listing `b`'s edges and of the surfaces' comparison.
pub(super) fn any_goes_on(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<bool> {
    for &face in faces {
        if pieces_of(k, b, face)?.len() > 1 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether any of `faces` is on a sphere that goes on past one of its edges, in another face.
///
/// # Errors
///
/// Those of listing `b`'s edges and of the surfaces' comparison.
fn on_a_parted_dome(k: &Kernel, b: &Brep, faces: impl Iterator<Item = FaceId>) -> Result<bool> {
    for face in faces {
        if is_sphere(b, face)? && pieces_of(k, b, face)?.len() > 1 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Places the pieces of a dome of `source` about the axis of the wall below it, which runs through
/// the ball's centre, where one of them is in `open` (the faces an inward shell with the wall
/// `wall` > 0 keeps open) and holds the wall's crossing by the splits at its rim's ends, or in
/// another way where the dome goes on closed past it. Whether any were. Where the kernel takes the
/// dome as it lies ([`SplitRim::Unneeded`], [`SplitRim::AsItLies`]), it is told that there is one to
/// place, and the dome is left.
///
/// A ball's poles are not a feature of the body, but on a pin that lies along X or Y they are on the
/// rim of its dome. The steps the shell makes beside the splits of an open half then fail the body
/// check at some angles of the split, where the same pin stood upright passes it
/// (solidcraft#46125).
///
/// # Errors
///
/// Those of the tangency test, of `source`'s faces and of copying it; those of a turn. Where no seam
/// keeps the pieces whole, which of them are open is not said by `open`: [`not_kept`], for the shell
/// to be made in another way. Where the dome is left, a cancellation or an unported step only.
pub(super) fn place(k: &mut Kernel, source: &mut Brep, open: &[FaceId], wall: f64) -> Result<bool> {
    if k.split_rims.placed() {
        return place_about_the_wall(k, source, open, wall);
    }
    if k.split_rims.sought() {
        ignored(place_about_the_wall(k, source, open, wall))?;
    }
    Ok(false)
}

/// [`place`], which says when the dome is left.
///
/// # Errors
///
/// Those of [`place`] where the dome is placed.
fn place_about_the_wall(
    k: &mut Kernel,
    source: &mut Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    let mut domes = Vec::new();
    for &face in open {
        if is_sphere(source, face)? {
            domes.push(face);
        }
    }
    if domes.is_empty() {
        return Ok(false);
    }
    let tangency = OffsetGeometryCreation::default_tangency_tol_radians().to_degrees();
    let mut leaning = Vec::new();
    for at in smooth_openings(k, source, &domes, tangency)? {
        k.check_cancelled(OP)?;
        let wall_axis = source
            .face(at.wall)?
            .surface
            .as_ref()
            .and_then(cone_equation)
            .map(|cone| cone.axis);
        let Some(axis) = wall_axis else {
            continue;
        };
        let pieces = pieces_of(k, source, at.open)?;
        if pieces.len() < 2 {
            continue;
        }
        let (mut leans, mut defined) = (false, false);
        for &piece in &pieces {
            leans |= sphere_about(k, source, piece, axis)?.is_some();
            let surface = source.face(piece)?.surface.as_ref();
            defined |= surface.is_some_and(|s| s.procedural_definition().is_some());
        }
        // (a procedural definition is kept, and so the placement it was made with)
        if leans && !defined {
            leaning.push((at.open, axis, pieces));
        }
    }
    if leaning.is_empty() {
        return Ok(false);
    }
    let (held, _) = held_crossings(k, source, &domes, open, open, wall)?;
    let kept = kept_to_splits(k, source, open, &held)?;
    let whole = held_together(k, source, open, &held, HELD)?;
    let mut turns = BTreeMap::new();
    for (face, axis, pieces) in leaning {
        let goes_on = pieces.iter().any(|f| !open.contains(f));
        let stands = kept.contains(&face) || (goes_on && whole.contains(&face));
        if turns.contains_key(&face) || !stands {
            continue;
        }
        k.split_rims.lean();
        if !k.split_rims.placed() {
            return Ok(false);
        }
        let Some(x) = way_to_a_split(k, source, face, open, axis)? else {
            return Err(not_kept());
        };
        for piece in pieces {
            let surface = source.face(piece)?.surface.as_ref();
            if let Some(SurfaceKind::Sphere(sphere)) = surface.map(Surface::kind) {
                turns.insert(piece, sphere_placed(k, sphere, x, axis.cross(x))?);
            }
        }
    }
    if turns.is_empty() {
        return Ok(false);
    }
    let mut trial = source.clone_standing_for_self_keeping_definitions()?;
    for (face, placed) in turns {
        if let Some(cause) = turn_on_copy(k, &mut trial, face, placed)? {
            return Err(cause);
        }
    }
    if trial.face_list().len() != source.face_list().len() {
        return Err(not_kept());
    }
    *source = trial;
    Ok(true)
}

/// The refusal of a shell that the kernel makes by another way ([`SplitRim`]): one whose rim is not
/// kept as the way at hand asks ([`keep_to_splits`]), or whose dome cannot be placed about its
/// wall's axis ([`place`]).
fn not_kept() -> SolidError {
    let what = Unsoundness::NotManifoldSolid;
    Failure::new(OP, OffsetFailure::Unsound { what }).into_error()
}

/// The direction, square to `axis`, from the centre of the ball of `face` to the end of an edge that
/// runs from the top of the dome to its rim, a radius out from the axis, between `face` and another
/// piece of the dome: a seam there parts none of the pieces. One between two faces of `open` comes
/// first, as it can be the seam the ball had, across which two pieces are not made one face
/// ([`join`]). `None` where there is none.
fn way_to_a_split(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    open: &[FaceId],
    axis: Vec3,
) -> Result<Option<Vec3>> {
    let Some(SurfaceKind::Sphere(sphere)) = b.face(face)?.surface.as_ref().map(Surface::kind)
    else {
        return Ok(None);
    };
    let centre = sphere.base().position().origin();
    let radius = sphere.radius();
    let within = b.tolerance();
    let mut found = None;
    for e in bp1::edges(b, None)? {
        let faces = edge::faces(b, e, None)?;
        let &[f, g] = faces.as_slice() else {
            continue;
        };
        if f == g || !faces.contains(&face) || !one_surface(k, b, f, g)? {
            continue;
        }
        let both_open = open.contains(&f) && open.contains(&g);
        if found.is_some() && !both_open {
            continue;
        }
        let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let out =
            |v| -> Result<Vec3> { Ok((vertex::point(b, v)? - centre).project_to_plane(axis)) };
        let (mut foot, mut top) = (out(start)?, out(end)?);
        if foot.length() < top.length() {
            std::mem::swap(&mut foot, &mut top);
        }
        // its other end is at the top, or across it on the rim
        let Some((_, way)) = foot.length_and_unit() else {
            continue;
        };
        if foot.length() < radius - within
            || way.cross(top).length() > within
            || way.dot(top) > within
        {
            continue;
        }
        found = Some(way);
        if both_open {
            break;
        }
    }
    Ok(found)
}

/// The sphere of `face` placed about `axis` as [`sphere_about`], with its seam at a split
/// ([`way_to_a_split`]), where the dome goes on closed past one. `None` where either gives none.
///
/// # Errors
///
/// Those of both and of the sphere's construction.
fn about_at_a_split(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    open: &[FaceId],
    axis: Vec3,
) -> Result<Option<Surface>> {
    if sphere_about(k, b, face, axis)?.is_none() {
        return Ok(None);
    }
    if pieces_of(k, b, face)?.iter().all(|f| open.contains(f)) {
        return Ok(None);
    }
    let Some(x) = way_to_a_split(k, b, face, open, axis)? else {
        return Ok(None);
    };
    let Some(SurfaceKind::Sphere(sphere)) = b.face(face)?.surface.as_ref().map(Surface::kind)
    else {
        return Ok(None);
    };
    sphere_placed(k, sphere, x, axis.cross(x)).map(Some)
}

/// Whether the surface of `face` is a sphere.
fn is_sphere(b: &Brep, face: FaceId) -> Result<bool> {
    let surface = b.face(face)?.surface.as_ref();
    Ok(surface.is_some_and(|s| matches!(s.kind(), SurfaceKind::Sphere(_))))
}

/// `face` and the faces of `b` on its surface that edges between such faces lead to from it.
///
/// Bounds: no recursion; each round takes a face in or is the last.
fn pieces_of(k: &Kernel, b: &Brep, face: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut beside = Vec::new();
    for e in bp1::edges(b, None)? {
        if let &[f, g] = edge::faces(b, e, None)?.as_slice() {
            beside.push((f, g));
        }
    }
    let mut pieces = BTreeSet::from([face]);
    let mut reached = vec![face];
    while let Some(from) = reached.pop() {
        for &(f, g) in &beside {
            let other = if f == from { g } else { f };
            if (f == from || g == from)
                && !pieces.contains(&other)
                && one_surface(k, b, from, other)?
            {
                pieces.insert(other);
                reached.push(other);
            }
        }
    }
    Ok(pieces)
}

/// Whether faces `f` and `g` of `b` lie on one surface within the kernel's zone tolerance.
fn one_surface(k: &Kernel, b: &Brep, f: FaceId, g: FaceId) -> Result<bool> {
    let (Some(one), Some(other)) = (b.face(f)?.surface.as_ref(), b.face(g)?.surface.as_ref())
    else {
        return Ok(false);
    };
    let (_, region) = surface_comparison_extent(k, b, f, b, g)?;
    Ok(one.same_analytic_surface(other, k.tolerances.zone_tol_3d, &region) == Some(true))
}

/// Whether the crossings `after` on the faces `pieces` joined are better held than `before`: no
/// wall lacks one it had, and, where some lacked theirs, one has it now.
fn improves(before: &[Met], after: &[Met], pieces: &BTreeSet<FaceId>) -> bool {
    let (was, is) = (lacking(before, pieces), lacking(after, pieces));
    is.is_subset(&was) && (is.len() < was.len() || was.is_empty())
}

/// The walls whose crossing on one of the faces `pieces` that face does not hold.
fn lacking(all: &[Met], pieces: &BTreeSet<FaceId>) -> BTreeSet<FaceId> {
    all.iter()
        .filter(|met| !met.held && pieces.contains(&met.open))
        .map(|met| met.wall)
        .collect()
}

/// Each wall of `b` beside a face of `open` that it runs smoothly into, whose offset by `wall`
/// is certified to cross that face's surface on the face's side ([`opening_crossing`]), edge by
/// edge.
fn crossings(k: &Kernel, b: &mut Brep, open: &[FaceId], wall: f64) -> Result<Vec<Met>> {
    // whether the face holds it alone: where another open face takes it on, they are to be joined
    let (held, walls) = held_crossings(k, b, open, open, &[], wall)?;
    // (where the shell is to have no rim up to splits, one is not held so)
    let kept = if k.split_rims.taken() {
        kept_to_splits(k, b, open, &held)?
    } else {
        BTreeSet::new()
    };
    let met = held.into_iter().zip(walls).map(|((open, how), wall)| Met {
        open,
        wall,
        held: match how {
            Held::Clear | Held::CutOff => true,
            Held::BySplits => kept.contains(&open),
            Held::No => false,
        },
    });
    Ok(met.collect())
}

/// The faces of `beside`, of those the shell of `b` with the wall `wall` keeps open (`open`), with
/// how each holds the crossing of a wall that runs smoothly into it, edge by edge, where the faces of
/// `past` may take it on ([`opening_crossing`]); and those walls, one for each.
///
/// # Errors
///
/// Those of the tangency test; a cancellation, or an unported step, of a crossing.
fn held_crossings(
    k: &Kernel,
    b: &mut Brep,
    beside: &[FaceId],
    open: &[FaceId],
    past: &[FaceId],
    wall: f64,
) -> Result<HeldCrossings> {
    let tangency = OffsetGeometryCreation::default_tangency_tol_radians().to_degrees();
    let inset = |b: &Brep, face: FaceId| inset_of_wall(k, b, open, face, wall);
    let (mut held, mut walls) = (Vec::new(), Vec::new());
    for at in smooth_openings(k, b, beside, tangency)? {
        k.check_cancelled(OP)?;
        // a wall that has no offset, or whose crossing is not decided, has none to hold: the
        // offset itself refuses the one and bridges the other
        let Some(moved) = inset(b, at.wall)? else {
            continue;
        };
        let met = opening_crossing(k, b, at.open_use, &moved, past, &inset);
        if let Some(Some(met)) = ignored(met)? {
            held.push((at.open, met.held));
            walls.push(at.wall);
        }
    }
    Ok((held, walls))
}

/// The inset by `wall` of the face `face` of `b`; `None` for one of `open`, and where it has none.
///
/// # Errors
///
/// A cancellation of the inset.
fn inset_of_wall(
    k: &Kernel,
    b: &Brep,
    open: &[FaceId],
    face: FaceId,
    wall: f64,
) -> Result<Option<Surface>> {
    if open.contains(&face) {
        return Ok(None);
    }
    Ok(ignored(inset_surface(k, b, face, wall, b.tolerance()))?.flatten())
}

/// The faces of `open` that [`piece`] finds joined to `face`, made one face of `b` across the
/// splits between them, or one on each side of a seam their surface has there. Whether fewer
/// are left, each with loops that pass the trimming check and no edge of `b` grown past
/// [`GROWTH`]. `false` and an error leave the body as the failing step did: the caller works on
/// a copy.
///
/// The pieces of a sphere can each have a seam of their own (read back from a file, or turned
/// apart by `shell_seams`): joined so, one would end inside the face. Each is first given
/// `face`'s sphere, and so its seam; with `whole`, that sphere made exact from pole to pole, and
/// `false` where it is so already or is no sphere ([`whole_sphere`]). The joined sphere is then
/// placed about `axis`, the axis of the wall, which runs through its centre: with a pole beside the
/// rim the offset's rim can pass over it. With `to_split` its seam goes to a split past which the
/// dome goes on closed ([`about_at_a_split`]), as one inside the joined face parts it again, and
/// `false` where no seam can.
fn joined(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    face: FaceId,
    whole: bool,
    axis: Option<Vec3>,
    to_split: bool,
) -> Result<bool> {
    let (pieces, _) = piece(&splits(k, b, open)?, face);
    let tolerances: BTreeMap<EdgeId, f64> =
        b.edges().iter().map(|(e, r)| (e, r.tolerance)).collect();
    let sphere = if whole {
        let Some(sphere) = whole_sphere(k, b, face)? else {
            return Ok(false);
        };
        Some(sphere)
    } else {
        b.face(face)?.surface.clone()
    };
    if let Some(sphere) = sphere.filter(|s| matches!(s.kind(), SurfaceKind::Sphere(_))) {
        for &f in &pieces {
            // the exact sphere reads as equal to one a rounding short of it, and is given all the
            // same
            let same = match b.face(f)?.surface.as_ref() {
                Some(own) if !whole => own.approx_eq(k, &sphere)?,
                _ => false,
            };
            if !same {
                turn_seam(k, b, f, sphere.clone())?;
            }
        }
    }
    // read again: a turn splits and joins the edges its seams end on
    let (_, edges) = piece(&splits(k, b, open)?, face);
    let mut ends = BTreeSet::new();
    for &e in &edges {
        let (start, end) = edge::start_end_vertices(b, e)?;
        ends.extend([start, end].into_iter().flatten());
    }
    let mut others = bp1::edges(b, None)?;
    others.retain(|e| !edges.contains(e));
    let vertices = bp1::vertices(b, None)?;
    p5::remove_topological_edges_and_vertices(k, b, Some(&others), Some(&vertices))?;
    // an end goes where only two pieces of one curve are left at it, each with its own
    // parameters: a seam or a rim the splits cut
    for v in ends {
        if b.vertex(v).is_ok() {
            p5::remove_topological_joins_between_curves(k, b, &[v])?;
        }
    }
    b.refresh_cached_topology();
    let left: Vec<FaceId> = pieces
        .iter()
        .copied()
        .filter(|&f| b.face(f).is_ok())
        .collect();
    for &f in &left {
        let placed = match axis {
            Some(axis) if to_split => about_at_a_split(k, b, f, open, axis)?,
            Some(axis) => sphere_about(k, b, f, axis)?,
            None => None,
        };
        if let Some(placed) = placed {
            turn_seam(k, b, f, placed)?;
        } else if to_split {
            return Ok(false);
        }
        let tolerance = b.face(f)?.tolerance;
        check_face(k, b, f, tolerance, None, false)?;
    }
    let allowed = GROWTH * b.tolerance();
    let grown = b
        .edges()
        .iter()
        .any(|(e, r)| r.tolerance > tolerances.get(&e).map_or(allowed, |had| had.max(allowed)));
    Ok(left.len() < pieces.len() && !grown)
}

/// The sphere of `face` made exact, all the way round and from pole to pole, its poles and its
/// seam where that sphere has them; `None` where it is exactly so already, is no sphere, or has a
/// procedural definition, which it keeps. No tolerance: a rounding short of a pole is what keeps
/// two pieces from merging.
///
/// # Errors
///
/// Those of the face and of the sphere's construction.
fn whole_sphere(k: &Kernel, b: &Brep, face: FaceId) -> Result<Option<Surface>> {
    let Some(surface) = b.face(face)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(None);
    };
    let covers = surface.step_uv_domain();
    let (round, up) = (covers.u_interval(), covers.v_interval());
    let is_whole = round.length() >= 360.0 && up.min() <= -90.0 && up.max() >= 90.0;
    if is_whole || surface.procedural_definition().is_some() {
        return Ok(None);
    }
    let at = *sphere.base().position();
    sphere_placed(k, sphere, at.x_axis(), at.y_axis()).map(Some)
}

/// Each edge of `b` between two faces of `open` on one surface, with the two faces.
fn splits(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<Vec<Split>> {
    let mut found = Vec::new();
    if open.len() < 2 {
        return Ok(found);
    }
    for e in bp1::edges(b, None)? {
        k.check_cancelled(OP)?;
        let faces = edge::faces(b, e, None)?;
        let &[f, g] = faces.as_slice() else {
            continue;
        };
        if f == g || !open.contains(&f) || !open.contains(&g) {
            continue;
        }
        if one_surface(k, b, f, g)? {
            found.push((e, [f, g]));
        }
    }
    Ok(found)
}

/// Whether any two of the open faces `open` of `b` are pieces of one surface that meet along an
/// edge.
///
/// # Errors
///
/// Those of listing `b`'s edges and of the surfaces' comparison; a cancellation.
pub(super) fn any(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<bool> {
    Ok(!splits(k, b, open)?.is_empty())
}

/// The faces `splits` join to `face`, itself among them, and the splits between them.
fn piece(splits: &[Split], face: FaceId) -> (BTreeSet<FaceId>, BTreeSet<EdgeId>) {
    let mut faces = BTreeSet::from([face]);
    loop {
        let before = faces.len();
        for (_, pair) in splits {
            if pair.iter().any(|f| faces.contains(f)) {
                faces.extend(pair);
            }
        }
        if faces.len() == before {
            break;
        }
    }
    let edges = splits
        .iter()
        .filter(|(_, pair)| faces.contains(&pair[0]))
        .map(|&(e, _)| e)
        .collect();
    (faces, edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(i: u32) -> FaceId {
        FaceId::from_index(i)
    }

    /// Three faces in a row and one apart: the row is one piece with its two splits, whichever
    /// face it is asked for, and the face apart is a piece without a split.
    #[test]
    fn a_piece_is_every_face_the_splits_lead_to() {
        let e = EdgeId::from_index;
        let splits = [(e(7), [id(2), id(3)]), (e(5), [id(1), id(2)])];
        for i in 1..=3 {
            let (faces, edges) = piece(&splits, id(i));
            assert_eq!(faces, BTreeSet::from([id(1), id(2), id(3)]));
            assert_eq!(edges, BTreeSet::from([e(5), e(7)]));
        }
        assert_eq!(
            piece(&splits, id(4)),
            (BTreeSet::from([id(4)]), BTreeSet::new())
        );
    }

    /// solidcraft#46125: a block with a ball's half standing on its side x = 30, which the ball's
    /// own seam parts into two faces; one is open. A rim that a join kept before this try is
    /// answered with where the try's own crossing beside the open face is held, and refused where it
    /// is not, or is not there: a seam turned since has cut it off. A face with no dome has none to
    /// lose. Without the join's mark the rim is the try's own to keep.
    #[test]
    fn a_rim_a_join_kept_is_refused_where_a_later_seam_cuts_it_off() {
        use crate::boolean::api_brep::boolean_union;
        use crate::math::Point3;
        use crate::primitive::api_primitives::{create_box, create_sphere};

        let mut k = Kernel::default();
        let corner = Point3::new(-30.0, -20.0, 0.0);
        let block = create_box(&mut k, corner, 60.0, 40.0, 30.0).unwrap();
        let ball = create_sphere(&mut k, Point3::new(30.0, 0.0, 15.0), 5.0).unwrap();
        let mut b = boolean_union(&mut k, block, ball).unwrap();
        b.refresh_cached_topology();
        let (dome, flat): (Vec<_>, Vec<_>) = bp1::faces(&b, None)
            .unwrap()
            .into_iter()
            .partition(|&f| is_sphere(&b, f).unwrap());
        assert_eq!((dome.len(), flat.len()), (2, 6));
        assert!(any_goes_on(&k, &b, &dome[..1]).unwrap());
        assert!(!any_goes_on(&k, &b, &flat).unwrap());

        let answers = |open: FaceId, held: &[(FaceId, Held)]| {
            k.split_rims.next_try();
            keep_to_splits(&k, &b, &[open], held).is_ok()
        };
        k.split_rims.begin(SplitRim::AsItLies);
        k.split_rims.next_try();
        k.split_rims.keep();
        k.split_rims.joined_first(true);
        assert!(answers(dome[0], &[(dome[0], Held::Clear)]));
        assert!(!answers(dome[0], &[(dome[0], Held::No)]));
        assert!(!answers(dome[0], &[]));
        assert!(answers(flat[0], &[]));
        k.split_rims.joined_first(false);
        assert!(!answers(dome[0], &[(dome[0], Held::Clear)]));
        assert!(answers(dome[0], &[(dome[0], Held::BySplits)]));
    }

    /// Two walls beside one open face. A join that gives one of them its crossing is kept, one
    /// that takes a crossing away or changes nothing for a wall without one is not, and one of
    /// faces that held every crossing is.
    #[test]
    fn a_join_is_kept_only_where_no_wall_loses_its_crossing() {
        let pieces = BTreeSet::from([id(0)]);
        let met = |first: bool, second: bool| {
            [(8, first), (9, second)].map(|(wall, held)| Met {
                open: id(0),
                wall: id(wall),
                held,
            })
        };
        let keeps = |before: [Met; 2], after: [Met; 2]| improves(&before, &after, &pieces);
        assert!(keeps(met(false, false), met(true, true)));
        assert!(keeps(met(false, false), met(true, false)));
        assert!(keeps(met(true, true), met(true, true)));
        assert!(!keeps(met(true, false), met(false, true)));
        assert!(!keeps(met(false, true), met(false, true)));
        assert!(!keeps(met(true, true), met(false, true)));
    }
}
