//! Not upstream (solidcraft#40767, solidcraft#40768): the order in which an inset closes the
//! plane strips that rise beside an opening, and a source without the ones that are all wall.
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** A wall P rises from an open face O at a reflex edge, and a face F that is only
//! so wide lies between P and the next wall Q: a hook, or a leaning wall with a roof. In the
//! section across them, inset by `d`, two things can happen to P and F:
//!
//! - P' closes first. O and F' are neighbours then, and F' keeps the width it has between O and
//!   Q', although the insets of P and Q alone would leave none of it (solidcraft#40768).
//! - F' closes first. P' and Q' are neighbours then, and where they meet below O's plane, P'
//!   runs backwards from O to Q' and closes in its turn: Q' meets O, and what stands above O's
//!   plane there is all wall (solidcraft#40767).
//!
//! Taken as they stand, both leave P' in the cavity, which cuts into the wall of F or of Q.
//!
//! **How it is decided** ([`order`]). The planes are parallel to one direction, so each corner of
//! the section moves along a line at a constant rate, and the width of an edge between two others
//! is linear in the distance: the straight skeleton's edge events (`eliminated_strip`), taken one
//! after another, the earliest first, each making the closed face's neighbours adjacent.
//!
//! **What is built.** Where P closes first, P is mated across as any strip beside an opening
//! (`eliminated_strip::beside_opening`) and F keeps its inset. Where all between O and Q closes,
//! the cavity is made from the body cut at O's plane there ([`cut`]): the cut-off piece lies in
//! the wedge of P and Q, whose insets leave nothing above that plane, so the cavity is the same.
//! A cut that is not certain is not made, and the shell is refused.
//!
//! A shell for which any of this was done is checked, and one that is refused or has a wall too
//! thin is made as it was before, and kept where that has its wall everywhere
//! (`shell_brep_simple_reporting`): where F' closes first and is not taken out, F' and P' can run
//! backwards together, and the merge drops them.
//!
//! Deviations: none (no upstream counterpart). No recursion; a section has at most [`MOST`]
//! faces and each event takes one away.

use std::collections::BTreeSet;

use super::cancel::privately;
use super::clip::cutter_beyond;
use super::consumed::{faces_on_planes, plane, Plane};
use super::eliminated_strip::{across, neighbour};
use crate::boolean::api_brep::boolean_difference;
use crate::error::Result;
use crate::geom::object::Shape;
use crate::kernel::Kernel;
use crate::nurbs::math::gamma;
use crate::query::api_queries::face_closest_point_in_shape;
use crate::query::brep::{BrepQuery, LiveBrepObjects};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p2::is_manifold_solid;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, vertex, Brep, BrepId, FaceId};

const OP: &str = "offset::offset_executive::closing_order";
/// The most faces followed from an opening.
const MOST: usize = 16;
/// The source's name in the closest-point queries.
const SOURCE: BrepId = BrepId::from_index(0);
/// The sine of the angle under which two planes are parallel here. Only which event comes first
/// is asked of nearly parallel ones, not where they meet, so it is far under the tangent angle.
const PARALLEL: f64 = 1e-6;

/// What closes beside an opening, from the open face to the first wall that is left.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Closed {
    /// The faces that close, in the order they do, each with the distance it closes at.
    pub(super) faces: Vec<(FaceId, f64)>,
    /// The wall whose inset meets the open face's plane past them.
    pub(super) next: FaceId,
    /// Whether the section goes on past `next`, so that `next` is known to be left.
    known: bool,
}

impl Closed {
    /// The distance `f` closes at.
    pub(super) fn at(&self, f: FaceId) -> Option<f64> {
        let found = self.faces.iter().find(|(g, _)| *g == f);
        found.map(|&(_, at)| at)
    }
}

/// A line of the section: `normal . x = offset - moves * d`, the normal out of the material.
#[derive(Clone, Copy)]
struct Side {
    normal: [f64; 2],
    offset: f64,
    moves: f64,
}

