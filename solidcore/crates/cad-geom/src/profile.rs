//! The geometry of planar profiles ([`Seg2`], [`Loop2`], [`Region2`]: plain data in the
//! record): evaluation, derivatives, lengths, areas, containment, polylines and triangles.
//! Sketches produce profiles; the kernel turns them into faces.

use std::cell::OnceCell;
use std::f64::consts::TAU;
#[cfg(test)]
use std::f64::consts::{FRAC_PI_2, PI};

use crate::sketch::{MIN_POSITIVE, bezier_controls as bez, casteljau};
use cad_values::{Loop2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Region2, Seg2, Vec2};

use crate::Aabb2;
use crate::det;
use crate::prelude::*;
use crate::ring::Ring;

/// Highest derivative order [`Seg2Geom::derivatives`] hands out, and therefore the highest
/// continuity order a blend curve can be built for (4 = G4).
pub const MAX_DERIVATIVE_ORDER: usize = 4;

/// How a map of the plane that keeps shapes moves an arc ([`Seg2::mapped`]): it turns it by `angle`
/// after mirroring it across the x axis when `mirrored`, and scales its radius by `scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcMap {
    /// The turn, in radians, after the mirror.
    pub angle: f64,
    /// Whether it mirrors across the x axis first.
    pub mirrored: bool,
    /// The factor on the radius.
    pub scale: f64,
}

impl ArcMap {
    /// A turn by `angle`, after a mirror when `mirrored`, that keeps lengths.
    pub const fn turn(angle: f64, mirrored: bool) -> ArcMap {
        ArcMap {
            angle,
            mirrored,
            scale: 1.0,
        }
    }

    /// The arc map of `f`, a map of points that keeps lengths (a turn, a mirror and a shift), as
    /// its images of the origin and the unit axes give it: the x axis's angle, and whether the
    /// axes come out reversed. Its scale is 1, never a measured length.
    pub fn rigid(f: impl Fn(Vec2) -> Vec2) -> ArcMap {
        let o = f(Vec2::ZERO);
        let (ax, ay) = (f(Vec2::new(1.0, 0.0)) - o, f(Vec2::new(0.0, 1.0)) - o);
        ArcMap::turn(det::atan2(ax.y, ax.x), ax.cross(ay) < 0.0)
    }
}

/// A similarity of the plane: a point is scaled by `scale` (above 0) about the origin, turned
/// `angle` radians counter-clockwise, then moved by `shift`. It keeps shapes and the direction
/// curves turn in, so an arc stays an arc ([`Seg2Geom::similar`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Similarity2 {
    scale: f64,
    angle: f64,
    shift: Vec2,
    /// The angle's cosine and sine times the scale, worked out once rather than per point.
    cos: f64,
    sin: f64,
}

impl Similarity2 {
    /// `None` unless `scale` is finite and above 0 and `angle` and `shift` are finite.
    pub fn new(scale: f64, angle: f64, shift: Vec2) -> Option<Similarity2> {
        if !(scale.is_finite() && scale > 0.0 && angle.is_finite() && shift.is_finite()) {
            return None;
        }
        let (sin, cos) = det::sin_cos(angle);
        Some(Similarity2 {
            scale,
            angle,
            shift,
            cos: cos * scale,
            sin: sin * scale,
        })
    }

    /// The scale about the origin.
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// The turn, in radians counter-clockwise.
    #[must_use]
    pub fn angle(&self) -> f64 {
        self.angle
    }

    /// The image of the point `p`.
    #[must_use]
    pub fn apply(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            self.cos * p.x - self.sin * p.y,
            self.sin * p.x + self.cos * p.y,
        ) + self.shift
    }

    /// The point [`Self::apply`] takes to `p`: moved back, turned back and scaled back.
    pub fn unapply(&self, p: Vec2) -> Vec2 {
        crate::affine::similarity_preimage(self.cos, self.sin, self.shift, p)
    }
}

/// A Bézier segment over `pts` (2…[`MAX_BEZIER_CTRL`] points): a line, a cubic or a higher-degree
/// piece. A quadratic becomes a conic of weight 1.
pub fn bezier(pts: &[Vec2]) -> Option<Seg2> {
    Some(match *pts {
        [a, b] => Seg2::Line { a, b },
        [a, apex, b] => Seg2::Conic { a, apex, b, w: 1.0 },
        [p0, p1, p2, p3] => Seg2::Cubic { p0, p1, p2, p3 },
        _ if (2..=MAX_BEZIER_CTRL).contains(&pts.len()) => {
            let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
            for (d, s) in p.iter_mut().zip(pts) {
                *d = *s;
            }
            Seg2::Bezier {
                n: (pts.len() - 1) as u8,
                p,
            }
        }
        _ => return None,
    })
}

/// Parameters where the common run of two equally directed segments starts.
/// A tight endpoint or projection onto the exact curve takes precedence over joining nearby
/// ends at `end_tol`. Otherwise a short, real shared stretch can disappear when both ends
/// are called the same corner. The caller must still check the overlap's direction, length
/// and carrier; proximity at one end alone does not establish a shared run.
///
/// Interior parameters keep the overlap splitter's existing `1e-9` parameter margin.
pub fn profile_overlap_start(
    a: &Seg2,
    b: &Seg2,
    end_tol: f64,
    carrier_tol: f64,
) -> Option<(f64, f64)> {
    let distance = a.start().dist(b.start());
    let ta = a.closest_param(b.start());
    let tb = b.closest_param(a.start());
    let inside = |t: f64| t > 1e-9 && t < 1.0 - 1e-9;
    let da = a.point_at(ta).dist(b.start());
    let db = b.point_at(tb).dist(a.start());
    // Resolve exact shared sub-runs before spending the endpoint allowance. Both directions
    // matter: either segment can begin inside the other, also after a reflection or reversal.
    for tol in [carrier_tol, end_tol] {
        if distance <= tol {
            return Some((0.0, 0.0));
        }
        if inside(ta) && da <= tol {
            return Some((ta, 0.0));
        }
        if inside(tb) && db <= tol {
            return Some((0.0, tb));
        }
    }
    None
}

// Equal endpoints and two hulls in a half-tolerance tube around their common chord give
// a parameter-independent certificate. Continuity makes both curves reach every chord
// projection, so their distance is at most the sum of the two tube radii. This also keeps
// straight cubics with different control spacing shared, irrespective of their speed.
fn cubic_common_chord(a: [Vec2; 4], b: [Vec2; 4], tolerance: f64) -> bool {
    use crate::interval::Interval as I;
    let [start, _, _, end] = a;
    let [other_start, _, _, other_end] = b;
    if start != other_start || end != other_end {
        return false;
    }
    let origin = CubicHullPoint::point(start);
    let direction = CubicHullPoint::point(end).sub(origin);
    let length2 = direction.norm2();
    if !length2.is_finite() || length2.lo <= 0.0 {
        return false;
    }
    let limit = I::point(tolerance)
        .mul(I::point(0.5))
        .square()
        .mul(length2)
        .lo;
    a.into_iter().chain(b).all(|p| {
        if p == start || p == end {
            return true;
        }
        let offset = CubicHullPoint::point(p).sub(origin);
        let along = offset.0.mul(direction.0).add(offset.1.mul(direction.1));
        along.lo >= 0.0 && along.hi <= length2.lo && offset.cross(direction).square().hi <= limit
    })
}

/// Whether two equally directed cubics share a boundary at `carrier_tol`, with only their
/// corners allowed to differ by `end_tol`. Project nearby ends before comparing the common
/// span: different trims of one carrier need not have corresponding control points.
///
/// The difference of the restricted cubics is a cubic too. Its Bernstein hull, subdivided
/// with outward-rounded arithmetic, bounds the distance at every parameter, not just at
/// sample points. Omitted end pieces must fit wholly inside their endpoint allowance.
/// An uncertain certificate returns false; it never expands either tolerance.
pub fn cubic_shared_boundary(a: [Vec2; 4], b: [Vec2; 4], end_tol: f64, carrier_tol: f64) -> bool {
    use crate::interval::Interval as I;
    if !end_tol.is_finite()
        || !carrier_tol.is_finite()
        || end_tol < 0.0
        || carrier_tol < 0.0
        || !a.into_iter().chain(b).all(Vec2::is_finite)
    {
        return false;
    }
    if a == b || cubic_common_chord(a, b, carrier_tol) {
        return true;
    }
    let ah = a.map(CubicHullPoint::point);
    let bh = b.map(CubicHullPoint::point);
    let end2 = I::point(end_tol).square().lo;
    let [a0, _, _, a3] = ah;
    let [b0, _, _, b3] = bh;
    if a0.sub(b0).norm2().hi > end2 || a3.sub(b3).norm2().hi > end2 {
        return false;
    }
    let difference = |[a, b, c, d]: [CubicHullPoint; 4], [e, f, g, h]: [CubicHullPoint; 4]| {
        [a.sub(e), b.sub(f), c.sub(g), d.sub(h)]
    };
    let full_delta = difference(ah, bh);
    let carrier2 = I::point(carrier_tol).square().lo;
    if full_delta.into_iter().all(|q| q.norm2().hi <= carrier2) {
        return true;
    }
    let [p0, p1, p2, p3] = a;
    let ac = Seg2::Cubic { p0, p1, p2, p3 };
    let [p0, p1, p2, p3] = b;
    let bc = Seg2::Cubic { p0, p1, p2, p3 };
    let Some((alo, blo)) = profile_overlap_start(&ac, &bc, end_tol, carrier_tol) else {
        return false;
    };
    let Some((aback, bback)) =
        profile_overlap_start(&ac.reversed(), &bc.reversed(), end_tol, carrier_tol)
    else {
        return false;
    };
    let (ahi, bhi) = (1.0 - aback, 1.0 - bback);
    let local_ends = |p: [CubicHullPoint; 4], lo: f64, hi: f64| {
        let [start, _, _, end] = p;
        lo.is_finite()
            && hi.is_finite()
            && 0.0 <= lo
            && lo < hi
            && hi <= 1.0
            && (lo == 0.0
                || cubic_hull_restrict(p, 0.0, lo)
                    .into_iter()
                    .all(|q| q.sub(start).norm2().hi <= end2))
            && (hi == 1.0
                || cubic_hull_restrict(p, hi, 1.0)
                    .into_iter()
                    .all(|q| q.sub(end).norm2().hi <= end2))
    };
    if !local_ends(ah, alo, ahi) || !local_ends(bh, blo, bhi) {
        return false;
    }
    // Subtract before restricting when the parameters agree: identical large coordinates
    // then cancel exactly instead of contributing two independent rounding enclosures.
    let delta = if alo == blo && ahi == bhi {
        cubic_hull_restrict(full_delta, alo, ahi)
    } else {
        difference(
            cubic_hull_restrict(ah, alo, ahi),
            cubic_hull_restrict(bh, blo, bhi),
        )
    };
    let mut stack = vec![(delta, 0_u8)];
    // Bound both depth and work on hostile input; a failed certificate only leaves edges
    // available for partial matching. No recursion or input-sized reservation is needed.
    let mut remaining = 4096_u32;
    while let Some((p, depth)) = stack.pop() {
        if p.into_iter().all(|q| q.norm2().hi <= carrier2) {
            continue;
        }
        let [start, _, _, end] = p;
        if start.norm2().lo > carrier2 || end.norm2().lo > carrier2 || depth >= 16 || remaining == 0
        {
            return false;
        }
        remaining -= 1;
        let (left, right) = cubic_hull_split(p, I::point(0.5));
        stack.push((right, depth + 1));
        stack.push((left, depth + 1));
    }
    true
}

// A sign certificate relative to an exact directed line. Only the interval's sign is used:
// axis-aligned lines compare coordinates directly; other lines enclose the determinant.
fn support_side(a: Vec2, b: Vec2, p: Vec2) -> crate::interval::Interval {
    use crate::interval::Interval as I;
    if ![a, b, p].into_iter().all(Vec2::is_finite) || a == b {
        return I::WHOLE;
    }
    let sign = |x: f64, y: f64| {
        if x < y {
            -1.0
        } else if x > y {
            1.0
        } else {
            0.0
        }
    };
    if a.x == b.x {
        return I::point(if b.y > a.y {
            sign(a.x, p.x)
        } else {
            sign(p.x, a.x)
        });
    }
    if a.y == b.y {
        return I::point(if b.x > a.x {
            sign(p.y, a.y)
        } else {
            sign(a.y, p.y)
        });
    }
    if p == a || p == b {
        return I::ZERO;
    }
    I::point(b.x)
        .sub(I::point(a.x))
        .mul(I::point(p.y).sub(I::point(a.y)))
        .sub(
            I::point(b.y)
                .sub(I::point(a.y))
                .mul(I::point(p.x).sub(I::point(a.x))),
        )
}

fn polygon_boundary(region: &Region2) -> Option<&Loop2> {
    if !region.holes.is_empty() || region.outer.segs.len() < 3 {
        return None;
    }
    let boundary = &region.outer;
    if !boundary.joints().all(|(a, b)| a.end() == b.start())
        || !boundary.segs.iter().all(
            |seg| matches!(*seg, Seg2::Line { a, b } if a.is_finite() && b.is_finite() && a != b),
        )
    {
        return None;
    }
    Some(boundary)
}

// A convex polygon is the intersection of its closed inward half-planes. Requiring every
// vertex to be in every half-plane rejects concave boundaries rather than filling their bays.
fn convex_supports(region: &Region2) -> Option<Loop2> {
    let boundary = polygon_boundary(region)?.ccw();
    for edge in &boundary.segs {
        let Seg2::Line { a, b } = *edge else {
            return None;
        };
        let mut strict = false;
        for vertex in boundary.segs.iter().map(Seg2::start) {
            let side = support_side(a, b, vertex);
            if side.lo < 0.0 || !side.is_finite() {
                return None;
            }
            strict |= side.lo > 0.0;
        }
        if !strict {
            return None;
        }
    }
    Some(boundary)
}

fn hull_satisfies(seg: &Seg2, mut inside: impl FnMut(Vec2) -> bool) -> bool {
    match *seg {
        Seg2::Line { a, b } => inside(a) && inside(b),
        Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().all(inside),
        Seg2::Conic { a, apex, b, w } => {
            w.is_finite() && w >= 0.0 && [a, apex, b].into_iter().all(inside)
        }
        Seg2::Bezier { n, p } => {
            (4..=MAX_BEZIER_DEGREE).contains(&usize::from(n))
                && p.get(..=usize::from(n))
                    .is_some_and(|pts| pts.iter().copied().all(inside))
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            use crate::interval::Interval as I;
            // The whole circle's box is a conservative enclosure of any arc. Interval
            // arithmetic keeps its corners outside even when center +/- radius rounds.
            if !center.is_finite()
                || !radius.is_finite()
                || radius < 0.0
                || !start.is_finite()
                || !sweep.is_finite()
            {
                return false;
            }
            let reach = I {
                lo: -radius,
                hi: radius,
            };
            let x = I::point(center.x).add(reach);
            let y = I::point(center.y).add(reach);
            [
                Vec2::new(x.lo, y.lo),
                Vec2::new(x.lo, y.hi),
                Vec2::new(x.hi, y.lo),
                Vec2::new(x.hi, y.hi),
            ]
            .into_iter()
            .all(inside)
        }
    }
}

fn hull_inside_support(a: Vec2, b: Vec2, seg: &Seg2) -> bool {
    hull_satisfies(seg, |p| support_side(a, b, p).lo >= 0.0)
}

// A convex hull disjoint from a polygon's entire boundary has constant containment.
// Separate each boundary edge from the hull by an outline support, then classify one
// hull point by directed ray crossings. Using the outline's lines keeps the certificate
// independent of the drawing axes, including after a turn. A concave outline need not
// keep the hull inside every inward half-plane: different edges can use different supports.
fn hull_inside_polygon(inner: &Loop2, boundary: &Loop2) -> bool {
    let mut probe = None;
    if !inner.segs.iter().all(|seg| {
        hull_satisfies(seg, |p| {
            if probe.is_none() {
                probe = Some(p);
            }
            p.is_finite()
        })
    }) {
        return false;
    }
    let Some(probe) = probe else { return false };
    // Orient each usable support with the full hull strictly on its left. Compute
    // this once per support, rather than revisiting every control for every edge.
    let separators: Vec<(Vec2, Vec2)> = boundary
        .segs
        .iter()
        .filter_map(|support| {
            let Seg2::Line { a, b } = *support else {
                return None;
            };
            let left = |from, to| {
                inner
                    .segs
                    .iter()
                    .all(|seg| hull_satisfies(seg, |p| support_side(from, to, p).lo > 0.0))
            };
            if left(a, b) {
                Some((a, b))
            } else if left(b, a) {
                Some((b, a))
            } else {
                None
            }
        })
        .collect();
    let mut inside = false;
    for edge in &boundary.segs {
        let Seg2::Line { a, b } = *edge else {
            return false;
        };
        let apart = separators.iter().any(|&(from, to)| {
            let sa = support_side(from, to, a);
            let sb = support_side(from, to, b);
            // Both edge ends are in a closed half-plane; the complete control hull
            // must be strictly in the other. Uncertain signs never certify separation.
            sa.is_finite() && sb.is_finite() && sa.hi <= 0.0 && sb.hi <= 0.0
        });
        if !apart {
            return false;
        }
        if (a.y > probe.y) != (b.y > probe.y) {
            let side = support_side(a, b, probe);
            if !side.is_finite() || (side.lo <= 0.0 && side.hi >= 0.0) {
                return false;
            }
            if (b.y > a.y && side.lo > 0.0) || (b.y < a.y && side.hi < 0.0) {
                inside = !inside;
            }
        }
    }
    inside
}

// Only remove exact straight subdivisions, never round a small real bend into a line.
fn continuing_lines(first: Seg2, second: Seg2) -> bool {
    let (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) = (first, second) else {
        return false;
    };
    if b != c || !support_side(a, b, d).is_zero() {
        return false;
    }
    if b.x > a.x {
        d.x > b.x
    } else if b.x < a.x {
        d.x < b.x
    } else if b.y > a.y {
        d.y > b.y
    } else {
        d.y < b.y
    }
}

fn coalesce_polygon_boundary(boundary: Loop2) -> Loop2 {
    let mut segs: Vec<Seg2> = Vec::new();
    for seg in boundary.segs {
        if let Some(last) = segs.last_mut()
            && continuing_lines(*last, seg)
        {
            *last = Seg2::Line {
                a: last.start(),
                b: seg.end(),
            };
        } else {
            segs.push(seg);
        }
    }
    if let Some((&last, &first)) = segs.last().zip(segs.first())
        && continuing_lines(last, first)
    {
        segs.pop();
        if let Some(first) = segs.first_mut() {
            *first = Seg2::Line {
                a: last.start(),
                b: first.end(),
            };
        }
    }
    Loop2 { segs }
}

/// Absorb union regions certified to lie inside a larger, hole-free polygon.
/// Convex containers use each exact curve's control hull in every supporting half-plane.
/// Otherwise outline supports must separate the full hull from every boundary edge;
/// a certified ray crossing classifies one hull point. Nonnegative finite rational weights
/// preserve the hull property; arcs use a whole-circle box. Uncertain containment and containers
/// with holes stay unchanged; no sampled outline or tolerance participates. Only a boundary that absorbs
/// another region has its exact straight subdivisions coalesced. All other regions keep their
/// coordinates, segmentation and order.
pub fn absorb_contained_regions(regions: Vec<Region2>) -> Vec<Region2> {
    if regions.len() < 2 {
        return regions;
    }
    let supports: Vec<Option<Loop2>> = regions.iter().map(convex_supports).collect();
    let boundaries: Vec<Option<&Loop2>> = regions.iter().map(polygon_boundary).collect();
    let areas: Vec<f64> = regions.iter().map(Region2::area).collect();
    let mut absorbed = vec![false; regions.len()];
    let mut containers = vec![false; regions.len()];
    for (i, inner) in regions.iter().enumerate() {
        for (j, outer) in boundaries.iter().enumerate() {
            let Some(outer) = outer else { continue };
            if !areas
                .get(i)
                .zip(areas.get(j))
                .is_some_and(|(a, b)| a.is_finite() && b.is_finite() && b > a)
                || inner.outer.segs.is_empty()
            {
                continue;
            }
            // Keep the established convex certificate first, including its boundary touches.
            let contained = supports
                .get(j)
                .and_then(Option::as_ref)
                .is_some_and(|support| {
                    support.segs.iter().all(|edge| {
                        let Seg2::Line { a, b } = *edge else {
                            return false;
                        };
                        inner
                            .outer
                            .segs
                            .iter()
                            .all(|seg| hull_inside_support(a, b, seg))
                    })
                })
                || hull_inside_polygon(&inner.outer, outer);
            if contained {
                if let Some(value) = absorbed.get_mut(i) {
                    *value = true;
                }
                if let Some(value) = containers.get_mut(j) {
                    *value = true;
                }
                break;
            }
        }
    }
    regions
        .into_iter()
        .zip(absorbed)
        .zip(containers)
        .filter_map(|((mut region, absorbed), container)| {
            if absorbed {
                return None;
            }
            if container {
                region.outer = coalesce_polygon_boundary(region.outer);
            }
            Some(region)
        })
        .collect()
}

/// Largest conic weight [`Seg2Geom::check`] accepts.
const MAX_WEIGHT: f64 = 1e12;

fn require(condition: bool, message: &'static str) -> Result<(), &'static str> {
    if condition { Ok(()) } else { Err(message) }
}

/// Every value finite and at most `max_abs` in size: [`Seg2Geom::check`]'s rule for coordinates, which
/// `section` applies to its planes and contacts too.
pub fn coordinates(
    values: impl IntoIterator<Item = f64>,
    max_abs: f64,
) -> Result<(), &'static str> {
    require(
        values
            .into_iter()
            .all(|v| v.is_finite() && v.abs() <= max_abs),
        "non-finite or excessive coordinate",
    )
}

fn controls(points: &[Vec2], max_abs: f64) -> Result<(), &'static str> {
    coordinates(points.iter().flat_map(|p| [p.x, p.y]), max_abs)?;
    let Some((first, rest)) = points.split_first() else {
        return Err("empty controls");
    };
    require(rest.iter().any(|p| p != first), "collapsed curve")
}

/// Binomial coefficient `C(n, k)` for the small orders the derivative rules need (0 when
/// `k > n`).
pub fn binom(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    (0..k.min(n - k)).fold(1.0, |v, i| v * (n - i) as f64 / (i + 1) as f64)
}

