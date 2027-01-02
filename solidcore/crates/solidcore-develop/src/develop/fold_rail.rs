//! A B-spline wall unrolled once: its rail, its rulings and its flat as Taylor polynomials with a
//! proved remainder, cell by cell along u.
//!
//! The wall is ruled exactly: `R(u, s) = c(u) + s e(u)` with `c` a rail between its two rows of
//! controls and `e` the unit ruling. With `a` the unit of `c'` square to `e`, and `n = a × e`,
//! `c' = α e + β a`, `e' = ω a + δ n`, `a' = −ω e + τ n`, `n' = −δ e − τ a`, and the metric is
//! `(α du + ds)² + (β + s ω)² du² + s² δ² du²`. The flat `ψ(u, s) = C(u) + s E(u)` with
//! `E = (sin φ, cos φ)`, `E⊥ = (cos φ, −sin φ)`, `φ' = ω`, `C' = α E + β E⊥` has the first two terms, so the
//! fold `R ∘ ψ⁻¹` keeps every length but for a share of at most `½ (s δ / J)²`, `J = β + s ω`: no
//! bound on the wall's curvature is needed. `δ = det(e', c', e) / β` comes from the net's own rows.
//!
//! **A cell** holds each function's Taylor coefficients at its middle, enclosed, the last one over the
//! whole cell (Lagrange's remainder), and the pose of its flat, summed from the wall's start. The control
//! points are taken less a point near the wall first, one rounding each, so a wall far from the origin
//! is no worse known.
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §3-5 (ruled
//! surfaces); H. Pottmann and J. Wallner, *Computational Line Geometry* (2001), §5.1, §6.1; R. E. Moore,
//! *Interval Analysis* (1966) (Taylor forms).
//!
//! Deviations: no upstream counterpart. No recursion: cells are halved on a stack, at most
//! `HALVES` times.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use super::{finite, iv, within, Span, OP};
use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::blend::fillet_section::series::{v_add, v_scale, V3};
use crate::blend::fillet_section::station::Nurbs;
use crate::develop::edge::{cross, dot};
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::Result;

/// The highest power a polynomial has.
const TOP: usize = 10;
/// Most halvings of a knot span into cells.
const HALVES: u32 = 7;
/// A cell is small enough where its remainders are below this share of the wall's size.
const FINE: f64 = 1e-12;
/// The same for what bends the fold, over the cell: a curve's derivatives are bounded by it.
const BENT: f64 = 1e-10;
/// A cell this many times finer than asked could be twice as wide.
const WIDER: f64 = 1024.0;
/// A cell's polynomials hold this share of its width past it.
const PAST: f64 = 1e-6;

type Row = [Ivl; TOP + 1];

const ZERO: Ivl = Ivl::new(0.0, 0.0);
const NIL: Row = [ZERO; TOP + 1];

fn nth(row: &[Ivl], i: usize) -> Ivl {
    row.get(i).copied().unwrap_or(ZERO)
}

/// The row whose power `k`, to `top`, is `f(k, the powers before)`.
fn built(top: usize, f: impl Fn(usize, &Row) -> Ivl) -> Row {
    let mut out = NIL;
    for k in 0..=top.min(TOP) {
        let x = f(k, &out);
        if let Some(slot) = out.get_mut(k) {
            *slot = x;
        }
    }
    out
}

/// `Σ a_i b_(k − i)` for `i` from `from` to `k`.
fn folded(a: &Row, b: &Row, from: usize, k: usize) -> Ivl {
    let mut sum = ZERO;
    for i in from..=k {
        let (x, y) = (nth(a, i), nth(b, k - i));
        // Low degrees have many powers that are exactly 0.
        if x != ZERO && y != ZERO {
            sum = sum + x * y;
        }
    }
    sum
}

fn times(a: &Row, b: &Row, top: usize) -> Row {
    built(top, |k, _| folded(a, b, 0, k))
}

fn plus(a: &Row, b: &Row) -> Row {
    built(TOP, |k, _| nth(a, k) + nth(b, k))
}

fn minus(a: &Row, b: &Row) -> Row {
    built(TOP, |k, _| nth(a, k) - nth(b, k))
}

/// `a / b`, `b` proved off 0 by the caller.
fn over(a: &Row, b: &Row, top: usize) -> Row {
    let first = nth(b, 0);
    built(top, |k, q| (nth(a, k) - folded(b, q, 1, k)) / first)
}

/// `√a` of a value above 0.
fn root(a: &Row, top: usize) -> Row {
    let first = nth(a, 0).sqrt();
    built(top, |k, r| {
        if k == 0 {
            return first;
        }
        let mut sum = nth(a, k);
        for i in 1..k {
            sum = sum - nth(r, i) * nth(r, k - i);
        }
        sum / (iv(2.0) * first)
    })
}

/// The derivative, one power shorter.
fn rate(a: &Row) -> Row {
    built(TOP, |k, _| {
        if k == TOP {
            ZERO
        } else {
            nth(a, k + 1) * iv((k + 1) as f64)
        }
    })
}

/// The integral that is `first` at the middle.
fn integral(a: &Row, first: Ivl) -> Row {
    built(TOP, |k, _| match k.checked_sub(1) {
        None => first,
        Some(j) => nth(a, j) / iv(k as f64),
    })
}

/// A function on a cell: its powers at the middle, the last over the whole cell.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Model {
    row: Row,
    top: usize,
}

