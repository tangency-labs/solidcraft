//! The certificate that a B-spline surface lies flat: its Gaussian curvature's numerator zero on
//! every knot cell within its enclosure, and no crease across a knot line.
//!
//! The surface's homogeneous Taylor form on each knot cell is enclosed in interval arithmetic
//! (the stored coordinates widened by `γ(STORED_ROUNDINGS)` of the net's largest coordinate, the representation's
//! rounding). With `X` the cell's homogeneous polynomial in its scaled parameters `(s, t)`, the
//! unit-free normal is `ν = X_s × X_t` in the homogeneous sense (the cofactor vector `ν` of
//! `[X_s, X_t, X]`), and the Gaussian curvature's numerator is `D = D_ss D_tt − D_st²` with
//! `D_ab = X_ab · ν`. `D` vanishes identically on a cell exactly when K = 0 there (positive
//! weights). Two cells that meet along a knot line are a crease unless their normals agree on it.
//!
//! The net is taken in its own frame: translated by the centre of its control box in interval
//! arithmetic (the translation enclosed) before the Taylor form, so the enclosures follow the net's
//! size, not its distance from the origin; the widening stays at the absolute coordinates' size.
//!
//! Upstream: none (not in SMLib).
//!
//! Refusals ([`DevelopFailure`]): `NotSpline`, `NotFinite`, `CurvatureNotZero` and `Crease` (a lost
//! continuity, a kink or a fold across a knot line) are `InvalidInput`; `OffSurface` (a domain past
//! the knots) is `OutsideDomain`.
//!
//! Deviations: no upstream counterpart. No recursion. Loops are bounded by the surface's knot
//! spans and degrees (at most `(p+1)(q+1)` coefficients per cell polynomial); the sign of the normals'
//! dot product along a knot line is halved at most `LINE_LEVELS` (6) times, on an explicit stack,
//! and a piece still unproved there is a crease.
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §3-4 and
//! §4-3 (the Gaussian curvature, Theorema Egregium); L. Piegl and W. Tiller, *The NURBS Book*
//! (1997), A2.3 (the basis and its derivatives); R. E. Moore, R. B. Kearfott and M. J. Cloud,
//! *Introduction to Interval Analysis* (2009), ch. 2 (enclosures); N. J. Higham, *Accuracy and
//! Stability of Numerical Algorithms* (2002), §3.5 (the standard model, `γ_n`).
//!
//! | Rust                    | Upstream |
//! |-------------------------|----------|
//! | [`certify_flat`]        | (none)   |
//! | [`Flat`]                | (none)   |
//! | [`STORED_ROUNDINGS`]    | (none)   |

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::{ders_basis, Nurbs};
use crate::develop::DevelopFailure;
use crate::eval::spline::basis_check;
use crate::eval::Surface;
use crate::kernel::Kernel;
use crate::nurbs::math::gamma;
use crate::{Result, SolidError};

const OP: &str = "develop::flat";

/// The rounded operations a stored homogeneous coordinate is taken to carry: one affine map of the net,
/// four products and three sums (Higham's standard model; `surface::implicit::lies_on` bounds its stored
/// points the same way, at their absolute size).
pub const STORED_ROUNDINGS: usize = 7;

/// A B-spline surface with the knot cells on which it is certified to lie flat.
#[derive(Clone, Debug, PartialEq)]
pub struct Flat {
    nurbs: Nurbs,
    cells: Vec<[usize; 2]>,
    /// The knots a parameter box or curve is placed by, along u and v: the surface's own, or with
    /// their two ends moved out where its end pieces are read past them ([`Flat::unbounded_in_v`]).
    range: [Vec<f64>; 2],
}

impl Flat {
    /// The certified knot cells, u-major, ascending.
    #[must_use]
    pub fn cells(&self) -> &[[usize; 2]] {
        &self.cells
    }

    /// The B-spline surface the certificate read.
    #[must_use]
    pub(crate) fn nurbs(&self) -> &Nurbs {
        &self.nurbs
    }

    /// The knots a parameter box or curve is placed by, along u and v: its cell, and whether it
    /// lies on the surface.
    #[must_use]
    pub(crate) fn range(&self) -> [&[f64]; 2] {
        let [u, v] = &self.range;
        [u, v]
    }

    /// The same surface with its first and last pieces along v read past their ends without limit,
    /// each by its own polynomial. The certificate holds there too: it proves that no coefficient
    /// of the curvature's numerator differs from 0 within its enclosure, which says nothing of
    /// where the parameters lie. How narrow an enclosure is out there, and that the surface is
    /// regular, each reader proves for its own box ([`crate::develop::patch`]).
    #[must_use]
    pub(crate) fn unbounded_in_v(mut self) -> Flat {
        let [_, v] = &mut self.range;
        if let (Some(&first), Some(&last)) = (self.nurbs.v.first(), self.nurbs.v.last()) {
            for knot in v {
                if *knot == first {
                    *knot = f64::NEG_INFINITY;
                } else if *knot == last {
                    *knot = f64::INFINITY;
                }
            }
        }
        self
    }

