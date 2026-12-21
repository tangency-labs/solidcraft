//! The characteristic of a surface that has no closed form under a motion, traced: where the
//! motion carries the surface along itself, `n · v = 0` (`v` the motion's velocity, `n` the
//! surface's normal). Each piece of it is returned as a cubic on the surface, through points on
//! the characteristic, for the face split to cut the face along.
//!
//! The zero set of `g(u, v) = n̂ · v / |v|` is found on a grid over the surface's parameter box
//! (each sign change on a grid edge bisected on the edge to rounding, the crossings linked cell
//! by cell, a saddle cell split by its centre's sign), so every point fitted through lies on the
//! characteristic. The fit is a cubic through those points, refined where the true
//! characteristic point between two of them (bisected across the chain at the middle) lies
//! farther from the fit than the tolerance.
//!
//! The split the curve makes lies within the tolerance of the characteristic, along the surface.
//! The swept volume barely feels it: at the characteristic the motion runs along the surface, so
//! moving the split along it by `δ` moves the outline the faces' sides leave by `δ²` times the
//! surface's normal
//! curvature, and only inward.
//!
//! A cell with no sign change at its corners is shown to hold no characteristic before it is
//! left out (so a face piece between the traced curves is one side of the motion, as the face
//! split takes it from one point): from each corner, `g` is at least its value plus its gradient
//! times the step less a quadratic in the step (its second derivatives along u, along v and across
//! bounded by the corners' gradients' spread, doubled), a concave bound whose least over the cell
//! is at a corner, and the largest of the four leasts must be above zero. A cell that cannot be shown so is
//! quartered, as is a spline's cell holding more than one of its knots, to [`DEPTH`] times. A
//! cell still not shown is let be only where a traced curve bows into it: `g` changes sign on its
//! border between its corners, and only on sides shared with a cell a curve is traced through
//! (the fit follows the bow, as it is refined against the characteristic itself). Any other (a
//! closed loop smaller than a grid cell, inside one or lying across the side between two that
//! no curve is traced through) refuses the trace. The bound is estimated from the corners, not certified by intervals.
//!
//! What is not traced: a surface whose normal vanishes over a cell (a pole), and a second
//! characteristic inside a cell the grid already finds one in.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::{add, cross, dot, mul, norm, sub, unit, Motion, Reach, Refusal, V};
use crate::eval::geometry::{Curve, Surface};
use crate::eval::surface::SurfaceEval;
use crate::math::Vec3;
use crate::nurbs::crv_fit::p1::{param_values, ParamMethod};
use crate::nurbs::crv_fit::p2::interp;

/// Grid cells along each parameter.
const CELLS: usize = 96;
/// Bisections of a sign change on a grid edge or across a chain.
const BISECTIONS: usize = 60;
/// The most points one chain is fitted through.
const MOST_POINTS: usize = 4096;
/// How small `|s_u × s_v|` may be against `|s_u|² + |s_v|²` before the normal is taken as
/// undefined there.
const DEGENERATE: f64 = 1e-10;
/// The fitted curve's degree.
const DEGREE: usize = 3;
/// How many times a cell that cannot be shown one-signed is quartered before the trace refuses.
const DEPTH: usize = 4;
/// The factor on the corners' gradients' spread taken as a bound on `g`'s second derivative.
const CURVATURE_SAFETY: f64 = 2.0;
/// The difference step for `g`'s gradient, as a share of the cell.
const GRADIENT_STEP: f64 = 1e-3;
/// Samples along each side of a cell looked at for a sign change on its border.
const BORDER_SAMPLES: usize = 64;
/// How near zero `g` (a cosine) on a cell's border is taken as the characteristic there.
const ON_BORDER: f64 = 1e-12;

fn v3(p: Vec3) -> V {
    [p.x, p.y, p.z]
}

/// A surface prepared for tracing: its evaluator and the parameter box the trace covers.
struct Traceable<'a> {
    eval: SurfaceEval,
    motion: &'a Motion,
    /// `[[u0, u1], [v0, v1]]`.
    domain: [[f64; 2]; 2],
    /// A spline's distinct knots along u and along v (none for another surface).
    knots: [Vec<f64>; 2],
}

/// Where the characteristic meets a cell's border ([`Traceable::crossed_on_border`]): its sides
/// and its corners, both round it from its low corner, along u first.
#[derive(Default)]
struct Border {
    sides: [bool; 4],
    corners: [bool; 4],
}

/// `g`'s value and its gradient in the parameters, at a corner of a cell.
type Corner = (f64, [f64; 2]);

