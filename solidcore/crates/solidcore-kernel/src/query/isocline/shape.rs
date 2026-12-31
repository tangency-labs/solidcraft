//! The curves [`super::search`] found, cut, joined and made into lines, circles and splines.
//!
//! A curve is kept as [`Span`]s: a stretch of a [`Piece`] with the exact point and tangent at both of
//! its ends. Every point asked for between is solved on the surface again, so nothing here is
//! approximated before [`Part::make`], which measures what it makes: at five places of every span of the
//! finished spline. Between them its distance from the exact curve is not proved.

use std::f64::consts::TAU;

use super::field::{Field, Run};
use super::search::{Chain, Piece};
use crate::curve::curve::Curve as KernelCurve;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_basic::Curve as Nurb;
use crate::nurbs::math::{CPoint, NOW, NOZ};

const OP: &str = "query::isocline::shape";
/// Two directions this far apart (radians) go on smoothly.
const SMOOTH: f64 = 1e-4;
/// A line or a circle is recognised from points this near it (mm).
const EXACT: f64 = 1e-7;
/// A span is halved this many times at most.
const DEEPEST: usize = 14;
/// The largest error of the angle along a made spline, as a sine.
const OFF: f64 = 2e-5;

/// A curve's form.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A straight line.
    Line {
        /// Where it starts.
        start: Vec3,
        /// Where it ends.
        end: Vec3,
    },
    /// An arc, right-handed about `normal`; a circle where `sweep` is a full turn.
    Arc {
        /// Its centre.
        centre: Vec3,
        /// The unit vector it turns about.
        normal: Vec3,
        /// Where it starts.
        start: Vec3,
        /// The angle it turns through, in radians.
        sweep: f64,
    },
    /// Any other curve.
    Spline(Spline),
}

/// A clamped cubic spline that is smooth at its knots, not rational.
#[derive(Clone, Debug, PartialEq)]
pub struct Spline {
    /// The knots: four at each end, two at each between.
    pub knots: Vec<f64>,
    /// The control points.
    pub points: Vec<Vec3>,
    /// Whether the end goes on smoothly into the start.
    pub closed: bool,
}

fn unit(v: Vec3) -> Option<Vec3> {
    v.length_and_unit().map(|(_, u)| u)
}

fn mix(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    a * (1.0 - t) + b * t
}

fn on_bezier(b: &[Vec3; 4], t: f64) -> Vec3 {
    let (p, q, r) = (mix(b[0], b[1], t), mix(b[1], b[2], t), mix(b[2], b[3], t));
    mix(mix(p, q, t), mix(q, r, t), t)
}

impl Spline {
    /// Its spans between the knots.
    fn beziers(&self) -> Vec<[Vec3; 4]> {
        let n = self.points.len();
        if n < 4 {
            return Vec::new();
        }
        let inner: Vec<f64> = self.knots.iter().skip(3).step_by(2).copied().collect();
        let steps: Vec<f64> = inner
            .windows(2)
            .map(|w| w.last().zip(w.first()).map_or(0.0, |(b, a)| b - a))
            .collect();
        let handles: Vec<[Vec3; 2]> = (self.points.get(1..n - 1).unwrap_or_default())
            .chunks(2)
            .filter_map(|c| {
                c.first()
                    .copied()
                    .zip(c.last().copied())
                    .map(|(a, b)| [a, b])
            })
            .collect();
        let mut from = self.points.first().copied().unwrap_or(Vec3::ZERO);
        let last = self.points.last().copied().unwrap_or(Vec3::ZERO);
        (handles.iter().enumerate())
            .map(|(i, h)| {
                let to = match (handles.get(i + 1), steps.get(i), steps.get(i + 1)) {
                    (Some(next), Some(a), Some(b)) => mix(h[1], next[0], a / (a + b)),
                    _ => last,
                };
                let span = [from, h[0], h[1], to];
                from = to;
                span
            })
            .collect()
    }
}

impl Shape {
    /// Its two ends (one point twice for a closed curve).
    #[must_use]
    pub fn ends(&self) -> [Vec3; 2] {
        match self {
            Self::Line { start, end } => [*start, *end],
            Self::Arc { start, .. } => [*start, self.at(1.0)],
            Self::Spline(s) => {
                let end = |p: Option<&Vec3>| p.copied().unwrap_or(Vec3::ZERO);
                [end(s.points.first()), end(s.points.last())]
            }
        }
    }

