//! Proved bounds of polynomials and splines over whole boxes and intervals, for certificates
//! that must hold everywhere rather than at samples (the swept volume's, [`super::swept_volume`]).
//!
//! Everything is computed in rounded intervals ([`Ivl`]): a returned range holds the true one.
//!
//! - [`Tensor`]: a polynomial in two variables in Bernstein form over `[0, 1]²`. Its range lies
//!   in the hull of its coefficients, and restricting it to a smaller box tightens that hull
//!   quadratically with the box's size.
//! - [`Quick`]: the same in doubles with one bound of their error, for many boxes.
//! - [`Net2`]: a plane curve's Bézier piece (a trim in a face's parameters), with its point and
//!   first two derivatives over a part of it.
//! - [`above_chord`]: a function known at the two ends of an interval, and its second derivative
//!   bounded over it, is at least the smaller end less `h² / 8` times that bound. It proves a value
//!   that is itself near a tolerance without steps the size of the tolerance.
//! - [`patches`]: the rational Bézier patches of a spline surface.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.
//!
//! References: [1] G. Farin, *Curves and Surfaces for CAGD*, 5th ed. (2002): the convex hull
//! property, blossoms, products of Bernstein polynomials; [2] L. Piegl, W. Tiller, *The NURBS
//! Book*, 2nd ed. (1997), A5.6.

use super::canal::{bezier_pieces, H};
use crate::blend::fillet_section::interval::Ivl;
use crate::eval::geometry::{Curve2, Surface};

/// The largest degree along one parameter a surface may have here: its products' binomials
/// are then exact doubles.
pub const MOST_DEGREE: usize = 9;

fn ivl(x: f64) -> Ivl {
    Ivl::from(x)
}

/// Whether `x` holds no zero.
#[must_use]
pub fn one_signed(x: Ivl) -> bool {
    x.mig() > 0.0
}

/// `C(n, k)`, exact while it is below 2^53.
pub(crate) fn binomial(n: usize, k: usize) -> f64 {
    let k = k.min(n - k.min(n));
    (1..=k).fold(1.0, |c, i| (c * (n + 1 - i) as f64 / i as f64).round())
}

/// `a (1 - t) + b t`.
fn lerp(a: Ivl, b: Ivl, t: f64) -> Ivl {
    a * (ivl(1.0) - ivl(t)) + b * ivl(t)
}

/// The Bernstein coefficients over `[a, b]` of the polynomial with coefficients `c` over
/// `[0, 1]` (any real `a`, `b`: past `[0, 1]` it is the polynomial's own continuation), by its
/// blossom: the `k`-th is the blossom at `b` taken `k` times and `a` the rest.
fn restrict(c: &[Ivl], [a, b]: [f64; 2]) -> Vec<Ivl> {
    let step = |level: &[Ivl], t: f64| -> Vec<Ivl> {
        level
            .iter()
            .zip(level.iter().skip(1))
            .map(|(p, q)| lerp(*p, *q, t))
            .collect()
    };
    let mut out = Vec::new();
    // `at_a`: the blossom's levels with `a` taken 0, 1, 2 … times
    let mut at_a = vec![c.to_vec()];
    while let Some(last) = at_a.last().filter(|l| l.len() > 1) {
        let next = step(last, a);
        at_a.push(next);
    }
    for level in at_a.iter().rev() {
        let mut l = level.clone();
        while l.len() > 1 {
            l = step(&l, b);
        }
        out.extend(l);
    }
    out
}

fn hull(c: impl IntoIterator<Item = Ivl>) -> Ivl {
    c.into_iter().reduce(Ivl::hull).unwrap_or(Ivl::whole())
}

/// A polynomial of degree `p` along u and `q` along v in Bernstein form over `[0, 1]²`.
#[derive(Clone, Debug)]
pub struct Tensor {
    /// The coefficients, a row along v for each index along u (every row as long).
    rows: Vec<Vec<Ivl>>,
}

