//! Whether a surface continued past a side has left something behind for good
//! ([`Extended::runs_clear_of`]).
//!
//! Extending up to a target tries longer and longer extensions. One that has run past the whole
//! of a target it never met gets no nearer by being longer, and this is the proof of it. A
//! Natural extension's rows are single polynomials past the side, and a longer extension holds
//! the shorter one: the same polynomials, further on. So take a direction `n` in which
//!
//! - every row's end lies past everything of the target, and
//! - every row's derivatives at its end, of each order, are along `n` or square to it, but for
//!   what cannot turn the row back within the longest extension there will be.
//!
//! By Taylor's formula at the end each row's height along `n` then stays above its end's, and a
//! point of the surface is a mean of its rows' (a polynomial net, the basis summing to 1): all
//! the surface past this extension's end stays past the target, as far as it is continued. The
//! part up to the end is this extension, which the caller has already tried.
//!
//! It errs only towards "not clear": the derivatives are taken with the bound on the net's own
//! rounding ([`Extended::extension`]) and that of the differences here, and a row that does not
//! move along `n` at all is told by its equal coordinates.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use super::{Extended, Local, H};
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::nurbs::math::{gamma, NOW};
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};

/// What an extension may have left behind ([`Extended::runs_clear_of`]).
#[derive(Debug, Clone, Copy)]
pub enum Behind<'a> {
    /// All of the plane through `origin` square to `normal` (any length).
    Plane {
        /// A point of the plane.
        origin: Vec3,
        /// Its normal.
        normal: Vec3,
    },
    /// A surface over its own box: what its net holds; a plane's surface is all of the plane.
    Surface(&'a Surface),
}

/// A direction to look along, and the farthest anything of the target reaches in it from
/// `origin`.
struct Way {
    along: [f64; 3],
    origin: [f64; 3],
    reach: f64,
}

impl Extended {
    /// Whether this extension, a Natural one past side `from` of its source, and every longer
    /// one up to `longest` lie `margin` or more past all of `target` from this one's end on
    /// (module docs).
    /// `false` where that is not proved: a net whose weights differ, a target whose net cannot be
    /// read, an end not past the target, or one that may still turn back.
    ///
    /// # Errors
    ///
    /// Those of reading the surfaces' B-spline forms ([`as_b_spline`]).
    pub fn runs_clear_of(
        &self,
        k: &Kernel,
        from: BoxSide,
        target: Behind<'_>,
        margin: f64,
        longest: f64,
    ) -> Result<bool> {
        let Some(form) = as_b_spline(k, &self.surface)? else {
            return Ok(false);
        };
        let Some(rows) = form
            .gw_nurb()
            .and_then(|net| Local::of(net, self.side_of(from)).ok())
            .and_then(|rows| {
                let new = rows.p;
                rows.unweighted(new)
            })
        else {
            return Ok(false);
        };
        if !rows.ends_in_a_bezier_piece()? {
            return Ok(false);
        }
        let ways = match target {
            Behind::Plane { origin, normal } => beside_plane(origin, normal),
            Behind::Surface(s) => match s.kind() {
                SurfaceKind::Plane(p) => beside_plane(p.position().origin(), p.position().z_axis()),
                _ => beside_net(k, s)?,
            },
        };
        Ok(ways
            .iter()
            .any(|way| leaves(&rows.rows, rows.p, way, self.extension, margin, longest)))
    }
}

impl Local {
    /// Whether the last `p + 1` points of each row are the Bezier points of its last span: the
    /// knot before the end there `p` times, as every extension is made ([`Self::joined`]).
    pub(super) fn ends_in_a_bezier_piece(&self) -> Result<bool> {
        let joint = self.before_end(0)?;
        Ok(self.knots.iter().filter(|&&x| x == joint).count() >= self.p)
    }
}

/// The two sides of a plane; none for a normal of no length.
fn beside_plane(origin: Vec3, normal: Vec3) -> Vec<Way> {
    let length = normal.length();
    if !(length.is_finite() && length > 0.0) {
        return Vec::new();
    }
    let n = [normal.x / length, normal.y / length, normal.z / length];
    [n, n.map(|x| -x)]
        .into_iter()
        .map(|along| Way {
            along,
            origin: [origin.x, origin.y, origin.z],
            reach: 0.0,
        })
        .collect()
}

