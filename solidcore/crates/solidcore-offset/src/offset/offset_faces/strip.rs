//! (not in the fork, solidcraft#42393) A flat wall moved past the end of a fold, into the body or
//! out of it, or a pocket's wall.
//!
//! Where a wall ends at a corner of four edges or more (the fold of a top ends right there), the
//! faces at the corner do not all meet the moved wall as they met the old one: one of them comes
//! to border it, or no longer does. The local operation keeps the edges a face had, so it closes
//! the corner on the wrong face, a little off, with nothing said.
//!
//! Such a move only takes away, or only adds, what lies between the wall's old plane and its new
//! one. So that strip is cut off or added by one Boolean, as the ring of a drilled hole's wall is
//! ([`offset_complete_cylinder`]), and no corner has to be solved. The strip ends at the two
//! planes. At a side where the shape itself ends the tool is made wider than the shape. At a side
//! where the shape goes on past the wall the tool ends at the face there, carried on. A face that
//! folds there and whose fold runs on to the moved wall is carried on with both its halves. Of what
//! the tool meets only the pieces on the wall are taken.
//!
//! Which face at a corner folds into which is read from the corner's convex and concave edges
//! ([`faces_across`]). Two leaning steps that meet at a point can have the same corner as a fold.
//! There the caller's own move stands unless it fits neither reading. Where the caller's own move
//! fails, nothing tells which reading is right: the strip is taken only if every reading gives the
//! same one, else the move is left to fail as it does without this.
//!
//! The strip goes round what goes on through it: holes in a wall moved out, posts on one moved in. A
//! rib or a post on a wall moved out is only passed, also one that reaches the wall's edge. A wall
//! whose corner slides into a rib or a post of its own needs the strip too, with no fold anywhere.
//! Where only round holes and posts ask for it that nothing reaches on the way ([`stand_clear`]), the
//! caller's own move is made first and stands: the strip takes one Boolean for each of them. It is
//! made there only where that move fails.
//!
//! The caller's own move is always made first, on a copy, and stands where it takes as much: its faces
//! keep the names that later features know them by. The volume alone can fit while the faces run
//! through each other, or while a corner is off by a hair. So where the body has a corner that is
//! neither the old body's nor the strip's, it stands only if its area is the one the strip leaves, and
//! its corners too where the areas are a hair apart.
//!
//! It is taken only where every face the strip has is the wall, a face that meets the wall, one
//! that such a face folds into, or the wall's new place. Anything else in its way (a face behind, a
//! post, a floor), a neighbour that is not flat, one that touches the wall smoothly, or a step that
//! fails leaves the move to the caller's other ways.
//!
//! [`offset_complete_cylinder`]: crate::topology::brep::local_operation::offset_complete_cylinder

use super::lumps::other_lumps_apart;
use super::{face_across, holes};
use crate::boolean::api_brep::{boolean_difference, boolean_intersection};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{ids, Attribute, Behavior};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::{
    brep_area, brep_mass_properties_default, brep_volume_default,
};
use crate::math::det;
use crate::offset::offset_executive::consumed;
use crate::offset::offset_executive::p2::copy_local_sweep_attributes;
use crate::primitive::api_primitives::{create_cylinder_on, planar_polyhedron};
use crate::query::api_queries::face_reach_box;
use crate::topology::brep::local_operation::{apply_tool, is_boss};
use crate::topology::brep::p1::faces;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p2::is_convex_radial_sector;
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};
use std::collections::BTreeSet;

const OP: &str = "SmOffsetFacesExecutive::offset_by_strip";

/// The sine of the angle under which two directions count as one.
const SAME_DIRECTION: f64 = 1.0e-6;
/// How far, in moves, a face beside the wall may lean out over the move.
const MOST_LEAN: f64 = 20.0;
/// The cosine of the most a face may turn where it goes on in a fold: 75 degrees.
const FOLD_COS: f64 = 0.258_819_045_102_520_76;
/// The turn, in degrees, up to which an edge counts as flat.
const FLAT_DEG: f64 = 1.0;
/// The cosine between a round hole's axis and the wall's normal below which the strip leaves it: it
/// runs too flat to the wall.
const STEEPEST_ROUND: f64 = 0.25;
/// How much less, in degrees, the two creases of a fold turn together at a corner than the two
/// edges between them, and how much more one of them may turn than one of those.
const CREASE_DEG: f64 = 20.0;
const CREASE_OVER_DEG: f64 = 15.0;
/// How near level, in degrees, two faces across such a corner are where they can be two steps.
/// The second is for a fold none of whose creases turns less than [`GENTLE_DEG`].
const LEVEL_DEG: f64 = 61.0;
const LEANING_DEG: f64 = 75.0;
const GENTLE_DEG: f64 = 29.0;
/// The most sides an outline has: they are tested against each other.
const MOST_SIDES: usize = 256;
/// How far, in tolerances, everything has to stay away from a round hole or post for the caller's own
/// move to need no strip there.
const CLEAR: f64 = 10.0;
/// The most corners of a wall that may be read in two ways.
const MOST_TWO_WAYS: usize = 2;
/// The most tools made for one move.
const MOST_TOOLS: usize = 4;
/// The mark of the wall's new place. A face of the body is marked with its number, from 1.
const NEW_PLACE: i64 = 0;
/// The mark of the tool's face in the wall's old plane. That can be wider than the wall.
const OLD_PLACE: i64 = i64::MIN;
/// The mark of a face of a block that lies outside the tool.
const OUTSIDE: i64 = -1;
/// The mark of the first side of the tool where that lies outside the shape. The next sides have
/// the numbers below it.
const FIRST_SIDE: i64 = -2;

/// One straight side of the wall's outline.
#[derive(Clone)]
struct Side {
    /// Where it starts, its direction with the wall on the left, and its direction away from the
    /// wall, in the wall's plane.
    from: Point3,
    along: Vec3,
    out: Vec3,
    /// How far out the face beside it lies in the wall's new plane.
    shift: f64,
    /// Whether the strip ends at that face carried on. Else the shape itself ends there.
    ends: bool,
    face: FaceId,
    edges: Vec<EdgeId>,
    /// The faces that `face` folds into at the ends of this side, so that the strip ends at them
    /// too.
    folds: Vec<Fold>,
}

impl Side {
    /// Whether the tool's own side here is a plane the strip ends at. Else it lies clear of it.
    fn is_the_end(&self) -> bool {
        self.ends && self.folds.is_empty()
    }
}

/// A face that a face beside the wall folds into, and whether the material goes on behind both of
/// them (a ridge), not behind either (a valley).
#[derive(Clone, Copy)]
struct Fold {
    face: FaceId,
    ridge: bool,
}

/// What the tool takes, found by [`strip_of`].
struct Strip {
    /// The solid to cut off or to add.
    piece: Brep,
    /// What it takes of the body, or of the empty space.
    taken: Brep,
    /// Whether that reaches the wall's new place and cuts no face it must not.
    clean: bool,
    /// The sides of the outline it goes on past, wide as the tool is there.
    past: BTreeSet<usize>,
}

/// What [`strip_to`] finds.
enum Tried {
    /// The solid to cut off or to add, and what it takes away or adds, with its volume.
    Made(Box<Brep>, Box<Brep>, f64),
    /// Something is in the strip's way, or a face it would have to end at does not go that far: no
    /// strip is made that way.
    Blocked,
    /// Its outline is not found.
    Unknown,
}

/// The corners of a loop of the wall, in its old plane and in its new one.
#[derive(Clone)]
struct Outline {
    sides: Vec<Side>,
    old: Vec<Point3>,
    new: Vec<Point3>,
}

/// What the wall's loops leave the strip: the outer outline, the straight-sided posts and holes it
/// goes round, and the round ones.
struct Outlines {
    outer: Outline,
    standing: Vec<Outline>,
    rounds: Vec<(FaceId, holes::Cylinder)>,
    /// Loops of straight and round sides, all square to the wall, that the strip goes round.
    mixed: Vec<Vec<EdgeId>>,
    /// The faces of ribs and slots at the wall's edge that the strip only passes.
    passed: Vec<FaceId>,
    /// Whether the wall may need the strip without a corner of four edges: the strip goes round
    /// something round, or the wall runs into a loop of its own.
    asks: bool,
    /// Whether it asks only for round holes and posts that nothing reaches ([`stand_clear`]): the
    /// caller's own move is right for those where it is made at all.
    clear: bool,
}

/// One side of a loop of straight and round ones.
enum LoopSide {
    Flat(Side),
    /// On a cylinder, and whether the strip goes round it.
    Round(FaceId, holes::Cylinder, bool),
}

/// A loop of the wall that lies on one cylinder: a round hole or post.
enum RoundLoop {
    /// The strip takes what is there of it.
    Passes(FaceId, holes::Cylinder),
    /// It goes on through the strip, which goes round it.
    Stands(FaceId, holes::Cylinder),
}

/// A round loop of the wall: its centre there, its cylinder, and whether the strip goes round it.
type RoundOnWall = (Point3, holes::Cylinder, bool);

/// A straight edge of the wall: its ends, and the most that one of them goes along the wall in the
/// move.
type EdgeOnWall = (Point3, Point3, f64);

/// Which way a wall was moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovedBy {
    /// By its strip.
    Strip,
    /// By the caller's own move, which takes as much as the strip.
    Caller,
}

/// What [`strip_move`] finds for a wall.
enum Found {
    /// The strip came off, or was added.
    Strip,
    /// The caller's own move stands: the body it made.
    Caller(Box<Brep>),
}

