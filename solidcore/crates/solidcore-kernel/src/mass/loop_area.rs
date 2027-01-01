//! A certified enclosure `[lo, hi]` of the signed area of a closed loop of planar NURBS
//! curves, and the area's sign decided from it (not upstream).
//!
//! The loop is the curves in turn, each taken forwards or backwards, and the straight
//! segments from each curve's end to the next one's start (the last back to the first):
//! a closed curve, whatever gaps its curves leave. Its signed area (positive counter-
//! clockwise, each point counted by its winding number) is, by Green's theorem,
//! `oint (x - x0) dy` for any `x0`; `x0` is taken at the loop's first point, so no term
//! carries the loop's distance from the origin.
//!
//! - **Pieces.** On a polynomial piece of a curve (one knot span) the integrand
//!   `f(t) = (x(t) - x0) y'(t)` is a Taylor model on a cell `[a, b]` of the span [1, 2]:
//!   its Taylor polynomial of degree `ORDER - 1` at the cell's middle `m`, every
//!   coefficient enclosed at `m` (the curve's derivatives there, [`curve_derivs_over`],
//!   rounded interval arithmetic, [`Ivl`]) and integrated exactly, plus the Lagrange
//!   remainder `|f^(ORDER)| / ORDER! int |t - m|^ORDER`, the derivative enclosed over the
//!   whole cell. On a polynomial (non-rational) piece the derivatives past its degree are
//!   0 and the remainder vanishes: the cell is exact up to rounding. Where every weight of
//!   the piece is 1 (and `2 p <= ORDER`) the cell is computed so directly: the point
//!   derivatives with no quotient and no remainder term.
//! - **Closing segments.** From `P` to `Q`, `((P_x - x0) + (Q_x - x0)) (Q_y - P_y) / 2`
//!   exactly, with `P` and `Q` the curves' end points enclosed.
//!
//! The enclosure refines the cell of widest enclosure, one bisection at a time, until the
//! sign is decided (the enclosure excludes 0), or [`CELL_BUDGET`] cells are spent, or no
//! cell is left to cut; then the sign is [`LoopAreaSign::Undecided`]. A loop whose area is
//! 0 (a curve and its way back, two equal lobes of opposite sense) never decides: every
//! enclosure holds its area.
//!
//! References: [1] G. F. Corliss, L. B. Rall, Adaptive, self-validating numerical
//! quadrature, *SIAM J. Sci. Stat. Comput.* 8(5) (1987); [2] K. Makino, M. Berz, Taylor
//! models and other validated functional inclusion methods, *Int. J. Pure Appl. Math.* 4
//! (2003).
//!
//! - **Lifted loops.** [`lifted_loop_area_sign`] takes each curve translated by a
//!   constant `(sx, sy)`, each given as an interval that holds it (a loop on a periodic
//!   surface, its trims moved by whole periods to close across the seam), without
//!   rewriting the curve: the translation enters only the integrand's `x - x0`, as
//!   `x - (x0 - sx)` with `x0 - sx` enclosed, and the curve's ends, enclosed as `p + s`;
//!   `y'` does not change. So the enclosure holds the area of the exact translated loop. A
//!   curve with no translation (the point interval 0) is computed as by [`loop_area_sign`].
//!
//! - **The loops of a face.** [`pcurve_loop_areas`] encloses each loop's area as far as a
//!   face's questions ask: each loop's sign, as above, and which loop is the largest
//!   ([`largest_loop`]), for which the two that contend are narrowed in turn. An enclosure is
//!   kept within the one before it, so what one step proved the next does not lose.
//!
//! Deviations: none (not upstream). Bounded work: at most [`CELL_BUDGET`] cells and
//! [`MAX_DEPTH`] bisections of one cell, no recursion (a work list ordered by width, then by
//! insertion), the kernel's cancel token polled every 64 cells.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::knot;
use crate::eval::Curve2;
use crate::kernel::Kernel;
use crate::nurbs::curve_enclosure::ders_basis_flat;
use crate::{Result, SolidError};

const OP: &str = "mass::loop_area";

/// The degree of a cell's remainder: its Taylor polynomial has degree `ORDER - 1`.
pub const ORDER: usize = 8;

/// The cells past which an enclosure is no longer refined. A bound on the work of one
/// decision, not fitted to a case: a loop whose area is not near 0 decides on its starting
/// cells or within a few bisections of each (the quarter annulus of radius 1e4 and width
/// 1e-3, area 15.7 against a box of 1e8, takes under a hundred).
pub const CELL_BUDGET: usize = 1 << 12;

/// The most bisections from a starting cell to one of its cells: past it a cell is kept
/// as it is.
pub const MAX_DEPTH: u32 = 60;

/// An enclosure of a loop's signed area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopArea {
    /// A lower bound of the area.
    pub lo: f64,
    /// An upper bound of the area.
    pub hi: f64,
    /// Cells evaluated, the starting ones included.
    pub cells: usize,
}

impl LoopArea {
    /// Nothing known of the area.
    const UNKNOWN: LoopArea = LoopArea {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
        cells: 0,
    };

    /// Which way the loop runs, where the enclosure proves it: `Some(true)` clockwise (the
    /// area is below 0), `Some(false)` counter-clockwise, `None` where the enclosure holds 0
    /// or is not finite.
    #[must_use]
    pub fn clockwise(&self) -> Option<bool> {
        // written so that a NaN end decides nothing
        if self.lo > 0.0 && self.hi.is_finite() {
            Some(false)
        } else if self.hi < 0.0 && self.lo.is_finite() {
            Some(true)
        } else {
            None
        }
    }

    /// An enclosure of the area's size, `[least, most]`.
    #[must_use]
    pub fn size(&self) -> [f64; 2] {
        match self.clockwise() {
            Some(false) => [self.lo, self.hi],
            Some(true) => [-self.hi, -self.lo],
            None if self.lo.is_nan() || self.hi.is_nan() => [0.0, f64::INFINITY],
            None => [0.0, self.hi.max(-self.lo)],
        }
    }
}

/// The loop that encloses the most, where the enclosures of the loops' areas prove it: its
/// least size is above every other loop's most. `None` where they do not, or for no loops.
#[must_use]
pub fn largest_loop<'a>(areas: impl IntoIterator<Item = &'a LoopArea>) -> Option<usize> {
    let (best, rival) = leaders(areas.into_iter().map(LoopArea::size))?;
    match rival {
        Some((_, [_, most])) if best.1[0] <= most => None,
        _ => Some(best.0),
    }
}

/// A loop by its index and the enclosure of its size ([`LoopArea::size`]).
type Measured = (usize, [f64; 2]);

/// The loop of the largest least size (the first of equals), and of the others the one of the
/// largest most (the first of equals; `None` for a loop alone): the one that may yet enclose
/// as much. `None` for no loops.
fn leaders(sizes: impl Iterator<Item = [f64; 2]>) -> Option<(Measured, Option<Measured>)> {
    let sizes: Vec<Measured> = sizes.enumerate().collect();
    let first_most = |of: usize, skip: Option<usize>| {
        sizes
            .iter()
            .copied()
            .filter(|&(i, _)| Some(i) != skip)
            .rev()
            .max_by(|a, b| {
                let end = |s: &Measured| s.1.get(of).copied().unwrap_or(0.0);
                end(a).total_cmp(&end(b))
            })
    };
    let best = first_most(0, None)?;
    Some((best, first_most(1, Some(best.0))))
}

/// A loop's signed area's sign, with the enclosure that decides it (or does not).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoopAreaSign {
    /// The area is above 0 (`lo > 0`): the loop runs counter-clockwise.
    Positive(LoopArea),
    /// The area is below 0 (`hi < 0`): the loop runs clockwise.
    Negative(LoopArea),
    /// The enclosure holds 0 (or is not finite) when the budget is spent or no cell is
    /// left to cut.
    Undecided(LoopArea),
}

/// One cell of a curve piece.
#[derive(Clone, Copy, Debug)]
struct Cell {
    /// The curve.
    curve: usize,
    /// Its knot span.
    span: usize,
    /// The parameter range.
    a: f64,
    b: f64,
    depth: u32,
    /// The enclosure of `int (x - x0) y' dt` over `[a, b]`, signed by the curve's sense.
    enc: Ivl,
}

/// `1 / n!`, enclosed.
fn inverse_factorial(n: usize) -> Ivl {
    let mut f = 1.0_f64;
    for i in 2..=n {
        f *= i as f64; // exact through 22!
    }
    Ivl::from(1.0) / Ivl::from(f)
}