impl Traceable<'_> {
    /// The point and the unit normal at `(u, v)`.
    fn frame(&self, uv: [f64; 2]) -> Option<(V, V)> {
        let (p, su, sv) = self.eval.derivs(uv[0], uv[1])?;
        let (su, sv) = (v3(su), v3(sv));
        let across = cross(su, sv);
        // where a parameter's derivative vanishes against the other (a pole, an apex) the
        // normal is not the surface's: no frame there
        if norm(across) <= DEGENERATE * (dot(su, su) + dot(sv, sv)) {
            return None;
        }
        Some((v3(p), unit(across)?))
    }

    /// The point at `(u, v)`, wherever the surface has one.
    fn point(&self, uv: [f64; 2]) -> Option<V> {
        self.eval.derivs(uv[0], uv[1]).map(|(p, _, _)| v3(p))
    }

    /// `n̂ · v / |v|` at `(u, v)`: how the motion leans across the surface there.
    fn g(&self, uv: [f64; 2]) -> Option<f64> {
        let (p, n) = self.frame(uv)?;
        let v = self.motion.velocity(p);
        let s = norm(v);
        (s > 0.0 && s.is_finite()).then(|| dot(n, v) / s)
    }

    /// The point on `g = 0` between `a` and `b`, where `g` changes sign between them.
    /// By the Illinois rule (false position, the stale end's value halved), which keeps the
    /// sign change bracketed as bisection does and closes on it in a handful of steps; the
    /// bracket's middle once it is as narrow as rounding allows.
    fn bisect(&self, a: [f64; 2], b: [f64; 2], ga: f64) -> Option<[f64; 2]> {
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        let (mut glo, mut ghi) = (ga, self.g(b)?);
        if (glo > 0.0) == (ghi > 0.0) {
            return None;
        }
        let mut side = 0i8;
        for _ in 0..BISECTIONS {
            if hi - lo <= 4.0 * f64::EPSILON {
                break;
            }
            let mut m = lo - glo * (hi - lo) / (ghi - glo);
            if !(m > lo && m < hi) {
                m = 0.5 * (lo + hi);
            }
            let gm = self.g(at(m))?;
            if gm == 0.0 {
                return Some(at(m));
            }
            if (gm > 0.0) == (glo > 0.0) {
                (lo, glo) = (m, gm);
                if side == -1 {
                    ghi *= 0.5;
                }
                side = -1;
            } else {
                (hi, ghi) = (m, gm);
                if side == 1 {
                    glo *= 0.5;
                }
                side = 1;
            }
        }
        Some(at(0.5 * (lo + hi)))
    }

    /// `g` and its gradient at `uv`: central differences over [`GRADIENT_STEP`] of `cell`, or
    /// one-sided where the surface has no point on one side (the edge of its box).
    fn corner(&self, uv: [f64; 2], cell: [f64; 2]) -> Option<Corner> {
        let [cu, cv] = cell;
        let [u, v] = uv;
        let g0 = self.g(uv)?;
        let (hu, hv) = (GRADIENT_STEP * cu, GRADIENT_STEP * cv);
        let d = |a: [f64; 2], b: [f64; 2], h: f64| match (self.g(a), self.g(b)) {
            (Some(p), Some(m)) => Some((p - m) / (2.0 * h)),
            (Some(p), None) => Some((p - g0) / h),
            (None, Some(m)) => Some((g0 - m) / h),
            (None, None) => None,
        };
        let du = d([u + hu, v], [u - hu, v], hu)?;
        let dv = d([u, v + hv], [u, v - hv], hv)?;
        Some((g0, [du, dv]))
    }

    /// Where `g` changes sign along the border of the cell `lo` to `hi`, looked at
    /// [`BORDER_SAMPLES`] even steps along each side: the sides (from `lo` along u, then round)
    /// it changes sign on between their ends, and the corners (the same way round) it is within
    /// rounding of zero at, where its sign says nothing. `None` where the border has a point
    /// with no `g`.
    fn crossed_on_border(&self, lo: [f64; 2], hi: [f64; 2]) -> Option<Border> {
        let [lu, lv] = lo;
        let [hu, hv] = hi;
        let ring = [lo, [hu, lv], hi, [lu, hv], lo];
        let mut out = Border::default();
        let marks = out.sides.iter_mut().zip(out.corners.iter_mut());
        for (w, (side, corner)) in ring.windows(2).zip(marks) {
            let (Some(&[au, av]), Some(&[bu, bv])) = (w.first(), w.get(1)) else {
                continue;
            };
            // the sign at the last point of the side that has one
            let mut last: Option<bool> = None;
            for k in 0..=BORDER_SAMPLES {
                #[allow(clippy::cast_precision_loss)] // a small fixed count
                let f = k as f64 / BORDER_SAMPLES as f64;
                let g = self.g([au + (bu - au) * f, av + (bv - av) * f])?;
                if g.abs() <= ON_BORDER {
                    // the next side marks its own first corner
                    if k == 0 {
                        *corner = true;
                    } else if k < BORDER_SAMPLES {
                        *side = true;
                    }
                    continue;
                }
                let now = g > 0.0;
                if last.is_some_and(|was| was != now) {
                    *side = true;
                }
                last = Some(now);
            }
        }
        Some(out)
    }

    /// Whether `g` keeps one sign over the cell `lo` to `hi`, from its value and gradient at the
    /// corners `c` (lo, then round: (hi.u, lo.v), hi, (lo.u, hi.v)), quartering the cell up to
    /// `depth` more times where that cannot be shown (see the module's notes).
    fn one_signed(&self, lo: [f64; 2], hi: [f64; 2], c: [Corner; 4], depth: usize) -> bool {
        let [lu, lv] = lo;
        let [hu, hv] = hi;
        let xs = [lo, [hu, lv], hi, [lu, hv]];
        let [(g0, _), ..] = c;
        let s = if g0 > 0.0 { 1.0 } else { -1.0 };
        if c.iter().any(|(g, _)| *g == 0.0 || (*g > 0.0) != (s > 0.0)) {
            return false;
        }
        let inside =
            |knots: &[f64], a: f64, b: f64| knots.iter().filter(|&&x| x > a && x < b).count();
        let [ku, kv] = &self.knots;
        let spans_knots = inside(ku, lu, hu) > 1 || inside(kv, lv, hv) > 1;
        if !spans_knots {
            let [(_, [a0, b0]), (_, [a1, b1]), (_, [a2, b2]), (_, [a3, b3])] = c;
            let (wu, wv) = (hu - lu, hv - lv);
            // bounds on g's second derivatives over the cell, from its corners' gradients:
            // along u (the u-sides), along v (the v-sides), and across
            let guu = (a0 - a1).abs().max((a3 - a2).abs()) / wu;
            let gvv = (b0 - b3).abs().max((b1 - b2).abs()) / wv;
            let guv = ((a0 - a3).abs().max((a1 - a2).abs()) / wv)
                .max((b0 - b1).abs().max((b3 - b2).abs()) / wu);
            // g's lower bound from a corner, s g + s ∇g · e − A e_u² − B e_v² (the cross term
            // taken as half of each square), is concave, so its least over the cell is at a
            // corner; the cell is one-signed when that least is above zero from any corner
            let qa = 0.5 * CURVATURE_SAFETY * (guu + guv);
            let qb = 0.5 * CURVATURE_SAFETY * (gvv + guv);
            let bound = xs
                .iter()
                .zip(c)
                .map(|(&[xu, xv], (g, [du, dv]))| {
                    xs.iter()
                        .map(|&[yu, yv]| {
                            let (eu, ev) = (yu - xu, yv - xv);
                            s * (g + du * eu + dv * ev) - qa * eu * eu - qb * ev * ev
                        })
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(f64::NEG_INFINITY, f64::max);
            if bound > 0.0 {
                return true;
            }
        }
        if depth == 0 {
            return false;
        }
        let (mu, mv) = (0.5 * (lu + hu), 0.5 * (lv + hv));
        let mid = [mu, mv];
        let cell = [0.5 * (hu - lu), 0.5 * (hv - lv)];
        let at = |uv: [f64; 2]| self.corner(uv, cell);
        let (Some(b), Some(r), Some(tp), Some(l), Some(m)) = (
            at([mu, lv]),
            at([hu, mv]),
            at([mu, hv]),
            at([lu, mv]),
            at(mid),
        ) else {
            return false;
        };
        let [c0, c1, c2, c3] = c;
        self.one_signed(lo, mid, [c0, b, m, l], depth - 1)
            && self.one_signed([mu, lv], [hu, mv], [b, c1, r, m], depth - 1)
            && self.one_signed(mid, hi, [m, r, c2, tp], depth - 1)
            && self.one_signed([lu, mv], [mu, hv], [l, m, tp, c3], depth - 1)
    }

    /// The grid node `(i, j)`'s parameters.
    fn node(&self, i: usize, j: usize) -> [f64; 2] {
        let [[u0, u1], [v0, v1]] = self.domain;
        #[allow(clippy::cast_precision_loss)] // grid indices are small
        let (fi, fj, n) = (i as f64, j as f64, CELLS as f64);
        [u0 + (u1 - u0) * fi / n, v0 + (v1 - v0) * fj / n]
    }
}

/// The parameter box a trace covers: the surface's own range, or, along a parameter without one
/// (a cylinder's or cone's height), as far as the reach from its frame.
fn domain_of(surface: &Surface, eval: &SurfaceEval, reach: Reach<'_>) -> Option<[[f64; 2]; 2]> {
    let d = eval.domain();
    let origin = match surface {
        Surface::Cylinder { frame, .. } | Surface::Cone { frame, .. } => frame.origin,
        _ => [0.0; 3],
    };
    let r = reach.about(origin);
    let range = |i: usize| -> [f64; 2] {
        match d.range.get(i).copied().flatten() {
            Some((a, b)) => [a, b],
            None => [-r, r],
        }
    };
    let out = [range(0), range(1)];
    out.iter()
        .all(|[a, b]| a.is_finite() && b.is_finite() && a < b)
        .then_some(out)
}

/// The share of a face's parameter box added on each side of it before it is traced, so the
/// traced curves run on past the face's edges and cut it.
const MARGIN: f64 = 0.05;

/// The box a face's characteristic is traced over: the face's box `b` widened by [`MARGIN`]
/// on each side, within the surface's `whole` box along a parameter with no period, and the
/// whole period along one the widened box would wrap.
fn around(b: [[f64; 2]; 2], whole: [[f64; 2]; 2], eval: &SurfaceEval) -> Option<[[f64; 2]; 2]> {
    let period = eval.domain().period;
    let mut out = b;
    for (k, side) in out.iter_mut().enumerate() {
        let [lo, hi] = *b.get(k)?;
        let [w0, w1] = *whole.get(k)?;
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return None;
        }
        let pad = MARGIN * (hi - lo);
        *side = match period.get(k).copied().flatten() {
            Some(p) if hi - lo + 2.0 * pad >= p => [lo, lo + p],
            Some(_) => [lo - pad, hi + pad],
            None => [(lo - pad).max(w0), (hi + pad).min(w1)],
        };
    }
    Some(out)
}

