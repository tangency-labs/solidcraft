//! Circles and arcs for the view drawing. The drawing's curved edges come from a tessellation, so
//! a round hole arrives as a ring of short straight lines. A machining program or a CAD program
//! can't pick that as a circle. This finds the chains of visible lines that are a tessellated
//! circle or arc and writes them as `CIRCLE` and `ARC` entities; every other line stays a line. A
//! chain that is neither as a whole is read run by run, so a rounded corner between two straight
//! edges is an `ARC` too.

use cad_geom::det::DetMath;
use std::collections::{BTreeMap, HashMap};

use solidcraft_geom::prelude::*;
use solidcraft_io::DxfShape;
use solidcraft_kernel::affine::segment_distance;
use solidcraft_kernel::api::record::{Seg2, Vec2};

/// A closed ring needs this many segments to count as a circle, an open run this many to count as
/// an arc. A hexagon or an octagon has every corner on a circle too; the chord check below turns
/// them away, and these minimums keep a few lines from being read as a curve by chance.
const MIN_CLOSED: usize = 8;
const MIN_OPEN: usize = 4;

/// The visible lines `segments` as shapes, with the tessellated circles and arcs among them as
/// `CIRCLE` and `ARC`. `tolerance` is the chord tolerance the drawing was made with: a chain is a
/// curve only when its chords sag from the circle by no more than about that much.
pub(super) fn recognise(mut segments: Vec<(Vec2, Vec2)>, tolerance: f64) -> Vec<DxfShape> {
    let extent = segments.iter().flat_map(|(a, b)| [a, b]).fold(1.0_f64, |s, p| s.max(p.x.abs()).max(p.y.abs()));
    // The two faces of a hole project to rings a hair apart; points that close are one point.
    snap(&mut segments, (tolerance * 1e-2).max(extent * 1e-9));
    let eps = extent * 1e-8;
    let key = |p: Vec2| [(p.x / eps).round() as i64, (p.y / eps).round() as i64];

    // The same segment twice (the rim of a hole seen on both of its faces) must not make a
    // junction of every point of the ring.
    let mut seen = std::collections::BTreeSet::new();
    segments.retain(|(a, b)| {
        let (ka, kb) = (key(*a), key(*b));
        ka != kb && seen.insert(if ka <= kb { (ka, kb) } else { (kb, ka) })
    });

    let mut nodes: BTreeMap<[i64; 2], Vec<usize>> = BTreeMap::new();
    for (i, (a, b)) in segments.iter().enumerate() {
        nodes.entry(key(*a)).or_default().push(i);
        nodes.entry(key(*b)).or_default().push(i);
    }

    let mut used = vec![false; segments.len()];
    let mut out = Vec::new();
    for start in 0..segments.len() {
        if used.get(start).copied().unwrap_or(true) {
            continue;
        }
        let chain = chain_from(start, &segments, &nodes, &mut used, &key);
        match fit(&chain.points, chain.closed, tolerance) {
            Some(shape) => out.push(shape),
            None => runs(chain, tolerance, &mut out),
        }
    }
    out
}

/// A chain that is no circle or arc as a whole, in its parts: each run of it that is an arc as an
/// `ARC`, every other segment a line. An outline of straight edges and rounded corners is one
/// chain, so its arcs are found run by run (#29064).
fn runs(mut chain: Chain, tolerance: f64, out: &mut Vec<DxfShape>) {
    // A closed chain may begin in the middle of an arc. It is turned to begin where its first arc
    // ends, a point no arc runs through, so no arc is cut in two at the seam. The first arc is
    // looked for round the seam too (the points twice over): the chain may begin inside its only one.
    if chain.closed {
        chain.points.pop();
        let around = chain.points.len();
        let twice: Vec<Vec2> = chain.points.iter().chain(chain.points.iter()).copied().collect();
        if let Some((_, end)) =
            (0..around).find_map(|from| arc_from(twice.get(..=(from + around).min(twice.len().saturating_sub(1)))?, from, tolerance))
        {
            chain.points.rotate_left(end % around.max(1));
        }
        if let Some(first) = chain.points.first().copied() {
            chain.points.push(first);
        }
    }
    let mut from = 0;
    while from + 1 < chain.points.len() {
        match arc_from(&chain.points, from, tolerance) {
            Some((shape, end)) => {
                out.push(shape);
                from = end;
            }
            None => {
                if let (Some(a), Some(b)) = (chain.points.get(from), chain.points.get(from + 1)) {
                    out.push(DxfShape::Line(*a, *b));
                }
                from += 1;
            }
        }
    }
}