/// The six sides of the box of a surface's control points, which holds the surface; none for a
/// surface with no B-spline form, or a weight that is not positive.
fn beside_net(k: &Kernel, s: &Surface) -> Result<Vec<Way>> {
    let form = as_b_spline(k, s)?;
    let Some(net) = form.as_ref().and_then(|f| f.gw_nurb()) else {
        return Ok(Vec::new());
    };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for c in net.rows().flatten() {
        let w = if c.w == NOW { 1.0 } else { c.w };
        if !(w.is_finite() && w > 0.0) {
            return Ok(Vec::new());
        }
        for ((l, h), x) in lo.iter_mut().zip(&mut hi).zip([c.x, c.y, c.z]) {
            let x = x / w;
            if !x.is_finite() {
                return Ok(Vec::new());
            }
            // one division's rounding
            let off = gamma(1) * x.abs();
            *l = l.min(x - off);
            *h = h.max(x + off);
        }
    }
    let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut ways = Vec::new();
    for ((axis, l), h) in axes.into_iter().zip(lo).zip(hi) {
        for (sign, reach) in [(1.0, h), (-1.0, -l)] {
            ways.push(Way {
                along: axis.map(|x| sign * x),
                origin: [0.0; 3],
                reach,
            });
        }
    }
    Ok(ways)
}

/// How a row goes on from its end along a direction.
enum Going {
    /// Not at all: the same height all along the row, so its polynomial is that constant.
    Still,
    /// By its backward differences there, of orders 1 to `p`: each that order's derivative at the
    /// end times a positive factor, with a bound on how far it is from the exact row's.
    By(Vec<(f64, f64)>),
}

/// Whether every one of `rows` (each one's last `p + 1` points a Bezier piece, all weights 1, each
/// point within `off` of the one it stands for) ends more than `margin` past `way`'s reach, and
/// stays there however much farther it is continued, up to `longest` from the side.
///
/// With `D_k` the differences, a row's height a share `t` of the last piece further on is its
/// end's plus `sum C(p, k) D_k t^k`. Where no `D_k` can be negative that only grows. Where some
/// may be, by no more than `n_k` (a zero one not told from its rounding), the height still gains
/// `p g t / 2` or more, `g` the least `D_1` can be, as far as `sum_(k > 1) C(p, k) n_k t^(k - 1)`
/// is at most `p g / 2`. A row is no shorter than the height it gains, so with that true at
/// `t = 2 longest / (p g)`, `g` the slowest row's, no extension up to `longest` is past it.
fn leaves(rows: &[Vec<H>], p: usize, way: &Way, off: f64, margin: f64, longest: f64) -> bool {
    let Some(rows) = rows
        .iter()
        .map(|row| going(row, p, way, off, margin))
        .collect::<Option<Vec<Going>>>()
    else {
        return false;
    };
    let mut slowest = f64::INFINITY;
    for row in &rows {
        slowest = slowest.min(match row {
            Going::Still => 0.0,
            Going::By(d) => d.first().map_or(0.0, |(d1, e1)| d1 - e1),
        });
    }
    #[allow(clippy::cast_precision_loss)]
    let degree = p as f64;
    let farthest = if slowest > 0.0 {
        2.0 * longest / (degree * slowest)
    } else {
        f64::INFINITY
    };
    rows.iter().all(|row| {
        let Going::By(d) = row else {
            return true;
        };
        if d.iter().all(|(d, e)| d >= e) {
            return true;
        }
        let Some((&(d1, e1), rest)) = d.split_first() else {
            return false;
        };
        if d1 <= e1 || !farthest.is_finite() {
            return false;
        }
        let (mut choose, mut power, mut short, mut order) = (degree, 1.0, 0.0, 1.0);
        for (d, e) in rest {
            order += 1.0;
            choose *= (degree - order + 1.0) / order;
            power *= farthest;
            short += choose * (e - d).max(0.0) * power;
        }
        // (with room for this sum's own rounding)
        short * (1.0 + gamma(64)) <= 0.5 * degree * (d1 - e1) * (1.0 - gamma(64))
    })
}