/// Derivatives 1…`order` of the Bézier over `c` (degree `c.len() - 1`) at `t`: the j-th forward
/// difference of the control polygon, scaled by `n!/(n − j)!` and evaluated by de Casteljau.
/// Exact in exact arithmetic, zero above the degree, `None` for non-finite input.
fn bezier_derivatives(c: &[Vec2], t: f64, order: usize) -> Option<Vec<Vec2>> {
    if !t.is_finite() || c.is_empty() || c.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let n = c.len() - 1;
    let mut diffs = c.to_vec();
    let mut scale = 1.0;
    let mut out = Vec::with_capacity(order);
    for j in 1..=order {
        if diffs.len() < 2 {
            out.push(Vec2::ZERO);
            continue;
        }
        diffs = diffs
            .iter()
            .zip(diffs.iter().skip(1))
            .map(|(a, b)| *b - *a)
            .collect();
        scale *= (n + 1 - j) as f64;
        out.push(casteljau(&diffs, t).0 * scale);
    }
    Some(out)
}

/// Gauss–Legendre nodes and weights on [0, 1] (5 points).
const GL5: [(f64, f64); 5] = [
    (0.046_910_077_030_668, 0.118_463_442_528_095),
    (0.230_765_344_947_158, 0.239_314_335_249_683),
    (0.5, 0.284_444_444_444_444),
    (0.769_234_655_052_842, 0.239_314_335_249_683),
    (0.953_089_922_969_332, 0.118_463_442_528_095),
];

/// The largest distance from a point inside `loops` (even-odd) to their sides, by a grid search
/// over their box refined around the best point. Zero for an empty or degenerate outline.
fn max_clearance(loops: &[Ring<Vec2>]) -> f64 {
    const N: usize = 32;
    let sides: Vec<(Vec2, Vec2)> = loops
        .iter()
        .flat_map(|pl| pl.edges().map(|(a, b)| (*a, *b)))
        .filter(|(a, b)| a.dist(*b) > 0.0)
        .collect();
    let corners: Aabb2 = sides.iter().map(|s| s.0).collect();
    if corners.is_empty() {
        return 0.0;
    }
    let Aabb2 { min: lo, max: hi } = corners;
    let inside = |p: Vec2| {
        let mut odd = false;
        for (a, b) in &sides {
            if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
                odd = !odd;
            }
        }
        odd
    };
    let clearance = |p: Vec2| -> f64 {
        if !inside(p) {
            return 0.0;
        }
        sides
            .iter()
            .map(|(a, b)| {
                let ab = *b - *a;
                let t = ((p - *a).dot(ab) / ab.len2()).clamp(0.0, 1.0);
                p.dist(*a + ab * t)
            })
            .fold(f64::INFINITY, f64::min)
    };
    let size = hi - lo;
    let mut best = (0.0, (lo + hi) * 0.5);
    for i in 0..=N {
        for j in 0..=N {
            let p = Vec2::new(
                lo.x + size.x * i as f64 / N as f64,
                lo.y + size.y * j as f64 / N as f64,
            );
            let c = clearance(p);
            if c > best.0 {
                best = (c, p);
            }
        }
    }
    // Refine: try the eight neighbours, halving the step whenever none is better.
    let mut step = size.x.max(size.y) / N as f64;
    for _ in 0..60 {
        if step < size.x.max(size.y) * 1e-9 {
            break;
        }
        let around = [
            (1.0, 0.0),
            (-1.0, 0.0),
            (0.0, 1.0),
            (0.0, -1.0),
            (1.0, 1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
            (-1.0, -1.0),
        ];
        match around
            .iter()
            .map(|(dx, dy)| best.1 + Vec2::new(dx * step, dy * step))
            .map(|p| (clearance(p), p))
            .max_by(|a, b| a.0.total_cmp(&b.0))
        {
            Some(n) if n.0 > best.0 => best = n,
            _ => step *= 0.5,
        }
    }
    best.0
}

/// Most boundary segment pairs [`regions_apart`] compares before it gives up (and says no).
const APART_BUDGET: usize = 50_000_000;

/// One region's outline for [`regions_apart`]: its loops as polylines, their box and a point inside.
struct Outline {
    loops: Vec<Ring<Vec2>>,
    bounds: Aabb2,
    inside: Vec2,
}

/// Whether no two of the regions meet or come within `gap` of each other (their boundaries
/// are farther apart than `gap` and none lies inside another; one inside another's hole is
/// apart). Tools made from them alike (extruded over one interval) are then apart too, and
/// can be cut as one. False when unsure (a degenerate region, too much to compare).
pub fn regions_apart(regions: &[Region2], gap: f64) -> bool {
    if !(gap.is_finite() && gap > 0.0) || regions.len() > 10_000 {
        return false;
    }
    // The polylines lie within `tol` of the curves: boundaries this much farther than the gap
    // apart are apart.
    let tol = gap / 4.0;
    let reach = gap + 2.0 * tol;
    let mut outlines = Vec::with_capacity(regions.len());
    for r in regions {
        let loops: Vec<Ring<Vec2>> = r.loops().map(|l| l.polyline(tol)).collect();
        let Some(outer) = loops.first().filter(|l| l.len() >= 2) else {
            return false;
        };
        if outer.iter().any(|p| !p.is_finite()) {
            return false;
        }
        let bounds = outer.bounds();
        let Some(inside) = outer.first().copied() else {
            return false;
        };
        outlines.push(Outline {
            loops,
            bounds,
            inside,
        });
    }
    let mut order: Vec<usize> = (0..outlines.len()).collect();
    order.sort_by(|&i, &j| {
        let x = |k: usize| outlines.get(k).map_or(0.0, |o| o.bounds.min.x);
        x(i).total_cmp(&x(j))
    });
    let mut work = 0usize;
    for (k, &i) in order.iter().enumerate() {
        let Some(a) = outlines.get(i) else {
            return false;
        };
        for &j in order.iter().skip(k + 1) {
            let Some(b) = outlines.get(j) else {
                return false;
            };
            let (a_box, b_box) = (a.bounds, b.bounds);
            if b_box.min.x > a_box.max.x + reach {
                break;
            }
            if b_box.min.y > a_box.max.y + reach || a_box.min.y > b_box.max.y + reach {
                continue;
            }
            // A boundary point of one inside the other: one holds the other (boundaries that do
            // not come near each other do not cross).
            let (Some(ra), Some(rb)) = (regions.get(i), regions.get(j)) else {
                return false;
            };
            if ra.contains(b.inside) || rb.contains(a.inside) {
                return false;
            }
            for la in &a.loops {
                for lb in &b.loops {
                    work = work.saturating_add(la.len().saturating_mul(lb.len()));
                    if work > APART_BUDGET {
                        return false;
                    }
                    // (Each loop closed: its last point back to its first.)
                    for (p, q) in la.iter().zip(la.iter().skip(1).chain(la.first())) {
                        for (r, s) in lb.iter().zip(lb.iter().skip(1).chain(lb.first())) {
                            if segment_distance(*p, *q, *r, *s) <= reach {
                                return false;
                            }
                        }
                    }
                }
            }
        }
    }
    true
}

