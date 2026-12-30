//! (not upstream) The plan of a round on the rim of a recess with flat walls, whose corners no
//! corner kind builds because one of the rounds rolls past the flat face beside its edge
//! (tangency-labs/solidcraft#42295).
//!
//! A recess lies close to the concave round at a wall's foot, and the flat strip between them is
//! narrower than the round asked. The round of the edge beside the strip runs over the strip
//! onto the concave round, and so do the ends of the rounds next to it. Each of these rounds
//! builds alone. A corner is built only between rounds that stay on their own faces.
//!
//! Here the corners need no surface of their own. Call the part's material behind one wall's plane,
//! away from the recess, a side. The recess is convex, so a point beside it is in the material
//! exactly where it is in one of the sides at least: the part round the recess is the union of its
//! sides. A ball in the material touches one of the walls at most, for they turn away from each
//! other at the corners, and it then lies within that wall's side. The part with its rim rounded
//! is therefore the union of the sides, each with its own edge rounded, and the rounds meet where
//! their surfaces cross.
//!
//! [`plan`] reads from the part whether a rim is such a one, and measures it. The application
//! builds the sides on small blocks ([`Side::block`]), one along each edge and square to it, and
//! takes from the part what they leave out of the ring round the rim ([`RecessRim::ring`]). A
//! place in the ring lies within the block of the wall it is furthest behind, so nothing is left
//! out for want of a block. [`RecessRim::whole_along`] and [`RecessRim::cut_short`] say whether
//! the blocks and the ring were large enough: a round that ends inside its block, or material
//! taken as far as the ring's outside, is no answer. Nor is a round that is not the ball's
//! ([`RecessRim::rolled`]).

use crate::blend::fill_past_rim::SQUARE;
use crate::blend::fillet_overflow::outward_plane;
use crate::curve::curve::CurveKind;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_closest_point;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::recess_rim";

/// How far the ring reaches from the recess, in the rounds' radius. The rounds reach one.
const RING: f64 = 1.25;

/// How far a side's block reaches from its wall, and over the face, in the rounds' radius: the
/// ball rolls clear of the block's own sides.
const BLOCK: f64 = 3.0;

/// How far a side's block runs on past the ring's corners, in the rounds' radius.
const ON: f64 = 0.5;

/// How far from tangent, in degrees, a round may meet the faces it rolls on
/// ([`RecessRim::rolled`]). A ball of radius `r` kept on a flat strip of width `w` cuts into a
/// concave round of radius `R` behind it at an angle of sine `(r - w) / R`.
const SMOOTH_DEG: f64 = 0.05;

/// The rim of a recess with flat walls, planned by [`plan`].
#[derive(Debug, Clone, PartialEq)]
pub struct RecessRim {
    /// The face's outward normal.
    pub up: Vec3,
    /// The outline of the recess and the material round it that the rounds may change, end to
    /// end, in a plane along the face: deeper than the rounds reach down the walls, and above
    /// the recess's floor.
    pub ring: Vec<Point3>,
    /// The recess's outline in the same plane.
    pub opening: Vec<Point3>,
    /// The height of the ring, the opening and the blocks along [`Self::up`].
    pub height: f64,
    /// The sides, one for each edge of the rim in the outline's order.
    pub sides: Vec<Side>,
    /// The tolerance points are compared within.
    tolerance: f64,
}

/// One side of a [`RecessRim`].
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    /// The bottom of the side's block, a rectangle in the ring's plane: from the wall into the
    /// material, and on past the edge at both ends.
    pub block: [Point3; 4],
    /// Whether the edge is one of those picked.
    pub picked: bool,
    /// The middle of the edge.
    pub middle: Point3,
    /// The unit normal of the wall's plane, away from the recess.
    out: Vec3,
}