impl Model {
    fn new(at: &Row, over: &Row, top: usize) -> Model {
        let row = built(top, |k, _| nth(if k == top { over } else { at }, k));
        Model { row, top }
    }

    /// The value at `x` from the middle.
    fn at(&self, x: Ivl) -> Ivl {
        let powers = self.row.iter().take(self.top + 1).rev();
        powers.fold(ZERO, |sum, a| sum * x + *a)
    }

    /// The same in doubles.
    fn near(&self, x: f64) -> f64 {
        let powers = self.row.iter().take(self.top + 1).rev();
        powers.fold(0.0, |sum, a| sum * x + a.mid())
    }

    /// Its derivative of order `j` at `x`.
    fn rate(&self, j: usize, x: Ivl) -> Ivl {
        let mut sum = ZERO;
        for k in (j..=self.top).rev() {
            let falls: f64 = (0..j).map(|i| (k - i) as f64).product();
            sum = sum * x + nth(&self.row, k) * iv(falls);
        }
        sum
    }

    /// At most the remainder within `r` of the middle.
    fn left(&self, r: f64) -> f64 {
        let last = nth(&self.row, self.top);
        (0..self.top).fold(last.hi - last.lo, |x, _| x * r)
    }
}

/// `α, β, ω, τ, δ` and their first three derivatives by u, over some cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ranges(pub [[Ivl; 4]; 5]);

impl Ranges {
    pub(super) fn hull(&self, o: &Ranges) -> Ranges {
        let mut out = *self;
        for (a, b) in out.0.iter_mut().zip(&o.0) {
            for (x, y) in a.iter_mut().zip(b) {
                *x = x.hull(*y);
            }
        }
        out
    }
}

/// A turn and a shift of the flat: `E` turned by `phi`, and the origin's place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pose {
    pub phi: Ivl,
    pub o: [Ivl; 2],
}

/// `x E⊥ + y E` at the turn `phi`.
fn turned([x, y]: [Ivl; 2], phi: Ivl) -> [Ivl; 2] {
    let (s, c) = sin_cos_certified(phi);
    [x * c + y * s, y * c - x * s]
}

impl Pose {
    pub(super) const HOME: Pose = Pose {
        phi: ZERO,
        o: [ZERO; 2],
    };

    /// The point `q` of the flat this pose places.
    fn place(&self, q: [Ivl; 2]) -> [Ivl; 2] {
        let ([a, b], [x, y]) = (self.o, turned(q, self.phi));
        [a + x, b + y]
    }

    /// The pose `inner` of the flat this one places.
    pub(super) fn then(&self, inner: &Pose) -> Pose {
        Pose {
            phi: self.phi + inner.phi,
            o: self.place(inner.o),
        }
    }

    /// The pose that undoes this one.
    pub(super) fn back(&self) -> Pose {
        let phi = ZERO - self.phi;
        let [x, y] = turned(self.o, phi);
        Pose {
            phi,
            o: [ZERO - x, ZERO - y],
        }
    }
}

/// A part of a knot span of the wall, unrolled.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cell {
    /// Its knot span, by its place among the wall's.
    pub span: usize,
    pub mid: f64,
    /// Its ends from the middle.
    pub ends: [f64; 2],
    rail: [Model; 3],
    ruling: [Model; 3],
    side: [Model; 3],
    /// `φ` from the middle's, its sine and cosine, and the flat rail in the middle's frame.
    turn: Model,
    sin: Model,
    cos: Model,
    flat: [Model; 2],
    shape: [Model; 5],
    /// How long the ruling is between the wall's two rows, and the rail's share of the way.
    long: Model,
    share: f64,
    pose: Pose,
}

