//! Closed loft sections matched for the loft's walls: each wound the way the one before it is,
//! cut to the same vertices, and started at the segment that joins the first segment of the
//! section before it.
//!
//! Upstream: none (not in SMLib). SolidCraft's loft section matching (`crates/kernel/src/
//! build.rs` `loft_numbered_loops`, `loft_pairing.rs`, and the circle re-splitting of
//! `numbered.rs`), moved into the kernel so no application builds it.
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`match_loft_sections`]    | (none; SolidCraft's `loft_numbered_loops`) |
//! | [`LoftSection`]            | (none) |
//! | [`MatchedSection`]         | (none; SolidCraft's `NumberedLoop` after matching) |
//! | `correspond` (private)     | (none; SolidCraft's `loft_pairing::correspond`) |
//! | `circle_breaks` (private)  | (none; SolidCraft's `numbered::circle_breaks`) |
//! | [`match_loft_section_runs`] | (none) |
//! | [`SectionPoint`], [`ShownConnector`], [`LoftMatch`] | (none) |
//! | [`handles`]                | (none) |
//! | [`open`]                   | (none; SolidCraft's open sections) |
//! | [`points`]                 | (none) |
//! | [`runs`]                   | (none) |
//! | [`loft_row_params`]        | (none) |
//!
//! **Winding.** Each section winds the way the section before it does about the normal they
//! share (its plane's normal, turned over where it faces back from the one before, as
//! [`crate::geom::plane_height::faces_back`] decides), so sections whose planes turn on round the
//! loft (a bar bent half a turn, a bend of a quarter turn) keep one winding.
//!
//! **Pairing.** A loft's side faces run from a point of one section to a point of the next, so
//! every section needs the same number of vertices, in the same order round. Each section that
//! is not a full circle is paired with the one before it ([`correspond`]): each vertex of either
//! is paired with a vertex of the other or left alone, and a lone vertex then splits the other
//! section's segment where it lands, so both gain the vertices only the other had, and every
//! section before takes the same cuts. The pairing is the one that costs least, round both loops
//! in order. The cost of joining two points is how far apart they are, each section moved to its
//! centroid and scaled to unit area, in one frame (the first plane's axes, carried from plane to
//! plane by the least rotation between their normals), plus how much their tangents differ on
//! either side; a lone vertex costs a little more ([`UNPAIRED`]), so that two points that line up
//! pair. The cyclic alignment is a shortest path through the grid of both loops' vertices, found
//! for every start by divide and conquer: two best paths from different starts can always be
//! chosen not to cross, so each start's path is searched between its neighbours' ([`best_walk`]).
//! Between two pairs, a lone vertex lands at the same share of the length between the pairs; with
//! no pair at all, on the nearest point. A segment of no length has no vertex of its own: it is
//! left out of the pairing and of the matched section, and the piece before it runs over it.
//!
//! **Circles.** A full circle has no corners of its own: it is split at the directions of the
//! section before it (the first section that is not a circle when it comes first, or the one
//! with the most segments when every section is a circle) and started where its vertices line up
//! best with that section's. Where those directions turn back on themselves (a comb, a U), it is
//! split at the shares of the section's perimeter instead. In a loft of these two sections alone,
//! in parallel planes and without rails, those walls are judged before they are made: where they
//! fold ([`folds`]) or two of them are proved to cross ([`crossing`]), the circle is split by the
//! section's convex hull ([`hull_turn`]) if the walls are then proved apart. So it is where they only
//! seem to cross ([`crossing::Walls::Near`]). Otherwise the split stays: walls that cross are made
//! as they were, and walls that fold are refused (see **Folds**).
//!
//! **Ellipses.** A full ellipse is paired as any smooth section is. In a loft of an outline of
//! corners and an ellipse alone, in parallel planes and without rails, the walls are judged as a
//! circle's are: where they fold or two of them are proved to cross, and no connector is given, the
//! pairing by the outline's hull is taken if its walls are proved apart ([`ellipse`]). Otherwise
//! the pairing stays, as for a circle.
//!
//! **Runs of one curve.** A loft's result depends on the curves as they were drawn, not on how a
//! curve is stored: the segments of one drawn curve (a spline's spans) are one curve for the
//! loft. [`match_loft_section_runs`] takes which segments come from one drawn curve, keeps the
//! vertices inside such a run out of the pairing (they pair with no feature; where they land on
//! another section only keeps the segments one for one, spread evenly, and between two pairs
//! they pair among themselves, so a section keeps as many as the section with more, not the
//! vertices of every section paired before it), starts the pairing at the
//! first section with a feature, starts a section that is one smooth run at its point nearest the
//! start of the section it is paired with (or, where the walls from there would fold through
//! themselves and the start of another does not, at the start whose walls turn least,
//! [`folds`]), and gives the runs to [`runs`], which joins each into one curve at the speed its
//! pieces meet with.
//!
//! **Folds.** Two sections in parallel planes whose ruled walls, paired as matched, would fold
//! through themselves are refused ([`SweepFailure::LoftWallsFold`]): the skin would build a wall
//! that passes through itself.
//!
//! **Connectors and rails.** A connector is a point on every section the walls must join: each
//! point is a vertex of its section, and the vertices between two connectors pair as they would
//! without them, inside that strip (the walk through the grid is held at the connectors' pairs).
//! A rail cuts nothing: it turns a full circle's breaks, and the start of a section that is one
//! smooth run, so the rail's points pair. A circle's breaks are carried through the shared frame
//! from the section it follows, so a circle at an angle to it splits as one beside it does.
//!
//! Deviations: the divide and conquer over the starts recurses at most [`MAX_DEPTH`] (64) deep,
//! well above the log2 of any grid within [`MAX_CELLS`] (about 22).

// The range tests refuse NaN by negation (`!(x > y)`), kept as written.
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::nonminimal_bool)]

use crate::math::det;
use std::collections::{BTreeMap, BTreeSet};

use crate::error::{sweep::SweepFailure, Result, SolidError};
use crate::math::{Point2, Vec2, Vec3, EFF_ZERO_SQRT};
use crate::prism::profile::{casteljau, conic_segment, cross2, Seg2, H2};

pub(super) mod crossing;
mod ellipse;
mod folds;
pub mod handles;
pub mod open;
pub mod points;
pub mod runs;

/// The weight of the tangent terms against the distance between the points.
const TURN: f64 = 1.0;
/// What a lone vertex costs on top of its distance and tangents: less than any corner's
/// mismatch, so a sharp corner pairs with a sharp corner, but enough that two points which line
/// up pair rather than both splitting the other section.
const UNPAIRED: f64 = 0.1;
/// The most cells the grid of a pairing may have ((m + 1) by (n + 1): two sections of about 2000
/// segments each). Each start's search stores one byte a cell, and the search over every start
/// visits about log2(n) times the grid. Two sections with a larger grid are paired from one start
/// through a band of the grid ([`banded_walk`]), so no loft is refused for its size below the caller's
/// `max_segments` and [`LARGEST_BANDED`].
pub const MAX_CELLS: usize = 4_000_000;
/// The deepest the divide and conquer over the starts goes (log2 of the vertex count: about 22
/// for any loop within [`MAX_CELLS`]).
pub const MAX_DEPTH: usize = 64;
/// Shares of a gap closer than this are the same point: two lone vertices landing on each other
/// pair.
const SAME_SHARE: f64 = 1e-9;
/// The shortest edge a match makes where the sections have none (the kernel's zone tolerance,
/// `SM_ZONE_TOL_3D`): two lone vertices that would land closer than this to each other pair, and
/// cuts of one segment are kept at least this far apart and from its ends where it has room.
const MIN_EDGE: f64 = 1e-5;
/// How close a curved segment's parameter is found for a length along it, as a share of the
/// segment's length ([`param_at`]).
const LENGTH_TOL: f64 = 1e-12;
/// How many chords a curved segment's nearest point is found on.
const CHORDS: usize = 8;
/// The smallest arc a circle is split into (radians).
const MIN_SWEEP: f64 = 1e-9;
/// The least step between two cuts of one segment, and between a cut and the segment's ends,
/// when lone vertices land on the same point of it.
const CUT_GAP: f64 = 1e-9;
/// A first derivative is one across a joint where its two sides differ by no more than this
/// fraction of the longer one ([`runs`]). It is the measure the drop's knot-line rule
/// reads a surface as `C1` by ([`EFF_ZERO_SQRT`], the `JUMP` of
/// `intersect::surface_drop_lib::knot_lines`): below it a curve's trim turns no corner on the
/// line.
const ONE_DERIVATIVE: f64 = EFF_ZERO_SQRT;

/// How far a point of a section may move in space for its plane's axes being off (not quite
/// perpendicular or not quite of unit length): the kernel's zone tolerance, as [`MIN_EDGE`]. A
/// section is placed through its axes, so axes off by `skew` move its points by up to a small
/// multiple of `skew` times its extent ([`axes_fit`]).
const AXES_ZONE: f64 = MIN_EDGE;

const OP: &str = "sweep::loft_sections";

/// The eight-point Gauss-Legendre rule on `[-1, 1]` (the kernel's, which its skin ends share).
pub(crate) use crate::sweep::skin_ends::GAUSS_8;
/// The pieces a curved segment's length and area integrals are summed over.
const PIECES: usize = 16;

/// A closed loft section: its plane (origin and unit axes, the normal `x × y`) and its loop in
/// the plane's coordinates, end to end.
#[derive(Clone, Debug)]
pub struct LoftSection {
    /// The plane's origin.
    pub origin: Vec3,
    /// The plane's x axis.
    pub x: Vec3,
    /// The plane's y axis.
    pub y: Vec3,
    /// The loop, in the plane's coordinates.
    pub segs: Vec<Seg2>,
}

/// Where each row of a loft to a point lies along it (#15860): `rows` are the rows, each given
/// by points on it (its pieces' starts), and `apex` the point past the last. Each row is placed
/// at its centre (the mean of its points), and the rows and the apex are spaced by the straight
/// distances between those centres, divided by their sum: 0 at the first row, exactly 1 at the
/// apex. On a cone or pyramid through the apex, rows spaced by distance keep each skinned wall on
/// its straight generator, so sections on one cone loft into that cone, not a bulged wall.
/// `None` for no row, an empty row, or centres and apex not strictly apart in order (a zero or
/// non-finite length), also once divided by the sum: two lengths that differ only in their last
/// bits can round to one parameter (#34991 review).
#[must_use]
pub fn loft_row_params(rows: &[Vec<Vec3>], apex: Vec3) -> Option<Vec<f64>> {
    let mut stops = Vec::new();
    for row in rows {
        let n = row.len() as f64;
        // summed about the row's first point, not the origin: far from the origin a sum of world
        // coordinates rounds the centre off by far more than the rows' spacing (#34991 review)
        // (an empty row has no first point: `None`)
        let &base = row.first()?;
        let sum = row
            .iter()
            .fold(Vec3::new(0.0, 0.0, 0.0), |s, p| s + (*p - base));
        stops.push(base + sum * (1.0 / n));
    }
    if stops.is_empty() {
        return None;
    }
    stops.push(apex);
    let mut along = vec![0.0];
    let mut total = 0.0;
    for pair in stops.windows(2) {
        let &[a, b] = pair else { continue };
        total += (b - a).length();
        along.push(total);
    }
    if !(total.is_finite() && total > 0.0)
        || along.windows(2).any(|w| !matches!(w, [a, b] if a < b))
    {
        return None;
    }
    let mut params: Vec<f64> = along.iter().map(|d| d / total).collect();
    if let Some(last) = params.last_mut() {
        *last = 1.0;
    }
    if params.windows(2).any(|w| !matches!(w, [a, b] if a < b)) {
        return None;
    }
    Some(params)
}

/// Whether the last segment closes an already ordered chain at its first segment,
/// in sketch coordinates. This does not check the interior joins.
#[must_use]
pub fn section_ends_meet(first: &Seg2, last: &Seg2, tol: f64) -> bool {
    let gap = last.end() - first.start();
    det::hypot(gap.x, gap.y) <= tol
}

/// Whether an ordered chain spans a plane of its own: it has a segment that is not a line, or
/// lines that do not all lie on one line (to `1e-9` of its size). A loft's square end takes its
/// section's plane from the section itself, so a straight section has none to be square to.
#[must_use]
pub fn section_spans_plane(segs: &[Seg2]) -> bool {
    let mut points = Vec::new();
    for seg in segs {
        match seg {
            Seg2::Line { a, b } => points.extend([*a, *b]),
            _ => return true,
        }
    }
    let Some(&p) = points.first() else {
        return false;
    };
    let reach = |q: &Point2| det::hypot(q.x - p.x, q.y - p.y);
    let Some(q) = points
        .iter()
        .copied()
        .max_by(|u, v| reach(u).total_cmp(&reach(v)))
    else {
        return false;
    };
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let size = det::hypot(dx, dy);
    size > 0.0
        && points
            .iter()
            .any(|r| ((r.x - p.x) * dy - (r.y - p.y) * dx).abs() > 1e-9 * size * size)
}

/// A section as the walls are built through it: its segments, and for each the segments of the
/// section as given ([`LoftSection::segs`] indices) it runs over.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedSection {
    /// The segments, in the plane's coordinates.
    pub segs: Vec<Seg2>,
    /// For each segment, the given segments it runs over (increasing).
    pub from: Vec<Vec<usize>>,
    /// For each segment, whether it goes on the run of one curve of the segment before it
    /// ([`match_loft_section_runs`]): the same in every section, never at 0. All `false` from
    /// [`match_loft_sections`].
    pub joins: Vec<bool>,
}

fn invariant(reason: &'static str) -> SolidError {
    SolidError::PortInvariant {
        operation: OP,
        reason,
    }
}

fn unpaired() -> SolidError {
    invariant("loft sections could not be paired")
}

/// `i` round a loop of `n` (0 for an empty loop).
fn wrap(i: usize, n: usize) -> usize {
    i.checked_rem(n).unwrap_or(0)
}

/// `v` started at its element `k` (unchanged for `k` past its end).
fn rotated<T: Clone>(v: &[T], k: usize) -> Vec<T> {
    if k >= v.len() {
        return v.to_vec();
    }
    v.iter().skip(k).chain(v.iter().take(k)).cloned().collect()
}

// --- Plane vectors -------------------------------------------------------------------------

fn dot(a: Vec2, b: Vec2) -> f64 {
    a.x * b.x + a.y * b.y
}

fn len2(a: Vec2) -> f64 {
    dot(a, a)
}

fn len(a: Vec2) -> f64 {
    len2(a).sqrt()
}

fn dist(a: Vec2, b: Vec2) -> f64 {
    len(a - b)
}

fn finite(a: Vec2) -> bool {
    a.x.is_finite() && a.y.is_finite()
}

fn unit(a: Vec2) -> Option<Vec2> {
    let l = len(a);
    (l > 0.0 && l.is_finite()).then(|| a * (1.0 / l))
}

fn from_angle(t: f64) -> Vec2 {
    Vec2::new(det::cos(t), det::sin(t))
}

fn angle(a: Vec2) -> f64 {
    det::atan2(a.y, a.x)
}

fn perp(a: Vec2) -> Vec2 {
    Vec2::new(-a.y, a.x)
}

fn dot3(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn cross3(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

fn unit3(a: Vec3) -> Option<Vec3> {
    let l = dot3(a, a).sqrt();
    (l > 1e-300 && l.is_finite()).then(|| a * (1.0 / l))
}

/// A unit vector perpendicular to `n`.
fn any_perp(n: Vec3) -> Vec3 {
    let other = if n.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    unit3(cross3(n, other)).unwrap_or(Vec3::new(1.0, 0.0, 0.0))
}

/// `axis` (perpendicular to the unit normal `from`) carried onto the plane of the unit normal
/// `to` by the least rotation taking `from` onto `to`.
fn carried(axis: Vec3, from: Vec3, to: Vec3) -> Vec3 {
    let k = cross3(from, to);
    let (sin, cos) = (dot3(k, k).sqrt(), dot3(from, to));
    let turned = match unit3(k) {
        Some(k) if sin > 1e-12 => {
            axis * cos + cross3(k, axis) * sin + k * (dot3(k, axis) * (1.0 - cos))
        }
        _ => axis,
    };
    unit3(turned - to * dot3(to, turned)).unwrap_or_else(|| any_perp(to))
}

// --- Segments ------------------------------------------------------------------------------

/// The one homogeneous Bézier span of a curved segment.
fn span(s: &Seg2) -> Option<Vec<H2>> {
    let mut spans = s.spans()?;
    (spans.len() == 1).then(|| spans.pop()).flatten()
}

/// The derivative of a homogeneous Bézier span's point, as a plane vector.
fn span_derivative(sp: &[H2], t: f64) -> Vec2 {
    let d = sp.len().saturating_sub(1) as f64;
    let p = casteljau(sp, t);
    let diffs: Vec<H2> = sp
        .iter()
        .zip(sp.iter().skip(1))
        .map(|(a, b)| [(b[0] - a[0]) * d, (b[1] - a[1]) * d, (b[2] - a[2]) * d])
        .collect();
    let dp = casteljau(&diffs, t);
    let (x, y) = (p[0] / p[2], p[1] / p[2]);
    Vec2::new((dp[0] - x * dp[2]) / p[2], (dp[1] - y * dp[2]) / p[2])
}

/// The derivative of a segment at its parameter `t`.
fn derivative(s: &Seg2, t: f64) -> Vec2 {
    match *s {
        Seg2::Line { a, b } => b - a,
        Seg2::Arc {
            radius,
            start,
            sweep,
            ..
        } => perp(from_angle(start + sweep * t)) * (radius * sweep),
        Seg2::Cubic { p0, p1, p2, p3 } => {
            let d0 = (p1 - p0) * 3.0;
            let d1 = (p2 - p1) * 3.0;
            let d2 = (p3 - p2) * 3.0;
            let q0 = d0 + (d1 - d0) * t;
            let q1 = d1 + (d2 - d1) * t;
            q0 + (q1 - q0) * t
        }
        Seg2::Conic { a, apex, b, w } => {
            let [x0, y0, w0] = [a.x, a.y, 1.0];
            let [x1, y1, w1] = [apex.x * w, apex.y * w, w];
            let [x2, y2, w2] = [b.x, b.y, 1.0];
            let sp = [[x0, y0, w0], [x1, y1, w1], [x2, y2, w2]];
            let p = casteljau(&sp, t);
            let diffs = [
                [(x1 - x0) * 2.0, (y1 - y0) * 2.0, (w1 - w0) * 2.0],
                [(x2 - x1) * 2.0, (y2 - y1) * 2.0, (w2 - w1) * 2.0],
            ];
            let dp = casteljau(&diffs, t);
            let [px, py, pw] = p;
            let [dpx, dpy, dpw] = dp;
            let (x, y) = (px / pw, py / pw);
            Vec2::new((dpx - x * dpw) / pw, (dpy - y * dpw) / pw)
        }
        Seg2::Bezier { .. } => {
            span(s).map_or(Vec2::new(f64::NAN, f64::NAN), |sp| span_derivative(&sp, t))
        }
    }
}

/// A curve's control points in the plane (a line's ends; none for an arc).
fn controls(s: &Seg2) -> Vec<Point2> {
    match *s {
        Seg2::Line { a, b } => vec![a, b],
        Seg2::Arc { .. } => Vec::new(),
        Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
        Seg2::Conic { a, apex, b, .. } => vec![a, apex, b],
        Seg2::Bezier { n, p } => p.get(..=usize::from(n)).unwrap_or(p.as_slice()).to_vec(),
    }
}

/// The unit tangent at the parameter `t` (0 or 1). Where the derivative there is zero (control
/// points repeated at that end), the limit of the tangent: towards the first control point apart
/// from the start at 0, from the last apart from the end at 1 (the first derivative of the curve
/// that is not zero there points that way, for positive weights). Else along the chord, else +x.
fn tangent(s: &Seg2, t: f64) -> Vec2 {
    unit(derivative(s, t))
        .or_else(|| {
            let c = controls(s);
            if t <= 0.0 {
                let first = *c.first()?;
                c.iter().skip(1).find_map(|q| unit(*q - first))
            } else {
                let last = *c.last()?;
                c.iter().rev().skip(1).find_map(|q| unit(last - *q))
            }
        })
        .or_else(|| unit(s.end() - s.start()))
        .unwrap_or(Vec2::new(1.0, 0.0))
}

/// `f` summed over a segment's parameter range by Gauss-Legendre on [`PIECES`] pieces.
fn integrate(f: impl Fn(f64) -> f64) -> f64 {
    let mut sum = 0.0;
    for k in 0..PIECES {
        let (a, b) = (k as f64 / PIECES as f64, (k + 1) as f64 / PIECES as f64);
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        for (x, w) in GAUSS_8 {
            sum += w * half * f(mid + half * x);
        }
    }
    sum
}

/// A segment's length.
fn length(s: &Seg2) -> f64 {
    match *s {
        Seg2::Line { a, b } => dist(a, b),
        Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
        _ => integrate(|t| len(derivative(s, t))),
    }
}

/// The length of a segment from its start to its parameter `t` (in [0, 1]); at 1, [`length`].
fn length_to(s: &Seg2, t: f64) -> f64 {
    match *s {
        Seg2::Line { a, b } => dist(a, b) * t,
        Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs() * t,
        _ => integrate(|u| t * len(derivative(s, t * u))),
    }
}

/// The parameter of the point a length `d` along a segment of length `l` from its start: the
/// share for a line or an arc, and for a curve (whose length is not proportional to its
/// parameter) the root of [`length_to`] by Newton's method inside a bisection bracket, to
/// [`LENGTH_TOL`] of the length.
fn param_at(s: &Seg2, d: f64, l: f64) -> f64 {
    if !(l > 0.0) {
        return 0.5;
    }
    let share = d / l;
    if matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }) || !(share > 0.0 && share < 1.0) {
        return share;
    }
    let (mut lo, mut hi, mut t) = (0.0f64, 1.0f64, share);
    for _ in 0..100 {
        let f = length_to(s, t) - d;
        if !f.is_finite() {
            return share;
        }
        if f.abs() <= LENGTH_TOL * l {
            break;
        }
        if f > 0.0 {
            hi = t;
        } else {
            lo = t;
        }
        let next = t - f / len(derivative(s, t));
        t = if next > lo && next < hi {
            next
        } else {
            0.5 * (lo + hi)
        };
    }
    t
}

/// A homogeneous span split at `t` by de Casteljau: its left and right control points.
fn split_span(sp: &[H2], t: f64) -> (Vec<H2>, Vec<H2>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut q = sp.to_vec();
    while let (Some(&first), Some(&last)) = (q.first(), q.last()) {
        left.push(first);
        right.push(last);
        q = q
            .iter()
            .zip(q.iter().skip(1))
            .map(|(a, b)| {
                [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t,
                ]
            })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The plane point of a homogeneous point.
fn point_of(h: H2) -> Point2 {
    Vec2::new(h[0] / h[2], h[1] / h[2])
}

/// A conic's homogeneous control points as a segment (end weights scaled to one).
fn conic(h: &[H2]) -> Option<Seg2> {
    let (p0, p1, p2) = (*h.first()?, *h.get(1)?, *h.get(2)?);
    let w = p1[2] / (p0[2] * p2[2]).sqrt();
    w.is_finite().then(|| Seg2::Conic {
        a: point_of(p0),
        apex: point_of(p1),
        b: point_of(p2),
        w,
    })
}

/// A Bézier of weights one as a segment of `like`'s kind.
fn bezier(like: &Seg2, h: &[H2]) -> Option<Seg2> {
    let p: Vec<Point2> = h.iter().map(|q| point_of(*q)).collect();
    match *like {
        Seg2::Cubic { .. } => Some(Seg2::Cubic {
            p0: *p.first()?,
            p1: *p.get(1)?,
            p2: *p.get(2)?,
            p3: *p.get(3)?,
        }),
        Seg2::Bezier { n, p: old } => {
            let mut q = old;
            for (slot, x) in q.iter_mut().zip(&p) {
                *slot = *x;
            }
            Some(Seg2::Bezier { n, p: q })
        }
        _ => None,
    }
}

/// A segment split at its parameter `t`: the piece before and the piece after.
fn split_at(s: &Seg2, t: f64) -> Option<(Seg2, Seg2)> {
    match *s {
        Seg2::Line { a, b } => {
            let m = a + (b - a) * t;
            Some((Seg2::Line { a, b: m }, Seg2::Line { a: m, b }))
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let first = sweep * t;
            Some((
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: first,
                },
                Seg2::Arc {
                    center,
                    radius,
                    start: start + first,
                    sweep: sweep - first,
                },
            ))
        }
        Seg2::Conic { .. } => {
            let (l, r) = split_span(&span(s)?, t);
            Some((conic(&l)?, conic(&r)?))
        }
        Seg2::Cubic { .. } | Seg2::Bezier { .. } => {
            let (l, r) = split_span(&span(s)?, t);
            Some((bezier(s, &l)?, bezier(s, &r)?))
        }
    }
}

/// How many times its own length a loop must lie from the plane's origin before its area and
/// centre are summed about its first point rather than the origin.
const FAR_LOOP: f64 = 100.0;

/// A segment's length, or no less than it (a Bézier's control polygon).
fn reach(s: &Seg2) -> f64 {
    match *s {
        Seg2::Line { a, b } => dist(a, b),
        Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
        Seg2::Cubic { p0, p1, p2, p3 } => dist(p0, p1) + dist(p1, p2) + dist(p2, p3),
        Seg2::Conic { a, apex, b, .. } => dist(a, apex) + dist(apex, b),
        Seg2::Bezier { n, p } => p
            .windows(2)
            .take(usize::from(n))
            .map(|w| match *w {
                [a, b] => dist(a, b),
                _ => 0.0,
            })
            .sum(),
    }
}

/// The loop, and the point it was moved by so that sums about the origin keep their precision.
/// About the plane's origin, a loop far from it for its size has terms of the distance squared
/// (and cubed), whose rounding swamps its area and centre: that loop is moved so that its first
/// point is the origin. A nearer loop stays where it is, and the point is zero: its sums, and
/// the ties they decide between equally good pairings, are the ones saved designs were built by.
fn about_start(segs: &[Seg2]) -> (Vec<Seg2>, Vec2) {
    let mut moved = segs.to_vec();
    let Some(o) = segs.first().map(Seg2::start) else {
        return (moved, Vec2::ZERO);
    };
    let length: f64 = segs.iter().map(reach).sum();
    if dist(o, Vec2::ZERO) <= FAR_LOOP * length {
        return (moved, Vec2::ZERO);
    }
    for s in &mut moved {
        s.translate(o * -1.0);
    }
    (moved, o)
}

/// A loop's signed area (counter-clockwise positive).
pub(super) fn signed_area(segs: &[Seg2]) -> f64 {
    about_start(segs)
        .0
        .iter()
        .map(|s| s.area_term().map_or(f64::NAN, |(a, _)| a))
        .sum()
}

/// A conic's first moments in closed form (its chord's plus its region's), or `None` when the
/// segment is not a conic or its weight is out of range for the closed form (then the caller
/// integrates numerically; the area is undefined there too, so the centre is the vertex mean).
fn conic_moments(s: &Seg2, chord: &impl Fn(Point2, Point2) -> (f64, f64)) -> Option<(f64, f64)> {
    let Seg2::Conic { a, apex, b, w } = *s else {
        return None;
    };
    let (f, share) = conic_segment(w)?;
    let (x, y) = chord(a, b);
    let mid = (a + b) * 0.5;
    let c = mid + (apex - mid) * share;
    let region = cross2(apex - a, b - a) * 0.5 * f;
    Some((x + region * c.x, y + region * c.y))
}

/// A loop's centroid by area; with no area, the mean of its vertices.
pub(super) fn centroid(segs: &[Seg2]) -> Point2 {
    let (local, o) = about_start(segs);
    let area = signed_area(segs);
    let (mut sx, mut sy) = (0.0, 0.0);
    let chord = |a: Point2, b: Point2| {
        (
            (b.y - a.y) / 6.0 * (a.x * a.x + a.x * b.x + b.x * b.x),
            -(b.x - a.x) / 6.0 * (a.y * a.y + a.y * b.y + b.y * b.y),
        )
    };
    for s in &local {
        if let Seg2::Line { a, b } = *s {
            let (x, y) = chord(a, b);
            sx += x;
            sy += y;
        } else if let Some((x, y)) = conic_moments(s, &chord) {
            // Exact: a high weight crowds the arc into a sliver of its parameter range.
            sx += x;
            sy += y;
        } else {
            sx += integrate(|t| {
                let (p, d) = (s.point_at(t), derivative(s, t));
                0.5 * p.x * p.x * d.y
            });
            sy -= integrate(|t| {
                let (p, d) = (s.point_at(t), derivative(s, t));
                0.5 * p.y * p.y * d.x
            });
        }
    }
    let c = Vec2::new(sx * (1.0 / area), sy * (1.0 / area));
    if area.abs() > 0.0 && finite(c) {
        return o + c;
    }
    let n = local.len().max(1) as f64;
    let sum = local.iter().fold(Vec2::ZERO, |acc, s| acc + s.start());
    o + sum * (1.0 / n)
}

/// Whether the loop is one full circle: arcs of one centre and radius, each starting where the
/// one before ends, all turning the same way, and together once round. Arcs that turn back over
/// each other (a half circle and its reverse) are not a circle.
fn is_circle(segs: &[Seg2]) -> bool {
    use std::f64::consts::TAU;
    let arcs: Vec<(Vec2, f64, f64, f64)> = segs
        .iter()
        .filter_map(|s| match *s {
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => Some((center, radius, start, sweep)),
            _ => None,
        })
        .collect();
    let Some(&(c, r, _, w)) = arcs.first() else {
        return false;
    };
    let turned: f64 = arcs.iter().map(|a| a.3).sum();
    arcs.len() == segs.len()
        && arcs
            .iter()
            .all(|a| dist(a.0, c) < 1e-9 && (a.1 - r).abs() < 1e-9 && a.3 * w > 0.0)
        && (turned.abs() - TAU).abs() < 1e-9
        && arcs.iter().zip(arcs.iter().skip(1)).all(|(x, y)| {
            let gap = (y.2 - (x.2 + x.3)).rem_euclid(TAU);
            gap.min(TAU - gap) < 1e-9
        })
}

/// What a vertex of a loop is besides hard or soft: the connector pinned there (its place in
/// the list given), and whether it is one of the section's own vertices (given, a connector's
/// point or the start a smooth section is given) rather than where a vertex of another section
/// landed on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Mark {
    pin: Option<usize>,
    own: bool,
}

impl Mark {
    /// A vertex of the section's own, pinned to no connector.
    const OWN: Mark = Mark {
        pin: None,
        own: true,
    };
    /// Where a vertex of another section landed.
    const LANDED: Mark = Mark {
        pin: None,
        own: false,
    };

    /// One vertex standing for two (a segment of no length between them dropped): pinned
    /// where either is, its own where either is.
    fn merged(self, other: Mark) -> Mark {
        Mark {
            pin: self.pin.or(other.pin),
            own: self.own || other.own,
        }
    }
}

/// A loop as the matching carries it: its segments, the given segments each runs over,
/// whether the vertex each starts at is a feature the other sections' vertices pair with
/// (`hard`; see "Runs of one curve" in the module notes; a missing entry is hard), and what
/// else that vertex is (`marks`; a missing entry is [`Mark::OWN`]).
#[derive(Clone, Debug)]
struct Traced {
    segs: Vec<Seg2>,
    from: Vec<Vec<usize>>,
    hard: Vec<bool>,
    marks: Vec<Mark>,
}

impl Traced {
    /// Whether vertex `i` is hard (a missing entry is).
    fn is_hard(&self, i: usize) -> bool {
        self.hard.get(i).copied().unwrap_or(true)
    }

    /// What vertex `i` is (a missing entry is [`Mark::OWN`]).
    fn mark(&self, i: usize) -> Mark {
        self.marks.get(i).copied().unwrap_or(Mark::OWN)
    }

    /// The first vertex pinned to connector `c`.
    fn pinned(&self, c: usize) -> Option<usize> {
        (0..self.segs.len()).find(|&i| self.mark(i).pin == Some(c))
    }

    fn reversed(&self) -> Traced {
        let n = self.segs.len();
        Traced {
            segs: self.segs.iter().rev().map(Seg2::reversed).collect(),
            from: self.from.iter().rev().cloned().collect(),
            // Segment j of the reversed loop starts where segment n - 1 - j ended: at the start of
            // segment n - j.
            hard: (0..n).map(|j| self.is_hard(wrap(n - j, n))).collect(),
            marks: (0..n).map(|j| self.mark(wrap(n - j, n))).collect(),
        }
    }

    /// Counter-clockwise; clockwise when `back`.
    fn oriented(&self, back: bool) -> Traced {
        let ccw = if signed_area(&self.segs) >= 0.0 {
            self.clone()
        } else {
            self.reversed()
        };
        if back {
            ccw.reversed()
        } else {
            ccw
        }
    }

    fn rotate_left(&mut self, k: usize) {
        if k < self.segs.len() && self.from.len() == self.segs.len() {
            self.segs = rotated(&self.segs, k);
            self.from = rotated(&self.from, k);
            let hard: Vec<bool> = (0..self.segs.len()).map(|i| self.is_hard(i)).collect();
            self.hard = rotated(&hard, k);
            let marks: Vec<Mark> = (0..self.segs.len()).map(|i| self.mark(i)).collect();
            self.marks = rotated(&marks, k);
        }
    }

    /// Each segment `i` split at the parameters `cuts[i]` (increasing, inside (0, 1)), every
    /// piece over what its segment ran over; the vertex of cut `j` of segment `i` hard as
    /// `hard[i][j]` says (a missing entry is hard), and where another section's vertex landed.
    fn cut(&self, cuts: &[Vec<f64>], hard: &[Vec<bool>]) -> Option<Traced> {
        self.cut_marked(cuts, hard, &[])
    }

    /// [`Traced::cut`] with the vertex of cut `j` of segment `i` marked as `marks[i][j]` says (a
    /// missing entry is [`Mark::LANDED`]).
    fn cut_marked(
        &self,
        cuts: &[Vec<f64>],
        hard: &[Vec<bool>],
        marks: &[Vec<Mark>],
    ) -> Option<Traced> {
        let mut out = Traced {
            segs: Vec::new(),
            from: Vec::new(),
            hard: Vec::new(),
            marks: Vec::new(),
        };
        for (i, s) in self.segs.iter().enumerate() {
            let from = self.from.get(i)?;
            out.hard.push(self.is_hard(i));
            out.marks.push(self.mark(i));
            let (mut rest, mut done) = (*s, 0.0);
            // A conic's remaining piece as homogeneous control points: `conic` scales a piece's
            // end weights to one, which changes its parameter other than linearly, so the next
            // cut is taken from these, whose parameter is the segment's own, moved linearly.
            let mut rest_h = match s {
                Seg2::Conic { .. } => Some(span(s)?),
                _ => None,
            };
            for (j, &t) in cuts
                .get(i)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .enumerate()
            {
                if !(t > done && t < 1.0) {
                    return None;
                }
                // The remaining piece runs from `done` to 1 of the segment.
                let u = (t - done) / (1.0 - done);
                let (piece, after) = match rest_h.take() {
                    Some(h) => {
                        let (l, r) = split_span(&h, u);
                        let pieces = (conic(&l)?, conic(&r)?);
                        rest_h = Some(r);
                        pieces
                    }
                    None => split_at(&rest, u)?,
                };
                out.segs.push(piece);
                out.from.push(from.clone());
                out.hard
                    .push(hard.get(i).and_then(|h| h.get(j)).copied().unwrap_or(true));
                out.marks.push(
                    marks
                        .get(i)
                        .and_then(|m| m.get(j))
                        .copied()
                        .unwrap_or(Mark::LANDED),
                );
                rest = after;
                done = t;
            }
            out.segs.push(rest);
            out.from.push(from.clone());
        }
        Some(out)
    }

    /// The loop without its segments of no length: the piece before each runs over it too.
    /// `None` when the loop has no length.
    fn without_points(&self) -> Option<Traced> {
        let lengths: Vec<f64> = self.segs.iter().map(length).collect();
        if lengths.iter().any(|l| !l.is_finite())
            || self
                .segs
                .iter()
                .any(|s| !finite(s.start()) || !finite(s.end()))
        {
            return None;
        }
        let keep: Vec<bool> = lengths.iter().map(|l| *l > 0.0).collect();
        let first = keep.iter().position(|k| *k)?;
        let n = self.segs.len();
        let mut out = Traced {
            segs: Vec::new(),
            from: Vec::new(),
            hard: Vec::new(),
            marks: Vec::new(),
        };
        // A dropped segment's vertex is the next kept one's: hard where either is, and marked
        // as both.
        let mut pending = false;
        let mut pending_mark: Option<Mark> = None;
        for step in 0..n {
            let i = wrap(first + step, n);
            let from = self.from.get(i)?;
            if keep.get(i).copied().unwrap_or(false) {
                out.segs.push(*self.segs.get(i)?);
                out.from.push(from.clone());
                out.hard.push(self.is_hard(i) || pending);
                let own = self.mark(i);
                out.marks.push(pending_mark.map_or(own, |m| own.merged(m)));
                pending = false;
                pending_mark = None;
            } else {
                pending |= self.is_hard(i);
                let own = self.mark(i);
                pending_mark = Some(pending_mark.map_or(own, |m| m.merged(own)));
                if let Some(last) = out.from.last_mut() {
                    last.extend(from.iter().copied());
                    last.sort_unstable();
                    last.dedup();
                }
            }
        }
        if pending {
            if let Some(h) = out.hard.first_mut() {
                *h = true;
            }
        }
        if let (Some(m), Some(first)) = (pending_mark, out.marks.first_mut()) {
            *first = first.merged(m);
        }
        // The segments of no length before the first kept one came round last, onto the piece
        // before them; the loop still starts at the first kept segment from its start.
        Some(out)
    }
}

