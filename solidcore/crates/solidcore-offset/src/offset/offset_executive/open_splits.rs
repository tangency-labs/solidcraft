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
//! Bounds: no recursion; each open face belongs to at most one group of pieces that is tried,
//! and a group is tried on the surface of each of its pieces at most once, and on the whole
//! sphere at most once.

use std::collections::{BTreeMap, BTreeSet};

use super::p2::{cone_equation, inset_surface};
use super::reach::{opening_crossing, smooth_openings, Held};
use crate::blend::fillet_overflow::plane_of;
use crate::error::{ignored, Result};
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::offset::offset_geometry_creation::OffsetGeometryCreation;
use crate::offset::shell_seams::sphere_about;
use crate::query::face::p1::surface_comparison_extent;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{sphere_placed, turn_seam};
use crate::topology::brep::{p1 as bp1, p5};
use crate::topology::trimming_tools::check_face;
use crate::topology::{edge, Brep, EdgeId, FaceId};

const OP: &str = "offset::offset_executive::open_splits";

/// How many times the body's tolerance an edge of the copy may grow to in a join: the trims
/// made again on the joined surface can lie a little farther from a rim than those before.
const GROWTH: f64 = 10.0;

/// What a shell does with open faces that are pieces of one surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenSplits {
    /// Makes them one face where a wall ends on their surface ([`join`]).
    Joined,
    /// Takes them as they were picked.
    Apart,
    /// As [`Self::Joined`], the body completed first past the open faces its hollow does not reach
    /// ([`super::closed_short`]).
    Completed,
    /// Takes them as they were picked, and makes the flat walls that lie on one plane one face
    /// ([`join_flat_walls`]).
    FlatWalls,
}

/// An edge between two open faces on one surface, and the two faces.
type Split = (EdgeId, [FaceId; 2]);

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
/// faces as they were.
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
        // the order the pieces were picked in decides nothing
        let others = pieces.iter().copied().filter(|&f| f != met.open);
        let mut best: Option<(usize, Brep, Vec<FaceId>)> = None;
        let own = std::iter::once(met.open).chain(others);
        let tries = own.map(|on| (on, false)).chain([(met.open, true)]);
        let exact = k.whole_rims.taken() && !lacking(&before, &pieces).is_empty();
        for (on, whole) in tries {
            k.check_cancelled(OP)?;
            // where the pieces hold every crossing apart, nothing asks for the exact sphere
            if whole && !exact {
                continue;
            }
            let mut trial = source.clone_standing_for_self_keeping_definitions()?;
            if !ignored(joined(k, &mut trial, open, on, whole, axis))?.unwrap_or(false) {
                continue;
            }
            let now: Vec<FaceId> = open
                .iter()
                .copied()
                .filter(|&f| trial.face(f).is_ok())
                .collect();
            let after = crossings(k, &mut trial, &now, wall)?;
            if !improves(&before, &after, &pieces) {
                continue;
            }
            let lack = lacking(&after, &pieces).len();
            if best.as_ref().is_none_or(|&(least, ..)| lack < least) {
                if whole {
                    k.whole_rims.note();
                }
                best = Some((lack, trial, now));
            }
            if lack == 0 {
                break;
            }
        }
        if let Some((_, trial, now)) = best {
            *source = trial;
            *open = now;
            changed = true;
        }
    }
    Ok(changed)
}