/// The distance between segments `ab` and `cd` (0 where they cross).
pub(crate) fn segment_distance(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return 0.0;
    }
    let to = |p: Vec2, s: Vec2, e: Vec2| {
        let v = e - s;
        let len2 = v.dot(v);
        let t = if len2 > 0.0 {
            ((p - s).dot(v) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        p.dist(s + v * t)
    };
    to(a, c, d)
        .min(to(b, c, d))
        .min(to(c, a, b))
        .min(to(d, a, b))
}

/// The edge index and parameter on each side of a crossing, and its point.
type Crossing = (usize, f64, usize, f64, Vec2);

/// Measure the overlap of planar profiles using the caller's exact boundary
/// queries, without constructing the intersection loops.
pub struct RegionClip {
    /// How far apart two ends may be and still close a loop.
    pub close: f64,
    /// The grid spacing for coincident edges and vanishing intervals.
    pub on_grid: f64,
    /// Each crossing's edge index and parameter on each path, then its point.
    /// Parameters are in `0..=1` on the original segments.
    pub crossings: fn(&[Seg2], &[Seg2]) -> Vec<Crossing>,
    /// Whether a point is inside the outline and outside all holes.
    pub contains: fn(&Region2, Vec2) -> bool,
}

impl RegionClip {
    /// One box around the material common to the hole-free `clip` and any of
    /// `regions`, or [`Aabb2::EMPTY`] for no overlap or mere contact. Each loop
    /// must run with material to its left, including the holes.
    pub fn bounds(&self, clip: &Region2, regions: &[Region2]) -> Aabb2 {
        let reach = clip.bounds();
        let mut bounds = Aabb2::EMPTY;
        for region in regions {
            let outer = region
                .outer
                .segs
                .iter()
                .fold(Aabb2::EMPTY, |b, s| b.union(&s.bounds()));
            if !reach.overlaps(&outer) {
                continue;
            }
            // Either boundary can supply an extreme. Once the box covers the
            // entire possible overlap, skip the remaining holes.
            let possible = reach.intersection(&outer);
            for lp in region.loops() {
                if bounds.contains(possible.min) && bounds.contains(possible.max) {
                    break;
                }
                for s in &lp.segs {
                    self.include_inside(&mut bounds, s, clip, reach);
                }
            }
            for s in &clip.outer.segs {
                self.include_inside(&mut bounds, s, region, outer);
            }
        }
        bounds
    }

    /// Include the parts of an edge bounding material common to both.
    /// Between consecutive crossings the whole open interval is on the same side.
    /// An isolated touch supplies no interval, and hence no point to the box.
    fn include_inside(&self, bounds: &mut Aabb2, s: &Seg2, other: &Region2, other_box: Aabb2) {
        let reach = s.bounds();
        let possible = reach.intersection(&other_box);
        if reach.min == reach.max
            || possible.is_empty()
            || (bounds.contains(possible.min) && bounds.contains(possible.max))
        {
            return;
        }
        let near = reach.inflated(self.close);
        let mut edges = Vec::new();
        let mut cuts = vec![0.0, 1.0];
        for e in other
            .loops()
            .flat_map(|l| &l.segs)
            .filter(|e| near.meets(&e.bounds()))
        {
            if s == e {
                *bounds = bounds.union(&reach);
                return;
            }
            if *s == e.reversed() {
                return;
            }
            edges.push(e);
            // Query one pair at a time so crossings shared by adjacent edges
            // stay distinct. Parallel edges have no isolated crossing. Also
            // split at a shared stretch's ends if only one side has a vertex.
            cuts.extend(
                (self.crossings)(std::slice::from_ref(s), std::slice::from_ref(e))
                    .into_iter()
                    .map(|c| c.1),
            );
            for p in [e.start(), e.end()] {
                let t = s.closest_param(p);
                if s.point_at(t).dist(p) <= self.close {
                    cuts.push(t);
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        for pair in cuts.windows(2) {
            let &[a, b] = pair else { continue };
            let (start, mid, end) = (s.point_at(a), s.point_at(a.midpoint(b)), s.point_at(b));
            if start.dist(end) <= self.on_grid && start.dist(mid) <= self.on_grid {
                continue;
            }
            // Measure to the crossings themselves, including any turns between them.
            // Making a separate piece would move splits very close to either end.
            let span = s.bounds_between(a, b);
            if bounds.contains(span.min) && bounds.contains(span.max) {
                continue;
            }
            // Loops run with material on the left (also around holes). Where
            // they coincide, opposite travel means contact only. A ray cast right
            // on such an edge would pick an arbitrary side.
            let shared = edges.iter().find_map(|e| {
                if e.distance_to(mid) > self.on_grid {
                    return None;
                }
                let (u, v) = (e.closest_param(start), e.closest_param(end));
                (u != v
                    && e.point_at(u).dist(start) <= self.close
                    && e.point_at(v).dist(end) <= self.close)
                    .then_some(u < v)
            });
            if shared.unwrap_or_else(|| (self.contains)(other, mid)) {
                *bounds = bounds.union(&span);
            }
        }
    }
}

/// The geometry of a profile segment ([`Seg2`]): evaluation, derivatives, lengths, splits and
/// closest points.
pub trait Seg2Geom {
    /// Checks a segment read from outside before anything evaluates it: every stored coordinate
    /// finite and at most `max_abs` in size (a Bézier's unused slots too, as they are serialized),
    /// a radius in 1e-12..=`max_abs`, an arc's start within ±1e6 radians and its absolute sweep
    /// 1e-12 to one turn (with 1e-12 radians of allowance), a conic weight in 1e-12..=1e12, a
    /// Bézier degree of 4 to [`MAX_BEZIER_DEGREE`], controls not all at one point, and finite
    /// ends. The limits keep evaluation finite; they promise no accuracy. The caller wraps the
    /// message in its own error.
    fn check(&self, max_abs: f64) -> Result<(), &'static str>;
    /// Derivative with respect to the parameter at `t` (Béziers and conics; lines and arcs too).
    fn derivative(&self, t: f64) -> Vec2;
    /// Derivatives 1…`order` with respect to the segment's own parameter at `t`, exactly: a line
    /// and an arc from their analytic form (an arc's are the circular-motion recurrence, zero
    /// curvature terms included), a cubic and a higher-degree piece from the forward differences
    /// of their controls, a conic through the quotient rule of its rational form. A blend curve
    /// reads a reference curve's derivatives here to build a Hermite interpolation, so this is
    /// exact at both ends (`t` = 0 and 1) and `None` — never a wrong number — when `order` is
    /// above [`MAX_DERIVATIVE_ORDER`], `t` is not finite or a value is not finite, as with a
    /// degenerate rational piece.
    fn derivatives(&self, t: f64, order: usize) -> Option<Vec<Vec2>>;
    /// The point it starts at.
    fn start(&self) -> Vec2;
    /// The point it ends at.
    fn end(&self) -> Vec2;
    /// The point at parameter `t` (0 at the start, 1 at the end).
    fn point_at(&self, t: f64) -> Vec2;
    /// The point at parameter one half.
    fn mid(&self) -> Vec2;
    /// Unit tangent at the start (direction of travel).
    fn start_tangent(&self) -> Vec2;
    /// Unit tangent at the end (direction of travel).
    fn end_tangent(&self) -> Vec2;
    /// The same segment run from its end to its start.
    fn reversed(&self) -> Seg2;
    /// The segment with each control point mapped by `f`: exact for any affine map of lines,
    /// Béziers and conics. An arc is returned as it is, so callers go through [`Seg2Geom::mapped`];
    /// only a segment that holds no arc, such as a glyph's outline, takes a map that doesn't keep
    /// shapes.
    fn map_controls(&self, f: impl Fn(Vec2) -> Vec2) -> Seg2;
    /// The segment moved by the similarity `m`, exactly ([`Seg2Geom::mapped`]).
    fn similar(&self, m: &Similarity2) -> Seg2;
    /// The segment under a map of the plane that keeps shapes: `f` moves its points (an arc's centre
    /// and every control point), and `arc` says how it turns an arc (start `angle - start` and the
    /// sweep reversed when mirrored, `angle + start` otherwise; the radius scaled). Points go
    /// through `f` itself, so a map exact on points stays exact.
    fn mapped(&self, f: impl Fn(Vec2) -> Vec2, arc: ArcMap) -> Seg2;
    /// The smallest box round the piece, from its own points, not a polyline's (which falls short
    /// by up to its chord error, #34336): a line's ends; an arc's ends and the quarter points it
    /// passes; a cubic's and a conic's ends and the points where x or y turns, the roots of their
    /// derivatives (a quadratic in t for both, a conic's being the numerator of its quotient rule),
    /// exact to round-off. A higher-degree Bézier's is never smaller than it and larger by at most
    /// a billionth of its largest coordinate: the union of its parts' control boxes, halved until
    /// each lies within the box of the points reached on the curve grown by that much.
    fn bounds(&self) -> Aabb2;
    /// As [`Seg2Geom::bounds`] on the parameter interval `0 <= t0 < t1 <= 1`.
    /// Measuring a span keeps both parameters, even closer to an end than
    /// [`Seg2Geom::MIN_SPLIT`] permits when making separate pieces.
    fn bounds_between(&self, t0: f64, t1: f64) -> Aabb2;
    /// Its length along the curve.
    fn length(&self) -> f64;
    /// The nearest to either end, in parameter, that [`Seg2Geom::split_at`] splits a segment.
    const MIN_SPLIT: f64;
    /// The segment split at parameter `t` in (0, 1), at least [`Seg2Geom::MIN_SPLIT`] from either
    /// end (same kind, exact; conic halves are re-normalised so their end weights stay 1).
    fn split_at(&self, t: f64) -> (Seg2, Seg2);
    /// The part of the segment from parameter `t0` to `t1` (0 <= t0 < t1 <= 1), the same kind: it
    /// starts at `point_at(t0)` and ends at `point_at(t1)`, exactly as [`Seg2Geom::split_at`] there
    /// puts them. A conic's tail after the first split is re-normalised, which moves its parameter:
    /// `t1` is carried into it (its end weights scaled to 1 by the factor `c`, a point at `u` of the
    /// tail is at `u / (u + c (1 - u))`).
    fn part(&self, t0: f64, t1: f64) -> Seg2;
    /// Parameter of the closest point: exact for lines and arcs. The remaining curves are sampled and
    /// refined from every dip in the sampled distance, since the lowest sample can sit on the wrong
    /// part of the curve; the ends count, so a closed segment is searched from both.
    fn closest_param(&self, p: Vec2) -> f64;
    /// How far `p` is from the segment as drawn, not from the rest of its line or circle: the
    /// distance to its closest point ([`Seg2Geom::closest_param`]).
    fn distance_to(&self, p: Vec2) -> f64 {
        self.point_at(self.closest_param(p)).dist(p)
    }
    /// The pieces of the segment that none of `covers` runs along, in order along it, each longer
    /// than `tol`. A cover runs along the segment when its start, middle and end are all within
    /// `tol` of the segment as drawn ([`Seg2Geom::distance_to`]): one that only crosses it, or
    /// touches it, covers nothing. It covers the span between the closest parameters of its two
    /// ends. A segment nothing covers comes back whole, as the one piece. Each piece is a
    /// [`Seg2Geom::part`], so its ends are where [`Seg2Geom::split_at`] puts them.
    fn uncovered_by(&self, covers: &[Seg2], tol: f64) -> Vec<Seg2> {
        let mut covered: Vec<(f64, f64)> = covers
            .iter()
            .filter(|c| {
                [c.start(), c.mid(), c.end()]
                    .iter()
                    .all(|p| self.distance_to(*p) <= tol)
            })
            .map(|c| {
                let (a, b) = (self.closest_param(c.start()), self.closest_param(c.end()));
                (a.min(b), a.max(b))
            })
            .collect();
        covered.sort_by(|a, b| a.0.total_cmp(&b.0));
        // The end of the segment closes the last gap.
        covered.push((1.0, 1.0));
        let mut pieces = Vec::new();
        let mut at = 0.0_f64;
        for (from, to) in covered {
            if from > at {
                let piece = self.part(at, from);
                if piece.length() > tol {
                    pieces.push(piece);
                }
            }
            at = at.max(to);
        }
        pieces
    }
    /// The stretch of this line that lies on the line `other`, which may run on past either end of
    /// it: a cover for [`Seg2Geom::uncovered_by`], which takes only one that lies on the segment all
    /// along. It runs this line's way between the closest points to the ends of `other`, each within
    /// `tol` of `other` as drawn, and is longer than `tol`: lines that only cross or touch share
    /// nothing. `None` unless both are lines.
    fn shared_with(&self, other: &Seg2, tol: f64) -> Option<Seg2>;
    /// The two halves of the segment (same kind, exact).
    fn split_half(&self) -> (Seg2, Seg2);
    /// Contribution to the loop's signed area (shoelace integral ½∮(x dy − y dx)).
    fn area_term(&self) -> f64;
    /// How many equal steps of `t` keep every chord within `tol` (above 0) of the segment, unrounded
    /// and with no floor or cap: an arc by its chord's bulge, the others by the largest second
    /// difference of their controls (Wang's bound).
    fn chords(&self, tol: f64) -> f64;
    /// Polyline approximation (including both end points) with at most `tol` chord error
    /// ([`Seg2Geom::chords`]) in 2 to 4096 pieces, an arc's tolerance at least a millionth of its radius.
    fn polyline(&self, tol: f64) -> Vec<Vec2>;
}

impl Seg2Geom for Seg2 {
    fn check(&self, max_abs: f64) -> Result<(), &'static str> {
        match *self {
            Seg2::Line { a, b } => controls(&[a, b], max_abs)?,
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                return crate::sketch::check_arc(center, radius, start, sweep, max_abs);
            }
            Seg2::Cubic { p0, p1, p2, p3 } => controls(&[p0, p1, p2, p3], max_abs)?,
            Seg2::Conic { a, apex, b, w } => {
                controls(&[a, apex, b], max_abs)?;
                require(
                    w.is_finite() && (MIN_POSITIVE..=MAX_WEIGHT).contains(&w),
                    "conic weight",
                )?;
            }
            Seg2::Bezier { n, ref p } => {
                require(
                    (4..=MAX_BEZIER_DEGREE).contains(&usize::from(n)),
                    "Bezier degree",
                )?;
                // The unused slots are serialized too: reject hidden non-finite/excessive values.
                coordinates(p.iter().flat_map(|q| [q.x, q.y]), max_abs)?;
                controls(p.get(..=usize::from(n)).ok_or("Bezier degree")?, max_abs)?;
            }
        }
        require(
            self.start().is_finite() && self.end().is_finite(),
            "non-finite curve endpoint",
        )
    }
    fn derivative(&self, t: f64) -> Vec2 {
        match *self {
            Seg2::Line { a, b } => b - a,
            Seg2::Arc {
                radius,
                start,
                sweep,
                ..
            } => Vec2::from_angle(start + sweep * t).perp() * (radius * sweep),
            Seg2::Cubic { p0, p1, p2, p3 } => {
                let u = 1.0 - t;
                (p1 - p0) * (3.0 * u * u) + (p2 - p1) * (6.0 * u * t) + (p3 - p2) * (3.0 * t * t)
            }
            Seg2::Conic { a, apex, b, w } => {
                let u = 1.0 - t;
                let (n, d) = (
                    a * (u * u) + apex * (2.0 * w * u * t) + b * (t * t),
                    u * u + 2.0 * w * u * t + t * t,
                );
                let (dn, dd) = (
                    a * (-2.0 * u) + apex * (2.0 * w * (1.0 - 2.0 * t)) + b * (2.0 * t),
                    -2.0 * u + 2.0 * w * (1.0 - 2.0 * t) + 2.0 * t,
                );
                (dn * d - n * dd) / (d * d).max(1e-300)
            }
            Seg2::Bezier { n, ref p } => {
                let c = bez(n, p);
                let diffs: Vec<Vec2> = c
                    .iter()
                    .zip(c.iter().skip(1))
                    .map(|(a, b)| (*b - *a) * (c.len() - 1) as f64)
                    .collect();
                casteljau(&diffs, t).0
            }
        }
    }
    fn derivatives(&self, t: f64, order: usize) -> Option<Vec<Vec2>> {
        if !t.is_finite() || order > MAX_DERIVATIVE_ORDER {
            return None;
        }
        let mut d = match *self {
            Seg2::Line { a, b } => {
                if !a.is_finite() || !b.is_finite() {
                    return None;
                }
                let mut d = vec![b - a];
                d.resize(MAX_DERIVATIVE_ORDER, Vec2::ZERO);
                d
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                if !center.is_finite()
                    || !radius.is_finite()
                    || !start.is_finite()
                    || !sweep.is_finite()
                {
                    return None;
                }
                // Differentiating the radial direction twice returns its negative, so the
                // directions of the successive derivatives are tangential, radial, tangential…
                // with alternating signs, each order picking up one more factor of the sweep.
                let mut v = Vec2::from_angle(start + sweep * t).perp();
                let mut d = Vec::with_capacity(MAX_DERIVATIVE_ORDER);
                for j in 1..=MAX_DERIVATIVE_ORDER {
                    d.push(v * (radius * det::powi(sweep, j as i32)));
                    v = v.perp();
                }
                d
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                bezier_derivatives(&[p0, p1, p2, p3], t, MAX_DERIVATIVE_ORDER)?
            }
            Seg2::Bezier { n, ref p } => bezier_derivatives(bez(n, p), t, MAX_DERIVATIVE_ORDER)?,
            Seg2::Conic { a, apex, b, w } => {
                if !a.is_finite() || !apex.is_finite() || !b.is_finite() || !w.is_finite() {
                    return None;
                }
                // The conic is `N(t) / d(t)` with `N` the quadratic through `a`, `w·apex`, `b` and
                // `d` its weight polynomial; both are evaluated here in the power basis (at the
                // ends `d` = 1, so a join is never singular). The quotient rule in its
                // derivative-of-a-product form gives the higher derivatives: the numerator of
                // `x⁽ʲ⁾` is `N⁽ʲ⁾` minus the terms that already use `d` and a lower `x`.
                let (n0, n1, n2) = (a, apex * (2.0 * w) - a * 2.0, a - apex * (2.0 * w) + b);
                let (e1, e2) = (2.0 * (w - 1.0), 2.0 * (1.0 - w));
                let quotient = |j: usize| match j {
                    0 => n0 + n1 * t + n2 * (t * t),
                    1 => n1 + n2 * (2.0 * t),
                    2 => n2 * 2.0,
                    _ => Vec2::ZERO,
                };
                let weight = |j: usize| match j {
                    0 => 1.0 + e1 * t + e2 * (t * t),
                    1 => e1 + e2 * (2.0 * t),
                    2 => e2 * 2.0,
                    _ => 0.0,
                };
                let den = weight(0);
                if den.abs().partial_cmp(&1e-300) != Some(std::cmp::Ordering::Greater) {
                    return None;
                }
                let mut x = vec![quotient(0) / den];
                for j in 1..=MAX_DERIVATIVE_ORDER {
                    let mut v = quotient(j);
                    // x holds j values here: x[j - i] for i = 1..=j is x read backwards.
                    for (i, xv) in (1..=j).zip(x.iter().rev()) {
                        v -= *xv * (weight(i) * binom(j, i));
                    }
                    x.push(v / den);
                }
                x.remove(0);
                x
            }
        };
        d.truncate(order);
        d.iter().all(|q| q.is_finite()).then_some(d)
    }
    fn start(&self) -> Vec2 {
        crate::sketch::seg_start(self)
    }
    fn end(&self) -> Vec2 {
        crate::sketch::seg_end(self)
    }
    fn point_at(&self, t: f64) -> Vec2 {
        crate::sketch::seg_point_at(self, t)
    }
    fn mid(&self) -> Vec2 {
        self.point_at(0.5)
    }
    fn start_tangent(&self) -> Vec2 {
        crate::sketch::seg_start_tangent(self)
    }
    fn end_tangent(&self) -> Vec2 {
        crate::sketch::seg_end_tangent(self)
    }
    fn reversed(&self) -> Seg2 {
        crate::sketch::seg_reversed(self)
    }
    fn map_controls(&self, f: impl Fn(Vec2) -> Vec2) -> Seg2 {
        match *self {
            Seg2::Line { a, b } => Seg2::Line { a: f(a), b: f(b) },
            Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
                p0: f(p0),
                p1: f(p1),
                p2: f(p2),
                p3: f(p3),
            },
            Seg2::Conic { a, apex, b, w } => Seg2::Conic {
                a: f(a),
                apex: f(apex),
                b: f(b),
                w,
            },
            Seg2::Bezier { n, mut p } => {
                p.iter_mut()
                    .take(usize::from(n) + 1)
                    .for_each(|q| *q = f(*q));
                Seg2::Bezier { n, p }
            }
            arc @ Seg2::Arc { .. } => arc,
        }
    }
    fn similar(&self, m: &Similarity2) -> Seg2 {
        self.mapped(
            |p| m.apply(p),
            ArcMap {
                angle: m.angle(),
                mirrored: false,
                scale: m.scale(),
            },
        )
    }
    fn mapped(&self, f: impl Fn(Vec2) -> Vec2, arc: ArcMap) -> Seg2 {
        let ArcMap {
            angle,
            mirrored,
            scale,
        } = arc;
        match *self {
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => {
                let (start, sweep) = if mirrored {
                    (angle - start, -sweep)
                } else {
                    (angle + start, sweep)
                };
                Seg2::Arc {
                    center: f(center),
                    radius: radius * scale,
                    start,
                    sweep,
                }
            }
            _ => self.map_controls(f),
        }
    }
    fn bounds(&self) -> Aabb2 {
        self.bounds_between(0.0, 1.0)
    }
    fn bounds_between(&self, t0: f64, t1: f64) -> Aabb2 {
        let interval = [t0, t1];
        match *self {
            Seg2::Line { .. } => end_box(self, interval),
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => crate::sketch::arc_bounds(center, radius, start + sweep * t0, sweep * (t1 - t0)),
            Seg2::Cubic { p0, p1, p2, p3 } => {
                // A third of the derivative: d0 (1 - t)² + 2 d1 (1 - t) t + d2 t².
                let (d0, d1, d2) = (p1 - p0, p2 - p1, p3 - p2);
                turning_box(self, interval, d0 - d1 * 2.0 + d2, (d1 - d0) * 2.0, d0)
            }
            Seg2::Conic { a, apex, b, w } => {
                // The conic is N(t) / d(t) in the power basis ([`Seg2Geom::derivatives`]); the
                // numerator of its derivative, N' d - N d', loses its cubic terms.
                let (n0, n1, n2) = (a, apex * (2.0 * w) - a * 2.0, a - apex * (2.0 * w) + b);
                let (e1, e2) = (2.0 * (w - 1.0), 2.0 * (1.0 - w));
                turning_box(
                    self,
                    interval,
                    n2 * e1 - n1 * e2,
                    (n2 - n0 * e2) * 2.0,
                    n1 - n0 * e1,
                )
            }
            Seg2::Bezier { n, ref p } => {
                // Restrict the control polygon to [0, t1], then keep its tail from t0.
                let controls = bez(n, p);
                let head = (t1 < 1.0).then(|| casteljau(controls, t1).1);
                let controls = head.as_deref().unwrap_or(controls);
                if t0 > 0.0 {
                    halved_box(&casteljau(controls, t0 / t1).2)
                } else {
                    halved_box(controls)
                }
            }
        }
    }
    fn length(&self) -> f64 {
        match *self {
            Seg2::Line { a, b } => a.dist(b),
            Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
            Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => {
                integrate(self, |s, t| s.derivative(t).len())
            }
        }
    }
    const MIN_SPLIT: f64 = 1e-9;
    fn split_at(&self, t: f64) -> (Seg2, Seg2) {
        let t = t.clamp(Self::MIN_SPLIT, 1.0 - Self::MIN_SPLIT);
        match *self {
            Seg2::Line { a, b } => {
                let m = a.lerp(b, t);
                (Seg2::Line { a, b: m }, Seg2::Line { a: m, b })
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => (
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: sweep * t,
                },
                Seg2::Arc {
                    center,
                    radius,
                    start: start + sweep * t,
                    sweep: sweep * (1.0 - t),
                },
            ),
            Seg2::Cubic { p0, p1, p2, p3 } => {
                let (a, b, c) = (p0.lerp(p1, t), p1.lerp(p2, t), p2.lerp(p3, t));
                let (d, e) = (a.lerp(b, t), b.lerp(c, t));
                let m = d.lerp(e, t);
                (
                    Seg2::Cubic {
                        p0,
                        p1: a,
                        p2: d,
                        p3: m,
                    },
                    Seg2::Cubic {
                        p0: m,
                        p1: e,
                        p2: c,
                        p3,
                    },
                )
            }
            Seg2::Conic { a, apex, b, w } => {
                // Homogeneous de Casteljau: (a, 1), (w·apex, w), (b, 1).
                let h = |p: Vec2, wt: f64| (p * wt, wt);
                let lerp = |x: (Vec2, f64), y: (Vec2, f64)| {
                    (x.0 * (1.0 - t) + y.0 * t, x.1 * (1.0 - t) + y.1 * t)
                };
                let (p0, p1, p2) = (h(a, 1.0), h(apex, w), h(b, 1.0));
                let (q0, q1) = (lerp(p0, p1), lerp(p1, p2));
                let r = lerp(q0, q1);
                let pt = |x: (Vec2, f64)| x.0 / x.1.max(1e-300);
                let m = pt(r);
                (
                    Seg2::Conic {
                        a,
                        apex: pt(q0),
                        b: m,
                        w: q0.1 / r.1.max(1e-300).sqrt(),
                    },
                    Seg2::Conic {
                        a: m,
                        apex: pt(q1),
                        b,
                        w: q1.1 / r.1.max(1e-300).sqrt(),
                    },
                )
            }
            Seg2::Bezier { n, ref p } => {
                let (_, l, r) = casteljau(bez(n, p), t);
                let mk = |c: &[Vec2]| bezier(c).unwrap_or(*self);
                (mk(&l), mk(&r))
            }
        }
    }
    fn part(&self, t0: f64, t1: f64) -> Seg2 {
        let tail = if t0 > 0.0 { self.split_at(t0).1 } else { *self };
        if t1 >= 1.0 {
            return tail;
        }
        let u = (t1 - t0) / (1.0 - t0);
        let s = match *self {
            Seg2::Conic { w, .. } if t0 > 0.0 => {
                let c = ((1.0 - t0) * (1.0 - t0) + 2.0 * w * t0 * (1.0 - t0) + t0 * t0).sqrt();
                u / (u + c * (1.0 - u))
            }
            _ => u,
        };
        tail.split_at(s).0
    }
    fn closest_param(&self, p: Vec2) -> f64 {
        const N: usize = 64;
        let finite = |p: Vec2| p.x.is_finite() && p.y.is_finite();
        match *self {
            Seg2::Line { a, b } if finite(a) && finite(b) && finite(p) => {
                let d = b - a;
                if a == b {
                    return 0.0;
                }
                let denominator = d.len2();
                let t = (p - a).dot(d) / denominator;
                if denominator > 0.0 && denominator.is_finite() && t.is_finite() {
                    return t.clamp(0.0, 1.0);
                }
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } if radius > 0.0 && sweep != 0.0 => {
                let angle = (p - center).angle();
                let along = if sweep > 0.0 {
                    (angle - start).rem_euclid(TAU)
                } else {
                    (start - angle).rem_euclid(TAU)
                };
                if along <= sweep.abs() {
                    return along / sweep.abs();
                }
                return if self.start().dist(p) <= self.end().dist(p) {
                    0.0
                } else {
                    1.0
                };
            }
            _ => {}
        }
        let at = |i: usize| i as f64 / N as f64;
        let dist: [f64; N + 1] = std::array::from_fn(|i| self.point_at(at(i)).dist(p));
        // Refined from sample `i`, within its neighbours.
        let refine = |i: usize| {
            let t = newton_closest(self, p, at(i), at(i.saturating_sub(1)), at((i + 1).min(N)));
            (t, self.point_at(t).dist(p))
        };
        let lowest = dist
            .iter()
            .enumerate()
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(i, _)| i);
        let (mut t, mut near) = refine(lowest);
        let below = |i: usize, j: usize| dist.get(i).zip(dist.get(j)).is_some_and(|(a, b)| a < b);
        let not_above =
            |i: usize, j: usize| dist.get(i).zip(dist.get(j)).is_some_and(|(a, b)| a <= b);
        for i in (0..=N).filter(|&i| {
            i != lowest && (i == 0 || below(i, i - 1)) && (i == N || not_above(i, i + 1))
        }) {
            let (other, d) = refine(i);
            // Clearly nearer only: two parts of a curve the same distance away keep the first answer.
            if d + 1e-12 * (1.0 + d) < near {
                (t, near) = (other, d);
            }
        }
        t
    }
    fn shared_with(&self, other: &Seg2, tol: f64) -> Option<Seg2> {
        let (Seg2::Line { .. }, Seg2::Line { .. }) = (self, other) else {
            return None;
        };
        let (s, e) = (
            self.closest_param(other.start()),
            self.closest_param(other.end()),
        );
        let (a, b) = (self.point_at(s.min(e)), self.point_at(s.max(e)));
        let on_other = other.distance_to(a) <= tol && other.distance_to(b) <= tol;
        (on_other && a.dist(b) > tol).then_some(Seg2::Line { a, b })
    }
    fn split_half(&self) -> (Seg2, Seg2) {
        match *self {
            Seg2::Line { a, b } => {
                let m = a.lerp(b, 0.5);
                (Seg2::Line { a, b: m }, Seg2::Line { a: m, b })
            }
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            } => (
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: sweep / 2.0,
                },
                Seg2::Arc {
                    center,
                    radius,
                    start: start + sweep / 2.0,
                    sweep: sweep / 2.0,
                },
            ),
            Seg2::Cubic { p0, p1, p2, p3 } => {
                let (a, b, c) = (p0.lerp(p1, 0.5), p1.lerp(p2, 0.5), p2.lerp(p3, 0.5));
                let (d, e) = (a.lerp(b, 0.5), b.lerp(c, 0.5));
                let m = d.lerp(e, 0.5);
                (
                    Seg2::Cubic {
                        p0,
                        p1: a,
                        p2: d,
                        p3: m,
                    },
                    Seg2::Cubic {
                        p0: m,
                        p1: e,
                        p2: c,
                        p3,
                    },
                )
            }
            Seg2::Conic { a, apex, b, w } => {
                // Rational de Casteljau at the middle, weights normalised to 1 at the ends.
                let m = self.point_at(0.5);
                let w2 = ((1.0 + w) / 2.0).max(0.0).sqrt();
                let (l, r) = ((a + apex * w) / (1.0 + w), (apex * w + b) / (1.0 + w));
                (
                    Seg2::Conic {
                        a,
                        apex: l,
                        b: m,
                        w: w2,
                    },
                    Seg2::Conic {
                        a: m,
                        apex: r,
                        b,
                        w: w2,
                    },
                )
            }
            Seg2::Bezier { .. } => self.split_at(0.5),
        }
    }
    fn area_term(&self) -> f64 {
        match *self {
            Seg2::Line { a, b } => 0.5 * a.cross(b),
            Seg2::Arc { radius, sweep, .. } => {
                let (a, b) = (self.start(), self.end());
                // Chord term plus the circular segment between chord and arc.
                0.5 * a.cross(b) + 0.5 * radius * radius * (sweep - det::sin(sweep))
            }
            Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => {
                integrate(self, |s, t| 0.5 * s.point_at(t).cross(s.derivative(t)))
            }
        }
    }
    fn chords(&self, tol: f64) -> f64 {
        crate::sketch::seg_chords(self, tol)
    }
    fn polyline(&self, tol: f64) -> Vec<Vec2> {
        crate::sketch::seg_polyline(self, tol)
    }
}

/// The geometry of a profile loop ([`Loop2`]): area, orientation, containment and polylines.
pub trait Loop2Geom {
    /// The radius of the largest circle inside the loop, to about `tol` ([`Region2Geom::inradius`]).
    fn inradius(&self, tol: f64) -> f64;
    /// Signed area: positive when counter-clockwise.
    fn signed_area(&self) -> f64;
    /// The same loop run the other way round.
    fn reversed(&self) -> Loop2;
    /// Whether the loop runs counter-clockwise ([`Loop2::ccw`] keeps it as it is).
    fn is_ccw(&self) -> bool;
    /// Counter-clockwise copy.
    fn ccw(&self) -> Loop2;
    /// Each segment with the next and the last with the first: the loop's joints, where one
    /// segment should end on the start of the next.
    fn joints(&self) -> impl Iterator<Item = (&Seg2, &Seg2)> + Clone;
    /// The loop as a polyline within `tol`: each segment's points but its last, which the next
    /// segment starts on.
    fn polyline(&self, tol: f64) -> Ring<Vec2>;
    /// Even-odd point containment against the polyline approximation.
    fn contains(&self, p: Vec2) -> bool;
    /// Area-weighted centroid (of the polyline approximation).
    fn centroid(&self) -> Vec2;
    /// Closed within `tol`?
    fn is_closed(&self, tol: f64) -> bool;
}

impl Loop2Geom for Loop2 {
    fn inradius(&self, tol: f64) -> f64 {
        max_clearance(&[self.polyline(tol)])
    }
    fn signed_area(&self) -> f64 {
        // Summed about the loop's first point, not the origin: far from the origin each term
        // about the origin is the distance squared, and its rounding swamps a small loop's area.
        let Some(o) = self.segs.first().map(Seg2::start) else {
            return 0.0;
        };
        self.segs
            .iter()
            .map(|s| s.mapped(|p| p - o, ArcMap::turn(0.0, false)).area_term())
            .sum()
    }
    fn reversed(&self) -> Loop2 {
        Loop2 {
            segs: self.segs.iter().rev().map(Seg2::reversed).collect(),
        }
    }
    fn is_ccw(&self) -> bool {
        self.signed_area() >= 0.0
    }
    fn ccw(&self) -> Loop2 {
        if self.is_ccw() {
            self.clone()
        } else {
            self.reversed()
        }
    }
    fn joints(&self) -> impl Iterator<Item = (&Seg2, &Seg2)> + Clone {
        crate::ring::around(&self.segs)
    }
    fn polyline(&self, tol: f64) -> Ring<Vec2> {
        self.segs
            .iter()
            .flat_map(|s| {
                let p = s.polyline(tol);
                let n = p.len().saturating_sub(1);
                p.into_iter().take(n)
            })
            .collect()
    }
    fn contains(&self, p: Vec2) -> bool {
        self.polyline(CONTAINS_TOL).contains(p)
    }
    fn centroid(&self) -> Vec2 {
        let poly = self.polyline(1e-3);
        let n = poly.len();
        // Measured from the first point, as the area is.
        let o = poly.first().copied().unwrap_or_default();
        let (mut a2, mut c) = (0.0, Vec2::ZERO);
        for i in 0..n {
            let (Some(p), Some(q)) = (poly.get(i), poly.get((i + 1) % n)) else {
                continue;
            };
            let (p, q) = (*p - o, *q - o);
            let k = p.cross(q);
            a2 += k;
            c += (p + q) * k;
        }
        if a2.abs() < 1e-15 {
            o
        } else {
            o + c / (3.0 * a2)
        }
    }
    fn is_closed(&self, tol: f64) -> bool {
        let n = self.segs.len();
        n > 0
            && (0..n).all(|i| match (self.segs.get(i), self.segs.get((i + 1) % n)) {
                (Some(a), Some(b)) => a.end().dist(b.start()) <= tol,
                _ => false,
            })
    }
}

/// The geometry of a profile region ([`Region2`]): area, containment, inradius and triangles.
pub trait Region2Geom {
    /// The area inside the outer loop less the holes'.
    fn area(&self) -> f64;
    /// A point strictly inside the region (for picking and labels).
    fn interior_point(&self) -> Vec2;
    /// Whether `p` lies inside the region.
    fn contains(&self, p: Vec2) -> bool;
    /// The region ready to test many points: [`Region2Geom::contains`] makes its loops' polylines
    /// again for each.
    fn prepared(&self) -> PreparedRegion2<'_>;
    /// The radius of the largest circle inside the region: how far its sides can move inwards
    /// before they meet (a taper going in closes it there). Found by a grid search refined
    /// around the best point, to about `tol`.
    fn inradius(&self, tol: f64) -> f64;
    /// Triangles covering the region (for filled display), by slabs between the vertex
    /// heights: inside each slab the boundary edges don't cross, so consecutive crossings pair
    /// up into trapezoids.
    fn triangulate(&self, tol: f64) -> Vec<[Vec2; 3]>;
    /// The region's centre of area.
    fn centroid(&self) -> Vec2;
    /// The smallest box round the region: its pieces' boxes ([`Seg2Geom::bounds`]) together, so
    /// it follows a curve, not its control points (holes included, though they lie inside). Empty
    /// for a region with no pieces.
    fn bounds(&self) -> Aabb2;
}

/// The chord error of the polylines a point is tested against.
const CONTAINS_TOL: f64 = 1e-3;

/// A region ready to test many points ([`Region2Geom::prepared`]): each loop's polyline is made
/// once, a hole's when a point inside the outer loop first needs it.
#[derive(Clone, Debug)]
pub struct PreparedRegion2<'a> {
    outer: Ring<Vec2>,
    holes: Vec<(&'a Loop2, OnceCell<Ring<Vec2>>)>,
}

impl PreparedRegion2<'_> {
    /// Whether `p` lies inside the region.
    pub fn contains(&self, p: Vec2) -> bool {
        self.outer.contains(p)
            && !self
                .holes
                .iter()
                .any(|(h, poly)| poly.get_or_init(|| h.polyline(CONTAINS_TOL)).contains(p))
    }
}