/// The crossings of `g = 0` on the grid's edges, linked into chains of parameter points: each
/// chain closed (its first point repeated at its end) or open (ending on the box's border or at a
/// cell the normal vanishes in).
fn chains(t: &Traceable<'_>) -> Option<Vec<Vec<[f64; 2]>>> {
    // a crossing's key: the grid edge it lies on, (i, j, along u)
    type Key = (usize, usize, bool);
    let n = CELLS;
    // g at every node; None where the normal or the velocity vanishes
    let mut g = vec![vec![None; n + 1]; n + 1];
    for (i, row) in g.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            *slot = t.g(t.node(i, j));
        }
    }
    let at = |i: usize, j: usize| g.get(i).and_then(|r| r.get(j)).copied().flatten();
    // g's gradient at every node, for showing a cell with no crossing one-signed
    let [[u0, u1], [v0, v1]] = t.domain;
    #[allow(clippy::cast_precision_loss)] // grid counts are small
    let cell = [(u1 - u0) / n as f64, (v1 - v0) / n as f64];
    let mut grad = vec![vec![None; n + 1]; n + 1];
    for (i, row) in grad.iter_mut().enumerate() {
        for (j, slot) in row.iter_mut().enumerate() {
            *slot = t.corner(t.node(i, j), cell);
        }
    }
    let corner = |i: usize, j: usize| grad.get(i).and_then(|r| r.get(j)).copied().flatten();
    let mut points: std::collections::BTreeMap<Key, [f64; 2]> = std::collections::BTreeMap::new();
    let mut crossing = |i: usize, j: usize, along_u: bool| -> Option<Key> {
        let (i2, j2) = if along_u { (i + 1, j) } else { (i, j + 1) };
        let (ga, gb) = (at(i, j)?, at(i2, j2)?);
        if (ga > 0.0) == (gb > 0.0) {
            return None;
        }
        let key = (i, j, along_u);
        if let std::collections::btree_map::Entry::Vacant(slot) = points.entry(key) {
            slot.insert(t.bisect(t.node(i, j), t.node(i2, j2), ga)?);
        }
        Some(key)
    };
    // whether a curve is traced through a cell: its corners differ in sign (no cell at -1)
    let traced = |i: Option<usize>, j: Option<usize>| -> bool {
        let (Some(i), Some(j)) = (i, j) else {
            return false;
        };
        let signs =
            [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)].map(|g| g.map(|g| g > 0.0));
        let [Some(a), Some(b), Some(c), Some(d)] = signs else {
            return false;
        };
        a != b || a != c || a != d
    };
    // whether every crossing of the border of a cell with no corner sign change is a traced
    // curve's: it changes sign only on sides shared with a cell one is traced through (where
    // that curve bows in), and is zero only at corners such a cell has. A closed loop lying
    // across the side between two untraced cells is neither's to bow in from.
    let bowed_in = |i: usize, j: usize, border: &Border| -> bool {
        let (before_i, before_j) = (i.checked_sub(1), j.checked_sub(1));
        let beside = [
            (Some(i), before_j),
            (Some(i + 1), Some(j)),
            (Some(i), Some(j + 1)),
            (before_i, Some(j)),
        ];
        let sides = border
            .sides
            .iter()
            .zip(beside)
            .all(|(crossed, (a, b))| !crossed || traced(a, b));
        // the four cells round the grid node at each corner
        let nodes = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)];
        let corners = border.corners.iter().zip(nodes).all(|(zero, (a, b))| {
            let round = [a.checked_sub(1), Some(a)];
            !zero
                || round
                    .iter()
                    .any(|&a| traced(a, b.checked_sub(1)) || traced(a, Some(b)))
        });
        let any = border.sides.iter().chain(&border.corners).any(|x| *x);
        any && sides && corners
    };
    // each cell's segments, as pairs of crossing keys
    let mut links: std::collections::BTreeMap<Key, Vec<Key>> = std::collections::BTreeMap::new();
    for i in 0..n {
        for j in 0..n {
            let corners = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            if corners.iter().any(Option::is_none) {
                continue;
            }
            // the cell's edges in order round it: bottom, right, top, left
            let edges = [
                crossing(i, j, true),
                crossing(i + 1, j, false),
                crossing(i, j + 1, true),
                crossing(i, j, false),
            ];
            let found: Vec<Key> = edges.iter().flatten().copied().collect();
            let pairs: Vec<(Key, Key)> = match found.as_slice() {
                [a, b] => vec![(*a, *b)],
                [_, _, _, _] => {
                    // a saddle: pair the crossings so the centre's side stays connected
                    let mid = {
                        let [a, b] = t.node(i, j);
                        let [c, d] = t.node(i + 1, j + 1);
                        t.g([0.5 * (a + c), 0.5 * (b + d)])
                    }?;
                    let g00 = corners.first().copied().flatten()?;
                    let [Some(b), Some(r), Some(tp), Some(l)] = edges else {
                        return None;
                    };
                    if (mid > 0.0) == (g00 > 0.0) {
                        // the centre is on corner (i, j)'s side, joined to corner (i+1, j+1):
                        // the curves cut off the other two corners
                        vec![(b, r), (tp, l)]
                    } else {
                        vec![(l, b), (r, tp)]
                    }
                }
                [] => {
                    // no crossing: the cell must be shown to hold none, or the trace refuses
                    let c = [
                        corner(i, j),
                        corner(i + 1, j),
                        corner(i + 1, j + 1),
                        corner(i, j + 1),
                    ];
                    let (lo, hi) = (t.node(i, j), t.node(i + 1, j + 1));
                    let shown = match c {
                        [Some(c0), Some(c1), Some(c2), Some(c3)] => {
                            t.one_signed(lo, hi, [c0, c1, c2, c3], DEPTH)
                        }
                        _ => false,
                    };
                    if !shown && !bowed_in(i, j, &t.crossed_on_border(lo, hi)?) {
                        return None;
                    }
                    vec![]
                }
                _ => vec![],
            };
            for (a, b) in pairs {
                links.entry(a).or_default().push(b);
                links.entry(b).or_default().push(a);
            }
        }
    }
    // walk the links into chains, starting at the open ends first
    let mut used: std::collections::BTreeSet<(Key, Key)> = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    let mut starts: Vec<Key> = links
        .iter()
        .filter(|(_, v)| v.len() == 1)
        .map(|(k, _)| *k)
        .collect();
    starts.extend(links.keys().copied());
    for start in starts {
        while let Some(next) = links
            .get(&start)
            .and_then(|v| v.iter().find(|b| !used.contains(&(start, **b))).copied())
        {
            let mut chain = vec![*points.get(&start)?];
            let mut at_key = next;
            used.insert((start, at_key));
            used.insert((at_key, start));
            loop {
                chain.push(*points.get(&at_key)?);
                let Some(after) = links
                    .get(&at_key)
                    .and_then(|v| v.iter().find(|b| !used.contains(&(at_key, **b))).copied())
                else {
                    break;
                };
                used.insert((at_key, after));
                used.insert((after, at_key));
                at_key = after;
                if at_key == start {
                    chain.push(*points.get(&at_key)?);
                    break;
                }
            }
            if chain.len() >= 2 {
                out.push(chain);
            }
        }
    }
    Some(out)
}

