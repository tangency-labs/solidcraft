//! Analytic polygon and canonical-circle clipping. Uncertain predicates refuse
//! the whole operation.
//!
//! Where a line meets the outline is decided from the represented inputs alone: enclosures
//! decide what they can, and exact arithmetic ([`exact`]) or the exact orientation of input
//! points decides the rest. So a line through a corner, within rounding of one, or along an
//! edge has one answer. Only products below 2^-968 can leave it uncertain.
//!
//! Preparation proves simple, exactly closed loops and disjoint interior holes.
//! Consequently even-odd crossings equal outer minus the union of holes. Boundary
//! intervals are removed separately; isolated contacts split, never join, spans.

use super::support::{HatchSeg, HatchVec};
use crate::math::Vec2;
use crate::prism::profile::{Region2, Seg2};

use super::budget::{Budget, Limits};
use super::phase::Param;
use super::{Invalid, MAX_LENGTH_MM};

mod arc;
mod circle;
mod exact;
mod sweep;

use exact::{Exact, Line};

type Result<T> = std::result::Result<T, Invalid>;
const UNCERTAIN: Invalid = Invalid("unresolved clipping arithmetic");

/// An enclosure of a real arithmetic result on represented f64 inputs.
/// Open endpoints retain a strict certificate; rounding never decides contact.
/// A sign that an enclosure leaves open is read from the exact value ([`Exact`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bound {
    lo: f64,
    hi: f64,
    lo_open: bool,
    hi_open: bool,
}

impl Bound {
    fn point(x: f64) -> Result<Self> {
        Self::new(x, x)
    }

    fn new(lo: f64, hi: f64) -> Result<Self> {
        if lo.is_finite() && hi.is_finite() && lo <= hi {
            Ok(Self {
                lo,
                hi,
                lo_open: false,
                hi_open: false,
            })
        } else {
            Err(UNCERTAIN)
        }
    }

    fn parameter(value: Param) -> Result<Self> {
        let mut bound = Self::new(value.lo(), value.hi())?;
        // Distinct tight neighbours cannot equal the exact dyadic parameter.
        bound.lo_open = value.lo() != value.hi();
        bound.hi_open = bound.lo_open;
        let nearest = value.nearest();
        if nearest.is_finite() && nearest >= bound.lo && nearest <= bound.hi {
            Ok(bound)
        } else {
            Err(UNCERTAIN)
        }
    }

    fn add(self, other: Self) -> Result<Self> {
        let low = sum(self.lo, other.lo)?;
        let high = sum(self.hi, other.hi)?;
        let mut result = Self::new(low.lo, high.hi)?;
        result.lo_open = low.lo_open || self.lo_open || other.lo_open;
        result.hi_open = high.hi_open || self.hi_open || other.hi_open;
        Ok(result)
    }

    fn neg(self) -> Self {
        Self {
            lo: -self.hi,
            hi: -self.lo,
            lo_open: self.hi_open,
            hi_open: self.lo_open,
        }
    }

    fn sub(self, other: Self) -> Result<Self> {
        self.add(other.neg())
    }

    fn mul(self, other: Self) -> Result<Self> {
        let mut result = Self {
            lo: f64::INFINITY,
            hi: f64::NEG_INFINITY,
            lo_open: true,
            hi_open: true,
        };
        for (a, a_open) in [(self.lo, self.lo_open), (self.hi, self.hi_open)] {
            for (b, b_open) in [(other.lo, other.lo_open), (other.hi, other.hi_open)] {
                let v = product(a, b)?;
                // A zero factor makes the product attainable regardless of the
                // other endpoint. Otherwise an excluded factor excludes this corner.
                let open = (a_open && b != 0.0) || (b_open && a != 0.0);
                if v.lo < result.lo {
                    result.lo = v.lo;
                    result.lo_open = open || v.lo_open;
                } else if v.lo == result.lo {
                    result.lo_open &= open || v.lo_open;
                }
                if v.hi > result.hi {
                    result.hi = v.hi;
                    result.hi_open = open || v.hi_open;
                } else if v.hi == result.hi {
                    result.hi_open &= open || v.hi_open;
                }
            }
        }
        Self::new(result.lo, result.hi)?;
        Ok(result)
    }

    fn div(self, other: Self) -> Result<Self> {
        if other.lo <= 0.0 && other.hi >= 0.0 {
            return Err(UNCERTAIN);
        }
        let mut result = Self {
            lo: f64::INFINITY,
            hi: f64::NEG_INFINITY,
            lo_open: true,
            hi_open: true,
        };
        for (a, a_open) in [(self.lo, self.lo_open), (self.hi, self.hi_open)] {
            for (b, b_open) in [(other.lo, other.lo_open), (other.hi, other.hi_open)] {
                let q = a / b;
                let mut v = if a == 0.0 || b.abs() == 1.0 || a == b || a == -b {
                    Self::point(q)?
                } else {
                    let mut bound = Self::new(
                        -crate::geom::certified::next_up(-q),
                        crate::geom::certified::next_up(q),
                    )?;
                    // A nearest-rounded quotient lies strictly between its neighbours,
                    // including when the quotient itself happens to be exact.
                    bound.lo_open = true;
                    bound.hi_open = true;
                    bound
                };
                // A zero numerator is independent of the denominator's endpoint.
                let open = a_open || (b_open && a != 0.0);
                v.lo_open |= open;
                v.hi_open |= open;
                if v.lo < result.lo {
                    result.lo = v.lo;
                    result.lo_open = v.lo_open;
                } else if v.lo == result.lo {
                    result.lo_open &= v.lo_open;
                }
                if v.hi > result.hi {
                    result.hi = v.hi;
                    result.hi_open = v.hi_open;
                } else if v.hi == result.hi {
                    result.hi_open &= v.hi_open;
                }
            }
        }
        Self::new(result.lo, result.hi)?;
        Ok(result)
    }

    fn sign(self) -> Result<i8> {
        if self.lo > 0.0 || (self.lo == 0.0 && self.lo_open) {
            Ok(1)
        } else if self.hi < 0.0 || (self.hi == 0.0 && self.hi_open) {
            Ok(-1)
        } else if self.lo == 0.0 && self.hi == 0.0 {
            Ok(0)
        } else {
            Err(UNCERTAIN)
        }
    }

    fn middle(self) -> Result<f64> {
        let value = self.lo + (self.hi - self.lo) * 0.5;
        if value.is_finite() && value >= self.lo && value <= self.hi {
            Ok(value)
        } else {
            Err(UNCERTAIN)
        }
    }
}

// Error-free addition (with gradual underflow). Reject overflow before using
// the residual. Exact operations retain exact zero, rather than an EPS band.
fn sum(a: f64, b: f64) -> Result<Bound> {
    let value = a + b;
    if !value.is_finite() {
        return Err(UNCERTAIN);
    }
    let part = value - a;
    let error = (a - (value - part)) + (b - part);
    if !error.is_finite() {
        return Err(UNCERTAIN);
    }
    let mut bound = Bound::new(
        if error < 0.0 {
            -crate::geom::certified::next_up(-value)
        } else {
            value
        },
        if error > 0.0 {
            crate::geom::certified::next_up(value)
        } else {
            value
        },
    )?;
    // A nonzero error-free residual puts the exact sum strictly between these
    // adjacent doubles. Preserve that certificate through subsequent operations.
    bound.lo_open = error != 0.0;
    bound.hi_open = error != 0.0;
    Ok(bound)
}

fn product(a: f64, b: f64) -> Result<Bound> {
    let value = a * b;
    if !value.is_finite() {
        return Err(UNCERTAIN);
    }
    if a == 0.0 || b == 0.0 || a.abs() == 1.0 || b.abs() == 1.0 {
        return Bound::point(value);
    }
    // Bound the exact product's quantum from BOTH operands, not the exponent
    // of its rounded result (which can carry across a power-of-two boundary).
    // If this quantum is smaller than the least subnormal, even a normal
    // product can have a nonzero FMA residual that rounds to zero.
    if quantum_exponent(a) + quantum_exponent(b) < -1074 {
        return Bound::new(
            -crate::geom::certified::next_up(-value),
            crate::geom::certified::next_up(value),
        );
    }
    // Here the exact product and the rounded value are both multiples of
    // 2^-1074 or larger. A nonzero residual therefore cannot round to zero.
    let error = a.mul_add(b, -value);
    if !error.is_finite() {
        return Err(UNCERTAIN);
    }
    let mut bound = Bound::new(
        if error < 0.0 {
            -crate::geom::certified::next_up(-value)
        } else {
            value
        },
        if error > 0.0 {
            crate::geom::certified::next_up(value)
        } else {
            value
        },
    )?;
    // The guarded FMA residual is exact, so a nonzero residual excludes both
    // neighbours. The underflow enclosure above deliberately stays closed.
    bound.lo_open = error != 0.0;
    bound.hi_open = error != 0.0;
    Ok(bound)
}

fn quantum_exponent(value: f64) -> i32 {
    let exponent = ((value.to_bits() >> 52) & 0x7ff) as i32;
    if exponent == 0 {
        -1074
    } else {
        exponent - 1075
    }
}

fn difference(a: f64, b: f64) -> Result<Bound> {
    sum(a, -b)
}

/// The exact side of the directed line `a -> b` that `p` lies on: 1 left, -1 right, 0 on it.
fn orient(a: Vec2, b: Vec2, p: Vec2) -> Result<i8> {
    crate::geom::expansion::orient2d_sign([a.x, a.y], [b.x, b.y], [p.x, p.y])
        .map(|side| side as i8)
        .ok_or(UNCERTAIN)
}