    /// Whether `cell` is one of the certified knot cells.
    #[must_use]
    pub fn covers(&self, cell: [usize; 2]) -> bool {
        self.cells.contains(&cell)
    }
}

fn refuse(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

fn zero() -> Ivl {
    Ivl::from(0.0)
}

/// `n` as a float (a knot index or a degree: exact below 2^53).
#[allow(clippy::cast_precision_loss)]
fn as_f64(n: usize) -> f64 {
    n as f64
}

/// A four-component homogeneous quantity.
#[derive(Clone, Copy, Debug)]
struct Hom<T> {
    x: T,
    y: T,
    z: T,
    w: T,
}

impl<T> Hom<T> {
    fn map<U>(self, f: impl Fn(T) -> U) -> Hom<U> {
        Hom {
            x: f(self.x),
            y: f(self.y),
            z: f(self.z),
            w: f(self.w),
        }
    }
}

impl<T> Hom<T> {
    fn map_ref<U>(&self, f: impl Fn(&T) -> U) -> Hom<U> {
        Hom {
            x: f(&self.x),
            y: f(&self.y),
            z: f(&self.z),
            w: f(&self.w),
        }
    }
}

impl Hom<Poly> {
    fn map_poly(&self, f: fn(&Poly) -> Poly) -> Hom<Poly> {
        Hom {
            x: f(&self.x),
            y: f(&self.y),
            z: f(&self.z),
            w: f(&self.w),
        }
    }
}

/// A polynomial in `(s, t)` with degrees `ds`, `dt`; `c[i * (dt + 1) + j]` is the coefficient of
/// `s^i t^j`, and a power outside the stored degrees has coefficient zero.
#[derive(Clone, Debug)]
struct Poly {
    ds: usize,
    dt: usize,
    c: Vec<Ivl>,
}

impl Poly {
    fn from_fn(ds: usize, dt: usize, f: impl Fn(usize, usize) -> Ivl) -> Self {
        let f = &f;
        let c = (0..=ds)
            .flat_map(move |i| (0..=dt).map(move |j| f(i, j)))
            .collect();
        Self { ds, dt, c }
    }

    fn at(&self, i: usize, j: usize) -> Ivl {
        if i > self.ds || j > self.dt {
            return zero();
        }
        self.c
            .get(i * (self.dt + 1) + j)
            .copied()
            .unwrap_or_else(zero)
    }

    fn times(&self, o: &Poly) -> Poly {
        Poly::from_fn(self.ds + o.ds, self.dt + o.dt, |i, j| {
            (0..=i)
                .flat_map(|a| (0..=j).map(move |b| self.at(a, b) * o.at(i - a, j - b)))
                .fold(zero(), |s, x| s + x)
        })
    }

    fn plus(&self, o: &Poly) -> Poly {
        let (ds, dt) = (self.ds.max(o.ds), self.dt.max(o.dt));
        Poly::from_fn(ds, dt, |i, j| self.at(i, j) + o.at(i, j))
    }

    fn minus(&self, o: &Poly) -> Poly {
        let (ds, dt) = (self.ds.max(o.ds), self.dt.max(o.dt));
        Poly::from_fn(ds, dt, |i, j| self.at(i, j) - o.at(i, j))
    }

    fn neg(&self) -> Poly {
        Poly::from_fn(self.ds, self.dt, |i, j| zero() - self.at(i, j))
    }

    /// The derivative in s: coefficient `(i, j)` is `(i + 1) * at(i + 1, j)`.
    fn d_s(&self) -> Poly {
        Poly::from_fn(self.ds.saturating_sub(1), self.dt, |i, j| {
            Ivl::from(as_f64(i + 1)) * self.at(i + 1, j)
        })
    }

    /// The derivative in t: coefficient `(i, j)` is `(j + 1) * at(i, j + 1)`.
    fn d_t(&self) -> Poly {
        Poly::from_fn(self.ds, self.dt.saturating_sub(1), |i, j| {
            Ivl::from(as_f64(j + 1)) * self.at(i, j + 1)
        })
    }
}

/// `Σ a_k b_k` over the four components.
fn dot(a: &Hom<Poly>, b: &Hom<Poly>) -> Poly {
    a.x.times(&b.x)
        .plus(&a.y.times(&b.y))
        .plus(&a.z.times(&b.z))
        .plus(&a.w.times(&b.w))
}

/// The 3×3 determinant of three rows of polynomials.
fn det3(r0: [&Poly; 3], r1: [&Poly; 3], r2: [&Poly; 3]) -> Poly {
    let [a0, a1, a2] = r0;
    let [b0, b1, b2] = r1;
    let [c0, c1, c2] = r2;
    let t0 = b1.times(c2).minus(&b2.times(c1));
    let t1 = b0.times(c2).minus(&b2.times(c0));
    let t2 = b0.times(c1).minus(&b1.times(c0));
    a0.times(&t0).minus(&a1.times(&t1)).plus(&a2.times(&t2))
}

/// The cofactor vector `ν` of `[X_s, X_t, X]`: `Y · ν = det[Y, X_s, X_t, X]` for every `Y`.
fn cofactor(xs: &Hom<Poly>, xt: &Hom<Poly>, x: &Hom<Poly>) -> Hom<Poly> {
    Hom {
        x: det3(
            [&xs.y, &xs.z, &xs.w],
            [&xt.y, &xt.z, &xt.w],
            [&x.y, &x.z, &x.w],
        ),
        y: det3(
            [&xs.x, &xs.z, &xs.w],
            [&xt.x, &xt.z, &xt.w],
            [&x.x, &x.z, &x.w],
        )
        .neg(),
        z: det3(
            [&xs.x, &xs.y, &xs.w],
            [&xt.x, &xt.y, &xt.w],
            [&x.x, &x.y, &x.w],
        ),
        w: det3(
            [&xs.x, &xs.y, &xs.z],
            [&xt.x, &xt.y, &xt.z],
            [&x.x, &x.y, &x.z],
        )
        .neg(),
    }
}

/// The first coefficient of `p` whose enclosure does not hold zero, with its powers.
fn first_nonzero(p: &Poly) -> Option<(usize, usize, Ivl)> {
    (0..=p.ds)
        .flat_map(|i| (0..=p.dt).map(move |j| (i, j)))
        .find_map(|(i, j)| {
            let c = p.at(i, j);
            (!encloses_zero(c)).then_some((i, j, c))
        })
}

/// Whether the enclosure `c` is finite and holds zero.
fn encloses_zero(c: Ivl) -> bool {
    c.lo.is_finite() && c.hi.is_finite() && c.lo <= 0.0 && 0.0 <= c.hi
}

/// A knot span `[k]` of a knot vector with its knot values.
#[derive(Clone, Copy, Debug)]
struct Span {
    k: usize,
    lo: f64,
    hi: f64,
}

/// A knot cell: its span indices and the knot values of its two spans.
#[derive(Clone, Copy, Debug)]
struct Cell {
    ku: usize,
    kv: usize,
    u: [f64; 2],
    v: [f64; 2],
}

/// The spans of degree `p` over `n` controls on `knots` that the domain `d` meets; each is
/// `[knots[k], knots[k+1]]` only.
fn spans_over(knots: &[f64], p: usize, n: usize, d: [f64; 2]) -> Vec<Span> {
    let all: Vec<Span> = knots
        .windows(2)
        .enumerate()
        .filter_map(|(k, w)| match w {
            &[lo, hi] if k >= p && k < n && lo < hi => Some(Span { k, lo, hi }),
            _ => None,
        })
        .collect();
    let [d0, d1] = d;
    all.into_iter()
        .filter(|s| {
            if d0 == d1 {
                s.lo <= d0 && d0 <= s.hi
            } else {
                s.lo < d1 && s.hi > d0
            }
        })
        .collect()
}

/// Whether the knots are finite and non-decreasing.
fn knots_ok(k: &[f64]) -> bool {
    k.iter().all(|x| x.is_finite()) && k.windows(2).all(|w| matches!(w, &[a, b] if a <= b))
}

/// The degree of `knots` for `n` controls: `knots - n - 1`.
fn degree(knots: usize, n: usize) -> Option<usize> {
    knots.checked_sub(n.checked_add(1)?)
}

/// `h^a / a!` for `a` in `0..=n`, enclosed.
fn taylor_scale(h: f64, n: usize) -> Vec<Ivl> {
    (0..=n)
        .scan(Ivl::from(1.0), |s, a| {
            let out = *s;
            *s = *s * Ivl::from(h) / Ivl::from(as_f64(a) + 1.0);
            Some(out)
        })
        .collect()
}

/// The homogeneous Taylor form of the surface on `cell`, in the scaled parameters `(s, t)`.
fn cell_taylor(
    grid: &[Vec<Hom<Ivl>>],
    cell: &Cell,
    u: &[f64],
    v: &[f64],
    p: usize,
    q: usize,
) -> Hom<Poly> {
    let [u0, u1] = cell.u;
    let [v0, v1] = cell.v;
    let (um, ha) = (0.5 * (u0 + u1), 0.5 * (u1 - u0));
    let (vm, hb) = (0.5 * (v0 + v1), 0.5 * (v1 - v0));
    let nb_u = ders_basis(u, cell.ku, p, Ivl::from(um), p);
    let nb_v = ders_basis(v, cell.kv, q, Ivl::from(vm), q);
    let local: Vec<Vec<Hom<Ivl>>> = grid
        .iter()
        .skip(cell.ku - p)
        .take(p + 1)
        .map(|row| row.iter().skip(cell.kv - q).take(q + 1).copied().collect())
        .collect();
    let su = taylor_scale(ha, p);
    let sv = taylor_scale(hb, q);
    let (local, nb_v, sv) = (&local, &nb_v, &sv);
    let coef: Vec<Hom<Ivl>> = nb_u
        .iter()
        .zip(su.iter())
        .flat_map(|(ra, &sa)| {
            nb_v.iter().zip(sv.iter()).map(move |(rb, &sb)| {
                let mut acc = Hom {
                    x: zero(),
                    y: zero(),
                    z: zero(),
                    w: zero(),
                };
                for (row, &ni) in local.iter().zip(ra.iter()) {
                    for (ctrl, &mj) in row.iter().zip(rb.iter()) {
                        let wgt = ni * mj;
                        acc = Hom {
                            x: acc.x + wgt * ctrl.x,
                            y: acc.y + wgt * ctrl.y,
                            z: acc.z + wgt * ctrl.z,
                            w: acc.w + wgt * ctrl.w,
                        };
                    }
                }
                let s = sa * sb;
                acc.map(|c| c * s)
            })
        })
        .collect();
    Hom {
        x: Poly {
            ds: p,
            dt: q,
            c: coef.iter().map(|h| h.x).collect(),
        },
        y: Poly {
            ds: p,
            dt: q,
            c: coef.iter().map(|h| h.y).collect(),
        },
        z: Poly {
            ds: p,
            dt: q,
            c: coef.iter().map(|h| h.z).collect(),
        },
        w: Poly {
            ds: p,
            dt: q,
            c: coef.iter().map(|h| h.w).collect(),
        },
    }
}

/// The cofactor normal and the Gaussian curvature's numerator `D` of a cell's Taylor form.
fn cell_curvature(x: &Hom<Poly>) -> (Hom<Poly>, Poly) {
    let xs = x.map_poly(Poly::d_s);
    let xt = x.map_poly(Poly::d_t);
    let xss = xs.map_poly(Poly::d_s);
    let xst = xs.map_poly(Poly::d_t);
    let xtt = xt.map_poly(Poly::d_t);
    let nu = cofactor(&xs, &xt, x);
    let d_ss = dot(&xss, &nu);
    let d_st = dot(&xst, &nu);
    let d_tt = dot(&xtt, &nu);
    let d = d_ss.times(&d_tt).minus(&d_st.times(&d_st));
    (nu, d)
}

/// The restriction of a cell's normal to one edge: the line `s = ±1` (`dir` 0, a u knot line,
/// the sum over `s` and `(-1)^i` when `alternate`) or `t = ±1` (`dir` 1, a v knot line).
fn restrict(nu: &Poly, dir: usize, alternate: bool) -> Poly {
    let term = |k: usize, v: Ivl| {
        if alternate && k % 2 == 1 {
            zero() - v
        } else {
            v
        }
    };
    if dir == 0 {
        Poly::from_fn(0, nu.dt, |_, j| {
            (0..=nu.ds).fold(zero(), |acc, i| acc + term(i, nu.at(i, j)))
        })
    } else {
        Poly::from_fn(nu.ds, 0, |i, _| {
            (0..=nu.dt).fold(zero(), |acc, j| acc + term(j, nu.at(i, j)))
        })
    }
}

/// Whether two cells' normals on their shared knot line are proved the same direction: their
/// restrictions' 2×2 minors vanish, so they are parallel along the line, and their dot product is
/// proved positive over the whole line ([`positive_on_line`]), which also proves neither normal
/// vanishes there. `false` is a crease. One point of the line decides nothing: a piece may turn
/// over along part of it.
fn same_plane(left: &Hom<Poly>, right: &Hom<Poly>, dir: usize) -> bool {
    let l = left.map_ref(|p| restrict(p, dir, false));
    let r = right.map_ref(|p| restrict(p, dir, true));
    let comps = [(&l.x, &r.x), (&l.y, &r.y), (&l.z, &r.z), (&l.w, &r.w)];
    let parallel = comps.iter().enumerate().all(|(i, (le, re))| {
        comps
            .iter()
            .skip(i + 1)
            .all(|(lf, rf)| first_nonzero(&le.times(rf).minus(&lf.times(re))).is_none())
    });
    parallel && positive_on_line(&dot(&l, &r), dir)
}

/// The most halvings [`positive_on_line`] makes of the line: the certificate's span levels.
const LINE_LEVELS: u32 = crate::blend::fillet_section::certificate::SPAN_MAX_LEVEL;

/// Whether a polynomial on a knot line (in `t` for a u line, `dir` 0; in `s` for a v line), over the
/// line's whole scaled parameter `[-1, 1]`, is proved above 0: on its Bernstein form over `[0, 1]`
/// (`τ = 2x − 1`), every coefficient above 0 on each piece, the pieces halved by de Casteljau where
/// one is not, at most [`LINE_LEVELS`] times (Farin, *Curves and Surfaces for CAGD*, §5.2, §6.4).
/// A polynomial with an end value not above 0 is not positive there, whatever the halvings.
fn positive_on_line(p: &Poly, dir: usize) -> bool {
    let n = if dir == 0 { p.dt } else { p.ds };
    let a: Vec<Ivl> = (0..=n)
        .map(|k| if dir == 0 { p.at(0, k) } else { p.at(k, 0) })
        .collect();
    let bern = bernstein_on_unit(&a);
    let mut pieces: Vec<(Vec<Ivl>, u32)> = vec![(bern, 0)];
    while let Some((b, level)) = pieces.pop() {
        let (Some(first), Some(last)) = (b.first(), b.last()) else {
            return false;
        };
        if !(first.hi > 0.0 && last.hi > 0.0) {
            return false;
        }
        if b.iter().all(|c| c.lo > 0.0) {
            continue;
        }
        if level == LINE_LEVELS {
            return false;
        }
        let (left, right) = de_casteljau_half(&b);
        pieces.push((left, level + 1));
        pieces.push((right, level + 1));
    }
    true
}

/// `C(n, k)` as an f64: exact for the degrees here (below 2^53).
fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |c, i| c * as_f64(n - i) / as_f64(i + 1))
}