/// A place of the wall, enclosed: in space and in the flat.
pub(super) struct Place {
    pub p: V3<Ivl>,
    pub e: V3<Ivl>,
    pub a: V3<Ivl>,
    pub n: V3<Ivl>,
    pub flat: [Ivl; 2],
    pub phi: Ivl,
    /// `β + s ω`, and `s δ`.
    pub wide: Ivl,
    pub off: Ivl,
}

/// Where a flat point lies by a cell, in doubles: on it, at `x` and `s`, or past an end, by how far.
pub(super) enum Found {
    On { x: f64, s: f64 },
    Past { up: bool, by: f64, s: f64 },
}

impl Cell {
    pub(super) fn end(&self, up: bool) -> f64 {
        let [lo, hi] = self.ends;
        if up {
            hi
        } else {
            lo
        }
    }

    /// What its flat is known to, `size` from its rail.
    pub(super) fn known(&self, size: f64) -> f64 {
        let wide = |x: Ivl| x.hi - x.lo;
        let [x, y] = self.pose.o.map(wide);
        x + y + size * wide(self.pose.phi)
    }

    /// Where the wall's two rows lie along the ruling at `x` from the middle, but for one at the tip.
    pub(super) fn rows(&self, x: f64) -> impl Iterator<Item = f64> {
        let [_, beta, omega, ..] = self.shape.each_ref().map(|f| f.near(x));
        let long = self.long.near(x);
        let rows = [-self.share * long, (1.0 - self.share) * long];
        rows.into_iter()
            .filter(move |s| beta + s * omega > NARROW * beta)
    }

    /// About the most a length on the wall differs from its flat's, as a share of it (module docs): read at
    /// [`READ`] rulings on the wall's two rows, in doubles, and not next to where the rulings meet. What a
    /// curve is allowed is proved by each of its steps.
    pub(super) fn stretch(&self) -> f64 {
        let [lo, hi] = self.ends;
        let mut most: f64 = 0.0;
        for i in 0..READ {
            let x = lo + (hi - lo) * (f64::from(i) / f64::from(READ - 1));
            let [_, beta, omega, _, delta] = self.shape.each_ref().map(|f| f.near(x));
            for s in self.rows(x) {
                let share = s * delta / (beta + s * omega);
                most = most.max(0.5 * share * share);
            }
        }
        most
    }

    /// Its rulings' directions, summed over its width along the rail by Gauss' rule, as near as the cell's
    /// polynomials are known.
    pub(super) fn leans(&self) -> Vec3 {
        let [lo, hi] = self.ends;
        let [_, beta, ..] = &self.shape;
        let (mid, half) = (0.5 * (lo + hi), 0.5 * (hi - lo));
        GAUSS.iter().fold(Vec3::ZERO, |sum, (at, weight)| {
            let x = mid + half * at;
            sum + self.along_at(x) * (beta.near(x) * weight * half)
        })
    }

    /// About how wide it is along the rail.
    pub(super) fn across(&self) -> f64 {
        let [lo, hi] = self.ends;
        let [_, beta, ..] = &self.shape;
        beta.near(0.0) * (hi - lo)
    }

    /// The unit direction of the ruling at `x` from the middle, in doubles.
    pub(super) fn along_at(&self, x: f64) -> Vec3 {
        let [x, y, z] = self.ruling.each_ref().map(|f| f.near(x));
        Vec3::new(x, y, z)
    }

    pub(super) fn ranges(&self) -> Ranges {
        let [lo, hi] = self.ends;
        let past = PAST * (hi - lo);
        let x = Ivl::new(lo - past, hi + past);
        Ranges(self.shape.each_ref().map(|f| {
            let of = |j: usize| f.rate(j, x);
            [of(0), of(1), of(2), of(3)]
        }))
    }

    /// The place at `x` from the middle and `s` along the ruling, the wall's own flat placed by `base`.
    pub(super) fn place(&self, base: &Pose, x: f64, s: f64) -> Place {
        let (x, s) = (iv(x), iv(s));
        let v = |m: &[Model; 3]| {
            let [x, y, z] = m.each_ref().map(|f| f.at(x));
            V3 { x, y, z }
        };
        let (e, a) = (v(&self.ruling), v(&self.side));
        let [_, beta, omega, _, delta] = self.shape.each_ref().map(|f| f.at(x));
        let [fx, fy] = self.flat.each_ref().map(|f| f.at(x));
        let local = [fx + s * self.sin.at(x), fy + s * self.cos.at(x)];
        let pose = base.then(&self.pose);
        Place {
            p: v_add(v(&self.rail), v_scale(e, s)),
            e,
            a,
            n: cross(a, e),
            flat: pose.place(local),
            phi: pose.phi + self.turn.at(x),
            wide: beta + s * omega,
            off: s * delta,
        }
    }