// --- Pairing -------------------------------------------------------------------------------

/// A section's plane coordinates in the frame the loft's sections share: the rotation (a
/// reflection where the section's plane faces back) from the plane's axes to the shared ones,
/// then the loop's centroid moved to the origin and its area scaled to one.
#[derive(Clone, Copy, Debug)]
struct Frame {
    u: Vec2,
    v: Vec2,
    centre: Vec2,
    scale: f64,
}

impl Frame {
    /// The frame of the loop `segs` whose shared axes are `u` and `v` (orthonormal, in plane
    /// coordinates).
    fn new(u: Vec2, v: Vec2, segs: &[Seg2]) -> Frame {
        let area = signed_area(segs).abs().sqrt();
        let perimeter: f64 = segs.iter().map(length).sum();
        // A loop with no area still gets a finite scale (its matching is then by position alone).
        let scale = if area.is_finite() && area > 0.0 {
            area
        } else if perimeter.is_finite() && perimeter > 0.0 {
            perimeter / 4.0
        } else {
            1.0
        };
        Frame {
            u,
            v,
            centre: centroid(segs),
            scale,
        }
    }

    fn point(&self, p: Vec2) -> Vec2 {
        self.dir(p - self.centre) * (1.0 / self.scale)
    }

    fn dir(&self, d: Vec2) -> Vec2 {
        Vec2::new(dot(self.u, d), dot(self.v, d))
    }

    /// The plane direction of the shared direction `q` ([`Frame::dir`] undone).
    fn undir(&self, q: Vec2) -> Vec2 {
        self.u * q.x + self.v * q.y
    }

    /// The plane point of the shared point `q`.
    fn plane_point(&self, q: Vec2) -> Vec2 {
        self.centre + (self.u * q.x + self.v * q.y) * self.scale
    }

    /// Whether the shared axes `(u, v)` are orthonormal to rounding, so line projections in the
    /// shared frame match projections in plane coordinates.
    fn is_orthonormal(&self) -> bool {
        (len2(self.u) - 1.0).abs() <= 1e-12
            && (len2(self.v) - 1.0).abs() <= 1e-12
            && dot(self.u, self.v).abs() <= 1e-12
    }

    /// Operator norm (largest singular value) of [`Frame::dir`]: bounds `|dir(d)| / |d|`.
    fn dir_norm(&self) -> f64 {
        let uu = len2(self.u);
        let vv = len2(self.v);
        let uv = dot(self.u, self.v);
        let half_sum = 0.5 * (uu + vv);
        let half_diff = 0.5 * (uu - vv);
        (half_sum + (half_diff * half_diff + uv * uv).sqrt()).sqrt()
    }
}

/// Where the cuts go that make two loops correspond: `a_cuts[i]` and `b_cuts[j]` are the
/// increasing parameters, inside (0, 1), at which segment `i` of the first and segment `j` of the
/// second split; cut, both have the same number of segments, and the second's segment `b_start`
/// joins the first's segment 0.
#[derive(Clone, Debug)]
struct Correspondence {
    a_cuts: Vec<Vec<f64>>,
    b_cuts: Vec<Vec<f64>>,
    /// Whether each cut's vertex is hard: as the vertex of the other loop that lands there.
    a_hard: Vec<Vec<bool>>,
    b_hard: Vec<Vec<bool>>,
    b_start: usize,
}

/// Precomputed segment geometry for fast shared-frame landing cost evaluation.
#[derive(Clone, Copy, Debug)]
enum SegCache {
    /// Line segment in shared-frame coordinates (when the frame is orthonormal): start `a`,
    /// vector `d = b - a`, `inv_len2 = 1 / |d|^2` (0 when degenerate), and unit tangent `tangent`.
    Line {
        a: Vec2,
        d: Vec2,
        inv_len2: f64,
        tangent: Vec2,
    },
    /// Curved segment or non-orthonormal frame: uses [`Side::land`].
    General,
}

/// One loop as the pairing sees it: its segments, and its vertices' places and tangents in the
/// shared frame.
struct Side<'a> {
    segs: &'a [Seg2],
    /// Whether each vertex is hard: only hard vertices pair.
    hard: &'a [bool],
    frame: Frame,
    at: Vec<Vec2>,
    /// The unit tangent arriving at each vertex, and leaving it.
    before: Vec<Vec2>,
    after: Vec<Vec2>,
    len: Vec<f64>,
    /// For each curved segment, its points at even parameters ([`nearest`]).
    chords: Vec<Vec<Vec2>>,
    /// Per-segment fast shared-frame projection data.
    cache: Vec<SegCache>,
}

impl<'a> Side<'a> {
    fn new(segs: &'a [Seg2], hard: &'a [bool], frame: Frame) -> Result<Side<'a>> {
        let n = segs.len();
        let at: Vec<Vec2> = segs.iter().map(|s| frame.point(s.start())).collect();
        let after: Vec<Vec2> = segs.iter().map(|s| frame.dir(tangent(s, 0.0))).collect();
        let before: Vec<Vec2> = (0..n)
            .filter_map(|i| segs.get(wrap(i + n - 1, n)))
            .map(|s| frame.dir(tangent(s, 1.0)))
            .collect();
        let len: Vec<f64> = segs.iter().map(length).collect();
        let all = |v: &[Vec2]| v.iter().all(|p| finite(*p));
        let total: f64 = len.iter().sum();
        if n == 0
            || before.len() != n
            || !all(&at)
            || !all(&before)
            || !all(&after)
            || !(total.is_finite() && total > 0.0)
        {
            return Err(SolidError::InvalidInput {
                operation: OP,
                reason: "a loft section has no length or a point that is not finite",
            });
        }
        let chords = segs
            .iter()
            .map(|s| match s {
                Seg2::Line { .. } | Seg2::Arc { .. } => Vec::new(),
                _ => (0..=CHORDS)
                    .map(|k| s.point_at(k as f64 / CHORDS as f64))
                    .collect(),
            })
            .collect();
        let orthonormal = frame.is_orthonormal();
        let cache = segs
            .iter()
            .enumerate()
            .map(|(i, s)| match *s {
                Seg2::Line { a, b } if orthonormal => {
                    let a_s = frame.point(a);
                    let b_s = frame.point(b);
                    let d = b_s - a_s;
                    let l2 = len2(d);
                    let inv_len2 = if l2 > 0.0 && l2.is_finite() {
                        1.0 / l2
                    } else {
                        0.0
                    };
                    let tan = after.get(i).copied().unwrap_or(Vec2::new(1.0, 0.0));
                    SegCache::Line {
                        a: a_s,
                        d,
                        inv_len2,
                        tangent: tan,
                    }
                }
                _ => SegCache::General,
            })
            .collect();
        Ok(Side {
            segs,
            hard,
            frame,
            at,
            before,
            after,
            len,
            chords,
            cache,
        })
    }

    fn count(&self) -> usize {
        self.segs.len()
    }

    #[inline]
    fn is_hard(&self, i: usize) -> bool {
        self.hard.get(i).copied().unwrap_or(true)
    }

    /// Nearest shared-frame point and unit tangent on segment `e` for shared point `q`.
    #[inline]
    fn land_point_tangent(&self, e: usize, q: Vec2) -> Option<(Vec2, Vec2)> {
        match self.cache.get(e).copied()? {
            SegCache::Line {
                a,
                d,
                inv_len2,
                tangent,
            } => {
                let t = if inv_len2 > 0.0 {
                    let u = dot(q - a, d) * inv_len2;
                    if u.is_finite() {
                        u.clamp(0.0, 1.0)
                    } else {
                        0.0
                    }
                } else {
                    0.0
                };
                Some((a + d * t, tangent))
            }
            SegCache::General => self.land(e, q).map(|(_, p, t)| (p, t)),
        }
    }

    /// Where the shared point `q` lands on segment `e`: the parameter of the segment's nearest
    /// point, that point and the unit tangent there (both in the shared frame).
    fn land(&self, e: usize, q: Vec2) -> Option<(f64, Vec2, Vec2)> {
        let s = self.segs.get(e)?;
        let chord = self.chords.get(e).map_or(&[][..], Vec::as_slice);
        let t = nearest(s, chord, self.frame.plane_point(q));
        let tangent = unit(derivative(s, t)).unwrap_or_else(|| {
            if t < 0.5 {
                tangent(s, 0.0)
            } else {
                tangent(s, 1.0)
            }
        });
        Some((t, self.frame.point(s.point_at(t)), self.frame.dir(tangent)))
    }

    /// The vertices from vertex `i` on round to vertex `k` (once round when they are the same),
    /// each with the length of the loop from `i` to it: `k` last, with the whole length.
    fn run(&self, i: usize, k: usize) -> Vec<(usize, f64)> {
        let n = self.count();
        let mut out = Vec::new();
        let (mut at, mut d) = (wrap(i, n), 0.0);
        for _ in 0..n {
            d += self.len.get(at).copied().unwrap_or(0.0);
            at = wrap(at + 1, n);
            out.push((at, d));
            if at == wrap(k, n) {
                break;
            }
        }
        out
    }
}

/// A point moving forward round a loop from one of its vertices: [`Cursor::to`] finds the
/// segment and parameter a growing distance on, without going past the vertex `end`.
struct Cursor<'s, 'a> {
    side: &'s Side<'a>,
    seg: usize,
    end: usize,
    before: f64,
}

impl Cursor<'_, '_> {
    fn to(&mut self, d: f64) -> Option<(usize, f64)> {
        let n = self.side.count();
        loop {
            let l = *self.side.len.get(self.seg)?;
            let next = wrap(self.seg + 1, n);
            if d < self.before + l || next == wrap(self.end, n) {
                let t = param_at(self.side.segs.get(self.seg)?, d - self.before, l);
                return Some((self.seg, t.clamp(1e-9, 1.0 - 1e-9)));
            }
            self.before += l;
            self.seg = next;
        }
    }
}

/// The parameter of the point of `s` nearest the plane point `p`; for a curve (neither a line nor
/// an arc), of the polyline through `chord`, its points at the parameters k / `CHORDS`.
fn nearest(s: &Seg2, chord: &[Vec2], p: Vec2) -> f64 {
    match *s {
        Seg2::Line { a, b } => {
            let d = b - a;
            let t = dot(p - a, d) / len2(d);
            if t.is_finite() {
                t.clamp(0.0, 1.0)
            } else {
                0.0
            }
        }
        Seg2::Arc {
            center,
            start,
            sweep,
            ..
        } => {
            use std::f64::consts::TAU;
            let w = sweep.abs();
            if !(w > 0.0) || dist(p, center) == 0.0 {
                return 0.5;
            }
            // How far round the arc, in its direction of travel, the point's direction lies.
            let along = (angle(p - center) - start) * sweep.signum();
            let u = along.rem_euclid(TAU);
            if u <= w {
                u / w
            } else if TAU - u < u - w {
                0.0
            } else {
                1.0
            }
        }
        // A curve: the nearest point of the polyline through its points at even parameters
        // (`CHORDS` pieces), as a cost needs it no closer and a search per grid cell is slow.
        _ => {
            let mut best = (f64::INFINITY, 0.0);
            for k in 0..CHORDS {
                let (t0, t1) = (k as f64 / CHORDS as f64, (k + 1) as f64 / CHORDS as f64);
                let (a, b) = (
                    chord.get(k).copied().unwrap_or_else(|| s.point_at(t0)),
                    chord.get(k + 1).copied().unwrap_or_else(|| s.point_at(t1)),
                );
                let d = b - a;
                let u = (dot(p - a, d) / len2(d)).clamp(0.0, 1.0);
                let u = if u.is_finite() { u } else { 0.0 };
                let gap = dist(p, a + d * u);
                if gap < best.0 {
                    best = (gap, t0 + (t1 - t0) * u);
                }
            }
            best.1
        }
    }
}

/// How much two unit tangents differ: 0 when they agree, 2 when they are opposite.
fn turn(a: Vec2, b: Vec2) -> f64 {
    1.0 - dot(a, b)
}

/// The two loops of a pairing: `a` along the grid's rows, `b` along its columns.
struct Grid<'a> {
    a: Side<'a>,
    b: Side<'a>,
    /// Guaranteed lower bound on any [`Grid::pair`] step cost (non-positive).
    pair_floor: f64,
    /// Guaranteed strict lower bound on any [`Grid::alone`] step cost.
    alone_floor: f64,
}

impl<'a> Grid<'a> {
    fn new(a: Side<'a>, b: Side<'a>) -> Grid<'a> {
        let max_norm = |v: &[Vec2]| v.iter().fold(0.0f64, |acc, p| acc.max(len(*p)));
        let norm_a = max_norm(&a.before)
            .max(max_norm(&a.after))
            .max(a.frame.dir_norm() * (1.0 + 1e-12));
        let norm_b = max_norm(&b.before)
            .max(max_norm(&b.after))
            .max(b.frame.dir_norm() * (1.0 + 1e-12));
        let turn_floor = (1.0 - norm_a * norm_b * (1.0 + 1e-12)).min(0.0) - 1e-12;
        let pair_floor = TURN * turn_floor;
        let alone_floor = UNPAIRED + TURN * turn_floor - 1e-9;
        Grid {
            a,
            b,
            pair_floor,
            alone_floor,
        }
    }

    #[inline]
    fn can_prune(&self) -> bool {
        self.alone_floor.is_finite()
            && self.pair_floor.is_finite()
            && self.alone_floor > 0.0
            && self.pair_floor <= 0.0
    }

    /// Admissible, consistent lower bound on the remaining cost from a cell with `rem_a` rows and
    /// `rem_b` columns left to the goal.
    #[inline]
    fn heuristic(&self, rem_a: usize, rem_b: usize) -> f64 {
        rem_a.abs_diff(rem_b) as f64 * self.alone_floor + rem_a.min(rem_b) as f64 * self.pair_floor
    }

    /// Vertex `i` of `a` paired with vertex `j` of `b`, assuming both vertices are hard.
    #[inline]
    fn pair_unchecked_hard(&self, i: usize, j: usize) -> f64 {
        let g = |v: &Vec<Vec2>, k: usize| v.get(k).copied().unwrap_or(Vec2::ZERO);
        let (a, b) = (&self.a, &self.b);
        dist(g(&a.at, i), g(&b.at, j))
            + TURN
                * 0.5
                * (turn(g(&a.before, i), g(&b.before, j)) + turn(g(&a.after, i), g(&b.after, j)))
    }

    /// Vertex `i` of `a` paired with vertex `j` of `b`.
    fn pair(&self, i: usize, j: usize) -> f64 {
        // A vertex inside a run of one curve is no feature: it pairs with nothing.
        if !(self.a.is_hard(i) && self.b.is_hard(j)) {
            return f64::INFINITY;
        }
        self.pair_unchecked_hard(i, j)
    }

    /// Vertex `i` of `x` alone, on segment `e` of `y`.
    #[inline]
    fn alone(x: &Side, i: usize, y: &Side, e: usize) -> f64 {
        let (Some(&q), Some(&before), Some(&after)) =
            (x.at.get(i), x.before.get(i), x.after.get(i))
        else {
            return f64::INFINITY;
        };
        match y.land_point_tangent(e, q) {
            Some((p, t)) => dist(q, p) + TURN * 0.5 * (turn(before, t) + turn(after, t)) + UNPAIRED,
            None => f64::INFINITY,
        }
    }

    #[inline]
    fn alone_a(&self, i: usize, e: usize) -> f64 {
        Grid::alone(&self.a, i, &self.b, e)
    }

    #[inline]
    fn alone_b(&self, j: usize, e: usize) -> f64 {
        Grid::alone(&self.b, j, &self.a, e)
    }
}

/// Reusable scratch buffers shared across [`walk_bounded`] calls to avoid per-row and per-start
/// heap allocations.
#[derive(Default)]
struct WalkWork {
    ranges: Vec<(usize, usize)>,
    offsets: Vec<usize>,
    back: Vec<u8>,
    prev: Vec<f64>,
    cur: Vec<f64>,
    row_how: Vec<u8>,
}

/// Result of a potentially upper-bound-pruned grid search ([`walk_bounded`]).
enum WalkOutcome {
    /// Exact least-cost walk within the given column bounds and cost limit.
    Found(Walk),
    /// Proven no walk within the given column bounds has cost `<= limit` (cells visited).
    Pruned(usize),
    /// Aborted because `cell_budget` was reached before proving a prune (cells visited).
    BudgetExceeded(usize),
    /// No finite walk exists within the given column bounds.
    None,
}

/// Upper bound used for admissible pruning: strictly above `best_cost + tol` so cost ties within
/// [`better`]'s rounding tolerance are never pruned.
fn prune_limit(best_cost: f64) -> f64 {
    let scale = best_cost.abs().max(1.0);
    best_cost + (1e-12 + 1e-9) * scale
}

/// Total cells in the corridor `[lo[i], hi[i]]` reachable from start `s`.
fn corridor_cells(m: usize, n: usize, s: usize, lo: &[usize], hi: &[usize]) -> usize {
    let end = s + n;
    let mut total = 0usize;
    for i in 0..=m {
        let l = lo.get(i).copied().unwrap_or(0).max(s);
        let h = hi.get(i).copied().unwrap_or(0).min(end);
        if h >= l {
            total = total.saturating_add(h - l + 1);
        }
    }
    total
}

/// Cost of the pure 1-to-1 diagonal walk from start `s` when `m == n` and all vertices are hard.
fn diagonal_cost(g: &Grid, s: usize) -> Option<f64> {
    let (m, n) = (g.a.count(), g.b.count());
    if m != n {
        return None;
    }
    let mut cost = 0.0;
    let mut j_mod = wrap(s, n);
    for i in 0..m {
        if !(g.a.is_hard(i) && g.b.is_hard(j_mod)) {
            return None;
        }
        cost += g.pair_unchecked_hard(i, j_mod);
        if !cost.is_finite() {
            return None;
        }
        j_mod += 1;
        if j_mod == n {
            j_mod = 0;
        }
    }
    Some(cost)
}

/// Cost of the pure diagonal walk from `s` when it lies wholly inside `[lo, hi]`.
fn diagonal_cost_in_band(g: &Grid, s: usize, lo: &[usize], hi: &[usize]) -> Option<f64> {
    let m = g.a.count();
    let fits = (0..=m).all(|i| {
        let col = s + i;
        lo.get(i).is_some_and(|&l| l <= col) && hi.get(i).is_some_and(|&h| col <= h)
    });
    if !fits {
        return None;
    }
    diagonal_cost(g, s)
}

/// Cheap valid upper bound from a narrow band (`h = 4`) around `centre`, clipped to `[lo, hi]`.
fn narrow_band_seed(
    g: &Grid,
    s: usize,
    centre: &[usize],
    lo: &[usize],
    hi: &[usize],
    work: &mut WalkWork,
) -> Option<f64> {
    const SEED_HALF_WIDTH: usize = 4;
    let (m, n) = (g.a.count(), g.b.count());
    let column = |i: usize, c: usize| centre.get(i).copied().unwrap_or(c);
    let seed_lo: Vec<usize> = (0..=m)
        .map(|i| {
            let c = column(i, s);
            let before = i.checked_sub(1).map_or(c, |b| column(b, c));
            c.min(before)
                .saturating_sub(SEED_HALF_WIDTH)
                .max(lo.get(i).copied().unwrap_or(s))
                .max(s)
        })
        .collect();
    let seed_hi: Vec<usize> = (0..=m)
        .map(|i| {
            let c = column(i, s);
            (c.max(column(i + 1, c)) + SEED_HALF_WIDTH)
                .min(hi.get(i).copied().unwrap_or(s + n))
                .min(s + n)
        })
        .collect();
    walk_with(g, s, &seed_lo, &seed_hi, work).map(|w| w.cost)
}

/// A step of a walk through the grid: from node (i, j) (the first i vertices of `a` and the
/// vertices of `b` from the start up to column j behind it), vertex i of `a` paired with vertex
/// j of `b`, or either alone, landing on the other loop's segment between the vertex behind and
/// the one ahead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Pair,
    A,
    B,
}

/// A walk from node (0, `start`) to (m, `start` + n): one correspondence round both loops, `b`
/// started at its vertex `start`.
#[derive(Clone, Debug)]
struct Walk {
    start: usize,
    cost: f64,
    steps: Vec<Step>,
}

impl Walk {
    /// For each row, the least and the greatest column the walk visits there.
    fn bounds(&self, m: usize) -> (Vec<usize>, Vec<usize>) {
        let (mut lo, mut hi) = (vec![usize::MAX; m + 1], vec![0usize; m + 1]);
        let (mut i, mut j) = (0usize, self.start);
        let mut visit = |i: usize, j: usize| {
            if let (Some(l), Some(h)) = (lo.get_mut(i), hi.get_mut(i)) {
                *l = (*l).min(j);
                *h = (*h).max(j);
            }
        };
        visit(i, j);
        for s in &self.steps {
            match s {
                Step::Pair => (i, j) = (i + 1, j + 1),
                Step::A => i += 1,
                Step::B => j += 1,
            }
            visit(i, j);
        }
        (lo, hi)
    }
}

/// The least-cost walk from (0, `s`) to (m, `s` + n) through the nodes of row i at columns
/// `lo[i]..=hi[i]`. Ties go to a pair, then to `a`'s vertex alone.
#[cfg(test)]
fn walk(g: &Grid, s: usize, lo: &[usize], hi: &[usize]) -> Option<Walk> {
    let mut work = WalkWork::default();
    walk_with(g, s, lo, hi, &mut work)
}

/// Unpruned [`walk`] reusing `work`.
fn walk_with(g: &Grid, s: usize, lo: &[usize], hi: &[usize], work: &mut WalkWork) -> Option<Walk> {
    match walk_bounded(g, s, lo, hi, f64::INFINITY, usize::MAX, work) {
        WalkOutcome::Found(w) => Some(w),
        _ => None,
    }
}

/// Exact least-cost walk within `[lo, hi]`, accelerating dense bands by first finding a valid
/// upper bound inside `[lo, hi]` and then running admissible A* pruning.
fn walk_in_band(
    g: &Grid,
    s: usize,
    lo: &[usize],
    hi: &[usize],
    work: &mut WalkWork,
) -> Option<Walk> {
    let (m, n) = (g.a.count(), g.b.count());
    if g.can_prune() && corridor_cells(m, n, s, lo, hi) > (m + n).saturating_mul(16) {
        let mut seed = diagonal_cost_in_band(g, s, lo, hi).unwrap_or(f64::INFINITY);
        if !(seed.is_finite() && seed <= 16.0 * g.alone_floor) {
            let mut centre = share_columns(g, (0, m), (s, s + n));
            centre.push(s + n);
            for (i, c) in centre.iter_mut().enumerate() {
                let l = lo.get(i).copied().unwrap_or(s).max(s);
                let h = hi.get(i).copied().unwrap_or(s + n).min(s + n);
                if l <= h {
                    *c = (*c).max(l).min(h);
                }
            }
            if let Some(c) = narrow_band_seed(g, s, &centre, lo, hi, work) {
                seed = seed.min(c);
            }
        }
        if seed.is_finite() {
            if let WalkOutcome::Found(w) =
                walk_bounded(g, s, lo, hi, prune_limit(seed), usize::MAX, work)
            {
                return Some(w);
            }
        }
    }
    walk_with(g, s, lo, hi, work)
}

/// The least-cost walk from `(0, s)` to `(m, s + n)` inside `lo[i]..=hi[i]`, pruning any cell
/// whose `cost + heuristic(i, j)` exceeds `limit` when `limit` is finite and `g.can_prune()`.
/// Stops early with [`WalkOutcome::BudgetExceeded`] if more than `cell_budget` cells are visited.
fn walk_bounded(
    g: &Grid,
    s: usize,
    lo: &[usize],
    hi: &[usize],
    limit: f64,
    cell_budget: usize,
    work: &mut WalkWork,
) -> WalkOutcome {
    let (m, n) = (g.a.count(), g.b.count());
    if m == 0 || n == 0 {
        return WalkOutcome::None;
    }
    let end = s + n;
    let pruning = limit.is_finite() && g.can_prune();
    let can_skip_alone = g.can_prune();
    let r_max = if pruning {
        let slack = limit - m.min(n) as f64 * g.pair_floor - m.abs_diff(n) as f64 * g.alone_floor;
        if slack < 0.0 {
            return WalkOutcome::Pruned(0);
        }
        (slack / (2.0 * g.alone_floor)).floor().min(n as f64) as usize + 1
    } else {
        n
    };
    work.ranges.clear();
    work.offsets.clear();
    work.back.clear();
    work.prev.clear();
    let mut prev_lo = 1usize;
    let mut prev_hi = 0usize;
    let mut visited = 0usize;
    for i in 0..=m {
        let mut l = lo.get(i).copied().unwrap_or(0).max(s);
        let mut h_col = hi.get(i).copied().unwrap_or(0).min(end);
        if pruning {
            let diag_lo = (s + i)
                .saturating_sub(m.saturating_sub(n))
                .saturating_sub(r_max)
                .max(s);
            let diag_hi = (s + i)
                .saturating_add(n.saturating_sub(m))
                .saturating_add(r_max)
                .min(end);
            l = l.max(diag_lo);
            h_col = h_col.min(diag_hi);
            if i > 0 {
                l = l.max(prev_lo);
            }
        }
        if l > h_col {
            return if pruning {
                WalkOutcome::Pruned(visited)
            } else {
                WalkOutcome::None
            };
        }
        work.cur.clear();
        work.row_how.clear();
        let mut live_lo: Option<usize> = None;
        let mut live_hi = 0usize;
        let mut left_cost = f64::INFINITY;
        let mut j_mod = wrap(l, n);
        let mut j_prev = if j_mod == 0 { n - 1 } else { j_mod - 1 };
        let e_a = if i == 0 { m - 1 } else { i - 1 };
        let a_idx = i.saturating_sub(1);
        let a_hard = i > 0 && g.a.is_hard(a_idx);
        let rem_a = m - i;
        for j in l..=h_col {
            visited += 1;
            if visited > cell_budget {
                return WalkOutcome::BudgetExceeded(visited);
            }
            let (mut best, mut how) = (if i == 0 && j == s { 0.0 } else { f64::INFINITY }, 3u8);
            if i > 0 {
                if j >= 1 && j > prev_lo && j - 1 <= prev_hi {
                    if let Some(&p) = work.prev.get(j - 1 - prev_lo) {
                        if p.is_finite() && a_hard && g.b.is_hard(j_prev) {
                            let c = p + g.pair_unchecked_hard(a_idx, j_prev);
                            if c < best {
                                (best, how) = (c, 0);
                            }
                        }
                    }
                }
                if j >= prev_lo && j <= prev_hi {
                    if let Some(&p) = work.prev.get(j - prev_lo) {
                        if p.is_finite() && (!can_skip_alone || p + g.alone_floor < best) {
                            let c = p + g.alone_a(a_idx, j_prev);
                            if c < best {
                                (best, how) = (c, 1);
                            }
                        }
                    }
                }
            }
            if j > l
                && left_cost.is_finite()
                && (!can_skip_alone || left_cost + g.alone_floor < best)
            {
                let c = left_cost + g.alone_b(j_prev, e_a);
                if c < best {
                    (best, how) = (c, 2);
                }
            }
            if pruning {
                let f = best + g.heuristic(rem_a, end - j);
                if f <= limit {
                    if live_lo.is_none() {
                        live_lo = Some(j);
                    }
                    live_hi = j;
                    left_cost = best;
                } else {
                    best = f64::INFINITY;
                    left_cost = f64::INFINITY;
                    // `cost + heuristic` is non-decreasing along horizontal `Step::B` transitions,
                    // so once past the last column reachable from row `i - 1`, no later column in
                    // this row can stay within `limit`.
                    if (i == 0 && j >= s) || (i > 0 && j > prev_hi) {
                        break;
                    }
                }
            } else {
                left_cost = best;
            }
            work.cur.push(best);
            work.row_how.push(how);
            j_prev = j_mod;
            j_mod += 1;
            if j_mod == n {
                j_mod = 0;
            }
        }
        if pruning {
            let Some(c_lo) = live_lo else {
                return WalkOutcome::Pruned(visited);
            };
            let start = c_lo - l;
            let end_idx = live_hi - l + 1;
            let (Some(cur_slice), Some(how_slice)) = (
                work.cur.get(start..end_idx),
                work.row_how.get(start..end_idx),
            ) else {
                return WalkOutcome::None;
            };
            work.offsets.push(work.back.len());
            work.ranges.push((c_lo, live_hi));
            work.back.extend_from_slice(how_slice);
            work.prev.clear();
            work.prev.extend_from_slice(cur_slice);
            prev_lo = c_lo;
            prev_hi = live_hi;
        } else {
            work.offsets.push(work.back.len());
            work.ranges.push((l, h_col));
            work.back.extend_from_slice(&work.row_how);
            std::mem::swap(&mut work.prev, &mut work.cur);
            prev_lo = l;
            prev_hi = h_col;
        }
    }
    if end < prev_lo || end > prev_hi {
        return if pruning {
            WalkOutcome::Pruned(visited)
        } else {
            WalkOutcome::None
        };
    }
    let Some(&cost) = work.prev.get(end - prev_lo) else {
        return WalkOutcome::None;
    };
    if !cost.is_finite() {
        return if pruning {
            WalkOutcome::Pruned(visited)
        } else {
            WalkOutcome::None
        };
    }
    if pruning && cost > limit {
        return WalkOutcome::Pruned(visited);
    }
    let mut steps = Vec::new();
    let (mut i, mut j) = (m, end);
    while (i, j) != (0, s) {
        let Some(&(l, _)) = work.ranges.get(i) else {
            return WalkOutcome::None;
        };
        let Some(&off) = work.offsets.get(i) else {
            return WalkOutcome::None;
        };
        let Some(col) = j.checked_sub(l) else {
            return WalkOutcome::None;
        };
        let Some(&how) = work.back.get(off + col) else {
            return WalkOutcome::None;
        };
        match how {
            0 => {
                steps.push(Step::Pair);
                let (Some(ni), Some(nj)) = (i.checked_sub(1), j.checked_sub(1)) else {
                    return WalkOutcome::None;
                };
                (i, j) = (ni, nj);
            }
            1 => {
                steps.push(Step::A);
                let Some(ni) = i.checked_sub(1) else {
                    return WalkOutcome::None;
                };
                i = ni;
            }
            2 => {
                steps.push(Step::B);
                let Some(nj) = j.checked_sub(1) else {
                    return WalkOutcome::None;
                };
                j = nj;
            }
            _ => return WalkOutcome::None,
        }
    }
    steps.reverse();
    WalkOutcome::Found(Walk {
        start: s,
        cost,
        steps,
    })
}

/// Whether `w` is better than `best`: cheaper beyond rounding, or as cheap from an earlier start.
fn better(w: &Walk, best: &Walk) -> bool {
    let tol = 1e-12 * best.cost.abs().max(1.0);
    w.cost < best.cost - tol || (w.cost <= best.cost + tol && w.start < best.start)
}

/// The least-cost walk over every start. The best walks from two starts can be chosen not to
/// cross (where they would, the cheaper of the two pieces between serves both), so a start's
/// walk is searched only between the walks of the starts either side of it, halving the range
/// of starts each time: at most m·n·log2(n) steps in the worst case, and near-linear when
/// admissible pruning from the anchor walk eliminates non-optimal starts early.
fn best_walk(g: &Grid) -> Result<Walk> {
    let (m, n) = (g.a.count(), g.b.count());
    let mut work = WalkWork::default();
    let full_lo = vec![0usize; m + 1];
    let full_hi = vec![n.saturating_mul(2); m + 1];
    let use_prune = g.can_prune() && m.saturating_mul(n) > 256;
    let s0 = if use_prune {
        (0..n)
            .map(|j| (j, g.pair(0, j)))
            .filter(|(_, c)| c.is_finite())
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(j, _)| j)
            .or_else(|| {
                let a0 = *g.a.at.first()?;
                (0..n).min_by(|&x, &y| {
                    let dx = g.b.at.get(x).map_or(f64::INFINITY, |p| dist(a0, *p));
                    let dy = g.b.at.get(y).map_or(f64::INFINITY, |p| dist(a0, *p));
                    dx.total_cmp(&dy)
                })
            })
            .unwrap_or(0)
    } else {
        0
    };
    let anchor = if use_prune {
        let mut seed = diagonal_cost(g, s0).unwrap_or(f64::INFINITY);
        if !(seed.is_finite() && seed <= 16.0 * g.alone_floor) {
            let mut centre = share_columns(g, (0, m), (s0, s0 + n));
            centre.push(s0 + n);
            if let Some(c) = narrow_band_seed(g, s0, &centre, &full_lo, &full_hi, &mut work) {
                seed = seed.min(c);
            }
        }
        if seed.is_finite() {
            match walk_bounded(
                g,
                s0,
                &full_lo,
                &full_hi,
                prune_limit(seed),
                usize::MAX,
                &mut work,
            ) {
                WalkOutcome::Found(w) => w,
                _ => walk_with(g, s0, &full_lo, &full_hi, &mut work).ok_or_else(unpaired)?,
            }
        } else {
            walk_with(g, s0, &full_lo, &full_hi, &mut work).ok_or_else(unpaired)?
        }
    } else {
        walk_with(g, s0, &full_lo, &full_hi, &mut work).ok_or_else(unpaired)?
    };
    let (lo, hi) = anchor.bounds(m);
    // The walk from start `s0 + n` is the anchor walk moved on by a turn.
    let hi_n: Vec<usize> = hi.iter().map(|c| c + n).collect();
    let mut best = anchor;
    let mut prune_budget = m.saturating_mul(n);
    between(
        g,
        (s0, &lo),
        (s0 + n, &hi_n),
        &mut best,
        0,
        &mut prune_budget,
        &mut work,
    )?;
    Ok(best)
}

/// Every start strictly between `low.0` and `high.0`: the walks searched to the right of the
/// columns `low.1` (the leftmost the walk from `low.0` visits on each row) and to the left of
/// `high.1` (the rightmost of the walk from `high.0`).
fn between(
    g: &Grid,
    low: (usize, &[usize]),
    high: (usize, &[usize]),
    best: &mut Walk,
    depth: usize,
    prune_budget: &mut usize,
    work: &mut WalkWork,
) -> Result<()> {
    if high.0 <= low.0 + 1 {
        return Ok(());
    }
    if depth > MAX_DEPTH {
        return Err(invariant("loft section pairing went too deep"));
    }
    let (m, n) = (g.a.count(), g.b.count());
    let mid = low.0 + (high.0 - low.0) / 2;
    let corridor = corridor_cells(m, n, mid, low.1, high.1);
    let found = if g.can_prune() && *prune_budget > 0 && corridor > (m + n).saturating_mul(2) {
        let step_budget = (*prune_budget).min(corridor / 4);
        match walk_bounded(
            g,
            mid,
            low.1,
            high.1,
            prune_limit(best.cost),
            step_budget,
            work,
        ) {
            WalkOutcome::Found(w) => Some(w),
            WalkOutcome::Pruned(used) => {
                *prune_budget = prune_budget.saturating_sub(used);
                None
            }
            WalkOutcome::BudgetExceeded(used) => {
                *prune_budget = prune_budget.saturating_sub(used);
                Some(walk_with(g, mid, low.1, high.1, work).ok_or_else(unpaired)?)
            }
            WalkOutcome::None => return Err(unpaired()),
        }
    } else {
        Some(walk_with(g, mid, low.1, high.1, work).ok_or_else(unpaired)?)
    };
    if let Some(mut w) = found {
        let (lo, hi) = w.bounds(m);
        w.start = wrap(w.start, n);
        if better(&w, best) {
            *best = w;
        }
        between(g, low, (mid, &hi), best, depth + 1, prune_budget, work)?;
        between(g, (mid, &lo), high, best, depth + 1, prune_budget, work)
    } else {
        // `mid` was proven strictly worse than `best`; keep the enclosing bounds for its halves.
        between(g, low, (mid, high.1), best, depth + 1, prune_budget, work)?;
        between(g, (mid, low.1), high, best, depth + 1, prune_budget, work)
    }
}