impl Side {
    fn at(self, d: f64) -> f64 {
        self.offset - self.moves * d
    }

    /// Where this line and `other` cross, both moved by `d`; `None` where they are parallel
    /// within `parallel`, the sine of an angle.
    fn meet(self, other: Self, d: f64, parallel: f64) -> Option<[f64; 2]> {
        let ([a, b], [c, e]) = (self.normal, other.normal);
        let across = a * e - b * c;
        if across.is_nan() || across.abs() <= parallel {
            return None;
        }
        let (u, v) = (self.at(d), other.at(d));
        Some([(u * e - b * v) / across, (a * v - u * c) / across])
    }

    /// The width of this line between `before` and `after`, all moved by `d`, along the turn of
    /// its normal.
    fn width(self, before: Self, after: Self, d: f64, parallel: f64) -> Option<f64> {
        let ([x0, y0], [x1, y1]) = (
            before.meet(self, d, parallel)?,
            self.meet(after, d, parallel)?,
        );
        let [a, b] = self.normal;
        let width = (y1 - y0) * a - (x1 - x0) * b;
        width.is_finite().then_some(width)
    }
}

/// The sides of a section between the first and the last that close by the distance `d`, in
/// order, with their distances. `None` where the section cannot be told.
fn closings(sides: &[Side], d: f64, parallel: f64) -> Option<Vec<(usize, f64)>> {
    let mut left: Vec<(usize, Side)> = sides.iter().copied().enumerate().collect();
    let mut closed = Vec::new();
    let mut since = 0.0_f64;
    // which way round the section runs, from the first side that has a width
    let way = match left.as_slice() {
        [(_, a), (_, b), (_, c), ..] => b.width(*a, *c, 0.0, parallel)?.signum(),
        _ => return None,
    };
    for _ in 0..sides.len() {
        let mut first: Option<(usize, f64)> = None;
        for three in left.windows(3) {
            let [(_, a), (i, b), (_, c)] = three else {
                return None;
            };
            let now = way * b.width(*a, *c, 0.0, parallel)?;
            let rate = now - way * b.width(*a, *c, 1.0, parallel)?;
            if rate > 0.0 {
                let at = (now / rate).max(since);
                if at <= d && first.is_none_or(|(_, least)| at < least) {
                    first = Some((*i, at));
                }
            }
        }
        let Some((i, at)) = first else {
            break;
        };
        since = at;
        closed.push((i, at));
        left.retain(|(j, _)| *j != i);
    }
    Some(closed)
}

/// The faces across from each other from the open face `open` over the strip `p` beside it on:
/// planes parallel to one direction, up to the first that is no such strip.
fn followed(
    b: &Brep,
    p: FaceId,
    open: FaceId,
    unmoved: &[FaceId],
) -> Result<Option<Vec<(FaceId, Plane)>>> {
    let (Some(o), Some(own)) = (plane(b, open)?, plane(b, p)?) else {
        return Ok(None);
    };
    let along = own.normal.cross(o.normal);
    let mut out = vec![(open, o), (p, own)];
    let (mut from, mut at) = (open, p);
    while out.len() < MOST {
        let Some((_, _, next)) = across(b, at, from)? else {
            break;
        };
        let Some(side) = plane(b, next)? else {
            break;
        };
        if side.normal.dot(along).abs() > gamma(64) || out.iter().any(|(f, _)| *f == next) {
            break;
        }
        out.push((next, side));
        if unmoved.contains(&next) {
            break;
        }
        (from, at) = (at, next);
    }
    Ok((out.len() > 2).then_some(out))
}

