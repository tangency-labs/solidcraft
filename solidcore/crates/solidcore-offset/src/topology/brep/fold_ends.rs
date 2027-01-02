//! (not upstream, tangency-labs/solidcraft#39608) Whether a move put the corners of a moved flat
//! face on the faces beside it.
//!
//! Where a flat face moves so that a flat neighbour `F` only gets smaller, all that is left of `F`
//! was `F` before the move: every new corner on `F` lies on the face as it was. Where the moved
//! face ends at a fold between two flats, the corner can come out on the wrong one of the two
//! planes instead, out where its face never was. The body is closed and sound then, and has the
//! wrong shape.
//!
//! Nothing is said of a neighbour that grows, nor of an end that grows: a flat that meets the moved
//! face in a corner alone belongs to the neighbour it lies flattest to, and the two are one folded
//! end. Where that end grows, the moved face can take either flat along.

use crate::blend::fillet_overflow::plane_of;
use crate::error::offset::{OffsetFailure, Unsoundness};
use crate::error::{Failure, Result, SolidError};
use crate::geom::plane_height::{line_planes_meet, three_planes_meet};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::offset::offset_faces::outward_normal;
use crate::query::face::p1::point_on_face;
use crate::topology::brep::p1::vertices;
use crate::topology::{edge, face, vertex, Brep, FaceId, VertexId};

const OP: &str = "topology::brep::fold_ends::corner_off_its_fold";

/// How far a corner may lie off the face it belongs on before the move is refused, in a body of
/// 50 mm or more; in a smaller one a thousandth of its size ([`corner_off`]).
const CORNER_OFF: f64 = 0.05;

/// How far a corner may lie off the face it belongs on with nothing said, as a share of how far it
/// may lie off at all.
const CORNER_QUIET: f64 = 0.02;

/// How far along the way to the moved plane [`gets_smaller`] looks, in closenesses: no farther than
/// it takes to tell the two sides of an edge apart, as the face can be a sliver.
const STEP: f64 = 3.0;

/// The largest sine of the angle between the normals of two planes taken for one.
const PARALLEL: f64 = 1e-9;

/// A plane by its unit normal and its height along it.
type Flat = (Vec3, f64);

/// How much flatter one of two edges must be to count as the fold, as the difference of the cosines
/// between their faces' normals.
const FLATTER: f64 = 1e-6;

/// The least cosine between the normals of two flats that make a folded end, where the body grows:
/// past 60 degrees the one is as much a side of the other, and the new piece can carry on either.
const FOLDED: f64 = 0.5;

/// What a move makes of a flat face that stays.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Becomes {
    /// Nothing known: it does not meet a moved face.
    Unsaid,
    Smaller,
    Larger,
}

impl Becomes {
    /// This, where the face is also said to become `other` at another place: it is larger where it
    /// grows anywhere.
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Larger, _) | (_, Self::Larger) => Self::Larger,
            (Self::Smaller, _) | (_, Self::Smaller) => Self::Smaller,
            _ => Self::Unsaid,
        }
    }
}

/// A flat face that stays.
struct Kept {
    face: FaceId,
    flat: Flat,
    /// Beside a moved face along an edge.
    beside: Becomes,
    /// Where it meets a moved face in a corner alone: the folded end it is part of.
    end: Becomes,
    /// The flats it makes a folded end with.
    partners: Vec<FaceId>,
}

/// A body before its flat faces move, for [`corner_off_its_fold`].
pub struct Unmoved {
    body: Brep,
    /// The planes the moved faces come to lie on.
    onto: Vec<Flat>,
    kept: Vec<Kept>,
}

fn flat_of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Flat>> {
    let Some(surface) = face::p2::surface(b, f)? else {
        return Ok(None);
    };
    Ok(plane_of(k, surface)?.map(|(at, normal)| (normal, normal.dot(at))))
}

