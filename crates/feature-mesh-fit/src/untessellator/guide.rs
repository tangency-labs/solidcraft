//! The fillet guide (not in the studio): a 3D sketch of the part's rounds, each as its spine, the path of the centre
//! of the ball that rolls along it touching the faces it joins.
//!
//! A round is a cylinder or torus group that meets its neighbours tangentially on two sides of its profile: a blend,
//! not a hole or a boss, whatever pass found it. A torus tangent to a neighbour on one side only (a shaft turning out
//! into a shoulder) is a turned round, drawn as its own runs. Its spine is the axis between its ends (a cylinder) or the arc of
//! its centre circle it covers (a torus). Spines that meet end to end with one radius are chained into one run: a
//! fillet along an edge and round its corners is one line.

use super::geom::*;
use super::mesh::Mesh;
use super::paint::Group;
use super::surface::Surface;

/// One run of rounds. `raw` is each round's own spine as fitted, in order along the run; `points` is the run
/// aligned (align): one radius, and its rounds' ends met at the midpoints of the gaps between them, so one line.
/// `radius_spread` is how far the rounds' radii lie from the run's, `max_gap` the widest gap closed, `max_kink` the
/// sharpest turn (radians) where two rounds' spines meet, `max_move` the farthest any spine point moved to align.
#[derive(Clone, Debug, PartialEq)]
pub struct Spine {
    /// A turned round's (a torus tangent on one side), not a fillet's.
    pub turned: bool,
    pub points: Vec<V3>,
    pub raw: Vec<Vec<V3>>,
    pub closed: bool,
    pub radius: f64,
    pub groups: Vec<usize>,
    pub radius_spread: f64,
    pub max_gap: f64,
    pub max_kink: f64,
    pub max_move: f64,
}

/// One round's spine as fitted: its points, whether it closes on itself, its radius, its group and its area.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    turned: bool,
    points: Vec<V3>,
    closed: bool,
    radius: f64,
    group: usize,
    area: f64,
}

/// Surfaces this nearly tangent (radians) meet smoothly; two tangent sides this far apart in the profile (radians)
/// are two sides; a torus's arc is sampled at most this far apart (radians), and is whole when its vertices leave no
/// gap this wide.
const TANGENT: f64 = 3.0 * std::f64::consts::PI / 180.0;
const SIDES: f64 = 10.0 * std::f64::consts::PI / 180.0;
const ARC_STEP: f64 = 5.0 * std::f64::consts::PI / 180.0;
const WHOLE_GAP: f64 = 10.0 * std::f64::consts::PI / 180.0;

/// The part's rounds as spines: `groups` as painted, `owner` each facet's group (-1 none). Groups within the
/// tolerance (Mesh::exact) of their surface only.
pub fn fillet_spines(mesh: &Mesh, groups: &[Group], owner: &[i64]) -> Vec<Spine> {
    let tol = mesh.exact();
    let mut pieces: Vec<Piece> = Vec::new();
    for (gi, g) in groups.iter().enumerate() {
        let Some(s) = g.fit.map(|f| f.surface) else { continue };
        if g.max_deviation > tol || g.tris.is_empty() || !matches!(s, Surface::Cylinder { .. } | Surface::Torus { .. }) {
            continue;
        }
        let turned = match tangent_sides(mesh, groups, owner, gi, &s) {
            2 => false,
            1 if matches!(s, Surface::Torus { .. }) => true,
            _ => continue,
        };
        if let Some((points, closed, radius)) = spine_of(mesh, &g.tris, &s) {
            let area = g.tris.iter().map(|&t| mesh.areas[t]).sum();
            pieces.push(Piece { turned, points, closed, radius, group: gi, area });
        }
    }
    chain(pieces, tol).into_iter().map(|(run, closed)| align(run, closed)).collect()
}

