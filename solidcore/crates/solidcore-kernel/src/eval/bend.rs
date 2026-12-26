//! How far a surface moves and bends over a box of its parameters ([`SurfaceEval::bend`]): bounds
//! on the lengths of its first and second partial derivatives anywhere in the box, read from its
//! definition and never from points of it, so nothing between two points looked at is missed.
//!
//! Over a straight step `(a, b)` of its parameters inside the box a surface moves by at most
//! `|S_u| |a| + |S_v| |b|` ([`Bend::shift`]), and is nowhere further from where the straight line
//! between the step's two ends is there than an eighth of `|S_uu| a² + 2 |S_uv| |a b| + |S_vv| b²`
//! ([`Bend::bow`]): the error of linear interpolation, `h² / 8 max |f''|` (de Boor, *A Practical
//! Guide to Splines*, ch. III). That needs a first derivative without jumps; across a crease half
//! the way moved is the bound instead.
//!
//! - A plane, a cylinder, a cone, a sphere and a torus: in closed form over the box.
//! - A spline: on each knot span the box meets, the net of the piece over the box in Bézier form
//!   ([`bezier_piece`]), whose differences bound the partials of its numerator and its weight. With
//!   `S − c = A / w` for a point `c` of the piece, `|S − c| ≤ R` and `ω` its least weight, the
//!   quotient rule gives `|S_u| ≤ (|A_u| + |w_u| R) / ω`,
//!   `|S_uu| ≤ (|A_uu| + 2 |w_u| |S_u| + |w_uu| R) / ω` and
//!   `|S_uv| ≤ (|A_uv| + |w_u| |S_v| + |w_v| |S_u| + |w_uv| R) / ω`. Every term shrinks with the piece.
//! - A revolution: the same on its profile `c(t)`, and on `axis × (c − o)`, as long as the profile is
//!   far from the axis: a point turned by an angle moves and bends by that far a radian.
//!
//! Each control point carries its rounding, and each bound is rounded up.
//!
//! Not upstream. Deviations: none (no upstream counterpart).

// A comparison that is not true takes the refusing branch, so a NaN is refused too.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use super::collapse::{bezier_piece, norms, spans_met, Hom};
use super::spline::{EvalCurve, EvalSurface, Nurbs};
use super::vec::VecExt;
use super::{uv, SurfaceEval};
use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::math::Vec3;
use crate::nurbs::math::gamma;

/// Bounds on the lengths of a surface's partial derivatives anywhere in a box of its parameters
/// ([`SurfaceEval::bend`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    /// `|S_u|` and `|S_v|`.
    pub first: [f64; 2],
    /// `|S_uu|`, `|S_uv|` and `|S_vv|`; infinite along a parameter that crosses a crease in the box.
    pub second: [f64; 3],
}

/// The narrowest part of a knot span a piece is read over, as a fraction of the span: a box
/// narrower than that, or a line, is read as one this wide round it.
const NARROWEST: f64 = 1e-4;

impl Bend {
    /// How far (mm) the surface moves at most over a straight step `step` inside the box.
    #[must_use]
    pub fn shift(&self, step: [f64; 2]) -> f64 {
        let [a, b] = step.map(f64::abs);
        let [u, v] = self.first;
        (times(u, a) + times(v, b)) * (1.0 + gamma(4))
    }

    /// How far (mm) the surface along a straight step `step` inside the box is at most from the
    /// straight line between the step's two ends, each point from the one the same part of the way.
    #[must_use]
    pub fn bow(&self, step: [f64; 2]) -> f64 {
        let [a, b] = step.map(f64::abs);
        let [uu, uv, vv] = self.second;
        let bent = times(uu, a * a) + times(uv, 2.0 * a * b) + times(vv, b * b);
        (0.125 * bent * (1.0 + gamma(8))).min(0.5 * self.shift(step))
    }

