//! Not upstream (solidcraft#34749 review): how a surface bends over a rectangle of its parameters, told
//! by lengths on it, whatever its parameters do.
//!
//! The ball of [`super::one_sheet`], `|d|` large and on the surface at `p`, keeps clear of all the rest
//! of it where the surface curves less towards the ball's centre than the ball does. Read off the
//! second derivatives, that asks for finer and finer pieces where a net's strips are uneven: the
//! normal is taken at one point and `S_vv` at another, and what of `S_vv` lies in the surface, the
//! change of the parameter's speed, does not cancel. The dome of #25995 has 534 strips, neighbours up
//! to 5,000 times as wide as each other. Here it is read off what does not depend on the parameters:
//! the curvature, and how far the tangents turn.
//!
//! Take `p` and `s` on it, `D = s - p`, and the path between them that is a straight line of
//! parameters, `L` long, with `T` its derivative, the same step `(x, y)` of the parameters all along:
//! `T = x S_u + y S_v`. Let no principal curvature towards the centre be more than `most` nor less
//! than `least` over a rectangle that holds both, and `T0` be the step taken with the middles of the
//! derivatives' ranges, in the plane of the two. Of the length of `T0`, let `T` be off by no more than
//! `flat` within that plane and `up` square to it, by `r` in all. Then two of the `T` are within `2 a`
//! of each other, `sin a = r`, and `|D| >= L cos a`.
//!
//! `n(p) . T(t)` is `(n(p) - n(t)) . T(t)`, as `n(t)` is square to `T(t)`, and the normal's derivative
//! along the path is `-W T`, `W` the curvature's linear form. So `n(p) . D` is the integral over
//! `q < t` of `W T(q) . T(t)`. With `T(t)` split into its parts along `T(q)`, along the tangent `e` at
//! `q` square to that, and along the normal there, which `W` does not see,
//!
//! `W T(q) . T(t) <= |T(q)| |T(t)| (most cos + turn (most - least) / 2)`,
//!
//! the cosine that of no more than `2 a`, and `turn` the most `T(t) . e / |T(t)|` is. `T(t) . e` is
//! `(T(t) - T(q)) . e`: no more than `2 flat |T0|` within the plane, and no more than `2 up |T0|` times
//! the part of `e` square to it. As `e` is a tangent too, that part is no more than `up` times the
//! length of its own step in the middle, which is no longer than `1 / (1 - flat)`; and `T(t)` is no
//! shorter than its part in the plane, `(1 - flat) |T0|`. So what a surface turns by with its
//! curvature counts squared, as long as its parameters run straight on it. Call the bracket `B`:
//! `n(p) . D <= B L^2 / 2`, and
//!
//! `|p + d n(p) - s|^2 = d^2 - 2 d n(p) . D + |D|^2 >= d^2 + L^2 (cos^2 a - |d| B)`.
//!
//! What a net's lines add is taken off: a step of its points, and a jump of its tangents, which turns
//! the normal.

use super::one_sheet::{larger, range};
use crate::geom::certified::gamma;
use crate::math::Vec3;
use crate::offset::construction::bernstein::{
    cross_bounded, dot_bounded, Bernstein2, Binomials, Bounded, Bounded3,
};
use crate::Result;
use cad_geom::interval::{round_down, round_up, Interval};

/// The axes of a frame are of unit length and square to each other, and sums in it are right, to
/// within this part.
const FRAME: f64 = 1e-12;

/// How a surface bends over a rectangle.
#[derive(Debug)]
pub(super) struct Bend {
    /// Vectors whose hull holds its derivative along `u`, times its weight squared, and those of the
    /// one along `v`, each with what their coordinates may be off by.
    tangents: [(Vec<Vec3>, f64); 2],
    /// One over the weight squared.
    by: Interval,
    /// No principal curvature, positive towards the side of `S_u x S_v`, is more than this.
    most: f64,
    /// None is less than this. (Neither is finite where nothing is told.)
    least: f64,
    /// The middles of the derivatives along `u` and along `v`.
    middles: [Vec3; 2],
}