/// The point on `g = 0` near the middle of `a` and `b` (two points on it): bisected along the
/// line square to the chord through its middle, no farther from it than the chord is long.
fn between(t: &Traceable<'_>, a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let m = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
    let d = [b[0] - a[0], b[1] - a[1]];
    let across = [-d[1], d[0]];
    // widen the search across the chord until g changes sign, out to the chord's own length
    // (farther, it may find another branch of the characteristic)
    let gm = t.g(m)?;
    if gm == 0.0 {
        return Some(m);
    }
    let mut s = 1.0 / 16.0;
    for _ in 0..5 {
        for sign in [1.0, -1.0] {
            let q = [m[0] + sign * s * across[0], m[1] + sign * s * across[1]];
            if let Some(gq) = t.g(q) {
                if (gq > 0.0) != (gm > 0.0) {
                    return t.bisect(m, q, gm);
                }
            }
        }
        s *= 2.0;
    }
    None
}

/// Newton steps of [`project`].
const NEWTON_STEPS: usize = 40;

/// The point on `g = 0` nearest `q` in the parameters, by Newton's steps along `g`'s gradient
/// (taken by central differences a millionth of the parameter box across), no farther from `q`
/// than `limit`. `None` where it does not settle.
fn project(t: &Traceable<'_>, q: [f64; 2], limit: f64) -> Option<[f64; 2]> {
    let [[u0, u1], [v0, v1]] = t.domain;
    let h = 1e-6 * (u1 - u0).max(v1 - v0);
    let mut p = q;
    for _ in 0..NEWTON_STEPS {
        let g = t.g(p)?;
        if g == 0.0 {
            break;
        }
        let gu = (t.g([p[0] + h, p[1]])? - t.g([p[0] - h, p[1]])?) / (2.0 * h);
        let gv = (t.g([p[0], p[1] + h])? - t.g([p[0], p[1] - h])?) / (2.0 * h);
        let grad = gu * gu + gv * gv;
        if !(grad > 0.0 && grad.is_finite()) {
            return None;
        }
        let next = [p[0] - g * gu / grad, p[1] - g * gv / grad];
        let moved = (next[0] - p[0]).abs().max((next[1] - p[1]).abs());
        p = next;
        if moved <= 1e-15 * (1.0 + p[0].abs().max(p[1].abs())) {
            break;
        }
    }
    let settled = t.g(p)?.abs() <= 1e-12;
    let near = (p[0] - q[0]).abs().max((p[1] - q[1]).abs()) <= limit;
    (settled && near).then_some(p)
}

/// The characteristic's point near the middle of `a` and `b` (two points on it): across the
/// chord ([`between`]), else the chord's middle [`project`]ed onto it.
fn on_characteristic(t: &Traceable<'_>, a: [f64; 2], b: [f64; 2]) -> Option<[f64; 2]> {
    let m = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
    let chord = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
    between(t, a, b).or_else(|| project(t, m, chord))
}

