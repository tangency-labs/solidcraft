//! Which of an opening's picked loops is its rim and which are its holes, and where the seams
//! between them end: how Fill reads several loops
//! picked together.
//!
//! Upstream: none (not in SMLib).
//!
//! # Nesting ([`loop_nesting`])
//!
//! Each loop is a closed chain of curves, each with whether the loop runs along it, and its vector
//! area `A` is [`loop_area`]'s. **The rim** is the loop of the largest `|A|` (the first on a tie);
//! the others are its holes when the following is certified, and the answer says which step failed
//! where it is not:
//! 1. **Projection.** Every loop is projected along the rim's `Â` onto the plane through the origin
//!    spanned by a frame `e₁, e₂` square to it (`e₁` from `Â` and the coordinate axis it is least
//!    along, `e₂ = Â × e₁`). The projection is linear in homogeneous coordinates, so each curve's
//!    Bézier pieces (`eval::query::bezier_spans`) project to planar rational Bézier pieces of the
//!    same degree, their weights unchanged. One frame serves every loop, so every answer below is
//!    an answer for that one linear map. Each loop's pieces are taken in its order (a curve run
//!    against its parameter has its pieces and their points reversed), and where one piece's last
//!    point is not bitwise the next piece's first (two Bézier pieces of one spline, or two edges
//!    meeting within their tolerance), a piece of degree 1 between the two, their bitwise copies,
//!    closes the gap: each outline is closed exactly, so a ray through a shared end meets it on
//!    both sides alike (the even–odd rule's ends, below) and crossings are neither lost nor doubled.
//! 2. **Outlines apart.** Every two loops' outlines are shown apart: each pair of pieces is halved
//!    (de Casteljau, `eval::query::halves`, the larger box's piece first) until the boxes of their
//!    control points, each widened by the rounding below, are disjoint. A rational piece with
//!    positive weights lies in the hull of its points, so in their box. A pair still meeting after
//!    [`MAX_DEPTH`] halvings of one piece is undecided: two outlines that touch, cross or come
//!    within rounding of each other never come apart. Past [`MAX_PAIRS`] pairs in all the answer
//!    is too complex, a refusal of its own.
//! 3. **Holds.** Each hole's first vertex is held by the rim's outline or not, by the even–odd rule
//!    on the pieces themselves (`eval::query::ray_crossings`); by step 2 it is clear of every
//!    outline. A hole the rim does not hold lies apart from it: separate openings. Undecided
//!    (rounding): undecided.
//! 4. **Shallow.** The loops' depths along `Â` (each control point's `x · Â`; a curve lies in the
//!    hull of its points, so between their least and largest depth) must span no more than the
//!    rim's projected outline is wide (the smaller side of its box in the frame): every loop lies
//!    within one rim's width of the rim along the direction it is filled across. Else deep: a
//!    tube drilled across from both sides projects as nested circles, rim and hole, but the
//!    holes lie a tube's width apart, two openings. The ratio 1 is the provisional band (an
//!    undecided nesting is refused clearly rather than guessed). Rounding: both sides are widened
//!    as the boxes are, against the refusal.
//! 5. **Holes within holes.** A hole whose first vertex another hole's outline holds lies inside
//!    that hole.
//! 6. **Ways round.** A hole runs the other way round from the rim, the opening on its left:
//!    a hole whose `A` points the rim's way (`A_h · A_rim > 0`) is to be walked
//!    the other way round; `A_h · A_rim = 0` gives it no way round: undecided.
//!
//! With the outlines apart, every hole held by the rim and by no other hole, and the opening
//! shallow, the loops bound one region of the projection's plane, the rim's inside less the
//! holes': one opening with holes, which Fill lays out. The rim's projection is not shown free of
//! crossing itself: a saddle's is, and a loop round more than half a ball, whose projection folds
//! over, has its holes read by the even–odd rule (a rim round a ball past its equator). Not
//! guarded: a rim
//! round more than half a cylinder whose hole's `|A|` is larger outranks it, and is then read as
//! a hole outside the other (separate openings, refused).
//!
//! **Rounding (the widening).** A projected coordinate `h · e` of a homogeneous control point is
//! three products and two sums, within `γ₃ Σ|hᵢ||eᵢ|` of the projection by the rounded frame, and
//! its division by the weight rounds the quotient once: `4u·S` with `S` the largest
//! `(|x| + |y| + |z|)/w` of the loops' control points and `u` the unit roundoff. A halving of a
//! piece of degree `p` is `p` levels of averages, each a halving of two coordinates and their sum
//! (one rounding of the sum, the halvings exact but where they underflow, `HALVING_UNDERFLOW`),
//! applied to the weights as to the coordinates: at most `2p·u·S` on a point after its division.
//! A box at depth `d` of a piece of degree `p` is widened on every side by
//! `(8 + (4 + 2p)·d)·u·S + d·p·HALVING_UNDERFLOW`: above those counts with room.
//!
//! # Seams ([`opening_seams`])
//!
//! Where the seams between the loops end, at the loops' vertices: record points, so
//! each seam end is a stop of the attachment's runs (a closed run's anchor must be a chain vertex).
//! These are choices of quality, not certificates: the distances are compared as computed, the
//! first on a tie.
//! - **One hole** (a ring): the ring's start pair, the nearest pair of vertices, one on each loop
//!   (the first in order, the rim's then the hole's, on a tie).
//! - **More holes** (two pieces): the seams O–H₁, H₁–H₂, …, `H_h`–O. The holes are visited in
//!   order along the line through the two hole centres farthest apart (a centre is the mean of a
//!   loop's vertices; the first pair on a tie; ties along it by the holes' order), so the seams
//!   between holes run one way across the opening. Then each loop's two seam ends (incoming,
//!   outgoing) are chosen together, the seams' whole length (between their ends' points) the
//!   least, the first such on a tie: two different vertices of each hole, and two of the rim, its
//!   outgoing one among the [`RIM_STARTS`] vertices nearest the first hole's centre. The choice is
//!   a pass along the chain per rim start: at each hole, the cheapest way in to each of its
//!   vertices (over the previous loop's ways out), then the cheapest way out of each vertex from a
//!   different way in (the best and second best ways in). Two seams that share a hole and cross,
//!   taken straight between their ends, are never the least: swapping their ends on the hole
//!   shortens them together (the triangle inequality). On a loop of one vertex (a loop of one
//!   edge) the other end is `None`, left to the layout, which places it by count, halfway round its
//!   loop's run from the vertex; such an end counts at the loop's centre.
//! - **Clear of the other loops.** Each seam with both ends on vertices, taken straight between
//!   them in the nesting's projection, must be shown clear of every loop but its own two (step 2's
//!   boxes, the seam a piece of degree 1): a seam across a third island would cut through it.
//!   Else the pick is refused naming the seam and the island ([`SeamPick::Crosses`]), and too many
//!   pieces to decide is [`SeamPick::TooComplex`]. Free ends are not checked (no place yet).
//!
//! # Work
//!
//! [`loop_nesting`]: the loops' pieces once each, the pairs of step 2 at most [`MAX_PAIRS`] in all,
//! each piece halved at most [`MAX_DEPTH`] times; [`opening_seams`]: the ring's pair quadratic in
//! its two loops' vertices; the pieces' choice, per rim start (at most [`RIM_STARTS`]), the sum
//! over the chain of each loop's vertex count times the previous loop's, plus its own; the seams'
//! clearance as step 2's. At most [`MAX_LOOPS`] loops. The cancel token is polled per loop and per
//! box pair. No recursion: the halvings work on an explicit stack.
//!
//! Not upstream. Choices: the seam ends are the loops' vertices, not their
//! nearest points (a point inside an edge is no stop of a run), chosen by the seams' least whole
//! length rather than seam by seam, and the holes' order is the one above. A pick the
//! projection cannot decide, a deep one, and a seam across an island are refused (by the caller,
//! with a tip) rather than taken as given: a wrong layout is worse than a clear refusal.