impl Region2Geom for Region2 {
    fn area(&self) -> f64 {
        self.outer.signed_area().abs()
            - self
                .holes
                .iter()
                .map(|h| h.signed_area().abs())
                .sum::<f64>()
    }
    fn interior_point(&self) -> Vec2 {
        let c = self.centroid();
        if self.contains(c) {
            return c;
        }
        // Scan a few horizontal lines for the midpoint of the widest inside span.
        let poly = self.outer.polyline(1e-2);
        let (mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in &poly {
            y0 = y0.min(p.y);
            y1 = y1.max(p.y);
        }
        for k in 1..16 {
            let y = y0 + (y1 - y0) * f64::from(k) / 16.0;
            let mut xs: Vec<f64> = Vec::new();
            for l in self.loops() {
                let pl = l.polyline(1e-2);
                let n = pl.len();
                for i in 0..n {
                    let (Some(a), Some(b)) = (pl.get(i), pl.get((i + 1) % n)) else {
                        continue;
                    };
                    if (a.y > y) != (b.y > y) {
                        xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                    }
                }
            }
            xs.sort_by(f64::total_cmp);
            for w in xs.chunks(2) {
                if let [a, b] = w {
                    let p = Vec2::new((a + b) * 0.5, y);
                    if self.contains(p) {
                        return p;
                    }
                }
            }
        }
        c
    }
    fn contains(&self, p: Vec2) -> bool {
        self.prepared().contains(p)
    }
    fn prepared(&self) -> PreparedRegion2<'_> {
        PreparedRegion2 {
            outer: self.outer.polyline(CONTAINS_TOL),
            holes: self.holes.iter().map(|h| (h, OnceCell::new())).collect(),
        }
    }
    fn inradius(&self, tol: f64) -> f64 {
        let loops: Vec<Ring<Vec2>> = self.loops().map(|l| l.polyline(tol)).collect();
        max_clearance(&loops)
    }
    fn triangulate(&self, tol: f64) -> Vec<[Vec2; 3]> {
        let mut edges: Vec<(Vec2, Vec2)> = Vec::new();
        for l in self.loops() {
            let pl = l.polyline(tol);
            let n = pl.len();
            for i in 0..n {
                let (Some(a), Some(b)) = (pl.get(i), pl.get((i + 1) % n)) else {
                    continue;
                };
                if (a.y - b.y).abs() > 1e-12 {
                    edges.push(if a.y < b.y { (*a, *b) } else { (*b, *a) });
                }
            }
        }
        if edges.len() > 20_000 {
            return Vec::new();
        }
        let mut ys: Vec<f64> = edges.iter().flat_map(|(a, b)| [a.y, b.y]).collect();
        ys.sort_by(f64::total_cmp);
        ys.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
        let x_at =
            |e: &(Vec2, Vec2), y: f64| e.0.x + (y - e.0.y) / (e.1.y - e.0.y) * (e.1.x - e.0.x);
        // Sweep upward: an edge joins the slabs once its lower end is passed and leaves after
        // its upper end, so each slab sorts only the edges crossing it (a finely sampled ring
        // has hundreds of slabs and edges, but four edges in each slab).
        edges.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let mut next = 0;
        let mut span: Vec<&(Vec2, Vec2)> = Vec::new();
        let mut out = Vec::new();
        for (&y0, &y1) in ys.iter().zip(ys.iter().skip(1)) {
            let ym = (y0 + y1) * 0.5;
            while let Some(e) = edges.get(next)
                && e.0.y <= ym
            {
                span.push(e);
                next += 1;
            }
            span.retain(|e| e.1.y >= ym);
            span.sort_by(|a, b| x_at(a, ym).total_cmp(&x_at(b, ym)));
            for pair in span.chunks(2) {
                let [l, r] = pair else { continue };
                let (a, b) = (Vec2::new(x_at(l, y0), y0), Vec2::new(x_at(r, y0), y0));
                let (c, d) = (Vec2::new(x_at(r, y1), y1), Vec2::new(x_at(l, y1), y1));
                out.push([a, b, c]);
                out.push([a, c, d]);
            }
        }
        out
    }
    fn centroid(&self) -> Vec2 {
        // Moments about the outer loop's first point, so that they keep their digits far from
        // the origin.
        let o = self.outer.segs.first().map(Seg2::start).unwrap_or_default();
        let ao = self.outer.signed_area().abs();
        let mut c = (self.outer.centroid() - o) * ao;
        let mut a = ao;
        for h in &self.holes {
            let ah = h.signed_area().abs();
            c -= (h.centroid() - o) * ah;
            a -= ah;
        }
        if a.abs() < 1e-15 {
            self.outer.centroid()
        } else {
            o + c / a
        }
    }
    fn bounds(&self) -> Aabb2 {
        self.loops()
            .flat_map(|l| &l.segs)
            .fold(Aabb2::EMPTY, |b, s| b.union(&s.bounds()))
    }
}

// Helpers of Seg2Geom.
/// Keep the stored endpoints at the ends of the full segment.
fn end_box(seg: &Seg2, interval: [f64; 2]) -> Aabb2 {
    interval
        .into_iter()
        .map(|t| match t {
            0.0 => seg.start(),
            1.0 => seg.end(),
            _ => seg.point_at(t),
        })
        .collect()
}

/// Include each turn of x or y inside the interval. Solve on the original curve
/// so even a rational piece keeps its parameter.
fn turning_box(seg: &Seg2, interval: [f64; 2], a: Vec2, b: Vec2, c: Vec2) -> Aabb2 {
    let mut bounds = end_box(seg, interval);
    for t in roots_inside(interval, a.x, b.x, c.x)
        .into_iter()
        .chain(roots_inside(interval, a.y, b.y, c.y))
        .flatten()
    {
        bounds.add(seg.point_at(t));
    }
    bounds
}

/// The roots of `a t² + b t + c` strictly inside `(lo, hi)`, by the form that loses no digits to
/// cancellation (`q = -(b + sign(b) √disc) / 2`, roots `q / a` and `c / q`); a linear or a
/// constant one has its root, or none, as `q / a` or `c / q` is not finite.
fn roots_inside([lo, hi]: [f64; 2], a: f64, b: f64, c: f64) -> [Option<f64>; 2] {
    let disc = b * b - 4.0 * a * c;
    if disc.is_nan() || disc < 0.0 {
        return [None, None];
    }
    let q = -0.5 * (b + det::sqrt(disc).copysign(b));
    let inside = |t: f64| (t > lo && t < hi).then_some(t);
    [inside(q / a), inside(c / q)]
}

/// Most halvings [`halved_box`] makes: past them, the parts left keep their control boxes, which
/// still hold them.
const MAX_BOX_HALVINGS: usize = 1024;

/// The box round a Bézier piece of controls `c`, never smaller than it: the piece is halved until
/// each part's control box (which holds the part) lies within the box of the points reached on
/// the curve, its ends and every halving point, grown by a billionth of its largest coordinate;
/// the answer is the union of those parts' boxes, so it exceeds the curve's own by at most that.
fn halved_box(c: &[Vec2]) -> Aabb2 {
    let hull = |c: &[Vec2]| c.iter().copied().collect::<Aabb2>();
    let eps = 1e-9
        * c.iter()
            .fold(1.0_f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    let mut reached: Aabb2 = [c.first(), c.last()]
        .into_iter()
        .flatten()
        .copied()
        .collect();
    let mut bounds = reached;
    let mut parts = vec![c.to_vec()];
    let mut halvings = 0;
    while let Some(part) = parts.pop() {
        let b = hull(&part);
        let settled = b.min.x >= reached.min.x - eps
            && b.min.y >= reached.min.y - eps
            && b.max.x <= reached.max.x + eps
            && b.max.y <= reached.max.y + eps;
        if settled || halvings >= MAX_BOX_HALVINGS {
            bounds = bounds.union(&b);
            continue;
        }
        halvings += 1;
        let (mid, left, right) = casteljau(&part, 0.5);
        reached.add(mid);
        parts.push(left);
        parts.push(right);
    }
    bounds
}

/// Newton's method for the parameter of the point nearest `p`, from `t`, within `[lo, hi]`: the
/// range closes in on the minimum, and a step that leaves it bisects.
fn newton_closest(seg: &Seg2, p: Vec2, mut t: f64, mut lo: f64, mut hi: f64) -> f64 {
    for _ in 0..30 {
        let (q, d) = (seg.point_at(t), seg.derivative(t));
        let (d2, h) = (
            (seg.derivative((t + 1e-6).min(1.0)) - seg.derivative((t - 1e-6).max(0.0))) / 2e-6,
            q - p,
        );
        let f = h.dot(d);
        let df = d.dot(d) + h.dot(d2);
        if f < 0.0 {
            lo = t;
        } else if f > 0.0 {
            hi = t;
        } else {
            break;
        }
        let step = t - f / df;
        // Arrived, even where the step rounds to the end of the range it has just closed.
        if (step - t).abs() < 1e-14 {
            break;
        }
        t = if step > lo && step < hi {
            step
        } else {
            0.5 * (lo + hi)
        };
    }
    t
}
/// ∫₀¹ f(t) dt by composite Gauss–Legendre (16 pieces of 5 points).
fn integrate(seg: &Seg2, f: impl Fn(&Seg2, f64) -> f64) -> f64 {
    let n = 16;
    let mut sum = 0.0;
    for k in 0..n {
        let (t0, h) = (f64::from(k) / f64::from(n), 1.0 / f64::from(n));
        for (x, w) in GL5 {
            sum += w * h * f(seg, t0 + x * h);
        }
    }
    sum
}

// The distance-to-segment neighborhood is convex. De Casteljau control hulls
// therefore certify a bound on the whole curve, not just sampled positions.
// Projection along the chord is continuous from one end to the other, so the
// same bound holds in both directions between the curve and the replacement.
fn cubic_near_chord(points: [Vec2; 4], a: Vec2, b: Vec2, tolerance: f64, depth: u8) -> bool {
    let chord = b - a;
    let length = chord.len();
    if length <= 1e-12 || tolerance <= 0.0 {
        return false;
    }
    let near = |p: Vec2| {
        let along = (p - a).dot(chord) / length;
        let across = (p - a).cross(chord).abs() / length;
        // L1 bounds Euclidean distance, including beyond either end.
        across + (-along).max(0.0) + (along - length).max(0.0) <= tolerance
    };
    if points.iter().all(|p| near(*p)) {
        return true;
    }
    if depth == 0 {
        return false;
    }
    let [p0, p1, p2, p3] = points;
    let q0 = (p0 + p1) * 0.5;
    let q1 = (p1 + p2) * 0.5;
    let q2 = (p2 + p3) * 0.5;
    let r0 = (q0 + q1) * 0.5;
    let r1 = (q1 + q2) * 0.5;
    let mid = (r0 + r1) * 0.5;
    cubic_near_chord([p0, q0, r0, mid], a, b, tolerance, depth - 1)
        && cubic_near_chord([mid, r1, q2, p3], a, b, tolerance, depth - 1)
}

/// Certify a short or reversing cubic's replacement by its chord, with clearance
/// from other contours. Control hull boxes enclose lines and polynomial Beziers;
/// unsupported segments conservatively prevent cleanup.
pub fn cubic_cleanup_chord(points: [Vec2; 4], tolerance: f64, others: &[Vec<Seg2>]) -> bool {
    if !tolerance.is_finite() || !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return false;
    }
    let [a, c1, c2, b] = points;
    let chord = b - a;
    let start = c1 - a;
    let end = b - c2;
    let middle = c2 - c1;
    let suspect = start.dot(chord) < 0.0
        || end.dot(chord) < 0.0
        || start.dot(middle) < 0.0
        || end.dot(middle) < 0.0
        || (start.len() > 0.0 && start.len() < tolerance)
        || (end.len() > 0.0 && end.len() < tolerance);
    if !suspect || !cubic_near_chord(points, a, b, tolerance, 10) {
        return false;
    }
    others.iter().flatten().all(|seg| {
        let controls = match seg {
            Seg2::Line { a, b } => vec![*a, *b],
            Seg2::Cubic { p0, p1, p2, p3 } => vec![*p0, *p1, *p2, *p3],
            Seg2::Conic { a, apex, b, w } if *w > 0.0 => vec![*a, *apex, *b],
            _ => return false,
        };
        if !controls.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
            return false;
        }
        // Disjoint expanded boxes prove Euclidean clearance greater than the
        // cleanup bound. Failure to prove clearance retains the original curve.
        let min_x = controls.iter().fold(f64::INFINITY, |v, p| v.min(p.x));
        let max_x = controls.iter().fold(f64::NEG_INFINITY, |v, p| v.max(p.x));
        let min_y = controls.iter().fold(f64::INFINITY, |v, p| v.min(p.y));
        let max_y = controls.iter().fold(f64::NEG_INFINITY, |v, p| v.max(p.y));
        max_x < a.x.min(b.x) - tolerance
            || min_x > a.x.max(b.x) + tolerance
            || max_y < a.y.min(b.y) - tolerance
            || min_y > a.y.max(b.y) + tolerance
    })
}

/// [`cubic_cleanup_chord`] for a quadratic Bezier (its start, apex and end), as the same curve one
/// degree up. Only a curve that turns back past one of its ends qualifies; a short or flat one that
/// runs forward all the way never does.
pub fn quadratic_cleanup_chord(points: [Vec2; 3], tolerance: f64, others: &[Vec<Seg2>]) -> bool {
    let [a, apex, b] = points;
    let chord = b - a;
    if (apex - a).dot(chord) >= 0.0 && (b - apex).dot(chord) >= 0.0 {
        return false;
    }
    let raised = [
        a,
        a + (apex - a) * (2.0 / 3.0),
        b + (apex - b) * (2.0 / 3.0),
        b,
    ];
    cubic_cleanup_chord(raised, tolerance, others)
}

// A pair of outward-rounded coordinates. Every subdivision below encloses the
// exact restriction of the input cubic, including de Casteljau rounding.
#[derive(Clone, Copy)]
struct CubicHullPoint(crate::interval::Interval, crate::interval::Interval);

impl CubicHullPoint {
    fn point(p: Vec2) -> Self {
        Self(
            crate::interval::Interval::point(p.x),
            crate::interval::Interval::point(p.y),
        )
    }
    fn add(self, b: Self) -> Self {
        Self(self.0.add(b.0), self.1.add(b.1))
    }
    fn sub(self, b: Self) -> Self {
        Self(self.0.sub(b.0), self.1.sub(b.1))
    }
    fn scale(self, s: crate::interval::Interval) -> Self {
        Self(self.0.mul(s), self.1.mul(s))
    }
    fn cross(self, b: Self) -> crate::interval::Interval {
        self.0.mul(b.1).sub(self.1.mul(b.0))
    }
    fn norm2(self) -> crate::interval::Interval {
        self.0.square().add(self.1.square())
    }
    fn mid(self) -> Vec2 {
        Vec2::new(
            self.0.lo * 0.5 + self.0.hi * 0.5,
            self.1.lo * 0.5 + self.1.hi * 0.5,
        )
    }
}

fn cubic_hull_split(
    p: [CubicHullPoint; 4],
    t: crate::interval::Interval,
) -> ([CubicHullPoint; 4], [CubicHullPoint; 4]) {
    let [a, b, c, d] = p;
    let mix = |a: CubicHullPoint, b: CubicHullPoint| {
        a.scale(crate::interval::Interval::point(1.0).sub(t))
            .add(b.scale(t))
    };
    let (ab, bc, cd) = (mix(a, b), mix(b, c), mix(c, d));
    let (abc, bcd) = (mix(ab, bc), mix(bc, cd));
    let m = mix(abc, bcd);
    ([a, ab, abc, m], [m, bcd, cd, d])
}

fn text_hull_box(p: [CubicHullPoint; 4]) -> CubicHullPoint {
    let [a, b, c, d] = p;
    CubicHullPoint(
        a.0.hull(b.0).hull(c.0).hull(d.0),
        a.1.hull(b.1).hull(c.1).hull(d.1),
    )
}

// Enclose the true bounding-box diagonal, rather than sizing the radius by text
// height or by a display polyline. Endpoints bound the box from inside; control
// hulls bound it from outside. Eight dyadic subdivisions tighten both bounds.
fn text_radius_threshold(p: [CubicHullPoint; 4]) -> crate::interval::Interval {
    use crate::interval::Interval as I;
    let mut stack = vec![(p, 0_u8)];
    let mut outer = text_hull_box(p);
    let mut inner = text_hull_box(p);
    let mut first = true;
    while let Some((q, depth)) = stack.pop() {
        if depth < 8 {
            let (l, r) = cubic_hull_split(q, I::point(0.5));
            stack.push((r, depth + 1));
            stack.push((l, depth + 1));
        } else {
            let [a, _, _, b] = q;
            let h = text_hull_box(q);
            // Store minima of upper endpoint bounds and maxima of lower bounds
            // in an ordinary interval-shaped pair (it need not itself be ordered).
            let ends = CubicHullPoint(
                I {
                    lo: a.0.hi.min(b.0.hi),
                    hi: a.0.lo.max(b.0.lo),
                },
                I {
                    lo: a.1.hi.min(b.1.hi),
                    hi: a.1.lo.max(b.1.lo),
                },
            );
            if first {
                outer = h;
                inner = ends;
                first = false;
            } else {
                outer = CubicHullPoint(outer.0.hull(h.0), outer.1.hull(h.1));
                inner = CubicHullPoint(
                    I {
                        lo: inner.0.lo.min(ends.0.lo),
                        hi: inner.0.hi.max(ends.0.hi),
                    },
                    I {
                        lo: inner.1.lo.min(ends.1.lo),
                        hi: inner.1.hi.max(ends.1.hi),
                    },
                );
            }
        }
    }
    let width = |o: I, i: I| I {
        lo: I::point(i.hi).sub(I::point(i.lo)).lo.max(0.0),
        hi: I::point(o.hi).sub(I::point(o.lo)).hi,
    };
    let x = width(outer.0, inner.0);
    let y = width(outer.1, inner.1);
    x.square().add(y.square()).sqrt().div(I::point(10_000.0))
}

fn text_radius_terms(
    p: [CubicHullPoint; 4],
    t: crate::interval::Interval,
) -> (crate::interval::Interval, crate::interval::Interval) {
    use crate::interval::Interval as I;
    let [a, b, c, d] = p;
    let (v0, v1, v2) = (
        b.sub(a).scale(I::point(3.0)),
        c.sub(b).scale(I::point(3.0)),
        d.sub(c).scale(I::point(3.0)),
    );
    let u = I::point(1.0).sub(t);
    let v = v0
        .scale(u.square())
        .add(v1.scale(u.mul(t).scale(2.0)))
        .add(v2.scale(t.square()));
    let (w0, w1) = (
        v1.sub(v0).scale(I::point(2.0)),
        v2.sub(v1).scale(I::point(2.0)),
    );
    let w = w0.scale(u).add(w1.scale(t));
    let n = v.norm2();
    (n.mul(n).mul(n), v.cross(w).square())
}

fn cubic_hull_restrict(p: [CubicHullPoint; 4], lo: f64, hi: f64) -> [CubicHullPoint; 4] {
    use crate::interval::Interval as I;
    let (left, _) = cubic_hull_split(p, I::point(hi));
    if lo == 0.0 {
        left
    } else {
        cubic_hull_split(left, I::point(lo).div(I::point(hi))).1
    }
}

fn text_retained_cubic(
    p: [CubicHullPoint; 4],
    start: Vec2,
    end: Vec2,
    tolerance: f64,
) -> Option<Seg2> {
    use crate::interval::Interval as I;
    let [a, b, c, d] = p;
    let (p1, p2) = (b.mid(), c.mid());
    // Matching Bernstein coefficients bound the pointwise rounding error of
    // the retained restriction by the largest control-point error.
    let limit = I::point(tolerance).square();
    if [(a, start), (b, p1), (c, p2), (d, end)]
        .into_iter()
        .any(|(exact, rounded)| {
            let error = exact.sub(CubicHullPoint::point(rounded)).norm2();
            !error.is_finite() || error.hi > limit.lo
        })
    {
        return None;
    }
    Some(Seg2::Cubic {
        p0: start,
        p1,
        p2,
        p3: end,
    })
}

/// How [`cubic_cleanup_corners`] replaces a stretch that is too tight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextCorner {
    /// The two tangents at its ends carried on to where they meet.
    Pointed,
    /// Its chord. A curve that hooks back at its end can pass the segment after it, and tangents
    /// carried on pass it too; the chord stays on the near side.
    Flat,
}

/// Where a text cubic's bounding box is largest, of all the ways its plane can lie in space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidestPlacement {
    /// The box's diagonal there, never less than it is, and a thousandth for the directions the
    /// search leaves out between its steps. It says how much of a curve to cut; whether the cut
    /// letter is sound is the kernel's check to say.
    pub diagonal: f64,
    /// The direction of the cubic's x axis there, a unit vector.
    pub x: cad_values::Vec3,
    /// The direction of its y axis, square to `x`.
    pub y: cad_values::Vec3,
}

/// The images of the x and y axes under a turn by `turn` about z, then by `tilt` about x, then by
/// `about` about z again.
fn text_plane_axes([turn, tilt, about]: [f64; 3]) -> (cad_values::Vec3, cad_values::Vec3) {
    let (turn_sin, turn_cos) = det::sin_cos(turn);
    let (tilt_sin, tilt_cos) = det::sin_cos(tilt);
    let (about_sin, about_cos) = det::sin_cos(about);
    let place = |u: f64, v: f64| {
        let flat = tilt_cos * v;
        cad_values::Vec3::new(
            about_cos * u - about_sin * flat,
            about_sin * u + about_cos * flat,
            tilt_sin * v,
        )
    };
    (place(turn_cos, turn_sin), place(-turn_sin, turn_cos))
}

/// The squared diagonal of the box round `samples` in the plane with the axes `x` and `y`.
fn text_box_diagonal2(samples: &[Vec2], (x, y): (cad_values::Vec3, cad_values::Vec3)) -> f64 {
    let width = |along_x: f64, along_y: f64| {
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in samples {
            let at = p.x * along_x + p.y * along_y;
            least = least.min(at);
            most = most.max(at);
        }
        let width = most - least;
        width * width
    };
    width(x.x, y.x) + width(x.y, y.y) + width(x.z, y.z)
}