/// The parameters a fit through `pts` passes through them at (centripetal: square roots of the
/// chords, so uneven spacing does not make the cubic swing).
fn parameters(pts: &[V]) -> Option<Vec<f64>> {
    let data: Vec<Vec3> = pts.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    param_values(&data, ParamMethod::Centripetal).ok()
}

/// A cubic through `pts` at [`parameters`], as knots and control points.
fn fit(pts: &[V]) -> Option<(Vec<f64>, Vec<V>)> {
    let data: Vec<Vec3> = pts.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    let degree = DEGREE.min(pts.len().saturating_sub(1)).max(1);
    let c = interp(&data, degree, ParamMethod::Centripetal).ok()?;
    let points: Vec<V> = c.cpts().iter().map(|q| [q.x, q.y, q.z]).collect();
    Some((c.knots().to_vec(), points))
}

/// The point of the spline (knots, points) at `t`, by de Boor.
fn spline_at(knots: &[f64], points: &[V], t: f64) -> Option<V> {
    let p = knots.len().checked_sub(points.len() + 1)?;
    let n = points.len();
    let mut k = p;
    while k + 1 < n && knots.get(k + 1).copied()? <= t {
        k += 1;
    }
    let mut d: Vec<V> = (0..=p)
        .map(|j| points.get(j + k - p).copied())
        .collect::<Option<_>>()?;
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let (ki, kj) = (knots.get(i)?, knots.get(i + p + 1 - r)?);
            let den = kj - ki;
            let a = if den == 0.0 { 0.0 } else { (t - ki) / den };
            let (lo, hi) = (*d.get(j - 1)?, *d.get(j)?);
            *d.get_mut(j)? = add(mul(lo, 1.0 - a), mul(hi, a));
        }
    }
    d.get(p).copied()
}

/// One fitted piece of a chain: the cubic's knots and control points, and the largest distance
/// measured between it and the characteristic.
type Fit = (Vec<f64>, Vec<V>, f64);

/// Refinement rounds of one fit before its chain is split at its sharpest turn.
const ROUNDS: usize = 64;
/// How many spans either side of an added point a round measures again.
const NEAR: usize = 4;
/// The most times a chain is halved at its sharpest turns.
const SPLITS: usize = 8;

/// The fits of one chain: the whole of it where it fits within the tolerance in [`ROUNDS`],
/// otherwise its two halves either side of its sharpest turn (where the characteristic crosses
/// itself, a grid chain may turn from one branch onto the other), each fitted the same way.
fn fitted_pieces(
    t: &Traceable<'_>,
    uv: &[[f64; 2]],
    tolerance: f64,
    splits: usize,
) -> Option<Vec<Fit>> {
    if let Some(one) = fitted(t, uv.to_vec(), tolerance) {
        return Some(vec![one]);
    }
    if splits == 0 || uv.len() < 5 {
        return None;
    }
    let pts: Vec<V> = uv.iter().map(|q| t.point(*q)).collect::<Option<_>>()?;
    // the interior point where the chain turns most (the cosine between its chords least)
    let mut sharpest = (0usize, f64::INFINITY);
    for (k, w) in pts.windows(3).enumerate() {
        let [a, b, c] = [*w.first()?, *w.get(1)?, *w.get(2)?];
        let (Some(d0), Some(d1)) = (unit(sub(b, a)), unit(sub(c, b))) else {
            continue;
        };
        let cos = dot(d0, d1);
        if cos < sharpest.1 {
            sharpest = (k + 1, cos);
        }
    }
    let at = sharpest.0.min(uv.len().checked_sub(3)?).max(2);
    let mut out = fitted_pieces(t, uv.get(..=at)?, tolerance, splits - 1)?;
    out.extend(fitted_pieces(t, uv.get(at..)?, tolerance, splits - 1)?);
    Some(out)
}

/// Golden-section steps of [`nearest_on_span`].
const GOLDEN_STEPS: usize = 80;

/// The distance from `q` to the spline over the parameters `[a, b]`: the nearest of a few even
/// samples, refined by golden section about it (the distance has one minimum there once the
/// span is short against the curve's turning).
fn nearest_on_span(knots: &[f64], points: &[V], [a, b]: [f64; 2], q: V) -> Option<f64> {
    const SAMPLES: usize = 8;
    let d = |t: f64| spline_at(knots, points, t).map(|p| norm(sub(p, q)));
    #[allow(clippy::cast_precision_loss)] // a small fixed count
    let at = |i: usize| a + (b - a) * i as f64 / SAMPLES as f64;
    let mut best = (0usize, f64::INFINITY);
    for i in 0..=SAMPLES {
        let di = d(at(i))?;
        if di < best.1 {
            best = (i, di);
        }
    }
    let (mut lo, mut hi) = (at(best.0.saturating_sub(1)), at((best.0 + 1).min(SAMPLES)));
    let r = 0.618_033_988_749_894_9; // (√5 − 1)/2
    let (mut x1, mut x2) = (hi - r * (hi - lo), lo + r * (hi - lo));
    let (mut f1, mut f2) = (d(x1)?, d(x2)?);
    for _ in 0..GOLDEN_STEPS {
        if f1 < f2 {
            hi = x2;
            (x2, f2) = (x1, f1);
            x1 = hi - r * (hi - lo);
            f1 = d(x1)?;
        } else {
            lo = x1;
            (x1, f1) = (x2, f2);
            x2 = lo + r * (hi - lo);
            f2 = d(x2)?;
        }
    }
    Some(best.1.min(f1).min(f2))
}

/// `chain` run on, at an end that stops short of the box's border, to the grid node beside it
/// where the surface has no normal (an apex or a pole, where the characteristic may meet
/// itself or the face's corner): the curve then ends there, on the face's boundary.
fn to_singular_points(t: &Traceable<'_>, mut chain: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    let [[u0, u1], [v0, v1]] = t.domain;
    #[allow(clippy::cast_precision_loss)] // a fixed small count
    let (du, dv) = ((u1 - u0) / CELLS as f64, (v1 - v0) / CELLS as f64);
    let singular = |q: [f64; 2]| -> Option<[f64; 2]> {
        // the grid nodes round q, nearest first
        let (fi, fj) = (((q[0] - u0) / du).floor(), ((q[1] - v0) / dv).floor());
        let mut best: Option<([f64; 2], f64)> = None;
        for a in -1..=2 {
            for b in -1..=2 {
                let node = [u0 + (fi + f64::from(a)) * du, v0 + (fj + f64::from(b)) * dv];
                if node[0] < u0 || node[0] > u1 || node[1] < v0 || node[1] > v1 {
                    continue;
                }
                if t.frame(node).is_some() || t.point(node).is_none() {
                    continue;
                }
                let (x, y) = ((node[0] - q[0]) / du, (node[1] - q[1]) / dv);
                let d = x * x + y * y;
                if best.is_none_or(|(_, e)| d < e) {
                    best = Some((node, d));
                }
            }
        }
        best.map(|(n, _)| n)
    };
    let closed = chain.first() == chain.last();
    if closed {
        return chain;
    }
    if let Some(end) = chain.last().copied().and_then(singular) {
        chain.push(end);
    }
    if let Some(start) = chain.first().copied().and_then(singular) {
        chain.insert(0, start);
    }
    chain
}