use crate::error::{Result, SolidError};
use crate::eval::query::{bezier_spans, halves, ray_crossings, HALVING_UNDERFLOW};
use crate::kernel::CancelToken;
use crate::math::{Vec2, Vec3};
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::query::rim_turn::loop_area;

const OP: &str = "query::loop_nesting";

/// Most loops one call reads.
pub const MAX_LOOPS: usize = 64;
/// Most halvings of one piece while two outlines are shown apart.
pub const MAX_DEPTH: u32 = 48;
/// Most pairs of pieces looked at while every two outlines are shown apart.
pub const MAX_PAIRS: usize = 1 << 17;
/// Most of the rim's vertices tried as the first seam's end (module notes, Seams): its nearest to
/// the first hole's centre.
pub const RIM_STARTS: usize = 16;
/// The provisional depth band (module notes, step 4): the loops' depths may span at most this
/// times the rim's projected width.
pub const SHALLOW: f64 = 1.0;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn poll(cancel: Option<&CancelToken>) -> Result<()> {
    match cancel {
        Some(t) => t.check(OP),
        None => Ok(()),
    }
}

/// How picked loops make an opening (module notes, Nesting).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nesting {
    /// One opening: loop `outer` is the rim and every other loop one of its holes. `reversed[i]`
    /// says loop `i` runs round the rim's way and is to be walked the other way round to be a
    /// hole (`false` for the rim).
    Holes {
        /// The rim, by its place in the call's list.
        outer: usize,
        /// Per loop, whether it is to be walked the other way round.
        reversed: Vec<bool>,
    },
    /// Loop `apart` lies clear outside the rim `outer`: separate openings.
    Apart {
        /// The rim.
        outer: usize,
        /// The loop outside it.
        apart: usize,
    },
    /// Loop `apart` lies inside the rim `outer` seen along the opening's direction, but deeper
    /// along it than the rim is wide (module notes, step 4): separate openings.
    Deep {
        /// The rim.
        outer: usize,
        /// The loop farthest from it along the direction.
        apart: usize,
    },
    /// Loop `inner` lies inside the hole `hole`: a hole in a hole.
    Nested {
        /// The hole.
        hole: usize,
        /// The loop inside it.
        inner: usize,
    },
    /// Loops `a` and `b` could not be told apart or placed: their outlines meet, overlap or come
    /// within rounding of each other seen along the rim's area, or a hold was undecided.
    Undecided {
        /// One loop.
        a: usize,
        /// The other.
        b: usize,
    },
    /// Loops `a` and `b` have too many curve pieces to decide how they lie within
    /// [`MAX_PAIRS`].
    TooComplex {
        /// One loop.
        a: usize,
        /// The other.
        b: usize,
    },
}