/// Where the box of the cubic `points` is largest, for a cubic that may turn too tightly for the
/// kernel there; `None` for one that turns widely enough wherever it lies.
///
/// The kernel's smallest radius is a share of the diagonal of the curve's box along the world's
/// axes. That box changes when the text is turned, or its sketch plane leans, and the curve's own
/// radius does not, so a letter it takes in one direction can be refused in another.
pub fn cubic_widest_placement(points: [Vec2; 4]) -> Option<WidestPlacement> {
    use crate::interval::Interval as I;
    if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
        return None;
    }
    let original = points.map(CubicHullPoint::point);
    // The width along an axis is at most the curve's diameter times the length of the axis's
    // shadow on the plane, and the squares of the three shadows add up to 2. So no box has a
    // diagonal above the root of 2 times that of any box the curve fits in.
    let hull = text_hull_box(original);
    let width = |i: I| I::point(i.hi).sub(I::point(i.lo)).square();
    let most = width(hull.0).add(width(hull.1)).scale(2.0);
    if !most.is_finite() || most.lo <= 0.0 {
        return None;
    }
    let threshold = most.scale(1e-8);
    if text_tight_ranges(original, threshold).is_some_and(|ranges| ranges.is_empty()) {
        return None;
    }
    let [origin, ..] = points;
    let [p0, p1, p2, p3] = points.map(|p| p - origin);
    let samples: Vec<Vec2> = (0..=64_u8)
        .map(|i| {
            let t = f64::from(i) / 64.0;
            let s = 1.0 - t;
            p0 * (s * s * s) + p1 * (3.0 * s * s * t) + p2 * (3.0 * s * t * t) + p3 * (t * t * t)
        })
        .collect();
    // Every 15 degrees, then downhill from the best in halved steps.
    let mut step = TAU / 24.0;
    let mut best = [0.0; 3];
    let mut largest = text_box_diagonal2(&samples, text_plane_axes(best));
    for turn in 0..12_u8 {
        for tilt in 0..=6_u8 {
            for about in 0..6_u8 {
                let angles = [turn, tilt, about].map(|n| f64::from(n) * step);
                let size = text_box_diagonal2(&samples, text_plane_axes(angles));
                if size > largest {
                    (largest, best) = (size, angles);
                }
            }
        }
    }
    for _ in 0..10 {
        step *= 0.5;
        // Each step is taken at most a few times: the next one is half as long.
        for _ in 0..4 {
            let [turn, tilt, about] = best;
            let before = largest;
            for angles in [
                [turn + step, tilt, about],
                [turn - step, tilt, about],
                [turn, tilt + step, about],
                [turn, tilt - step, about],
                [turn, tilt, about + step],
                [turn, tilt, about - step],
            ] {
                let size = text_box_diagonal2(&samples, text_plane_axes(angles));
                if size > largest {
                    (largest, best) = (size, angles);
                }
            }
            if largest <= before {
                break;
            }
        }
    }
    let (x, y) = text_plane_axes(best);
    // Between two samples the curve leaves their chord by at most an eighth of the step squared
    // times its second derivative, which is at most 6 times the larger second difference of its
    // control points. A box can be wider by that at both sides, along each axis times the length
    // of the axis's shadow, and those shadows' squares add up to 2.
    let bend = (p2 - p1 * 2.0 + p0).len().max((p3 - p2 * 2.0 + p1).len());
    let past = 6.0 * bend / (8.0 * 64.0 * 64.0);
    let diagonal = (det::sqrt(largest) + 2.0 * std::f64::consts::SQRT_2 * past) * 1.001;
    (diagonal.is_finite() && diagonal > 0.0).then_some(WidestPlacement { diagonal, x, y })
}

/// Replace certified enclosures of sub-minimum-radius portions of a text cubic
/// by sharp corners. `tolerance` is the caller's text height / 500, in model units.
/// Points within `join` of each other are one point to the caller: every piece made here has its
/// ends farther apart than that, a stretch being widened until it has, or the cubic is kept.
/// The radius minimum remains the kernel's true box diagonal / 10000 (unit span).
/// The segments in `others` (other contours, and the rest of this one that does not meet the
/// cubic) must have disjoint control boxes at every changed stretch.
/// No change, including subdivision, is returned without a proved bad interval.
/// Unresolved arithmetic, exhausted subdivision or an unproved deviation retains
/// the original cubic. Work is bounded by 8192 nodes, depth 24 and 256 expansion steps per range.
pub fn cubic_cleanup_corners(
    points: [Vec2; 4],
    tolerance: f64,
    join: f64,
    others: &[Vec<Seg2>],
    corner: TextCorner,
) -> Option<Vec<Seg2>> {
    let threshold = text_radius_threshold(points.map(CubicHullPoint::point));
    text_cleanup_corners(points, threshold, tolerance, join, others, corner)
}

/// [`cubic_cleanup_corners`] with the kernel's smallest radius for a box of the given `diagonal`
/// in place of the cubic's own, as [`cubic_widest_placement`] finds it.
pub fn cubic_cleanup_corners_for_diagonal(
    points: [Vec2; 4],
    diagonal: f64,
    tolerance: f64,
    join: f64,
    others: &[Vec<Seg2>],
    corner: TextCorner,
) -> Option<Vec<Seg2>> {
    use crate::interval::Interval as I;
    let threshold = I::point(diagonal).div(I::point(10_000.0));
    text_cleanup_corners(points, threshold, tolerance, join, others, corner)
}

/// The stretches of the cubic, by parameter, that turn within the root of `threshold`: each with
/// whether some of it is proved to. `None` when the work ran out.
fn text_tight_ranges(
    original: [CubicHullPoint; 4],
    threshold: crate::interval::Interval,
) -> Option<Vec<(f64, f64, bool)>> {
    use crate::interval::Interval as I;
    let mut stack = vec![(0.0, 1.0, 0_u8)];
    let mut ranges: Vec<(f64, f64, bool)> = Vec::new();
    let mut visits = 0;
    while let Some((lo, hi, depth)) = stack.pop() {
        visits += 1;
        if visits > 8192 {
            return None;
        }
        let (speed6, cross2) = text_radius_terms(original, I { lo, hi });
        let limit = threshold.mul(cross2);
        // Compare R² without division: zero curvature has infinite radius,
        // whereas a stationary point remains unresolved and is subdivided.
        if speed6.is_finite() && limit.is_finite() && speed6.lo > limit.hi {
            continue;
        }
        let bad = speed6.is_finite() && limit.is_finite() && speed6.hi < limit.lo;
        if bad || depth == 24 {
            if let Some(last) = ranges.last_mut()
                && last.1 == lo
            {
                last.1 = hi;
                last.2 |= bad;
            } else {
                ranges.push((lo, hi, bad));
            }
        } else {
            let mid = lo * 0.5 + hi * 0.5;
            stack.push((mid, hi, depth + 1));
            stack.push((lo, mid, depth + 1));
        }
    }
    Some(ranges)
}

/// The work of [`cubic_cleanup_corners`], for the smallest radius `threshold`.
fn text_cleanup_corners(
    points: [Vec2; 4],
    threshold: crate::interval::Interval,
    tolerance: f64,
    join: f64,
    others: &[Vec<Seg2>],
    corner: TextCorner,
) -> Option<Vec<Seg2>> {
    use crate::interval::Interval as I;
    if !tolerance.is_finite()
        || tolerance <= 0.0
        || !join.is_finite()
        || join < 0.0
        || !points.iter().all(|p| p.x.is_finite() && p.y.is_finite())
    {
        return None;
    }
    let [first_point, _, _, last_point] = points;
    let original = points.map(CubicHullPoint::point);
    let threshold = threshold.square();
    if !threshold.is_finite() || threshold.lo <= 0.0 {
        return None;
    }
    let ranges = text_tight_ranges(original, threshold)?;
    if ranges.is_empty() || ranges.iter().any(|r| !r.2) {
        return None;
    }
    let join2 = I::point(join).square().hi;
    let apart = |a: CubicHullPoint, b: CubicHullPoint| a.sub(b).norm2().lo > join2;
    // A certified bad interval can be much narrower than the modelling scale:
    // its two shoulders would then collapse into one profile vertex. Enclose
    // it in a stretch whose endpoint separation is at least the radius minimum
    // and more than the joining distance.
    // The deviation and contour-clearance certificates below still apply to
    // the entire expanded stretch, not just to its bad-radius subset.
    let mut expanded: Vec<(f64, f64)> = Vec::new();
    for (mut lo, mut hi, _) in ranges {
        let mut separated = false;
        for _ in 0..256 {
            let [a, _, _, d] = cubic_hull_restrict(original, lo, hi);
            if d.sub(a).norm2().lo >= threshold.hi && apart(a, d) {
                separated = true;
                break;
            }
            let padding = (hi - lo) / 16.0;
            lo = (lo - padding).max(0.0);
            hi = (hi + padding).min(1.0);
        }
        if !separated {
            return None;
        }
        // What would be left of the cubic beside the stretch goes with it when its own ends
        // would join.
        let [a, _, _, d] = cubic_hull_restrict(original, lo, hi);
        if !apart(CubicHullPoint::point(first_point), a) {
            lo = 0.0;
        }
        if !apart(d, CubicHullPoint::point(last_point)) {
            hi = 1.0;
        }
        if let Some(last) = expanded.last_mut()
            && (lo <= last.1 || {
                let [_, _, _, before] = cubic_hull_restrict(original, last.0, last.1);
                !apart(before, a)
            })
        {
            last.1 = last.1.max(hi);
        } else {
            expanded.push((lo, hi));
        }
    }
    let mut out = Vec::new();
    let mut cursor = 0.0;
    let mut end = points.into_iter().next()?;
    for (lo, hi) in expanded {
        let [a, b, c, d] = cubic_hull_restrict(original, lo, hi);
        let (v, w) = (b.sub(a), d.sub(c));
        let determinant = v.cross(w);
        let start = if lo == cursor { end } else { a.mid() };
        // The cubic's own end stays exactly where it is: the midpoint of its enclosure can be
        // the next double, and the next segment starts at the original.
        let finish = if hi >= 1.0 { last_point } else { d.mid() };
        // Widened stretches that ran into each other can come round to where they began.
        let from = CubicHullPoint::point(start);
        let to = CubicHullPoint::point(finish);
        if !apart(from, to) {
            return None;
        }
        // Parallel tangents never meet, and a corner that would join one of its shoulders is
        // none: both leave the chord.
        let pointed = (corner == TextCorner::Pointed && !determinant.contains_zero())
            .then(|| a.add(v.scale(d.sub(a).cross(w).div(determinant))).mid())
            .filter(|c| {
                let c = CubicHullPoint::point(*c);
                apart(from, c) && apart(c, to)
            });
        let corner_point = pointed.unwrap_or(finish);
        if ![start, corner_point, finish]
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite())
        {
            return None;
        }
        // All points of the original stretch lie in its Bezier control box.
        // Both replacement segments lie in the convex hull of their three
        // vertices. If the union box's diagonal <= tolerance, any point of
        // either set is within tolerance of every point of the other set.
        // This proves the Hausdorff bound in BOTH directions, and includes
        // interval subdivision error and rounding of the emitted vertices.
        let hull = text_hull_box([a, b, c, d]);
        let vertices = text_hull_box([
            CubicHullPoint::point(start),
            CubicHullPoint::point(corner_point),
            CubicHullPoint::point(finish),
            CubicHullPoint::point(finish),
        ]);
        let x = hull.0.hull(vertices.0);
        let y = hull.1.hull(vertices.1);
        let diagonal2 = I::point(x.hi)
            .sub(I::point(x.lo))
            .square()
            .add(I::point(y.hi).sub(I::point(y.lo)).square());
        if !diagonal2.is_finite() || diagonal2.hi > I::point(tolerance).square().lo {
            return None;
        }
        // Match hook cleanup's contour-clearance rule: no other contour's
        // control hull may meet the box enclosing the old and new stretch.
        for segment in others.iter().flatten() {
            let controls = match segment {
                Seg2::Line { a, b } => vec![*a, *b],
                Seg2::Cubic { p0, p1, p2, p3 } => vec![*p0, *p1, *p2, *p3],
                Seg2::Conic { a, apex, b, w } if *w > 0.0 => vec![*a, *apex, *b],
                _ => return None,
            };
            if !controls.iter().all(|p| p.x.is_finite() && p.y.is_finite()) {
                return None;
            }
            let min_x = controls.iter().fold(f64::INFINITY, |v, p| v.min(p.x));
            let max_x = controls.iter().fold(f64::NEG_INFINITY, |v, p| v.max(p.x));
            let min_y = controls.iter().fold(f64::INFINITY, |v, p| v.min(p.y));
            let max_y = controls.iter().fold(f64::NEG_INFINITY, |v, p| v.max(p.y));
            if !(max_x < x.lo || min_x > x.hi || max_y < y.lo || min_y > y.hi) {
                return None;
            }
        }
        if lo > cursor {
            out.push(text_retained_cubic(
                cubic_hull_restrict(original, cursor, lo),
                end,
                start,
                tolerance,
            )?);
        }
        out.push(Seg2::Line {
            a: start,
            b: corner_point,
        });
        if pointed.is_some() {
            out.push(Seg2::Line {
                a: corner_point,
                b: finish,
            });
        }
        cursor = hi;
        end = finish;
    }
    if cursor < 1.0 {
        let [_, _, _, p3] = points;
        out.push(text_retained_cubic(
            cubic_hull_restrict(original, cursor, 1.0),
            end,
            p3,
            tolerance,
        )?);
    }
    Some(out)
}

/// An oriented planar boundary curve, independent of a kernel's topology.
pub enum BoundaryCurve {
    /// A straight edge, in traversal order.
    Line(cad_values::Vec3, cad_values::Vec3),
    /// A circular edge with its analytic frame and oriented angular interval.
    Circle {
        /// The circle's centre.
        centre: cad_values::Vec3,
        /// Unit vector at angle 0 in the circle's plane.
        x: cad_values::Vec3,
        /// Unit vector a quarter turn on from `x` in the circle's plane.
        y: cad_values::Vec3,
        /// The circle's radius.
        radius: f64,
        /// Start and end angle, in traversal order.
        interval: [f64; 2],
    },
}

