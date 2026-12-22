//! The boundary of the region a polygon sweeps in its plane, built directly: every curve the
//! boundary can run along (the polygon's edges where it starts and ends, its corners' paths and
//! its edges' envelopes over the whole motion), cut where any two cross, and each piece kept
//! where the region lies on one side of it and not the other. The pieces kept, chained end to
//! end, are the region's loops; no two regions are united, so pieces that meet tangentially
//! (an envelope where it reaches a corner's path or an edge) only ever meet at their ends.
//!
//! A piece's sides are told apart by points a little way either side of its middle: a point
//! lies in the region where the motion carries some point of the polygon onto it, found as the
//! largest signed distance into the polygon of the point carried back by the motion, over the
//! motion's fractions (sampled, then refined by golden section about the best few).
//!
//! Two curves may lie along each other over a stretch: corners at one distance from the centre
//! of a whole turn trace one circle. Each is then cut where the other's ends lie on it, so their
//! pieces along each other end together and one of them is kept; no crossings are looked for
//! between them. Pieces kept as boundary that no loop takes, joined end to end into a chain
//! of three or more longer than [`SMALLEST`] joining tolerances, or any longer than [`LOST`],
//! mean a loop that did not close: the region is refused, not built without it. Pieces too
//! short to take part in a loop (a hole not far larger than the joining tolerance is made of
//! such) are held to the same: a chain of them the region lies on one side of refuses it.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::planar::{after, Flat, Seg, P2};

/// Samples of the motion a point is carried back at, at the least.
const LEAST_SAMPLES: usize = 1024;
/// Samples per interval of the motion.
const SAMPLES_PER_INTERVAL: usize = 64;
/// Best samples refined.
const REFINED: usize = 16;
/// Golden-section steps.
const GOLDEN: usize = 60;
/// The longest a kept piece no loop takes may be, in joining tolerances.
const LOST: f64 = 100.0;
/// The longest a chain of [`CHAIN`] or more such pieces may be, in joining tolerances: near a
/// tangential join sides are judged wrongly a piece or two at a time, so more joined end to end
/// are a loop's.
const SMALLEST: f64 = 10.0;
/// The pieces from which a chain is held to [`SMALLEST`].
const CHAIN: usize = 3;
/// The shortest a piece's sides are told apart at, in joining tolerances: a few times the fits'
/// own tolerance.
const TELLABLE: f64 = 0.1;
/// Samples of a Bézier before the point nearest a given one is refined by Newton's steps.
const NEAREST_SAMPLES: usize = 32;
/// Subdivisions of two Béziers before their crossing is refined by Newton's steps.
const DEEPEST: usize = 48;