    /// Whether it closes on itself.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        match self {
            Self::Line { .. } => false,
            Self::Arc { sweep, .. } => *sweep >= TAU,
            Self::Spline(s) => s.closed,
        }
    }

    /// The point at the fraction `t` of its range, from 0 to 1.
    #[must_use]
    pub fn at(&self, t: f64) -> Vec3 {
        match self {
            Self::Line { start, end } => mix(*start, *end, t),
            Self::Arc {
                centre,
                normal,
                start,
                sweep,
            } => {
                let x = *start - *centre;
                let (sin, cos) = det::sin_cos(sweep * t);
                *centre + x * cos + normal.cross(x) * sin
            }
            Self::Spline(s) => {
                let spans = s.beziers();
                let at = t.clamp(0.0, 1.0) * spans.len() as f64;
                let i = (at as usize).min(spans.len().saturating_sub(1));
                spans
                    .get(i)
                    .map_or(Vec3::ZERO, |b| on_bezier(b, at - i as f64))
            }
        }
    }

    /// An arc's centre with the unit vectors to its start and a quarter turn on, and its radius.
    #[must_use]
    pub fn frame(&self) -> Option<([Vec3; 3], f64)> {
        let Self::Arc {
            centre,
            normal,
            start,
            ..
        } = self
        else {
            return None;
        };
        let (radius, x) = (*start - *centre).length_and_unit()?;
        Some(([*centre, x, normal.cross(x)], radius))
    }

    /// The same curve gone through the other way.
    #[must_use]
    pub fn reversed(&self) -> Self {
        match self {
            Self::Line { start, end } => Self::Line {
                start: *end,
                end: *start,
            },
            Self::Arc {
                centre,
                normal,
                sweep,
                ..
            } => Self::Arc {
                centre: *centre,
                normal: *normal * -1.0,
                start: self.at(1.0),
                sweep: *sweep,
            },
            Self::Spline(s) => {
                let sum = s
                    .knots
                    .first()
                    .zip(s.knots.last())
                    .map_or(0.0, |(a, b)| a + b);
                Self::Spline(Spline {
                    knots: s.knots.iter().rev().map(|k| sum - k).collect(),
                    points: s.points.iter().rev().copied().collect(),
                    closed: s.closed,
                })
            }
        }
    }

    /// The unit direction it leaves its end (0 or 1) in, going away from the curve.
    fn way_out(&self, end: usize) -> Option<Vec3> {
        let (from, to) = match self {
            Self::Line { start, end } => (*start, *end),
            Self::Arc { centre, normal, .. } => {
                let p = self.at(if end == 0 { 0.0 } else { 1.0 });
                (Vec3::ZERO, normal.cross(p - *centre))
            }
            Self::Spline(s) => {
                let n = s.points.len();
                let (i, j) = if end == 0 {
                    (0, 1)
                } else {
                    (n.checked_sub(2)?, n.checked_sub(1)?)
                };
                (*s.points.get(i)?, *s.points.get(j)?)
            }
        };
        unit(to - from).map(|d| if end == 0 { d * -1.0 } else { d })
    }

    /// Its length.
    #[must_use]
    pub fn length(&self) -> f64 {
        match self {
            Self::Line { start, end } => start.distance(*end),
            Self::Arc {
                centre,
                start,
                sweep,
                ..
            } => start.distance(*centre) * sweep,
            Self::Spline(s) => {
                // Gauss's rule of five points on each span
                const RULE: [(f64, f64); 3] = [
                    (0.0, 0.568_888_888_888_888_9),
                    (0.538_469_310_105_683_1, 0.478_628_670_499_366_5),
                    (0.906_179_845_938_664, 0.236_926_885_056_189_1),
                ];
                let speed = |b: &[Vec3; 4], t: f64| {
                    let (p, q, r) = (b[1] - b[0], b[2] - b[1], b[3] - b[2]);
                    (mix(mix(p, q, t), mix(q, r, t), t) * 3.0).length()
                };
                (s.beziers().iter())
                    .map(|b| {
                        RULE.iter()
                            .map(|&(x, w)| {
                                let pair = if x > 0.0 {
                                    speed(b, 0.5 - 0.5 * x) + speed(b, 0.5 + 0.5 * x)
                                } else {
                                    speed(b, 0.5)
                                };
                                0.5 * w * pair
                            })
                            .sum::<f64>()
                    })
                    .sum()
            }
        }
    }

    /// How far `p` is from it.
    #[must_use]
    pub fn distance(&self, p: Vec3) -> f64 {
        let ends = self.ends();
        let to_ends = p.distance(ends[0]).min(p.distance(ends[1]));
        match self {
            Self::Line { start, end } => {
                let d = *end - *start;
                let t = (p - *start).dot(d) / d.length_squared();
                if t > 0.0 && t < 1.0 {
                    p.distance(*start + d * t)
                } else {
                    to_ends
                }
            }
            Self::Arc {
                centre,
                normal,
                start,
                sweep,
            } => {
                let x = *start - *centre;
                let out = p - *centre;
                let turn = det::atan2(normal.cross(x).dot(out), x.dot(out)).rem_euclid(TAU);
                if turn <= *sweep {
                    p.distance(self.at(turn / sweep))
                } else {
                    to_ends
                }
            }
            Self::Spline(s) => {
                const STEPS: usize = 8;
                let mut best = to_ends;
                for b in s.beziers() {
                    let at = |i: usize| on_bezier(&b, i as f64 / STEPS as f64).distance(p);
                    let near = (0..=STEPS).min_by(|i, j| at(*i).total_cmp(&at(*j)));
                    let near = near.unwrap_or(0) as f64;
                    let n = STEPS as f64;
                    let (mut lo, mut hi) = ((near - 1.0).max(0.0) / n, (near + 1.0).min(n) / n);
                    // a third off each time: down to rounding, however long the span
                    for _ in 0..80 {
                        let (x, y) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
                        if on_bezier(&b, x).distance(p) < on_bezier(&b, y).distance(p) {
                            hi = y;
                        } else {
                            lo = x;
                        }
                    }
                    best = best.min(on_bezier(&b, 0.5 * (lo + hi)).distance(p));
                }
                best
            }
        }
    }

    /// Takes an end (0 or 1) to the point of the curve, or of its going on, nearest to `to`.
    fn set_end(&mut self, end: usize, to: Vec3) {
        match self {
            Self::Line { start, end: last } => {
                if end == 0 {
                    *start = to;
                } else {
                    *last = to;
                }
            }
            Self::Arc {
                centre,
                normal,
                start,
                sweep,
            } => {
                let x = *start - *centre;
                let out = to - *centre;
                let turn = det::atan2(normal.cross(x).dot(out), x.dot(out));
                if end == 0 {
                    let (sin, cos) = det::sin_cos(turn);
                    *start = *centre + x * cos + normal.cross(x) * sin;
                    *sweep -= turn;
                } else {
                    let more = turn - *sweep;
                    *sweep += more - TAU * (more / TAU).round();
                }
            }
            Self::Spline(s) => {
                let n = s.points.len();
                let (i, j) = if end == 0 {
                    (0, 1)
                } else {
                    (n.saturating_sub(1), n.saturating_sub(2))
                };
                let by = to - s.points.get(i).copied().unwrap_or(to);
                for i in [i, j] {
                    if let Some(p) = s.points.get_mut(i) {
                        *p += by;
                    }
                }
            }
        }
    }
}