/// `C(n, i)`, exact for the orders used here.
fn binomial(n: usize, i: usize) -> f64 {
    let mut c = 1.0_f64;
    for j in 1..=i {
        c = c * (n - j + 1) as f64 / j as f64;
    }
    c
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

/// The `n`-th derivative of `f = (x - x0) y'` from the curve's derivatives `d` (to order
/// `n + 1`), by Leibniz's rule.
fn f_derivative(d: &[V3<Ivl>], x0: Ivl, n: usize) -> Ivl {
    let x = |i: usize| {
        let xi = d.get(i).map_or(Ivl::whole(), |v| v.x);
        if i == 0 {
            xi - x0
        } else {
            xi
        }
    };
    let y = |i: usize| d.get(i).map_or(Ivl::whole(), |v| v.y);
    let mut s = Ivl::from(0.0);
    for i in 0..=n {
        s = s + Ivl::from(binomial(n, i)) * x(i) * y(n - i + 1);
    }
    s
}

/// The point derivatives `D[0..=p]` at `m` of the curve's piece `span` where that piece is a
/// polynomial: every weight of its `p + 1` control points is exactly 1, so `w = sum N_j = 1`
/// on the span and the curve is `sum N_j P_j` itself, with no quotient. Its derivatives past
/// `p` are 0. `None` for a rational piece (or a span the control points do not cover).
fn polynomial_derivs_at(cn: &NurbsCurve, span: usize, m: f64) -> Option<Vec<V3<Ivl>>> {
    let p = cn.p;
    let first = span.checked_sub(p)?;
    for j in first..=first + p {
        if cn.pw.get(4 * j + 3)?.to_bits() != 1.0_f64.to_bits() {
            return None;
        }
    }
    let nb = ders_basis_flat(&cn.u, span, p, Ivl::from(m), p);
    let mut d = Vec::new();
    for r in 0..=p {
        let (mut x, mut y) = (Ivl::from(0.0), Ivl::from(0.0));
        for j in 0..=p {
            let n = nb.at(r as isize, j as isize);
            x = x + n * Ivl::from(*cn.pw.get(4 * (first + j))?);
            y = y + n * Ivl::from(*cn.pw.get(4 * (first + j) + 1)?);
        }
        d.push(V3 {
            x,
            y,
            z: Ivl::from(0.0),
        });
    }
    Some(d)
}

/// The enclosure of `int (x - x0) y' dt` over `[a, b]` on the curve's piece `span`.
///
/// On a polynomial piece ([`polynomial_derivs_at`]) of degree `p` with `2 p <= ORDER`,
/// `f = (x - x0) y'` is a polynomial of degree `2 p - 1`, below `ORDER`: its Taylor
/// polynomial at `m` is `f` itself and there is no remainder, so the cell is that sum alone,
/// from the exact point derivatives (rounding only) and `f`'s derivatives past `2 p - 1`,
/// which are 0, left out. The general form encloses the same integral with the weights'
/// rounding carried through the quotient and a remainder of that rounding's size.
fn piece_integral(cn: &NurbsCurve, span: usize, a: f64, b: f64, x0: Ivl) -> Result<Ivl> {
    let m = 0.5 * (a + b);
    if 2 * cn.p <= ORDER {
        if let Some(at_m) = polynomial_derivs_at(cn, span, m) {
            let (xl, xh) = (Ivl::from(a) - Ivl::from(m), Ivl::from(b) - Ivl::from(m));
            let zero = V3 {
                x: Ivl::from(0.0),
                y: Ivl::from(0.0),
                z: Ivl::from(0.0),
            };
            let mut d = at_m;
            d.resize(2 * cn.p + 1, zero);
            let mut sum = Ivl::from(0.0);
            for j in 0..2 * cn.p {
                sum = sum + f_derivative(&d, x0, j) * inverse_factorial(j) * moment(xl, xh, j);
            }
            return Ok(sum);
        }
    }
    taylor_cell(cn, span, a, b, x0)
}

/// [`piece_integral`] in its general form: the Taylor polynomial of degree `ORDER - 1` at the
/// cell's middle, through the rational quotient, plus the Lagrange remainder enclosed over
/// the cell.
fn taylor_cell(cn: &NurbsCurve, span: usize, a: f64, b: f64, x0: Ivl) -> Result<Ivl> {
    let m = 0.5 * (a + b);
    let at_m = curve_derivs_over(cn, Ivl::from(m), ORDER + 1, Some(span))?;
    let over = curve_derivs_over(cn, Ivl::new(a, b), ORDER + 1, Some(span))?;
    let (xl, xh) = (Ivl::from(a) - Ivl::from(m), Ivl::from(b) - Ivl::from(m));
    let mut sum = Ivl::from(0.0);
    for j in 0..ORDER {
        sum = sum + f_derivative(&at_m, x0, j) * inverse_factorial(j) * moment(xl, xh, j);
    }
    let top = f_derivative(&over, x0, ORDER);
    let r = Ivl::from(top.mag()) * inverse_factorial(ORDER) * abs_moment(xl, xh, ORDER);
    // a NaN magnitude (an unbounded derivative) makes the remainder the whole line
    let r = if r.hi.is_nan() { Ivl::whole() } else { r };
    Ok(sum + Ivl::new(-r.hi, r.hi))
}

/// The polynomial pieces of a curve: `(span, start, end)` for every non-empty knot span.
fn curve_spans(cn: &NurbsCurve) -> Vec<(usize, f64, f64)> {
    let mut out = Vec::new();
    for k in cn.p..cn.n {
        let (a, b) = (knot(&cn.u, k as isize), knot(&cn.u, k as isize + 1));
        if a < b {
            out.push((k, a, b));
        }
    }
    out
}

/// The curve's start and end points `(x, y)`, enclosed.
fn ends(cn: &NurbsCurve) -> Result<([Ivl; 2], [Ivl; 2])> {
    let spans = curve_spans(cn);
    let (Some(&(k0, a, _)), Some(&(k1, _, b))) = (spans.first(), spans.last()) else {
        return Err(SolidError::invalid_input(OP, "a curve with no knot span"));
    };
    let point = |k: usize, t: f64| -> Result<[Ivl; 2]> {
        let d = curve_derivs_over(cn, Ivl::from(t), 0, Some(k))?;
        let p = d
            .first()
            .ok_or_else(|| SolidError::invalid_input(OP, "a curve point not evaluated"))?;
        Ok([p.x, p.y])
    };
    Ok((point(k0, a)?, point(k1, b)?))
}

/// [`LoopAreaMemo`]'s cap on the words its keys hold (8 bytes each): past it the memo
/// starts again. A guard on memory only: clearing the memo changes no result.
const LOOP_AREA_MEMO_WORDS: usize = 1 << 20;

/// The memo of loop area signs a kernel keeps (not upstream): [`loop_area_sign`]'s result
/// for each loop it certified, by every bit of the loop's input (each curve's degree,
/// knots and homogeneous control points, and its sense). The certificate is a function of
/// that input alone (the kernel is read only for its cancel token), so a hit returns, to
/// the bit, what certifying the loop again returns. A body's check certifies each face's
/// loops twice (both of its pointer checks), and the checks of a body and of the bodies
/// made from it meet the same loops again; each is certified once. Only a certificate that
/// finished is kept (a cancelled one is not). [`Kernel::memoize_curve_caches`] turns it
/// off, with the curve cache memo.
///
/// Since a sign is a function of the loop's bits alone, kernels may share one memo
/// ([`crate::kernel::SharedMemos`], [`LoopAreaMemo::shared`]): a loop one kernel certified
/// is then answered on every kernel holding it, with the same certificate.
#[derive(Debug, Default)]
pub struct LoopAreaMemo(std::sync::Arc<std::sync::Mutex<LoopAreaSigns>>);

/// The signs a [`LoopAreaMemo`] keeps, by loop.
#[derive(Debug, Default)]
struct LoopAreaSigns {
    signs: std::collections::HashMap<Vec<u64>, LoopAreaSign>,
    words: usize,
}

impl LoopAreaMemo {
    /// The signs, locked; a panic elsewhere while they were held left only whole entries
    /// (each insert is one), so they are read on.
    fn lock(&self) -> std::sync::MutexGuard<'_, LoopAreaSigns> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The loops the memo keeps.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().signs.len()
    }

    /// Whether it keeps none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lock().signs.is_empty()
    }

    /// A memo holding the same signs as this one: what either certifies, both answer.
    #[must_use]
    pub fn shared(&self) -> LoopAreaMemo {
        LoopAreaMemo(std::sync::Arc::clone(&self.0))
    }
}

/// The memo key of a loop: every bit of its input, each curve's sense, degree and counts
/// first so that no two inputs share a key.
fn memo_key(curves: &[(&NurbsCurve, bool)]) -> Vec<u64> {
    let mut key = Vec::new();
    for &(cn, forwards) in curves {
        key.push(u64::from(forwards));
        key.push(cn.p as u64);
        key.push(cn.n as u64);
        key.push(cn.u.len() as u64);
        key.push(cn.pw.len() as u64);
        key.extend(cn.u.iter().map(|x| x.to_bits()));
        key.extend(cn.pw.iter().map(|x| x.to_bits()));
    }
    key
}