impl Tensor {
    /// The polynomial with coefficients `rows` (a row along v for each index along u); `None`
    /// for no coefficient or rows of different lengths.
    #[must_use]
    pub fn new(rows: Vec<Vec<Ivl>>) -> Option<Self> {
        let n = rows.first()?.len();
        (n > 0 && rows.iter().all(|r| r.len() == n)).then_some(Self { rows })
    }

    /// The degrees along u and v.
    fn degrees(&self) -> [usize; 2] {
        let q = self.rows.first().map_or(0, |r| r.len().saturating_sub(1));
        [self.rows.len().saturating_sub(1), q]
    }

    fn combine(&self, o: &Self, f: impl Fn(Ivl, Ivl) -> Ivl) -> Option<Self> {
        (self.degrees() == o.degrees()).then(|| Self {
            rows: self
                .rows
                .iter()
                .zip(&o.rows)
                .map(|(a, b)| a.iter().zip(b).map(|(x, y)| f(*x, *y)).collect())
                .collect(),
        })
    }

    /// The sum; `None` for polynomials of different degrees.
    #[must_use]
    pub fn plus(&self, o: &Self) -> Option<Self> {
        self.combine(o, |a, b| a + b)
    }

    /// The difference; `None` for polynomials of different degrees.
    #[must_use]
    pub fn minus(&self, o: &Self) -> Option<Self> {
        self.combine(o, |a, b| a - b)
    }

    /// The polynomial times `s`.
    #[must_use]
    pub fn times(&self, s: f64) -> Self {
        Self {
            rows: self
                .rows
                .iter()
                .map(|r| r.iter().map(|x| *x * ivl(s)).collect())
                .collect(),
        }
    }