/// Whether each of nine points of `b` lies on `a` within `tol`.
fn within(a: &Shape, b: &Shape, tol: f64) -> bool {
    (0..=8).all(|i| a.distance(b.at(f64::from(i) / 8.0)) <= tol)
}

/// Whether one of `known` and `part`'s curve lies on the other; `known` is then the longer.
pub(super) fn same(known: &mut Shape, part: &Part, tol: f64) -> bool {
    let shape = part.shape();
    if within(known, &shape, tol) {
        return true;
    }
    let longer = within(&shape, known, tol);
    if longer {
        *known = shape;
    }
    longer
}

/// One end of a [`Span`]: the place in the parameters, its change with [`Span::s`], the point and
/// the unit tangent the way the span goes.
#[derive(Clone, Copy, Debug)]
struct Node {
    uv: [f64; 2],
    rate: [f64; 2],
    point: Vec3,
    tangent: Vec3,
}

/// A stretch of a piece, from `t[0]` to `t[1]` of its range (either way round).
#[derive(Clone, Copy, Debug)]
struct Span {
    piece: Piece,
    t: [f64; 2],
    /// Its range along the whole [`Traced`].
    s: [f64; 2],
    ends: [Node; 2],
}

fn node(field: &Field, piece: &Piece, t: f64, lean: f64, forward: bool) -> Option<Node> {
    let (uv, here, duv, tangent) = piece.here(field, t, lean)?;
    let turn = if forward { 1.0 } else { -1.0 };
    // per unit of the piece's own parameter
    let rate = piece.rate(field, t, lean, duv)?;
    Some(Node {
        uv,
        rate: [rate[0] * turn, rate[1] * turn],
        point: here.point,
        tangent: tangent * turn,
    })
}

impl Span {
    /// The stretch of `piece` from `a` to `b`, with the range along the whole still to be set.
    fn new(field: &Field, piece: &Piece, a: f64, b: f64) -> Option<Self> {
        let forward = b > a;
        Some(Self {
            piece: *piece,
            t: [a, b],
            s: [0.0, (b - a).abs()],
            ends: [
                node(field, piece, a, b, forward)?,
                node(field, piece, b, a, forward)?,
            ],
        })
    }

    fn halves(&self, field: &Field) -> Option<[Self; 2]> {
        let m = 0.5 * (self.t[0] + self.t[1]);
        Some([
            Self::new(field, &self.piece, self.t[0], m)?,
            Self::new(field, &self.piece, m, self.t[1])?,
        ])
    }

    /// The Hermite curve in the parameters at the fraction `x`.
    fn uv(&self, x: f64) -> [f64; 2] {
        let [a, b] = &self.ends;
        let h = (self.t[1] - self.t[0]).abs();
        let y = 1.0 - x;
        let part = |p: f64, q: f64, dp: f64, dq: f64| {
            y * y * (1.0 + 2.0 * x) * p
                + x * x * (1.0 + 2.0 * y) * q
                + h * x * y * (y * dp - x * dq)
        };
        [
            part(a.uv[0], b.uv[0], a.rate[0], b.rate[0]),
            part(a.uv[1], b.uv[1], a.rate[1], b.rate[1]),
        ]
    }