/// A planar rational Bézier piece: homogeneous control points `[x w, y w, 0, w]`.
type Piece2 = Vec<[f64; 4]>;

/// A curve's control point as `[x w, y w, z w, w]` (a polynomial curve's weight 1, a planar
/// curve's `z` 0).
pub(super) fn hom(c: &CPoint) -> [f64; 4] {
    let z = if c.z == NOZ { 0.0 } else { c.z };
    if c.w == NOW {
        [c.x, c.y, z, 1.0]
    } else {
        [c.x, c.y, z, c.w]
    }
}

/// A frame square to the unit `n`: `e₁` from `n` and the coordinate axis it is least along,
/// `e₂ = n × e₁`.
fn frame(n: Vec3) -> Option<(Vec3, Vec3)> {
    let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
    let axis = if ax <= ay && ax <= az {
        Vec3::new(1.0, 0.0, 0.0)
    } else if ay <= az {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let (_, e1) = n.cross(axis).length_and_unit()?;
    Some((e1, n.cross(e1)))
}

/// A homogeneous point projected onto the frame's plane, its weight kept.
fn project(h: [f64; 4], e1: Vec3, e2: Vec3) -> [f64; 4] {
    let [x, y, z, w] = h;
    [
        x * e1.x + y * e1.y + z * e1.z,
        x * e2.x + y * e2.y + z * e2.z,
        0.0,
        w,
    ]
}

/// The box `[x_min, x_max, y_min, y_max]` of a planar piece's points, widened by `margin`; `None`
/// for a weight that is not positive or a point that is not finite.
fn bounds(piece: &[[f64; 4]], margin: f64) -> Option<[f64; 4]> {
    let mut b = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for h in piece {
        if !(h[3].is_finite() && h[3] > 0.0) {
            return None;
        }
        let (x, y) = (h[0] / h[3], h[1] / h[3]);
        if !(x.is_finite() && y.is_finite()) {
            return None;
        }
        b = [b[0].min(x), b[1].max(x), b[2].min(y), b[3].max(y)];
    }
    let out = [b[0] - margin, b[1] + margin, b[2] - margin, b[3] + margin];
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// The widening of a box of a piece of `points` control points at halving depth `depth` (module
/// notes, Rounding).
fn widening(scale: f64, depth: u32, points: usize) -> f64 {
    let d = f64::from(depth);
    let p = f64::from(u32::try_from(points.saturating_sub(1)).unwrap_or(u32::MAX));
    (8.0 + (4.0 + 2.0 * p) * d) * (f64::EPSILON * 0.5) * scale + d * p * HALVING_UNDERFLOW
}

/// Whether two outlines are shown apart (module notes, step 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clear {
    /// Shown apart.
    Apart,
    /// Meeting, or within rounding: undecided.
    Meet,
    /// Past [`MAX_PAIRS`] pairs.
    Budget,
}

/// Whether the outlines `a` and `b` are shown apart (module notes, step 2). `pairs` counts the
/// pairs looked at, across calls.
fn apart(
    a: &[Piece2],
    b: &[Piece2],
    scale: f64,
    pairs: &mut usize,
    cancel: Option<&CancelToken>,
) -> Result<Clear> {
    if a.len().saturating_mul(b.len()) > MAX_PAIRS {
        return Ok(Clear::Budget);
    }
    let mut todo: Vec<(Piece2, u32, Piece2, u32)> = Vec::new();
    for p in a {
        for q in b {
            todo.push((p.clone(), 0, q.clone(), 0));
        }
    }
    while let Some((p, dp, q, dq)) = todo.pop() {
        *pairs += 1;
        if *pairs > MAX_PAIRS {
            return Ok(Clear::Budget);
        }
        if pairs.trailing_zeros() >= 10 {
            poll(cancel)?;
        }
        let (Some(bp), Some(bq)) = (
            bounds(&p, widening(scale, dp, p.len())),
            bounds(&q, widening(scale, dq, q.len())),
        ) else {
            return Ok(Clear::Meet);
        };
        if bp[1] < bq[0] || bq[1] < bp[0] || bp[3] < bq[2] || bq[3] < bp[2] {
            continue;
        }
        let size = |b: [f64; 4]| (b[1] - b[0]).max(b[3] - b[2]);
        if size(bp) >= size(bq) {
            if dp >= MAX_DEPTH {
                return Ok(Clear::Meet);
            }
            let (l, r) = halves(&p);
            todo.push((r, dp + 1, q.clone(), dq));
            todo.push((l, dp + 1, q, dq));
        } else {
            if dq >= MAX_DEPTH {
                return Ok(Clear::Meet);
            }
            let (l, r) = halves(&q);
            todo.push((p.clone(), dp, r, dq + 1));
            todo.push((p, dp, l, dq + 1));
        }
    }
    Ok(Clear::Apart)
}

/// Whether the outline `pieces` holds `p` by the even–odd rule; `None` where a piece's crossings
/// are undecided.
fn holds(pieces: &[Piece2], p: Vec2) -> Option<bool> {
    let mut count = 0usize;
    for piece in pieces {
        count += ray_crossings(piece, p)?;
    }
    Some(count % 2 == 1)
}

/// The loops projected (module notes, step 1): each loop's pieces in its order, closed exactly,
/// each loop's depth range along the unit `axis` (its control points' least and largest), and
/// the scale `S` of the widening.
struct Outlines {
    pieces: Vec<Vec<Piece2>>,
    depth: Vec<[f64; 2]>,
    scale: f64,
}

/// [`Outlines`] of `loops` along the unit `axis`; `None` where `axis` gives no frame.
fn outlines(
    loops: &[Vec<(&Curve, bool)>],
    axis: Vec3,
    cancel: Option<&CancelToken>,
) -> Result<Option<Outlines>> {
    let Some((e1, e2)) = frame(axis) else {
        return Ok(None);
    };
    let mut all = Vec::new();
    let mut depth = Vec::new();
    let mut scale = 0.0f64;
    for l in loops {
        poll(cancel)?;
        let mut pieces: Vec<Piece2> = Vec::new();
        let mut range = [f64::INFINITY, f64::NEG_INFINITY];
        for &(c, along) in l {
            let ctrl: Vec<[f64; 4]> = c.cpts().iter().map(hom).collect();
            let (lo, hi) = c.param_bounds();
            let spans = bezier_spans(c.knots(), &ctrl, [lo, hi])
                .ok_or_else(|| invalid("a loop's curve whose pieces cannot be read"))?;
            let mut own: Vec<Piece2> = Vec::new();
            for (_, piece) in spans {
                for h in &piece {
                    scale = scale.max((h[0].abs() + h[1].abs() + h[2].abs()) / h[3]);
                    let d = (h[0] * axis.x + h[1] * axis.y + h[2] * axis.z) / h[3];
                    range = [range[0].min(d), range[1].max(d)];
                }
                let mut q: Piece2 = piece.iter().map(|&h| project(h, e1, e2)).collect();
                if !along {
                    q.reverse();
                }
                own.push(q);
            }
            if !along {
                own.reverse();
            }
            pieces.extend(own);
        }
        if pieces.is_empty() {
            return Err(invalid("a loop of no curve"));
        }
        // close every gap between consecutive pieces with a piece of degree 1 (module notes)
        let mut closed: Vec<Piece2> = Vec::new();
        let count = pieces.len();
        for k in 0..count {
            let (Some(this), Some(next)) = (
                pieces.get(k),
                pieces.get((k + 1).checked_rem(count).unwrap_or(0)),
            ) else {
                continue;
            };
            closed.push(this.clone());
            if let (Some(&end), Some(&start)) = (this.last(), next.first()) {
                if end != start {
                    closed.push(vec![end, start]);
                }
            }
        }
        all.push(closed);
        depth.push(range);
    }
    if !(scale.is_finite() && depth.iter().flatten().all(|d| d.is_finite())) {
        return Err(invalid("a loop's control points are not finite"));
    }
    Ok(Some(Outlines {
        pieces: all,
        depth,
        scale,
    }))
}

/// How the loops `loops` make an opening (module notes, Nesting): each a closed chain of curves,
/// each with whether the loop runs along it. Polls `cancel`.
///
/// # Errors
/// `InvalidInput` for fewer than two loops or more than [`MAX_LOOPS`], a loop of no curve, or a
/// curve whose pieces cannot be read (not a valid spline, a weight not positive); [`loop_area`]'s;
/// the cancel token's.
#[allow(clippy::too_many_lines)]
pub fn loop_nesting(
    loops: &[Vec<(&Curve, bool)>],
    cancel: Option<&CancelToken>,
) -> Result<Nesting> {
    let n = loops.len();
    if !(2..=MAX_LOOPS).contains(&n) {
        return Err(invalid(
            "fewer than two loops, or more than a nesting reads",
        ));
    }
    let mut areas = Vec::new();
    for l in loops {
        areas.push(loop_area(l)?);
    }
    // the rim: the largest |A|, the first on a tie
    let mut outer = 0usize;
    let mut best = f64::NEG_INFINITY;
    for (i, a) in areas.iter().enumerate() {
        let size = a.length_squared();
        if size > best {
            best = size;
            outer = i;
        }
    }
    let other = usize::from(outer == 0);
    let undecided = |a: usize, b: usize| Ok(Nesting::Undecided { a, b });
    let rim_area = areas.get(outer).copied().ok_or_else(|| invalid("no rim"))?;
    let Some(axis) = rim_area
        .length_and_unit()
        .map(|(_, u)| u)
        .filter(|u| u.x.is_finite() && u.y.is_finite() && u.z.is_finite())
    else {
        return undecided(outer, other);
    };
    // 1. the projection
    let Some(o) = outlines(loops, axis, cancel)? else {
        return undecided(outer, other);
    };
    let outline = |l: usize| o.pieces.get(l).map(Vec::as_slice).unwrap_or_default();
    // 2. the outlines apart
    let mut pairs = 0usize;
    for i in 0..n {
        for j in i + 1..n {
            match apart(outline(i), outline(j), o.scale, &mut pairs, cancel)? {
                Clear::Apart => {}
                Clear::Meet => return undecided(i, j),
                Clear::Budget => return Ok(Nesting::TooComplex { a: i, b: j }),
            }
        }
    }
    // 3. the holds, at each hole's first vertex
    let first_vertex = |l: usize| -> Option<Vec2> {
        let h = o.pieces.get(l)?.first()?.first()?;
        let (x, y) = (h[0] / h[3], h[1] / h[3]);
        (x.is_finite() && y.is_finite()).then(|| Vec2::new(x, y))
    };
    for h in (0..n).filter(|&h| h != outer) {
        let Some(p) = first_vertex(h) else {
            return undecided(outer, h);
        };
        match holds(outline(outer), p) {
            Some(true) => {}
            Some(false) => return Ok(Nesting::Apart { outer, apart: h }),
            None => return undecided(outer, h),
        }
    }
    // 4. shallow: the depths span at most the rim's projected width
    let margin = widening(o.scale, 0, 1);
    let width = outline(outer).iter().filter_map(|p| bounds(p, 0.0)).fold(
        [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, q| {
            [
                b[0].min(q[0]),
                b[1].max(q[1]),
                b[2].min(q[2]),
                b[3].max(q[3]),
            ]
        },
    );
    let width = ((width[1] - width[0]).min(width[3] - width[2]) + 2.0 * margin) * SHALLOW;
    let (lo, hi) = o
        .depth
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), d| {
            (a.min(d[0]), b.max(d[1]))
        });
    if hi - lo - 2.0 * margin > width {
        let rim = o.depth.get(outer).copied().unwrap_or([0.0, 0.0]);
        let gap = |d: &[f64; 2]| (d[0] - rim[1]).max(rim[0] - d[1]);
        let farthest = (0..n)
            .filter(|&h| h != outer)
            .max_by(|&a, &b| {
                let (da, db) = (o.depth.get(a), o.depth.get(b));
                let (ga, gb) = (da.map_or(0.0, gap), db.map_or(0.0, gap));
                ga.total_cmp(&gb).then(b.cmp(&a))
            })
            .unwrap_or(other);
        return Ok(Nesting::Deep {
            outer,
            apart: farthest,
        });
    }
    // 5. holes within holes
    for h in (0..n).filter(|&h| h != outer) {
        for g in (0..n).filter(|&g| g != outer && g != h) {
            let Some(p) = first_vertex(g) else {
                return undecided(h, g);
            };
            match holds(outline(h), p) {
                Some(false) => {}
                Some(true) => return Ok(Nesting::Nested { hole: h, inner: g }),
                None => return undecided(h, g),
            }
        }
    }
    // 6. the ways round
    let mut reversed = vec![false; n];
    for (i, a) in areas.iter().enumerate() {
        if i == outer {
            continue;
        }
        let way = a.dot(rim_area);
        if !(way.is_finite() && way != 0.0) {
            return undecided(outer, i);
        }
        if let Some(slot) = reversed.get_mut(i) {
            *slot = way > 0.0;
        }
    }
    Ok(Nesting::Holes { outer, reversed })
}