    /// The product [1]: its coefficient `(k, l)` is the sum over `i + i' = k`, `j + j' = l` of
    /// the factors' coefficients, weighed by `C(p, i) C(p', i') / C(p + p', k)` and the same
    /// along v.
    #[must_use]
    pub fn product(&self, o: &Self) -> Self {
        let ([p, q], [r, s]) = (self.degrees(), o.degrees());
        let scaled = |t: &Self, [p, q]: [usize; 2]| -> Vec<Vec<Ivl>> {
            t.rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    row.iter()
                        .enumerate()
                        .map(|(j, x)| *x * ivl(binomial(p, i) * binomial(q, j)))
                        .collect()
                })
                .collect()
        };
        let (a, b) = (scaled(self, [p, q]), scaled(o, [r, s]));
        let mut rows = vec![vec![ivl(0.0); q + s + 1]; p + r + 1];
        for (i, ra) in a.iter().enumerate() {
            for (k, rb) in b.iter().enumerate() {
                let Some(row) = rows.get_mut(i + k) else {
                    continue;
                };
                for (j, x) in ra.iter().enumerate() {
                    for (slot, y) in row.iter_mut().skip(j).zip(rb) {
                        *slot = *slot + *x * *y;
                    }
                }
            }
        }
        for (k, row) in rows.iter_mut().enumerate() {
            for (l, x) in row.iter_mut().enumerate() {
                *x = *x / ivl(binomial(p + r, k) * binomial(q + s, l));
            }
        }
        Self { rows }
    }

    /// The derivative along u.
    #[must_use]
    pub fn du(&self) -> Self {
        let [p, q] = self.degrees();
        if p == 0 {
            return Self {
                rows: vec![vec![ivl(0.0); q + 1]],
            };
        }
        Self {
            rows: self
                .rows
                .iter()
                .zip(self.rows.iter().skip(1))
                .map(|(a, b)| {
                    a.iter()
                        .zip(b)
                        .map(|(x, y)| (*y - *x) * ivl(p as f64))
                        .collect()
                })
                .collect(),
        }
    }

    /// The derivative along v.
    #[must_use]
    pub fn dv(&self) -> Self {
        let [_, q] = self.degrees();
        Self {
            rows: self
                .rows
                .iter()
                .map(|r| {
                    if q == 0 {
                        return vec![ivl(0.0)];
                    }
                    r.iter()
                        .zip(r.iter().skip(1))
                        .map(|(x, y)| (*y - *x) * ivl(q as f64))
                        .collect()
                })
                .collect(),
        }
    }

    /// The same polynomial over the box `[[u0, u1], [v0, v1]]` (which may reach past
    /// `[0, 1]²`, or be a line or a point), in Bernstein form over that box.
    #[must_use]
    pub fn over(&self, [u, v]: [[f64; 2]; 2]) -> Self {
        let across: Vec<Vec<Ivl>> = self.rows.iter().map(|r| restrict(r, v)).collect();
        let [p, q] = self.degrees();
        let mut rows = vec![Vec::new(); p + 1];
        for j in 0..=q {
            let column: Vec<Ivl> = across.iter().filter_map(|r| r.get(j).copied()).collect();
            for (row, x) in rows.iter_mut().zip(restrict(&column, u)) {
                row.push(x);
            }
        }
        Self { rows }
    }

    /// Its coefficients, row by row.
    pub fn coefficients(&self) -> impl Iterator<Item = Ivl> + '_ {
        self.rows.iter().flatten().copied()
    }

    /// An interval holding every value over the polynomial's box.
    #[must_use]
    pub fn range(&self) -> Ivl {
        hull(self.rows.iter().flatten().copied())
    }

    /// The largest magnitude of its coefficients.
    #[must_use]
    pub fn size(&self) -> f64 {
        self.range().mag()
    }

    /// The largest magnitude of its coefficients along the side `side` (u = 0, u = 1, v = 0,
    /// v = 1).
    #[must_use]
    pub fn side_size(&self, side: usize) -> f64 {
        let row = |r: Option<&Vec<Ivl>>| r.map_or(f64::INFINITY, |r| hull(r.iter().copied()).mag());
        match side {
            0 => row(self.rows.first()),
            1 => row(self.rows.last()),
            2 => hull(self.rows.iter().filter_map(|r| r.first().copied())).mag(),
            _ => hull(self.rows.iter().filter_map(|r| r.last().copied())).mag(),
        }
    }

    /// The polynomial divided by the distance (in its own parameter) from the side `side` it
    /// vanishes on, its coefficients there taken as nought: with `B_i^n` the Bernstein
    /// polynomials, `B_{i+1}^n(t) = t · n / (i + 1) · B_i^{n-1}(t)`. `None` for a polynomial
    /// constant across that side.
    #[must_use]
    pub fn without_side(&self, side: usize) -> Option<Self> {
        // coefficients running away from the side: drop the first, weigh the rest
        let divided = |c: &[Ivl]| -> Vec<Ivl> {
            let n = c.len().saturating_sub(1) as f64;
            c.iter()
                .skip(1)
                .enumerate()
                .map(|(i, x)| *x * (ivl(n) / ivl((i + 1) as f64)))
                .collect()
        };
        let [p, q] = self.degrees();
        let rows = if side < 2 {
            if p == 0 {
                return None;
            }
            let mut rows = self.rows.clone();
            if side == 1 {
                rows.reverse();
            }
            let n = ivl(p as f64);
            let mut out: Vec<Vec<Ivl>> = rows
                .iter()
                .skip(1)
                .enumerate()
                .map(|(i, r)| {
                    let w = n / ivl((i + 1) as f64);
                    r.iter().map(|x| *x * w).collect()
                })
                .collect();
            if side == 1 {
                out.reverse();
            }
            out
        } else {
            if q == 0 {
                return None;
            }
            self.rows
                .iter()
                .map(|r| {
                    let mut r = r.clone();
                    if side == 3 {
                        r.reverse();
                    }
                    let mut out = divided(&r);
                    if side == 3 {
                        out.reverse();
                    }
                    out
                })
                .collect()
        };
        Self::new(rows)
    }
}

/// A polynomial as [`Tensor`], its coefficients doubles with one bound of their error: for taking
/// it over many small boxes.
#[derive(Clone, Debug)]
pub struct Quick {
    /// The coefficients, as [`Tensor`]'s.
    rows: Vec<Vec<f64>>,
    /// How far each may be from the true one.
    error: f64,
}

