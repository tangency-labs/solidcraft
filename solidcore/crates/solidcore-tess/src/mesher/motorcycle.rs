//! The free-boundary motorcycle graph of a trimmed face (Lyon, Campen, Bommes & Kobbelt,
//! "Parametrization Quantization with Free Boundaries for Trimmed Quad Meshing", ACM TOG 38(4),
//! 2019, §4; after Eppstein, Goodrich, Kim & Tamstorf, "Motorcycle Graphs: Canonical Quad Mesh
//! Partitioning", SGP 2008).
//!
//! Peaks (Def. 4.1) are boundary nodes where u or v is a local extremum; a node in a flat run
//! counts only where the value differs on one side. A peak is concave where the face lies
//! beyond the extremum. Only concave peaks spawn motorcycles (Def. 4.2): a u-peak one along u,
//! a v-peak one along v, into the face. All move at once at the same speed (in the surface's
//! metric) along their iso-line; each stops where it reaches the boundary, a trace another
//! motorcycle laid earlier, or another motorcycle head-on (both stop where they meet). The
//! traces cut the face into patches that are rectangles with corners cut by free boundary.

use super::comp;

#[cfg(test)]
#[path = "motorcycle_ref.rs"]
mod reference;

/// A trace: the iso-line `axis` = `at` (0: u = at, running along v; 1: v = at, running along u)
/// from `from` to `to` in the other parameter (`from < to`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Trace {
    pub axis: usize,
    pub at: f64,
    pub from: f64,
    pub to: f64,
    /// The boundary node (peak) it starts from.
    pub start: usize,
    /// Its start and end points in (u, v).
    pub a: [f64; 2],
    pub b: [f64; 2],
    /// Where it stopped.
    pub end: End,
}

/// Where a motorcycle stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// On the boundary segment between these two boundary nodes.
    Boundary(usize, usize),
    /// On the trace with this index (a T-node).
    Trace(usize),
    /// Head-on with the trace with this index (both end at one point).
    HeadOn(usize),
}

/// Most motorcycles one face spawns (the pairwise events grow with their square).
const MAX_MOTORCYCLES: usize = 512;

struct Moto {
    /// Origin (metric).
    o: [f64; 2],
    /// Direction of travel: the parameter (0: u, 1: v) and its sign.
    d: usize,
    sign: f64,
    /// Boundary node it starts on (its own segments are not a crash).
    node: usize,
    /// Distance to the boundary along its way, and the segment it reaches there.
    reach: f64,
    hit: (usize, usize),
}

/// The traces of the face bounded by `loops` (ranges of `boundary`, even–odd), in (u, v),
/// measured in the metric `scale`. Two motorcycles coming at each other on lines less than
/// `snap` apart (in the metric) meet head-on: a polygon's extreme node is only near the curve's
/// true extreme, so the two extremes facing each other across a gap (one hole above another)
/// are rarely on exactly one line. Empty when there is no concave peak.
pub(crate) fn traces(boundary: &[[f64; 2]], loops: &[std::ops::Range<usize>], scale: [f64; 2], snap: f64) -> Vec<Trace> {
    traces_counted(boundary, loops, scale, snap).0
}