/// The control points `(x, y)`, enclosed, of each Bézier piece of `cn` in turn: `None`
/// unless the curve is clamped, every interior knot has multiplicity `p` exactly (each
/// span is one Bézier piece, sharing its end points with its neighbours) and every weight
/// is positive.
fn bezier_pieces(cn: &NurbsCurve) -> Option<Vec<Vec<[Ivl; 2]>>> {
    let p = cn.p;
    if p == 0 || cn.u.len() != cn.n + p + 1 || cn.pw.len() != 4 * cn.n {
        return None;
    }
    // the knots' distinct values with their multiplicities
    let mut runs: Vec<(f64, usize)> = Vec::new();
    for &x in &cn.u {
        match runs.last_mut() {
            Some((v, m)) if *v == x => *m += 1,
            Some((v, _)) if *v > x => return None,
            _ => runs.push((x, 1)),
        }
    }
    let (Some(&(_, m0)), Some(&(_, m1))) = (runs.first(), runs.last()) else {
        return None;
    };
    let interior = runs.get(1..runs.len().checked_sub(1)?)?;
    if m0 != p + 1 || m1 != p + 1 || interior.iter().any(|&(_, m)| m != p) {
        return None;
    }
    let mut points = Vec::new();
    for c in cn.pw.chunks_exact(4) {
        let [x, y, _, w] = c else { return None };
        if !w.is_finite() || *w <= 0.0 {
            return None;
        }
        points.push([Ivl::from(*x) / Ivl::from(*w), Ivl::from(*y) / Ivl::from(*w)]);
    }
    let mut pieces = Vec::new();
    for j in 0..=interior.len() {
        let first = j.checked_mul(p)?;
        pieces.push(points.get(first..=first.checked_add(p)?)?.to_vec());
    }
    Some(pieces)
}

/// The largest of `values`' upper ends less the least of their lower ends, rounded up.
fn spread(values: &[Ivl]) -> Ivl {
    let hi = values.iter().fold(f64::NEG_INFINITY, |m, v| m.max(v.hi));
    let lo = values.iter().fold(f64::INFINITY, |m, v| m.min(v.lo));
    Ivl::from(hi) - Ivl::from(lo)
}

/// The sign of the signed area of [`loop_area_sign`]'s loop (`true` above 0), from the
/// control polygons of the curves' Bézier pieces alone, or `None` where they do not
/// decide it or a curve is not a chain of Bézier pieces with positive weights
/// ([`bezier_pieces`]). Not upstream.
///
/// A rational Bézier piece of degree `p` with positive weights lies in the convex hull of
/// its control points and starts and ends at its first and last. Its `oint (x - x0) dy` is
/// that of its chord, plus the signed area its curve and the chord back enclose: the
/// integral of their winding number, 0 outside the hull. A line meets the piece at most `p`
/// times (unless the piece lies on it, enclosing nothing) and the chord at most once, and
/// every turn round a point crosses each line through it twice, so the winding number is at
/// most `floor((p + 1) / 2)`; the enclosed area is at most that times the area of the hull,
/// which lies within both the control points' box and their box along the chord. So the
/// loop's area is the polygon through every piece's ends (exact, in rounded intervals) plus
/// at most the sum of those bounds. A sign this decides is the sign of the loop's area, the
/// one [`loop_area_sign`] certifies: on a loop of many smooth pieces (a helical trim on a
/// cylinder, 25 rational quartic pieces) it is decided from the control points, where the
/// certificate takes an eighth-order Taylor model on every span.
#[must_use]
pub fn bezier_hull_area_sign(curves: &[(&NurbsCurve, bool)]) -> Option<bool> {
    // every piece's control points in the loop's direction, and its degree
    let mut chain: Vec<(Vec<[Ivl; 2]>, usize)> = Vec::new();
    for &(cn, forwards) in curves {
        let mut pieces = bezier_pieces(cn)?;
        if !forwards {
            pieces.reverse();
            for piece in &mut pieces {
                piece.reverse();
            }
        }
        chain.extend(pieces.into_iter().map(|piece| (piece, cn.p)));
    }
    let x0 = Ivl::from(chain.first()?.0.first()?[0].mid());
    let half = Ivl::from(0.5);
    let mut polygon = Ivl::from(0.0);
    let mut slack = Ivl::from(0.0);
    let mut previous_end: Option<[Ivl; 2]> = chain.last().and_then(|(c, _)| c.last().copied());
    for (points, p) in &chain {
        let (&start, &end) = (points.first()?, points.last()?);
        // the chord, and the closing segment from the previous piece's end to its start
        for (a, z) in [(previous_end?, start), (start, end)] {
            polygon = polygon + ((a[0] - x0) + (z[0] - x0)) * (z[1] - a[1]) * half;
        }
        previous_end = Some(end);
        let xs: Vec<Ivl> = points.iter().map(|q| q[0]).collect();
        let ys: Vec<Ivl> = points.iter().map(|q| q[1]).collect();
        let mut hull = (spread(&xs) * spread(&ys)).hi;
        // the box along the chord `d`: `s = (q - start).d`, `t = (q - start) x d`, its area
        // `spread(s) spread(t) / |d|^2`
        let d = [end[0] - start[0], end[1] - start[1]];
        let dd = d[0] * d[0] + d[1] * d[1];
        if dd.lo > 0.0 {
            let s: Vec<Ivl> = points
                .iter()
                .map(|q| (q[0] - start[0]) * d[0] + (q[1] - start[1]) * d[1])
                .collect();
            let t: Vec<Ivl> = points
                .iter()
                .map(|q| (q[0] - start[0]) * d[1] - (q[1] - start[1]) * d[0])
                .collect();
            hull = hull.min((spread(&s) * spread(&t) / dd).hi);
        }
        let turns = (*p as f64 / 2.0).ceil();
        slack = slack + Ivl::from(turns) * Ivl::from(hull);
    }
    let area = polygon + Ivl::new(-slack.hi, slack.hi);
    if !(area.lo.is_finite() && area.hi.is_finite()) {
        return None;
    }
    if area.lo > 0.0 {
        Some(true)
    } else if area.hi < 0.0 {
        Some(false)
    } else {
        None
    }
}

/// The certified signed area of the closed loop of `curves` (each `(curve, forwards)`) and
/// the straight segments joining each curve's end to the next one's start, and its sign
/// (see the module). A loop the kernel certified before is answered from its memo
/// ([`LoopAreaMemo`]), to the bit as certifying it again.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for no curves or a curve with no knot span;
/// [`SolidError::Cancelled`] when the kernel's cancel token fires.
pub fn loop_area_sign(k: &Kernel, curves: &[(&NurbsCurve, bool)]) -> Result<LoopAreaSign> {
    if !k.memoize_curve_caches || curves.is_empty() {
        return certify(k, curves);
    }
    let key = memo_key(curves);
    if let Some(&hit) = k.loop_area_memo.borrow().lock().signs.get(&key) {
        return Ok(hit);
    }
    let sign = certify(k, curves)?;
    let shared = k.loop_area_memo.borrow();
    let mut memo = shared.lock();
    if memo.words + key.len() > LOOP_AREA_MEMO_WORDS {
        memo.signs.clear();
        memo.words = 0;
    }
    memo.words += key.len();
    memo.signs.insert(key, sign);
    Ok(sign)
}

/// [`loop_area_sign`] computed: the certificate itself.
fn certify(k: &Kernel, curves: &[(&NurbsCurve, bool)]) -> Result<LoopAreaSign> {
    area_sign(k, curves, &[])
}

/// [`loop_area_sign`] of the loop with curve `i` translated by a vector in `shifts[i]`
/// (intervals `(sx, sy)` holding it; no translation for a curve past the end of `shifts`),
/// enclosed for the exact translation (see the module).
///
/// # Errors
///
/// As [`loop_area_sign`].
pub fn lifted_loop_area_sign(
    k: &Kernel,
    curves: &[(&NurbsCurve, bool)],
    shifts: &[(Ivl, Ivl)],
) -> Result<LoopAreaSign> {
    area_sign(k, curves, shifts)
}

/// `p + s` enclosed, `p` unchanged where `s` is the point interval 0.
fn shifted(p: [Ivl; 2], s: (Ivl, Ivl)) -> [Ivl; 2] {
    let zero = Ivl::from(0.0);
    let [x, y] = p;
    [
        if s.0 == zero { x } else { x + s.0 },
        if s.1 == zero { y } else { y + s.1 },
    ]
}