/// The corners of facet `t`.
fn corners(mesh: &Mesh, t: usize) -> [V3; 3] {
    let p = |k: usize| {
        let i = 9 * t + 3 * k;
        match mesh.positions.get(i..i + 3) {
            Some(&[x, y, z]) => [x, y, z],
            _ => [0.0; 3],
        }
    };
    [p(0), p(1), p(2)]
}

/// On how many sides of its profile (0, 1 or 2) group `gi` on `s` meets exact neighbours tangentially.
fn tangent_sides(mesh: &Mesh, groups: &[Group], owner: &[i64], gi: usize, s: &Surface) -> usize {
    let tol = mesh.exact();
    let same = 1e-9 * mesh.diagonal.max(1e-300);
    let mut sides: Vec<f64> = Vec::new();
    for &t in &groups[gi].tris {
        for e in &mesh.adjacency[t] {
            let Ok(h) = usize::try_from(owner[e.neighbor]) else { continue };
            if h == gi {
                continue;
            }
            let Some(hs) = groups.get(h).filter(|g| g.max_deviation <= tol).and_then(|g| g.fit.map(|f| f.surface)) else { continue };
            // the edge they share: its midpoint
            let (a, b) = (corners(mesh, t), corners(mesh, e.neighbor));
            let shared: Vec<V3> = a.into_iter().filter(|p| b.iter().any(|q| norm(sub(*p, *q)) <= same)).collect();
            let [p, q] = shared[..] else { continue };
            let m = scale(add(p, q), 0.5);
            let (n, nh) = (s.normal(m), hs.normal(m));
            if dot(n, nh).abs() < TANGENT.cos() {
                continue;
            }
            sides.push(profile_angle(s, m, n));
        }
    }
    let (lo, hi) = sides.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    if sides.is_empty() {
        0
    } else if hi - lo > SIDES {
        2
    } else {
        1
    }
}

/// Where normal `n` at `m` lies round the profile of `s`: about a cylinder's axis, or round a torus's tube.
fn profile_angle(s: &Surface, m: V3, n: V3) -> f64 {
    match *s {
        Surface::Cylinder { axis, .. } => {
            let u = perp(axis);
            let w = cross(axis, u);
            dot(n, w).atan2(dot(n, u))
        }
        Surface::Torus { axis, center, .. } => {
            let d = sub(m, center);
            let radial = sub(d, scale(axis, dot(d, axis)));
            let rn = if norm(radial) > 0.0 { normalize(radial) } else { perp(axis) };
            dot(n, axis).atan2(dot(n, rn))
        }
        _ => 0.0,
    }
}

/// The spine of `tris` on `s`: a cylinder's axis between its ends, or the arc of a torus's centre circle it covers;
/// with whether it closes on itself, and its radius.
fn spine_of(mesh: &Mesh, tris: &[usize], s: &Surface) -> Option<(Vec<V3>, bool, f64)> {
    let verts = tris.iter().flat_map(|&t| corners(mesh, t));
    match *s {
        Surface::Cylinder { axis, point, radius } => {
            let (lo, hi) = verts.map(|v| dot(sub(v, point), axis)).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
            (hi > lo).then(|| (vec![add(point, scale(axis, lo)), add(point, scale(axis, hi))], false, radius))
        }
        Surface::Torus { axis, center, major, minor } => {
            let u = perp(axis);
            let w = cross(axis, u);
            let mut angles: Vec<f64> = verts
                .filter_map(|v| {
                    let d = sub(v, center);
                    let r = sub(d, scale(axis, dot(d, axis)));
                    (norm(r) > 0.0).then(|| dot(r, w).atan2(dot(r, u)))
                })
                .collect();
            angles.sort_by(|a, b| a.total_cmp(b));
            angles.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
            let (&first, &last) = (angles.first()?, angles.last()?);
            // the widest gap between the angles round the circle: the arc is the rest
            let tau = std::f64::consts::TAU;
            let (mut gap, mut start) = (first + tau - last, first);
            for p in angles.windows(2) {
                if p[1] - p[0] > gap {
                    (gap, start) = (p[1] - p[0], p[1]);
                }
            }
            let closed = gap < WHOLE_GAP;
            let (start, span) = if closed { (0.0, tau) } else { (start, tau - gap) };
            let steps = ((span / ARC_STEP).ceil() as usize).max(1);
            let at = |a: f64| add(center, add(scale(u, major * a.cos()), scale(w, major * a.sin())));
            let points: Vec<V3> = (0..steps + usize::from(!closed)).map(|i| at(start + span * i as f64 / steps as f64)).collect();
            Some((points, closed, minor))
        }
        _ => None,
    }
}

