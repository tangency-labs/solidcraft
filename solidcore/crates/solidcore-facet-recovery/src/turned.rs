use super::{Mesh, bores::Circle};
use cad_geom::det;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

type P = [f64; 2];
const TOL: f64 = 0.005;
fn dist(a: P, b: P) -> f64 {
    det::hypot(a[0] - b[0], a[1] - b[1])
}
fn segment(p: P, a: P, b: P) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let d = dx * dx + dy * dy;
    if d == 0. {
        return dist(p, a);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / d).clamp(0., 1.);
    dist(p, [a[0] + t * dx, a[1] + t * dy])
}

// For barycentric weights w, the interpolated radius satisfies
// max(0, sum(w * dot(n, xy))) <= |sum(w * xy)| <= sum(w * |xy|).
// Use the bisector of the most separated vertex directions as n to keep the
// lower bound tight on a fine mesh. The intervals at the vertices enclose
// the whole projected facet in their convex hull, including its chord.
fn facet_profile_bounds(points: [[f64; 3]; 3], center: P) -> [[P; 2]; 3] {
    let vectors = points.map(|p| [p[0] - center[0], p[1] - center[1]]);
    let radii = vectors.map(|[x, y]| det::hypot(x, y));
    let directions = vectors
        .into_iter()
        .zip(radii)
        .filter(|&(_, radius)| radius > 0.)
        .map(|(v, radius)| v.map(|x| x / radius));
    let mut least_dot = f64::INFINITY;
    let mut bisector = [0.; 2];
    for (i, u) in directions.clone().enumerate() {
        for v in directions.clone().skip(i) {
            let dot = u[0] * v[0] + u[1] * v[1];
            if dot < least_dot {
                least_dot = dot;
                bisector = [u[0] + v[0], u[1] + v[1]];
            }
        }
    }
    let length = det::hypot(bisector[0], bisector[1]);
    let direction = if length > 0. {
        bisector.map(|x| x / length)
    } else {
        [0.; 2]
    };
    std::array::from_fn(|i| {
        let [x, y] = vectors[i];
        let lower = (x * direction[0] + y * direction[1]).clamp(0., radii[i]);
        [[lower, points[i][2]], [radii[i], points[i][2]]]
    })
}

// A cap can have long diagonal triangles that stay outside the bore. Use the
// actual nearest radius so the directional bound does not reject those caps.
fn nearest_radius(points: [[f64; 3]; 3], center: P) -> f64 {
    let [a, b, c] = points.map(|p| [p[0] - center[0], p[1] - center[1]]);
    let edges = [(a, b), (b, c), (c, a)];
    let signs = edges.map(|(u, v)| u[0] * v[1] - u[1] * v[0]);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if (area > 0. && signs.iter().all(|&s| s >= 0.))
        || (area < 0. && signs.iter().all(|&s| s <= 0.))
    {
        0.
    } else {
        edges
            .into_iter()
            .map(|(a, b)| segment([0.; 2], a, b))
            .fold(f64::INFINITY, f64::min)
    }
}
fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}
// Walk one meridian through the shared mesh edges. Interpolate the radii of
// the edge endpoints so polygon chord error does not shrink turned surfaces.
fn section(mesh: &Mesh, center: P, angle: f64) -> Option<Vec<P>> {
    let (s, c) = det::sin_cos(angle);
    let mut links = BTreeMap::new();
    let mut points = BTreeMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        let mut hits = Vec::new();
        for j in 0..3 {
            let (a, b) = (t[j], t[(j + 1) % 3]);
            let p = mesh.points[a].map(f64::from);
            let q = mesh.points[b].map(f64::from);
            let xy = |p: [f64; 3]| [p[0] - center[0], p[1] - center[1]];
            let (u, v) = (xy(p), xy(q));
            let d = s * u[0] - c * u[1];
            let e = s * v[0] - c * v[1];
            if (d > 0.) == (e > 0.) {
                continue;
            }
            let h = d / (d - e);
            if (1. - h) * (c * u[0] + s * u[1]) + h * (c * v[0] + s * v[1]) <= 0. {
                continue;
            }
            let key = (a.min(b), a.max(b));
            hits.push(key);
            points.insert(
                key,
                [
                    (1. - h) * det::hypot(u[0], u[1]) + h * det::hypot(v[0], v[1]),
                    (1. - h) * p[2] + h * q[2],
                ],
            );
        }
        match hits.as_slice() {
            [] => (),
            [a, b] => {
                links.entry(*a).or_insert_with(Vec::new).push(*b);
                links.entry(*b).or_insert_with(Vec::new).push(*a);
            }
            _ => return None,
        }
    }
    let start = *links.keys().next()?;
    let mut key = start;
    let mut prev = None;
    let mut profile = Vec::new();
    loop {
        let neighbors = links.remove(&key)?;
        if neighbors.len() != 2 {
            return None;
        }
        profile.push(*points.get(&key)?);
        let next = *neighbors.iter().find(|&&k| Some(k) != prev)?;
        if next == start {
            break;
        }
        prev = Some(key);
        key = next;
    }
    if !links.is_empty() || profile.len() > 4096 {
        return None;
    }
    loop {
        let n = profile.len();
        if n < 3 {
            return None;
        }
        let redundant = (0..n).find(|&i| {
            let a = profile[(i + n - 1) % n];
            let b = profile[i];
            let c = profile[(i + 1) % n];
            dist(a, b) < TOL
                || ((a[1] - b[1]).abs() < TOL && (c[1] - b[1]).abs() < TOL)
                || segment(b, a, c) < TOL
        });
        if let Some(i) = redundant {
            profile.remove(i);
        } else {
            break;
        }
    }
    for p in &mut profile {
        *p = p.map(round);
    }
    Some(profile)
}

