use super::Mesh;
use std::collections::{BTreeMap, BTreeSet};

type P = [f64; 3];
type T = [usize; 3];
const EPS: f64 = 0.003;
fn sub(a: P, b: P) -> P {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: P, b: P) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn cross(a: P, b: P) -> P {
    std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
}
fn len(v: P) -> f64 {
    dot(v, v).sqrt()
}
fn edges(t: T) -> [(usize, usize); 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}
fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), b.max(a))
}
#[derive(Clone, Copy)]
pub struct Circle {
    pub center: P,
    pub axis: P,
    pub radius: f64,
}
impl Circle {
    pub fn from_geometry(center: P, axis: P, radius: f64, start: P, end: P) -> Option<Self> {
        if !radius.is_finite()
            || [center, axis, start, end]
                .into_iter()
                .flatten()
                .any(|x| !x.is_finite())
        {
            return None;
        }
        if (len(axis) - 1.).abs() > 1e-6
            || radius <= EPS
            || len(sub(start, end)) > EPS
            || (len(sub(start, center)) - radius).abs() > EPS
            || dot(sub(start, center), axis).abs() > EPS
        {
            return None;
        }
        Some(Self {
            center,
            axis: axis.map(|x| x / len(axis)),
            radius,
        })
    }
    pub fn contains_endpoint(&self, end: P) -> bool {
        let v = sub(end, self.center);
        (len(v) - self.radius).abs() < EPS && dot(v, self.axis).abs() < EPS
    }
    pub fn same(&self, b: &Self) -> bool {
        len(sub(self.center, b.center)) < EPS
            && (self.radius - b.radius).abs() < EPS
            && dot(self.axis, b.axis) > 0.999999
    }
}
pub struct Hole {
    pub center: P,
    pub direction: P,
    pub diameter: f64,
    pub panel: Vec<usize>,
    pub depth: f64,
}
struct Patch {
    remove: BTreeSet<usize>,
    outer: Vec<usize>,
    hole: Hole,
}