/// Where one seam ends (module notes, Seams).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeamEnds {
    /// Its two loops, by their places in the call's list (0 the rim).
    pub loops: [usize; 2],
    /// The vertex of each loop it ends at, by its place in that loop's list; `None` where the
    /// loop has no vertex left that is no seam's end (module notes).
    pub ends: [Option<usize>; 2],
}

/// The seams of an opening ([`opening_seams`]), or why they cannot be laid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeamPick {
    /// The seams' ends: none for a rim alone, the ring's start pair for one hole, the seams
    /// O–H₁, …, `H_h`–O for more, in that order.
    Ends(Vec<SeamEnds>),
    /// The seam between loops `seam` would cross loop `other` (module notes, Clear of the other
    /// loops).
    Crosses {
        /// The seam's two loops.
        seam: [usize; 2],
        /// The loop it would cross.
        other: usize,
    },
    /// Too many curve pieces to show the seam between loops `seam` clear of loop `other`.
    TooComplex {
        /// The seam's two loops.
        seam: [usize; 2],
        /// The loop.
        other: usize,
    },
}

/// The nearest pair of points, one of `a` and one of `b`, by squared distance (the first in order
/// on a tie): their places.
fn nearest_pair(a: &[Vec3], b: &[Vec3]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, f64)> = None;
    for (i, &p) in a.iter().enumerate() {
        for (j, &q) in b.iter().enumerate() {
            let d = (p - q).length_squared();
            if best.is_none_or(|(_, _, x)| d < x) {
                best = Some((i, j, d));
            }
        }
    }
    best.map(|(i, j, _)| (i, j))
}