/// How many times [`banded_walk`] moves its band onto the walk it found; the last band's walk
/// is kept.
const BAND_PASSES: usize = 8;
/// The most segments two sections of equal counts may have for the band of [`banded_walk`] within
/// [`MAX_CELLS`] to be one column wide either side (`(MAX_CELLS - 3) / 5`).
pub const LARGEST_BANDED: usize = 799_999;

/// A vertex turns more than this (one less the cosine of the angle between the tangents arriving
/// and leaving, about 26°) to be a corner the band of [`banded_walk`] is anchored at.
const CORNER_TURN: f64 = 0.1;

/// The corners of a loop ([`CORNER_TURN`]).
fn corners(side: &Side) -> Vec<usize> {
    (0..side.count())
        .filter(|&i| match (side.before.get(i), side.after.get(i)) {
            (Some(b), Some(a)) => turn(*b, *a) > CORNER_TURN,
            _ => false,
        })
        .collect()
}

/// The corners of the two loops paired as the pairing pairs the polygons through them (each loop's
/// corners joined by straight lines, in its frame): `(i, j)` vertex numbers in order from the
/// first. Polygons whose grid is past [`MAX_CELLS`] are paired through a band of it
/// ([`banded_walk`], at their shares of their lengths: every vertex of theirs is a corner). Empty
/// when either loop has fewer than three corners, or the polygons cannot be paired (past
/// [`LARGEST_BANDED`] corners): the corner pairs only centre the band of [`banded_walk`], so
/// without them it is centred on the shares round the whole loops, and nothing is refused for it.
fn corner_pairs(g: &Grid) -> Vec<(usize, usize)> {
    let (ca, cb) = (corners(&g.a), corners(&g.b));
    if ca.len() < 3 || cb.len() < 3 {
        return Vec::new();
    }
    let chords = |side: &Side, c: &[usize]| -> Vec<Seg2> {
        (0..c.len())
            .filter_map(|k| {
                let a = side.segs.get(*c.get(k)?)?.start();
                let b = side.segs.get(*c.get(wrap(k + 1, c.len()))?)?.start();
                Some(Seg2::Line { a, b })
            })
            .collect()
    };
    let (pa, pb) = (chords(&g.a, &ca), chords(&g.b, &cb));
    // Corners turn sharply: none is inside a run of one curve.
    let (Ok(a), Ok(b)) = (
        Side::new(&pa, &[], g.a.frame),
        Side::new(&pb, &[], g.b.frame),
    ) else {
        return Vec::new();
    };
    let small = Grid::new(a, b);
    let walked = if (ca.len() + 1).saturating_mul(cb.len() + 1) > MAX_CELLS {
        banded_walk(&small, false, MAX_CELLS)
    } else {
        best_walk(&small)
    };
    let Ok(w) = walked else {
        return Vec::new();
    };
    let n = cb.len();
    let (mut i, mut j) = (0usize, w.start);
    let mut out = Vec::new();
    for st in &w.steps {
        match st {
            Step::Pair => {
                if let (Some(&x), Some(&y)) = (ca.get(i), cb.get(wrap(j, n))) {
                    out.push((x, y));
                }
                (i, j) = (i + 1, j + 1);
            }
            Step::A => i += 1,
            Step::B => j += 1,
        }
    }
    out
}

/// For the rows `i0..i1` of `a` (vertex numbers, counted on round the loop), the columns of `b`
/// (from `j0` to at most `j1`, counted on likewise) whose share of `b`'s length from `j0` to `j1`
/// is nearest the row vertex's share of `a`'s length from `i0` to `i1`.
fn share_columns(g: &Grid, (i0, i1): (usize, usize), (j0, j1): (usize, usize)) -> Vec<usize> {
    let (m, n) = (g.a.count(), g.b.count());
    let la: f64 = (i0..i1)
        .map(|i| g.a.len.get(wrap(i, m)).copied().unwrap_or(0.0))
        .sum();
    let lb: f64 = (j0..j1)
        .map(|j| g.b.len.get(wrap(j, n)).copied().unwrap_or(0.0))
        .sum();
    let share = |d: f64, l: f64| if l > 0.0 { d / l } else { 0.0 };
    let mut out = Vec::new();
    let (mut k, mut db, mut da) = (j0, 0.0f64, 0.0f64);
    for i in i0..i1 {
        let target = share(da, la);
        while k < j1 {
            let next = db + g.b.len.get(wrap(k, n)).copied().unwrap_or(0.0);
            if (share(next, lb) - target).abs() <= (share(db, lb) - target).abs() {
                (db, k) = (next, k + 1);
            } else {
                break;
            }
        }
        out.push(k);
        da += g.a.len.get(wrap(i, m)).copied().unwrap_or(0.0);
    }
    out
}

/// The column of every row (0 to m), from `s` for row 0 to `s + n` for row m: between two paired
/// corners ([`corner_pairs`]), each of `a`'s vertices at its share of the length between them;
/// with no paired corners, from `b`'s vertex that pairs most cheaply with `a`'s vertex 0, at its
/// share of the length round.
fn band_centres(g: &Grid, anchored: bool) -> Option<Vec<usize>> {
    let (m, n) = (g.a.count(), g.b.count());
    let anchors = if anchored {
        corner_pairs(g)
    } else {
        Vec::new()
    };
    let Some(&(i_first, _)) = anchors.first() else {
        let s = (0..n).min_by(|x, y| g.pair(0, *x).total_cmp(&g.pair(0, *y)))?;
        let mut c = share_columns(g, (0, m), (s, s + n));
        c.push(s + n);
        return Some(c);
    };
    // The paired corners' columns counted on round `b` so they increase, from n on.
    let mut on: Vec<(usize, usize)> = Vec::new();
    for &(i, j) in &anchors {
        let floor = on.last().map_or(n, |&(_, p)| p + 1);
        let mut c = j + n;
        while c < floor {
            c += n;
        }
        on.push((i, c));
    }
    let (&(i0, j0), last) = (on.first()?, on.len());
    // The columns of rows i_first to i_first + m - 1, piece by piece between paired corners.
    let mut cols: Vec<usize> = Vec::new();
    for k in 0..last {
        let &(ia, ja) = on.get(k)?;
        let (ib, jb) = on.get(k + 1).copied().unwrap_or((i0 + m, j0 + n));
        cols.extend(share_columns(g, (ia, ib), (ja, jb)));
    }
    // Row i < i_first comes round after the last corner: its column, one turn of `b` back.
    let mut centre: Vec<usize> = (0..m)
        .map(|i| {
            let r = wrap(i + m - i_first, m);
            let c = cols.get(r).copied().unwrap_or(j0);
            if i < i_first {
                c.saturating_sub(n)
            } else {
                c
            }
        })
        .collect();
    let s = *centre.first()?;
    centre.push(s + n);
    // Columns from below n, so the start is one of `b`'s vertex numbers.
    let shift = s.checked_div(n).unwrap_or(0).saturating_mul(n);
    Some(
        centre
            .into_iter()
            .map(|c| c.saturating_sub(shift))
            .collect(),
    )
}

/// The least-cost walk for two loops whose whole grid is past `cells` ([`MAX_CELLS`] for a
/// match): from one start, through a band of columns about where each of `a`'s vertices falls
/// ([`band_centres`]: when `anchored`, at its share of the length between the corners the
/// polygons through both loops' corners pair, otherwise of the length round), as wide as the
/// bound allows (its cells, at most (m + 1)(2h + 1) + 2n, stay within `cells`: h is about 400
/// vertices for two loops of 5000). A walk that runs along an edge of the band (not the grid's)
/// may have been held off a cheaper one outside it, so the band is moved to centre on the walk
/// and searched again, up to [`BAND_PASSES`] times (at most that many times `cells` cells); the
/// last band's walk is kept. So the walk is the least-cost one within its band, proven the least
/// over the whole grid only when it does not run along the band's edge.
///
/// # Errors
/// [`SweepFailure::LoftSectionsTooLarge`] when the band would be empty (h = 0: about 800 000
/// segments a section for [`MAX_CELLS`]).
fn banded_walk(g: &Grid, anchored: bool, cells: usize) -> Result<Walk> {
    let (m, n) = (g.a.count(), g.b.count());
    let h = cells
        .saturating_sub(n.saturating_mul(2))
        .checked_div(m + 1)
        .unwrap_or(0)
        .saturating_sub(1)
        .checked_div(2)
        .unwrap_or(0);
    if h == 0 {
        return Err(SolidError::sweep(
            OP,
            SweepFailure::LoftSectionsTooLarge {
                first: m,
                second: n,
                largest: LARGEST_BANDED,
            },
        ));
    }
    let mut centre = band_centres(g, anchored).ok_or_else(unpaired)?;
    let s = *centre.first().ok_or_else(unpaired)?;
    let mut work = WalkWork::default();
    let mut last: Option<(Walk, Vec<usize>, Vec<usize>)> = None;
    for _ in 0..BAND_PASSES {
        // Each row's band also spans the columns of the rows either side, so a walk can step
        // from any column of one row's band into the next row and run along it.
        let column = |i: usize, c: usize| centre.get(i).copied().unwrap_or(c);
        let lo: Vec<usize> = (0..=m)
            .map(|i| {
                let c = column(i, s);
                let before = i.checked_sub(1).map_or(c, |b| column(b, c));
                c.min(before).saturating_sub(h).max(s)
            })
            .collect();
        let hi: Vec<usize> = (0..=m)
            .map(|i| {
                let c = column(i, s);
                (c.max(column(i + 1, c)) + h).min(s + n)
            })
            .collect();
        let w = if h > 8 && g.can_prune() {
            let mut seed = f64::INFINITY;
            if let Some((prev_w, prev_lo, prev_hi)) = &last {
                let prev_fits = (0..=m).all(|i| {
                    prev_lo.get(i).zip(lo.get(i)).is_some_and(|(a, b)| a >= b)
                        && prev_hi.get(i).zip(hi.get(i)).is_some_and(|(a, b)| a <= b)
                });
                if prev_fits {
                    seed = seed.min(prev_w.cost);
                }
            }
            if let Some(c) = diagonal_cost_in_band(g, s, &lo, &hi) {
                seed = seed.min(c);
            }
            if !(seed.is_finite() && seed <= 16.0 * g.alone_floor) {
                if let Some(c) = narrow_band_seed(g, s, &centre, &lo, &hi, &mut work) {
                    seed = seed.min(c);
                }
            }
            if seed.is_finite() {
                match walk_bounded(g, s, &lo, &hi, prune_limit(seed), usize::MAX, &mut work) {
                    WalkOutcome::Found(w) => w,
                    _ => walk_with(g, s, &lo, &hi, &mut work).ok_or_else(unpaired)?,
                }
            } else {
                walk_with(g, s, &lo, &hi, &mut work).ok_or_else(unpaired)?
            }
        } else {
            walk_with(g, s, &lo, &hi, &mut work).ok_or_else(unpaired)?
        };
        let (vlo, vhi) = w.bounds(m);
        let held = (0..=m).any(|i| {
            let at = |v: &[usize], b: &[usize]| v.get(i).zip(b.get(i)).is_some_and(|(x, y)| x == y);
            (at(&vlo, &lo) && lo.get(i).is_some_and(|&b| b > s))
                || (at(&vhi, &hi) && hi.get(i).is_some_and(|&b| b < s + n))
        });
        if !held {
            return Ok(w);
        }
        centre = vlo
            .iter()
            .zip(&vhi)
            .map(|(&a, &b)| a + b.saturating_sub(a).checked_div(2).unwrap_or(0))
            .collect();
        last = Some((w, vlo, vhi));
    }
    last.map(|(w, _, _)| w).ok_or_else(unpaired)
}

/// What an event of the correspondence is on one of the loops: one of its vertices, or a point
/// inside one of its segments.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Vertex(usize),
    On(usize, f64),
}

/// The correspondence between loop `a` (in frame `fa`) and loop `b` (in frame `fb`, section
/// `section` of the loft): both wound counter-clockwise in the shared frame. Between two pairs,
/// the lone vertices of each loop land on the other at the same share of the length between the
/// pairs; with no pair at all, each lands on the nearest point of the segment its walk puts it
/// on. Vertices pinned to one connector on both loops pair: `a` is paired from its first pinned
/// vertex, and the cuts and the start are given back in `a`'s own numbering. With
/// `pair_starts` (`b` a smooth section started beside `a`'s vertex 0), the two vertices 0 pair.
fn correspond(
    a: &Traced,
    fa: Frame,
    b: &Traced,
    fb: Frame,
    section: usize,
    pair_starts: bool,
) -> Result<Correspondence> {
    let m = a.segs.len();
    let first_pin = (0..m).find(|&i| a.mark(i).pin.is_some());
    let Some(k) = first_pin.filter(|&k| k > 0 && !pair_starts) else {
        return pair_loops(a, fa, b, fb, section, pair_starts);
    };
    let mut turned = a.clone();
    turned.rotate_left(k);
    let c = pair_loops(&turned, fa, b, fb, section, false)?;
    // Segment i of the turned loop is segment i + k of `a`, and `a`'s vertex 0 is the turned
    // loop's vertex m - k: once cut, after every cut before it.
    let v = wrap(m - k, m);
    let at = v + c.a_cuts.iter().take(v).map(Vec::len).sum::<usize>();
    let count = c.b_cuts.iter().map(Vec::len).sum::<usize>() + b.segs.len();
    Ok(Correspondence {
        a_cuts: rotated(&c.a_cuts, v),
        b_cuts: c.b_cuts,
        a_hard: rotated(&c.a_hard, v),
        b_hard: c.b_hard,
        b_start: wrap(c.b_start + at, count),
    })
}

/// The columns of `b` the pinned vertices of `a` pair with, in order round `a` from its vertex
/// 0 (which is pinned, or with `pair_starts` paired with `b`'s vertex 0): `(row, column)`, each
/// column counted on round `b` from the first's so they increase within one turn.
fn pinned_pairs(
    a: &Traced,
    b: &Traced,
    section: usize,
    pair_starts: bool,
) -> Result<Vec<(usize, usize)>> {
    let n = b.segs.len();
    let mut out: Vec<(usize, usize)> = Vec::new();
    // A smooth section's start pairs with the vertex 0 it was started beside.
    if pair_starts {
        out.push((0, 0));
    }
    let mut last_pin: Option<usize> = None;
    for i in 0..a.segs.len() {
        let Some(c) = a.mark(i).pin else {
            continue;
        };
        let Some(j) = b.pinned(c) else {
            // (every connector is pinned on every section)
            return Err(unpaired());
        };
        let mut col = j;
        if let Some(&(_, prev)) = out.last() {
            // At most one turn on: the pins are within one turn of the first.
            if col <= prev {
                col += n * ((prev - col).checked_div(n).unwrap_or(0) + 1);
            }
        }
        if let (Some(&(_, first)), Some(p)) = (out.first(), last_pin) {
            if col >= first + n {
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftConnectorsCross {
                        first: p,
                        second: c,
                        section,
                    },
                ));
            }
        }
        out.push((i, col));
        last_pin = Some(c);
    }
    Ok(out)
}

/// The column bounds of every row (0 to m) that force a walk from (0, `pins[0].1`) through each
/// pinned pair `(i_p, c_p)` (rows and columns increasing, the first at row 0): a row reaches no
/// further than the column of the first pin at or after it (one turn on from the start past the
/// last), and starts no earlier than one past the column of the last pin before it. So row
/// `i_p` ends at `c_p` and row `i_p + 1` starts at `c_p + 1`, and only the pair step from
/// `(i_p, c_p)` joins them; `b`'s vertices between two pins land alone on `a`'s segments
/// between them, along any row of the strip, the pin's own row included.
fn pinned_bounds(m: usize, n: usize, pins: &[(usize, usize)]) -> (Vec<usize>, Vec<usize>) {
    let s = pins.first().map_or(0, |p| p.1);
    let (mut lo, mut hi) = (vec![s; m + 1], vec![s + n; m + 1]);
    for (r, (l, h)) in lo.iter_mut().zip(hi.iter_mut()).enumerate() {
        if let Some(&(_, c)) = pins.iter().rev().find(|p| p.0 < r) {
            *l = c + 1;
        }
        if let Some(&(_, c)) = pins.iter().find(|p| p.0 >= r) {
            *h = c;
        }
    }
    (lo, hi)
}

/// [`correspond`] for `a` started at its first pinned vertex, if it has any (or at the vertex 0
/// paired with `b`'s by `pair_starts`).
fn pair_loops(
    a: &Traced,
    fa: Frame,
    b: &Traced,
    fb: Frame,
    section: usize,
    pair_starts: bool,
) -> Result<Correspondence> {
    let (ha, hb): (Vec<bool>, Vec<bool>) = (
        (0..a.segs.len()).map(|i| a.is_hard(i)).collect(),
        (0..b.segs.len()).map(|i| b.is_hard(i)).collect(),
    );
    let g = Grid::new(Side::new(&a.segs, &ha, fa)?, Side::new(&b.segs, &hb, fb)?);
    let (m, n) = (g.a.count(), g.b.count());
    let pins = pinned_pairs(a, b, section, pair_starts)?;
    let cells = (m + 1).saturating_mul(n + 1);
    // Only connectors pin the walk of a grid past the whole-grid bound: a smooth section's start
    // pair alone is left to the band, which pairs such sections as before.
    let connected = pins.len() > usize::from(pair_starts);
    let pinned = if cells > MAX_CELLS && !connected {
        None
    } else {
        pins.first()
    };
    let w = if let Some(&(_, s)) = pinned {
        // Pinned pairs are a walk's fixed nodes: the whole grid is searched between them, from
        // the first, with no search over the starts.
        if cells > MAX_CELLS {
            return Err(SolidError::sweep(
                OP,
                SweepFailure::LoftConnectorsTooLarge {
                    first: m,
                    second: n,
                    most: MAX_CELLS,
                },
            ));
        }
        let (lo, hi) = pinned_bounds(m, n, &pins);
        let mut work = WalkWork::default();
        if let Some(w) = walk_in_band(&g, s, &lo, &hi, &mut work) {
            w
        } else {
            // A strip with a path always has one: named by its pins, never an invariant.
            let pin = |r: usize| a.mark(r).pin.unwrap_or(0);
            let first = pins.first().map_or(0, |p| pin(p.0));
            let second = pins.get(1).map_or(first, |p| pin(p.0));
            return Err(SolidError::sweep(
                OP,
                SweepFailure::LoftConnectorsCross {
                    first,
                    second,
                    section,
                },
            ));
        }
    } else if cells > MAX_CELLS {
        banded_walk(&g, true, MAX_CELLS)?
    } else {
        best_walk(&g)?
    };
    // The events round both loops, in order, from the one at `a`'s vertex 0.
    let mut events: Vec<(Place, Place)> = Vec::new();
    let (mut i, mut j) = (0usize, w.start);
    for s in &w.steps {
        match s {
            Step::Pair => {
                events.push((Place::Vertex(i), Place::Vertex(wrap(j, n))));
                (i, j) = (i + 1, j + 1);
            }
            Step::A => {
                let e = wrap(j + n - 1, n);
                let t =
                    g.b.land(e, *g.a.at.get(i).ok_or_else(unpaired)?)
                        .ok_or_else(unpaired)?
                        .0;
                events.push((Place::Vertex(i), Place::On(e, t)));
                i += 1;
            }
            Step::B => {
                let e = wrap(i + m - 1, m);
                let t =
                    g.a.land(e, *g.b.at.get(wrap(j, n)).ok_or_else(unpaired)?)
                        .ok_or_else(unpaired)?
                        .0;
                events.push((Place::On(e, t), Place::Vertex(wrap(j, n))));
                j += 1;
            }
        }
    }
    let first = events
        .iter()
        .position(|(p, _)| *p == Place::Vertex(0))
        .ok_or_else(unpaired)?;
    events = rotated(&events, first);
    let pairs: Vec<usize> = (0..events.len())
        .filter(|&k| matches!(events.get(k), Some((Place::Vertex(_), Place::Vertex(_)))))
        .collect();
    if pairs.is_empty() {
        keep_in_order(&mut events, &|_, _, ts| increasing(ts));
    } else {
        events = by_share(&g, &events, &pairs)?;
        let first = events
            .iter()
            .position(|(p, _)| *p == Place::Vertex(0))
            .ok_or_else(unpaired)?;
        events = rotated(&events, first);
        // Lone vertices that land on one point of a segment (both past its end, say), or nearer
        // each other or its ends than [`MIN_EDGE`], are moved apart along it, as little as keeps
        // them in order.
        keep_in_order(&mut events, &|side, e, ts| {
            let sd = if side == 0 { &g.a } else { &g.b };
            match (sd.segs.get(e), sd.len.get(e)) {
                (Some(s), Some(&l)) => spaced(s, l, ts),
                _ => spread(ts),
            }
        });
    }
    // Each cut with whether its vertex is hard: as the vertex that lands there.
    let mut a_marked: Vec<Vec<(f64, bool)>> = vec![Vec::new(); m];
    let mut b_marked: Vec<Vec<(f64, bool)>> = vec![Vec::new(); n];
    for (pa, pb) in &events {
        if let (Place::On(e, t), Place::Vertex(j)) = (*pa, *pb) {
            a_marked
                .get_mut(e)
                .ok_or_else(unpaired)?
                .push((t, hb.get(j).copied().unwrap_or(true)));
        }
        if let (Place::Vertex(i), Place::On(e, t)) = (*pa, *pb) {
            b_marked
                .get_mut(e)
                .ok_or_else(unpaired)?
                .push((t, ha.get(i).copied().unwrap_or(true)));
        }
    }
    let split = |marked: Vec<Vec<(f64, bool)>>| -> Result<CutsAndHard> {
        let mut cuts = Vec::new();
        let mut hard = Vec::new();
        for mut c in marked {
            c.sort_by(|x, y| x.0.total_cmp(&y.0));
            spread_soft(&mut c);
            let ts: Vec<f64> = c.iter().map(|x| x.0).collect();
            if !valid_cuts(&ts) {
                return Err(unpaired());
            }
            cuts.push(ts);
            hard.push(c.iter().map(|x| x.1).collect());
        }
        Ok((cuts, hard))
    };
    let (a_cuts, a_hard) = split(a_marked)?;
    let (b_cuts, b_hard) = split(b_marked)?;
    // Where the event at `a`'s vertex 0 is on `b`, once `b` is cut.
    let before = |e: usize| e + b_cuts.iter().take(e).map(Vec::len).sum::<usize>();
    let b_start = match events.first().map(|(_, pb)| *pb).ok_or_else(unpaired)? {
        Place::Vertex(k) => before(k),
        Place::On(e, t) => {
            before(e)
                + 1
                + b_cuts
                    .get(e)
                    .ok_or_else(unpaired)?
                    .iter()
                    .take_while(|&&c| c < t)
                    .count()
        }
    };
    Ok(Correspondence {
        a_cuts,
        b_cuts,
        a_hard,
        b_hard,
        b_start,
    })
}

/// The cuts of one segment (increasing, each with whether its vertex is hard) with each run of
/// soft ones moved to even parameters between the hard cuts (or the segment's ends) either side
/// of it, in their order. A soft vertex lands only to keep the loops' segments one for one: it
/// pairs with nothing and the run it is in is lofted as one curve, so where it cuts is free, and
/// evenly apart it makes no piece of next to no length (whose speed the run's join could not
/// read to rounding).
fn spread_soft(cuts: &mut [(f64, bool)]) {
    let mut i = 0;
    while i < cuts.len() {
        if cuts.get(i).is_none_or(|c| c.1) {
            i += 1;
            continue;
        }
        let j = i + cuts.iter().skip(i).take_while(|c| !c.1).count();
        let lo = i
            .checked_sub(1)
            .and_then(|k| cuts.get(k))
            .map_or(0.0, |c| c.0);
        let hi = cuts.get(j).map_or(1.0, |c| c.0);
        let k = (j - i) as f64;
        for (q, c) in cuts.iter_mut().take(j).skip(i).enumerate() {
            c.0 = lo + (hi - lo) * (q as f64 + 1.0) / (k + 1.0);
        }
        i = j;
    }
}

/// Each segment's cuts, and whether each cut's vertex is hard.
type CutsAndHard = (Vec<Vec<f64>>, Vec<Vec<bool>>);

/// Whether `ts` are strictly increasing, inside (0, 1).
fn valid_cuts(ts: &[f64]) -> bool {
    ts.iter().all(|t| *t > 0.0 && *t < 1.0) && ts.iter().zip(ts.iter().skip(1)).all(|(a, b)| b > a)
}

/// The events with every lone vertex moved, between each two consecutive pairs (`pairs`, the
/// indices of the paired events), to the point of the other loop at the same share of the length
/// between the pairs. Two lone vertices that land on each other become a pair. The events start
/// at the first pair.
fn by_share(g: &Grid, events: &[(Place, Place)], pairs: &[usize]) -> Result<Vec<(Place, Place)>> {
    let vertex = |p: Place| match p {
        Place::Vertex(k) => Some(k),
        Place::On(..) => None,
    };
    let mut out = Vec::new();
    for (q, &k0) in pairs.iter().enumerate() {
        let k1 = *pairs.get(wrap(q + 1, pairs.len())).ok_or_else(unpaired)?;
        let &(pa0, pb0) = events.get(k0).ok_or_else(unpaired)?;
        let &(pa1, pb1) = events.get(k1).ok_or_else(unpaired)?;
        let (i0, j0, i1, j1) = (
            vertex(pa0).ok_or_else(unpaired)?,
            vertex(pb0).ok_or_else(unpaired)?,
            vertex(pa1).ok_or_else(unpaired)?,
            vertex(pb1).ok_or_else(unpaired)?,
        );
        out.push((pa0, pb0));
        // The lone vertices between, each with its share of its own loop's length between.
        let shares = |run: Vec<(usize, f64)>| -> Option<(f64, Vec<(usize, f64)>)> {
            let total = run.last()?.1;
            let lone = run
                .iter()
                .take(run.len().saturating_sub(1))
                .map(|&(k, d)| (k, d / total))
                .collect();
            Some((total, lone))
        };
        let (la, lone_a) = shares(g.a.run(i0, i1)).ok_or_else(unpaired)?;
        let (lb, lone_b) = shares(g.b.run(j0, j1)).ok_or_else(unpaired)?;
        // Lone vertices that are all inside runs of one curve pair with nothing that shows: they
        // only keep the loops' segments one for one. Paired among themselves, each loop keeps as
        // many as the loop with more has, not both loops' together: cut by every section paired
        // before it, a section would otherwise gather every section's soft vertices (#25995).
        let soft = |side: &Side, run: &[(usize, f64)]| {
            run.iter()
                .all(|&(k, _)| !side.hard.get(k).copied().unwrap_or(true))
        };
        if !lone_a.is_empty() && !lone_b.is_empty() && soft(&g.a, &lone_a) && soft(&g.b, &lone_b) {
            let a: Vec<usize> = lone_a.iter().map(|&(k, _)| k).collect();
            let b: Vec<usize> = lone_b.iter().map(|&(k, _)| k).collect();
            out.extend(soft_paired(&a, &b, i0, j0).ok_or_else(unpaired)?);
            continue;
        }
        let mut on_a = Cursor {
            side: &g.a,
            seg: i0,
            end: i1,
            before: 0.0,
        };
        let mut on_b = Cursor {
            side: &g.b,
            seg: j0,
            end: j1,
            before: 0.0,
        };
        let (mut x, mut y) = (0usize, 0usize);
        // Each step places at least one lone vertex.
        let mut steps = 0usize;
        while x < lone_a.len() || y < lone_b.len() {
            steps += 1;
            if steps > lone_a.len() + lone_b.len() {
                return Err(unpaired());
            }
            let (ka, sa) = lone_a.get(x).copied().unwrap_or((0, f64::INFINITY));
            let (kb, sb) = lone_b.get(y).copied().unwrap_or((0, f64::INFINITY));
            // Not paired, they would leave an edge |sa - sb| times each loop's length between
            // the pairs long on both loops.
            if (sa - sb).abs() <= SAME_SHARE || (sa - sb).abs() * la.min(lb) < MIN_EDGE {
                out.push((Place::Vertex(ka), Place::Vertex(kb)));
                (x, y) = (x + 1, y + 1);
            } else if sa < sb {
                let (e, t) = on_b.to(sa * lb).ok_or_else(unpaired)?;
                out.push((Place::Vertex(ka), Place::On(e, t)));
                x += 1;
            } else {
                let (e, t) = on_a.to(sb * la).ok_or_else(unpaired)?;
                out.push((Place::On(e, t), Place::Vertex(kb)));
                y += 1;
            }
        }
    }
    Ok(out)
}

/// The soft lone vertices `a` and `b` of one strip between two pairs (`a` from after `a`'s vertex
/// `i0`, `b` from after `b`'s vertex `j0`, both in order) as events: each vertex of the loop with
/// fewer paired with one of the other's, spread evenly among them, and each vertex left lands on
/// the other loop's segment after the vertex it last paired with (the strip's first, `i0` or
/// `j0`, before any), the landings of one segment evenly apart. `None` only when a count
/// overflows.
fn soft_paired(a: &[usize], b: &[usize], i0: usize, j0: usize) -> Option<Vec<(Place, Place)>> {
    let a_long = a.len() >= b.len();
    let (long, short) = if a_long { (a, b) } else { (b, a) };
    // Short vertex y pairs with long vertex (y + 1)(l + 1) / (s + 1) - 1: increasing by at least
    // one from y to y + 1 (l >= s), from at least 0 to below l.
    let (l, sh) = (long.len(), short.len());
    let mut partner: Vec<usize> = Vec::new();
    for y in 1..=sh {
        partner.push(spread_partner(y, l, sh)?);
    }
    // Each long vertex with the short vertex it pairs with, if any.
    let mut slots: Vec<(usize, Option<usize>)> = Vec::new();
    let mut next = partner.iter().zip(short).peekable();
    for (x, &k) in long.iter().enumerate() {
        let with = next.next_if(|(&px, _)| px == x).map(|(_, &kb)| kb);
        slots.push((k, with));
    }
    let mut out = Vec::new();
    let mut seg = if a_long { j0 } else { i0 };
    let mut lone: Vec<usize> = Vec::new();
    let flush = |out: &mut Vec<(Place, Place)>, lone: &mut Vec<usize>, seg: usize| {
        let count = lone.len() as f64 + 1.0;
        for (r, k) in std::mem::take(lone).into_iter().enumerate() {
            let on = Place::On(seg, (r as f64 + 1.0) / count);
            out.push(if a_long {
                (Place::Vertex(k), on)
            } else {
                (on, Place::Vertex(k))
            });
        }
    };
    for (k, with) in slots {
        match with {
            Some(kb) => {
                flush(&mut out, &mut lone, seg);
                out.push(if a_long {
                    (Place::Vertex(k), Place::Vertex(kb))
                } else {
                    (Place::Vertex(kb), Place::Vertex(k))
                });
                seg = kb;
            }
            None => lone.push(k),
        }
    }
    flush(&mut out, &mut lone, seg);
    Some(out)
}

/// The long vertex short vertex `y` (counted from 1) pairs with, of `l` long and `s` short:
/// `y (l + 1) / (s + 1) - 1`, the product in 128 bits, so no count of a section overflows it on
/// any target. `None` only when `s` is 0 or `y` past it.
fn spread_partner(y: usize, l: usize, s: usize) -> Option<usize> {
    let wide = |v: usize| u128::try_from(v).ok();
    let x = wide(y)?
        .checked_mul(wide(l)?.checked_add(1)?)?
        .checked_div(wide(s)?.checked_add(1)?)?;
    usize::try_from(x).ok()?.checked_sub(1)
}

/// How [`keep_in_order`] places the landings on one segment: from the side (0 for `a`, 1 for `b`),
/// the segment and the landings' parameters in order.
type Adjust<'f> = dyn Fn(usize, usize, &[f64]) -> Vec<f64> + 'f;

/// The landings of the events kept in their order along each segment, as `adjust` places them:
/// two vertices can land on the same point. The events start at `a`'s vertex 0; along the
/// segment of `b` that point lies inside, the landings the events end with come first.
fn keep_in_order(events: &mut [(Place, Place)], adjust: &Adjust) {
    let count = events.len();
    let lead = events
        .iter()
        .take_while(|e| matches!(e.1, Place::On(..)))
        .count();
    for side in [0usize, 1] {
        let get = |e: &(Place, Place)| if side == 0 { e.0 } else { e.1 };
        let order: Vec<usize> = if side == 0 {
            (0..count).collect()
        } else {
            (lead..count).chain(0..lead).collect()
        };
        let mut runs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for k in order {
            if let Some(Place::On(s, _)) = events.get(k).map(get) {
                runs.entry(s).or_default().push(k);
            }
        }
        for (s, at) in runs {
            let ts: Vec<f64> = at
                .iter()
                .filter_map(|&k| match events.get(k).map(get) {
                    Some(Place::On(_, t)) => Some(t),
                    _ => None,
                })
                .collect();
            for (&k, t) in at.iter().zip(adjust(side, s, &ts)) {
                if let Some(e) = events.get_mut(k) {
                    let p = if side == 0 { &mut e.0 } else { &mut e.1 };
                    *p = Place::On(s, t);
                }
            }
        }
    }
}

/// `ts` made strictly increasing inside (0, 1), each moved as little as the order allows.
fn increasing(ts: &[f64]) -> Vec<f64> {
    let k = ts.len();
    let gap = (1e-3f64).min(0.5 / (k as f64 + 1.0));
    let mut out: Vec<f64> = Vec::new();
    for (q, &t) in ts.iter().enumerate() {
        let floor = out.last().map_or(gap, |p| p + gap);
        let ceil = 1.0 - gap * (k - q) as f64;
        out.push(t.max(floor).min(ceil));
    }
    for q in (0..k.saturating_sub(1)).rev() {
        let Some(&next) = out.get(q + 1) else {
            continue;
        };
        if let Some(x) = out.get_mut(q) {
            *x = x.min(next - gap);
        }
    }
    if valid_cuts(&out) {
        out
    } else {
        (1..=k).map(|q| q as f64 / (k as f64 + 1.0)).collect()
    }
}

/// `ts` (in order along a segment) unchanged when they are strictly increasing inside (0, 1);
/// otherwise each moved on to at least [`CUT_GAP`] past the one before, and back to at least
/// that before the one after (and the segment's end).
fn spread(ts: &[f64]) -> Vec<f64> {
    if valid_cuts(ts) {
        return ts.to_vec();
    }
    let mut out: Vec<f64> = Vec::new();
    for &t in ts {
        let floor = out.last().map_or(CUT_GAP, |p| p + CUT_GAP);
        out.push(t.max(floor));
    }
    let mut next = 1.0;
    for x in out.iter_mut().rev() {
        *x = x.min(next - CUT_GAP);
        next = *x;
    }
    out
}

/// `ts` (in order along the segment `s`, of length `l`) unchanged when they are strictly
/// increasing inside (0, 1) and at least [`MIN_EDGE`] apart along it and from its ends.
/// Otherwise moved apart along its length as little as keeps them in order: to [`MIN_EDGE`] when
/// the segment has room for that, else evenly ([`spread`] when its lengths are not finite).
fn spaced(s: &Seg2, l: f64, ts: &[f64]) -> Vec<f64> {
    let k = ts.len();
    let d: Vec<f64> = ts.iter().map(|&t| length_to(s, t)).collect();
    if !(l.is_finite() && d.iter().all(|x| x.is_finite())) {
        return spread(ts);
    }
    let mut apart = valid_cuts(ts);
    let mut prev = 0.0;
    for &x in &d {
        apart &= x - prev >= MIN_EDGE;
        prev = x;
    }
    if apart && l - prev >= MIN_EDGE {
        return ts.to_vec();
    }
    let placed: Vec<f64> = if l > MIN_EDGE * (k as f64 + 1.0) {
        let mut out: Vec<f64> = Vec::new();
        for &x in &d {
            let floor = out.last().map_or(MIN_EDGE, |p| p + MIN_EDGE);
            out.push(x.max(floor));
        }
        let mut next = l;
        for x in out.iter_mut().rev() {
            *x = x.min(next - MIN_EDGE);
            next = *x;
        }
        out
    } else {
        (1..=k).map(|q| l * q as f64 / (k as f64 + 1.0)).collect()
    };
    let out: Vec<f64> = placed.iter().map(|&x| param_at(s, x, l)).collect();
    if valid_cuts(&out) {
        out
    } else {
        spread(ts)
    }
}

// --- Circles -------------------------------------------------------------------------------

/// The angles, increasing within one turn, at which a circle breaks for the vertices of a loop
/// whose directions `along` do not go round once in order: from the first of them at the loop's
/// perimeter `fractions`, or evenly. Forcing the directions to increase wound the circle round
/// many times.
fn shares_turn(along: &[f64], fractions: &[f64]) -> Vec<f64> {
    use std::f64::consts::TAU;
    let n = along.len();
    let start = along
        .first()
        .copied()
        .filter(|a| a.is_finite())
        .unwrap_or(0.0);
    if usable_fractions(n, fractions) {
        fractions.iter().map(|f| start + TAU * f).collect()
    } else {
        (0..n)
            .map(|i| start + TAU * (i as f64 / n as f64))
            .collect()
    }
}