fn in_box(p: Vec2, a: Vec2, b: Vec2) -> bool {
    p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y)
}

fn intersect(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Result<bool> {
    if a.x.max(b.x) < c.x.min(d.x)
        || c.x.max(d.x) < a.x.min(b.x)
        || a.y.max(b.y) < c.y.min(d.y)
        || c.y.max(d.y) < a.y.min(b.y)
    {
        return Ok(false);
    }
    let ab_c = orient(a, b, c)?;
    let ab_d = orient(a, b, d)?;
    let cd_a = orient(c, d, a)?;
    let cd_b = orient(c, d, b)?;
    Ok((ab_c == 0 && in_box(c, a, b))
        || (ab_d == 0 && in_box(d, a, b))
        || (cd_a == 0 && in_box(a, c, d))
        || (cd_b == 0 && in_box(b, c, d))
        || (ab_c * ab_d < 0 && cd_a * cd_b < 0))
}

fn push<T>(items: &mut Vec<T>, item: T) -> Result<()> {
    items
        .try_reserve(1)
        .map_err(|_| Invalid("clipping allocation failed"))?;
    items.push(item);
    Ok(())
}

/// One straight edge of a mixed (line + arc) region.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineEdge {
    pub(super) a: Vec2,
    pub(super) b: Vec2,
    pub(super) a_key: usize,
    pub(super) b_key: usize,
    pub(super) loop_idx: usize,
}

/// Owned and immutable after complete, bounded topology validation.
#[derive(Debug)]
pub(super) struct PreparedRegion {
    shape: PreparedShape,
}

#[derive(Debug)]
enum PreparedShape {
    Polygonal {
        loops: Vec<Vec<Vec2>>,
        circles: Vec<circle::Circle>,
    },
    Circular(circle::CircularRegion),
    Mixed {
        lines: Vec<LineEdge>,
        arcs: Vec<arc::ArcEdge>,
        circles: Vec<(usize, circle::Circle)>,
    },
}

fn is_canonical_circle_loop(boundary: &crate::prism::profile::Loop2) -> bool {
    use std::f64::consts::{PI, TAU};
    match boundary.segs.as_slice() {
        [Seg2::Arc { start, sweep, .. }] => {
            (*start == 0.0 && *sweep == TAU) || (*start == TAU && *sweep == -TAU)
        }
        [Seg2::Arc {
            center: c1,
            radius: r1,
            start: a,
            sweep: sa,
        }, Seg2::Arc {
            center: c2,
            radius: r2,
            start: b,
            sweep: sb,
        }] => {
            let forward =
                *sa == PI && *sb == PI && ((*a == 0.0 && *b == PI) || (*b == 0.0 && *a == PI));
            let reversed =
                *sa == -PI && *sb == -PI && ((*a == TAU && *b == PI) || (*b == TAU && *a == PI));
            c1 == c2 && r1 == r2 && (forward || reversed)
        }
        _ => false,
    }
}

fn is_line_only_loop(boundary: &crate::prism::profile::Loop2) -> bool {
    !boundary.segs.is_empty()
        && boundary
            .segs
            .iter()
            .all(|seg| matches!(seg, Seg2::Line { .. }))
}

impl PreparedRegion {
    pub fn new(region: &Region2, budget: &mut Budget) -> Result<Self> {
        if region.holes.len() > Limits::default().input_pieces {
            return Err(Invalid("too many region holes"));
        }
        // Fast path 1: canonical circular outer and all canonical circular holes.
        if is_canonical_circle_loop(&region.outer)
            && region.holes.iter().all(is_canonical_circle_loop)
        {
            return Ok(Self {
                shape: PreparedShape::Circular(circle::CircularRegion::new(region, budget)?),
            });
        }
        // Fast path 2: pure polygonal outer and pure polygonal or canonical circular holes.
        let pure_poly_and_circles = is_line_only_loop(&region.outer)
            && region
                .holes
                .iter()
                .all(|h| is_line_only_loop(h) || is_canonical_circle_loop(h));
        if !pure_poly_and_circles {
            return Self::new_mixed(region, budget);
        }
        let mut loops = Vec::new();
        let mut circles = Vec::new();
        for (loop_index, boundary) in region.loops().enumerate() {
            let n = boundary.segs.len();
            budget.input_pieces(n)?;
            budget.work(n)?;
            if loop_index > 0 && matches!(boundary.segs.first(), Some(Seg2::Arc { .. })) {
                let circle = circle::Circle::new(boundary, budget)?;
                push(&mut circles, circle)?;
                continue;
            }
            if n < 3 {
                return Err(Invalid("a polygon loop needs at least three edges"));
            }
            let mut points = Vec::new();
            for (i, seg) in boundary.segs.iter().enumerate() {
                seg.check(MAX_LENGTH_MM).map_err(Invalid)?;
                let Seg2::Line { a, b } = *seg else {
                    return Err(Invalid("not supported yet: non-Line hatch boundary"));
                };
                let next = boundary
                    .segs
                    .get(if i + 1 == n { 0 } else { i + 1 })
                    .ok_or(Invalid("invalid boundary edge"))?;
                let Seg2::Line { a: next_start, .. } = *next else {
                    return Err(Invalid("not supported yet: non-Line hatch boundary"));
                };
                if b != next_start {
                    return Err(Invalid("hatch boundary must be exactly closed"));
                }
                push(&mut points, a)?;
            }
            push(&mut loops, points)?;
        }
        if loops.is_empty() {
            return Err(Invalid("missing outer boundary"));
        }
        sweep::validate_loops(&loops, &circles, budget)?;
        Ok(Self {
            shape: PreparedShape::Polygonal { loops, circles },
        })
    }

    /// Prepares a general region whose loops contain any combination of straight
    /// `Seg2::Line` segments, partial `Seg2::Arc` segments, and canonical full circles.
    fn new_mixed(region: &Region2, budget: &mut Budget) -> Result<Self> {
        use std::f64::consts::TAU;

        let mut lines = Vec::new();
        let mut arcs = Vec::new();
        let mut circles = Vec::new();
        let mut loop_reps = Vec::new();
        let mut next_key = 0usize;
        let mut next_arc_id = 0usize;

        for (loop_idx, boundary) in region.loops().enumerate() {
            let n = boundary.segs.len();
            budget.input_pieces(n)?;
            budget.work(n)?;
            if n == 0 {
                return Err(Invalid("a polygon loop needs at least three edges"));
            }
            if is_canonical_circle_loop(boundary) {
                let c = circle::Circle::new(boundary, budget)?;
                push(&mut circles, (loop_idx, c))?;
                // Use a boundary point for the outer circle (its center may lie inside a
                // centered hole) and the center for hole circles.
                let rep = if loop_idx == 0 {
                    Vec2::new(c.center.x + c.radius, c.center.y)
                } else {
                    c.center
                };
                push(&mut loop_reps, rep)?;
                continue;
            }
            // Validate every segment first (rejecting splines/higher-order curves and bad params).
            for seg in &boundary.segs {
                seg.check(MAX_LENGTH_MM).map_err(Invalid)?;
            }
            if n == 1 {
                return Err(Invalid("hatch boundary must be exactly closed"));
            }
            let has_arc = boundary.segs.iter().any(|s| matches!(s, Seg2::Arc { .. }));
            if !has_arc && n < 3 {
                return Err(Invalid("a polygon loop needs at least three edges"));
            }

            // Build canonical shared vertices around the closed loop.
            let mut verts = Vec::new();
            let mut vert_keys = Vec::new();
            for i in 0..n {
                budget.work(1)?;
                let prev = boundary
                    .segs
                    .get(if i == 0 { n - 1 } else { i - 1 })
                    .ok_or(UNCERTAIN)?;
                let cur = boundary.segs.get(i).ok_or(UNCERTAIN)?;
                let prev_end = prev.end();
                let cur_start = cur.start();
                let shared = match (*prev, *cur) {
                    (Seg2::Line { b, .. }, Seg2::Line { a, .. }) => {
                        if b != a {
                            return Err(Invalid("hatch boundary must be exactly closed"));
                        }
                        a
                    }
                    (Seg2::Line { b, .. }, Seg2::Arc { radius, .. }) => {
                        let gap = Vec2::new(b.x - cur_start.x, b.y - cur_start.y).len();
                        if !gap.is_finite() || gap > arc::arc_closure_tol(b, cur_start, radius) {
                            return Err(Invalid("hatch boundary must be exactly closed"));
                        }
                        b
                    }
                    (Seg2::Arc { radius, .. }, Seg2::Line { a, .. }) => {
                        let gap = Vec2::new(prev_end.x - a.x, prev_end.y - a.y).len();
                        if !gap.is_finite() || gap > arc::arc_closure_tol(prev_end, a, radius) {
                            return Err(Invalid("hatch boundary must be exactly closed"));
                        }
                        a
                    }
                    (
                        Seg2::Arc {
                            center: c1,
                            radius: r1,
                            ..
                        },
                        Seg2::Arc {
                            center: c2,
                            radius: r2,
                            ..
                        },
                    ) => {
                        let gap =
                            Vec2::new(prev_end.x - cur_start.x, prev_end.y - cur_start.y).len();
                        // Two arcs on the exact same circle with mismatched center/radius by 1 ULP
                        // or non-matching seams must not be silently repaired; only exact trig
                        // evaluation rounding (e.g. sin(PI)/sin(TAU)) is absorbed.
                        let tol = if c1 == c2 && r1 == r2 {
                            arc::arc_closure_tol(prev_end, cur_start, r1)
                        } else {
                            arc::arc_closure_tol(prev_end, cur_start, r1.max(r2))
                        };
                        if !gap.is_finite() || gap > tol {
                            return Err(Invalid("hatch boundary must be exactly closed"));
                        }
                        cur_start
                    }
                    _ => return Err(Invalid("not supported yet: free-form hatch boundary")),
                };
                push(&mut verts, shared)?;
                push(&mut vert_keys, next_key)?;
                next_key = next_key.checked_add(1).ok_or(UNCERTAIN)?;
            }

            let rep = *verts.first().ok_or(UNCERTAIN)?;
            push(&mut loop_reps, rep)?;

            for (i, seg) in boundary.segs.iter().enumerate() {
                budget.work(1)?;
                let next_i = if i + 1 == n { 0 } else { i + 1 };
                let a = *verts.get(i).ok_or(UNCERTAIN)?;
                let b = *verts.get(next_i).ok_or(UNCERTAIN)?;
                let a_key = *vert_keys.get(i).ok_or(UNCERTAIN)?;
                let b_key = *vert_keys.get(next_i).ok_or(UNCERTAIN)?;
                match *seg {
                    Seg2::Line { .. } => {
                        if a == b {
                            return Err(Invalid("collapsed curve"));
                        }
                        push(
                            &mut lines,
                            LineEdge {
                                a,
                                b,
                                a_key,
                                b_key,
                                loop_idx,
                            },
                        )?;
                    }
                    Seg2::Arc {
                        center,
                        radius,
                        start,
                        sweep,
                    } => {
                        if sweep.abs() >= TAU {
                            return Err(Invalid(
                                "not supported yet: noncanonical circular hatch boundary",
                            ));
                        }
                        let pieces = arc::minor_arcs(center, radius, start, sweep, a, b)?;
                        let count = pieces.len();
                        let mid_key = if count == 2 {
                            let k = next_key;
                            next_key = next_key.checked_add(1).ok_or(UNCERTAIN)?;
                            Some(k)
                        } else {
                            None
                        };
                        for (pi, (pa, pb, ccw)) in pieces.into_iter().enumerate() {
                            let (ka, kb) = match (count, pi, mid_key) {
                                (1, _, _) => (a_key, b_key),
                                (2, 0, Some(mk)) => (a_key, mk),
                                (2, 1, Some(mk)) => (mk, b_key),
                                _ => return Err(UNCERTAIN),
                            };
                            let edge = arc::ArcEdge {
                                center,
                                radius,
                                a: pa,
                                b: pb,
                                a_key: ka,
                                b_key: kb,
                                ccw,
                                arc_id: next_arc_id,
                                loop_idx,
                            };
                            next_arc_id = next_arc_id.checked_add(1).ok_or(UNCERTAIN)?;
                            edge.check_bounds(budget)?;
                            push(&mut arcs, edge)?;
                        }
                    }
                    _ => return Err(Invalid("not supported yet: free-form hatch boundary")),
                }
            }
        }

        if loop_reps.is_empty() {
            return Err(Invalid("missing outer boundary"));
        }
        sweep::validate_mixed_loops(&lines, &arcs, &circles, &loop_reps, budget)?;
        Ok(Self {
            shape: PreparedShape::Mixed {
                lines,
                arcs,
                circles,
            },
        })
    }