/// The Bernstein coefficients over `x ∈ [0, 1]` of `Σ a_k τ^k`, `τ = 2x − 1`: first the power
/// coefficients in `x`, `b_m = Σ_{k ≥ m} a_k C(k, m) 2^m (−1)^(k−m)`, then
/// `β_i = Σ_{m ≤ i} C(i, m) / C(n, m) b_m` (Farin §5.2), each in interval arithmetic.
fn bernstein_on_unit(a: &[Ivl]) -> Vec<Ivl> {
    let n = a.len().saturating_sub(1);
    let b: Vec<Ivl> = (0..=n)
        .map(|m| {
            a.iter().enumerate().skip(m).fold(zero(), |acc, (k, &ak)| {
                let sign = if (k - m) % 2 == 0 { 1.0 } else { -1.0 };
                let two_m = (0..m).fold(1.0, |t, _| t * 2.0);
                acc + ak * Ivl::from(sign * binomial(k, m) * two_m)
            })
        })
        .collect();
    (0..=n)
        .map(|i| {
            b.iter()
                .enumerate()
                .take(i + 1)
                .fold(zero(), |acc, (m, &bm)| {
                    acc + bm * Ivl::from(binomial(i, m)) / Ivl::from(binomial(n, m))
                })
        })
        .collect()
}

