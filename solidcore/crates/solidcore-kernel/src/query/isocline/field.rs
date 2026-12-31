//! The angle of a surface's normal over its parameters, as polynomials: what
//! [`super::search`] proves its answers on.
//!
//! On a Bezier patch `S = A / w` the vector `N = w (A_u x A_v) + w_v (A x A_u) + w_u (A_v x A)`
//! is a polynomial along the normal, so its Bernstein coefficients bound where the normal
//! can point: it lies in their hull. A side of the patch that is one point of the surface (the pole
//! of a sphere, a cone's tip) makes `N` zero there; the factor is divided out, so the normal
//! goes on being known at the point.
//!
//! The function whose zeros are looked for is `F = N . d - s |N|`, for a unit direction `d`
//! and a sine `s` of 0 or more. `F > 0` says that `N` lies inside the round cone about
//! `d` whose sides have the angle: a convex set, so one test of the coefficients proves it
//! for the patch. `F < 0` is proved by a plane that touches the cone and has every coefficient on
//! its other side.
//!
//! A line between two patches along which the normal jumps is a crease. The surface is searched on each
//! side of it by itself ([`Field::zone`]), as two faces are that meet along an edge: where the
//! angle jumps over the one looked for there, neither side has it.

use std::collections::BTreeMap;

use cad_geom::interval::Ivl;

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::nurbs::math::NOW;
use crate::nurbs::srf_basic::Surface as Nurb;
use crate::nurbs::srf_tool::p1::decompose_to_bez_with_poll;

const OP: &str = "query::isocline::field::Field::new";
/// A coefficient this small beside the largest one is rounding.
const ROUNDING: f64 = 1e-13;
/// A side of a patch whose coefficients are this small beside the largest is a point.
const POINT_SIDE: f64 = 1e-11;
/// How far the angle's defining polynomial may be from zero, beside the normal's length, on a
/// patch that has the angle everywhere.
const EVERYWHERE: f64 = 1e-11;
/// The sine of the normal's turn over a line between two patches from which the line is a crease.
const CREASE: f64 = 1e-9;

/// A rectangle of parameters `[u0, u1, v0, v1]`.
pub(super) type Rect = [f64; 4];

/// A direction in the parameters: which one runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Run {
    /// `u` runs, `v` is held or solved for.
    U,
    /// `v` runs.
    V,
}

impl Run {
    pub(super) const fn other(self) -> Self {
        match self {
            Self::U => Self::V,
            Self::V => Self::U,
        }
    }

    /// The point whose running parameter is `t` and whose other one is `x`.
    pub(super) const fn uv(self, t: f64, x: f64) -> [f64; 2] {
        match self {
            Self::U => [t, x],
            Self::V => [x, t],
        }
    }

    /// The parts of `uv`: the running parameter, the other one.
    pub(super) const fn of(self, uv: [f64; 2]) -> [f64; 2] {
        match self {
            Self::U => uv,
            Self::V => [uv[1], uv[0]],
        }
    }

    /// The range of the running parameter over `r`.
    pub(super) const fn range(self, r: &Rect) -> [f64; 2] {
        match self {
            Self::U => [r[0], r[1]],
            Self::V => [r[2], r[3]],
        }
    }

    /// The rectangle whose running parameter has the range `t` and whose other one has `x`.
    pub(super) const fn rect(self, t: [f64; 2], x: [f64; 2]) -> Rect {
        match self {
            Self::U => [t[0], t[1], x[0], x[1]],
            Self::V => [x[0], x[1], t[0], t[1]],
        }
    }
}

/// The Bernstein coefficients of a polynomial of `u` and `v` on the unit square: rows along
/// `u`, each with those along `v`.
#[derive(Clone, Debug)]
struct Net<T>(Vec<Vec<T>>);

/// A coefficient: a number or a vector.
trait Value: Copy {
    const ZERO: Self;
    fn plus(self, other: Self) -> Self;
    fn times(self, by: f64) -> Self;
}

impl Value for f64 {
    const ZERO: Self = 0.0;
    fn plus(self, other: Self) -> Self {
        self + other
    }
    fn times(self, by: f64) -> Self {
        self * by
    }
}

impl Value for Vec3 {
    const ZERO: Self = Self::ZERO;
    fn plus(self, other: Self) -> Self {
        self + other
    }
    fn times(self, by: f64) -> Self {
        self * by
    }
}

fn unit(v: Vec3) -> Option<Vec3> {
    v.length_and_unit().map(|(_, u)| u)
}

/// A unit vector square to the unit vector `d`: from the axis `d` has least of, which is never along it.
fn square_to(d: Vec3) -> Option<Vec3> {
    let [x, y, z] = [d.x.abs(), d.y.abs(), d.z.abs()];
    let axis = if x <= y && x <= z {
        Vec3::X
    } else if y <= z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    unit(axis.cross(d))
}

fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// The coefficients of a line of a net over `[a, b]` of its own `[0, 1]`.
fn cut_line<T: Value>(c: &mut [T], a: f64, b: f64) {
    // the part up to b
    let n = c.len();
    for step in 1..n {
        for i in (step..n).rev() {
            let low = i.checked_sub(1).and_then(|j| c.get(j).copied());
            if let (Some(low), Some(x)) = (low, c.get_mut(i)) {
                *x = low.times(1.0 - b).plus(x.times(b));
            }
        }
    }
    // of that, the part from a
    let t = if b > 0.0 { a / b } else { 0.0 };
    for step in 1..n {
        for i in 0..n - step {
            let high = c.get(i + 1).copied();
            if let (Some(high), Some(x)) = (high, c.get_mut(i)) {
                *x = x.times(1.0 - t).plus(high.times(t));
            }
        }
    }
}

fn line_at<T: Value>(c: &[T], t: f64) -> T {
    let mut c = c.to_vec();
    let mut n = c.len();
    while n > 1 {
        for i in 0..n - 1 {
            let high = c.get(i + 1).copied();
            if let (Some(high), Some(x)) = (high, c.get_mut(i)) {
                *x = x.times(1.0 - t).plus(high.times(t));
            }
        }
        n -= 1;
    }
    c.first().copied().unwrap_or(T::ZERO)
}

/// The coefficients of the derivative of a line.
fn slope<T: Value>(c: &[T]) -> Vec<T> {
    let n = c.len().saturating_sub(1) as f64;
    if c.len() < 2 {
        return vec![T::ZERO];
    }
    c.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(b.plus(a.times(-1.0)).times(n)),
            _ => None,
        })
        .collect()
}

impl<T: Value> Net<T> {
    fn degrees(&self) -> [usize; 2] {
        let row = self.0.first().map_or(0, Vec::len);
        [self.0.len().saturating_sub(1), row.saturating_sub(1)]
    }

    fn all(&self) -> impl Iterator<Item = &T> + '_ {
        self.0.iter().flatten()
    }

    fn turned(&self) -> Self {
        let columns = self.0.first().map_or(0, Vec::len);
        Self(
            (0..columns)
                .map(|j| self.0.iter().filter_map(|r| r.get(j).copied()).collect())
                .collect(),
        )
    }

    fn map<S: Value>(&self, f: impl Fn(T) -> S) -> Net<S> {
        Net(self
            .0
            .iter()
            .map(|r| r.iter().map(|x| f(*x)).collect())
            .collect())
    }

    fn along_v(&self) -> Self {
        Self(self.0.iter().map(|r| slope(r)).collect())
    }

    fn along_u(&self) -> Self {
        self.turned().along_v().turned()
    }

    fn cut(&self, [u0, u1, v0, v1]: Rect) -> Self {
        let mut rows = self.0.clone();
        for r in &mut rows {
            cut_line(r, v0, v1);
        }
        let mut turned = Self(rows).turned();
        for r in &mut turned.0 {
            cut_line(r, u0, u1);
        }
        turned.turned()
    }

    fn at(&self, [u, v]: [f64; 2]) -> T {
        let column: Vec<T> = self.0.iter().map(|r| line_at(r, v)).collect();
        line_at(&column, u)
    }

    fn sum(&self, other: &Self) -> Self {
        Self(
            self.0
                .iter()
                .zip(&other.0)
                .map(|(a, b)| a.iter().zip(b).map(|(x, y)| x.plus(*y)).collect())
                .collect(),
        )
    }

    /// The product by `f` of the values, `f` linear in each.
    fn product<A: Value, B: Value>(a: &Net<A>, b: &Net<B>, f: impl Fn(A, B) -> T) -> Self {
        let ([m, n], [p, q]) = (a.degrees(), b.degrees());
        let mut out = vec![vec![T::ZERO; n + q + 1]; m + p + 1];
        for (i, ra) in a.0.iter().enumerate() {
            for (k, rb) in b.0.iter().enumerate() {
                let row = binomial(m, i) * binomial(p, k) / binomial(m + p, i + k);
                let Some(to) = out.get_mut(i + k) else {
                    continue;
                };
                for (j, x) in ra.iter().enumerate() {
                    for (l, y) in rb.iter().enumerate() {
                        let c = row * binomial(n, j) * binomial(q, l) / binomial(n + q, j + l);
                        if let Some(z) = to.get_mut(j + l) {
                            *z = z.plus(f(*x, *y).times(c));
                        }
                    }
                }
            }
        }
        Self(out)
    }
}

impl Net<Vec3> {
    fn largest(&self) -> f64 {
        self.all().fold(0.0, |m, x| m.max(x.length()))
    }