/// The mean of `points` (not empty).
fn centre(points: &[Vec3]) -> Vec3 {
    let sum = points.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, &p| s + p);
    sum * (1.0 / f64::from(u32::try_from(points.len()).unwrap_or(u32::MAX).max(1)))
}

/// One way out of a loop in the pass along the chain (module notes, Seams): its outgoing end, the
/// least length so far, its incoming end and the way out of the previous loop it came from.
#[derive(Clone, Copy, Debug)]
struct Way {
    out: Option<usize>,
    cost: f64,
    inc: Option<usize>,
    back: usize,
}

/// The ways out of loop `l` (vertex points `points`, centre `mid`), from the previous loop's
/// `ways` (its points `before`, centre `before_mid`): the cheapest way in to each end, then the
/// cheapest way out of each end from a different way in.
fn ways_through(
    before: &[Vec3],
    before_mid: Vec3,
    ways: &[Way],
    points: &[Vec3],
    mid: Vec3,
) -> Vec<Way> {
    let at =
        |pts: &[Vec3], c: Vec3, e: Option<usize>| e.and_then(|v| pts.get(v).copied()).unwrap_or(c);
    let ends: Vec<Option<usize>> = if points.len() == 1 {
        vec![Some(0), None]
    } else {
        (0..points.len()).map(Some).collect()
    };
    // the cheapest way in to each end: its cost and the way out of the previous loop
    let mut into: Vec<(Option<usize>, f64, usize)> = Vec::new();
    for &e in &ends {
        let p = at(points, mid, e);
        let mut pick: Option<(f64, usize)> = None;
        for (k, w) in ways.iter().enumerate() {
            let d = w.cost + (at(before, before_mid, w.out) - p).length();
            if pick.is_none_or(|(c, _)| d < c) {
                pick = Some((d, k));
            }
        }
        if let Some((d, k)) = pick {
            into.push((e, d, k));
        }
    }
    let mut out = Vec::new();
    for &e in &ends {
        // the cheapest way in from another end (on a loop of one vertex: the other of the two)
        let pick = into
            .iter()
            .filter(|(i, _, _)| *i != e && (i.is_some() || e.is_some()))
            .fold(None::<&(Option<usize>, f64, usize)>, |b, x| match b {
                Some(y) if y.1 <= x.1 => Some(y),
                _ => Some(x),
            });
        if let Some(&(inc, cost, back)) = pick {
            out.push(Way {
                out: e,
                cost,
                inc,
                back,
            });
        }
    }
    out
}