/// Whether `p` lies on the plane within `close`.
fn holds((normal, height): Flat, p: Point3, close: f64) -> bool {
    (normal.dot(p) - height).abs() <= close
}

/// Whether the flat face `f`, in the plane with the normal `up`, gets smaller where the face on the
/// other side of its edge from `from` to `to` moves onto `onto`: from the middle of that edge, the
/// way to `onto` starts on `f`. `None` where there is no way.
fn gets_smaller(
    k: &Kernel,
    b: &mut Brep,
    (f, up): (FaceId, Vec3),
    (from, to): (Point3, Point3),
    onto: Flat,
    close: f64,
) -> Result<Option<bool>> {
    let middle = from + (to - from) * 0.5;
    let across = up.cross(to - from);
    let met = line_planes_meet(middle, middle + across, &[onto], close);
    let Some(&(_, carried)) = met.first() else {
        return Ok(None);
    };
    let way = carried - middle;
    let step = way * (STEP * close / way.length().max(STEP * close));
    Ok(Some(
        point_on_face(k, b, f, middle + step, close)?.is_some(),
    ))
}

/// What [`corner_off_its_fold`] needs of `b` before the flat ones of `faces` move `distance` along
/// their outward normals; `None` where no flat face beside them gets smaller.
///
/// # Errors
/// Those of the topology queries and the copy, and a cancellation.
pub fn before_the_move(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    distance: f64,
) -> Result<Option<Unmoved>> {
    let close = 10.0 * b.tolerance();
    let mut moved = Vec::new();
    for &f in faces {
        if flat_of(k, b, f)?.is_none() {
            continue;
        }
        if let Some((at, out)) = outward_normal(k, b, f)? {
            moved.push((f, (out, out.dot(at) + distance)));
        }
    }
    if moved.is_empty() {
        return Ok(None);
    }
    let mut kept = Vec::new();
    for &f in b.face_list() {
        if faces.contains(&f) {
            continue;
        }
        if let Some(flat) = flat_of(k, b, f)? {
            kept.push(Kept {
                face: f,
                flat,
                beside: Becomes::Unsaid,
                end: Becomes::Unsaid,
                partners: Vec::new(),
            });
        }
    }
    let mut body = b.clone_standing_for_self()?;
    for &(wall, onto) in &moved {
        for e in face::p4::edges(b, wall, None, false, None)? {
            let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
                continue;
            };
            let ends = (vertex::point(b, from)?, vertex::point(b, to)?);
            let beside = edge::faces(b, e, None)?;
            for side in kept.iter_mut().filter(|side| beside.contains(&side.face)) {
                let at = (side.face, side.flat.0);
                let becomes = match gets_smaller(k, &mut body, at, ends, onto, close)? {
                    Some(true) => Becomes::Smaller,
                    Some(false) => Becomes::Larger,
                    None => Becomes::Unsaid,
                };
                side.beside = side.beside.and(becomes);
            }
        }
    }
    for &(wall, _) in &moved {
        for v in face::p4::vertices(b, wall, None, false, None)? {
            let least = if distance > 0.0 { FOLDED } else { 0.0 };
            join_ends(b, v, least, &mut kept)?;
        }
    }
    let judged = kept.iter().any(|side| side.beside == Becomes::Smaller);
    Ok(judged.then(|| Unmoved {
        body,
        onto: moved.into_iter().map(|(_, onto)| onto).collect(),
        kept,
    }))
}

