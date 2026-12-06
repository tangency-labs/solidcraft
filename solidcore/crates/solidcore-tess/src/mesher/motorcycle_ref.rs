//! The reference (pre-index) motorcycle graph, kept verbatim for the parity tests of
//! `motorcycle.rs`, with only counters added: every `(motorcycle, segment)` and every
//! `(motorcycle, motorcycle)` pair is tested.

use super::{End, Trace};
use crate::mesher::comp;

pub(super) const MAX_MOTORCYCLES: usize = 512;

pub(super) struct Counts {
    pub seg_tests: usize,
    pub pair_tests: usize,
}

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

pub(super) fn traces_ref(boundary: &[[f64; 2]], loops: &[std::ops::Range<usize>], scale: [f64; 2], snap: f64) -> (Vec<Trace>, Counts) {
    let mut counts = Counts { seg_tests: 0, pair_tests: 0 };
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
    // Where each would reach the boundary.
    for m in &mut motos {
        let e = 1 - m.d;
        for &(ia, ib) in &segs {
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
    for (i, m) in motos.iter().enumerate() {
        if m.reach.is_finite() {
            events.push(Event { t: m.reach, who: i, at: m.reach, cause: None, partner: None });
        }
        for (j, n) in motos.iter().enumerate().skip(i + 1) {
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

#[derive(Clone, Copy, Debug)]
enum Stop {
    Boundary,
    Trace(usize),
    HeadOn(usize),
}