/// The angles at which a circle breaks for the vertices of a loop whose directions turn back,
/// taken from its convex hull: the hull's vertices at their directions, which go round in order
/// seen from any point inside, and each vertex in a pocket between two of them at its share of the
/// length between those two. `points` are the loop's vertices from its centroid, `along` their
/// directions measured in the loop's direction of travel, and `fractions` the shares of its
/// perimeter before them. `None` where that does not go round once in order (the centroid lies
/// outside the hull of the vertices, as curved pieces can put it).
///
/// The shares of the whole perimeter turn a comb's teeth away from the side they stand on, and
/// the walls pass through each other (#34009).
fn hull_turn(points: &[Vec2], along: &[f64], fractions: &[f64]) -> Option<Vec<f64>> {
    use std::f64::consts::TAU;
    let n = along.len();
    if points.len() != n || !usable_fractions(n, fractions) {
        return None;
    }
    let hull = on_hull(points)?;
    let turned: Vec<f64> = hull
        .iter()
        .map(|&i| along.get(i).copied())
        .collect::<Option<_>>()?;
    let turned = one_turn(&turned)?;
    let mut out = vec![0.0; n];
    for (k, (&i, &a)) in hull.iter().zip(&turned).enumerate() {
        let (j, b) = match (hull.get(k + 1), turned.get(k + 1)) {
            (Some(&j), Some(&b)) => (j, b),
            _ => (*hull.first()? + n, turned.first()? + TAU),
        };
        // The share before vertex `q`, counted on past the loop's start.
        let share = |q: usize| -> Option<f64> {
            let turns = if q >= n { 1.0 } else { 0.0 };
            Some(fractions.get(wrap(q, n))? + turns)
        };
        let (from, to) = (share(i)?, share(j)?);
        for q in i..j {
            let at = a + (b - a) * (share(q)? - from) / (to - from);
            // The vertices before the hull's first come round last, a turn on.
            *out.get_mut(wrap(q, n))? = if q >= n { at - TAU } else { at };
        }
    }
    let spread = out
        .iter()
        .zip(out.iter().skip(1))
        .all(|(a, b)| b - a > MIN_SWEEP);
    (spread && out.last()? - out.first()? < TAU - MIN_SWEEP).then_some(out)
}

/// One side of the convex hull of numbered points taken in `order` along an axis: only the
/// corners it turns left at, without the last, where the other side starts.
fn hull_side<'a>(order: impl Iterator<Item = &'a (usize, Vec2)>) -> Vec<(usize, Vec2)> {
    let mut side: Vec<(usize, Vec2)> = Vec::new();
    for &next in order {
        while let [.., (_, a), (_, b)] = side.as_slice() {
            if cross2(*b - *a, next.1 - *a) > 0.0 {
                break;
            }
            side.pop();
        }
        side.push(next);
    }
    side.pop();
    side
}

/// The numbers, increasing, of the vertices `points` of a simple loop that lie on their convex
/// hull, those along one of its edges (within [`MIN_EDGE`]) with it. `None` for vertices that span
/// no area.
fn on_hull(points: &[Vec2]) -> Option<Vec<usize>> {
    let mut order: Vec<(usize, Vec2)> = points.iter().copied().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    let mut corners = hull_side(order.iter());
    corners.extend(hull_side(order.iter().rev()));
    // A simple loop passes its hull's corners in order, so the vertices along the hull's edge
    // from one corner are those between it and the next.
    corners.sort_by_key(|(i, _)| *i);
    corners.dedup_by_key(|(i, _)| *i);
    if corners.len() < 3 {
        return None;
    }
    let n = points.len();
    let mut hull = Vec::new();
    for (k, &(i, a)) in corners.iter().enumerate() {
        let (j, b) = match corners.get(k + 1) {
            Some(&next) => next,
            None => corners.first().map(|&(j, b)| (j + n, b))?,
        };
        let edge = b - a;
        for q in i..j {
            let q = wrap(q, n);
            if q == i || cross2(edge, *points.get(q)? - a).abs() <= MIN_EDGE * len(edge) {
                hull.push(q);
            }
        }
    }
    hull.sort_unstable();
    Some(hull)
}

/// The break angles of a circle in its own plane, increasing, for the angles `run` along the
/// travel of the loop it follows, which goes `clockwise` in that plane.
fn circle_breaks(run: &[f64], clockwise: bool) -> Vec<f64> {
    if clockwise {
        run.iter().rev().map(|a| -a).collect()
    } else {
        run.to_vec()
    }
}

/// `along` unwrapped into one increasing turn (each step the shortest positive one), or `None`
/// when they do not go round once in order.
fn one_turn(along: &[f64]) -> Option<Vec<f64>> {
    let mut out: Vec<f64> = Vec::new();
    for &x in along {
        if !x.is_finite() {
            return None;
        }
        let next = match out.last() {
            Some(&prev) => {
                let step = (x - prev).rem_euclid(std::f64::consts::TAU);
                if step <= MIN_SWEEP {
                    return None;
                }
                prev + step
            }
            None => x,
        };
        out.push(next);
    }
    let (first, last) = (*out.first()?, *out.last()?);
    (last - first < std::f64::consts::TAU - MIN_SWEEP).then_some(out)
}

/// `fractions` are `n` finite, strictly increasing shares of a turn from 0, all under one.
fn usable_fractions(n: usize, fractions: &[f64]) -> bool {
    fractions.len() == n
        && fractions.first().is_some_and(|f| f.abs() < MIN_SWEEP)
        && fractions
            .iter()
            .zip(fractions.iter().skip(1))
            .all(|(a, b)| b - a > MIN_SWEEP)
        && fractions
            .last()
            .is_some_and(|f| f.is_finite() && *f < 1.0 - MIN_SWEEP)
}

/// Which arcs of `originals` (arcs of one circle) each arc of `pieces` (arcs of the same
/// circle) runs over: a circle re-split at other angles comes from every original arc it
/// overlaps.
fn arc_overlaps(pieces: &[Seg2], originals: &[Seg2]) -> Vec<Vec<usize>> {
    use std::f64::consts::TAU;
    // An arc as its counter-clockwise start angle and (positive) sweep.
    let span = |s: &Seg2| match *s {
        Seg2::Arc { start, sweep, .. } => Some(if sweep < 0.0 {
            (start + sweep, -sweep)
        } else {
            (start, sweep)
        }),
        _ => None,
    };
    let eps = 1e-9;
    pieces
        .iter()
        .map(|p| {
            let Some((p0, pw)) = span(p) else {
                return Vec::new();
            };
            (0..originals.len())
                .filter(|&j| {
                    originals.get(j).and_then(span).is_some_and(|(o0, ow)| {
                        // The original's start, seen from the piece's start going round.
                        let d = (o0 - p0).rem_euclid(TAU);
                        d < pw - eps || d + ow > TAU + eps || ow >= TAU - eps
                    })
                })
                .collect()
        })
        .collect()
}

/// The full circle `l` re-split into arcs at the angles `run` (increasing within one turn, along the
/// travel of the loop it follows, which goes `clockwise` in this circle's plane); the arcs run
/// counter-clockwise, and each piece runs over every given segment the arcs of `l` it overlaps ran
/// over.
fn circle_resampled(l: &Traced, run: &[f64], clockwise: bool) -> Option<Traced> {
    if !is_circle(&l.segs) || run.is_empty() {
        return None;
    }
    let Some(Seg2::Arc { center, radius, .. }) = l.segs.first().copied() else {
        return None;
    };
    let a = circle_breaks(run, clockwise);
    let segs: Vec<Seg2> = (0..a.len())
        .filter_map(|i| {
            let s = *a.get(i)?;
            let e = if i + 1 < a.len() {
                *a.get(i + 1)?
            } else {
                a.first()? + std::f64::consts::TAU
            };
            Some(Seg2::Arc {
                center,
                radius,
                start: s,
                sweep: e - s,
            })
        })
        .collect();
    let from = arc_overlaps(&segs, &l.segs)
        .into_iter()
        .map(|js| {
            js.iter()
                .filter_map(|j| l.from.get(*j))
                .flatten()
                .copied()
                .collect::<BTreeSet<usize>>()
                .into_iter()
                .collect()
        })
        .collect();
    Some(Traced {
        segs,
        from,
        hard: Vec::new(),
        marks: Vec::new(),
    })
}

// --- Matching ------------------------------------------------------------------------------

/// A section wound for the matching: its plane's axes, its loop, whether its plane faces back
/// from the one before, and its frame for the pairing.
struct Wound {
    x: Vec3,
    y: Vec3,
    l: Traced,
    back: bool,
    frame: Frame,
}

fn to_world(origin: Vec3, x: Vec3, y: Vec3, p: Point2) -> Vec3 {
    origin + x * p.x + y * p.y
}

/// `cuts` (parameters of the segments `from`) carried to the segments `to` that run beside them
/// (the same number, cut alike so far): each cut at the same share of its segment's length.
/// Between a line or an arc and a line or an arc the parameter is that share, kept as it is.
fn carried_cuts(cuts: &[Vec<f64>], from: &[Seg2], to: &[Seg2]) -> Vec<Vec<f64>> {
    let plain = |s: &Seg2| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. });
    cuts.iter()
        .enumerate()
        .map(|(i, ts)| match (from.get(i), to.get(i)) {
            (Some(f), Some(g)) if !(plain(f) && plain(g)) => {
                let (lf, lg) = (length(f), length(g));
                ts.iter()
                    .map(|&t| {
                        let share = if lf > 0.0 { length_to(f, t) / lf } else { t };
                        param_at(g, share * lg, lg)
                    })
                    .collect()
            }
            _ => ts.clone(),
        })
        .collect()
}

/// Whether `e` is one of [`match_loft_sections`]'s size refusals
/// ([`SweepFailure::LoftMatchTooLarge`], [`SweepFailure::LoftSectionsTooLarge`]): the sections are
/// valid but their match is past the caller's bound or the pairing's.
#[must_use]
pub fn too_large(e: &SolidError) -> bool {
    e.failure().is_some_and(|f| {
        matches!(
            f.reason,
            crate::error::Reason::Sweep(
                SweepFailure::LoftMatchTooLarge { .. } | SweepFailure::LoftSectionsTooLarge { .. }
            )
        )
    })
}

/// How far a section's plane axes are from a frame of perpendicular unit vectors: the largest of
/// the cosine between them (for unit axes) and how far each length is from one.
fn axes_skew(x: Vec3, y: Vec3) -> f64 {
    let (lx, ly) = (dot3(x, x).sqrt(), dot3(y, y).sqrt());
    (dot3(x, y).abs())
        .max((lx - 1.0).abs())
        .max((ly - 1.0).abs())
}

/// The farthest a section's curve reaches from its plane's origin, in the plane's coordinates
/// (bounded through its control points, an arc's centre and radius). Axes off by a skew ε (in
/// either length, in their cosine, or in all three at once) move a point at `p` from where a
/// frame of perpendicular unit axes puts it by at most about 1.5·ε·`|p|` to first order (the
/// stretch of the axes' Gram matrix, I plus an error of norm at most 3ε): the bound below is
/// ε·`|p|`, so a point can move up to 1.5 times the zone tolerance before the axes are refused.
fn extent(segs: &[Seg2]) -> f64 {
    // The larger, or NaN when either is: a point that is not finite has no extent.
    let most = |m: f64, e: f64| {
        if m.is_nan() || e.is_nan() {
            f64::NAN
        } else {
            m.max(e)
        }
    };
    segs.iter()
        .map(|s| match *s {
            Seg2::Arc { center, radius, .. } => len(center) + radius.abs(),
            _ => controls(s).iter().map(|q| len(*q)).fold(0.0, most),
        })
        .fold(0.0, most)
}

/// A section's plane axes are a frame its points can be placed through: finite, of skew
/// ([`axes_skew`]) under one (not parallel, neither of no length), and moving no point of the
/// section by more than [`AXES_ZONE`] (skew times [`extent`]). A large section needs axes closer
/// to a frame than a small one does.
fn axes_fit(s: &LoftSection) -> bool {
    let skew = axes_skew(s.x, s.y);
    skew < 1.0 && skew * extent(&s.segs) <= AXES_ZONE
}

/// The loft's closed sections, given in loft order, matched as its walls are built through them:
/// each wound the way the one before it is, cut to the vertices it shares with the others, and
/// started at the segment that joins the first segment of the section before it (see the module
/// notes). A section that would get more than `max_segments` segments is refused.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a section with no segments, no length or a point that is not
/// finite, plane axes that move its points by more than the zone tolerance ([`axes_fit`]), or a
/// circle whose centre, radius or angles are not finite or whose radius is not positive;
/// [`SolidError::Failed`] with [`SweepFailure::LoftMatchTooLarge`] for a match past
/// `max_segments`, or with [`SweepFailure::LoftSectionsTooLarge`] for two sections past
/// [`LARGEST_BANDED`] segments (the size refusals: [`too_large`] tells them apart, and a caller
/// can build such sections another way); [`SolidError::PortInvariant`] when the pairing breaks
/// down.
pub fn match_loft_sections(
    sections: &[LoftSection],
    max_segments: usize,
) -> Result<Vec<MatchedSection>> {
    match_loft_section_runs(sections, &[], &[], &[], max_segments).map(|m| m.sections)
}

/// A point of a loft section as given: the piece (a [`LoftSection::segs`] index) and the
/// fraction of that piece's own parameter, in [0, 1] (0 its start, 1 its end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionPoint {
    /// The piece, a [`LoftSection::segs`] index.
    pub piece: usize,
    /// The fraction of the piece's own parameter.
    pub fraction: f64,
}

/// A connector of the matched sections ([`match_loft_section_runs`]): one of those given, or a
/// column of vertices the match found by itself (a hard vertex of its own on at least one
/// section that is not a full circle, or every vertex with circles only).
#[derive(Clone, Debug, PartialEq)]
pub struct ShownConnector {
    /// The connector given (its place in the list), `None` for one the match found.
    pub connector: Option<usize>,
    /// The vertex of every matched section it runs through: the start of segment `vertex`.
    pub vertex: usize,
    /// Its point on each section as given, in loft order.
    pub points: Vec<SectionPoint>,
}

/// The sections as [`match_loft_section_runs`] matches them, and the connectors it shows.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftMatch {
    /// The matched sections, in loft order.
    pub sections: Vec<MatchedSection>,
    /// The connectors, in the order of their vertices.
    pub shown: Vec<ShownConnector>,
}

/// A connector's or a rail's points, as the order checks name them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Label {
    Connector(usize),
    Rail(usize),
}

/// The refusal of two points of `section` that come round in another order than round the
/// first section.
fn crossing(a: Label, b: Label, section: usize) -> SolidError {
    let failure = match (a, b) {
        (Label::Connector(first), Label::Connector(second)) => SweepFailure::LoftConnectorsCross {
            first,
            second,
            section,
        },
        (Label::Connector(connector), Label::Rail(rail))
        | (Label::Rail(rail), Label::Connector(connector)) => {
            SweepFailure::LoftConnectorCrossesRail {
                connector,
                rail,
                section,
            }
        }
        (Label::Rail(first), Label::Rail(second)) => SweepFailure::LoftRailsCross {
            first,
            second,
            section,
        },
    };
    SolidError::sweep(OP, failure)
}

/// The refusal of two points that meet on `section` and not on the section they are paired
/// with: two connectors coincide; a connector and a rail cross.
fn meeting(a: Label, b: Label, section: usize) -> SolidError {
    match (a, b) {
        (Label::Connector(x), Label::Connector(y)) => SolidError::sweep(
            OP,
            SweepFailure::LoftConnectorsCoincide {
                first: x.min(y),
                second: x.max(y),
                section,
            },
        ),
        _ => crossing(a, b, section),
    }
}

/// Where the point `p` of section `s` lies along the section's loop as the match winds it
/// (`back`: [`Traced::oriented`]), from its start, and the loop's length.
fn wound_position(s: &LoftSection, p: &SectionPoint, back: bool) -> Option<(f64, f64)> {
    let lengths: Vec<f64> = s.segs.iter().map(length).collect();
    let total: f64 = lengths.iter().sum();
    let seg = s.segs.get(p.piece)?;
    let along = lengths.iter().take(p.piece).sum::<f64>() + length_to(seg, p.fraction);
    // As `oriented` turns the loop: round when clockwise, and again when facing back.
    let reversed = !(signed_area(&s.segs) >= 0.0) != back;
    let at = if reversed { total - along } else { along };
    (total.is_finite() && total > 0.0 && at.is_finite()).then(|| (at.rem_euclid(total), total))
}