/// Spines that meet end to end (within `tol`, and a little of their radius) with one radius, chained into runs: each
/// run its pieces in order, each piece turned to run along it, and whether it closes on itself.
fn chain(mut pieces: Vec<Piece>, tol: f64) -> Vec<(Vec<Piece>, bool)> {
    let mut runs: Vec<(Vec<Piece>, bool)> = Vec::new();
    while let Some(first) = pieces.pop() {
        let (radius, turned) = (first.radius, first.turned);
        let near = |a: V3, b: V3| norm(sub(a, b)) <= tol.max(1e-3 * radius) * 10.0;
        let mut closed = first.closed;
        let mut run = vec![first];
        while !closed {
            let (Some(head), Some(tail)) = (run.first().and_then(|p| p.points.first().copied()), run.last().and_then(|p| p.points.last().copied()))
            else {
                break;
            };
            let found = pieces.iter().position(|p| {
                !p.closed
                    && p.turned == turned
                    && (p.radius - radius).abs() <= tol
                    && p.points.first().zip(p.points.last()).is_some_and(|(&a, &b)| [a, b].iter().any(|&e| near(e, head) || near(e, tail)))
            });
            let Some(i) = found else { break };
            let mut p = pieces.swap_remove(i);
            let (Some(&a), Some(&b)) = (p.points.first(), p.points.last()) else { break };
            if near(a, tail) {
                run.push(p);
            } else if near(b, tail) {
                p.points.reverse();
                run.push(p);
            } else if near(b, head) {
                run.insert(0, p);
            } else {
                p.points.reverse();
                run.insert(0, p);
            }
            // back at its start: a closed loop
            if let (Some(h), Some(t)) = (run.first().and_then(|p| p.points.first().copied()), run.last().and_then(|p| p.points.last().copied()))
                && run.len() > 1
                && near(h, t)
            {
                closed = true;
            }
        }
        runs.push((run, closed));
    }
    runs.reverse();
    runs
}