// A blind bore and its mounting face must form one patch bounded by a
// convex, planar outer ring. Keep the mesh when this certificate fails.
fn candidate(
    top: Circle,
    depth: f64,
    pts: &[P],
    ts: &[T],
    owners: &BTreeMap<(usize, usize), Vec<usize>>,
) -> Option<Patch> {
    let ar: Vec<_> = pts
        .iter()
        .map(|&p| {
            let v = sub(p, top.center);
            let h = dot(v, top.axis);
            let r = len(std::array::from_fn(|i| v[i] - h * top.axis[i]));
            (h, r)
        })
        .collect();
    let mut remove = BTreeSet::new();
    let mut floor_area = 0.;
    let mut wall_area = 0.;
    let normal = |t: T| {
        let [a, b, c] = t.map(|i| pts[i]);
        cross(sub(b, a), sub(c, a))
    };
    for (i, &t) in ts.iter().enumerate() {
        let v = t.map(|i| ar[i]);
        if v.iter()
            .all(|&(h, r)| (h - depth).abs() < EPS && r <= top.radius + EPS)
        {
            let area = -dot(normal(t), top.axis) * 0.5;
            if area <= 0. {
                return None;
            }
            floor_area += area;
            remove.insert(i);
        } else if v
            .iter()
            .all(|&(h, r)| h >= -EPS && h <= depth + EPS && (r - top.radius).abs() < EPS)
            && !v.iter().all(|&(h, _)| h.abs() < EPS)
        {
            let n = normal(t);
            let center = t.map(|j| pts[j]);
            let mid = std::array::from_fn(|j| (center[0][j] + center[1][j] + center[2][j]) / 3.);
            let radial = sub(mid, top.center);
            if dot(n, radial) >= 0. || dot(n, top.axis).abs() > len(n) * 0.01 {
                return None;
            }
            wall_area += len(n) * 0.5;
            remove.insert(i);
        }
    }
    let disk = std::f64::consts::PI * top.radius * top.radius;
    if (floor_area / disk - 1.).abs() > 0.02
        || (wall_area / (2. * std::f64::consts::PI * top.radius * depth) - 1.).abs() > 0.02
    {
        return None;
    }
    let mut queue = Vec::new();
    for &i in &remove {
        for (a, b) in edges(ts[i]) {
            for &j in owners.get(&key(a, b))? {
                if !remove.contains(&j) {
                    if [a, b]
                        .iter()
                        .any(|&v| ar[v].0.abs() > EPS || (ar[v].1 - top.radius).abs() > EPS)
                    {
                        return None;
                    }
                    queue.push(j);
                }
            }
        }
    }
    let on_panel = |t: T| t.iter().all(|&j| ar[j].0.abs() < EPS) && dot(normal(t), top.axis) < 0.;
    if queue.is_empty() || queue.iter().any(|&j| !on_panel(ts[j])) {
        return None;
    }
    while let Some(i) = queue.pop() {
        if !remove.insert(i) {
            continue;
        }
        for (a, b) in edges(ts[i]) {
            for &j in owners.get(&key(a, b))? {
                if !remove.contains(&j) && on_panel(ts[j]) {
                    queue.push(j)
                }
            }
        }
    }
    let mut rim = BTreeMap::new();
    for &i in &remove {
        for (a, b) in edges(ts[i]) {
            let adjacent = owners.get(&key(a, b))?;
            if adjacent.len() != 2 {
                return None;
            }
            if adjacent.iter().any(|j| !remove.contains(j))
                && (ar[a].0.abs() > EPS || ar[b].0.abs() > EPS || rim.insert(a, b).is_some())
            {
                return None;
            }
        }
    }
    let start = *rim.keys().next()?;
    let mut outer = vec![start];
    let mut prev = start;
    loop {
        let b = rim.remove(&prev)?;
        if b == start {
            break;
        }
        outer.push(b);
        prev = b;
    }
    if !rim.is_empty() || outer.len() < 3 {
        return None;
    }
    // Fan from the bore centre lies inside this ring; require positive clearance
    // of the complete analytic circle from every edge.
    for (&a, &b) in outer.iter().zip(outer.iter().cycle().skip(1)) {
        let edge = sub(pts[b], pts[a]);
        let inside = -dot(cross(edge, sub(top.center, pts[a])), top.axis) / len(edge);
        if inside < top.radius + EPS {
            return None;
        }
    }
    let a = pts[start];
    let b = *outer
        .iter()
        .max_by(|&&i, &&j| len(sub(pts[i], a)).total_cmp(&len(sub(pts[j], a))))?;
    let ab = sub(pts[b], a);
    let mut n = outer
        .iter()
        .map(|&i| cross(ab, sub(pts[i], a)))
        .max_by(|u, v| len(*u).total_cmp(&len(*v)))?;
    let l = len(n);
    if l < EPS {
        return None;
    }
    n = n.map(|x| x / l);
    if outer.iter().any(|&i| dot(n, sub(pts[i], a)).abs() > EPS) {
        return None;
    }

    Some(Patch {
        remove,
        outer,
        hole: Hole {
            center: top.center,
            panel: Vec::new(),
            direction: top.axis,
            diameter: 2. * top.radius,
            depth,
        },
    })
}
pub fn reconstruct(mesh: &mut Mesh, circles: &[Circle]) -> Vec<Hole> {
    let pts: Vec<_> = mesh.points.iter().map(|p| p.map(f64::from)).collect();
    let ts: Vec<T> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut owners: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (i, &t) in ts.iter().enumerate() {
        for (a, b) in edges(t) {
            owners.entry(key(a, b)).or_default().push(i)
        }
    }
    let mut patches = Vec::new();
    let mut used = BTreeSet::new();
    let mut attempts = 0;
    for &c in circles {
        for &other in circles {
            let v = sub(other.center, c.center);
            let h = dot(v, c.axis);
            if h <= EPS
                || (c.radius - other.radius).abs() > EPS
                || dot(c.axis, other.axis) < 0.999999
                || len(std::array::from_fn(|i| v[i] - h * c.axis[i])) > EPS
            {
                continue;
            }
            attempts += 1;
            if attempts > 128 {
                break;
            }
            if let Some(patch) = candidate(c, h, &pts, &ts, &owners)
                && patch.remove.is_disjoint(&used)
            {
                used.extend(&patch.remove);
                patches.push(patch);
            }
        }
        if attempts > 128 {
            break;
        }
    }
    if patches.is_empty() {
        return Vec::new();
    }
    mesh.indices.clear();
    for (i, t) in ts.into_iter().enumerate() {
        if !used.contains(&i) {
            mesh.indices.extend(t);
        }
    }
    let mut holes = Vec::new();
    for mut p in patches {
        // Use the outer polygon's existing vertices, retaining collinear subdivisions.
        let center = mesh.vertex(p.hole.center.map(|x| x as f32));
        for (&a, &b) in p.outer.iter().zip(p.outer.iter().cycle().skip(1)) {
            mesh.triangle(a, b, center);
        }
        p.hole.panel = p.outer;
        p.hole.panel.push(center);
        holes.push(p.hole);
    }
    holes
}
