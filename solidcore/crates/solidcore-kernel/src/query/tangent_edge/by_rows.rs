//! (not in the fork, solidcraft#43144) Whether a spline face meets a plane or a cylinder smoothly
//! and bends as it does across their edge, proved from the spline net's own rows where the edge is
//! a line `v = c` (or `u = c`) of that net ([`bends_as_support`]).
//!
//! [`g2_all_along`](super::g2_all_along) takes any two faces, by polynomials in the edge's
//! parameter: a rational net of degrees (3, 7) beside a cylinder's makes them of degree 182, so
//! 183 points a piece, each over the whole net's degree, and the pieces are halved until the
//! bound closes. A fillet's contact line needs none of that. It is a line of its net, and what is
//! beside it has a closed form.
//!
//! **The rows.** With `s` along the line and `v` across it, the net's homogeneous point, its
//! first, and its second derivative in `v` on the line are `A_k(s) = sum_j N_j^(k)(c) P_j(s)`,
//! `k = 0, 1, 2`: curves of the net's own degree `p` in `s`, `c` enclosed as the pcurve's box gives
//! it and clamped to the domain as the face's evaluator clamps it. On each knot span they are taken
//! in Bernstein form (blossoms), in [`Ivl`]. On a knot line inside the net the two sides have rows of
//! their own, and both are proved: which of them the face lies on is not asked, so its bend holds
//! whichever it is.
//!
//! **The support.** It is `G = 0`, `G = n . X` for a plane and `(|X'|^2 - r^2) / 2 r` for a
//! cylinder, `X'` the part of `X` square to the axis, `X` from the support's own point. `G` of the
//! net is `f = H / D`, `H` and `D` polynomials whose Bernstein coefficients come from the rows'
//! (`D = w` or `w^2`); where the net lies on the support, touches it, and bends as it, `H` and what
//! is left of its derivatives are small coefficient by coefficient, with nothing left to cancel
//! over a box. So `f`, `f_s`, `f_v`, `f_ss`, `f_sv`, `f_vv` are bounded by their quotient rules.
//!
//! **The angle.** `(S_s x S_v) x grad G = f_s S_v - f_v S_s`, so the sine of the angle between the
//! normals is at most `sigma = (|f_s| |S_v| + |f_v| |S_s|) / (|S_s x S_v| g)`, `g = |grad G|`:
//! 1 for a plane, `sqrt(1 + 2 f / r)` for a cylinder.
//!
//! **The bend.** Across the line, in the surface, is `c = S_v - mu S_s`, `mu = S_s . S_v / |S_s|^2`,
//! `|c| = |S_s x S_v| / |S_s|`. The chain rule gives, for the parameters' direction `d = (-mu, 1)`,
//! `n_G . S_dd - K(c) = f_dd / g`, with `n_G = grad G / g` and `K` the second fundamental form of the
//! level of `G` there. So the two curvatures across differ by at most
//! `sum |d_a d_b| (|f_ab| / g + t |S_ab|) / |c|^2`, `t` over the distance between the two unit normals,
//! and, on a cylinder, by the turn of the direction across (`4 t / (r g)`: it moves by at most `2 t`,
//! `t` for the normal and `t` for the edge's direction) and the level's own radius
//! (`(1 / g - 1) / r`). `t = 1.1 sigma`: under half a radian the chord is under `1.04` sines.
//!
//! That is the jump across the net's line. An edge a little off it (`LINE_WIDTH`) is judged by it
//! too: the faces touch all along the edge, so their second fundamental forms differ only across
//! the edge, and the jump there is this one over the squared cosine of the angle between the two.
//!
//! **The sense.** `sigma` does not tell a smooth edge from a cusp. The normals' angle stays by 0 or
//! by pi all along a connected edge once `sigma` is small all along it, so one point tells which.
//!
//! Every bound is an outward-rounded one; the support's unit vectors are taken as unit, which moves
//! its radius by a rounding. A piece that is not proved is halved, `MAX_HALVINGS` times. The first
//! still unproved ends it, so a face that is no such fillet costs a few pieces.

use super::{add3, basis2, domain, invalid, scale, spans_meeting, sub3, Pair, Use, I3, OP};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::Result;
use crate::geom::interval_vector::{cross, dot, norm};
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::nurbs::math::UNIT;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{Brep, EdgeId, FaceId};

/// Halvings of one knot span along the edge before it is left unproved.
const MAX_HALVINGS: u32 = 8;

/// Largest degree of the net along the edge: its binomials, and those of twice it, are exact.
const MAX_ALONG: usize = 24;

