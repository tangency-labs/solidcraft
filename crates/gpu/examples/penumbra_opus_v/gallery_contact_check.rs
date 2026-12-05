//! Conservative, deterministic CPU surface-overlap check for the guitarist.
//! Touching within numerical guard is a conflict. Not a signed solid classifier:
//! an entirely enclosed component that crosses no boundary is out of scope.
use solidcraft_render::ProductMesh;

type V = [f64; 3];
type Triangle = [V; 3];
const LEAF: usize = 8;
const BASE_GUARD: f64 = 1.0e-8; // scene units: mm

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn extent(v: V) -> f64 {
    v.into_iter().map(f64::abs).fold(0., f64::max)
}

#[derive(Clone, Copy)]
struct Bounds {
    lo: V,
    hi: V,
}

impl Bounds {
    fn from_triangle(p: Triangle) -> Self {
        Self {
            lo: std::array::from_fn(|i| p[0][i].min(p[1][i]).min(p[2][i])),
            hi: std::array::from_fn(|i| p[0][i].max(p[1][i]).max(p[2][i])),
        }
    }

    fn union(&self, b: Self) -> Self {
        Self {
            lo: std::array::from_fn(|i| self.lo[i].min(b.lo[i])),
            hi: std::array::from_fn(|i| self.hi[i].max(b.hi[i])),
        }
    }

    fn guard(&self, b: Self) -> f64 {
        let scale = [self.lo, self.hi, b.lo, b.hi]
            .into_iter()
            .map(extent)
            .fold(0., f64::max);
        BASE_GUARD + 512. * f64::EPSILON * scale
    }

    fn overlaps(&self, b: Self) -> bool {
        let g = self.guard(b);
        (0..3).all(|i| self.hi[i] + g >= b.lo[i] && b.hi[i] + g >= self.lo[i])
    }
}

/// A separating axis can certify a miss only with strictly disjoint closed
/// projections beyond the guard. Use unit-infinity axes to avoid comparing
/// a length guard with a dimension-dependent unnormalized determinant.
fn separated(axis: V, a: Triangle, b: Triangle, guard: f64) -> bool {
    let n = extent(axis);
    if !n.is_finite() || n == 0. {
        return false;
    }
    let h = axis.map(|q| q / n);
    let bounds = |p: Triangle| {
        let q = p.map(|x| dot(x, h));
        (q[0].min(q[1]).min(q[2]), q[0].max(q[1]).max(q[2]))
    };
    let (a0, a1) = bounds(a);
    let (b0, b1) = bounds(b);
    a1 + guard < b0 || b1 + guard < a0
}

fn triangle_overlap(mut a: Triangle, mut b: Triangle, guard: f64) -> bool {
    let anchor = a[0];
    a = a.map(|p| sub(p, anchor));
    b = b.map(|p| sub(p, anchor));
    let edges = |p: Triangle| [sub(p[1], p[0]), sub(p[2], p[1]), sub(p[0], p[2])];
    let u = edges(a);
    let v = edges(b);
    let na = cross(u[0], u[1]);
    let nb = cross(v[0], v[1]);
    if [na, nb]
        .into_iter()
        .any(|axis| separated(axis, a, b, guard))
    {
        return false;
    }
    if u.into_iter()
        .any(|e| v.into_iter().any(|f| separated(cross(e, f), a, b, guard)))
    {
        return false;
    }
    // Essential for coplanar disjoint triangles: a cross product of two
    // coplanar edges is normal to the plane and cannot separate them.
    // These are also valid separating axes in the noncoplanar case.
    for (normal, edges) in [(na, u), (nb, v)] {
        if edges
            .into_iter()
            .any(|e| separated(cross(normal, e), a, b, guard))
        {
            return false;
        }
    }
    true
}

struct Facet {
    points: Triangle,
    bounds: Bounds,
    owner: usize,
    order: usize,
}

fn facets(item: &ProductMesh, owner: usize) -> Option<Vec<Facet>> {
    item.mesh
        .triangles
        .iter()
        .enumerate()
        .map(|(order, t)| {
            let mut points = [[0.; 3]; 3];
            for (i, &j) in t.iter().enumerate() {
                let p = item.mesh.positions.get(j as usize)?;
                points[i] = [p.x, p.y, p.z];
                if points[i].into_iter().any(|n| !n.is_finite()) {
                    return None;
                }
            }
            Some(Facet {
                points,
                bounds: Bounds::from_triangle(points),
                owner,
                order,
            })
        })
        .collect()
}

enum Bvh {
    Leaf(Bounds, Vec<Facet>),
    Branch(Bounds, Box<Bvh>, Box<Bvh>),
}