/// The most points a chain's first fit goes through: the grid's crossings are far closer than a
/// smooth characteristic needs, and every point a fit goes through is a knot of the curve, so
/// the fit starts from a few of them, evenly along the chain, and the refinement adds points
/// only where the measured distance asks.
const SEEDS: usize = 16;

/// The cosine of the sharpest turn between two neighbouring chords of a chain that is not a
/// corner (45°): grid crossings along a smooth characteristic turn far less between neighbours.
const CORNER_COS: f64 = 0.707;

/// `uv` (its points `pts`) cut into pieces at every interior point where it turns by more than
/// 45° between its chords, each piece ending where the next starts.
fn at_corners(pts: &[V], uv: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    let mut from = 0usize;
    for (k, w) in pts.windows(3).enumerate() {
        let &[a, b, c] = w else {
            continue;
        };
        let (Some(d0), Some(d1)) = (unit(sub(b, a)), unit(sub(c, b))) else {
            continue;
        };
        if dot(d0, d1) < CORNER_COS {
            let at = k + 1;
            if let Some(p) = uv.get(from..=at) {
                out.push(p.to_vec());
            }
            from = at;
        }
    }
    if let Some(p) = uv.get(from..) {
        out.push(p.to_vec());
    }
    out.retain(|p| p.len() >= 2);
    out
}

/// `uv` cut down to at most [`SEEDS`] points evenly along it by index, its ends and (for a
/// closed chain) its closure kept.
fn seeds(uv: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = uv.len();
    if n <= SEEDS {
        return uv.to_vec();
    }
    (0..SEEDS)
        .filter_map(|k| uv.get((k * (n - 1)).checked_div(SEEDS - 1)?).copied())
        .collect()
}

/// `chain` thinned so no two neighbours lie much closer than the chain's usual spacing: grid
/// crossings either side of a node the characteristic passes near are near-duplicates, which a
/// fit would swing between. The ends are kept.
fn thinned(t: &Traceable<'_>, chain: Vec<[f64; 2]>) -> Option<Vec<[f64; 2]>> {
    let pts: Vec<V> = chain.iter().map(|q| t.point(*q)).collect::<Option<_>>()?;
    let mut gaps: Vec<f64> = pts
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(norm(sub(*b, *a))),
            _ => None,
        })
        .collect();
    if gaps.is_empty() {
        return Some(chain);
    }
    gaps.sort_by(f64::total_cmp);
    let usual = *gaps.get(gaps.len() / 2)?;
    let least = 0.5 * usual;
    let mut out: Vec<[f64; 2]> = vec![*chain.first()?];
    let mut last = *pts.first()?;
    let n = chain.len();
    for (k, (q, p)) in chain.iter().zip(&pts).enumerate().skip(1) {
        let end = k + 1 == n;
        if norm(sub(*p, last)) >= least {
            out.push(*q);
            last = *p;
        } else if end {
            // the end stays: it replaces the kept point just before it, unless that is the start
            if out.len() > 1 {
                out.pop();
            }
            out.push(*q);
        }
    }
    Some(out)
}

/// One traced chain fitted: the cubic through points on the characteristic, with the true
/// characteristic point between each two (bisected across the chain at its middle) checked
/// against the fit's span there, a point added wherever it lies farther than `tolerance`. Each
/// span is checked at its middle and at its quarters, so the error between the points fitted
/// through is measured, not assumed. The knots, control points and the largest distance found.
fn fitted(t: &Traceable<'_>, chain: Vec<[f64; 2]>, tolerance: f64) -> Option<Fit> {
    let mut uv = chain;
    // the spans to measure this round: all of them in a full round; after points are added,
    // only those near them (the fit moves little farther off), until a round adds none, when
    // a full round must pass before the fit is taken
    let mut dirty: Option<Vec<bool>> = None;
    for _ in 0..ROUNDS {
        let pts: Vec<V> = uv.iter().map(|q| t.point(*q)).collect::<Option<_>>()?;
        let (knots, ctrl) = fit(&pts)?;
        let params = parameters(&pts)?;
        let mut refined = Vec::new();
        let mut added: Vec<usize> = Vec::new();
        let mut worst = 0.0f64;
        let full = dirty.is_none();
        for (k, pair) in uv.windows(2).enumerate() {
            let [a, b] = [*pair.first()?, *pair.get(1)?];
            refined.push(a);
            if dirty
                .as_ref()
                .is_some_and(|d| !d.get(k).copied().unwrap_or(true))
            {
                continue;
            }
            let span = [*params.get(k)?, *params.get(k + 1)?];
            // the middle, then the quarters either side of it: every span is measured, and one
            // whose characteristic cannot be found near it is not fitted
            // a span into a singular point (an apex, a pole), where the curve ends exactly, is
            // checked where its points can be found
            let singular = t.frame(a).is_none() || t.frame(b).is_none();
            let Some(m) = on_characteristic(t, a, b) else {
                if singular {
                    continue;
                }
                return None;
            };
            let probes = match (on_characteristic(t, a, m), on_characteristic(t, m, b)) {
                (Some(p), Some(q)) => vec![m, p, q],
                _ if singular => vec![m],
                _ => return None,
            };
            let mut far = false;
            for probe in probes {
                let p = t.point(probe)?;
                let e = nearest_on_span(&knots, &ctrl, span, p)?;
                worst = worst.max(e);
                far |= e > tolerance;
            }
            if far {
                added.push(refined.len());
                refined.push(m);
            }
        }
        refined.push(*uv.last()?);
        if added.is_empty() {
            if full {
                return Some((knots, ctrl, worst));
            }
            dirty = None;
            continue;
        }
        if refined.len() > MOST_POINTS {
            return None;
        }
        // the spans within NEAR of an added point are measured next round
        let mut next = vec![false; refined.len().saturating_sub(1)];
        for &i in &added {
            for k in i.saturating_sub(NEAR)..(i + NEAR).min(next.len()) {
                if let Some(d) = next.get_mut(k) {
                    *d = true;
                }
            }
        }
        dirty = Some(next);
        uv = refined;
    }
    None
}