/// How wide, as a share of the domain, the pcurve's box may be across a line of the net for the
/// edge to be taken along that line. What is proved holds over the whole width, so a file's edge
/// that lies a little off the line is proved too; a wider one is another curve.
const LINE_WIDTH: f64 = 1e-3;

/// The width up to which the box is the line itself: over it, an edge not proved may be one that
/// only the width keeps from it, and nothing is said.
const SURE_WIDTH: f64 = 1e-6;

/// How far past the domain, as a share of it, the pcurve's box may reach: it is taken onto the
/// domain's end as the face's evaluator takes it, so what is proved is what the face is there. As
/// far as a box may be wide and still be the line itself ([`SURE_WIDTH`]).
const PAST_END: f64 = 1e-6;

/// The least share of a knot span proved on: a pcurve that reaches a rounding into a span would
/// leave a piece too short to read.
const LEAST_SHARE: f64 = 1.0 / 16.0;

/// The largest `|f| / r` of a cylinder: within it the level's gradient is over a half.
const NEAR: f64 = 0.25;

/// A homogeneous point `(x w, y w, z w, w)`, enclosed.
type H4 = [Ivl; 4];

/// A surface with a closed form that another face runs into.
#[derive(Debug, Clone, Copy)]
pub enum Support {
    /// The plane through `origin` with the unit normal `normal`.
    Plane {
        /// A point of it.
        origin: Vec3,
        /// Its unit normal, either way.
        normal: Vec3,
    },
    /// The cylinder of radius `radius` about the line through `origin` along the unit `axis`.
    Cylinder {
        /// A point of its axis.
        origin: Vec3,
        /// Its unit axis, either way.
        axis: Vec3,
        /// Its radius.
        radius: f64,
    },
}

impl Support {
    const fn origin(&self) -> Vec3 {
        match self {
            Self::Plane { origin, .. } | Self::Cylinder { origin, .. } => *origin,
        }
    }
}

