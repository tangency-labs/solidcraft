use super::Mesh;
use solidcore_kernel::math::det;
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::PI;

type P = [f64; 2];
const FIT: f64 = 0.001;
const TIP: f64 = 0.02;

fn distance(a: P, b: P) -> f64 {
    det::hypot(a[0] - b[0], a[1] - b[1])
}
fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}
fn on(p: P, a: P, b: P) -> bool {
    let v = sub(b, a);
    let w = sub(p, a);
    let len = distance(a, b);
    let along = (v[0] * w[0] + v[1] * w[1]) / len;
    along >= -FIT && along <= len + FIT && cross(v, w).abs() <= FIT * len
}

// Fit a circle through three widely separated vertices at the same height.
// Other rings and every source facet must independently agree with this axis.
fn center(ring: &[[f64; 3]]) -> Option<P> {
    let xy = |p: &[f64; 3]| [p[0], p[1]];
    let a = xy(ring.iter().min_by(|p, q| p[0].total_cmp(&q[0]))?);
    let b = ring
        .iter()
        .map(xy)
        .max_by(|p, q| distance(a, *p).total_cmp(&distance(a, *q)))?;
    let u = sub(b, a);
    let v = ring
        .iter()
        .map(xy)
        .map(|p| sub(p, a))
        .max_by(|p, q| cross(u, *p).abs().total_cmp(&cross(u, *q).abs()))?;
    let det = 2. * cross(u, v);
    if det.abs() < FIT {
        return None;
    }
    let l = u[0] * u[0] + u[1] * u[1];
    let m = v[0] * v[0] + v[1] * v[1];
    Some([
        a[0] + (l * v[1] - m * u[1]) / det,
        a[1] + (u[0] * m - v[0] * l) / det,
    ])
}