/// How far past `[0, 1]` a box [`Quick::over`] takes may reach.
const REACH: f64 = 0.01;

/// De Casteljau's steps on `c` at `t`, in place: each neighbouring pair mixed, the mix kept at
/// the pair's first (`first`: the polynomial from `t` to 1), or at its second (from 0 to `t`).
fn cut<T>(c: &mut [T], t: f64, first: bool, mix: impl Fn(&mut T, &mut T, f64, bool)) {
    let mut left = c.len();
    while left > 1 {
        if first {
            let mut it = c.iter_mut().take(left);
            let mut last = it.next();
            for x in it {
                if let Some(l) = last {
                    mix(l, x, t, true);
                }
                last = Some(x);
            }
        } else {
            let mut it = c.iter_mut().rev().take(left);
            let mut last = it.next();
            for x in it {
                if let Some(l) = last {
                    mix(x, l, t, false);
                }
                last = Some(x);
            }
        }
        left -= 1;
    }
}

/// `c` (over `[0, 1]`) made its polynomial over `[a, b]`, in place: cut at one end and then at
/// the other, the end nearer its own first, so neither share is divided by a small number.
fn cut_both<T>(c: &mut [T], [a, b]: [f64; 2], mix: impl Fn(&mut T, &mut T, f64, bool) + Copy) {
    if a <= 0.5 {
        if a != 0.0 {
            cut(c, a, true, mix);
        }
        let t = (b - a) / (1.0 - a);
        if t != 1.0 {
            cut(c, t, false, mix);
        }
    } else {
        if b != 1.0 {
            cut(c, b, false, mix);
        }
        let t = a / b;
        cut(c, t, true, mix);
    }
}

impl Quick {
    /// `t`, each coefficient its interval's middle.
    #[must_use]
    pub fn of(t: &Tensor) -> Self {
        let mut error: f64 = 0.0;
        let rows = t
            .rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|x| {
                        let m = x.mid();
                        error = error.max((x.hi - m).max(m - x.lo));
                        m
                    })
                    .collect()
            })
            .collect();
        Self {
            rows,
            error: error * (1.0 + 4.0 * f64::EPSILON),
        }
    }

    /// The polynomial over the box `b`, as [`Tensor::over`]; `None` for a box that reaches more
    /// than a hundredth past `[0, 1]²` or is not finite.
    ///
    /// Each cut takes at most as many steps as the degree, each step a mean of two coefficients
    /// weighed `1 - t` and `t`, `t` within `[-r, 1 + r]` (`r` a little over [`REACH`]): it multiplies
    /// an error by at most `1 + 2 r`, and adds at most `6 u` of the largest coefficient for its own
    /// rounding and that of `t` (`u` the unit roundoff).
    #[must_use]
    pub fn over(&self, b: [[f64; 2]; 2]) -> Option<Self> {
        let [u, v] = b;
        let within = |[lo, hi]: [f64; 2]| lo >= -REACH && lo <= hi && hi <= 1.0 + REACH;
        if !within(u) || !within(v) {
            return None;
        }
        let mut rows = self.rows.clone();
        let size = rows.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
        let number = |lo: f64, hi: f64, t: f64| lo * (1.0 - t) + hi * t;
        for r in &mut rows {
            cut_both(r, v, |x: &mut f64, y: &mut f64, t, first| {
                let m = number(*x, *y, t);
                if first {
                    *x = m;
                } else {
                    *y = m;
                }
            });
        }
        cut_both(
            &mut rows,
            u,
            |x: &mut Vec<f64>, y: &mut Vec<f64>, t, first| {
                for (p, q) in x.iter_mut().zip(y.iter_mut()) {
                    let m = number(*p, *q, t);
                    if first {
                        *p = m;
                    } else {
                        *q = m;
                    }
                }
            },
        );
        let steps = 2 * (rows.len() + rows.first().map_or(0, Vec::len));
        let grown = (0..steps).fold(1.0, |g, _| g * (1.0 + 2.5 * REACH));
        let error = (self.error + steps as f64 * 4.0 * f64::EPSILON * size) * grown;
        Some(Self { rows, error })
    }

    /// An interval holding every value over the polynomial's box.
    #[must_use]
    pub fn range(&self) -> Ivl {
        let (lo, hi) = self
            .rows
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(*x), hi.max(*x))
            });
        Ivl::checked(lo - self.error, hi + self.error)
    }

    /// The range over `b` ([`Quick::over`]); the whole line for a box it does not take.
    #[must_use]
    pub fn range_over(&self, b: [[f64; 2]; 2]) -> Ivl {
        self.over(b).map_or(Ivl::whole(), |t| t.range())
    }

    /// The range of its derivative along u, or along v.
    #[must_use]
    pub fn slope(&self, along_v: bool) -> Ivl {
        let wide = |lo: f64, hi: f64, n: usize| {
            let e = 2.0 * self.error;
            Ivl::checked(lo - e, hi + e) * ivl(n as f64)
        };
        let over = |d: &mut dyn Iterator<Item = f64>| {
            d.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                (lo.min(x), hi.max(x))
            })
        };
        let n = if along_v {
            self.rows.first().map_or(0, Vec::len)
        } else {
            self.rows.len()
        }
        .saturating_sub(1);
        if n == 0 {
            return ivl(0.0);
        }
        let (lo, hi) = if along_v {
            over(
                &mut self
                    .rows
                    .iter()
                    .flat_map(|r| r.iter().zip(r.iter().skip(1)).map(|(a, b)| b - a)),
            )
        } else {
            over(
                &mut self
                    .rows
                    .iter()
                    .zip(self.rows.iter().skip(1))
                    .flat_map(|(r, s)| r.iter().zip(s).map(|(a, b)| b - a)),
            )
        };
        wide(lo, hi, n)
    }
}

