//! Where a drawn dimension's line stops short of the curves it crosses or runs along (#25124):
//! the parts of a polyline that keep a gap clear of a set of other polylines. Display maths on
//! plain `[x, y]` points (screen points in the sketch view), no units.

use solidcraft_math::SliceSort as _;
/// A point `[x, y]`.
type P = [f64; 2];

/// `line` split into the runs that keep at least `gap` clear of every segment of `curves`, in
/// order; a run shorter than half a unit is dropped. The points within `gap` of a segment form a
/// convex capsule, so each capsule covers one span of each segment of `line`.
pub fn clear_runs(curves: &[Vec<P>], line: &[P], gap: f64) -> Vec<Vec<P>> {
    let segs: Vec<(P, P)> = curves.iter().flat_map(|c| c.windows(2).filter_map(|w| if let [a, b] = w { Some((*a, *b)) } else { None })).collect();
    let mut runs: Vec<Vec<P>> = Vec::new();
    let mut open = false;
    for w in line.windows(2) {
        let [a, b] = w else { continue };
        let spans = clear_spans(&segs, *a, *b, gap);
        if spans.is_empty() {
            open = false;
        }
        for (s, e) in spans {
            let (p, q) = (lerp(*a, *b, s), lerp(*a, *b, e));
            if dist(p, q) < 0.5 {
                open = false;
                continue;
            }
            match runs.last_mut() {
                // A span that starts where the last run ended carries it on.
                Some(run) if open && s <= 0.0 && run.last().is_some_and(|l| dist(*l, p) < 1e-6) => run.push(q),
                _ => runs.push(vec![p, q]),
            }
            open = e >= 1.0;
        }
    }
    runs
}

/// The parts of `a`–`b` (as fractions of it, in order) that keep `gap` clear of every segment.
fn clear_spans(segs: &[(P, P)], a: P, b: P, gap: f64) -> Vec<(f64, f64)> {
    let (lo, hi) = (pt(a[0].min(b[0]) - gap, a[1].min(b[1]) - gap), pt(a[0].max(b[0]) + gap, a[1].max(b[1]) + gap));
    let near = |c: &P, d: &P| c[0].max(d[0]) >= lo[0] && c[0].min(d[0]) <= hi[0] && c[1].max(d[1]) >= lo[1] && c[1].min(d[1]) <= hi[1];
    let mut covered: Vec<(f64, f64)> = segs.iter().filter(|(c, d)| near(c, d)).filter_map(|(c, d)| near_span(a, b, *c, *d, gap)).collect();
    covered.sort_by_erased(|x, y| x.0.total_cmp(&y.0));
    let mut spans = Vec::new();
    let mut from = 0.0f64;
    for (s, e) in covered {
        if s > from {
            spans.push((from, s.min(1.0)));
        }
        from = from.max(e);
        if from >= 1.0 {
            break;
        }
    }
    if from < 1.0 {
        spans.push((from, 1.0));
    }
    spans
}

/// The fractions of `a`–`b` within `r` of `c`–`d`, clamped to [0, 1]: the union of where the line
/// crosses the band along `c`–`d` and the two end discs (one span, the capsule being convex).
fn near_span(a: P, b: P, c: P, d: P, r: f64) -> Option<(f64, f64)> {
    let u = sub(b, a);
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut take = |(s, e): (f64, f64)| {
        if s <= e {
            lo = lo.min(s);
            hi = hi.max(e);
        }
    };
    for centre in [c, d] {
        if let Some(span) = disc_span(a, u, centre, r) {
            take(span);
        }
    }
    let v = sub(d, c);
    let len = dot(v, v).sqrt();
    if len > 1e-9 {
        let along = pt(v[0] / len, v[1] / len);
        let across = pt(-along[1], along[0]);
        let w = sub(a, c);
        // Along the segment 0 ≤ (p − c)·along ≤ len, across it |(p − c)·across| ≤ r.
        if let (Some((s0, e0)), Some((s1, e1))) = (slab(w, u, along, 0.0, len), slab(w, u, across, -r, r)) {
            take((s0.max(s1), e0.min(e1)));
        }
    }
    let (s, e) = (lo.max(0.0), hi.min(1.0));
    (s < e).then_some((s, e))
}

/// Where `a + t·u` lies within `r` of `centre`.
fn disc_span(a: P, u: P, centre: P, r: f64) -> Option<(f64, f64)> {
    let w = sub(a, centre);
    let qa = dot(u, u);
    if qa < 1e-18 {
        return (dot(w, w) <= r * r).then_some((f64::NEG_INFINITY, f64::INFINITY));
    }
    let qb = 2.0 * dot(u, w);
    let disc = qb * qb - 4.0 * qa * (dot(w, w) - r * r);
    if disc.is_nan() || disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    Some(((-qb - root) / (2.0 * qa), (-qb + root) / (2.0 * qa)))
}

/// Where `lo ≤ (w + t·u)·n ≤ hi`.
fn slab(w: P, u: P, n: P, lo: f64, hi: f64) -> Option<(f64, f64)> {
    let (k, at) = (dot(u, n), dot(w, n));
    if k.abs() < 1e-12 {
        return (lo <= at && at <= hi).then_some((f64::NEG_INFINITY, f64::INFINITY));
    }
    let (s, e) = ((lo - at) / k, (hi - at) / k);
    Some((s.min(e), s.max(e)))
}

fn pt(x: f64, y: f64) -> P {
    [x, y]
}

fn sub(a: P, b: P) -> P {
    pt(a[0] - b[0], a[1] - b[1])
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn dist(a: P, b: P) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

fn lerp(a: P, b: P, t: f64) -> P {
    pt(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)
}

#[cfg(test)]
#[path = "dimension_gap_tests.rs"]
mod tests;