    /// Where `p` of the wall's own flat placed by `base` lies: along the cell the distance of `p` from the
    /// ruling's line falls wherever the wall is regular, so one bracket holds the one place.
    pub(super) fn find(&self, base: &Pose, p: [f64; 2]) -> Found {
        let pose = base.then(&self.pose);
        let ([px, py], [ox, oy]) = (p, pose.o.map(Ivl::mid));
        let (sin, cos) = sin_cos_certified(iv(pose.phi.mid()));
        let (sin, cos) = (sin.mid(), cos.mid());
        let (dx, dy) = (px - ox, py - oy);
        let (qx, qy) = (dx * cos - dy * sin, dx * sin + dy * cos);
        let at = |x: f64| {
            let [fx, fy] = self.flat.each_ref().map(|f| f.near(x));
            let (s, c) = (self.sin.near(x), self.cos.near(x));
            let (rx, ry) = (qx - fx, qy - fy);
            (rx * c - ry * s, rx * s + ry * c)
        };
        let [mut lo, mut hi] = self.ends;
        let ((below, s0), (above, s1)) = (at(lo), at(hi));
        if above > 0.0 {
            return Found::Past {
                up: true,
                by: above,
                s: s1,
            };
        }
        if below < 0.0 {
            return Found::Past {
                up: false,
                by: -below,
                s: s0,
            };
        }
        let [_, beta, omega, ..] = &self.shape;
        let mut x = lo + (hi - lo) * (below / (below - above));
        if !(lo < x && x < hi) {
            x = 0.5 * (lo + hi);
        }
        let mut s = s0;
        for _ in 0..STEPS {
            let (off, along) = at(x);
            s = along;
            if off > 0.0 {
                lo = x;
            } else {
                hi = x;
            }
            let step = x + off / (beta.near(x) + s * omega.near(x));
            let next = if lo <= step && step <= hi {
                step
            } else {
                0.5 * (lo + hi)
            };
            if next == x || (next - x).abs() <= f64::EPSILON * (hi.abs() + lo.abs()) {
                break;
            }
            x = next;
        }
        Found::On { x, s }
    }

    /// How far `p` lies past the ruling at the end `up`, the way u grows.
    pub(super) fn past(&self, base: &Pose, up: bool, p: [f64; 2]) -> f64 {
        let end = self.place(base, self.end(up), 0.0);
        let ([px, py], [cx, cy]) = (p, end.flat.map(Ivl::mid));
        let (s, c) = sin_cos_certified(iv(end.phi.mid()));
        (px - cx) * c.mid() - (py - cy) * s.mid()
    }

    /// How far along the ruling `x` from the middle the point `p` lies.
    pub(super) fn along(&self, p: Vec3, x: f64) -> f64 {
        let [cx, cy, cz] = self.rail.each_ref().map(|f| f.near(x));
        (p - Vec3::new(cx, cy, cz)).dot(self.along_at(x))
    }
}