    fn reversed(&self) -> Self {
        let turned = |n: &Node| Node {
            rate: [-n.rate[0], -n.rate[1]],
            tangent: n.tangent * -1.0,
            ..*n
        };
        Self {
            piece: self.piece,
            t: [self.t[1], self.t[0]],
            s: [self.s[1], self.s[0]],
            ends: [turned(&self.ends[1]), turned(&self.ends[0])],
        }
    }

    fn chord(&self) -> f64 {
        self.ends[0].point.distance(self.ends[1].point)
    }

    /// The cubic with its ends' points and tangents that is nearest a circle's arc where they are
    /// one's; and its handles' length.
    fn bezier(&self) -> ([Vec3; 4], f64) {
        let [a, b] = &self.ends;
        let cos = a.tangent.dot(b.tangent).clamp(-1.0, 1.0);
        let half = (0.5 * (1.0 + cos)).max(0.0).sqrt();
        let handle = self.chord() * 2.0 / (3.0 * (1.0 + half));
        (
            [
                a.point,
                a.point + a.tangent * handle,
                b.point - b.tangent * handle,
                b.point,
            ],
            handle,
        )
    }

    /// Whether [`Span::bezier`] keeps to the exact curve within `tol` and to the angle.
    fn fits(&self, field: &Field, tol: f64) -> Option<bool> {
        let field = field.zone(self.piece.zone);
        let (bezier, _) = self.bezier();
        for i in 1..6 {
            let x = f64::from(i) / 6.0;
            let p = on_bezier(&bezier, x);
            let t = self.t[0] + (self.t[1] - self.t[0]) * x;
            let mut uv = self.piece.at(field, t)?;
            let mut last = None;
            for _ in 0..6 {
                let here = field.here(uv, uv)?;
                let away = p - here.point;
                // the foot on the tangent plane
                let (a, b) = (here.along_u, here.along_v);
                let (aa, ab, bb) = (a.dot(a), a.dot(b), b.dot(b));
                let det = aa * bb - ab * ab;
                let off = away.dot(here.normal).abs();
                if det.is_nan() || det <= 1e-14 * aa * bb {
                    // at a point side: from the curve's own point there
                    last = Some((away.length(), here.off.abs()));
                    break;
                }
                let (pa, pb) = (away.dot(a), away.dot(b));
                let step = [(pa * bb - pb * ab) / det, (pb * aa - pa * ab) / det];
                last = Some((off + here.distance(), here.off.abs()));
                if (a * step[0] + b * step[1]).length() < 1e-3 * tol {
                    break;
                }
                uv = [uv[0] + step[0], uv[1] + step[1]];
            }
            let (distance, off) = last?;
            // where the angle hardly changes the distance says little; the exact point then does
            let distance = if distance <= tol {
                distance
            } else {
                let exact = field.here(self.piece.at(field, t)?, uv)?;
                distance.min(exact.point.distance(p))
            };
            if !(distance <= tol && off <= OFF) {
                return Some(false);
            }
        }
        Some(true)
    }
}

/// A chain with its points and tangents, and one parameter along all of it.
#[derive(Clone, Debug)]
pub(super) struct Traced {
    spans: Vec<Span>,
}

/// `spans`, each parted until `ok` holds, and `None` in the place of one where it never does.
fn refined(
    k: &Kernel,
    field: &Field,
    spans: impl IntoIterator<Item = Span>,
    ok: impl Fn(&Span) -> Option<bool>,
) -> Result<Vec<Option<Span>>> {
    let mut out = Vec::new();
    for span in spans {
        let known = out.len();
        let mut open = vec![(span, 0)];
        while let Some((span, depth)) = open.pop() {
            k.check_cancelled(OP)?;
            let fits = ok(&span);
            if fits == Some(true) {
                out.push(Some(span));
                continue;
            }
            let halves = || span.halves(field);
            let Some([a, b]) = (fits.is_some() && depth < DEEPEST).then(halves).flatten() else {
                out.truncate(known);
                out.push(None);
                break;
            };
            open.push((b, depth + 1));
            open.push((a, depth + 1));
        }
    }
    Ok(out)
}