/// Whether a weight is one all over, to the last digit.
pub(super) fn is_one(w: &Bounded) -> bool {
    w.err <= 0.0 && w.f.coefficients().iter().all(|c| (c - 1.0).abs() <= 0.0)
}

/// The least and the largest eigenvalue of a matrix `[[a, b], [b, c]]` in these ranges.
fn eigenvalues([a, b, c]: [Interval; 3]) -> Interval {
    let b = Interval::point(larger(b)).square();
    // (either grows with `a`, with `c` and away from `b = 0`)
    let of = |a: f64, c: f64| {
        let (a, c) = (Interval::point(a), Interval::point(c));
        let off = a.sub(c).scale(0.5).square().add(b).sqrt();
        (a.add(c).scale(0.5), off)
    };
    let ((low, by_low), (high, by_high)) = (of(a.lo, c.lo), of(a.hi, c.hi));
    Interval {
        lo: low.sub(by_low).lo,
        hi: high.add(by_high).hi,
    }
}

/// The control vectors of `f`, and what a coordinate of one may be off by.
fn vectors([x, y, z]: &Bounded3) -> (Vec<Vec3>, f64) {
    let both = x.f.coefficients().iter().zip(y.f.coefficients());
    let all = both.zip(z.f.coefficients());
    let all = all.map(|((x, y), z)| Vec3::new(*x, *y, *z)).collect();
    (all, x.err.max(y.err).max(z.err))
}

/// The least and the largest `L(T) / G(T)` over all vectors `T` for the forms `l` and `g`, three
/// coefficients each in these ranges; `None` where `g` may not be positive.
fn against([l, m, n]: [Interval; 3], [e, f, g]: [Interval; 3]) -> Option<Interval> {
    if e.lo.is_nan() || e.lo <= 0.0 {
        return None;
    }
    // (in steps of the first vector, and of the second less its part along that, both of length 1)
    let part = f.div(e);
    let rest = g.sub(part.mul(f));
    if rest.lo.is_nan() || rest.lo <= 0.0 {
        return None;
    }
    let mixed = m.sub(part.mul(l));
    let last = n.sub(part.mul(m)).sub(part.mul(mixed));
    let all = [l.div(e), mixed.div(e.mul(rest).sqrt()), last.div(rest)];
    Some(eigenvalues(all))
}