/// The connectors' and rails' points checked against each other: every point on its section,
/// no two connectors meeting on one section and not on all, and every three points round every
/// section in the order they come round the first. For each connector, the earlier connector it
/// is (meeting it on every section), if any.
fn checked_points(
    sections: &[LoftSection],
    backs: &[bool],
    connectors: &[Vec<SectionPoint>],
    guides: &[Vec<SectionPoint>],
) -> Result<Vec<Option<usize>>> {
    let count = sections.len();
    let mut labels: Vec<Label> = Vec::new();
    let mut places: Vec<Vec<(f64, f64)>> = Vec::new();
    let lists = connectors
        .iter()
        .enumerate()
        .map(|(c, p)| (Label::Connector(c), p))
        .chain(guides.iter().enumerate().map(|(r, p)| (Label::Rail(r), p)));
    for (label, points) in lists {
        let off = |section: usize| {
            SolidError::sweep(
                OP,
                match label {
                    Label::Connector(connector) => {
                        SweepFailure::LoftConnectorOffSection { connector, section }
                    }
                    Label::Rail(rail) => SweepFailure::LoftRailOffSection { rail, section },
                },
            )
        };
        if points.len() != count {
            return Err(off(points.len().min(count.saturating_sub(1))));
        }
        let mut row = Vec::new();
        for (si, (s, p)) in sections.iter().zip(points).enumerate() {
            let on = s.segs.get(p.piece).is_some() && (0.0..=1.0).contains(&p.fraction);
            let at = backs
                .get(si)
                .filter(|_| on)
                .and_then(|b| wound_position(s, p, *b))
                .ok_or_else(|| off(si))?;
            row.push(at);
        }
        labels.push(label);
        places.push(row);
    }
    let at = |x: usize, si: usize| places.get(x).and_then(|r| r.get(si)).copied();
    let near = |a: (f64, f64), b: (f64, f64)| {
        #[cfg(test)]
        count_checked(|c| c.near += 1);
        let d = (a.0 - b.0).abs();
        d.min(a.1 - d) < MIN_EDGE
    };
    // Connectors come first in `labels`. Only the pairs that come within the tolerance on some
    // section can meet on one (the rest neither coincide nor are the same), and they are tried
    // in the order they always were.
    let mut same: Vec<Option<usize>> = vec![None; connectors.len()];
    let candidates = meeting_candidates(&places, connectors.len(), count);
    for (c, earlier) in candidates.iter().enumerate() {
        for &d in earlier {
            if same.get(d).copied().flatten().is_some() {
                continue;
            }
            let meets: Vec<bool> = (0..count)
                .map(|si| at(c, si).zip(at(d, si)).is_some_and(|(p, q)| near(p, q)))
                .collect();
            if meets.iter().all(|m| *m) {
                if let Some(x) = same.get_mut(c) {
                    *x = Some(d);
                }
                break;
            }
            if let Some(section) = meets.iter().position(|m| *m) {
                return Err(SolidError::sweep(
                    OP,
                    SweepFailure::LoftConnectorsCoincide {
                        first: d,
                        second: c,
                        section,
                    },
                ));
            }
        }
    }
    let live: Vec<usize> = (0..labels.len())
        .filter(|&x| match labels.get(x) {
            Some(Label::Connector(c)) => same.get(*c).copied().flatten().is_none(),
            Some(Label::Rail(_)) => true,
            None => false,
        })
        .collect();
    // Every section with the live points round it in one and the same order, well apart: every
    // triple comes round the same way on all of them, and nothing is left to find.
    if same_cyclic_order(&places, &live, count) {
        return Ok(same);
    }
    // Which way round three points come on a section: `None` where two of them meet.
    let turn = |x: usize, y: usize, z: usize, si: usize| -> Option<bool> {
        #[cfg(test)]
        count_checked(|c| c.turns += 1);
        let ((px, l), (py, _), (pz, _)) = (at(x, si)?, at(y, si)?, at(z, si)?);
        let (ry, rz) = ((py - px).rem_euclid(l), (pz - px).rem_euclid(l));
        (ry >= MIN_EDGE && rz >= MIN_EDGE && (ry - rz).abs() >= MIN_EDGE).then_some(ry < rz)
    };
    for (a, &x) in live.iter().enumerate() {
        for (b, &y) in live.iter().enumerate().skip(a + 1) {
            for &z in live.iter().skip(b + 1) {
                let mut first: Option<bool> = None;
                for si in 0..count {
                    let Some(t) = turn(x, y, z, si) else {
                        continue;
                    };
                    match first {
                        None => first = Some(t),
                        Some(f) if f != t => {
                            let label = |i: usize| labels.get(i).copied().ok_or_else(unpaired);
                            let (ly, lz) = (label(y)?, label(z)?);
                            let pair = if matches!((ly, lz), (Label::Rail(_), Label::Rail(_))) {
                                (label(x)?, ly)
                            } else {
                                (ly, lz)
                            };
                            return Err(crossing(pair.0, pair.1, si));
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }
    Ok(same)
}

/// For each connector, the earlier connectors that come within [`MIN_EDGE`] of it (round the
/// loop) on at least one section, in increasing order: a superset of those `checked_points`
/// finds meeting on a section, ranked section by section instead of tried pair by pair. Every
/// earlier connector where the places are not usable, or there is no section.
fn meeting_candidates(
    places: &[Vec<(f64, f64)>],
    connectors: usize,
    count: usize,
) -> Vec<Vec<usize>> {
    let all = || -> Vec<Vec<usize>> { (0..connectors).map(|c| (0..c).collect()).collect() };
    if count == 0 {
        return all();
    }
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); connectors];
    for si in 0..count {
        let mut ranked: Vec<(f64, usize)> = Vec::new();
        let mut total = 0.0;
        for c in 0..connectors {
            let Some(&(p, l)) = places.get(c).and_then(|r| r.get(si)) else {
                return all();
            };
            if !(p.is_finite() && l.is_finite() && l > 0.0) {
                return all();
            }
            total = l;
            ranked.push((p, c));
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Wider than the tolerance, for what the rounding of the distances may move.
        let reach = 2.0 * MIN_EDGE + total * 1e-9;
        for (i, &(pi, ci)) in ranked.iter().enumerate() {
            let mut meet = |cj: usize| {
                if let Some(row) = out.get_mut(ci.max(cj)) {
                    row.push(ci.min(cj));
                }
            };
            for &(pj, cj) in ranked.iter().skip(i + 1) {
                if pj - pi >= reach {
                    break;
                }
                meet(cj);
            }
            // Round the end of the loop.
            for &(pj, cj) in ranked.iter().skip(i + 1).rev() {
                if pj - pi <= total - reach {
                    break;
                }
                meet(cj);
            }
        }
    }
    for row in &mut out {
        row.sort_unstable();
        row.dedup();
    }
    out
}

/// Whether, on every section, the `live` points come round in the same order as on the first,
/// each at least twice the tolerance (and a margin for rounding) from the next round the loop:
/// then no two of them meet on any section and every three come round the same way on all.
/// `false` when that cannot be told, and the triples must be tried one by one.
fn same_cyclic_order(places: &[Vec<(f64, f64)>], live: &[usize], count: usize) -> bool {
    if live.len() < 3 {
        return true;
    }
    let mut first_order: Vec<usize> = Vec::new();
    for si in 0..count {
        #[cfg(test)]
        count_checked(|c| c.ranked += live.len() as u64);
        let mut ranked: Vec<(f64, usize)> = Vec::new();
        let mut total = 0.0;
        for (k, &x) in live.iter().enumerate() {
            let Some(&(p, l)) = places.get(x).and_then(|r| r.get(si)) else {
                return false;
            };
            if !(p.is_finite() && l.is_finite() && l > 0.0) {
                return false;
            }
            total = l;
            ranked.push((p, k));
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        let gap = 2.0 * MIN_EDGE + total * 1e-9;
        // From the last point round to the first. The span is taken off the length, rather than
        // the first point added to it, so that a length near the largest float cannot overflow.
        let wrap_gap = match (ranked.first(), ranked.last()) {
            (Some(a), Some(b)) => total - (b.0 - a.0),
            _ => return false,
        };
        let spaced = ranked
            .windows(2)
            .all(|w| matches!(w, [a, b] if b.0 - a.0 >= gap));
        if !(wrap_gap >= gap) || !spaced {
            return false;
        }
        // The order round the loop, started at the first live point.
        let order: Vec<usize> = ranked.iter().map(|r| r.1).collect();
        let Some(at_first) = order.iter().position(|&k| k == 0) else {
            return false;
        };
        let turned = rotated(&order, at_first);
        if si == 0 {
            first_order = turned;
        } else if turned != first_order {
            return false;
        }
    }
    #[cfg(test)]
    count_checked(|c| c.same_order += 1);
    true
}

#[cfg(test)]
#[path = "loft_sections/checked_points_reference.rs"]
mod checked_points_reference;

/// What the order checks of [`checked_points`] did, for the tests to count.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CheckedCounts {
    /// Tests of two connectors for meeting on a section.
    near: u64,
    /// Tests of three points for which way round they come on a section.
    turns: u64,
    /// Live points ranked round a section.
    ranked: u64,
    /// Times three or more live points were found in the same order round every section, and
    /// the triples were not tried.
    same_order: u64,
}

#[cfg(test)]
thread_local! {
    static CHECKED_COUNTS: std::cell::Cell<CheckedCounts> = const {
        std::cell::Cell::new(CheckedCounts {
            near: 0,
            turns: 0,
            ranked: 0,
            same_order: 0,
        })
    };
}

#[cfg(test)]
fn count_checked(f: impl FnOnce(&mut CheckedCounts)) {
    CHECKED_COUNTS.with(|c| {
        let mut v = c.get();
        f(&mut v);
        c.set(v);
    });
}

/// The given loop of section `section` (its segments as given) with each connector's point a
/// hard vertex pinned to the connector: a vertex it is within [`MIN_EDGE`] of (along the loop),
/// otherwise a cut of its piece. Connectors that are an earlier one (`same`) are left out.
fn pinned_loop(
    given: &Traced,
    section: usize,
    connectors: &[Vec<SectionPoint>],
    same: &[Option<usize>],
) -> Result<Traced> {
    let n = given.segs.len();
    let mut out = given.clone();
    out.hard = (0..n).map(|i| given.is_hard(i)).collect();
    out.marks = (0..n).map(|i| given.mark(i)).collect();
    let mut cuts: Vec<Vec<(f64, usize)>> = vec![Vec::new(); n];
    for (c, points) in connectors.iter().enumerate() {
        if same.get(c).copied().flatten().is_some() {
            continue;
        }
        let p = points.get(section).ok_or_else(unpaired)?;
        let seg = given.segs.get(p.piece).ok_or_else(unpaired)?;
        let (along, whole) = (length_to(seg, p.fraction), length(seg));
        let vertex = if along < MIN_EDGE {
            Some(p.piece)
        } else if whole - along < MIN_EDGE {
            Some(wrap(p.piece + 1, n))
        } else {
            None
        };
        match vertex {
            Some(v) => {
                let mark = out.marks.get_mut(v).ok_or_else(unpaired)?;
                if let Some(first) = mark.pin {
                    return Err(SolidError::sweep(
                        OP,
                        SweepFailure::LoftConnectorsCoincide {
                            first,
                            second: c,
                            section,
                        },
                    ));
                }
                mark.pin = Some(c);
                *out.hard.get_mut(v).ok_or_else(unpaired)? = true;
            }
            None => cuts
                .get_mut(p.piece)
                .ok_or_else(unpaired)?
                .push((p.fraction, c)),
        }
    }
    for c in &mut cuts {
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let ts: Vec<Vec<f64>> = cuts
        .iter()
        .map(|c| c.iter().map(|x| x.0).collect())
        .collect();
    // Two cuts of one piece at one parameter: two connectors at one point of this section.
    for c in &cuts {
        let same = c.windows(2).find(|w| match w {
            [a, b] => !(b.0 > a.0),
            _ => false,
        });
        if let Some(&[a, b]) = same {
            return Err(SolidError::sweep(
                OP,
                SweepFailure::LoftConnectorsCoincide {
                    first: a.1.min(b.1),
                    second: a.1.max(b.1),
                    section,
                },
            ));
        }
    }
    if !ts.iter().all(|t| valid_cuts(t)) {
        // (a cut at a piece's end snapped to its vertex above; the order was proved)
        return Err(SolidError::sweep(
            OP,
            SweepFailure::LoftConnectorOffSection {
                connector: cuts.iter().flatten().map(|x| x.1).next().unwrap_or(0),
                section,
            },
        ));
    }
    let hard: Vec<Vec<bool>> = cuts.iter().map(|c| vec![true; c.len()]).collect();
    let marks: Vec<Vec<Mark>> = cuts
        .iter()
        .map(|c| {
            c.iter()
                .map(|x| Mark {
                    pin: Some(x.1),
                    own: true,
                })
                .collect()
        })
        .collect();
    out.cut_marked(&ts, &hard, &marks).ok_or_else(unpaired)
}

/// A point a circle's breaks keep where it follows a loop: `x` the followed loop's vertex
/// number it lies at (a fraction of the way along the segment after it, for a rail's point),
/// `angle` its direction from the circle's centre in the circle's plane.
#[derive(Clone, Copy, Debug)]
struct Pin {
    x: f64,
    angle: f64,
    label: Label,
}

/// The full circle `circle` re-split at the `n` vertices of the loop `followed` it follows (in
/// that loop's order: counter-clockwise in its plane, clockwise when `back`), keeping the
/// `pins`. Vertex i lands where the rule without pins puts it (`today`: its angle along the travel,
/// increasing within one turn), turned and spread so each pin's followed place lands at its angle:
/// between two pins in order, each break at the same share of today's angle between them.
fn circle_pinned(
    circle: &Traced,
    back: bool,
    followed: &Traced,
    today: &[f64],
    pins: &[Pin],
    section: usize,
) -> Result<Traced> {
    use std::f64::consts::TAU;
    let n = followed.segs.len();
    let Some(Seg2::Arc { center, radius, .. }) = circle.segs.first().copied() else {
        return Err(unpaired());
    };
    if n == 0 || today.len() != n || pins.is_empty() {
        return Err(unpaired());
    }
    let sign = if back { -1.0 } else { 1.0 };
    let nf = n as f64;
    // Today's angle of a place `x` round the followed loop (any number of turns on): between
    // the breaks of the segment it is on, by the segment's parameter.
    let first_today = today.first().copied().unwrap_or(0.0);
    let today_at = |x: f64| -> f64 {
        let turns = (x / nf).floor();
        let r = x - turns * nf;
        let k = (r.floor().max(0.0) as usize).min(n - 1);
        let t = r - k as f64;
        let a = today.get(k).copied().unwrap_or(first_today);
        let b = today.get(k + 1).copied().unwrap_or(first_today + TAU);
        a + t * (b - a) + TAU * turns
    };
    // The pins in order round the followed loop, their angles along the travel unwrapped to
    // increase within one turn: otherwise two of them cross.
    // How far round the followed loop a place `x` is, as `checked_points` measures it.
    let lengths: Vec<f64> = followed.segs.iter().map(length).collect();
    let total: f64 = lengths.iter().sum();
    let along = |x: f64| -> f64 {
        let e = (x.floor().max(0.0) as usize).min(n - 1);
        let t = (x - e as f64).clamp(0.0, 1.0);
        lengths.iter().take(e).sum::<f64>() + followed.segs.get(e).map_or(0.0, |s| length_to(s, t))
    };
    let mut order: Vec<Pin> = pins.to_vec();
    order.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut kept: Vec<Pin> = Vec::new();
    for p in order {
        let mut q = p;
        q.angle = sign * p.angle;
        let Some(&last) = kept.last() else {
            kept.push(q);
            continue;
        };
        let first = kept.first().map_or(last.angle, |f| f.angle);
        let step = (q.angle - last.angle).rem_euclid(TAU);
        // One place, on either section, within the zone tolerance along the loop.
        let gap = (along(q.x) - along(last.x)).abs();
        let same_here = gap.min(total - gap) < MIN_EDGE;
        let same_there = radius.abs() * step.min(TAU - step) < MIN_EDGE;
        if same_here && same_there {
            // One place pinned twice (a rail through a connector's point).
            continue;
        }
        if same_here || same_there {
            return Err(meeting(last.label, q.label, section));
        }
        q.angle = last.angle + step;
        if q.angle >= first + TAU - MIN_SWEEP {
            return Err(crossing(last.label, q.label, section));
        }
        kept.push(q);
    }
    let (Some(&head), Some(&tail)) = (kept.first(), kept.last()) else {
        return Err(unpaired());
    };
    // Each vertex at its share of today's angle between the pins either side of it.
    let mut turned: Vec<f64> = Vec::new();
    for i in 0..n {
        let xi = i as f64;
        let (from, x, wrapped) = match kept.iter().rposition(|p| p.x <= xi + 1e-12) {
            Some(q) => (q, xi, false),
            None => (kept.len() - 1, xi + nf, true),
        };
        let p = kept.get(from).copied().unwrap_or(tail);
        let (qx, qa, ql) = match kept.get(from + 1) {
            Some(q) => (q.x, q.angle, q.label),
            None => (head.x + nf, head.angle + TAU, head.label),
        };
        let span = today_at(qx) - today_at(p.x);
        if !(span > 0.0 && span.is_finite()) {
            // Two pins today's breaks put at one angle: the strip between them has no room.
            return Err(crossing(p.label, ql, section));
        }
        let phi = p.angle + (today_at(x) - today_at(p.x)) * (qa - p.angle) / span;
        turned.push(if wrapped { phi - TAU } else { phi });
    }
    let (Some(&lo), Some(&hi)) = (turned.first(), turned.last()) else {
        return Err(unpaired());
    };
    if !turned
        .iter()
        .zip(turned.iter().skip(1))
        .all(|(a, b)| b - a > MIN_SWEEP)
        || !(hi - lo < TAU - MIN_SWEEP)
    {
        // Breaks pressed together past the least arc between pins too close for them.
        return Err(crossing(head.label, tail.label, section));
    }
    let segs: Vec<Seg2> = (0..n)
        .filter_map(|i| {
            let a = *turned.get(i)?;
            let b = turned.get(i + 1).copied().unwrap_or(lo + TAU);
            Some(Seg2::Arc {
                center,
                radius,
                start: sign * a,
                sweep: sign * (b - a),
            })
        })
        .collect();
    let from = arc_overlaps(&segs, &circle.segs)
        .into_iter()
        .map(|js| {
            js.iter()
                .filter_map(|j| circle.from.get(*j))
                .flatten()
                .copied()
                .collect::<BTreeSet<usize>>()
                .into_iter()
                .collect()
        })
        .collect();
    Ok(Traced {
        segs,
        from,
        hard: Vec::new(),
        marks: (0..n).map(|i| followed.mark(i)).collect(),
    })
}

/// The point of `l` nearest the plane point `p`: how far along the loop it is from its start,
/// and the loop's length.
fn along_loop(l: &Traced, p: Vec2) -> Option<(f64, f64)> {
    let mut best: Option<(usize, f64, f64)> = None;
    for (e, s) in l.segs.iter().enumerate() {
        let (t, d) = nearest_closely(s, p);
        if best.is_none_or(|b| d < b.2) {
            best = Some((e, t, d));
        }
    }
    let (e, t, _) = best?;
    let along = l.segs.iter().take(e).map(length).sum::<f64>() + length_to(l.segs.get(e)?, t);
    let total: f64 = l.segs.iter().map(length).sum();
    (total > 0.0 && total.is_finite() && along.is_finite()).then_some((along, total))
}

/// The closed loop `l` (one smooth run) started so that its point nearest `here` lies at the
/// same share of its length from the start as the point of `other` nearest `there` lies along
/// `other` from its start: a rail through both pairs them.
fn started_by_share(l: &Traced, here: Vec2, other: &Traced, there: Vec2) -> Option<Traced> {
    let (at_other, total_other) = along_loop(other, there)?;
    let (at, total) = along_loop(l, here)?;
    let start = (at - at_other / total_other * total).rem_euclid(total);
    let mut before = 0.0;
    let last = l.segs.len().checked_sub(1)?;
    for (e, s) in l.segs.iter().enumerate() {
        let len = length(s);
        if start < before + len || e == last {
            return started_at(l, e, param_at(s, start - before, len));
        }
        before += len;
    }
    None
}

/// [`match_loft_sections`] for sections whose pieces of one drawn curve are one curve for the
/// loft (see "Runs of one curve" in the module notes): `joins[s][i]` says that segment `i` of
/// section `s` comes from the drawn curve of the segment before it (segment 0 from that of the
/// last). A vertex where a segment joins the one before it without a corner is no feature: it
/// pairs with no feature of another section. Between two pairs, such vertices of both sections
/// pair among themselves, spread evenly, and only those the other section has fewer of cut it,
/// as a lone vertex does: a section keeps as many as the one with more (#25995). Every other
/// vertex, and every cut a feature makes, pairs as before. A section that is one smooth run has
/// no feature at all: the first such section keeps its own start, and each later one starts at
/// its point nearest the start of the section before it, both seen from their centroids in the
/// frame the pairing compares sections in (the first of equal nearest points along it from its
/// own start); that start is a feature, and it pairs with the start it was found beside (one
/// vertex pair, no lone vertex beside a corner). The sections come back started at a feature,
/// and the matched `joins` say which segments go on the run of the one before: where no
/// section has a feature. With no `joins`, the sections match exactly as
/// [`match_loft_sections`] matches them.
///
/// `connectors` are points the walls must join: each one point on every section, in loft
/// order. Each point is a hard vertex of its section (a vertex within 1e-5 along the loop of
/// it, the zone tolerance, otherwise a cut of its piece), and the points of one connector
/// pair: between two connectors the vertices pair as without them, within that strip; a full
/// circle's breaks keep the connector's point and spread between the points at the shares of
/// today's angles.
/// Connectors meeting on every section are one. Connectors that each run through a vertex of
/// the match without them (within 1e-5 on every section) leave it as it is: the match is that
/// one, with them named.
///
/// `guides` are a loft's rails, each one point on every section where it meets it, in loft
/// order. A rail cuts nothing and pairs no vertex: it turns the pairing of smooth sections. A
/// full circle's breaks turn (one rail) or turn and spread (two) so each rail's point on it
/// pairs with the rail's point on the loop it follows, at that loop's segment parameter; a
/// section that is one smooth run starts where the first rail's point lies at the share of its
/// length the rail's point on the section before lies at along that one. Rails go before
/// connectors: a circle with both keeps them all.
///
/// The match comes back with the connectors it shows ([`ShownConnector`]): every connector
/// given, and every vertex where each section that is not a full circle has a hard vertex of
/// its own. With no connectors and no guides, the sections match exactly as without them.
///
/// # Errors
/// As [`match_loft_sections`]; [`SolidError::Failed`] with
/// [`SweepFailure::LoftConnectorOffSection`] or [`SweepFailure::LoftRailOffSection`] for a
/// point that is not on its section (or a list without one point a section),
/// [`SweepFailure::LoftConnectorsCoincide`] for two connectors meeting on a section but not on
/// all, [`SweepFailure::LoftConnectorsCross`], [`SweepFailure::LoftConnectorCrossesRail`] or
/// [`SweepFailure::LoftRailsCross`] for points that come round a section in another order than
/// round the first, and [`SweepFailure::LoftConnectorsTooLarge`] for connectors on sections
/// whose pairing grid is past [`MAX_CELLS`].
pub fn match_loft_section_runs(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    guides: &[Vec<SectionPoint>],
    max_segments: usize,
) -> Result<LoftMatch> {
    let plain = match_runs(sections, joins, &[], guides, max_segments);
    if connectors.is_empty() {
        return plain;
    }
    // Connectors through vertices the match without them already joins ask nothing of it:
    // the match is that one, with the connectors named.
    if let Ok(m) = &plain {
        if let Some(columns) = matched_columns(sections, m, connectors) {
            return Ok(named(m.clone(), connectors, &columns));
        }
    }
    match_runs(sections, joins, connectors, guides, max_segments)
}

/// For each connector, the vertex of the matched sections `m` it runs through (its point on
/// every section within [`MIN_EDGE`] of that section's vertex there); `None` when one runs
/// through none, or is not a point of its sections.
fn matched_columns(
    sections: &[LoftSection],
    m: &LoftMatch,
    connectors: &[Vec<SectionPoint>],
) -> Option<Vec<usize>> {
    let count = m.sections.first().map_or(0, |s| s.segs.len());
    let mut out = Vec::new();
    for points in connectors {
        if points.len() != sections.len() {
            return None;
        }
        let mut at = Vec::new();
        for (s, p) in sections.iter().zip(points) {
            if !(0.0..=1.0).contains(&p.fraction) {
                return None;
            }
            at.push(s.segs.get(p.piece)?.point_at(p.fraction));
        }
        let column = (0..count).find(|&k| {
            m.sections.iter().zip(&at).all(|(ms, q)| {
                ms.segs
                    .get(k)
                    .is_some_and(|seg| dist(seg.start(), *q) < MIN_EDGE)
            })
        })?;
        out.push(column);
    }
    Some(out)
}

/// The match `m` with each connector named at its vertex `columns[c]` among the connectors it
/// shows (the first of two through one vertex), in the order of their vertices.
fn named(mut m: LoftMatch, connectors: &[Vec<SectionPoint>], columns: &[usize]) -> LoftMatch {
    for (c, (&k, points)) in columns.iter().zip(connectors).enumerate() {
        match m.shown.iter_mut().find(|s| s.vertex == k) {
            Some(s) => {
                if s.connector.is_none() {
                    s.connector = Some(c);
                }
            }
            None => m.shown.push(ShownConnector {
                connector: Some(c),
                vertex: k,
                points: points.clone(),
            }),
        }
    }
    m.shown.sort_by_key(|s| s.vertex);
    m
}

/// [`match_loft_section_runs`] matched with the connectors pinned.
fn match_runs(
    sections: &[LoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SectionPoint>],
    guides: &[Vec<SectionPoint>],
    max_segments: usize,
) -> Result<LoftMatch> {
    let joined = !joins.is_empty();
    let first = sections.first().ok_or(SolidError::InvalidInput {
        operation: OP,
        reason: "a loft needs sections",
    })?;
    if sections.iter().any(|s| s.segs.is_empty()) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a loft section has no segments",
        });
    }
    if sections.iter().any(|s| {
        !axes_fit(s)
            || !(s.origin.x.is_finite() && s.origin.y.is_finite() && s.origin.z.is_finite())
    }) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a loft section's plane axes are not finite orthogonal unit vectors",
        });
    }
    // A circle is matched by its centre, radius and angles, not through `without_points`.
    let finite_arc = |s: &Seg2| match *s {
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            finite(center)
                && radius.is_finite()
                && radius > 0.0
                && start.is_finite()
                && sweep.is_finite()
        }
        _ => true,
    };
    if sections
        .iter()
        .any(|s| is_circle(&s.segs) && !s.segs.iter().all(finite_arc))
    {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a loft section has no length or a point that is not finite",
        });
    }
    let too_many = |segments: usize| {
        SolidError::sweep(
            OP,
            SweepFailure::LoftMatchTooLarge {
                segments,
                most: max_segments,
            },
        )
    };
    let first_normal = cross3(first.x, first.y);
    // Each section wound as the one before it, and the frame the pairing compares sections in:
    // the first plane's axes, carried from each plane to the next by the least rotation that
    // takes one normal onto the other.
    let (mut normal, mut axis) = (first_normal, first.x);
    let mut wound: Vec<Wound> = Vec::new();
    let mut givens: Vec<Traced> = Vec::new();
    let mut before: Option<Vec3> = None;
    for (si, s) in sections.iter().enumerate() {
        let pn = cross3(s.x, s.y);
        let middle = to_world(s.origin, s.x, s.y, centroid(&s.segs));
        let back =
            before.is_some_and(|c| crate::geom::plane_height::faces_back(normal, c, pn, middle));
        before = Some(middle);
        let n = if back { pn * -1.0 } else { pn };
        axis = carried(axis, normal, n);
        normal = n;
        let side = cross3(n, axis);
        // A vertex is soft where its segment comes from the curve of the one before and carries
        // it on without a corner.
        let hard = if joined {
            let n = s.segs.len();
            (0..n)
                .map(|i| {
                    let same = joins
                        .get(si)
                        .and_then(|j| j.get(i))
                        .copied()
                        .unwrap_or(false);
                    let smooth = match (s.segs.get(wrap(i + n - 1, n)), s.segs.get(i)) {
                        (Some(a), Some(b)) => {
                            let (u, v) = (tangent(a, 1.0), tangent(b, 0.0));
                            runs::smooth(Vec3::new(u.x, u.y, 0.0), Vec3::new(v.x, v.y, 0.0))
                        }
                        _ => false,
                    };
                    !(same && smooth)
                })
                .collect()
        } else {
            Vec::new()
        };
        let given = Traced {
            segs: s.segs.clone(),
            from: (0..s.segs.len()).map(|i| vec![i]).collect(),
            hard,
            marks: Vec::new(),
        };
        let l = given.oriented(back);
        let frame = Frame::new(
            Vec2::new(dot3(axis, s.x), dot3(axis, s.y)),
            Vec2::new(dot3(side, s.x), dot3(side, s.y)),
            &l.segs,
        );
        wound.push(Wound {
            x: s.x,
            y: s.y,
            l,
            back,
            frame,
        });
        givens.push(given);
    }
    // Each section's plane, its loop placed in space.
    let planes: Vec<folds::Placed> = sections
        .iter()
        .zip(&wound)
        .map(|(s, w)| folds::Placed {
            origin: s.origin,
            x: w.x,
            y: w.y,
        })
        .collect();
    let placed = |k: usize| planes.get(k).copied();
    // The connectors' and rails' points, checked; each connector's point a pinned vertex (the
    // frames stay those of the loops as given).
    let backs: Vec<bool> = wound.iter().map(|w| w.back).collect();
    let same = checked_points(sections, &backs, connectors, guides)?;
    if !connectors.is_empty() {
        for (si, (w, given)) in wound.iter_mut().zip(&givens).enumerate() {
            w.l = pinned_loop(given, si, connectors, &same)?.oriented(w.back);
        }
    }
    // A rail's point on section `si`, in its plane.
    let guide_point = |r: usize, si: usize| -> Option<Vec2> {
        let p = guides.get(r)?.get(si)?;
        Some(sections.get(si)?.segs.get(p.piece)?.point_at(p.fraction))
    };
    // The sections that are not circles, paired one after the other; each pairing cuts every
    // section paired before it the same way, so their segments stay matched one to one. With
    // runs, the pairing starts at the first section with a feature and goes on from it both ways,
    // so a smooth section before it starts where the start rule puts it, not at its own start.
    let others: Vec<usize> = (0..wound.len())
        .filter(|&k| wound.get(k).is_some_and(|w| !is_circle(&w.l.segs)))
        .collect();
    let featured = |k: usize| {
        wound
            .get(k)
            .is_some_and(|w| (0..w.l.segs.len()).any(|i| w.l.is_hard(i)))
    };
    let origin = if joined {
        others.iter().position(|&k| featured(k)).unwrap_or(0)
    } else {
        0
    };
    let order: Vec<usize> = others
        .iter()
        .skip(origin)
        .copied()
        .chain(others.iter().take(origin).rev().copied())
        .collect();
    let mut done: Vec<Option<Traced>> = vec![None; wound.len()];
    let mut paired: Vec<usize> = Vec::new();
    for (step, &k) in order.iter().enumerate() {
        let Some(w) = wound.get(k) else {
            return Err(unpaired());
        };
        // The section it is paired with: the one before it, or after it before the origin.
        let neighbour = if step == 0 {
            None
        } else {
            let at = others.iter().position(|&q| q == k).ok_or_else(unpaired)?;
            let q = if step < others.len().saturating_sub(origin) {
                at.checked_sub(1)
            } else {
                Some(at + 1)
            };
            q.and_then(|q| others.get(q).copied())
        };
        let mut l = w.l.without_points().ok_or(SolidError::InvalidInput {
            operation: OP,
            reason: "a loft section has no length or a point that is not finite",
        })?;
        // Whether this is a smooth section started beside its neighbour's start: the two starts
        // are then one pair.
        let mut pair_starts = false;
        if joined {
            // Started at a feature: its first, or for one smooth run the start rule's point
            // (with a rail, where the rail's point pairs by share of length).
            if let Some(k) = (0..l.segs.len()).find(|&i| l.is_hard(i)) {
                l.rotate_left(k);
            } else {
                let by_rail = neighbour.and_then(|q| {
                    let other = done.get(q)?.as_ref()?;
                    started_by_share(&l, guide_point(0, k)?, other, guide_point(0, q)?)
                });
                let before = neighbour.and_then(|q| {
                    let start = done.get(q)?.as_ref()?.segs.first()?.start();
                    Some(wound.get(q)?.frame.point(start))
                });
                if let Some(r) = by_rail {
                    l = r;
                    pair_starts = true;
                } else if let Some(at) = before {
                    let near = nearest_place(&l, w.frame.plane_point(at)).ok_or_else(unpaired)?;
                    // Where the walls from the nearest start would fold through themselves
                    // between two smooth sections whose starts the skin keeps, the start
                    // whose walls turn least (`folds`).
                    let unfolded = neighbour.and_then(|q| {
                        let other = done.get(q)?.as_ref()?;
                        let (there, here) = (placed(q)?, placed(k)?);
                        let smooth = (1..other.segs.len()).all(|i| !other.is_hard(i));
                        (smooth && there.parallel(&here))
                            .then(|| folds::unfolded_start(other, &there, &l, &here, near))
                            .flatten()
                    });
                    let (e, t) = unfolded.unwrap_or(near);
                    l = started_at(&l, e, t).ok_or_else(unpaired)?;
                    pair_starts = true;
                }
                if let Some(h) = l.hard.first_mut() {
                    *h = true;
                }
            }
        }
        let Some(last) = neighbour else {
            if l.segs.len() > max_segments {
                return Err(too_many(l.segs.len()));
            }
            *done.get_mut(k).ok_or_else(unpaired)? = Some(l);
            paired.push(k);
            continue;
        };
        let (Some(Some(prev)), Some(fa)) = (done.get(last), wound.get(last).map(|w| w.frame))
        else {
            return Err(unpaired());
        };
        let c = correspond(prev, fa, &l, w.frame, k, pair_starts)?;
        let prev_segs = prev.segs.clone();
        // A pairing that cuts nothing of the section before leaves every earlier one as it is.
        let cuts_before = c.a_cuts.iter().any(|v| !v.is_empty());
        for &q in paired.iter().filter(|_| cuts_before) {
            if let Some(r) = done.get_mut(q).and_then(Option::as_mut) {
                // The cuts are the previous section's parameters: each earlier section is cut at
                // the same shares of its own segments' lengths.
                let cuts = if q == last {
                    c.a_cuts.clone()
                } else {
                    carried_cuts(&c.a_cuts, &prev_segs, &r.segs)
                };
                *r = r.cut(&cuts, &c.a_hard).ok_or_else(unpaired)?;
            }
        }
        let mut next = l.cut(&c.b_cuts, &c.b_hard).ok_or_else(unpaired)?;
        next.rotate_left(c.b_start);
        if next.segs.len() > max_segments {
            return Err(too_many(next.segs.len()));
        }
        *done.get_mut(k).ok_or_else(unpaired)? = Some(next);
        paired.push(k);
    }
    // The share of a loop's perimeter before each of its vertices: where a circle section breaks
    // when the directions it follows do not go round in order.
    let shares_of = |l: &Traced| -> Vec<f64> {
        let total: f64 = l.segs.iter().map(length).sum();
        l.segs
            .iter()
            .scan(0.0, |before, s| {
                let f = *before / total;
                *before += length(s);
                Some(f)
            })
            .collect()
    };
    // What the first section follows when it is a circle: the section the pairing started at
    // (the first that is not a circle, or with runs the first with a feature), or with circles
    // only, the one with the most segments, wound as the first.
    let lead: Option<(usize, Traced)> = match paired.first() {
        Some(&f) => done.get(f).cloned().flatten().map(|t| (f, t)),
        None => wound
            .iter()
            .enumerate()
            .max_by_key(|(_, w)| w.l.segs.len())
            .map(|(f, w)| {
                let back = dot3(cross3(w.x, w.y), first_normal) < 0.0;
                (f, w.l.oriented(back))
            }),
    };
    let pinned_circles = !connectors.is_empty() || !guides.is_empty();
    let mut out: Vec<(usize, Traced)> = Vec::new();
    for (k, w) in wound.iter().enumerate() {
        if let Some(Some(r)) = done.get(k) {
            out.push((k, r.clone()));
            continue;
        }
        let (fi, fl) = out
            .last()
            .cloned()
            .or_else(|| lead.clone())
            .ok_or_else(unpaired)?;
        let followed = wound.get(fi).ok_or_else(unpaired)?;
        // Break directions: the followed vertices' directions from its centroid, carried
        // through the frame the sections share into this plane's axes. A re-split circle runs
        // counter-clockwise in its plane; wound the other way when the plane faces back.
        let fc = centroid(&fl.segs);
        let local: Vec<Vec2> = fl
            .segs
            .iter()
            .map(|s| w.frame.undir(followed.frame.dir(s.start() - fc)))
            .collect();
        let sign = if w.back { -1.0 } else { 1.0 };
        let along: Vec<f64> = local.iter().map(|d| sign * angle(*d)).collect();
        let shares = shares_of(&fl);
        let pins: Vec<Pin> = if pinned_circles {
            let Some(Seg2::Arc { center, .. }) = w.l.segs.first().copied() else {
                return Err(unpaired());
            };
            let direction = |p: Vec2| angle(p - center);
            let mut pins: Vec<Pin> = Vec::new();
            for i in 0..fl.segs.len() {
                let Some(c) = fl.mark(i).pin else {
                    continue;
                };
                let j = w.l.pinned(c).ok_or_else(unpaired)?;
                let at = w.l.segs.get(j).ok_or_else(unpaired)?.start();
                pins.push(Pin {
                    x: i as f64,
                    angle: direction(at),
                    label: Label::Connector(c),
                });
            }
            for g in 0..guides.len() {
                let (Some(there), Some(here)) = (guide_point(g, fi), guide_point(g, k)) else {
                    return Err(unpaired());
                };
                // Where the rail meets the followed loop: its segment and that segment's
                // parameter.
                let mut best: Option<(usize, f64, f64)> = None;
                for (e, s) in fl.segs.iter().enumerate() {
                    let (t, d) = nearest_closely(s, there);
                    if best.is_none_or(|b| d < b.2) {
                        best = Some((e, t, d));
                    }
                }
                let (e, t, _) = best.ok_or_else(unpaired)?;
                pins.push(Pin {
                    x: (e as f64 + t).rem_euclid(fl.segs.len() as f64),
                    angle: direction(here),
                    label: Label::Rail(g),
                });
            }
            if pins.is_empty() {
                return Err(unpaired());
            }
            pins
        } else {
            Vec::new()
        };
        // The circle broken at the angles `run`, started where every vertex lines up best with the
        // direction in `aims` of the same number.
        let broken = |run: &[f64], aims: &[Vec2]| -> Result<Traced> {
            if pinned_circles {
                return circle_pinned(&w.l, w.back, &fl, run, &pins, k);
            }
            // The followed loop winds counter-clockwise about the normal the sections share, so
            // clockwise in this plane's own axes when it faces back.
            let mut r = circle_resampled(&w.l, run, w.back)
                .ok_or_else(unpaired)?
                .oriented(w.back);
            // The largest sum of dot products of their directions from the centroids.
            let c = centroid(&r.segs);
            let m = r.segs.len();
            let fit = |k: usize| -> f64 {
                aims.iter()
                    .enumerate()
                    .filter_map(|(i, d)| r.segs.get(wrap(i + k, m)).map(|s| dot(s.start() - c, *d)))
                    .sum()
            };
            if let Some(k) = (0..m).min_by(|a, b| fit(*b).total_cmp(&fit(*a))) {
                r.rotate_left(k);
            }
            Ok(r)
        };
        let in_order = one_turn(&along);
        let turns_back = in_order.is_none();
        let run = in_order.unwrap_or_else(|| shares_turn(&along, &shares));
        let mut r = broken(&run, &local)?;
        // The walls of two sections in parallel planes without rails are ruled, so whether they
        // pass through each other is known before they are made. (Where a joint of the followed
        // loop goes on one curve, its pieces do not pair one to one: not judged.)
        let ruled = placed(fi)
            .zip(placed(k))
            .filter(|(pa, pb)| wound.len() == 2 && guides.is_empty() && pa.parallel(pb));
        if let (true, Some((pa, pb))) = (turns_back, ruled) {
            let corners = !joined || (0..fl.segs.len()).all(|i| fl.is_hard(i));
            let axes = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]
                .map(|d| w.frame.undir(followed.frame.dir(d)));
            let judged = |c: &Traced| {
                if folds::walls_fold(&fl, &pa, c, &pb, &[]) {
                    crossing::Walls::Cross
                } else {
                    crossing::walls_cross(&fl.segs, fc, axes, &c.segs, &[])
                }
            };
            let found = if corners {
                judged(&r)
            } else {
                crossing::Walls::Unsure
            };
            if matches!(found, crossing::Walls::Cross | crossing::Walls::Near) {
                // Without a break by the hull that keeps the walls apart (or can be made: a
                // connector may leave it no room) the circle stays as it is broken.
                let by_hull = hull_turn(&local, &along, &shares)
                    .and_then(|run| {
                        let aims: Vec<Vec2> = run.iter().map(|a| from_angle(sign * a)).collect();
                        broken(&run, &aims).ok()
                    })
                    .filter(|c| judged(c) == crossing::Walls::Apart);
                if let Some(c) = by_hull {
                    r = c;
                }
            }
        }
        if r.segs.len() > max_segments {
            return Err(too_many(r.segs.len()));
        }
        let m = r.segs.len();
        // A circle has no features of its own: its vertices are those it follows.
        if joined && fl.segs.len() == m {
            r.hard = (0..m).map(|i| fl.is_hard(i)).collect();
        }
        out.push((k, r));
    }
    // A joint goes on a run where no section has a feature there; every section starts at one.
    let count = out.first().map_or(0, |(_, t)| t.segs.len());
    let boundary: Vec<bool> = (0..count)
        .map(|i| !joined || out.iter().any(|(_, t)| t.is_hard(i)))
        .collect();
    let start = boundary.iter().position(|b| *b).unwrap_or(0);
    let given_joins = joins;
    let mut joins: Vec<bool> = rotated(&boundary, start).iter().map(|b| !b).collect();
    // Every section starts a run at its first segment, even with no feature anywhere.
    if let Some(j) = joins.first_mut() {
        *j = false;
    }
    for (_, t) in &mut out {
        t.rotate_left(start);
    }
    // Two sections in parallel planes are skinned as matched, by ruled walls: walls that would
    // fold through themselves are refused, not built (`folds`). Rails make the walls of their
    // own.
    if let ([first, second], true) = (out.as_slice(), guides.is_empty()) {
        let planes = placed(first.0)
            .zip(placed(second.0))
            .filter(|(pa, pb)| pa.parallel(pb));
        if let Some((pa, pb)) = planes {
            // An outline of corners (every vertex it came with is one) and an ellipse, whichever
            // is first.
            let round = [(first, second), (second, first)]
                .into_iter()
                .find_map(|(o, e)| {
                    let on = ellipse::Ellipse::of(&sections.get(e.0)?.segs)?;
                    let own = &wound.get(o.0)?.l;
                    let corners = joined && (0..own.segs.len()).all(|c| own.is_hard(c));
                    // (one drawn curve: the ends of several arcs are vertices of their own)
                    let round = givens.get(e.0)?;
                    let ends = (0..round.segs.len()).filter(|c| round.is_hard(*c)).count();
                    (corners && ends <= 1).then_some((o, e, on))
                });
            let crosses = || -> Option<crossing::Walls> {
                let (o, e, on) = round.as_ref()?;
                let (ow, ew) = (wound.get(o.0)?, wound.get(e.0)?);
                let axes = [Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)]
                    .map(|d| ew.frame.undir(ow.frame.dir(d)));
                Some(on.matched(&o.1, axes, &e.1, &joins))
            };
            let folded = folds::walls_fold(&first.1, &pa, &second.1, &pb, &joins);
            let crossed = || {
                matches!(
                    crosses(),
                    Some(crossing::Walls::Cross | crossing::Walls::Near)
                )
            };
            if folded || crossed() {
                // The pairing by the hull, made as connectors make one. (With connectors given,
                // theirs is the pairing asked for.)
                let by_hull = || -> Option<LoftMatch> {
                    let (o, e, on) = round.as_ref().filter(|_| connectors.is_empty())?;
                    let pairs = ellipse::hull_connectors(
                        on,
                        (
                            sections.get(o.0)?.segs.as_slice(),
                            sections.get(e.0)?.segs.as_slice(),
                        ),
                        (wound.get(o.0)?, wound.get(e.0)?),
                    )?;
                    let pairs: Vec<Vec<SectionPoint>> = pairs
                        .into_iter()
                        .map(|[here, there]| {
                            if o.0 < e.0 {
                                vec![here, there]
                            } else {
                                vec![there, here]
                            }
                        })
                        .collect();
                    let mut m =
                        match_runs(sections, given_joins, &pairs, &[], max_segments).ok()?;
                    for c in &mut m.shown {
                        c.connector = None;
                    }
                    Some(m)
                };
                if let Some(m) = by_hull() {
                    return Ok(m);
                }
                if folded {
                    return Err(SolidError::sweep(
                        OP,
                        SweepFailure::LoftWallsFold {
                            section: first.0.min(second.0),
                        },
                    ));
                }
            }
        }
    }
    let shown = shown_connectors(sections, &wound, &out, count);
    Ok(LoftMatch {
        sections: out
            .into_iter()
            .map(|(_, t)| MatchedSection {
                segs: t.segs,
                from: t.from,
                joins: joins.clone(),
            })
            .collect(),
        shown,
    })
}