/// One rational Bézier patch of a spline surface: the box of the surface's parameters it covers,
/// and its homogeneous coordinates `[x w, y w, z w, w]` over that box brought to `[0, 1]²`.
#[derive(Clone, Debug)]
pub struct Patch {
    /// `[[u0, u1], [v0, v1]]` in the surface's parameters.
    pub domain: [[f64; 2]; 2],
    /// `x w`, `y w`, `z w` and `w`.
    pub h: [Tensor; 4],
}

/// The rational Bézier patches of `surface`, by knot insertion along v and then u [2]. `None`
/// for a surface that is not a spline with clamped knots, one of a degree over
/// [`MOST_DEGREE`], or one whose weights are not all positive.
#[must_use]
pub fn patches(surface: &Surface) -> Option<Vec<Patch>> {
    let (u_knots, v_knots, net): (_, _, Vec<Vec<H>>) = match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (
            u_knots,
            v_knots,
            points
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|&[x, y, z]| [ivl(x), ivl(y), ivl(z), ivl(1.0)])
                        .collect()
                })
                .collect(),
        ),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (
            u_knots,
            v_knots,
            homogeneous
                .iter()
                .map(|r| r.iter().map(|h| h.map(ivl)).collect())
                .collect(),
        ),
        _ => return None,
    };
    let columns = net.first()?.len();
    let p = u_knots.len().checked_sub(net.len() + 1)?;
    let q = v_knots.len().checked_sub(columns + 1)?;
    if p == 0 || q == 0 || p > MOST_DEGREE || q > MOST_DEGREE {
        return None;
    }
    // each row of the net into its pieces along v
    let along_v = net
        .iter()
        .map(|r| bezier_pieces(q, v_knots, r))
        .collect::<Option<Vec<_>>>()?;
    let mut out = Vec::new();
    for (k, (v, _)) in along_v.first()?.iter().enumerate() {
        // the pieces' columns into their pieces along u
        let strip = along_v
            .iter()
            .map(|pieces| pieces.get(k).map(|(_, r)| r))
            .collect::<Option<Vec<_>>>()?;
        let along_u = (0..=q)
            .map(|j| {
                let column = strip
                    .iter()
                    .map(|r| r.get(j).copied())
                    .collect::<Option<Vec<H>>>()?;
                bezier_pieces(p, u_knots, &column)
            })
            .collect::<Option<Vec<_>>>()?;
        for (l, (u, _)) in along_u.first()?.iter().enumerate() {
            let coordinate = |pick: fn(H) -> Ivl| -> Option<Tensor> {
                let rows = (0..=p)
                    .map(|i| {
                        along_u
                            .iter()
                            .map(|pieces| pieces.get(l)?.1.get(i).copied().map(pick))
                            .collect::<Option<Vec<Ivl>>>()
                    })
                    .collect::<Option<Vec<_>>>()?;
                Tensor::new(rows)
            };
            let h = [
                coordinate(|[x, _, _, _]| x)?,
                coordinate(|[_, y, _, _]| y)?,
                coordinate(|[_, _, z, _]| z)?,
                coordinate(|[_, _, _, w]| w)?,
            ];
            let [_, _, _, w] = &h;
            if !w.range().is_positive() {
                return None;
            }
            out.push(Patch {
                domain: [*u, *v],
                h,
            });
        }
    }
    Some(out)
}

