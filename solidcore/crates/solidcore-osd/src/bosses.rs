use super::{Mesh, bores::Circle};
use solidcore_kernel::math::det;
use std::collections::{BTreeMap, BTreeSet};

const EPS: f64 = 0.003;
pub struct Boss {
    pub base: [f64; 3],
    pub height: f64,
    pub sign: f64,
    pub radius: f64,
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
}
fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn edges(t: [usize; 3]) -> [(usize, usize); 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}
fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

// Peel a disk and its outward cylindrical wall only if their single open rim
// meets a wider, horizontal supporting face along every source edge.
fn peel(mesh: &mut Mesh, upper: Circle, lower: Circle, sign: f64) -> Option<Boss> {
    let [x, y, hi] = upper.center;
    let lo = lower.center[2];
    let r = upper.radius;
    let points: Vec<_> = mesh
        .points
        .iter()
        .map(|p| orient(p.map(f64::from), sign))
        .collect();
    let radii: Vec<_> = points
        .iter()
        .map(|p| det::hypot(p[0] - x, p[1] - y))
        .collect();
    let tris: Vec<_> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut owners: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    let mut patch = BTreeSet::new();
    let mut cap_area = 0.;
    let mut wall_area = 0.;
    let mut top_z = None;
    for (i, &t) in tris.iter().enumerate() {
        for (a, b) in edges(t) {
            owners.entry(key(a, b)).or_default().push(i);
        }
        let [a, b, c] = t.map(|j| points[j]);
        let n = cross(minus(b, a), minus(c, a));
        if t.iter()
            .all(|&j| (points[j][2] - hi).abs() < EPS && radii[j] <= r + EPS)
        {
            if n[2] <= 0.
                || [a, b, c].iter().any(|p| p[2] != a[2])
                || top_z.is_some_and(|z| z != a[2])
            {
                return None;
            }
            top_z = Some(a[2]);
            cap_area += n[2] * 0.5;
            patch.insert(i);
        } else if t.iter().all(|&j| {
            (radii[j] - r).abs() < EPS && points[j][2] >= lo - EPS && points[j][2] <= hi + EPS
        }) && !t.iter().all(|&j| (points[j][2] - lo).abs() < EPS)
        {
            // Offset samples on successive rims tilt the source triangles. Their horizontal projection measures the cylinder wall.
            let horizontal = det::hypot(n[0], n[1]);
            if n[0] * (a[0] + b[0] + c[0] - 3. * x) + n[1] * (a[1] + b[1] + c[1] - 3. * y) <= 0. {
                return None;
            }
            wall_area += horizontal * 0.5;
            patch.insert(i);
        }
    }
    let pi = std::f64::consts::PI;
    if (cap_area / (pi * r * r) - 1.).abs() > 0.02
        || (wall_area / (2. * pi * r * (hi - lo)) - 1.).abs() > 0.02
    {
        return None;
    }
    let mut ring = BTreeMap::new();
    let mut bottom_z = None;
    for &i in &patch {
        for (a, b) in edges(tris[i]) {
            let adjacent = owners.get(&key(a, b))?;
            if adjacent.len() != 2 {
                return None;
            }
            if let Some(&j) = adjacent.iter().find(|j| !patch.contains(j)) {
                let z = points[a][2];
                let [p, q, s] = tris[j].map(|j| points[j]);
                let n = cross(minus(q, p), minus(s, p));
                if (z - lo).abs() > EPS
                    || bottom_z.is_some_and(|v| v != z)
                    || [p, q, s].iter().any(|p| p[2] != z)
                    || n[2] <= 0.
                    || (radii[a] - r).abs() > EPS
                    || (radii[b] - r).abs() > EPS
                    || ring.insert(a, b).is_some()
                {
                    return None;
                }
                bottom_z = Some(z);
            }
        }
    }
    let start = *ring.keys().next()?;
    let mut rim = Vec::new();
    let mut a = start;
    loop {
        let b = ring.remove(&a)?;
        let p = points[a];
        let q = points[b];
        if (p[0] - x) * (q[1] - y) - (p[1] - y) * (q[0] - x) <= 0. {
            return None;
        }
        rim.push((a, b));
        if b == start {
            break;
        }
        a = b;
    }
    if !ring.is_empty() || rim.len() < 8 {
        return None;
    }
    let base = [x, y, bottom_z?];
    let height = top_z? - base[2];
    let base = orient(base, sign);
    let center = mesh.vertex(base.map(|v| v as f32));
    mesh.indices.clear();
    for (i, t) in tris.into_iter().enumerate() {
        if !patch.contains(&i) {
            mesh.indices.extend(t);
        }
    }
    for (a, b) in rim {
        mesh.triangle(a, b, center);
    }
    Some(Boss {
        base,
        height,
        radius: r,
        sign,
    })
}

pub fn reconstruct(mesh: &mut Mesh, circles: &[Circle]) -> Vec<Boss> {
    // Rotating by half a turn about X preserves triangle winding for the lower end.
    let mut bosses = Vec::new();
    for sign in [1., -1.] {
        bosses.extend(reconstruct_end(mesh, circles, sign));
    }
    bosses
}
fn orient(p: [f64; 3], sign: f64) -> [f64; 3] {
    [p[0], p[1] * sign, p[2] * sign]
}
fn reconstruct_end(mesh: &mut Mesh, circles: &[Circle], sign: f64) -> Vec<Boss> {
    let mut levels: Vec<_> = circles
        .iter()
        .copied()
        .filter(|c| det::hypot(c.axis[0], c.axis[1]) < 1e-8)
        .map(|mut c| {
            c.center = orient(c.center, sign);
            c
        })
        .collect();
    levels.sort_by(|a, b| b.center[2].total_cmp(&a.center[2]));
    let mut bosses = Vec::new();
    let mut attempts = 0;
    for (i, &upper) in levels.iter().enumerate() {
        if let Some(&lower) = levels[i + 1..].iter().find(|c| {
            (c.radius - upper.radius).abs() < EPS
                && upper.center[2] - c.center[2] > EPS
                && det::hypot(c.center[0] - upper.center[0], c.center[1] - upper.center[1]) < EPS
        }) {
            if attempts >= 64 {
                break;
            }
            attempts += 1;
            if let Some(b) = peel(mesh, upper, lower, sign) {
                bosses.push(b);
            }
        }
    }
    bosses.reverse();
    bosses
}