impl Traced {
    /// The stretches of `chain`, so short that a cubic in the parameters keeps to it within
    /// `tol` in space. A chain over the seam of a closed surface comes in one part for each side of
    /// it, one with a stretch that cannot be solved in the parts beside it, and `unclear` gets a
    /// point there.
    pub(super) fn new(
        k: &Kernel,
        field: &Field,
        chain: &Chain,
        tol: f64,
        unclear: &mut Vec<Vec3>,
    ) -> Result<Vec<Self>> {
        let ok = |span: &Span| {
            let field = field.zone(span.piece.zone);
            let m = 0.5 * (span.t[0] + span.t[1]);
            let exact = span.piece.at(field, m)?;
            let made = span.uv(0.5);
            Some(
                field
                    .here(exact, made)?
                    .point
                    .distance(field.here(made, exact)?.point)
                    <= tol,
            )
        };
        let mut spans = Vec::new();
        for (piece, forward) in &chain.pieces {
            let [a, b] = piece.range;
            let (a, b) = if *forward { (a, b) } else { (b, a) };
            let at = |x: f64| if x >= 1.0 { b } else { a + (b - a) * x };
            let steps: &[f64] = if piece.is_branch() {
                &[0.0, 0.125, 0.25, 0.5, 0.75, 0.875, 1.0]
            } else {
                &[0.0, 0.25, 0.5, 0.75, 1.0]
            };
            for w in steps.windows(2) {
                if let [x, y] = *w {
                    let made = match Span::new(field, piece, at(x), at(y)) {
                        Some(span) => refined(k, field, [span], ok)?,
                        None => vec![None],
                    };
                    if made.iter().any(Option::is_none) {
                        // (the middle of a crossing, where it is one)
                        let uv = piece.ends[0];
                        let here = field.zone(piece.zone).here(uv, piece.ends[1]);
                        let near =
                            |p: &Vec3| here.as_ref().is_some_and(|h| h.point.distance(*p) <= tol);
                        if !unclear.iter().any(near) {
                            unclear.extend(here.as_ref().map(|h| h.point));
                        }
                    }
                    spans.extend(made);
                }
            }
        }
        // the parts between the seams and the stretches left out
        let turn = |s: &Span| {
            let m = |i: usize| {
                let [a, b] = &s.ends;
                a.uv.get(i)
                    .zip(b.uv.get(i))
                    .map_or(0.0, |(a, b)| 0.5 * (a + b))
            };
            field.turn([m(0), m(1)])
        };
        let mut out: Vec<Self> = Vec::new();
        let mut last = None;
        for span in spans {
            let Some(span) = span else {
                last = None;
                continue;
            };
            let now = turn(&span);
            match out.last_mut() {
                Some(part) if last == Some(now) => part.spans.push(span),
                _ => out.push(Self { spans: vec![span] }),
            }
            last = Some(now);
        }
        for part in &mut out {
            let mut s = 0.0;
            for span in &mut part.spans {
                let end = s + span.chord().max(1e-12);
                span.s = [s, end];
                s = end;
            }
        }
        Ok(out)
    }

    pub(super) fn range(&self) -> [f64; 2] {
        [0.0, self.spans.last().map_or(0.0, |s| s.s[1])]
    }

    /// The curve in the surface's own parameters, over [`Traced::range`].
    pub(super) fn uv_curve(&self, field: &Field) -> Result<KernelCurve> {
        let mut points = Vec::new();
        let mut knots = Vec::new();
        let mut push = |uv: [f64; 2]| {
            points.push(CPoint::new(uv[0], uv[1], NOZ, NOW));
        };
        for (i, span) in self.spans.iter().enumerate() {
            let middle = span.uv(0.5);
            let own = |uv: [f64; 2]| field.own(uv, middle);
            let h = (span.t[1] - span.t[0]).abs() / 3.0;
            let [a, b] = &span.ends;
            if i == 0 {
                push(own(a.uv));
                knots.extend([span.s[0]; 4]);
            }
            push(own([a.uv[0] + a.rate[0] * h, a.uv[1] + a.rate[1] * h]));
            push(own([b.uv[0] - b.rate[0] * h, b.uv[1] - b.rate[1] * h]));
            push(own(b.uv));
            knots.extend([span.s[1]; 3]);
        }
        knots.extend(knots.last().copied());
        let nurb = Nurb::new(points, 3, knots)?;
        Ok(KernelCurve::from(BSplineCurve::from_gw_nurb(2, &nurb)))
    }

    /// The stretch over `range` of [`Traced::range`].
    pub(super) fn arc(&self, field: &Field, range: [f64; 2]) -> Option<Part> {
        let whole = self.range();
        let near = 1e-9 * whole[1];
        let mut spans = Vec::new();
        for span in &self.spans {
            let [s0, s1] = span.s;
            let (a, b) = (range[0].max(s0), range[1].min(s1));
            if b - a <= near.min(0.5 * (s1 - s0)) {
                continue;
            }
            if a - s0 <= near && s1 - b <= near {
                spans.push(*span);
                continue;
            }
            let t = |s: f64| {
                let x = (s - s0) / (s1 - s0);
                if s - s0 <= near {
                    span.t[0]
                } else if s1 - s <= near {
                    span.t[1]
                } else {
                    span.t[0] + (span.t[1] - span.t[0]) * x
                }
            };
            spans.extend(Span::new(field, &span.piece, t(a), t(b)));
        }
        (!spans.is_empty()).then_some(Part {
            spans,
            closed: false,
            made: None,
        })
    }
}

/// A curve on one face.
#[derive(Clone, Debug)]
pub(super) struct Part {
    spans: Vec<Span>,
    closed: bool,
    made: Option<Shape>,
}