/// A run aligned: its radius the rounds' radii weighted by their areas; where two rounds meet, both spines' ends moved
/// to the midpoint of the gap between them, each spine's points shifted along it from its one end's move to the
/// other's (a cylinder's axis becomes the line between its two meeting points); the spines then one line.
fn align(run: Vec<Piece>, closed: bool) -> Spine {
    let n = run.len();
    let weight: f64 = run.iter().map(|p| p.area).sum();
    let radius = if weight > 0.0 { run.iter().map(|p| p.radius * p.area).sum::<f64>() / weight } else { run.first().map_or(0.0, |p| p.radius) };
    let radius_spread = run.iter().map(|p| (p.radius - radius).abs()).fold(0.0, f64::max);
    let start = |p: &Piece| p.points.first().copied().unwrap_or([0.0; 3]);
    let end = |p: &Piece| p.points.last().copied().unwrap_or([0.0; 3]);
    // the direction a spine leaves its start and reaches its end
    let dir_start = |p: &Piece| match p.points.as_slice() {
        [a, b, ..] => normalize(sub(*b, *a)),
        _ => [0.0; 3],
    };
    let dir_end = |p: &Piece| match p.points.as_slice() {
        [.., a, b] => normalize(sub(*b, *a)),
        _ => [0.0; 3],
    };
    // the meeting points: joint i between piece i and the next (the last round the loop when closed)
    let joints = if closed && n > 1 { n } else { n.saturating_sub(1) };
    let (mut max_gap, mut max_kink) = (0.0f64, 0.0f64);
    let mut meet: Vec<V3> = Vec::with_capacity(joints);
    for i in 0..joints {
        let (a, b) = (&run[i], &run[(i + 1) % n]);
        max_gap = max_gap.max(norm(sub(start(b), end(a))));
        max_kink = max_kink.max(dot(dir_end(a), dir_start(b)).clamp(-1.0, 1.0).acos());
        meet.push(scale(add(end(a), start(b)), 0.5));
    }
    let mut points: Vec<V3> = Vec::new();
    let mut max_move = 0.0f64;
    for (i, p) in run.iter().enumerate() {
        let before = if i > 0 {
            meet.get(i - 1)
        } else if closed && n > 1 {
            meet.last()
        } else {
            None
        };
        let d0 = before.map_or([0.0; 3], |&m| sub(m, start(p)));
        let d1 = meet.get(i).filter(|_| i + 1 < n || (closed && n > 1)).map_or([0.0; 3], |&m| sub(m, end(p)));
        max_move = max_move.max(norm(d0)).max(norm(d1));
        let last = p.points.len().saturating_sub(1).max(1) as f64;
        let moved = p.points.iter().enumerate().map(|(k, &q)| {
            let t = k as f64 / last;
            add(q, add(scale(d0, 1.0 - t), scale(d1, t)))
        });
        // each meeting point once
        points.extend(moved.skip(usize::from(i > 0)));
    }
    if closed && n > 1 {
        points.pop();
    }
    Spine {
        turned: run.first().is_some_and(|p| p.turned),
        points,
        raw: run.iter().map(|p| p.points.clone()).collect(),
        closed,
        radius,
        groups: run.iter().map(|p| p.group).collect(),
        radius_spread,
        max_gap,
        max_kink,
        max_move,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(points: Vec<V3>, radius: f64, group: usize) -> Piece {
        Piece { turned: false, points, closed: false, radius, group, area: 1.0 }
    }

    /// A cylinder spine and a torus arc meeting at its end, with one radius, are one run; another radius is not.
    #[test]
    fn spines_meeting_end_to_end_are_one_run() {
        let a = piece(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 0.5, 0);
        let b = piece(vec![[2.0, 1.0, 0.0], [1.0, 0.0, 0.0]], 0.5, 1);
        let c = piece(vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], 0.7, 2);
        let runs: Vec<Spine> = chain(vec![a, b, c], 1e-6).into_iter().map(|(r, c)| align(r, c)).collect();
        assert_eq!(runs.len(), 2);
        let run = runs.iter().find(|r| r.groups.len() == 2).unwrap();
        assert_eq!(run.points.len(), 3);
        assert_eq!(run.raw.len(), 2);
        assert!(!run.closed);
    }

    /// Aligning closes the gap between two rounds at its midpoint, and gives the run its rounds' mean radius.
    #[test]
    fn aligning_meets_the_ends_at_the_gap_midpoint() {
        let a = piece(vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 0.5, 0);
        let b = piece(vec![[1.0, 0.002, 0.0], [2.0, 0.002, 0.0]], 0.502, 1);
        let runs = chain(vec![a, b], 1e-2);
        assert_eq!(runs.len(), 1);
        let (run, closed) = runs.into_iter().next().unwrap();
        let s = align(run, closed);
        assert_eq!(s.points.len(), 3);
        assert!(norm(sub(s.points[1], [1.0, 0.001, 0.0])) < 1e-12);
        assert!((s.radius - 0.501).abs() < 1e-12 && (s.radius_spread - 0.001).abs() < 1e-12);
        assert!((s.max_gap - 0.002).abs() < 1e-12 && (s.max_move - 0.001).abs() < 1e-12);
    }
}