    /// Projects the region once into `frame` and prepares a monotone active-edge
    /// scanline for clipping a family's ascending (`ascending == true`) or
    /// descending (`ascending == false`) normal offsets in O(E log E + K log K).
    pub fn prepare_family(
        &self,
        frame: Frame,
        ascending: bool,
        budget: &mut Budget,
    ) -> Result<PreparedFamily<'_>> {
        PreparedFamily::new(self, frame, ascending, budget)
    }

    /// Encloses the complete boundary's normal range, including extremal candidates.
    #[cfg(test)]
    pub fn normal_bounds(&self, frame: &Frame, budget: &mut Budget) -> Result<(f64, f64)> {
        match &self.shape {
            PreparedShape::Circular(region) => region.normal_bounds(frame, budget),
            PreparedShape::Polygonal { loops, circles } => {
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for points in loops {
                    for &p in points {
                        budget.work(1)?;
                        let (_, h) = frame.project(p)?;
                        lo = lo.min(h.lo);
                        hi = hi.max(h.hi);
                    }
                }
                for &c in circles {
                    let (c_lo, c_hi) = c.normal_bounds(frame, budget)?;
                    lo = lo.min(c_lo);
                    hi = hi.max(c_hi);
                }
                let bounds = Bound::new(lo, hi)?;
                Ok((bounds.lo, bounds.hi))
            }
            PreparedShape::Mixed {
                lines,
                arcs,
                circles,
            } => {
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                for l in lines {
                    budget.work(2)?;
                    let (_, ah) = frame.project(l.a)?;
                    let (_, bh) = frame.project(l.b)?;
                    lo = lo.min(ah.lo).min(bh.lo);
                    hi = hi.max(ah.hi).max(bh.hi);
                }
                for a in arcs {
                    let (a_lo, a_hi) = a.normal_bounds(frame, budget)?;
                    lo = lo.min(a_lo);
                    hi = hi.max(a_hi);
                }
                for &(_, c) in circles {
                    let (c_lo, c_hi) = c.normal_bounds(frame, budget)?;
                    lo = lo.min(c_lo);
                    hi = hi.max(c_hi);
                }
                let bounds = Bound::new(lo, hi)?;
                Ok((bounds.lo, bounds.hi))
            }
        }
    }

    /// Exact scalar offsets retained for the existing clipping fixtures.
    #[cfg(test)]
    pub fn clip(&self, frame: &Frame, offset: f64, budget: &mut Budget) -> Result<ClippedLine> {
        self.clip_line(&Line::new(frame, Exact::sum(&[offset])?)?, budget)
    }

    /// Classify the exact represented-input normal offset, through its enclosure first.
    /// `nearest()` is used only later, when constructing rounded output points.
    #[cfg(test)]
    pub fn clip_parameter(
        &self,
        frame: &Frame,
        offset: Param,
        budget: &mut Budget,
    ) -> Result<ClippedLine> {
        budget.work(1)?;
        self.clip_line(&Line::new(frame, Exact::parameter(offset)?)?, budget)
    }

    #[cfg(test)]
    fn clip_line(&self, line: &Line<'_>, budget: &mut Budget) -> Result<ClippedLine> {
        let (loops, circles) = match &self.shape {
            PreparedShape::Polygonal { loops, circles } => (loops, circles),
            PreparedShape::Circular(region) => return region.clip(line, budget),
            PreparedShape::Mixed {
                lines,
                arcs,
                circles,
            } => return clip_mixed_line(lines, arcs, circles, line, budget),
        };
        let mut events = Vec::new();
        let mut base = 0usize;
        for points in loops {
            let mut projected = Vec::new();
            for (i, &p) in points.iter().enumerate() {
                budget.work(1)?;
                let (t, height) = line.frame.project(p)?;
                // An enclosure that reaches both sides of the line leaves the side to the
                // exact height.
                let sign = if let Ok(sign) = height.sub(line.offset)?.sign() {
                    sign
                } else {
                    budget.work(1)?;
                    line.scaled_height(p)?.bound()?.sign()?
                };
                let key = base.checked_add(i).ok_or(UNCERTAIN)?;
                let vertex = Projected {
                    point: p,
                    t,
                    sign,
                    key,
                };
                if sign == 0 {
                    event(
                        &mut events,
                        Event {
                            at: t,
                            key: Key::Vertex(key),
                            toggle: false,
                            boundary: 0,
                            site: Site::Point(p),
                        },
                        budget,
                    )?;
                }
                push(&mut projected, vertex)?;
            }
            for (i, a) in projected.iter().copied().enumerate() {
                budget.work(1)?;
                let b = projected
                    .get(if i + 1 == projected.len() { 0 } else { i + 1 })
                    .copied()
                    .ok_or(UNCERTAIN)?;
                if a.sign == 0 && b.sign == 0 {
                    let (first, last) = if before_on_line(a.point, b.point, line.frame.tangent) {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    event(
                        &mut events,
                        Event {
                            at: first.t,
                            key: Key::Vertex(first.key),
                            toggle: false,
                            boundary: 1,
                            site: Site::Point(first.point),
                        },
                        budget,
                    )?;
                    event(
                        &mut events,
                        Event {
                            at: last.t,
                            key: Key::Vertex(last.key),
                            toggle: false,
                            boundary: -1,
                            site: Site::Point(last.point),
                        },
                        budget,
                    )?;
                } else if (a.sign > 0) != (b.sign > 0) {
                    let (at, key, site) = if a.sign == 0 {
                        (a.t, Key::Vertex(a.key), Site::Point(a.point))
                    } else if b.sign == 0 {
                        (b.t, Key::Vertex(b.key), Site::Point(b.point))
                    } else {
                        // Both heights are enclosed within a few units in the last place of
                        // their own size, and they have opposite signs. So the fraction of the
                        // edge below the line is as narrow, however flat the edge lies to it.
                        let (below, above) = if a.sign < 0 { (a, b) } else { (b, a) };
                        let down = line.scaled_height(below.point)?.bound()?.neg();
                        let up = line.scaled_height(above.point)?.bound()?;
                        let fraction = down.div(down.add(up)?)?;
                        (
                            below.t.add(above.t.sub(below.t)?.mul(fraction)?)?,
                            Key::Edge(a.key),
                            Site::Crossing {
                                below: below.point,
                                above: above.point,
                            },
                        )
                    };
                    event(
                        &mut events,
                        Event {
                            at,
                            key,
                            toggle: true,
                            boundary: 0,
                            site,
                        },
                        budget,
                    )?;
                }
            }
            base = base.checked_add(points.len()).ok_or(UNCERTAIN)?;
        }
        for (i, &c) in circles.iter().enumerate() {
            c.events_with_site(line, i, Site::Enclosed, Site::Enclosed, &mut events, budget)?;
        }
        sweep(events, line.frame.tangent, budget)
    }
}