    /// An enclosure of its values over `part` of the unit square, by coordinate.
    fn hull(&self, part: Rect) -> [Ivl; 3] {
        let pad = ROUNDING * self.largest();
        let cut = self.cut(part);
        let side = |of: fn(&Vec3) -> f64| {
            let (lo, hi) = (cut.all().map(of))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                    (lo.min(x), hi.max(x))
                });
            Ivl::new(lo - pad, hi + pad)
        };
        [side(|p| p.x), side(|p| p.y), side(|p| p.z)]
    }

    /// Without the factors `u`, `1 - u`, `v` and `1 - v` it has.
    fn without_point_sides(mut self) -> Self {
        for _ in 0..2 {
            self = self.without_point_rows().turned();
        }
        self
    }

    fn without_point_rows(mut self) -> Self {
        let none = self.largest() * POINT_SIDE;
        let zero = |r: Option<&Vec<Vec3>>| r.is_some_and(|r| r.iter().all(|x| x.length() <= none));
        while self.0.len() > 1 && zero(self.0.first()) {
            let n = (self.0.len() - 1) as f64;
            self.0 = (self.0.iter().skip(1).enumerate())
                .map(|(i, r)| r.iter().map(|x| *x * (n / (i + 1) as f64)).collect())
                .collect();
        }
        while self.0.len() > 1 && zero(self.0.last()) {
            let n = self.0.len() - 1;
            self.0 = (self.0.iter().take(n).enumerate())
                .map(|(i, r)| r.iter().map(|x| *x * (n as f64 / (n - i) as f64)).collect())
                .collect();
        }
        self
    }
}

/// One Bezier patch.
#[derive(Clone, Debug)]
struct Patch {
    /// Where it is in the parameters.
    rect: Rect,
    /// The surface times its weight, from [`Field::middle`], and the weight.
    points: Net<Vec3>,
    weights: Net<f64>,
    normal: Net<Vec3>,
    normal_u: Net<Vec3>,
    normal_v: Net<Vec3>,
    /// The angle holds all over it.
    everywhere: bool,
}

/// The parameter `x` as a fraction of `[a, b]`.
fn fraction(x: f64, [a, b]: [f64; 2]) -> f64 {
    ((x - a) / (b - a)).clamp(0.0, 1.0)
}

impl Patch {
    fn local(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        let [u0, u1, v0, v1] = self.rect;
        [fraction(u, [u0, u1]), fraction(v, [v0, v1])]
    }

    /// The part of `r` on the patch, in its own fractions, where there is one.
    fn part(&self, r: &Rect) -> Option<Rect> {
        let [u0, u1, v0, v1] = self.rect;
        let (u, v) = ([r[0].max(u0), r[1].min(u1)], [r[2].max(v0), r[3].min(v1)]);
        // a line of the parameters is a rectangle without width
        let on =
            |x: [f64; 2], whole: [f64; 2]| x[0] < x[1] || (whole[0] == whole[1] && x[0] == x[1]);
        (on(u, [r[0], r[1]]) && on(v, [r[2], r[3]])).then(|| {
            [
                fraction(u[0], [u0, u1]),
                fraction(u[1], [u0, u1]),
                fraction(v[0], [v0, v1]),
                fraction(v[1], [v0, v1]),
            ]
        })
    }
}

/// The normal over a part of a patch and how it changes, enclosed: what tells how the sine of the
/// angle bends.
struct Bend {
    pull: Vec3,
    normal: [Ivl; 3],
    first: [[Ivl; 3]; 2],
    /// Twice along `u`, along both, twice along `v`.
    second: [[Ivl; 3]; 3],
}

impl Bend {
    fn new(p: &Patch, part: Rect, pull: Vec3) -> Self {
        Self {
            pull,
            normal: p.normal.hull(part),
            first: [p.normal_u.hull(part), p.normal_v.hull(part)],
            second: [
                p.normal_u.along_u().hull(part),
                p.normal_u.along_v().hull(part),
                p.normal_v.along_v().hull(part),
            ],
        }
    }