struct Slot {
    center: P,
    radial: P,
    r: f64,
    lo: f64,
    hi: f64,
}
impl Slot {
    fn local(&self, p: P) -> P {
        let x = p[0] - self.center[0];
        let y = p[1] - self.center[1];
        [
            x * self.radial[0] + y * self.radial[1],
            -x * self.radial[1] + y * self.radial[0],
        ]
    }
    fn point(&self, u: f64, v: f64) -> P {
        [
            self.center[0] + u * self.radial[0] - v * self.radial[1],
            self.center[1] + u * self.radial[1] + v * self.radial[0],
        ]
    }
    fn wall_distance(&self, p: P) -> f64 {
        let [u, v] = self.local(p);
        det::hypot(u.min(0.), v) - self.r
    }
}

pub struct SlottedProfile {
    pub center: P,
    pub profile: Vec<P>,
    pub slots: Vec<[P; 5]>,
    pub lo: f64,
    pub hi: f64,
}
pub fn recognize(mesh: &Mesh, arcs: &[Circle]) -> Option<SlottedProfile> {
    if arcs.len() < 4
        || arcs.len() > 256
        || arcs.iter().any(|a| det::hypot(a.axis[0], a.axis[1]) > 1e-5)
    {
        return None;
    }
    let xy = |a: &Circle| [a.center[0], a.center[1]];
    let axis = arcs
        .iter()
        .max_by_key(|a| arcs.iter().filter(|b| dist(xy(a), xy(b)) < TOL).count())?;
    let center = xy(axis);
    let mut slots: Vec<Slot> = Vec::new();
    for a in arcs.iter().filter(|a| dist(xy(a), center) > TOL) {
        if slots.iter().any(|s| dist(s.center, xy(a)) < TOL) {
            continue;
        }
        let group: Vec<_> = arcs.iter().filter(|b| dist(xy(a), xy(b)) < TOL).collect();
        let lo = group
            .iter()
            .map(|b| b.center[2])
            .fold(f64::INFINITY, f64::min);
        let hi = group
            .iter()
            .map(|b| b.center[2])
            .fold(f64::NEG_INFINITY, f64::max);
        if hi - lo < TOL
            || group.iter().any(|b| {
                (b.radius - a.radius).abs() > TOL
                    || ((b.center[2] - hi).abs() > TOL && (b.center[2] - lo).abs() > TOL)
            })
        {
            return None;
        }
        let len = dist(xy(a), center);
        slots.push(Slot {
            center: xy(a),
            radial: [
                (a.center[0] - center[0]) / len,
                (a.center[1] - center[1]) / len,
            ],
            lo: round(lo),
            hi: round(hi),
            r: round(a.radius),
        });
    }
    if slots.is_empty() || slots.len() > 64 {
        return None;
    }
    let first = slots.first()?;
    if slots.iter().any(|s| s.lo != first.lo || s.hi != first.hi) {
        return None;
    }
    let mut angles: Vec<_> = slots
        .iter()
        .map(|s| det::atan2(s.radial[1], s.radial[0]).rem_euclid(TAU))
        .collect();
    angles.sort_by(f64::total_cmp);
    let mut gaps: Vec<_> = angles
        .iter()
        .enumerate()
        .map(|(i, &a)| {
            let b = angles.get(i + 1).copied().unwrap_or(angles[0] + TAU);
            (b - a, a)
        })
        .collect();
    gaps.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (gap, angle) = gaps[0];
    let profile = section(mesh, center, angle + gap * 0.49)?;
    let other = section(mesh, center, angle + gap * 0.61)?;
    if profile.len() > 64
        || profile.len() != other.len()
        || profile
            .iter()
            .any(|p| !other.iter().any(|q| dist(*p, *q) < TOL))
    {
        return None;
    }
    let radius = profile.iter().map(|p| p[0]).fold(0., f64::max);
    let mut evidence = vec![BTreeSet::new(); slots.len()];
    // Every source facet must belong to the swept profile, a pocket floor,
    // a pair of straight flanks, or its semicircular end.
    for t in mesh.indices.as_chunks::<3>().0 {
        let p = [t[0], t[1], t[2]].map(|j| mesh.points[j].map(f64::from));
        let bounds = facet_profile_bounds(p, center);
        // The tolerance neighborhood of a line segment is convex, so checking
        // the interval endpoints also checks their convex hull.
        if profile
            .iter()
            .zip(profile.iter().cycle().skip(1))
            .any(|(&a, &b)| {
                if !bounds.iter().all(|&[_, far]| segment(far, a, b) < TOL) {
                    return false;
                }
                if bounds.iter().all(|&[near, _]| segment(near, a, b) < TOL) {
                    return true;
                }
                if a[1] != b[1] {
                    return false;
                }
                let min_radius = nearest_radius(p, center);
                bounds
                    .iter()
                    .all(|&[_, far]| segment([min_radius, far[1]], a, b) < TOL)
            })
        {
            continue;
        }
        let mut matched = false;
        for (i, s) in slots.iter().enumerate() {
            if p.iter().any(|q| q[2] < s.lo - TOL || q[2] > s.hi + TOL) {
                continue;
            }
            let d = p.map(|q| s.wall_distance([q[0], q[1]]));
            let kind = if p.iter().all(|q| (q[2] - s.lo).abs() < TOL) && d.iter().all(|&v| v < TOL)
            {
                0
            } else if d.iter().all(|v| v.abs() < TOL) {
                let q = s.local([p[0][0], p[0][1]]);
                if q[0] < -TOL {
                    1
                } else if q[1] > 0. {
                    2
                } else {
                    3
                }
            } else {
                continue;
            };
            evidence[i].insert(kind);
            matched = true;
            break;
        }
        if !matched {
            return None;
        }
    }
    if evidence.iter().any(|set| set.len() != 4) {
        return None;
    }
    let slot_points = slots
        .iter()
        .map(|s| {
            let end = radius - dist(s.center, center) + s.r;
            [
                s.point(0., s.r),
                s.point(0., -s.r),
                s.point(end, -s.r),
                s.point(end, s.r),
                s.center,
            ]
        })
        .collect();
    Some(SlottedProfile {
        center,
        profile,
        slots: slot_points,
        lo: first.lo,
        hi: first.hi,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slotted_annulus(coarse_wall: bool) -> (Mesh, [Circle; 5]) {
        fn arc(from: f64, to: f64, segments: usize, center: P, r: f64) -> Vec<P> {
            (0..=segments)
                .map(|i| {
                    let a = from + (to - from) * (i as f64 / segments as f64);
                    let (sin, cos) = det::sin_cos(a);
                    [center[0] + r * cos, center[1] + r * sin]
                })
                .collect()
        }
        fn at(mesh: &mut Mesh, p: P, z: f64) -> usize {
            mesh.vertex([p[0] as f32, p[1] as f32, z as f32])
        }
        fn wall(mesh: &mut Mesh, points: &[P], lo: f64, hi: f64) {
            for &[a, b] in points.array_windows::<2>() {
                let [a, b, c, d] = [
                    at(mesh, a, lo),
                    at(mesh, b, lo),
                    at(mesh, b, hi),
                    at(mesh, a, hi),
                ];
                mesh.triangle(a, b, c);
                mesh.triangle(a, c, d);
            }
        }
        fn cap(mesh: &mut Mesh, mut rim: Vec<P>, hole: &[P], z: f64, up: bool) {
            rim.pop();
            let holes = if hole.is_empty() {
                vec![]
            } else {
                vec![rim.len()]
            };
            rim.extend_from_slice(hole);
            let coordinates = rim.iter().flatten().copied().collect::<Vec<_>>();
            let ids = rim.iter().map(|&p| at(mesh, p, z)).collect::<Vec<_>>();
            for &[a, mut b, mut c] in earcutr::earcut(&coordinates, &holes, 2)
                .unwrap()
                .as_chunks::<3>()
                .0
            {
                let [p, q, r] = [rim[a], rim[b], rim[c]];
                let ccw = (q[0] - p[0]) * (r[1] - p[1]) > (q[1] - p[1]) * (r[0] - p[0]);
                if ccw != up {
                    std::mem::swap(&mut b, &mut c);
                }
                mesh.triangle(ids[a], ids[b], ids[c]);
            }
        }
        let origin = [0., 0.];
        let slot = [8., 0.];
        let theta = det::asin(0.1);
        let a = 50_f64.to_radians();
        let b = 150_f64.to_radians();
        let mut outer = arc(theta, a, 25, origin, 10.);
        outer.extend(
            arc(a, b, if coarse_wall { 1 } else { 50 }, origin, 10.)
                .into_iter()
                .skip(1),
        );
        outer.extend(arc(b, TAU - theta, 105, origin, 10.).into_iter().skip(1));
        let mut opening = arc(-theta, theta, 6, origin, 10.);
        opening[0] = *outer.last().unwrap();
        *opening.last_mut().unwrap() = outer[0];
        let mut notch = vec![opening[0]];
        notch.extend(arc(-TAU / 4., -3. * TAU / 4., 24, slot, 1.));
        notch.push(*opening.last().unwrap());
        let mut upper = outer.clone();
        upper.extend(notch.iter().copied().skip(1));
        let mut lower = outer.clone();
        lower.extend(opening.iter().copied().skip(1));
        let mut floor = opening.clone();
        floor.extend(notch.iter().rev().copied().skip(1));
        let mut inner = arc(TAU, 0., 180, origin, 3.);
        *inner.last_mut().unwrap() = inner[0];
        let mut mesh = Mesh::default();
        wall(&mut mesh, &lower, 0., 1.);
        wall(&mut mesh, &upper, 1., 2.);
        wall(&mut mesh, &inner, 0., 2.);
        cap(&mut mesh, lower, &inner[..inner.len() - 1], 0., false);
        cap(&mut mesh, upper, &inner[..inner.len() - 1], 2., true);
        cap(&mut mesh, floor, &[], 1., true);
        let circle = |[x, y]: P, z, radius| Circle {
            center: [x, y, z],
            axis: [0., 0., 1.],
            radius,
        };
        (
            mesh,
            [
                circle(origin, 0., 10.),
                circle(origin, 2., 10.),
                circle(origin, 0., 3.),
                circle(slot, 1., 1.),
                circle(slot, 2., 1.),
            ],
        )
    }

    #[test]
    fn slotted_annulus_rejects_a_wall_chord_between_sampled_sections() {
        let (fine, arcs) = slotted_annulus(false);
        assert!(recognize(&fine, &arcs).is_some());
        let (coarse, arcs) = slotted_annulus(true);
        // Both sampled sections land outside the 50°–150° chord.
        assert!(section(&coarse, [0., 0.], TAU * 0.49).is_some());
        assert!(section(&coarse, [0., 0.], TAU * 0.61).is_some());
        assert!(recognize(&coarse, &arcs).is_none());
    }
}
