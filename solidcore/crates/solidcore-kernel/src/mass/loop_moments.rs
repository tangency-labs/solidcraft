//! A certified enclosure of the area and first moments of the region a closed loop of NURBS
//! curve pieces bounds, seen along a coordinate axis, and the area's sign and the centroid
//! decided from it (not upstream).
//!
//! A loop is its pieces in turn, each a parameter range of a curve taken forwards or
//! backwards, and the straight segments from each piece's end to the next one's start (the
//! last back to the first): a closed curve, whatever gaps its pieces leave. A region is one
//! or more loops (an outer loop and its holes, each walked so that the region lies on the
//! same side). Its coordinates are two of the curves' three, `(x, y)` in turn: `(x, y)`,
//! `(y, z)` or `(z, x)` ([`CoordinatePlane`]), so that no coordinate is rotated or rounded.
//! Taken about a point `(x0, y0)` (the first piece's start), by Green's theorem with
//! `X = x - x0`, `Y = y - y0`:
//!
//! - the signed area is `oint X dy` (positive counter-clockwise, each point counted by its
//!   winding number);
//! - the first moments are `int X dA = oint X^2 / 2 dy` and `int Y dA = oint X Y dy`.
//!
//! The region of a loop that lies in a plane is seen along an axis as the image of a
//! parallel projection, which keeps the ratios of areas: its signed area there is its area
//! times the plane's normal's component along the axis, and its centroid there is the image
//! of its centroid.
//!
//! - **Pieces.** On a polynomial piece of a curve (one knot span) each integrand is a Taylor
//!   model on a cell `[a, b]` of the span [1, 2], as in [`super::loop_area`]: its Taylor
//!   polynomial of degree `n - 1` at the cell's middle `m` (`n` the model's order:
//!   [`ORDER`] for the moments, [`SIGN_ORDER`] for a sign), every coefficient enclosed
//!   there (the curve's derivatives about `(x0, y0)`, [`curve_derivs_over_about`], rounded
//!   interval arithmetic, [`Ivl`], multiplied as series) and integrated exactly, plus the
//!   Lagrange remainder `|f^(n)| / n! int |t - m|^n`, the coefficient enclosed
//!   over the whole cell. On a rational piece the remainder bounds what the polynomial
//!   misses, however steep its weights make it. A piece whose weights are all equal is a
//!   polynomial of its degree `p`, and so are the integrands, of degree `2 p - 1` (the area)
//!   and `3 p - 1` (the moments): where that is below `n` the Taylor polynomial is the
//!   integrand, its coefficients past it 0, and the cell is exact up to rounding with no
//!   remainder (a line's or a polynomial quadratic's, in one cell).
//! - **Closing segments.** From `P` to `Q`, in closed form: the area
//!   `(P_X + Q_X) (Q_Y - P_Y) / 2`, the moments `(P_X^2 + P_X Q_X + Q_X^2) (Q_Y - P_Y) / 6`
//!   and `(P_X P_Y / 3 + (P_X Q_Y + Q_X P_Y) / 6 + Q_X Q_Y / 3) (Q_Y - P_Y)`, with `P` and `Q`
//!   the pieces' ends enclosed.
//!
//! The enclosure refines the cell of widest enclosure, one bisection at a time, until the
//! caller's question is answered ([`projected_area_sign`]: the area's enclosure excludes 0;
//! [`projected_centroid`]: the centroid's, the moments over the area, is as narrow as asked),
//! or the caller's bisections or [`CELL_BUDGET`] cells are spent or no cell is left to cut:
//! then there is no answer, and the caller decides another way. An exact cell (above) is
//! never cut: its halves would be no narrower, so a loop of such pieces whose enclosure does
//! not answer has no answer at once.
//!
//! References: [1] G. F. Corliss, L. B. Rall, Adaptive, self-validating numerical
//! quadrature, *SIAM J. Sci. Stat. Comput.* 8(5) (1987); [2] K. Makino, M. Berz, Taylor
//! models and other validated functional inclusion methods, *Int. J. Pure Appl. Math.* 4
//! (2003).
//!
//! Deviations: none (not upstream). Bounded work: at most the caller's bisections,
//! [`CELL_BUDGET`] cells and [`MAX_DEPTH`] bisections of one cell, no recursion (a work list
//! ordered by width, then by insertion), the kernel's cancel token polled every 64 cells.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::blend::fillet_section::certificate::{curve_derivs_over_about, NurbsCurve};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::knot;
use crate::kernel::Kernel;
use crate::Result;

const OP: &str = "mass::loop_moments";

/// The order of a cell's model for the moments: its Taylor polynomial has degree
/// `ORDER - 1`, its remainder `ORDER`. High, so that a centroid narrows on few cells.
pub const ORDER: usize = 8;

/// The order of a cell's model for an area's sign: low, so that each cell is cheap; an area
/// that is not near 0 is decided on its starting cells or a few bisections.
pub const SIGN_ORDER: usize = 2;

/// The cells past which an enclosure is no longer refined: a bound on the work of one
/// answer, as [`super::loop_area::CELL_BUDGET`].
pub const CELL_BUDGET: usize = 1 << 12;

