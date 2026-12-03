use super::{Mesh, bores::Circle};
use serde_json::{Value, json};
use solidcore_kernel::math::det;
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

fn sketch(
    id: usize,
    name: &str,
    origin: [f64; 3],
    y: [f64; 3],
    p: Vec<P>,
    curves: Vec<Value>,
) -> Value {
    let mut points = vec![json!({"id":"origin","fixed":true,"pos":[0,0]})];
    points.extend(
        p.iter()
            .enumerate()
            .map(|(i, pos)| json!({"id":format!("p{}",i+1),"fixed":true,"pos":pos})),
    );
    json!({"id":id,"name":name,"component":1,"type":"sketch","suppressed":false,"plane":{"type":"custom","plane":{"origin":origin,"x_dir":[1,0,0],"y_dir":y}},
        "sketch":{"points":points,"counters":{"p":p.len(),"l":curves.len(),"a":curves.len()},"curves":curves,"constraints":[]}})
}
fn line(i: usize, a: usize, b: usize) -> Value {
    json!({"id":format!("l{i}"),"type":"line","a":a,"b":b,"construction":false})
}

pub fn recognize(mesh: &Mesh, arcs: &[Circle], name: &str) -> Option<Vec<Value>> {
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
    let rz = |p: [f64; 3]| [dist([p[0], p[1]], center), p[2]];
    // Every source facet must belong to the swept profile, a pocket floor,
    // a pair of straight flanks, or its semicircular end.
    for t in mesh.indices.as_chunks::<3>().0 {
        let p = [t[0], t[1], t[2]].map(|j| mesh.points[j].map(f64::from));
        if profile
            .iter()
            .zip(profile.iter().cycle().skip(1))
            .any(|(&a, &b)| p.iter().all(|&q| segment(rz(q), a, b) < TOL))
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
    let mut out = revolution_features(center, profile, name);
    let mut points = Vec::new();
    let mut curves = Vec::new();
    for (i, s) in slots.iter().enumerate() {
        let n = points.len() + 1;
        let end = radius - dist(s.center, center) + s.r;
        points.extend([
            s.point(0., s.r),
            s.point(0., -s.r),
            s.point(end, -s.r),
            s.point(end, s.r),
            s.center,
        ]);
        curves.push(json!({"id":format!("a{}",i+1),"type":"arc","a":n,"b":n+1,"c":n+4,"construction":false}));
        curves.extend([
            line(3 * i + 1, n + 1, n + 2),
            line(3 * i + 2, n + 2, n + 3),
            line(3 * i + 3, n + 3, n),
        ]);
    }
    out.push(sketch(
        5,
        "Radial slot profiles",
        [0., 0., first.lo],
        [0., 1., 0.],
        points,
        curves,
    ));
    out.push(json!({"id":6,"component":1,"name":"Radial slots","type":"extrude","suppressed":false,"operation":"cut","participants":[name],
        "sketch":5,"profiles":{"type":"all"},"extent":{"distance":(first.hi-first.lo).to_string(),"direction":"positive","convention":"total_distance"}}));
    Some(out)
}

pub fn revolution_features(center: P, profile: Vec<P>, name: &str) -> Vec<Value> {
    let mut curves = Vec::new();
    for i in 0..profile.len() {
        curves.push(line(i + 1, i + 1, (i + 1) % profile.len() + 1));
    }
    vec![
        sketch(
            3,
            "Turning profile",
            [center[0], center[1], 0.],
            [0., 0., 1.],
            profile,
            curves,
        ),
        json!({"id":4,"component":1,"name":"Turned body","type":"revolve","suppressed":false,"body_names":[name],"operation":"new_body",
            "sketch":3,"axis":{"type":"sketch_axis","axis":"y"},"profiles":{"type":"all"},"angle":"360 deg","convention":"sketch_normal","join_profile_arcs":true}),
    ]
}