/// The longest arc that begins at point `from` of `points`, with the index of its last point. A
/// run that is an arc stays one when it is cut short, so the end is found by doubling the run's
/// length and then halving the gap, not by trying every length. A short piece of a wide arc is
/// nearly straight, so the search takes straight runs too; the arc it ends with must not be one,
/// and must fit in the file.
fn arc_from(points: &[Vec2], from: usize, tolerance: f64) -> Option<(DxfShape, usize)> {
    let arc_to = |end: usize| points.get(from..=end).and_then(|run| circle(run, false, tolerance));
    let last = points.len().checked_sub(1)?;
    // `good` is the longest run known to be an arc, `bad` the shortest known not to be one.
    let mut good = from + MIN_OPEN;
    let mut found = arc_to(good)?;
    let mut bad = last + 1;
    while good < last {
        let next = (from + 2 * (good - from)).min(last);
        match arc_to(next) {
            Some(longer) => (found, good) = (longer, next),
            None => {
                bad = next;
                break;
            }
        }
    }
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        match arc_to(middle) {
            Some(longer) => (found, good) = (longer, middle),
            None => bad = middle,
        }
    }
    let run = points.get(from..=good)?;
    (fits_the_file(&found) && !straight(run, &found, tolerance)).then_some((found, good))
}

/// Moves every point to the first point seen within `reach` of it, so near-coincident points of the
/// drawing become exactly equal.
pub(in crate::cmd) fn snap(segments: &mut [(Vec2, Vec2)], reach: f64) {
    let mut reps: Vec<Vec2> = Vec::new();
    let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut at = |p: Vec2| -> Vec2 {
        let (cx, cy) = ((p.x / reach).floor() as i64, (p.y / reach).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for i in cells.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    if let Some(r) = reps.get(*i)
                        && (*r - p).len() <= reach
                    {
                        return *r;
                    }
                }
            }
        }
        reps.push(p);
        cells.entry((cx, cy)).or_default().push(reps.len() - 1);
        p
    };
    for (a, b) in segments.iter_mut() {
        *a = at(*a);
        *b = at(*b);
    }
}

struct Chain {
    points: Vec<Vec2>,
    closed: bool,
}

/// The run of segments through `start`, continued while a point joins exactly two segments.
fn chain_from(
    start: usize,
    segments: &[(Vec2, Vec2)],
    nodes: &BTreeMap<[i64; 2], Vec<usize>>,
    used: &mut [bool],
    key: &impl Fn(Vec2) -> [i64; 2],
) -> Chain {
    if let Some(u) = used.get_mut(start) {
        *u = true;
    }
    let Some((a, b)) = segments.get(start).copied() else { return Chain { points: Vec::new(), closed: false } };
    let mut points = vec![a, b];
    let mut closed = false;
    for pass in 0..2 {
        while let Some(end) = points.last().copied() {
            let Some(joined) = nodes.get(&key(end)).filter(|n| n.len() == 2) else { break };
            let Some(next) = joined.iter().copied().find(|i| used.get(*i) == Some(&false)) else {
                // Both segments are used: the chain came back to where it began.
                closed = pass == 0 && points.len() > 2 && points.first().is_some_and(|f| key(*f) == key(end));
                break;
            };
            let Some((p, q)) = segments.get(next).copied() else { break };
            if let Some(u) = used.get_mut(next) {
                *u = true;
            }
            points.push(if key(p) == key(end) { q } else { p });
        }
        if closed {
            break;
        }
        points.reverse();
    }
    if !closed && points.len() > 2 && matches!((points.first(), points.last()), (Some(f), Some(l)) if key(*f) == key(*l)) {
        closed = true;
    }
    Chain { points, closed }
}

/// The circle or arc a chain of points is a tessellation of, or `None`. An open chain that is
/// straight within the fit's slack stays lines: an almost straight edge fits a circle of any size,
/// and as an arc its centre can lie past what a DXF file holds (#30869). So can a gentle curve
/// that sags more than the slack, so a circle the file can't hold stays lines too.
pub(super) fn fit(points: &[Vec2], closed: bool, tolerance: f64) -> Option<DxfShape> {
    circle(points, closed, tolerance).filter(|shape| fits_the_file(shape) && (closed || !straight(points, shape, tolerance)))
}

/// The largest length a DXF file holds: `solidcraft_io`'s writer refuses any coordinate, radius or
/// extent past it, and with it the whole file.
const MAX_DXF_LENGTH: f64 = 9_000_000.0;