/// The bisections an area's sign may take for each starting cell (knot span within the
/// loop), past [`SIGN_CUTS_MIN`], with [`sign_cuts`]: a sign that is not decided after its
/// cells have been halved about this often is an area near its floor, or a curve whose
/// weights put its turn in a sliver of its range, which more cells seldom decide soon, and a
/// caller with another way is quicker taking it.
pub const SIGN_CUTS_PER_CELL: usize = 2;

/// The bisections an area's sign may always take with [`sign_cuts`], however few its
/// starting cells.
pub const SIGN_CUTS_MIN: usize = 16;

/// The bisections for an area's sign on `start` starting cells: [`SIGN_CUTS_PER_CELL`] each
/// and [`SIGN_CUTS_MIN`] more.
#[must_use]
pub fn sign_cuts(start: usize) -> usize {
    start
        .saturating_mul(SIGN_CUTS_PER_CELL)
        .saturating_add(SIGN_CUTS_MIN)
}

/// The most bisections from a starting cell to one of its cells: past it a cell is kept as
/// it is.
pub const MAX_DEPTH: u32 = 60;

/// The two coordinates a loop is seen in, in turn: the third is the axis it is seen along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinatePlane {
    /// `(x, y)`, seen along z.
    Xy,
    /// `(y, z)`, seen along x.
    Yz,
    /// `(z, x)`, seen along y.
    Zx,
}

impl CoordinatePlane {
    /// The plane seen along the axis of `normal`'s largest component (by magnitude, the
    /// first of equals): a plane with that normal is seen along it at no less than
    /// `1 / sqrt(3)` of its area. `None` for a normal with a component that is not finite or
    /// with none that is not 0.
    #[must_use]
    pub fn facing(normal: [f64; 3]) -> Option<Self> {
        let [x, y, z] = normal.map(f64::abs);
        if !(x.is_finite() && y.is_finite() && z.is_finite()) || x.max(y).max(z) <= 0.0 {
            return None;
        }
        Some(if z >= x && z >= y {
            Self::Xy
        } else if x >= y {
            Self::Yz
        } else {
            Self::Zx
        })
    }

    /// The indices of its two coordinates, in turn, and of the axis it is seen along.
    #[must_use]
    pub fn axes(self) -> (usize, usize, usize) {
        match self {
            Self::Xy => (0, 1, 2),
            Self::Yz => (1, 2, 0),
            Self::Zx => (2, 0, 1),
        }
    }

    /// A point's two coordinates in the plane, in turn, and its coordinate along the axis.
    #[must_use]
    pub fn split(self, [x, y, z]: [f64; 3]) -> ([f64; 2], f64) {
        match self {
            Self::Xy => ([x, y], z),
            Self::Yz => ([y, z], x),
            Self::Zx => ([z, x], y),
        }
    }

    /// The point whose coordinates in the plane are `c` and along the axis `along`.
    #[must_use]
    pub fn place(self, [a, b]: [f64; 2], along: f64) -> [f64; 3] {
        match self {
            Self::Xy => [a, b, along],
            Self::Yz => [along, a, b],
            Self::Zx => [b, along, a],
        }
    }
}

/// One piece of a loop: the curve on `range`, forwards (from `range[0]` to `range[1]`) or
/// backwards.
#[derive(Clone, Copy, Debug)]
pub struct LoopPiece<'a> {
    /// The curve.
    pub curve: &'a NurbsCurve,
    /// Whether the loop runs along the curve's parameter.
    pub forwards: bool,
    /// The parameter range, within the curve's knots and in order.
    pub range: [f64; 2],
}

/// The enclosures of a region's area and first moments, about a point.
#[derive(Clone, Copy, Debug)]
pub struct LoopMoments {
    /// The point `(x0, y0)` the moments are taken about, in the plane's coordinates.
    pub about: [f64; 2],
    /// The signed area.
    pub area: Ivl,
    /// `int X dA` and `int Y dA` (enclosed as 0 when not asked for).
    pub first: [Ivl; 2],
    /// Cells evaluated, the starting ones included.
    pub cells: usize,
}

/// One cell of a curve piece.
#[derive(Clone, Copy, Debug)]
struct Cell {
    /// The piece, by loop and place in it.
    piece: (usize, usize),
    /// Its knot span.
    span: usize,
    /// The parameter range.
    a: f64,
    b: f64,
    depth: u32,
    /// The enclosures of the area and the two moments over `[a, b]`, signed by the piece's
    /// sense.
    enc: [Ivl; 3],
}

/// `1 / n!`, enclosed.
fn inverse_factorial(n: usize) -> Ivl {
    let mut f = 1.0_f64;
    for i in 2..=n {
        f *= i as f64; // exact through 22!
    }
    Ivl::from(1.0) / Ivl::from(f)
}

/// `int x^i` over `[xl, xh]`, enclosed.
fn moment(xl: Ivl, xh: Ivl, i: usize) -> Ivl {
    let mut a = Ivl::from(1.0);
    let mut b = Ivl::from(1.0);
    for _ in 0..=i {
        a = a * xh;
        b = b * xl;
    }
    (a - b) / Ivl::from((i + 1) as f64)
}