/// A traced characteristic: its curves, and the largest distance measured between a curve and
/// the true characteristic (at the middle and quarters of every span, after the fit).
#[derive(Clone, Debug)]
pub struct Traced {
    /// One cubic per piece of the characteristic.
    pub curves: Vec<Curve>,
    /// The largest distance found.
    pub error: f64,
}

/// The characteristic of `surface` under `motion` (checked), traced over `face`'s parameter box
/// when given (widened a little, so the curves run past the face's edges), or else over the
/// surface's own box (or as far as `reach` along a parameter without one), as curves on the
/// surface: each a cubic
/// through points on the characteristic, within `tolerance` of it at every point checked
/// between them. An empty list for a surface the motion carries off itself everywhere.
///
/// # Errors
/// [`Refusal::SurfaceKind`] for a surface that cannot be evaluated, a chain that does not fit
/// within the tolerance on [`MOST_POINTS`] points, or a cell with no crossing that cannot be
/// shown to hold no characteristic (see the module's notes).
pub fn traced(
    surface: &Surface,
    motion: &Motion,
    reach: Reach<'_>,
    tolerance: f64,
    face: Option<[[f64; 2]; 2]>,
) -> Result<Traced, Refusal> {
    let eval = SurfaceEval::new(surface).map_err(|_| Refusal::SurfaceKind)?;
    let whole = domain_of(surface, &eval, reach).ok_or(Refusal::SurfaceKind)?;
    let domain = match face {
        Some(b) => around(b, whole, &eval).ok_or(Refusal::SurfaceKind)?,
        None => whole,
    };
    let distinct = |k: &[f64]| {
        let mut out: Vec<f64> = k.to_vec();
        out.dedup();
        out
    };
    let knots = match surface {
        Surface::Spline {
            u_knots, v_knots, ..
        }
        | Surface::RationalSpline {
            u_knots, v_knots, ..
        } => [distinct(u_knots), distinct(v_knots)],
        _ => [Vec::new(), Vec::new()],
    };
    let t = Traceable {
        eval,
        motion,
        domain,
        knots,
    };
    let mut out = Traced {
        curves: Vec::new(),
        error: 0.0,
    };
    for chain in chains(&t).ok_or(Refusal::SurfaceKind)? {
        let uv = thinned(&t, to_singular_points(&t, chain)).ok_or(Refusal::SurfaceKind)?;
        // a fragment shorter than the tolerance (where the characteristic only grazes a corner
        // of the box) cuts nothing
        let pts: Vec<V> = uv
            .iter()
            .map(|q| t.point(*q))
            .collect::<Option<_>>()
            .ok_or(Refusal::SurfaceKind)?;
        let length: f64 = pts
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(norm(sub(*b, *a))),
                _ => None,
            })
            .sum();
        if length <= tolerance {
            continue;
        }
        // the chain cut at its corners (where the characteristic crosses itself a grid chain
        // turns from one branch onto the other), each piece fitted from a few of its points
        for piece in at_corners(&pts, &uv) {
            for (knots, points, error) in
                fitted_pieces(&t, &seeds(&piece), tolerance, SPLITS).ok_or(Refusal::SurfaceKind)?
            {
                out.curves.push(Curve::Spline { knots, points });
                out.error = out.error.max(error);
            }
        }
    }
    Ok(out)
}