    /// An enclosure of the second derivative of the sine `N . d / |N|` along `way`, a direction in the
    /// patch's fractions.
    fn along(&self, [a, b]: [f64; 2]) -> Ivl {
        let of = |x: f64| Ivl::from(x);
        let sum = |parts: &[(&[Ivl; 3], f64)]| {
            let mut out = [of(0.0); 3];
            for (v, by) in parts {
                for (o, x) in out.iter_mut().zip(*v) {
                    *o = *o + x.mul_f64(*by);
                }
            }
            out
        };
        let dot = |a: &[Ivl; 3], b: &[Ivl; 3]| {
            (a.iter().zip(b)).fold(of(0.0), |sum, (x, y)| sum + *x * *y)
        };
        let size = |a: &[Ivl; 3]| a.iter().fold(of(0.0), |sum, x| sum + x.square());
        let d = [of(self.pull.x), of(self.pull.y), of(self.pull.z)];
        let n = &self.normal;
        let [u, v] = &self.first;
        let [uu, uv, vv] = &self.second;
        let once = sum(&[(u, a), (v, b)]);
        let twice = sum(&[(uu, a * a), (uv, 2.0 * a * b), (vv, b * b)]);
        let square = size(n);
        if !square.is_positive() {
            return Ivl::whole();
        }
        let len = square.sqrt();
        let cube = square * len;
        let grows = dot(n, &once);
        let up = dot(n, &d);
        dot(&twice, &d) / len
            - (dot(&once, &d) * grows).mul_f64(2.0) / cube
            - up * (size(&once) + dot(n, &twice)) / cube
            + (up * grows.square()).mul_f64(3.0) / (cube * square)
    }

    /// Whether the sine bends up along one direction and down along another all over the part. A
    /// region on which the angle is met all round and not inside has its largest or smallest sine
    /// inside, where it bends one way at most: so there is none.
    fn is_a_saddle(&self, [w, h]: [f64; 2]) -> bool {
        let (a, c) = (self.along([w, 0.0]).mid(), self.along([0.0, h]).mid());
        let b = 0.5 * (self.along([w, h]).mid() - a - c);
        let (sin, cos) = det::sin_cos(0.5 * det::atan2(2.0 * b, a - c));
        self.along([cos * w, sin * h]).is_positive()
            && self.along([-sin * w, cos * h]).mul_f64(-1.0).is_positive()
    }
}

/// The surface and its normal's angle at a point.
#[derive(Clone, Copy, Debug)]
pub(super) struct Here {
    pub point: Vec3,
    pub along_u: Vec3,
    pub along_v: Vec3,
    /// The unit normal.
    pub normal: Vec3,
    /// The sine of the angle less the one looked for, and how it changes with `u` and `v`.
    pub off: f64,
    pub off_u: f64,
    pub off_v: f64,
}

impl Here {
    /// The direction of the curve of one angle through here in the parameters, per length in space,
    /// and in space; none where the angle does not change.
    pub(super) fn course(&self) -> Option<([f64; 2], Vec3)> {
        let (a, b) = (-self.off_v, self.off_u);
        let along = self.along_u * a + self.along_v * b;
        let len = along.length();
        let size = a.abs() * self.along_u.length() + b.abs() * self.along_v.length();
        (len > size * 1e-9 && len > 0.0 && len.is_finite())
            .then(|| ([a / len, b / len], along * (1.0 / len)))
    }

    /// Whether a side of the patch is one point here.
    pub(super) fn is_at_a_point(&self) -> bool {
        (self.along_u == Vec3::ZERO) != (self.along_v == Vec3::ZERO)
    }

    /// How far in space the curve is, as the angle's change tells.
    pub(super) fn distance(&self) -> f64 {
        let part = |off: f64, along: Vec3| {
            let len = along.length();
            if len > 0.0 {
                off / len
            } else {
                0.0
            }
        };
        let steep = det::hypot(
            part(self.off_u, self.along_u),
            part(self.off_v, self.along_v),
        );
        if steep > 0.0 {
            self.off.abs() / steep
        } else {
            f64::INFINITY
        }
    }
}

/// What a rectangle's coefficients prove.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// The angle is larger all over it.
    Above,
    /// It is smaller.
    Below,
}

/// The angle over a surface.
#[derive(Clone, Debug)]
pub(super) struct Field {
    patches: Vec<Patch>,
    pull: Vec3,
    sine: f64,
    middle: Vec3,
    /// The breaks of the patches in `u` and in `v`.
    breaks: [Vec<f64>; 2],
    /// The surface's own range in `u` and in `v`; the patches past its end are those from its
    /// start again.
    own: [[f64; 2]; 2],
    /// The parts to search, and the field of each part's own patches where there are several.
    parts: Vec<Rect>,
    zones: Vec<Self>,
}