/// The places and weights of Gauss' rule of five points on [-1, 1].
const GAUSS: [(f64, f64); 5] = [
    (-0.906_179_845_938_664, 0.236_926_885_056_189_1),
    (-0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
    (0.0, 0.568_888_888_888_888_9),
    (0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
    (0.906_179_845_938_664, 0.236_926_885_056_189_1),
];
/// Rulings of a cell at which its stretch is read.
const READ: u32 = 5;
/// Narrower than this share of its width at the rail, the wall is as good as at its tip: what it stretches
/// and creases by there each step proves for itself.
const NARROW: f64 = 1e-3;

/// Most steps of a place's solve: a bisection of a cell to its last bit.
const STEPS: usize = 60;

/// The two rows of a net over a knot span as polynomials about a middle: `[x w, y w, z w, w]`.
type Net = [Vec<Ivl>; 4];

/// The row `j` of the net over the span `ku` about `m`, `about` taken off.
fn row_at(net: &Nurbs, ku: usize, j: usize, m: f64, about: Vec3) -> Option<Net> {
    let p = net.p;
    let knot = |i: usize| net.u.get(i).copied().map(iv);
    let first = ku.checked_sub(p)?;
    let mut ctrl: Vec<[Ivl; 4]> = Vec::new();
    for i in first..=ku {
        let from = i.checked_mul(net.nv)?.checked_add(j)?.checked_mul(4)?;
        let [x, y, z, w] = net.pw.get(from..)?.first_chunk::<4>()?.map(iv);
        let [ax, ay, az] = about.to_array().map(iv);
        ctrl.push([x - ax * w, y - ay * w, z - az * w, w]);
    }
    let mut out: Net = Default::default();
    let mut scale = iv(1.0);
    for k in 0..=p {
        // The derivative of order `k`: degree `q`, its controls on the span.
        let q = p - k;
        let mut d = ctrl.clone();
        for l in 1..=q {
            let mut next = Vec::new();
            for (i, pair) in d.windows(2).enumerate() {
                let (lo, hi) = (knot(ku - q + l + i)?, knot(ku + 1 + i)?);
                let share = (iv(m) - lo) / (hi - lo);
                let [a, b] = pair else { return None };
                next.push(mixed(a, b, share));
            }
            d = next;
        }
        let value = d.first()?;
        for (row, x) in out.iter_mut().zip(value) {
            row.push(*x * scale);
        }
        scale = scale / iv((k + 1) as f64);
        let mut next = Vec::new();
        for (i, pair) in ctrl.windows(2).enumerate() {
            let wide = knot(ku + 1 + i)? - knot(ku + 1 + i - q)?;
            let [a, b] = pair else { return None };
            let f = iv(q as f64) / wide;
            let mut one = *b;
            for (x, y) in one.iter_mut().zip(a) {
                *x = (*x - *y) * f;
            }
            next.push(one);
        }
        ctrl = next;
    }
    Some(out)
}

fn mixed(a: &[Ivl; 4], b: &[Ivl; 4], share: Ivl) -> [Ivl; 4] {
    let mut out = *a;
    for (x, y) in out.iter_mut().zip(b) {
        *x = *x + (*y - *x) * share;
    }
    out
}

/// The powers of a polynomial about each point within `x` of its middle.
fn spread(row: &[Ivl], x: Ivl) -> Row {
    built(TOP, |k, _| {
        let mut sum = ZERO;
        for i in (k..row.len()).rev() {
            sum = sum * x + nth(row, i) * iv(ways(i, k));
        }
        sum
    })
}

/// A function's powers at the middle of a cell, and about each of its points.
#[derive(Clone, Copy)]
struct Two {
    at: Row,
    all: Row,
}

type Twos = [Two; 3];

impl Two {
    fn by(f: impl Fn(&dyn Fn(&Two) -> Row) -> Row) -> Two {
        Two {
            at: f(&|t| t.at),
            all: f(&|t| t.all),
        }
    }

    fn plus(&self, o: &Two) -> Two {
        Two::by(|of| plus(&of(self), &of(o)))
    }

    fn minus(&self, o: &Two) -> Two {
        Two::by(|of| minus(&of(self), &of(o)))
    }

    fn times(&self, o: &Two, top: usize) -> Two {
        Two::by(|of| times(&of(self), &of(o), top))
    }

    fn over(&self, o: &Two, top: usize) -> Two {
        Two::by(|of| over(&of(self), &of(o), top))
    }

    fn rate(&self) -> Two {
        Two::by(|of| rate(&of(self)))
    }

    /// The powers about each point no wider than those at the middle and the last one say (Taylor's
    /// formula), or as they are: what is made of them stays narrow. `x` is the cell from its middle.
    fn tight(self, top: usize, x: Ivl) -> Two {
        let all = built(top, |k, _| {
            let own = nth(&self.all, k);
            let mut sum = own;
            if k < top {
                sum = nth(&self.all, top) * iv(ways(top, k));
                for i in (k..top).rev() {
                    sum = sum * x + nth(&self.at, i) * iv(ways(i, k));
                }
            }
            // Both hold it.
            Ivl::new(own.lo.max(sum.lo), own.hi.min(sum.hi))
        });
        Two { at: self.at, all }
    }
}

/// The ways to take `k` of `n`.
fn ways(n: usize, k: usize) -> f64 {
    let ways: f64 = (0..k).map(|j| (n - j) as f64 / (j + 1) as f64).product();
    ways.round()
}

fn dots(a: &Twos, b: &Twos, top: usize) -> Two {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    ax.times(bx, top)
        .plus(&ay.times(by, top))
        .plus(&az.times(bz, top))
}

fn crossed([ax, ay, az]: &Twos, [bx, by, bz]: &Twos, top: usize) -> Twos {
    let one = |p: &Two, q: &Two, r: &Two, s: &Two| p.times(q, top).minus(&r.times(s, top));
    [
        one(ay, bz, az, by),
        one(az, bx, ax, bz),
        one(ax, by, ay, bx),
    ]
}

/// The functions of a cell as powers.
struct Powers {
    rail: Twos,
    ruling: Twos,
    side: Twos,
    turn: Two,
    sin: Two,
    cos: Two,
    flat: [Two; 2],
    shape: [Two; 5],
    long: Two,
}

/// They from the two rows, the rail the share `rail` of the way from the first to the second, over `x`
/// about the middle; `None` where the wall isn't proved regular along the rail.
fn powers([a, b]: [&Net; 2], rail: f64, x: Ivl) -> Option<Powers> {
    let points = |net: &Net| {
        let [px, py, pz, w] = net.each_ref().map(|r| Two {
            at: spread(r, ZERO),
            all: spread(r, x),
        });
        let one = |r: Two| r.over(&w, TOP).tight(TOP, x);
        (nth(&w.all, 0).lo > 0.0).then(|| [px, py, pz].map(one))
    };
    let above = |t: &Two| nth(&t.all, 0).lo > 0.0;
    let square_root = |t: &Two, top: usize| Two::by(|of| root(&of(t), top)).tight(top, x);
    let (a, b) = (points(a)?, points(b)?);
    let ([ax, ay, az], [bx, by, bz]) = (&a, &b);
    let chord = [bx.minus(ax), by.minus(ay), bz.minus(az)];
    let long = dots(&chord, &chord, TOP).tight(TOP, x);
    if !above(&long) {
        return None;
    }
    let long = square_root(&long, TOP);
    let e = chord.each_ref().map(|r| r.over(&long, TOP).tight(TOP, x));
    let part = |r: &Two| Two::by(|of| built(TOP, |k, _| nth(&of(r), k) * iv(rail)));
    let [dx, dy, dz] = chord.each_ref().map(part);
    let c = [ax.plus(&dx), ay.plus(&dy), az.plus(&dz)];
    let (dc, de) = (c.each_ref().map(Two::rate), e.each_ref().map(Two::rate));
    let top = TOP - 1;
    let alpha = dots(&dc, &e, top).tight(top, x);
    let [ex, ey, ez] = e.each_ref().map(|r| r.times(&alpha, top));
    let [cx, cy, cz] = &dc;
    let aside = [cx.minus(&ex), cy.minus(&ey), cz.minus(&ez)];
    let beta = dots(&aside, &aside, top).tight(top, x);
    if !above(&beta) {
        return None;
    }
    let beta = square_root(&beta, top);
    let side = aside.each_ref().map(|r| r.over(&beta, top).tight(top, x));
    let n = crossed(&side, &e, top);
    let omega = dots(&de, &side, top).tight(top, x);
    let delta = dots(&de, &n, top).tight(top, x);
    let tau = dots(&side.each_ref().map(Two::rate), &n, top - 1).tight(top - 1, x);
    // What is 0 at the middle, from its rate.
    let from = |f: &Two| Two {
        at: integral(&f.at, ZERO),
        all: integral(&f.all, nth(&f.all, 0) * x),
    };
    let turn = from(&omega);
    let circle = |omega: &Row, turn: &Row| {
        let (s0, c0) = sin_cos_certified(nth(turn, 0));
        let (mut sin, mut cos) = (built(0, |_, _| s0), built(0, |_, _| c0));
        for k in 1..=TOP {
            let by = iv(k as f64);
            let s = folded(omega, &cos, 0, k - 1) / by;
            let c = ZERO - folded(omega, &sin, 0, k - 1) / by;
            if let Some((a, b)) = sin.get_mut(k).zip(cos.get_mut(k)) {
                (*a, *b) = (s, c);
            }
        }
        [sin, cos]
    };
    let ([s0, c0], [s1, c1]) = (circle(&omega.at, &turn.at), circle(&omega.all, &turn.all));
    let (sin, cos) = (Two { at: s0, all: s1 }, Two { at: c0, all: c1 });
    let flat = [
        alpha.times(&sin, top).plus(&beta.times(&cos, top)),
        alpha.times(&cos, top).minus(&beta.times(&sin, top)),
    ];
    Some(Powers {
        rail: c,
        ruling: e,
        side,
        turn,
        sin,
        cos,
        flat: flat.map(|f| from(&f)),
        shape: [alpha, beta, omega, tau, delta],
        long,
    })
}

fn cell(net: &Nurbs, at: (usize, Span), u: [f64; 2], rail: f64, about: Vec3) -> Option<Cell> {
    let ((span, Span { ku, .. }), [lo, hi]) = (at, u);
    let mid = 0.5 * (lo + hi);
    let ends = [lo - mid, hi - mid];
    let half = (hi - lo) * (0.5 + 2.0 * PAST);
    let rows = [
        row_at(net, ku, 0, mid, about)?,
        row_at(net, ku, 1, mid, about)?,
    ];
    let made = powers(rows.each_ref(), rail, within(half))?;
    let of = |f: Two, top: usize| Model::new(&f.at, &f.all, top);
    let [alpha, beta, omega, tau, delta] = made.shape;
    let top = TOP - 1;
    Some(Cell {
        span,
        mid,
        ends,
        rail: made.rail.map(|f| of(f, TOP)),
        ruling: made.ruling.map(|f| of(f, TOP)),
        side: made.side.map(|f| of(f, top)),
        turn: of(made.turn, TOP),
        sin: of(made.sin, TOP),
        cos: of(made.cos, TOP),
        flat: made.flat.map(|f| of(f, TOP)),
        shape: [
            of(alpha, top),
            of(beta, top),
            of(omega, top),
            of(tau, top - 1),
            of(delta, top),
        ],
        long: of(made.long, TOP),
        share: rail,
        pose: Pose::HOME,
    })
}

/// The wall of `net` (two rows of controls along v) over its `spans`, unrolled from its first ruling on,
/// `about` taken off; and the pose at its end. `size` is about how far it reaches. `None` where no rail is
/// proved regular.
///
/// # Errors
/// `Cancelled`, asked at each span for each rail tried, and at each cell.
pub(super) fn unroll(
    k: &Kernel,
    net: &Nurbs,
    spans: &[Span],
    size: f64,
    about: Vec3,
) -> Result<Option<(Vec<Cell>, Pose)>> {
    // Half way up, from where the wall's two rows are nearest, unless the wall is much narrower there
    // than along a row: near a cone's tip.
    let narrowest = |rail: f64| -> Result<(f64, f64)> {
        let mut least = f64::INFINITY;
        for (i, span) in spans.iter().enumerate() {
            k.check_cancelled(OP)?;
            let m = 0.5 * (span.u[0] + span.u[1]);
            let one = cell(net, (i, *span), [m, m], rail, about);
            least = least.min(one.map_or(0.0, |c| c.shape[1].near(0.0)));
        }
        Ok((least, rail))
    };
    let tried = [narrowest(0.5)?, narrowest(0.0)?, narrowest(1.0)?];
    let most = tried.iter().map(|(wide, _)| *wide).fold(0.0, f64::max);
    let found = tried.into_iter().find(|(wide, _)| *wide >= 0.4 * most);
    let Some((_, rail)) = found else {
        return Ok(None);
    };
    let mut cells: Vec<Cell> = Vec::new();
    let mut pose = Pose::HOME;
    let mut before = 0;
    for (i, span) in spans.iter().enumerate() {
        let [lo, hi] = span.u;
        let mut todo = vec![([lo, hi], 0_u32)];
        while let Some((u, level)) = todo.pop() {
            // As wide as the last one, or twice where that was far finer than asked.
            if level < before {
                let m = 0.5 * (u[0] + u[1]);
                todo.push(([m, u[1]], level + 1));
                todo.push(([u[0], m], level + 1));
                continue;
            }
            k.check_cancelled(OP)?;
            let made = cell(net, (i, *span), u, rail, about);
            let half = 0.5 * (u[1] - u[0]);
            // Its largest remainder, as a share of what is asked.
            let left = made.as_ref().map_or(f64::INFINITY, |c| {
                let long = c.rail.iter().chain(&c.flat).map(|f| f.left(half) / size);
                let turns = c.ruling.iter().chain([&c.turn, &c.sin, &c.cos]);
                let turns = turns.map(|f| f.left(half));
                let most = long.chain(turns).fold(0.0, f64::max) / FINE;
                let [alpha, beta, omega, tau, delta] = &c.shape;
                let bends = [omega, tau, delta].map(|f| f.left(half) * half);
                let speeds = [alpha, beta].map(|f| f.left(half) * half / size);
                let bends = bends.into_iter().chain(speeds).fold(0.0, f64::max);
                most.max(bends / BENT)
            });
            let (fine, room) = (left <= 1.0, left <= 1.0 / WIDER);
            let m = 0.5 * (u[0] + u[1]);
            if !fine && level < HALVES && u[0] < m && m < u[1] {
                todo.push(([m, u[1]], level + 1));
                todo.push(([u[0], m], level + 1));
                continue;
            }
            let Some(mut made) = made else {
                return Ok(None);
            };
            before = if room { level.saturating_sub(1) } else { level };
            // From the pose at its start to that at its middle, and on to its end.
            let [a, b] = made.ends.map(iv);
            let to = |x: Ivl| Pose {
                phi: made.turn.at(x),
                o: made.flat.each_ref().map(|f| f.at(x)),
            };
            let (start, end) = (to(a), to(b));
            made.pose = pose.then(&start.back());
            pose = made.pose.then(&end);
            let whole = made.pose.o.into_iter().all(Ivl::is_finite) && made.pose.phi.is_finite();
            let regular = made.ranges().0.iter().flatten().all(|x| x.is_finite());
            if !(whole && regular && finite(made.place(&Pose::HOME, 0.0, 0.0).p)) {
                return Ok(None);
            }
            cells.push(made);
        }
    }
    Ok((!cells.is_empty()).then_some((cells, pose)))
}

/// How the wall's tangent planes differ over the line between two cells, where their rulings are one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Kink {
    /// At most how far `a` and the ruling jump, and so `n` by both together.
    turn: f64,
    /// At most how far the rail and the ruling jump: nothing but rounding at a knot line, and what a round wall
    /// is off closing at its seam.
    gap: [f64; 2],
    /// `β, ω, δ` on either side.
    sides: [[Ivl; 3]; 2],
}

impl Kink {
    /// Between the end of one cell and the start of the next.
    pub(super) fn between(before: &Cell, after: &Cell) -> Kink {
        let side = |cell: &Cell, up: bool| {
            let at = iv(cell.end(up));
            let [_, beta, omega, _, delta] = cell.shape.each_ref().map(|f| f.at(at));
            let at = cell.place(&Pose::HOME, cell.end(up), 0.0);
            ([at.a, at.e, at.p], [beta, omega, delta])
        };
        let ((a, one), (b, two)) = (side(before, true), side(after, false));
        let ([a0, e0, p0], [a1, e1, p1]) = (a, b);
        let apart = |a: V3<Ivl>, b: V3<Ivl>| {
            let d = v_add(a, v_scale(b, iv(-1.0)));
            dot(d, d).sqrt().hi
        };
        let tipped = apart(e0, e1);
        Kink {
            turn: apart(a0, a1) + tipped,
            gap: [apart(p0, p1), tipped],
            sides: [one, two],
        }
    }

    /// At most how far the wall's points on either side are apart at `s` along the ruling.
    pub(super) fn gap(&self, s: Ivl) -> f64 {
        let [rail, ruling] = self.gap;
        (rail + s.mag() * ruling) * (1.0 + 1e-15)
    }

    /// At most the angle between the tangent planes at `s` along the ruling: a unit rate across it goes
    /// on along `a + (s δ / J) n`, whose jump is what `a` and `n` jump by, and the difference of
    /// the two `s δ / J`. `None` where the wall isn't proved regular.
    pub(super) fn at(&self, s: Ivl) -> Option<f64> {
        let [[b0, w0, d0], [b1, w1, d1]] = self.sides;
        let (wide0, wide1) = (b0 + s * w0, b1 + s * w1);
        if !(wide0.lo > 0.0 && wide1.lo > 0.0) {
            return None;
        }
        let differ = (d0 * b1 - d1 * b0) + s * (d0 * w1 - d1 * w0);
        let apart = s * differ / (wide0 * wide1);
        let tilt = (s * d1 / wide1).mag();
        let all = (self.turn * (1.0 + tilt) + apart.mag()) * (1.0 + 1e-15);
        all.is_finite().then_some(all)
    }
}

/// The hull of the ranges of the cells `these`.
pub(super) fn ranges<'a>(these: impl Iterator<Item = &'a Ranges>) -> Option<Ranges> {
    these.fold(None, |sum: Option<Ranges>, one| {
        Some(sum.map_or(*one, |sum| sum.hull(one)))
    })
}