/// One circular hole pre-projected into a `LineFamily`'s `Frame`, with certified
/// conservative normal bounds `[h_lo, h_hi]` for monotone scanline filtering.
#[derive(Clone, Copy)]
struct ProjectedCircle {
    circle: circle::Circle,
    boundary: usize,
    h_lo: f64,
    h_hi: f64,
}

/// One polygon edge pre-projected into a `LineFamily`'s `Frame`, with certified
/// conservative normal bounds `[h_lo, h_hi]` for monotone scanline filtering.
#[derive(Clone, Copy)]
struct ProjectedEdge {
    a_point: Vec2,
    b_point: Vec2,
    a_t: Bound,
    b_t: Bound,
    a_h: Bound,
    b_h: Bound,
    a_key: usize,
    b_key: usize,
    h_lo: f64,
    h_hi: f64,
}

/// One minor circular arc pre-projected into a `LineFamily`'s `Frame`, with certified
/// conservative normal bounds `[h_lo, h_hi]` for monotone scanline filtering.
#[derive(Clone, Copy)]
struct ProjectedArc {
    arc: arc::ArcEdge,
    a_t: Bound,
    b_t: Bound,
    a_h: Bound,
    b_h: Bound,
    h_lo: f64,
    h_hi: f64,
}

/// Emits exact events for a `LineEdge` against `line` (shared by `PreparedFamily` and
/// horizontal ray-cast hole containment).
#[allow(clippy::too_many_arguments)]
fn emit_projected_line_events(
    a_point: Vec2,
    b_point: Vec2,
    a_t: Bound,
    b_t: Bound,
    a_h: Bound,
    b_h: Bound,
    a_key: usize,
    b_key: usize,
    line: &Line<'_>,
    events: &mut Vec<Event>,
    budget: &mut Budget,
) -> Result<()> {
    let offset = line.offset;
    let a_sign = if let Ok(sign) = a_h.sub(offset)?.sign() {
        sign
    } else {
        budget.work(1)?;
        line.scaled_height(a_point)?.bound()?.sign()?
    };
    let b_sign = if let Ok(sign) = b_h.sub(offset)?.sign() {
        sign
    } else {
        budget.work(1)?;
        line.scaled_height(b_point)?.bound()?.sign()?
    };
    if a_sign == 0 {
        event(
            events,
            Event {
                at: a_t,
                key: Key::Vertex(a_key),
                toggle: false,
                boundary: 0,
                site: Site::Point(a_point),
            },
            budget,
        )?;
    }
    if a_sign == 0 && b_sign == 0 {
        let (first_t, first_key, first_pt, last_t, last_key, last_pt) =
            if before_on_line(a_point, b_point, line.frame.tangent) {
                (a_t, a_key, a_point, b_t, b_key, b_point)
            } else {
                (b_t, b_key, b_point, a_t, a_key, a_point)
            };
        event(
            events,
            Event {
                at: first_t,
                key: Key::Vertex(first_key),
                toggle: false,
                boundary: 1,
                site: Site::Point(first_pt),
            },
            budget,
        )?;
        event(
            events,
            Event {
                at: last_t,
                key: Key::Vertex(last_key),
                toggle: false,
                boundary: -1,
                site: Site::Point(last_pt),
            },
            budget,
        )?;
    } else if (a_sign > 0) != (b_sign > 0) {
        let (at, key, site) = if a_sign == 0 {
            (a_t, Key::Vertex(a_key), Site::Point(a_point))
        } else if b_sign == 0 {
            (b_t, Key::Vertex(b_key), Site::Point(b_point))
        } else {
            let (below_pt, below_t, above_pt, above_t) = if a_sign < 0 {
                (a_point, a_t, b_point, b_t)
            } else {
                (b_point, b_t, a_point, a_t)
            };
            let down = line.scaled_height(below_pt)?.bound()?.neg();
            let up = line.scaled_height(above_pt)?.bound()?;
            let fraction = down.div(down.add(up)?)?;
            (
                below_t.add(above_t.sub(below_t)?.mul(fraction)?)?,
                Key::Edge(a_key),
                Site::Crossing {
                    below: below_pt,
                    above: above_pt,
                },
            )
        };
        event(
            events,
            Event {
                at,
                key,
                toggle: true,
                boundary: 0,
                site,
            },
            budget,
        )?;
    }
    Ok(())
}

/// Clips `line` against all primitives of a mixed region (test helper).
#[cfg(test)]
fn clip_mixed_line(
    lines: &[LineEdge],
    arcs: &[arc::ArcEdge],
    circles: &[(usize, circle::Circle)],
    line: &Line<'_>,
    budget: &mut Budget,
) -> Result<ClippedLine> {
    let mut events = Vec::new();
    for l in lines {
        budget.work(1)?;
        let (a_t, a_h) = line.frame.project(l.a)?;
        let (b_t, b_h) = line.frame.project(l.b)?;
        emit_projected_line_events(
            l.a,
            l.b,
            a_t,
            b_t,
            a_h,
            b_h,
            l.a_key,
            l.b_key,
            line,
            &mut events,
            budget,
        )?;
    }
    for a in arcs {
        budget.work(1)?;
        let (a_t, a_h) = line.frame.project(a.a)?;
        let (b_t, b_h) = line.frame.project(a.b)?;
        a.events(line, a_t, b_t, a_h, b_h, true, &mut events, budget)?;
    }
    for (ci, &(_, c)) in circles.iter().enumerate() {
        c.events_with_site(
            line,
            ci,
            Site::Enclosed,
            Site::Enclosed,
            &mut events,
            budget,
        )?;
    }
    sweep(events, line.frame.tangent, budget)
}

/// Exact horizontal ray-cast test for whether `pt` lies strictly inside the loop
/// represented by `prims` (the subset of a single loop's primitives whose Y intervals
/// straddle `pt.y`), reusing the exact line+arc+circle clipping engine.
fn point_strictly_inside_prims(
    pt: Vec2,
    prims: &[sweep::MixedPrim],
    lines: &[LineEdge],
    arcs: &[arc::ArcEdge],
    circles: &[(usize, circle::Circle)],
    budget: &mut Budget,
) -> Result<bool> {
    if let [sweep::MixedPrim::Circle(ci)] = *prims {
        let &(_, c) = circles.get(ci).ok_or(UNCERTAIN)?;
        return circle::point_strictly_inside(pt, c, budget);
    }
    if prims.is_empty() {
        return Ok(false);
    }
    let frame = Frame::new(pt, Vec2::new(1.0, 0.0))?;
    let line = Line::new(&frame, Exact::sum(&[0.0])?)?;
    let mut events = Vec::new();
    for &prim in prims {
        budget.work(1)?;
        match prim {
            sweep::MixedPrim::Line(i) => {
                let l = *lines.get(i).ok_or(UNCERTAIN)?;
                let (a_t, a_h) = line.frame.project(l.a)?;
                let (b_t, b_h) = line.frame.project(l.b)?;
                emit_projected_line_events(
                    l.a,
                    l.b,
                    a_t,
                    b_t,
                    a_h,
                    b_h,
                    l.a_key,
                    l.b_key,
                    &line,
                    &mut events,
                    budget,
                )?;
            }
            sweep::MixedPrim::Arc(i) => {
                let a = *arcs.get(i).ok_or(UNCERTAIN)?;
                let (a_t, a_h) = line.frame.project(a.a)?;
                let (b_t, b_h) = line.frame.project(a.b)?;
                a.events(&line, a_t, b_t, a_h, b_h, true, &mut events, budget)?;
            }
            sweep::MixedPrim::Circle(ci) => {
                let &(_, c) = circles.get(ci).ok_or(UNCERTAIN)?;
                c.events_with_site(
                    &line,
                    ci,
                    Site::Enclosed,
                    Site::Enclosed,
                    &mut events,
                    budget,
                )?;
            }
        }
    }
    let clipped = sweep(events, line.frame.tangent, budget)?;
    for &(start, end) in &clipped.ends {
        budget.work(1)?;
        if start.hi < 0.0 && 0.0 < end.lo {
            return Ok(true);
        }
        if (start.lo <= 0.0 && 0.0 <= start.hi) || (end.lo <= 0.0 && 0.0 <= end.hi) {
            return Err(UNCERTAIN);
        }
    }
    Ok(false)
}

/// Per-`LineFamily` scanline state: projects every polygon vertex once (`O(E)`)
/// and maintains an active edge set across ascending or descending offsets.
pub(super) struct PreparedFamily<'a> {
    frame: Frame,
    normal_bounds: (f64, f64),
    state: PreparedFamilyState<'a>,
}

enum PreparedFamilyState<'a> {
    Polygonal {
        edges: Vec<ProjectedEdge>,
        active: Vec<usize>,
        next_edge: usize,
        circles: Vec<ProjectedCircle>,
        active_circles: Vec<usize>,
        next_circle: usize,
        ascending: bool,
    },
    Circular {
        region: &'a circle::CircularRegion,
        /// Scanline-indexed holes used when `!region.is_concentric()` and there are multiple holes.
        holes: Vec<ProjectedCircle>,
        active_holes: Vec<usize>,
        next_hole: usize,
        ascending: bool,
    },
    Mixed {
        edges: Vec<ProjectedEdge>,
        active: Vec<usize>,
        next_edge: usize,
        arcs: Vec<ProjectedArc>,
        active_arcs: Vec<usize>,
        next_arc: usize,
        circles: Vec<ProjectedCircle>,
        active_circles: Vec<usize>,
        next_circle: usize,
        ascending: bool,
    },
}