/// [`traces`] and the work it did.
fn traces_counted(boundary: &[[f64; 2]], loops: &[std::ops::Range<usize>], scale: [f64; 2], snap: f64) -> (Vec<Trace>, Counts) {
    let mut counts = Counts::default();
    if !scale.iter().all(|s| s.is_finite() && *s > 0.0) {
        return (Vec::new(), counts);
    }
    let p: Vec<[f64; 2]> = boundary.iter().map(|q| [q[0] * scale[0], q[1] * scale[1]]).collect();
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    for q in &p {
        for ((l, h), qd) in lo.iter_mut().zip(hi.iter_mut()).zip(q) {
            *l = l.min(*qd);
            *h = h.max(*qd);
        }
    }
    let extent = (hi[0] - lo[0]).max(hi[1] - lo[1]);
    if !(extent.is_finite() && extent > 0.0) {
        return (Vec::new(), counts);
    }
    // Values this close are one (a node on an iso-line edge carries projection rounding).
    let eps = extent * 1e-9;
    let segs: Vec<(usize, usize)> = loops
        .iter()
        .flat_map(|r| {
            let n = r.len();
            (0..n).map(move |k| (r.start + k, r.start + (k + 1) % n))
        })
        .collect();
    let inside = |q: [f64; 2]| {
        let mut odd = false;
        for &(a, b) in &segs {
            let (Some(a), Some(b)) = (p.get(a), p.get(b)) else { continue };
            if (a[1] > q[1]) != (b[1] > q[1]) && q[0] < a[0] + (q[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) {
                odd = !odd;
            }
        }
        odd
    };
    // Peaks and their motorcycles.
    let mut motos: Vec<Moto> = Vec::new();
    for r in loops {
        let n = r.len();
        if n < 3 {
            continue;
        }
        for k in 0..n {
            let (Some(&a), Some(&b), Some(&c)) = (p.get(r.start + (k + n - 1) % n), p.get(r.start + k), p.get(r.start + (k + 1) % n)) else {
                continue;
            };
            for d in 0..2 {
                let (before, after) = (comp(&a, d) - comp(&b, d), comp(&c, d) - comp(&b, d));
                let flat = |x: f64| x.abs() <= eps;
                // A (non-strict) minimum higher on one side, or maximum lower on one side.
                let min = (before > eps || flat(before)) && (after > eps || flat(after)) && !(flat(before) && flat(after));
                let max = (before < -eps || flat(before)) && (after < -eps || flat(after)) && !(flat(before) && flat(after));
                let sign = match (min, max) {
                    (true, false) => -1.0,
                    (false, true) => 1.0,
                    _ => continue,
                };
                // Concave: the face lies beyond the extremum.
                let mut probe = b;
                if let Some(x) = probe.get_mut(d) {
                    *x += sign * extent * 1e-6;
                }
                if !inside(probe) {
                    continue;
                }
                if motos.len() >= MAX_MOTORCYCLES {
                    return (Vec::new(), counts);
                }
                motos.push(Moto { o: b, d, sign, node: r.start + k, reach: f64::INFINITY, hit: (0, 0) });
            }
        }
    }
    if motos.is_empty() {
        return (Vec::new(), counts);
    }
    // Where each would reach the boundary. The index only narrows the segments to those whose
    // span along the other axis can contain the line; the exact test below decides, in segment
    // order, so the nearest hit and its tie-break are those of a full scan.
    let big = p.iter().flatten().fold(0.0_f64, |m, x| if x.abs() > m { x.abs() } else { m });
    let indexed = snap.is_finite() && p.iter().flatten().all(|x| x.is_finite()) && big <= INDEX_LIMIT;
    let seg_index = [SegIndex::build(&p, &segs, 0, indexed), SegIndex::build(&p, &segs, 1, indexed)];
    let all_segs: Vec<usize> = (0..segs.len()).collect();
    for m in &mut motos {
        let e = 1 - m.d;
        let list: &[usize] = match seg_index.get(e).and_then(|x| x.as_ref()) {
            Some(ix) => ix.buckets.get(ix.bucket(comp(&m.o, e))).map_or(&[], |v| v.as_slice()),
            None => &all_segs,
        };
        for &si in list {
            let Some(&(ia, ib)) = segs.get(si) else { continue };
            if ia == m.node || ib == m.node {
                continue;
            }
            let (Some(a), Some(b)) = (p.get(ia), p.get(ib)) else { continue };
            counts.seg_tests += 1;
            // The segment crosses the line other = o[e] at parameter s along d.
            let (ae, be, oe) = (comp(a, e), comp(b, e), comp(&m.o, e));
            let (ad, bd, od) = (comp(a, m.d), comp(b, m.d), comp(&m.o, m.d));
            let (lo_e, hi_e) = (ae.min(be), ae.max(be));
            if oe < lo_e || oe > hi_e {
                continue;
            }
            // A segment along the line itself is reached at its nearer end ahead.
            let ahead = |x: f64| (x - od) * m.sign;
            let t = if (be - ae).abs() <= eps {
                [ahead(ad), ahead(bd)].into_iter().filter(|t| *t > eps).fold(f64::INFINITY, f64::min)
            } else {
                ahead(ad + (oe - ae) / (be - ae) * (bd - ad))
            };
            if t > eps && t < m.reach {
                m.reach = t;
                m.hit = (ia, ib);
            }
        }
    }
    // Events in time order: (time, the motorcycle that stops, where, the one whose trace stops
    // it and when it passed there).
    struct Event {
        t: f64,
        who: usize,
        at: f64,
        cause: Option<(usize, f64)>,
        partner: Option<usize>,
    }
    let mut events: Vec<Event> = Vec::new();
    // The partners each motorcycle can have, in ascending order: the pairs whose lines could
    // cross or meet head-on. The tests below decide; a pair left out cannot pass them.
    let partners = pair_candidates(&motos, eps, snap, big, indexed, &mut counts.pairs_scanned);
    for (i, m) in motos.iter().enumerate() {
        if m.reach.is_finite() {
            events.push(Event { t: m.reach, who: i, at: m.reach, cause: None, partner: None });
        }
        for &j in partners.get(i).map_or(&[][..], |v| v.as_slice()) {
            let Some(n) = motos.get(j) else { continue };
            counts.pair_tests += 1;
            if m.d != n.d {
                // Crossing: m's line is other = m.o[1 - m.d]; n travels along n.d = 1 - m.d.
                let x_on_m = (comp(&n.o, m.d) - comp(&m.o, m.d)) * m.sign;
                let x_on_n = (comp(&m.o, n.d) - comp(&n.o, n.d)) * n.sign;
                if x_on_m > eps && x_on_m < m.reach && x_on_n > eps && x_on_n < n.reach {
                    // The later one stops on the earlier one's trace (a tie stops both).
                    if x_on_m >= x_on_n {
                        events.push(Event { t: x_on_m, who: i, at: x_on_m, cause: Some((j, x_on_n)), partner: None });
                    }
                    if x_on_n >= x_on_m {
                        events.push(Event { t: x_on_n, who: j, at: x_on_n, cause: Some((i, x_on_m)), partner: None });
                    }
                }
            } else if m.sign != n.sign && (comp(&m.o, 1 - m.d) - comp(&n.o, 1 - n.d)).abs() <= eps.max(snap) {
                // Head-on on one line: they meet halfway if each would get there.
                let gap = (comp(&n.o, m.d) - comp(&m.o, m.d)) * m.sign;
                let half = 0.5 * gap;
                if gap > eps && half < m.reach && half < n.reach {
                    events.push(Event { t: half, who: i, at: half, cause: None, partner: Some(j) });
                }
            }
        }
    }
    events.sort_by(|a, b| a.t.total_cmp(&b.t));
    let mut stop: Vec<Option<(f64, Stop)>> = vec![None; motos.len()];
    for ev in &events {
        if stop.get(ev.who).is_none_or(|s| s.is_some()) {
            continue;
        }
        if let Some((c, passed)) = ev.cause {
            // The trace is there only if its motorcycle got that far.
            if stop.get(c).copied().flatten().is_some_and(|(s, _)| s < passed) {
                continue;
            }
        }
        let how = match (ev.cause, ev.partner) {
            (Some((c, _)), _) => Stop::Trace(c),
            (None, Some(j)) => Stop::HeadOn(j),
            (None, None) => Stop::Boundary,
        };
        if let Some(j) = ev.partner {
            if stop.get(j).is_none_or(|s| s.is_some()) {
                continue;
            }
            if let Some(s) = stop.get_mut(j) {
                *s = Some((ev.at, Stop::HeadOn(ev.who)));
            }
        }
        if let Some(s) = stop.get_mut(ev.who) {
            *s = Some((ev.at, how));
        }
    }
    // Output indices of the motorcycles that stopped (all do: each reaches the boundary).
    let mut out_index = vec![usize::MAX; motos.len()];
    let mut k = 0;
    for (i, s) in stop.iter().enumerate() {
        if s.is_some() {
            if let Some(slot) = out_index.get_mut(i) {
                *slot = k;
            }
            k += 1;
        }
    }
    let uv = |q: [f64; 2]| [q[0] / scale[0], q[1] / scale[1]];
    let out: Vec<Trace> = motos
        .iter()
        .zip(&stop)
        .filter_map(|(m, s)| {
            let (len, how) = (*s)?;
            let (a, b) = (comp(&m.o, m.d), comp(&m.o, m.d) + m.sign * len);
            let (from, to) = (a.min(b) / comp(&scale, m.d), a.max(b) / comp(&scale, m.d));
            // The trace runs along d, so it lies on the iso-line of the other parameter.
            let axis = 1 - m.d;
            let mut endp = m.o;
            if let Some(x) = endp.get_mut(m.d) {
                *x = b;
            }
            let end = match how {
                Stop::Boundary => End::Boundary(m.hit.0, m.hit.1),
                Stop::Trace(c) => End::Trace(*out_index.get(c)?),
                Stop::HeadOn(j) => End::HeadOn(*out_index.get(j)?),
            };
            Some(Trace { axis, at: comp(&m.o, axis) / comp(&scale, axis), from, to, start: m.node, a: uv(m.o), b: uv(endp), end })
        })
        .collect();
    (out, counts)
}

/// Past this magnitude (or with a non-finite coordinate or snap) the prefilters step aside and
/// every segment and pair is tested, as before.
const INDEX_LIMIT: f64 = 1e150;

/// The work `traces` did: tests of a motorcycle against a segment or against another motorcycle,
/// and motorcycles looked at while narrowing the pairs.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(not(test), allow(dead_code))]
struct Counts {
    seg_tests: usize,
    pair_tests: usize,
    pairs_scanned: usize,
}

/// The boundary segments bucketed by the span they cover along one axis: a segment is in every
/// bucket from that of its low end to that of its high end, in segment order. The bucket of a
/// value is monotone in it, so a segment whose span holds the value is in the value's bucket.
struct SegIndex {
    lo: f64,
    width: f64,
    buckets: Vec<Vec<usize>>,
}

impl SegIndex {
    /// Most buckets, and most bucket entries per segment before the index is not worth it.
    const BUCKETS: usize = 1024;
    const FILL: usize = 16;

    fn build(p: &[[f64; 2]], segs: &[(usize, usize)], axis: usize, indexed: bool) -> Option<Self> {
        if !indexed {
            return None;
        }
        let spans: Vec<(usize, f64, f64)> = segs
            .iter()
            .enumerate()
            .filter_map(|(si, &(ia, ib))| {
                let (a, b) = (comp(p.get(ia)?, axis), comp(p.get(ib)?, axis));
                Some((si, a.min(b), a.max(b)))
            })
            .collect();
        let lo = spans.iter().fold(f64::INFINITY, |m, s| m.min(s.1));
        let hi = spans.iter().fold(f64::NEG_INFINITY, |m, s| m.max(s.2));
        let n = if spans.is_empty() { 1 } else { spans.len().min(Self::BUCKETS) };
        let width = (hi - lo) / n as f64;
        let mut ix = SegIndex { lo, width, buckets: vec![Vec::new(); n] };
        let mut entries = 0usize;
        for &(si, a, b) in &spans {
            let (first, last) = (ix.bucket(a), ix.bucket(b));
            entries += last.saturating_sub(first) + 1;
            if entries > Self::FILL * spans.len() + Self::BUCKETS {
                return None;
            }
            for bucket in ix.buckets.get_mut(first..=last)? {
                bucket.push(si);
            }
        }
        Some(ix)
    }

    fn bucket(&self, x: f64) -> usize {
        if self.width > 0.0 { (((x - self.lo) / self.width) as usize).min(self.buckets.len().saturating_sub(1)) } else { 0 }
    }
}

/// The positions in `keys` (sorted ascending) of the values in `[lo, hi]`.
fn keys_between(keys: &[f64], lo: f64, hi: f64) -> std::ops::Range<usize> {
    keys.partition_point(|&k| k < lo)..keys.partition_point(|&k| k <= hi)
}

/// Sorts motorcycle indices by `key`, ascending, and returns the keys in that order.
fn sort_by_key(motos: &[Moto], ids: &mut [usize], key: impl Fn(&Moto) -> f64) -> Vec<f64> {
    let at = |i: usize| motos.get(i).map_or(0.0, &key);
    ids.sort_by(|&a, &b| at(a).total_cmp(&at(b)));
    ids.iter().map(|&i| at(i)).collect()
}

/// For each motorcycle, in ascending order, the later ones it could cross or meet head-on:
/// those whose line lies, along its way, within its reach (and the other way round), or on
/// its own line within the head-on tolerance, each widened past the rounding of the tests.
/// Every pair is a candidate when `indexed` is false.
fn pair_candidates(motos: &[Moto], eps: f64, snap: f64, big: f64, indexed: bool, scanned: &mut usize) -> Vec<Vec<usize>> {
    let n = motos.len();
    if !indexed {
        *scanned += n * n.saturating_sub(1) / 2;
        return (0..n).map(|i| (i + 1..n).collect()).collect();
    }
    let slack = 1e-12 * big;
    let (cross, head) = (4.0 * eps + slack, 2.0 * eps.max(snap) + slack);
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut add = |a: usize, b: usize| {
        if let Some(v) = out.get_mut(a.min(b)) {
            v.push(a.max(b));
        }
    };
    // The span a motorcycle's trace can cover along its way, widened.
    let span = |m: &Moto, w: f64| {
        let o = comp(&m.o, m.d);
        let far = o + m.sign * m.reach;
        (o.min(far) - w, o.max(far) + w)
    };
    // Crossings: a travelling along u meets b travelling along v where b's u lies in a's span
    // and a's v in b's span.
    let mut vs: Vec<usize> = (0..n).filter(|&i| motos.get(i).is_some_and(|m| m.d == 1)).collect();
    let v_keys = sort_by_key(motos, &mut vs, |m| comp(&m.o, 0));
    for (i, a) in motos.iter().enumerate().filter(|(_, m)| m.d == 0) {
        let (lo, hi) = span(a, cross);
        let range = keys_between(&v_keys, lo, hi);
        *scanned += range.len();
        for &j in vs.get(range).unwrap_or(&[]) {
            let Some(b) = motos.get(j) else { continue };
            let (blo, bhi) = span(b, cross);
            if comp(&a.o, 1) >= blo && comp(&a.o, 1) <= bhi {
                add(i, j);
            }
        }
    }
    // Head-on: the same direction, lines within the tolerance of each other.
    for d in 0..2 {
        let mut ids: Vec<usize> = (0..n).filter(|&i| motos.get(i).is_some_and(|m| m.d == d)).collect();
        let keys = sort_by_key(motos, &mut ids, |m| comp(&m.o, 1 - m.d));
        for (i, m) in motos.iter().enumerate().filter(|(_, m)| m.d == d) {
            let at = comp(&m.o, 1 - d);
            let range = keys_between(&keys, at - head, at + head);
            *scanned += range.len();
            for &j in ids.get(range).unwrap_or(&[]) {
                if j > i {
                    add(i, j);
                }
            }
        }
    }
    for v in &mut out {
        v.sort_unstable();
        v.dedup();
    }
    out
}

#[derive(Clone, Copy, Debug)]
enum Stop {
    Boundary,
    Trace(usize),
    HeadOn(usize),
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore::math::det;

    fn circle(c: [f64; 2], r: f64, n: usize, ccw: bool) -> Vec<[f64; 2]> {
        (0..n)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / n as f64 * if ccw { 1.0 } else { -1.0 };
                [c[0] + r * det::cos(a), c[1] + r * det::sin(a)]
            })
            .collect()
    }

    #[test]
    fn a_convex_face_has_no_traces() {
        let b = circle([0.0, 0.0], 1.0, 32, true);
        assert!(traces(&b, &[std::ops::Range { start: 0, end: 32 }], [1.0, 1.0], 0.0).is_empty());
        let sq = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        assert!(traces(&sq, &[std::ops::Range { start: 0, end: 4 }], [1.0, 1.0], 0.0).is_empty());
    }

    /// A centred round hole: its four extremes are concave peaks, and each motorcycle runs
    /// straight to the outer square (none meets another).
    #[test]
    fn a_hole_sends_four_traces_to_the_outside() {
        let mut b = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        b.extend(circle([2.0, 2.0], 1.0, 32, false));
        let t = traces(&b, &[0..4, 4..36], [1.0, 1.0], 0.0);
        assert_eq!(t.len(), 4, "{t:?}");
        let on = |axis: usize, at: f64, from: f64, to: f64| {
            t.iter().any(|x| x.axis == axis && (x.at - at).abs() < 1e-12 && (x.from - from).abs() < 1e-9 && (x.to - to).abs() < 1e-9)
        };
        assert!(on(1, 2.0, 0.0, 1.0), "left: v = 2 from u = 0 to the hole");
        assert!(on(1, 2.0, 3.0, 4.0), "right");
        assert!(on(0, 2.0, 0.0, 1.0), "below");
        assert!(on(0, 2.0, 3.0, 4.0), "above");
    }

    /// An L: the reflex corner is a concave peak in both u and v, and its two motorcycles
    /// cut the L into three rectangles.
    #[test]
    fn an_l_is_cut_at_its_reflex_corner() {
        let b = [[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
        let t = traces(&b, &[std::ops::Range { start: 0, end: 6 }], [1.0, 1.0], 0.0);
        assert_eq!(t.len(), 2, "{t:?}");
        let has = |axis: usize| {
            t.iter().any(|x| x.axis == axis && x.at == 1.0 && x.from == 0.0 && x.to == 1.0 && x.start == 3 && matches!(x.end, End::Boundary(..)))
        };
        assert!(has(0) && has(1), "{t:?}");
    }

    /// Two holes side by side: the inner motorcycles meet head-on halfway, and a later
    /// motorcycle stops on an earlier one's trace (no crossings).
    #[test]
    fn traces_meet_head_on_and_never_cross() {
        let mut b = vec![[0.0, 0.0], [8.0, 0.0], [8.0, 4.0], [0.0, 4.0]];
        b.extend(circle([2.0, 2.0], 1.0, 32, false));
        b.extend(circle([6.0, 2.5], 1.0, 32, false));
        let t = traces(&b, &[0..4, 4..36, 36..68], [1.0, 1.0], 0.0);
        // Hole 1's right extreme (3, 2) and hole 2's left extreme (5, 2.5) are on different
        // lines; each runs on until it meets the other hole or a trace.
        for (i, a) in t.iter().enumerate() {
            for c in t.iter().skip(i + 1) {
                if a.axis != c.axis {
                    // a on axis line a.at; c crosses it if c.at is strictly within a's span
                    // and a.at strictly within c's.
                    let cross = c.at > a.from + 1e-9 && c.at < a.to - 1e-9 && a.at > c.from + 1e-9 && a.at < c.to - 1e-9;
                    assert!(!cross, "{a:?} crosses {c:?}");
                }
            }
        }
        // Same-line pair: two holes at the same height meet halfway.
        let mut b = vec![[0.0, 0.0], [8.0, 0.0], [8.0, 4.0], [0.0, 4.0]];
        b.extend(circle([2.0, 2.0], 1.0, 32, false));
        b.extend(circle([6.0, 2.0], 1.0, 32, false));
        let t = traces(&b, &[0..4, 4..36, 36..68], [1.0, 1.0], 0.0);
        assert!(t.iter().any(|x| x.axis == 1 && (x.at - 2.0).abs() < 1e-12 && (x.from - 3.0).abs() < 1e-9 && (x.to - 4.0).abs() < 1e-9), "{t:?}");
        assert!(t.iter().any(|x| x.axis == 1 && (x.at - 2.0).abs() < 1e-12 && (x.from - 4.0).abs() < 1e-9 && (x.to - 5.0).abs() < 1e-9), "{t:?}");
        // Those two ended head-on with each other.
        let i = t.iter().position(|x| x.axis == 1 && (x.from - 3.0).abs() < 1e-9).unwrap_or(usize::MAX);
        let j = t.iter().position(|x| x.axis == 1 && (x.from - 4.0).abs() < 1e-9).unwrap_or(usize::MAX);
        assert_eq!(t.get(i).map(|x| x.end), Some(End::HeadOn(j)), "{t:?}");
        assert_eq!(t.get(j).map(|x| x.end), Some(End::HeadOn(i)), "{t:?}");
    }

    // ---- Parity with the reference (pre-index) implementation, and the work saved ----

    /// A small deterministic generator (fixed seeds, no clock).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
        fn unit(&mut self) -> f64 {
            self.next() as f64 / (1u64 << 31) as f64
        }
    }

    /// A scene: boundary points and loop ranges.
    type Scene = (Vec<[f64; 2]>, Vec<std::ops::Range<usize>>);

    /// An outer rectangle and holes added by `holes` (centre, radius index, kind).
    fn scene(w: f64, h: f64, holes: &[([f64; 2], f64, usize)]) -> Scene {
        let mut b = vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        let mut loops: Vec<std::ops::Range<usize>> = std::iter::once(0..4).collect();
        for &(c, r, kind) in holes {
            let start = b.len();
            let pts: Vec<[f64; 2]> = match kind {
                0 => circle(c, r, 16, false),
                1 => vec![[c[0], c[1] - r], [c[0] - r, c[1]], [c[0], c[1] + r], [c[0] + r, c[1]]],
                2 => vec![[c[0] - r, c[1] - r], [c[0] - r, c[1] + r], [c[0] + r, c[1] + r], [c[0] + r, c[1] - r]],
                _ => circle(c, r, 7, true),
            };
            b.extend(pts);
            loops.push(start..b.len());
        }
        (b, loops)
    }

    /// Both implementations on one input: the traces must be equal to the last bit, and the
    /// reference's work is returned with the new one's.
    fn same(sc: &Scene, scale: [f64; 2], snap: f64) -> (reference::Counts, Counts) {
        let (old, c_old) = reference::traces_ref(&sc.0, &sc.1, scale, snap);
        let (new, c_new) = traces_counted(&sc.0, &sc.1, scale, snap);
        assert_eq!(format!("{old:?}"), format!("{new:?}"), "scale {scale:?} snap {snap}");
        (c_old, c_new)
    }

    #[test]
    fn random_scenes_match_the_reference() {
        let mut g = Lcg(0x5eed_27319);
        let mut with_traces = 0;
        for _ in 0..400 {
            let (w, h) = (6.0 + g.below(12) as f64, 6.0 + g.below(12) as f64);
            let count = 1 + g.below(14) as usize;
            let snapped = g.below(2) == 0;
            let holes: Vec<_> = (0..count)
                .map(|_| {
                    // Centres on a coarse lattice (exact ties) or anywhere.
                    let c = if snapped {
                        [1.0 + g.below(w as u64 - 2) as f64, 1.0 + g.below(h as u64 - 2) as f64]
                    } else {
                        [1.0 + g.unit() * (w - 2.0), 1.0 + g.unit() * (h - 2.0)]
                    };
                    (c, 0.25 + 0.25 * g.below(3) as f64, g.below(4) as usize)
                })
                .collect();
            let sc = scene(w, h, &holes);
            for scale in [[1.0, 1.0], [2.0, 0.5], [1.0, 3.0]] {
                for snap in [0.0, 0.01, 0.25, 1.0, 100.0] {
                    let (_, n) = same(&sc, scale, snap);
                    with_traces += usize::from(n.pair_tests > 0);
                }
            }
        }
        assert!(with_traces > 500, "{with_traces}");
    }

    #[test]
    fn the_head_on_tolerance_is_inclusive_and_matches() {
        // Two diamonds facing each other, their extremes `dy` apart; the tolerance is exactly dy,
        // a hair under it, and a hair over it (binary fractions: the differences are exact).
        for dy in [0.0, 0.25, 0.5] {
            let sc = scene(10.0, 6.0, &[([2.5, 3.0], 1.0, 1), ([7.5, 3.0 + dy], 1.0, 1)]);
            for snap in [dy, dy - 1e-12, dy + 1e-12, dy * 0.5, 0.0] {
                same(&sc, [1.0, 1.0], snap);
            }
        }
    }

    #[test]
    fn duplicates_degenerates_and_non_finite_input_match() {
        let dup = scene(8.0, 8.0, &[([4.0, 4.0], 1.0, 0), ([4.0, 4.0], 1.0, 0), ([4.0, 4.0], 1.0, 1)]);
        same(&dup, [1.0, 1.0], 0.0);
        same(&dup, [1.0, 1.0], 0.5);
        // A loop of two points, one of a single point, a repeated vertex.
        let mut sc = scene(8.0, 8.0, &[([4.0, 4.0], 1.0, 1)]);
        sc.0.extend([[1.0, 1.0], [2.0, 1.0]]);
        sc.1.push(8..10);
        sc.0.push([1.0, 1.0]);
        sc.1.push(10..11);
        same(&sc, [1.0, 1.0], 0.1);
        let mut rep = scene(8.0, 8.0, &[([4.0, 4.0], 1.0, 1)]);
        rep.0.insert(5, [3.0, 4.0]);
        rep.1 = vec![0..4, 4..9];
        same(&rep, [1.0, 1.0], 0.1);
        // Non-finite and huge coordinates, scale and snap.
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, -1e300] {
            let mut sc = scene(8.0, 8.0, &[([2.0, 2.0], 1.0, 1), ([6.0, 2.0], 1.0, 1), ([4.0, 6.0], 1.0, 0)]);
            sc.0[5] = [bad, 2.0];
            same(&sc, [1.0, 1.0], 0.1);
            let mut sc = scene(8.0, 8.0, &[([2.0, 2.0], 1.0, 1), ([6.0, 2.0], 1.0, 1)]);
            sc.0[6][1] = bad;
            same(&sc, [1.0, 1.0], 0.1);
            let sc = scene(8.0, 8.0, &[([2.0, 2.0], 1.0, 1), ([6.0, 2.0], 1.0, 1)]);
            same(&sc, [1.0, 1.0], bad);
            same(&sc, [bad, 1.0], 0.1);
        }
        let big = scene(8e300, 8e300, &[([2e300, 2e300], 1e300, 1), ([6e300, 2e300], 1e300, 1)]);
        same(&big, [1.0, 1.0], 1e299);
        // A huge offset with a small extent (rounding larger than the equality threshold).
        let off: Scene = {
            let sc = scene(8.0, 8.0, &[([2.0, 2.0], 1.0, 1), ([6.0, 2.0], 1.0, 1), ([4.0, 5.0], 1.0, 0)]);
            (sc.0.iter().map(|q| [q[0] + 1e9, q[1] + 1e9]).collect(), sc.1)
        };
        same(&off, [1.0, 1.0], 0.1);
    }

    #[test]
    fn the_motorcycle_ceiling_is_kept() {
        let holes = |n: usize| -> Vec<_> { (0..n).map(|k| ([2.0 + 3.0 * (k % 12) as f64, 2.0 + 3.0 * (k / 12) as f64], 1.0, 1)).collect() };
        // 128 diamonds make 512 motorcycles (kept), 129 make 516 (nothing).
        let at = scene(40.0, 40.0, &holes(128));
        let over = scene(40.0, 40.0, &holes(129));
        same(&at, [1.0, 1.0], 0.0);
        same(&over, [1.0, 1.0], 0.0);
        assert!(!traces(&at.0, &at.1, [1.0, 1.0], 0.0).is_empty());
        assert!(traces(&over.0, &over.1, [1.0, 1.0], 0.0).is_empty());
    }

    /// A jittered grid of round holes, as a perforated face has.
    fn perforated(cols: usize, rows: usize) -> Scene {
        let mut g = Lcg(27319);
        let holes: Vec<_> = (0..cols * rows)
            .map(|k| ([2.0 + 3.0 * (k % cols) as f64 + 0.4 * g.unit(), 2.0 + 3.0 * (k / cols) as f64 + 0.4 * g.unit()], 0.6 + 0.2 * g.unit(), 0))
            .collect();
        scene(3.0 * cols as f64 + 1.0, 3.0 * rows as f64 + 1.0, &holes)
    }

    #[test]
    fn a_perforated_face_does_far_less_work_for_the_same_traces() {
        let sc = perforated(10, 10);
        let (old, new) = same(&sc, [1.0, 1.0], 0.1);
        assert!(old.seg_tests > 100_000 && old.pair_tests > 70_000, "{} {}", old.seg_tests, old.pair_tests);
        assert!(new.seg_tests * 20 < old.seg_tests, "segments {} vs {}", new.seg_tests, old.seg_tests);
        assert!(new.pair_tests * 10 < old.pair_tests, "pairs {} vs {}", new.pair_tests, old.pair_tests);
    }

    /// `cargo test --profile goldens -p solidcore-tess --lib motorcycle -- --ignored --nocapture`
    #[test]
    #[ignore = "prints the work counts before and after"]
    fn bench_motorcycle_work_counts() {
        for (cols, rows) in [(6, 6), (10, 10), (11, 11)] {
            let sc = perforated(cols, rows);
            let (old, new) = same(&sc, [1.0, 1.0], 0.1);
            println!(
                "{cols}x{rows} holes: segment tests {} -> {}, pair tests {} -> {} (pairs looked at while narrowing: {})",
                old.seg_tests, new.seg_tests, old.pair_tests, new.pair_tests, new.pairs_scanned
            );
        }
    }
}