impl Field {
    /// The angle of `surface`'s normal to the planes square to `pull` (a unit vector) less the
    /// one of the sine `sine`, over `rect`.
    pub(super) fn new(
        k: &Kernel,
        surface: &Nurb,
        rect: Rect,
        pull: Vec3,
        sine: f64,
    ) -> Result<Self> {
        let poll = || k.check_cancelled(OP);
        let mut middle = Vec3::ZERO;
        let mut count = 0.0;
        for c in surface.rows().flatten() {
            middle += c.to_euclid();
            count += 1.0;
        }
        let middle = middle * (1.0 / f64::max(count, 1.0));
        // the cone about the other direction, so that it is convex: the same zeros
        let (pull, sine) = if sine < 0.0 {
            (pull * -1.0, -sine)
        } else {
            (pull, sine)
        };
        let mut patches = Vec::new();
        let mut breaks = [Vec::new(), Vec::new()];
        let ends = |k: &[f64]| k.first().copied().zip(k.last().copied());
        let own = match (ends(surface.u_knots()), ends(surface.v_knots())) {
            (Some((u0, u1)), Some((v0, v1))) => [[u0, u1], [v0, v1]],
            _ => return Err(SolidError::invalid_input(OP, "a surface without knots")),
        };
        // the patches, and past the end of a range those from its start again
        let decomposed = decompose_to_bez_with_poll(surface, poll)?;
        let mut placed = Vec::new();
        for patch in decomposed.iter().flatten() {
            let (Some((u0, u1)), Some((v0, v1))) = (ends(patch.u_knots()), ends(patch.v_knots()))
            else {
                continue;
            };
            let past = |i: usize| own.get(i).map_or(0.0, |[a, b]| b - a);
            for u in [0.0, past(0)] {
                for v in [0.0, past(1)] {
                    placed.push((patch, [u0 + u, u1 + u, v0 + v, v1 + v]));
                }
            }
        }
        for (patch, own) in placed {
            poll()?;
            let [u0, u1, v0, v1] = own;
            if !(u0 < rect[1] && u1 > rect[0] && v0 < rect[3] && v1 > rect[2]) {
                continue;
            }
            let rational = patch.rows().flatten().any(|c| c.w != NOW);
            let weight = |w: f64| if rational { w } else { 1.0 };
            let weights = if rational {
                Net(patch
                    .rows()
                    .map(|r| r.iter().map(|c| c.w).collect())
                    .collect())
            } else {
                Net(vec![vec![1.0]])
            };
            let points = Net(patch
                .rows()
                .map(|r| {
                    r.iter()
                        .map(|c| Vec3::new(c.x, c.y, c.z) - middle * weight(c.w))
                        .collect()
                })
                .collect());
            let normal = normal_of(&points, &weights).without_point_sides();
            let size = normal.largest();
            if !(size.is_finite() && size > 0.0) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a patch of the surface has no normal",
                ));
            }
            let normal = normal.map(|x| x * (1.0 / size));
            let everywhere = has_the_angle(&normal, pull, sine);
            for (list, ends) in breaks.iter_mut().zip([[u0, u1], [v0, v1]]) {
                list.extend(ends);
            }
            patches.push(Patch {
                rect: own,
                normal_u: normal.along_u(),
                normal_v: normal.along_v(),
                points,
                weights,
                normal,
                everywhere,
            });
        }
        if patches.is_empty() {
            return Err(SolidError::invalid_input(OP, "no patch in the face's box"));
        }
        for list in &mut breaks {
            list.sort_by(f64::total_cmp);
            list.dedup();
        }
        let mut field = Self {
            patches,
            pull,
            sine,
            middle,
            breaks,
            own,
            parts: Vec::new(),
            zones: Vec::new(),
        };
        field.parts = field.parted(rect);
        if field.parts.len() > 1 {
            let mut zones = Vec::with_capacity(field.parts.len());
            for r in &field.parts {
                poll()?;
                zones.push(field.within(r));
            }
            field.zones = zones;
        }
        Ok(field)
    }

    /// The field of the patches that `r` takes in, for a part of the search: at its sides
    /// it knows nothing of the patches beyond.
    fn within(&self, r: &Rect) -> Self {
        let inside = |p: &&Patch| {
            let [u0, u1, v0, v1] = p.rect;
            u0 < r[1] && u1 > r[0] && v0 < r[3] && v1 > r[2]
        };
        Self {
            patches: self.patches.iter().filter(inside).cloned().collect(),
            breaks: self.breaks.clone(),
            parts: vec![*r],
            zones: Vec::new(),
            ..*self
        }
    }

    /// The field that holds for the part `i` of [`Field::parts`].
    pub(super) fn zone(&self, i: usize) -> &Self {
        self.zones.get(i).unwrap_or(self)
    }

    /// The breaks of `u` (of `v` for [`Run::V`]) along which the normal jumps.
    fn creases(&self, run: Run) -> Vec<f64> {
        let line = |p: &Patch, at: f64| {
            p.normal.cut(match run {
                Run::U => [at, at, 0.0, 1.0],
                Run::V => [0.0, 1.0, at, at],
            })
        };
        let mut found = Vec::new();
        // the patches by where they start, along `run` and beside it (+ 0.0: one zero)
        let key = |along: f64, beside: f64| [(along + 0.0).to_bits(), (beside + 0.0).to_bits()];
        let starts: BTreeMap<[u64; 2], &Patch> = (self.patches.iter())
            .map(|q| {
                let ([start, _], [beside, _]) = (run.range(&q.rect), run.other().range(&q.rect));
                (key(start, beside), q)
            })
            .collect();
        for p in &self.patches {
            let ([_, end], [beside, _]) = (run.range(&p.rect), run.other().range(&p.rect));
            if let Some(q) = starts
                .get(&key(end, beside))
                .filter(|_| !found.contains(&end))
            {
                let (a, b) = (line(p, 1.0), line(q, 0.0));
                let turn = Net::<Vec3>::product(&a, &b, Vec3::cross);
                let same = a.at([0.5, 0.5]).dot(b.at([0.5, 0.5])) > 0.0;
                if !same || turn.largest() > CREASE * a.largest() * b.largest() {
                    found.push(end);
                }
            }
        }
        found
    }

    /// Which turn of the surface `uv` is on, in `u` and in `v`: 0, or 1 past the end.
    pub(super) fn turn(&self, uv: [f64; 2]) -> [bool; 2] {
        [uv[0] > self.own[0][1], uv[1] > self.own[1][1]]
    }

    /// `uv` in the surface's own ranges, on the turn `like` is on.
    pub(super) fn own(&self, uv: [f64; 2], like: [f64; 2]) -> [f64; 2] {
        let [u, v] = self.turn(like);
        let part =
            |x: f64, [a, b]: [f64; 2], past: bool| (if past { x - (b - a) } else { x }).clamp(a, b);
        [part(uv[0], self.own[0], u), part(uv[1], self.own[1], v)]
    }

    /// Whether the angle holds all over the surface.
    pub(super) fn everywhere(&self) -> bool {
        self.patches.iter().all(|p| p.everywhere)
    }

    /// The parts to look for curves in, each with [`Field::zone`].
    pub(super) fn parts(&self) -> &[Rect] {
        &self.parts
    }

    /// `rect` cut along the creases, or where the angle holds all over some patches the other
    /// patches one by one.
    fn parted(&self, rect: Rect) -> Vec<Rect> {
        if self.patches.iter().any(|p| p.everywhere) {
            (self.patches.iter().filter(|p| !p.everywhere))
                .map(|p| {
                    [
                        p.rect[0].max(rect[0]),
                        p.rect[1].min(rect[1]),
                        p.rect[2].max(rect[2]),
                        p.rect[3].min(rect[3]),
                    ]
                })
                .filter(|r| r[0] < r[1] && r[2] < r[3])
                .collect()
        } else {
            let cut = |run: Run| {
                let [a, b] = run.range(&rect);
                let mut at = self.creases(run);
                at.retain(|x| *x > a && *x < b);
                at.extend([a, b]);
                at.sort_by(f64::total_cmp);
                at
            };
            let (us, vs) = (cut(Run::U), cut(Run::V));
            (us.windows(2))
                .flat_map(|u| vs.windows(2).map(move |v| (u, v)))
                .filter_map(|(u, v)| match (u, v) {
                    ([a, b], [c, d]) => Some([*a, *b, *c, *d]),
                    _ => None,
                })
                .collect()
        }
    }

    /// Whether `uv` is on a patch the angle holds all over.
    pub(super) fn is_everywhere_at(&self, uv: [f64; 2]) -> bool {
        self.patches.iter().any(|p| {
            p.everywhere
                && (p.rect[0]..=p.rect[1]).contains(&uv[0])
                && (p.rect[2]..=p.rect[3]).contains(&uv[1])
        })
    }

    /// The breaks between the patches, of `u` and of `v`.
    pub(super) const fn breaks(&self) -> &[Vec<f64>; 2] {
        &self.breaks
    }

    /// The patch `uv` is on; on a line between two, the one toward `lean`.
    fn patch(&self, uv: [f64; 2], lean: [f64; 2]) -> Option<&Patch> {
        let from = |x: f64, [a, b]: [f64; 2], lean: f64| {
            let out = f64::max(a - x, x - b).max(0.0);
            let wrong = (x <= a && lean < a) || (x >= b && lean > b);
            (out, wrong)
        };
        self.patches.iter().min_by(|p, q| {
            let key = |p: &Patch| {
                let [u0, u1, v0, v1] = p.rect;
                let (a, b) = (
                    from(uv[0], [u0, u1], lean[0]),
                    from(uv[1], [v0, v1], lean[1]),
                );
                (a.0 + b.0, usize::from(a.1) + usize::from(b.1))
            };
            let ((a, i), (b, j)) = (key(p), key(q));
            a.total_cmp(&b).then(i.cmp(&j))
        })
    }

    /// The surface and the angle at `uv`, as the patch toward `lean` has them.
    pub(super) fn here(&self, uv: [f64; 2], lean: [f64; 2]) -> Option<Here> {
        let p = self.patch(uv, lean)?;
        let at = p.local(uv);
        let [u0, u1, v0, v1] = p.rect;
        let (ku, kv) = (1.0 / (u1 - u0), 1.0 / (v1 - v0));
        let w = p.weights.at(at);
        let point = p.points.at(at) * (1.0 / w);
        // (this small beside the patch it is rounding, as along a side that is a point)
        let least = 1e2 * ROUNDING * p.points.largest() / w;
        let side = |net: Vec3, weight: f64, k: f64| {
            let along = (net - point * weight) * (1.0 / w);
            if along.length() > least {
                along * k
            } else {
                Vec3::ZERO
            }
        };
        let along_u = side(p.points.along_u().at(at), p.weights.along_u().at(at), ku);
        let along_v = side(p.points.along_v().at(at), p.weights.along_v().at(at), kv);
        let n = p.normal.at(at);
        let len = n.length();
        let normal = unit(n)?;
        let sine = normal.dot(self.pull);
        // (the normal's largest coefficient is 1: a change this small is rounding, as at a pole)
        let turn = |n: Vec3, k: f64| {
            let change = n.dot(self.pull - normal * sine);
            if change.abs() > ROUNDING {
                change * (k / len)
            } else {
                0.0
            }
        };
        Some(Here {
            point: point + self.middle,
            along_u,
            along_v,
            normal,
            off: sine - self.sine,
            off_u: turn(p.normal_u.at(at), ku),
            off_v: turn(p.normal_v.at(at), kv),
        })
    }

    /// [`Here::off`] at `uv`.
    pub(super) fn off(&self, uv: [f64; 2]) -> f64 {
        self.patch(uv, uv)
            .and_then(|p| unit(p.normal.at(p.local(uv))))
            .map_or(f64::NAN, |n| n.dot(self.pull) - self.sine)
    }

    /// The coefficients of `net` over `r`, patch by patch, with the patch.
    fn over<'a>(
        &'a self,
        r: &'a Rect,
        net: impl Fn(&'a Patch) -> &'a Net<Vec3> + 'a,
    ) -> impl Iterator<Item = Net<Vec3>> + 'a {
        (self.patches.iter()).filter_map(move |p| p.part(r).map(|part| net(p).cut(part)))
    }

    /// The side the whole of `r` is proved to be on.
    pub(super) fn side(&self, r: &Rect) -> Option<Side> {
        let mut found = None;
        for net in self.over(r, |p| &p.normal) {
            let side = self.side_of(&net)?;
            if found.is_some_and(|f| f != side) {
                return None;
            }
            found = Some(side);
        }
        found
    }

    fn side_of(&self, net: &Net<Vec3>) -> Option<Side> {
        let (d, s) = (self.pull, self.sine);
        if net
            .all()
            .all(|n| n.dot(d) - s * n.length() > ROUNDING * n.length())
        {
            return Some(Side::Above);
        }
        // the plane that touches the cone on the side the normals lie to
        let mean = net.all().fold(Vec3::ZERO, |m, n| m + *n);
        let aside = mean - d * mean.dot(d);
        let aside = unit(aside)
            .filter(|_| aside.length() > 1e-9 * mean.length())
            .or_else(|| square_to(d))?;
        let m = d * (1.0 - s * s).max(0.0).sqrt() - aside * s;
        net.all()
            .all(|n| n.dot(m) < -ROUNDING * n.length())
            .then_some(Side::Below)
    }

    /// Whether `F` rises (or falls) with the parameter `along` all over `r`, so that a line along it
    /// meets the angle once at most.
    pub(super) fn is_monotone(&self, r: &Rect, along: Run) -> bool {
        let mut rises = None;
        for p in &self.patches {
            let Some(part) = p.part(r) else { continue };
            let normal = p.normal.cut(part);
            let mean = normal.all().fold(Vec3::ZERO, |m, n| m + *n);
            let Some(axis) = unit(mean) else {
                return false;
            };
            // how far a unit normal of the part is from the axis at most
            let least = normal.all().fold(1.0_f64, |m, n| {
                let len = n.length();
                if len > 0.0 {
                    m.min(n.dot(axis) / len)
                } else {
                    m
                }
            });
            if least <= 0.0 {
                return false;
            }
            let spread = (2.0 - 2.0 * least).max(0.0).sqrt() * self.sine;
            let c = self.pull - axis * self.sine;
            let change = match along {
                Run::U => &p.normal_u,
                Run::V => &p.normal_v,
            }
            .cut(part);
            let largest = change.largest();
            let sure = |sign: f64| {
                change.all().all(|n| {
                    let len = n.length();
                    len <= ROUNDING * ROUNDING * largest
                        || n.dot(c) * sign > (spread + ROUNDING) * len
                })
            };
            let up = if largest <= ROUNDING {
                return false;
            } else if sure(1.0) {
                true
            } else if sure(-1.0) {
                false
            } else {
                return false;
            };
            if rises.is_some_and(|r| r != up) {
                return false;
            }
            rises = Some(up);
        }
        rises.is_some()
    }

    /// Whether the box `k` round `c`, where the angle is met, is proved to hold no curve apart from
    /// those through `c` and those over its sides.
    ///
    /// On each patch the sine bends both ways ([`Bend::is_a_saddle`]), so no curve closes within it. A
    /// curve could still close over the lines between the patches: they are to go through `c`, and
    /// each has the angle all along or bends one way only, and so meets it at `c` alone.
    pub(super) fn is_a_crossing(&self, k: &Rect, c: [f64; 2]) -> bool {
        for (run, list) in [Run::U, Run::V].into_iter().zip(&self.breaks) {
            let ([a, b], [at, _]) = (run.range(k), run.of(c));
            let near = 1e-9 * (b - a).max(at.abs());
            if (list.iter()).any(|x| *x > a && *x < b && (x - at).abs() > near) {
                return false;
            }
        }
        self.patches.iter().all(|p| {
            let Some(part) = p.part(k) else { return true };
            if !Bend::new(p, part, self.pull).is_a_saddle([part[1] - part[0], part[3] - part[2]]) {
                return false;
            }
            [Run::U, Run::V].into_iter().all(|run| {
                let (own, whole) = (run.range(&p.rect), run.range(k));
                // the patch's ends that are inside the box, as fractions
                [(own[0], 0.0), (own[1], 1.0)]
                    .into_iter()
                    .filter(|(x, _)| *x > whole[0] && *x < whole[1])
                    .all(|(_, at)| {
                        let line = run.rect([at, at], run.other().range(&part));
                        let bend = Bend::new(p, line, self.pull).along(run.uv(0.0, 1.0));
                        has_the_angle(&p.normal.cut(line), self.pull, self.sine)
                            || bend.is_positive()
                            || bend.mul_f64(-1.0).is_positive()
                    })
            })
        })
    }

    /// How much the normal turns along `u` and along `v` over `r`, as its coefficients go.
    pub(super) fn turns(&self, r: &Rect) -> [f64; 2] {
        let steps = |net: &Net<Vec3>| {
            (net.0.iter())
                .map(|row| {
                    (row.windows(2))
                        .filter_map(|w| match w {
                            [a, b] => Some(unit(*a)?.distance(unit(*b)?)),
                            _ => None,
                        })
                        .sum::<f64>()
                })
                .fold(0.0, f64::max)
        };
        self.over(r, |p| &p.normal).fold([0.0, 0.0], |[u, v], net| {
            [u.max(steps(&net.turned())), v.max(steps(&net))]
        })
    }
}