/// Joins each flat of `kept` that meets a moved face in its corner `v` alone to the flat beside one
/// it makes a folded end with: the one its flattest edges there lead to. Edges as flat as each other
/// are followed each: a fold through the corner leaves two flats of one plane there, and the flat
/// between them leans on both the same. Where they lead to two flats nothing is said, nor of an edge
/// whose flatness is below `least`.
fn join_ends(b: &Brep, v: VertexId, least: f64, kept: &mut [Kept]) -> Result<()> {
    let at = |f: FaceId, kept: &[Kept]| kept.iter().position(|side| side.face == f);
    // (the flat of `kept`, the one across the edge, how flat the edge is)
    let mut folds: Vec<(usize, usize, f64)> = Vec::new();
    for e in vertex::edges(b, v, None)? {
        let on = edge::faces(b, e, None)?;
        let &[f, g] = on.as_slice() else {
            continue;
        };
        if let (Some(f), Some(g)) = (at(f, kept), at(g, kept)) {
            let flatness = kept[f].flat.0.dot(kept[g].flat.0).abs();
            folds.extend([(f, g, flatness), (g, f, flatness)]);
        }
    }
    for f in 0..kept.len() {
        if kept[f].beside != Becomes::Unsaid {
            continue;
        }
        let mut seen = vec![f];
        let mut ends: Vec<usize> = Vec::new();
        let mut next = 0;
        while let Some(&from) = seen.get(next) {
            next += 1;
            let around = || folds.iter().filter(move |&&(side, _, _)| side == from);
            let most = around().map(|&(_, _, flat)| flat).fold(least, f64::max);
            for &(_, g, _) in around().filter(|&&(_, _, flat)| flat >= (most - FLATTER).max(least))
            {
                let list = if kept[g].beside == Becomes::Unsaid {
                    &mut seen
                } else {
                    &mut ends
                };
                if !list.contains(&g) {
                    list.push(g);
                }
            }
        }
        if let &[g] = ends.as_slice() {
            kept[f].end = kept[f].end.and(kept[g].beside);
            let (one, other) = (kept[f].face, kept[g].face);
            kept[f].partners.push(other);
            kept[g].partners.push(one);
        }
    }
    Ok(())
}

/// How far a corner of `made` may lie off the face it belongs on: [`CORNER_OFF`], or a thousandth of
/// the longest way its corners span along an axis, where that is less.
fn corner_off(made: &Brep) -> Result<f64> {
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for v in vertices(made, None)? {
        let p = vertex::point(made, v)?;
        for (i, x) in [p.x, p.y, p.z].into_iter().enumerate() {
            low[i] = low[i].min(x);
            high[i] = high[i].max(x);
        }
    }
    let size = (0..3).map(|i| high[i] - low[i]).fold(0.0, f64::max);
    Ok(CORNER_OFF.min(size / 1000.0))
}

/// A new corner of a moved face that lies off a face it belongs on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerOff {
    /// How far off it lies.
    pub off: f64,
    /// Whether that is too far for the body to be the one that was asked for.
    pub too_far: bool,
}

impl CornerOff {
    /// The refusal of the move that made it: [`Unsoundness::CornerOffFold`].
    #[must_use]
    pub fn refusal(self) -> SolidError {
        let what = Unsoundness::CornerOffFold { off: self.off };
        Failure::new(OP, OffsetFailure::Unsound { what }).into_error()
    }
}

/// The new corner of `made`, the body the move made, that lies farthest off a face it belongs on:
/// where a face that got smaller ends, off one of the flats that meet there and did not grow. `None`
/// where none lies off by more than [`CORNER_QUIET`] of what is too far ([`corner_off`]).
///
/// # Errors
/// Those of the topology queries, and a cancellation.
pub fn corner_off_its_fold(
    k: &Kernel,
    made: &Brep,
    before: Option<Unmoved>,
) -> Result<Option<CornerOff>> {
    let Some(mut before) = before else {
        return Ok(None);
    };
    let most = corner_off(made)?;
    let quiet = CORNER_QUIET * most;
    let mut worst = quiet;
    let close = 10.0 * made.tolerance();
    for v in vertices(made, None)? {
        let at = vertex::point(made, v)?;
        let Some(&onto) = before.onto.iter().find(|&&flat| holds(flat, at, close)) else {
            continue;
        };
        worst = worst.max(off_its_faces(
            k,
            made,
            &mut before,
            at,
            onto,
            &vertex::faces(made, v)?,
        )?);
    }
    Ok((worst > quiet).then_some(CornerOff {
        off: worst,
        too_far: worst > most,
    }))
}