/// The tolerance a traced characteristic is fitted to: a millionth of the body's size (the
/// widest distance between its points, or its surfaces' largest radius). The swept volume
/// barely feels it: moving the split along the surface by `δ` moves the outline the faces' sides
/// leave by `δ²` times the surface's curvature, so a coarser fit only saves knots, and with them
/// spans on every wall swept from the outline.
#[must_use]
pub fn tolerance(reach: Reach<'_>) -> f64 {
    let mut size = reach.bulge;
    for p in reach.points {
        for q in reach.points {
            size = size.max(norm(sub(*p, *q)));
        }
    }
    1e-6 * size.max(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::geometry::Frame;
    use crate::math::det;

    /// The bench's grinding wheel (swept/torus-screwed-through-rod): a torus of radii 6 and 2
    /// about (11.5, 0, 0), its axis (0, cos h, −sin h), screwed about z at a lead of 30.
    fn wheel_and_screw() -> (Surface, Motion) {
        let h = det::atan(core::f64::consts::TAU * 5.5 / 30.0);
        let z = [0.0, det::cos(h), -det::sin(h)];
        let x = [1.0, 0.0, 0.0];
        let y = [
            z[1] * x[2] - z[2] * x[1],
            z[2] * x[0] - z[0] * x[2],
            z[0] * x[1] - z[1] * x[0],
        ];
        let torus = Surface::Torus {
            frame: Frame {
                origin: [11.5, 0.0, 0.0],
                x_axis: x,
                y_axis: y,
            },
            major_radius: 6.0,
            minor_radius: 2.0,
            tube_start: 0.0,
        };
        let screw = Motion::Screw {
            point: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            angle: 8.0,
            rise: 30.0 * 8.0 / core::f64::consts::TAU,
        }
        .checked()
        .unwrap();
        (torus, screw)
    }

    /// The largest distance from dense samples of each curve to the characteristic (Newton's
    /// projection onto it from the torus point nearest each sample): an upper bound on the
    /// curve's error, measured independently of the fit's own check.
    fn residual(surface: &Surface, motion: &Motion, curves: &[Curve]) -> f64 {
        let eval = SurfaceEval::new(surface).unwrap();
        let t = Traceable {
            eval,
            motion,
            domain: [[0.0, core::f64::consts::TAU]; 2],
            knots: [Vec::new(), Vec::new()],
        };
        let mut worst = 0.0f64;
        for c in curves {
            let Curve::Spline { knots, points } = c else {
                panic!("a traced curve is a spline");
            };
            let (a, b) = (knots[0], knots[knots.len() - 1]);
            for i in 0..=2000 {
                let s = a + (b - a) * f64::from(i) / 2000.0;
                let p = spline_at(knots, points, s).unwrap();
                // the torus point nearest p: its own angles
                let Surface::Torus { frame, .. } = surface else {
                    unreachable!()
                };
                let zf = [
                    frame.x_axis[1] * frame.y_axis[2] - frame.x_axis[2] * frame.y_axis[1],
                    frame.x_axis[2] * frame.y_axis[0] - frame.x_axis[0] * frame.y_axis[2],
                    frame.x_axis[0] * frame.y_axis[1] - frame.x_axis[1] * frame.y_axis[0],
                ];
                let r = sub(p, frame.origin);
                let (lx, ly, lz) = (dot(r, frame.x_axis), dot(r, frame.y_axis), dot(r, zf));
                let u = det::atan2(ly, lx).rem_euclid(core::f64::consts::TAU);
                let v = det::atan2(lz, det::hypot(lx, ly) - 6.0).rem_euclid(core::f64::consts::TAU);
                // the characteristic's point nearest it, independently of the fit's own probes
                let on = project(&t, [u, v], 0.1).expect("the characteristic near the curve");
                let q = t.point(on).unwrap();
                worst = worst.max(norm(sub(q, p)));
            }
        }
        worst
    }

    #[test]
    fn a_torus_screwed_off_its_axis_is_traced_within_the_tolerance() {
        let (torus, screw) = wheel_and_screw();
        let points = [[13.5, 0.0, 0.0], [3.5, 0.0, 0.0]];
        let reach = Reach {
            points: &points,
            bulge: 8.0,
        };
        let tol = tolerance(reach);
        {
            let eval = SurfaceEval::new(&torus).unwrap();
            let domain = domain_of(&torus, &eval, reach).unwrap();
            let t = Traceable {
                eval,
                motion: &screw,
                domain,
                knots: [Vec::new(), Vec::new()],
            };
            let chains = chains(&t).expect("chains");
            for c in chains {
                let n = c.len();
                let closed = c.first() == c.last();
                let uv = thinned(&t, c).expect("thinned");
                let m = uv.len();
                let pieces = fitted_pieces(&t, &uv, tol, SPLITS).map(|p| p.len());
                eprintln!("chain: {n} points ({m} thinned), closed {closed}, pieces {pieces:?}");
            }
        }
        let traced = traced(&torus, &screw, reach, tol, None).unwrap();
        assert!(!traced.curves.is_empty());
        assert!(
            traced.error <= tol,
            "measured {} against {tol}",
            traced.error
        );
        // n̂ · v̂ changes by about |∇g| ~ 1/r per unit along the surface: the residual bounds
        // the distance from the characteristic by r times it
        let res = residual(&torus, &screw, &traced.curves);
        eprintln!(
            "torus screwed: {} curves, measured error {:.3e} (tolerance {tol:.3e}), residual {res:.3e}",
            traced.curves.len(),
            traced.error
        );
        assert!(res <= 4.0 * tol, "residual {res}");
    }

    #[test]
    fn a_ring_slid_aslant_is_traced_within_the_tolerance() {
        let torus = Surface::Torus {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            major_radius: 6.0,
            minor_radius: 2.0,
            tube_start: 0.0,
        };
        let slide = Motion::Slide {
            by: [1.0, 0.0, 1.0],
        }
        .checked()
        .unwrap();
        let points = [[8.0, 0.0, 0.0], [-8.0, 0.0, 0.0]];
        let reach = Reach {
            points: &points,
            bulge: 8.0,
        };
        let tol = tolerance(reach);
        let traced = traced(&torus, &slide, reach, tol, None).unwrap();
        assert!(!traced.curves.is_empty());
        assert!(traced.error <= tol, "measured {}", traced.error);
        let res = residual(&torus, &slide, &traced.curves);
        eprintln!(
            "ring slid aslant: {} curves, measured error {:.3e} (tolerance {tol:.3e}), residual {res:.3e}",
            traced.curves.len(),
            traced.error
        );
        assert!(res <= 4.0 * tol, "residual {res}");
    }
    /// A flat unit square z = 0 as a cubic spline, its knots crowded about `c` along u and v (spans of `w`),
    /// with the control point there (in u and in v) raised by `height`: a bump four spans wide.
    fn bumped(c: [f64; 2], w: f64, height: f64) -> Surface {
        let knots = c.map(|c| {
            vec![
                0.0,
                0.0,
                0.0,
                0.0,
                c - 3.0 * w,
                c - 2.0 * w,
                c - w,
                c,
                c + w,
                c + 2.0 * w,
                c + 3.0 * w,
                1.0,
                1.0,
                1.0,
                1.0,
            ]
        });
        let greville = [0, 1].map(|d| -> Vec<f64> {
            let knots = &knots[d];
            (0..11)
                .map(|k| (knots[k + 1] + knots[k + 2] + knots[k + 3]) / 3.0)
                .collect()
        });
        let points = (0..11)
            .map(|i| {
                (0..11)
                    .map(|j| {
                        let z = if i == 5 && j == 5 { height } else { 0.0 };
                        [greville[0][i], greville[1][j], z]
                    })
                    .collect()
            })
            .collect();
        Surface::Spline {
            u_knots: knots[0].clone(),
            v_knots: knots[1].clone(),
            points,
        }
    }

    /// A bump narrower than one grid cell (its four spans 0.008 wide inside the cell from 48/96
    /// to 49/96) on a flat square slid aslant: on its flanks the slide runs along the surface, a
    /// closed characteristic no grid node sees, also where it lies across the line between two
    /// cells. The trace refuses (it would otherwise leave the
    /// face whole, as one side); the flat square alone, with the same crowded knots, traces to
    /// nothing and is not refused.
    #[test]
    fn a_bump_smaller_than_a_grid_cell_is_refused_not_left_out() {
        let slide = Motion::Slide {
            by: [1.0, 0.0, -0.1],
        }
        .checked()
        .unwrap();
        let points = [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
        let reach = Reach {
            points: &points,
            bulge: 1.0,
        };
        let tol = tolerance(reach);
        // inside the cell, across the grid line between two cells along u, and along v; the
        // slopes the bump reaches run past the slide's from just over it to well over
        let (mid, line) = (48.5 / 96.0, 48.0 / 96.0);
        for c in [[mid, mid], [line, mid], [mid, line]] {
            for w in [0.0008, 0.0015, 0.002] {
                let flat = traced(&bumped(c, w, 0.0), &slide, reach, tol, None).unwrap();
                assert!(flat.curves.is_empty(), "{}", flat.curves.len());
                for rise in [0.5, 1.0, 2.0] {
                    let bump = traced(&bumped(c, w, rise * w), &slide, reach, tol, None);
                    assert!(
                        matches!(bump, Err(Refusal::SurfaceKind)),
                        "{c:?} {w} {rise}: {:?}",
                        bump.map(|t| t.curves.len())
                    );
                }
            }
        }
    }
}
