//! Proved bounds of a tool's helical shadow ([`super::ScrewFrame`]): what an outline edge does
//! between the points its shadow is fitted through.
//!
//! An edge's rational Bézier pieces give its point and first two derivatives over any part of it
//! as intervals that hold them everywhere on the part ([`Tensor`]), and through them its distance
//! `ρ` from the screw's axis, its angle `θ` and its height `ζ` along its helix. From those:
//!
//! - [`EdgePath::within_reach`]: the parts of the edge within a distance of the axis, each crossing
//!   isolated (`ρ² - r²` is a polynomial over the square of the weight: a part where it, or its
//!   derivative, keeps its sign holds none or one);
//! - [`EdgePath::held`]: how far the fitted curve strays from the shadow at most, anywhere, with
//!   every angle and height the shadow takes. Over short parts: what the two differ by at a part's ends,
//!   and `h² / 8` times the largest second derivative of the difference between
//!   ([`super::super::bounds::above_chord`]), of which only what is square to the curve counts;
//! - [`angles_held`]: the angles a whole tool spans within the reach, from the control points of its
//!   faces and edges cut fine (a cone of angles below half a turn is convex, so it holds what the
//!   points span).
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::super::bounds::{one_signed, patches, Tensor};
use super::super::canal::{bezier_pieces, H};
use super::{dot, sub, ScrewFrame, V};
use crate::blend::fillet_section::interval::Ivl;
use crate::eval::geometry::{Curve, Surface};
use crate::math::det;

/// The most halvings of a part of an edge.
const MOST_HALVINGS: u32 = 48;
/// The most parts looked at along one edge.
const MOST_PARTS: usize = 1 << 16;
/// A part of an edge narrower than this share of it that is still undecided about the reach is
/// left to its middle: the edge there runs along the reach within rounding.
const SLIVER: f64 = 1e-12;
/// How often a patch or an edge's piece is halved, each way, for [`angles_held`].
const HALVINGS: u32 = 4;

/// How far a shadow may be proved to stray from a fit made to `tolerance`: twice it. The fit is
/// measured halfway between its points, where it strays most only nearly.
#[must_use]
pub fn proof_tolerance(tolerance: f64) -> f64 {
    2.0 * tolerance
}

fn ivl(x: f64) -> Ivl {
    Ivl::from(x)
}

/// A quantity along an edge with its first two derivatives, over a part of it.
#[derive(Clone, Copy, Debug)]
struct Jet {
    at: Ivl,
    d: Ivl,
    dd: Ivl,
}

/// One Bézier piece of an edge: `X w`, `Y w`, `Z w` (along the screw frame's `x`, `y` and axis) and
/// `w` over `[0, 1]`, for the edge's fractions `range`.
#[derive(Clone, Debug)]
struct Arc {
    range: [f64; 2],
    net: [Tensor; 4],
}

/// An edge's curve in a screw's frame, by the fraction along the edge's interval.
#[derive(Clone, Debug)]
pub struct EdgePath {
    lead: f64,
    arcs: Vec<Arc>,
}

/// A fitted shadow's proof ([`EdgePath::held`]).
#[derive(Clone, Copy, Debug)]
pub struct Held {
    /// The lowest and highest angle.
    pub theta: [f64; 2],
    /// The lowest and highest `ζ`.
    pub zeta: [f64; 2],
}

/// What a shadow is compared with.
#[derive(Clone, Copy, Debug)]
pub enum Against<'a> {
    /// A spline in the plane of `(ρ, 0, ζ)` over the part of the edge evenly: its knots, clamped,
    /// and control points.
    Fit(&'a [f64], &'a [V]),
    /// The segment between two points `(ρ, ζ)`.
    Segment([f64; 2], [f64; 2]),
}

/// The value at `at` of `h` (a line along v) and its two derivatives over a part.
fn jet(h: &Tensor, part: [f64; 2], scale: Ivl) -> Jet {
    let over = |t: &Tensor| t.over([[0.0; 2], part]).range();
    let d = h.dv();
    Jet {
        at: over(h),
        d: over(&d) * scale,
        dd: over(&d.dv()) * scale * scale,
    }
}