/// How far the new corner `at`, where the faces `around` it of `made` meet on the plane `onto`, lies
/// off the flats it belongs on: the most of them, nothing where it lies on all or where one of
/// `around` is not flat.
fn off_its_faces(
    k: &Kernel,
    made: &Brep,
    before: &mut Unmoved,
    at: Point3,
    onto: Flat,
    around: &[FaceId],
) -> Result<f64> {
    let close = 10.0 * made.tolerance();
    let one = |p: Flat, q: Flat| p.0.cross(q.0).length() <= PARALLEL;
    // the planes that meet in the corner beside the moved one, each with the faces of the unmoved
    // body in it
    let mut flats: Vec<(Flat, Vec<&Kept>)> = Vec::new();
    for &f in around {
        // (where a round ends in the corner too, the flats alone do not say where it belongs)
        let Some(flat) = flat_of(k, made, f)? else {
            return Ok(0.0);
        };
        if !one(flat, onto) && !flats.iter().any(|&(other, _)| one(other, flat)) {
            let in_plane = |side: &&Kept| one(side.flat, flat) && holds(side.flat, at, close);
            flats.push((flat, before.kept.iter().filter(in_plane).collect()));
        }
    }
    let grows = |olds: &[&Kept]| {
        let larger = |old: &&Kept| [old.beside, old.end].contains(&Becomes::Larger);
        olds.iter().any(larger)
    };
    let smaller = |old: &&Kept| old.beside == Becomes::Smaller;
    let one_grows = flats.iter().any(|(_, olds)| grows(olds));
    let one_ends = flats.iter().any(|(_, olds)| olds.iter().any(smaller));
    let mut worst: f64 = 0.0;
    for (flat, olds) in &flats {
        let folded =
            |old: &&Kept| old.end == Becomes::Smaller || (smaller(old) && !old.partners.is_empty());
        let judged = olds.iter().any(folded) || (one_ends && !one_grows);
        if olds.is_empty() || grows(olds) || !judged {
            continue;
        }
        let mut on_one = false;
        for old in olds {
            on_one |= point_on_face(k, &mut before.body, old.face, at, close)?.is_some();
        }
        if on_one {
            continue;
        }
        // its place: on the other flat of the end, where the moved plane and the plane that stands
        // on the end meet it
        let mut place = None;
        for &(side, _) in flats.iter().filter(|(other, _)| !one(*other, *flat)) {
            for &partner in olds.iter().flat_map(|old| &old.partners) {
                let Some(other) = before.kept.iter().find(|old| old.face == partner) else {
                    continue;
                };
                let Some(p) = three_planes_meet([onto, side, other.flat]) else {
                    continue;
                };
                if point_on_face(k, &mut before.body, partner, p, close)?.is_some() {
                    place = Some(place.map_or(p.distance(at), |d: f64| d.min(p.distance(at))));
                }
            }
        }
        let off = match place {
            Some(off) => off,
            None => from_the_edges(&before.body, olds, at)?,
        };
        worst = worst.max(off);
    }
    Ok(worst)
}

/// The distance of `at` from the nearest of the straight ways between the ends of the edges of the
/// faces `olds`.
fn from_the_edges(b: &Brep, olds: &[&Kept], at: Point3) -> Result<f64> {
    let mut nearest = f64::INFINITY;
    for old in olds {
        for e in face::p4::edges(b, old.face, None, false, None)? {
            let (Some(from), Some(to)) = edge::start_end_vertices(b, e)? else {
                continue;
            };
            let (from, to) = (vertex::point(b, from)?, vertex::point(b, to)?);
            let way = to - from;
            let along = (way.dot(at - from) / way.dot(way).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
            nearest = nearest.min((from + way * along).distance(at));
        }
    }
    Ok(nearest)
}