/// `int |x|^i` over `[xl, xh]` (`xl <= 0 <= xh`), enclosed.
fn abs_moment(xl: Ivl, xh: Ivl, i: usize) -> Ivl {
    let mut a = Ivl::from(1.0);
    let mut b = Ivl::from(1.0);
    let nl = Ivl::from(0.0) - xl;
    for _ in 0..=i {
        a = a * xh;
        b = b * nl;
    }
    (a + b) / Ivl::from((i + 1) as f64)
}

/// Coordinate `i` of `v`.
fn coordinate(v: &V3<Ivl>, i: usize) -> Ivl {
    match i {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    }
}

/// The first `n + 1` coefficients of the product of two series.
fn product(a: &[Ivl], b: &[Ivl], n: usize) -> Vec<Ivl> {
    (0..=n)
        .map(|n| {
            let mut s = Ivl::from(0.0);
            for (i, &ai) in a.iter().enumerate().take(n + 1) {
                if let Some(&bj) = b.get(n - i) {
                    s = s + ai * bj;
                }
            }
            s
        })
        .collect()
}

/// The Taylor coefficients (`0..=n`) of the area's integrand `X y'` and, with `first`, of
/// the moments' `X^2 / 2 y'` and `X Y y'`, from the curve's derivatives `d` (to order
/// `n + 1`) about the moments' point, at a parameter or over a cell. A derivative past the
/// end of `d` is 0 on a `polynomial` piece (`d` to its degree), else unknown.
fn integrands(
    d: &[V3<Ivl>],
    (ix, iy): (usize, usize),
    first: bool,
    polynomial: bool,
    n: usize,
) -> [Vec<Ivl>; 3] {
    let past = if polynomial {
        Ivl::from(0.0)
    } else {
        Ivl::whole()
    };
    let whole = V3 {
        x: past,
        y: past,
        z: past,
    };
    let c: Vec<V3<Ivl>> = (0..=n + 1)
        .map(|j| {
            let dj = d.get(j).copied().unwrap_or(whole);
            let f = inverse_factorial(j);
            V3 {
                x: dj.x * f,
                y: dj.y * f,
                z: dj.z * f,
            }
        })
        .collect();
    let x: Vec<Ivl> = c.iter().take(n + 1).map(|v| coordinate(v, ix)).collect();
    let y: Vec<Ivl> = c.iter().take(n + 1).map(|v| coordinate(v, iy)).collect();
    let dy: Vec<Ivl> = c
        .iter()
        .skip(1)
        .enumerate()
        .map(|(j, v)| Ivl::from((j + 1) as f64) * coordinate(v, iy))
        .collect();
    let area = product(&x, &dy, n);
    if !first {
        let zero = vec![Ivl::from(0.0); n + 1];
        return [area, zero.clone(), zero];
    }
    let half_x2: Vec<Ivl> = product(&x, &x, n)
        .into_iter()
        .map(|v| v * Ivl::from(0.5))
        .collect();
    let mx = product(&half_x2, &dy, n);
    let my = product(&product(&x, &y, n), &dy, n);
    [area, mx, my]
}

/// Whether the curve's piece `span` is a polynomial: its `p + 1` weights are equal, so the
/// rational quotient cancels.
fn polynomial_span(cn: &NurbsCurve, span: usize) -> bool {
    let Some(start) = span.checked_sub(cn.p) else {
        return false;
    };
    let weight = |i: usize| cn.pw.get(4 * i + 3).copied().unwrap_or(f64::NAN);
    let w0 = weight(start);
    w0.is_finite() && (start..=span).all(|i| weight(i) == w0)
}

/// The enclosures of the three integrals over `[a, b]` on the curve's piece `span`, the
/// curve taken about `about`, by Taylor models of order `n` (see the module), and whether
/// they are exact up to rounding (a polynomial piece of low degree: cutting the cell would
/// not narrow them).
fn cell_integrals(
    cn: &NurbsCurve,
    span: usize,
    [a, b]: [f64; 2],
    about: [f64; 3],
    axes: (usize, usize),
    (first, n): (bool, usize),
) -> Result<([Ivl; 3], bool)> {
    let m = 0.5 * (a + b);
    let (xl, xh) = (Ivl::from(a) - Ivl::from(m), Ivl::from(b) - Ivl::from(m));
    // a polynomial piece whose integrands' degrees are below n: exact, no remainder
    let terms = if first { 3 * cn.p } else { 2 * cn.p };
    if terms <= n && polynomial_span(cn, span) {
        let at_m = curve_derivs_over_about(cn, Ivl::from(m), cn.p + 1, Some(span), about)?;
        let fm = integrands(&at_m, axes, first, true, n);
        let exact = fm.map(|coefficients| {
            let mut sum = Ivl::from(0.0);
            for (j, &f) in coefficients.iter().enumerate().take(terms) {
                sum = sum + f * moment(xl, xh, j);
            }
            sum
        });
        return Ok((exact, true));
    }
    let at_m = curve_derivs_over_about(cn, Ivl::from(m), n + 1, Some(span), about)?;
    let over = curve_derivs_over_about(cn, Ivl::new(a, b), n + 1, Some(span), about)?;
    let fm = integrands(&at_m, axes, first, false, n);
    let fo = integrands(&over, axes, first, false, n);
    let mut out = [Ivl::from(0.0); 3];
    for ((o, coefficients), whole_cell) in out.iter_mut().zip(&fm).zip(&fo) {
        let mut sum = Ivl::from(0.0);
        for (j, &f) in coefficients.iter().enumerate().take(n) {
            sum = sum + f * moment(xl, xh, j);
        }
        let top = whole_cell.get(n).copied().unwrap_or(Ivl::whole());
        let r = Ivl::from(top.mag()) * abs_moment(xl, xh, n);
        // a NaN magnitude (an unbounded derivative) makes the remainder the whole line
        let r = if r.hi.is_nan() { Ivl::whole() } else { r };
        *o = sum + Ivl::new(-r.hi, r.hi);
    }
    Ok((out, false))
}