/// A Bézier piece of a plane curve, homogeneous `[u w, v w, w]`, over its own `[0, 1]`.
#[derive(Clone, Debug)]
pub struct Net2 {
    net: [Vec<Ivl>; 3],
}

/// A plane curve's point and its first two derivatives over a part of it.
#[derive(Clone, Copy, Debug)]
pub struct Part2 {
    /// Every point.
    pub point: [Ivl; 2],
    /// Every first derivative (in the piece's own parameter).
    pub first: [Ivl; 2],
    /// Every second derivative.
    pub second: [Ivl; 2],
}

/// The coefficients of the derivative of the polynomial with coefficients `c`.
fn derived(c: &[Ivl]) -> Vec<Ivl> {
    let n = c.len().saturating_sub(1) as f64;
    let d: Vec<Ivl> = c
        .iter()
        .zip(c.iter().skip(1))
        .map(|(x, y)| (*y - *x) * ivl(n))
        .collect();
    if d.is_empty() {
        vec![ivl(0.0)]
    } else {
        d
    }
}

impl Net2 {
    /// The Bézier pieces of `curve`; `None` for one not clamped at its ends or with a weight
    /// that is not positive.
    #[must_use]
    pub fn of(curve: &Curve2) -> Option<Vec<Self>> {
        let zero = ivl(0.0);
        let (knots, pts): (_, Vec<H>) = match curve {
            Curve2::Spline { knots, points } => (
                knots,
                points
                    .iter()
                    .map(|&[u, v]| [ivl(u), ivl(v), zero, ivl(1.0)])
                    .collect(),
            ),
            Curve2::RationalSpline { knots, homogeneous } => (
                knots,
                homogeneous
                    .iter()
                    .map(|&[u, v, w]| [ivl(u), ivl(v), zero, ivl(w)])
                    .collect(),
            ),
        };
        if pts.iter().any(|[_, _, _, w]| !w.is_positive()) {
            return None;
        }
        let p = knots.len().checked_sub(pts.len() + 1)?;
        Some(
            bezier_pieces(p, knots, &pts)?
                .into_iter()
                .map(|(_, net)| Self {
                    net: [
                        net.iter().map(|&[u, _, _, _]| u).collect(),
                        net.iter().map(|&[_, v, _, _]| v).collect(),
                        net.iter().map(|&[_, _, _, w]| w).collect(),
                    ],
                })
                .collect(),
        )
    }