    /// The bounds over this box and another.
    fn with(self, other: Bend) -> Bend {
        let ([u, v], [uu, uv, vv]) = (self.first, self.second);
        let ([a, b], [aa, ab, bb]) = (other.first, other.second);
        Bend {
            first: [u.max(a), v.max(b)],
            second: [uu.max(aa), uv.max(ab), vv.max(bb)],
        }
    }

    /// The bounds rounded up over the few dozen operations they came from; `None` for one that is
    /// not finite.
    fn rounded_up(self) -> Option<Bend> {
        let up = |x: f64| x * (1.0 + gamma(64));
        let all = Bend {
            first: self.first.map(up),
            second: self.second.map(up),
        };
        let finite = |x: &f64| x.is_finite();
        (all.first.iter().all(finite) && all.second.iter().all(finite)).then_some(all)
    }
}

/// `x` times `by`, nothing where `by` is 0 however large `x`.
fn times(x: f64, by: f64) -> f64 {
    if by == 0.0 {
        0.0
    } else {
        x * by
    }
}

impl SurfaceEval {
    /// Bounds on how far the surface moves and bends over the box `u` × `v` of its parameters
    /// (each from its lower end to its upper one; past a spline's knots its end spans go on, and
    /// round one that closes on itself). `None` for a box that is empty or not finite, and where no
    /// bound is proved: a weight that may not be above 0, a spline that may jump inside the box, or
    /// data that do not fit.
    #[must_use]
    pub fn bend(&self, [u, v]: [[f64; 2]; 2]) -> Option<Bend> {
        if !(u[0] <= u[1] && v[0] <= v[1]) || [u, v].iter().flatten().any(|x| !x.is_finite()) {
            return None;
        }
        let SurfaceEval::Eval(e, _) = self else {
            return self.closed_form(v)?.rounded_up();
        };
        match e {
            EvalSurface::Plane { du, dv, .. } => Bend {
                first: [du.len(), dv.len()],
                second: [0.0; 3],
            }
            .rounded_up(),
            EvalSurface::Nurbs(n) => of_net(n, [u, v]),
            EvalSurface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => {
                let [first, round, second, twist] =
                    of_profile(profile, *origin, *axis, if *swap { v } else { u })?;
                let (top, _) = norms(transform);
                let [first, round, second, twist] =
                    [first, round, second, twist].map(|x| x * top * (1.0 + gamma(4)));
                Some(if *swap {
                    Bend {
                        first: [round, first],
                        second: [round, twist, second],
                    }
                } else {
                    Bend {
                        first: [first, round],
                        second: [second, twist, round],
                    }
                })
            }
        }
    }

    /// The bounds of the surfaces given in angle and height, over the heights (or the second
    /// angles) `v`; an angle round the axis is as good as another.
    fn closed_form(&self, v: [f64; 2]) -> Option<Bend> {
        // The most the cosine and the sine of an angle in `from` to `to` can be, without sign.
        let most = |from: f64, to: f64| {
            let (sin, cos) = sin_cos_certified(Ivl::new(from, to));
            (cos.mag().min(1.0), sin.mag().min(1.0))
        };
        let (Self::Cylinder { axes, .. }
        | Self::Cone { axes, .. }
        | Self::Sphere { axes, .. }
        | Self::Torus { axes, .. }) = self
        else {
            return None;
        };
        // The longest a unit vector of the angle comes out in the frame's two axes, 1 where they
        // are of unit length and square: the larger singular value of the two. `z` is square to both.
        let (a, b, c) = (axes.x.len2(), axes.y.len2(), axes.x.dot(axes.y));
        let turn = (0.5 * (a + b) + (0.25 * (a - b) * (a - b) + c * c).sqrt()).sqrt();
        let tall = axes.z.len();
        let across = turn.max(tall);
        Some(match self {
            Self::Cylinder { radius, .. } => {
                let r = radius.abs() * turn;
                Bend {
                    first: [r, tall],
                    second: [r, 0.0, 0.0],
                }
            }
            Self::Cone {
                radius_at_origin,
                slope,
                ..
            } => {
                let at = |v: f64| {
                    radius_at_origin
                        .abs()
                        .max((radius_at_origin + v * slope).abs())
                };
                let far = |v: f64| (radius_at_origin + v * slope).abs();
                // Rounded on the larger of the radii it is the difference of.
                let r = far(v[0]).max(far(v[1])) + gamma(4) * at(v[0]).max(at(v[1]));
                Bend {
                    first: [r * turn, tall + slope.abs() * turn],
                    second: [r * turn, slope.abs() * turn, 0.0],
                }
            }
            Self::Sphere { radius, .. } => {
                let (r, (cos, sin)) = (radius.abs(), most(v[0], v[1]));
                Bend {
                    first: [r * cos * turn, r * across],
                    second: [r * cos * turn, r * sin * turn, r * across],
                }
            }
            Self::Torus {
                major, minor, tube, ..
            } => {
                let (cos, sin) = most(v[0] + tube, v[1] + tube);
                let (ring, minor) = (major.abs() + minor.abs() * cos, minor.abs());
                Bend {
                    first: [ring * turn, minor * across],
                    second: [ring * turn, minor * sin * turn, minor * across],
                }
            }
            Self::Eval(..) => return None,
        })
    }
}