/// The connectors the matched loops `out` (each with its section's index, all started alike)
/// show: at every vertex pinned to a connector, and at every vertex that is a hard vertex of its
/// own on at least one loop that is not a full circle (every vertex, with circles only). So a
/// corner of one section shows its connector through the smooth sections it pairs with.
fn shown_connectors(
    sections: &[LoftSection],
    wound: &[Wound],
    out: &[(usize, Traced)],
    count: usize,
) -> Vec<ShownConnector> {
    let round: Vec<bool> = out
        .iter()
        .map(|(si, _)| wound.get(*si).is_some_and(|w| is_circle(&w.l.segs)))
        .collect();
    let mut shown = Vec::new();
    for k in 0..count {
        let connector = out.iter().find_map(|(_, t)| t.mark(k).pin);
        let pairs = round.iter().all(|r| *r)
            || out
                .iter()
                .zip(&round)
                .filter(|(_, r)| !**r)
                .any(|((_, t), _)| t.is_hard(k) && t.mark(k).own);
        if connector.is_none() && !pairs {
            continue;
        }
        // Display data: a vertex no given segment holds is not shown, never a failure.
        let Some(points) = out
            .iter()
            .map(|(si, t)| {
                let given = sections.get(*si).map_or(&[][..], |s| s.segs.as_slice());
                section_point(given, t, k)
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        shown.push(ShownConnector {
            connector,
            vertex: k,
            points,
        });
    }
    shown
}

/// Vertex `k` of the matched loop `t` as a point of its section as given (`given`, the
/// section's segments): on the given segment nearest it of those the segments either side of
/// the vertex run over.
fn section_point(given: &[Seg2], t: &Traced, k: usize) -> Option<SectionPoint> {
    let n = t.segs.len();
    let p = t.segs.get(k)?.start();
    let either = t
        .from
        .get(k)
        .into_iter()
        .flatten()
        .chain(t.from.get(wrap(k + n - 1, n)).into_iter().flatten());
    let mut best: Option<(usize, f64, f64)> = None;
    for &g in either {
        let (u, d) = nearest_closely(given.get(g)?, p);
        if best.is_none_or(|b| d < b.2) {
            best = Some((g, u, d));
        }
    }
    best.map(|(piece, fraction, _)| SectionPoint { piece, fraction })
}

/// The parameter of the point of `s` nearest the plane point `p`, and how far it is: a line's
/// and an arc's in closed form, a curve's by golden-section search from the nearest of 64 points
/// at even parameters.
fn nearest_closely(s: &Seg2, p: Vec2) -> (f64, f64) {
    const SAMPLES: usize = 64;
    let d = |t: f64| dist(s.point_at(t), p);
    let t = match s {
        Seg2::Line { .. } | Seg2::Arc { .. } => nearest(s, &[], p),
        _ => {
            let k = (0..=SAMPLES)
                .min_by(|a, b| {
                    d(*a as f64 / SAMPLES as f64).total_cmp(&d(*b as f64 / SAMPLES as f64))
                })
                .unwrap_or(0);
            let step = 1.0 / SAMPLES as f64;
            let (mut lo, mut hi) = (
                (k as f64 * step - step).max(0.0),
                (k as f64 * step + step).min(1.0),
            );
            let g = 0.5 * (5f64.sqrt() - 1.0);
            for _ in 0..80 {
                let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
                if d(x) < d(y) {
                    hi = y;
                } else {
                    lo = x;
                }
            }
            0.5 * (lo + hi)
        }
    };
    (t, d(t))
}

/// The segment and parameter of the closed loop `l` (one smooth run) nearest the plane point
/// `q`: the first of equal nearest points (within rounding of its size) along it from its own
/// start; [`started_at`] starts it there.
fn nearest_place(l: &Traced, q: Vec2) -> Option<(usize, f64)> {
    let size = extent(&l.segs).max(1.0);
    let mut best: Option<(usize, f64, f64)> = None;
    for (e, s) in l.segs.iter().enumerate() {
        let (t, d) = nearest_closely(s, q);
        if best.is_none_or(|(_, _, b)| d < b - 1e-9 * size) {
            best = Some((e, t, d));
        }
    }
    let (e, t, _) = best?;
    Some((e, t))
}

/// The closed loop `l` started at the parameter `t` of its segment `e`: cut there unless it is
/// a vertex (or within [`MIN_EDGE`] of one along the loop); the start is a feature of its own.
fn started_at(l: &Traced, e: usize, t: f64) -> Option<Traced> {
    let n = l.segs.len();
    // A point within the zone tolerance of a vertex is that vertex.
    let seg = l.segs.get(e)?;
    let (along, whole) = (length_to(seg, t), length(seg));
    let t = if along < MIN_EDGE {
        0.0
    } else if whole - along < MIN_EDGE {
        1.0
    } else {
        t
    };
    let mut out = if t <= CUT_GAP {
        let mut c = l.clone();
        c.rotate_left(e);
        c
    } else if t >= 1.0 - CUT_GAP {
        let mut c = l.clone();
        c.rotate_left(wrap(e + 1, n));
        c
    } else {
        let mut cuts = vec![Vec::new(); n];
        *cuts.get_mut(e)? = vec![t];
        let mut c = l.cut(&cuts, &[])?;
        c.rotate_left(e + 1);
        c
    };
    if let Some(h) = out.hard.first_mut() {
        *h = true;
    }
    if let Some(m) = out.marks.first_mut() {
        m.own = true;
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    fn p(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: p(a.0, a.1),
            b: p(b.0, b.1),
        }
    }

    #[test]
    fn ordered_section_ends_respect_the_sketch_join_tolerance() {
        let first = line((0.0, 0.0), (1.0, 0.0));
        let last = |dy| line((1.0, 0.0), (6e-7, dy));
        assert!(section_ends_meet(&first, &last(7e-7), 1e-6));
        assert!(!section_ends_meet(&first, &last(9e-7), 1e-6));
        assert!(!section_ends_meet(&first, &last(f64::NAN), 1e-6));
    }

    /// The closed polygon through `pts`.
    fn poly(pts: &[(f64, f64)]) -> Vec<Seg2> {
        (0..pts.len())
            .map(|i| line(pts[i], pts[(i + 1) % pts.len()]))
            .collect()
    }

    /// A counter-clockwise arc about `c` from `a` to `b`.
    fn arc(c: (f64, f64), a: (f64, f64), b: (f64, f64)) -> Seg2 {
        let start = det::atan2(a.1 - c.1, a.0 - c.0);
        let sweep = (det::atan2(b.1 - c.1, b.0 - c.0) - start).rem_euclid(2.0 * PI);
        Seg2::Arc {
            center: p(c.0, c.1),
            radius: len(p(a.0 - c.0, a.1 - c.1)),
            start,
            sweep,
        }
    }

    /// A section on the plane z = `z`, sketch axes along X and Y.
    fn at(z: f64, segs: Vec<Seg2>) -> LoftSection {
        LoftSection {
            origin: Vec3::new(0.0, 0.0, z),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
            segs,
        }
    }

    fn starts(m: &MatchedSection) -> Vec<Vec2> {
        m.segs.iter().map(Seg2::start).collect()
    }

    fn near(a: Vec2, b: (f64, f64)) -> bool {
        dist(a, p(b.0, b.1)) < 1e-9
    }

    /// The vertex of the second section that vertex `a` of the first runs to.
    fn partner(m: &[MatchedSection], a: (f64, f64)) -> Vec2 {
        let k = starts(&m[0]).iter().position(|q| near(*q, a)).unwrap();
        starts(&m[1])[k]
    }

    /// Every segment has length, and each runs over at least one given segment.
    fn sound(m: &[MatchedSection]) {
        for s in m {
            assert_eq!(s.segs.len(), s.from.len());
            assert!(s.segs.iter().all(|x| length(x) > 0.0), "{:?}", s.segs);
            assert!(s.from.iter().all(|f| !f.is_empty()));
        }
    }

    /// The next number of a fixed sequence, in [0, 1).
    fn next(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A counter-clockwise polygon of `n` vertices round `centre`, each at its own angle and
    /// distance (so the polygon is star-shaped but neither convex nor regular).
    fn random_polygon(seed: &mut u64, n: usize, centre: Vec2) -> Vec<Seg2> {
        let pts: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let a = (k as f64 + 0.8 * next(seed)) * std::f64::consts::TAU / n as f64;
                let q = centre + from_angle(a) * (5.0 + 10.0 * next(seed));
                (q.x, q.y)
            })
            .collect();
        poly(&pts)
    }

    /// The pairing's view of `l`, in the plane's own axes.
    fn side(l: &[Seg2]) -> Side<'_> {
        let frame = Frame::new(p(1.0, 0.0), p(0.0, 1.0), l);
        Side::new(l, &[], frame).unwrap()
    }

    /// The search between neighbouring starts' walks finds a walk as cheap as trying every start
    /// over the whole grid.
    #[test]
    fn the_search_over_starts_is_as_good_as_trying_every_start() {
        let mut seed = 11u64;
        for _ in 0..80 {
            let m = 3 + (next(&mut seed) * 10.0) as usize;
            let n = 3 + (next(&mut seed) * 10.0) as usize;
            let a = random_polygon(&mut seed, m, Vec2::ZERO);
            let offset = p(next(&mut seed) * 4.0, next(&mut seed) * 4.0);
            let b = random_polygon(&mut seed, n, offset);
            let g = Grid::new(side(&a), side(&b));
            let fast = best_walk(&g).unwrap();
            let slow = (0..n)
                .filter_map(|s| walk(&g, s, &vec![0; m + 1], &vec![2 * n; m + 1]))
                .map(|w| w.cost)
                .fold(f64::INFINITY, f64::min);
            assert!(
                (fast.cost - slow).abs() <= 1e-9 * slow.max(1.0),
                "{m} by {n}: {} against {slow}",
                fast.cost
            );
            // Its steps use every vertex of both loops once.
            let count = |s: Step| fast.steps.iter().filter(|x| **x == s).count();
            assert_eq!(count(Step::Pair) + count(Step::A), m);
            assert_eq!(count(Step::Pair) + count(Step::B), n);
        }
    }

    /// A 25 × 15 rectangle ending in a point (two tangent arcs meeting at (37, 7.5)) lofted 15 up
    /// to a 40.4 × 25 slot, both symmetric about y = 7.5. The slot's four segments have to become
    /// five: each slot vertex pairs with the corner it lines up with and the point with the
    /// middle of the round end (splitting the slot's longest segment in half split a long side).
    #[test]
    fn a_point_pairs_with_the_middle_of_a_round_end() {
        let tip = (37.0, 7.5);
        let point = vec![
            line((0.0, 0.0), (25.0, 0.0)),
            arc((25.0, 13.35), (25.0, 0.0), tip),
            arc((25.0, 1.65), tip, (25.0, 15.0)),
            line((25.0, 15.0), (0.0, 15.0)),
            line((0.0, 15.0), (0.0, 0.0)),
        ];
        let x = 35.4;
        let slot = vec![
            line((-5.0, 20.0), (-5.0, -5.0)),
            line((-5.0, -5.0), (x, -5.0)),
            arc((x, 7.5), (x, -5.0), (x, 20.0)),
            line((x, 20.0), (-5.0, 20.0)),
        ];
        let m = match_loft_sections(&[at(0.0, point), at(15.0, slot)], 100).unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (5, 5));
        assert!(
            near(partner(&m, tip), (x + 12.5, 7.5)),
            "{:?}",
            partner(&m, tip)
        );
        for (a, b) in [
            ((0.0, 0.0), (-5.0, -5.0)),
            ((25.0, 0.0), (x, -5.0)),
            ((25.0, 15.0), (x, 20.0)),
            ((0.0, 15.0), (-5.0, 20.0)),
        ] {
            assert!(
                near(partner(&m, a), b),
                "{a:?} runs to {:?}",
                partner(&m, a)
            );
        }
    }

    /// Two hood profiles (a thin band with a hooked lip at each end): 17 and 18 vertices, and
    /// each has a vertex the other lacks, on a straight side or nearly so (the second's right side
    /// has a point on it at (27.6, 40.8), its left side one at (-22.8, 41.25); the first's arch one
    /// at (-11.25, 48.47)).
    const HOOD_A: [(f64, f64); 17] = [
        (22.275732672046672, 42.4194875370215),
        (24.15373450104431, 42.5852135407361),
        (24.15373450104431, 46.40321410660799),
        (13.601185077757782, 48.265425651573544),
        (-7.956143139645345, 49.24551439515723),
        (-11.252079715296125, 48.4718337596306),
        (-18.555464567800477, 45.80523471830436),
        (-18.50202907367915, 43.007831671402265),
        (-17.2, 42.906809746055835),
        (-17.2, 41.46),
        (-18.723959594727756, 41.251188115959096),
        (-22.8, 41.251188115959096),
        (-22.8, 52.6),
        (27.600000000000005, 52.6),
        (27.600000000000005, 40.800000000000004),
        (24.1, 40.800000000000004),
        (22.31070331305888, 40.957898711557526),
    ];

    /// The second hood profile ([`HOOD_A`]).
    const HOOD_B: [(f64, f64); 18] = [
        (-22.8, 41.251188115959096),
        (-22.8, 52.6),
        (27.600000000000005, 52.6),
        (27.600000000000005, 40.800000000000004),
        (27.600000000000005, 38.0),
        (24.0, 38.0),
        (22.405477280919964, 38.20705014188878),
        (22.405477280919964, 39.550000000000004),
        (24.924192673472707, 39.772267172447684),
        (24.924192673472707, 42.84813511542108),
        (15.250770475114546, 45.97354789328374),
        (-9.315605172301247, 47.10818298471791),
        (-19.42968353817282, 42.3110290048853),
        (-19.42968353817282, 40.25972628736644),
        (-17.525020629683333, 40.10220901755372),
        (-17.525020629683333, 38.64960388282376),
        (-19.327507117348198, 38.51668382378396),
        (-22.398563727493077, 38.51668382378396),
    ];

    /// A hood profile on the plane x = `x` (sketch x along Y, sketch y along Z).
    fn hood(x: f64, pts: &[(f64, f64)]) -> LoftSection {
        LoftSection {
            origin: Vec3::new(x, 0.0, 0.0),
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            segs: poly(pts),
        }
    }

    /// Each corner of the first hood profile runs to the corner of the second it lines up with,
    /// and each of the three vertices only one has splits the other's side where it lands: 19
    /// vertices in each section. Splitting the one with fewer vertices to 18 shifted one of the
    /// lips by a vertex.
    #[test]
    fn corners_pair_when_each_profile_has_a_vertex_the_other_lacks() {
        let m = match_loft_sections(&[hood(29.0, &HOOD_A), hood(50.0, &HOOD_B)], 100).unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (19, 19));
        let pairs = [
            (0, 7),
            (1, 8),
            (2, 9),
            (3, 10),
            (4, 11),
            (6, 12),
            (7, 13),
            (8, 14),
            (9, 15),
            (10, 16),
            (11, 17),
            (12, 1),
            (13, 2),
            (14, 4),
            (15, 5),
            (16, 6),
        ];
        for (i, j) in pairs {
            assert!(
                near(partner(&m, HOOD_A[i]), HOOD_B[j]),
                "{:?} runs to {:?}",
                HOOD_A[i],
                partner(&m, HOOD_A[i])
            );
        }
        let back = |b: (f64, f64)| {
            let k = starts(&m[1]).iter().position(|q| near(*q, b)).unwrap();
            starts(&m[0])[k]
        };
        // The second profile's point on its left side splits the first's left side, and its point
        // on the right side the first's right side.
        let q = back(HOOD_B[0]);
        assert!(
            (q.x + 22.8).abs() < 1e-9 && q.y > 41.25 && q.y < 52.6,
            "{q:?}"
        );
        let q = back(HOOD_B[3]);
        assert!(
            (q.x - 27.6).abs() < 1e-9 && q.y > 40.8 && q.y < 52.6,
            "{q:?}"
        );
        // The first profile's vertex on its arch splits the second's arch between the corners
        // either side of it.
        let (r, a, b) = (
            partner(&m, HOOD_A[5]),
            p(HOOD_B[11].0, HOOD_B[11].1),
            p(HOOD_B[12].0, HOOD_B[12].1),
        );
        let along = dot(r - a, b - a) / len2(b - a);
        assert!(
            ((r.x - a.x) * (b.y - a.y) - (r.y - a.y) * (b.x - a.x)).abs() < 1e-9 * len2(b - a)
                && along > 0.0
                && along < 1.0,
            "{r:?}"
        );
        // The sections given the other way round pair the same points.
        let r = match_loft_sections(&[hood(50.0, &HOOD_B), hood(29.0, &HOOD_A)], 100).unwrap();
        let mut ab: Vec<(Vec2, Vec2)> = starts(&m[0]).into_iter().zip(starts(&m[1])).collect();
        let mut ba: Vec<(Vec2, Vec2)> = starts(&r[1]).into_iter().zip(starts(&r[0])).collect();
        let key = |x: &(Vec2, Vec2)| (x.0.x, x.0.y);
        ab.sort_by(|x, y| key(x).partial_cmp(&key(y)).unwrap());
        ba.sort_by(|x, y| key(x).partial_cmp(&key(y)).unwrap());
        assert_eq!(ab.len(), ba.len());
        for (x, y) in ab.iter().zip(&ba) {
            assert!(
                dist(x.0, y.0) < 1e-9 && dist(x.1, y.1) < 1e-9,
                "{x:?} vs {y:?}"
            );
        }
    }

    /// Three sections, the first hood profile, the second, then the first again: the middle one
    /// gains the vertex only the outer ones have, so all three get the same 19 vertices and the
    /// outer two are cut alike.
    #[test]
    fn three_sections_pair_each_with_the_next() {
        let m = match_loft_sections(
            &[
                hood(29.0, &HOOD_A),
                hood(50.0, &HOOD_B),
                hood(71.0, &HOOD_A),
            ],
            100,
        )
        .unwrap();
        sound(&m);
        let counts: Vec<usize> = m.iter().map(|s| s.segs.len()).collect();
        assert_eq!(counts, [19, 19, 19]);
        for (a, b) in starts(&m[0]).iter().zip(starts(&m[2])) {
            assert!(dist(*a, b) < 1e-9, "{a:?} vs {b:?}");
        }
        for (i, j) in [(15, 5), (10, 16), (14, 4)] {
            assert!(near(partner(&m, HOOD_A[i]), HOOD_B[j]));
        }
    }

    /// A rectangle with a point in the middle of its left side lofted to one with a point in the
    /// middle of its right side: each point splits the other rectangle's side, so every vertex
    /// runs straight up (pairing the five vertices in turn joined the left point to a corner).
    #[test]
    fn a_point_only_the_other_section_has_splits_a_straight_side() {
        let left = poly(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
            (0.0, 10.0),
        ]);
        let right = poly(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 10.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let m = match_loft_sections(&[at(0.0, left), at(30.0, right)], 100).unwrap();
        sound(&m);
        assert_eq!(m[0].segs.len(), 6);
        for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
            assert!(dist(*a, b) < 1e-9, "{a:?} runs to {b:?}");
        }
    }

    /// The rectangle with a point on its left side and the one with a point on its right side
    /// ([`a_point_only_the_other_section_has_splits_a_straight_side`]), the second on a plane
    /// tilted 30 degrees about X, then on a plane facing back (its sketch y down, the profile
    /// drawn mirrored so it is the same in space): the frame carried from plane to plane pairs
    /// the same points.
    #[test]
    fn tilted_and_turned_planes_pair_the_same_points() {
        let left = poly(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
            (0.0, 10.0),
        ]);
        let right = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 10.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ];
        let (c, s) = (det::cos(PI / 6.0), det::sin(PI / 6.0));
        let tilted = LoftSection {
            origin: Vec3::new(0.0, 0.0, 30.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, c, s),
            segs: poly(&right),
        };
        let mirrored: Vec<(f64, f64)> = right.iter().map(|&(x, y)| (x, -y)).collect();
        let turned = LoftSection {
            origin: Vec3::new(0.0, 0.0, 30.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, -1.0, 0.0),
            segs: poly(&mirrored),
        };
        for (second, flip) in [(tilted, 1.0), (turned, -1.0)] {
            let m = match_loft_sections(&[at(0.0, left.clone()), second], 100).unwrap();
            sound(&m);
            assert_eq!((m[0].segs.len(), m[1].segs.len()), (6, 6));
            for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
                assert!(dist(*a, p(b.x, flip * b.y)) < 1e-9, "{a:?} runs to {b:?}");
            }
        }
    }

    /// #22856: a conic over a 20 x 10 rectangle; centres from a dense polygon and Archimedes.
    #[test]
    fn a_high_weight_conic_keeps_its_area_centre() {
        for (w, y) in [
            (999.0, 0.833_273_297_235),
            (1.5, -0.785_126_169_625),
            (1.0, -1.4),
        ] {
            let segs = [
                Seg2::Conic {
                    a: p(0.0, 0.0),
                    apex: p(10.0, 20.0),
                    b: p(20.0, 0.0),
                    w,
                },
                line((20.0, 0.0), (20.0, -10.0)),
                line((20.0, -10.0), (0.0, -10.0)),
                line((0.0, -10.0), (0.0, 0.0)),
            ];
            let c = centroid(&segs);
            assert!(
                (c.x - 10.0).abs() < 1e-9 && (c.y - y).abs() < 1e-9,
                "w = {w}: centre {c:?}, expected (10, {y})"
            );
        }
    }

    /// The 20 x 10 rectangle capped by a conic of weight `w`, shifted by `by`.
    fn conic_capped_rectangle(w: f64, by: (f64, f64)) -> [Seg2; 4] {
        let q = |x: f64, y: f64| p(x + by.0, y + by.1);
        [
            Seg2::Conic {
                a: q(0.0, 0.0),
                apex: q(10.0, 20.0),
                b: q(20.0, 0.0),
                w,
            },
            line((20.0 + by.0, by.1), (20.0 + by.0, -10.0 + by.1)),
            line((20.0 + by.0, -10.0 + by.1), (by.0, -10.0 + by.1)),
            line((by.0, -10.0 + by.1), (by.0, by.1)),
        ]
    }

    /// A weight outside the closed form's window (1e-9 < w < 1e9) has no area, so the centre is
    /// the mean of the loop's vertices, and the closed-form moments are `None` there.
    #[test]
    fn an_out_of_window_conic_weight_has_no_area_so_the_centre_is_the_vertex_mean() {
        let chord = |_: Point2, _: Point2| (0.0, 0.0);
        let huge = conic_capped_rectangle(1e200, (0.0, 0.0));
        assert!(conic_moments(&huge[0], &chord).is_none());
        let inside = conic_capped_rectangle(999.0, (0.0, 0.0));
        assert!(conic_moments(&inside[0], &chord).is_some());
        let c = centroid(&huge);
        assert!(
            (c.x - 10.0).abs() < 1e-9 && (c.y + 5.0).abs() < 1e-9,
            "centre {c:?}, expected the vertex mean (10, -5)"
        );
    }

    /// A conic loop far from the origin: the centre is the unshifted centre plus the shift, to
    /// within 1e-6 (the shift's own rounding, about 1e6 * 2e-16 per operation, with margin).
    #[test]
    fn a_conic_loop_far_from_the_origin_keeps_its_area_centre() {
        let shift = 1e6;
        let c = centroid(&conic_capped_rectangle(999.0, (shift, shift)));
        assert!(
            (c.x - (shift + 10.0)).abs() < 1e-6 && (c.y - (shift + 0.833_273_297_235)).abs() < 1e-6,
            "centre {c:?}"
        );
    }

    /// A rectangle lofted to the same rectangle with its corners rounded (radius 4), both orders:
    /// each corner runs to a point near the middle of its rounded corner, and the rounded
    /// corners' ends split the rectangle's sides next to the corners (12 vertices each).
    #[test]
    fn a_corner_runs_to_the_middle_of_a_rounded_corner() {
        let (w, h, r) = (40.0, 20.0, 4.0);
        let corner = |c: (f64, f64), start: f64| Seg2::Arc {
            center: p(c.0, c.1),
            radius: r,
            start,
            sweep: PI / 2.0,
        };
        let rounded = vec![
            line((r, 0.0), (w - r, 0.0)),
            corner((w - r, r), -PI / 2.0),
            line((w, r), (w, h - r)),
            corner((w - r, h - r), 0.0),
            line((w - r, h), (r, h)),
            corner((r, h - r), PI / 2.0),
            line((0.0, h - r), (0.0, r)),
            corner((r, r), PI),
        ];
        let square = poly(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]);
        for flip in [false, true] {
            let secs = if flip {
                [at(0.0, rounded.clone()), at(20.0, square.clone())]
            } else {
                [at(0.0, square.clone()), at(20.0, rounded.clone())]
            };
            let m = match_loft_sections(&secs, 100).unwrap();
            sound(&m);
            assert!(m.iter().all(|s| s.segs.len() == 12));
            let (sq, ro) = if flip { (&m[1], &m[0]) } else { (&m[0], &m[1]) };
            for (x, y, cx, cy) in [
                (0.0, 0.0, r, r),
                (w, 0.0, w - r, r),
                (w, h, w - r, h - r),
                (0.0, h, r, h - r),
            ] {
                let k = starts(sq).iter().position(|q| near(*q, (x, y))).unwrap();
                let (c, diagonal) = (p(cx, cy), p(x - cx, y - cy));
                let d = starts(ro)[k] - c;
                assert!(
                    (len(d) - r).abs() < 1e-9
                        && dot(d, diagonal) / (len(d) * len(diagonal))
                            > det::cos(10f64.to_radians()),
                    "corner ({x}, {y}) runs to {:?}",
                    starts(ro)[k]
                );
            }
        }
    }

    /// A circle between two squares: it splits at the squares' corner directions (four arcs) and
    /// starts at the one the squares' first corner points to.
    #[test]
    fn a_circle_between_two_sections_splits_at_their_corners() {
        let square = poly(&[(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)]);
        let circle = vec![Seg2::Arc {
            center: Vec2::ZERO,
            radius: 10.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }];
        let m = match_loft_sections(
            &[at(0.0, square.clone()), at(20.0, circle), at(40.0, square)],
            100,
        )
        .unwrap();
        sound(&m);
        let counts: Vec<usize> = m.iter().map(|s| s.segs.len()).collect();
        assert_eq!(counts, [4, 4, 4]);
        for (q, c) in starts(&m[0]).iter().zip(starts(&m[1])) {
            assert!(
                dist(*q * (1.0 / len(*q)) * 10.0, c) < 1e-9,
                "{q:?} runs to {c:?}"
            );
        }
        assert!(m[1].from.iter().all(|f| f == &[0]));
    }

    /// A small triangle lofted to a circle far from its sketch's origin matches as it does at the
    /// origin. The loop's area and centre were summed about the origin, whose terms are the
    /// distance squared (and cubed): their rounding moved the centre the circle's breaks are
    /// read from, so the breaks turned (by a third of a turn at 100 m), and at 10 km the match
    /// was refused.
    #[test]
    fn a_small_section_far_from_the_origin_matches_as_at_the_origin() {
        let tri = |o: Vec2| {
            let at = |x: f64, y: f64| (o.x + x, o.y + y);
            poly(&[at(-0.2, -0.06), at(0.24, -0.1), at(0.02, 0.2)])
        };
        let circle = |o: Vec2| {
            vec![Seg2::Arc {
                center: o,
                radius: 0.15,
                start: 0.3,
                sweep: 2.0 * PI,
            }]
        };
        let run = |o: Vec2| {
            match_loft_sections(&[at(0.0, tri(o)), at(1.0, circle(o))], 100).map(|m| {
                m.iter()
                    .map(|s| starts(s).iter().map(|q| *q - o).collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            })
        };
        let near = run(Vec2::ZERO).unwrap();
        for far in [1e3, 1e5, 1e6, 1e7] {
            let got = run(p(far, -0.7 * far));
            let Ok(got) = got else {
                panic!("{far} mm away: refused {got:?}");
            };
            assert_eq!(
                got.iter().map(Vec::len).collect::<Vec<_>>(),
                near.iter().map(Vec::len).collect::<Vec<_>>(),
                "{far} mm away"
            );
            let drift = near
                .iter()
                .flatten()
                .zip(got.iter().flatten())
                .map(|(a, b)| dist(*a, *b))
                .fold(0.0, f64::max);
            assert!(drift < 1e-6, "{far} mm away: a vertex moved by {drift}");
        }
    }

    /// A segment of no length (a corner drawn twice) has no vertex of its own: the loft pairs the
    /// rest, and the piece before it runs over it.
    #[test]
    fn a_segment_of_no_length_is_left_out() {
        let mut twice = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
        twice.insert(1, line((40.0, 0.0), (40.0, 0.0)));
        let plain = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
        for secs in [
            [at(0.0, twice.clone()), at(10.0, plain.clone())],
            [at(0.0, plain.clone()), at(10.0, twice.clone())],
        ] {
            let m = match_loft_sections(&secs, 100).unwrap();
            sound(&m);
            assert_eq!((m[0].segs.len(), m[1].segs.len()), (4, 4));
            let with = if secs[0].segs.len() == 5 {
                &m[0]
            } else {
                &m[1]
            };
            assert!(with.from.iter().any(|f| f == &[0, 1]), "{:?}", with.from);
            for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
                assert!(dist(*a, b) < 1e-9, "{a:?} runs to {b:?}");
            }
        }
    }

    /// A section with no area (a slit, there and back along one line) still pairs.
    #[test]
    fn a_section_with_no_area_pairs() {
        let slit = vec![
            line((-10.0, 0.0), (10.0, 0.0)),
            line((10.0, 0.0), (-10.0, 0.0)),
        ];
        let square = poly(&[(-10.0, -5.0), (10.0, -5.0), (10.0, 5.0), (-10.0, 5.0)]);
        let m = match_loft_sections(&[at(0.0, slit), at(10.0, square)], 100).unwrap();
        sound(&m);
        assert_eq!(m[0].segs.len(), m[1].segs.len());
    }

    /// Two lone vertices that land past the end of one segment of the other loop (two vertices a
    /// tenth of a nanometre before a corner) are cut apart along it, in order, not refused: to
    /// [`MIN_EDGE`] apart and from the corner, so the other loop gets no edge shorter than that.
    #[test]
    fn lone_vertices_landing_on_one_point_are_spread_apart() {
        let close = poly(&[
            (0.0, 0.0),
            (40.0 - 2e-10, 0.0),
            (40.0 - 1e-10, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let plain = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
        let m = match_loft_sections(&[at(0.0, close), at(10.0, plain)], 100).unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (6, 6));
        for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
            assert!(dist(*a, b) < 2.0 * MIN_EDGE + 1e-9, "{a:?} runs to {b:?}");
        }
        let shortest = m[1].segs.iter().map(length).fold(f64::INFINITY, f64::min);
        assert!(
            shortest >= MIN_EDGE * (1.0 - 1e-9),
            "shortest edge {shortest}"
        );
    }

    /// The regular `n`-gon of radius `r` about the origin, its first vertex on +x.
    fn gon(n: usize, r: f64) -> Vec<Seg2> {
        let pts: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let q = from_angle(k as f64 * std::f64::consts::TAU / n as f64) * r;
                (q.x, q.y)
            })
            .collect();
        poly(&pts)
    }

    /// Sections whose grid would be past [`MAX_CELLS`] are paired through a band of it, not
    /// refused: two 5000-gons pair vertex for vertex, and a 3000-gon lofted to a 5000-gon of the
    /// same radius runs each vertex to the point of the other in about its direction.
    #[test]
    fn sections_too_large_for_the_whole_grid_are_paired_in_a_band() {
        let m = match_loft_sections(
            &[at(0.0, gon(5000, 10.0)), at(10.0, gon(5000, 20.0))],
            20_000,
        )
        .unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (5000, 5000));
        for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
            assert!(dist(*a * 2.0, b) < 1e-9, "{a:?} runs to {b:?}");
        }
        let m = match_loft_sections(
            &[at(0.0, gon(3000, 10.0)), at(10.0, gon(5000, 10.0))],
            20_000,
        )
        .unwrap();
        sound(&m);
        assert_eq!(m[0].segs.len(), m[1].segs.len());
        for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
            let turn = (angle(b) - angle(*a)).rem_euclid(2.0 * PI);
            assert!(
                turn.min(2.0 * PI - turn) < 2.0 * PI / 3000.0,
                "{a:?} runs to {b:?}"
            );
        }
        // Past the caller's bound, refused.
        assert!(
            match_loft_sections(&[at(0.0, gon(3000, 10.0)), at(10.0, gon(5000, 10.0))], 4000)
                .is_err()
        );
    }

    /// The 40 x 20 rectangle in 5000 segments, `split` of them along its bottom side or along its
    /// top side.
    fn split_rectangle(top: bool, split: usize) -> Vec<Seg2> {
        let mut pts = vec![(0.0, 0.0)];
        let along = |k: usize| 40.0 * k as f64 / split as f64;
        if top {
            pts.extend([(40.0, 0.0), (40.0, 20.0)]);
            pts.extend((1..split).map(|k| (40.0 - along(k), 20.0)));
            pts.push((0.0, 20.0));
        } else {
            pts.extend((1..split).map(|k| (along(k), 0.0)));
            pts.extend([(40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
        }
        poly(&pts)
    }

    /// Two 5000-segment rectangles past [`MAX_CELLS`], one split along its bottom and the other
    /// along its top, pair all four corners: their vertex numbers differ by about 5000 at two of
    /// them, which no one turn of the numbering (lofts before the pairing) can line up.
    #[test]
    fn corners_pair_in_sections_too_large_for_the_whole_grid() {
        let (a, b) = (split_rectangle(false, 4997), split_rectangle(true, 4997));
        assert_eq!((a.len(), b.len()), (5000, 5000));
        let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 20_000).unwrap();
        sound(&m);
        assert_eq!(m[0].segs.len(), m[1].segs.len());
        for c in [p(0.0, 0.0), p(40.0, 0.0), p(40.0, 20.0), p(0.0, 20.0)] {
            let k = starts(&m[0])
                .iter()
                .position(|q| dist(*q, c) < 1e-12)
                .unwrap();
            assert!(
                dist(starts(&m[1])[k], c) < 1e-9,
                "{c:?} runs to {:?}",
                starts(&m[1])[k]
            );
        }
    }

    /// The `w` x `h` rectangle from (0, 0), its bottom, right, top and left sides each cut into
    /// `cuts` equal segments.
    fn cut_rectangle(w: f64, h: f64, cuts: [usize; 4]) -> Vec<Seg2> {
        let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
        let mut pts = Vec::new();
        for (k, &c) in cuts.iter().enumerate() {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            for q in 0..c {
                let t = q as f64 / c as f64;
                pts.push((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
        }
        poly(&pts)
    }

    /// The band past [`MAX_CELLS`] finds the least-cost walk from its start over the whole grid
    /// where that walk is far from where the shares put it: a 10 x 1 and a 1.5 x 1 rectangle in
    /// 498 and 500 segments of about equal length (their corners at 45% and 30% of their
    /// perimeters), paired through a band of a hundredth of their grid (h = 39) and moved onto
    /// the walk, cost what the walk from the same start through the whole grid costs. (The search
    /// over every start finds one 1.8% cheaper here: the band keeps its one start.)
    #[test]
    fn the_band_finds_the_whole_grids_walk_from_its_start() {
        let a = cut_rectangle(10.0, 1.0, [227, 22, 227, 22]);
        let b = cut_rectangle(1.5, 1.0, [150, 100, 150, 100]);
        let frame = |segs: &[Seg2]| Frame::new(p(1.0, 0.0), p(0.0, 1.0), segs);
        let g = Grid::new(
            Side::new(&a, &[], frame(&a)).unwrap(),
            Side::new(&b, &[], frame(&b)).unwrap(),
        );
        let banded = banded_walk(&g, true, 40_000).unwrap();
        let (m, n) = (g.a.count(), g.b.count());
        let whole = walk(&g, banded.start, &vec![0; m + 1], &vec![2 * n; m + 1]).unwrap();
        assert!(
            (banded.cost - whole.cost).abs() <= 1e-9 * whole.cost,
            "band {} whole grid {}",
            banded.cost,
            whole.cost
        );
        let every = best_walk(&g).unwrap();
        assert!(every.cost <= banded.cost);
    }

    /// A square lofted to a diamond (a square turned 45 degrees, its corners on the axes) with a
    /// vertex in the middle of each side, where the square's corners point: each corner of the
    /// square runs straight up to the vertex in its direction, as lofts did before the pairing,
    /// not to a corner of the diamond (a turn of 45 degrees).
    #[test]
    fn a_square_to_a_diamond_runs_its_corners_straight_up() {
        let r = std::f64::consts::SQRT_2;
        let h = r / 2.0;
        let square = poly(&[(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)]);
        let diamond = poly(&[
            (r, 0.0),
            (h, h),
            (0.0, r),
            (-h, h),
            (-r, 0.0),
            (-h, -h),
            (0.0, -r),
            (h, -h),
        ]);
        let m = match_loft_sections(&[at(0.0, square), at(10.0, diamond)], 100).unwrap();
        sound(&m);
        for c in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
            let q = partner(&m, c);
            assert!(near(q, (c.0 * h, c.1 * h)), "{c:?} runs to {q:?}");
        }
    }

    /// A stadium (two half circles of radius 0.5 joined by straight sides `side` long) as a
    /// polygon of `n` vertices at equal lengths along it.
    fn stadium(side: f64, n: usize) -> Vec<Seg2> {
        let r = 0.5;
        let total = 2.0 * side + 2.0 * PI * r;
        let at_length = |d: f64| -> (f64, f64) {
            let half = side / 2.0;
            let arc = PI * r;
            if d < side {
                (-half + d, -r)
            } else if d < side + arc {
                let a = -PI / 2.0 + (d - side) / r;
                (half + r * det::cos(a), r * det::sin(a))
            } else if d < 2.0 * side + arc {
                (half - (d - side - arc), r)
            } else {
                let a = PI / 2.0 + (d - 2.0 * side - arc) / r;
                (-half + r * det::cos(a), r * det::sin(a))
            }
        };
        let pts: Vec<(f64, f64)> = (0..n)
            .map(|k| at_length(total * k as f64 / n as f64))
            .collect();
        poly(&pts)
    }

    /// Stadiums of 14 000 and of 12 000 vertices each, of different proportions (straight sides
    /// 9 against 0.5, and 30 against 0.5), past [`MAX_CELLS`]: lofts built them before the
    /// pairing, and the pairing builds them, within the kernel's 20 000 segments.
    #[test]
    fn large_stadiums_of_different_proportions_pair() {
        for (n, side) in [(14_000, 9.0), (12_000, 30.0)] {
            let m = match_loft_sections(
                &[at(0.0, stadium(side, n)), at(10.0, stadium(0.5, n))],
                20_000,
            )
            .unwrap();
            sound(&m);
            assert_eq!(m[0].segs.len(), m[1].segs.len());
            assert!(m[0].segs.len() <= 20_000, "{}", m[0].segs.len());
        }
    }

    /// A `w` x 1 rectangle whose bottom is a comb of `teeth` teeth 0.1 deep: every vertex of the
    /// comb a sharp corner.
    fn comb(w: f64, teeth: usize) -> Vec<Seg2> {
        let mut pts: Vec<(f64, f64)> = (0..2 * teeth)
            .map(|k| {
                (
                    w * k as f64 / (2 * teeth) as f64,
                    if k % 2 == 1 { -0.1 } else { 0.0 },
                )
            })
            .collect();
        pts.extend([(w, 0.0), (w, 1.0), (0.0, 1.0)]);
        poly(&pts)
    }

    /// A 10-wide and a 1.5-wide comb of 1100 teeth (2203 corners each, so even the grid of the
    /// polygons through their corners is past [`MAX_CELLS`]) pair every tooth with its tooth and
    /// the four corners of the rectangles with each other.
    #[test]
    fn combs_of_more_corners_than_the_grid_bound_pair_tooth_by_tooth() {
        let teeth = 1100;
        let (a, b) = (comb(10.0, teeth), comb(1.5, teeth));
        assert!((a.len() + 1) * (b.len() + 1) > MAX_CELLS);
        let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 20_000).unwrap();
        sound(&m);
        assert_eq!(m[0].segs.len(), m[1].segs.len());
        let tip = |w: f64, k: usize| p(w * (2 * k + 1) as f64 / (2 * teeth) as f64, -0.1);
        let pairs = (0..teeth).map(|k| (tip(10.0, k), tip(1.5, k))).chain([
            (p(10.0, 0.0), p(1.5, 0.0)),
            (p(10.0, 1.0), p(1.5, 1.0)),
            (p(0.0, 1.0), p(0.0, 1.0)),
        ]);
        for (x, y) in pairs {
            let k = starts(&m[0])
                .iter()
                .position(|q| dist(*q, x) < 1e-12)
                .unwrap();
            assert!(
                dist(starts(&m[1])[k], y) < 1e-9,
                "{x:?} runs to {:?}",
                starts(&m[1])[k]
            );
        }
    }

    /// A 10 x 1 comb of 1100 teeth and a 1.5-wide one with sides 200 high (2203 corners each):
    /// the second's teeth take a third of its length and the first's nearly all, so where the
    /// shares put the right corner and the teeth is some 1300 vertices from where they are,
    /// three times the band's half width. Moved onto the walk it finds, the band reaches them,
    /// and every tooth and corner pairs.
    #[test]
    fn combs_of_different_proportions_pair_tooth_by_tooth() {
        let teeth = 1100;
        let a = comb(10.0, teeth);
        let mut b = comb(1.5, teeth);
        let n = b.len();
        b[n - 3] = line((1.5, 0.0), (1.5, 200.0));
        b[n - 2] = line((1.5, 200.0), (0.0, 200.0));
        b[n - 1] = line((0.0, 200.0), (0.0, 0.0));
        let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 20_000).unwrap();
        sound(&m);
        assert_eq!(m[0].segs.len(), m[1].segs.len());
        let tip = |w: f64, k: usize| p(w * (2 * k + 1) as f64 / (2 * teeth) as f64, -0.1);
        let pairs = (0..teeth).map(|k| (tip(10.0, k), tip(1.5, k))).chain([
            (p(10.0, 0.0), p(1.5, 0.0)),
            (p(10.0, 1.0), p(1.5, 200.0)),
            (p(0.0, 1.0), p(0.0, 200.0)),
        ]);
        for (x, y) in pairs {
            let k = starts(&m[0])
                .iter()
                .position(|q| dist(*q, x) < 1e-12)
                .unwrap();
            assert!(
                dist(starts(&m[1])[k], y) < 1e-9,
                "{x:?} runs to {:?}",
                starts(&m[1])[k]
            );
        }
    }

    /// A half circle and the same half circle back (arcs of one centre and radius that do not go
    /// round once) is not a full circle: matched as any other loop, it stays on its half.
    #[test]
    fn a_half_circle_and_its_reverse_is_not_a_circle() {
        let back = vec![
            Seg2::Arc {
                center: p(0.0, 0.0),
                radius: 5.0,
                start: 0.0,
                sweep: PI,
            },
            Seg2::Arc {
                center: p(0.0, 0.0),
                radius: 5.0,
                start: PI,
                sweep: -PI,
            },
        ];
        assert!(!is_circle(&back));
        let whole = |k: usize| Seg2::Arc {
            center: p(0.0, 0.0),
            radius: 5.0,
            start: k as f64 * PI,
            sweep: PI,
        };
        assert!(is_circle(&[whole(0), whole(1)]));
        let m = match_loft_sections(&[at(0.0, gon(4, 10.0)), at(10.0, back)], 100).unwrap();
        for s in &m[1].segs {
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                assert!(s.point_at(t).y > -1e-9, "{:?}", s.point_at(t));
            }
        }
    }

    /// A segment whose geometry is not finite, or a plane axis that is not a unit vector, is
    /// refused.
    #[test]
    fn geometry_that_is_not_finite_is_refused() {
        let mut bad = gon(4, 10.0);
        bad[1] = line((0.0, 10.0), (f64::NAN, 0.0));
        assert!(match_loft_sections(&[at(0.0, bad), at(10.0, gon(4, 10.0))], 100).is_err());
        let mut tilted = at(10.0, gon(4, 10.0));
        tilted.x = Vec3::new(2.0, 0.0, 0.0);
        assert!(match_loft_sections(&[at(0.0, gon(4, 10.0)), tilted], 100).is_err());
    }

    /// The segments' lengths, of every matched section.
    fn lengths(m: &[MatchedSection]) -> Vec<f64> {
        m.iter().flat_map(|s| s.segs.iter().map(length)).collect()
    }

    fn refused(r: &Result<Vec<MatchedSection>>) -> bool {
        matches!(r, Err(SolidError::InvalidInput { .. }))
    }

    /// Plane axes of unit length that are not perpendicular are refused.
    #[test]
    fn plane_axes_that_are_not_perpendicular_are_refused() {
        let mut skew = at(10.0, gon(4, 10.0));
        skew.y = Vec3::new(det::sin(0.01f64), det::cos(0.01f64), 0.0);
        assert!(refused(&match_loft_sections(
            &[at(0.0, gon(4, 10.0)), skew],
            100
        )));
    }

    /// A full circle of one arc is matched by its centre, radius and angles, which are not
    /// checked on the way the other sections are: one that is not finite, or of no radius (no
    /// length), is refused.
    #[test]
    fn a_circle_that_is_not_finite_is_refused() {
        let circle = |center: Vec2, radius: f64| Seg2::Arc {
            center,
            radius,
            start: 0.0,
            sweep: 2.0 * PI,
        };
        for c in [
            circle(p(f64::NAN, 0.0), 5.0),
            circle(p(0.0, 0.0), f64::NAN),
            circle(p(0.0, 0.0), 0.0),
        ] {
            assert!(refused(&match_loft_sections(
                &[at(0.0, gon(4, 10.0)), at(10.0, vec![c])],
                100
            )));
        }
    }

    /// A circle after a 40 x 20 rectangle splits at the rectangle's corner directions, and each
    /// of its vertices runs to the corner in its direction, whether the circle's plane has the
    /// rectangle's axes or its y axis turned over (its plane facing back). Before, the corners
    /// seen from the plane facing back went round clockwise, were not taken as one turn, and the
    /// circle split at its perimeter shares instead.
    #[test]
    fn a_circle_on_a_plane_facing_back_splits_at_the_corners() {
        let rect = poly(&[(-20.0, -10.0), (20.0, -10.0), (20.0, 10.0), (-20.0, 10.0)]);
        let circle = vec![Seg2::Arc {
            center: p(0.0, 0.0),
            radius: 5.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }];
        for flip in [1.0, -1.0] {
            let c = LoftSection {
                origin: Vec3::new(0.0, 0.0, 10.0),
                x: Vec3::new(1.0, 0.0, 0.0),
                y: Vec3::new(0.0, flip, 0.0),
                segs: circle.clone(),
            };
            let m = match_loft_sections(&[at(0.0, rect.clone()), c], 100).unwrap();
            sound(&m);
            assert_eq!(m[1].segs.len(), 4);
            for (a, b) in starts(&m[0]).iter().zip(starts(&m[1])) {
                let world = p(b.x, flip * b.y);
                let (da, db) = (unit(*a).unwrap(), unit(world).unwrap());
                assert!(dist(da, db) < 1e-9, "flip {flip}: {a:?} runs to {world:?}");
            }
        }
    }

    /// The 20-edge comb of #34009, counter-clockwise from (-18, 0): a 36 x 6 bar with five teeth 4
    /// wide and 10 high on top.
    const COMB: [(f64, f64); 20] = [
        (-18.0, 0.0),
        (18.0, 0.0),
        (18.0, 16.0),
        (14.0, 16.0),
        (14.0, 6.0),
        (10.0, 6.0),
        (10.0, 16.0),
        (6.0, 16.0),
        (6.0, 6.0),
        (2.0, 6.0),
        (2.0, 16.0),
        (-2.0, 16.0),
        (-2.0, 6.0),
        (-6.0, 6.0),
        (-6.0, 16.0),
        (-10.0, 16.0),
        (-10.0, 6.0),
        (-14.0, 6.0),
        (-14.0, 16.0),
        (-18.0, 16.0),
    ];

    /// The outline of the ruled walls between two matched sections in parallel planes with the
    /// same axes, `share` of the way up, each piece as 16 chords.
    fn slice(m: &[MatchedSection], share: f64) -> Vec<Vec2> {
        m[0].segs
            .iter()
            .zip(&m[1].segs)
            .flat_map(|(a, b)| {
                (0..16).map(move |k| {
                    let t = f64::from(k) / 16.0;
                    a.point_at(t) * (1.0 - share) + b.point_at(t) * share
                })
            })
            .collect()
    }

    /// Whether two chords of the closed outline `pts` cross inside both.
    fn outline_crosses(pts: &[Vec2]) -> bool {
        let n = pts.len();
        let side = |a: Vec2, b: Vec2, c: Vec2| cross2(b - a, c - a);
        (0..n).any(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            (i + 1..n).any(|j| {
                let (c, d) = (pts[j], pts[(j + 1) % n]);
                side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
            })
        })
    }

    /// #34009: a comb lofted to a circle. Seen from its centroid (0, 89/13) the comb's vertices
    /// turn back between the teeth, so only those on its hull (its four corners and the tops of
    /// the teeth) give a direction: the circle breaks there, and the two vertices at the foot of a
    /// gap break the arc between its mouth's at their shares 10 : 4 : 10 of the way round it. The
    /// walls between them never cross: up the loft, the comb's bottom stays below its top, and
    /// along its top x only ever falls. Before, the circle broke at the shares of the whole
    /// perimeter, and the outline crossed itself from 0.565 to 0.705 of the way up. The same with
    /// the circle first, its plane facing back, and its size and place changed.
    #[test]
    fn a_comb_and_a_circle_pair_without_crossing_walls() {
        let comb = poly(&COMB);
        let centre = p(0.0, 89.0 / 13.0);
        let direction = |q: (f64, f64)| angle(p(q.0, q.1) - centre);
        for (c, radius) in [(p(0.0, 8.0), 10.0), (p(30.0, -5.0), 3.0)] {
            let circle = vec![Seg2::Arc {
                center: c,
                radius,
                start: 0.0,
                sweep: 2.0 * PI,
            }];
            let m = match_loft_sections(&[at(0.0, comb.clone()), at(40.0, circle.clone())], 100)
                .unwrap();
            sound(&m);
            assert_eq!(m[1].segs.len(), 20);
            let break_of = |q: (f64, f64)| angle(partner(&m, q) - c);
            for q in COMB.into_iter().filter(|q| q.1 != 6.0) {
                assert!(apart(break_of(q), direction(q)) < 1e-9, "{q:?}");
            }
            // The gap from x = 14 to 10.
            let (from, to) = (direction((14.0, 16.0)), direction((10.0, 16.0)));
            for (q, share) in [((14.0, 6.0), 10.0 / 24.0), ((10.0, 6.0), 14.0 / 24.0)] {
                assert!(
                    apart(break_of(q), from + (to - from) * share) < 1e-9,
                    "{q:?}"
                );
            }
            let first =
                match_loft_sections(&[at(0.0, circle.clone()), at(40.0, comb.clone())], 100)
                    .unwrap();
            for k in 1..64 {
                let share = f64::from(k) / 64.0;
                assert!(!outline_crosses(&slice(&m, share)), "{share} of the way up");
                assert!(
                    !outline_crosses(&slice(&first, share)),
                    "circle first, {share} of the way up"
                );
            }
            // The circle in a plane facing back, its y axis turned over.
            let turned = LoftSection {
                origin: Vec3::new(0.0, 0.0, 40.0),
                x: Vec3::new(1.0, 0.0, 0.0),
                y: Vec3::new(0.0, -1.0, 0.0),
                segs: vec![Seg2::Arc {
                    center: p(c.x, -c.y),
                    radius,
                    start: 0.0,
                    sweep: 2.0 * PI,
                }],
            };
            let back = match_loft_sections(&[at(0.0, comb.clone()), turned], 100).unwrap();
            for (q, (a, b)) in starts(&m[0])
                .iter()
                .zip(starts(&m[1]).into_iter().zip(starts(&back[1])))
            {
                assert!(dist(a, p(b.x, -b.y)) < 1e-9, "{q:?}: {a:?} and {b:?}");
            }
        }
    }

    /// A circle of radius 10 about (20, 15), as one arc.
    fn circle_over_a_slot() -> Vec<Seg2> {
        vec![Seg2::Arc {
            center: p(20.0, 15.0),
            radius: 10.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }]
    }

    /// Outlines whose walls to a circle pass through each other however the circle is broken stay as
    /// they were. A hook (a slot that turns back round a corner) folds a wall and is refused,
    /// whichever section is first. A T-slot folds none and is made: under its lips the outline runs
    /// back over its mouth, against the way the circle runs there, so the walls cross, by the hull
    /// too. It keeps the breaks at the shares of its perimeter, 172 round, from the first corner's
    /// direction from the centroid (20, 349 / 37) (800 less a mouth 8 by 6 at 17 up and a slot 20 by
    /// 8 at 10 up): the corners after 40 and 152 are at 40 / 172 and 152 / 172 of a turn.
    #[test]
    fn an_outline_that_crosses_its_walls_to_a_circle_however_it_pairs_stays_as_it_was() {
        let hook = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 30.0),
            (16.0, 30.0),
            (16.0, 14.0),
            (28.0, 14.0),
            (28.0, 18.0),
            (20.0, 18.0),
            (20.0, 26.0),
            (36.0, 26.0),
            (36.0, 4.0),
            (4.0, 4.0),
            (4.0, 30.0),
            (0.0, 30.0),
        ];
        let t_slot = [
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (24.0, 20.0),
            (24.0, 14.0),
            (30.0, 14.0),
            (30.0, 6.0),
            (10.0, 6.0),
            (10.0, 14.0),
            (16.0, 14.0),
            (16.0, 20.0),
            (0.0, 20.0),
        ];
        let circle = circle_over_a_slot();
        for given in [
            [at(0.0, poly(&hook)), at(40.0, circle.clone())],
            [at(0.0, circle.clone()), at(40.0, poly(&hook))],
        ] {
            let said = match_loft_sections(&given, 100).unwrap_err().to_string();
            assert!(said.contains("fold through themselves"), "{said}");
        }
        let given = [at(0.0, poly(&t_slot)), at(40.0, circle)];
        let m = match_loft_sections(&given, 100).unwrap();
        let first = angle(p(-20.0, -349.0 / 37.0));
        for (q, round) in [((0.0, 0.0), 0.0), ((40.0, 0.0), 40.0), ((0.0, 20.0), 152.0)] {
            let on = angle(partner(&m, q) - p(20.0, 15.0));
            assert!(apart(on, first + 2.0 * PI * round / 172.0) < 1e-9, "{q:?}");
        }
    }

    /// A dovetail slot is wider at its floor than at its mouth, and still pairs with a circle
    /// without crossing walls, by its hull: its mouth's corners (24, 20) and (16, 20) run to the
    /// circle in their directions from its centroid. The shares of the perimeter folded a wall.
    /// The centroid: the 40 x 20 block (area 800, middle 10 up) without the slot (14 high, 20
    /// wide at 6 and 8 at 20: area 196, its middle 6 + 14 (20 + 2 * 8) / (3 * 28) = 12 up), so
    /// (8000 - 2352) / 604 up.
    #[test]
    fn a_dovetail_and_a_circle_pair_by_the_hull() {
        let dovetail = poly(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (24.0, 20.0),
            (30.0, 6.0),
            (10.0, 6.0),
            (16.0, 20.0),
            (0.0, 20.0),
        ]);
        let given = [at(0.0, dovetail), at(40.0, circle_over_a_slot())];
        let m = match_loft_sections(&given, 100).unwrap();
        sound(&m);
        let centre = p(20.0, 5648.0 / 604.0);
        for q in [(24.0, 20.0), (16.0, 20.0)] {
            let on = angle(partner(&m, q) - p(20.0, 15.0));
            assert!(apart(on, angle(p(q.0, q.1) - centre)) < 1e-9, "{q:?}");
        }
        for k in 1..64 {
            let share = f64::from(k) / 64.0;
            assert!(!outline_crosses(&slice(&m, share)), "{share} of the way up");
        }
    }

    /// An outline whose corners turn back and whose walls stay apart by the shares of its
    /// perimeter keeps that pairing: a block with a stepped slot, 184 round, whose centroid is
    /// (20, 87.4 / 7) (1200 less 24 x 8 at 26 up and 12 x 14 at 15 up). Its corner after 40 of the
    /// 184 is 40 / 184 of a turn on from the first.
    #[test]
    fn an_outline_whose_walls_stay_apart_keeps_its_pairing_with_a_circle() {
        let stepped = poly(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 30.0),
            (32.0, 30.0),
            (32.0, 22.0),
            (26.0, 22.0),
            (26.0, 8.0),
            (14.0, 8.0),
            (14.0, 22.0),
            (8.0, 22.0),
            (8.0, 30.0),
            (0.0, 30.0),
        ]);
        let given = [at(0.0, stepped), at(40.0, circle_over_a_slot())];
        let m = match_loft_sections(&given, 100).unwrap();
        let first = angle(p(-20.0, -87.4 / 7.0));
        for (q, round) in [((0.0, 0.0), 0.0), ((40.0, 0.0), 40.0), ((0.0, 30.0), 154.0)] {
            let on = angle(partner(&m, q) - p(20.0, 15.0));
            assert!(apart(on, first + 2.0 * PI * round / 184.0) < 1e-9, "{q:?}");
        }
    }

    /// The full ellipse about `c` with the half axes `u` and `v`, `v` a quarter turn on from `u`, as
    /// a sketch gives it: four quarters of one drawn curve.
    fn ellipse_quarters(c: Vec2, u: Vec2, v: Vec2) -> Vec<Seg2> {
        let ends = [u, v, u * -1.0, v * -1.0];
        (0..4)
            .map(|k| {
                let (a, b) = (ends[k], ends[(k + 1) % 4]);
                Seg2::Conic {
                    a: c + a,
                    apex: c + a + b,
                    b: c + b,
                    w: 0.5f64.sqrt(),
                }
            })
            .collect()
    }

    /// Whether the walls between two matched sections, joined as the skin joins their runs
    /// ([`folds::RunParams`]), cross at a height a 64th apart: each run as 48 chords.
    fn runs_cross(m: &[MatchedSection]) -> bool {
        let joins = &m[0].joins;
        let runs = joins.iter().filter(|j| !**j).count();
        let side = |s: &MatchedSection| -> Vec<Vec2> {
            let params = folds::RunParams::new(&s.segs, |i| !joins[i]).unwrap();
            (0..runs)
                .flat_map(|r| (0..48).map(move |k| (r, f64::from(k) / 48.0)))
                .map(|(r, u)| params.at(r, u).unwrap().0)
                .collect()
        };
        let (a, b) = (side(&m[0]), side(&m[1]));
        (1..64).any(|k| {
            let share = f64::from(k) / 64.0;
            let up: Vec<Vec2> = a
                .iter()
                .zip(&b)
                .map(|(p, q)| *p * (1.0 - share) + *q * share)
                .collect();
            outline_crosses(&up)
        })
    }

    /// #39992: a comb of four teeth lofted to an ellipse. Each corner on the comb's hull is joined
    /// to the point of the ellipse that lies from its centre as the corner lies from the comb's
    /// centroid, and no walls cross. Before, the ellipse was cut at the shares of the comb's whole
    /// perimeter, and they did. Also with the ellipse first, on a long ellipse turned and off to
    /// the side, and drawn the other way round.
    #[test]
    fn a_comb_and_an_ellipse_pair_without_crossing_walls() {
        let comb = [
            (0.0, 0.0),
            (28.0, 0.0),
            (28.0, 16.0),
            (24.0, 16.0),
            (24.0, 6.0),
            (20.0, 6.0),
            (20.0, 16.0),
            (16.0, 16.0),
            (16.0, 6.0),
            (12.0, 6.0),
            (12.0, 16.0),
            (8.0, 16.0),
            (8.0, 6.0),
            (4.0, 6.0),
            (4.0, 16.0),
            (0.0, 16.0),
        ];
        // The bar 28 x 6, its middle 3 up, and four teeth 4 x 10, theirs 11 up.
        let centre = p(14.0, (168.0 * 3.0 + 160.0 * 11.0) / 328.0);
        let long = (from_angle(0.5) * 20.0, from_angle(0.5 + 0.5 * PI) * 5.0);
        let given_joins = [vec![false; 16], vec![true; 4]];
        for (c, u, v) in [
            (p(14.0, 8.0), p(10.0, 0.0), p(0.0, 9.0)),
            (p(14.0, 8.0), p(0.0, 9.0), p(10.0, 0.0)),
            (p(-30.0, 25.0), long.0, long.1),
        ] {
            let (outline, round) = (poly(&comb), ellipse_quarters(c, u, v));
            let given = [at(0.0, outline.clone()), at(40.0, round.clone())];
            let m = match_loft_section_runs(&given, &given_joins, &[], &[], 100).unwrap();
            sound(&m.sections);
            assert!(!runs_cross(&m.sections), "{c:?}");
            // The pairs were found, not given.
            assert_eq!(m.shown.len(), 16);
            assert!(m.shown.iter().all(|s| s.connector.is_none()));
            for q in [(0.0, 0.0), (28.0, 0.0), (28.0, 16.0), (0.0, 16.0)] {
                let on = angle(partner(&m.sections, q) - c);
                let want = angle(p(q.0, q.1) - centre);
                assert!(apart(on, want) < 1e-6, "{q:?}: {on} for {want}");
            }
            let turned = [at(0.0, round), at(40.0, outline)];
            let joins = [given_joins[1].clone(), given_joins[0].clone()];
            let back = match_loft_section_runs(&turned, &joins, &[], &[], 100).unwrap();
            assert!(!runs_cross(&back.sections), "the ellipse first, {c:?}");
        }
    }

    /// A comb with one inner corner rounded, to a long flat ellipse. The skin gives the pieces beside
    /// the rounding a parameter of their own there, and its walls stay apart: the surfaces 0.72.0
    /// made cross at none of 60 heights round the one where the pieces' own parameters make them
    /// cross. The hull does not help, so the loft is made as it was, not refused.
    #[test]
    fn a_rounded_comb_that_only_seems_to_cross_an_ellipse_is_kept() {
        let corners = [
            (0.0, 0.0),
            (26.2, 0.0),
            (26.2, 11.3),
            (20.2, 11.3),
            (20.2, 7.2),
            (16.0, 7.2),
            (16.0, 23.3),
            (10.1, 23.3),
            (10.1, 7.2),
            (5.1, 7.2),
            (4.4, 7.9),
            (4.4, 18.9),
            (0.0, 18.9),
        ];
        let mut comb = poly(&corners);
        // Inside the corner (4.4, 7.2), radius 0.7: from below its centre to the left of it.
        comb[9] = Seg2::Arc {
            center: p(5.1, 7.9),
            radius: 0.7,
            start: -0.5 * PI,
            sweep: -0.5 * PI,
        };
        let round = ellipse_quarters(p(11.5, 7.4), p(15.0, 0.0), p(0.0, 1.0));
        let given = [at(0.0, comb), at(40.0, round)];
        let joins = [vec![false; 13], vec![true; 4]];
        let m = match_loft_section_runs(&given, &joins, &[], &[], 100).unwrap();
        sound(&m.sections);
    }

    /// A T-slot's walls to an ellipse cross however it is paired: it is made as it was (no wall
    /// folds), its corners on the ellipse at their shares of the 172 round it. A rectangle to a long
    /// ellipse, whose walls stay apart, keeps the pairing it had: its corners at their shares of the
    /// length round from the first, 40 : 10 : 40 : 10, so opposite corners run to opposite points.
    #[test]
    fn a_t_slot_and_a_rectangle_keep_their_pairing_with_an_ellipse() {
        let round = ellipse_quarters(p(20.0, 9.0), p(12.0, 0.0), p(0.0, 5.0));
        let t_slot = poly(&[
            (0.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (24.0, 20.0),
            (24.0, 14.0),
            (30.0, 14.0),
            (30.0, 6.0),
            (10.0, 6.0),
            (10.0, 14.0),
            (16.0, 14.0),
            (16.0, 20.0),
            (0.0, 20.0),
        ]);
        let of_one = vec![true; 4];
        let given = [at(0.0, t_slot), at(40.0, round.clone())];
        let joins = [vec![false; 12], of_one.clone()];
        let m = match_loft_section_runs(&given, &joins, &[], &[], 100).unwrap();
        sound(&m.sections);
        // The ellipse's length from the first corner's point to another's, as a share of all.
        let vertex = |q: (f64, f64)| starts(&m.sections[0]).iter().position(|v| near(*v, q));
        let first = vertex((0.0, 0.0)).unwrap();
        let cut = &m.sections[1].segs;
        let whole: f64 = cut.iter().map(length).sum();
        for (q, share) in [((40.0, 0.0), 40.0 / 172.0), ((0.0, 20.0), 152.0 / 172.0)] {
            let count = (vertex(q).unwrap() + cut.len() - first) % cut.len();
            let to: f64 = (0..count)
                .map(|k| length(&cut[(first + k) % cut.len()]))
                .sum();
            assert!((to / whole - share).abs() < 1e-6, "{q:?}: {}", to / whole);
        }
        let rectangle = poly(&[(0.0, 4.0), (40.0, 4.0), (40.0, 14.0), (0.0, 14.0)]);
        let given = [at(0.0, rectangle), at(40.0, round)];
        let joins = [vec![false; 4], of_one];
        let m = match_loft_section_runs(&given, &joins, &[], &[], 100).unwrap();
        let on = |q: (f64, f64)| partner(&m.sections, q) - p(20.0, 9.0);
        for (q, other) in [((0.0, 4.0), (40.0, 14.0)), ((40.0, 4.0), (0.0, 14.0))] {
            assert!(len(on(q) + on(other)) < 1e-6, "{q:?}");
        }
        assert!(!runs_cross(&m.sections));
    }

    /// A connector on a comb and a circle turns the breaks the comb gives the circle, and nothing
    /// else: from the comb's corner (18, 0) to the circle 10 degrees on from that corner's own break,
    /// every break is 10 degrees on.
    #[test]
    fn a_connector_turns_the_breaks_a_comb_gives_a_circle() {
        let circle = vec![Seg2::Arc {
            center: p(0.0, 8.0),
            radius: 10.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }];
        let given = [at(0.0, poly(&COMB)), at(40.0, circle)];
        let plain = match_loft_sections(&given, 100).unwrap();
        let about = |q: Vec2| angle(q - p(0.0, 8.0));
        let turn = 10f64.to_radians();
        let on = (about(partner(&plain, (18.0, 0.0))) + turn).rem_euclid(2.0 * PI) / (2.0 * PI);
        let point = |piece, fraction| SectionPoint { piece, fraction };
        let connectors = [vec![point(1, 0.0), point(0, on)]];
        let m = match_loft_section_runs(&given, &[], &connectors, &[], 100)
            .unwrap()
            .sections;
        for q in COMB {
            let (was, is) = (about(partner(&plain, q)), about(partner(&m, q)));
            assert!(apart(is, was + turn) < 1e-9, "{q:?}: {was} to {is}");
        }
    }

    /// A lone vertex lands at its share of the length between two pairs, also on a curve whose
    /// length is not proportional to its parameter: a cubic along the x axis from (0, 0) to
    /// (40, 0) with its first three control points together, so its length from the start to a
    /// point is that point's x, and half its length is at x = 20 (its parameter 0.5 is at x = 5).
    #[test]
    fn a_lone_vertex_lands_at_its_share_of_a_curves_length() {
        let a = vec![
            Seg2::Cubic {
                p0: p(0.0, 0.0),
                p1: p(0.0, 0.0),
                p2: p(0.0, 0.0),
                p3: p(40.0, 0.0),
            },
            line((40.0, 0.0), (40.0, 20.0)),
            line((40.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ];
        let b = poly(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 100).unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (5, 5));
        let k = starts(&m[1])
            .iter()
            .position(|q| dist(*q, p(20.0, 0.0)) < 1e-12)
            .unwrap();
        let q = starts(&m[0])[k];
        assert!(
            q.y.abs() < 1e-12 && (q.x - 20.0).abs() < 1e-9,
            "(20, 0) runs to {q:?}"
        );
    }

    /// A cut carried to an earlier section lands at the same share of its segment's length, not
    /// at the same parameter (a review on #16943). Three 40 x 20 rectangles: the first's bottom the cubic
    /// above (its length from the start to a point is the point's x), the second's a line, the
    /// third's bottom in two halves. The first pairing needs no cuts; the second cuts the line at
    /// 0.5, which before cut the cubic at its parameter 0.5, x = 5. Every section's vertex is now
    /// at (20, 0).
    #[test]
    fn a_cut_carried_to_an_earlier_section_lands_at_its_share_of_the_length() {
        let cubic = vec![
            Seg2::Cubic {
                p0: p(0.0, 0.0),
                p1: p(0.0, 0.0),
                p2: p(0.0, 0.0),
                p3: p(40.0, 0.0),
            },
            line((40.0, 0.0), (40.0, 20.0)),
            line((40.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ];
        let plain = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
        let halves = poly(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let m =
            match_loft_sections(&[at(0.0, cubic), at(10.0, plain), at(20.0, halves)], 100).unwrap();
        sound(&m);
        let k = starts(&m[2])
            .iter()
            .position(|q| dist(*q, p(20.0, 0.0)) < 1e-12)
            .unwrap();
        for (i, s) in m.iter().enumerate() {
            assert_eq!(s.segs.len(), 5, "section {i}");
            let q = starts(s)[k];
            assert!(
                q.y.abs() < 1e-12 && (q.x - 20.0).abs() < 1e-9,
                "section {i}: (20, 0) runs to {q:?}"
            );
        }
    }

    /// Where a curve's derivative is zero at an end (control points repeated there), its tangent
    /// there is the limit, towards the first control point apart (a review on #16943), not the chord: the
    /// cubic (0, 0), (0, 0), (0, 10), (10, 10) leaves along +y (the chord is the diagonal), and
    /// (0, 0), (10, 0), (10, 10), (10, 10) arrives along +y.
    #[test]
    fn a_curve_with_repeated_end_control_points_has_its_limiting_tangent() {
        let leaving = Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(0.0, 0.0),
            p2: p(0.0, 10.0),
            p3: p(10.0, 10.0),
        };
        let t = tangent(&leaving, 0.0);
        assert!(dist(t, p(0.0, 1.0)) < 1e-12, "{t:?}");
        let arriving = Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(10.0, 0.0),
            p2: p(10.0, 10.0),
            p3: p(10.0, 10.0),
        };
        let t = tangent(&arriving, 1.0);
        assert!(dist(t, p(0.0, 1.0)) < 1e-12, "{t:?}");
        // All four together: no direction but the chord's, none, so +x.
        let point = Seg2::Cubic {
            p0: p(1.0, 1.0),
            p1: p(1.0, 1.0),
            p2: p(1.0, 1.0),
            p3: p(1.0, 1.0),
        };
        assert_eq!(tangent(&point, 0.0), p(1.0, 0.0));
    }

    /// Three 40 x 20 rectangles whose first has the bottom `bottom` from (0, 0) to (40, 0), the
    /// second a line and the third its bottom in two halves: the vertex (20, 0) of the third
    /// section is carried through the second's line, cut at 0.5, to the first's `bottom`, and
    /// lands at half its length (where the pairing of a line beside a curve puts a vertex left
    /// alone), not at its parameter 0.5.
    fn carried_cut_lands_at_half_the_length(bottom: Seg2) {
        let first = vec![
            bottom,
            line((40.0, 0.0), (40.0, 20.0)),
            line((40.0, 20.0), (0.0, 20.0)),
            line((0.0, 20.0), (0.0, 0.0)),
        ];
        let plain = poly(&[(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)]);
        let halves = poly(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let m =
            match_loft_sections(&[at(0.0, first), at(10.0, plain), at(20.0, halves)], 100).unwrap();
        sound(&m);
        let k = starts(&m[2])
            .iter()
            .position(|q| dist(*q, p(20.0, 0.0)) < 1e-12)
            .unwrap();
        for (i, s) in m.iter().enumerate() {
            assert_eq!(s.segs.len(), 5, "section {i}");
        }
        let (before, after) = (&m[0].segs[(k + 4) % 5], &m[0].segs[k]);
        assert!(
            dist(before.start(), p(0.0, 0.0)) < 1e-12 && dist(after.end(), p(40.0, 0.0)) < 1e-12
        );
        let whole = length(&bottom);
        let share = length(before) / whole;
        assert!(
            (share - 0.5).abs() < 1e-9,
            "the carried vertex is at {share} of the length, at {:?}",
            after.start()
        );
        assert!((length(before) + length(after) - whole).abs() < 1e-9 * whole);
        let at_half = bottom.point_at(0.5);
        assert!(
            dist(after.start(), at_half) > 1e-3,
            "the case cannot tell a share of length from a parameter"
        );
    }

    /// [`carried_cut_lands_at_half_the_length`] on a cubic whose length is not proportional to its
    /// parameter, with no control points repeated.
    #[test]
    fn a_cut_carried_to_a_cubic_lands_at_its_share_of_the_length() {
        carried_cut_lands_at_half_the_length(Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(5.0, -8.0),
            p2: p(12.0, -3.0),
            p3: p(40.0, 0.0),
        });
    }

    /// [`carried_cut_lands_at_half_the_length`] on a conic (a rational quadratic, apex off centre).
    #[test]
    fn a_cut_carried_to_a_conic_lands_at_its_share_of_the_length() {
        carried_cut_lands_at_half_the_length(Seg2::Conic {
            a: p(0.0, 0.0),
            apex: p(8.0, -10.0),
            b: p(40.0, 0.0),
            w: 2.0,
        });
    }

    /// A [`Seg2::Bezier`] whose first two control points coincide leaves towards the first one
    /// apart (the review), not along the chord, and one whose last two coincide arrives from the
    /// last one apart. The unused tail after `p[n]` is filled with a far point it must not reach.
    #[test]
    fn a_bezier_with_repeated_end_control_points_has_its_limiting_tangent() {
        let bezier = |q: &[(f64, f64)]| {
            let mut c = [p(99.0, -99.0); crate::prism::profile::MAX_BEZIER_CTRL];
            for (i, &(x, y)) in q.iter().enumerate() {
                c[i] = p(x, y);
            }
            Seg2::Bezier {
                n: (q.len() - 1) as u8,
                p: c,
            }
        };
        let leaving = bezier(&[
            (0.0, 0.0),
            (0.0, 0.0),
            (0.0, 10.0),
            (10.0, 10.0),
            (20.0, 10.0),
        ]);
        let t = tangent(&leaving, 0.0);
        assert!(dist(t, p(0.0, 1.0)) < 1e-12, "{t:?}");
        let arriving = bezier(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (10.0, 10.0)]);
        let t = tangent(&arriving, 1.0);
        assert!(dist(t, p(0.0, 1.0)) < 1e-12, "{t:?}");
    }

    /// Two cuts of one conic land on the conic at their own parameters: the conic from (0, 0)
    /// through the apex (1, 2) to (2, 0) of weight 7 is at (1, 7/4) at 0.5 and at
    /// (15/13, 21/13) at 0.75. Before, the second cut was taken on the first cut's remaining
    /// piece with its end weights scaled to one, whose parameter is not the conic's moved
    /// linearly, and landed at (1.25, 35/24).
    #[test]
    fn two_cuts_of_one_conic_land_at_their_parameters() {
        let t = Traced {
            segs: vec![Seg2::Conic {
                a: p(0.0, 0.0),
                apex: p(1.0, 2.0),
                b: p(2.0, 0.0),
                w: 7.0,
            }],
            from: vec![vec![0]],
            hard: Vec::new(),
            marks: Vec::new(),
        };
        let c = t.cut(&[vec![0.5, 0.75]], &[]).unwrap();
        assert_eq!(c.segs.len(), 3);
        assert!(dist(c.segs[1].start(), p(1.0, 1.75)) < 1e-12);
        assert!(
            dist(c.segs[2].start(), p(15.0 / 13.0, 21.0 / 13.0)) < 1e-12,
            "{:?}",
            c.segs[2].start()
        );
        assert!(dist(c.segs[2].end(), p(2.0, 0.0)) < 1e-12);
    }

    /// A vertex 8e-8 past the middle of a straight side and the tip of a V across that middle
    /// (their shares of the length between the corners differ by 2e-9) run to each other, and no
    /// matched edge is shorter than [`MIN_EDGE`].
    #[test]
    fn lone_vertices_whose_shares_nearly_agree_pair() {
        let a = poly(&[
            (0.0, 0.0),
            (20.0 + 8e-8, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let b = poly(&[
            (0.0, 0.0),
            (20.0, -10.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 100).unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (5, 5));
        assert!(
            lengths(&m).iter().all(|l| *l >= MIN_EDGE),
            "{:?}",
            lengths(&m)
        );
        let k = starts(&m[1])
            .iter()
            .position(|q| dist(*q, p(20.0, -10.0)) < 1e-12)
            .unwrap();
        assert!(dist(starts(&m[0])[k], p(20.0 + 8e-8, 0.0)) < 1e-12);
    }

    /// The share placement pairs two lone vertices whose shares of the length between two pairs
    /// differ by 2e-9 (8e-8 along the 40-long sides), whatever the walk left them as: left apart,
    /// each lands about 8e-8 from the other, an edge that short on both loops.
    #[test]
    fn the_share_placement_pairs_lone_vertices_closer_than_an_edge() {
        let a = poly(&[
            (0.0, 0.0),
            (20.0 + 8e-8, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let b = poly(&[
            (0.0, 0.0),
            (20.0, 0.0),
            (40.0, 0.0),
            (40.0, 20.0),
            (0.0, 20.0),
        ]);
        let frame = |segs: &[Seg2]| Frame::new(p(1.0, 0.0), p(0.0, 1.0), segs);
        let g = Grid::new(
            Side::new(&a, &[], frame(&a)).unwrap(),
            Side::new(&b, &[], frame(&b)).unwrap(),
        );
        let v = Place::Vertex;
        let events = [
            (v(0), v(0)),
            (v(1), Place::On(1, 0.5)),
            (Place::On(0, 0.5), v(1)),
            (v(2), v(2)),
            (v(3), v(3)),
            (v(4), v(4)),
        ];
        let out = by_share(&g, &events, &[0, 3, 4, 5]).unwrap();
        assert!(out.contains(&(v(1), v(1))), "{out:?}");
        assert_eq!(out.len(), 5);
    }

    /// A lone vertex 0.004 from a corner of a 4000-long side lands 4e-6 from the corner of the
    /// 4-long side it pairs with: it is moved to [`MIN_EDGE`] from the corner, so no matched edge
    /// is shorter than that where the sections have none.
    #[test]
    fn a_lone_vertex_landing_beside_a_corner_keeps_an_edge_away() {
        let a = poly(&[
            (0.0, 0.0),
            (0.004, 0.0),
            (4000.0, 0.0),
            (4000.0, 20.0),
            (0.0, 20.0),
        ]);
        let b = poly(&[(0.0, 0.0), (4.0, 0.0), (4.0, 20.0), (0.0, 20.0)]);
        let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 100).unwrap();
        sound(&m);
        assert_eq!((m[0].segs.len(), m[1].segs.len()), (5, 5));
        let shortest = lengths(&m).into_iter().fold(f64::INFINITY, f64::min);
        assert!(
            shortest >= MIN_EDGE * (1.0 - 1e-9),
            "shortest edge {shortest}"
        );
    }

    /// `max_segments` bounds every section: the first one on its own, and circles. The refusal
    /// is a size refusal ([`too_large`]), which a caller can build another way.
    #[test]
    fn max_segments_bounds_every_section() {
        let past = |r: &Result<Vec<MatchedSection>>| matches!(r, Err(e) if too_large(e));
        assert!(past(&match_loft_sections(&[at(0.0, gon(5, 10.0))], 3)));
        let quarters: Vec<Seg2> = (0..4u8)
            .map(|k| Seg2::Arc {
                center: p(0.0, 0.0),
                radius: 5.0,
                start: f64::from(k) * PI / 2.0,
                sweep: PI / 2.0,
            })
            .collect();
        assert!(past(&match_loft_sections(
            &[at(0.0, quarters.clone()), at(10.0, quarters)],
            3
        )));
        // Sections refused for what they are, not their size, are not size refusals.
        let r = match_loft_sections(&[at(0.0, gon(4, 10.0)), at(10.0, Vec::new())], 100);
        assert!(refused(&r) && !past(&r));
    }

    /// Plane axes are refused by how far they move the section's points: skew (the cosine
    /// between them, or a length's distance from one) times the section's extent past the zone
    /// tolerance (1e-5). A 1000 mm square takes axes within 1e-8 of a frame and no further; a
    /// 0.01 mm square takes axes off by 1e-3. A fixed bound on the skew alone (1e-6, as before)
    /// accepted the large square's points moved by 1e-3 and refused the small one's moved by
    /// 1e-8.
    #[test]
    fn plane_axes_are_refused_by_how_far_they_move_the_points() {
        // Skew `s` in the y axis's length, or in the angle between the axes.
        let long = |z: f64, r: f64, s: f64| {
            let mut a = at(z, gon(4, r));
            a.y = Vec3::new(0.0, 1.0 + s, 0.0);
            a
        };
        let turned = |z: f64, r: f64, s: f64| {
            let mut a = at(z, gon(4, r));
            a.y = Vec3::new(det::sin(det::asin(s)), det::cos(det::asin(s)), 0.0);
            a
        };
        for (r, line) in [(1000.0, 1e-8), (0.01, 1e-3)] {
            for skewed in [long, turned] {
                let near =
                    match_loft_sections(&[at(0.0, gon(4, r)), skewed(10.0, r, 0.9 * line)], 100);
                assert!(near.is_ok(), "radius {r}, skew {}: {near:?}", 0.9 * line);
                let far =
                    match_loft_sections(&[at(0.0, gon(4, r)), skewed(10.0, r, 1.1 * line)], 100);
                assert!(refused(&far), "radius {r}, skew {}: {far:?}", 1.1 * line);
            }
        }
        // Axes that are not a frame at all (parallel) are refused however small the section.
        let mut parallel = at(10.0, gon(4, 1e-9));
        parallel.y = parallel.x;
        assert!(refused(&match_loft_sections(
            &[at(0.0, gon(4, 1e-9)), parallel],
            100
        )));
    }

    /// A 100 x 100 square on z = 0 and a circle of radius 30 about its centre on z = 80, given
    /// as one full arc.
    fn square_and_circle() -> [LoftSection; 2] {
        let square = poly(&[(50.0, -50.0), (50.0, 50.0), (-50.0, 50.0), (-50.0, -50.0)]);
        let circle = vec![Seg2::Arc {
            center: Vec2::ZERO,
            radius: 30.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }];
        [at(0.0, square), at(80.0, circle)]
    }

    /// How far apart two directions are (radians, 0 to pi).
    fn apart(a: f64, b: f64) -> f64 {
        let d = (a - b).rem_euclid(2.0 * PI);
        d.min(2.0 * PI - d)
    }

    /// With no connectors and no rails the match is the one without them: the square's corners
    /// run to the circle's diagonals, and the four corner pairs are the connectors shown.
    #[test]
    fn no_connectors_match_as_without_them() {
        let given = square_and_circle();
        let plain = match_loft_sections(&given, 100).unwrap();
        let m = match_loft_section_runs(&given, &[], &[], &[], 100).unwrap();
        assert_eq!(m.sections, plain);
        for (q, c) in starts(&m.sections[0]).iter().zip(starts(&m.sections[1])) {
            assert!(dist(*q * (30.0 / len(*q)), c) < 1e-9, "{q:?} runs to {c:?}");
        }
        assert_eq!(m.shown.len(), 4);
        assert!(m.shown.iter().all(|c| c.connector.is_none()));
    }

    /// One connector from the square's corner at -45 degrees to the circle's point at -15
    /// degrees turns every break of the circle by 30 degrees: one pinned pair is a rigid turn of
    /// the breaks today's rule gives.
    #[test]
    fn one_connector_turns_a_circles_breaks() {
        let given = square_and_circle();
        let point = |piece, fraction| SectionPoint { piece, fraction };
        // 345 degrees of the circle's one arc from 0.
        let connectors = [vec![point(0, 0.0), point(0, 23.0 / 24.0)]];
        let m = match_loft_section_runs(&given, &[], &connectors, &[], 100).unwrap();
        sound(&m.sections);
        let (square, circle) = (&m.sections[0], &m.sections[1]);
        assert_eq!(square.segs.len(), 4);
        assert_eq!(circle.segs.len(), 4);
        let turn = 30f64.to_radians();
        for (q, c) in starts(square).iter().zip(starts(circle)) {
            assert!((len(c) - 30.0).abs() < 1e-9);
            assert!(
                apart(angle(c), angle(*q) + turn) < 1e-9,
                "{q:?} runs to {c:?}"
            );
        }
        let given_one: Vec<&ShownConnector> =
            m.shown.iter().filter(|c| c.connector.is_some()).collect();
        assert_eq!(m.shown.len(), 4);
        assert_eq!(given_one.len(), 1);
        assert!(near(
            square.segs[given_one[0].vertex].start(),
            (50.0, -50.0)
        ));
    }

    /// A 100 x 100 square with corners rounded to radius 13 on z = 19 (arcs and lines in turn,
    /// from the arc at (-50, -37)), and a circle of radius 10.3646 on the plane y = 99.698, at a
    /// right angle to it. The circle splits at the square's vertex directions carried through
    /// the frame the sections share: each line gets 73.0 degrees of it and each rounded corner
    /// 17.0, the lines' pieces centred on the circle's cardinal points. Projecting the
    /// directions on the circle's own plane collapsed them onto one line, and the circle split
    /// at the shares of the square's perimeter instead.
    #[test]
    fn a_circle_at_a_right_angle_splits_at_the_carried_directions() {
        let rounded = vec![
            arc((-37.0, -37.0), (-50.0, -37.0), (-37.0, -50.0)),
            line((-37.0, -50.0), (37.0, -50.0)),
            arc((37.0, -37.0), (37.0, -50.0), (50.0, -37.0)),
            line((50.0, -37.0), (50.0, 37.0)),
            arc((37.0, 37.0), (50.0, 37.0), (37.0, 50.0)),
            line((37.0, 50.0), (-37.0, 50.0)),
            arc((-37.0, 37.0), (-37.0, 50.0), (-50.0, 37.0)),
            line((-50.0, 37.0), (-50.0, -37.0)),
        ];
        let circle = LoftSection {
            origin: Vec3::new(0.0, 99.698, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 0.0, 1.0),
            segs: vec![Seg2::Arc {
                center: p(0.0, 32.822),
                radius: 10.3646,
                start: 0.0,
                sweep: 2.0 * PI,
            }],
        };
        let m = match_loft_sections(&[at(19.0, rounded), circle], 100).unwrap();
        sound(&m);
        assert_eq!(m[1].segs.len(), 8);
        let corner = det::atan2(50.0, 37.0) - det::atan2(37.0, 50.0);
        for (s, c) in m[0].segs.iter().zip(&m[1].segs) {
            let (start, sweep) = match *c {
                Seg2::Arc { start, sweep, .. } => (start, sweep),
                _ => (f64::NAN, f64::NAN),
            };
            let want = if matches!(s, Seg2::Arc { .. }) {
                corner
            } else {
                PI / 2.0 - corner
            };
            assert!((sweep.abs() - want).abs() < 1e-9, "{s:?} runs to {c:?}");
            if matches!(s, Seg2::Line { .. }) {
                let off = (start + 0.5 * sweep).rem_euclid(PI / 2.0);
                assert!(off.min(PI / 2.0 - off) < 1e-9, "{s:?} runs to {c:?}");
            }
        }
    }

    /// Connectors that come round the second section in another order than round the first are
    /// refused, naming two of them.
    #[test]
    fn crossing_connectors_are_refused() {
        let small = poly(&[(30.0, -30.0), (30.0, 30.0), (-30.0, 30.0), (-30.0, -30.0)]);
        let big = poly(&[(50.0, -50.0), (50.0, 50.0), (-50.0, 50.0), (-50.0, -50.0)]);
        let given = [at(0.0, big), at(40.0, small)];
        let corner = |piece| SectionPoint {
            piece,
            fraction: 0.0,
        };
        let connectors = [
            vec![corner(0), corner(0)],
            vec![corner(1), corner(2)],
            vec![corner(2), corner(1)],
        ];
        let e = match_loft_section_runs(&given, &[], &connectors, &[], 100).unwrap_err();
        assert!(
            matches!(
                e.failure().map(|f| &f.reason),
                Some(crate::error::Reason::Sweep(
                    SweepFailure::LoftConnectorsCross {
                        first: 1,
                        second: 2,
                        section: 1
                    }
                ))
            ),
            "{e:?}"
        );
    }

    /// A rail from the middle of the rounded square's bottom line to the circle's point 20
    /// degrees on from where today's rule puts that middle (270 degrees) turns every break of
    /// the circle by 20 degrees and cuts nothing: the circle keeps the square's eight pieces.
    #[test]
    fn a_rail_turns_a_circles_breaks_without_cutting() {
        let rounded = vec![
            arc((-37.0, -37.0), (-50.0, -37.0), (-37.0, -50.0)),
            line((-37.0, -50.0), (37.0, -50.0)),
            arc((37.0, -37.0), (37.0, -50.0), (50.0, -37.0)),
            line((50.0, -37.0), (50.0, 37.0)),
            arc((37.0, 37.0), (50.0, 37.0), (37.0, 50.0)),
            line((37.0, 50.0), (-37.0, 50.0)),
            arc((-37.0, 37.0), (-37.0, 50.0), (-50.0, 37.0)),
            line((-50.0, 37.0), (-50.0, -37.0)),
        ];
        let circle = vec![Seg2::Arc {
            center: Vec2::ZERO,
            radius: 30.0,
            start: 0.0,
            sweep: 2.0 * PI,
        }];
        let given = [at(0.0, rounded), at(50.0, circle)];
        let plain = match_loft_sections(&given, 100).unwrap();
        let rail = [vec![
            SectionPoint {
                piece: 1,
                fraction: 0.5,
            },
            SectionPoint {
                piece: 0,
                fraction: 290.0 / 360.0,
            },
        ]];
        let m = match_loft_section_runs(&given, &[], &[], &rail, 100).unwrap();
        sound(&m.sections);
        assert_eq!(m.sections[0], plain[0]);
        assert_eq!(m.sections[1].segs.len(), 8);
        let turn = 20f64.to_radians();
        for (was, now) in starts(&plain[1]).iter().zip(starts(&m.sections[1])) {
            assert!(
                apart(angle(now), angle(*was) + turn) < 1e-9,
                "{was:?} turned to {now:?}"
            );
        }
    }

    /// A 60 x 30 rectangle on z = 0 and a closed spline of five smooth cubic spans (one drawn
    /// curve, wound the other way) on z = 40. The spline's start pairs with the rectangle's
    /// start corner: the match shows one connector at each corner and nothing else, and every
    /// section has four runs. Every pair and the whole set of the connectors it shows, given
    /// back, match exactly as without them; two of them moved along the spline still pair (the
    /// walk between pins next to each other takes the spline's vertices between them alone).
    #[test]
    fn connectors_the_match_shows_reproduce_it() {
        let rect = poly(&[(-30.0, -15.0), (30.0, -15.0), (30.0, 15.0), (-30.0, 15.0)]);
        let fit = [
            p(-3.5, 31.5),
            p(41.5, 16.5),
            p(-13.9, -26.5),
            p(-10.7, 0.0),
            p(-30.0, 20.0),
        ];
        // A closed Catmull-Rom spline through the points: tangent joins, cubic spans.
        let at_fit = |i: usize| fit[i % 5];
        let slope = |i: usize| (at_fit(i + 1) - at_fit(i + 4)) * 0.5;
        let spline: Vec<Seg2> = (0..5)
            .map(|i| Seg2::Cubic {
                p0: at_fit(i),
                p1: at_fit(i) + slope(i) * (1.0 / 3.0),
                p2: at_fit(i + 1) - slope(i + 1) * (1.0 / 3.0),
                p3: at_fit(i + 1),
            })
            .collect();
        let given = [at(0.0, rect.clone()), at(40.0, spline)];
        let joins = vec![vec![false; 4], vec![true; 5]];
        let plain = match_loft_section_runs(&given, &joins, &[], &[], 1000).unwrap();
        sound(&plain.sections);
        for m in &plain.sections {
            assert_eq!(m.joins.iter().filter(|j| !**j).count(), 4, "{:?}", m.joins);
        }
        assert_eq!(plain.shown.len(), 4, "{:?}", plain.shown);
        let corners: Vec<Vec2> = rect.iter().map(Seg2::start).collect();
        for (i, c) in plain.shown.iter().enumerate() {
            let q = c.points[0];
            let at_rect = rect[q.piece].point_at(q.fraction);
            assert!(
                corners.iter().any(|k| dist(*k, at_rect) < 1e-9),
                "{i}: {at_rect:?}"
            );
        }
        let all: Vec<Vec<SectionPoint>> = plain.shown.iter().map(|c| c.points.clone()).collect();
        let mut sets: Vec<Vec<Vec<SectionPoint>>> = Vec::new();
        for (i, a) in all.iter().enumerate() {
            for b in all.iter().skip(i + 1) {
                sets.push(vec![a.clone(), b.clone()]);
            }
        }
        sets.push(all.clone());
        for set in &sets {
            let m = match_loft_section_runs(&given, &joins, set, &[], 1000).unwrap();
            assert_eq!(m.sections, plain.sections);
            let named = m.shown.iter().filter(|c| c.connector.is_some()).count();
            assert_eq!(named, set.len());
            assert_eq!(m.shown.len(), 4);
        }
        // The second and third moved along the spline's spans: pinned pairs next to each other.
        let moved: Vec<Vec<SectionPoint>> = all[1..3]
            .iter()
            .map(|c| {
                let mut c = c.clone();
                let f = c[1].fraction;
                c[1].fraction = if f < 0.5 { f + 0.05 } else { f - 0.05 };
                c
            })
            .collect();
        let m = match_loft_section_runs(&given, &joins, &moved, &[], 1000).unwrap();
        sound(&m.sections);
        for c in 0..2 {
            assert!(
                m.shown.iter().any(|s| s.connector == Some(c)),
                "{:?}",
                m.shown
            );
        }
    }

    /// Catmull-Rom spans through `fit` (tangent joins, cubic spans): closed round them all, or
    /// open from the first to the last, its end slopes along the end chords.
    fn catmull_rom(fit: &[Vec2], closed: bool) -> Vec<Seg2> {
        let n = fit.len();
        let at = |i: isize| -> Vec2 {
            if closed {
                fit[i.rem_euclid(n as isize) as usize]
            } else {
                fit[i.clamp(0, n as isize - 1) as usize]
            }
        };
        let slope = |i: isize| (at(i + 1) - at(i - 1)) * 0.5;
        let spans = if closed { n } else { n - 1 };
        (0..spans as isize)
            .map(|i| Seg2::Cubic {
                p0: at(i),
                p1: at(i) + slope(i) * (1.0 / 3.0),
                p2: at(i + 1) - slope(i + 1) * (1.0 / 3.0),
                p3: at(i + 1),
            })
            .collect()
    }

    /// Smooth closed sections of 9 and 6 spans in turn, each turned a little against the one
    /// before (#25995): their span joints are no features, and between the starts they pair
    /// among themselves, so every section keeps the 9 spans and the cut where a smooth section
    /// starts, all one run. Each joint cut every other section before, and every section paired
    /// before it: of 8 sections, the first gathered several times as many.
    #[test]
    fn smooth_sections_keep_the_spans_of_the_one_with_most() {
        let given: Vec<LoftSection> = (0..8)
            .map(|s| {
                let n = if s % 2 == 0 { 9 } else { 6 };
                let (rx, ry, turn) = (
                    20.0 + f64::from(s),
                    10.0 + 0.5 * f64::from(s),
                    0.07 * f64::from(s),
                );
                let fit: Vec<Vec2> = (0..n)
                    .map(|i| {
                        let a = turn + std::f64::consts::TAU * f64::from(i) / f64::from(n);
                        p(rx * det::cos(a), ry * det::sin(a))
                    })
                    .collect();
                at(10.0 * f64::from(s), catmull_rom(&fit, true))
            })
            .collect();
        let joins: Vec<Vec<bool>> = given.iter().map(|g| vec![true; g.segs.len()]).collect();
        let m = match_loft_section_runs(&given, &joins, &[], &[], 1000).unwrap();
        sound(&m.sections);
        traces_the_given(&given, &joins, &m.sections);
        for s in &m.sections {
            assert!(s.segs.len() <= 10, "{:?}", s.from);
            assert_eq!(s.joins.iter().filter(|j| !**j).count(), 1, "{:?}", s.joins);
        }
    }

    /// The issue's dome (#25995): a spline over the top of each section (spans of 12 and 8 in
    /// turn) and three straight sides below it, the sections growing. The corners pair; between
    /// them the spline's joints pair among themselves, so each section keeps the 12 spans of the
    /// spline with most and its 3 sides: 15 segments, 4 runs.
    #[test]
    fn spline_domes_keep_their_spans_between_the_corners() {
        let given: Vec<LoftSection> = (0..10)
            .map(|s| {
                let n = if s % 2 == 0 { 12 } else { 8 };
                let (r, h) = (19.0 + f64::from(s), 5.0 + 0.4 * f64::from(s));
                let fit: Vec<Vec2> = (0..=n)
                    .map(|i| {
                        let x = r - 2.0 * r * f64::from(i) / f64::from(n);
                        p(x, -1.0 + (h + 1.0) * (1.0 - (x / r) * (x / r)))
                    })
                    .collect();
                let mut segs = catmull_rom(&fit, false);
                segs.extend(
                    poly(&[(-r, -1.0), (-r, -20.0), (r, -20.0), (r, -1.0)])
                        .into_iter()
                        .take(3),
                );
                at(13.0 * f64::from(s), segs)
            })
            .collect();
        let joins: Vec<Vec<bool>> = given
            .iter()
            .map(|g| {
                let spans = g.segs.len() - 3;
                (0..g.segs.len()).map(|i| i > 0 && i < spans).collect()
            })
            .collect();
        let m = match_loft_section_runs(&given, &joins, &[], &[], 1000).unwrap();
        sound(&m.sections);
        traces_the_given(&given, &joins, &m.sections);
        for s in &m.sections {
            assert_eq!(s.segs.len(), 15, "{:?}", s.from);
            assert_eq!(s.joins.iter().filter(|j| !**j).count(), 4, "{:?}", s.joins);
        }
    }

    /// The spread pairing's partner of a short vertex: evenly among the long ones, increasing,
    /// below `l`, and found for counts whose product passes the word (65,536 squared on a 32-bit
    /// target, as on wasm32; past 64 bits here).
    #[test]
    fn soft_vertices_spread_evenly_for_any_count() {
        assert_eq!(spread_partner(1, 9, 6), Some(0));
        assert_eq!(spread_partner(6, 9, 6), Some(7));
        let partners: Vec<usize> = (1..=6).map(|y| spread_partner(y, 9, 6).unwrap()).collect();
        assert!(partners.windows(2).all(|w| w[1] > w[0]), "{partners:?}");
        let big = usize::MAX / 2;
        assert_eq!(spread_partner(big, big, big), Some(big - 1));
        assert_eq!(spread_partner(1, big, big), Some(0));
    }

    /// How far `q` is from `s`: the nearest of 256 samples, refined by a ternary search.
    fn off(s: &Seg2, q: Vec2) -> f64 {
        let d = |t: f64| dist(s.point_at(t), q);
        let k = (0..=256u32)
            .min_by(|&a, &b| d(f64::from(a) / 256.0).total_cmp(&d(f64::from(b) / 256.0)))
            .unwrap();
        let (mut lo, mut hi) = (
            (f64::from(k) - 1.0).max(0.0) / 256.0,
            (f64::from(k) + 1.0).min(256.0) / 256.0,
        );
        for _ in 0..100 {
            let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if d(a) < d(b) {
                hi = b;
            } else {
                lo = a;
            }
        }
        d(0.5 * (lo + hi))
    }

    /// The matching keeps every section's shape: each matched segment lies on the given
    /// segments it runs over, the segments join end to end, the length is the given length,
    /// and every vertex between two runs (a corner, or the start of a curve) is still a vertex.
    fn traces_the_given(given: &[LoftSection], joins: &[Vec<bool>], m: &[MatchedSection]) {
        for ((g, j), s) in given.iter().zip(joins).zip(m) {
            let n = s.segs.len();
            for (k, (seg, from)) in s.segs.iter().zip(&s.from).enumerate() {
                for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    let q = seg.point_at(t);
                    let e = from
                        .iter()
                        .map(|&f| off(&g.segs[f], q))
                        .fold(f64::INFINITY, f64::min);
                    assert!(e < 1e-9, "segment {k} at {t} is {e} off the given");
                }
                let gap = dist(seg.end(), s.segs[(k + 1) % n].start());
                assert!(gap < 1e-9, "segment {k} ends {gap} from the next");
            }
            let (have, want) = (
                s.segs.iter().map(length).sum::<f64>(),
                g.segs.iter().map(length).sum::<f64>(),
            );
            assert!((have - want).abs() < 1e-9 * want, "length {have} of {want}");
            for (seg, _) in g.segs.iter().zip(j).filter(|(_, j)| !**j) {
                let v = seg.start();
                assert!(
                    s.segs.iter().any(|x| dist(x.start(), v) < 1e-9),
                    "{v:?} is no longer a vertex"
                );
            }
        }
    }

    /// Fit points spread unevenly, a different number on every section (#25995): each section
    /// keeps its shape and its corners, the corners run straight up in columns, and between
    /// them every section has as many spans as the spline with most.
    #[test]
    fn domes_of_uneven_fit_points_keep_their_shape_and_their_corners() {
        let counts = [13u32, 7, 21, 5, 13, 9, 17, 4, 11, 21, 6, 13];
        let mut seed = 7;
        let given: Vec<LoftSection> = counts
            .iter()
            .zip(0u32..)
            .map(|(&n, s)| {
                let (r, h) = (19.0 + 3.0 * f64::from(s), 5.0 + 1.5 * f64::from(s));
                let gaps: Vec<f64> = (0..n).map(|_| 0.5 + next(&mut seed)).collect();
                let all: f64 = gaps.iter().sum();
                let mut u = 0.0;
                let mut fit = vec![p(r, -1.0)];
                for g in &gaps {
                    u += g / all;
                    let x = r - 2.0 * r * u.min(1.0);
                    fit.push(p(x, -1.0 + (h + 1.0) * (1.0 - (x / r) * (x / r))));
                }
                let mut segs = catmull_rom(&fit, false);
                segs.extend(
                    poly(&[(-r, -1.0), (-r, -20.0), (r, -20.0), (r, -1.0)])
                        .into_iter()
                        .take(3),
                );
                at(13.0 * f64::from(s), segs)
            })
            .collect();
        let joins: Vec<Vec<bool>> = given
            .iter()
            .map(|g| {
                let spans = g.segs.len() - 3;
                (0..g.segs.len()).map(|i| i > 0 && i < spans).collect()
            })
            .collect();
        let m = match_loft_section_runs(&given, &joins, &[], &[], 1000).unwrap();
        sound(&m.sections);
        traces_the_given(&given, &joins, &m.sections);
        for s in &m.sections {
            assert_eq!(s.segs.len(), 21 + 3, "{:?}", s.from);
            assert_eq!(s.joins.iter().filter(|j| !**j).count(), 4, "{:?}", s.joins);
        }
        let corner = |x: f64, y: f64| -> Vec<(f64, f64)> {
            (0..counts.len())
                .map(|s| (x * (19.0 + 3.0 * s as f64), y))
                .collect()
        };
        for (x, y) in [(1.0, -1.0), (-1.0, -1.0), (-1.0, -20.0), (1.0, -20.0)] {
            assert!(column_at(&m.sections, &corner(x, y)).is_some(), "{x} {y}");
        }
    }

    /// Sections of three curves and straight lines, with a corner only every other section
    /// has (#25995): each curve's joints pair among themselves, the corner a section lacks
    /// still cuts its floor as before, and every section keeps its shape.
    #[test]
    fn sections_of_several_curves_keep_each_curve_and_every_corner() {
        let given: Vec<LoftSection> = (0..8u32)
            .map(|s| {
                let n = if s % 2 == 0 { 10u32 } else { 6 };
                let (r, h) = (20.0 + f64::from(s), 6.0 + 0.5 * f64::from(s));
                let crown: Vec<Vec2> = (0..=n)
                    .map(|i| {
                        let x = r - 2.0 * r * f64::from(i) / f64::from(n);
                        p(x, -1.0 + (h + 1.0) * (1.0 - (x / r) * (x / r)))
                    })
                    .collect();
                let left = [p(-r, -1.0), p(-r - 2.0, -10.0), p(-r, -20.0)];
                let right = [p(r, -20.0), p(r + 2.0, -10.0), p(r, -1.0)];
                let mut segs = catmull_rom(&crown, false);
                segs.extend(catmull_rom(&left, false));
                if s % 2 == 0 {
                    segs.push(line((-r, -20.0), (r, -20.0)));
                } else {
                    segs.push(line((-r, -20.0), (0.0, -20.0)));
                    segs.push(line((0.0, -20.0), (r, -20.0)));
                }
                segs.extend(catmull_rom(&right, false));
                at(10.0 * f64::from(s), segs)
            })
            .collect();
        let joins: Vec<Vec<bool>> = given
            .iter()
            .map(|g| {
                let c = g.segs.len() - if g.segs.len() % 2 == 0 { 6 } else { 5 };
                (0..g.segs.len())
                    .map(|i| (i > 0 && i < c) || i == c + 1 || i == g.segs.len() - 1)
                    .collect()
            })
            .collect();
        let m = match_loft_section_runs(&given, &joins, &[], &[], 1000).unwrap();
        sound(&m.sections);
        traces_the_given(&given, &joins, &m.sections);
        for s in &m.sections {
            assert_eq!(s.segs.len(), 10 + 2 + 2 + 2, "{:?}", s.from);
            assert_eq!(s.joins.iter().filter(|j| !**j).count(), 5, "{:?}", s.joins);
        }
    }

    /// The column of the matched sections whose vertices lie at `points` (one per section).
    fn column_at(m: &[MatchedSection], points: &[(f64, f64)]) -> Option<usize> {
        let n = m[0].segs.len();
        (0..n).find(|&k| {
            m.iter()
                .zip(points)
                .all(|(s, q)| near(s.segs[k].start(), *q))
        })
    }

    /// Two connectors on two squares, the first inside a side of each (so neither section's
    /// first pinned vertex is its vertex 0, and the pairing turns the first loop to it and
    /// back), the second at a corner of each: both pairs end up in one column each.
    #[test]
    fn connectors_inside_sides_pair_through_the_turned_walk() {
        let big = poly(&[(50.0, -50.0), (50.0, 50.0), (-50.0, 50.0), (-50.0, -50.0)]);
        let small = poly(&[(30.0, -30.0), (30.0, 30.0), (-30.0, 30.0), (-30.0, -30.0)]);
        let given = [at(0.0, big), at(40.0, small)];
        let point = |piece, fraction| SectionPoint { piece, fraction };
        let connectors = [
            vec![point(1, 0.3), point(1, 0.7)],
            vec![point(3, 0.0), point(3, 0.0)],
        ];
        let m = match_loft_section_runs(&given, &[], &connectors, &[], 100).unwrap();
        sound(&m.sections);
        let first = column_at(&m.sections, &[(20.0, 50.0), (-12.0, 30.0)]);
        let second = column_at(&m.sections, &[(-50.0, -50.0), (-30.0, -30.0)]);
        assert!(first.is_some() && second.is_some(), "{:?}", m.sections);
        for (c, k) in [(0, first), (1, second)] {
            assert!(
                m.shown
                    .iter()
                    .any(|s| s.connector == Some(c) && Some(s.vertex) == k),
                "{:?}",
                m.shown
            );
        }
    }

    /// Two connectors from a square's opposite corners to a circle drawn clockwise (one arc
    /// from 0, sweep -2 pi), at -10 and 150 degrees: the circle is wound the square's way, its
    /// breaks keep both points, and the two corners between land at their shares of today's
    /// angles between the pins (70 and 250 degrees).
    #[test]
    fn two_connectors_on_a_circle_drawn_the_other_way() {
        let square = poly(&[(50.0, -50.0), (50.0, 50.0), (-50.0, 50.0), (-50.0, -50.0)]);
        let circle = vec![Seg2::Arc {
            center: Vec2::ZERO,
            radius: 30.0,
            start: 0.0,
            sweep: -2.0 * PI,
        }];
        let given = [at(0.0, square), at(40.0, circle)];
        let point = |piece, fraction| SectionPoint { piece, fraction };
        let connectors = [
            vec![point(0, 0.0), point(0, 10.0 / 360.0)],
            vec![point(2, 0.0), point(0, 210.0 / 360.0)],
        ];
        let m = match_loft_section_runs(&given, &[], &connectors, &[], 100).unwrap();
        sound(&m.sections);
        let (sq, ci) = (&m.sections[0], &m.sections[1]);
        assert_eq!(ci.segs.len(), 4);
        for (corner, degrees) in [
            ((50.0, -50.0), -10.0),
            ((50.0, 50.0), 70.0),
            ((-50.0, 50.0), 150.0),
            ((-50.0, -50.0), 250.0),
        ] {
            let k = starts(sq).iter().position(|q| near(*q, corner)).unwrap();
            let c = ci.segs[k].start();
            assert!((len(c) - 30.0).abs() < 1e-9);
            assert!(
                apart(angle(c), f64::to_radians(degrees)) < 1e-9,
                "{corner:?} runs to {c:?}"
            );
        }
    }

    /// Connector points that are not points of their sections get the typed refusal naming the
    /// connector and the section: a fraction that is not a number, too few points, a piece
    /// past the section's.
    #[test]
    fn hostile_connector_points_are_refused_by_name() {
        let given = square_and_circle();
        let point = |piece, fraction| SectionPoint { piece, fraction };
        let off = |connectors: &[Vec<SectionPoint>], section: usize| {
            let e = match_loft_section_runs(&given, &[], connectors, &[], 100).unwrap_err();
            assert!(
                matches!(
                    e.failure().map(|f| &f.reason),
                    Some(crate::error::Reason::Sweep(SweepFailure::LoftConnectorOffSection {
                        connector: 0,
                        section: s,
                    })) if *s == section
                ),
                "{e:?}"
            );
        };
        off(&[vec![point(0, f64::NAN), point(0, 0.5)]], 0);
        off(&[vec![point(0, 0.0)]], 1);
        off(&[vec![point(9, 0.0), point(0, 0.5)]], 0);
        off(&[vec![point(0, 0.0), point(0, 1.5)]], 1);
    }

    /// Two open sections, a line cut by nothing into two pieces (z = 0) and one line (z = 40),
    /// with one connector inside both: two strips, the first a run each, the second two runs
    /// on the first section and one on the second, which is halved; the match shows the two
    /// ends, the connector, and the joint the halving pairs with the first section's middle
    /// vertex.
    #[test]
    fn open_sections_pair_strip_by_strip_at_a_connector() {
        let first = vec![
            line((0.0, 0.0), (60.0, 0.0)),
            line((60.0, 0.0), (100.0, 0.0)),
        ];
        let second = vec![line((0.0, 10.0), (80.0, 20.0))];
        let given = [at(0.0, first), at(40.0, second)];
        let point = |piece, fraction| SectionPoint { piece, fraction };
        let connectors = [vec![point(0, 0.5), point(0, 0.25)]];
        let m = open::match_open_loft_sections(&given, &[], &connectors, 100, false).unwrap();
        sound(&m.sections);
        // Three pieces each: [0, 30], [30, 60], [60, 100] and [0, 20], two halves of the rest.
        assert_eq!(m.sections[0].segs.len(), 3);
        assert_eq!(m.sections[1].segs.len(), 3);
        assert!(near(m.sections[0].segs[1].start(), (30.0, 0.0)));
        assert!(near(m.sections[1].segs[1].start(), (20.0, 12.5)));
        assert!(near(m.sections[1].segs[2].start(), (50.0, 16.25)));
        let at_point = |c: &ShownConnector, s: usize| {
            given[s].segs[c.points[s].piece].point_at(c.points[s].fraction)
        };
        let has = |a: (f64, f64), b: (f64, f64), named: Option<usize>| {
            m.shown
                .iter()
                .any(|c| c.connector == named && near(at_point(c, 0), a) && near(at_point(c, 1), b))
        };
        assert!(has((0.0, 0.0), (0.0, 10.0), None), "{:?}", m.shown);
        assert!(has((100.0, 0.0), (80.0, 20.0), None), "{:?}", m.shown);
        assert!(has((30.0, 0.0), (20.0, 12.5), Some(0)), "{:?}", m.shown);
        assert!(has((60.0, 0.0), (50.0, 16.25), None), "{:?}", m.shown);
    }

    /// The skin of a square (z = 0) lofted to a circle (z = 80) pairs the middle of a side with
    /// the middle of the circle's arc over it: the cardinal point (30, 0).
    #[test]
    fn the_skin_pairs_a_sides_middle_with_the_circles_cardinal_point() {
        let given = square_and_circle();
        let middle = SectionPoint {
            piece: 0,
            fraction: 0.5,
        };
        let paired = points::paired_points(&given, &[], &[], &[], 0, middle, 100, true)
            .unwrap()
            .unwrap();
        assert_eq!(paired.len(), 2);
        assert_eq!(paired[0], middle);
        let q = given[1].segs[paired[1].piece].point_at(paired[1].fraction);
        assert!(dist(q, p(30.0, 0.0)) < 1e-6, "{q:?}");
    }

    fn rotated_gon(n: usize, r: f64, phase: f64) -> Vec<Seg2> {
        let pts: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let q = from_angle(phase + k as f64 * std::f64::consts::TAU / n as f64) * r;
                (q.x, q.y)
            })
            .collect();
        poly(&pts)
    }

    fn star(points: usize, r_outer: f64, r_inner: f64, phase: f64) -> Vec<Seg2> {
        let n = points * 2;
        let pts: Vec<(f64, f64)> = (0..n)
            .map(|k| {
                let r = if k % 2 == 0 { r_outer } else { r_inner };
                let q = from_angle(phase + k as f64 * std::f64::consts::TAU / n as f64) * r;
                (q.x, q.y)
            })
            .collect();
        poly(&pts)
    }

    fn reverse_poly(segs: &[Seg2]) -> Vec<Seg2> {
        segs.iter()
            .rev()
            .map(|s| Seg2::Line {
                a: s.end(),
                b: s.start(),
            })
            .collect()
    }

    fn brute_force_best_walk(g: &Grid) -> Walk {
        let (m, n) = (g.a.count(), g.b.count());
        let lo = vec![0usize; m + 1];
        let hi = vec![2 * n; m + 1];
        let mut best: Option<Walk> = None;
        for s in 0..n {
            let w = walk(g, s, &lo, &hi).unwrap();
            if best.as_ref().is_none_or(|b| better(&w, b)) {
                best = Some(w);
            }
        }
        best.unwrap()
    }

    /// The accelerated cyclic search (`best_walk`, exercising the pruning path for `m * n > 256`)
    /// and the seeded `banded_walk` produce the exact same cost and pairing as an unpruned
    /// brute-force search over every start across convex, concave, rotated, and unequal-count
    /// profiles (#17644).
    #[test]
    fn pruned_cyclic_pairing_matches_brute_force_on_convex_concave_rotated_unequal() {
        let mut seed = 42u64;
        let cases: [(&str, Vec<Seg2>, Vec<Seg2>); 7] = [
            ("convex_equal", gon(24, 10.0), gon(24, 18.0)),
            (
                "convex_rotated",
                gon(24, 10.0),
                rotated(&rotated_gon(24, 15.0, 0.37), 9),
            ),
            (
                "concave_equal",
                star(14, 12.0, 6.0, 0.0),
                rotated(&star(14, 20.0, 10.0, 0.0), 11),
            ),
            (
                "concave_rotated",
                star(14, 12.0, 6.0, 0.0),
                star(14, 16.0, 8.0, 0.41),
            ),
            ("unequal_convex", gon(24, 10.0), gon(37, 14.0)),
            (
                "unequal_concave",
                star(12, 12.0, 6.5, 0.0),
                star(18, 15.0, 8.0, 0.2),
            ),
            (
                "random_unequal",
                random_polygon(&mut seed, 22, Vec2::ZERO),
                random_polygon(&mut seed, 29, p(1.5, -0.8)),
            ),
        ];
        for (name, a, b) in cases {
            assert!(a.len() * b.len() > 256, "{name} should exercise pruning");
            let g = Grid::new(side(&a), side(&b));
            let fast = best_walk(&g).unwrap();
            let brute = brute_force_best_walk(&g);
            assert!(
                (fast.cost - brute.cost).abs() <= 1e-10 * brute.cost.max(1.0),
                "{name}: fast cost {} vs brute {}",
                fast.cost,
                brute.cost
            );
            assert_eq!(fast.start, brute.start, "{name}: start mismatch");
            let count = |w: &Walk, step: Step| w.steps.iter().filter(|x| **x == step).count();
            assert_eq!(count(&fast, Step::Pair) + count(&fast, Step::A), a.len());
            assert_eq!(count(&fast, Step::Pair) + count(&fast, Step::B), b.len());
        }

        // Also verify `banded_walk` with pruning (`h > 8`) matches the unpruned walk from its
        // start over the whole grid.
        for (name, a, b) in [
            (
                "banded_concave_rotated",
                star(30, 12.0, 7.0, 0.0),
                star(30, 16.0, 9.0, 0.23),
            ),
            ("banded_unequal_convex", gon(50, 10.0), gon(75, 14.0)),
        ] {
            let g = Grid::new(side(&a), side(&b));
            let banded = banded_walk(&g, true, 20_000).unwrap();
            let (m, n) = (g.a.count(), g.b.count());
            let whole = walk(&g, banded.start, &vec![0; m + 1], &vec![2 * n; m + 1]).unwrap();
            assert!(
                (banded.cost - whole.cost).abs() <= 1e-10 * whole.cost.max(1.0),
                "{name}: banded {} vs whole {}",
                banded.cost,
                whole.cost
            );
        }
    }

    /// Reversing the second section's winding produces identical matched vertex pairs across
    /// convex, concave, rotated, and unequal-count sections (#17644).
    #[test]
    fn reversed_winding_matches_identical_vertex_pairs_across_profiles() {
        let cases: [(&str, Vec<Seg2>, Vec<Seg2>); 4] = [
            (
                "convex_rotated",
                gon(32, 10.0),
                rotated(&rotated_gon(32, 18.0, 0.53), 13),
            ),
            (
                "concave_star",
                star(14, 12.0, 6.0, 0.0),
                rotated(&star(14, 18.0, 9.0, 0.19), 7),
            ),
            ("unequal_convex", gon(24, 10.0), gon(37, 15.0)),
            (
                "unequal_concave",
                star(12, 12.0, 6.5, 0.0),
                rotated_gon(30, 15.0, 0.31),
            ),
        ];
        for (name, a, b) in cases {
            let ccw = match_loft_sections(&[at(0.0, a.clone()), at(10.0, b.clone())], 500).unwrap();
            let cw = match_loft_sections(&[at(0.0, a), at(10.0, reverse_poly(&b))], 500).unwrap();
            sound(&ccw);
            sound(&cw);
            assert_eq!(ccw[0].segs.len(), cw[0].segs.len(), "{name}: segment count");
            let pairs = |m: &[MatchedSection]| -> Vec<(Vec2, Vec2)> {
                starts(&m[0]).into_iter().zip(starts(&m[1])).collect()
            };
            for (k, ((a0, b0), (a1, b1))) in pairs(&ccw).into_iter().zip(pairs(&cw)).enumerate() {
                assert!(
                    dist(a0, a1) < 1e-9 && dist(b0, b1) < 1e-9,
                    "{name}[{k}]: ccw ({a0:?}, {b0:?}) vs cw ({a1:?}, {b1:?})"
                );
            }
        }
    }

    /// Benchmark dense loft section matching on two 2000-gons (and 1999-gons right at
    /// `MAX_CELLS` so both `best_walk` and `banded_walk` paths are timed) (#17644).
    #[test]
    #[ignore = "A+B dense loft matching benchmark; run with -- --ignored --nocapture"]
    fn bench_dense_loft_section_matching_2000_gon() {
        let cases: [(&str, Vec<Seg2>, Vec<Seg2>); 5] = [
            ("1999x1999_aligned", gon(1999, 10.0), gon(1999, 20.0)),
            (
                "1999x1999_rotated",
                gon(1999, 10.0),
                rotated_gon(1999, 20.0, 1.37),
            ),
            ("2000x2000_aligned", gon(2000, 10.0), gon(2000, 20.0)),
            (
                "2000x2000_rotated",
                gon(2000, 10.0),
                rotated_gon(2000, 20.0, 1.37),
            ),
            ("1800x2000_unequal", gon(1800, 10.0), gon(2000, 20.0)),
        ];
        for (name, a, b) in cases {
            let t0 = std::time::Instant::now();
            let m = match_loft_sections(&[at(0.0, a), at(10.0, b)], 20_000).unwrap();
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            sound(&m);
            assert_eq!(m[0].segs.len(), m[1].segs.len());
            println!(
                "[bench #17644] {name}: {} matched segs in {elapsed_ms:.2} ms",
                m[0].segs.len()
            );
        }
    }
}