/// Moves the flat face `f` of the solid `b` by `distance` along its outward normal, by cutting off
/// or adding the strip between its two places ([module](self)). `None`, with `b` as it was, where
/// the wall has no corner of four edges or more, or the strip is not one this takes.
///
/// `general` is the caller's own way to make this move. It is tried on a copy of `b`, and what it
/// makes stands ([`MovedBy::Caller`]) if it takes as much as the strip does and its faces do not run
/// through each other; where a corner of the wall can be read in two ways, if it takes as much as one
/// of them.
///
/// # Errors
///
/// A cancellation or spent fuel; every other failure is `None`.
pub fn offset_by_strip(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    distance: f64,
    general: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<Option<MovedBy>> {
    let found = found_or_none(strip_move(k, b, f, distance, general))?;
    Ok(found.map(|found| match found {
        Found::Strip => MovedBy::Strip,
        Found::Caller(made) => {
            *b = *made;
            MovedBy::Caller
        }
    }))
}

/// Every failure but a cancellation or spent fuel is `None`.
fn found_or_none(found: Result<Option<Found>>) -> Result<Option<Found>> {
    match found {
        Err(e) if e.is_cancelled() || matches!(e, SolidError::OutOfFuel { .. }) => Err(e),
        Err(_) => Ok(None),
        found => found,
    }
}

/// How [`move_by_strip`] leaves the body.
pub enum Moved {
    /// Moved by its strip.
    Strip,
    /// As it was. The caller's own move stands, and this is the body it made: the caller may still
    /// take fillets along.
    Caller(Box<Brep>),
}

/// [`offset_by_strip`] for a face moved straight by `by`: only the part along its normal moves it.
/// Where the caller's own move stands, `b` is left as it was ([`Moved::Caller`]).
///
/// # Errors
///
/// Those of [`offset_by_strip`], and of reading the face.
pub fn move_by_strip(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    by: Vec3,
    general: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<Option<Moved>> {
    let Some(wall) = consumed::plane(b, f)? else {
        return Ok(None);
    };
    let found = found_or_none(strip_move(k, b, f, wall.normal.dot(by), general))?;
    Ok(found.map(|found| match found {
        Found::Strip => Moved::Strip,
        Found::Caller(made) => Moved::Caller(made),
    }))
}

/// [`offset_by_strip`], with every failure.
fn strip_move(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    distance: f64,
    general: impl FnOnce(&mut Kernel, &mut Brep) -> Result<()>,
) -> Result<Option<Found>> {
    let tol = b.tolerance();
    if !distance.is_finite() || distance.abs() <= tol {
        return Ok(None);
    }
    let crowded = crowded_corner(b, f)?;
    // (nothing of a wall of one loop with plain corners can be in the way)
    if !crowded && !has_more_than_corners(b, f)? {
        return Ok(None);
    }
    let Some(wall) = consumed::plane(b, f)? else {
        return Ok(None);
    };
    let Some(outlines) = outlines(k, b, f, wall.normal, distance)? else {
        return Ok(None);
    };
    if !crowded && !outlines.asks {
        return Ok(None);
    }
    let mut general = Some(general);
    if !crowded && outlines.clear {
        // one tool for each of some hundred holes takes longer than the move itself
        let mut moved = b.clone_standing_for_self()?;
        match general.take().map(|general| general(k, &mut moved)) {
            Some(Ok(())) => return Ok(Some(Found::Caller(Box::new(moved)))),
            Some(Err(e)) if e.is_cancelled() || matches!(e, SolidError::OutOfFuel { .. }) => {
                return Err(e);
            }
            _ => {}
        }
    }
    let Some(mut across) = faces_across(k, b, f)? else {
        return Ok(None);
    };
    let Tried::Made(piece, mut strip, taken) =
        strip_to(k, b, f, &wall, &outlines, &across, distance)?
    else {
        return Ok(None);
    };
    let before = brep_volume_default(k, &mut b.clone_standing_for_self()?, VOLUME_ACCURACY)?;
    let after = |taken: f64| before + taken.copysign(distance);
    let same = |one: f64, other: f64| (one - other).abs() <= VOLUME_SLACK * before.abs();
    let two_ways: Vec<usize> = (0..across.len())
        .filter(|&i| across.get(i).is_some_and(|a| a.or_with.is_some()))
        .collect();
    // The caller's own move stands where it takes as much: later features name its faces.
    if two_ways.len() > MOST_TWO_WAYS {
        return Ok(None);
    }
    let mut moved = b.clone_standing_for_self()?;
    let made = match general.map(|general| general(k, &mut moved)) {
        Some(Ok(())) => {
            brep_volume_default(k, &mut moved.clone_standing_for_self()?, VOLUME_ACCURACY).ok()
        }
        Some(Err(e)) if e.is_cancelled() || matches!(e, SolidError::OutOfFuel { .. }) => {
            return Err(e);
        }
        _ => None,
    };
    // The caller's own move, its area and the body before it, where it has the right volume but corners the strip does
    // not explain: its faces may run through each other.
    let mut doubtful = None;
    if let Some(made) = made {
        // (with one reading only, a move that is a little off does not stand)
        let fits = if two_ways.is_empty() {
            (made - after(taken)).abs() <= VOLUME_NOISE * before.abs()
        } else {
            same(made, after(taken))
        };
        if fits {
            if !two_ways.is_empty() || has_only_corners_of(&moved, b, &piece)? {
                return Ok(Some(Found::Caller(Box::new(moved))));
            }
            let area = brep_area(k, &mut moved.clone_standing_for_self()?, VOLUME_ACCURACY)?;
            doubtful = Some((moved, area, b.clone_standing_for_self()?));
        }
    }
    // every other way to read those corners: one with something in the strip's way is none, one
    // whose outline is not found says nothing
    for way in 1..1_usize << two_ways.len() {
        let turn_over = |across: &mut Vec<Across>| {
            for (bit, &i) in two_ways.iter().enumerate() {
                if let Some(a) = across.get_mut(i).filter(|_| way >> bit & 1 == 1) {
                    std::mem::swap(&mut a.with, &mut a.or_with);
                }
            }
        };
        turn_over(&mut across);
        let other = strip_to(k, b, f, &wall, &outlines, &across, distance)?;
        turn_over(&mut across);
        match (other, made) {
            (Tried::Blocked, _) => {}
            // the caller's own move tells: it is not this reading's either
            (Tried::Made(_, _, taken), Some(made)) if !same(made, after(taken)) => {}
            // with no move to tell, the reading must not matter
            (Tried::Made(_, mut other, volume), None) => {
                if !is_the_same_strip(k, (&mut *strip, taken), (&mut *other, volume))? {
                    return Ok(None);
                }
            }
            (Tried::Made(..) | Tried::Unknown, _) => return Ok(None),
        }
    }
    let want = after(taken);
    let cut = apply_tool(k, b, *piece, distance > 0.0, |k, made| {
        let is = brep_volume_default(k, &mut made.clone_standing_for_self()?, VOLUME_ACCURACY)?;
        if !same(is, want) {
            return Err(SolidError::invalid_input(
                OP,
                "the volume is not the strip's",
            ));
        }
        let Some((moved, own, old)) = &doubtful else {
            return Ok(());
        };
        // Of two bodies with the same volume, one whose faces run through each other has more area.
        // Where that is too little to be sure of, it has corners where the other has none.
        let area = brep_area(k, &mut made.clone_standing_for_self()?, VOLUME_ACCURACY)?;
        let more = (own - area).abs();
        if more <= SAME_AREA * area
            || more <= VOLUME_SLACK * area && has_only_corners_of(moved, old, made)?
        {
            return Err(SolidError::invalid_input(OP, "the caller's own move is it"));
        }
        Ok(())
    });
    match (cut, doubtful) {
        (Ok(()), _) => Ok(Some(Found::Strip)),
        (Err(e), _) if e.is_cancelled() || matches!(e, SolidError::OutOfFuel { .. }) => Err(e),
        (Err(_), Some((moved, ..))) => Ok(Some(Found::Caller(Box::new(moved)))),
        (Err(e), None) => Err(e),
    }
}

/// Whether two strips, each with its volume, are one: as large, and with the same centre. The volume
/// alone does not tell: on a part with a symmetry two readings can take as much in different places.
///
/// Both are held to [`VOLUME_NOISE`], the least that the accuracy they are read to can tell apart: the
/// volume as a part of the strip's own, not of the body's, and the centre as a part of how far the
/// strip reaches from it. Two that are one but read further apart than that leave the move as it is
/// without the strip.
fn is_the_same_strip(
    k: &Kernel,
    (one, volume): (&mut Brep, f64),
    (other, others): (&mut Brep, f64),
) -> Result<bool> {
    if (volume - others).abs() > VOLUME_NOISE * volume.abs() {
        return Ok(false);
    }
    let centre = |b: &mut Brep| -> Result<Point3> {
        let origin = Point3::new(0.0, 0.0, 0.0);
        Ok(brep_mass_properties_default(k, b, VOLUME_ACCURACY, 1.0, origin)?.centroid)
    };
    let (at, others) = (centre(one)?, centre(other)?);
    let mut reach = 0.0_f64;
    for &v in one.vertex_list() {
        reach = reach.max((vertex::point(one, v)? - at).length());
    }
    Ok((at - others).length() <= VOLUME_NOISE * reach)
}

/// Whether every corner of `moved` is one of the bodies `b` and `other`.
fn has_only_corners_of(moved: &Brep, b: &Brep, other: &Brep) -> Result<bool> {
    let tol = b.tolerance();
    let points = |of: &Brep| -> Result<Vec<Point3>> {
        of.vertex_list()
            .iter()
            .map(|&v| vertex::point(of, v))
            .collect()
    };
    let bits = |p: &Point3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let (old, new) = (points(b)?, points(other)?);
    // (most corners are as they were, to the bit)
    let same: BTreeSet<[u64; 3]> = old.iter().map(bits).collect();
    Ok(points(moved)?.iter().all(|p| {
        same.contains(&bits(p)) || new.iter().chain(&old).any(|q| (*p - *q).length() <= tol)
    }))
}

/// The strip for the move of the wall `f`, its corners read as `across` says.
fn strip_to(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    wall: &consumed::Plane,
    outlines: &Outlines,
    across: &[Across],
    distance: f64,
) -> Result<Tried> {
    // The first tool takes each face the strip ends at as flat, and is wide where the shape itself
    // ends. What it takes shows where that is not so: a face that folds at a corner of the wall, and
    // a side where the shape goes on after all, beside the face there. Then the tool is made again.
    let by = wall.normal * distance;
    let mut outer = outlines.outer.clone();
    for _ in 0..MOST_TOOLS {
        let Some(found) = strip_of(k, b, f, (&outer, outlines), across, distance)? else {
            return Ok(Tried::Unknown);
        };
        let sides = if found.past.is_empty() {
            match folded_ends(b, f, (&outer, outlines), across, &found.taken, by)? {
                Ends::Folded(sides) => sides,
                Ends::Good if found.clean => {
                    // (a corner of four edges says what folds there, a plain one does not)
                    if !crowded_corner(b, f)?
                        && goes_past_a_fold(b, f, (&outer, outlines), &found.taken)?
                    {
                        return Ok(Tried::Unknown);
                    }
                    let Strip {
                        piece, mut taken, ..
                    } = found;
                    let volume = brep_volume_default(k, &mut taken, VOLUME_ACCURACY)?;
                    return Ok(Tried::Made(Box::new(piece), Box::new(taken), volume));
                }
                _ => return Ok(Tried::Blocked),
            }
        } else {
            let mut sides = outer.sides;
            for i in found.past {
                match sides.get_mut(i) {
                    Some(side) if !side.ends && reaches(b, side.face, wall, distance)? => {
                        side.ends = true;
                    }
                    _ => return Ok(Tried::Blocked),
                }
            }
            sides
        };
        let Some(next) = corners(sides, wall.normal, distance, b.tolerance(), b)? else {
            return Ok(Tried::Unknown);
        };
        outer = next;
    }
    Ok(Tried::Unknown)
}

/// Whether the flat face `g` beside `wall` has a corner as far as the wall goes in its move. If not,
/// the wall goes past that face's end, and the strip does not end at it.
fn reaches(b: &Brep, g: FaceId, wall: &consumed::Plane, distance: f64) -> Result<bool> {
    let tol = b.tolerance();
    for v in face::p4::vertices(b, g, None, false, None)? {
        let off = (vertex::point(b, v)? - wall.origin).dot(wall.normal);
        if off * distance.signum() >= distance.abs() - tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The strip that the tool of `outer` takes, round what `outlines` says stands in it. `None` where it
/// takes nothing at the wall `f`.
///
/// # Errors
///
/// Those of building the tool, of the Booleans and of the topology walk.
fn strip_of(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    (outer, outlines): (&Outline, &Outlines),
    across: &[Across],
    distance: f64,
) -> Result<Option<Strip>> {
    let mut near = met_by(b, f)?;
    near.extend(across.iter().filter(|a| a.with.is_some()).map(|a| a.face));

    let all = faces(b, None)?;
    if outlines.asks {
        // (a cylinder is often two faces, and a rib or a hole can keep one of them off the wall)
        let tol = b.tolerance();
        let mut round = Vec::new();
        for &g in &near {
            round.extend(holes::cylinder_of(k, b, g, tol)?);
        }
        for &g in &all {
            if let Some(c) = holes::cylinder_of(k, b, g, tol)? {
                if round.iter().any(|d| d.is_the_same(&c, tol)) {
                    near.insert(g);
                }
            }
        }
    }
    let number = |g: FaceId| {
        let at = all.iter().position(|&h| h == g);
        at.and_then(|i| i64::try_from(i + 1).ok())
            .ok_or_else(|| SolidError::invalid_input(OP, "a face beside the wall not in the body"))
    };
    let mut tool = solid_of(k, b, f, outer, distance, &number)?;
    for side in outer.sides.iter().filter(|s| !s.folds.is_empty()) {
        let Some(past) = past_a_fold(k, b, side, outer, distance, &number)? else {
            return Ok(None);
        };
        for block in past {
            tool = boolean_difference(k, tool, block)?;
        }
    }
    for post in &outlines.standing {
        let kept = solid_of(k, b, f, post, distance, &number)?;
        tool = boolean_difference(k, tool, kept)?;
    }
    for (g, cylinder) in &outlines.rounds {
        let Some(kept) = round_of(k, b, f, (*g, cylinder), distance, number(*g)?)? else {
            return Ok(None);
        };
        tool = boolean_difference(k, tool, kept)?;
    }
    for edges in &outlines.mixed {
        let kept = mixed_of(k, b, f, edges, distance, &number)?;
        tool = boolean_difference(k, tool, kept)?;
    }
    let mut marked = b.clone_standing_for_self()?;
    for &g in &all {
        mark(&mut marked, g, number(g)?)?;
    }
    // what the tool takes of the body, or of the empty space beside it
    let cuts = distance < 0.0;
    let mut strip = if cuts {
        boolean_intersection(k, marked, tool.clone_standing_for_self()?)?
    } else {
        boolean_difference(k, tool.clone_standing_for_self()?, marked)?
    };
    let own = number(f)?;
    // the pieces on the wall itself, not those on its plane elsewhere
    let (mut on_wall, mut on_plane) = (Vec::new(), Vec::new());
    for g in faces(&strip, None)? {
        let from = marks(&strip, g);
        if from.contains(&own) {
            on_wall.push(g);
        } else if from.contains(&OLD_PLACE) {
            on_plane.push(g);
        }
    }
    // (a Boolean may keep only the tool's mark where the two faces lie on each other)
    if on_wall.is_empty() {
        on_wall = on_plane;
    }
    if on_wall.is_empty() {
        return Ok(None);
    }
    let others = other_lumps_apart(k, &mut strip, &on_wall)?.is_some();
    let allowed: Vec<i64> = near
        .iter()
        .map(|&g| number(g))
        .chain([Ok(NEW_PLACE), Ok(OLD_PLACE)])
        .collect::<Result<_>>()?;
    let (mut arrives, mut touches, mut past) = (false, false, BTreeSet::new());
    for g in faces(&strip, None)? {
        let from = marks(&strip, g);
        past.extend(
            from.iter()
                .filter(|&&m| m != OLD_PLACE)
                .filter_map(|&m| usize::try_from(FIRST_SIDE - m).ok()),
        );
        touches |= from.is_empty() || !from.iter().all(|m| allowed.contains(m));
        arrives |= from.contains(&NEW_PLACE);
    }
    let mut piece = if others {
        strip.clone_standing_for_self()?
    } else {
        tool
    };
    unmark(&mut piece)?;
    Ok(Some(Strip {
        piece,
        taken: strip,
        clean: arrives && !touches,
        past,
    }))
}

/// The solids that a tool made wide at `side` loses, so that it ends at the side's face and at the
/// faces that one folds into: past any of them at a ridge of the kept shape, past all of them at a
/// valley. `None` where the wall itself lies past them, or ridges and valleys meet.
fn past_a_fold(
    k: &mut Kernel,
    b: &Brep,
    side: &Side,
    outer: &Outline,
    distance: f64,
    number: &dyn Fn(FaceId) -> Result<i64>,
) -> Result<Option<Vec<Brep>>> {
    let tol = b.tolerance();
    let ridge = side.folds.iter().all(|f| f.ridge);
    if !ridge && side.folds.iter().any(|f| f.ridge) {
        return Ok(None);
    }
    // a strip that is added ends where the material behind the faces does, one that is cut off
    // where the material before them begins
    let (each, away) = (ridge == (distance > 0.0), distance.signum());
    let mut planes = Vec::new();
    for face in [side.face]
        .into_iter()
        .chain(side.folds.iter().map(|f| f.face))
    {
        let Some(plane) = consumed::plane(b, face)? else {
            return Ok(None);
        };
        planes.push((face, plane.origin, plane.normal * away));
    }
    let past = |p: Point3| {
        let mut off = planes.iter().map(|&(_, o, n)| (p - o).dot(n) > tol);
        if each {
            off.any(|past| past)
        } else {
            off.all(|past| past)
        }
    };
    if outer.sides.iter().any(|s| past(s.from)) {
        return Ok(None);
    }
    // blocks wide enough to hold all of the tool that lies past the plane
    let reach = outer
        .old
        .iter()
        .chain(&outer.new)
        .fold(0.0_f64, |far, &p| far.max((p - side.from).length()));
    let mut blocks = Vec::new();
    for (face, origin, away) in planes {
        let at = side.from - away * (side.from - origin).dot(away);
        blocks.push(block_on(k, at, away, 3.0 * reach, number(face)?)?);
    }
    if each {
        return Ok(Some(blocks));
    }
    let mut blocks = blocks.into_iter();
    let Some(mut both) = blocks.next() else {
        return Ok(None);
    };
    for block in blocks {
        both = boolean_intersection(k, both, block)?;
    }
    Ok(Some(vec![both]))
}

/// The cube of `size` standing on the plane through `at` square to `away`, on the side it points to
/// and about `at`: the face on the plane marked `own`, every other one as outside.
fn block_on(k: &mut Kernel, at: Point3, away: Vec3, size: f64, own: i64) -> Result<Brep> {
    // square to the axis the way is farthest from
    let (x, y, z) = (away.x.abs(), away.y.abs(), away.z.abs());
    let axis = if x <= y && x <= z {
        Vec3::new(1.0, 0.0, 0.0)
    } else if y <= z {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let across = away.cross(axis).unitize()?;
    let over = away.cross(across);
    let half = 0.5 * size;
    let corner = |u: f64, v: f64, up: f64| at + across * (u * half) + over * (v * half) + away * up;
    let ring = |up: f64| {
        [
            corner(-1.0, -1.0, up),
            corner(1.0, -1.0, up),
            corner(1.0, 1.0, up),
            corner(-1.0, 1.0, up),
        ]
    };
    let (foot, top) = (ring(0.0), ring(size));
    let mut polygons = vec![top.to_vec(), foot.iter().rev().copied().collect()];
    let next = |r: [Point3; 4]| r.into_iter().cycle().skip(1);
    for (((a, c), d), e) in foot.into_iter().zip(next(foot)).zip(next(top)).zip(top) {
        polygons.push(vec![a, c, d, e]);
    }
    let mut made = planar_polyhedron(k, &polygons)?;
    for g in faces(&made, None)? {
        let mut on_foot = true;
        for v in face::p4::vertices(&made, g, None, false, None)? {
            on_foot &= (vertex::point(&made, v)? - at).dot(away).abs() < half;
        }
        mark(&mut made, g, if on_foot { own } else { OUTSIDE })?;
    }
    Ok(made)
}

/// The faces of `b` that the strip may cut through: those that meet the wall `f`, at an edge or a
/// corner, and those one of them folds into, turning no more than [`FOLD_COS`] says.
fn met_by(b: &Brep, f: FaceId) -> Result<BTreeSet<FaceId>> {
    let mut near: BTreeSet<FaceId> = BTreeSet::new();
    for v in face::p4::vertices(b, f, None, false, None)? {
        near.extend(vertex::faces(b, v)?);
    }
    let mut folds: BTreeSet<FaceId> = BTreeSet::new();
    for &g in near.iter().filter(|&&g| g != f) {
        let Some(one) = consumed::plane(b, g)? else {
            continue;
        };
        for e in face::p4::edges(b, g, None, false, None)? {
            let Some(x) = face_across(b, e, g)? else {
                continue;
            };
            if consumed::plane(b, x)?.is_some_and(|p| p.normal.dot(one.normal) >= FOLD_COS) {
                folds.insert(x);
            }
        }
    }
    near.extend(folds);
    Ok(near)
}

/// Whether the fold between the face beside side `i` of `sides` and the plane `other` runs on to the
/// wall moved by `by` between the ends it has there. Only then it stays a fold: else the wall takes
/// the face beside it along as it is.
fn meets_the_wall(sides: &[Side], i: usize, other: consumed::Plane, by: Vec3) -> bool {
    let count = sides.len();
    let (Some(side), Some(last), Some(next)) = (
        sides.get(i),
        sides.get((i + count - 1) % count),
        sides.get((i + 1) % count),
    ) else {
        return false;
    };
    // where a plane cuts the side's line in the wall's new place, along the side. That line lies on
    // the plane of the face beside it, so `other` cuts it at the fold
    let from = side.from + side.out * side.shift + by;
    let at = |origin: Point3, normal: Vec3| {
        let turn = side.along.dot(normal);
        (turn.abs() > SAME_DIRECTION).then(|| (origin - from).dot(normal) / turn)
    };
    let end = |s: &Side| at(s.from + s.out * s.shift + by, s.out);
    match (at(other.origin, other.normal), end(last), end(next)) {
        (Some(fold), Some(low), Some(high)) => low < fold && fold < high,
        _ => false,
    }
}

/// The face across a corner of four edges from the wall, and the one of the two faces between them
/// that it is the other half of: the strip ends at both of them together. `None` where it ends at
/// neither with it.
struct Across {
    at: VertexId,
    face: FaceId,
    with: Option<FaceId>,
    /// The one it may belong to as well, where the corner can be read in two ways.
    or_with: Option<FaceId>,
}

/// The faces across the corners of four edges of the wall `f`. `None` where one of them does not
/// tell.
///
/// The faces `y` and `g` lie beside the wall `f` at the corner and `x` across it. Near the corner the
/// solid is made of the four half-spaces, and which of its edges are convex says how: with only the
/// edge of `f` and `g` concave it is `(f or g) and y and x`, so that what is added at `f` ends at
/// `y` and `x` together. Where convex and concave edges take turns it is a fold beside a wall's
/// corner, `(f or g) and (y or x)`, as well as two blocks that meet there, `(f and y) or (x and g)`.
/// The faces that turn less from each other belong together then.
fn faces_across(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<Vec<Across>>> {
    let mut found = Vec::new();
    for v in face::p4::vertices(b, f, None, false, None)? {
        let edges = vertex::edges(b, v, None)?;
        if edges.len() != 4 {
            continue;
        }
        // each edge with its two faces, whether it is convex, and how far it turns
        let mut each = Vec::new();
        for &e in &edges {
            let [one, other] = edge::faces(b, e, None)?[..] else {
                return Ok(None);
            };
            let (Some(p), Some(q)) = (consumed::plane(b, one)?, consumed::plane(b, other)?) else {
                return Ok(None);
            };
            let mut convex = None;
            for u in edge::edgeuses(b, e, None, None)? {
                if eu::faceuse(b, u)? == face::p2::outer_faceuse(b, one)? {
                    convex = Some(is_convex_radial_sector(k, b, u, 5, false, FLAT_DEG)?);
                }
            }
            let Some(convex) = convex else {
                return Ok(None);
            };
            let turn = det::atan2(p.normal.cross(q.normal).length(), p.normal.dot(q.normal));
            each.push(([one, other], convex, turn));
        }
        let beside: Vec<_> = each
            .iter()
            .filter(|(faces, ..)| faces.contains(&f))
            .collect();
        let beyond: Vec<_> = each
            .iter()
            .filter(|(faces, ..)| !faces.contains(&f))
            .collect();
        let (&[fy, fg], &[one, two]) = (&beside[..], &beyond[..]) else {
            return Ok(None);
        };
        let of = |faces: [FaceId; 2]| faces.into_iter().find(|&h| h != f);
        let (Some(y), Some(g)) = (of(fy.0), of(fg.0)) else {
            return Ok(None);
        };
        let (yx, xg) = if one.0.contains(&y) {
            (one, two)
        } else {
            (two, one)
        };
        let Some(x) = yx.0.into_iter().find(|&h| h != y) else {
            return Ok(None);
        };
        if y == g
            || x == f
            || x == g
            || !yx.0.contains(&y)
            || !xg.0.contains(&x)
            || !xg.0.contains(&g)
        {
            return Ok(None);
        }
        let nearer = if yx.2 <= xg.2 { y } else { g };
        // as the fold of a floor, told by its two creases, the edges across from each other
        let less = |a: [f64; 2], b: [f64; 2]| {
            let [least, most] = [b[0].min(b[1]), a[0].max(a[1])];
            most - least <= CREASE_OVER_DEG.to_radians()
                && b[0] + b[1] - a[0] - a[1] > CREASE_DEG.to_radians()
        };
        let mut or_with = None;
        let with = match (fy.1 == fg.1, yx.1 == xg.1) {
            // all alike, or `f` or `x` alone against the others
            (true, true) => (fy.1 == yx.1).then_some(nearer),
            // one edge unlike the others
            (true, false) => Some(if yx.1 == fy.1 { g } else { y }),
            (false, true) => Some(if fy.1 == yx.1 { y } else { g }),
            (false, false) if fy.1 == yx.1 => Some(nearer),
            // convex and concave by turns
            (false, false) => {
                let (fold, blocks) = ([yx.2, fg.2], [fy.2, xg.2]);
                let (with, other, creases) = if less(fold, blocks) {
                    (y, g, fold)
                } else if less(blocks, fold) {
                    (g, y, blocks)
                } else {
                    return Ok(None);
                };
                // leaning steps can have the very same corner, but two faces across it that are
                // near level with each other
                let gentle = creases[0].min(creases[1]) < GENTLE_DEG.to_radians();
                let most = det::sin(if gentle { LEVEL_DEG } else { LEANING_DEG }.to_radians());
                for (one, another) in [(f, x), (y, g)] {
                    let (Some(p), Some(q)) =
                        (consumed::plane(b, one)?, consumed::plane(b, another)?)
                    else {
                        return Ok(None);
                    };
                    if p.normal.cross(q.normal).length() <= most {
                        or_with = Some(other);
                    }
                }
                Some(with)
            }
        };
        found.push(Across {
            at: v,
            face: x,
            with,
            or_with,
        });
    }
    Ok(Some(found))
}

/// Whether at the corner `v` of the wall `f` the face `x` goes on from `g`, a face beside the wall:
/// `x` does not meet the wall along an edge there, and turns less from `g` than from any other face
/// it meets there. (One that turns less from another face only cuts `g` off.)
fn folds_into(b: &Brep, f: FaceId, g: FaceId, x: FaceId, v: VertexId) -> Result<bool> {
    let (Some(one), Some(other)) = (consumed::plane(b, x)?, consumed::plane(b, g)?) else {
        return Ok(true);
    };
    let near = one.normal.dot(other.normal);
    for e in vertex::edges(b, v, None)? {
        let Some(y) = face_across(b, e, x)? else {
            continue;
        };
        if y == f {
            return Ok(false);
        }
        if y != g && consumed::plane(b, y)?.is_some_and(|p| p.normal.dot(one.normal) > near) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// How the strip's ends look, found by [`folded_ends`].
enum Ends {
    /// Each lies on the faces it ends at.
    Good,
    /// Some face folds at a corner of the wall: the sides, with those folds.
    Folded(Vec<Side>),
    /// Some end goes past a face that is no gentle fold, or a post's end past a fold.
    Bad,
}

/// Whether the ends of `strip` lie on the faces beside the wall `f`. Where such a face turns into
/// another one at a corner of the wall, and the strip's end, carried on as if it did not, goes past
/// that one's plane, the strip has to end there too.
fn folded_ends(
    b: &Brep,
    f: FaceId,
    (outer, outlines): (&Outline, &Outlines),
    across: &[Across],
    strip: &Brep,
    by: Vec3,
) -> Result<Ends> {
    let tol = b.tolerance();
    let all = faces(b, None)?;
    let posts = outlines.standing.iter().flat_map(|o| &o.sides).cloned();
    let count = outer.sides.len();
    let number = |g: FaceId| {
        let at = all.iter().position(|&h| h == g);
        at.and_then(|i| i64::try_from(i + 1).ok())
    };
    let (mut folded, mut bad) = (false, false);
    let mut each: Vec<Side> = outer.sides.iter().cloned().chain(posts).collect();
    for (i, side) in each.iter_mut().enumerate().filter(|(_, s)| s.ends) {
        let own = number(side.face);
        let mut end: Vec<Vec<Point3>> = Vec::new();
        for g in faces(strip, None)? {
            if own.is_some_and(|own| marks(strip, g).contains(&own)) {
                let mut at = Vec::new();
                for v in face::p4::vertices(strip, g, None, false, None)? {
                    at.push(vertex::point(strip, v)?);
                }
                end.push(at);
            }
        }
        // each face that shares an edge with the side's own at a corner of the wall there, and the
        // way from that corner along the wall
        let mut beside: Vec<(FaceId, Vec3)> = Vec::new();
        // a fold that runs on along the wall's own edge: whether the strip lies before it or past
        // it is not told by the wall
        let mut runs_along: Vec<FaceId> = Vec::new();
        for &e in &side.edges {
            let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
                return Ok(Ends::Bad);
            };
            let run = vertex::point(b, t)? - vertex::point(b, s)?;
            for (v, inward) in [(s, run), (t, -run)] {
                for along in vertex::edges(b, v, None)? {
                    let Some(x) = face_across(b, along, side.face)? else {
                        continue;
                    };
                    let known = across.iter().find(|a| a.at == v && a.face == x);
                    if x == f
                        || outlines.passed.contains(&x)
                        || match known {
                            Some(a) => a.with != Some(side.face),
                            None => !folds_into(b, f, side.face, x, v)?,
                        }
                    {
                        continue;
                    }
                    if !beside.iter().any(|&(had, _)| had == x) {
                        beside.push((x, inward));
                    }
                    if let (Some(p), Some(q)) = edge::start_end_vertices(b, along)? {
                        let way = vertex::point(b, q)? - vertex::point(b, p)?;
                        if way.cross(inward).length()
                            <= SAME_DIRECTION * way.length() * inward.length()
                        {
                            runs_along.push(x);
                        }
                    }
                }
            }
        }
        let Some(own) = consumed::plane(b, side.face)? else {
            return Ok(Ends::Bad);
        };
        for (x, inward) in beside {
            let Some(plane) = consumed::plane(b, x)? else {
                return Ok(Ends::Bad);
            };
            if runs_along.contains(&x) {
                bad = true;
                continue;
            }
            let goes_past = end.iter().any(|at| {
                let off = at.iter().map(|&p| (p - plane.origin).dot(plane.normal));
                let (low, high) = off.fold((0.0_f64, 0.0_f64), |(l, h), d| (l.min(d), h.max(d)));
                low < -tol && high > tol
            });
            if !goes_past || side.folds.iter().any(|had| had.face == x) {
                continue;
            }
            if i < count && !meets_the_wall(&outer.sides, i, plane, by) {
                continue;
            }
            let told = across
                .iter()
                .any(|a| a.face == x && a.with == Some(side.face));
            if i >= count || (!told && plane.normal.dot(own.normal) < FOLD_COS) {
                bad = true;
                continue;
            }
            folded = true;
            side.folds.push(Fold {
                face: x,
                ridge: inward.dot(plane.normal) < 0.0,
            });
        }
    }
    if folded {
        each.truncate(count);
        return Ok(Ends::Folded(each));
    }
    Ok(if bad { Ends::Bad } else { Ends::Good })
}

/// The accuracy the volumes are read to, and how far they may be apart, as a part of the body's.
const VOLUME_ACCURACY: f64 = 1.0e-9;
const VOLUME_SLACK: f64 = 1.0e-7;
/// How far two of them may be apart by that accuracy alone.
const VOLUME_NOISE: f64 = 4.0 * VOLUME_ACCURACY;
/// How far two areas may be apart, as a part of one, where the bodies' faces are the same. (Faces that
/// the move does not touch are read alike in both.)
const SAME_AREA: f64 = 1.0e-12;

/// Whether some corner of `f` has four edges or more.
fn crowded_corner(b: &Brep, f: FaceId) -> Result<bool> {
    for v in face::p4::vertices(b, f, None, false, None)? {
        if vertex::edges(b, v, None)?.len() > 3 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The outer outline of the wall `f`, and what the strip goes round: a boss or rib that stands on a
/// wall moved in, a hole in a wall moved out. A loop that the strip only passes is in none of them.
/// `None` for a neighbour this does not take.
fn outlines(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    normal: Vec3,
    distance: f64,
) -> Result<Option<Outlines>> {
    let tol = b.tolerance();
    let Some(fu) = face::p2::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let mut outer = None;
    let mut standing = Vec::new();
    let mut rounds = Vec::new();
    let mut loops = Vec::new();
    for lu in eu::faceuse_loopuses(b, fu, false, None)? {
        let mut edges = Vec::new();
        for u in eu::loopuse_edgeuses(b, lu)? {
            let Some(e) = eu::edge(b, u)? else {
                return Ok(None);
            };
            edges.push(e);
        }
        loops.push(edges);
    }
    // the outer loop goes round the others, and the wall is on the left of each
    let (mut widest, mut outermost) = (0.0_f64, 0);
    for (i, edges) in loops.iter().enumerate() {
        let area = twice_area(&loop_corners(b, edges)?.unwrap_or_default(), normal);
        if area.abs() > widest.abs() {
            (widest, outermost) = (area, i);
        }
    }
    if widest < 0.0 {
        for edges in &mut loops {
            edges.reverse();
        }
    }
    let (mut mixed, mut passed, mut asks) = (Vec::new(), Vec::new(), false);
    // the places on the wall that its inner loops reach, each with a radius about it
    let mut inside: Vec<(Point3, f64)> = Vec::new();
    // what may tell that no strip is needed for the round ones; `None` where something is not read
    let mut on_wall: Option<(Vec<RoundOnWall>, Vec<EdgeOnWall>)> = Some((Vec::new(), Vec::new()));
    for (i, edges) in loops.into_iter().enumerate() {
        let is_outer = i == outermost;
        if !is_outer {
            for &e in &edges {
                if let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? {
                    inside.push((vertex::point(b, s)?, 0.0));
                    inside.push((vertex::point(b, t)?, 0.0));
                }
            }
        }
        match round_loop(k, b, f, &edges, distance, tol)? {
            Some(found) if !is_outer => {
                let (g, cylinder, stands) = match found {
                    RoundLoop::Passes(g, cylinder) => (g, cylinder, false),
                    RoundLoop::Stands(g, cylinder) => (g, cylinder, true),
                };
                let square = cylinder.axis.dot(normal);
                if square.abs() >= STEEPEST_ROUND {
                    let along = (first_point(b, f)? - cylinder.origin).dot(normal) / square;
                    let at = cylinder.origin + cylinder.axis * along;
                    inside.push((at, cylinder.radius));
                    if let Some((rounds, _)) = &mut on_wall {
                        rounds.push((at, cylinder, stands));
                    }
                } else {
                    on_wall = None;
                }
                if stands {
                    rounds.push((g, cylinder));
                }
                continue;
            }
            _ => {}
        }
        let Some(found) = loop_sides(k, b, f, &edges, normal, distance)? else {
            return Ok(None);
        };
        let round = found.iter().any(|s| matches!(s, LoopSide::Round(..)));
        asks |= round;
        on_wall = match (on_wall.take(), edges_on_wall(&found, normal, tol)) {
            (Some((rounds, mut edges)), Some(found)) => {
                edges.extend(found);
                Some((rounds, edges))
            }
            _ => None,
        };
        if !is_outer {
            let stands = |s: &LoopSide| match s {
                LoopSide::Flat(s) => s.ends,
                &LoopSide::Round(.., stands) => stands,
            };
            if !found.iter().any(stands) {
                continue;
            }
            if round && distance > 0.0 {
                // the holes go on; what stands beside them is met by the strip
                for s in found {
                    match s {
                        LoopSide::Round(g, cylinder, true) => rounds.push((g, cylinder)),
                        LoopSide::Flat(s) if s.ends => return Ok(None),
                        _ => {}
                    }
                }
                continue;
            }
            if round {
                let wall = consumed::plane(b, f)?;
                for s in &found {
                    let (g, square) = match s {
                        LoopSide::Flat(s) => (s.face, s.shift.abs() <= tol),
                        LoopSide::Round(g, c, _) => (*g, c.is_square_to(normal)),
                    };
                    // (a hole beside a post has to go on as far as the wall does)
                    let on = match &wall {
                        Some(wall) => stands(s) || reaches(b, g, wall, distance)?,
                        None => false,
                    };
                    if !square || !on {
                        return Ok(None);
                    }
                }
                mixed.push(edges);
                continue;
            }
        }
        let flat = |s: &LoopSide| match s {
            LoopSide::Flat(s) => Some(s.clone()),
            LoopSide::Round(..) => None,
        };
        let mut plain = found.iter().map(flat).collect::<Option<Vec<Side>>>();
        if !is_outer && !plain.iter().flatten().all(|s| s.ends) {
            return Ok(None);
        }
        let mut outline = None;
        if let Some(sides) = &mut plain {
            joined(sides, tol);
            outline = corners(sides.clone(), normal, distance, tol, b)?;
        }
        if is_outer && outline.is_none() {
            // a rib or a slot at the wall's edge is only passed: the edge goes on behind it, and so
            // does a hole that runs into the rib
            for s in &found {
                match s {
                    &LoopSide::Round(g, cylinder, true) => {
                        if distance < 0.0 {
                            return Ok(None);
                        }
                        rounds.push((g, cylinder));
                    }
                    &LoopSide::Round(g, ..) => passed.push(g),
                    LoopSide::Flat(s) if !s.ends => passed.push(s.face),
                    LoopSide::Flat(_) => {}
                }
            }
            let Some(mut sides) = without_the_passed(&found, tol) else {
                return Ok(None);
            };
            asks = true;
            joined(&mut sides, tol);
            outline = corners(sides, normal, distance, tol, b)?;
        }
        let Some(outline) = outline else {
            return Ok(None);
        };
        if is_outer {
            outer = Some(outline);
        } else {
            standing.push(outline);
        }
    }
    let Some(outer) = outer else {
        return Ok(None);
    };
    asks |= outer.sides.iter().any(|s| {
        s.ends
            && inside
                .iter()
                .any(|&(p, radius)| (p - s.from).dot(s.out) + radius > s.shift.min(0.0) + tol)
    });
    let clear = match &on_wall {
        Some((all, edges)) if !asks && !rounds.is_empty() => {
            stand_clear(k, b, f, (normal, distance), all, edges)?
        }
        _ => false,
    };
    asks |= !rounds.is_empty();
    Ok(Some(Outlines {
        outer,
        standing,
        rounds,
        mixed,
        passed,
        asks,
        clear,
    }))
}

/// The straight sides `found` of a loop as edges of the wall. `None` where one is round, or where two
/// that follow each other along one line move apart.
fn edges_on_wall(found: &[LoopSide], normal: Vec3, tol: f64) -> Option<Vec<EdgeOnWall>> {
    let sides = found
        .iter()
        .map(|s| match s {
            LoopSide::Flat(s) => Some(s),
            LoopSide::Round(..) => None,
        })
        .collect::<Option<Vec<&Side>>>()?;
    // the end of each side, and how far that goes
    let mut ends = Vec::new();
    for (s, t) in sides.iter().zip(sides.iter().cycle().skip(1)) {
        let (p, q) = (s.from + s.out * s.shift, t.from + t.out * t.shift);
        let turn = s.along.cross(t.along).dot(normal);
        let to = if turn.abs() > SAME_DIRECTION {
            p + s.along * ((q - p).cross(t.along).dot(normal) / turn)
        } else if (q - p).dot(s.out).abs() <= tol {
            q
        } else {
            return None;
        };
        ends.push((t.from, (to - t.from).length()));
    }
    let before = ends.last().copied();
    Some(
        before
            .iter()
            .chain(&ends)
            .zip(&ends)
            .map(|(&(from, one), &(to, other))| (from, to, one.max(other)))
            .collect(),
    )
}

/// Whether nothing reaches the `rounds` of the wall `f` that the strip would go round while the wall
/// moves by `distance` along `normal`: each is square to the wall, so it stays where it is, and the
/// wall's other loops and the body's other faces stay [`CLEAR`] of it from the old place to the new
/// one. The caller's own move only makes such a hole or post longer or shorter, and one strip for
/// each of some hundred holes takes longer than the move itself.
///
/// `false` where that is not certain.
fn stand_clear(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    (normal, distance): (Vec3, f64),
    rounds: &[RoundOnWall],
    edges: &[EdgeOnWall],
) -> Result<bool> {
    let tol = b.tolerance();
    let clear = CLEAR * tol;
    if !rounds.iter().all(|(_, c, _)| c.is_square_to(normal)) {
        return Ok(false);
    }
    let mut others = Vec::new();
    for g in faces(b, None)? {
        if g != f {
            others.push((g, consumed::plane(b, g)?, holes::cylinder_of(k, b, g, tol)?));
        }
    }
    for (i, (at, own, _)) in rounds.iter().enumerate().filter(|(_, r)| r.2) {
        let reach = own.radius + clear;
        let meets = |(j, (other, c, _)): (usize, &RoundOnWall)| {
            i != j && (*other - *at).length() <= reach + c.radius
        };
        if rounds.iter().enumerate().any(meets) {
            return Ok(false);
        }
        let runs_in = |&(from, to, drift): &EdgeOnWall| {
            let run = to - from;
            let part = (*at - from).dot(run) / run.dot(run).max(f64::MIN_POSITIVE);
            (from + run * part.clamp(0.0, 1.0) - *at).length() <= reach + drift
        };
        if edges.iter().any(runs_in) {
            return Ok(false);
        }
        // what it goes through on the way
        let ends = [*at, *at + normal * distance];
        let mut way = Extent3d::default();
        let wide = |n: f64| reach * (1.0 - n * n).max(0.0).sqrt() + clear;
        let half = Vec3::new(wide(normal.x), wide(normal.y), wide(normal.z));
        for p in ends {
            way.add_point(p + half);
            way.add_point(p - half);
        }
        for (g, plane, cylinder) in &others {
            if cylinder.is_some_and(|c| c.is_the_same(own, tol)) {
                continue;
            }
            let misses = if let Some(p) = plane {
                let wide = reach * p.normal.cross(normal).length() + clear;
                let [one, other] = ends.map(|q| (q - p.origin).dot(p.normal));
                one.min(other) > wide || one.max(other) < -wide
            } else if let Some(c) = cylinder.filter(|c| c.is_square_to(normal)) {
                let off = c.off_axis(*at);
                off > c.radius + reach || off + reach < c.radius
            } else {
                false
            };
            if !misses && !face_reach_box(k, b, *g)?.are_disjoint(&way, 0.0) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the wall `f` has an inner loop, or an edge or a corner past a plain outline's: the only
/// walls with plain corners that can run into a loop of their own.
fn has_more_than_corners(b: &Brep, f: FaceId) -> Result<bool> {
    let Some(fu) = face::p2::outer_faceuse(b, f)? else {
        return Ok(false);
    };
    let loops = eu::faceuse_loopuses(b, fu, false, None)?;
    let Some(&first) = loops.first() else {
        return Ok(false);
    };
    Ok(loops.len() > 1 || eu::loopuse_edgeuses(b, first)?.len() > 4)
}

/// Whether an end of `strip` on a face beside the wall `f` goes on past the end of that face, where it
/// folds into another flat one away from the wall.
fn goes_past_a_fold(
    b: &Brep,
    f: FaceId,
    (outer, outlines): (&Outline, &Outlines),
    strip: &Brep,
) -> Result<bool> {
    let tol = b.tolerance();
    let all = faces(b, None)?;
    for side in outer.sides.iter().filter(|s| s.ends) {
        let own = all.iter().position(|&g| g == side.face);
        let Some(own) = own.and_then(|i| i64::try_from(i + 1).ok()) else {
            return Ok(true);
        };
        let mut end = Vec::new();
        for g in faces(strip, None)? {
            if marks(strip, g).contains(&own) {
                for v in face::p4::vertices(strip, g, None, false, None)? {
                    end.push(vertex::point(strip, v)?);
                }
            }
        }
        let mut wall = Vec::new();
        for &e in &side.edges {
            if let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? {
                wall.extend([vertex::point(b, s)?, vertex::point(b, t)?]);
            }
        }
        for e in face::p4::edges(b, side.face, None, false, None)? {
            let Some(g) = face_across(b, e, side.face)? else {
                continue;
            };
            if g == f || outlines.passed.contains(&g) || outer.sides.iter().any(|s| s.face == g) {
                continue;
            }
            let Some(plane) = consumed::plane(b, g)? else {
                continue;
            };
            let off = |p: &Point3| (*p - plane.origin).dot(plane.normal);
            // the wall's edge on one side of that face, and the strip's end past it (where the edge
            // itself has both sides, as one beside a valley can, the face says nothing)
            let (low, high) = wall
                .iter()
                .map(off)
                .fold((0.0_f64, 0.0_f64), |(l, h), d| (l.min(d), h.max(d)));
            let past = |p: &Point3| {
                (high > tol && low >= -tol && off(p) < -tol)
                    || (low < -tol && high <= tol && off(p) > tol)
            };
            if end.iter().any(past) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A point of the flat face `f`.
fn first_point(b: &Brep, f: FaceId) -> Result<Point3> {
    consumed::plane(b, f)?
        .map(|plane| plane.origin)
        .ok_or_else(|| SolidError::invalid_input(OP, "the wall is not flat"))
}

/// The straight sides of an outer loop without the runs of sides that the strip only passes, where
/// the edge before such a run goes on in one line after it. `None` where a round side stays.
fn without_the_passed(found: &[LoopSide], tol: f64) -> Option<Vec<Side>> {
    let ends = |s: &LoopSide| match s {
        LoopSide::Flat(s) if s.ends => Some(s.clone()),
        _ => None,
    };
    // start at a side the strip ends at, so that no run goes over the end of the list
    let start = found.iter().position(|s| ends(s).is_some())?;
    let mut out: Vec<Side> = Vec::new();
    let mut run: Vec<&LoopSide> = Vec::new();
    for s in found.iter().cycle().skip(start).take(found.len() + 1) {
        let Some(next) = ends(s) else {
            run.push(s);
            continue;
        };
        if let (Some(last), false) = (out.last(), run.is_empty()) {
            let gap = next.from - last.from;
            let one = last.along.cross(next.along).length() <= SAME_DIRECTION
                && last.along.dot(next.along) > 0.0
                && gap.dot(last.out).abs() <= tol
                && gap.dot(last.along) > tol
                && (last.shift - next.shift).abs() <= tol;
            if !one {
                for s in &run {
                    match s {
                        LoopSide::Flat(s) => out.push(s.clone()),
                        LoopSide::Round(..) => return None,
                    }
                }
            }
            run.clear();
        }
        out.push(next);
    }
    // (the first side came round again)
    out.pop();
    Some(out)
}

/// What the strip does with the loop `edges` of `f` where that is a round hole or post: a wall moved
/// in passes a hole and leaves a post standing, one moved out the other way about. `None` for a loop
/// that is not on cylinders, or not on one where it has to stand.
fn round_loop(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    distance: f64,
    tol: f64,
) -> Result<Option<RoundLoop>> {
    let mut found: Option<(FaceId, holes::Cylinder)> = None;
    let (mut passes, mut one) = (true, true);
    for &e in edges {
        let Some(g) = face_across(b, e, f)? else {
            return Ok(None);
        };
        let Some(c) = holes::cylinder_of(k, b, g, tol)? else {
            return Ok(None);
        };
        let Some(post) = is_boss(k, b, g, (c.origin, c.axis, c.radius))? else {
            return Ok(None);
        };
        passes &= post == (distance > 0.0);
        match &found {
            Some((_, had)) => {
                one &= had.is_the_same(&c, tol);
            }
            None => found = Some((g, c)),
        }
    }
    Ok(match found {
        Some((g, c)) if passes => Some(RoundLoop::Passes(g, c)),
        Some((g, c)) if one => Some(RoundLoop::Stands(g, c)),
        _ => None,
    })
}

/// The corner each edge of the loop `edges` shares with the one after it; `None` for a loop of fewer
/// than three edges, or whose edges do not follow each other.
fn loop_corners(b: &Brep, edges: &[EdgeId]) -> Result<Option<Vec<Point3>>> {
    if edges.len() < 3 {
        return Ok(None);
    }
    let mut corners = Vec::new();
    for (&e, &next) in edges.iter().zip(edges.iter().cycle().skip(1)) {
        let ((Some(s), Some(t)), (p, q)) = (
            edge::start_end_vertices(b, e)?,
            edge::start_end_vertices(b, next)?,
        ) else {
            return Ok(None);
        };
        let Some(shared) = [t, s].into_iter().find(|&v| Some(v) == p || Some(v) == q) else {
            return Ok(None);
        };
        corners.push(vertex::point(b, shared)?);
    }
    Ok(Some(corners))
}

/// The sides of the loop `edges` of `f`, in order, with `f` on their left. `None` where an edge is
/// not between two faces, or where the face across it is neither flat nor a cylinder that stands
/// steep on `f`, or touches `f` smoothly.
fn loop_sides(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    normal: Vec3,
    distance: f64,
) -> Result<Option<Vec<LoopSide>>> {
    let tol = b.tolerance();
    let count = edges.len();
    if !(3..=MOST_SIDES).contains(&count) {
        return Ok(None);
    }
    for &e in edges {
        if !edge::is_manifold(b, e)? {
            return Ok(None);
        }
    }
    let Some(order) = loop_corners(b, edges)? else {
        return Ok(None);
    };
    let mut sides = Vec::new();
    for (i, &e) in edges.iter().enumerate() {
        let (Some(&from), Some(&to), Some(g)) = (
            order.get((i + count - 1) % count),
            order.get(i),
            face_across(b, e, f)?,
        ) else {
            return Ok(None);
        };
        let Some(beside) = consumed::plane(b, g)? else {
            let Some(c) = holes::cylinder_of(k, b, g, tol)? else {
                return Ok(None);
            };
            let Some(post) = is_boss(k, b, g, (c.origin, c.axis, c.radius))? else {
                return Ok(None);
            };
            if c.axis.dot(normal).abs() < STEEPEST_ROUND {
                return Ok(None);
            }
            sides.push(LoopSide::Round(g, c, post != (distance > 0.0)));
            continue;
        };
        let Some(curve) = edge::curve(b, e)? else {
            return Ok(None);
        };
        if !curve.is_linear(k, tol, false)?.linear {
            return Ok(None);
        }
        let run = to - from;
        if run.length() <= tol {
            return Ok(None);
        }
        let along = run.unitize()?;
        let out = along.cross(normal);
        let (across, up) = (beside.normal.dot(out), beside.normal.dot(normal));
        // (a neighbour that goes on nearly flat has no edge the strip could end at)
        if across.abs() * MOST_LEAN <= up.abs() || across.abs() <= SAME_DIRECTION {
            return Ok(None);
        }
        sides.push(LoopSide::Flat(Side {
            from,
            along,
            out,
            shift: -up * distance / across,
            // the shape falls away from the wall there: cut, it ends by itself; filled, it is
            // the empty space that goes on
            ends: (across > 0.0) == (distance > 0.0),
            face: g,
            edges: vec![e],
            folds: Vec::new(),
        }));
    }
    Ok(Some(sides))
}

/// Twice the area the closed outline through `points` goes round, counter-clockwise seen against `normal`.
fn twice_area(points: &[Point3], normal: Vec3) -> f64 {
    let Some(&first) = points.first() else {
        return 0.0;
    };
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&p, &q)| (p - first).cross(q - first).dot(normal))
        .sum()
}

/// Joins sides that go on in one line and end the strip alike.
fn joined(sides: &mut Vec<Side>, tol: f64) {
    let one = |s: &Side, t: &Side| {
        s.along.cross(t.along).length() <= SAME_DIRECTION
            && s.along.dot(t.along) > 0.0
            && s.ends == t.ends
            && (!s.ends || (s.shift - t.shift).abs() <= tol)
    };
    let mut out: Vec<Side> = Vec::new();
    for s in sides.drain(..) {
        match out.last_mut() {
            Some(last) if one(last, &s) => last.edges.extend(s.edges),
            _ => out.push(s),
        }
    }
    if out.len() > 1 {
        if let (Some(last), Some(first)) = (out.last().cloned(), out.first_mut()) {
            if one(&last, first) {
                first.from = last.from;
                first.edges.extend(last.edges);
                out.pop();
            }
        }
    }
    *sides = out;
}

/// The outline of `sides` in both planes: a side the strip ends at where its face meets each plane,
/// any other one well outside the shape. `None` where the outline does not keep its sides, or
/// crosses itself.
fn corners(
    sides: Vec<Side>,
    normal: Vec3,
    distance: f64,
    tol: f64,
    b: &Brep,
) -> Result<Option<Outline>> {
    // how far out the halves of a folded face lie over this side
    let mut rises = Vec::new();
    for s in &sides {
        let mut most = 0.0_f64;
        for fold in &s.folds {
            let Some(plane) = consumed::plane(b, fold.face)? else {
                return Ok(None);
            };
            let across = plane.normal.dot(s.out);
            if across.abs() <= SAME_DIRECTION {
                return Ok(None);
            }
            for t in &sides {
                for p in [t.from, t.from + normal * distance] {
                    most = most.max(
                        (plane.origin - p).dot(plane.normal) / across + (p - s.from).dot(s.out),
                    );
                }
            }
        }
        rises.push(most + s.shift.abs());
    }
    Ok(outline(sides, &rises, normal, distance, tol))
}

/// [`corners`], each folded side with how far its face `rises`.
fn outline(
    sides: Vec<Side>,
    rises: &[f64],
    normal: Vec3,
    distance: f64,
    tol: f64,
) -> Option<Outline> {
    let count = sides.len();
    if count < 3 {
        return None;
    }
    let lean = sides
        .iter()
        .filter(|s| !s.ends)
        .fold(0.0_f64, |most, s| most.max(s.shift.abs()));
    let clear = 2.0 * (distance.abs() + lean);
    let at = |new: bool| -> Option<Vec<Point3>> {
        let place = |i: usize, s: &Side| match (s.is_the_end(), new) {
            (false, _) if s.folds.is_empty() => clear,
            (false, _) => clear + rises.get(i).copied().unwrap_or_default(),
            (true, false) => 0.0,
            (true, true) => s.shift,
        };
        let mut points = Vec::new();
        for (i, s) in sides.iter().enumerate() {
            let j = (i + 1) % count;
            let t = sides.get(j)?;
            let (p, q) = (s.from + s.out * place(i, s), t.from + t.out * place(j, t));
            let turn = s.along.cross(t.along).dot(normal);
            points.push(if turn.abs() > SAME_DIRECTION {
                p + s.along * ((q - p).cross(t.along).dot(normal) / turn)
            } else if (q - p).dot(s.out).abs() <= tol {
                q
            } else {
                return None;
            });
        }
        // point `i` is the end of side `i`
        for (i, s) in sides.iter().enumerate() {
            let (from, to) = (points.get((i + count - 1) % count)?, points.get(i)?);
            if (*to - *from).dot(s.along) <= tol {
                return None;
            }
        }
        (!crosses_itself(&points, normal)).then_some(points)
    };
    let old = at(false)?;
    let new = at(true)?
        .into_iter()
        .map(|p| p + normal * distance)
        .collect();
    Some(Outline { sides, old, new })
}

/// Whether two sides of the closed outline through `points` that do not follow each other meet.
fn crosses_itself(points: &[Point3], normal: Vec3) -> bool {
    let count = points.len();
    let side = |a: Point3, b: Point3, p: Point3| (b - a).cross(p - a).dot(normal);
    let segment = |i: usize| Some((*points.get(i)?, *points.get((i + 1) % count)?));
    (0..count).any(|i| {
        (i + 2..count).any(|j| {
            if i == 0 && j + 1 == count {
                return false;
            }
            let (Some((a, b)), Some((c, d))) = (segment(i), segment(j)) else {
                return true;
            };
            side(a, b, c) * side(a, b, d) <= 0.0 && side(c, d, a) * side(c, d, b) <= 0.0
        })
    })
}

/// The solid between the two places of `outline`, its faces marked with what they stand for and
/// carrying what the faces of `b` they go on from carry: the new place that of the wall `f`, a side
/// the strip ends at that of the face there.
fn solid_of(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    outline: &Outline,
    distance: f64,
    number: &dyn Fn(FaceId) -> Result<i64>,
) -> Result<Brep> {
    let Outline { sides, old, new } = outline;
    let missing = || SolidError::invalid_input(OP, "an outline without its corners");
    let count = sides.len();
    let mut walls = Vec::new();
    for i in 0..count {
        let j = (i + count - 1) % count;
        let (Some(&a), Some(&c), Some(&d), Some(&e)) =
            (old.get(j), old.get(i), new.get(i), new.get(j))
        else {
            return Err(missing());
        };
        walls.push(vec![a, c, d, e]);
    }
    let mut polygons = walls.clone();
    polygons.push(old.clone());
    polygons.push(new.clone());
    // seen from outside each face goes round counter-clockwise; an inner loop goes round the other
    // way, and so does the strip on the far side of the wall
    let Some(side) = sides.first() else {
        return Err(missing());
    };
    let inner = twice_area(old, side.out.cross(side.along)) < 0.0;
    let turned = |i: usize| {
        let base = (distance < 0.0) != inner;
        // the new place faces away from the old one, and the sides go with the new place
        if i == count {
            !base
        } else {
            base
        }
    };
    for (i, polygon) in polygons.iter_mut().enumerate() {
        if turned(i) {
            polygon.reverse();
        }
    }
    let mut made = planar_polyhedron(k, &polygons)?;
    let tol = b.tolerance();
    let mut pairs = Vec::new();
    let mut roles = Vec::new();
    for g in faces(&made, None)? {
        let mut at = Vec::new();
        for v in face::p4::vertices(&made, g, None, false, None)? {
            at.push(vertex::point(&made, v)?);
        }
        let on = |polygon: &[Point3]| {
            at.iter()
                .all(|p| polygon.iter().any(|q| (*p - *q).length() <= tol))
        };
        let role = if on(new) {
            pairs.push((EntityRef::Face(f), EntityRef::Face(g)));
            NEW_PLACE
        } else if on(old) {
            OLD_PLACE
        } else {
            let i = walls.iter().position(|w| on(w)).ok_or_else(missing)?;
            let side = sides.get(i).ok_or_else(missing)?;
            if side.is_the_end() {
                pairs.push((EntityRef::Face(side.face), EntityRef::Face(g)));
                // the wall's edge there goes to the new place with it
                if let [e] = side.edges.as_slice() {
                    for made_edge in face::p4::edges(&made, g, None, false, None)? {
                        if let (Some(s), Some(t)) = edge::start_end_vertices(&made, made_edge)? {
                            let (p, q) = (vertex::point(&made, s)?, vertex::point(&made, t)?);
                            if [p, q]
                                .iter()
                                .all(|p| new.iter().any(|n| (*p - *n).length() <= tol))
                            {
                                pairs.push((EntityRef::Edge(*e), EntityRef::Edge(made_edge)));
                            }
                        }
                    }
                }
                number(side.face)?
            } else {
                i64::try_from(i).map_or(OUTSIDE, |i| FIRST_SIDE - i)
            }
        };
        roles.push((g, role));
    }
    copy_local_sweep_attributes(k, b, &pairs, &mut made)?;
    for (g, role) in roles {
        mark(&mut made, g, role)?;
    }
    Ok(made)
}

/// The cylinder of the face `g`, long enough to go through the strip on the wall `f` everywhere, its
/// side marked `own` and carrying what `g` carries. `None` where it runs too flat to the wall.
fn round_of(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    (g, cylinder): (FaceId, &holes::Cylinder),
    distance: f64,
    own: i64,
) -> Result<Option<Brep>> {
    let Some(wall) = consumed::plane(b, f)? else {
        return Ok(None);
    };
    let square = cylinder.axis.dot(wall.normal);
    if square.abs() < STEEPEST_ROUND {
        return Ok(None);
    }
    // from the axis's point on the wall, both ways: the move and what the circle's lean adds
    let at = (wall.origin - cylinder.origin).dot(wall.normal) / square;
    let reach = 2.0 * (distance.abs() + cylinder.radius) / square.abs();
    let Some(frame) = cylinder.frame_at(at - reach) else {
        return Ok(None);
    };
    let mut made = create_cylinder_on(k, &frame, cylinder.radius, 2.0 * reach)?;
    let mut roles = Vec::new();
    let mut pairs = Vec::new();
    for side in faces(&made, None)? {
        if consumed::plane(&made, side)?.is_some() {
            roles.push((side, OUTSIDE));
        } else {
            pairs.push((EntityRef::Face(g), EntityRef::Face(side)));
            roles.push((side, own));
        }
    }
    copy_local_sweep_attributes(k, b, &pairs, &mut made)?;
    for (side, role) in roles {
        mark(&mut made, side, role)?;
    }
    Ok(Some(made))
}

/// The solid over the loop `edges` of the wall `f`, square to it and long enough to go through the
/// strip, each side marked as the face of `b` it lies on and carrying what that carries.
fn mixed_of(
    k: &mut Kernel,
    b: &Brep,
    f: FaceId,
    edges: &[EdgeId],
    distance: f64,
    number: &dyn Fn(FaceId) -> Result<i64>,
) -> Result<Brep> {
    let tol = b.tolerance();
    let normal = consumed::plane(b, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "the wall is not flat"))?
        .normal;
    let reach = 2.0 * distance.abs();
    let back = Axis2Placement::from_stored(normal * -reach, Vec3::X, Vec3::Y);
    let mut beside = Vec::new();
    let mut curves = Vec::new();
    for &e in edges {
        let mut curve = crate::blend::fillet_overflow::edge_curve(k, b, e)?;
        curve.transform(k, &back, None)?;
        curves.push(curve);
        if let Some(g) = face_across(b, e, f)? {
            beside.push((g, consumed::plane(b, g)?, holes::cylinder_of(k, b, g, tol)?));
        }
    }
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let mut made =
        crate::sweep::api_brep::create_linear_sweep(k, &refs, normal, 2.0 * reach, true)?;
    let mut roles = Vec::new();
    let mut pairs = Vec::new();
    for side in faces(&made, None)? {
        let on = if let Some(p) = consumed::plane(&made, side)? {
            beside.iter().find(|(_, q, _)| {
                q.as_ref().is_some_and(|q| {
                    p.normal.cross(q.normal).length() <= SAME_DIRECTION
                        && (p.origin - q.origin).dot(q.normal).abs() <= tol
                })
            })
        } else {
            let c = holes::cylinder_of(k, &made, side, tol)?;
            beside.iter().find(|(_, _, d)| match (&c, d) {
                (Some(c), Some(d)) => d.is_the_same(c, tol),
                _ => false,
            })
        };
        match on {
            Some(&(g, _, _)) => {
                pairs.push((EntityRef::Face(g), EntityRef::Face(side)));
                roles.push((side, number(g)?));
            }
            None => roles.push((side, OUTSIDE)),
        }
    }
    copy_local_sweep_attributes(k, b, &pairs, &mut made)?;
    for (side, role) in roles {
        mark(&mut made, side, role)?;
    }
    Ok(made)
}

/// Marks face `f` of `b` with `what`; the mark goes with the face through a Boolean.
fn mark(b: &mut Brep, f: FaceId, what: i64) -> Result<()> {
    b.add_attribute(
        EntityRef::Face(f),
        Attribute::long(ids::STRIP_SOURCE, what, Behavior::Copy),
    )?;
    Ok(())
}

/// The marks on face `f` of `b`: more than one where a Boolean joined faces.
fn marks(b: &Brep, f: FaceId) -> Vec<i64> {
    b.entity_attributes(EntityRef::Face(f))
        .into_iter()
        .filter(|(_, a)| a.attribute_id() == ids::STRIP_SOURCE)
        .filter_map(|(_, a)| a.long_value())
        .collect()
}

/// Takes every mark off `b`.
fn unmark(b: &mut Brep) -> Result<()> {
    for f in faces(b, None)? {
        let e = EntityRef::Face(f);
        let there: Vec<_> = b
            .entity_attributes(e)
            .into_iter()
            .filter(|(_, a)| a.attribute_id() == ids::STRIP_SOURCE)
            .map(|(h, _)| h)
            .collect();
        for h in there {
            b.remove_attribute(e, h)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::boolean::api_brep::boolean_union;

    /// Two strips are one only where they lie in the same place: as large is not enough.
    #[test]
    fn strips_as_large_in_different_places_are_two() {
        let k = &mut Kernel::default();
        let mut cube = |x: f64, size: f64| {
            let (at, up) = (Point3::new(x, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
            let mut made = block_on(k, at, up, size, NEW_PLACE).unwrap();
            let volume = brep_volume_default(k, &mut made, VOLUME_ACCURACY).unwrap();
            (made, volume)
        };
        let (mut one, volume) = cube(20.0, 2.0);
        assert!((volume - 8.0).abs() < 1e-8, "{volume}");
        let others = [
            (cube(20.0, 2.0), true),
            (cube(-20.0, 2.0), false),
            (cube(20.000_001, 2.0), false),
            (cube(20.0, 2.000_001), false),
        ];
        let k = &Kernel::default();
        for (i, ((mut other, its), same)) in others.into_iter().enumerate() {
            let found = is_the_same_strip(k, (&mut one, volume), (&mut other, its)).unwrap();
            assert_eq!(found, same, "{i}");
        }
    }

    /// A cylinder of radius 2 from `from` along `axis`, `length` long.
    fn round(k: &mut Kernel, from: [f64; 3], axis: Vec3, length: f64) -> Brep {
        let axis = axis.unitize().unwrap();
        let x = axis.normal_in_plane(Vec3::new(0.0, 1.0, 0.0));
        let mut frame = Axis2Placement::default();
        let [a, b, c] = from;
        frame
            .set_canonical(Point3::new(a, b, c), x, axis.cross(x))
            .unwrap();
        create_cylinder_on(k, &frame, 2.0, length).unwrap()
    }

    /// The solid between two rectangles about `x`, 0 and square to z: `low` and `high` are the
    /// height, the half length along x and the half length along y.
    fn tapered(k: &mut Kernel, x: f64, low: [f64; 3], high: [f64; 3]) -> Brep {
        let ring = |[z, a, b]: [f64; 3]| {
            [(-a, -b), (a, -b), (a, b), (-a, b)].map(|(u, v)| Point3::new(x + u, v, z))
        };
        let (foot, top) = (ring(low), ring(high));
        let mut polygons = vec![top.to_vec(), foot.iter().rev().copied().collect()];
        let next = |r: [Point3; 4]| r.into_iter().cycle().skip(1);
        for (((a, c), d), e) in foot.into_iter().zip(next(foot)).zip(next(top)).zip(top) {
            polygons.push(vec![a, c, d, e]);
        }
        planar_polyhedron(k, &polygons).unwrap()
    }

    /// Whether something reaches a hole or post of the top of `b`, at the height 40, moved by
    /// `distance`.
    fn something_reaches(k: &Kernel, b: &mut Brep, distance: f64) -> bool {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let top = faces(b, None).unwrap().into_iter().find(|&f| {
            consumed::plane(b, f)
                .unwrap()
                .is_some_and(|p| p.normal.dot(up) > 0.9 && (p.origin.z - 40.0).abs() < 1e-6)
        });
        let found = outlines(k, b, top.unwrap(), up, distance).unwrap().unwrap();
        assert!(found.asks);
        !found.clear
    }

    /// Holes and posts square to the wall with nothing near them need no strip where the caller's own
    /// move is made: it costs a Boolean for each.
    #[test]
    fn nothing_reaches_holes_and_posts_that_stand_clear() {
        let k = &mut Kernel::default();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let places = [[-10.0, -10.0], [10.0, -10.0], [-10.0, 10.0], [10.0, 10.0]];
        let mut drilled = tapered(k, 0.0, [0.0, 20.0, 20.0], [40.0, 20.0, 20.0]);
        let mut studded = drilled.clone_standing_for_self().unwrap();
        for (i, [x, y]) in places.into_iter().enumerate() {
            // two go through
            let from = if i < 2 { -1.0 } else { 30.0 };
            let tool = round(k, [x, y, from], up, 41.0 - from);
            drilled = boolean_difference(k, drilled, tool).unwrap();
            let post = round(k, [x, y, 35.0], up, 15.0);
            studded = boolean_union(k, studded, post).unwrap();
        }
        for d in [0.5, 2.0, 30.0] {
            assert!(!something_reaches(k, &mut drilled, d), "holes, out by {d}");
        }
        for d in [0.5, 2.0, 15.0] {
            assert!(!something_reaches(k, &mut studded, -d), "posts, in by {d}");
        }
    }

    /// One that leans, or that something reaches on the way: the strip is made as well. With a
    /// shorter move it is not.
    #[test]
    fn something_reaches_holes_and_posts_on_the_way() {
        let k = &mut Kernel::default();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let block = |k: &mut Kernel| tapered(k, 0.0, [0.0, 20.0, 20.0], [40.0, 20.0, 20.0]);
        let hole = |k: &mut Kernel, b: Brep, x: f64| {
            let tool = round(k, [x, 0.0, 30.0], up, 11.0);
            boolean_difference(k, b, tool).unwrap()
        };
        let post = |k: &mut Kernel, b: Brep, x: f64| {
            let tool = round(k, [x, 0.0, 39.0], up, 10.0);
            boolean_union(k, b, tool).unwrap()
        };

        // the hole leans
        let b = block(k);
        let tool = round(k, [0.0, 0.0, 30.0], Vec3::new(0.2, 0.0, 1.0), 15.0);
        let mut b = boolean_difference(k, b, tool).unwrap();
        assert!(something_reaches(k, &mut b, 0.5), "leaning hole");

        // a leaning side of the block runs into the post: the edge at x = 20 goes in by half the move
        let b = tapered(k, 0.0, [0.0, 1.0, 20.0], [40.0, 20.0, 20.0]);
        let mut b = post(k, b, 15.0);
        assert!(!something_reaches(k, &mut b, -2.0), "leaning side, short");
        assert!(something_reaches(k, &mut b, -8.0), "leaning side");

        // a slot that widens upwards runs into the hole: its edge at x = 4 goes out as far as the move
        let b = block(k);
        let slot = tapered(k, 0.0, [36.0, 0.5, 3.0], [41.0, 5.0, 3.0]);
        let b = boolean_difference(k, b, slot).unwrap();
        let mut b = hole(k, b, 8.0);
        assert!(!something_reaches(k, &mut b, 0.5), "widening slot, short");
        assert!(something_reaches(k, &mut b, 4.0), "widening slot");

        // another part of the body over the hole
        let b = block(k);
        let over = tapered(k, 0.0, [43.0, 5.0, 5.0], [50.0, 5.0, 5.0]);
        let b = hole(k, b, 0.0);
        let mut b = boolean_union(k, b, over).unwrap();
        assert!(!something_reaches(k, &mut b, 2.0), "below an arm, short");
        assert!(something_reaches(k, &mut b, 5.0), "below an arm");

        // a bore across below the post, from 34 to 38
        let b = block(k);
        let bore = round(k, [-21.0, 0.0, 36.0], Vec3::new(1.0, 0.0, 0.0), 42.0);
        let b = boolean_difference(k, b, bore).unwrap();
        let mut b = post(k, b, 0.0);
        assert!(!something_reaches(k, &mut b, -1.0), "over a bore, short");
        assert!(something_reaches(k, &mut b, -3.0), "over a bore");
    }
}