/// A Bernstein form over `[0, 1]` cut at its middle by de Casteljau: the forms of its two halves.
fn de_casteljau_half(b: &[Ivl]) -> (Vec<Ivl>, Vec<Ivl>) {
    let half = Ivl::from(0.5);
    let mut level: Vec<Ivl> = b.to_vec();
    let mut left: Vec<Ivl> = Vec::new();
    let mut right: Vec<Ivl> = Vec::new();
    while let (Some(&first), Some(&last)) = (level.first(), level.last()) {
        left.push(first);
        right.push(last);
        level = level
            .iter()
            .zip(level.iter().skip(1))
            .map(|(&x, &y)| (x + y) * half)
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The crease between two adjacent cells sharing a knot line of multiplicity `m` in a degree-`deg`
/// direction, if any.
fn crease_at(
    dir: usize,
    m: usize,
    deg: usize,
    left: &Hom<Poly>,
    right: &Hom<Poly>,
    knot: f64,
) -> Option<DevelopFailure> {
    let continuity_lost = m > deg;
    let kink = m == deg && !same_plane(left, right, dir);
    (continuity_lost || kink).then_some(DevelopFailure::Crease {
        direction: dir,
        knot,
    })
}

/// Certifies that `surface` lies flat over `domain = [[u_lo, u_hi], [v_lo, v_hi]]`: on every knot
/// cell of the domain the Gaussian curvature's numerator vanishes within its enclosure, and two
/// cells meeting along a knot line are one plane there.
///
/// # Errors
/// [`DevelopFailure::NotSpline`] when the surface is not a B-spline the certificate reads,
/// [`DevelopFailure::NotFinite`] for a non-finite domain, [`DevelopFailure::OffSurface`] for a
/// domain past the knots, [`DevelopFailure::CurvatureNotZero`] for
/// a cell whose curvature is not proved zero, and [`DevelopFailure::Crease`] at a knot line.
pub fn certify_flat(k: &Kernel, surface: &Surface, domain: [[f64; 2]; 2]) -> Result<Flat> {
    certify(k, surface, domain).map(|(flat, _)| flat)
}

/// [`certify_flat`] over the whole surface, and whether it runs on into itself along u: its first and
/// last rows of controls are the same numbers, and the last cells and the first are one plane where
/// they meet, by the test of an inner knot line. The period and its seam are certified once each,
/// however often a curve goes round.
///
/// # Errors
/// As [`certify_flat`].
pub(crate) fn certify_round(k: &Kernel, surface: &Surface) -> Result<(Flat, bool)> {
    let (u, v, rows) = read(surface)?;
    let ends = |knots: &[f64]| Some([*knots.first()?, *knots.last()?]);
    let domain = ends(&u).zip(ends(&v));
    let (du, dv) = domain.ok_or_else(|| refuse(DevelopFailure::NotSpline))?;
    let (flat, done) = certify(k, surface, [du, dv])?;
    let deg = flat.nurbs.p;
    let meets = |last: &(Cell, Hom<Poly>)| {
        let (cell, left) = last;
        let first = done
            .iter()
            .find(|(c, _)| c.kv == cell.kv && c.u[0] == du[0]);
        first.is_some_and(|(_, right)| crease_at(0, deg, deg, left, right, du[1]).is_none())
    };
    let round =
        rows.first() == rows.last() && done.iter().filter(|(c, _)| c.u[1] == du[1]).all(meets);
    Ok((flat, round))
}

/// [`certify_flat`], with each certified cell's normal.
fn certify(
    k: &Kernel,
    surface: &Surface,
    domain: [[f64; 2]; 2],
) -> Result<(Flat, Vec<(Cell, Hom<Poly>)>)> {
    let (u, v, rows) = read(surface)?;
    let nu = rows.len();
    let nv = rows.first().map_or(0, Vec::len);
    let not_spline = || refuse(DevelopFailure::NotSpline);
    let p = degree(u.len(), nu).ok_or_else(not_spline)?;
    let q = degree(v.len(), nv).ok_or_else(not_spline)?;
    let well_formed = nu > 0
        && nv > 0
        && rows.iter().all(|r| r.len() == nv)
        && basis_check(p, nu, &u)
        && basis_check(q, nv, &v)
        && knots_ok(&u)
        && knots_ok(&v)
        && rows
            .iter()
            .flatten()
            .all(|h| h.iter().all(|c| c.is_finite()) && h[3] > 0.0);
    if !well_formed {
        return Err(not_spline());
    }
    let domain_finite = domain
        .iter()
        .all(|&[lo, hi]| lo.is_finite() && hi.is_finite() && lo <= hi);
    if !domain_finite {
        return Err(refuse(DevelopFailure::NotFinite));
    }
    for (knots, deg, n, d) in [(&u, p, nu, domain[0]), (&v, q, nv, domain[1])] {
        let past = match (knots.get(deg), knots.get(n)) {
            (Some(&first), Some(&last)) => d[0] < first || d[1] > last,
            _ => true,
        };
        if past {
            return Err(refuse(DevelopFailure::OffSurface { t: d }));
        }
    }

    // The stored coordinates widened by γ(STORED_ROUNDINGS) of the net's largest coordinate.
    let largest = rows.iter().flatten().fold(0.0_f64, |m, h| {
        h.iter().take(3).fold(m, |m, c| m.max(c.abs()))
    });
    let delta = gamma(STORED_ROUNDINGS) * largest;
    let centre = box_centre(&rows);
    let grid: Vec<Vec<Hom<Ivl>>> = rows
        .iter()
        .map(|row| row.iter().map(|h| widen(h, centre, delta)).collect())
        .collect();
    let pw: Vec<f64> = rows
        .iter()
        .flatten()
        .flat_map(|h| h.iter().copied())
        .collect();

    let spans_u = spans_over(&u, p, nu, domain[0]);
    let spans_v = spans_over(&v, q, nv, domain[1]);
    let cells: Vec<Cell> = spans_u
        .iter()
        .flat_map(|su| {
            spans_v.iter().map(move |sv| Cell {
                ku: su.k,
                kv: sv.k,
                u: [su.lo, su.hi],
                v: [sv.lo, sv.hi],
            })
        })
        .collect();
    if cells.is_empty() {
        return Err(not_spline());
    }

    let mut done: Vec<(Cell, Hom<Poly>)> = Vec::new();
    for cell in cells {
        k.check_cancelled(OP)?;
        let x = cell_taylor(&grid, &cell, &u, &v, p, q);
        let (nrm, d) = cell_curvature(&x);
        if let Some((i, j, c)) = first_nonzero(&d) {
            return Err(refuse(DevelopFailure::CurvatureNotZero {
                cell: [cell.ku, cell.kv],
                coefficient: [i, j],
                value: c.mid(),
                bound: 0.5 * (c.hi - c.lo),
            }));
        }
        done.push((cell, nrm));
    }

    for (a, (ca, na)) in done.iter().enumerate() {
        for (cb, nb) in done.iter().skip(a + 1) {
            let refusal = if ca.kv == cb.kv && ca.ku < cb.ku && ca.u[1] == cb.u[0] {
                crease_at(0, cb.ku - ca.ku, p, na, nb, cb.u[0])
            } else if ca.ku == cb.ku && ca.kv < cb.kv && ca.v[1] == cb.v[0] {
                crease_at(1, cb.kv - ca.kv, q, na, nb, cb.v[0])
            } else {
                None
            };
            if let Some(failure) = refusal {
                return Err(refuse(failure));
            }
        }
    }

    let flat = Flat {
        range: [u.clone(), v.clone()],
        nurbs: Nurbs {
            p,
            q,
            nu,
            nv,
            u,
            v,
            pw,
        },
        cells: done.iter().map(|(c, _)| [c.ku, c.kv]).collect(),
    };
    Ok((flat, done))
}

/// The centre of the box of the net's points `(x w, y w, z w) / w`.
fn box_centre(rows: &[Vec<[f64; 4]>]) -> [f64; 3] {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for &[x, y, z, w] in rows.iter().flatten() {
        for ((l, u), c) in lo.iter_mut().zip(hi.iter_mut()).zip([x, y, z]) {
            *l = l.min(c / w);
            *u = u.max(c / w);
        }
    }
    let [l0, l1, l2] = lo;
    let [h0, h1, h2] = hi;
    [0.5 * (l0 + h0), 0.5 * (l1 + h1), 0.5 * (l2 + h2)]
}

/// The stored control in the net's own frame, as an enclosure: its coordinates less `centre` times
/// the weight (outward-rounded, so the translation is enclosed), widened by `delta` (the
/// representation's rounding at the absolute size), the weight exact.
fn widen(h: &[f64; 4], centre: [f64; 3], delta: f64) -> Hom<Ivl> {
    let [x, y, z, w] = *h;
    let [cx, cy, cz] = centre;
    let wide =
        |c: f64, o: f64| Ivl::from(c) - Ivl::from(o) * Ivl::from(w) + Ivl::new(-delta, delta);
    Hom {
        x: wide(x, cx),
        y: wide(y, cy),
        z: wide(z, cz),
        w: Ivl::from(w),
    }
}

/// The homogeneous net: one row per u control, each a row of v controls.
type Net = Vec<Vec<[f64; 4]>>;

/// The u knots, the v knots and the net of a B-spline surface.
type Read = (Vec<f64>, Vec<f64>, Net);

/// The knots and the homogeneous net (rows along u) of a B-spline surface; a `Surface::Spline`
/// point has weight 1.
fn read(surface: &Surface) -> Result<Read> {
    match surface {
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => Ok((
            u_knots.clone(),
            v_knots.clone(),
            points
                .iter()
                .map(|row| row.iter().map(|x| [x[0], x[1], x[2], 1.0]).collect())
                .collect(),
        )),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => Ok((u_knots.clone(), v_knots.clone(), homogeneous.clone())),
        _ => Err(refuse(DevelopFailure::NotSpline)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::develop::test_surfaces::{
        elliptic_cylinder, far_bumped_cone, folded_plane, half_cone, moved_cone, oblique_cone,
        partly_folded_plane, right_cone, roof, saddle, sphere_octant, tangent_developable,
    };

    fn refusal(r: Result<Flat>) -> Option<DevelopFailure> {
        r.err().and_then(|e| e.develop_failure().copied())
    }

    #[test]
    fn developable_splines_are_certified_flat() {
        let k = Kernel::default();
        let unit = [[0.0, 1.0], [0.0, 1.0]];
        for surface in [right_cone(), oblique_cone(), elliptic_cylinder()] {
            let flat = certify_flat(&k, &surface, unit).unwrap();
            assert_eq!(flat.cells(), &[[2, 1]]);
        }
        let flat = certify_flat(&k, &tangent_developable(0.5, 1.5), unit).unwrap();
        assert_eq!(flat.cells(), &[[3, 1]]);
    }

    #[test]
    fn a_cone_moved_far_is_still_flat() {
        let k = Kernel::default();
        let unit = [[0.0, 1.0], [0.0, 1.0]];
        let flat = certify_flat(&k, &moved_cone(), unit);
        assert!(flat.is_ok(), "{:?}", flat.err());
    }

    #[test]
    fn a_half_cone_is_flat_across_its_quarter_line() {
        let k = Kernel::default();
        let flat = certify_flat(&k, &half_cone(), [[0.0, 2.0], [0.0, 1.0]]).unwrap();
        assert_eq!(flat.cells(), &[[2, 1], [4, 1]]);
        let flat = certify_flat(&k, &half_cone(), [[0.0, 1.0], [0.0, 1.0]]).unwrap();
        assert_eq!(flat.cells(), &[[2, 1]]);
        let flat = certify_flat(&k, &half_cone(), [[1.0, 1.0], [0.0, 1.0]]).unwrap();
        assert_eq!(flat.cells(), &[[2, 1], [4, 1]]);
    }

    #[test]
    fn a_sphere_patch_is_refused_naming_its_coefficient() {
        let k = Kernel::default();
        let unit = [[0.0, 1.0], [0.0, 1.0]];
        match refusal(certify_flat(&k, &sphere_octant(), unit)) {
            Some(DevelopFailure::CurvatureNotZero {
                cell, value, bound, ..
            }) => {
                assert_eq!(cell, [2, 2]);
                assert!(value.abs() > bound, "value {value}, bound {bound}");
            }
            other => panic!("expected CurvatureNotZero, got {other:?}"),
        }
    }

    #[test]
    fn a_saddle_is_refused_with_its_curvature() {
        let k = Kernel::default();
        let unit = [[0.0, 1.0], [0.0, 1.0]];
        match refusal(certify_flat(&k, &saddle(), unit)) {
            Some(DevelopFailure::CurvatureNotZero {
                cell,
                coefficient,
                value,
                bound,
            }) => {
                assert_eq!(cell, [1, 1]);
                assert_eq!(coefficient, [0, 0]);
                assert!((value + 1.0 / 256.0).abs() <= 1e-12, "value {value}");
                assert!(bound <= 1e-12, "bound {bound}");
            }
            other => panic!("expected CurvatureNotZero, got {other:?}"),
        }
    }

    #[test]
    fn a_bumped_developable_is_refused() {
        let k = Kernel::default();
        let unit = [[0.0, 1.0], [0.0, 1.0]];
        let mut surface = tangent_developable(0.5, 1.5);
        if let Surface::Spline { points, .. } = &mut surface {
            points[1][1][2] += 1e-6;
        }
        assert!(matches!(
            refusal(certify_flat(&k, &surface, unit)),
            Some(DevelopFailure::CurvatureNotZero { .. })
        ));
    }

    #[test]
    fn a_crease_is_refused_naming_its_knot() {
        let k = Kernel::default();
        assert_eq!(
            refusal(certify_flat(&k, &roof(), [[0.0, 2.0], [0.0, 1.0]])),
            Some(DevelopFailure::Crease {
                direction: 0,
                knot: 1.0
            })
        );
        assert!(certify_flat(&k, &roof(), [[0.0, 1.0], [0.0, 1.0]]).is_ok());
    }

    #[test]
    fn a_fold_is_refused_as_a_crease() {
        // Both pieces lie on z = 0, so their normals are parallel along u = 1, but they point
        // opposite ways: the surface folds back on itself there, a crease, not a plane.
        let k = Kernel::default();
        assert_eq!(
            refusal(certify_flat(&k, &folded_plane(), [[0.0, 2.0], [0.0, 1.0]])),
            Some(DevelopFailure::Crease {
                direction: 0,
                knot: 1.0
            })
        );
        assert!(certify_flat(&k, &folded_plane(), [[0.0, 1.0], [0.0, 1.0]]).is_ok());
    }

    #[test]
    fn a_fold_along_part_of_a_knot_line_is_refused_as_a_crease() {
        // The normals agree at the line's middle (v = 1/2) and oppose below v = 1/4: the sign is
        // decided over the whole line, not at one point of it.
        let k = Kernel::default();
        assert_eq!(
            refusal(certify_flat(
                &k,
                &partly_folded_plane(),
                [[0.0, 2.0], [0.0, 1.0]]
            )),
            Some(DevelopFailure::Crease {
                direction: 0,
                knot: 1.0
            })
        );
    }

    #[test]
    fn the_sign_on_a_line_is_proved_or_refused_at_the_level_cap() {
        // On t in [-1, 1]: 2 + t is proved positive at once; 1 + t is 0 at its end, refused
        // without halving; t^2 + 1e-18 is positive but never proved so by 6 halvings (its
        // middle piece's coefficients straddle 0), so it reaches the cap and is refused: a crease,
        // never an accept.
        let line = |c: Vec<f64>| Poly {
            ds: 0,
            dt: c.len() - 1,
            c: c.into_iter().map(Ivl::from).collect(),
        };
        assert!(positive_on_line(&line(vec![2.0, 1.0]), 0));
        assert!(!positive_on_line(&line(vec![1.0, 1.0]), 0));
        assert!(!positive_on_line(&line(vec![1e-18, 0.0, 1.0]), 0));
    }

    #[test]
    fn a_domain_past_the_knots_is_refused_not_extended() {
        // The surface is its net over its knots only; past them it is no face's.
        let k = Kernel::default();
        assert_eq!(
            refusal(certify_flat(&k, &half_cone(), [[0.0, 3.0], [0.0, 1.0]])),
            Some(DevelopFailure::OffSurface { t: [0.0, 3.0] })
        );
        assert_eq!(
            refusal(certify_flat(&k, &half_cone(), [[0.0, 1.0], [-0.5, 1.0]])),
            Some(DevelopFailure::OffSurface { t: [-0.5, 1.0] })
        );
    }

    #[test]
    fn a_bumped_cone_far_from_the_origin_is_refused() {
        // At 1e5 from the origin the widening is about gamma(7) 1e5 = 8e-11 per coordinate; a
        // bump of 1e-6 is past it, so the cone is not taken as flat.
        let k = Kernel::default();
        assert!(matches!(
            refusal(certify_flat(
                &k,
                &far_bumped_cone(),
                [[0.0, 1.0], [0.0, 1.0]]
            )),
            Some(DevelopFailure::CurvatureNotZero { .. })
        ));
    }

    #[test]
    fn what_is_not_a_spline_is_refused() {
        let k = Kernel::default();
        let unit = [[0.0, 1.0], [0.0, 1.0]];
        let cylinder = Surface::Cylinder {
            frame: crate::eval::geometry::Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 1.0,
        };
        assert_eq!(
            refusal(certify_flat(&k, &cylinder, unit)),
            Some(DevelopFailure::NotSpline)
        );
        let Surface::RationalSpline {
            u_knots,
            v_knots,
            mut homogeneous,
        } = right_cone()
        else {
            panic!("right_cone is a rational spline");
        };
        if let Some(h) = homogeneous.get_mut(0).and_then(|row| row.get_mut(0)) {
            h[3] = -1.0;
        }
        assert_eq!(
            refusal(certify_flat(
                &k,
                &Surface::RationalSpline {
                    u_knots: u_knots.clone(),
                    v_knots: v_knots.clone(),
                    homogeneous,
                },
                unit
            )),
            Some(DevelopFailure::NotSpline)
        );
        let mut surface = right_cone();
        if let Surface::RationalSpline { homogeneous, .. } = &mut surface {
            homogeneous[1][0][0] = f64::NAN;
        }
        assert_eq!(
            refusal(certify_flat(&k, &surface, unit)),
            Some(DevelopFailure::NotSpline)
        );
        assert_eq!(
            refusal(certify_flat(
                &k,
                &right_cone(),
                [[0.0, f64::NAN], [0.0, 1.0]]
            )),
            Some(DevelopFailure::NotFinite)
        );
    }
}