/// The parts of `arcs`, cut where they turn a corner and joined where they go on smoothly.
pub(super) fn joined(arcs: Vec<Part>, tol: f64) -> Vec<Part> {
    let on = |a: &Node, b: &Node| a.tangent.distance(b.tangent) <= SMOOTH;
    let mut parts: Vec<Vec<Span>> = Vec::new();
    for arc in arcs {
        let mut now: Vec<Span> = Vec::new();
        for span in arc.spans {
            if now.last().is_some_and(|l| !on(&l.ends[1], &span.ends[0])) {
                parts.push(std::mem::take(&mut now));
            }
            now.push(span);
        }
        parts.push(now);
    }
    parts.retain(|p| p.iter().map(Span::chord).sum::<f64>() > 0.1 * tol);
    let mut out = Vec::new();
    while let Some(mut part) = parts.pop() {
        let mut closed = false;
        while let (Some(first), Some(last)) = (part.first(), part.last()) {
            let (start, end) = (first.ends[0], last.ends[1]);
            let long = part.iter().map(Span::chord).sum::<f64>() > 4.0 * tol;
            if long && start.point.distance(end.point) <= tol && on(&start, &end) {
                closed = true;
                // what fills the gap, shorter than the tolerance, is closed over with it
                let at = [start.point, end.point];
                let far = |p: &Node| at.iter().all(|q| q.distance(p.point) > tol);
                parts.retain(|o| {
                    o.iter().map(Span::chord).sum::<f64>() > 2.0 * tol
                        || o.iter().any(|s| s.ends.iter().any(far))
                });
                break;
            }
            // the best one to go on with, at either end, either way round
            let mut best: Option<(f64, usize, bool, bool)> = None;
            for (i, other) in parts.iter().enumerate() {
                let (Some(a), Some(b)) = (other.first(), other.last()) else {
                    continue;
                };
                let (a, b) = (a.ends[0], b.ends[1]);
                for (at_end, flip) in [(true, false), (true, true), (false, false), (false, true)] {
                    let mine = if at_end { end } else { start };
                    let its = if at_end == flip { b } else { a };
                    let way = if flip { -1.0 } else { 1.0 };
                    let off = mine.tangent.distance(its.tangent * way);
                    if mine.point.distance(its.point) <= tol
                        && off <= SMOOTH
                        && best.is_none_or(|(o, ..)| off < o)
                    {
                        best = Some((off, i, at_end, flip));
                    }
                }
            }
            let Some((_, i, at_end, flip)) = best else {
                break;
            };
            let mut other = parts.swap_remove(i);
            if flip {
                other = other.iter().rev().map(Span::reversed).collect();
            }
            if at_end {
                part.extend(other);
            } else {
                other.extend(part);
                part = other;
            }
        }
        // one point and one tangent where two spans meet
        let n = part.len();
        for i in 0..n {
            let j = if i + 1 < n {
                i + 1
            } else if closed && n > 1 {
                0
            } else {
                break;
            };
            let (Some(a), Some(b)) = (part.get(i), part.get(j)) else {
                break;
            };
            let (a, b) = (a.ends[1], b.ends[0]);
            let point = mix(a.point, b.point, 0.5);
            let tangent = unit(a.tangent + b.tangent).unwrap_or(a.tangent);
            for (i, e) in [(i, 1), (j, 0)] {
                if let Some(node) = part.get_mut(i).and_then(|s| s.ends.get_mut(e)) {
                    (node.point, node.tangent) = (point, tangent);
                }
            }
        }
        out.push(Part {
            spans: part,
            closed,
            made: None,
        });
    }
    out.reverse();
    out
}

impl Part {
    pub(super) fn first(&self) -> Vec3 {
        self.spans.first().map_or(Vec3::ZERO, |s| s.ends[0].point)
    }

    /// Whether `other` is the same curve as this one ([`same`]), which is then the longer of the two.
    pub(super) fn takes(&mut self, other: &Self, tol: f64) -> bool {
        let mut shape = self.shape();
        let same = same(&mut shape, other, tol);
        if same && self.made.as_ref() != Some(&shape) {
            self.clone_from(other);
        }
        same
    }

    pub(super) fn shape(&self) -> Shape {
        self.made.clone().unwrap_or_else(|| Shape::Line {
            start: self.first(),
            end: self.first(),
        })
    }

    /// Makes the curve within `tol` of the exact one; `false` where that did not succeed.
    pub(super) fn make(&mut self, k: &Kernel, field: &Field, tol: f64) -> Result<bool> {
        self.made = match self.exact(field) {
            Some(exact) => Some(exact),
            None => self.spline(k, field, tol)?.map(Shape::Spline),
        };
        Ok(self.made.is_some())
    }