/// Whether the DXF writer can hold `shape`. It writes an arc's centre and radius, so each must be
/// within the file's range: a 2 m edge that bows 0.05 mm is an arc of a 10 km circle, whose radius
/// it refuses. The arc itself runs within about the tolerance of the drawing's own points. A circle
/// it bounds by its whole extent, so that must be within range too.
fn fits_the_file(shape: &DxfShape) -> bool {
    let within = |value: f64| value.abs() <= MAX_DXF_LENGTH;
    match shape {
        DxfShape::Arc { c, r, .. } => within(c.x) && within(c.y) && within(*r),
        DxfShape::Circle { c, r } => within(c.x.abs() + r) && within(c.y.abs() + r),
        _ => true,
    }
}

/// How far a point may lie off a fitted circle of radius `r` and still be on it.
fn slack(r: f64, tolerance: f64) -> f64 {
    (1e-4 * r + 1e-6).min(tolerance)
}

/// Whether every one of `points` lies within the slack of `arc`'s radius of the straight segment
/// from the first to the last.
fn straight(points: &[Vec2], arc: &DxfShape, tolerance: f64) -> bool {
    let (DxfShape::Arc { r, .. }, Some(first), Some(last)) = (arc, points.first(), points.last()) else { return false };
    let (chord, slack) = (Seg2::Line { a: *first, b: *last }, slack(*r, tolerance));
    points.iter().all(|p| segment_distance(&chord, *p).is_some_and(|d| d <= slack))
}

/// The circle or arc through a chain of points, straight or not, or `None`.
fn circle(points: &[Vec2], closed: bool, tolerance: f64) -> Option<DxfShape> {
    let segments = points.len().saturating_sub(1);
    if segments < if closed { MIN_CLOSED } else { MIN_OPEN } {
        return None;
    }
    // A closed ring repeats its first point at the end; the fit takes each point once.
    let pts: &[Vec2] = if closed { points.get(..segments)? } else { points };
    let n = pts.len() as f64;
    let (mx, my) = (pts.iter().map(|p| p.x).sum::<f64>() / n, pts.iter().map(|p| p.y).sum::<f64>() / n);
    let (mut suu, mut suv, mut svv, mut suuu, mut svvv, mut suvv, mut svuu) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in pts {
        let (u, v) = (p.x - mx, p.y - my);
        suu += u * u;
        suv += u * v;
        svv += v * v;
        suuu += u * u * u;
        svvv += v * v * v;
        suvv += u * v * v;
        svuu += v * u * u;
    }
    let det = suu * svv - suv * suv;
    if det.abs() < 1e-12 * (suu * svv).abs().max(1e-300) {
        return None; // a straight run
    }
    let (b1, b2) = (0.5 * (suuu + suvv), 0.5 * (svvv + svuu));
    let (uc, vc) = ((b1 * svv - b2 * suv) / det, (suu * b2 - suv * b1) / det);
    let r = (uc * uc + vc * vc + (suu + svv) / n).sqrt();
    let c = Vec2::new(mx + uc, my + vc);
    if !r.is_finite() || r <= 0.0 {
        return None;
    }
    // Every point sits on the circle.
    let slack = slack(r, tolerance);
    if pts.iter().any(|p| ((*p - c).len() - r).abs() > slack) {
        return None;
    }
    // Consecutive points go the same way round, and each chord sags from the circle by no more than
    // the drawing's own chord tolerance (twice it, for rounding): a polygon's sides sag far more.
    let angle = |p: Vec2| (p.y - c.y).det_atan2(p.x - c.x);
    let mut sweep = 0.0;
    let mut direction = 0.0_f64;
    for w in points.windows(2) {
        let (a, b) = (*w.first()?, *w.get(1)?);
        let mut d = angle(b) - angle(a);
        while d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        }
        while d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        }
        if d == 0.0 || (direction != 0.0 && d.signum() != direction) {
            return None;
        }
        direction = d.signum();
        let half_chord = (a.dist(b) / 2.0).min(r);
        if r - (r * r - half_chord * half_chord).sqrt() > 2.0 * tolerance {
            return None;
        }
        sweep += d;
    }
    if closed {
        return ((sweep.abs() - std::f64::consts::TAU).abs() < 1e-6).then_some(DxfShape::Circle { c, r });
    }
    if sweep.abs() >= std::f64::consts::TAU - 1e-6 {
        return None;
    }
    let (first, last) = (angle(*points.first()?), angle(*points.last()?));
    // A DXF arc runs counter-clockwise from its first angle to its second.
    let (from, to) = if sweep > 0.0 { (first, last) } else { (last, first) };
    // A start a rounding error below 0 is 0, not 360.
    let degrees = |a: f64| Some(a.to_degrees().rem_euclid(360.0)).map(|d| if 360.0 - d < 1e-9 { 0.0 } else { d }).unwrap_or(0.0);
    Some(DxfShape::Arc { c, r, a0: degrees(from), a1: degrees(to) })
}