fn sub2(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn len2(a: P2) -> f64 {
    crate::math::det::sqrt(a[0] * a[0] + a[1] * a[1])
}
fn cross2(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// A segment as a cubic Bézier (a line's control points a third of the way along).
pub(super) fn cubic(s: &Seg) -> [P2; 4] {
    match *s {
        Seg::Cubic(c) => c,
        Seg::Line(a, b) => {
            let d = sub2(b, a);
            [
                a,
                [a[0] + d[0] / 3.0, a[1] + d[1] / 3.0],
                [a[0] + 2.0 * d[0] / 3.0, a[1] + 2.0 * d[1] / 3.0],
                b,
            ]
        }
    }
}

fn eval(c: &[P2; 4], u: f64) -> P2 {
    let v = 1.0 - u;
    let w = [v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u];
    let mut p = [0.0; 2];
    for (k, q) in w.iter().zip(c) {
        p[0] += k * q[0];
        p[1] += k * q[1];
    }
    p
}

fn derivative(c: &[P2; 4], u: f64) -> P2 {
    let v = 1.0 - u;
    let [c0, c1, c2, c3] = *c;
    let (a, b, e) = (sub2(c1, c0), sub2(c2, c1), sub2(c3, c2));
    let w = [3.0 * v * v, 6.0 * v * u, 3.0 * u * u];
    [
        w[0] * a[0] + w[1] * b[0] + w[2] * e[0],
        w[0] * a[1] + w[1] * b[1] + w[2] * e[1],
    ]
}

fn second(c: &[P2; 4], u: f64) -> P2 {
    let [c0, c1, c2, c3] = *c;
    let (a, b) = (
        [c2[0] - 2.0 * c1[0] + c0[0], c2[1] - 2.0 * c1[1] + c0[1]],
        [c3[0] - 2.0 * c2[0] + c1[0], c3[1] - 2.0 * c2[1] + c1[1]],
    );
    let v = 1.0 - u;
    [6.0 * (v * a[0] + u * b[0]), 6.0 * (v * a[1] + u * b[1])]
}

/// The parameter of `c` nearest `p` and the distance there: sampled, then Newton's steps on
/// `(c(u) − p) · c′(u) = 0` within `[0, 1]`.
fn nearest(c: &[P2; 4], p: P2) -> (f64, f64) {
    let mut best = (0.0, f64::INFINITY);
    for k in 0..=NEAREST_SAMPLES {
        #[allow(clippy::cast_precision_loss)]
        let u = k as f64 / NEAREST_SAMPLES as f64;
        let d = len2(sub2(eval(c, u), p));
        if d < best.1 {
            best = (u, d);
        }
    }
    let mut u = best.0;
    for _ in 0..30 {
        let r = sub2(eval(c, u), p);
        let (d1, d2) = (derivative(c, u), second(c, u));
        let f = r[0] * d1[0] + r[1] * d1[1];
        let fp = d1[0] * d1[0] + d1[1] * d1[1] + r[0] * d2[0] + r[1] * d2[1];
        if fp.abs() <= 1e-300 {
            break;
        }
        let next = (u - f / fp).clamp(0.0, 1.0);
        let done = (next - u).abs() <= 1e-15;
        u = next;
        if done {
            break;
        }
    }
    let d = len2(sub2(eval(c, u), p));
    if d < best.1 {
        (u, d)
    } else {
        best
    }
}

/// Cuts of a segment: each its parameter and the point it is at.
type Cuts = Vec<(f64, P2)>;

/// Where `a` and `b` lie along each other over a stretch (two corners at one distance from a
/// whole turn's centre trace one circle): the cuts on each where the other's ends lie on it, each
/// with that end. `None` where they do not (they meet at most at points, or not at all). Every
/// point of such a stretch is a crossing, so the crossings are not looked for between them.
fn overlap(a: &[P2; 4], b: &[P2; 4], eps: f64) -> Option<(Cuts, Cuts)> {
    let on = |c: &[P2; 4], p: P2| -> Option<f64> {
        let (u, d) = nearest(c, p);
        (d <= eps).then_some(u)
    };
    // the ends of each that lie on the other, as parameters on both
    let mut stretch_a: Vec<f64> = Vec::new();
    let mut cuts_a: Vec<(f64, P2)> = Vec::new();
    let mut cuts_b: Vec<(f64, P2)> = Vec::new();
    for (w, e) in [(0.0, b[0]), (1.0, b[3])] {
        if let Some(u) = on(a, e) {
            stretch_a.push(u);
            cuts_a.push((u, e));
            cuts_b.push((w, e));
        }
    }
    for (u, e) in [(0.0, a[0]), (1.0, a[3])] {
        if let Some(v) = on(b, e) {
            stretch_a.push(u);
            cuts_b.push((v, e));
            cuts_a.push((u, e));
        }
    }
    let lo = stretch_a.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = stretch_a.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    if stretch_a.len() < 2 || len2(sub2(eval(a, hi), eval(a, lo))) <= eps {
        return None;
    }
    // along each other over the whole stretch, not crossing at its ends
    let along = [0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875]
        .iter()
        .all(|&f| on(b, eval(a, lo + (hi - lo) * f)).is_some());
    along.then_some((cuts_a, cuts_b))
}

/// The piece of `c` over `[u0, u1]`.
fn part(c: &[P2; 4], u0: f64, u1: f64) -> [P2; 4] {
    // the Bézier over [u0, u1]: its ends and tangents there
    let (p0, p3) = (eval(c, u0), eval(c, u1));
    let (d0, d3) = (derivative(c, u0), derivative(c, u1));
    let k = (u1 - u0) / 3.0;
    [
        p0,
        [p0[0] + d0[0] * k, p0[1] + d0[1] * k],
        [p3[0] - d3[0] * k, p3[1] - d3[1] * k],
        p3,
    ]
}

fn bbox(c: &[P2; 4]) -> [P2; 2] {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in c {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    [lo, hi]
}

fn boxes_meet(a: [P2; 2], b: [P2; 2], slack: f64) -> bool {
    let [[a0x, a0y], [a1x, a1y]] = a;
    let [[b0x, b0y], [b1x, b1y]] = b;
    a0x <= b1x + slack && b0x <= a1x + slack && a0y <= b1y + slack && b0y <= a1y + slack
}

/// Where the Béziers `a` and `b` cross, as their parameters: both subdivided while their
/// boxes meet, then each candidate refined by Newton's steps on `a(u) = b(v)`.
fn crossings(a: &[P2; 4], b: &[P2; 4], eps: f64) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut todo = vec![([0.0, 1.0], [0.0, 1.0], 0usize)];
    while let Some((ua, ub, depth)) = todo.pop() {
        let (pa, pb) = (part(a, ua[0], ua[1]), part(b, ub[0], ub[1]));
        let (ba, bb) = (bbox(&pa), bbox(&pb));
        if !boxes_meet(ba, bb, eps) {
            continue;
        }
        let size = |[[x0, y0], [x1, y1]]: [P2; 2]| (x1 - x0).max(y1 - y0);
        if depth >= DEEPEST || (size(ba) <= eps && size(bb) <= eps) {
            // Newton from the middles
            let (mut u, mut v) = (0.5 * (ua[0] + ua[1]), 0.5 * (ub[0] + ub[1]));
            let mut ok = false;
            for _ in 0..30 {
                let r = sub2(eval(a, u), eval(b, v));
                if len2(r) <= 1e-3 * eps {
                    ok = true;
                    break;
                }
                let (da, db) = (derivative(a, u), derivative(b, v));
                // r + da du - db dv = 0
                let det = cross2(da, [-db[0], -db[1]]);
                if det.abs() <= 1e-300 {
                    break;
                }
                let du = cross2([-r[0], -r[1]], [-db[0], -db[1]]) / det;
                let dv = cross2(da, [-r[0], -r[1]]) / det;
                u += du;
                v += dv;
            }
            if ok && (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                let p = eval(a, u);
                if !out
                    .iter()
                    .any(|&(x, _)| len2(sub2(eval(a, x), p)) <= 10.0 * eps)
                {
                    out.push((u, v));
                }
            }
            continue;
        }
        let (ma, mb) = (0.5 * (ua[0] + ua[1]), 0.5 * (ub[0] + ub[1]));
        // split the larger
        if size(ba) >= size(bb) {
            todo.push(([ua[0], ma], ub, depth + 1));
            todo.push(([ma, ua[1]], ub, depth + 1));
        } else {
            todo.push((ua, [ub[0], mb], depth + 1));
            todo.push((ua, [mb, ub[1]], depth + 1));
        }
    }
    out
}

/// Whether `q` lies in the region: the largest signed distance into the polygon of `q` carried
/// back by the motion, over its fractions, is positive. `samples` are fractions from 0 to 1 in
/// order, the peaks among them refined: a sample no less than those beside it, so that many
/// close together (where the motion turns quickly) do not crowd out a lower one far from any.
fn inside(flat: &Flat<'_>, polygon: &[P2], q: P2, samples: &[f64]) -> bool {
    let depths: Vec<f64> = samples
        .iter()
        .map(|&t| signed_depth(polygon, flat.back(q, t)))
        .collect();
    let depth = |t: f64| signed_depth(polygon, flat.back(q, t));
    if depths.iter().any(|&d| d > 0.0) {
        return true;
    }
    let at = |k: usize| samples.get(k).copied().unwrap_or(1.0);
    let beside = |k: usize| depths.get(k).copied().unwrap_or(f64::NEG_INFINITY);
    let mut best: Vec<(f64, usize)> = depths
        .iter()
        .enumerate()
        .filter(|&(k, &d)| d >= beside(k + 1) && (k == 0 || d >= beside(k - 1)))
        .map(|(k, &d)| (d, k))
        .collect();
    best.sort_by(|x, y| y.0.total_cmp(&x.0));
    let r = 0.618_033_988_749_894_9;
    for &(_, k) in best.iter().take(REFINED) {
        let (mut lo, mut hi) = (at(k.saturating_sub(1)), at(k + 1));
        let (mut x1, mut x2) = (hi - r * (hi - lo), lo + r * (hi - lo));
        let (mut f1, mut f2) = (depth(x1), depth(x2));
        for _ in 0..GOLDEN {
            if f1.max(f2) > 0.0 {
                return true;
            }
            if f1 > f2 {
                hi = x2;
                (x2, f2) = (x1, f1);
                x1 = hi - r * (hi - lo);
                f1 = depth(x1);
            } else {
                lo = x1;
                (x1, f1) = (x2, f2);
                x2 = lo + r * (hi - lo);
                f2 = depth(x2);
            }
        }
        if f1.max(f2) > 0.0 {
            return true;
        }
    }
    false
}

/// The signed distance of `p` into `polygon`: positive inside (by its winding), the distance
/// to its nearest edge.
fn signed_depth(polygon: &[P2], p: P2) -> f64 {
    let n = polygon.len();
    let mut nearest = f64::INFINITY;
    let mut winding = 0i32;
    for i in 0..n {
        let (Some(&a), Some(&b)) = (polygon.get(i), polygon.get(after(i, n))) else {
            continue;
        };
        let e = sub2(b, a);
        let l2 = e[0] * e[0] + e[1] * e[1];
        let s = if l2 > 0.0 {
            ((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / l2
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let foot = [a[0] + e[0] * s, a[1] + e[1] * s];
        nearest = nearest.min(len2(sub2(p, foot)));
        if a[1] <= p[1] {
            if b[1] > p[1] && cross2(e, sub2(p, a)) > 0.0 {
                winding += 1;
            }
        } else if b[1] <= p[1] && cross2(e, sub2(p, a)) < 0.0 {
            winding -= 1;
        }
    }
    if winding != 0 {
        nearest
    } else {
        -nearest
    }
}

/// The region's loops from the candidate `curves` (each a chain of segments): every segment cut
/// where it crosses another (or itself), each piece kept, inside on its left, where the region
/// lies on one side of it only; the pieces chained end to end. Outer loops run
/// counter-clockwise, holes clockwise. `size` scales the tolerances: `eps` for crossings and
/// joins, `offset` for the points either side of a piece; `grid` the fractions the motion is cut
/// at ([`super::moves::Rigid::intervals`]).
pub(super) fn loops(
    flat: &Flat<'_>,
    polygon: &[P2],
    curves: &[Vec<Seg>],
    grid: &[f64],
    eps: f64,
    offset: f64,
) -> Option<Vec<Vec<Seg>>> {
    let segs: Vec<[P2; 4]> = curves.iter().flatten().map(cubic).collect();
    let n = segs.len();
    let boxes: Vec<[P2; 2]> = segs.iter().map(bbox).collect();
    // the cuts of each segment, by parameter, with the exact point each is at
    let mut cuts: Vec<Vec<(f64, P2)>> = segs
        .iter()
        .map(|c| {
            vec![
                (0.0, *c.first().unwrap_or(&[0.0; 2])),
                (1.0, *c.last().unwrap_or(&[0.0; 2])),
            ]
        })
        .collect();
    for i in 0..n {
        for j in (i + 1)..n {
            let (Some(bi), Some(bj)) = (boxes.get(i), boxes.get(j)) else {
                continue;
            };
            if !boxes_meet(*bi, *bj, eps) {
                continue;
            }
            let (Some(a), Some(b)) = (segs.get(i), segs.get(j)) else {
                continue;
            };
            if let Some((on_a, on_b)) = overlap(a, b, eps) {
                // each cut where the other's ends lie on it, away from its own ends, so that
                // the pieces along each other end together
                let away =
                    |c: &[P2; 4], p: P2| len2(sub2(p, c[0])) > eps && len2(sub2(p, c[3])) > eps;
                for (u, p) in on_a {
                    if away(a, p) {
                        cuts.get_mut(i)?.push((u, p));
                    }
                }
                for (v, p) in on_b {
                    if away(b, p) {
                        cuts.get_mut(j)?.push((v, p));
                    }
                }
                continue;
            }
            for (u, v) in crossings(a, b, eps) {
                // a crossing within eps of a segment's end is taken at that end (so no piece
                // shorter than eps is cut off, and both curves are cut at one point); at an end
                // of both it is a join, already a cut
                let end_near = |c: &[P2; 4], w: f64| -> Option<P2> {
                    let p = eval(c, w);
                    [c[0], c[3]].into_iter().find(|e| len2(sub2(p, *e)) <= eps)
                };
                let (ea, eb) = (end_near(a, u), end_near(b, v));
                let p = ea.or(eb).unwrap_or_else(|| eval(a, u));
                if ea.is_some() && eb.is_some() {
                    continue;
                }
                if ea.is_none() {
                    cuts.get_mut(i)?.push((u, p));
                }
                if eb.is_none() {
                    cuts.get_mut(j)?.push((v, p));
                }
            }
        }
    }
    // every interval sampled alike, however short
    let mut each = SAMPLES_PER_INTERVAL;
    while grid.len().saturating_sub(1).max(1).saturating_mul(each) < LEAST_SAMPLES {
        each += 1;
    }
    let mut samples = vec![0.0];
    for w in grid.windows(2) {
        let (&a, &b) = (w.first()?, w.get(1)?);
        #[allow(clippy::cast_precision_loss)] // small counts
        samples.extend((1..=each).map(|k| a + (b - a) * (k as f64 / each as f64)));
    }
    // the pieces kept, inside on their left
    let mut kept: Vec<[P2; 4]> = Vec::new();
    // the pieces not kept, for bridging a loop's gap below
    let mut passed: Vec<[P2; 4]> = Vec::new();
    // the pieces too short to join, the region on one side of each
    let mut short: Vec<[P2; 4]> = Vec::new();
    for (i, c) in segs.iter().enumerate() {
        let mut cs = cuts.get(i)?.clone();
        cs.sort_by(|x, y| x.0.total_cmp(&y.0));
        cs.dedup_by(|x, y| (x.0 - y.0).abs() <= 1e-12 || len2(sub2(x.1, y.1)) <= eps);
        // a segment no longer than eps, its two ends taken as one: whole, to be looked at below
        if cs.len() < 2 {
            cs = cuts.get(i)?.iter().take(2).copied().collect();
        }
        for w in cs.windows(2) {
            let (&(u0, p0), &(u1, p1)) = (w.first()?, w.get(1)?);
            let chord = len2(sub2(p1, p0));
            if chord <= TELLABLE * eps {
                continue;
            }
            let mut piece = part(c, u0, u1);
            piece[0] = p0;
            piece[3] = p1;
            let h = if chord <= eps {
                0.25 * chord
            } else {
                offset.min(0.1 * chord)
            };
            // each side looked at a few places along the piece, the most common verdict kept:
            // near a join where two curves meet tangentially one look may straddle both
            let mut votes: Vec<((bool, bool), usize)> = Vec::new();
            for u in [0.5, 0.8, 0.2, 0.95, 0.05] {
                let m = eval(&piece, u);
                let d = derivative(&piece, u);
                let l = len2(d);
                if l <= 0.0 {
                    continue;
                }
                let left = [m[0] - d[1] / l * h, m[1] + d[0] / l * h];
                let right = [m[0] + d[1] / l * h, m[1] - d[0] / l * h];
                let verdict = (
                    inside(flat, polygon, left, &samples),
                    inside(flat, polygon, right, &samples),
                );
                match votes.iter_mut().find(|(v, _)| *v == verdict) {
                    Some((_, n)) => *n += 1,
                    None => votes.push((verdict, 1)),
                }
            }
            let Some(&(verdict, _)) = votes.iter().max_by_key(|(_, n)| *n) else {
                continue;
            };
            if chord <= eps {
                if verdict.0 != verdict.1 {
                    short.push(piece);
                }
                continue;
            }
            match verdict {
                (true, false) => kept.push(piece),
                (false, true) => kept.push([piece[3], piece[2], piece[1], piece[0]]),
                _ => passed.push(piece),
            }
        }
    }
    // pieces on two candidate curves that lie on each other: one of a pair kept the same way,
    // neither of a pair kept opposite ways (the region on both sides of one of them)
    let near = |a: P2, b: P2| len2(sub2(a, b)) <= 10.0 * eps;
    let mut drop = vec![false; kept.len()];
    for i in 0..kept.len() {
        for j in (i + 1)..kept.len() {
            let (Some(a), Some(b)) = (kept.get(i), kept.get(j)) else {
                continue;
            };
            // a piece no longer than the joining distance is near its own neighbours too: the
            // two must lie on each other against their own length
            let chord = len2(sub2(a[3], a[0])).min(len2(sub2(b[3], b[0])));
            let on = |a: P2, b: P2| len2(sub2(a, b)) <= (10.0 * eps).min(0.25 * chord);
            let same = on(a[0], b[0]) && on(a[3], b[3]) && on(eval(a, 0.5), eval(b, 0.5));
            let opposite = on(a[0], b[3]) && on(a[3], b[0]) && on(eval(a, 0.5), eval(b, 0.5));
            if same {
                if let Some(d) = drop.get_mut(j) {
                    *d = true;
                }
            } else if opposite {
                for k in [i, j] {
                    if let Some(d) = drop.get_mut(k) {
                        *d = true;
                    }
                }
            }
        }
    }
    let kept: Vec<[P2; 4]> = kept
        .into_iter()
        .zip(drop)
        .filter_map(|(k, d)| (!d).then_some(k))
        .collect();
    // a gap in a loop: where a curve meets another tangentially at a cusp of the region (the tip
    // of a hole between two envelopes), the region's outside is thinner there than the offset
    // the sides are told apart by, so a piece of its boundary is judged inside on both sides and
    // not kept. Such a piece is found as one not kept that runs from where a kept piece ends,
    // with none going on, to where one starts, with none coming in, and is kept that way.
    let mut kept = kept;
    let open_end = |kept: &[[P2; 4]], p: P2| !kept.iter().any(|q| near(q[0], p));
    let open_start = |kept: &[[P2; 4]], p: P2| !kept.iter().any(|q| near(q[3], p));
    let mut bridged = true;
    while bridged {
        bridged = false;
        let ends: Vec<P2> = kept
            .iter()
            .map(|c| c[3])
            .filter(|&p| open_end(&kept, p))
            .collect();
        for e in ends {
            let found = passed.iter().find_map(|c| {
                let forward = near(c[0], e) && open_start(&kept, c[3]) && !near(c[3], e);
                let backward = near(c[3], e) && open_start(&kept, c[0]) && !near(c[0], e);
                if forward {
                    Some(*c)
                } else if backward {
                    Some([c[3], c[2], c[1], c[0]])
                } else {
                    None
                }
            });
            if let Some(c) = found {
                kept.push(c);
                bridged = true;
                break;
            }
        }
    }
    // chained: each piece goes on with one that starts where it ends, the one turning furthest
    // right first (where two loops touch at a point, each keeps to its own), those that start
    // right there before those a joining gap away (a short piece's neighbour's neighbour, or
    // its own start, lies within the gap too); a choice that
    // leads nowhere is taken back and the next tried (where a curve leaves another tangentially
    // the side test near the join may keep a piece of both). A piece no loop takes is left out.
    let mut used = vec![false; kept.len()];
    let mut in_loop = vec![false; kept.len()];
    let mut out = Vec::new();
    let nexts = |at: usize, used: &[bool], start: usize| -> Vec<usize> {
        let Some(c) = kept.get(at) else {
            return Vec::new();
        };
        let (end, d_in) = (c[3], derivative(c, 1.0));
        let mut v: Vec<(usize, bool, f64)> = kept
            .iter()
            .enumerate()
            .filter(|(k, _)| !used.get(*k).copied().unwrap_or(true) || *k == start)
            .map(|(k, q)| (k, q, len2(sub2(q[0], end))))
            .filter(|(_, _, gap)| *gap <= 10.0 * eps)
            .map(|(k, q, gap)| {
                let d_out = derivative(q, 0.0);
                let turn = crate::math::det::atan2(
                    cross2(d_in, d_out),
                    d_in[0] * d_out[0] + d_in[1] * d_out[1],
                );
                (k, gap > eps, turn)
            })
            .collect();
        v.sort_by(|x, y| x.1.cmp(&y.1).then(x.2.total_cmp(&y.2)));
        v.into_iter().map(|(k, _, _)| k).collect()
    };
    for start in 0..kept.len() {
        if *used.get(start)? {
            continue;
        }
        // the path so far, each step with the choices not yet tried there
        let mut path: Vec<(usize, Vec<usize>)> = Vec::new();
        *used.get_mut(start)? = true;
        let first = nexts(start, &used, start);
        path.push((start, first.into_iter().rev().collect()));
        let mut closed = false;
        let mut budget = 64 * kept.len() + 64;
        while let Some((_, choices)) = path.last_mut() {
            budget = budget.saturating_sub(1);
            if budget == 0 {
                break;
            }
            let Some(k) = choices.pop() else {
                // a dead end: taken back
                let (k, _) = path.pop()?;
                if k == start {
                    break;
                }
                *used.get_mut(k)? = false;
                continue;
            };
            if k == start {
                // one piece is no loop, however near its ends
                if path.len() < 2 {
                    continue;
                }
                closed = true;
                break;
            }
            if *used.get(k)? {
                continue;
            }
            *used.get_mut(k)? = true;
            let more = nexts(k, &used, start);
            path.push((k, more.into_iter().rev().collect()));
        }
        if !closed {
            // left out: its pieces free for no other loop
            continue;
        }
        let mut lp: Vec<Seg> = path
            .iter()
            .filter_map(|(k, _)| kept.get(*k).map(|c| Seg::Cubic(*c)))
            .collect();
        // the joins made exact
        let count = lp.len();
        for k in 0..count {
            let end = match lp.get(k)? {
                Seg::Cubic(c) => c[3],
                Seg::Line(_, b) => *b,
            };
            if let Some(Seg::Cubic(c)) = lp.get_mut(after(k, count)) {
                c[0] = end;
            }
        }
        // a piece the joins have closed up (its ends one point) is left out
        lp.retain(|s| match s {
            Seg::Cubic(c) => len2(sub2(c[3], c[0])) > 1e-9,
            Seg::Line(a, b) => len2(sub2(*b, *a)) > 1e-9,
        });
        if lp.len() >= 2 {
            for (k, _) in &path {
                if let Some(l) = in_loop.get_mut(*k) {
                    *l = true;
                }
            }
            out.push(lp);
        }
    }
    let left: Vec<[P2; 4]> = kept
        .iter()
        .zip(&in_loop)
        .filter_map(|(c, &l)| (!l).then_some(*c))
        .collect();
    (!lost(&left, eps) && !lost(&short, eps)).then_some(out)
}

/// Whether the kept pieces no loop takes hold a loop that did not close. A lone piece no loop
/// takes is short where a side was judged wrongly near a tangential join; pieces that join end
/// to end into a chain longer than [`LOST`] joining tolerances belong to a loop that did not
/// close (a hole), and the region without it would be wrong; so do [`CHAIN`] or more in a chain
/// longer than [`SMALLEST`]. The chain is measured whole, so a small hole whose pieces are each
/// short is not dropped.
fn lost(left: &[[P2; 4]], eps: f64) -> bool {
    let near = |a: P2, b: P2| len2(sub2(a, b)) <= 10.0 * eps;
    // a piece's length: its arc's, by chords between eight points along it
    let length = |c: &[P2; 4]| {
        (0..8_i32)
            .map(|k| {
                let (u0, u1) = (f64::from(k) / 8.0, f64::from(k + 1) / 8.0);
                len2(sub2(eval(c, u1), eval(c, u0)))
            })
            .sum::<f64>()
    };
    // chains: pieces joined where an end of one is near an end of another, either way round
    // (a side judged wrongly may have kept a piece reversed), each chain named by its root
    let n = left.len();
    let mut up: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in (i + 1)..n {
            let (Some(a), Some(b)) = (left.get(i), left.get(j)) else {
                continue;
            };
            if [a[0], a[3]].iter().any(|&p| near(p, b[0]) || near(p, b[3])) {
                let (ri, rj) = (root(&up, i), root(&up, j));
                if let Some(r) = up.get_mut(ri) {
                    *r = rj;
                }
            }
        }
    }
    let mut total = vec![(0usize, 0.0f64); n];
    for (k, c) in left.iter().enumerate() {
        if let Some(t) = total.get_mut(root(&up, k)) {
            t.0 += 1;
            t.1 += length(c);
        }
    }
    total
        .iter()
        .any(|&(pieces, t)| t > LOST * eps || (pieces >= CHAIN && t > SMALLEST * eps))
}

/// The root of `k`'s chain: `up` followed until it points at itself.
fn root(up: &[usize], mut k: usize) -> usize {
    while let Some(&u) = up.get(k) {
        if u == k {
            break;
        }
        k = u;
    }
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: P2, b: P2) -> [P2; 4] {
        cubic(&Seg::Line(a, b))
    }

    /// A small hole whose loop did not close, one of its four sides cut out: each side left is
    /// shorter than [`LOST`] joining tolerances (so no one piece shows it), but the three join
    /// end to end into a chain longer than that, and the region is refused.
    #[test]
    fn a_small_hole_that_did_not_close_is_lost() {
        let eps = 1e-5;
        let side = 0.6 * LOST * eps;
        let [a, b, c, d] = [[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]];
        // clockwise, as a hole runs; the side from d to a cut out
        let left = [line(a, d), line(d, c), line(c, b)];
        assert!(left.iter().all(|p| len2(sub2(p[3], p[0])) <= LOST * eps));
        assert!(lost(&left, eps));
        // one piece reversed (a side judged wrongly) still joins the chain
        let turned = [line(a, d), line(c, d), line(c, b)];
        assert!(lost(&turned, eps));
    }

    /// Lone short pieces apart from each other (sides judged wrongly near tangential joins)
    /// are not a lost loop.
    #[test]
    fn lone_short_pieces_are_not_lost() {
        let eps = 1e-5;
        let side = 0.6 * LOST * eps;
        let left = [
            line([0.0, 0.0], [side, 0.0]),
            line([1.0, 0.0], [1.0, side]),
            line([0.0, 1.0], [side, 1.0]),
        ];
        assert!(!lost(&left, eps));
        assert!(!lost(&[], eps));
    }
}