/// The least and the largest curvature of a surface over the unit square, from its two forms. `first`:
/// `W^4` times `S_u . S_u`, `S_u . S_v` and `S_v . S_v`; `second`: those of the second derivatives with
/// `normal`, `W^4 S_u x S_v`, times `W^2`; `square`: `W^2`, `None` for a weight of one.
///
/// With `A = normal . a` for one unit vector `a`, a matrix `m A first - W^2 second` whose
/// coefficients in Bernstein form are none of them negative is itself nowhere negative, being a mean
/// of them. So no curvature is more than the largest `m` any coefficient needs, however much the
/// forms differ from place to place, but for `A` being less than the normal's length by a cosine.
fn curvatures(
    first: &[Bounded; 3],
    second: &[Bounded; 3],
    normal: &Bounded3,
    square: Option<&Bounded>,
    binomials: &Binomials,
) -> Result<Option<Interval>> {
    let (all, err) = vectors(normal);
    let Ok(axis) = all.iter().fold(Vec3::ZERO, |sum, x| sum + *x).unitize() else {
        return Ok(None);
    };
    let mut cos = 1.0_f64;
    for x in &all {
        let off = 2.0 * err + gamma(8) * x.length();
        cos = cos.min(round_down((x.dot(axis) - off) / (x.length() + off)) - FRAME);
    }
    if cos.is_nan() || cos <= 0.0 {
        return Ok(None);
    }
    let [x, y, z] = normal;
    let height = x.scale(axis.x).add_scaled(y, axis.y, binomials)?;
    let height = height.add_scaled(z, axis.z, binomials)?;
    let mut forms = Vec::new();
    for c in second {
        forms.push(match square {
            Some(w) => c.mul(w, binomials)?,
            None => c.clone(),
        });
    }
    for c in first {
        forms.push(c.mul(&height, binomials)?);
    }
    // (all in one degree)
    let degrees = forms.iter().map(|c| c.f.degrees());
    let (du, dv) = degrees.fold((0, 0), |(a, b), (c, d)| (a.max(c), b.max(d)));
    let none = Bounded::exact(Bernstein2::new(du, dv, vec![0.0; (du + 1) * (dv + 1)])?);
    let level = |c: &Bounded| c.add_scaled(&none, 1.0, binomials);
    let forms: Vec<Bounded> = forms.iter().map(level).collect::<Result<_>>()?;
    let [l, m, n, e, f, g] = forms.as_slice() else {
        return Ok(None);
    };
    let each = |c: &Bounded, i: usize| {
        let (x, err) = (
            c.f.coefficients().get(i).copied().unwrap_or(f64::NAN),
            c.err,
        );
        Interval {
            lo: round_down(x - err),
            hi: round_up(x + err),
        }
    };
    let mut told: Option<Interval> = None;
    for i in 0..(du + 1) * (dv + 1) {
        let of = |[a, b, c]: [&Bounded; 3]| [each(a, i), each(b, i), each(c, i)];
        let Some(at) = against(of([l, m, n]), of([e, f, g])) else {
            return Ok(None);
        };
        told = Some(told.map_or(at, |all| all.hull(at)));
    }
    // (a unit vector's length is off by rounding; towards nothing the cosine counts)
    Ok(told.map(|Interval { lo, hi }| Interval {
        lo: if lo < 0.0 {
            lo * (1.0 + FRAME)
        } else {
            lo * cos * (1.0 - FRAME)
        },
        hi: if hi > 0.0 {
            hi * (1.0 + FRAME)
        } else {
            hi * cos * (1.0 - FRAME)
        },
    }))
}

impl Bend {
    /// That of a tile over the unit square of its `forms`: the homogeneous form, then its derivatives
    /// by `u`, `v`, `uu`, `uv` and `vv`.
    pub(super) fn of(forms: &[[Bounded; 4]; 6], binomials: &Binomials) -> Result<Self> {
        let [form, by_u, by_v, by_uu, by_uv, by_vv] = forms;
        let [fx, fy, fz, w] = form;
        let whole = is_one(w);
        // for `X = S W`: `X_u W - X W_u = W^2 S_u`, and of `X_uu W - X W_uu` the part off the tangent
        // plane is that of `W^2 S_uu`; with a weight of one all over it is the derivative itself
        let less = |[x, y, z, dw]: &[Bounded; 4]| -> Result<Bounded3> {
            if whole {
                return Ok([x.clone(), y.clone(), z.clone()]);
            }
            let of = |c: &Bounded, f: &Bounded| {
                c.mul(w, binomials)?.sub(&f.mul(dw, binomials)?, binomials)
            };
            Ok([of(x, fx)?, of(y, fy)?, of(z, fz)?])
        };
        let (u, v) = (less(by_u)?, less(by_v)?);
        let square = if whole {
            Interval::point(1.0)
        } else {
            range(w).square()
        };
        let normal = cross_bounded(&u, &v, binomials)?;
        let along = |d: &[Bounded; 4]| dot_bounded(&less(d)?, &normal, binomials);
        let second = [along(by_uu)?, along(by_uv)?, along(by_vv)?];
        let first = [
            dot_bounded(&u, &u, binomials)?,
            dot_bounded(&u, &v, binomials)?,
            dot_bounded(&v, &v, binomials)?,
        ];
        let squared = (!whole).then(|| w.mul(w, binomials)).transpose()?;
        let known = curvatures(&first, &second, &normal, squared.as_ref(), binomials)?;
        let (most, least) = match known {
            Some(Interval { lo, hi }) if lo.is_finite() && hi.is_finite() => (hi, lo),
            _ => (f64::INFINITY, f64::NEG_INFINITY),
        };
        let (tangents, by) = ([vectors(&u), vectors(&v)], Interval::point(1.0).div(square));
        let middles = tangents.each_ref().map(|(all, _)| {
            let sum = all.iter().fold(Vec3::ZERO, |sum, x| sum + *x);
            sum * (by.midpoint() / f64::from(u32::try_from(all.len()).unwrap_or(1)))
        });
        Ok(Self {
            tangents,
            by,
            most,
            least,
            middles,
        })
    }