    /// The curve's point and derivatives over its part `s` (`[a, b]` within `[0, 1]`, or one
    /// point).
    #[must_use]
    pub fn over(&self, s: [f64; 2]) -> Part2 {
        let [u, v, w] = &self.net;
        let of = |c: &[Ivl]| {
            let d = derived(c);
            let dd = derived(&d);
            [c, &d, &dd].map(|c| hull(restrict(c, s)))
        };
        let [w0, w1, w2] = of(w);
        let polynomial = w.iter().all(|x| *x == ivl(1.0));
        let along = |c: &[Ivl]| -> [Ivl; 3] {
            let [c0, c1, c2] = of(c);
            if polynomial {
                return [c0, c1, c2];
            }
            // (X / W)' = (X' - W' C) / W, (X / W)'' = (X'' - 2 W' C' - W'' C) / W
            let p = c0 / w0;
            let d = (c1 - w1 * p) / w0;
            [p, d, (c2 - ivl(2.0) * w1 * d - w2 * p) / w0]
        };
        let ([p0, p1, p2], [q0, q1, q2]) = (along(u), along(v));
        Part2 {
            point: [p0, q0],
            first: [p1, q1],
            second: [p2, q2],
        }
    }
}

/// A lower bound over an interval of length `length` of a function whose values at its ends are
/// `a` and `b` and whose second derivative lies in `second` throughout (wherever it has one: a
/// jump of it changes nothing, one of the first derivative would): a function less `sup f''` times
/// `x² / 2` is concave, so `f` is at least its chord less `length² / 8 · sup f''`.
#[must_use]
pub fn above_chord(a: Ivl, b: Ivl, length: f64, second: Ivl) -> f64 {
    let l = ivl(length);
    let bend = ivl(second.hi.max(0.0)) * l * l * ivl(0.125);
    (ivl(a.lo.min(b.lo)) - bend).lo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(rows: &[&[f64]]) -> Tensor {
        Tensor::new(
            rows.iter()
                .map(|r| r.iter().map(|x| ivl(*x)).collect())
                .collect(),
        )
        .unwrap()
    }

    fn holds(x: Ivl, y: f64) -> bool {
        x.lo <= y && y <= x.hi && x.hi - x.lo <= 1e-12 * (1.0 + y.abs())
    }

    /// `f = u + 2 v` and `g = 1 - u v`: their product, its derivatives and its part over a box
    /// against the closed forms.
    #[test]
    fn a_product_its_derivatives_and_its_parts() {
        let f = t(&[&[0.0, 2.0], &[1.0, 3.0]]);
        let g = t(&[&[1.0, 1.0], &[1.0, 0.0]]);
        let h = f.product(&g);
        let point = |t: &Tensor, u: f64, v: f64| t.over([[u, u], [v, v]]).range();
        for (u, v) in [(0.0, 0.0), (0.3, 0.8), (1.0, 1.0), (1.25, -0.5)] {
            let (fv, gv) = (u + 2.0 * v, 1.0 - u * v);
            assert!(holds(point(&h, u, v), fv * gv), "{u} {v}");
            assert!(holds(point(&h.du(), u, v), gv - fv * v), "{u} {v}");
            assert!(holds(point(&h.dv(), u, v), 2.0 * gv - fv * u), "{u} {v}");
        }
        // 1 - u v over [0.5, 1] x [0.5, 1] runs from 0 to 0.75, met at corners
        let r = g.over([[0.5, 1.0], [0.5, 1.0]]).range();
        assert!(
            (r.lo - 0.0).abs() < 1e-12 && (r.hi - 0.75).abs() < 1e-12,
            "{r:?}"
        );
    }

    /// The quick form holds what the interval form's point values are, over boxes inside and a
    /// hair outside, near either end and narrow, and is no wider than a few roundings.
    #[test]
    fn the_quick_form_holds_the_exact_one() {
        let rows: Vec<Vec<Ivl>> = (0..6)
            .map(|i| {
                (0..8)
                    .map(|j| ivl(f64::from((i * 37 + j * 91) % 53) / 7.0 - 3.0))
                    .collect()
            })
            .collect();
        let t = Tensor::new(rows).unwrap();
        let q = Quick::of(&t);
        for b in [
            [[0.0, 1.0], [0.0, 1.0]],
            [[0.2, 0.3], [0.6, 0.9]],
            [[0.9999, 1.0], [0.0, 1e-9]],
            [[-1e-9, 0.1], [0.99, 1.0 + 1e-9]],
            [[0.7, 0.7], [0.4, 0.4]],
        ] {
            let (part, whole) = (q.over(b).unwrap(), t.over(b));
            let (a, e) = (part.range(), whole.range());
            assert!(
                (a.lo - e.lo).abs() < 1e-12 && (a.hi - e.hi).abs() < 1e-12,
                "{b:?}"
            );
            for v in [false, true] {
                let d = if v { whole.dv() } else { whole.du() }.range();
                let s = part.slope(v);
                assert!((s.lo - d.lo).abs() < 1e-11 && (s.hi - d.hi).abs() < 1e-11);
            }
            for (x, y) in [(0.0, 0.0), (0.5, 0.25), (1.0, 1.0)] {
                let [[u0, u1], [v0, v1]] = b;
                let (u, v) = (u0 + (u1 - u0) * x, v0 + (v1 - v0) * y);
                let at = t.over([[u, u], [v, v]]).range().mid();
                assert!(a.lo <= at && at <= a.hi);
            }
        }
        assert!(q.over([[0.0, 1.1], [0.0, 1.0]]).is_none());
    }

    /// `u² (1 + v)` vanishes on u = 0 and `(1 - v) u` on v = 1: divided by the distance from there.
    #[test]
    fn a_side_it_vanishes_on_is_divided_out() {
        let f = t(&[&[0.0, 0.0], &[0.0, 0.0], &[1.0, 2.0]]);
        let g = f.without_side(0).unwrap();
        assert!(holds(g.over([[0.4, 0.4], [0.5, 0.5]]).range(), 0.4 * 1.5));
        let f = t(&[&[0.0, 0.0], &[1.0, 0.0]]);
        assert!(f.side_size(3) == 0.0 && f.side_size(2) == 1.0);
        let g = f.without_side(3).unwrap();
        assert!(holds(g.over([[0.7, 0.7], [0.2, 0.2]]).range(), 0.7));
    }

    /// `x² - 0.01` over `[-0.1, 0.1]`: nought at both ends, -0.01 in the middle, which is the
    /// chord bound exactly (f'' = 2).
    #[test]
    fn a_chord_less_the_bend_bounds_a_parabola() {
        let low = above_chord(ivl(0.0), ivl(0.0), 0.2, ivl(2.0));
        assert!(low <= -0.01 && low > -0.01 - 1e-12, "{low}");
    }

    /// A quarter circle as a rational quadratic: its point, tangent and second derivative over a
    /// part hold those of its points.
    #[test]
    fn a_rational_arc_is_held() {
        let w = 0.5f64.sqrt();
        let arc = Curve2::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![[1.0, 0.0, 1.0], [w, w, w], [0.0, 1.0, 1.0]],
        };
        let [net] = <[Net2; 1]>::try_from(Net2::of(&arc).unwrap()).unwrap();
        let whole = net.over([0.25, 0.5]);
        let at = |s: f64| {
            let (a, b, c) = ((1.0 - s) * (1.0 - s), 2.0 * s * (1.0 - s), s * s);
            let k = a + b * w + c;
            [(a + b * w) / k, (b * w + c) / k]
        };
        for i in 0..=8 {
            let s = 0.25 + 0.25 * f64::from(i) / 8.0;
            let p = at(s);
            let e = 1e-4;
            let (m, n) = (at(s - e), at(s + e));
            for d in 0..2 {
                assert!(whole.point[d].lo <= p[d] && p[d] <= whole.point[d].hi);
                let first = (n[d] - m[d]) / (2.0 * e);
                let second = (n[d] - 2.0 * p[d] + m[d]) / (e * e);
                assert!(whole.first[d].lo <= first + 1e-6 && first <= whole.first[d].hi + 1e-6);
                assert!(whole.second[d].lo <= second + 1e-4 && second <= whole.second[d].hi + 1e-4);
            }
        }
    }
}