/// The polynomial pieces of a curve within `[lo, hi]`: `(span, start, end)` for every knot
/// span that meets it in more than a point, cut to it.
fn spans_within(cn: &NurbsCurve, [lo, hi]: [f64; 2]) -> Vec<(usize, f64, f64)> {
    let mut out = Vec::new();
    for k in cn.p..cn.n {
        let (a, b) = (knot(&cn.u, k as isize), knot(&cn.u, k as isize + 1));
        let (a, b) = (a.max(lo), b.min(hi));
        if a < b {
            out.push((k, a, b));
        }
    }
    out
}

/// A bound on the length of the loops' pieces, each on its range: over a knot span inside
/// the range, the length of the span's `p + 1` control points (over their weights), which
/// bounds the span's own when its weights are positive (a curve with a control polygon it
/// crosses no plane more often than, as such a NURBS curve's, is no longer than it, by
/// Crofton's formula); over a span the range cuts, or one with a weight that is not positive,
/// the part's width times its speed enclosed there. So a piece on a little of a long curve
/// (a line held as a NURBS curve over a range of millions) counts what it covers. `None`
/// when the bound is not finite or a piece is not on its curve's knots.
///
/// # Errors
///
/// A curve the derivatives refuse.
pub fn pieces_length(loops: &[Vec<LoopPiece<'_>>]) -> Result<Option<f64>> {
    let mut length = 0.0;
    for piece in loops.iter().flatten() {
        let cn = piece.curve;
        let [lo, hi] = piece.range;
        let spans = spans_within(cn, [lo, hi]);
        if spans.is_empty() {
            return Ok(None);
        }
        for (span, a, b) in spans {
            let whole = a == knot(&cn.u, span as isize) && b == knot(&cn.u, span as isize + 1);
            let points: Option<Vec<[f64; 4]>> = span.checked_sub(cn.p).map(|start| {
                (start..=span)
                    .map(|i| {
                        let h = |j: usize| cn.pw.get(4 * i + j).copied().unwrap_or(f64::NAN);
                        [h(0), h(1), h(2), h(3)]
                    })
                    .collect()
            });
            let Some(points) = points else {
                return Ok(None);
            };
            if whole && points.iter().all(|h| h[3] > 0.0) {
                for pair in points.windows(2) {
                    if let [p, q] = pair {
                        let d = [0, 1, 2].map(|j| {
                            q.get(j).copied().unwrap_or(f64::NAN) / q[3]
                                - p.get(j).copied().unwrap_or(f64::NAN) / p[3]
                        });
                        length += (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    }
                }
            } else {
                let about = points
                    .first()
                    .map_or([0.0; 3], |h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
                let about = if about.iter().all(|v| v.is_finite()) {
                    about
                } else {
                    [0.0; 3]
                };
                let d = curve_derivs_over_about(cn, Ivl::new(a, b), 1, Some(span), about)?;
                let Some(v) = d.get(1) else {
                    return Ok(None);
                };
                let [x, y, z] = [v.x.mag(), v.y.mag(), v.z.mag()];
                let speed = (x * x + y * y + z * z).sqrt();
                length += (b - a) * speed;
            }
        }
    }
    Ok(length.is_finite().then_some(length))
}

/// The curve's point at `t` less `about`, in the plane's coordinates, enclosed.
fn point(
    cn: &NurbsCurve,
    t: f64,
    about: [f64; 3],
    (ix, iy): (usize, usize),
) -> Result<Option<[Ivl; 2]>> {
    let d = curve_derivs_over_about(cn, Ivl::from(t), 0, None, about)?;
    Ok(d.first().map(|p| [coordinate(p, ix), coordinate(p, iy)]))
}

/// The three integrals along the straight segment from `p` to `q` (see the module).
fn segment([px, py]: [Ivl; 2], [qx, qy]: [Ivl; 2]) -> [Ivl; 3] {
    let dy = qy - py;
    let third = Ivl::from(1.0) / Ivl::from(3.0);
    let sixth = Ivl::from(1.0) / Ivl::from(6.0);
    [
        (px + qx) * dy * Ivl::from(0.5),
        (px * px + px * qx + qx * qx) * dy * sixth,
        ((px * py + qx * qy) * third + (px * qy + qx * py) * sixth) * dy,
    ]
}

fn width(a: Ivl) -> f64 {
    let w = a.hi - a.lo;
    // an unbounded or undefined one before every bounded one
    if w >= 0.0 {
        w
    } else {
        f64::INFINITY
    }
}

/// The enclosure of the area (and, with `first`, the first moments) of the region `loops`
/// bound, in the coordinates of `plane`, by Taylor models of order `order` (at most
/// [`ORDER`]), refined until `done` holds for it (see the module), by at most
/// `cuts(starting cells)` bisections.
/// `None` when the bisections or [`CELL_BUDGET`] are spent, no cell is left to cut, or the
/// loops are not pieces of their curves (an empty loop, a range out of order, outside its
/// curve's knots or not finite).
///
/// # Errors
///
/// [`crate::SolidError::Cancelled`] when the kernel's cancel token fires; a curve the
/// derivatives refuse.
pub fn enclose_loop_moments(
    k: &Kernel,
    loops: &[Vec<LoopPiece<'_>>],
    plane: CoordinatePlane,
    (first, order): (bool, usize),
    cuts: impl Fn(usize) -> usize,
    done: impl Fn(&LoopMoments) -> bool,
) -> Result<Option<LoopMoments>> {
    let order = if (1..=ORDER).contains(&order) {
        order
    } else {
        ORDER
    };
    let (ix, iy, _) = plane.axes();
    let axes = (ix, iy);
    if loops.is_empty() || loops.iter().any(Vec::is_empty) {
        return Ok(None);
    }
    for piece in loops.iter().flatten() {
        let cn = piece.curve;
        let [lo, hi] = piece.range;
        let (first_knot, last_knot) = (knot(&cn.u, cn.p as isize), knot(&cn.u, cn.n as isize));
        if !(lo.is_finite() && hi.is_finite() && first_knot <= lo && lo < hi && hi <= last_knot) {
            return Ok(None);
        }
    }
    // the point the moments are taken about: the first piece's start
    let Some(start) = loops.first().and_then(|l| l.first()) else {
        return Ok(None);
    };
    let s = if start.forwards {
        start.range[0]
    } else {
        start.range[1]
    };
    let origin = curve_derivs_over_about(start.curve, Ivl::from(s), 0, None, [0.0; 3])?;
    let Some(o) = origin.first() else {
        return Ok(None);
    };
    let about = [o.x.mid(), o.y.mid(), o.z.mid()];
    if !about.iter().all(|v| v.is_finite()) {
        return Ok(None);
    }
    let about_2d = [
        about.get(ix).copied().unwrap_or(f64::NAN),
        about.get(iy).copied().unwrap_or(f64::NAN),
    ];

    // each piece's start and end in the loop's direction, and the closing segments
    let mut fixed = [Ivl::from(0.0); 3];
    let mut size: f64 = 0.0;
    for lp in loops {
        let mut ends = Vec::new();
        for piece in lp {
            let [lo, hi] = piece.range;
            let (Some(a), Some(b)) = (
                point(piece.curve, lo, about, axes)?,
                point(piece.curve, hi, about, axes)?,
            ) else {
                return Ok(None);
            };
            for p in [a, b] {
                size = size.max(p[0].mag()).max(p[1].mag());
            }
            ends.push(if piece.forwards { (a, b) } else { (b, a) });
        }
        for ((_, p), (q, _)) in ends.iter().zip(ends.iter().cycle().skip(1)) {
            for (f, v) in fixed.iter_mut().zip(segment(*p, *q)) {
                *f = *f + v;
            }
        }
    }
    // which cell to cut: the one that most widens what is asked (the moments' widths over
    // the area's, the area's at the loop's size)
    let key = |enc: &[Ivl; 3]| -> f64 {
        let [a, mx, my] = enc;
        if first {
            width(*a) * size + width(*mx) + width(*my)
        } else {
            width(*a)
        }
    };

    let mut cells: Vec<Cell> = Vec::new();
    let mut alive: Vec<bool> = Vec::new();
    let mut heap: BinaryHeap<(u64, Reverse<usize>)> = BinaryHeap::new();
    let push = |cells: &mut Vec<Cell>,
                alive: &mut Vec<bool>,
                heap: &mut BinaryHeap<(u64, Reverse<usize>)>,
                piece: (usize, usize),
                span: usize,
                [a, b]: [f64; 2],
                depth: u32|
     -> Result<bool> {
        let Some(lp) = loops.get(piece.0).and_then(|l| l.get(piece.1)) else {
            return Ok(false);
        };
        let (mut enc, exact) = cell_integrals(lp.curve, span, [a, b], about, axes, (first, order))?;
        if !lp.forwards {
            enc = enc.map(|e| Ivl::new(-e.hi, -e.lo));
        }
        // an exact cell is not a candidate to cut
        if !exact {
            let w = key(&enc);
            heap.push((
                if w >= 0.0 { w } else { f64::INFINITY }.to_bits(),
                Reverse(cells.len()),
            ));
        }
        cells.push(Cell {
            piece,
            span,
            a,
            b,
            depth,
            enc,
        });
        alive.push(true);
        Ok(true)
    };
    for (li, lp) in loops.iter().enumerate() {
        for (pi, piece) in lp.iter().enumerate() {
            let spans = spans_within(piece.curve, piece.range);
            if spans.is_empty() {
                return Ok(None);
            }
            for (span, a, b) in spans {
                push(&mut cells, &mut alive, &mut heap, (li, pi), span, [a, b], 0)?;
            }
        }
    }
    // each bisection adds two cells
    let budget = cells
        .len()
        .saturating_add(cuts(cells.len()).saturating_mul(2))
        .min(CELL_BUDGET);

    loop {
        let mut total = fixed;
        for (c, &on) in cells.iter().zip(&alive) {
            if on {
                for (t, v) in total.iter_mut().zip(c.enc) {
                    *t = *t + v;
                }
            }
        }
        let [area, mx, my] = total;
        let moments = LoopMoments {
            about: about_2d,
            area,
            first: [mx, my],
            cells: cells.len(),
        };
        if total.iter().all(|v| v.is_finite()) && done(&moments) {
            return Ok(Some(moments));
        }
        if cells.len() >= budget {
            return Ok(None);
        }
        // cut the widest cell that can be cut
        let cut = loop {
            let Some((_, Reverse(i))) = heap.pop() else {
                break None;
            };
            let Some(c) = cells.get(i).copied() else {
                continue;
            };
            let tm = 0.5 * (c.a + c.b);
            if c.depth < MAX_DEPTH && c.a < tm && tm < c.b {
                break Some((i, c, tm));
            }
        };
        let Some((i, c, tm)) = cut else {
            return Ok(None);
        };
        if let Some(on) = alive.get_mut(i) {
            *on = false;
        }
        for range in [[c.a, tm], [tm, c.b]] {
            push(
                &mut cells,
                &mut alive,
                &mut heap,
                c.piece,
                c.span,
                range,
                c.depth + 1,
            )?;
        }
        if cells.len() % 64 < 2 {
            k.check_cancelled(OP)?;
        }
    }
}

/// The sign of the signed area of the region `loops` bound, in the coordinates of `plane`:
/// `Some(true)` above `floor`, `Some(false)` below `-floor`, once its enclosure lies there
/// (`floor` 0: once it excludes 0); `None` when it does not within `cuts(starting cells)`
/// bisections ([`enclose_loop_moments`]; [`sign_cuts`] for a caller with a quicker way,
/// `|_| CELL_BUDGET` for one without), as for an area within `floor` of 0.
///
/// # Errors
///
/// As [`enclose_loop_moments`].
pub fn projected_area_sign(
    k: &Kernel,
    loops: &[Vec<LoopPiece<'_>>],
    plane: CoordinatePlane,
    floor: f64,
    cuts: impl Fn(usize) -> usize,
) -> Result<Option<bool>> {
    let decided = enclose_loop_moments(k, loops, plane, (false, SIGN_ORDER), cuts, |m| {
        m.area.lo > floor || m.area.hi < -floor
    })?;
    Ok(decided.map(|m| m.area.lo > 0.0))
}

/// The centroid, in the coordinates of `plane`, of the region `loops` bound: the middle of
/// its enclosure once that is at most `width` wide in each coordinate (and the area's
/// excludes 0), with the distance from it the centroid lies within; `None` when it is not
/// within the budget ([`enclose_loop_moments`]).
///
/// # Errors
///
/// As [`enclose_loop_moments`].
pub fn projected_centroid(
    k: &Kernel,
    loops: &[Vec<LoopPiece<'_>>],
    plane: CoordinatePlane,
    width: f64,
) -> Result<Option<([f64; 2], f64)>> {
    let centroid = |m: &LoopMoments| -> Option<[Ivl; 2]> {
        if !(m.area.lo > 0.0 || m.area.hi < 0.0) {
            return None;
        }
        let [mx, my] = m.first;
        Some([mx / m.area, my / m.area])
    };
    let narrow = |c: [Ivl; 2]| c.iter().all(|v| v.is_finite() && v.hi - v.lo <= width);
    let done = enclose_loop_moments(
        k,
        loops,
        plane,
        (true, ORDER),
        |_| CELL_BUDGET,
        |m| centroid(m).is_some_and(narrow),
    )?;
    Ok(done.and_then(|m| {
        let [cx, cy] = centroid(&m)?;
        let [x0, y0] = m.about;
        // the middle, and how far the centroid may be from it: half the widest side, with
        // the additions' rounding
        let c = [x0 + cx.mid(), y0 + cy.mid()];
        let half = 0.5 * (cx.hi - cx.lo).max(cy.hi - cy.lo);
        let slack = 4.0 * f64::EPSILON * (c[0].abs() + c[1].abs());
        let radius = std::f64::consts::SQRT_2 * half + slack;
        (c.iter().all(|v| v.is_finite()) && radius.is_finite()).then_some((c, radius))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The straight segment from `a` to `z` in the plane `z = 0` as a degree 1 curve on
    /// `[0, 1]`.
    fn segment(a: [f64; 2], z: [f64; 2]) -> NurbsCurve {
        NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![a[0], a[1], 0.0, 1.0, z[0], z[1], 0.0, 1.0],
        }
    }

    /// A rational quadratic on `[0, 1]` in the plane `z = 0` through the control points
    /// `c` with the weights `w`.
    fn quadratic(c: [[f64; 2]; 3], w: [f64; 3]) -> NurbsCurve {
        let mut pw = Vec::new();
        for (p, w) in c.iter().zip(w) {
            pw.extend_from_slice(&[p[0] * w, p[1] * w, 0.0, w]);
        }
        NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw,
        }
    }

    fn whole(c: &NurbsCurve) -> LoopPiece<'_> {
        LoopPiece {
            curve: c,
            forwards: true,
            range: [0.0, 1.0],
        }
    }

    /// A square seen along z decides positive counter-clockwise and negative clockwise, and
    /// its centroid is its middle, far from the origin too; seen along x it has no area.
    #[test]
    fn a_square_decides_both_ways_and_finds_its_middle() {
        let k = Kernel::default();
        for o in [0.0, 1e6] {
            let c = [[o, o], [o + 4.0, o], [o + 4.0, o + 4.0], [o, o + 4.0]];
            let sides: Vec<NurbsCurve> = (0..4).map(|i| segment(c[i], c[(i + 1) % 4])).collect();
            let ccw = vec![sides.iter().map(whole).collect::<Vec<_>>()];
            assert_eq!(
                projected_area_sign(&k, &ccw, CoordinatePlane::Xy, 0.0, |_| CELL_BUDGET).unwrap(),
                Some(true)
            );
            let cw = vec![sides
                .iter()
                .rev()
                .map(|s| LoopPiece {
                    forwards: false,
                    ..whole(s)
                })
                .collect::<Vec<_>>()];
            assert_eq!(
                projected_area_sign(&k, &cw, CoordinatePlane::Xy, 0.0, |_| CELL_BUDGET).unwrap(),
                Some(false)
            );
            // (its points' rounding counted, a centroid at 1e6 is enclosed to some 1e-9 of it)
            let width = 1e-9 * (1.0 + o);
            let centre = projected_centroid(&k, &ccw, CoordinatePlane::Xy, width).unwrap();
            let ([x, y], _) = centre.expect("a centroid");
            assert!(
                (x - (o + 2.0)).abs() < width && (y - (o + 2.0)).abs() < width,
                "{centre:?}"
            );
            assert_eq!(
                projected_area_sign(&k, &ccw, CoordinatePlane::Yz, 0.0, |_| CELL_BUDGET).unwrap(),
                None
            );
        }
    }

    /// A piece's range cuts its curve: the lower half of a segment from (0, 0) to (8, 0)
    /// closes a triangle with (4, 4) of area 8, centroid (8/3, 4/3).
    #[test]
    fn a_range_takes_part_of_its_curve() {
        let k = Kernel::default();
        let base = segment([0.0, 0.0], [8.0, 0.0]);
        let up = segment([4.0, 0.0], [4.0, 4.0]);
        let back = segment([4.0, 4.0], [0.0, 0.0]);
        let tri = vec![vec![
            LoopPiece {
                range: [0.0, 0.5],
                ..whole(&base)
            },
            whole(&up),
            whole(&back),
        ]];
        let m = enclose_loop_moments(
            &k,
            &tri,
            CoordinatePlane::Xy,
            (true, ORDER),
            |_| CELL_BUDGET,
            |m| m.area.hi - m.area.lo < 1e-9,
        )
        .unwrap()
        .expect("an enclosure");
        assert!(m.area.lo <= 8.0 && 8.0 <= m.area.hi, "{m:?}");
        let ([x, y], r) = projected_centroid(&k, &tri, CoordinatePlane::Xy, 1e-9)
            .unwrap()
            .expect("a centroid");
        assert!(r <= 1e-9, "{r}");
        assert!(
            (x - 8.0 / 3.0).abs() < 1e-9 && (y - 4.0 / 3.0).abs() < 1e-9,
            "{x} {y}"
        );
    }

    /// The half disc bounded by two quarter circles of steep rational weights
    /// (`[1, 1e5 / sqrt 2, 1e10]`: almost all of each arc is in the end of its parameter
    /// range) and two lines through (0, 0.5) (#27489's review). Its area is `pi - 1` and its
    /// centroid `(0, 0.544766)`; eight Gauss points a half span give a twice-area of -0.988
    /// and a centroid of `(0.0014, 0.166)`. The enclosure decides it counter-clockwise and
    /// finds the closed form.
    #[test]
    fn steep_weights_are_enclosed_not_sampled() {
        let k = Kernel::default();
        let w = [1.0, 1e5 * std::f64::consts::FRAC_1_SQRT_2, 1e10];
        let right = quadratic([[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], w);
        let left = quadratic([[0.0, 1.0], [-1.0, 1.0], [-1.0, 0.0]], w);
        let down = segment([-1.0, 0.0], [0.0, 0.5]);
        let across = segment([0.0, 0.5], [1.0, 0.0]);
        let region = vec![vec![
            whole(&right),
            whole(&left),
            whole(&down),
            whole(&across),
        ]];
        // the region the arcs and the lines bound: the half disc less the triangle under
        // the lines, area pi/2 - 1/2; its moment about the x axis 2/3 - 1/12
        let area = std::f64::consts::FRAC_PI_2 - 0.5;
        let cy = (2.0 / 3.0 - 1.0 / 12.0) / area;
        assert_eq!(
            projected_area_sign(&k, &region, CoordinatePlane::Xy, 0.0, |_| CELL_BUDGET).unwrap(),
            Some(true)
        );
        let ([x, y], _) = projected_centroid(&k, &region, CoordinatePlane::Xy, 1e-9)
            .unwrap()
            .expect("a centroid");
        assert!(
            x.abs() < 1e-9 && (y - cy).abs() < 1e-9,
            "({x}, {y}) vs (0, {cy})"
        );
    }

    /// The loop of #27489's review: a rational quadratic arc from (1, 0) to (0, 1) whose
    /// weights `[1, 1e-5 / sqrt 2, 1e-10]` put most of its turn in the last 1e-3 of its
    /// range, closed by lines through (0.7, 0.7). It runs counter-clockwise (twice its area
    /// is `pi/2 - 1.4`); eight Gauss points on the span and its halves agree on about -0.4.
    /// The enclosure decides it counter-clockwise.
    #[test]
    fn an_arc_turning_at_its_end_is_not_taken_clockwise() {
        let k = Kernel::default();
        let arc = quadratic(
            [[1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            [1.0, 1e-5 * std::f64::consts::FRAC_1_SQRT_2, 1e-10],
        );
        let back = segment([0.0, 1.0], [0.7, 0.7]);
        let out = segment([0.7, 0.7], [1.0, 0.0]);
        let region = vec![vec![whole(&arc), whole(&back), whole(&out)]];
        assert_eq!(
            projected_area_sign(&k, &region, CoordinatePlane::Xy, 0.0, |_| CELL_BUDGET).unwrap(),
            Some(true)
        );
        // past the bisections a caller with a quicker way allows (61 cells from 3): left to it
        assert_eq!(
            projected_area_sign(&k, &region, CoordinatePlane::Xy, 0.0, sign_cuts).unwrap(),
            None
        );
    }

    /// A floor keeps a sliver undecided: the triangle (0, 0), (1, 0), (1, 1e-6) of area 5e-7
    /// decides with no floor and not with a floor of 1e-6.
    #[test]
    fn a_floor_leaves_a_sliver_undecided() {
        let k = Kernel::default();
        let c = [[0.0, 0.0], [1.0, 0.0], [1.0, 1e-6]];
        let sides: Vec<NurbsCurve> = (0..3).map(|i| segment(c[i], c[(i + 1) % 3])).collect();
        let sliver = vec![sides.iter().map(whole).collect::<Vec<_>>()];
        assert_eq!(
            projected_area_sign(&k, &sliver, CoordinatePlane::Xy, 0.0, |_| CELL_BUDGET).unwrap(),
            Some(true)
        );
        assert_eq!(
            projected_area_sign(&k, &sliver, CoordinatePlane::Xy, 1e-6, |_| CELL_BUDGET).unwrap(),
            None
        );
    }

    /// A loop of lines is enclosed exactly on its first cells, so one whose area its floor
    /// leaves undecided is given up at once, not cut until the budget is spent (#27489: a lid's
    /// faces took 18 ms each).
    #[test]
    fn exact_cells_are_not_cut() {
        let k = Kernel::default();
        let c = [[0.0, 0.0], [1.0, 0.0], [1.0, 1e-6]];
        let sides: Vec<NurbsCurve> = (0..3).map(|i| segment(c[i], c[(i + 1) % 3])).collect();
        let sliver = vec![sides.iter().map(whole).collect::<Vec<_>>()];
        let asked = std::cell::Cell::new(0);
        let m = enclose_loop_moments(
            &k,
            &sliver,
            CoordinatePlane::Xy,
            (false, SIGN_ORDER),
            |_| CELL_BUDGET,
            |m| {
                asked.set(asked.get() + 1);
                m.area.lo > 1e-6
            },
        )
        .unwrap();
        assert!(m.is_none());
        assert_eq!(asked.get(), 1);
    }

    /// A piece's length is bounded on its range: the segment of a line held over
    /// `[-1e6, 1e6]` (its points 1e6 out) on `[0, 1]` is 1 long, not 2e6.
    #[test]
    fn a_piece_on_little_of_a_long_curve_counts_what_it_covers() {
        let line = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![-1e6, -1e6, 1e6, 1e6],
            pw: vec![-1e6, 0.0, 0.0, 1.0, 1e6, 0.0, 0.0, 1.0],
        };
        let piece = LoopPiece {
            curve: &line,
            forwards: true,
            range: [0.0, 1.0],
        };
        let length = pieces_length(&[vec![piece]]).unwrap().expect("a length");
        assert!((length - 1.0).abs() < 1e-9, "{length}");
        // the whole curve, by its control polygon
        let all = LoopPiece {
            range: [-1e6, 1e6],
            ..piece
        };
        let length = pieces_length(&[vec![all]]).unwrap().expect("a length");
        assert!((length - 2e6).abs() < 1e-3, "{length}");
    }

    /// The plane a normal faces.
    #[test]
    fn a_normal_faces_its_largest_axis() {
        assert_eq!(
            CoordinatePlane::facing([0.1, -0.2, 0.9]),
            Some(CoordinatePlane::Xy)
        );
        assert_eq!(
            CoordinatePlane::facing([-0.9, 0.2, 0.1]),
            Some(CoordinatePlane::Yz)
        );
        assert_eq!(
            CoordinatePlane::facing([0.1, 0.9, 0.2]),
            Some(CoordinatePlane::Zx)
        );
        assert_eq!(CoordinatePlane::facing([0.0; 3]), None);
        assert_eq!(CoordinatePlane::facing([f64::NAN, 1.0, 0.0]), None);
    }
}