pub fn profile(mesh: &Mesh) -> Option<(P, Vec<P>)> {
    if mesh.points.len() < 24 || mesh.colors.iter().any(|c| *c != mesh.colors[0]) {
        return None;
    }
    let mut levels = BTreeMap::<i64, Vec<[f64; 3]>>::new();
    for p in &mesh.points {
        let p = p.map(f64::from);
        levels
            .entry((p[2] * 10000.).round() as i64)
            .or_default()
            .push(p);
        if levels.len() > 1024 {
            return None;
        }
    }
    let ring = levels.values().filter(|v| v.len() >= 12).max_by(|a, b| {
        let span = |v: &Vec<[f64; 3]>| {
            v.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max)
                - v.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min)
        };
        span(a).total_cmp(&span(b))
    })?;
    let axis = center(ring)?;
    let radial = |p: [f64; 3]| [distance([p[0], p[1]], axis), p[2]];
    let rz: Vec<P> = mesh
        .points
        .iter()
        .map(|p| radial(p.map(f64::from)))
        .collect();
    let mut rings = Vec::new();
    let zmin = levels.first_key_value()?.1[0][2];
    let zmax = levels.last_key_value()?.1[0][2];
    for points in levels.values() {
        let z = points[0][2];
        if points.len() < 12 {
            if z == zmin || z == zmax {
                if points.iter().any(|p| radial(*p)[0] > FIT) {
                    return None;
                }
                rings.push([0., z]);
            }
            continue;
        }
        let mut radii: Vec<_> = points.iter().map(|p| radial(*p)[0]).collect();
        radii.sort_by(f64::total_cmp);
        let mut reps = Vec::new();
        while let Some(&first) = radii.first() {
            let n = radii.partition_point(|r| *r <= first + FIT);
            if n < 12 && first > FIT {
                return None;
            }
            reps.push(radii[n / 2]);
            radii.drain(..n);
            if reps.len() > 2 {
                return None;
            }
        }
        if reps.len() == 2 {
            // The ring touching a lower band starts a horizontal shoulder.
            let mut lower = None;
            for t in mesh.indices.as_chunks::<3>().0 {
                if !t.iter().any(|&i| rz[i][1] < z - FIT) {
                    continue;
                }
                for &i in t {
                    if (rz[i][1] - z).abs() < FIT {
                        let index = reps.iter().position(|r| (rz[i][0] - r).abs() < FIT)?;
                        if lower.replace(index).is_some_and(|j| j != index) {
                            return None;
                        }
                    }
                }
            }
            if lower.unwrap_or(0) == 1 {
                reps.reverse()
            }
        }
        rings.extend(reps.into_iter().map(|r| [r, z]));
    }
    if rings.len() < 2 || rings[0][1] != zmin || rings.last()?[1] != zmax {
        return None;
    }
    if rings[0][0] > FIT {
        rings.insert(0, [0., zmin]);
    }
    if rings.last()?[0] > FIT {
        rings.push([0., zmax]);
    }
    let mut path: Vec<P> = Vec::new();
    for p in rings {
        while path.len() >= 2 && on(path[path.len() - 1], path[path.len() - 2], p) {
            path.pop();
        }
        path.push(p);
    }
    if path.len() < 3 || path.len() > 128 {
        return None;
    }
    let mut areas = vec![0.; path.len() - 1];
    let mut reversed = vec![0.; areas.len()];
    let mut edges = HashMap::<(usize, usize), (u32, i32)>::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        let xyz = [t[0], t[1], t[2]].map(|i| mesh.points[i].map(f64::from));
        let rztri = [rz[t[0]], rz[t[1]], rz[t[2]]];
        let flat = rztri.iter().all(|p| p[1] == rztri[0][1]);
        let k = path.windows(2).position(|s| {
            (!flat || (s[0][1] - s[1][1]).abs() < FIT) && rztri.iter().all(|&p| on(p, s[0], s[1]))
        })?;
        let ab: [f64; 3] = std::array::from_fn(|i| xyz[1][i] - xyz[0][i]);
        let ac: [f64; 3] = std::array::from_fn(|i| xyz[2][i] - xyz[0][i]);
        let n: [f64; 3] = std::array::from_fn(|i| {
            ab[(i + 1) % 3] * ac[(i + 2) % 3] - ab[(i + 2) % 3] * ac[(i + 1) % 3]
        });
        let xy = [
            (xyz[0][0] + xyz[1][0] + xyz[2][0]) / 3. - axis[0],
            (xyz[0][1] + xyz[1][1] + xyz[2][1]) / 3. - axis[1],
        ];
        let r = det::hypot(xy[0], xy[1]).max(1e-12);
        let dir = sub(path[k + 1], path[k]);
        if ((n[0] * xy[0] + n[1] * xy[1]) / r * dir[1] - n[2] * dir[0]) < -1e-8 {
            reversed[k] += 0.5 * det::hypot(det::hypot(n[0], n[1]), n[2]);
        }
        areas[k] += 0.5 * det::hypot(det::hypot(n[0], n[1]), n[2]);
        for j in 0..3 {
            let a = t[j];
            let b = t[(j + 1) % 3];
            let e = edges.entry((a.min(b), a.max(b))).or_default();
            e.0 += 1;
            e.1 += if a < b { 1 } else { -1 };
        }
    }
    for ((s, area), back) in path.windows(2).zip(areas).zip(reversed) {
        let target = PI * (s[0][0] + s[1][0]) * distance(s[0], s[1]);
        if back > target * 0.001 || target < 1e-10 || (area - target).abs() > target * 0.02 {
            return None;
        }
    }
    let ends = [*path.first()?, *path.last()?];
    for ((a, b), inc) in edges {
        if inc == (2, 0) {
            continue;
        }
        if inc.0 != 1
            || ![rz[a], rz[b]].iter().all(|p| {
                ends.iter()
                    .any(|&end| end[0] < FIT && distance(*p, end) <= TIP)
            })
        {
            return None;
        }
    }
    Some((axis, path))
}