impl EdgePath {
    /// The part `interval` of `curve`, a line or a spline (every edge has one of these forms, a
    /// conic its NURBS), in `frame`'s coordinates. `None` for another curve, a spline not clamped
    /// at its ends or one with a weight that is not positive.
    #[must_use]
    pub fn new(frame: &ScrewFrame, curve: &Curve, interval: [f64; 2]) -> Option<Self> {
        let [t0, t1] = interval;
        if t1.partial_cmp(&t0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let line;
        let (knots, points): (&[f64], Vec<H>) = match curve {
            Curve::Line { start, end } => {
                line = [0.0, 0.0, 1.0, 1.0];
                (
                    &line,
                    [start, end]
                        .iter()
                        .map(|&&[x, y, z]| [ivl(x), ivl(y), ivl(z), ivl(1.0)])
                        .collect(),
                )
            }
            Curve::Spline { knots, points } => (
                knots,
                points
                    .iter()
                    .map(|&[x, y, z]| [ivl(x), ivl(y), ivl(z), ivl(1.0)])
                    .collect(),
            ),
            Curve::RationalSpline { knots, homogeneous } => {
                (knots, homogeneous.iter().map(|h| h.map(ivl)).collect())
            }
            _ => return None,
        };
        let points: Vec<H> = points.iter().map(|h| framed(frame, *h)).collect();
        let degree = knots.len().checked_sub(points.len() + 1)?;
        let is_line = matches!(curve, Curve::Line { .. });
        let mut arcs = Vec::new();
        for ([a, b], net) in bezier_pieces(degree, knots, &points)? {
            // a line runs on past its two points; a spline's pieces are cut to the interval
            let (lo, hi) = if is_line {
                (t0, t1)
            } else {
                (a.max(t0), b.min(t1))
            };
            if hi <= lo {
                continue;
            }
            let part = [(lo - a) / (b - a), (hi - a) / (b - a)];
            let along = |pick: fn(&H) -> Ivl| -> Option<Tensor> {
                Some(Tensor::new(vec![net.iter().map(pick).collect()])?.over([[0.0; 2], part]))
            };
            let net = [
                along(|[x, _, _, _]| *x)?,
                along(|[_, y, _, _]| *y)?,
                along(|[_, _, z, _]| *z)?,
                along(|[_, _, _, w]| *w)?,
            ];
            let [_, _, _, w] = &net;
            if !w.range().is_positive() {
                return None;
            }
            let share = |t: f64| (t - t0) / (t1 - t0);
            arcs.push(Arc {
                range: [share(lo), share(hi)],
                net,
            });
        }
        (!arcs.is_empty()).then_some(Self {
            lead: frame.lead,
            arcs,
        })
    }

    /// The parts of the edge within `reach` of the axis, as fractions along the outline (which
    /// runs backwards along the edge when `reversed`): every crossing found, none between them
    /// missed. A part of it that runs along the reach within rounding goes with its middle.
    /// `None` past the most parts looked at.
    #[must_use]
    pub fn within_reach(&self, reversed: bool, reach: f64) -> Option<Vec<[f64; 2]>> {
        // (from, to, inside), in order along the edge
        let mut found: Vec<([f64; 2], bool)> = Vec::new();
        let mut looked = 0usize;
        for arc in &self.arcs {
            let [x, y, _, w] = &arc.net;
            let r = ivl(reach);
            let g = x
                .product(x)
                .plus(&y.product(y))?
                .minus(&w.product(w).times((r * r).mid()))?;
            let slope = g.dv();
            let sign_at = |t: f64| g.over([[0.0; 2], [t, t]]).range().mid() <= 0.0;
            let [a, b] = arc.range;
            let place = |t: f64| a + (b - a) * t;
            let mut parts = vec![[0.0, 1.0]];
            while let Some([lo, hi]) = parts.pop() {
                looked += 1;
                if looked > MOST_PARTS {
                    return None;
                }
                let over = [[0.0; 2], [lo, hi]];
                let here = g.over(over).range();
                let mut push = |lo: f64, hi: f64, inside: bool| {
                    found.push(([place(lo), place(hi)], inside));
                };
                if one_signed(here) {
                    push(lo, hi, here.hi < 0.0);
                    continue;
                }
                if hi - lo <= SLIVER {
                    push(lo, hi, sign_at(0.5 * (lo + hi)));
                    continue;
                }
                if one_signed(slope.over(over).range()) {
                    let (at_lo, at_hi) = (sign_at(lo), sign_at(hi));
                    if at_lo == at_hi {
                        push(lo, hi, at_lo);
                        continue;
                    }
                    let (mut p, mut q) = (lo, hi);
                    for _ in 0..60 {
                        let m = 0.5 * (p + q);
                        if sign_at(m) == at_lo {
                            p = m;
                        } else {
                            q = m;
                        }
                    }
                    let m = 0.5 * (p + q);
                    push(lo, m, at_lo);
                    push(m, hi, at_hi);
                    continue;
                }
                let m = 0.5 * (lo + hi);
                parts.extend([[m, hi], [lo, m]]);
            }
        }
        // slivers go with what they lie beside, and neighbours alike are one part
        let mut runs: Vec<([f64; 2], bool)> = Vec::new();
        for ([a, b], inside) in found {
            match runs.last_mut() {
                Some((run, was)) if *was == inside || b - a <= 4.0 * SLIVER => run[1] = b,
                Some((run, was)) if run[1] - run[0] <= 4.0 * SLIVER => {
                    run[1] = b;
                    *was = inside;
                }
                _ => runs.push(([a, b], inside)),
            }
        }
        let mut merged: Vec<([f64; 2], bool)> = Vec::new();
        for (run, inside) in runs {
            match merged.last_mut() {
                Some((last, was)) if *was == inside => last[1] = run[1],
                _ => merged.push((run, inside)),
            }
        }
        if let Some((first, _)) = merged.first_mut() {
            first[0] = 0.0;
        }
        if let Some((last, _)) = merged.last_mut() {
            last[1] = 1.0;
        }
        let mut out: Vec<[f64; 2]> = merged
            .into_iter()
            .filter(|(_, inside)| *inside)
            .map(|([a, b], _)| if reversed { [1.0 - b, 1.0 - a] } else { [a, b] })
            .collect();
        if reversed {
            out.reverse();
        }
        Some(out)
    }

    /// `(ρ, θ, ζ)` over the part `[a, b]` (fractions of the edge) of the arc `arc`, with
    /// derivatives by the fraction; `θ`'s own value is left whole. `None` where the part may meet
    /// the axis.
    fn over(&self, arc: &Arc, [a, b]: [f64; 2]) -> Option<[Jet; 3]> {
        let [lo, hi] = arc.range;
        let part = [(a - lo) / (hi - lo), (b - lo) / (hi - lo)];
        let scale = ivl(1.0) / (ivl(hi) - ivl(lo));
        let [x, y, z, w] = arc.net.each_ref().map(|h| jet(h, part, scale));
        // (X / W)' = (X' - W' x) / W, (X / W)'' = (X'' - 2 W' x' - W'' x) / W
        let by_w = |h: Jet| {
            let at = h.at / w.at;
            let d = (h.d - w.d * at) / w.at;
            let dd = (h.dd - ivl(2.0) * w.d * d - w.dd * at) / w.at;
            Jet { at, d, dd }
        };
        let [x, y, z] = [x, y, z].map(by_w);
        let square = x.at.square() + y.at.square();
        if !square.is_positive() {
            return None;
        }
        let at = square.sqrt();
        let d = (x.at * x.d + y.at * y.d) / at;
        let speed = x.d.square() + y.d.square();
        let rho = Jet {
            at,
            d,
            dd: (speed + x.at * x.dd + y.at * y.dd - d.square()) / at,
        };
        let turn = (x.at * y.d - y.at * x.d) / square;
        let theta = Jet {
            at: Ivl::whole(),
            d: turn,
            dd: ((x.at * y.dd - y.at * x.dd) - ivl(2.0) * at * d * turn) / square,
        };
        let lead = ivl(self.lead);
        let zeta = Jet {
            at: Ivl::whole(),
            d: z.d - lead * theta.d,
            dd: z.dd - lead * theta.dd,
        };
        // the height, for `at`
        Some([rho, theta, Jet { at: z.at, ..zeta }])
    }

    /// The derivatives of `ρ` and `ζ` by the fraction over `[a, b]`, as far as the edge goes, over
    /// all its pieces there. `None` where the part may meet the axis.
    fn tangent(&self, [a, b]: [f64; 2]) -> Option<[Ivl; 2]> {
        let mut out: Option<[Ivl; 2]> = None;
        for arc in &self.arcs {
            let part = [a.max(arc.range[0]), b.min(arc.range[1])];
            if part[1] < part[0] {
                continue;
            }
            let [rho, _, zeta] = self.over(arc, part)?;
            out = Some(match out {
                None => [rho.d, zeta.d],
                Some([r, z]) => [r.hull(rho.d), z.hull(zeta.d)],
            });
        }
        out
    }

    /// `(ρ, θ, ζ)` at one fraction, `θ` the one of its angles nearest `near`.
    fn point(&self, arc: &Arc, f: f64, near: f64) -> Option<[Ivl; 3]> {
        let [lo, hi] = arc.range;
        let t = (f - lo) / (hi - lo);
        let [x, y, z, w] = arc
            .net
            .each_ref()
            .map(|h| h.over([[0.0; 2], [t, t]]).range());
        let [x, y, z] = [x / w, y / w, z / w];
        let rho = (x.square() + y.square()).sqrt();
        if !rho.is_positive() {
            return None;
        }
        let tau = core::f64::consts::TAU;
        let angle = det::atan2(y.mid(), x.mid());
        let angle = angle + ((near - angle) / tau).round() * tau;
        // the interval point's own width as an angle, and a few roundings of the arctangent
        let wide = ((x.hi - x.lo).max(y.hi - y.lo) / rho.lo) + 1e-15 * (1.0 + angle.abs());
        let theta = Ivl::checked(angle - 2.0 * wide, angle + 2.0 * wide);
        Some([rho, theta, z - ivl(self.lead) * theta])
    }

    /// Proves the shadow of the part `range` of the outline (`reversed` as in
    /// [`EdgePath::within_reach`]) within `tolerance` of `against` everywhere: each point of
    /// either from the other, or for a segment the whole shadow from it.
    /// Returns the angles, from the one nearest `near` at its start on, and the heights it takes.
    /// `None` where it is not shown.
    #[must_use]
    pub fn held(
        &self,
        range: [f64; 2],
        reversed: bool,
        against: Against<'_>,
        near: f64,
        tolerance: f64,
    ) -> Option<Held> {
        let [r0, r1] = range;
        let width = r1 - r0;
        if width.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        // the share t of the part, to the edge's fraction and back
        let fraction = |t: f64| {
            let along = r0 + width * t;
            if reversed {
                1.0 - along
            } else {
                along
            }
        };
        let share = |f: f64| ((if reversed { 1.0 - f } else { f }) - r0) / width;
        // the fit's pieces over [0, 1], or the segment as one
        let target = Target::new(against)?;
        let mut stops: Vec<f64> = target.pieces.iter().map(|p| p.range[0]).collect();
        stops.extend(self.arcs.iter().flat_map(|a| a.range).map(share));
        stops.retain(|t| *t > 1e-13 && *t < 1.0 - 1e-13);
        stops.extend([0.0, 1.0]);
        stops.sort_by(f64::total_cmp);
        let mut out = Held {
            theta: [f64::INFINITY, f64::NEG_INFINITY],
            zeta: [f64::INFINITY, f64::NEG_INFINITY],
        };
        let mut last = near;
        let mut looked = 0usize;
        for pair in stops.windows(2) {
            let &[s0, s1] = pair else { return None };
            if s1 <= s0 {
                continue;
            }
            let middle = 0.5 * (s0 + s1);
            let arc = self.arcs.iter().find(|a| {
                let f = fraction(middle);
                a.range[0] <= f && f <= a.range[1]
            })?;
            let piece = target
                .pieces
                .iter()
                .find(|p| p.range[0] <= middle && middle <= p.range[1])?;
            let mut parts = vec![([s0, s1], 0u32)];
            while let Some(([a, b], halvings)) = parts.pop() {
                looked += 1;
                if looked > MOST_PARTS {
                    return None;
                }
                let step = self.step(
                    arc,
                    piece,
                    &target,
                    [a, b],
                    [fraction(a), fraction(b)],
                    last,
                );
                if let Some((theta, zeta, off, end)) = step {
                    if off <= tolerance {
                        out.theta = [out.theta[0].min(theta.lo), out.theta[1].max(theta.hi)];
                        out.zeta = [out.zeta[0].min(zeta.lo), out.zeta[1].max(zeta.hi)];
                        last = end;
                        continue;
                    }
                }
                if halvings >= MOST_HALVINGS {
                    return None;
                }
                let m = 0.5 * (a + b);
                parts.extend([([m, b], halvings + 1), ([a, m], halvings + 1)]);
            }
        }
        Some(out)
    }

    /// One part `[a, b]` of the share, `[fa, fb]` its fractions: every angle, every `ζ`, how far
    /// the shadow and its target differ at most, and the angle at its end. `None` where the part
    /// is too long to say.
    fn step(
        &self,
        arc: &Arc,
        piece: &Piece,
        target: &Target,
        [a, b]: [f64; 2],
        [fa, fb]: [f64; 2],
        last: f64,
    ) -> Option<(Ivl, Ivl, f64, f64)> {
        let [rho, theta, zeta] = self.over(arc, [fa.min(fb), fa.max(fb)])?;
        let h = ivl(fa.max(fb)) - ivl(fa.min(fb));
        // under half a turn, so the angle at its end is the one nearest that at its start
        if (h * ivl(theta.d.mag())).hi >= 3.0 {
            return None;
        }
        let start = self.point(arc, fa, last)?;
        let [_, ta, za] = start;
        let end = self.point(arc, fb, ta.mid())?;
        let [_, tb, zb] = end;
        let bend = |dd: Ivl| (ivl(dd.mag()) * h * h * ivl(0.125)).hi;
        let wide = |x: Ivl, by: f64| Ivl::checked(x.lo - by, x.hi + by);
        let angles = wide(ta.hull(tb), bend(theta.dd));
        let heights = wide(za.hull(zb), bend(zeta.dd));
        // the shadow's derivatives by the fraction to those by the share
        let turn = (ivl(fb) - ivl(fa)) / (ivl(b) - ivl(a));
        let second = [rho.dd, zeta.dd].map(|d| d * turn * turn);
        let first = [rho.d * turn, zeta.d * turn];
        let tangent = |by: f64| {
            let by = (ivl(by) * ivl(turn.mag())).hi;
            self.tangent([fa.min(fb) - by, fa.max(fb) + by])
                .map(|t| t.map(|d| d * turn))
        };
        let off = target.off(piece, [a, b], [start, end], first, second, tangent)?;
        off.is_finite().then_some((angles, heights, off, tb.mid()))
    }
}

/// One polynomial piece of a fit, `(ρ, ζ)` over `[0, 1]` for the shares `range`.
struct Piece {
    range: [f64; 2],
    net: [Tensor; 2],
}

/// What a shadow is compared with, in pieces.
struct Target {
    pieces: Vec<Piece>,
    /// A segment's unit direction and length; the shadow is then compared across and along it.
    along: Option<([Ivl; 2], Ivl)>,
}

impl Target {
    fn new(against: Against<'_>) -> Option<Self> {
        match against {
            Against::Fit(knots, points) => {
                let degree = knots.len().checked_sub(points.len() + 1)?;
                let pts: Vec<H> = points
                    .iter()
                    .map(|&[r, _, z]| [ivl(r), ivl(z), ivl(0.0), ivl(1.0)])
                    .collect();
                let (first, last) = (*knots.first()?, *knots.last()?);
                let share = |t: f64| (t - first) / (last - first);
                let pieces = bezier_pieces(degree, knots, &pts)?
                    .into_iter()
                    .map(|([a, b], net)| {
                        Some(Piece {
                            range: [share(a), share(b)],
                            net: [
                                Tensor::new(vec![net.iter().map(|&[r, _, _, _]| r).collect()])?,
                                Tensor::new(vec![net.iter().map(|&[_, z, _, _]| z).collect()])?,
                            ],
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(Self {
                    pieces,
                    along: None,
                })
            }
            Against::Segment([r0, z0], [r1, z1]) => {
                let (dr, dz) = (ivl(r1) - ivl(r0), ivl(z1) - ivl(z0));
                let length = (dr.square() + dz.square()).sqrt();
                if !length.is_positive() {
                    return None;
                }
                let net = |p: f64, q: f64| Tensor::new(vec![vec![ivl(p), ivl(q)]]);
                Some(Self {
                    pieces: vec![Piece {
                        range: [0.0, 1.0],
                        net: [net(r0, r1)?, net(z0, z1)?],
                    }],
                    along: Some(([dr / length, dz / length], length)),
                })
            }
        }
    }

    /// How far the shadow, `(ρ, θ, ζ)` at the ends of the part `[a, b]` of the share and with
    /// derivatives `first` and `second` over it, lies from this at most: from a segment, any point
    /// of it; from a fit, as below. `tangent` gives the shadow's first derivatives over the part
    /// carried on by a share either side.
    ///
    /// A fit's points lie from the shadow's at the same share by `e`, mostly along the curve, which
    /// moves nothing. With `t` the shadow's direction at the part's middle and `n` square to it,
    /// let `e_t` and `e_n` bound the parts of `e`. The shadow runs one way along `t` about the part, so it
    /// has a point as far along `t` as the fit's, by a share of `e_t` over its speed along
    /// `t` away; from there to the fit's point is `e_n` and what the shadow turns aside on the way,
    /// `e_t` times its steepest slope about `t`. The fit too runs one way along `t`, so these points
    /// run over the whole shadow, from its start to its end: each lies as near the fit.
    fn off(
        &self,
        piece: &Piece,
        [a, b]: [f64; 2],
        ends: [[Ivl; 3]; 2],
        first: [Ivl; 2],
        second: [Ivl; 2],
        tangent: impl Fn(f64) -> Option<[Ivl; 2]>,
    ) -> Option<f64> {
        let h = ivl(b) - ivl(a);
        let eighth = h * h * ivl(0.125);
        let most = |x: Ivl, y: Ivl, dd: Ivl| ivl(x.mag().max(y.mag())) + ivl(dd.mag()) * eighth;
        let [start, end] = ends.map(|[r, _, z]| [r, z]);
        if let Some(([dr, dz], length)) = self.along {
            let [r0, z0] = piece.net.each_ref().map(|t| t.over([[0.0; 2]; 2]).range());
            let across = |[r, z]: [Ivl; 2]| (r - r0) * dz - (z - z0) * dr;
            let on = |[r, z]: [Ivl; 2]| (r - r0) * dr + (z - z0) * dz;
            let [rr, zz] = second;
            let side = most(across(start), across(end), rr * dz - zz * dr);
            // how far past either end of the segment it runs
            let bend = ivl((rr * dr + zz * dz).mag()) * eighth;
            let (s, e) = (on(start), on(end));
            let before = -(s.lo.min(e.lo));
            let after = (ivl(s.hi.max(e.hi)) - length).hi;
            let past = (ivl(before.max(after)) + bend).hi.max(0.0);
            return Some((side.square() + ivl(past).square()).sqrt().hi);
        }
        let [lo, hi] = piece.range;
        let scale = ivl(1.0) / (ivl(hi) - ivl(lo));
        let part = [(a - lo) / (hi - lo), (b - lo) / (hi - lo)];
        let at = |t: f64| {
            piece
                .net
                .each_ref()
                .map(|n| n.over([[0.0; 2], [t, t]]).range())
        };
        let [pa, pb] = part;
        let apart = |[r, z]: [Ivl; 2], [sr, sz]: [Ivl; 2]| [r - sr, z - sz];
        let (ea, eb) = (apart(at(pa), start), apart(at(pb), end));
        let [fr, fz] = piece.net.each_ref().map(|n| jet(n, part, scale));
        let bend = apart([fr.dd, fz.dd], second);
        // the shadow's direction, near enough: any direction will do
        let [r, z] = first.map(Ivl::mid);
        let size = det::hypot(r, z);
        if size.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
            return None;
        }
        let (tr, tz) = (ivl(r / size), ivl(z / size));
        let on = |[r, z]: [Ivl; 2]| r * tr + z * tz;
        let across = |[r, z]: [Ivl; 2]| r * tz - z * tr;
        let e_t = most(on(ea), on(eb), on(bend)).hi;
        let e_n = most(across(ea), across(eb), across(bend));
        let speed = on(first);
        if !speed.is_positive() || !on([fr.d, fz.d]).is_positive() {
            return None;
        }
        let away = (ivl(2.0) * ivl(e_t) / speed).hi;
        let about = tangent(away)?;
        let slowest = on(about);
        if !slowest.is_positive() || (slowest * ivl(away)).lo < e_t {
            return None;
        }
        let slope = ivl(across(about).mag()) / ivl(slowest.lo);
        // at the edge's own ends the shadow goes no further: what the fit is off by there
        let past = [(a, ea), (b, eb)]
            .into_iter()
            .filter(|(t, _)| *t <= 0.0 || *t >= 1.0)
            .map(|(_, [r, z])| (r.square() + z.square()).sqrt().hi)
            .fold(0.0, f64::max);
        // not exactly unit
        let unit = (tr.square() + tz.square()).sqrt();
        Some(((e_n + ivl(e_t) * slope) / unit + ivl(past)).hi)
    }
}

/// A homogeneous point in the screw frame's coordinates (along `x`, `y` and the axis, from its
/// origin).
fn framed(frame: &ScrewFrame, [x, y, z, w]: H) -> H {
    let [ox, oy, oz] = frame.origin.map(ivl);
    let d = [x - ox * w, y - oy * w, z - oz * w];
    let along = |a: V| {
        let ([p, q, r], [a, b, c]) = (d, a.map(ivl));
        p * a + q * b + r * c
    };
    [along(frame.x), along(frame.y), along(frame.axis), w]
}

/// The lowest and highest angle about `frame`'s axis of the part within `reach` of a solid with the
/// curved faces `faces` (spline surfaces, each with the box of its parameters the face lies in),
/// the edges `edges` (each with its interval) and the corners `points`, and of the angles `seen`
/// (lowest and highest); every angle is taken nearest `seen`'s middle. A flat face's angles are its
/// edges'. `None` where the control points, cut [`HALVINGS`] times, are not all shown on the
/// middle's side of the axis: the solid may reach round
/// it by half a turn or more.
#[must_use]
pub fn angles_held(
    frame: &ScrewFrame,
    faces: &[(Surface, [[f64; 2]; 2])],
    edges: &[(Curve, [f64; 2])],
    points: &[V],
    seen: [f64; 2],
    reach: f64,
) -> Option<[f64; 2]> {
    let near = 0.5 * (seen[0] + seen[1]);
    let (s, c) = det::sin_cos(near);
    // along `near`'s direction and square to it: the angle's tangent from `near` is their ratio
    let turned = |x: Ivl, y: Ivl| {
        let (s, c) = (ivl(s), ivl(c));
        [x * c + y * s, y * c - x * s]
    };
    let mut out = seen;
    // takes one box's control points: `Some(true)` once taken or beyond the reach
    let mut take = |net: &[Tensor; 4]| -> Option<bool> {
        let [x, y, _, w] = net;
        let p = x.times(c).plus(&y.times(s))?;
        let q = y.times(c).minus(&x.times(s))?;
        let w = w.range();
        let (a, b) = (p.range() / w, q.range() / w);
        if (ivl(a.mig()).square() + ivl(b.mig()).square()).sqrt().lo > reach {
            return Some(true);
        }
        if !p.range().is_positive() {
            return Some(false);
        }
        // a mean of points on `near`'s side lies between their angles
        let t = p
            .coefficients()
            .zip(q.coefficients())
            .map(|(p, q)| q / p)
            .reduce(Ivl::hull)?;
        let slack = 1e-15 * (1.0 + near.abs());
        out = [
            out[0].min(near + det::atan(t.lo) - slack),
            out[1].max(near + det::atan(t.hi) + slack),
        ];
        Some(true)
    };
    for (surface, [[u0, u1], [v0, v1]]) in faces {
        for patch in patches(surface)? {
            let [[a, b], [c, d]] = patch.domain;
            let cut = |lo: f64, hi: f64, a: f64, b: f64| {
                [((lo - a) / (b - a)).max(0.0), ((hi - a) / (b - a)).min(1.0)]
            };
            let (u, v) = (cut(*u0, *u1, a, b), cut(*v0, *v1, c, d));
            if u[1] < u[0] || v[1] < v[0] {
                continue;
            }
            let [x, y, z, w] = &patch.h;
            // the frame's coordinates are linear in the homogeneous ones
            let along = |a: V| -> Option<Tensor> {
                let [ax, ay, az] = a;
                x.times(ax)
                    .plus(&y.times(ay))?
                    .plus(&z.times(az))?
                    .minus(&w.times(dot(a, frame.origin)))
            };
            let net = [along(frame.x)?, along(frame.y)?, z.clone(), w.clone()];
            let mut boxes = vec![([u, v], 0u32)];
            while let Some(([u, v], halvings)) = boxes.pop() {
                if halvings >= HALVINGS {
                    if !take(&net.each_ref().map(|t| t.over([u, v])))? {
                        return None;
                    }
                    continue;
                }
                let (um, vm) = (0.5 * (u[0] + u[1]), 0.5 * (v[0] + v[1]));
                for u in [[u[0], um], [um, u[1]]] {
                    for v in [[v[0], vm], [vm, v[1]]] {
                        boxes.push(([u, v], halvings + 1));
                    }
                }
            }
        }
    }
    for (curve, interval) in edges {
        for arc in &EdgePath::new(frame, curve, *interval)?.arcs {
            // a straight one's ends are its corners
            let n = if matches!(curve, Curve::Line { .. }) {
                1
            } else {
                1u32 << HALVINGS
            };
            for i in 0..n {
                let part = [i, i + 1].map(|k| f64::from(k) / f64::from(n));
                if !take(&arc.net.each_ref().map(|t| t.over([[0.0; 2], part])))? {
                    return None;
                }
            }
        }
    }
    for p in points {
        let d = sub(*p, frame.origin);
        let [p, q] = turned(ivl(dot(d, frame.x)), ivl(dot(d, frame.y)));
        if !p.is_positive() {
            return None;
        }
        let at = near + det::atan2(q.mid(), p.mid());
        out = [out[0].min(at), out[1].max(at)];
    }
    (out[0] <= out[1]).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::super::Motion;
    use super::*;

    fn frame() -> ScrewFrame {
        ScrewFrame::of(&Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 1.0,
            rise: 1.0,
        })
        .unwrap()
    }

    /// A cubic spline along x from 5 to 15 (in the frame's own directions), at height nought, its
    /// `y` nought but for one control point, raised by `height` over knots 0.01 wide about the
    /// middle: a bump 0.04 of the edge wide.
    fn bumped(f: &ScrewFrame, height: f64) -> Curve {
        let mut knots = vec![0.0; 4];
        knots.extend((-2..=2).map(|i| 0.47 + 0.01 * f64::from(i)));
        knots.extend([1.0; 4]);
        let points = (0..9)
            .map(|i| {
                let x = 5.0 + 10.0 * (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                let y = if i == 4 { height } else { 0.0 };
                [0, 1, 2].map(|k| x * f.x[k] + y * f.y[k])
            })
            .collect();
        Curve::Spline { knots, points }
    }

    /// A straight edge passing 9.999 from a screw's axis: within a reach of 10 only the 0.283
    /// about its nearest point, at `f* ± √(10² − 9.999²)/60`, whichever way it runs, whole or in
    /// two Bézier pieces; and one passing 10.001 off is never within it.
    #[test]
    fn an_edge_grazing_the_reach_is_found() {
        let f = frame();
        let star = 32.5 / 64.0;
        let place = |s: f64, off: f64| {
            let x = 60.0 * (s - star);
            [0, 1, 2].map(|k| x * f.x[k] + off * f.y[k])
        };
        let half = det::sqrt(100.0 - 9.999 * 9.999) / 60.0;
        let edge = |off: f64| {
            [
                Curve::Line {
                    start: place(0.0, off),
                    end: place(1.0, off),
                },
                Curve::Spline {
                    knots: vec![0.0, 0.0, star, 1.0, 1.0],
                    points: [0.0, star, 1.0].map(|s| place(s, off)).to_vec(),
                },
            ]
        };
        for c in edge(9.999) {
            let path = EdgePath::new(&f, &c, [0.0, 1.0]).unwrap();
            let parts = path.within_reach(false, 10.0).unwrap();
            assert_eq!(parts.len(), 1, "{parts:?}");
            let [a, b] = parts[0];
            assert!((a - (star - half)).abs() <= 1e-12, "{a}");
            assert!((b - (star + half)).abs() <= 1e-12, "{b}");
            let [a, b] = path.within_reach(true, 10.0).unwrap()[0];
            assert!((a - (1.0 - star - half)).abs() <= 1e-12, "{a}");
            assert!((b - (1.0 - star + half)).abs() <= 1e-12, "{b}");
        }
        for c in edge(10.001) {
            let path = EdgePath::new(&f, &c, [0.0, 1.0]).unwrap();
            assert!(path.within_reach(false, 10.0).unwrap().is_empty());
        }
    }

    /// A wave along an edge, `ρ = 10 - 0.001 T(s)` with `T` the Chebyshev
    /// polynomial of degree 7: it crosses the reach 7 times, at `T`'s noughts, wherever samples
    /// would fall.
    #[test]
    fn every_crossing_of_the_reach_is_found() {
        let f = frame();
        // T7 on [0, 1] (its argument 2 s - 1) in Bernstein form: (-1)^(7-i) C(14, 2 i) / C(7, i)
        let c14 = [1.0, 91.0, 1001.0, 3003.0, 3003.0, 1001.0, 91.0, 1.0];
        let c7 = [1.0, 7.0, 21.0, 35.0, 35.0, 21.0, 7.0, 1.0];
        let points = (0..8)
            .map(|i| {
                let sign = if i % 2 == 0 { -1.0 } else { 1.0 };
                let r = 10.0 - 0.001 * sign * c14[i] / c7[i];
                let z = f64::from(u32::try_from(i).unwrap()) / 7.0;
                [0, 1, 2].map(|k| r * f.x[k] + z * f.axis[k])
            })
            .collect();
        let mut knots = vec![0.0; 8];
        knots.extend([1.0; 8]);
        let path = EdgePath::new(&f, &Curve::Spline { knots, points }, [0.0, 1.0]).unwrap();
        let parts = path.within_reach(false, 10.0).unwrap();
        let mut ends: Vec<f64> = parts.iter().flatten().copied().collect();
        // T7 is -1 at the start (outside) and 1 at the end (inside)
        assert_eq!(ends.pop(), Some(1.0));
        assert_eq!(ends.len(), 7, "{parts:?}");
        for (k, e) in ends.iter().rev().enumerate() {
            let k = f64::from(u32::try_from(k).unwrap());
            let root = det::cos((2.0 * k + 1.0) * core::f64::consts::PI / 14.0);
            assert!((e - 0.5 * (1.0 + root)).abs() < 1e-9, "{e}");
        }
    }

    /// The edge's shadow is proved along a segment when it is straight, and not when a bump that
    /// no sixteenth of the edge falls on turns part of it aside: its height `ζ = -lead · θ` strays
    /// by about `lead · height / 10`.
    #[test]
    fn a_bump_between_the_points_a_shadow_is_fitted_through_is_not_proved() {
        let f = frame();
        let held = |height: f64| {
            let path = EdgePath::new(&f, &bumped(&f, height), [0.0, 1.0]).unwrap();
            let line = Against::Segment([5.0, 0.0], [15.0, 0.0]);
            path.held([0.0, 1.0], false, line, 0.0, 1e-6)
        };
        let straight = held(0.0).unwrap();
        assert!(straight.theta[1] - straight.theta[0] < 1e-6 && straight.zeta[1] < 1e-6);
        assert!(held(1e-6).is_some());
        assert!(held(1e-3).is_none());
        // on every sixteenth of the edge the bumped edge is the straight one
        let c = crate::eval::CurveEval::new(&bumped(&f, 1e-3)).unwrap();
        for i in 0..=16 {
            let p = c.point(f64::from(i) / 16.0).unwrap();
            assert!(dot([p.x, p.y, p.z], f.y).abs() < 1e-15, "{i}");
        }
    }

    /// A straight edge passing the axis at 5, 10 long either way: its shadow against its own
    /// quintic through 65 even points is proved within 1e-6, its angles are its ends' and its
    /// heights hold `ζ = z - lead θ` of a thousand points on it.
    #[test]
    fn a_shadow_is_proved_along_its_own_fit() {
        let f = frame();
        let place = |s: f64| {
            let x = 20.0 * s - 10.0;
            [0, 1, 2].map(|k| 5.0 * f.x[k] + x * f.y[k] + 3.0 * s * f.axis[k])
        };
        let edge = Curve::Line {
            start: place(0.0),
            end: place(1.0),
        };
        let path = EdgePath::new(&f, &edge, [0.0, 1.0]).unwrap();
        let shadow = |s: f64| {
            let (r, t, z) = f.coordinates(place(s), 0.0).unwrap();
            ([r, 0.0, z], t)
        };
        let fit = |n: u32| {
            let data: Vec<crate::math::Vec3> = (0..=n)
                .map(|i| {
                    let [x, y, z] = shadow(f64::from(i) / f64::from(n)).0;
                    crate::math::Vec3::new(x, y, z)
                })
                .collect();
            let method = crate::nurbs::crv_fit::p1::ParamMethod::Uniform;
            let c = crate::nurbs::crv_fit::p2::interp(&data, 5, method).unwrap();
            let points: Vec<V> = c.cpts().iter().map(|h| [h.x, h.y, h.z]).collect();
            (c.knots().to_vec(), points)
        };
        let (knots, points) = fit(64);
        let against = Against::Fit(&knots, &points);
        let held = path.held([0.0, 1.0], false, against, 0.0, 1e-6).unwrap();
        for i in 0..=1000 {
            let ([_, _, z], t) = shadow(f64::from(i) / 1000.0);
            assert!(held.theta[0] <= t && t <= held.theta[1]);
            assert!(held.zeta[0] <= z && z <= held.zeta[1]);
        }
        let end = det::atan(2.0);
        assert!((held.theta[1] - end).abs() < 1e-3 && (held.theta[0] + end).abs() < 1e-3);
        // too few points: not within it
        let (knots, points) = fit(8);
        let against = Against::Fit(&knots, &points);
        assert!(path.held([0.0, 1.0], false, against, 0.0, 1e-6).is_none());
    }

    /// The angles a square patch of a plane-like spline face spans are its corners', whatever its
    /// middle; one that reaches round the axis has none.
    #[test]
    fn a_face_spans_its_control_points_angles() {
        let f = frame();
        let at =
            |x: f64, y: f64, z: f64| [0, 1, 2].map(|k| x * f.x[k] + y * f.y[k] + z * f.axis[k]);
        let flat = |x: f64| Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![
                vec![at(x, -2.0, 0.0), at(x, -2.0, 1.0)],
                vec![at(x, 2.0, 0.0), at(x, 2.0, 1.0)],
            ],
        };
        let whole = [[0.0, 1.0]; 2];
        let [lo, hi] = angles_held(&f, &[(flat(4.0), whole)], &[], &[], [0.1; 2], 9.0).unwrap();
        let want = det::atan(0.5);
        assert!(
            (lo + want).abs() < 1e-12 && (hi - want).abs() < 1e-12,
            "{lo} {hi}"
        );
        assert!(angles_held(&f, &[(flat(-1.0), whole)], &[], &[], [0.1; 2], 9.0).is_none());
        // the same past the reach is not looked at
        let far = angles_held(
            &f,
            &[(flat(4.0), whole), (flat(-20.0), whole)],
            &[],
            &[],
            [0.1; 2],
            9.0,
        );
        assert!(far.is_some());
    }
}