/// The knot spans a stretch of one parameter meets, each with the part of it on that span, and
/// whether the stretch crosses a crease.
struct Met {
    spans: Vec<(usize, [f64; 2])>,
    crease: bool,
}

/// The spans of a spline of `degree` on `knots` over `count` points that `[from, to]` meets, round
/// its end where it is `closed` on itself. `None` for one that may jump there.
fn met(
    knots: &[f64],
    degree: usize,
    count: usize,
    [from, to]: [f64; 2],
    closed: bool,
) -> Option<Met> {
    let ends = (*knots.get(degree)?, *knots.get(count)?);
    let turn = ends.1 - ends.0;
    let onto = |x: f64| uv::wrap_into(x, ends);
    let parts = if !closed || (ends.0 <= from && to <= ends.1) {
        vec![[from, to]]
    } else if !(turn > 0.0) {
        return None;
    } else if to - from >= turn {
        // All of it, the place where it closes among it.
        vec![[ends.0, ends.1], [ends.0, ends.0]]
    } else {
        let (a, b) = (onto(from), onto(to));
        if a <= b && b - a <= to - from + 1e-9 * turn {
            vec![[a, b]]
        } else {
            vec![[a, ends.1], [ends.0, b]]
        }
    };
    // How a spline goes on where it closes is not known: a crease as far as this goes.
    let mut crease = parts.len() > 1;
    let mut spans = Vec::new();
    for [a, b] in parts {
        for run in knots.get(degree + 1..count)?.chunk_by(|x, y| x == y) {
            if run.first().is_some_and(|k| a < *k && *k < b) {
                if run.len() > degree {
                    return None;
                }
                crease |= run.len() == degree;
            }
        }
        for (span, [lo, hi]) in spans_met(knots, degree, count, [a, b])? {
            // A stretch that ends at a knot only touches the span past it.
            if a < b && !(lo < hi) {
                continue;
            }
            let least = NARROWEST * (knots.get(span + 1)? - knots.get(span)?);
            let pad = if hi - lo < least { 0.5 * least } else { 0.0 };
            spans.push((span, [lo - pad, hi + pad]));
        }
    }
    Some(Met { spans, crease })
}