/// What the inset by `d` closes from the open face `open` on, over the strip `p` beside it, where
/// `p` is among it. `None` where `p` is left, or it cannot be told.
pub(super) fn order(
    b: &Brep,
    p: FaceId,
    open: FaceId,
    d: f64,
    unmoved: &[FaceId],
) -> Result<Option<Closed>> {
    let Some(faces) = followed(b, p, open, unmoved)? else {
        return Ok(None);
    };
    let [(_, o), (_, own), ..] = faces.as_slice() else {
        return Ok(None);
    };
    let Ok(axis) = own.normal.cross(o.normal).unitize() else {
        return Ok(None);
    };
    let (u, v) = (o.normal, axis.cross(o.normal));
    let from = o.origin;
    let sides: Vec<Side> = faces
        .iter()
        .map(|&(f, side)| Side {
            normal: [side.normal.dot(u), side.normal.dot(v)],
            offset: side.normal.dot(side.origin - from),
            moves: if unmoved.contains(&f) { 0.0 } else { 1.0 },
        })
        .collect();
    let Some(closed) = closings(&sides, d, PARALLEL) else {
        return Ok(None);
    };
    let gone: BTreeSet<usize> = closed.iter().map(|&(i, _)| i).collect();
    if !gone.contains(&1) {
        return Ok(None);
    }
    let Some(first) = (1..faces.len()).find(|i| !gone.contains(i)) else {
        return Ok(None);
    };
    let Some(&(next, _)) = faces.get(first) else {
        return Ok(None);
    };
    let known = first + 1 < faces.len();
    // the ones beside the opening, up to the wall that is left
    let beside: Vec<FaceId> = faces
        .iter()
        .map(|&(f, _)| f)
        .skip(1)
        .take_while(|&f| f != next)
        .collect();
    let faces = closed
        .iter()
        .filter_map(|&(i, at)| faces.get(i).map(|&(f, _)| (f, at)))
        .filter(|(f, _)| beside.contains(f))
        .collect();
    Ok(Some(Closed { faces, next, known }))
}