fn invalid(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// `all` from its second on, and its first at the end: what follows each, round a loop.
fn after<T>(all: &[T]) -> impl Iterator<Item = &T> {
    all.iter().skip(1).chain(all.first())
}

/// Where vertex `v` lies.
fn at(b: &Brep, v: VertexId) -> Result<Point3> {
    Ok(b.vertex(v)?.point)
}

/// The two vertices of edge `e` where it is a straight line.
fn line_ends(b: &Brep, e: EdgeId) -> Result<Option<[VertexId; 2]>> {
    let straight =
        edge::evaluation_curve(b, e)?.is_some_and(|c| matches!(c.kind(), CurveKind::Line(_)));
    Ok(match edge::start_end_vertices(b, e)? {
        (Some(s), Some(t)) if straight && s != t => Some([s, t]),
        _ => None,
    })
}

/// The loop of straight edges of face `f` that `first` is one of, each with the vertex it is
/// entered at, in turn. `None` where the loop has another edge, or two loops touch.
fn straight_loop(b: &Brep, f: FaceId, first: EdgeId) -> Result<Option<Vec<(EdgeId, VertexId)>>> {
    let on_face = face4::edges(b, f, None, false, None)?;
    let Some([start, mut head]) = line_ends(b, first)? else {
        return Ok(None);
    };
    let mut out = vec![(first, start)];
    // each step takes one edge of the face
    while head != start {
        let mut next = None;
        for e in vertex::edges(b, head, None)? {
            if !on_face.contains(&e) || out.iter().any(|(o, _)| *o == e) {
                continue;
            }
            let Some([s, t]) = line_ends(b, e)? else {
                return Ok(None);
            };
            if next.is_some() {
                return Ok(None);
            }
            next = Some((e, if s == head { t } else { s }));
        }
        let Some((e, onto)) = next else {
            return Ok(None);
        };
        out.push((e, head));
        head = onto;
    }
    Ok(Some(out))
}

/// The rim the edges `picked` lie on, all on one flat face of `b`, for a round of `size`: `None`
/// unless two or more of them are picked, the rim is a loop of straight edges about a convex
/// opening, each of its walls is a plane square to the face, and the walls meet in straight
/// edges that run down past the round.
///
/// # Errors
/// [`SolidError::InvalidInput`] for no edges or a size not finite and positive; the kernel's
/// errors reading the body.
pub fn plan(k: &Kernel, b: &Brep, picked: &[EdgeId], size: f64) -> Result<Option<RecessRim>> {
    let Some(&first) = picked.first() else {
        return Err(invalid("no edges"));
    };
    if !(size.is_finite() && size > 0.0) {
        return Err(invalid("a size not finite and positive"));
    }
    if picked.len() < 2 {
        return Ok(None);
    }
    for f in edge::faces(b, first, None)? {
        let Ok((_, up)) = outward_plane(k, b, f) else {
            continue;
        };
        let Some(rim) = straight_loop(b, f, first)? else {
            continue;
        };
        if !picked.iter().all(|p| rim.iter().any(|(e, _)| e == p)) {
            continue;
        }
        if let Some(found) = measured(k, b, f, up, &rim, picked, size)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// [`plan`] for the loop `rim` of the face `f` with the outward normal `up`.
fn measured(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    up: Vec3,
    rim: &[(EdgeId, VertexId)],
    picked: &[EdgeId],
    size: f64,
) -> Result<Option<RecessRim>> {
    let tolerance = vertex::corner::xsect_tol_3d_of_brep(k, b);
    if rim.len() < 3 {
        return Ok(None);
    }
    let mut corners = Vec::new();
    let mut depth = f64::INFINITY;
    for &(_, v) in rim {
        let p = at(b, v)?;
        corners.push(p);
        // the walls meet in one edge, straight down
        let mut down = None;
        for e in vertex::edges(b, v, None)? {
            if rim.iter().any(|(r, _)| *r == e) {
                continue;
            }
            let Some([s, t]) = line_ends(b, e)? else {
                return Ok(None);
            };
            let run = at(b, if s == v { t } else { s })? - p;
            let long = run.length();
            if down.is_some() || run.dot(up) >= 0.0 || run.cross(up).length() > SQUARE * long {
                return Ok(None);
            }
            down = Some(long);
        }
        let Some(long) = down else {
            return Ok(None);
        };
        depth = depth.min(long);
    }
    if depth <= size + tolerance {
        return Ok(None);
    }
    // each wall's normal, away from the recess: against the wall's own
    let mut outs = Vec::new();
    for &(e, _) in rim {
        let walls: Vec<FaceId> = edge::faces(b, e, None)?
            .into_iter()
            .filter(|w| *w != f)
            .collect();
        let [w] = walls.as_slice() else {
            return Ok(None);
        };
        let Ok((_, normal)) = outward_plane(k, b, *w) else {
            return Ok(None);
        };
        if normal.dot(up).abs() > SQUARE {
            return Ok(None);
        }
        outs.push(-normal);
    }
    // convex, with the opening inside: every other corner lies on the recess's side of each wall
    for (i, ((p, next), out)) in corners.iter().zip(after(&corners)).zip(&outs).enumerate() {
        if (*next - *p).dot(*out).abs() > tolerance {
            return Ok(None);
        }
        for (j, q) in corners.iter().enumerate() {
            if j != i && q != next && (*q - *p).dot(*out) >= -tolerance {
                return Ok(None);
            }
        }
    }
    let below = up * (-0.5 * (size + depth));
    // the outline's corners moved out with both walls
    let mut ring = Vec::new();
    let before = outs.last().into_iter().chain(&outs);
    for (p, (before, next)) in corners.iter().zip(before.zip(&outs)) {
        // the walls are not parallel (convex)
        let moved = *p + (*next + *before) * (RING * size / (1.0 + next.dot(*before)));
        if !moved.length().is_finite() {
            return Ok(None);
        }
        ring.push(moved + below);
    }
    let mut sides = Vec::new();
    let ends = corners.iter().zip(after(&corners));
    let moved = ring.iter().zip(after(&ring));
    for ((&(e, _), &out), ((&p, &q), (&from, &to))) in rim.iter().zip(&outs).zip(ends.zip(moved)) {
        let Ok(along) = (q - p).unitize() else {
            return Ok(None);
        };
        let foot = p + below;
        let start = foot + along * ((from - foot).dot(along) - ON * size);
        let end = foot + along * ((to - foot).dot(along) + ON * size);
        let deep = out * (BLOCK * size);
        sides.push(Side {
            block: [start, start + deep, end + deep, end],
            picked: picked.contains(&e),
            middle: p + (q - p) * 0.5,
            out,
        });
    }
    Ok(Some(RecessRim {
        up,
        ring,
        opening: corners.iter().map(|p| *p + below).collect(),
        height: -below.dot(up) + BLOCK * size,
        sides,
        tolerance,
    }))
}

impl RecessRim {
    /// Whether `p` lies on an end of `side`'s block, or on its top.
    fn on_end(&self, side: &Side, p: Point3) -> bool {
        let [start, _, _, end] = side.block;
        let on = |from: Point3, run: Vec3| {
            let long = run.length();
            ((p - from).dot(run) / long - long).abs() <= self.tolerance
        };
        on(start, end - start) || on(end, start - end) || on(start, self.up * self.height)
    }

    /// The edge of `b`, the part within `side`'s block, that the rim's edge lies on, by its index.
    ///
    /// # Errors
    /// The kernel's errors reading the edges.
    pub fn edge_of(&self, k: &Kernel, b: &Brep, side: &Side) -> Result<Option<usize>> {
        for (i, &e) in b.edge_list().iter().enumerate() {
            if line_ends(b, e)?.is_some()
                && edge_closest_point(k, b, e, side.middle)?.closest.distance <= self.tolerance
            {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// Whether the edges `chain` of the part within `side`'s block round that side whole: they lie
    /// in its wall's plane and run from an end of the block to an end of it.
    ///
    /// # Errors
    /// The kernel's errors reading the edges.
    pub fn whole_along(&self, b: &Brep, side: &Side, chain: &[EdgeId]) -> Result<bool> {
        let mut free: Vec<VertexId> = Vec::new();
        for &e in chain {
            let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
                return Ok(false);
            };
            for v in [s, t] {
                if (at(b, v)? - side.middle).dot(side.out).abs() > self.tolerance {
                    return Ok(false);
                }
                if free.contains(&v) {
                    free.retain(|x| *x != v);
                } else {
                    free.push(v);
                }
            }
        }
        let [s, t] = free.as_slice() else {
            return Ok(false);
        };
        Ok(self.on_end(side, at(b, *s)?) && self.on_end(side, at(b, *t)?))
    }

    /// Whether the faces `made` along `side`, on the part within its block, are what a ball rolling
    /// along the side's edge leaves: they meet every face but the block's ends and top smoothly.
    /// A round that went on under a face it should have rolled onto leaves a sharp edge there,
    /// and the check of the body does not see it.
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    pub fn rolled(&self, k: &Kernel, b: &mut Brep, side: &Side, made: &[FaceId]) -> Result<bool> {
        let [start, _, _, end] = side.block;
        let ends = [(start, start - end), (end, end - start)]
            .into_iter()
            .chain([(start + self.up * self.height, self.up)])
            .collect::<Vec<_>>();
        for &f in made {
            for e in face4::edges(b, f, None, false, None)? {
                let mut cut = false;
                for g in edge::faces(b, e, None)? {
                    if let Ok((p, normal)) = outward_plane(k, b, g) {
                        cut |= ends
                            .iter()
                            .any(|(q, out)| self.faces_out(p, normal, *q, *out));
                    }
                }
                if !cut && !edge::is_tangent_edge(k, b, e, SMOOTH_DEG, false)? {
                    return Ok(false);
                }
            }
        }
        Ok(!made.is_empty())
    }

    /// Whether the plane through `p` with the outward unit `normal` is the one through `q` that
    /// faces along `out`.
    fn faces_out(&self, p: Point3, normal: Vec3, q: Point3, out: Vec3) -> bool {
        let long = out.length();
        normal.dot(out) > 0.0
            && normal.cross(out).length() <= SQUARE * long
            && (p - q).dot(normal).abs() <= self.tolerance
    }

    /// Whether `taken`, what the rounds take from the ring, reaches the ring's outside, top or
    /// bottom: it would go on past it.
    ///
    /// # Errors
    /// The kernel's errors reading the faces.
    pub fn cut_short(&self, k: &Kernel, taken: &Brep) -> Result<bool> {
        let Some(&foot) = self.ring.first() else {
            return Ok(true);
        };
        let mut bounds: Vec<(Point3, Vec3)> = self
            .ring
            .iter()
            .zip(&self.sides)
            .map(|(p, side)| (*p, side.out))
            .collect();
        bounds.push((foot, -self.up));
        bounds.push((foot + self.up * self.height, self.up));
        for f in taken.face_list() {
            let Ok((p, normal)) = outward_plane(k, taken, *f) else {
                continue;
            };
            if bounds
                .iter()
                .any(|(q, out)| self.faces_out(p, normal, *q, *out))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