    /// How far its derivatives reach along the three `axes`, those along `u` and those along `v`.
    fn along(&self, axes: [Vec3; 3]) -> [[Interval; 3]; 2] {
        self.tangents.each_ref().map(|(all, err)| {
            let size = all.iter().fold(0.0_f64, |m, x| m.max(x.length()));
            let off = 2.0 * err + gamma(8) * size;
            axes.map(|axis| {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for x in all {
                    let x = x.dot(axis);
                    lo = lo.min(x);
                    hi = hi.max(x);
                }
                let of = Interval {
                    lo: round_down(lo - off),
                    hi: round_up(hi + off),
                };
                of.mul(self.by)
            })
        })
    }
}

/// How a surface bends over a rectangle of several tiles, and how far its tangents turn there.
#[derive(Debug)]
pub(super) struct Turn {
    most: f64,
    least: f64,
    /// How far a tangent is off the one in the middle, of the length of that: within the plane of
    /// that one, and square to it.
    pub(super) flat: f64,
    pub(super) up: f64,
    /// The square of both together, which is that of the sine of the angle between the two.
    pub(super) square: f64,
    /// The least `|S_u x S_v|` is.
    area: f64,
    /// The most `S_u` and `S_v` are long.
    long: [f64; 2],
}

impl Turn {
    /// That of all of `bends`; `None` where the tangents turn by an eighth of a turn or more, or where
    /// the curvature alone leaves nothing told of a ball about a point `d` along the normal.
    pub(super) fn of(bends: &[&Bend], d: f64) -> Option<Self> {
        let (mut u, mut v) = (Vec3::ZERO, Vec3::ZERO);
        let (mut most, mut least) = (f64::NEG_INFINITY, f64::INFINITY);
        for bend in bends {
            let [of_u, of_v] = bend.middles;
            u += of_u;
            v += of_v;
            most = most.max(bend.most);
            least = least.min(bend.least);
        }
        let towards = if d < 0.0 { -least } else { most };
        if !(most.is_finite() && least.is_finite() && d.abs() * towards < 1.0) {
            return None;
        }
        let first = u.unitize().ok()?;
        let up = first.cross(v).unitize().ok()?;
        let axes = [first, up.cross(first), up];
        // (a middle lies in the hull: one turned as far already ends it, before all are looked at)
        let turned = |x: &Vec3, sum: &Vec3| x.dot(*sum) < 0.5 * x.length() * sum.length();
        let ends = |bend: &&Bend| {
            bend.middles
                .iter()
                .zip([&u, &v])
                .any(|(x, sum)| turned(x, sum))
        };
        if bends.iter().any(ends) {
            return None;
        }
        let hull =
            |[a, b, c]: [Interval; 3], [x, y, z]: [Interval; 3]| [a.hull(x), b.hull(y), c.hull(z)];
        let each = bends.iter().map(|bend| bend.along(axes));
        let [u, v] = each.reduce(|[u, v], [x, y]| [hull(u, x), hull(v, y)])?;
        // the middle in the plane, how far off that within it, and square to it
        let of = |[a, b, c]: [Interval; 3]| {
            let middle = [a, b].map(|x| Interval::point(x.midpoint()));
            let [x, y] = middle;
            let [off_x, off_y] = [a.sub(x), b.sub(y)].map(|x| Interval::point(larger(x)).square());
            let up = Interval::point(larger(c));
            (middle, off_x.add(off_y).sqrt(), up)
        };
        let ((mu, flat_u, up_u), (mv, flat_v, up_v)) = (of(u), of(v));
        let inner = |[a, b]: [Interval; 2], [x, y]: [Interval; 2]| a.mul(x).add(b.mul(y));
        let (uu, uv, vv) = (inner(mu, mu), inner(mu, mv), inner(mv, mv));
        let det = uu.mul(vv).sub(uv.square());
        if det.lo.is_nan() || det.lo <= 0.0 {
            return None;
        }
        // the square of the most `(|x| a + |y| b) / |x mu + y mv|` is over all steps `(x, y)`
        let off = |a: Interval, b: Interval| {
            let both = a.mul(b).mul(Interval::point(larger(uv))).scale(2.0);
            let all = a.square().mul(vv).add(b.square().mul(uu)).add(both);
            all.div(det).hi * (1.0 + FRAME)
        };
        let (flat, up) = (off(flat_u, flat_v), off(up_u, up_v));
        let square = flat + up;
        if square.is_nan() || square > 0.5 {
            return None;
        }
        let [flat, up] = [flat, up].map(|x| x.sqrt() * (1.0 + FRAME));
        // (its part in the plane alone)
        let less = 1.0 - flat;
        let reach = |[a, b, c]: [Interval; 3]| {
            let each = [a, b, c].map(|x| Interval::point(larger(x)).square());
            let sum = each.into_iter().fold(Interval::ZERO, Interval::add);
            sum.sqrt().hi * (1.0 + FRAME)
        };
        Some(Self {
            most,
            least,
            flat,
            up,
            square,
            area: det.sqrt().lo * less * less * (1.0 - FRAME),
            long: [reach(u), reach(v)],
        })
    }

