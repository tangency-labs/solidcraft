use super::Mesh;
use std::collections::BTreeMap;

type Point = [f64; 3];
// Input coordinates have already been welded on a 0.001 mm grid.
const DIST: f64 = 0.002;
const NORMAL_SINE: f64 = 0.001;
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn cross(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3])
}
fn norm(a: Point) -> f64 {
    dot(a, a).sqrt()
}
#[derive(Clone, Copy)]
struct Plane {
    n: Point,
    origin: Point,
}
impl Plane {
    fn offset(self, p: Point) -> f64 {
        dot(self.n, sub(p, self.origin))
    }
}
// Apply perpendicular corrections in an orthogonal basis. Adjacent patches
// share the moved vertex, including on an edge or a three-plane corner.
fn project(p: Point, constraints: &[usize], planes: &[Plane]) -> Point {
    let mut basis = [[0.; 3]; 3];
    let mut rank = 0;
    let mut q = p;
    for &id in constraints {
        let plane = planes[id];
        let mut v = plane.n;
        for &u in &basis[..rank] {
            let k = dot(u, v);
            v = std::array::from_fn(|i| v[i] - k * u[i]);
        }
        let length = norm(v);
        if length < 1e-5 {
            continue;
        }
        let u = v.map(|x| x / length);
        let k = plane.offset(q) / length;
        q = std::array::from_fn(|i| q[i] - k * u[i]);
        basis[rank] = u;
        rank += 1;
        if rank == 3 {
            break;
        }
    }
    if norm(sub(q, p)) <= DIST
        && constraints
            .iter()
            .all(|&id| planes[id].offset(q).abs() < 1e-9)
    {
        q
    } else {
        p
    }
}
pub fn positions(mesh: &Mesh, holes: &[super::bores::Hole]) -> Vec<f64> {
    let points: Vec<_> = mesh.points.iter().map(|p| p.map(f64::from)).collect();
    let triangles: Vec<_> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut edges = BTreeMap::new();
    let mut adjacent = vec![Vec::new(); triangles.len()];
    let mut geometry = Vec::new();
    for (i, &t) in triangles.iter().enumerate() {
        let [a, b, c] = t.map(|j| points[j]);
        let n = cross(sub(b, a), sub(c, a));
        let area = norm(n);
        geometry.push((
            Plane {
                n: if area > 0. {
                    n.map(|x| x / area)
                } else {
                    [0.; 3]
                },
                origin: a,
            },
            area,
        ));
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if let Some(other) = edges.insert((a.min(b), a.max(b)), i) {
                adjacent[i].push(other);
                adjacent[other].push(i);
            }
        }
    }
    let mut order: Vec<_> = (0..triangles.len()).collect();
    order.sort_by(|&a, &b| geometry[b].1.total_cmp(&geometry[a].1));
    let mut used = vec![false; triangles.len()];
    let mut planes = Vec::new();
    let mut constraints = vec![Vec::new(); points.len()];
    for seed in order {
        if used[seed] {
            continue;
        }
        let (plane, area) = geometry[seed];
        if area == 0. {
            continue;
        }
        let mut group = vec![seed];
        used[seed] = true;
        let mut i = 0;
        while i < group.len() {
            for &t in &adjacent[group[i]] {
                let n = geometry[t].0.n;
                if !used[t]
                    && dot(n, plane.n) > 0.
                    && norm(cross(n, plane.n)) <= NORMAL_SINE
                    && triangles[t]
                        .iter()
                        .all(|&j| plane.offset(points[j]).abs() <= DIST)
                {
                    used[t] = true;
                    group.push(t);
                }
            }
            i += 1;
        }
        if group.len() < 2 {
            continue;
        }
        let id = planes.len();
        planes.push(plane);
        for t in group {
            for j in triangles[t] {
                if constraints[j].last() != Some(&id) {
                    constraints[j].push(id);
                }
            }
        }
    }
    // The full circle records locate each mounting plane independently of
    // tessellation. Keep their common corners on both exact planes.
    let supports: Vec<_> = holes
        .iter()
        .map(|h| Plane {
            origin: h.center,
            n: h.direction,
        })
        .collect();
    let mut support_ids = vec![Vec::new(); points.len()];
    for (i, h) in holes.iter().enumerate() {
        for &v in &h.panel {
            support_ids[v].push(i);
        }
    }
    points
        .iter()
        .enumerate()
        .flat_map(|(i, &p)| {
            if support_ids[i].is_empty() {
                project(p, &constraints[i], &planes)
            } else {
                project(p, &support_ids[i], &supports)
            }
        })
        .collect()
}