    /// The line or the circle it is.
    fn exact(&self, field: &Field) -> Option<Shape> {
        let mut points = Vec::new();
        for span in &self.spans {
            points.push(span.ends[0].point);
            for x in [0.25, 0.5, 0.75] {
                let t = span.t[0] + (span.t[1] - span.t[0]) * x;
                let uv = span.piece.at(field, t)?;
                points.push(field.zone(span.piece.zone).here(uv, uv)?.point);
            }
        }
        points.push(self.spans.last()?.ends[1].point);
        let start = *points.first()?;
        let end = *points.last()?;
        let size = points.iter().fold(0.0_f64, |m, p| m.max(p.length()));
        let tol = EXACT.max(1e-13 * size);
        if !self.closed {
            let d = unit(end - start)?;
            if (points.iter()).all(|p| {
                let x = *p - start;
                (x - d * x.dot(d)).length() <= tol
            }) {
                return Some(Shape::Line { start, end });
            }
        }
        // the circle through three of them that are far apart
        let n = points.len();
        let (a, b, c) = (start, *points.get(n / 3)?, *points.get(2 * n / 3)?);
        let (u, v) = (b - a, c - a);
        let w = u.cross(v);
        let ww = w.length_squared();
        if ww.is_nan() || ww <= 1e-18 * u.length_squared() * v.length_squared() {
            return None;
        }
        let to = (w.cross(u) * v.length_squared() + v.cross(w) * u.length_squared()) * (0.5 / ww);
        let centre = a + to;
        let radius = to.length();
        let normal = unit(w)?;
        // three points near one another tell the centre badly
        let tol = tol.max(1e-15 * radius * radius / u.length().max(1e-300));
        if tol > 10.0 * EXACT.max(1e-13 * size)
            || !points.iter().all(|p| {
                let x = *p - centre;
                (x.length() - radius).abs() <= tol && x.dot(normal).abs() <= tol
            })
        {
            return None;
        }
        let turn = |p: Vec3| {
            let x = start - centre;
            let y = p - centre;
            det::atan2(normal.cross(x).dot(y), x.dot(y)).rem_euclid(TAU)
        };
        let sweep = if self.closed { TAU } else { turn(end) };
        Some(Shape::Arc {
            centre,
            normal,
            start,
            sweep,
        })
    }

    fn spline(&self, k: &Kernel, field: &Field, tol: f64) -> Result<Option<Spline>> {
        // (half the tolerance is left for the joints, which may have been that far apart)
        let spans = self.spans.iter().copied();
        let spans = refined(k, field, spans, |s| s.fits(field, 0.5 * tol))?;
        let spans: Option<Vec<Span>> = spans.into_iter().collect();
        let Some(spans) = spans.and_then(|spans| self.jointed(spans)) else {
            return Ok(None);
        };
        // measured as it is made, its joints as they are now
        for span in &spans {
            k.check_cancelled(OP)?;
            if span.fits(field, tol) != Some(true) {
                return Ok(None);
            }
        }
        Ok(self.through(&spans))
    }

    /// `spans` with one point and one tangent where two of them meet.
    fn jointed(&self, mut spans: Vec<Span>) -> Option<Vec<Span>> {
        // the points and tangents where spans were joined are the joined ones
        for (mine, end) in [(0, 0), (spans.len().checked_sub(1)?, 1)] {
            let given = if end == 0 {
                self.spans.first()?.ends[0]
            } else {
                self.spans.last()?.ends[1]
            };
            if let Some(node) = spans.get_mut(mine).and_then(|s| s.ends.get_mut(end)) {
                *node = given;
            }
        }
        for i in 1..spans.len() {
            let (Some(a), Some(b)) = (spans.get(i - 1), spans.get(i)) else {
                continue;
            };
            let (a, b) = (a.ends[1], b.ends[0]);
            let point = mix(a.point, b.point, 0.5);
            let tangent = unit(a.tangent + b.tangent)?;
            for (i, e) in [(i - 1, 1), (i, 0)] {
                if let Some(node) = spans.get_mut(i).and_then(|s| s.ends.get_mut(e)) {
                    (node.point, node.tangent) = (point, tangent);
                }
            }
        }
        Some(spans)
    }

    /// The spline of `spans`.
    fn through(&self, spans: &[Span]) -> Option<Spline> {
        let mut points = Vec::new();
        let mut knots = vec![0.0; 2];
        let mut at = 0.0;
        for span in spans {
            let ([a, b, c, d], handle) = span.bezier();
            if points.is_empty() {
                points.push(a);
            }
            points.extend([b, c]);
            knots.extend([at; 2]);
            at += 3.0 * handle;
            if std::ptr::eq(span, spans.last()?) {
                points.push(d);
            }
        }
        knots.extend([at; 4]);
        Some(Spline {
            knots,
            points,
            closed: self.closed,
        })
    }

    /// The unit tangent at an end (0 or 1).
    fn tangent(&self, end: usize) -> Option<Vec3> {
        let span = if end == 0 {
            self.spans.first()
        } else {
            self.spans.last()
        }?;
        span.ends.get(end).map(|n| n.tangent)
    }
}