/// Joins the flat walls of `source` (its plane faces not in `open`) that lie on one plane and
/// follow each other edge to edge. Whether any were.
///
/// A split between two walls on one plane moves straight along with them. An edge of the other
/// faces that ends on it does not: where a roof's ridge meets an end wall at a slant, its inset
/// meets the wall's a way to the side of the split's, so the corner of four faces parts in two.
/// The insets of the two walls then end at the split, one above the other, and leave a triangle
/// open between the split, the ridge and the roof. On one wall there is no split to miss.
///
/// # Errors
///
/// Those of listing `source`'s edges and copying it, and of its surfaces' flatness; a
/// cancellation, or an unported step, of the join, whose other failures leave the walls apart.
pub(super) fn join_flat_walls(k: &mut Kernel, source: &mut Brep, open: &[FaceId]) -> Result<bool> {
    let edges = flat_splits(k, source, open)?;
    if edges.is_empty() {
        return Ok(false);
    }
    let mut ends = BTreeSet::new();
    for &e in &edges {
        let (start, end) = edge::start_end_vertices(source, e)?;
        ends.extend([start, end].into_iter().flatten());
    }
    let ends: Vec<_> = ends.into_iter().collect();
    let mut trial = source.clone_standing_for_self_keeping_definitions()?;
    let joined = p5::remove_topological_joins(k, &mut trial, &edges, &ends);
    if ignored(joined)?.is_none() || bp1::num_faces(&trial) >= bp1::num_faces(source) {
        return Ok(false);
    }
    trial.refresh_cached_topology();
    *source = trial;
    Ok(true)
}

/// The edges of `b` between two of its flat faces on one plane, neither of them in `open`. A
/// flat face can be drawn as a net (one read from a file is).
///
/// # Errors
///
/// Those of listing `b`'s faces and edges and of its surfaces' flatness; a cancellation.
pub(super) fn flat_splits(k: &Kernel, b: &Brep, open: &[FaceId]) -> Result<Vec<EdgeId>> {
    let mut planes = BTreeMap::new();
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        if open.contains(&f) {
            continue;
        }
        if let Some(surface) = b.face(f)?.surface.as_ref() {
            if let Some(plane) = plane_of(k, surface)? {
                planes.insert(f, plane);
            }
        }
    }
    let sine = det::sin(OffsetGeometryCreation::default_tangency_tol_radians());
    let mut found = Vec::new();
    for e in bp1::edges(b, None)? {
        k.check_cancelled(OP)?;
        let &[f, g] = edge::faces(b, e, None)?.as_slice() else {
            continue;
        };
        let (Some(one), Some(other)) = (planes.get(&f), planes.get(&g)) else {
            continue;
        };
        // (the join itself proves that one face's surface holds the other)
        let on_one_plane = one.1.cross(other.1).length() <= sine
            && (other.0 - one.0).dot(one.1).abs() <= b.tolerance();
        if f != g && on_one_plane {
            found.push(e);
        }
    }
    Ok(found)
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
    let tangency = OffsetGeometryCreation::default_tangency_tol_radians().to_degrees();
    let mut found = Vec::new();
    for at in smooth_openings(k, b, open, tangency)? {
        k.check_cancelled(OP)?;
        // a wall that has no offset, or whose crossing is not decided, has none to hold: the
        // offset itself refuses the one and bridges the other
        let inset = |b: &Brep, face: FaceId| {
            if open.contains(&face) {
                return Ok(None);
            }
            Ok(ignored(inset_surface(k, b, face, wall, b.tolerance()))?.flatten())
        };
        let Some(moved) = inset(b, at.wall)? else {
            continue;
        };
        if let Some(Some(met)) = ignored(opening_crossing(k, b, at.open_use, &moved, &inset))? {
            found.push(Met {
                open: at.open,
                wall: at.wall,
                held: met.held != Held::No,
            });
        }
    }
    Ok(found)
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
/// rim the offset's rim can pass over it.
fn joined(
    k: &mut Kernel,
    b: &mut Brep,
    open: &[FaceId],
    face: FaceId,
    whole: bool,
    axis: Option<Vec3>,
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
        if let Some(axis) = axis {
            if let Some(placed) = sphere_about(k, b, f, axis)? {
                turn_seam(k, b, f, placed)?;
            }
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
        let (Some(one), Some(other)) = (b.face(f)?.surface.as_ref(), b.face(g)?.surface.as_ref())
        else {
            continue;
        };
        let (_, region) = surface_comparison_extent(k, b, f, b, g)?;
        if one.same_analytic_surface(other, k.tolerances.zone_tol_3d, &region) == Some(true) {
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