impl<'a> PreparedFamily<'a> {
    /// Builds a scanline-indexed view of `region` in `frame`.
    /// Assumes callers pass offsets monotonically in the direction of `ascending`.
    fn new(
        region: &'a PreparedRegion,
        frame: Frame,
        ascending: bool,
        budget: &mut Budget,
    ) -> Result<Self> {
        match &region.shape {
            PreparedShape::Circular(circular) => {
                let normal_bounds = circular.normal_bounds(&frame, budget)?;
                let mut holes = Vec::new();
                if !circular.is_concentric() && circular.holes().len() > 1 {
                    for (i, &c) in circular.holes().iter().enumerate() {
                        let boundary = i.checked_add(1).ok_or(UNCERTAIN)?;
                        let (h_lo, h_hi) = c.normal_bounds(&frame, budget)?;
                        push(
                            &mut holes,
                            ProjectedCircle {
                                circle: c,
                                boundary,
                                h_lo,
                                h_hi,
                            },
                        )?;
                    }
                    if ascending {
                        sweep::merge_sort(&mut holes, budget, |a, b| {
                            Ok(a.h_lo
                                .partial_cmp(&b.h_lo)
                                .ok_or(UNCERTAIN)?
                                .then_with(|| a.boundary.cmp(&b.boundary))
                                .is_lt())
                        })?;
                    } else {
                        sweep::merge_sort(&mut holes, budget, |a, b| {
                            Ok(b.h_hi
                                .partial_cmp(&a.h_hi)
                                .ok_or(UNCERTAIN)?
                                .then_with(|| a.boundary.cmp(&b.boundary))
                                .is_lt())
                        })?;
                    }
                }
                Ok(Self {
                    frame,
                    normal_bounds,
                    state: PreparedFamilyState::Circular {
                        region: circular,
                        holes,
                        active_holes: Vec::new(),
                        next_hole: 0,
                        ascending,
                    },
                })
            }
            PreparedShape::Polygonal { loops, circles } => {
                let mut edges = Vec::new();
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                let mut base = 0usize;
                for points in loops {
                    let mut projected = Vec::new();
                    for (i, &p) in points.iter().enumerate() {
                        budget.work(1)?;
                        let (t, h) = frame.project(p)?;
                        lo = lo.min(h.lo);
                        hi = hi.max(h.hi);
                        let key = base.checked_add(i).ok_or(UNCERTAIN)?;
                        push(&mut projected, (p, t, h, key))?;
                    }
                    let len = projected.len();
                    for i in 0..len {
                        budget.work(1)?;
                        let (a_point, a_t, a_h, a_key) = *projected.get(i).ok_or(UNCERTAIN)?;
                        let next = if i + 1 == len { 0 } else { i + 1 };
                        let (b_point, b_t, b_h, b_key) = *projected.get(next).ok_or(UNCERTAIN)?;
                        push(
                            &mut edges,
                            ProjectedEdge {
                                a_point,
                                b_point,
                                a_t,
                                b_t,
                                a_h,
                                b_h,
                                a_key,
                                b_key,
                                h_lo: a_h.lo.min(b_h.lo),
                                h_hi: a_h.hi.max(b_h.hi),
                            },
                        )?;
                    }
                    base = base.checked_add(len).ok_or(UNCERTAIN)?;
                }
                let mut proj_circles = Vec::new();
                for (boundary, &c) in circles.iter().enumerate() {
                    let (h_lo, h_hi) = c.normal_bounds(&frame, budget)?;
                    lo = lo.min(h_lo);
                    hi = hi.max(h_hi);
                    push(
                        &mut proj_circles,
                        ProjectedCircle {
                            circle: c,
                            boundary,
                            h_lo,
                            h_hi,
                        },
                    )?;
                }
                let bounds = Bound::new(lo, hi)?;
                if ascending {
                    sweep::merge_sort(&mut edges, budget, |a, b| {
                        Ok(a.h_lo
                            .partial_cmp(&b.h_lo)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.a_key.cmp(&b.a_key))
                            .is_lt())
                    })?;
                    sweep::merge_sort(&mut proj_circles, budget, |a, b| {
                        Ok(a.h_lo
                            .partial_cmp(&b.h_lo)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.boundary.cmp(&b.boundary))
                            .is_lt())
                    })?;
                } else {
                    sweep::merge_sort(&mut edges, budget, |a, b| {
                        Ok(b.h_hi
                            .partial_cmp(&a.h_hi)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.a_key.cmp(&b.a_key))
                            .is_lt())
                    })?;
                    sweep::merge_sort(&mut proj_circles, budget, |a, b| {
                        Ok(b.h_hi
                            .partial_cmp(&a.h_hi)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.boundary.cmp(&b.boundary))
                            .is_lt())
                    })?;
                }
                Ok(Self {
                    frame,
                    normal_bounds: (bounds.lo, bounds.hi),
                    state: PreparedFamilyState::Polygonal {
                        edges,
                        active: Vec::new(),
                        next_edge: 0,
                        circles: proj_circles,
                        active_circles: Vec::new(),
                        next_circle: 0,
                        ascending,
                    },
                })
            }
            PreparedShape::Mixed {
                lines,
                arcs,
                circles,
            } => {
                let mut edges = Vec::new();
                let mut proj_arcs = Vec::new();
                let mut proj_circles = Vec::new();
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;

                for l in lines {
                    budget.work(2)?;
                    let (a_t, a_h) = frame.project(l.a)?;
                    let (b_t, b_h) = frame.project(l.b)?;
                    let h_lo = a_h.lo.min(b_h.lo);
                    let h_hi = a_h.hi.max(b_h.hi);
                    lo = lo.min(h_lo);
                    hi = hi.max(h_hi);
                    push(
                        &mut edges,
                        ProjectedEdge {
                            a_point: l.a,
                            b_point: l.b,
                            a_t,
                            b_t,
                            a_h,
                            b_h,
                            a_key: l.a_key,
                            b_key: l.b_key,
                            h_lo,
                            h_hi,
                        },
                    )?;
                }
                for a in arcs {
                    budget.work(2)?;
                    let (a_t, a_h) = frame.project(a.a)?;
                    let (b_t, b_h) = frame.project(a.b)?;
                    let (h_lo, h_hi) = a.normal_bounds(&frame, budget)?;
                    lo = lo.min(h_lo);
                    hi = hi.max(h_hi);
                    push(
                        &mut proj_arcs,
                        ProjectedArc {
                            arc: *a,
                            a_t,
                            b_t,
                            a_h,
                            b_h,
                            h_lo,
                            h_hi,
                        },
                    )?;
                }
                for (boundary, &(_, c)) in circles.iter().enumerate() {
                    let (h_lo, h_hi) = c.normal_bounds(&frame, budget)?;
                    lo = lo.min(h_lo);
                    hi = hi.max(h_hi);
                    push(
                        &mut proj_circles,
                        ProjectedCircle {
                            circle: c,
                            boundary,
                            h_lo,
                            h_hi,
                        },
                    )?;
                }
                let bounds = Bound::new(lo, hi)?;
                if ascending {
                    sweep::merge_sort(&mut edges, budget, |a, b| {
                        Ok(a.h_lo
                            .partial_cmp(&b.h_lo)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.a_key.cmp(&b.a_key))
                            .is_lt())
                    })?;
                    sweep::merge_sort(&mut proj_arcs, budget, |a, b| {
                        Ok(a.h_lo
                            .partial_cmp(&b.h_lo)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.arc.arc_id.cmp(&b.arc.arc_id))
                            .is_lt())
                    })?;
                    sweep::merge_sort(&mut proj_circles, budget, |a, b| {
                        Ok(a.h_lo
                            .partial_cmp(&b.h_lo)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.boundary.cmp(&b.boundary))
                            .is_lt())
                    })?;
                } else {
                    sweep::merge_sort(&mut edges, budget, |a, b| {
                        Ok(b.h_hi
                            .partial_cmp(&a.h_hi)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.a_key.cmp(&b.a_key))
                            .is_lt())
                    })?;
                    sweep::merge_sort(&mut proj_arcs, budget, |a, b| {
                        Ok(b.h_hi
                            .partial_cmp(&a.h_hi)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.arc.arc_id.cmp(&b.arc.arc_id))
                            .is_lt())
                    })?;
                    sweep::merge_sort(&mut proj_circles, budget, |a, b| {
                        Ok(b.h_hi
                            .partial_cmp(&a.h_hi)
                            .ok_or(UNCERTAIN)?
                            .then_with(|| a.boundary.cmp(&b.boundary))
                            .is_lt())
                    })?;
                }
                Ok(Self {
                    frame,
                    normal_bounds: (bounds.lo, bounds.hi),
                    state: PreparedFamilyState::Mixed {
                        edges,
                        active: Vec::new(),
                        next_edge: 0,
                        arcs: proj_arcs,
                        active_arcs: Vec::new(),
                        next_arc: 0,
                        circles: proj_circles,
                        active_circles: Vec::new(),
                        next_circle: 0,
                        ascending,
                    },
                })
            }
        }
    }

    /// Returns the certified normal bounds computed during projection.
    pub fn normal_bounds(&self) -> (f64, f64) {
        self.normal_bounds
    }

    /// Clips the next monotone normal offset against only the active edges and
    /// circular holes whose certified `[h_lo, h_hi]` interval overlaps `offset`.
    pub fn clip_parameter(&mut self, offset: Param, budget: &mut Budget) -> Result<ClippedLine> {
        budget.work(1)?;
        let line = Line::new(&self.frame, Exact::parameter(offset)?)?;
        let offset = line.offset;
        match &mut self.state {
            PreparedFamilyState::Circular {
                region: circular,
                holes,
                active_holes,
                next_hole,
                ascending,
            } => {
                if holes.is_empty() {
                    return circular.clip(&line, budget);
                }
                let mut events = Vec::new();
                circular.outer().events_with_site(
                    &line,
                    0,
                    Site::Enclosed,
                    Site::Enclosed,
                    &mut events,
                    budget,
                )?;
                while let Some(pc) = holes.get(*next_hole) {
                    let entered = if *ascending {
                        pc.h_lo <= offset.hi
                    } else {
                        pc.h_hi >= offset.lo
                    };
                    if !entered {
                        break;
                    }
                    budget.work(1)?;
                    push(active_holes, *next_hole)?;
                    *next_hole = next_hole.checked_add(1).ok_or(UNCERTAIN)?;
                }
                let mut hwrite = 0usize;
                for read in 0..active_holes.len() {
                    budget.work(1)?;
                    let idx = *active_holes.get(read).ok_or(UNCERTAIN)?;
                    let pc = *holes.get(idx).ok_or(UNCERTAIN)?;
                    let still_active = if *ascending {
                        pc.h_hi >= offset.lo
                    } else {
                        pc.h_lo <= offset.hi
                    };
                    if !still_active {
                        continue;
                    }
                    *active_holes.get_mut(hwrite).ok_or(UNCERTAIN)? = idx;
                    hwrite += 1;
                    pc.circle.events_with_site(
                        &line,
                        pc.boundary,
                        Site::Enclosed,
                        Site::Enclosed,
                        &mut events,
                        budget,
                    )?;
                }
                active_holes.truncate(hwrite);
                sweep(events, line.frame.tangent, budget)
            }
            PreparedFamilyState::Polygonal {
                edges,
                active,
                next_edge,
                circles,
                active_circles,
                next_circle,
                ascending,
            } => {
                // Admit all edges whose leading bound has reached `offset`.
                while let Some(edge) = edges.get(*next_edge) {
                    let entered = if *ascending {
                        edge.h_lo <= offset.hi
                    } else {
                        edge.h_hi >= offset.lo
                    };
                    if !entered {
                        break;
                    }
                    budget.work(1)?;
                    push(active, *next_edge)?;
                    *next_edge = next_edge.checked_add(1).ok_or(UNCERTAIN)?;
                }
                // Compact `active` in place, retaining only edges still straddling `offset`,
                // and emit exact contact/crossing events for each active edge.
                let mut events = Vec::new();
                let mut write = 0usize;
                for read in 0..active.len() {
                    budget.work(1)?;
                    let idx = *active.get(read).ok_or(UNCERTAIN)?;
                    let edge = *edges.get(idx).ok_or(UNCERTAIN)?;
                    let still_active = if *ascending {
                        edge.h_hi >= offset.lo
                    } else {
                        edge.h_lo <= offset.hi
                    };
                    if !still_active {
                        continue;
                    }
                    *active.get_mut(write).ok_or(UNCERTAIN)? = idx;
                    write += 1;

                    let a_sign = if let Ok(sign) = edge.a_h.sub(offset)?.sign() {
                        sign
                    } else {
                        budget.work(1)?;
                        line.scaled_height(edge.a_point)?.bound()?.sign()?
                    };
                    let b_sign = if let Ok(sign) = edge.b_h.sub(offset)?.sign() {
                        sign
                    } else {
                        budget.work(1)?;
                        line.scaled_height(edge.b_point)?.bound()?.sign()?
                    };
                    // Each vertex is `a` of exactly one edge in its closed loop, so
                    // emitting the vertex contact here visits every on-line vertex once.
                    if a_sign == 0 {
                        event(
                            &mut events,
                            Event {
                                at: edge.a_t,
                                key: Key::Vertex(edge.a_key),
                                toggle: false,
                                boundary: 0,
                                site: Site::Point(edge.a_point),
                            },
                            budget,
                        )?;
                    }
                    if a_sign == 0 && b_sign == 0 {
                        let (first_t, first_key, first_pt, last_t, last_key, last_pt) =
                            if before_on_line(edge.a_point, edge.b_point, line.frame.tangent) {
                                (
                                    edge.a_t,
                                    edge.a_key,
                                    edge.a_point,
                                    edge.b_t,
                                    edge.b_key,
                                    edge.b_point,
                                )
                            } else {
                                (
                                    edge.b_t,
                                    edge.b_key,
                                    edge.b_point,
                                    edge.a_t,
                                    edge.a_key,
                                    edge.a_point,
                                )
                            };
                        event(
                            &mut events,
                            Event {
                                at: first_t,
                                key: Key::Vertex(first_key),
                                toggle: false,
                                boundary: 1,
                                site: Site::Point(first_pt),
                            },
                            budget,
                        )?;
                        event(
                            &mut events,
                            Event {
                                at: last_t,
                                key: Key::Vertex(last_key),
                                toggle: false,
                                boundary: -1,
                                site: Site::Point(last_pt),
                            },
                            budget,
                        )?;
                    } else if (a_sign > 0) != (b_sign > 0) {
                        let (at, key, site) = if a_sign == 0 {
                            (edge.a_t, Key::Vertex(edge.a_key), Site::Point(edge.a_point))
                        } else if b_sign == 0 {
                            (edge.b_t, Key::Vertex(edge.b_key), Site::Point(edge.b_point))
                        } else {
                            let (below_pt, below_t, above_pt, above_t) = if a_sign < 0 {
                                (edge.a_point, edge.a_t, edge.b_point, edge.b_t)
                            } else {
                                (edge.b_point, edge.b_t, edge.a_point, edge.a_t)
                            };
                            let down = line.scaled_height(below_pt)?.bound()?.neg();
                            let up = line.scaled_height(above_pt)?.bound()?;
                            let fraction = down.div(down.add(up)?)?;
                            (
                                below_t.add(above_t.sub(below_t)?.mul(fraction)?)?,
                                Key::Edge(edge.a_key),
                                Site::Crossing {
                                    below: below_pt,
                                    above: above_pt,
                                },
                            )
                        };
                        event(
                            &mut events,
                            Event {
                                at,
                                key,
                                toggle: true,
                                boundary: 0,
                                site,
                            },
                            budget,
                        )?;
                    }
                }
                active.truncate(write);

                // Admit and clip active circular holes whose `[h_lo, h_hi]` straddles `offset`.
                while let Some(pc) = circles.get(*next_circle) {
                    let entered = if *ascending {
                        pc.h_lo <= offset.hi
                    } else {
                        pc.h_hi >= offset.lo
                    };
                    if !entered {
                        break;
                    }
                    budget.work(1)?;
                    push(active_circles, *next_circle)?;
                    *next_circle = next_circle.checked_add(1).ok_or(UNCERTAIN)?;
                }
                let mut cwrite = 0usize;
                for read in 0..active_circles.len() {
                    budget.work(1)?;
                    let idx = *active_circles.get(read).ok_or(UNCERTAIN)?;
                    let pc = *circles.get(idx).ok_or(UNCERTAIN)?;
                    let still_active = if *ascending {
                        pc.h_hi >= offset.lo
                    } else {
                        pc.h_lo <= offset.hi
                    };
                    if !still_active {
                        continue;
                    }
                    *active_circles.get_mut(cwrite).ok_or(UNCERTAIN)? = idx;
                    cwrite += 1;
                    pc.circle.events_with_site(
                        &line,
                        pc.boundary,
                        Site::Enclosed,
                        Site::Enclosed,
                        &mut events,
                        budget,
                    )?;
                }
                active_circles.truncate(cwrite);

                sweep(events, line.frame.tangent, budget)
            }
            PreparedFamilyState::Mixed {
                edges,
                active,
                next_edge,
                arcs,
                active_arcs,
                next_arc,
                circles,
                active_circles,
                next_circle,
                ascending,
            } => {
                let mut events = Vec::new();

                while let Some(edge) = edges.get(*next_edge) {
                    let entered = if *ascending {
                        edge.h_lo <= offset.hi
                    } else {
                        edge.h_hi >= offset.lo
                    };
                    if !entered {
                        break;
                    }
                    budget.work(1)?;
                    push(active, *next_edge)?;
                    *next_edge = next_edge.checked_add(1).ok_or(UNCERTAIN)?;
                }
                let mut write = 0usize;
                for read in 0..active.len() {
                    budget.work(1)?;
                    let idx = *active.get(read).ok_or(UNCERTAIN)?;
                    let edge = *edges.get(idx).ok_or(UNCERTAIN)?;
                    let still_active = if *ascending {
                        edge.h_hi >= offset.lo
                    } else {
                        edge.h_lo <= offset.hi
                    };
                    if !still_active {
                        continue;
                    }
                    *active.get_mut(write).ok_or(UNCERTAIN)? = idx;
                    write += 1;
                    emit_projected_line_events(
                        edge.a_point,
                        edge.b_point,
                        edge.a_t,
                        edge.b_t,
                        edge.a_h,
                        edge.b_h,
                        edge.a_key,
                        edge.b_key,
                        &line,
                        &mut events,
                        budget,
                    )?;
                }
                active.truncate(write);

                while let Some(pa) = arcs.get(*next_arc) {
                    let entered = if *ascending {
                        pa.h_lo <= offset.hi
                    } else {
                        pa.h_hi >= offset.lo
                    };
                    if !entered {
                        break;
                    }
                    budget.work(1)?;
                    push(active_arcs, *next_arc)?;
                    *next_arc = next_arc.checked_add(1).ok_or(UNCERTAIN)?;
                }
                let mut awrite = 0usize;
                for read in 0..active_arcs.len() {
                    budget.work(1)?;
                    let idx = *active_arcs.get(read).ok_or(UNCERTAIN)?;
                    let pa = *arcs.get(idx).ok_or(UNCERTAIN)?;
                    let still_active = if *ascending {
                        pa.h_hi >= offset.lo
                    } else {
                        pa.h_lo <= offset.hi
                    };
                    if !still_active {
                        continue;
                    }
                    *active_arcs.get_mut(awrite).ok_or(UNCERTAIN)? = idx;
                    awrite += 1;
                    pa.arc.events(
                        &line,
                        pa.a_t,
                        pa.b_t,
                        pa.a_h,
                        pa.b_h,
                        true,
                        &mut events,
                        budget,
                    )?;
                }
                active_arcs.truncate(awrite);

                while let Some(pc) = circles.get(*next_circle) {
                    let entered = if *ascending {
                        pc.h_lo <= offset.hi
                    } else {
                        pc.h_hi >= offset.lo
                    };
                    if !entered {
                        break;
                    }
                    budget.work(1)?;
                    push(active_circles, *next_circle)?;
                    *next_circle = next_circle.checked_add(1).ok_or(UNCERTAIN)?;
                }
                let mut cwrite = 0usize;
                for read in 0..active_circles.len() {
                    budget.work(1)?;
                    let idx = *active_circles.get(read).ok_or(UNCERTAIN)?;
                    let pc = *circles.get(idx).ok_or(UNCERTAIN)?;
                    let still_active = if *ascending {
                        pc.h_hi >= offset.lo
                    } else {
                        pc.h_lo <= offset.hi
                    };
                    if !still_active {
                        continue;
                    }
                    *active_circles.get_mut(cwrite).ok_or(UNCERTAIN)? = idx;
                    cwrite += 1;
                    pc.circle.events_with_site(
                        &line,
                        pc.boundary,
                        Site::Enclosed,
                        Site::Enclosed,
                        &mut events,
                        budget,
                    )?;
                }
                active_circles.truncate(cwrite);

                sweep(events, line.frame.tangent, budget)
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Frame {
    origin: Vec2,
    tangent: Vec2,
    norm_squared: Bound,
}

impl Frame {
    pub fn new(origin: Vec2, tangent: Vec2) -> Result<Self> {
        if !origin.is_finite()
            || origin.x.abs() > MAX_LENGTH_MM
            || origin.y.abs() > MAX_LENGTH_MM
            || !tangent.is_finite()
        {
            return Err(Invalid("invalid hatch frame"));
        }
        let scale = tangent.x.abs().max(tangent.y.abs());
        if scale == 0.0 {
            return Err(Invalid("invalid hatch tangent"));
        }
        // Scaling before hypot also handles subnormal and very large directions.
        // Refuse if normalization would erase a nonzero direction component.
        let scaled = Vec2::new(tangent.x / scale, tangent.y / scale);
        let length = scaled.len();
        let normalized = Vec2::new(scaled.x / length, scaled.y / length);
        if !normalized.is_finite()
            || (tangent.x != 0.0 && normalized.x == 0.0)
            || (tangent.y != 0.0 && normalized.y == 0.0)
        {
            return Err(UNCERTAIN);
        }
        let tangent = normalized;
        let norm_squared = product(tangent.x, tangent.x)?.add(product(tangent.y, tangent.y)?)?;
        if norm_squared.sign()? != 1 {
            return Err(UNCERTAIN);
        }
        Ok(Self {
            origin,
            tangent,
            norm_squared,
        })
    }

    pub fn origin(&self) -> Vec2 {
        self.origin
    }

    pub fn tangent(&self) -> Vec2 {
        self.tangent
    }

    pub fn normal(&self) -> Vec2 {
        self.tangent().perp()
    }

    /// Rounded endpoint on the represented frame; never an accuracy certificate.
    pub fn point(&self, offset: f64, t: f64) -> Result<Vec2> {
        output(self.rounded(offset, t)?)
    }

    /// The rounded point at `t` on the member at `offset`, not checked against the output range:
    /// for comparing a stroke's ends, which are output only where they are drawn ([`output`]).
    pub fn rounded(&self, offset: f64, t: f64) -> Result<Vec2> {
        if !offset.is_finite() || !t.is_finite() {
            return Err(UNCERTAIN);
        }
        let p = self.origin + self.normal() * offset + self.tangent * t;
        if !p.is_finite() {
            return Err(Invalid("non-finite or excessive hatch output point"));
        }
        Ok(p)
    }

    fn project(&self, p: Vec2) -> Result<(Bound, Bound)> {
        let x = difference(p.x, self.origin.x)?;
        let y = difference(p.y, self.origin.y)?;
        let u = self.tangent;
        let t = x
            .mul(Bound::point(u.x)?)?
            .add(y.mul(Bound::point(u.y)?)?)?
            .div(self.norm_squared)?;
        let h = x
            .mul(Bound::point(-u.y)?)?
            .add(y.mul(Bound::point(u.x)?)?)?
            .div(self.norm_squared)?;
        Ok((t, h))
    }
}

/// `p`, where it is in the output range.
pub(super) fn output(p: Vec2) -> Result<Vec2> {
    if p.x.abs() > MAX_LENGTH_MM || p.y.abs() > MAX_LENGTH_MM {
        return Err(Invalid("non-finite or excessive hatch output point"));
    }
    Ok(p)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Span {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug)]
pub(super) struct ClippedLine {
    spans: Vec<Span>,
    ends: Vec<(Bound, Bound)>,
}

impl ClippedLine {
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    // Each endpoint visit and the ordering classification consume work. The
    // query's entry charge covers checked access and bounded value validation.
    fn span_ends(&self, i: usize, budget: &mut Budget) -> Result<(Bound, Bound)> {
        let &(start, end) = self
            .ends
            .get(i)
            .ok_or(Invalid("invalid clipped span index"))?;
        budget.work(1)?;
        let start = Bound::new(start.lo, start.hi)?;
        budget.work(1)?;
        let end = Bound::new(end.lo, end.hi)?;
        budget.work(1)?;
        if start.hi < end.lo {
            Ok((start, end))
        } else {
            Err(UNCERTAIN)
        }
    }

    /// Conservative cycle-search window from the retained contact enclosures.
    /// Rounded output endpoints must not determine which cycles are visited.
    pub fn span_window(&self, i: usize, budget: &mut Budget) -> Result<(f64, f64)> {
        budget.work(1)?;
        let (start, end) = self.span_ends(i, budget)?;
        Ok((start.lo, end.hi))
    }

    /// Only a certified strict interior owns a dot. Distinct zero tokens still
    /// produce distinct marks; querying another span cannot own this token too.
    pub fn dot_in_span(&self, i: usize, t: Param, budget: &mut Budget) -> Result<Option<f64>> {
        budget.work(1)?;
        let t_bound = Bound::parameter(t)?;
        let (start, end) = self.span_ends(i, budget)?;
        budget.work(1)?;
        let after_start = t_bound.lo > start.hi;
        budget.work(1)?;
        let before_end = t_bound.hi < end.lo;
        if after_start && before_end {
            return Ok(Some(t.nearest()));
        }
        budget.work(1)?;
        let before_start = t_bound.hi <= start.lo;
        budget.work(1)?;
        let after_end = t_bound.lo >= end.hi;
        if before_start || after_end {
            Ok(None)
        } else {
            Err(UNCERTAIN)
        }
    }

    /// Clip an exact positive dash using enclosure dominance, retaining the
    /// selected endpoints' bounds until positive length has been certified.
    pub fn dash_in_span(
        &self,
        i: usize,
        a: Param,
        b: Param,
        budget: &mut Budget,
    ) -> Result<Option<Span>> {
        budget.work(1)?;
        let a_bound = Bound::parameter(a)?;
        let b_bound = Bound::parameter(b)?;
        budget.work(1)?;
        if a_bound.hi >= b_bound.lo {
            return Err(UNCERTAIN);
        }
        let (start, end) = self.span_ends(i, budget)?;
        budget.work(1)?;
        if b_bound.hi <= start.lo {
            return Ok(None);
        }
        budget.work(1)?;
        if a_bound.lo >= end.hi {
            return Ok(None);
        }
        let span = self
            .spans
            .get(i)
            .ok_or(Invalid("invalid clipped span index"))?;
        // Keep the existing geometric output value beside its actual bound;
        // never promote that rounded value to a singleton certificate.
        budget.work(1)?;
        let (left, output_start) = if a_bound.hi <= start.lo {
            (start, span.start)
        } else {
            budget.work(1)?;
            if a_bound.lo >= start.hi {
                (a_bound, a.nearest())
            } else {
                return Err(UNCERTAIN);
            }
        };
        budget.work(1)?;
        let (right, output_end) = if end.hi <= b_bound.lo {
            (end, span.end)
        } else {
            budget.work(1)?;
            if b_bound.hi <= end.lo {
                (b_bound, b.nearest())
            } else {
                return Err(UNCERTAIN);
            }
        };
        budget.work(1)?;
        if left.hi >= right.lo {
            budget.work(1)?;
            if left.lo == left.hi && right.lo == right.hi && left.lo == right.lo {
                return Ok(None);
            }
            return Err(UNCERTAIN);
        }
        budget.work(1)?;
        if !output_start.is_finite() || !output_end.is_finite() || output_start >= output_end {
            return Err(UNCERTAIN);
        }
        Ok(Some(Span {
            start: output_start,
            end: output_end,
        }))
    }

    /// Boundary contacts are excluded, including a zero-parity reflex vertex.
    /// A parameter inside an uncertain contact enclosure is refused, not guessed.
    #[cfg(test)]
    pub fn contains_strict(&self, t: f64, budget: &mut Budget) -> Result<bool> {
        // A query costs work even when there are no spans or its input is invalid.
        budget.work(1)?;
        if !t.is_finite() {
            return Err(UNCERTAIN);
        }
        for &(start, end) in &self.ends {
            budget.work(1)?;
            if t > start.hi && t < end.lo {
                return Ok(true);
            }
            for contact in [start, end] {
                if t >= contact.lo && t <= contact.hi {
                    if contact.lo == contact.hi {
                        return Ok(false);
                    }
                    return Err(UNCERTAIN);
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct Projected {
    point: Vec2,
    t: Bound,
    sign: i8,
    key: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Vertex(usize),
    Edge(usize),
    Circle(usize, u8),
    Arc(usize, u8),
}

#[derive(Clone, Copy)]
struct Event {
    at: Bound,
    key: Key,
    toggle: bool,
    boundary: i32,
    site: Site,
}

/// Where a contact lies, in the region's own represented coordinates.
/// The line itself is not needed: each site is certified to touch or cross it.
#[derive(Clone, Copy)]
enum Site {
    /// A boundary vertex on the line.
    Point(Vec2),
    /// An edge crossing the line strictly, `below` on the negative normal side
    /// and `above` on the positive one.
    Crossing { below: Vec2, above: Vec2 },
    /// A contact with one of a region's concentric circles, by its place among
    /// them along the line: a wider circle is met before and after a narrower one.
    Circle(i8),
    /// A contact with a non-concentric circular hole, ordered by its enclosure
    /// (and left-before-right root identity within the same circle).
    Enclosed,
    /// An interior crossing of a minor circular arc (`0 < |sweep| <= PI`), carrying
    /// the arc geometry so overlapping crossings near a shared vertex with a straight
    /// edge can be ordered exactly against `Site::Crossing`.
    Arc {
        a: Vec2,
        b: Vec2,
        center: Vec2,
        ccw: bool,
    },
}

const UNORDERED: Invalid = Invalid("unresolved boundary contact ordering");

/// Whether `p` precedes `q` along `tangent`, for two points of one line in that
/// direction: their coordinates change with the tangent's, so no product is needed.
fn before_on_line(p: Vec2, q: Vec2, tangent: Vec2) -> bool {
    if tangent.x == 0.0 {
        (p.y < q.y) == (tangent.y > 0.0)
    } else {
        (p.x < q.x) == (tangent.x > 0.0)
    }
}

/// The side of the directed line `below -> above` that `site`'s contact lies on: the side of
/// its point, or the one its edge keeps to. `None` when the edge reaches both sides.
fn side_of(site: Site, below: Vec2, above: Vec2) -> Result<Option<i8>> {
    match site {
        Site::Point(p) => {
            let s = orient(below, above, p)?;
            Ok((s != 0).then_some(s))
        }
        Site::Crossing { below: p, above: q } => {
            let (sp, sq) = (orient(below, above, p)?, orient(below, above, q)?);
            Ok((sp * sq >= 0 && sp + sq != 0).then(|| (sp + sq).signum()))
        }
        Site::Arc { a, b, center, ccw } => {
            let (sp, sq) = (orient(below, above, a)?, orient(below, above, b)?);
            if sp == 0 && sq == 0 {
                // Both arc endpoints lie on `below -> above` (e.g. a semicircle closing
                // along its diameter): the entire open minor arc lies strictly on one side.
                let dx1 = above.x - below.x;
                let dy1 = above.y - below.y;
                let dx2 = b.x - a.x;
                let dy2 = b.y - a.y;
                let same_dir = if dx1.abs() >= dy1.abs() {
                    (dx2 > 0.0) == (dx1 > 0.0)
                } else {
                    (dy2 > 0.0) == (dy1 > 0.0)
                };
                let arc_side = if ccw { -1i8 } else { 1i8 };
                return Ok(Some(if same_dir { arc_side } else { -arc_side }));
            }
            if sp == 0 || sq == 0 {
                // One endpoint lies on `below -> above` (shared vertex): use the exact
                // arc tangent at that endpoint to decide which side of `below -> above`
                // the arc leaves into.
                let (v, tan_ccw) = if sp == 0 { (a, ccw) } else { (b, !ccw) };
                let dx = difference(v.x, center.x)?;
                let dy = difference(v.y, center.y)?;
                let (tx, ty) = if tan_ccw {
                    (dy.neg(), dx)
                } else {
                    (dy, dx.neg())
                };
                let lx = difference(above.x, below.x)?;
                let ly = difference(above.y, below.y)?;
                let cross = lx.mul(ty)?.sub(ly.mul(tx)?)?;
                if let Ok(s) = cross.sign() {
                    if s != 0 {
                        return Ok(Some(s));
                    }
                }
                let other = if sp == 0 { sq } else { sp };
                return Ok((other != 0).then_some(other));
            }
            if sp == sq {
                return Ok(Some(sp));
            }
            Err(UNORDERED)
        }
        Site::Circle(_) | Site::Enclosed => Err(UNORDERED),
    }
}

/// Whether `a`'s contact strictly precedes `b`'s along the frame tangent, decided
/// from the input coordinates alone. In the frame's right-handed (t, h)
/// coordinates a contact on the line left of an upward crossing edge comes
/// before that crossing. Two edges that do not cross have one that keeps to a
/// side of the other's line, and prepared regions have no other edges.
fn exactly_before(a: Event, b: Event, tangent: Vec2) -> Result<bool> {
    if let (Key::Circle(ba, ra), Key::Circle(bb, rb)) = (a.key, b.key) {
        if ba == bb {
            return Ok(ra < rb);
        }
    }
    if let (Key::Arc(aa, ra), Key::Arc(ab, rb)) = (a.key, b.key) {
        if aa == ab {
            return Ok(ra < rb);
        }
    }
    match (a.site, b.site) {
        (Site::Point(p), Site::Point(q)) => return Ok(before_on_line(p, q, tangent)),
        (Site::Circle(a), Site::Circle(b)) => return Ok(a < b),
        _ => {}
    }
    if let Site::Crossing { below, above } = b.site {
        if let Some(side) = side_of(a.site, below, above)? {
            return Ok(side > 0);
        }
    }
    if let Site::Crossing { below, above } = a.site {
        if let Some(side) = side_of(b.site, below, above)? {
            return Ok(side < 0);
        }
    }
    Err(UNORDERED)
}

/// One key's repeated events coincide; disjoint enclosures order themselves;
/// overlapping ones are ordered by the exact predicate.
fn precedes(a: Event, b: Event, tangent: Vec2) -> Result<bool> {
    if a.key == b.key {
        Ok(false)
    } else if a.at.hi < b.at.lo {
        Ok(true)
    } else if b.at.hi < a.at.lo {
        Ok(false)
    } else {
        exactly_before(a, b, tangent)
    }
}

fn event(events: &mut Vec<Event>, e: Event, budget: &mut Budget) -> Result<()> {
    budget.events(1)?;
    budget.work(1)?;
    push(events, e)
}

// Stable, recursion-free iterative merge sort charging every comparison and move
// to `budget`, avoiding O(K^2) blowups on scanlines crossing many holes.
fn sort(events: &mut [Event], tangent: Vec2, budget: &mut Budget) -> Result<()> {
    sweep::merge_sort(events, budget, |a, b| precedes(a, b, tangent))
}

fn sweep(mut events: Vec<Event>, tangent: Vec2, budget: &mut Budget) -> Result<ClippedLine> {
    sort(&mut events, tangent, budget)?;
    let mut spans = Vec::new();
    let mut ends = Vec::new();
    let mut events = events.into_iter().peekable();
    let mut previous: Option<Bound> = None;
    let mut parity = false;
    let mut boundary = 0i32;
    while let Some(first) = events.next() {
        budget.work(1)?;
        if let Some(start) = previous {
            // `sort` ordered every adjacent pair exactly, so there is ink between two
            // contacts here. Their enclosures are as narrow as rounding makes them. Where
            // those still meet, the ink is shorter than that rounding and has no two ends
            // to draw it between.
            if parity && boundary == 0 && start.hi < first.at.lo {
                push(
                    &mut spans,
                    Span {
                        start: start.middle()?,
                        end: first.at.middle()?,
                    },
                )?;
                push(&mut ends, (start, first.at))?;
            }
        }
        parity ^= first.toggle;
        boundary = boundary.checked_add(first.boundary).ok_or(UNCERTAIN)?;
        while events.peek().is_some_and(|next| next.key == first.key) {
            budget.work(1)?;
            let next = events.next().ok_or(UNCERTAIN)?;
            if next.at != first.at {
                return Err(UNCERTAIN);
            }
            parity ^= next.toggle;
            boundary = boundary.checked_add(next.boundary).ok_or(UNCERTAIN)?;
        }
        if boundary < 0 {
            return Err(Invalid("inconsistent boundary intervals"));
        }
        previous = Some(first.at);
    }
    if parity || boundary != 0 {
        return Err(Invalid("inconsistent boundary crossings"));
    }
    Ok(ClippedLine { spans, ends })
}