    /// How far the unit normal turns at most where the tangents jump by no more than `jump`, together.
    pub(super) fn tilted(&self, jump: f64) -> f64 {
        let [u, v] = self.long;
        2.0 * jump * (u.max(v) + jump) / self.area * (1.0 + FRAME)
    }

    /// `cos^2 a - |d| B` of the module docs, rounded down: more than nothing where the surface curves
    /// less towards the centre `d` along the normal than the ball about it does.
    pub(super) fn stiff(&self, d: f64) -> f64 {
        let far = d.abs();
        let (most, least) = if d < 0.0 {
            (-self.least, -self.most)
        } else {
            (self.most, self.least)
        };
        let off = self.square.sqrt() * (1.0 + FRAME);
        let less = 1.0 - self.flat;
        let turn = 2.0 * (self.flat + self.up * self.up / less) / less;
        let turn = turn.min(2.0 * off);
        // (of the angle twice as large: `cos 2a = 1 - 2 sin^2 a`)
        let towards = if most > 0.0 {
            most
        } else {
            most * (1.0 - 2.0 * self.square)
        };
        let bent = 0.5 * turn * (most - least);
        let bend = towards + bent + FRAME * (most.abs() + bent);
        1.0 - self.square - far * bend - FRAME * (1.0 + far * bend.abs())
    }

    /// The least distance from all the surface over a rectangle of the size `sizes` of a point `d` along
    /// the normal over it (module docs). `jump` and `step`: those of its tangents and of its points on
    /// the lines through it, together. `None` where nothing is told.
    pub(super) fn keeps(
        &self,
        d: f64,
        [jump, step]: [f64; 2],
        [along_u, along_v]: [f64; 2],
    ) -> Option<f64> {
        let (far, stiff) = (d.abs(), self.stiff(d));
        if stiff.is_nan() || stiff <= 0.0 {
            return None;
        }
        // with the normal turned by `t` on the way `2 d n(p) . D` is up to `2 |d| t L` more, and with
        // `stiff L^2` beside it no less than `-(d t)^2 / stiff`; a step counts in `D` itself
        let turned = far * self.tilted(jump);
        let [u, v] = self.long;
        let long = along_u * u + along_v * v;
        let off = turned * turned / stiff + 2.0 * step * (long + step + far);
        let left = round_down(far * far * (1.0 - gamma(2)) - off * (1.0 + FRAME));
        (left > 0.0).then(|| round_down(left.sqrt() * (1.0 - gamma(4))))
    }
}