/// Whether `f`, which its neighbours' insets alone would leave nothing of, is kept: the strip
/// beside it at an opening closes first, and `f` keeps a width to the opening.
pub(super) fn keeps_its_inset(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    d: f64,
    unmoved: &[FaceId],
) -> Result<bool> {
    if unmoved.is_empty() || k.closing_strips.left_alone() {
        return Ok(false);
    }
    for (p, open) in strips_beside_openings(b, f, unmoved)? {
        let Some(at) = plane(b, open)? else {
            continue;
        };
        if !rises(b, p, at)? {
            continue;
        }
        if let Some(closed) = order(b, p, open, d, unmoved)? {
            if closed.at(f).is_none() {
                k.closing_strips.note();
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The four-edged neighbours of `f` that have an open face across from it, each with that face.
fn strips_beside_openings(
    b: &Brep,
    f: FaceId,
    unmoved: &[FaceId],
) -> Result<Vec<(FaceId, FaceId)>> {
    let mut out = Vec::new();
    for p in around(b, f)? {
        if unmoved.contains(&p) {
            continue;
        }
        if let Some((_, _, open)) = across(b, p, f)? {
            if open != f && unmoved.contains(&open) {
                out.push((p, open));
            }
        }
    }
    Ok(out)
}

/// The faces beside `f` along its outer edges.
fn around(b: &Brep, f: FaceId) -> Result<Vec<FaceId>> {
    let Some(fu) = face2::outer_faceuse(b, f)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for &lu in &b.faceuse(fu)?.loopuses {
        for u in eu::loopuse_edgeuses(b, lu)? {
            if let Some((_, g)) = neighbour(b, f, u)? {
                out.push(g);
            }
        }
    }
    Ok(out)
}

/// The source of the cavity by the wall `t` without what stands beside an opening and closes
/// whole, face after face, up to the next wall (the module notes), with its open faces. `None`
/// where there is nothing of the kind, or a cut is not certain to leave the cavity as it is.
///
/// # Errors
///
/// Those of the topology queries; a cancellation, or an unported step, of the cuts.
pub(super) fn cut(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let mut made: Option<(Brep, Vec<FaceId>)> = None;
    if k.closing_strips.left_alone() {
        return Ok(None);
    }
    for _ in 0..source.face_list().len() {
        k.check_cancelled(OP)?;
        let (b, open) = match &made {
            Some((b, open)) => (b, open.as_slice()),
            None => (source, open),
        };
        let Some(next) = cut_one(k, b, open, t)? else {
            break;
        };
        k.closing_strips.note();
        made = Some(next);
    }
    Ok(made)
}

fn cut_one(
    k: &mut Kernel,
    b: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    for &o in open {
        let Some(at) = plane(b, o)? else {
            continue;
        };
        for p in around(b, o)? {
            k.check_cancelled(OP)?;
            if open.contains(&p) {
                continue;
            }
            let Some(own) = plane(b, p)? else {
                continue;
            };
            // `p` rises from the opening, and what stands on it closes before or with it
            let Some(closed) = order(b, p, o, t, open)? else {
                continue;
            };
            if closed.faces.len() < 2 || open.contains(&closed.next) || !rises(b, p, at)? {
                continue;
            }
            if let Some(done) = cut_off(k, b, open, at, own, &closed, t)? {
                return Ok(Some(done));
            }
        }
    }
    Ok(None)
}

/// Whether every vertex of `f` lies on the plane `at` or beyond it, and one of them beyond.
fn rises(b: &Brep, f: FaceId, at: Plane) -> Result<bool> {
    let tolerance = b.tolerance();
    let mut beyond = false;
    for v in bp1::vertices(b, None)? {
        if !vertex::faces(b, v)?.contains(&f) {
            continue;
        }
        let height = at.normal.dot(b.vertex(v)?.point - at.origin);
        if height.is_nan() || height < -tolerance {
            return Ok(false);
        }
        beyond |= height > tolerance;
    }
    Ok(beyond)
}

/// `b` without what `closed` stands round above the plane `at` of an opening, with its open
/// faces. `own` is the plane of the wall that rises from the opening.
///
/// The cutter is the part of space above `at` and within `t` of the wedge of `own`, the other
/// closed faces and the next wall. Every corner of the body in it must belong to a closed face,
/// so nothing else reaches into it.
fn cut_off(
    k: &mut Kernel,
    b: &Brep,
    open: &[FaceId],
    at: Plane,
    own: Plane,
    closed: &Closed,
    t: f64,
) -> Result<Option<(Brep, Vec<FaceId>)>> {
    let gone: BTreeSet<FaceId> = closed.faces.iter().map(|&(f, _)| f).collect();
    let mut wedge = vec![own];
    for f in gone.iter().copied().chain([closed.next]) {
        let Some(side) = plane(b, f)? else {
            return Ok(None);
        };
        wedge.push(side);
    }
    let tolerance = b.tolerance();
    let ahead = |side: &Plane, x: crate::math::Point3| side.normal.dot(x - side.origin);
    for v in bp1::vertices(b, None)? {
        let x = b.vertex(v)?.point;
        if ahead(&at, x) <= tolerance || wedge.iter().any(|side| ahead(side, x) >= t) {
            continue;
        }
        let faces = vertex::faces(b, v)?;
        if !faces.iter().any(|f| gone.contains(f)) {
            return Ok(None);
        }
        for f in faces {
            if plane(b, f)?.is_none() {
                return Ok(None);
            }
        }
    }
    // the openings are found again by their planes, which no closed-in face may lie on
    let mut planes: Vec<Plane> = Vec::new();
    for &f in open {
        let Some(side) = plane(b, f)? else {
            return Ok(None);
        };
        planes.push(side);
    }
    let Some(on_them) = faces_on_planes(b, &planes)? else {
        return Ok(None);
    };
    if on_them.iter().any(|f| !open.contains(f)) {
        return Ok(None);
    }
    let Some(mut cutter) = cutter_beyond(k, b, at)? else {
        return Ok(None);
    };
    for side in &wedge {
        let moved = Plane {
            origin: side.origin + side.normal * t,
            normal: side.normal,
        };
        let Some(outside) = cutter_beyond(k, b, moved)? else {
            return Ok(None);
        };
        let Some(less) = difference(k, cutter, outside)? else {
            return Ok(None);
        };
        cutter = less;
    }
    let whole = b.clone_standing_for_self_keeping_definitions()?;
    let Some(mut made) = difference(k, whole, cutter)? else {
        return Ok(None);
    };
    made.refresh_cached_topology();
    // the closed faces are gone, and nothing but a piece of the opening has come
    if !is_manifold_solid(&made)? || made.face_list().len() + gone.len() > b.face_list().len() + 1 {
        return Ok(None);
    }
    let Some(mut found) = faces_on_planes(&made, &planes)? else {
        return Ok(None);
    };
    found.sort_unstable();
    found.dedup();
    Ok(Some((made, found)))
}

/// Whether no corner of the hollow of the inward shell `made` of `b`, and no point sampled on an
/// edge between two of them, is nearer than `wall` to a plane face of `b` straight in front of it.
/// The faces `open` are not walls. Nor are those that rise from one at a reflex edge, and what
/// closes after them ([`order`]): the hollow reaches in under them, where the wall runs out to
/// nothing at that edge. The wall that is left past them is measured, and its inset must meet the
/// opening's plane in a corner of `made`.
///
/// # Errors
///
/// Those of the topology queries and of the closest-point solves.
pub(super) fn wall_kept(
    k: &mut Kernel,
    b: &Brep,
    made: &Brep,
    open: &[FaceId],
    wall: f64,
) -> Result<bool> {
    let tolerance = 10.0 * b.tolerance().max(made.tolerance());
    let mut spared: BTreeSet<FaceId> = open.iter().copied().collect();
    for &o in open {
        let Some(at) = plane(b, o)? else {
            continue;
        };
        for p in around(b, o)? {
            if rises(b, p, at)? {
                spared.insert(p);
                let Some(closed) = order(b, p, o, wall, open)? else {
                    continue;
                };
                spared.extend(closed.faces.iter().map(|&(f, _)| f));
                let Some(next) = plane(b, closed.next)?.filter(|_| closed.known) else {
                    continue;
                };
                let inset = if open.contains(&closed.next) {
                    0.0
                } else {
                    wall
                };
                let meets = |x: crate::math::Point3| {
                    at.normal.dot(x - at.origin).abs() <= tolerance
                        && (next.normal.dot(x - next.origin) + inset).abs() <= tolerance
                };
                let mut met = false;
                for v in bp1::vertices(made, None)? {
                    met |= meets(made.vertex(v)?.point);
                }
                if !met {
                    return Ok(false);
                }
            }
        }
    }
    let mut corners = Vec::new();
    for v in bp1::vertices(b, None)? {
        corners.push(b.vertex(v)?.point);
    }
    let mut hollow = BTreeSet::new();
    let mut points = Vec::new();
    for v in bp1::vertices(made, None)? {
        let x = made.vertex(v)?.point;
        if !corners.iter().any(|c| (x - *c).length() <= tolerance) {
            hollow.insert(v);
            points.push(x);
        }
    }
    for e in bp1::edges(made, None)? {
        let (Some(start), Some(end)) = (edge::start_vertex(made, e)?, edge::end_vertex(made, e)?)
        else {
            continue;
        };
        let Some(curve) =
            edge::curve(made, e)?.filter(|_| hollow.contains(&start) && hollow.contains(&end))
        else {
            continue;
        };
        let span = edge::interval(made, e)?;
        for part in [0.25, 0.5, 0.75] {
            points.push(curve.evaluate_point(k, span.evaluate(part))?);
        }
    }
    let mut read = b.clone_standing_for_self_keeping_definitions()?;
    let query = BrepQuery::of_brep(&read);
    let identity = query.effective_identity();
    let objects = LiveBrepObjects::new(&mut read, &identity, None)?;
    for f in bp1::faces(b, None)? {
        k.check_cancelled(OP)?;
        let Some(side) = plane(b, f)?.filter(|_| !spared.contains(&f)) else {
            continue;
        };
        let mut shape = None;
        for &x in &points {
            let depth = side.normal.dot(side.origin - x);
            // a point of the face itself is on the outside
            if depth <= tolerance || depth >= wall - tolerance {
                continue;
            }
            let shape = match &shape {
                Some(shape) => shape,
                None => shape.insert(Shape::new(k, &(SOURCE, b), &[], &[(SOURCE, f)], &[], &[])?),
            };
            let near = face_closest_point_in_shape(k, shape, &objects, (SOURCE, f), x)?;
            if near.distance <= depth + tolerance {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// `a` without `b`; `None` where the kernel refuses the cut.
fn difference(k: &mut Kernel, a: Brep, b: Brep) -> Result<Option<Brep>> {
    let doing_boolean = k.context.doing_boolean();
    let made = privately(k, |k| boolean_difference(k, a, b));
    k.context.set_doing_boolean(doing_boolean);
    match made {
        Ok(made) => Ok(Some(made)),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section's sides from its corners, the first and the last on their own lines; the
    /// first is open.
    fn section(at: &[[f64; 2]]) -> Vec<Side> {
        at.iter()
            .zip(at.iter().skip(1))
            .enumerate()
            .map(|(i, (a, b))| {
                let (x, y) = (b[0] - a[0], b[1] - a[1]);
                let long = (x * x + y * y).sqrt();
                // the material is on the left
                let normal = [y / long, -x / long];
                Side {
                    normal,
                    offset: normal[0] * a[0] + normal[1] * a[1],
                    moves: if i == 0 { 0.0 } else { 1.0 },
                }
            })
            .collect()
    }

    /// solidcraft#40767: the roof between the leaning wall and the back wall closes first, and
    /// the leaning wall after it, where its inset passes the back wall's on the opening's plane:
    /// at `4 / (1 + 1 / 0.9097)`, with 0.9097 the leaning wall's normal along the plane.
    #[test]
    fn a_leaning_wall_closes_after_the_roof_it_carries() {
        let at = [
            [12.755, 3.923],
            [0.0, 3.923],
            [-1.118, 6.372],
            [-4.0, 9.423],
            [-4.0, -2.0],
        ];
        let sides = section(&at);
        let across = 2.449 / (2.449_f64.powi(2) + 1.118_f64.powi(2)).sqrt();
        let want = 4.0 / (1.0 + 1.0 / across);
        let closed = closings(&sides, 1.9896, 0.01).unwrap();
        let [(2, roof), (1, wall)] = closed.as_slice() else {
            panic!("{closed:?}")
        };
        assert!(
            roof < wall && (wall - want).abs() < 1e-9,
            "{closed:?} {want}"
        );
        // a little before, the leaning wall is left
        let before = closings(&sides, want - 1e-6, 0.01).unwrap();
        assert!(matches!(before.as_slice(), [(2, _)]), "{before:?}");
    }

    /// solidcraft#40768: the hook's upright closes first, and its slope keeps a width between
    /// the opening and the end wall, although the upright's and the end's insets alone would
    /// leave none.
    #[test]
    fn a_hooks_slope_is_left_where_its_upright_closes_first() {
        let sides = section(&[
            [0.0, 3.989],
            [11.496, 3.989],
            [11.807904, 4.597],
            [13.323904, 4.103912],
            [13.323904, 0.0],
        ]);
        let turned: Vec<Side> = sides
            .iter()
            .map(|s| Side {
                normal: s.normal.map(|x| -x),
                offset: -s.offset,
                ..*s
            })
            .collect();
        let closed = closings(&turned, 1.4252, 0.01).unwrap();
        assert!(
            matches!(closed.as_slice(), [(1, at)] if *at < 0.6),
            "{closed:?}"
        );
    }
}