/// The bounds of spline `n` over the box `range`.
fn of_net(n: &Nurbs, [u, v]: [[f64; 2]; 2]) -> Option<Bend> {
    let ([pu, pv], [nu, nv], [ku, kv], [cu, cv]) = (n.degree(), n.count(), n.knots(), n.closed());
    let (along, across) = (met(ku, pu, nu, u, cu)?, met(kv, pv, nv, v, cv)?);
    let mut all: Option<Bend> = None;
    for &(i, u) in &along.spans {
        for &(j, v) in &across.spans {
            let (first, row) = (i.checked_sub(pu)?, j.checked_sub(pv)?);
            let at = |a: usize, b: usize| n.ctrl().get(b * nu + a).copied();
            // About one of its own points, so that rounding is of the size of the piece.
            let centre = Hom::exact(at(first + pu / 2, row + pv / 2)?);
            let centre = centre.euclid().ok()?.0;
            let rows: Vec<Vec<Hom>> = (row..=j)
                .map(|b| bezier_piece(pu, ku, i, |a| Some(about(at(a, b)?, centre)), u).ok())
                .collect::<Option<_>>()?;
            let net: Vec<Vec<Hom>> = (0..=pu)
                .map(|k| bezier_piece(pv, kv, j, |b| rows.get(b - row)?.get(k).copied(), v).ok())
                .collect::<Option<_>>()?;
            let middle = net.get(pu / 2)?.get(pv / 2)?.euclid().ok()?.0;
            let (_, here) = quotient(&net, middle, [u[1] - u[0], v[1] - v[0]])?;
            all = Some(all.map_or(here, |a| a.with(here)));
        }
    }
    let mut all = all?;
    if along.crease {
        all.second[0] = f64::INFINITY;
    }
    if across.crease {
        all.second[2] = f64::INFINITY;
    }
    Some(all)
}

/// Over the part `range` of the profile `c(t)` of a revolution about the unit `axis` through
/// `origin`: bounds on `|c'|`, on how far the profile is from the axis, on `|c''|` and on
/// `|axis × c'|`.
fn of_profile(c: &EvalCurve, origin: Vec3, axis: Vec3, range: [f64; 2]) -> Option<[f64; 4]> {
    let (knots, degree) = (c.knots(), c.degree());
    let met = met(knots, degree, c.ctrl().len(), range, uv::closed_curve(c))?;
    let [mut first, mut round, mut second, mut twist] = [0.0_f64; 4];
    for (span, t) in met.spans {
        let at = |i: usize| Some(about(*c.ctrl().get(i)?, origin));
        let net: Vec<Vec<Hom>> = bezier_piece(degree, knots, span, at, t)
            .ok()?
            .into_iter()
            .map(|h| vec![h])
            .collect();
        let middle = net.get(degree / 2)?.first()?.euclid().ok()?.0;
        let long = [t[1] - t[0], 1.0];
        let (_, along) = quotient(&net, middle, long)?;
        let turned: Vec<Vec<Hom>> = net
            .iter()
            .flatten()
            .map(|h| {
                let x = axis.cross(xyz(h));
                let ex = 3f64.sqrt() * h.ex + gamma(4) * xyz(h).len();
                vec![Hom {
                    h: [x.x, x.y, x.z, h.h[3]],
                    ex,
                    ew: h.ew,
                }]
            })
            .collect();
        let (far, turned) = quotient(&turned, Vec3::ZERO, long)?;
        first = first.max(along.first[0]);
        second = second.max(along.second[0]);
        round = round.max(far);
        twist = twist.max(turned.first[0]);
    }
    if met.crease {
        second = f64::INFINITY;
    }
    Some([first, round, second, twist])
}

/// The x, y and z of a homogeneous point.
fn xyz(h: &Hom) -> Vec3 {
    Vec3::new(h.h[0], h.h[1], h.h[2])
}

/// Control point `h` with `centre` as the origin, and its rounding.
fn about(h: [f64; 4], centre: Vec3) -> Hom {
    let w = h[3];
    let from = centre * w;
    let x = Vec3::new(h[0], h[1], h[2]);
    let moved = x - from;
    Hom {
        h: [moved.x, moved.y, moved.z, w],
        ex: gamma(3) * (x.len() + from.len()),
        ew: 0.0,
    }
}

