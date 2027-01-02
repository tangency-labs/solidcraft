//! How far one way the points of an edge beside the moved one lie ([`rises_past`],
//! [`comes_back`], [`swings_away`]), enclosed by its control hulls, not read at a few points: a dip
//! between two points read would be passed, and what lies beyond it taken with the strip.
//!
//! A point evaluated on the edge shows that it goes somewhere; a hull ([`PieceTubes`]) or a cone
//! of tangents ([`Curve::tangent_cone`]) shows that it goes nowhere else. A piece neither settles
//! is halved.

use crate::curve::curve::Curve;
use crate::curve::proximity::PieceTubes;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::certificate::{leaves, Beside};

use super::super::ends::spline_of;
use super::{unsupported, OP};

/// Most halvings of one knot span.
const MAX_HALVINGS: usize = 50;
/// Most pieces one edge is taken in (a resource bound).
const MAX_PIECES: usize = 1 << 14;
/// The part of the tolerance a piece may reach over and count as level.
const LEVEL: f64 = 0.25;

/// The heights of a curve's points over a point, along a unit direction.
struct Heights<'c> {
    k: &'c Kernel,
    curve: &'c Curve,
    tubes: PieceTubes<'c>,
    from: Point3,
    dir: Vec3,
}

/// A piece of a curve between two parameters, and how often its knot span was halved for it.
type Piece = ([f64; 2], usize);

impl<'c> Heights<'c> {
    fn of(k: &'c Kernel, curve: &'c Curve, (from, dir): (Point3, Vec3)) -> Result<Self> {
        let tubes = PieceTubes::of(curve).ok_or_else(no_hull)?;
        Ok(Self {
            k,
            curve,
            tubes,
            from,
            dir,
        })
    }

    fn at(&self, t: f64) -> Result<f64> {
        Ok((self.curve.evaluate_point(self.k, t)? - self.from).dot(self.dir))
    }

    /// The knot spans of the curve between `lo` and `hi`, in order.
    fn spans(&self, lo: f64, hi: f64) -> Result<Vec<Piece>> {
        let mut ends = self.curve.hull_breaks(lo, hi)?.ok_or_else(no_hull)?;
        ends.extend([lo, hi]);
        ends.sort_by(f64::total_cmp);
        ends.dedup();
        Ok(ends
            .iter()
            .zip(ends.iter().skip(1))
            .map(|(a, z)| ([*a, *z], 0))
            .collect())
    }

    /// The least and the greatest height over a piece, by its hull.
    fn over(&self, [a, z]: [f64; 2]) -> Result<[f64; 2]> {
        let (ends, reach) = self.tubes.over(a, z)?.ok_or_else(no_hull)?;
        let [p, q] = ends.map(|p| (p - self.from).dot(self.dir));
        Ok([p.min(q) - reach, p.max(q) + reach])
    }

    /// Whether the height only grows, or only falls, over a piece: every tangent of it lies to one
    /// side of the plane square to the direction.
    fn one_way(&self, [a, z]: [f64; 2]) -> Result<bool> {
        Ok(self
            .curve
            .tangent_cone(a, z)?
            .is_some_and(|c| det::asin(c.axis.dot(self.dir).abs().min(1.0)) > c.half_angle))
    }
}

fn no_hull() -> crate::error::SolidError {
    unsupported("an edge next to it that is no line, conic or spline")
}

/// The two halves of a piece, the `taken`-th looked at.
fn halves(([a, z], depth): Piece, taken: usize) -> Result<[Piece; 2]> {
    if depth >= MAX_HALVINGS || taken >= MAX_PIECES {
        return Err(unsupported(
            "rounding hides which way an edge next to it runs",
        ));
    }
    let mid = 0.5 * (a + z);
    Ok([([a, mid], depth + 1), ([mid, z], depth + 1)])
}

/// Whether some point of `c` over `ivl` lies higher over `from` along the unit direction `dir`
/// than `tol`, told to within a quarter of it.
///
/// # Errors
///
/// `Unsupported` for a curve without a hull, and where rounding hides a quarter of `tol`; a stop.
pub(super) fn rises_past(
    k: &Kernel,
    c: &Curve,
    ivl: &Extent1d,
    over: (Point3, Vec3),
    tol: f64,
) -> Result<bool> {
    let heights = Heights::of(k, c, over)?;
    let mut pieces = heights.spans(ivl.min(), ivl.max())?;
    let mut taken = 0;
    while let Some(piece) = pieces.pop() {
        k.check_cancelled(OP)?;
        taken += 1;
        let [a, z] = piece.0;
        if heights.at(a)?.max(heights.at(z)?) > tol {
            return Ok(true);
        }
        let [low, high] = heights.over(piece.0)?;
        let clear = high <= tol || high - low <= LEVEL * tol;
        if !clear {
            pieces.extend(halves(piece, taken)?);
        }
    }
    Ok(false)
}

/// Whether `c`, followed from its parameter `start` to `to`, comes back against the unit direction
/// `dir` by more than `tol`, told to within half of it, after it went that way: more than `tol`
/// past `from`, or, for a `later` edge of a walk, which starts where the ones before it went, at
/// all.
///
/// # Errors
///
/// Those of [`rises_past`].
pub(super) fn comes_back(
    k: &Kernel,
    c: &Curve,
    [start, to]: [f64; 2],
    over: (Point3, Vec3),
    later: bool,
    tol: f64,
) -> Result<bool> {
    let heights = Heights::of(k, c, over)?;
    let backward = to < start;
    // (taken from the end, the one at `start` last)
    let mut pieces = heights.spans(start.min(to), start.max(to))?;
    if !backward {
        pieces.reverse();
    }
    let mut farthest = f64::NEG_INFINITY;
    let mut taken = 0;
    while let Some(piece) = pieces.pop() {
        k.check_cancelled(OP)?;
        taken += 1;
        let [low, high] = heights.over(piece.0)?;
        let settled = high - low <= LEVEL * tol || heights.one_way(piece.0)?;
        if !settled {
            let [mut next, mut last] = halves(piece, taken)?;
            if backward {
                std::mem::swap(&mut next, &mut last);
            }
            pieces.extend([last, next]);
            continue;
        }
        let [mut near, mut far] = piece.0;
        if backward {
            std::mem::swap(&mut near, &mut far);
        }
        for t in [near, far] {
            let h = heights.at(t)?;
            if (later || farthest > tol) && h < farthest - tol {
                return Ok(true);
            }
            farthest = farthest.max(h);
        }
    }
    Ok(false)
}

/// Whether the spline or conic `c`, followed from its parameter `start`, where it is at `v`, to
/// `to`, swings away against the unit direction `step` before it goes that way ([`leaves`]): by
/// more than `tol`, and more than the line it starts along does, which leans `along` (the cosine
/// of its angle to `step`) and may itself lean away a little.
///
/// # Errors
///
/// Those of [`leaves`]; `Unsupported` for another kind of curve.
pub(super) fn swings_away(
    k: &Kernel,
    c: &Curve,
    [start, to]: [f64; 2],
    (v, step): (Point3, Vec3),
    along: f64,
    tol: f64,
) -> Result<bool> {
    let beside = Beside {
        at: v,
        out: -step,
        circle: None,
        reach: f64::INFINITY,
        flat: (-along).max(0.0),
    };
    let over = [start.min(to), start.max(to)];
    leaves(k, spline_of(c)?, over, start > to, &beside, tol)
}