/// Exact enclosed area and probes just inside a planar loop and above its plane.
/// Circular sectors contribute their analytic area, rather than a chord polygon's.
pub fn boundary_area_and_probes(
    curves: &[BoundaryCurve],
    plane: &cad_values::Plane,
    eps: f64,
) -> (f64, Vec<cad_values::Vec3>) {
    use cad_values::Vec3;
    let mut area = 0.0;
    let mut mids = Vec::new();
    for curve in curves {
        let (a, b, mid, tangent, sector) = match curve {
            BoundaryCurve::Line(a, b) => (*a, *b, (*a + *b) * 0.5, *b - *a, 0.0),
            BoundaryCurve::Circle {
                centre,
                x,
                y,
                radius,
                interval: [start, end],
            } => {
                let point = |t| *centre + (*x * det::cos(t) + *y * det::sin(t)) * *radius;
                let t = (start + end) * 0.5;
                let sweep = end - start;
                (
                    point(*start),
                    point(*end),
                    point(t),
                    (*y * det::cos(t) - *x * det::sin(t)) * sweep,
                    radius * radius * (sweep - det::sin(sweep)) * x.cross(*y).dot(plane.normal()),
                )
            }
        };
        area += plane.to_local(a).cross(plane.to_local(b)) + sector;
        mids.push((mid, tangent));
    }
    let sign = if area < 0.0 { -1.0 } else { 1.0 };
    let probes = mids
        .into_iter()
        .filter_map(|(mid, tangent)| {
            let inward: Vec3 = plane.normal().cross(tangent.normalized()?) * sign;
            Some(mid + inward * eps + plane.normal() * eps)
        })
        .take(3)
        .collect();
    (area.abs() * 0.5, probes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cubic lens has x=3t and height 3e*t*(1-t), e=4e-5 mm, hence area
    /// integral(9e*t*(1-t),0..1)=3e/2=6e-5 mm². It lies in the 3×2 rectangle,
    /// so their union extruded by 1 mm has volume 6 mm³, not 6.00006 mm³.
    /// The enclosing rectangle's split sides are exact straight subdivisions.
    #[test]
    fn a_convex_union_absorbs_control_hulls_but_preserves_holes_and_bulges() {
        let polygon = |points: &[(f64, f64)]| {
            Loop2::polygon(
                &points
                    .iter()
                    .map(|&(x, y)| Vec2::new(x, y))
                    .collect::<Vec<_>>(),
            )
        };
        let outer = Region2 {
            outer: polygon(&[
                (0.0, 0.0),
                (3.0, 0.0),
                (3.0, 1.0),
                (3.0, 2.0),
                (0.0, 2.0),
                (0.0, 1.0),
            ]),
            holes: Vec::new(),
        };
        let lower = Seg2::Cubic {
            p0: Vec2::new(0.0, 1.0),
            p1: Vec2::new(1.0, 1.0),
            p2: Vec2::new(2.0, 1.0),
            p3: Vec2::new(3.0, 1.0),
        };
        let lens = |rise: f64| Region2 {
            outer: Loop2 {
                segs: vec![
                    lower,
                    Seg2::Cubic {
                        p0: Vec2::new(3.0, 1.0),
                        p1: Vec2::new(2.0, 1.0 + rise),
                        p2: Vec2::new(1.0, 1.0 + rise),
                        p3: Vec2::new(0.0, 1.0),
                    },
                ],
            },
            holes: Vec::new(),
        };
        for swapped in [false, true] {
            let inner = lens(4e-5);
            let pair = if swapped {
                vec![inner, outer.clone()]
            } else {
                vec![outer.clone(), inner]
            };
            let union = absorb_contained_regions(pair);
            assert_eq!(union.len(), 1);
            assert_eq!(union[0].outer.segs.len(), 4);
            assert!((union[0].area() - 6.0).abs() < 1e-12);
        }
        // A positive rational conic and an arc retain their exact hull/disk certificates.
        for inner in [
            Region2 {
                outer: Loop2 {
                    segs: vec![
                        lower,
                        Seg2::Conic {
                            a: lower.end(),
                            apex: Vec2::new(1.5, 1.5),
                            b: lower.start(),
                            w: 0.75,
                        },
                    ],
                },
                holes: Vec::new(),
            },
            Region2 {
                outer: Loop2::circle(Vec2::new(1.5, 1.0), 0.25),
                holes: Vec::new(),
            },
        ] {
            assert_eq!(
                absorb_contained_regions(vec![outer.clone(), inner]).len(),
                1
            );
        }
        // The endpoints lie inside, but at t=1/2 the upper cubic has y=3.25 > 2.
        let bulge = vec![outer.clone(), lens(3.0)];
        assert_eq!(absorb_contained_regions(bulge.clone()), bulge);
        let mut frame = outer.clone();
        frame
            .holes
            .push(polygon(&[(0.5, 0.5), (2.5, 0.5), (2.5, 1.5), (0.5, 1.5)]));
        let island = Region2 {
            outer: Loop2::circle(Vec2::new(1.5, 1.0), 0.25),
            holes: Vec::new(),
        };
        let with_hole = vec![frame, island];
        assert_eq!(absorb_contained_regions(with_hole.clone()), with_hole);
        // A concave container's bounding box does not certify its missing corner.
        let bay = vec![
            Region2 {
                outer: polygon(&[
                    (0.0, 0.0),
                    (3.0, 0.0),
                    (3.0, 1.0),
                    (1.0, 1.0),
                    (1.0, 2.0),
                    (0.0, 2.0),
                ]),
                holes: Vec::new(),
            },
            Region2 {
                outer: Loop2::circle(Vec2::new(2.0, 1.5), 0.25),
                holes: Vec::new(),
            },
        ];
        assert_eq!(absorb_contained_regions(bay.clone()), bay);
        assert!(
            support_side(
                Vec2::new(-0.0, 0.0),
                Vec2::new(-0.0, 1.0),
                Vec2::new(0.0, 0.5)
            )
            .is_zero()
        );
    }

    /// The notched polygon has area 6*4 - (4-2)*(4-3) = 22 mm². The lens has
    /// x=1.5+3t and height 3e*t*(1-t), e=1/8, hence area 3e/2=3/16 mm², wholly
    /// covered below the notch. Their 1 mm union has volume 22 mm³. A remote square
    /// retains its 25 mm³ volume and exact segments. Reflection, quarter/oblique turns and
    /// swapping keep both results. Without the fix the concave container keeps the extra lens.
    #[test]
    fn a_concave_union_absorbs_only_separated_control_hulls() {
        let outer = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(0.0, 0.0),
                Vec2::new(6.0, 0.0),
                Vec2::new(6.0, 4.0),
                Vec2::new(4.0, 4.0),
                Vec2::new(4.0, 3.0),
                Vec2::new(2.0, 3.0),
                Vec2::new(2.0, 4.0),
                Vec2::new(0.0, 4.0),
            ]),
            holes: Vec::new(),
        };
        let lens = |y: f64, rise: f64| Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line {
                        a: Vec2::new(1.5, y),
                        b: Vec2::new(4.5, y),
                    },
                    Seg2::Cubic {
                        p0: Vec2::new(4.5, y),
                        p1: Vec2::new(3.5, y + rise),
                        p2: Vec2::new(2.5, y + rise),
                        p3: Vec2::new(1.5, y),
                    },
                ],
            },
            holes: Vec::new(),
        };
        let remote = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(20.0, 0.0),
                Vec2::new(25.0, 0.0),
                Vec2::new(25.0, 5.0),
                Vec2::new(20.0, 5.0),
            ]),
            holes: Vec::new(),
        };
        for mirror in [false, true] {
            for turn in [0, 1, 2] {
                let place = |p: Vec2| {
                    let x = if mirror { -p.x } else { p.x };
                    match turn {
                        0 => Vec2::new(x, p.y),
                        1 => Vec2::new(-p.y, x),
                        _ => Vec2::new(0.6 * x - 0.8 * p.y, 0.8 * x + 0.6 * p.y),
                    }
                };
                let mapped = |region: &Region2| Region2 {
                    outer: Loop2 {
                        segs: region
                            .outer
                            .segs
                            .iter()
                            .map(|s| s.map_controls(place))
                            .collect(),
                    },
                    holes: Vec::new(),
                };
                for swapped in [false, true] {
                    let container = mapped(&outer);
                    let inner = mapped(&lens(1.0, 0.125));
                    let mut regions = if swapped {
                        vec![inner, container]
                    } else {
                        vec![container, inner]
                    };
                    regions.push(remote.clone());
                    let union = absorb_contained_regions(regions);
                    assert_eq!(
                        union.len(),
                        2,
                        "mirror={mirror} turn={turn} swapped={swapped}"
                    );
                    assert_eq!(union[0].outer.segs.len(), 8);
                    // The oblique map and polygon area use fewer than 100 rounded operations
                    // on magnitudes below 100; 1e-11 encloses their accumulated roundoff.
                    assert!((union[0].area() - 22.0).abs() < 1e-11);
                    assert_eq!(union[1], remote);
                }
            }
        }
        // All four hull-box corners are inside the arms, but the hull crosses the bay.
        // Corner containment alone would erase this real additional area.
        let across_bay = vec![outer.clone(), lens(3.5, 0.125)];
        assert_eq!(absorb_contained_regions(across_bay.clone()), across_bay);
        // Disjointness from the boundary is insufficient: the ray must put the hull inside.
        let in_bay = Region2 {
            outer: Loop2::circle(Vec2::new(3.0, 3.5), 0.125),
            holes: Vec::new(),
        };
        let outside = vec![outer.clone(), in_bay];
        assert_eq!(absorb_contained_regions(outside.clone()), outside);
        let mut holed = outer.clone();
        holed.holes.push(Loop2::circle(Vec2::new(3.0, 1.0), 0.25));
        let with_hole = vec![holed, lens(1.0, 0.125)];
        assert_eq!(absorb_contained_regions(with_hole.clone()), with_hole);
        for weight in [0.75, -0.75, f64::NAN] {
            let inner = Region2 {
                outer: Loop2 {
                    segs: vec![
                        Seg2::Line {
                            a: Vec2::new(1.0, 1.0),
                            b: Vec2::new(5.0, 1.0),
                        },
                        Seg2::Conic {
                            a: Vec2::new(5.0, 1.0),
                            apex: Vec2::new(3.0, 2.0),
                            b: Vec2::new(1.0, 1.0),
                            w: weight,
                        },
                    ],
                },
                holes: Vec::new(),
            };
            let union = absorb_contained_regions(vec![outer.clone(), inner]);
            assert_eq!(union.len(), if weight > 0.0 { 1 } else { 2 });
        }
        // A cubic's ends are inside, but its control hull escapes through the top notch.
        let bulge = vec![outer, lens(1.0, 4.0)];
        assert_eq!(absorb_contained_regions(bulge.clone()), bulge);
    }

    /// Our own arch, 720 units high: its curve is tightest at its top, where v = (24, 0) and
    /// a = (0, -5760), so the radius is 0.1. Upright its box is 600 by 720, a diagonal of 937.23,
    /// and the smallest radius allowed is 0.0937: the curve stays. Turned 45 degrees the box is
    /// 1020 across and the radius is too small.
    #[test]
    fn a_text_curve_is_measured_where_its_box_is_largest() {
        let arch = [
            Vec2::ZERO,
            Vec2::new(584.0, 960.0),
            Vec2::new(16.0, 960.0),
            Vec2::new(600.0, 0.0),
        ];
        let widest = cubic_widest_placement(arch).unwrap();
        assert!((1020.0..1030.0).contains(&widest.diagonal), "{widest:?}");
        assert!((widest.x.dot(widest.x) - 1.0).abs() < 1e-12, "{widest:?}");
        assert!((widest.y.dot(widest.y) - 1.0).abs() < 1e-12, "{widest:?}");
        assert!(widest.x.dot(widest.y).abs() < 1e-12, "{widest:?}");
        for kind in [TextCorner::Pointed, TextCorner::Flat] {
            assert_eq!(cubic_cleanup_corners(arch, 1.44, 0.01, &[], kind), None);
            let cut =
                cubic_cleanup_corners_for_diagonal(arch, widest.diagonal, 1.44, 0.01, &[], kind)
                    .unwrap();
            assert_eq!(cut.first().unwrap().start(), arch[0]);
            assert_eq!(cut.last().unwrap().end(), arch[3]);
        }
        // The answer is the same however the letter is turned.
        for degrees in [15.0_f64, 45.0, 90.0, 200.0] {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let turned = arch.map(|p| Vec2::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos));
            let again = cubic_widest_placement(turned).unwrap();
            assert!(
                (again.diagonal - widest.diagonal).abs() < 1e-3 * widest.diagonal,
                "{degrees}: {again:?}"
            );
        }
        // A curve that runs out and back along a line turns at t = 0.2109 and 0.7891, between the
        // samples. x = 8181 t - 24576 t^2 + 16384 t^3 is 1582.90625 apart there.
        let back = [0.0, 2727.0, -2738.0, -11.0].map(|x| Vec2::new(x, 0.0));
        let widest = cubic_widest_placement(back).unwrap();
        assert!(
            (1582.90625..1590.0).contains(&widest.diagonal),
            "{widest:?}"
        );
        // A quarter of a circle, near enough, turns nowhere near that tightly.
        let round = [
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 0.55),
            Vec2::new(0.55, 1.0),
            Vec2::new(0.0, 1.0),
        ];
        assert_eq!(cubic_widest_placement(round), None);
    }

    #[test]
    fn text_curvature_corners_have_a_certified_height_bound() {
        // Our own narrow arch, monotone in x: at t=1/2, v=(0.015,0)
        // and a=(-0.06,-72), so R=0.015²/72=0.000003125.
        // Its box diagonal is >=12, hence the kernel minimum is >=0.0012.
        let points = [
            Vec2::ZERO,
            Vec2::new(12.0, 12.0),
            Vec2::new(0.02, 12.0),
            Vec2::new(12.0, 0.0),
        ];
        for scale in [1.0, 4.0, 16.0] {
            let p = points.map(|p| p * scale);
            let tolerance = 12.0 * scale / 500.0;
            let result = cubic_cleanup_corners(p, tolerance, 1e-4, &[], TextCorner::Pointed)
                .expect("certified corner");
            assert_eq!(result.first().unwrap().start(), p[0]);
            assert_eq!(result.last().unwrap().end(), p[3]);
            for (a, b) in result.iter().zip(result.iter().skip(1)) {
                assert_eq!(a.end(), b.start());
            }
            let lines: Vec<_> = result
                .iter()
                .filter(|s| matches!(s, Seg2::Line { .. }))
                .collect();
            assert_eq!(lines.len(), 2);
            // The two replacement segments fit in one box of diameter <=h/500.
            let a = lines[0].start();
            let corner = lines[0].end();
            let b = lines[1].end();
            assert_eq!(corner, lines[1].start());
            // The arch has exact box [0,12] x [0,9], diagonal 15.
            // Distinct shoulders must survive profile endpoint joining; the
            // radius minimum (15/10000) exceeds its 0.0001 mm join tolerance
            // at every scale in this fixture.
            assert!(a.dist(b) >= 0.0015 * scale);
            assert!(
                a.dist(b) <= tolerance
                    && a.dist(corner) <= tolerance
                    && b.dist(corner) <= tolerance
            );
            let original = Seg2::Cubic {
                p0: p[0],
                p1: p[1],
                p2: p[2],
                p3: p[3],
            };
            // Measured checks supplement the analytic, outward-rounded hull
            // certificate in the implementation; they do not make decisions.
            for i in 0..=200 {
                let q = original.point_at(f64::from(i) / 200.0);
                let distance = result
                    .iter()
                    .map(|s| q.dist(s.point_at(s.closest_param(q))))
                    .fold(f64::INFINITY, f64::min);
                assert!(distance <= tolerance);
            }
            for line in lines {
                for i in 0..=100 {
                    let q = line.point_at(f64::from(i) / 100.0);
                    assert!(q.dist(original.point_at(original.closest_param(q))) <= tolerance);
                }
            }
        }
    }

    #[test]
    fn text_curvature_cleanup_covers_both_ends_and_respects_other_contours() {
        let points = [
            Vec2::ZERO,
            Vec2::new(0.0001, 0.0),
            Vec2::new(12.0, 12.0),
            Vec2::new(12.0, 12.0001),
        ];
        let cleaned = cubic_cleanup_corners(points, 0.06, 0.0, &[], TextCorner::Pointed)
            .expect("both tight ends");
        assert_eq!(
            cleaned
                .iter()
                .filter(|s| matches!(s, Seg2::Line { .. }))
                .count(),
            4
        );
        let arch = [
            Vec2::ZERO,
            Vec2::new(12.0, 12.0),
            Vec2::new(0.02, 12.0),
            Vec2::new(12.0, 0.0),
        ];
        let nearby = vec![Seg2::Line {
            a: Vec2::new(5.9, 9.0),
            b: Vec2::new(6.1, 9.0),
        }];
        assert!(cubic_cleanup_corners(arch, 0.024, 1e-4, &[nearby], TextCorner::Pointed).is_none());
    }

    /// No piece is shorter than the distance the caller joins points at, in either form: the
    /// tight ends of the first curve lie within 1e-7 of its own ends, so its corners become
    /// chords, and the second is like a letter's top at the default 5 mm.
    #[test]
    fn text_curvature_corners_leave_no_piece_the_caller_would_join() {
        let curves = [
            [
                Vec2::ZERO,
                Vec2::new(0.0001, 0.0),
                Vec2::new(12.0, 12.0),
                Vec2::new(12.0, 12.0001),
            ],
            [
                Vec2::new(2.5, 5.1),
                Vec2::new(2.525, 5.113),
                Vec2::new(1.6, 4.78),
                Vec2::new(1.605, 4.757),
            ],
        ];
        let mut cut = 0;
        for points in curves {
            for scale in [0.5, 1.0, 2.0, 4.0] {
                for corner in [TextCorner::Pointed, TextCorner::Flat] {
                    let p = points.map(|p| p * scale);
                    let Some(pieces) = cubic_cleanup_corners(p, 0.02 * scale, 2e-4, &[], corner)
                    else {
                        continue;
                    };
                    cut += 1;
                    assert_eq!(pieces.first().map(Seg2::start), Some(p[0]));
                    assert_eq!(pieces.last().map(Seg2::end), Some(p[3]));
                    for (a, b) in pieces.iter().zip(pieces.iter().skip(1)) {
                        assert_eq!(a.end(), b.start());
                    }
                    for s in &pieces {
                        assert!(s.start().dist(s.end()) > 2e-4, "{scale} {corner:?}: {s:?}");
                    }
                }
            }
        }
        assert!(cut >= 8, "{cut}");
    }

    /// Whatever is replaced, the pieces start and end at the cubic's own ends to the last bit, so
    /// they still meet the segments beside it.
    #[test]
    fn text_curvature_cleanup_keeps_the_cubics_own_ends() {
        let mut replaced = 0;
        let mut d = 16.0_f64;
        for _ in 0..64 {
            let points = [
                Vec2::new(24.0, 32.0),
                Vec2::new(24.0, 28.0),
                Vec2::new(12.0001, d),
                Vec2::new(12.0, d),
            ];
            if let Some(pieces) =
                cubic_cleanup_corners(points, 0.024, 1e-4, &[], TextCorner::Pointed)
            {
                replaced += 1;
                assert_eq!(pieces.first().map(Seg2::start), Some(points[0]));
                assert_eq!(pieces.last().map(Seg2::end), Some(points[3]));
            }
            // The next double below.
            d = f64::from_bits(d.to_bits() - 1);
        }
        assert!(replaced > 0, "some end is tight enough to replace");
    }

    #[test]
    fn text_curvature_cleanup_keeps_ordinary_and_uncertified_cubics() {
        let arch = [
            Vec2::ZERO,
            Vec2::new(0.0, 12.0),
            Vec2::new(12.0, 12.0),
            Vec2::new(12.0, 0.0),
        ];
        assert!(
            cubic_cleanup_corners(arch, 12.0 / 500.0, 1e-4, &[], TextCorner::Pointed).is_none()
        );
        let tight = [
            Vec2::ZERO,
            Vec2::new(12.0, 12.0),
            Vec2::new(0.02, 12.0),
            Vec2::new(12.0, 0.0),
        ];
        assert!(cubic_cleanup_corners(tight, 1e-12, 1e-4, &[], TextCorner::Pointed).is_none());
        assert!(cubic_cleanup_corners(tight, f64::NAN, 1e-4, &[], TextCorner::Pointed).is_none());
        let mut invalid = tight;
        invalid[1].x = f64::INFINITY;
        assert!(cubic_cleanup_corners(invalid, 0.024, 1e-4, &[], TextCorner::Pointed).is_none());
    }

    #[test]
    fn tangent_draft_preserves_the_lower_arc_and_holes_across_the_plane() {
        use crate::tangent_draft::{contacts, fill};
        let r = 10.0;
        let angle = PI / 6.0;
        let hole = Loop2::circle(Vec2::ZERO, 2.0).reversed();
        for seam in [0.0, angle, PI, 1.5 * PI] {
            let outer = Loop2::circle_from(Vec2::ZERO, r, seam);
            let lines = contacts(&outer, Vec2::ZERO, r, angle, 1e-9);
            assert_eq!(lines.len(), 2);
            let mut section = Region2 {
                outer,
                holes: vec![hole.clone()],
            };
            fill(&mut section, &lines, 1e-9).unwrap();
            // From the equator to each contact, a circular sector of angle a
            // becomes a right triangle of area R² tan(a)/2.
            let expected = 96.0 * PI + r * r * (det::tan(angle) - angle);
            assert!((section.area() - expected).abs() < 1e-10);
            assert_eq!(section.holes.as_slice(), std::slice::from_ref(&hole));
            assert!((section.bounds().min.y + r).abs() < 1e-10);
            assert!((section.bounds().max.x - r / det::cos(angle)).abs() < 1e-10);
        }
    }

    #[test]
    fn tangent_draft_meets_the_wall_at_and_near_the_circle_seam() {
        use crate::tangent_draft::{contacts, fill};
        let center = Vec2::new(0.0, 10.0);
        let tol = 1e-9;
        // At zero draft the vertical walls meet the ends of the upper semicircle.
        // Moving the seam by 5e-10 radians leaves a 5e-9 mm piece, longer than tol.
        for seam in [PI, 0.0, PI - 5e-10, PI + 5e-10, 1.5 * PI] {
            let mut section = solid(Loop2::circle_from(center, 10.0, seam));
            let lines = contacts(&section.outer, center, 10.0, 0.0, tol);
            assert_eq!(lines.len(), 2);
            fill(&mut section, &lines, tol).unwrap();
            let edges = &section.outer.segs;
            for (a, b) in edges.iter().zip(edges.iter().cycle().skip(1)) {
                let gap = a.end().distance(b.start());
                assert!(gap <= tol, "seam {seam}, gap {gap}");
            }
            assert!((section.area() - (200.0 + 50.0 * PI)).abs() < 1e-9);
        }
    }

    #[test]
    fn tangent_draft_of_one_corner_stops_at_the_flat_base() {
        use crate::tangent_draft::{contacts, fill};
        let c = Vec2::new(4.0, 3.0);
        let outer = Loop2 {
            segs: vec![
                Seg2::Line {
                    a: Vec2::ZERO,
                    b: Vec2::new(6.0, 0.0),
                },
                Seg2::Line {
                    a: Vec2::new(6.0, 0.0),
                    b: Vec2::new(6.0, 3.0),
                },
                Seg2::Arc {
                    center: c,
                    radius: 2.0,
                    start: 0.0,
                    sweep: FRAC_PI_2,
                },
                Seg2::Line {
                    a: Vec2::new(4.0, 5.0),
                    b: Vec2::new(0.0, 5.0),
                },
                Seg2::Line {
                    a: Vec2::new(0.0, 5.0),
                    b: Vec2::ZERO,
                },
            ],
        };
        let lines = contacts(&outer, c, 2.0, PI / 4.0, 1e-9);
        assert_eq!(lines.len(), 1);
        let mut section = Region2 {
            outer,
            holes: vec![],
        };
        fill(&mut section, &lines, 1e-9).unwrap();
        let b = section.bounds();
        assert_eq!(b.min, Vec2::ZERO);
        assert!((b.max.x - (7.0 + 2.0 * 2.0_f64.sqrt())).abs() < 1e-10);
        assert_eq!(section.outer.segs.len(), 5);
    }

    fn square(x: f64, y: f64, size: f64) -> Loop2 {
        Loop2::polygon(&[
            Vec2::new(x, y),
            Vec2::new(x + size, y),
            Vec2::new(x + size, y + size),
            Vec2::new(x, y + size),
        ])
    }

    fn solid(l: Loop2) -> Region2 {
        Region2 {
            outer: l,
            holes: Vec::new(),
        }
    }

    /// A similarity undone takes each point back where it came from, turned or not.
    #[test]
    fn a_similarity_undone_gives_each_point_back() {
        for (scale, angle) in [(0.5, 0.0), (2.0, 1.0), (1e-3, -2.5)] {
            let map = Similarity2::new(scale, angle, Vec2::new(185.0, -143.5)).unwrap();
            for p in [
                Vec2::new(0.0, 0.0),
                Vec2::new(-40.0, 10.0),
                Vec2::new(1e6, -3.0),
            ] {
                let back = map.unapply(map.apply(p));
                assert!(
                    (back - p).len() <= 1e-9 * p.len().max(1.0),
                    "{scale} {angle}: {p:?} -> {back:?}"
                );
            }
        }
    }

    /// A quadratic is replaced by its chord only when it turns back past an end by less than the
    /// tolerance: not when it runs forward, however short its handle, and not by a longer hook.
    #[test]
    fn a_quadratic_is_its_chord_only_where_it_turns_back_a_little() {
        let (a, b) = (Vec2::ZERO, Vec2::new(10.0, 0.0));
        let near = |x, y| quadratic_cleanup_chord([a, Vec2::new(x, y), b], 0.02, &[]);
        assert!(near(10.02, 0.001) && near(-0.02, 0.001));
        assert!(!near(5.0, 0.001) && !near(9.999, 0.001) && !near(0.001, 0.0));
        assert!(!near(14.0, 0.001) && !near(10.02, 1.0));
        assert!(!near(f64::NAN, 0.0));
        let beside = Seg2::Line {
            a: Vec2::new(4.0, 0.01),
            b: Vec2::new(5.0, 0.01),
        };
        let apex = Vec2::new(10.02, 0.001);
        assert!(!quadratic_cleanup_chord(
            [a, apex, b],
            0.02,
            &[vec![beside]]
        ));
    }

    /// #1602: the largest circle inside a region, which bounds how far a taper can go.
    /// A line's box is its ends'; an arc's takes each quarter point it passes, whichever way it runs
    /// and wherever its angles start; a curve's follows it, not its control points.
    #[test]
    fn a_pieces_bounds_are_the_box_round_it() {
        let v = Vec2::new;
        let boxed = |seg: Seg2| {
            let b = seg.bounds();
            [b.min.x, b.min.y, b.max.x, b.max.y]
        };
        let near = |got: [f64; 4], want: [f64; 4]| {
            assert!(
                got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3),
                "{got:?} {want:?}"
            );
        };
        let arc = |start: f64, sweep: f64| Seg2::Arc {
            center: v(10.0, 20.0),
            radius: 5.0,
            start,
            sweep,
        };
        near(
            boxed(Seg2::Line {
                a: v(3.0, 1.0),
                b: v(-1.0, 2.0),
            }),
            [-1.0, 1.0, 3.0, 2.0],
        );
        near(boxed(arc(0.0, FRAC_PI_2)), [10.0, 20.0, 15.0, 25.0]);
        near(boxed(arc(FRAC_PI_2, PI)), [5.0, 15.0, 10.0, 25.0]);
        near(boxed(arc(0.0, -FRAC_PI_2)), [10.0, 15.0, 15.0, 20.0]);
        near(boxed(arc(0.0, TAU)), [5.0, 15.0, 15.0, 25.0]);
        near(boxed(arc(0.0, -TAU)), [5.0, 15.0, 15.0, 25.0]);
        near(
            boxed(arc(TAU + 0.1, 0.2)),
            [
                10.0 + 5.0 * det::cos(0.3),
                20.0 + 5.0 * det::sin(0.1),
                10.0 + 5.0 * det::cos(0.1),
                20.0 + 5.0 * det::sin(0.3),
            ],
        );
        near(
            boxed(arc(3.0, 1.0)),
            [
                5.0,
                20.0 + 5.0 * det::sin(4.0),
                10.0 + 5.0 * det::cos(4.0),
                20.0 + 5.0 * det::sin(3.0),
            ],
        );
        near(
            boxed(Seg2::Cubic {
                p0: v(0.0, 0.0),
                p1: v(0.0, 10.0),
                p2: v(10.0, 10.0),
                p3: v(10.0, 0.0),
            }),
            [0.0, 0.0, 10.0, 7.5],
        );
    }

    /// #34336: a curve's box is where it turns, to round-off, not its polyline's, which falls
    /// short by up to the chord error. The cubic (2,5), (14,5), (14,15), (2,15) turns at x = 11
    /// for t = 1/2; a polyline within a thousandth reads about 10.99924. The conic of weight 1/2
    /// from (1/2, -√3/2) by (2, 0) to (1/2, √3/2) is the unit circle's third, its x turning at 1
    /// when t = 1/2 (its derivative's numerator linear there). The quartic of x controls 0, 4, 8,
    /// 4, 0 is x = 16 s (1 + s) for s = t (1 - t), 5 at t = 1/2; y = 4t. Its box is never
    /// smaller and larger by at most a billionth of its largest coordinate (8), and round-off.
    #[test]
    fn a_curves_bounds_are_where_it_turns() {
        let v = Vec2::new;
        let boxed = |seg: Seg2| {
            let b = seg.bounds();
            [b.min.x, b.min.y, b.max.x, b.max.y]
        };
        let exact = |got: [f64; 4], want: [f64; 4]| {
            assert!(
                got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12),
                "{got:?} {want:?}"
            );
        };
        exact(
            boxed(Seg2::Cubic {
                p0: v(2.0, 5.0),
                p1: v(14.0, 5.0),
                p2: v(14.0, 15.0),
                p3: v(2.0, 15.0),
            }),
            [2.0, 5.0, 11.0, 15.0],
        );
        let h = det::sqrt(3.0) / 2.0;
        exact(
            boxed(Seg2::Conic {
                a: v(0.5, -h),
                apex: v(2.0, 0.0),
                b: v(0.5, h),
                w: 0.5,
            }),
            [0.5, -h, 1.0, h],
        );
        let quartic = bezier(&[
            v(0.0, 0.0),
            v(4.0, 1.0),
            v(8.0, 2.0),
            v(4.0, 3.0),
            v(0.0, 4.0),
        ])
        .unwrap();
        assert!(matches!(quartic, Seg2::Bezier { n: 4, .. }));
        let got = boxed(quartic);
        let want = [0.0, 0.0, 5.0, 4.0];
        assert!(
            got.iter()
                .zip(want)
                .enumerate()
                .all(|(i, (a, b))| if i < 2 {
                    *a <= b && b - a <= 1e-8
                } else {
                    *a >= b && a - b <= 1e-8
                }),
            "{got:?}"
        );
    }

    /// Each arch runs left to right and is monotone in y near either end. In the
    /// middle half its height peaks at t = 1/2 (Bernstein weights 1:2:1 before
    /// the conic weight, 1:3:3:1 and 1:4:6:4:1 respectively).
    #[test]
    fn interval_bounds_keep_short_ends_and_interior_turns() {
        let v = Vec2::new;
        let (a, b) = (v(0.0, 0.0), v(4.0, 0.0));
        let line = Seg2::Line { a, b };
        let arc = Seg2::Arc {
            center: v(2.0, 0.0),
            radius: 2.0,
            start: PI,
            sweep: -PI,
        };
        let conic = Seg2::Conic {
            a,
            apex: v(2.0, 2.0),
            b,
            w: 0.5,
        };
        let cubic = bezier(&[a, v(1.0, 4.0), v(3.0, 4.0), b]).unwrap();
        let quartic = bezier(&[a, v(1.0, 2.0), v(2.0, 4.0), v(3.0, 2.0), b]).unwrap();
        let d = Seg2::MIN_SPLIT / 4.0;
        for (s, peak) in [
            (line, 0.0),
            (arc, 2.0),
            (conic, 2.0 / 3.0),
            (cubic, 3.0),
            (quartic, 2.5),
        ] {
            for (lo, hi) in [(0.0, d), (1.0 - d, 1.0)] {
                let ends: Aabb2 = [s.point_at(lo), s.point_at(hi)].into_iter().collect();
                let span = s.bounds_between(lo, hi);
                assert!(
                    span.min.dist(ends.min) < 1e-12 && span.max.dist(ends.max) < 1e-12,
                    "{s:?} {span:?}"
                );
            }
            let middle = s.bounds_between(0.25, 0.75);
            assert!(
                (middle.min.x - s.point_at(0.25).x).abs() < 1e-12,
                "{s:?} {middle:?}"
            );
            assert!(
                (middle.max.x - s.point_at(0.75).x).abs() < 1e-12,
                "{s:?} {middle:?}"
            );
            assert!((middle.max.y - peak).abs() < 1e-12, "{s:?} {middle:?}");
        }
    }

    /// #34336: a region's box is its pieces' boxes together, so it follows a curve, not its
    /// controls. The cubic (2,5), (14,5), (14,15), (2,15) reaches x = 2/8 + 3·14/8 + 3·14/8 + 2/8
    /// = 11 at t = 1/2, its farthest; its controls reach 14. Closed by a line, the region is 9
    /// wide (2..11) and 10 high (5..15); with no pieces, the box is empty.
    #[test]
    fn a_regions_bounds_follow_its_curves() {
        let v = Vec2::new;
        let region = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Cubic {
                        p0: v(2.0, 5.0),
                        p1: v(14.0, 5.0),
                        p2: v(14.0, 15.0),
                        p3: v(2.0, 15.0),
                    },
                    Seg2::Line {
                        a: v(2.0, 15.0),
                        b: v(2.0, 5.0),
                    },
                ],
            },
            holes: vec![],
        };
        let b = region.bounds();
        let got = [b.min.x, b.min.y, b.max.x, b.max.y];
        assert!(
            got.iter()
                .zip([2.0, 5.0, 11.0, 15.0])
                .all(|(a, w)| (a - w).abs() < 1e-3),
            "{got:?}"
        );
        assert!((b.size().x - 9.0).abs() < 2e-3, "{:?}", b.size());
        let empty = Region2 {
            outer: Loop2 { segs: vec![] },
            holes: vec![],
        };
        assert!(empty.bounds().is_empty());
    }

    // For straight boundaries the line intersection and polygon ray test are exact.
    const POLYGON_CLIP: RegionClip = RegionClip {
        close: 1e-7,
        on_grid: 1e-9,
        crossings: |a, b| {
            let ([s], [e]) = (a, b) else {
                panic!("expected one edge pair")
            };
            crate::plate_layout::lines_meet(
                s.start(),
                s.end() - s.start(),
                e.start(),
                e.end() - e.start(),
            )
            .filter(|&p| s.bounds().contains(p) && e.bounds().contains(p))
            .map(|p| (0, s.closest_param(p), 0, e.closest_param(p), p))
            .into_iter()
            .collect()
        },
        contains: Region2::contains,
    };

    #[test]
    fn clipped_bounds_span_separate_pieces_but_exclude_a_point_touch() {
        let v = Vec2::new;
        let clip = solid(square(0.0, 0.0, 10.0));
        // The triangle lies beyond x - y = 10, except at the square's corner.
        let touch = solid(Loop2::polygon(&[v(10.0, 0.0), v(9.0, -2.0), v(12.0, 1.0)]));
        assert!(
            POLYGON_CLIP
                .bounds(&clip, std::slice::from_ref(&touch))
                .is_empty()
        );
        // The two remaining squares cross the left and top sides respectively.
        let pieces = [
            solid(square(-2.0, 1.0, 4.0)),
            touch,
            solid(square(5.0, 8.0, 4.0)),
        ];
        assert_eq!(
            POLYGON_CLIP.bounds(&clip, &pieces),
            Aabb2 {
                min: v(0.0, 1.0),
                max: v(9.0, 10.0)
            }
        );
    }

    #[test]
    fn clipped_bounds_keep_shared_material_and_exclude_hole_edges() {
        let clip = solid(square(0.0, 0.0, 4.0));
        let bounds = |r: &Region2| POLYGON_CLIP.bounds(&clip, std::slice::from_ref(r));
        assert_eq!(bounds(&clip), clip.bounds());
        let mut material = solid(square(-2.0, -2.0, 10.0));
        assert_eq!(bounds(&material), clip.bounds());
        // The hole runs along half of each horizontal edge, leaving only x = 0..2.
        material.holes.push(square(2.0, 0.0, 4.0).reversed());
        assert_eq!(
            bounds(&material),
            Aabb2 {
                min: Vec2::ZERO,
                max: Vec2::new(2.0, 4.0)
            }
        );
        material.holes = vec![clip.outer.reversed()];
        assert!(bounds(&material).is_empty());
    }

    #[test]
    fn clipped_bounds_include_arc_turns_and_stop_at_short_crossings() {
        // Clip the upper semicircle against straight sides. Supply its crossings
        // from the circle and line, independently of how the spans are measured.
        let clip = RegionClip {
            crossings: |a, b| {
                let ([s], [e]) = (a, b) else {
                    panic!("expected one edge pair")
                };
                let Seg2::Arc { center, radius, .. } = *s else {
                    panic!("expected an arc")
                };
                let d = (e.end() - e.start()).normalized().unwrap();
                crate::sketch::line_meets_circle(e.start(), d, center, radius)
                    .into_iter()
                    .flatten()
                    .filter(|&p| p.y >= 0.0 && e.bounds().contains(p))
                    .map(|p| (0, s.closest_param(p), 0, e.closest_param(p), p))
                    .collect()
            },
            ..POLYGON_CLIP
        };
        let bounds = |radius, region: Region2| {
            let arc = Seg2::Arc {
                center: Vec2::ZERO,
                radius,
                start: 0.0,
                sweep: PI,
            };
            let mut b = Aabb2::EMPTY;
            clip.include_inside(&mut b, &arc, &region, region.bounds());
            b
        };
        // The chord at y = 4 runs from -3 to 3. The arc reaches y = 5 between them.
        let cap = bounds(5.0, solid(square(-6.0, 4.0, 12.0)));
        assert!(cap.min.dist(Vec2::new(-3.0, 4.0)) < 1e-12, "{cap:?}");
        assert!(cap.max.dist(Vec2::new(3.0, 5.0)) < 1e-12, "{cap:?}");
        // asin(2e-9) / π is less than MIN_SPLIT. The span ends at the crossing.
        let tip = bounds(1000.0, solid(square(995.0, 2e-6 - 6.0, 6.0)));
        assert!(tip.min.dist(Vec2::new(1000.0, 0.0)) < 1e-12, "{tip:?}");
        assert!(tip.max.dist(Vec2::new(1000.0, 2e-6)) < 1e-12, "{tip:?}");
    }

    #[test]
    fn inradius_of_rectangles_circles_and_rings() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-3 * b.max(1.0);
        let rect = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 4.0),
            Vec2::new(0.0, 4.0),
        ]);
        assert!(
            close(solid(rect.clone()).inradius(1e-3), 2.0),
            "{}",
            solid(rect.clone()).inradius(1e-3)
        );
        assert!(close(rect.inradius(1e-3), 2.0));
        let disc = Loop2::circle(Vec2::new(3.0, -2.0), 5.0);
        assert!(
            close(solid(disc.clone()).inradius(1e-4), 5.0),
            "{}",
            solid(disc).inradius(1e-4)
        );
        // A ring 10 to 6: the material is 4 wide (radius 2); the hole alone has radius 6.
        let ring = Region2 {
            outer: Loop2::circle(Vec2::ZERO, 10.0),
            holes: vec![Loop2::circle(Vec2::ZERO, 6.0).reversed()],
        };
        assert!(close(ring.inradius(1e-4), 2.0), "{}", ring.inradius(1e-4));
        assert!(close(ring.holes[0].inradius(1e-4), 6.0));
        assert_eq!(Region2::default().inradius(1e-3), 0.0);
    }

    #[test]
    fn regions_are_apart_only_when_nothing_meets_or_holds_another() {
        let gap = 1e-3;
        // Side by side, a millimetre apart.
        assert!(regions_apart(
            &[solid(square(0.0, 0.0, 5.0)), solid(square(6.0, 0.0, 5.0))],
            gap
        ));
        // Touching along a side, or at a corner, or closer than the gap: not apart.
        assert!(!regions_apart(
            &[solid(square(0.0, 0.0, 5.0)), solid(square(5.0, 0.0, 5.0))],
            gap
        ));
        assert!(!regions_apart(
            &[solid(square(0.0, 0.0, 5.0)), solid(square(5.0, 5.0, 5.0))],
            gap
        ));
        assert!(!regions_apart(
            &[
                solid(square(0.0, 0.0, 5.0)),
                solid(square(5.0005, 0.0, 5.0))
            ],
            gap
        ));
        // Overlapping, or one inside another: not apart.
        assert!(!regions_apart(
            &[solid(square(0.0, 0.0, 5.0)), solid(square(3.0, 3.0, 5.0))],
            gap
        ));
        assert!(!regions_apart(
            &[solid(square(0.0, 0.0, 10.0)), solid(square(2.0, 2.0, 2.0))],
            gap
        ));
        // Inside another's hole, clear of its edge: apart (a letter in the middle of an O).
        let ring = Region2 {
            outer: square(0.0, 0.0, 10.0),
            holes: vec![square(2.0, 2.0, 6.0).reversed()],
        };
        assert!(regions_apart(
            &[ring.clone(), solid(square(4.0, 4.0, 2.0))],
            gap
        ));
        // Filling the hole: its edge is the hole's.
        assert!(!regions_apart(&[ring, solid(square(2.0, 2.0, 6.0))], gap));
        // Curved boundaries: two circles a little apart, then touching.
        assert!(regions_apart(
            &[
                solid(Loop2::circle(Vec2::ZERO, 1.0)),
                solid(Loop2::circle(Vec2::new(2.01, 0.0), 1.0))
            ],
            gap
        ));
        assert!(!regions_apart(
            &[
                solid(Loop2::circle(Vec2::ZERO, 1.0)),
                solid(Loop2::circle(Vec2::new(2.0, 0.0), 1.0))
            ],
            gap
        ));
        // Nothing to compare, and nonsense gaps.
        assert!(regions_apart(&[], gap) && regions_apart(&[solid(square(0.0, 0.0, 1.0))], gap));
        assert!(!regions_apart(
            &[solid(square(0.0, 0.0, 1.0)), solid(square(5.0, 0.0, 1.0))],
            f64::NAN
        ));
    }

    #[test]
    fn closest_line_projection_and_degeneracy() {
        let line = Seg2::Line {
            a: Vec2::new(-3.0, 4.0),
            b: Vec2::new(7.0, 4.0),
        };
        for (p, t) in [
            (Vec2::new(-9.0, 20.0), 0.0),
            (Vec2::new(2.0, -5.0), 0.5),
            (Vec2::new(15.0, 4.0), 1.0),
        ] {
            assert_eq!(line.closest_param(p), t);
            assert_eq!(line.reversed().closest_param(p), 1.0 - t);
        }
        let a = Vec2::new(1e100, -1e100);
        let b = a + Vec2::new(1e90, 2e90);
        let large = Seg2::Line { a, b };
        assert!((large.closest_param(a.lerp(b, 0.5)) - 0.5).abs() < 1e-6);
        assert_eq!(Seg2::Line { a, b: a }.closest_param(Vec2::ZERO), 0.0);
        let tiny = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(1e-12, 0.0),
        };
        assert_eq!(tiny.closest_param(Vec2::new(0.5e-12, 1.0)), 0.5);
        for line in [line, line.reversed(), tiny] {
            for k in 0..53 {
                let p = Vec2::new(f64::from(k * 17 % 37) - 18.0, f64::from(k * 31 % 29) - 14.0);
                let closest = line.point_at(line.closest_param(p)).dist(p);
                let dense = (0..=8192)
                    .map(|i| line.point_at(f64::from(i) / 8192.0).dist(p))
                    .fold(f64::INFINITY, f64::min);
                assert!(closest <= dense + 1e-12);
            }
        }
    }

    fn sampled_closest(s: &Seg2, p: Vec2) -> f64 {
        let mut t = (0..=64)
            .map(|i| f64::from(i) / 64.0)
            .min_by(|x, y| s.point_at(*x).dist(p).total_cmp(&s.point_at(*y).dist(p)))
            .unwrap_or(0.0);
        for _ in 0..30 {
            let (q, d) = (s.point_at(t), s.derivative(t));
            let (d2, h) = (
                (s.derivative((t + 1e-6).min(1.0)) - s.derivative((t - 1e-6).max(0.0))) / 2e-6,
                q - p,
            );
            let df = d.dot(d) + h.dot(d2);
            if df.abs() < 1e-300 {
                break;
            }
            let nt = (t - h.dot(d) / df).clamp(0.0, 1.0);
            if (nt - t).abs() < 1e-14 {
                t = nt;
                break;
            }
            t = nt;
        }
        t
    }

    #[test]
    fn closest_projection_preserves_clearance_tolerance_and_generic_fallback() {
        use std::f64::consts::TAU;
        let curves = [
            Seg2::Line {
                a: Vec2::new(-4.0, 7.0),
                b: Vec2::new(3.0, -2.0),
            },
            Seg2::Arc {
                center: Vec2::new(3.0, -2.0),
                radius: 6.0,
                start: 5.9,
                sweep: 1.3,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.2,
                sweep: -TAU,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep: TAU,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep: 0.0,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep: 1e-12,
            },
            Seg2::Cubic {
                p0: Vec2::ZERO,
                p1: Vec2::new(2.0, 7.0),
                p2: Vec2::new(6.0, -3.0),
                p3: Vec2::new(8.0, 4.0),
            },
        ];
        for (i, s) in curves.iter().enumerate() {
            for k in 0..101 {
                let p = Vec2::new(f64::from(k * 17 % 37) - 18.0, f64::from(k * 31 % 29) - 14.0);
                let old = sampled_closest(s, p);
                let new = s.closest_param(p);
                // Curves other than lines and arcs keep today's answer wherever it was the nearest.
                if i >= curves.len() - 1
                    && s.point_at(old).dist(p) <= s.point_at(new).dist(p) + 1e-10
                {
                    assert!((new - old).abs() < 1e-9, "{s:?} {p:?}");
                }
                assert!(s.point_at(new).dist(p) <= s.point_at(old).dist(p) + 1e-10);
                let on_curve = s.point_at(f64::from(k) / 100.0);
                assert!(s.point_at(s.closest_param(on_curve)).dist(on_curve) < 1e-9);
            }
        }
        // A full circle's points just before its start, either way round: nearest just before
        // its end, not at its start (Newton from the start stays held there).
        for sweep in [TAU, -TAU] {
            let circle = Seg2::Arc {
                center: Vec2::new(1.0, 2.0),
                radius: 5.0,
                start: 0.6131,
                sweep,
            };
            for delta in [1e-4, 0.01, 0.04] {
                let before = 0.6131 - delta * sweep.signum();
                let p = Vec2::new(1.0, 2.0) + Vec2::from_angle(before) * 4.99;
                assert!(
                    (circle.point_at(circle.closest_param(p)).dist(p) - 0.01).abs() < 1e-9,
                    "sweep {sweep}, {delta}"
                );
            }
        }
    }

    /// The stretch 0 … 10 of the x axis shares with a line on it what the two overlap in, whichever
    /// way that line runs and however far past either end; with one that crosses or touches it, runs
    /// beside it or on its line past its end, or with an arc, nothing. What is shared is covered.
    #[test]
    fn shared_with_is_the_overlap_of_two_lines() {
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line {
            a: Vec2::new(a.0, a.1),
            b: Vec2::new(b.0, b.1),
        };
        let base = line((0.0, 0.0), (10.0, 0.0));
        let tol = 1e-3;
        for (from, to, want) in [
            (4.0, 20.0, (4.0, 10.0)),
            (20.0, 4.0, (4.0, 10.0)),
            (-5.0, 3.0, (0.0, 3.0)),
            (-5.0, 20.0, (0.0, 10.0)),
            (6.0, 2.0, (2.0, 6.0)),
        ] {
            // On the axis, and off it by less than the tolerance.
            for y in [0.0, 5e-4] {
                let shared = base.shared_with(&line((from, y), (to, y)), tol);
                let near = shared.is_some_and(|s| {
                    s.start().dist(Vec2::new(want.0, 0.0)) < 1e-9
                        && s.end().dist(Vec2::new(want.1, 0.0)) < 1e-9
                });
                assert!(near, "{from} to {to} at {y}: {shared:?}");
                let left: f64 = base
                    .uncovered_by(&shared.into_iter().collect::<Vec<_>>(), tol)
                    .iter()
                    .map(Seg2::length)
                    .sum();
                assert!((left - (10.0 - want.1 + want.0)).abs() < 1e-9, "{left}");
            }
        }
        let arc = Seg2::Arc {
            center: Vec2::new(5.0, 0.0),
            radius: 5.0,
            start: 0.0,
            sweep: PI,
        };
        for other in [
            line((5.0, -3.0), (5.0, 3.0)),
            line((5.0, 0.0), (5.0, 3.0)),
            line((0.0, 1.0), (10.0, 1.0)),
            line((10.0, 0.0), (20.0, 0.0)),
            line((12.0, 0.0), (20.0, 0.0)),
            arc,
        ] {
            assert_eq!(base.shared_with(&other, tol), None, "{other:?}");
        }
        assert_eq!(arc.shared_with(&base, tol), None);
    }

    /// The parts of a segment that no cover runs along: a line half covered leaves its other half,
    /// an arc covered at both ends leaves the middle, covers that overlap count once, a cover that
    /// only crosses or touches the segment covers nothing, and nothing covered leaves it whole.
    #[test]
    fn uncovered_by_leaves_the_parts_no_cover_runs_along() {
        let v = Vec2::new;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line {
            a: v(a.0, a.1),
            b: v(b.0, b.1),
        };
        let total = |pieces: &[Seg2]| pieces.iter().map(Seg2::length).sum::<f64>();
        let base = line((0.0, 0.0), (10.0, 0.0));
        let tol = 1e-3;
        // Half covered: the other half is left, from 5 to 10.
        let rest = base.uncovered_by(&[line((0.0, 0.0), (5.0, 0.0))], tol);
        assert_eq!(rest.len(), 1);
        assert!((total(&rest) - 5.0).abs() < 1e-9, "{rest:?}");
        assert!((rest[0].start().x - 5.0).abs() < 1e-9 && (rest[0].end().x - 10.0).abs() < 1e-9);
        // The ends covered, the middle left; overlapping covers and a cover given twice count once.
        let middle = base.uncovered_by(
            &[
                line((0.0, 0.0), (3.0, 0.0)),
                line((2.0, 0.0), (4.0, 0.0)),
                line((8.0, 0.0), (10.0, 0.0)),
                line((8.0, 0.0), (10.0, 0.0)),
            ],
            tol,
        );
        assert_eq!(middle.len(), 1);
        assert!((total(&middle) - 4.0).abs() < 1e-9, "{middle:?}");
        // Covered all along, however it is cut up: nothing is left.
        assert!(
            base.uncovered_by(
                &[line((0.0, 0.0), (6.0, 0.0)), line((6.0, 0.0), (10.0, 0.0))],
                tol
            )
            .is_empty()
        );
        // A cover that crosses it, or touches it with an end, covers nothing; no cover, nothing
        // covered: the whole segment comes back.
        for covers in [
            vec![],
            vec![line((5.0, -3.0), (5.0, 3.0))],
            vec![line((5.0, 0.0), (5.0, 3.0))],
        ] {
            let whole = base.uncovered_by(&covers, tol);
            assert_eq!(whole.len(), 1, "{covers:?}");
            assert!((total(&whole) - 10.0).abs() < 1e-9);
        }
        // A part no longer than the tolerance is not a piece.
        assert!(
            base.uncovered_by(&[line((0.0, 0.0), (9.9995, 0.0))], tol)
                .is_empty()
        );
        // An arc covered at both ends: a three-quarter circle, covered for its first and last
        // quarter turns of 90 degrees, leaves the 90 degrees in the middle.
        let arc = Seg2::Arc {
            center: v(0.0, 0.0),
            radius: 10.0,
            start: 0.0,
            sweep: 3.0 * FRAC_PI_2,
        };
        let covers = [arc.part(0.0, 1.0 / 3.0), arc.part(2.0 / 3.0, 1.0)];
        let middle = arc.uncovered_by(&covers, tol);
        assert_eq!(middle.len(), 1);
        assert!(
            (total(&middle) - 10.0 * FRAC_PI_2).abs() < 1e-6,
            "{middle:?}"
        );
        assert!(
            arc.uncovered_by(&[arc.part(0.0, 0.5), arc.part(0.5, 1.0)], tol)
                .is_empty()
        );
    }

    /// A point's distance from a segment is from the segment as drawn: past a line's end or an
    /// arc's end it is the distance to that end, not to the rest of the line or circle.
    #[test]
    fn distance_to_is_from_the_segment_as_drawn() {
        let v = Vec2::new;
        let line = Seg2::Line {
            a: v(0.0, 0.0),
            b: v(10.0, 0.0),
        };
        assert!((line.distance_to(v(5.0, 3.0)) - 3.0).abs() < 1e-12);
        assert!(
            (line.distance_to(v(13.0, 4.0)) - 5.0).abs() < 1e-12,
            "past the end, from the end"
        );
        let quarter = Seg2::Arc {
            center: v(0.0, 0.0),
            radius: 10.0,
            start: 0.0,
            sweep: FRAC_PI_2,
        };
        assert!(quarter.distance_to(v(0.0, 10.0)) < 1e-9, "on the arc");
        assert!(
            (quarter.distance_to(v(-10.0, 0.0)) - 200f64.sqrt()).abs() < 1e-9,
            "on the circle past the arc, from its end"
        );
    }

    /// x(t)=3t, y(t)=3t(1-t). At t=1e-5 the distance from the start is less
    /// than 3*sqrt(2)*1e-5 < 1e-4, but the point belongs to the curve's interior.
    /// Calling the starts one corner would hide that exact overlap from the splitter.
    #[test]
    fn overlap_start_prefers_an_exact_interior_point_to_a_nearby_end() {
        let curve = Seg2::Cubic {
            p0: Vec2::ZERO,
            p1: Vec2::new(1.0, 1.0),
            p2: Vec2::new(2.0, 1.0),
            p3: Vec2::new(3.0, 0.0),
        };
        let t = 1e-5_f64;
        let part = curve.part(t, 1.0 - t);
        for mirror in [false, true] {
            for turn in [false, true] {
                let place = |s: Seg2| {
                    s.map_controls(|p| {
                        let x = if mirror { -p.x } else { p.x };
                        if turn {
                            Vec2::new(-p.y, x)
                        } else {
                            Vec2::new(x, p.y)
                        }
                    })
                };
                for reverse in [false, true] {
                    let (a, b) = (place(curve), place(part));
                    let (a, b) = if reverse {
                        (a.reversed(), b.reversed())
                    } else {
                        (a, b)
                    };
                    for swap in [false, true] {
                        let (a, b) = if swap { (b, a) } else { (a, b) };
                        let (u, v) = profile_overlap_start(&a, &b, 1e-4, 1e-6).unwrap();
                        let want = if swap { (0.0, t) } else { (t, 0.0) };
                        assert!((u - want.0).abs() < 1e-12 && (v - want.1).abs() < 1e-12);
                    }
                }
            }
        }
        // Equal ends and the existing allowance for ends off the carrier keep their decisions.
        assert_eq!(
            profile_overlap_start(&curve, &curve, 1e-4, 1e-6),
            Some((0.0, 0.0))
        );
        let line = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(3.0, 0.0),
        };
        let offset = Seg2::Line {
            a: Vec2::new(0.0, 5e-5),
            b: Vec2::new(3.0, 5e-5),
        };
        assert_eq!(
            profile_overlap_start(&line, &offset, 1e-4, 1e-6),
            Some((0.0, 0.0))
        );
    }

    /// x=3t, y=1 and y=1+3e*t*(1-t), e=4e-5. The midpoint gap is 3e/4=3e-5,
    /// above the 1e-6 carrier allowance despite equal endpoints. With e=1.25e-6 the
    /// maximum gap is 9.375e-7, below it even though a control lies outside that allowance.
    /// A shifted trim of the very same cubic is the working corner-allowance neighbour.
    #[test]
    fn cubic_shared_boundaries_separate_corner_and_carrier_allowances() {
        let a = [
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(3.0, 1.0),
        ];
        let bulge = |e: f64| {
            [
                a[0],
                a[1] + Vec2::new(0.0, e),
                a[2] + Vec2::new(0.0, e),
                a[3],
            ]
        };
        let b = bulge(4e-5);
        let near = bulge(1.25e-6);
        let [p0, p1, p2, p3] = b;
        let Seg2::Cubic { p0, p1, p2, p3 } =
            (Seg2::Cubic { p0, p1, p2, p3 }).part(1e-5, 1.0 - 1e-5)
        else {
            panic!("a cubic's trim is cubic");
        };
        let trim = [p0, p1, p2, p3];
        assert!(cubic_shared_boundary(a, a, 0.0, 0.0));
        for mirror in [false, true] {
            for turn in [false, true] {
                let place = |p: [Vec2; 4]| {
                    p.map(|q| {
                        let x = if mirror { -q.x } else { q.x };
                        if turn {
                            Vec2::new(-q.y, x)
                        } else {
                            Vec2::new(x, q.y)
                        }
                    })
                };
                for reversed in [false, true] {
                    let orient = |p: [Vec2; 4]| {
                        let [a, b, c, d] = place(p);
                        if reversed { [d, c, b, a] } else { [a, b, c, d] }
                    };
                    for swapped in [false, true] {
                        let same = |a, b| {
                            let (a, b) = (orient(a), orient(b));
                            let (a, b) = if swapped { (b, a) } else { (a, b) };
                            cubic_shared_boundary(a, b, 1e-4, 1e-6)
                        };
                        assert!(!same(a, b), "a real middle cell is not a shared carrier");
                        assert!(same(a, a), "identical controls keep their boundary");
                        let respaced = [
                            a[0],
                            a[1] + Vec2::new(4e-5, 0.0),
                            a[2] - Vec2::new(4e-5, 0.0),
                            a[3],
                        ];
                        assert!(
                            same(a, respaced),
                            "different speeds on a straight carrier still join"
                        );
                        assert!(
                            same(a, near),
                            "subdivision certifies the full distance bound"
                        );
                        assert!(same(b, trim), "nearby ends of the same carrier still join");
                        assert!(
                            !same(a, a.map(|p| p + Vec2::new(0.0, 5e-5))),
                            "parallel carriers stay distinct"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn closest_param_finds_the_nearest_part_of_the_curve() {
        use std::f64::consts::{FRAC_1_SQRT_2, TAU};
        let v = Vec2::new;
        // The lowest sample is on the wrong part of the curve (#10007).
        let doubled = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(100.0, 10.0),
            p2: v(-90.0, 10.0),
            p3: v(10.0, 0.0),
        };
        let p = v(10.0, 1.0);
        assert!(
            (doubled.closest_param(p) - 0.0372).abs() < 1e-3
                && doubled.point_at(doubled.closest_param(p)).dist(p) < 0.08
        );
        // The lowest sample is the answer, its end, and Newton must not walk away from it.
        let s = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(2.0, 7.0),
            p2: v(6.0, -3.0),
            p3: v(8.0, 4.0),
        };
        assert_eq!(s.closest_param(v(4.75, 13.0)), 1.0);
        // A closed curve, which has no exact answer to use, is searched from both ends.
        let closed = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(30.0, 20.0),
            p2: v(-30.0, 20.0),
            p3: v(0.0, 0.0),
        };
        let (start, end) = (closed.point_at(1e-3), closed.point_at(1.0 - 1e-3));
        assert!(
            (closed.closest_param(start) - 1e-3).abs() < 1e-9
                && (closed.closest_param(end) - (1.0 - 1e-3)).abs() < 1e-9
        );
        // A loop tighter than a sample: Newton must stay beside its sample, or it lands far from it.
        let looped = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(440.96668404407825, 8.394467272561808),
            p2: v(-444.93401227675724, 8.394467272561808),
            p3: v(1.5292259603454506, 0.0),
        };
        let p = v(126.39305028911927, 4.398065468717801);
        assert!(looped.point_at(looped.closest_param(p)).dist(p) < 1e-5);
        // A heavy weight rushes the parameter, but refining still ends at the nearest point.
        let a = v(0.9110380263611129, -9.82486500633782);
        let (apex, b) = (
            v(-78.51917171728384, -76.49370802914093),
            v(6.049669594010543, 8.821535281358884),
        );
        let heavy = Seg2::Conic {
            a,
            apex,
            b,
            w: 7243.232077589842,
        };
        let p = v(6.049585703470391, 8.821579216771788);
        assert!(heavy.point_at(heavy.closest_param(p)).dist(p) < 1e-4);
        // A point on the curve is found exactly, also when the last step rounds to no step at all.
        let (a, apex) = (
            v(19.33004733688409, 2.4328030999200934),
            v(16.965885683593374, 10.075495012924941),
        );
        let oval = Seg2::Conic {
            a,
            apex,
            b: v(2.6358383467092836, 5.642691913004848),
            w: FRAC_1_SQRT_2,
        };
        let p = v(4.9066583889092845, 6.2420408748003124);
        assert!(oval.point_at(oval.closest_param(p)).dist(p) < 1e-12);
        // An arc outside its sweep answers with its nearer end.
        let quarter = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 2.0,
            start: 0.0,
            sweep: TAU / 4.0,
        };
        assert_eq!(
            (
                quarter.closest_param(v(3.0, -0.1)),
                quarter.closest_param(v(-0.1, 3.0))
            ),
            (0.0, 1.0)
        );
        assert_eq!(quarter.reversed().closest_param(v(3.0, -0.1)), 1.0);
    }

    /// Two parts of a curve the same distance away: the answer stays the one found first, whatever
    /// the last bit of the two distances says.
    #[test]
    fn closest_param_keeps_the_first_of_two_equally_near_parts() {
        let v = Vec2::new;
        let arch = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(0.3, 10.0),
            p2: v(9.7, 10.0),
            p3: v(10.0, 0.0),
        };
        for k in 0..400 {
            let p = v(5.0, f64::from(k) * 0.0173 - 3.0);
            assert!(
                (arch.closest_param(p) - sampled_closest(&arch, p)).abs() < 1e-9,
                "{p:?}"
            );
        }
    }

    /// Random curves, sharp bends and closed ones among them, and points anywhere, near them and
    /// beside their ends, against a dense search.
    #[test]
    fn closest_param_is_never_further_than_a_dense_search() {
        use std::f64::consts::TAU;
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut unit = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..60 {
            let mut at = |r: f64| Vec2::new((unit() * 2.0 - 1.0) * r, (unit() * 2.0 - 1.0) * r);
            let (p0, p3) = (at(10.0), at(10.0));
            let mut control = [Vec2::ZERO; MAX_BEZIER_CTRL];
            for q in &mut control {
                *q = at(30.0);
            }
            let (center, radius) = (at(5.0), 0.5 + at(10.0).x.abs());
            let curves = [
                Seg2::Cubic {
                    p0,
                    p1: at(10.0),
                    p2: at(10.0),
                    p3,
                },
                Seg2::Cubic {
                    p0,
                    p1: at(200.0),
                    p2: at(200.0),
                    p3,
                },
                Seg2::Cubic {
                    p0,
                    p1: at(30.0),
                    p2: at(30.0),
                    p3: p0,
                },
                Seg2::Conic {
                    a: p0,
                    apex: at(50.0),
                    b: p3,
                    w: det::powf(10.0, at(2.0).x),
                },
                Seg2::Bezier { n: 9, p: control },
                Seg2::Arc {
                    center,
                    radius,
                    start: at(20.0).x,
                    sweep: at(TAU).x,
                },
                Seg2::Arc {
                    center,
                    radius,
                    start: at(20.0).x,
                    sweep: TAU.copysign(at(1.0).x),
                },
            ];
            for s in curves {
                for p in [
                    at(60.0),
                    s.point_at(at(0.5).x + 0.5) + at(2.0),
                    s.start() + at(0.5),
                    s.end() + at(0.5),
                ] {
                    let closest = s.point_at(s.closest_param(p)).dist(p);
                    let dense = (0..=2048)
                        .map(|i| s.point_at(f64::from(i) / 2048.0).dist(p))
                        .fold(f64::INFINITY, f64::min);
                    assert!(
                        closest <= dense + 1e-9 * (1.0 + dense),
                        "{s:?} {p:?}: {closest} against {dense}"
                    );
                }
            }
        }
    }

    /// Nonsense in, a parameter on the curve out: a caller feeds the answer straight to `point_at`.
    #[test]
    fn closest_param_of_hostile_input_stays_in_range() {
        use std::f64::consts::TAU;
        let v = Vec2::new;
        let big = f64::MAX / 4.0;
        let nan = v(f64::NAN, 1.0);
        let curves = [
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep: 0.0,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 0.0,
                start: 0.0,
                sweep: 1.0,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: -2.0,
                start: 0.0,
                sweep: 1.0,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep: 2.0 * TAU,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: big,
                sweep: 1.0,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: f64::INFINITY,
                start: 0.0,
                sweep: 1.0,
            },
            Seg2::Arc {
                center: nan,
                radius: 2.0,
                start: 0.0,
                sweep: 1.0,
            },
            Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: f64::NAN,
                sweep: f64::NAN,
            },
            Seg2::Cubic {
                p0: Vec2::ZERO,
                p1: Vec2::ZERO,
                p2: Vec2::ZERO,
                p3: Vec2::ZERO,
            },
            Seg2::Cubic {
                p0: nan,
                p1: Vec2::ZERO,
                p2: v(1.0, 1.0),
                p3: v(2.0, 0.0),
            },
            Seg2::Cubic {
                p0: v(big, big),
                p1: v(-big, big),
                p2: v(big, -big),
                p3: v(-big, -big),
            },
            Seg2::Conic {
                a: Vec2::ZERO,
                apex: v(1.0, 1.0),
                b: v(2.0, 0.0),
                w: f64::NAN,
            },
            Seg2::Conic {
                a: Vec2::ZERO,
                apex: v(1.0, 1.0),
                b: v(2.0, 0.0),
                w: -1.0,
            },
        ];
        for s in curves {
            for p in [
                Vec2::ZERO,
                v(3.0, -1.0),
                nan,
                v(f64::INFINITY, 0.0),
                v(big, -big),
            ] {
                let t = s.closest_param(p);
                assert!((0.0..=1.0).contains(&t), "{s:?} {p:?}: {t}");
            }
        }
        // A negative radius is a point on the far side of the centre, and still gets the nearest.
        let flipped = Seg2::Arc {
            center: Vec2::ZERO,
            radius: -2.0,
            start: 0.0,
            sweep: 1.0,
        };
        assert!((flipped.closest_param(Vec2::from_angle(0.5) * -3.0) - 0.5).abs() < 1e-6);
    }

    /// The sweep visits only the edges crossing each slab; it must give the triangles that
    /// testing every edge against every slab gives, for a finely sampled ring too (#164).
    #[test]
    fn triangulation_sweep_matches_every_edge_against_every_slab() {
        fn every_edge(r: &Region2, tol: f64) -> Vec<[Vec2; 3]> {
            let mut edges = Vec::new();
            for l in r.loops() {
                let pl = l.polyline(tol);
                for i in 0..pl.len() {
                    let (a, b) = (pl[i], pl[(i + 1) % pl.len()]);
                    if (a.y - b.y).abs() > 1e-12 {
                        edges.push(if a.y < b.y { (a, b) } else { (b, a) });
                    }
                }
            }
            let mut ys: Vec<f64> = edges
                .iter()
                .flat_map(|(a, b): &(Vec2, Vec2)| [a.y, b.y])
                .collect();
            ys.sort_by(f64::total_cmp);
            ys.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
            let x_at =
                |e: &(Vec2, Vec2), y: f64| e.0.x + (y - e.0.y) / (e.1.y - e.0.y) * (e.1.x - e.0.x);
            let mut out = Vec::new();
            for w in ys.windows(2) {
                let ym = (w[0] + w[1]) * 0.5;
                let mut span: Vec<_> = edges
                    .iter()
                    .filter(|e| e.0.y <= ym && e.1.y >= ym)
                    .collect();
                span.sort_by(|a, b| x_at(a, ym).total_cmp(&x_at(b, ym)));
                for pair in span.chunks(2) {
                    let [l, r] = pair else { continue };
                    let (a, b) = (
                        Vec2::new(x_at(l, w[0]), w[0]),
                        Vec2::new(x_at(r, w[0]), w[0]),
                    );
                    let (c, d) = (
                        Vec2::new(x_at(r, w[1]), w[1]),
                        Vec2::new(x_at(l, w[1]), w[1]),
                    );
                    out.extend([[a, b, c], [a, c, d]]);
                }
            }
            out
        }
        let comb = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(9.0, 0.0),
            Vec2::new(9.0, 6.0),
            Vec2::new(7.0, 2.0),
            Vec2::new(5.0, 7.0),
            Vec2::new(3.0, 2.5),
            Vec2::new(1.0, 6.0),
        ]);
        let ring = Region2 {
            outer: Loop2::circle(Vec2::ZERO, 45.0),
            holes: vec![Loop2::circle(Vec2::ZERO, 40.0).reversed()],
        };
        let regions = [
            Region2 {
                outer: comb,
                holes: vec![Loop2::circle(Vec2::new(4.5, 1.2), 0.6).reversed()],
            },
            ring,
        ];
        for (r, tol) in regions.iter().zip([1e-3, 1e-4]) {
            let tris = r.triangulate(tol);
            assert!(tris.len() > 100);
            assert_eq!(tris, every_edge(r, tol));
        }
    }

    #[test]
    fn a_prepared_region_answers_as_its_loops_polylines_do() {
        // A plate with two round holes and a triangular one, and a disc, at random points (fixed
        // seed), at each loop's polyline corners and on its segments, at the holes' centres, and
        // at points that are not finite or huge.
        let holes = vec![
            Loop2::circle(Vec2::new(10.0, 10.0), 3.0),
            Loop2::circle(Vec2::new(25.0, 15.0), 2.5),
            Loop2::polygon(&[
                Vec2::new(30.0, 22.0),
                Vec2::new(36.0, 22.0),
                Vec2::new(33.0, 27.0),
            ]),
        ];
        let regions = [
            Region2 {
                outer: square(0.0, 0.0, 40.0),
                holes,
            },
            Region2 {
                outer: Loop2::circle(Vec2::new(5.0, 5.0), 4.0),
                holes: vec![],
            },
        ];
        let mut seed = 29_950_u64;
        let mut unit = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut points: Vec<Vec2> = (0..400)
            .map(|_| Vec2::new(50.0 * unit() - 5.0, 50.0 * unit() - 5.0))
            .collect();
        for r in &regions {
            for l in r.loops() {
                points.extend(l.polyline(1e-3).iter().copied());
                points.extend(
                    l.segs
                        .iter()
                        .flat_map(|s| [0.0, 0.25, 0.5].map(|t| s.point_at(t))),
                );
            }
        }
        points.extend([
            Vec2::new(10.0, 10.0),
            Vec2::new(25.0, 15.0),
            Vec2::new(f64::NAN, 1.0),
            Vec2::new(f64::INFINITY, 1.0),
            Vec2::new(1e300, 1.0),
        ]);
        let mut inside = 0;
        for r in &regions {
            let prepared = r.prepared();
            for p in &points {
                let want = r.outer.polyline(1e-3).contains(*p)
                    && !r.holes.iter().any(|h| h.polyline(1e-3).contains(*p));
                assert_eq!(prepared.contains(*p), want, "{p:?}");
                assert_eq!(r.contains(*p), want, "{p:?}");
                inside += usize::from(want);
            }
        }
        assert!(inside > 50, "{inside}");
    }

    #[test]
    fn triangulated_area() {
        let sq = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 8.0),
            Vec2::new(5.0, 3.0),
            Vec2::new(0.0, 8.0),
        ]);
        let r = Region2 {
            outer: sq,
            holes: vec![Loop2::circle(Vec2::new(3.0, 1.5), 1.0).reversed()],
        };
        let tris = r.triangulate(1e-3);
        let a: f64 = tris
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).abs() * 0.5)
            .sum();
        // The circle is a polyline within the tolerance, so the areas agree to about that.
        assert!(
            (a - r.area()).abs() < 1e-3 * r.area(),
            "{a} vs {}",
            r.area()
        );
        for [a, b, c] in &tris {
            let m = (*a + *b + *c) / 3.0;
            assert!(
                (*b - *a).cross(*c - *a).abs() < 1e-12 || r.contains(m),
                "{m:?}"
            );
        }
    }

    #[test]
    fn areas() {
        let sq = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
            Vec2::new(4.0, 3.0),
            Vec2::new(0.0, 3.0),
        ]);
        assert!((sq.signed_area() - 12.0).abs() < 1e-12);
        assert!((sq.reversed().signed_area() + 12.0).abs() < 1e-12);
        let c = Loop2::circle(Vec2::new(5.0, 5.0), 2.0);
        assert!((c.signed_area() - PI * 4.0).abs() < 1e-9);
        assert!(c.is_closed(1e-9));
        let r = Region2 {
            outer: Loop2::circle(Vec2::ZERO, 10.0),
            holes: vec![Loop2::circle(Vec2::ZERO, 5.0).reversed()],
        };
        assert!((r.area() - PI * 75.0).abs() < 1e-9);
        let ip = r.interior_point();
        assert!(r.contains(ip), "{ip:?}");
        assert!(sq.contains(Vec2::new(1.0, 1.0)) && !sq.contains(Vec2::new(5.0, 1.0)));
        assert!(sq.centroid().dist(Vec2::new(2.0, 1.5)) < 1e-9);
    }

    /// A profile far from the origin has the area and centre it has at the origin: they are
    /// summed about a point of the loop, not about the origin, whose terms are the distance
    /// squared (and cubed) and round away a small loop's digits.
    #[test]
    fn areas_and_centres_far_from_the_origin() {
        for far in [0.0, 1e3, 1e5, 1e7] {
            let o = Vec2::new(far, 0.7 * far);
            let outer = square(o.x, o.y, 10.0);
            let hole = square(o.x + 2.0, o.y + 2.0, 2.0).reversed();
            let plate = Region2 {
                outer: outer.clone(),
                holes: vec![hole],
            };
            let ring = Loop2::circle(o + Vec2::new(5.0, 5.0), 5.0);
            let tiny = square(o.x, o.y, 0.01);
            assert!(
                (outer.signed_area() - 100.0).abs() < 1e-6,
                "{far}: square area {}",
                outer.signed_area()
            );
            assert!(
                (tiny.signed_area() - 1e-4).abs() < 1e-8,
                "{far}: 0.01 mm square area {}",
                tiny.signed_area()
            );
            assert!(
                (ring.signed_area() - 25.0 * PI).abs() < 1e-6,
                "{far}: circle area {}",
                ring.signed_area()
            );
            assert!(
                (plate.area() - 96.0).abs() < 1e-6,
                "{far}: plate area {}",
                plate.area()
            );
            let centre = outer.centroid() - o;
            assert!(
                centre.dist(Vec2::new(5.0, 5.0)) < 1e-6,
                "{far}: square centre off by {centre:?}"
            );
            let centre = ring.centroid() - o;
            assert!(
                centre.dist(Vec2::new(5.0, 5.0)) < 1e-6,
                "{far}: circle centre off by {centre:?}"
            );
            // (100 * 5 - 4 * 3) / 96 on each axis.
            let centre = plate.centroid() - o;
            let want = 488.0 / 96.0;
            assert!(
                centre.dist(Vec2::new(want, want)) < 1e-6,
                "{far}: plate centre off by {centre:?}"
            );
        }
    }
}