/// The curves' part of the loop's area enclosed with no cells, where every curve is a
/// polyline (degree 1) or a chain of conic arcs (degree 2, each interior knot at least
/// double, so each span's three control points are its own), clamped, every weight
/// positive: `None` for any other curve. Each span runs from its first control point `A` to
/// its last `C`; its integral is the chord's, `((A_x - x0) + (C_x - x0)) (C_y - A_y) / 2`,
/// plus the area between the arc and the chord. A conic arc of positive weights lies in its
/// control triangle `A B C`, so the region between it and its chord does too, traversed in
/// the triangle's sense: that area lies between 0 and the triangle's signed area
/// `((B - A) x (C - A)) / 2`. A line's span has none. A curve taken backwards negates its
/// part; `shift(i)` translates curve `i`, as in [`area_sign`]. Everything is enclosed in
/// rounded intervals, so the enclosure holds the exact area.
fn chords_and_bulges(
    curves: &[(&NurbsCurve, bool)],
    shift: &impl Fn(usize) -> (Ivl, Ivl),
    x0: Ivl,
) -> Option<Ivl> {
    let half = Ivl::from(0.5);
    let mut sum = Ivl::from(0.0);
    for (i, &(cn, forwards)) in curves.iter().enumerate() {
        let p = cn.p;
        let spans_whole = cn.n.checked_sub(1).and_then(|m| m.checked_rem(p));
        if !(p == 1 || p == 2)
            || cn.n < p + 1
            || cn.pw.len() != 4 * cn.n
            || cn.u.len() != cn.n + p + 1
            || spans_whole != Some(0)
        {
            return None;
        }
        // clamped, and every interior knot of multiplicity exactly p: the curve is
        // continuous, and an arc's spans are its control triples
        let (first, last) = (*cn.u.first()?, *cn.u.last()?);
        let interior_end = cn.u.len().checked_sub(p + 1)?;
        let head = cn.u.get(..=p)?;
        let tail = cn.u.get(interior_end..)?;
        let interior = cn.u.get(p + 1..interior_end)?;
        if head.iter().any(|&x| x != first) || tail.iter().any(|&x| x != last) {
            return None;
        }
        if interior.chunk_by(|a, b| a == b).any(|run| run.len() != p) {
            return None;
        }
        let (sx, sy) = shift(i);
        let mut points = Vec::new();
        for c in cn.pw.chunks_exact(4) {
            let &[x, y, _, w] = c else {
                return None;
            };
            if !(w > 0.0 && w.is_finite()) {
                return None;
            }
            let w = Ivl::from(w);
            points.push([Ivl::from(x) / w + sx, Ivl::from(y) / w + sy]);
        }
        let mut part = Ivl::from(0.0);
        // each span from its first control point `a` (index s) to its last `c` (s + p),
        // through `b` (s + 1) for an arc
        let mut s = 0_usize;
        let mut a = *points.get(s)?;
        loop {
            let next = s.checked_add(p)?;
            let Some(&c) = points.get(next) else {
                break;
            };
            part = part + ((a[0] - x0) + (c[0] - x0)) * (c[1] - a[1]) * half;
            if p == 2 {
                let b = *points.get(s.checked_add(1)?)?;
                let t = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) * half;
                part = part + Ivl::new(t.lo.min(0.0), t.hi.max(0.0));
            }
            a = c;
            s = next;
        }
        if !forwards {
            part = Ivl::new(-part.hi, -part.lo);
        }
        sum = sum + part;
    }
    (sum.lo.is_finite() && sum.hi.is_finite()).then_some(sum)
}

/// [`lifted_loop_area_sign`]; [`loop_area_sign`] with no shifts.
fn area_sign(
    k: &Kernel,
    curves: &[(&NurbsCurve, bool)],
    shifts: &[(Ivl, Ivl)],
) -> Result<LoopAreaSign> {
    let mut enclosure = Enclosure::new(curves, shifts, 0.0)?;
    enclosure.decide(k)?;
    let area = enclosure.area;
    Ok(match area.clockwise() {
        Some(false) => LoopAreaSign::Positive(area),
        Some(true) => LoopAreaSign::Negative(area),
        None => LoopAreaSign::Undecided(area),
    })
}

/// A loop whose area [`loop_areas`] encloses.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AreaLoop<'a> {
    /// The loop's curves in turn, each with whether the loop runs it forwards.
    pub(crate) curves: &'a [(&'a NurbsCurve, bool)],
    /// How far the area meant may lie from the area of `curves`, which stand for the loop only
    /// to within that much (0 for curves that are the loop). The enclosure holds both.
    pub(crate) slack: f64,
}

/// The narrowest an enclosure is taken to in telling two loops' sizes apart, or a loop's sign
/// from its slack, relative to the size: some thousand roundings. Below it cutting cells adds
/// rounding and takes none away, so two loops this near one size (two equal holes) are left
/// untold instead of cut to [`CELL_BUDGET`]. It bounds work alone: what is told is told by the
/// enclosures.
const RESOLVED: f64 = 1.0 / (1_u64 << 42) as f64;

/// The signed areas of the loops of one face, each enclosed as far as the face's questions
/// ask: which way each loop runs ([`LoopArea::clockwise`], decided as by [`loop_area_sign`],
/// from the same cells) and which one encloses the most ([`largest_loop`]). The loop that
/// leads and the one that may yet enclose as much are narrowed in turn, the wider first,
/// until the first leads for certain, or until neither narrows further ([`CELL_BUDGET`],
/// [`RESOLVED`]).
///
/// # Errors
///
/// As [`loop_area_sign`], and [`SolidError::InvalidInput`] for a slack below 0 or not finite.
pub(crate) fn loop_areas(k: &Kernel, loops: &[AreaLoop<'_>]) -> Result<Vec<LoopArea>> {
    let mut all = Vec::new();
    for l in loops {
        k.check_cancelled(OP)?;
        let mut enclosure = Enclosure::new(l.curves, &[], l.slack)?;
        enclosure.decide(k)?;
        all.push(enclosure);
    }
    // each turn cuts a cell of one loop or ends the search
    while let Some((best, Some(rival))) = leaders(all.iter().map(|e| e.area.size())) {
        if best.1[0] > rival.1[1] {
            break;
        }
        let width = |s: &Measured| s.1[1] - s.1[0];
        let mut pair = [best, rival];
        if width(&rival) > width(&best) {
            pair.reverse();
        }
        let mut narrowed = false;
        for (i, _) in pair {
            if let Some(e) = all.get_mut(i) {
                if !e.resolved() && e.narrow(k)? {
                    narrowed = true;
                    break;
                }
            }
        }
        if !narrowed {
            break;
        }
    }
    Ok(all.into_iter().map(|e| e.area).collect())
}

/// A trim curve in the parameter plane as the certificate's curve.
fn trim_curve(curve: &Curve2) -> Result<NurbsCurve> {
    let (u, n, pw) = match curve {
        Curve2::Spline { knots, points } => (
            knots,
            points.len(),
            points.iter().flat_map(|&[x, y]| [x, y, 0.0, 1.0]).collect(),
        ),
        Curve2::RationalSpline { knots, homogeneous } => (
            knots,
            homogeneous.len(),
            homogeneous
                .iter()
                .flat_map(|&[xw, yw, w]| [xw, yw, 0.0, w])
                .collect(),
        ),
    };
    let p = u
        .len()
        .checked_sub(n)
        .and_then(|d| d.checked_sub(1))
        .ok_or_else(|| SolidError::invalid_input(OP, "pcurve degree"))?;
    let u = u.clone();
    Ok(NurbsCurve { p, n, u, pw })
}

/// The certificate's curves of a loop of pcurves, each with its forward sense.
fn trim_curves(pcurves: &[(&Curve2, bool)]) -> Result<Vec<(NurbsCurve, bool)>> {
    let curve = |&(c, forwards): &(&Curve2, bool)| Ok((trim_curve(c)?, forwards));
    pcurves.iter().map(curve).collect()
}

/// Whether a loop of pcurves, each with its forward sense, winds clockwise, by
/// [`loop_area_sign`]. `None` where the sign is not decided.
///
/// # Errors
///
/// As [`loop_area_sign`], and [`SolidError::InvalidInput`] for a pcurve of no degree.
pub fn pcurves_wind_clockwise(k: &Kernel, pcurves: &[(&Curve2, bool)]) -> Result<Option<bool>> {
    let trims = trim_curves(pcurves)?;
    let curves: Vec<(&NurbsCurve, bool)> = trims.iter().map(|(c, f)| (c, *f)).collect();
    Ok(match loop_area_sign(k, &curves)? {
        LoopAreaSign::Positive(_) => Some(false),
        LoopAreaSign::Negative(_) => Some(true),
        LoopAreaSign::Undecided(_) => None,
    })
}

/// The signed areas of the loops of one face, each loop its pcurves in turn (each with its
/// forward sense) and how far the area meant may lie from theirs (0 where they are the loop).
/// Each is enclosed as far as the face's questions ask: which way each loop runs
/// ([`LoopArea::clockwise`], the sign [`loop_area_sign`] gives) and which one encloses the most
/// ([`largest_loop`]).
///
/// # Errors
///
/// As [`pcurves_wind_clockwise`], and [`SolidError::InvalidInput`] for a slack below 0 or not
/// finite.
pub fn pcurve_loop_areas(
    k: &Kernel,
    loops: &[(Vec<(&Curve2, bool)>, f64)],
) -> Result<Vec<LoopArea>> {
    let mut trims = Vec::new();
    for (pcurves, slack) in loops {
        trims.push((trim_curves(pcurves)?, *slack));
    }
    let uses: Vec<(Vec<(&NurbsCurve, bool)>, f64)> = trims
        .iter()
        .map(|(curves, slack)| (curves.iter().map(|(c, f)| (c, *f)).collect(), *slack))
        .collect();
    let loops: Vec<AreaLoop<'_>> = uses
        .iter()
        .map(|(curves, slack)| AreaLoop {
            curves,
            slack: *slack,
        })
        .collect();
    loop_areas(k, &loops)
}

/// The enclosure of one loop's area, narrowed cell by cell (see the module).
struct Enclosure<'a> {
    curves: &'a [(&'a NurbsCurve, bool)],
    shifts: &'a [(Ivl, Ivl)],
    /// The abscissa the integrand is taken about; NaN where the loop's first point is, and
    /// nothing is known of its area.
    x0: Ivl,
    /// How far the area meant may lie from the curves' ([`AreaLoop::slack`]).
    slack: f64,
    /// The closing segments' part of the area, and the slack.
    fixed: Ivl,
    cells: Vec<Cell>,
    /// Whether each cell is one of the enclosure's, not cut into two others.
    alive: Vec<bool>,
    /// The living cells, the widest first.
    heap: BinaryHeap<(u64, Reverse<usize>)>,
    /// The enclosure as narrowed so far.
    area: LoopArea,
}