/// [`Patch::normal`]'s polynomial.
fn normal_of(points: &Net<Vec3>, weights: &Net<f64>) -> Net<Vec3> {
    let (au, av) = (points.along_u(), points.along_v());
    let cross = |a: &Net<Vec3>, b: &Net<Vec3>| Net::<Vec3>::product(a, b, Vec3::cross);
    let by = |a: &Net<Vec3>, w: &Net<f64>| Net::<Vec3>::product(a, w, |x: Vec3, w: f64| x * w);
    let plain = by(&cross(&au, &av), weights);
    if weights.degrees() == [0, 0] {
        return plain;
    }
    let [p, q] = points.degrees();
    // a derivative along a direction of degree 0 is a zero of that degree still
    if p == 0 || q == 0 {
        return plain;
    }
    let v = by(&cross(points, &au), &weights.along_v());
    let u = by(&cross(&av, points), &weights.along_u());
    plain.sum(&v).sum(&u)
}

/// Whether the angle holds all over a patch: the polynomial that says so has no coefficient
/// off zero, `N . d` for the angle 0 and `(N . d)^2 - s^2 |N|^2` for another, on the angle's own
/// side.
fn has_the_angle(normal: &Net<Vec3>, d: Vec3, s: f64) -> bool {
    let up = normal.map(|n| n.dot(d));
    if s < 1e-9 {
        return up.all().all(|x| (x - s).abs() <= EVERYWHERE.max(s));
    }
    let square = Net::<f64>::product(&up, &up, |a, b| a * b);
    let size = Net::<f64>::product(normal, normal, |a: Vec3, b: Vec3| -s * s * a.dot(b));
    square.sum(&size).all().all(|x| x.abs() <= EVERYWHERE * s) && up.at([0.5, 0.5]) > 0.0
}