impl Bvh {
    fn build(mut a: Vec<Facet>) -> Option<Self> {
        let bounds = a.iter().map(|f| f.bounds).reduce(|s, b| s.union(b))?;
        if a.len() <= LEAF {
            return Some(Self::Leaf(bounds, a));
        }
        let axis = (0..3).max_by(|&i, &j| {
            (bounds.hi[i] - bounds.lo[i]).total_cmp(&(bounds.hi[j] - bounds.lo[j]))
        })?;
        a.sort_unstable_by(|p, q| {
            let centroid = |v: &Facet| v.bounds.lo[axis] * 0.5 + v.bounds.hi[axis] * 0.5;
            centroid(p)
                .total_cmp(&centroid(q))
                .then_with(|| (p.owner, p.order).cmp(&(q.owner, q.order)))
        });
        let b = a.split_off(a.len() / 2);
        Some(Self::Branch(
            bounds,
            Box::new(Self::build(a)?),
            Box::new(Self::build(b)?),
        ))
    }

    fn query(&self, a: &Facet) -> Option<usize> {
        match self {
            Self::Leaf(bounds, fs) => {
                if !bounds.overlaps(a.bounds) {
                    return None;
                }
                fs.iter()
                    .find(|f| {
                        a.bounds.overlaps(f.bounds)
                            && triangle_overlap(a.points, f.points, a.bounds.guard(f.bounds))
                    })
                    .map(|f| f.owner)
            }
            Self::Branch(bounds, left, right) => {
                if !bounds.overlaps(a.bounds) {
                    return None;
                }
                left.query(a).or_else(|| right.query(a))
            }
        }
    }
}

/// Return the first witness in deterministic robot-mesh, facet, and BVH order.
/// A malformed position/index is conservatively flagged, never called clear.
pub(super) fn first_intersection(
    robot: &[ProductMesh],
    instrument: &[ProductMesh],
) -> Option<(String, String)> {
    let first_robot = robot.iter().find(|m| !m.mesh.triangles.is_empty())?;
    let first_instrument = instrument.iter().find(|m| !m.mesh.triangles.is_empty())?;
    let mut right = Vec::new();
    for (i, m) in instrument.iter().enumerate() {
        let Some(mut rows) = facets(m, i) else {
            return Some((first_robot.name.clone(), m.name.clone()));
        };
        right.append(&mut rows);
    }
    let bvh = Bvh::build(right)?;
    for (i, m) in robot.iter().enumerate() {
        let Some(rows) = facets(m, i) else {
            return Some((m.name.clone(), first_instrument.name.clone()));
        };
        for a in &rows {
            if let Some(j) = bvh.query(a) {
                return Some((m.name.clone(), instrument[j].name.clone()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const A: Triangle = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.]];

    #[test]
    fn perpendicular_crossings_and_touches_are_symmetric() {
        let tests = [
            ([[0.6, 0.6, -2.], [0.6, 0.6, 2.], [0.7, 0.6, 2.]], true),
            ([[2., 0., 0.], [3., 1., 1.], [2., 1., 1.]], true),
            ([[1.5, 1.5, -1.], [1.5, 1.5, 1.], [2., 2., 1.]], false),
            ([[0., 0., 1e-5], [2., 0., 1e-5], [0., 2., 1e-5]], false),
        ];
        for (b, expected) in tests {
            for triangle in [b, [b[0], b[2], b[1]]] {
                assert_eq!(triangle_overlap(A, triangle, BASE_GUARD), expected);
                assert_eq!(triangle_overlap(triangle, A, BASE_GUARD), expected);
            }
        }
    }

    #[test]
    fn coplanar_separation_uses_in_plane_axes() {
        let apart = [[1.1, 1.1, 0.], [2., 1.1, 0.], [1.1, 2., 0.]];
        assert!(Bounds::from_triangle(A).overlaps(Bounds::from_triangle(apart)));
        assert!(!triangle_overlap(A, apart, BASE_GUARD));
        let overlap = [[1., 1., 0.], [0.5, 0.5, 0.], [1.1, 0.5, 0.]];
        assert!(triangle_overlap(A, overlap, BASE_GUARD));
    }

    #[test]
    fn bvh_does_not_prune_crossings_across_many_decoys() {
        let mut tests = Vec::new();
        for order in 0..1024 {
            let p = A.map(|mut p| {
                p[0] += 3. * order as f64;
                p
            });
            tests.push(Facet {
                points: p,
                bounds: Bounds::from_triangle(p),
                owner: order,
                order,
            });
        }
        let tree = Bvh::build(tests).unwrap();
        let hits: BTreeSet<_> = (0..1024)
            .step_by(7)
            .map(|id| {
                let z = 3. * id as f64 + 0.6;
                let p = [[z, 0.6, -2.], [z, 0.6, 2.], [z + 0.1, 0.6, 2.]];
                tree.query(&Facet {
                    points: p,
                    bounds: Bounds::from_triangle(p),
                    owner: 0,
                    order: 0,
                })
                .unwrap()
            })
            .collect();
        assert_eq!(hits, (0..1024).step_by(7).collect());
    }
}