/// Where the seams between an opening's loops end (module notes, Seams): `vertices` each loop's
/// vertices' points in loop order, the rim's first; `loops` the same loops' curves as
/// [`loop_nesting`] takes them (for the seams' clearance), the rim's first and each hole running
/// the other way round. Polls `cancel`.
///
/// # Errors
/// `InvalidInput` for no loop, more than [`MAX_LOOPS`], counts of `vertices` and `loops` that
/// differ, a loop with no vertex, or a point that is not finite; [`loop_nesting`]'s for reading
/// the loops; the cancel token's.
#[allow(clippy::too_many_lines)]
pub fn opening_seams(
    vertices: &[Vec<Vec3>],
    loops: &[Vec<(&Curve, bool)>],
    cancel: Option<&CancelToken>,
) -> Result<SeamPick> {
    let n = vertices.len();
    if !(1..=MAX_LOOPS).contains(&n) || loops.len() != n {
        return Err(invalid(
            "no loop, more than an opening reads, or loops and vertices that differ",
        ));
    }
    if vertices.iter().any(|v| {
        v.is_empty()
            || v.iter()
                .any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
    }) {
        return Err(invalid(
            "a loop with no vertex, or a vertex that is not finite",
        ));
    }
    let points = |l: usize| vertices.get(l).map(Vec::as_slice).unwrap_or_default();
    if n == 1 {
        return Ok(SeamPick::Ends(Vec::new()));
    }
    if n == 2 {
        let (i, j) =
            nearest_pair(points(0), points(1)).ok_or_else(|| invalid("a loop with no vertex"))?;
        return Ok(SeamPick::Ends(vec![SeamEnds {
            loops: [0, 1],
            ends: [Some(i), Some(j)],
        }]));
    }
    // the holes' order: along the line through the two hole centres farthest apart
    let centres: Vec<Vec3> = (0..n).map(|l| centre(points(l))).collect();
    let at = |l: usize| centres.get(l).copied().unwrap_or(Vec3::new(0.0, 0.0, 0.0));
    let mut far = (1usize, 2usize, f64::NEG_INFINITY);
    for a in 1..n {
        for b in a + 1..n {
            let d = (at(a) - at(b)).length_squared();
            if d > far.2 {
                far = (a, b, d);
            }
        }
    }
    let (from, way) = (at(far.0), at(far.1) - at(far.0));
    let mut holes: Vec<(f64, usize)> = (1..n).map(|h| ((at(h) - from).dot(way), h)).collect();
    holes.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let mut chain = vec![0usize];
    chain.extend(holes.iter().map(|x| x.1));
    // the pass along the chain, per rim start (module notes)
    let rim = points(0);
    let first = chain.get(1).copied().unwrap_or(1);
    let mut starts: Vec<(f64, usize)> = rim
        .iter()
        .enumerate()
        .map(|(i, &p)| ((p - at(first)).length_squared(), i))
        .collect();
    starts.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    let mut rim_out: Vec<Option<usize>> =
        starts.iter().take(RIM_STARTS).map(|x| Some(x.1)).collect();
    if rim.len() == 1 {
        rim_out.push(None);
    }
    let mut best: Option<(f64, Vec<[Option<usize>; 2]>)> = None;
    for &out0 in &rim_out {
        let mut layers: Vec<Vec<Way>> = vec![vec![Way {
            out: out0,
            cost: 0.0,
            inc: None,
            back: 0,
        }]];
        for w in chain.windows(2) {
            poll(cancel)?;
            let [prev, l] = w else {
                continue;
            };
            let Some(last) = layers.last() else {
                break;
            };
            let next = ways_through(points(*prev), at(*prev), last, points(*l), at(*l));
            layers.push(next);
        }
        // back to the rim, at an end other than the first seam's
        let last_hole = chain.last().copied().unwrap_or(0);
        let Some(last) = layers.last() else {
            continue;
        };
        let mut ins: Vec<Option<usize>> = (0..rim.len()).map(Some).collect();
        if rim.len() == 1 {
            ins.push(None);
        }
        for in_rim in ins.into_iter().filter(|&e| e != out0) {
            let p = in_rim
                .and_then(|v| rim.get(v).copied())
                .unwrap_or_else(|| at(0));
            for (k, w) in last.iter().enumerate() {
                let q = w
                    .out
                    .and_then(|v| points(last_hole).get(v).copied())
                    .unwrap_or_else(|| at(last_hole));
                let d = w.cost + (q - p).length();
                if best.as_ref().is_none_or(|(c, _)| d < *c) {
                    // the ends back from here: per hole (incoming, outgoing)
                    let mut ends = Vec::new();
                    let mut at_k = k;
                    for layer in layers.iter().skip(1).rev() {
                        let Some(way) = layer.get(at_k) else {
                            break;
                        };
                        ends.push([way.inc, way.out]);
                        at_k = way.back;
                    }
                    ends.reverse();
                    ends.push([in_rim, out0]);
                    best = Some((d, ends));
                }
            }
        }
    }
    let Some((_, states)) = best else {
        return Err(invalid("an opening whose seams have no ends"));
    };
    // per hole in chain order its (incoming, outgoing), then the rim's (incoming, outgoing)
    let rim_state = states.last().copied().unwrap_or([None, None]);
    chain.push(0);
    let mut seams = Vec::new();
    for (t, w) in chain.windows(2).enumerate() {
        let [x, y] = w else {
            continue;
        };
        let out = if t == 0 {
            rim_state[1]
        } else {
            states.get(t - 1).and_then(|s| s[1])
        };
        let inc = if *y == 0 {
            rim_state[0]
        } else {
            states.get(t).and_then(|s| s[0])
        };
        seams.push(SeamEnds {
            loops: [*x, *y],
            ends: [out, inc],
        });
    }
    // each seam clear of the other loops, in the nesting's projection
    let rim_area = loops.first().map(|l| loop_area(l.as_slice())).transpose()?;
    let Some(axis) = rim_area
        .and_then(Vec3::length_and_unit)
        .map(|(_, u)| u)
        .filter(|u| u.x.is_finite() && u.y.is_finite() && u.z.is_finite())
    else {
        return Err(invalid("a rim with no vector area"));
    };
    let (Some(o), Some((e1, e2))) = (outlines(loops, axis, cancel)?, frame(axis)) else {
        return Err(invalid("a rim with no frame"));
    };
    let mut pairs = 0usize;
    for s in &seams {
        let [x, y] = s.loops;
        let ends = [
            s.ends[0].and_then(|v| points(x).get(v).copied()),
            s.ends[1].and_then(|v| points(y).get(v).copied()),
        ];
        let [Some(p), Some(q)] = ends else {
            continue;
        };
        let segment: Piece2 = vec![
            project([p.x, p.y, p.z, 1.0], e1, e2),
            project([q.x, q.y, q.z, 1.0], e1, e2),
        ];
        let scale = o.scale.max(p.x.abs() + p.y.abs() + p.z.abs());
        for other in (0..n).filter(|&k| k != x && k != y) {
            let outline = o.pieces.get(other).map(Vec::as_slice).unwrap_or_default();
            match apart(
                std::slice::from_ref(&segment),
                outline,
                scale,
                &mut pairs,
                cancel,
            )? {
                Clear::Apart => {}
                Clear::Meet => {
                    return Ok(SeamPick::Crosses {
                        seam: [x, y],
                        other,
                    })
                }
                Clear::Budget => {
                    return Ok(SeamPick::TooComplex {
                        seam: [x, y],
                        other,
                    })
                }
            }
        }
    }
    Ok(SeamPick::Ends(seams))
}

#[cfg(test)]
mod tests;