/// The net read along the edge: `along` in the edge's direction, `across` it.
struct Line<'a> {
    net: &'a Nurbs,
    /// Whether the edge runs in the net's `v`.
    swapped: bool,
    /// The degree, the count of points, and the knots along the edge.
    along: (usize, usize, &'a [f64]),
    /// The same across it.
    across: (usize, usize, &'a [f64]),
    /// The pcurve's range along the edge.
    range: (f64, f64),
    /// Where across it the edge lies.
    at: Ivl,
    /// Whether that is the line itself ([`SURE_WIDTH`]).
    sure: bool,
}

impl<'a> Line<'a> {
    /// The line of `of`'s net the edge runs on over its parameters `t`, `None` where it is no line
    /// of the net or leaves its domain.
    fn of(of: &'a Use, t: Ivl) -> Option<Self> {
        let net = &of.net;
        let (u, v) = of.sub_span_box(t)?;
        let u = onto(u, domain(&net.u, net.p)?)?;
        let v = onto(v, domain(&net.v, net.q)?)?;
        let in_u = (net.p, net.nu, net.u.as_slice());
        let in_v = (net.q, net.nv, net.v.as_slice());
        let thin = (u.is_within(LINE_WIDTH), v.is_within(LINE_WIDTH));
        let (swapped, along, across, over, on) = match thin {
            (false, true) => (false, in_u, in_v, u.x, v),
            (true, false) => (true, in_v, in_u, v.x, u),
            _ => return None,
        };
        Some(Self {
            net,
            swapped,
            along,
            across,
            range: (over.lo, over.hi),
            at: on.x,
            sure: on.is_within(SURE_WIDTH),
        })
    }

    /// The control point `i` along and `j` across, from `origin`.
    fn point(&self, i: usize, j: usize, origin: Vec3) -> Option<H4> {
        let (iu, iv) = if self.swapped { (j, i) } else { (i, j) };
        let from = 4 * (iu * self.net.nv + iv);
        let &[x, y, z, w] = self.net.pw.get(from..from + 4)? else {
            return None;
        };
        let w = Ivl::from(w);
        let off = |a: f64, o: f64| Ivl::from(a) - Ivl::from(o) * w;
        Some([off(x, origin.x), off(y, origin.y), off(z, origin.z), w])
    }

    /// The rows of each knot span across the edge that it meets: one, or both sides of a knot
    /// line inside the net.
    fn sides(&self, origin: Vec3) -> Option<Vec<Rows>> {
        let (q, n, knots) = self.across;
        spans_meeting(knots, q, n, self.at.lo, self.at.hi)
            .into_iter()
            .map(|span| self.rows(origin, span))
            .collect()
    }

    /// The control points of `A_0`, `A_1`, and `A_2` along the edge (module docs), from `origin`,
    /// with the net's polynomial of the knot span `span` across the edge.
    fn rows(&self, origin: Vec3, span: usize) -> Option<Rows> {
        let (q, _, knots) = self.across;
        let (&a, &b) = (knots.get(span)?, knots.get(span + 1)?);
        let at = Ivl::new(self.at.lo.max(a), self.at.hi.min(b));
        if !at.is_finite() {
            return None;
        }
        let first = span.checked_sub(q)?;
        let [n0, n1, n2] = basis2(knots, span, q, at)?;
        // The functions sum to 1 and their derivatives to 0, so each row is taken from the point
        // nearest the edge: where the edge is known within a width, only the net's size across it
        // is multiplied by that, not how far it is from the origin.
        let mut nearest = (0, f64::NEG_INFINITY);
        for (j, x) in n0.iter().enumerate() {
            if x.mid() > nearest.1 {
                nearest = (j, x.mid());
            }
        }
        let mut rows = [Vec::new(), Vec::new(), Vec::new()];
        for i in 0..self.along.1 {
            let mut points = Vec::new();
            for j in 0..=q {
                points.push(self.point(i, first + j, origin)?);
            }
            let base = *points.get(nearest.0)?;
            let zero = [Ivl::from(0.0); 4];
            let terms = [(base, &n0), (zero, &n1), (zero, &n2)];
            for (row, (from, by)) in rows.iter_mut().zip(terms) {
                let mut sum = from;
                for (point, &b) in points.iter().zip(by) {
                    for (s, (&x, &o)) in sum.iter_mut().zip(point.iter().zip(&base)) {
                        *s = *s + (x - o) * b;
                    }
                }
                row.push(sum);
            }
        }
        Some(rows)
    }

    /// The parts of the knot spans along the edge that it runs over: each span and its ends.
    fn parts(&self) -> Vec<(usize, f64, f64)> {
        let (p, n, knots) = self.along;
        let (lo, hi) = self.range;
        let mut parts = Vec::new();
        for k in p..n {
            let (Some(&a), Some(&b)) = (knots.get(k), knots.get(k + 1)) else {
                continue;
            };
            let (from, to) = (a.max(lo), b.min(hi));
            let runs_over = from < to;
            if !runs_over {
                continue;
            }
            let least = LEAST_SHARE * (b - a);
            // (a part shorter than that is at one end of the span: the rest of it is on the other
            // side, or on both)
            let from = from.min(to - least).max(a);
            let to = to.max(from + least).min(b);
            parts.push((k, from, to));
        }
        parts
    }
}

/// A range on a domain ([`onto`]) and the domain's size.
struct On {
    x: Ivl,
    size: f64,
}

impl On {
    /// Whether it is no wider than `share` of the domain.
    fn is_within(&self, share: f64) -> bool {
        self.x.hi - self.x.lo <= share * self.size
    }
}

/// `x` taken onto the domain `(lo, hi)`; `None` where it leaves it by more than a rounding.
fn onto(x: Ivl, (lo, hi): (f64, f64)) -> Option<On> {
    let size = hi - lo;
    let past = PAST_END * size;
    let within = size > 0.0 && x.is_finite() && x.lo >= lo - past && x.hi <= hi + past;
    within.then(|| {
        let at = |y: f64| y.max(lo).min(hi);
        On {
            x: Ivl::new(at(x.lo), at(x.hi)),
            size,
        }
    })
}

/// The control points of `A_0`, `A_1`, and `A_2` along the edge (module docs).
type Rows = [Vec<H4>; 3];

/// A piece of the edge: the Bernstein coefficients of `A_0`, `A_1`, and `A_2` over it.
type Piece = [Vec<H4>; 3];

/// The Bernstein coefficients over `[a, b]`, in span `k`, of the spline of degree `p` with control
/// points `row`: its blossoms at `p - i` times `a` and `i` times `b`.
fn bezier(row: &[H4], knots: &[f64], p: usize, k: usize, a: f64, b: f64) -> Option<Vec<H4>> {
    let first = k.checked_sub(p)?;
    let active = row.get(first..=k)?;
    let mut out = Vec::new();
    for i in 0..=p {
        let mut level = active.to_vec();
        for r in 1..=p {
            let x = Ivl::from(if r + i <= p { a } else { b });
            let mut next = Vec::new();
            for (m, pair) in level.windows(2).enumerate() {
                let &[before, after] = pair else {
                    return None;
                };
                let from = Ivl::from(*knots.get(first + r + m)?);
                let to = Ivl::from(*knots.get(k + 1 + m)?);
                let width = to - from;
                if !width.is_positive() {
                    return None;
                }
                let (keep, take) = ((to - x) / width, (x - from) / width);
                next.push(mix(&before, keep, &after, take));
            }
            level = next;
        }
        out.push(*level.first()?);
    }
    Some(out)
}

/// `a s + b t`.
fn mix(a: &H4, s: Ivl, b: &H4, t: Ivl) -> H4 {
    let [ax, ay, az, aw] = *a;
    let [bx, by, bz, bw] = *b;
    [
        ax * s + bx * t,
        ay * s + by * t,
        az * s + bz * t,
        aw * s + bw * t,
    ]
}

/// The two halves of a polynomial in Bernstein form (de Casteljau at the middle).
fn halves(row: &[H4]) -> (Vec<H4>, Vec<H4>) {
    let half = Ivl::from(0.5);
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut level = row.to_vec();
    while let (Some(&first), Some(&last)) = (level.first(), level.last()) {
        left.push(first);
        right.push(last);
        level = level
            .iter()
            .zip(level.iter().skip(1))
            .map(|(a, b)| mix(a, half, b, half))
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The binomials `C(n, 0..=n)`: exact for `n <= 2 MAX_ALONG`.
fn binomials(n: usize) -> Vec<f64> {
    let mut row = vec![1.0];
    for _ in 0..n {
        let mut next = vec![1.0];
        next.extend(row.iter().zip(row.iter().skip(1)).map(|(a, b)| a + b));
        next.push(1.0);
        row = next;
    }
    row
}

/// The product of two polynomials in Bernstein form.
fn product(a: &[Ivl], b: &[Ivl]) -> Vec<Ivl> {
    let (p, q) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    let (in_a, in_b) = (binomials(p), binomials(q));
    let mut out = vec![Ivl::from(0.0); p + q + 1];
    for (i, (&x, cx)) in a.iter().zip(&in_a).enumerate() {
        for (z, (&y, cy)) in out.iter_mut().skip(i).zip(b.iter().zip(&in_b)) {
            *z = *z + x * y * Ivl::from(cx * cy);
        }
    }
    for (z, c) in out.iter_mut().zip(binomials(p + q)) {
        *z = *z / Ivl::from(c);
    }
    out
}

/// `a + b`, coefficient by coefficient.
fn plus(a: &[Ivl], b: &[Ivl]) -> Vec<Ivl> {
    a.iter().zip(b).map(|(&x, &y)| x + y).collect()
}

/// `a s`.
fn times(a: &[Ivl], s: Ivl) -> Vec<Ivl> {
    a.iter().map(|&x| x * s).collect()
}

/// The degree of a polynomial of `coefficients` coefficients, as a factor.
fn degree(coefficients: usize) -> Ivl {
    let degree = u32::try_from(coefficients.saturating_sub(1)).map_or(f64::INFINITY, f64::from);
    Ivl::from(degree)
}

/// The derivative of a polynomial in Bernstein form, over the piece's `[0, 1]`.
fn slope(a: &[Ivl]) -> Vec<Ivl> {
    let by = degree(a.len());
    let mut out: Vec<Ivl> = a
        .iter()
        .zip(a.iter().skip(1))
        .map(|(&x, &y)| (y - x) * by)
        .collect();
    if out.is_empty() {
        out.push(Ivl::from(0.0));
    }
    out
}

/// The largest magnitude of a polynomial on its piece, from its coefficients.
fn size(a: &[Ivl]) -> Ivl {
    Ivl::from(a.iter().fold(0.0, |most: f64, x| most.max(x.mag())))
}

/// The range of a polynomial on its piece, from its coefficients.
fn range(a: &[Ivl]) -> Option<Ivl> {
    a.iter().copied().reduce(Ivl::hull)
}

/// The coordinate `m` of a row's coefficients.
fn part(row: &[H4], m: usize) -> Vec<Ivl> {
    row.iter().filter_map(|h| h.get(m).copied()).collect()
}

/// `H` and `D` of `f = G(S) = H / D` and their first two derivatives across the edge (module docs).
fn small(support: &Support, [a0, a1, a2]: &Piece) -> ([Vec<Ivl>; 3], [Vec<Ivl>; 3]) {
    let i3 = |v: Vec3| [v.x, v.y, v.z].map(Ivl::from);
    let two = Ivl::from(2.0);
    let w = [part(a0, 3), part(a1, 3), part(a2, 3)];
    match *support {
        Support::Plane { normal, .. } => {
            let n = i3(normal);
            let height = |row: &[H4]| -> Vec<Ivl> {
                row.iter().map(|&[x, y, z, _]| dot(n, [x, y, z])).collect()
            };
            ([height(a0), height(a1), height(a2)], w)
        }
        Support::Cylinder { axis, radius, .. } => {
            let axis = i3(axis);
            // square to the axis, a quarter turned: the same lengths and products
            let off = |row: &[H4]| -> [Vec<Ivl>; 3] {
                let turned: Vec<I3> = row
                    .iter()
                    .map(|&[x, y, z, _]| cross(axis, [x, y, z]))
                    .collect();
                [0, 1, 2].map(|m| turned.iter().filter_map(|v| v.get(m).copied()).collect())
            };
            let (x0, x1, x2) = (off(a0), off(a1), off(a2));
            let [w0, w1, w2] = &w;
            let r = Ivl::from(radius);
            let less = Ivl::from(0.0) - r * r;
            let form = |x: &[Vec<Ivl>; 3], y: &[Vec<Ivl>; 3], ww: &[Ivl]| {
                x.iter()
                    .zip(y)
                    .fold(times(ww, less), |sum, (a, b)| plus(&sum, &product(a, b)))
            };
            let (w00, w01) = (product(w0, w0), product(w0, w1));
            let (w11, w02) = (product(w1, w1), product(w0, w2));
            let one = Ivl::from(1.0);
            let h2 = plus(&form(&x1, &x1, &w11), &form(&x0, &x2, &w02));
            (
                [
                    times(&form(&x0, &x0, &w00), one / (two * r)),
                    times(&form(&x0, &x1, &w01), one / r),
                    times(&h2, one / r),
                ],
                [w00, times(&w01, two), times(&plus(&w11, &w02), two)],
            )
        }
    }
}

/// The net's partials over a piece, `s` over the piece's `[0, 1]`: `S_s`, `S_v`, and the magnitudes
/// of `S_ss`, `S_sv`, and `S_vv`.
struct Partials {
    ds: I3,
    dv: I3,
    second: [Ivl; 3],
}

/// [`Partials`] by the quotient rule over the rows' boxes, from a point of the piece; `None` where
/// the weight is not proved positive.
fn partials([a0, a1, a2]: &Piece) -> Option<Partials> {
    // near the middle of the piece, any point serves
    let &[x, y, z, w] = a0.get(a0.len() / 2)?;
    let o = [x, y, z].map(|c| Ivl::from(c.mid() / w.mid()));
    let from = |row: &[H4]| -> Vec<H4> {
        row.iter()
            .map(|&[x, y, z, w]| {
                let [a, b, c] = sub3([x, y, z], scale(o, w));
                [a, b, c, w]
            })
            .collect()
    };
    let (a0, a1, a2) = (from(a0), from(a1), from(a2));
    // a row's box and its weight's, differentiated `times` along the edge
    let over = |row: &[H4], times: usize| -> Option<(I3, Ivl)> {
        let of = |m: usize| {
            let mut c = part(row, m);
            for _ in 0..times {
                c = slope(&c);
            }
            range(&c)
        };
        Some(([of(0)?, of(1)?, of(2)?], of(3)?))
    };
    let (x, w) = over(&a0, 0)?;
    if !w.is_positive() {
        return None;
    }
    let per = Ivl::from(1.0) / w;
    let two = Ivl::from(2.0);
    let ((x_s, w_s), (x_ss, w_ss)) = (over(&a0, 1)?, over(&a0, 2)?);
    let ((x_v, w_v), (x_sv, w_sv)) = (over(&a1, 0)?, over(&a1, 1)?);
    let (x_vv, w_vv) = over(&a2, 0)?;
    let s = scale(x, per);
    let ds = scale(sub3(x_s, scale(s, w_s)), per);
    let dv = scale(sub3(x_v, scale(s, w_v)), per);
    let dss = sub3(x_ss, add3(scale(ds, two * w_s), scale(s, w_ss)));
    let mixed = add3(add3(scale(ds, w_v), scale(dv, w_s)), scale(s, w_sv));
    let dsv = sub3(x_sv, mixed);
    let dvv = sub3(x_vv, add3(scale(dv, two * w_v), scale(s, w_vv)));
    let most = |v: I3| Ivl::from(norm(scale(v, per)).hi);
    Some(Partials {
        ds,
        dv,
        second: [most(dss), most(dsv), most(dvv)],
    })
}

/// The bounds over `piece` of the sine of the angle between the net's normal and the support's, and
/// of the jump between their curvatures across the edge (module docs); `None` where it gives none.
fn bounds(support: &Support, piece: &Piece) -> Option<(f64, f64)> {
    let (h, d) = small(support, piece);
    let [h0, h1, h2] = &h;
    let [d0, d1, d2] = &d;
    let least = range(d0)?.lo;
    let positive = least > 0.0;
    if !positive {
        return None;
    }
    let one = Ivl::from(1.0);
    let two = Ivl::from(2.0);
    let per = one / Ivl::from(least);
    let (d0_s, d1_s) = (slope(d0), slope(d1));
    let h0_s = slope(h0);
    let f = size(h0) * per;
    let f_v = (size(h1) + f * size(d1)) * per;
    let f_s = (size(&h0_s) + f * size(&d0_s)) * per;
    let f_vv = (size(h2) + two * f_v * size(d1) + f * size(d2)) * per;
    let f_sv = (size(&slope(h1)) + f_s * size(d1) + f_v * size(&d0_s) + f * size(&d1_s)) * per;
    let f_ss = (size(&slope(&h0_s)) + two * f_s * size(&d0_s) + f * size(&slope(&d0_s))) * per;
    // one over the gradient's length, and one over the radius
    let (per_g, bend) = match *support {
        Support::Plane { .. } => (one, Ivl::from(0.0)),
        Support::Cylinder { radius, .. } => {
            let share = f / Ivl::from(radius);
            let near = share.hi <= NEAR;
            if !near {
                return None;
            }
            (
                one / (one - two * Ivl::from(share.hi)).sqrt(),
                one / Ivl::from(radius),
            )
        }
    };
    let Partials { ds, dv, second } = partials(piece)?;
    let (long, wide) = (norm(ds), norm(dv));
    let area = norm(cross(ds, dv));
    if !(long.is_positive() && area.is_positive()) {
        return None;
    }
    let area = Ivl::from(area.lo);
    let sine = (f_s * Ivl::from(wide.hi) + f_v * Ivl::from(long.hi)) / area * per_g;
    let turn = Ivl::from(1.1) * sine;
    let mu = Ivl::from(dot(ds, dv).mag()) / Ivl::from(long.lo) / Ivl::from(long.lo);
    let [ss, sv, vv] = second;
    let part = |f: Ivl, s: Ivl| f * per_g + turn * s;
    let sum = part(f_vv, vv) + two * mu * part(f_sv, sv) + mu * mu * part(f_ss, ss);
    let across = area / Ivl::from(long.hi);
    let jump = sum / across / across + (Ivl::from(4.0) * turn * per_g + (per_g - one)) * bend;
    Some((sine.hi, jump.hi))
}

/// Whether the angle's sine and the jump ([`bounds`]) are proved within `max_sine` and `max_bend` all
/// over the piece `whole`, halved where its bounds do not tell.
///
/// # Errors
///
/// A cancellation.
fn is_proved(
    k: &Kernel,
    support: &Support,
    whole: Piece,
    max_sine: f64,
    max_bend: f64,
) -> Result<bool> {
    let mut left: Vec<(Piece, u32)> = vec![(whole, 0)];
    while let Some((piece, halved)) = left.pop() {
        k.check_cancelled(OP)?;
        let proved = bounds(support, &piece)
            .is_some_and(|(sine, jump)| sine <= max_sine && jump <= max_bend);
        if proved {
            continue;
        }
        if halved == MAX_HALVINGS {
            return Ok(false);
        }
        let [(l0, r0), (l1, r1), (l2, r2)] = piece.each_ref().map(|row| halves(row));
        left.push(([r0, r1, r2], halved + 1));
        left.push(([l0, l1, l2], halved + 1));
    }
    Ok(true)
}

/// Whether the face `f` of edge `e`, a spline net that `e` runs along a line of, is proved to meet
/// the face on `e`'s other side, which lies on `support`, within the angle `max_angle` (radians,
/// over 0, at most a half) and to bend across that line as it does, their curvatures at most
/// `max_bend` apart (one over a length), all along `e`. `Some(false)`: not proved, `f` meets it
/// with a crease, a cusp, or a jump, or by more than this can tell. `None` where this says nothing:
/// `e` is no line of `f`'s net, or lies off one by enough to leave it unproved, or `f` is on both
/// its sides, or `f` is a blend measured against its definition. On a knot line inside the net both
/// of its sides must hold. Both faces need their UV curves.
///
/// # Errors
///
/// [`SolidError::InvalidInput`](crate::error::SolidError::InvalidInput) for a `max_angle` or a
/// `max_bend` out of range; a cancellation; those of the topology queries and the evaluations.
pub fn bends_as_support(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    f: FaceId,
    support: &Support,
    max_angle: f64,
    max_bend: f64,
) -> Result<Option<bool>> {
    if !(max_angle > 0.0 && max_angle <= 0.5 && max_bend.is_finite() && max_bend >= 0.0) {
        return Err(invalid("an angle up to a half and a bend not negative"));
    }
    if let Support::Cylinder { radius, .. } = support {
        if !(radius.is_finite() && *radius > 0.0) {
            return Err(invalid("a cylinder of some radius"));
        }
    }
    let Some(mut pair) = Pair::of(k, b, e)? else {
        return Ok(None);
    };
    let (Some(&t0), Some(&t1)) = (pair.breaks.first(), pair.breaks.last()) else {
        return Ok(None);
    };
    let on = [eu1::face(b, pair.a.eu)?, eu1::face(b, pair.c.eu)?].map(|x| x == Some(f));
    if on[0] == on[1] {
        return Ok(None);
    }
    let same_way = pair.node(0.5 * (t0 + t1))?.q.is_positive();
    let of = if on[0] { &pair.a } else { &pair.c };
    if of.plane || !of.clamps || of.definition.is_some() {
        return Ok(None);
    }
    let Some(line) = Line::of(of, Ivl::new(t0, t1)) else {
        return Ok(None);
    };
    let (p, _, knots) = line.along;
    if p > MAX_ALONG {
        return Ok(None);
    }
    let Some(sides) = line.sides(support.origin()) else {
        return Ok(None);
    };
    if !same_way {
        return Ok(Some(false));
    }
    // (the sine rounded down: `det::sin` is within 2 ulps)
    let max_sine = det::sin(max_angle) * (1.0 - 8.0 * UNIT);
    let parts = line.parts();
    if parts.is_empty() {
        return Ok(None);
    }
    for [r0, r1, r2] in &sides {
        for &(span, from, to) in &parts {
            let over = |row: &[H4]| bezier(row, knots, p, span, from, to);
            let (Some(a0), Some(a1), Some(a2)) = (over(r0), over(r1), over(r2)) else {
                return Ok(None);
            };
            if !is_proved(k, support, [a0, a1, a2], max_sine, max_bend)? {
                return Ok(line.sure.then_some(false));
            }
        }
    }
    Ok(Some(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h4(v: [f64; 4]) -> H4 {
        v.map(Ivl::from)
    }

    /// The rows of `S(s, v) = p + s d + v a + v^2 c / 2` along `v = 0`, `s` in `[0, 1]`.
    fn ruled(p: [f64; 3], d: [f64; 3], a: [f64; 3], c: [f64; 3]) -> Piece {
        let end = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
        let row = |x: [f64; 3], w: f64| h4([x[0], x[1], x[2], w]);
        [
            vec![row(p, 1.0), row(end, 1.0)],
            vec![row(a, 0.0), row(a, 0.0)],
            vec![row(c, 0.0), row(c, 0.0)],
        ]
    }

    /// A sheet on the plane z = 0 along y = 0 that bends up by 0.3 across the line jumps by 0.3,
    /// and one that leans by 0.01 across it meets the plane at `atan(0.01)`.
    #[test]
    fn a_sheet_on_a_plane_jumps_by_its_own_bend() {
        let plane = Support::Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let (x, y) = ([5.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
        // (twice the speed across: four times the second derivative for the same bend)
        let bent = ruled([1.0, 0.0, 0.0], x, y, [0.0, 0.0, 1.2]);
        let (sine, jump) = bounds(&plane, &bent).unwrap();
        assert!(sine < 1e-12, "{sine}");
        assert!((0.3..0.3 + 1e-9).contains(&jump), "{jump}");
        let leaning = ruled([1.0, 0.0, 0.0], x, [0.0, 2.0, 0.02], [0.0; 3]);
        let (sine, _) = bounds(&plane, &leaning).unwrap();
        let want = det::sin(det::atan(0.01));
        assert!((want - 1e-12..want + 1e-9).contains(&sine), "{sine} {want}");
    }

    /// Beside the cylinder of radius 2 about z, along the ruling x = 2: the tangent plane jumps by
    /// `1 / 2` across it, a sheet that bends as the cylinder does by nothing.
    #[test]
    fn a_sheet_on_a_cylinder_is_measured_against_its_radius() {
        let round = Support::Cylinder {
            origin: Vec3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 2.0,
        };
        let (at, z, y) = ([2.0, 0.0, 0.0], [0.0, 0.0, 5.0], [0.0, 1.0, 0.0]);
        let (sine, jump) = bounds(&round, &ruled(at, z, y, [0.0; 3])).unwrap();
        assert!(sine < 1e-12, "{sine}");
        assert!((0.5 - 1e-12..0.5 + 1e-9).contains(&jump), "{jump}");
        let (_, jump) = bounds(&round, &ruled(at, z, y, [-0.5, 0.0, 0.0])).unwrap();
        assert!(jump < 1e-9, "{jump}");
    }

    /// The Bernstein coefficients of a spline over a part of a span, and of its halves, are its
    /// own values at the ends: `x = s^2` with knots 0, 0, 0, 1, 3, 3, 3 over `[1, 2]`.
    #[test]
    fn a_part_of_a_span_is_the_same_polynomial() {
        let knots = [0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0];
        // the blossom of s^2 at each pair of inner knots
        let row: Vec<H4> = [0.0, 0.0, 3.0, 9.0]
            .into_iter()
            .map(|x| h4([x, 0.0, 0.0, 1.0]))
            .collect();
        let over = bezier(&row, &knots, 2, 3, 1.0, 2.0).unwrap();
        let near = |row: &[H4], want: [f64; 3]| {
            let got = part(row, 0);
            assert_eq!(got.len(), 3);
            for (x, w) in got.iter().zip(want) {
                assert!(x.lo <= w && w <= x.hi && x.hi - x.lo < 1e-12, "{x:?} {w}");
            }
        };
        near(&over, [1.0, 2.0, 4.0]);
        let (left, right) = halves(&over);
        near(&left, [1.0, 1.5, 2.25]);
        near(&right, [2.25, 3.0, 4.0]);
        // (s^2)^2 and its slope at the ends of [1, 2]
        let x = part(&over, 0);
        let fourth = product(&x, &x);
        let ends = |c: &[Ivl]| (c.first().unwrap().mid(), c.last().unwrap().mid());
        let (a, b) = ends(&fourth);
        assert!((a - 1.0).abs() < 1e-12 && (b - 16.0).abs() < 1e-12);
        let (a, b) = ends(&slope(&fourth));
        assert!((a - 4.0).abs() < 1e-11 && (b - 32.0).abs() < 1e-11);
    }

    /// A net of degrees (1, 2) over `[0, 1] x [0, 2]`, flat (z = 0) up to its knot line v = 1 and
    /// `c (v - 1)^2 / 2` high past it, `y = v`. The bend jumps by `c` there, and each side has its own
    /// rows; off the knot line there is one side.
    fn kinked(c: f64) -> Nurbs {
        // (the blossom of (v - 1)^2 / 2 at the inner knots (0, 1), (1, 2), (2, 2) is 0, 0, 1/2)
        let across = [(0.0, 0.0), (0.5, 0.0), (1.5, 0.0), (2.0, 0.5 * c)];
        let pw = [0.0, 5.0]
            .into_iter()
            .flat_map(|x| across.into_iter().flat_map(move |(y, z)| [x, y, z, 1.0]))
            .collect();
        Nurbs {
            p: 1,
            q: 2,
            nu: 2,
            nv: 4,
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
            pw,
        }
    }

    fn along_u(net: &Nurbs, at: Ivl) -> Line<'_> {
        Line {
            net,
            swapped: false,
            along: (net.p, net.nu, &net.u),
            across: (net.q, net.nv, &net.v),
            range: (0.0, 1.0),
            at,
            sure: true,
        }
    }

    #[test]
    fn a_knot_line_is_read_on_both_its_sides() {
        let plane = Support::Plane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let k = Kernel::default();
        let net = kinked(0.3);
        let proved = |at: f64, max_bend: f64| -> Vec<bool> {
            let line = along_u(&net, Ivl::from(at));
            let sides = line.sides(plane.origin()).unwrap();
            let [(span, from, to)] = line.parts()[..] else {
                panic!("one span along");
            };
            sides
                .iter()
                .map(|rows| {
                    let whole = rows
                        .each_ref()
                        .map(|row| bezier(row, &net.u, net.p, span, from, to).unwrap());
                    is_proved(&k, &plane, whole, 1e-3, max_bend).unwrap()
                })
                .collect()
        };
        assert_eq!(proved(1.0, 0.1), [true, false]);
        assert_eq!(proved(1.0, 0.31), [true, true]);
        assert_eq!(proved(0.5, 0.1), [true]);
        assert_eq!(proved(0.0, 0.1), [true]);
    }

    /// A box that ends a rounding past the domain is taken onto its end; one that leaves it is not.
    #[test]
    fn a_range_a_rounding_past_the_domain_is_on_its_end() {
        let end = onto(Ivl::new(2.0, 2.0 + 1e-6), (0.0, 2.0)).unwrap();
        assert_eq!(end.x, Ivl::from(2.0));
        assert!(end.is_within(SURE_WIDTH));
        assert!(onto(Ivl::new(1.9, 2.1), (0.0, 2.0)).is_none());
        let wide = onto(Ivl::new(0.5, 1.0), (0.0, 2.0)).unwrap();
        assert!(!wide.is_within(LINE_WIDTH));
    }
}