/// How `row` goes on from its end, if that is more than `margin` past `way`'s reach; `None` where
/// it is not.
fn going(row: &[H], p: usize, way: &Way, off: f64, margin: f64) -> Option<Going> {
    let piece = row.get(row.len().checked_sub(p + 1)?..)?;
    let mut most = way.reach.abs();
    let mut heights = Vec::new();
    for h in piece {
        let (mut height, mut size) = (0.0, 0.0);
        for ((x, o), n) in h.iter().zip(way.origin).zip(way.along) {
            height += (x - o) * n;
            size += (x.abs() + o.abs()) * n.abs();
        }
        most = most.max(size);
        heights.push(height);
    }
    // a height is three differences, products and sums, and `along` itself within a few ulps
    let each = off + gamma(12) * most;
    let end = *heights.last()?;
    if !(most + end).is_finite() || end - each - way.reach <= margin {
        return None;
    }
    let first = row.first()?;
    let still = row.iter().all(|h| {
        h.iter()
            .zip(first)
            .zip(way.along)
            .all(|((x, x0), n)| n == 0.0 || x == x0)
    });
    if still {
        return Some(Going::Still);
    }
    let mut level = heights;
    let mut error = each;
    let mut by = Vec::new();
    while level.len() > 1 {
        level = level
            .iter()
            .zip(level.iter().skip(1))
            .map(|(a, b)| b - a)
            .collect();
        // the two points' errors, and one difference's rounding
        let size = level.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
        error = 2.0 * error + gamma(2) * size;
        by.push((*level.last()?, error));
    }
    Some(Going::By(by))
}

#[cfg(test)]
mod tests {
    use super::{leaves, Way};

    /// Whether one row with these heights leaves what reaches to `reach`, half a unit past it,
    /// its points exact to `off`, continued up to 1000.
    fn left(heights: &[f64], reach: f64, off: f64) -> bool {
        let row = heights.iter().map(|x| [*x, 7.0, 0.0, 1.0]).collect();
        let way = Way {
            along: [1.0, 0.0, 0.0],
            origin: [0.0; 3],
            reach,
        };
        leaves(&[row], heights.len() - 1, &way, off, 0.5, 1000.0)
    }

    /// Cubic pieces, heights by their differences at the end. 0, 1, 4, 10: 6, 3, 1, rising for
    /// good. 0, 1, 2, 3: 1, 0, 0, a straight run, its zeros off by rounding alone. 10, 20, 26, 27:
    /// 1, -5, -1, which comes back. 0, 10, 20, 30 less 0.001 at the end: 9.999, -0.001, -0.001:
    /// at a share t of the piece further on 30 t - 0.003 t^2 - 0.001 t^3, which turns back at
    /// about t = 100, short of the 1000 / 15 = 67 pieces where it is asked, but not by half its
    /// slope there: 0.003 * 67 + 0.001 * 67^2 = 4.6 of 15, so it is proved; ten times that bend
    /// is not. And a row that stands still at 5.
    #[test]
    fn a_row_leaves_only_when_it_cannot_come_back() {
        let bent = |by: f64| [0.0, 10.0, 20.0, 30.0 - by];
        assert!(left(&[0.0, 1.0, 4.0, 10.0], 9.0, 0.0));
        assert!(!left(&[0.0, 1.0, 4.0, 10.0], 9.75, 0.0));
        assert!(!left(&[0.0, 1.0, 4.0, 10.0], 11.0, 0.0));
        assert!(left(&[0.0, 1.0, 2.0, 3.0], 2.0, 0.0));
        assert!(!left(&[10.0, 20.0, 26.0, 27.0], 0.0, 0.0));
        assert!(left(&bent(0.001), 0.0, 0.0));
        assert!(!left(&bent(0.01), 0.0, 0.0));
        assert!(left(&[5.0; 4], 4.0, 0.0));
        assert!(!left(&[5.0; 4], 5.0, 0.0));
        // a net known only to 1 proves nothing about differences of its size
        assert!(!left(&[0.0, 1.0, 4.0, 10.0], 0.0, 1.0));
    }
}