impl<'a> Enclosure<'a> {
    /// The loop's area enclosed with no cells ([`chords_and_bulges`]), where its curves are
    /// lines and conic arcs; unknown otherwise.
    fn new(
        curves: &'a [(&'a NurbsCurve, bool)],
        shifts: &'a [(Ivl, Ivl)],
        slack: f64,
    ) -> Result<Self> {
        if curves.is_empty() {
            return Err(SolidError::invalid_input(OP, "a loop with no curves"));
        }
        if !slack.is_finite() || slack < 0.0 {
            return Err(SolidError::invalid_input(
                OP,
                "a slack below 0 or not finite",
            ));
        }
        let mut enclosure = Enclosure {
            curves,
            shifts,
            x0: Ivl::whole(),
            slack,
            fixed: Ivl::new(-slack, slack),
            cells: Vec::new(),
            alive: Vec::new(),
            heap: BinaryHeap::new(),
            area: LoopArea::UNKNOWN,
        };
        // each curve's start and end in the loop's direction
        let mut loop_ends = Vec::new();
        for (i, &(cn, forwards)) in curves.iter().enumerate() {
            let (s, e) = ends(cn)?;
            let shift = enclosure.shift(i);
            let (s, e) = (shifted(s, shift), shifted(e, shift));
            loop_ends.push(if forwards { (s, e) } else { (e, s) });
        }
        let x0 = Ivl::from(loop_ends.first().map_or(f64::NAN, |(s, _)| s[0].mid()));
        enclosure.x0 = x0;
        if x0.lo.is_nan() {
            return Ok(enclosure);
        }
        // the closing segments, from each curve's end to the next one's start
        let mut fixed = enclosure.fixed;
        for ((_, p), (q, _)) in loop_ends.iter().zip(loop_ends.iter().cycle().skip(1)) {
            fixed = fixed + ((p[0] - x0) + (q[0] - x0)) * (q[1] - p[1]) * Ivl::from(0.5);
        }
        enclosure.fixed = fixed;
        // a loop of lines and conic arcs, each in its control triangle
        if let Some(quick) = chords_and_bulges(curves, &|i| enclosure.shift(i), x0) {
            let t = fixed + quick;
            enclosure.area = LoopArea {
                lo: t.lo,
                hi: t.hi,
                cells: 0,
            };
        }
        Ok(enclosure)
    }

    /// The translation of curve `i`.
    fn shift(&self, i: usize) -> (Ivl, Ivl) {
        let zero = Ivl::from(0.0);
        self.shifts.get(i).copied().unwrap_or((zero, zero))
    }

    /// Whether the enclosure is as narrow, beside its slack, as [`RESOLVED`] asks.
    fn resolved(&self) -> bool {
        let LoopArea { lo, hi, .. } = self.area;
        // strictly, so that an unbounded enclosure is not
        hi - lo - 2.0 * self.slack < RESOLVED * self.area.size()[1]
    }

    /// Narrowed until the area's sign is decided, or no further: with a slack, no further than
    /// [`Self::resolved`], since a slack that holds 0 holds it however narrow the rest is.
    fn decide(&mut self, k: &Kernel) -> Result<()> {
        while self.area.clockwise().is_none()
            && !(self.slack > 0.0 && self.resolved())
            && self.narrow(k)?
        {}
        Ok(())
    }

    /// One step narrower: the starting cells, one for each knot span of each curve, then the
    /// widest cell cut in two. `false` where nothing is left to cut or the budget is spent.
    fn narrow(&mut self, k: &Kernel) -> Result<bool> {
        if self.x0.lo.is_nan() || self.cells.len() >= CELL_BUDGET {
            return Ok(false);
        }
        if self.cells.is_empty() {
            for (curve, &(cn, _)) in self.curves.iter().enumerate() {
                for (span, a, b) in curve_spans(cn) {
                    self.push(curve, span, [a, b], 0)?;
                    // a curve may have more spans than the budget has cells
                    if self.cells.len() % 1024 == 0 {
                        k.check_cancelled(OP)?;
                    }
                }
            }
            self.total();
            return Ok(!self.cells.is_empty());
        }
        // cut the widest cell that can be cut
        let cut = loop {
            let Some((_, Reverse(i))) = self.heap.pop() else {
                break None;
            };
            let Some(c) = self.cells.get(i).copied() else {
                continue;
            };
            let tm = 0.5 * (c.a + c.b);
            if c.depth < MAX_DEPTH && c.a < tm && tm < c.b {
                break Some((i, c, tm));
            }
        };
        let Some((i, c, tm)) = cut else {
            return Ok(false);
        };
        if let Some(on) = self.alive.get_mut(i) {
            *on = false;
        }
        self.push(c.curve, c.span, [c.a, tm], c.depth + 1)?;
        self.push(c.curve, c.span, [tm, c.b], c.depth + 1)?;
        if self.cells.len() % 64 < 2 {
            k.check_cancelled(OP)?;
        }
        self.total();
        Ok(true)
    }

    /// The cell `[a, b]` of `curve`'s piece `span`, enclosed.
    fn push(&mut self, curve: usize, span: usize, [a, b]: [f64; 2], depth: u32) -> Result<()> {
        let (cn, forwards) = self
            .curves
            .get(curve)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "a cell of no curve"))?;
        // (x + sx) - x0 = x - (x0 - sx)
        let sx = self.shift(curve).0;
        let x0 = if sx == Ivl::from(0.0) {
            self.x0
        } else {
            self.x0 - sx
        };
        let mut enc = piece_integral(cn, span, a, b, x0)?;
        if !forwards {
            enc = Ivl::new(-enc.hi, -enc.lo);
        }
        let w = enc.hi - enc.lo;
        // the widest first; an unbounded or undefined one before every bounded one
        let key = if w >= 0.0 { w } else { f64::INFINITY };
        self.heap.push((key.to_bits(), Reverse(self.cells.len())));
        self.cells.push(Cell {
            curve,
            span,
            a,
            b,
            depth,
            enc,
        });
        self.alive.push(true);
        Ok(())
    }

    /// The enclosure taken from the living cells, and no wider than it was: the starting cells
    /// of an unevenly parameterised arc may be unbounded where its control triangles are not.
    fn total(&mut self) {
        let mut sum = self.fixed;
        for (c, &on) in self.cells.iter().zip(&self.alive) {
            if on {
                sum = sum + c.enc;
            }
        }
        self.area = LoopArea {
            lo: sum.lo.max(self.area.lo),
            hi: sum.hi.min(self.area.hi),
            cells: self.cells.len(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The straight segment from `a` to `z` as a degree 1 curve on `[0, 1]`.
    fn segment(a: [f64; 2], z: [f64; 2]) -> NurbsCurve {
        NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![a[0], a[1], 0.0, 1.0, z[0], z[1], 0.0, 1.0],
        }
    }

    /// The quarter circle of radius `r` about `(cx, cy)` from angle 0 to 90 degrees, as a
    /// rational quadratic.
    fn quarter_arc(cx: f64, cy: f64, r: f64) -> NurbsCurve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                cx + r,
                cy,
                0.0,
                1.0,
                (cx + r) * w,
                (cy + r) * w,
                0.0,
                w,
                cx,
                cy + r,
                0.0,
                1.0,
            ],
        }
    }

    fn holds(a: &LoopArea, v: f64) -> bool {
        a.lo <= v && v <= a.hi
    }

    /// A polynomial piece's cell is its Taylor sum alone: for the cubic Bezier through
    /// (0,0) (1,2) (3,-1) (4,1), `int x y' dt` over `[0, 1]` is exactly 2 (from its power
    /// form), and the cell, and its two halves added, hold 2, each no wider than the general
    /// form's enclosure of the same cell. The rational quarter arc is no polynomial piece
    /// and takes the general form.
    #[test]
    fn a_polynomial_piece_is_its_taylor_sum() {
        let cubic = NurbsCurve {
            p: 3,
            n: 4,
            u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            pw: vec![
                0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 0.0, 1.0, 3.0, -1.0, 0.0, 1.0, 4.0, 1.0, 0.0, 1.0,
            ],
        };
        assert!(polynomial_derivs_at(&cubic, 3, 0.5).is_some());
        let x0 = Ivl::from(0.0);
        let cell = |a: f64, b: f64| {
            let fast = piece_integral(&cubic, 3, a, b, x0).unwrap();
            let general = taylor_cell(&cubic, 3, a, b, x0).unwrap();
            assert!(
                fast.hi - fast.lo <= general.hi - general.lo,
                "{fast:?} {general:?}"
            );
            fast
        };
        let whole = cell(0.0, 1.0);
        let halves = cell(0.0, 0.5) + cell(0.5, 1.0);
        for e in [whole, halves] {
            assert!(e.lo <= 2.0 && 2.0 <= e.hi, "{e:?}");
        }
        assert!(polynomial_derivs_at(&quarter_arc(0.0, 0.0, 1.0), 2, 0.5).is_none());
    }

    /// The whole circle of radius `r` about the origin as one rational quadratic of `pieces`
    /// Bézier pieces of equal turn (interior knots of multiplicity 2), counter-clockwise
    /// from (r, 0).
    fn circle(r: f64, pieces: usize) -> NurbsCurve {
        let half = std::f64::consts::PI / pieces as f64;
        let (mut pw, mut u) = (Vec::new(), vec![0.0; 3]);
        for i in 0..pieces {
            let a = 2.0 * half * i as f64;
            let (cos, sin) = (crate::math::det::cos, crate::math::det::sin);
            let (w, m) = (cos(half), r / cos(half));
            pw.extend([r * cos(a), r * sin(a), 0.0, 1.0]);
            pw.extend([m * cos(a + half) * w, m * sin(a + half) * w, 0.0, w]);
            u.extend(if i + 1 < pieces {
                [(i + 1) as f64; 2].to_vec()
            } else {
                vec![pieces as f64; 3]
            });
        }
        pw.extend([r, 0.0, 0.0, 1.0]);
        NurbsCurve {
            p: 2,
            n: 2 * pieces + 1,
            u,
            pw,
        }
    }

    /// The control polygons decide a square and a circle of eight Bézier pieces both ways,
    /// and give no sign for the circle in four pieces (each piece's box along its chord, r^2,
    /// against the circle's pi r^2), a curve whose interior knot is simple (its spans are not
    /// Bézier pieces) or a far thin annulus whose pieces' hulls are wider than its area: the
    /// certificate decides those.
    #[test]
    fn control_polygons_decide_where_their_hulls_are_thin() {
        for o in [0.0, 1e6] {
            let c = [[o, o], [o + 4.0, o], [o + 4.0, o + 4.0], [o, o + 4.0]];
            let sides: Vec<NurbsCurve> = (0..4).map(|i| segment(c[i], c[(i + 1) % 4])).collect();
            let ccw: Vec<(&NurbsCurve, bool)> = sides.iter().map(|s| (s, true)).collect();
            assert_eq!(bezier_hull_area_sign(&ccw), Some(true));
            let cw: Vec<(&NurbsCurve, bool)> = sides.iter().rev().map(|s| (s, false)).collect();
            assert_eq!(bezier_hull_area_sign(&cw), Some(false));
        }
        let round = circle(3.0, 8);
        assert_eq!(bezier_hull_area_sign(&[(&round, true)]), Some(true));
        assert_eq!(bezier_hull_area_sign(&[(&round, false)]), Some(false));
        assert_eq!(bezier_hull_area_sign(&[(&circle(3.0, 4), true)]), None);

        let mut smooth = circle(3.0, 4);
        smooth.u = vec![0.0, 0.0, 0.0, 1.0, 1.5, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        assert_eq!(bezier_hull_area_sign(&[(&smooth, true)]), None);

        let (r, t) = (1e4, 1e-3);
        let (outer, inner) = (quarter_arc(0.0, 0.0, r + t), quarter_arc(0.0, 0.0, r));
        let bottom = segment([r, 0.0], [r + t, 0.0]);
        let left = segment([0.0, r + t], [0.0, r]);
        let thin = [
            (&bottom, true),
            (&outer, true),
            (&left, true),
            (&inner, false),
        ];
        assert_eq!(bezier_hull_area_sign(&thin), None);
    }

    /// Wherever the control polygons decide a loop's sign it is the certified one: loops of
    /// four bulging rational quadratic sides (each side's middle control point pushed out
    /// or in, weights from 0.2 to 5), the bulges growing until the sides cross and the
    /// loop's area nears 0 or changes sign, both ways round.
    #[test]
    fn a_sign_the_control_polygons_decide_is_the_certified_one() {
        let k = Kernel::default();
        let corners = [[0.0, 0.0], [5.0, 0.5], [4.5, 4.0], [-0.5, 3.5]];
        let (mut decided, mut tried) = (0, 0);
        for bulge in [-3.0, -2.0, -1.2, -0.6, -0.1, 0.0, 0.3, 0.9, 1.6, 2.5, 4.0] {
            for w in [0.2, 0.7, 1.0, 2.0, 5.0] {
                let sides: Vec<NurbsCurve> = (0..4)
                    .map(|i| {
                        let (a, z): ([f64; 2], [f64; 2]) = (corners[i], corners[(i + 1) % 4]);
                        // outward is to the right of a counter-clockwise side
                        let m = [
                            0.5 * (a[0] + z[0]) + bulge * (z[1] - a[1]),
                            0.5 * (a[1] + z[1]) - bulge * (z[0] - a[0]),
                        ];
                        NurbsCurve {
                            p: 2,
                            n: 3,
                            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                            pw: vec![
                                a[0],
                                a[1],
                                0.0,
                                1.0,
                                m[0] * w,
                                m[1] * w,
                                0.0,
                                w,
                                z[0],
                                z[1],
                                0.0,
                                1.0,
                            ],
                        }
                    })
                    .collect();
                for forwards in [true, false] {
                    let lp: Vec<(&NurbsCurve, bool)> = if forwards {
                        sides.iter().map(|s| (s, true)).collect()
                    } else {
                        sides.iter().rev().map(|s| (s, false)).collect()
                    };
                    tried += 1;
                    let Some(positive) = bezier_hull_area_sign(&lp) else {
                        continue;
                    };
                    decided += 1;
                    match loop_area_sign(&k, &lp).unwrap() {
                        LoopAreaSign::Positive(_) => assert!(positive, "{bulge} {w}"),
                        LoopAreaSign::Negative(_) => assert!(!positive, "{bulge} {w}"),
                        LoopAreaSign::Undecided(a) => {
                            panic!("decided where the certificate is not: {bulge} {w} {a:?}")
                        }
                    }
                }
            }
        }
        assert!(decided > 0 && decided < tried, "{decided} of {tried}");
    }

    /// A square decides positive counter-clockwise and negative clockwise, its enclosure
    /// holding +-16, the same far from the origin.
    #[test]
    fn a_square_decides_both_ways() {
        let k = Kernel::default();
        for o in [0.0, 1e6] {
            let c = [[o, o], [o + 4.0, o], [o + 4.0, o + 4.0], [o, o + 4.0]];
            let sides: Vec<NurbsCurve> = (0..4).map(|i| segment(c[i], c[(i + 1) % 4])).collect();
            let ccw: Vec<(&NurbsCurve, bool)> = sides.iter().map(|s| (s, true)).collect();
            match loop_area_sign(&k, &ccw).unwrap() {
                LoopAreaSign::Positive(a) => assert!(holds(&a, 16.0), "{a:?}"),
                other => panic!("{other:?}"),
            }
            let cw: Vec<(&NurbsCurve, bool)> = sides.iter().rev().map(|s| (s, false)).collect();
            match loop_area_sign(&k, &cw).unwrap() {
                LoopAreaSign::Negative(a) => assert!(holds(&a, -16.0), "{a:?}"),
                other => panic!("{other:?}"),
            }
        }
    }

    /// The quarter annulus between radii 1e4 and 1e4 + 1e-3 about the origin (area
    /// `pi/4 ((r + t)^2 - r^2)` = 15.708, its box 1e8): positive, its enclosure holding the
    /// closed form; the same loop reversed is negative.
    #[test]
    fn a_far_thin_quarter_annulus_decides_around_its_closed_form() {
        let k = Kernel::default();
        let (r, t) = (1e4, 1e-3);
        let area = std::f64::consts::FRAC_PI_4 * ((r + t) * (r + t) - r * r);
        let outer = quarter_arc(0.0, 0.0, r + t);
        let inner = quarter_arc(0.0, 0.0, r);
        let bottom = segment([r, 0.0], [r + t, 0.0]);
        let left = segment([0.0, r + t], [0.0, r]);
        let ccw = [
            (&bottom, true),
            (&outer, true),
            (&left, true),
            (&inner, false),
        ];
        match loop_area_sign(&k, &ccw).unwrap() {
            LoopAreaSign::Positive(a) => {
                assert!(holds(&a, area), "{a:?} misses {area}");
                assert!(a.cells < 200, "{a:?}");
            }
            other => panic!("{other:?}"),
        }
        let cw = [
            (&inner, true),
            (&left, false),
            (&outer, false),
            (&bottom, false),
        ];
        match loop_area_sign(&k, &cw).unwrap() {
            LoopAreaSign::Negative(a) => assert!(holds(&a, -area), "{a:?} misses {}", -area),
            other => panic!("{other:?}"),
        }
    }

    /// A circle of radius 3 far from the origin, as four quarter arcs and as one curve of
    /// four arcs (double interior knots), decides from its chords and arcs' triangles with no
    /// cell, its enclosure holding `9 pi`, either way round; a polyline square too.
    #[test]
    fn a_circle_of_conic_arcs_decides_with_no_cell() {
        let k = Kernel::default();
        let (cx, cy, r) = (1e3, -2e3, 3.0);
        let area = std::f64::consts::PI * r * r;
        let w = std::f64::consts::FRAC_1_SQRT_2;
        // the quarter arcs from angle 0 round to 360, each turned a quarter from the last
        let corners = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)];
        let arc = |q: usize| {
            let (ax, ay) = corners[q];
            let (bx, by) = corners[(q + 1) % 4];
            NurbsCurve {
                p: 2,
                n: 3,
                u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                pw: vec![
                    cx + r * ax,
                    cy + r * ay,
                    0.0,
                    1.0,
                    (cx + r * (ax + bx)) * w,
                    (cy + r * (ay + by)) * w,
                    0.0,
                    w,
                    cx + r * bx,
                    cy + r * by,
                    0.0,
                    1.0,
                ],
            }
        };
        let arcs: Vec<NurbsCurve> = (0..4).map(arc).collect();
        let mut pw = Vec::new();
        for (q, a) in arcs.iter().enumerate() {
            pw.extend_from_slice(&a.pw[if q == 0 { 0 } else { 4 }..]);
        }
        let whole = NurbsCurve {
            p: 2,
            n: 9,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            pw,
        };
        let ccw: Vec<(&NurbsCurve, bool)> = arcs.iter().map(|a| (a, true)).collect();
        let cw: Vec<(&NurbsCurve, bool)> = arcs.iter().rev().map(|a| (a, false)).collect();
        for (lp, sign) in [
            (ccw, 1.0),
            (cw, -1.0),
            (vec![(&whole, true)], 1.0),
            (vec![(&whole, false)], -1.0),
        ] {
            match area_sign(&k, &lp, &[]).unwrap() {
                LoopAreaSign::Positive(a) if sign > 0.0 => {
                    assert!(holds(&a, area) && a.cells == 0, "{a:?}");
                }
                LoopAreaSign::Negative(a) if sign < 0.0 => {
                    assert!(holds(&a, -area) && a.cells == 0, "{a:?}");
                }
                other => panic!("{other:?}"),
            }
        }
        // a knot of multiplicity one in an arc chain is left to the cells
        let mut single = whole.clone();
        single.u = vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.5, 3.0, 3.0, 4.0, 4.0, 4.0];
        let x0 = Ivl::from(0.0);
        let zero = Ivl::from(0.0);
        assert!(chords_and_bulges(&[(&single, true)], &|_| (zero, zero), x0).is_none());
    }

    /// Loops of area 0 never decide: a curve and its way back, and a figure of eight of two
    /// equal squares of opposite sense. Their enclosures hold 0.
    #[test]
    fn a_loop_of_zero_area_stays_undecided() {
        let k = Kernel::default();
        let arc = quarter_arc(1e4, 0.0, 3.0);
        match loop_area_sign(&k, &[(&arc, true), (&arc, false)]).unwrap() {
            LoopAreaSign::Undecided(a) => assert!(holds(&a, 0.0), "{a:?}"),
            other => panic!("{other:?}"),
        }
        let c = [
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [2.0, 2.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [0.0, 1.0],
        ];
        let sides: Vec<NurbsCurve> = (0..8).map(|i| segment(c[i], c[(i + 1) % 8])).collect();
        let eight: Vec<(&NurbsCurve, bool)> = sides.iter().map(|s| (s, true)).collect();
        match loop_area_sign(&k, &eight).unwrap() {
            LoopAreaSign::Undecided(a) => assert!(holds(&a, 0.0), "{a:?}"),
            other => panic!("{other:?}"),
        }
    }

    /// The loops of one face: a ring of radii 3 and 3 - 1e-6 (its circles' areas 19 mm^2 apart by
    /// 2e-5 mm^2) with a hole of radius 1 and a slit. Each area's enclosure holds the circle's (its
    /// control points are the circle's to rounding), its sign is the one [`loop_area_sign`]
    /// certifies, the slit has none, and the outer circle is the largest wherever it stands, the
    /// inner one's parameter crowded fifty times towards its arcs' ends. Two
    /// circles of one size are not told apart, and stop at [`RESOLVED`], not at the budget.
    #[test]
    fn the_loops_of_a_face_are_told_apart() {
        let k = Kernel::default();
        let pi = std::f64::consts::PI;
        let (big, mut near, hole) = (circle(3.0, 4), circle(3.0 - 1e-6, 4), circle(1.0, 4));
        // the same circle: each arc's weights scaled by 1, 50 and 2500, on from the last arc's
        let mut scale = 1.0;
        for point in near.pw.chunks_exact_mut(4) {
            for x in point {
                *x *= scale;
            }
            scale *= 50.0;
        }
        let (outer, inner, small) = ([(&big, true)], [(&near, false)], [(&hole, false)]);
        let slit = [(&big, true), (&big, false)];
        let at = |curves| AreaLoop { curves, slack: 0.0 };
        let mut loops = vec![
            at(&outer[..]),
            at(&inner[..]),
            at(&small[..]),
            at(&slit[..]),
        ];
        for turn in 0..4 {
            let areas = loop_areas(&k, &loops).unwrap();
            assert_eq!(largest_loop(&areas), Some((4 - turn) % 4), "{areas:?}");
            for (l, a) in loops.iter().zip(&areas) {
                let sign = match loop_area_sign(&k, l.curves).unwrap() {
                    LoopAreaSign::Positive(_) => Some(false),
                    LoopAreaSign::Negative(_) => Some(true),
                    LoopAreaSign::Undecided(_) => None,
                };
                assert_eq!(a.clockwise(), sign, "{a:?}");
            }
            let place = |i: usize| areas[(i + 4 - turn) % 4];
            for (i, area) in [
                (0, 9.0 * pi),
                (1, -pi * (3.0 - 1e-6) * (3.0 - 1e-6)),
                (2, -pi),
                (3, 0.0),
            ] {
                let a = place(i);
                assert!(
                    a.lo - 1e-13 <= area && area <= a.hi + 1e-13,
                    "loop {i}: {a:?} against {area}"
                );
            }
            loops.rotate_left(1);
        }
        let same = loop_areas(&k, &[at(&outer), at(&outer)]).unwrap();
        assert_eq!(largest_loop(&same), None);
        assert!(same.iter().all(|a| a.cells < CELL_BUDGET / 8), "{same:?}");
        assert_eq!(largest_loop(&same[..1]), Some(0), "a loop alone");
        assert_eq!(largest_loop(&[]), None, "no loops");
    }

    /// A slack is part of the enclosure: a unit square whose area is known to within 0.25 still
    /// runs counter-clockwise and still encloses more than one of 0.5 known exactly, but not
    /// certainly more than one of 0.8; known to within 1 it says nothing of its way, and no cell
    /// is cut for it.
    #[test]
    fn a_slack_widens_the_enclosure() {
        let k = Kernel::default();
        let square = |side: f64| {
            let c = [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]];
            (0..4)
                .map(|i| segment(c[i], c[(i + 1) % 4]))
                .collect::<Vec<_>>()
        };
        let sides = [square(1.0), square(0.5_f64.sqrt()), square(0.8_f64.sqrt())];
        let uses = sides
            .each_ref()
            .map(|s| s.iter().map(|c| (c, true)).collect::<Vec<_>>());
        let areas = |of: usize, slack: f64| {
            let loops = [(0, slack), (of, 0.0)].map(|(i, slack)| AreaLoop {
                curves: &uses[i],
                slack,
            });
            loop_areas(&k, &loops).unwrap()
        };
        let half = areas(1, 0.25);
        assert!(
            half[0].lo <= 0.75 && 1.25 <= half[0].hi && half[0].lo > 0.7499,
            "{half:?}"
        );
        assert_eq!(half[0].clockwise(), Some(false));
        assert_eq!(largest_loop(&half), Some(0));
        assert_eq!(largest_loop(&areas(2, 0.25)), None);
        let unknown = areas(1, 1.0)[0];
        assert_eq!(unknown.clockwise(), None);
        assert!(unknown.cells <= 4, "{unknown:?}");
        for slack in [-1.0, f64::NAN, f64::INFINITY] {
            let one = [AreaLoop {
                curves: &uses[0],
                slack,
            }];
            assert!(loop_areas(&k, &one).is_err(), "a slack of {slack}");
        }
    }

    /// A NaN in a curve decides nothing.
    #[test]
    fn a_nan_point_decides_nothing() {
        let k = Kernel::default();
        let a = segment([0.0, 0.0], [1.0, 0.0]);
        let b = segment([1.0, 0.0], [f64::NAN, 1.0]);
        let c = segment([f64::NAN, 1.0], [0.0, 0.0]);
        let r = loop_area_sign(&k, &[(&a, true), (&b, true), (&c, true)]).unwrap();
        assert!(matches!(r, LoopAreaSign::Undecided(_)), "{r:?}");
    }
    /// A unit square on a strip of period 1 written with its top side at its other copy
    /// (`x` 1 lower) decides as the square, its enclosure holding 1, once the top is
    /// shifted back by one period; written with its left side one period up in `y` and
    /// shifted back, likewise. No shifts give exactly [`loop_area_sign`].
    #[test]
    fn a_lifted_square_decides_as_the_square() {
        let k = Kernel::default();
        let sides = [
            segment([0.0, 0.0], [1.0, 0.0]),
            segment([1.0, 0.0], [1.0, 1.0]),
            segment([0.0, 1.0], [-1.0, 1.0]),
            segment([0.0, 1.0], [0.0, 0.0]),
        ];
        let lp: Vec<(&NurbsCurve, bool)> = sides.iter().map(|c| (c, true)).collect();
        let (o, one) = (Ivl::from(0.0), Ivl::from(1.0));
        let shifts = [(o, o), (o, o), (one, o), (o, o)];
        let LoopAreaSign::Positive(a) = lifted_loop_area_sign(&k, &lp, &shifts).unwrap() else {
            panic!("the lifted square is counter-clockwise");
        };
        assert!(holds(&a, 1.0), "{a:?}");
        // no shifts: the same as loop_area_sign
        assert_eq!(
            lifted_loop_area_sign(&k, &lp, &[]).unwrap(),
            loop_area_sign(&k, &lp).unwrap()
        );
        // the square with its left side written one period up in y
        let top = segment([1.0, 1.0], [0.0, 1.0]);
        let left_up = segment([0.0, 2.0], [0.0, 1.0]);
        let lp: Vec<(&NurbsCurve, bool)> = [&sides[0], &sides[1], &top, &left_up]
            .into_iter()
            .map(|c| (c, true))
            .collect();
        let shifts = [(o, o), (o, o), (o, o), (o, Ivl::new(-1.0, -1.0))];
        let LoopAreaSign::Positive(a) = lifted_loop_area_sign(&k, &lp, &shifts).unwrap() else {
            panic!("the square shifted in y is counter-clockwise");
        };
        assert!(holds(&a, 1.0), "{a:?}");
    }

    /// The lifted form never meets the memo: a unit square written with its right side two
    /// periods left (`x` 2 lower) is, unshifted, the clockwise loop (0,0) (1,0) (-1,0)
    /// (-1,1) (1,1) (0,1) of area -1, and shifted back by 2 the square of area 1. With the
    /// memo on, either call first, each gives its own answer and the lifted one keeps nothing.
    #[test]
    fn a_lifted_loop_is_not_answered_from_the_memo() {
        let sides = [
            segment([0.0, 0.0], [1.0, 0.0]),
            segment([-1.0, 0.0], [-1.0, 1.0]),
            segment([1.0, 1.0], [0.0, 1.0]),
            segment([0.0, 1.0], [0.0, 0.0]),
        ];
        let lp: Vec<(&NurbsCurve, bool)> = sides.iter().map(|c| (c, true)).collect();
        let o = Ivl::from(0.0);
        let shifts = [(o, o), (Ivl::from(2.0), o), (o, o), (o, o)];
        for unshifted_first in [true, false] {
            let k = Kernel {
                memoize_curve_caches: true,
                ..Kernel::default()
            };
            let (plain, lifted) = if unshifted_first {
                let plain = loop_area_sign(&k, &lp).unwrap();
                (plain, lifted_loop_area_sign(&k, &lp, &shifts).unwrap())
            } else {
                let lifted = lifted_loop_area_sign(&k, &lp, &shifts).unwrap();
                (loop_area_sign(&k, &lp).unwrap(), lifted)
            };
            let LoopAreaSign::Negative(a) = plain else {
                panic!("unshifted, the loop is clockwise: {plain:?}");
            };
            assert!(holds(&a, -1.0), "{a:?}");
            let LoopAreaSign::Positive(a) = lifted else {
                panic!("lifted, the loop is the square: {lifted:?}");
            };
            assert!(holds(&a, 1.0), "{a:?}");
            assert_eq!(
                k.loop_area_memo.borrow().len(),
                1,
                "only the unshifted loop is kept"
            );
            assert_eq!(loop_area_sign(&k, &lp).unwrap(), plain);
        }
    }

    /// The kernel's memo answers a loop it certified before with the certificate itself, to
    /// the bit (the enclosure and its cell count too): a positive, a negative and an
    /// undecided loop, each certified with the memo off, then twice with it on. A loop and
    /// its reverse are two entries; with the memo off nothing is kept.
    #[test]
    fn a_remembered_loop_area_is_the_certificate() {
        let (r, t) = (1e4, 1e-3);
        let outer = quarter_arc(0.0, 0.0, r + t);
        let inner = quarter_arc(0.0, 0.0, r);
        let bottom = segment([r, 0.0], [r + t, 0.0]);
        let left = segment([0.0, r + t], [0.0, r]);
        let arc = quarter_arc(1e4, 0.0, 3.0);
        let loops: [Vec<(&NurbsCurve, bool)>; 3] = [
            vec![
                (&bottom, true),
                (&outer, true),
                (&left, true),
                (&inner, false),
            ],
            vec![
                (&inner, true),
                (&left, false),
                (&outer, false),
                (&bottom, false),
            ],
            vec![(&arc, true), (&arc, false)],
        ];
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let on = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        for (i, lp) in loops.iter().enumerate() {
            let fresh = format!("{:?}", loop_area_sign(&off, lp).unwrap());
            let first = format!("{:?}", loop_area_sign(&on, lp).unwrap());
            assert_eq!(on.loop_area_memo.borrow().len(), i + 1);
            let again = format!("{:?}", loop_area_sign(&on, lp).unwrap());
            assert_eq!(
                on.loop_area_memo.borrow().len(),
                i + 1,
                "a hit adds nothing"
            );
            assert_eq!(first, fresh);
            assert_eq!(again, fresh);
        }
        assert!(off.loop_area_memo.borrow().is_empty());
        assert!(matches!(
            loop_area_sign(&on, &loops[2]).unwrap(),
            LoopAreaSign::Undecided(_)
        ));
    }

    /// A kernel sharing another's memos (`Kernel::share_memos`) answers a loop the other
    /// certified with the other's certificate, to the bit, and adds no entry; a kernel of its
    /// own keeps nothing of it.
    #[test]
    fn a_loop_area_another_kernel_certified_is_the_certificate() {
        let (r, t) = (1e4, 1e-3);
        let outer = quarter_arc(0.0, 0.0, r + t);
        let inner = quarter_arc(0.0, 0.0, r);
        let bottom = segment([r, 0.0], [r + t, 0.0]);
        let left = segment([0.0, r + t], [0.0, r]);
        let lp = vec![
            (&bottom, true),
            (&outer, true),
            (&left, true),
            (&inner, false),
        ];
        let off = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let first = Kernel::default();
        let mut second = Kernel::default();
        second.share_memos(&first.shared_memos());
        let fresh = format!("{:?}", loop_area_sign(&off, &lp).unwrap());
        assert_eq!(format!("{:?}", loop_area_sign(&first, &lp).unwrap()), fresh);
        assert_eq!(
            second.loop_area_memo.borrow().len(),
            1,
            "the first kernel's entry"
        );
        assert_eq!(
            format!("{:?}", loop_area_sign(&second, &lp).unwrap()),
            fresh
        );
        assert_eq!(first.loop_area_memo.borrow().len(), 1, "a hit adds nothing");
        assert!(Kernel::default().loop_area_memo.borrow().is_empty());
    }
}