/// How far the rational piece with the Bézier points `net[i][j]` (`i` along u) is from `centre`,
/// and the bounds of its partials over its box of sides `long` (the module docs' quotient rule).
/// `None` for a weight not proved above 0.
#[allow(clippy::cast_precision_loss)]
fn quotient(net: &[Vec<Hom>], centre: Vec3, long: [f64; 2]) -> Option<(f64, Bend)> {
    let (p, q) = (
        net.len().checked_sub(1)?,
        net.first()?.len().checked_sub(1)?,
    );
    // Each point about the centre with its weight, the largest of either and its rounding.
    let (mut least, mut radius) = (f64::INFINITY, 0.0_f64);
    let (mut far, mut off, mut heavy, mut off_w) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut points = Vec::new();
    for h in net.iter().flatten() {
        let (x, w) = (xyz(h), h.h[3]);
        let moved = x - centre * w;
        let e = 3f64.sqrt() * h.ex + centre.len() * h.ew;
        let e = e + gamma(3) * (x.len() + centre.len() * w.abs());
        let floor = w - h.ew;
        if !(floor > 0.0 && moved.is_finite() && e.is_finite()) {
            return None;
        }
        least = least.min(floor);
        radius = radius.max((moved.len() + e) / floor);
        (far, off) = (far.max(moved.len()), off.max(e));
        (heavy, off_w) = (heavy.max(w), off_w.max(h.ew));
        points.push((moved, w));
    }
    // The largest of a difference of the net, `times` it, of the points and of the weights.
    let most = |terms: &[(usize, usize, f64)], by: usize| {
        // A net of too low a degree for it: that partial is nothing.
        if by == 0 {
            return (0.0, 0.0);
        }
        let (mut x, mut w) = (0.0_f64, 0.0_f64);
        for i in 0..=p {
            for j in 0..=q {
                let mut sum = Some((Vec3::ZERO, 0.0));
                for &(a, b, c) in terms {
                    let at = (i + a <= p && j + b <= q)
                        .then(|| points.get((i + a) * (q + 1) + j + b))
                        .flatten();
                    sum = sum.zip(at).map(|((x, w), at)| (x + at.0 * c, w + at.1 * c));
                }
                if let Some((sx, sw)) = sum {
                    (x, w) = (x.max(sx.len()), w.max(sw.abs()));
                }
            }
        }
        let of: f64 = terms.iter().map(|t| t.2.abs()).sum();
        let by = by as f64;
        (
            by * (x + of * (off + gamma(6) * far)),
            by * (w + of * (off_w + gamma(6) * heavy)),
        )
    };
    let (a_u, w_u) = most(&[(1, 0, 1.0), (0, 0, -1.0)], p);
    let (a_v, w_v) = most(&[(0, 1, 1.0), (0, 0, -1.0)], q);
    let (a_uu, w_uu) = most(
        &[(2, 0, 1.0), (1, 0, -2.0), (0, 0, 1.0)],
        p * p.saturating_sub(1),
    );
    let (a_vv, w_vv) = most(
        &[(0, 2, 1.0), (0, 1, -2.0), (0, 0, 1.0)],
        q * q.saturating_sub(1),
    );
    let (a_uv, w_uv) = most(
        &[(1, 1, 1.0), (1, 0, -1.0), (0, 1, -1.0), (0, 0, 1.0)],
        p * q,
    );
    let su = (a_u + w_u * radius) / least;
    let sv = (a_v + w_v * radius) / least;
    let suu = (a_uu + 2.0 * w_u * su + w_uu * radius) / least;
    let svv = (a_vv + 2.0 * w_v * sv + w_vv * radius) / least;
    let suv = (a_uv + w_u * sv + w_v * su + w_uv * radius) / least;
    let [lu, lv] = long;
    let bend = Bend {
        first: [su / lu, sv / lv],
        second: [suu / (lu * lu), suv / (lu * lv), svv / (lv * lv)],
    };
    Some((radius * (1.0 + gamma(16)), bend.rounded_up()?))
}

#[cfg(test)]
mod tests;