/// Makes ends of curves on different faces that meet, as they do on an edge the faces share, one
/// point.
pub(super) fn meet(parts: &mut [(usize, Part)], tol: f64) {
    let near = 10.0 * tol;
    let ends: Vec<_> = (parts.iter().enumerate())
        .filter(|(_, (_, p))| !p.closed)
        .flat_map(|(i, (f, p))| {
            let ends = p.shape().ends();
            [(i, *f, 0, ends[0]), (i, *f, 1, ends[1])]
        })
        .collect();
    let mut moves = Vec::new();
    for (n, &(i, f, e, p)) in ends.iter().enumerate() {
        for &(j, g, h, q) in ends.iter().skip(n + 1) {
            if f == g || p.distance(q) > near || p == q {
                continue;
            }
            let of = |i: usize, e: usize| parts.get(i).and_then(|(_, p)| p.tangent(e));
            let (Some(s), Some(t)) = (of(i, e), of(j, h)) else {
                continue;
            };
            // where the two tangents meet; between the ends where they go on into each other
            let (d, dot) = (q - p, s.dot(t));
            let slant = 1.0 - dot * dot;
            let to = if slant > 1e-4 {
                let x = (d.dot(s) - d.dot(t) * dot) / slant;
                let y = (d.dot(s) * dot - d.dot(t)) / slant;
                mix(p + s * x, q + t * y, 0.5)
            } else {
                mix(p, q, 0.5)
            };
            if to.distance(p) <= near && to.distance(q) <= near {
                moves.push((i, e, to));
                moves.push((j, h, to));
            }
        }
    }
    let mut moved = std::collections::BTreeSet::new();
    for (i, e, to) in moves {
        if moved.insert((i, e)) {
            if let Some(shape) = parts.get_mut(i).and_then(|(_, p)| p.made.as_mut()) {
                shape.set_end(e, to);
            }
        }
    }
}

/// The curves that go on into one another where their ends are within `near`, each with whether it
/// is gone through forward ([`super::Isoclines::wires`]).
pub(super) fn wires(shapes: &[&Shape], near: f64) -> Vec<Vec<(usize, bool)>> {
    let mut ends = Vec::new();
    for (i, s) in shapes.iter().enumerate().filter(|(_, s)| !s.is_closed()) {
        for (e, p) in s.ends().into_iter().enumerate() {
            ends.push((i, e, p, s.way_out(e)));
        }
    }
    // the pairs that meet, the straightest first
    let mut pairs = Vec::new();
    for (n, a) in ends.iter().enumerate() {
        for b in ends.iter().skip(n + 1) {
            if a.0 != b.0 && a.2.distance(b.2) <= near {
                // -1 where one goes straight on into the other
                let turn = a.3.zip(b.3).map_or(1.0, |(s, t)| s.dot(t));
                pairs.push((turn, (a.0, a.1), (b.0, b.1)));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut next = std::collections::BTreeMap::new();
    for (_, a, b) in pairs {
        if !next.contains_key(&a) && !next.contains_key(&b) {
            next.insert(a, b);
            next.insert(b, a);
        }
    }
    let mut left: std::collections::BTreeSet<usize> = (0..shapes.len()).collect();
    let mut out = Vec::new();
    // from the free ends first, then round the closed ones
    let free = (ends.iter().map(|e| (e.0, e.1))).filter(|e| !next.contains_key(e));
    for (first, end) in free.chain((0..shapes.len()).map(|i| (i, 0))) {
        let mut wire = Vec::new();
        let (mut i, mut e) = (first, end);
        while left.remove(&i) {
            wire.push((i, e == 0));
            let Some(&(j, f)) = next.get(&(i, 1 - e)) else {
                break;
            };
            (i, e) = (j, f);
        }
        if !wire.is_empty() {
            out.push(wire);
        }
    }
    out.sort_by_key(|w| w.iter().map(|(i, _)| *i).min());
    out
}

impl Piece {
    /// How the place in the parameters changes with the piece's own parameter at `t`: along `duv`,
    /// the direction [`Piece::here`] gave.
    fn rate(&self, field: &Field, t: f64, lean: f64, duv: [f64; 2]) -> Option<[f64; 2]> {
        if let Some(run) = self.run() {
            let [along, _] = run.of(duv);
            let k = 1.0 / along.abs();
            return k.is_finite().then_some([duv[0] * k, duv[1] * k]);
        }
        // a branch: its speed measured, its direction known
        let h = 1e-3 * (lean - t);
        let (a, b) = (self.at(field, t)?, self.at(field, t + h)?);
        let c = self.at(field, t + 2.0 * h)?;
        let part = |a: f64, b: f64, c: f64| (4.0 * b - 3.0 * a - c) / (2.0 * h);
        Some([part(a[0], b[0], c[0]), part(a[1], b[1], c[1])])
    }

    fn run(&self) -> Option<Run> {
        match self.shape {
            super::search::Shape::Graph { run, .. } | super::search::Shape::Side { run, .. } => {
                Some(run)
            }
            super::search::Shape::Branch { .. } => None,
        }
    }

    fn is_branch(&self) -> bool {
        self.run().is_none()
    }
}
