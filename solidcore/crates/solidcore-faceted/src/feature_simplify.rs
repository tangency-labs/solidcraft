//! Thinning a display mesh along its feature edges, for a drawing that has to be small: a body
//! whose faces were meshed finely (collinear points along an outline, big flat faces cut into
//! many slivers) loses most of its triangles with the surface unchanged to within a tolerance.
//!
//! The method keeps the mesh closed:
//!
//! 1. A face's *feature edges* are the mesh edges used once inside it; each is shared with exactly
//!    one other face. A vertex is a *junction* where the feature edges do not simply continue (not
//!    two of them, or three faces meet). A *chain* is a run of feature edges between junctions:
//!    one per B-rep edge.
//! 2. Each chain is thinned once, in 3D, with Douglas-Peucker; junctions always stay. Both faces on
//!    a chain therefore see the same vertices, so no crack or T-junction opens.
//! 3. Only faces with a changed chain are rebuilt: a planar face again from its loops (outer and
//!    holes, by their signed areas in the face plane) with the caller's planar triangulator; a
//!    two-row wall (an engraving's side) as a strip zipping its two thinned rows by arc length.
//!    Any other face keeps its triangles, and so do the chains it touches: they stay exact.
//! 4. Every rebuilt face is checked (loops that neither cross nor come within twice the tolerance
//!    of each other, a triangulation with the loops' own boundary and area), and so is the whole
//!    result (closed and consistently wound, volume within the tolerance's reach). A face or
//!    result that fails a check is not drawn: the face's chains stay exact, or the whole call
//!    returns `None` and the caller keeps the mesh it had.
//!
//! This computes a display mesh only. It decides nothing a model depends on.
use cad_values::Vec3;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type P3 = [f64; 3];
type P2 = [f64; 2];

/// Vertices closer than this fraction of the mesh's longest side are one vertex.
const WELD: f64 = 1e-9;
/// How many times a face that cannot be rebuilt may freeze its chains and the rest be tried again.
const ROUNDS: usize = 4;

/// The planar triangulator the caller supplies: closed loops (the first the outline, the rest
/// holes, none repeating its first point) to the points and counter-clockwise triangles that fill
/// them. The points must be the loops' own, in order, with none added.
pub type Fill<'a> = dyn Fn(&[Vec<[f64; 2]>]) -> Option<(Vec<[f64; 2]>, Vec<[u32; 3]>)> + 'a;

/// What the caller knows of a face's exact surface: `Some(true)` a plane, `Some(false)` not, `None`
/// not known (the mesh decides, strictly).
pub type PlanarHint<'a> = dyn Fn(u32) -> Option<bool> + 'a;

/// A triangle mesh with the B-rep face of each triangle.
#[derive(Clone, Copy, Debug)]
pub struct FaceMesh<'a> {
    /// Vertex positions (faces may repeat a shared vertex; they are welded).
    pub positions: &'a [Vec3],
    /// Triangles as vertex indices, counter-clockwise seen from outside.
    pub triangles: &'a [[u32; 3]],
    /// The face of each triangle.
    pub tri_face: &'a [u32],
}

/// A thinned mesh.
#[derive(Clone, Debug)]
pub struct Simplified {
    /// The vertices still used.
    pub positions: Vec<Vec3>,
    /// Triangles as indices into `positions`.
    pub triangles: Vec<[u32; 3]>,
    /// The face of each triangle: the faces of the input, none lost.
    pub tri_face: Vec<u32>,
    /// The farthest a removed chain vertex lies from the chain that replaced it (at most the
    /// tolerance asked for, and 0 when only collinear points went).
    pub deviation: f64,
}

/// One run of feature edges between junctions.
#[derive(Clone, Debug)]
struct Chain {
    /// Its vertices in order; a closed chain does not repeat its first.
    seq: Vec<u32>,
    closed: bool,
    /// A closed chain whose first vertex is a junction: that vertex stays.
    pinned: bool,
}

/// A mesh's faces and the chains between them, ready to be thinned at a tolerance
/// ([`FaceChains::simplify`]); the work of finding them is done once however many tolerances are
/// tried.
#[derive(Clone, Debug)]
pub struct FaceChains {
    size: f64,
    centre: P3,
    points: Vec<P3>,
    tris: Vec<[u32; 3]>,
    /// Each face's triangles, in the input's order.
    faces: BTreeMap<u32, Vec<[u32; 3]>>,
    /// Each face's boundary as directed edges, the face on their left.
    boundary: BTreeMap<u32, Vec<(u32, u32)>>,
    chains: Vec<Chain>,
    /// Each face's chains, and whether the face runs along the chain's order.
    by_face: BTreeMap<u32, Vec<(usize, bool)>>,
}

fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: P3, b: P3) -> P3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: P3, k: f64) -> P3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: P3, b: P3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P3, b: P3) -> P3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: P3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P3) -> Option<P3> {
    let n = norm(a);
    (n > 0.0 && n.is_finite()).then(|| scale(a, 1.0 / n))
}

/// The distance from `p` to the segment `a`-`b`.
fn point_segment(p: P3, a: P3, b: P3) -> f64 {
    let d = sub(b, a);
    let l2 = dot(d, d);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), d) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    norm(sub(p, add(a, scale(d, t))))
}

fn ekey(a: u32, b: u32) -> (u32, u32) {
    (a.min(b), a.max(b))
}

fn tri_edges(t: [u32; 3]) -> [(u32, u32); 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}

fn chain_indices(pts: &[P3], tol: f64, closed: bool) -> (Vec<bool>, f64) {
    let mut points: Vec<Vec3> = pts.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
    if let Some(p) = points.first().copied().filter(|_| closed) {
        points.push(p);
    }
    let (indices, error) = solidcore_kernel::geom::polyline::simplify_indices(
        &points
            .iter()
            .map(|p| solidcore_kernel::Vec3::new(p.x, p.y, p.z))
            .collect::<Vec<_>>(),
        tol,
    );
    let mut keep = vec![false; pts.len()];
    for i in indices {
        if let Some(k) = keep.get_mut(i) {
            *k = true;
        }
    }
    (keep, error)
}

/// A ring's first point stays through the shared simplifier only because it starts the ring. When it lies
/// within `tolerance` of the line between the kept points either side of it, and so do the points
/// between those, it goes too. Returns how far the points it released are from that line.
fn release_start(pts: &[P3], keep: &mut [bool], tolerance: f64) -> f64 {
    let n = pts.len();
    let kept: Vec<usize> = keep
        .iter()
        .enumerate()
        .filter(|(_, k)| **k)
        .map(|(i, _)| i)
        .collect();
    if kept.len() < 4 || kept.first() != Some(&0) {
        return 0.0;
    }
    let (Some(&prev), Some(&next)) = (kept.last(), kept.get(1)) else {
        return 0.0;
    };
    let (Some(&a), Some(&b)) = (pts.get(prev), pts.get(next)) else {
        return 0.0;
    };
    let mut worst = 0.0_f64;
    let mut i = (prev + 1) % n;
    for _ in 0..n {
        if i == next {
            break;
        }
        let Some(&p) = pts.get(i) else { return 0.0 };
        worst = worst.max(point_segment(p, a, b));
        i = (i + 1) % n;
    }
    if worst > tolerance {
        return 0.0;
    }
    if let Some(k) = keep.first_mut() {
        *k = false;
    }
    worst
}

/// `mesh` thinned to at most `max_triangles` triangles: its faces' outlines and flat faces thinned
/// by the least of `steps` (fractions of the body's size) whose result has few enough triangles and
/// is taken by `accept`. The faces, their ids and the edges' faces are the ones the body has; the
/// edge polylines are thinned to the same tolerance. `None`: no step gets there.
pub fn thin_mesh_to_fit(
    mesh: &cad_mesh::Mesh,
    max_triangles: usize,
    steps: &[f64],
    planar: &PlanarHint<'_>,
    fill: &Fill<'_>,
    accept: &dyn Fn(&cad_mesh::Mesh) -> bool,
) -> Option<cad_mesh::Mesh> {
    let chains = FaceChains::new(&FaceMesh {
        positions: &mesh.positions,
        triangles: &mesh.triangles,
        tri_face: &mesh.tri_face,
    })?;
    let size = chains.size();
    for part in steps {
        let tolerance = (part * size).max(size * 1e-9);
        let Some(thin) = chains.simplify(tolerance, planar, fill) else {
            continue;
        };
        if thin.triangles.len() > max_triangles {
            continue;
        }
        let mut positions = Vec::new();
        let mut normals = Vec::new();
        let mut triangles = Vec::new();
        for t in &thin.triangles {
            let a = *thin.positions.get(t[0] as usize)?;
            let b = *thin.positions.get(t[1] as usize)?;
            let c = *thin.positions.get(t[2] as usize)?;
            let n = unit(cross(
                [b.x - a.x, b.y - a.y, b.z - a.z],
                [c.x - a.x, c.y - a.y, c.z - a.z],
            ))?;
            let i = u32::try_from(positions.len()).ok()?;
            triangles.push([i, i.checked_add(1)?, i.checked_add(2)?]);
            positions.extend([a, b, c]);
            normals.extend([Vec3::new(n[0], n[1], n[2]); 3]);
        }
        let candidate = cad_mesh::Mesh {
            normals,
            positions,
            triangles,
            tri_face: thin.tri_face,
            edges: mesh
                .edges
                .iter()
                .map(|line| simplify_edge(line, tolerance))
                .collect(),
            display_only_edges: mesh.display_only_edges,
            seams: mesh.seams.clone(),
            smooth_edges: mesh.smooth_edges.clone(),
            sharp_edges: mesh.sharp_edges.clone(),
            edge_faces: mesh.edge_faces.clone(),
        };
        if accept(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// A polyline thinned with Douglas-Peucker to within `tolerance` in 3D: its ends stay, and a
/// closed one (first point equal to last) keeps its first point and the one farthest from it.
#[must_use]
fn simplify_edge(points: &[Vec3], tolerance: f64) -> Vec<Vec3> {
    solidcore_kernel::geom::polyline::simplify(
        &points
            .iter()
            .map(|p| solidcore_kernel::Vec3::new(p.x, p.y, p.z))
            .collect::<Vec<_>>(),
        tolerance,
        0.0,
    )
    .into_iter()
    .map(|p| Vec3::new(p.x, p.y, p.z))
    .collect()
}

/// Whether `p` is within `tol` of the triangle. The kernel's closest point is always on the
/// triangle, so a distance it gives is never less than the real one.
fn within_triangle(p: Vec3, triangle: &[Vec3; 3], tol: f64) -> bool {
    let [a, b, c, p] = [triangle[0], triangle[1], triangle[2], p]
        .map(|q| solidcore_kernel::Vec3::new(q.x, q.y, q.z));
    solidcore_kernel::geom::geom_utility::p2::triangle_point_distance(a, b, c, p)
        .is_ok_and(|d| d.distance <= tol)
}

/// The area of a ring (positive counter-clockwise).
fn ring_area(ring: &[P2]) -> f64 {
    let n = ring.len();
    let mut twice = 0.0;
    for i in 0..n {
        let (Some(a), Some(b)) = (ring.get(i), ring.get((i + 1) % n)) else {
            continue;
        };
        twice += a[0] * b[1] - b[0] * a[1];
    }
    twice * 0.5
}

/// Whether `pt` is inside `poly` (crossing number).
fn inside(pt: P2, poly: &[P2]) -> bool {
    let n = poly.len();
    let mut c = false;
    for i in 0..n {
        let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % n)) else {
            continue;
        };
        if (a[1] > pt[1]) != (b[1] > pt[1])
            && pt[0] < (b[0] - a[0]) * (pt[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

fn orient(a: P2, b: P2, c: P2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_segment_2d(p: P2, a: P2, b: P2) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ey) = (p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy));
    (ex * ex + ey * ey).sqrt()
}

/// The distance between segments `a`-`b` and `c`-`d` (0 where they cross or touch).
fn segment_segment_2d(a: P2, b: P2, c: P2, d: P2) -> f64 {
    let (o1, o2, o3, o4) = (
        orient(a, b, c),
        orient(a, b, d),
        orient(c, d, a),
        orient(c, d, b),
    );
    if ((o1 > 0.0 && o2 < 0.0) || (o1 < 0.0 && o2 > 0.0))
        && ((o3 > 0.0 && o4 < 0.0) || (o3 < 0.0 && o4 > 0.0))
    {
        return 0.0;
    }
    point_segment_2d(a, c, d)
        .min(point_segment_2d(b, c, d))
        .min(point_segment_2d(c, a, b))
        .min(point_segment_2d(d, a, b))
}

/// One segment of a loop, for the sweep in [`loops_clear`].
struct Seg {
    a: P2,
    b: P2,
    lp: usize,
    ix: usize,
    n: usize,
    lo: P2,
    hi: P2,
}

/// Whether the loops (rings in a plane) are simple and keep apart: no segment of a loop touches a
/// segment of the same loop that is not its neighbour, no neighbours fold back on each other, and
/// no two segments of different loops come within `clearance`.
fn loops_clear(loops: &[Vec<P2>], clearance: f64, eps: f64) -> bool {
    let mut segs: Vec<Seg> = Vec::new();
    for (lp, ring) in loops.iter().enumerate() {
        let n = ring.len();
        for ix in 0..n {
            let (Some(&a), Some(&b)) = (ring.get(ix), ring.get((ix + 1) % n)) else {
                return false;
            };
            segs.push(Seg {
                a,
                b,
                lp,
                ix,
                n,
                lo: [a[0].min(b[0]), a[1].min(b[1])],
                hi: [a[0].max(b[0]), a[1].max(b[1])],
            });
        }
    }
    segs.sort_by(|p, q| p.lo[0].total_cmp(&q.lo[0]));
    let reach = clearance.max(eps);
    for (i, s) in segs.iter().enumerate() {
        for t in segs.iter().skip(i + 1) {
            if t.lo[0] > s.hi[0] + reach {
                break;
            }
            if t.lo[1] > s.hi[1] + reach || s.lo[1] > t.hi[1] + reach {
                continue;
            }
            if s.lp == t.lp {
                let gap = s.ix.abs_diff(t.ix);
                if gap == 1 || gap + 1 == s.n {
                    // Neighbours share a vertex; they must not run back over each other.
                    let (first, second) = if (s.ix + 1) % s.n == t.ix {
                        (s, t)
                    } else {
                        (t, s)
                    };
                    let d1 = [first.b[0] - first.a[0], first.b[1] - first.a[1]];
                    let d2 = [second.b[0] - second.a[0], second.b[1] - second.a[1]];
                    let along = d1[0] * d2[0] + d1[1] * d2[1];
                    let across = d1[0] * d2[1] - d1[1] * d2[0];
                    let lengths = length_2d(d1[0], d1[1]) * length_2d(d2[0], d2[1]);
                    if along < 0.0 && across.abs() <= 1e-12 * lengths {
                        return false;
                    }
                    continue;
                }
                if segment_segment_2d(s.a, s.b, t.a, t.b) <= eps {
                    return false;
                }
            } else if segment_segment_2d(s.a, s.b, t.a, t.b) <= reach {
                return false;
            }
        }
    }
    true
}

/// The length of the vector `(x, y)`, without the platform's `hypot`.
fn length_2d(x: f64, y: f64) -> f64 {
    (x * x + y * y).sqrt()
}

/// Whether `tris` has exactly the directed boundary edges of `loops` and no directed edge twice.
fn boundary_is(tris: &[[u32; 3]], loops: &[Vec<u32>]) -> bool {
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for t in tris {
        for e in tri_edges(*t) {
            *count.entry(e).or_insert(0) += 1;
        }
    }
    if count.values().any(|c| *c != 1) {
        return false;
    }
    let free: HashSet<(u32, u32)> = count
        .keys()
        .filter(|(a, b)| !count.contains_key(&(*b, *a)))
        .copied()
        .collect();
    let wanted: HashSet<(u32, u32)> = loops
        .iter()
        .flat_map(|lp| {
            lp.iter()
                .zip(lp.iter().cycle().skip(1))
                .map(|(a, b)| (*a, *b))
        })
        .collect();
    free == wanted
}

/// The strip between two polylines that run the same way (`top` and `bottom`), their points
/// matched by arc length; triangles counter-clockwise when the region lies left of `top`.
fn zip_strip(points: &[P3], top: &[u32], bottom: &[u32]) -> Option<Vec<[u32; 3]>> {
    let param = |line: &[u32]| -> Option<Vec<f64>> {
        let mut s = vec![0.0];
        let mut total = 0.0;
        for w in line.windows(2) {
            let a = *points.get(*w.first()? as usize)?;
            let b = *points.get(*w.get(1)? as usize)?;
            total += norm(sub(b, a));
            s.push(total);
        }
        (total > 0.0).then(|| s.into_iter().map(|x| x / total).collect())
    };
    let (pt, pb) = (param(top)?, param(bottom)?);
    let (mut i, mut j) = (0usize, 0usize);
    let mut out = Vec::new();
    while i + 1 < top.len() || j + 1 < bottom.len() {
        let advance_top = if j + 1 >= bottom.len() {
            true
        } else if i + 1 >= top.len() {
            false
        } else {
            pt.get(i + 1)? <= pb.get(j + 1)?
        };
        if advance_top {
            out.push([*top.get(i)?, *top.get(i + 1)?, *bottom.get(j)?]);
            i += 1;
        } else {
            out.push([*top.get(i)?, *bottom.get(j + 1)?, *bottom.get(j)?]);
            j += 1;
        }
    }
    Some(out)
}

impl FaceChains {
    /// The faces and chains of a mesh. `None` when the mesh is not a closed, consistently wound
    /// surface (every edge in exactly two triangles, one each way), which this does not thin.
    #[must_use]
    pub fn new(mesh: &FaceMesh<'_>) -> Option<FaceChains> {
        if mesh.triangles.len() != mesh.tri_face.len() || mesh.triangles.is_empty() {
            return None;
        }
        let raw: Vec<P3> = mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
        if raw.is_empty() || raw.iter().flatten().any(|c| !c.is_finite()) {
            return None;
        }
        let first = *raw.first()?;
        let (lo, hi) = raw.iter().fold((first, first), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
            )
        });
        let span = sub(hi, lo);
        let size = span[0].max(span[1]).max(span[2]);
        if !(size > 0.0 && size.is_finite()) {
            return None;
        }
        let centre = scale(add(lo, hi), 0.5);
        // Weld: one vertex per place, whatever the faces that meet there called it.
        let q = size * WELD;
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        let mut points: Vec<P3> = Vec::new();
        let mut remap: Vec<u32> = Vec::new();
        for p in &raw {
            let key = [
                (p[0] / q).round() as i64,
                (p[1] / q).round() as i64,
                (p[2] / q).round() as i64,
            ];
            let next = u32::try_from(points.len()).ok()?;
            let id = *ids.entry(key).or_insert(next);
            if id == next {
                points.push(*p);
            }
            remap.push(id);
        }
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut faces: BTreeMap<u32, Vec<[u32; 3]>> = BTreeMap::new();
        for (t, f) in mesh.triangles.iter().zip(mesh.tri_face) {
            let a = *remap.get(t[0] as usize)?;
            let b = *remap.get(t[1] as usize)?;
            let c = *remap.get(t[2] as usize)?;
            if a == b || b == c || a == c {
                continue;
            }
            tris.push([a, b, c]);
            faces.entry(*f).or_default().push([a, b, c]);
        }
        if mesh.tri_face.iter().copied().collect::<BTreeSet<_>>() != faces.keys().copied().collect()
        {
            return None;
        }
        if !closed_and_wound(&tris) {
            return None;
        }
        // Each face's boundary, and the feature graph.
        let mut boundary: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
        let mut adj: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        let mut vfaces: HashMap<u32, BTreeSet<u32>> = HashMap::new();
        for (f, ft) in &faces {
            let own: HashSet<(u32, u32)> = ft.iter().flat_map(|t| tri_edges(*t)).collect();
            let edges: Vec<(u32, u32)> = ft
                .iter()
                .flat_map(|t| tri_edges(*t))
                .filter(|(a, b)| !own.contains(&(*b, *a)))
                .collect();
            for (a, b) in &edges {
                adj.entry(*a).or_default().insert(*b);
                adj.entry(*b).or_default().insert(*a);
                vfaces.entry(*a).or_default().insert(*f);
                vfaces.entry(*b).or_default().insert(*f);
            }
            boundary.insert(*f, edges);
        }
        let junction: BTreeSet<u32> = adj
            .iter()
            .filter(|(v, n)| n.len() != 2 || vfaces.get(*v).is_some_and(|f| f.len() >= 3))
            .map(|(v, _)| *v)
            .collect();
        let mut used: HashSet<(u32, u32)> = HashSet::new();
        let mut chains: Vec<Chain> = Vec::new();
        let starts = junction
            .iter()
            .chain(adj.keys().filter(|v| !junction.contains(*v)));
        for start in starts {
            let Some(ns) = adj.get(start) else { continue };
            for nb in ns {
                if used.contains(&ekey(*start, *nb)) {
                    continue;
                }
                let mut seq = walk(*start, *nb, &adj, &junction, &mut used);
                let closed = seq.first() == seq.last();
                if closed {
                    seq.pop();
                    if seq.len() < 3 {
                        return None;
                    }
                } else if !junction.contains(seq.last()?) {
                    return None;
                }
                let pinned = closed && junction.contains(seq.first()?);
                chains.push(Chain {
                    seq,
                    closed,
                    pinned,
                });
            }
        }
        let mut edge_at: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
        for (ci, c) in chains.iter().enumerate() {
            let n = c.seq.len();
            let m = if c.closed { n } else { n - 1 };
            for i in 0..m {
                let a = *c.seq.get(i)?;
                let b = *c.seq.get((i + 1) % n)?;
                edge_at.insert(ekey(a, b), (ci, i));
            }
        }
        let mut by_face: BTreeMap<u32, Vec<(usize, bool)>> = BTreeMap::new();
        for (f, edges) in &boundary {
            let mut mine: BTreeMap<usize, bool> = BTreeMap::new();
            for (a, b) in edges {
                let (ci, i) = *edge_at.get(&ekey(*a, *b))?;
                let forward = *chains.get(ci)?.seq.get(i)? == *a;
                // A chain a face runs along both ways is not a face boundary.
                if mine.insert(ci, forward).is_some_and(|old| old != forward) {
                    return None;
                }
            }
            by_face.insert(*f, mine.into_iter().collect());
        }
        Some(FaceChains {
            size,
            centre,
            points,
            tris,
            faces,
            boundary,
            chains,
            by_face,
        })
    }

    /// The mesh's longest side, in the mesh's units (what a tolerance is usually a part of).
    #[must_use]
    pub fn size(&self) -> f64 {
        self.size
    }

    /// The mesh with every chain thinned to within `tolerance` (a floor of a billionth of the
    /// mesh's size keeps it from asking for less than the arithmetic can tell), the faces that
    /// changed rebuilt, and the rest as they were. `planar` says what is known of a face's exact
    /// surface; `fill` triangulates a planar face's loops. `None` when the result fails a check;
    /// the caller then keeps the mesh it has.
    #[must_use]
    pub fn simplify(
        &self,
        tolerance: f64,
        planar: &PlanarHint<'_>,
        fill: &Fill<'_>,
    ) -> Option<Simplified> {
        if !tolerance.is_finite() {
            return None;
        }
        let tol = tolerance.max(self.size * 1e-9);
        let mut dps: Vec<Vec<u32>> = Vec::new();
        let mut devs: Vec<f64> = Vec::new();
        for c in &self.chains {
            let pts: Vec<P3> = c
                .seq
                .iter()
                .map(|v| self.points.get(*v as usize).copied())
                .collect::<Option<_>>()?;
            let (mut keep, mut dev) = if c.closed {
                chain_indices(&pts, tol, true)
            } else {
                chain_indices(&pts, tol, false)
            };
            if c.closed && !c.pinned {
                dev = dev.max(release_start(&pts, &mut keep, tol));
            }
            let mut kept: Vec<u32> = c
                .seq
                .iter()
                .zip(&keep)
                .filter_map(|(v, k)| k.then_some(*v))
                .collect();
            // A closed chain thinned below a triangle is no loop: it stays as it was.
            if c.closed && kept.len() < 3 {
                kept.clone_from(&c.seq);
                dev = 0.0;
            }
            dps.push(kept);
            devs.push(dev);
        }
        let mut frozen = vec![false; self.chains.len()];
        let originals: Vec<&[u32]> = self.chains.iter().map(|c| c.seq.as_slice()).collect();
        for _ in 0..ROUNDS {
            let kept: Vec<&[u32]> = self
                .chains
                .iter()
                .zip(&dps)
                .zip(&frozen)
                .map(|((c, d), z)| if *z { c.seq.as_slice() } else { d.as_slice() })
                .collect();
            let moved: Vec<bool> = kept
                .iter()
                .zip(&originals)
                .map(|(k, o)| k.len() != o.len())
                .collect();
            let changed = |ci: usize| moved.get(ci).copied().unwrap_or(false);
            let mut rebuilt: BTreeMap<u32, Vec<[u32; 3]>> = BTreeMap::new();
            let mut freeze: Vec<usize> = Vec::new();
            for (f, fcs) in &self.by_face {
                if !fcs.iter().any(|(ci, _)| changed(*ci)) {
                    continue;
                }
                match self.rebuild(*f, fcs, &kept, &originals, tol, planar, fill) {
                    Some(t) => {
                        rebuilt.insert(*f, t);
                    }
                    None => freeze.extend(fcs.iter().map(|(ci, _)| *ci).filter(|ci| changed(*ci))),
                }
            }
            if freeze.is_empty() {
                let deviation = devs
                    .iter()
                    .zip(&frozen)
                    .filter(|(_, z)| !**z)
                    .fold(0.0_f64, |m, (d, _)| m.max(*d));
                return self.assemble(&rebuilt, deviation, tol);
            }
            for ci in freeze {
                if let Some(z) = frozen.get_mut(ci) {
                    *z = true;
                }
            }
        }
        None
    }

    fn point(&self, v: u32) -> Option<P3> {
        self.points.get(v as usize).copied()
    }

    /// A face's loops, from its chains as kept.
    fn loops(&self, fcs: &[(usize, bool)], kept: &[&[u32]]) -> Option<Vec<Vec<u32>>> {
        let mut next: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (ci, forward) in fcs {
            let chain = self.chains.get(*ci)?;
            let mut seq: Vec<u32> = kept.get(*ci)?.to_vec();
            if chain.closed {
                seq.push(*seq.first()?);
            }
            if !forward {
                seq.reverse();
            }
            for w in seq.windows(2) {
                next.entry(*w.first()?).or_default().push(*w.get(1)?);
            }
        }
        // Every vertex must have one way on: a boundary pinched at a vertex is not rebuilt.
        if next.values().any(|n| n.len() != 1) {
            return None;
        }
        let total = next.len();
        let mut loops = Vec::new();
        let mut seen: HashSet<u32> = HashSet::new();
        for start in next.keys() {
            if seen.contains(start) {
                continue;
            }
            let mut lp = vec![*start];
            seen.insert(*start);
            let mut cur = *next.get(start)?.first()?;
            while cur != *start {
                if !seen.insert(cur) || lp.len() > total {
                    return None;
                }
                lp.push(cur);
                cur = *next.get(&cur)?.first()?;
            }
            loops.push(lp);
        }
        Some(loops)
    }

    /// Whether face `f`, with triangles `old`, is a plane, by what the caller knows and the mesh.
    fn is_planar(&self, f: u32, old: &[[u32; 3]], planar: &PlanarHint<'_>) -> bool {
        let tol = match planar(f) {
            Some(false) => return false,
            Some(true) => self.size * 1e-5,
            None => self.size * 1e-8,
        };
        let Some(n) = self.face_normal(old).and_then(unit) else {
            return false;
        };
        let mut offset: Option<f64> = None;
        for v in old.iter().flatten() {
            let Some(p) = self.point(*v) else {
                return false;
            };
            let d = dot(n, p);
            let o = *offset.get_or_insert(d);
            if (d - o).abs() > tol {
                return false;
            }
        }
        true
    }

    /// Twice the area vector of a set of triangles.
    fn face_normal(&self, tris: &[[u32; 3]]) -> Option<P3> {
        let mut sum = [0.0; 3];
        for t in tris {
            let (a, b, c) = (self.point(t[0])?, self.point(t[1])?, self.point(t[2])?);
            sum = add(sum, cross(sub(b, a), sub(c, a)));
        }
        Some(sum)
    }

    fn rebuild(
        &self,
        f: u32,
        fcs: &[(usize, bool)],
        kept: &[&[u32]],
        originals: &[&[u32]],
        tol: f64,
        planar: &PlanarHint<'_>,
        fill: &Fill<'_>,
    ) -> Option<Vec<[u32; 3]>> {
        let old = self.faces.get(&f)?;
        let loops = self.loops(fcs, kept)?;
        let tris = if self.is_planar(f, old, planar) {
            let before = self.loops(fcs, originals)?;
            self.rebuild_planar(old, &loops, &before, tol, fill)?
        } else {
            self.rebuild_wall(f, old, &loops, tol)?
        };
        (!tris.is_empty() && boundary_is(&tris, &loops)).then_some(tris)
    }

    /// A planar face again from its loops: outlines and holes by signed area in its plane, holes
    /// to the smallest outline round them, each group filled by the caller's triangulator.
    fn rebuild_planar(
        &self,
        old: &[[u32; 3]],
        loops: &[Vec<u32>],
        before: &[Vec<u32>],
        tol: f64,
        fill: &Fill<'_>,
    ) -> Option<Vec<[u32; 3]>> {
        let n_dir = self.face_normal(old)?;
        let n = unit(n_dir)?;
        let helper = if n[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let u = unit(cross(n, helper))?;
        let v = cross(n, u);
        let origin = self.point(*loops.first()?.first()?)?;
        let project = |ids: &[u32]| -> Option<Vec<P2>> {
            ids.iter()
                .map(|id| {
                    let d = sub(self.point(*id)?, origin);
                    Some([dot(d, u), dot(d, v)])
                })
                .collect()
        };
        let rings: Vec<Vec<P2>> = loops.iter().map(|l| project(l)).collect::<Option<_>>()?;
        let eps = self.size * 1e-12;
        if !loops_clear(&rings, 0.0, eps) {
            return None;
        }
        // The loops of each other face may not come within twice the tolerance of one another
        // before they were thinned, or thinning could carry one across another.
        if before.len() > 1 {
            let was: Vec<Vec<P2>> = before.iter().map(|l| project(l)).collect::<Option<_>>()?;
            if !loops_clear(&was, 2.0 * tol, eps) {
                return None;
            }
        }
        let areas: Vec<f64> = rings.iter().map(|r| ring_area(r)).collect();
        let tiny = self.size * self.size * 1e-12;
        if areas.iter().any(|a| a.abs() <= tiny) {
            return None;
        }
        let was_area = dot(n_dir, n) * 0.5;
        let now_area: f64 = areas.iter().sum();
        let perimeter: f64 = rings
            .iter()
            .map(|r| {
                (0..r.len())
                    .filter_map(|i| {
                        let (a, b) = (r.get(i)?, r.get((i + 1) % r.len())?);
                        Some(length_2d(b[0] - a[0], b[1] - a[1]))
                    })
                    .sum::<f64>()
            })
            .sum();
        if (now_area - was_area).abs() > 2.0 * tol * perimeter + self.size * self.size * 1e-9 {
            return None;
        }
        // Group: each outline (positive area) with the holes inside it.
        let outers: Vec<usize> = (0..rings.len())
            .filter(|i| areas.get(*i).is_some_and(|a| *a > 0.0))
            .collect();
        let mut groups: Vec<(usize, Vec<usize>)> =
            outers.iter().map(|o| (*o, Vec::new())).collect();
        if groups.is_empty() {
            return None;
        }
        for (h, a) in areas.iter().enumerate() {
            if *a > 0.0 {
                continue;
            }
            let probe = *rings.get(h)?.first()?;
            let owner = groups
                .iter()
                .enumerate()
                .filter(|(_, (o, _))| rings.get(*o).is_some_and(|r| inside(probe, r)))
                .min_by(|(_, (p, _)), (_, (q, _))| {
                    let ap = areas.get(*p).copied().unwrap_or(f64::INFINITY);
                    let aq = areas.get(*q).copied().unwrap_or(f64::INFINITY);
                    ap.total_cmp(&aq)
                })
                .map(|(g, _)| g)?;
            groups.get_mut(owner)?.1.push(h);
        }
        let mut out = Vec::new();
        for (outer, holes) in &groups {
            let members: Vec<usize> = std::iter::once(*outer)
                .chain(holes.iter().copied())
                .collect();
            let polys: Vec<Vec<P2>> = members
                .iter()
                .map(|m| rings.get(*m).cloned())
                .collect::<Option<_>>()?;
            let ids: Vec<u32> = members
                .iter()
                .map(|m| loops.get(*m).cloned())
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect();
            let (pts, tr) = fill(&polys)?;
            if pts.len() != ids.len() {
                return None;
            }
            let want: f64 = members.iter().filter_map(|m| areas.get(*m)).sum();
            let mut got = 0.0;
            for t in &tr {
                let (a, b, c) = (
                    *pts.get(t[0] as usize)?,
                    *pts.get(t[1] as usize)?,
                    *pts.get(t[2] as usize)?,
                );
                let area = orient(a, b, c) * 0.5;
                if area < -tiny {
                    return None;
                }
                got += area;
                out.push([
                    *ids.get(t[0] as usize)?,
                    *ids.get(t[1] as usize)?,
                    *ids.get(t[2] as usize)?,
                ]);
            }
            if (got - want).abs() > 1e-6 * want.abs() + tiny {
                return None;
            }
        }
        Some(out)
    }

    /// A wall of two rows of vertices (an engraving's side) again as a strip between its rows.
    fn rebuild_wall(
        &self,
        f: u32,
        old: &[[u32; 3]],
        loops: &[Vec<u32>],
        tol: f64,
    ) -> Option<Vec<[u32; 3]>> {
        // The rows are the two sides of the strip's cross edges: colour the vertices so every
        // edge inside the face joins different colours. A vertex off the boundary, or an odd
        // cycle, is not a two-row wall.
        let own: HashSet<(u32, u32)> = old.iter().flat_map(|t| tri_edges(*t)).collect();
        let mut cross_to: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (a, b) in &own {
            if own.contains(&(*b, *a)) {
                cross_to.entry(*a).or_default().push(*b);
            }
        }
        let on_boundary: BTreeSet<u32> = self
            .boundary
            .get(&f)?
            .iter()
            .flat_map(|(a, b)| [*a, *b])
            .collect();
        let all: BTreeSet<u32> = old.iter().flatten().copied().collect();
        if all != on_boundary {
            return self.rebuild_ruled_wall(old, loops, tol);
        }
        let mut row: HashMap<u32, bool> = HashMap::new();
        for start in &all {
            if row.contains_key(start) {
                continue;
            }
            row.insert(*start, false);
            let mut stack = vec![*start];
            while let Some(v) = stack.pop() {
                let mine = *row.get(&v)?;
                let Some(ws) = cross_to.get(&v) else { continue };
                for w in ws {
                    match row.get(w) {
                        Some(r) if *r == mine => return None,
                        Some(_) => {}
                        None => {
                            row.insert(*w, !mine);
                            stack.push(*w);
                        }
                    }
                }
            }
        }
        let points = self.points.as_slice();
        let out = match loops {
            [lp] => {
                let n = lp.len();
                let shade = |i: usize| lp.get(i % n).and_then(|v| row.get(v).copied());
                let start = (0..n).find(|i| shade(*i) != shade(i + n - 1))?;
                let turned: Vec<u32> = (0..n)
                    .filter_map(|i| lp.get((start + i) % n).copied())
                    .collect();
                let first = row.get(turned.first()?).copied()?;
                let split = turned
                    .iter()
                    .position(|v| row.get(v).copied() != Some(first))?;
                let (top, rest) = (turned.get(..split)?, turned.get(split..)?);
                if top.len() < 2
                    || rest.len() < 2
                    || rest.iter().any(|v| row.get(v).copied() == Some(first))
                {
                    return None;
                }
                let bottom: Vec<u32> = rest.iter().rev().copied().collect();
                zip_strip(points, top, &bottom)
            }
            [a, b] => {
                let one = |lp: &[u32]| -> Option<bool> {
                    let r = row.get(lp.first()?).copied()?;
                    lp.iter()
                        .all(|v| row.get(v).copied() == Some(r))
                        .then_some(r)
                };
                if one(a)? == one(b)? {
                    return None;
                }
                let anchor = self.point(*a.first()?)?;
                let near = (0..b.len())
                    .filter_map(|j| Some((norm(sub(self.point(*b.get(j)?)?, anchor)), j)))
                    .min_by(|p, q| p.0.total_cmp(&q.0))?
                    .1;
                let mut top: Vec<u32> = a.clone();
                top.push(*a.first()?);
                let mut bottom: Vec<u32> = (0..b.len())
                    .filter_map(|i| b.get((near + i) % b.len()).copied())
                    .collect();
                bottom.push(*bottom.first()?);
                bottom.reverse();
                zip_strip(points, &top, &bottom)
            }
            _ => None,
        }?;
        let targets: Vec<[Vec3; 3]> = out
            .iter()
            .map(|t| {
                [t[0], t[1], t[2]].map(|i| {
                    self.points
                        .get(i as usize)
                        .map(|p| Vec3::new(p[0], p[1], p[2]))
                })
            })
            .map(|t| Some([t[0]?, t[1]?, t[2]?]))
            .collect::<Option<_>>()?;
        for t in old {
            let p = |i| self.point(i).map(|p| Vec3::new(p[0], p[1], p[2]));
            let mut stack = vec![([p(t[0])?, p(t[1])?, p(t[2])?], 0)];
            while let Some((tri, depth)) = stack.pop() {
                // Distance to a convex triangle is convex: one target must cover
                // all three vertices to certify the entire source triangle.
                if targets
                    .iter()
                    .any(|q| tri.iter().all(|p| within_triangle(*p, q, tol)))
                {
                    continue;
                }
                if depth == 12 {
                    return None;
                }
                let [a, b, c] = tri;
                let (ab, bc, ca) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
                stack.extend(
                    [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]].map(|t| (t, depth + 1)),
                );
            }
        }
        Some(out)
    }

    /// An extruded closed rim may have interior lattice and refinement nodes. Certify
    /// each old triangle against a convex strip panel, rather than requiring two rows.
    /// Distance to a convex panel is convex, so checking the three vertices bounds
    /// the entire triangle, including triangles with interior axial nodes.
    fn rebuild_ruled_wall(
        &self,
        old: &[[u32; 3]],
        loops: &[Vec<u32>],
        tol: f64,
    ) -> Option<Vec<[u32; 3]>> {
        let [a, b] = loops else { return None };
        if a.len() < 3 || a.len() != b.len() {
            return None;
        }
        let anchor = self.point(*a.first()?)?;
        let near = (0..b.len())
            .filter_map(|j| Some((norm(sub(self.point(*b.get(j)?)?, anchor)), j)))
            .min_by(|p, q| p.0.total_cmp(&q.0))?
            .1;
        let bottom: Vec<u32> = (0..b.len())
            .filter_map(|i| b.get((near + b.len() - i) % b.len()).copied())
            .collect();
        let shift = sub(self.point(*bottom.first()?)?, anchor);
        let tiny = self.size * WELD;
        for (u, v) in a.iter().zip(&bottom) {
            if norm(sub(sub(self.point(*v)?, self.point(*u)?), shift)) > tiny {
                return None;
            }
        }
        let mut panels = Vec::new();
        let mut out = Vec::new();
        for i in 0..a.len() {
            let j = (i + 1) % a.len();
            let (u, v, w, x) = (*a.get(i)?, *a.get(j)?, *bottom.get(j)?, *bottom.get(i)?);
            let p = self.point(u)?;
            let edge = sub(self.point(v)?, p);
            let normal = cross(edge, shift);
            let det = dot(normal, normal);
            if det <= tiny * tiny * tiny * tiny {
                return None;
            }
            panels.push((p, edge, normal, det));
            out.extend([[u, v, x], [v, w, x]]);
        }
        for t in old {
            let mut covered = false;
            for (p, edge, normal, det) in &panels {
                let [a, b, c] = *t;
                let old_normal = cross(
                    sub(self.point(b)?, self.point(a)?),
                    sub(self.point(c)?, self.point(a)?),
                );
                if dot(old_normal, *normal) <= 0.0 {
                    continue;
                }
                let mut fits = true;
                for v in t {
                    let d = sub(self.point(*v)?, *p);
                    // Orthogonal projection onto the parallelogram in its own basis.
                    let u = dot(cross(d, shift), *normal) / det;
                    let v = dot(cross(*edge, d), *normal) / det;
                    let q = add(
                        *p,
                        add(
                            scale(*edge, u.clamp(0.0, 1.0)),
                            scale(shift, v.clamp(0.0, 1.0)),
                        ),
                    );
                    if norm(sub(add(*p, d), q)) > tol {
                        fits = false;
                        break;
                    }
                }
                if fits {
                    covered = true;
                    break;
                }
            }
            if !covered {
                return None;
            }
        }
        Some(out)
    }

    /// The thinned mesh: rebuilt faces in place of the old, the rest as they were, the unused
    /// vertices gone, and the whole checked.
    fn assemble(
        &self,
        rebuilt: &BTreeMap<u32, Vec<[u32; 3]>>,
        deviation: f64,
        tol: f64,
    ) -> Option<Simplified> {
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut tri_face: Vec<u32> = Vec::new();
        for (f, old) in &self.faces {
            let now = rebuilt.get(f).unwrap_or(old);
            if now.is_empty() {
                return None;
            }
            tris.extend(now.iter().copied());
            tri_face.extend(std::iter::repeat_n(*f, now.len()));
        }
        if tris
            .iter()
            .any(|t| t[0] == t[1] || t[1] == t[2] || t[0] == t[2])
            || !closed_and_wound(&tris)
        {
            return None;
        }
        let volume = |ts: &[[u32; 3]]| -> Option<(f64, f64)> {
            let (mut v, mut a) = (0.0, 0.0);
            for t in ts {
                let p = sub(self.point(t[0])?, self.centre);
                let q = sub(self.point(t[1])?, self.centre);
                let r = sub(self.point(t[2])?, self.centre);
                v += dot(p, cross(q, r)) / 6.0;
                a += norm(cross(sub(q, p), sub(r, p))) * 0.5;
            }
            Some((v, a))
        };
        let (v0, area) = volume(&self.tris)?;
        let (v1, _) = volume(&tris)?;
        if (v1 - v0).abs() > 2.0 * tol * area + self.size * self.size * self.size * 1e-9 {
            return None;
        }
        let used: BTreeSet<u32> = tris.iter().flatten().copied().collect();
        let index: HashMap<u32, u32> = used
            .iter()
            .enumerate()
            .filter_map(|(i, v)| Some((*v, u32::try_from(i).ok()?)))
            .collect();
        let positions: Vec<Vec3> = used
            .iter()
            .map(|v| self.point(*v).map(|p| Vec3::new(p[0], p[1], p[2])))
            .collect::<Option<_>>()?;
        let triangles: Vec<[u32; 3]> = tris
            .iter()
            .map(|t| Some([*index.get(&t[0])?, *index.get(&t[1])?, *index.get(&t[2])?]))
            .collect::<Option<_>>()?;
        Some(Simplified {
            positions,
            triangles,
            tri_face,
            deviation,
        })
    }
}

/// Whether every edge of `tris` is in exactly two triangles, one each way.
fn closed_and_wound(tris: &[[u32; 3]]) -> bool {
    let mut dir: HashMap<(u32, u32), u32> = HashMap::new();
    for t in tris {
        for e in tri_edges(*t) {
            *dir.entry(e).or_insert(0) += 1;
        }
    }
    dir.values().all(|c| *c == 1) && dir.keys().all(|(a, b)| dir.contains_key(&(*b, *a)))
}

/// The chain of unused feature edges from `start` through `nb`, up to the next junction (or back
/// to `start`).
fn walk(
    start: u32,
    nb: u32,
    adj: &BTreeMap<u32, BTreeSet<u32>>,
    junction: &BTreeSet<u32>,
    used: &mut HashSet<(u32, u32)>,
) -> Vec<u32> {
    let mut chain = vec![start, nb];
    used.insert(ekey(start, nb));
    while let Some(&last) = chain.last() {
        if junction.contains(&last) || last == start {
            break;
        }
        let Some(next) = adj
            .get(&last)
            .and_then(|ns| ns.iter().copied().find(|w| !used.contains(&ekey(last, *w))))
        else {
            break;
        };
        used.insert(ekey(last, next));
        chain.push(next);
    }
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuilt_mesh_normals_follow_the_faces() {
        let mesh = cad_mesh::Mesh {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            tri_face: vec![0, 1, 2, 3],
            ..Default::default()
        };
        let thin =
            thin_mesh_to_fit(&mesh, 4, &[0.], &|_| Some(true), &|_| None, &|_| true).unwrap();
        // The tetrahedron's first three faces point along -Z, -Y, and -X.
        for (face, normal) in [(0, -Vec3::Z), (1, -Vec3::Y), (2, -Vec3::X)] {
            for (tri, id) in thin.triangles.iter().zip(&thin.tri_face) {
                if *id == face {
                    for i in tri {
                        assert_eq!(thin.normals[*i as usize], normal);
                    }
                }
            }
        }
    }

    #[test]
    fn two_row_wall_certifies_twist_and_planar_stations() {
        for twisted in [false, true] {
            // Bottom square has midpoints; the top square is sheared in XY.
            let bottom = [
                [0., 0., 0.],
                [0.5, 0., 0.],
                [1., 0., 0.],
                [1., 0.5, 0.],
                [1., 1., 0.],
                [0.5, 1., 0.],
                [0., 1., 0.],
                [0., 0.5, 0.],
            ];
            let mut points = bottom.to_vec();
            for i in [0, 2, 4, 6] {
                let [x, y, _] = bottom[i];
                points.push(if twisted {
                    [x + y / 4., y + x / 4., 1.]
                } else {
                    [x, y, 1.]
                });
            }
            let mut old = Vec::new();
            for i in 0..4_u32 {
                let a = 2 * i;
                let m = a + 1;
                let b = (a + 2) % 8;
                let t = 8 + i;
                let u = 8 + (i + 1) % 4;
                old.extend([[a, m, u], [m, b, u], [a, u, t]]);
            }
            let boundary = BTreeMap::from([(
                0,
                (0..8)
                    .map(|i| (i, (i + 1) % 8))
                    .chain((8..12).map(|i| (i, 8 + (i - 8 + 3) % 4)))
                    .collect(),
            )]);
            let chains = FaceChains {
                size: 2.,
                centre: [0.; 3],
                points,
                tris: old.clone(),
                faces: BTreeMap::from([(0, old.clone())]),
                boundary,
                chains: Vec::new(),
                by_face: BTreeMap::new(),
            };
            let result =
                chains.rebuild_wall(0, &old, &[vec![0, 2, 4, 6], vec![8, 11, 10, 9]], 0.001);
            if twisted {
                assert!(result.is_none());
            } else {
                assert_eq!(result.unwrap().len(), 8);
            }
        }
    }

    #[test]
    fn welding_refuses_to_erase_a_tiny_closed_piece() {
        // Two tetrahedra: the first spans one unit; the second's four
        // corners share a weld cell but have distinct face IDs.
        let mut positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        positions.extend([
            Vec3::new(2., 0., 0.),
            Vec3::new(2. + 1e-10, 0., 0.),
            Vec3::new(2., 1e-10, 0.),
            Vec3::new(2., 0., 1e-10),
        ]);
        let tetra = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let mut triangles = tetra.to_vec();
        triangles.extend(tetra.map(|t| t.map(|i| i + 4)));
        assert!(FaceChains::new(&FaceMesh {
            positions: &positions,
            triangles: &triangles,
            tri_face: &[0, 1, 2, 3, 4, 5, 6, 7]
        })
        .is_none());
    }

    #[test]
    fn a_cylindrical_wall_with_interior_nodes_is_rebuilt_and_keeps_volume() {
        // The mesher evaluates interior UV seeds on the cylinder, including axial
        // rows and angular stations absent from the rims retained by thinning.
        let n = 32_u32;
        let mut positions = Vec::new();
        for z in [0.0, 4.0, 8.0] {
            for i in 0..n {
                let angle = std::f64::consts::TAU * f64::from(i) / f64::from(n);
                positions.push(Vec3::new(
                    1.5 * cad_geom::det::cos(angle),
                    1.5 * cad_geom::det::sin(angle),
                    z,
                ));
            }
        }
        positions.extend([Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 8.0)]);
        let mut triangles = Vec::new();
        let mut tri_face = Vec::new();
        for row in 0..2 {
            for i in 0..n {
                let j = (i + 1) % n;
                let (a, b, c, d) = (
                    row * n + i,
                    row * n + j,
                    (row + 1) * n + i,
                    (row + 1) * n + j,
                );
                triangles.extend([[a, b, c], [b, d, c]]);
                tri_face.extend([0, 0]);
            }
        }
        for i in 0..n {
            let j = (i + 1) % n;
            triangles.extend([[96, j, i], [97, 64 + i, 64 + j]]);
            tri_face.extend([1, 2]);
        }
        let chains = FaceChains::new(&FaceMesh {
            positions: &positions,
            triangles: &triangles,
            tri_face: &tri_face,
        })
        .unwrap();
        // Rebuild the unthinned rims first: axial nodes disappear with no volume
        // change. Each strip panel is the same planar rectangle as before.
        let old = chains.faces.get(&0).unwrap();
        let loops = chains
            .loops(
                chains.by_face.get(&0).unwrap(),
                &chains
                    .chains
                    .iter()
                    .map(|c| c.seq.as_slice())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        let wall = chains.rebuild_wall(0, old, &loops, 0.001).unwrap();
        assert_eq!(wall.len(), 64);
        let rebuilt = BTreeMap::from([(0, wall)]);
        let result = chains.assemble(&rebuilt, 0.0, 0.001).unwrap();
        let volume = |ps: &[Vec3], ts: &[[u32; 3]]| -> f64 {
            ts.iter()
                .map(|t| {
                    let p = ps[t[0] as usize];
                    let q = ps[t[1] as usize];
                    let r = ps[t[2] as usize];
                    dot([p.x, p.y, p.z], cross([q.x, q.y, q.z], [r.x, r.y, r.z])) / 6.0
                })
                .sum()
        };
        let expected = f64::from(n)
            * 1.5
            * 1.5
            * cad_geom::det::sin(std::f64::consts::TAU / f64::from(n))
            * 8.0
            / 2.0;
        assert!((volume(&result.positions, &result.triangles) - expected).abs() < 1e-10);

        // Removing alternate angular stations bounds the cylindrical sag by
        // r(1-cos(pi/16)) < 0.03; interior nodes must fit those new panels too.
        let thinned: Vec<Vec<u32>> = loops
            .iter()
            .map(|lp| lp.iter().step_by(2).copied().collect())
            .collect();
        assert_eq!(
            chains.rebuild_wall(0, old, &thinned, 0.03).unwrap().len(),
            32
        );
        assert!(chains.rebuild_wall(0, old, &thinned, 0.001).is_none());
    }
}

#[cfg(test)]
mod integration_tests {
    use super::{FaceChains, FaceMesh};
    use cad_values::Vec3;
    /// A closed mesh made of single triangles with a vertex each (so welding has work to do),
    /// the way a display mesh of many faces looks.
    #[derive(Default)]
    struct Solid {
        positions: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
        tri_face: Vec<u32>,
    }

    type Pt = [f64; 3];

    impl Solid {
        fn tri(&mut self, face: u32, a: Pt, b: Pt, c: Pt) {
            let base = self.positions.len() as u32;
            self.positions
                .extend([a, b, c].map(|p| Vec3::new(p[0], p[1], p[2])));
            self.triangles.push([base, base + 1, base + 2]);
            self.tri_face.push(face);
        }

        /// A rectangle of `nu` by `nv` cells (each two triangles) from `o`, steps `u` and `v`
        /// (`u x v` points out of the solid), minus the cells `skip` names.
        fn patch(
            &mut self,
            face: u32,
            o: Pt,
            u: Pt,
            v: Pt,
            nu: usize,
            nv: usize,
            skip: &dyn Fn(usize, usize) -> bool,
        ) {
            let at = |i: usize, j: usize| -> Pt {
                let (i, j) = (i as f64, j as f64);
                [
                    o[0] + u[0] * i + v[0] * j,
                    o[1] + u[1] * i + v[1] * j,
                    o[2] + u[2] * i + v[2] * j,
                ]
            };
            for i in 0..nu {
                for j in 0..nv {
                    if skip(i, j) {
                        continue;
                    }
                    let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                    self.tri(face, a, b, c);
                    self.tri(face, a, c, d);
                }
            }
        }

        fn mesh(&self) -> FaceMesh<'_> {
            FaceMesh {
                positions: &self.positions,
                triangles: &self.triangles,
                tri_face: &self.tri_face,
            }
        }
    }

    const S: f64 = 0.25;

    /// A 3 x 3 x 1 plate meshed in cells of 0.25 (many collinear points along every outline) with
    /// a rectangular pocket 0.5 deep cut from its top: the cells `i0..i1` by `j0..j1` of the top.
    /// Faces: 0 bottom, 1 top (with the pocket as a hole), 2 to 5 sides, 6 to 9 pocket walls,
    /// 10 pocket floor. Volume 9 less the pocket's.
    fn plate(i0: usize, i1: usize, j0: usize, j1: usize) -> Solid {
        let mut m = Solid::default();
        let none = |_: usize, _: usize| false;
        let (x0, x1, y0, y1) = (i0 as f64 * S, i1 as f64 * S, j0 as f64 * S, j1 as f64 * S);
        let zf = 1.0 - 2.0 * S;
        m.patch(0, [0.0; 3], [0.0, S, 0.0], [S, 0.0, 0.0], 12, 12, &none);
        m.patch(
            1,
            [0.0, 0.0, 1.0],
            [S, 0.0, 0.0],
            [0.0, S, 0.0],
            12,
            12,
            &|i, j| (i0..i1).contains(&i) && (j0..j1).contains(&j),
        );
        m.patch(2, [0.0; 3], [0.0, 0.0, S], [0.0, S, 0.0], 4, 12, &none);
        m.patch(
            3,
            [3.0, 0.0, 0.0],
            [0.0, S, 0.0],
            [0.0, 0.0, S],
            12,
            4,
            &none,
        );
        m.patch(4, [0.0; 3], [S, 0.0, 0.0], [0.0, 0.0, S], 12, 4, &none);
        m.patch(
            5,
            [0.0, 3.0, 0.0],
            [0.0, 0.0, S],
            [S, 0.0, 0.0],
            4,
            12,
            &none,
        );
        m.patch(
            6,
            [x0, y0, zf],
            [0.0, S, 0.0],
            [0.0, 0.0, S],
            j1 - j0,
            2,
            &none,
        );
        m.patch(
            7,
            [x1, y0, zf],
            [0.0, 0.0, S],
            [0.0, S, 0.0],
            2,
            j1 - j0,
            &none,
        );
        m.patch(
            8,
            [x0, y0, zf],
            [0.0, 0.0, S],
            [S, 0.0, 0.0],
            2,
            i1 - i0,
            &none,
        );
        m.patch(
            9,
            [x0, y1, zf],
            [S, 0.0, 0.0],
            [0.0, 0.0, S],
            i1 - i0,
            2,
            &none,
        );
        m.patch(
            10,
            [x0, y0, zf],
            [S, 0.0, 0.0],
            [0.0, S, 0.0],
            i1 - i0,
            j1 - j0,
            &none,
        );
        m
    }

    /// An eight-sided prism (radius about 2, height 3) whose rims have `k` points along each
    /// side: faces 0 bottom, 1 top, 2 the side, one curved-looking wall of two rows.
    fn prism(k: usize) -> Solid {
        let corners: [[f64; 2]; 8] = [
            [2.0, 1.0],
            [1.0, 2.0],
            [-1.0, 2.0],
            [-2.0, 1.0],
            [-2.0, -1.0],
            [-1.0, -2.0],
            [1.0, -2.0],
            [2.0, -1.0],
        ];
        let n = corners.len() * k;
        let rim = |i: usize, z: f64| -> Pt {
            let (a, b) = (corners[(i / k) % 8], corners[(i / k + 1) % 8]);
            let t = (i % k) as f64 / k as f64;
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, z]
        };
        let mut m = Solid::default();
        for i in 0..n {
            m.tri(0, [0.0, 0.0, 0.0], rim(i + 1, 0.0), rim(i, 0.0));
            m.tri(1, [0.0, 0.0, 3.0], rim(i, 3.0), rim(i + 1, 3.0));
            m.tri(2, rim(i, 0.0), rim(i + 1, 0.0), rim(i + 1, 3.0));
            m.tri(2, rim(i, 0.0), rim(i + 1, 3.0), rim(i, 3.0));
        }
        m
    }

    fn volume(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
        triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| positions[i as usize]);
                let cross = [
                    b.y * c.z - b.z * c.y,
                    b.z * c.x - b.x * c.z,
                    b.x * c.y - b.y * c.x,
                ];
                (a.x * cross[0] + a.y * cross[1] + a.z * cross[2]) / 6.0
            })
            .sum()
    }

    fn area_of(positions: &[Vec3], triangles: &[[u32; 3]], tri_face: &[u32], face: u32) -> f64 {
        triangles
            .iter()
            .zip(tri_face)
            .filter(|(_, f)| **f == face)
            .map(|(t, _)| {
                let [a, b, c] = t.map(|i| positions[i as usize]);
                let (u, v) = (
                    (b.x - a.x, b.y - a.y, b.z - a.z),
                    (c.x - a.x, c.y - a.y, c.z - a.z),
                );
                let n = (
                    u.1 * v.2 - u.2 * v.1,
                    u.2 * v.0 - u.0 * v.2,
                    u.0 * v.1 - u.1 * v.0,
                );
                (n.0 * n.0 + n.1 * n.1 + n.2 * n.2).sqrt() / 2.0
            })
            .sum()
    }

    /// The largest cosine of any triangle's angle: 1 is a sliver.
    fn widest_angle_cosine(positions: &[Vec3], triangles: &[[u32; 3]]) -> f64 {
        let mut worst = -1.0_f64;
        for t in triangles {
            let [p0, p1, p2] = t.map(|i| positions[i as usize]);
            for (o, a, b) in [(p0, p1, p2), (p1, p2, p0), (p2, p0, p1)] {
                let (u, v) = (
                    (a.x - o.x, a.y - o.y, a.z - o.z),
                    (b.x - o.x, b.y - o.y, b.z - o.z),
                );
                let dot = u.0 * v.0 + u.1 * v.1 + u.2 * v.2;
                let lengths = ((u.0 * u.0 + u.1 * u.1 + u.2 * u.2)
                    * (v.0 * v.0 + v.1 * v.1 + v.2 * v.2))
                    .sqrt();
                worst = worst.max(dot / lengths);
            }
        }
        worst
    }

    fn fill(loops: &[Vec<[f64; 2]>]) -> Option<solidcore_tess::PlanarFill> {
        solidcore_tess::triangulate_planar(loops).ok()
    }

    fn unknown(_face: u32) -> Option<bool> {
        None
    }

    fn thin(solid: &Solid, tolerance: f64) -> Option<super::Simplified> {
        FaceChains::new(&solid.mesh())?.simplify(tolerance, &unknown, &fill)
    }

    /// The plate has 1,024 triangles, almost all of them collinear fans and over-triangulated
    /// flat faces; with nothing moved it keeps 28: two for each flat face, eight for the top.
    /// The surface is the same: its volume, each face's area, its pocket's corners and its
    /// winding (the outward volume stays positive and every edge is shared once each way).
    #[test]
    fn collinear_points_go_and_flat_faces_are_triangulated_again_with_their_holes() {
        let solid = plate(4, 8, 4, 8);
        assert_eq!(solid.triangles.len(), 1024);
        let out = thin(&solid, 0.0).expect("a closed plate thins");
        assert_eq!(
            out.triangles.len(),
            28,
            "two per flat face, eight for the top with its pocket"
        );
        assert!(
            out.deviation < 1e-9,
            "only collinear points went: {}",
            out.deviation
        );
        let faces: std::collections::BTreeSet<u32> = out.tri_face.iter().copied().collect();
        assert_eq!(faces.len(), 11, "every face is kept");
        let v = volume(&out.positions, &out.triangles);
        assert!(
            (v - 8.5).abs() < 1e-9,
            "outward volume 9 less the pocket's 0.5: {v}"
        );
        for (face, area) in [(0, 9.0), (1, 8.0), (2, 3.0), (10, 1.0), (6, 0.5)] {
            let got = area_of(&out.positions, &out.triangles, &out.tri_face, face);
            assert!((got - area).abs() < 1e-9, "face {face}: {got} not {area}");
        }
        // The pocket's four rim corners are still vertices (junctions always stay).
        for corner in [
            [1.0, 1.0, 1.0],
            [2.0, 1.0, 1.0],
            [2.0, 2.0, 1.0],
            [1.0, 2.0, 1.0],
        ] {
            assert!(
                out.positions.iter().any(|p| [p.x, p.y, p.z] == corner),
                "{corner:?} stays"
            );
        }
        // The triangles the top gets are not slivers: no angle within 10 degrees of flat.
        let top: Vec<[u32; 3]> = out
            .triangles
            .iter()
            .zip(&out.tri_face)
            .filter(|(_, f)| **f == 1)
            .map(|(t, _)| *t)
            .collect();
        assert_eq!(top.len(), 8);
        let cos = widest_angle_cosine(&out.positions, &top);
        assert!(cos < 0.9848, "an angle of cosine {cos} is a sliver");
        let again = widest_angle_cosine(&out.positions, &out.triangles);
        assert!(
            again < 0.9999,
            "no triangle of the plate is a sliver: {again}"
        );
    }

    /// A tolerance bigger than the cell moves no junction and still closes the surface; an
    /// outline off its straight line is kept when the tolerance is under how far.
    #[test]
    fn a_tolerance_keeps_junctions_and_a_bump_under_it_goes_while_one_over_it_stays() {
        let solid = plate(4, 8, 4, 8);
        let coarse = thin(&solid, 0.3).expect("thins");
        assert_eq!(coarse.triangles.len(), 28);
        for corner in [
            [0.0, 0.0, 1.0],
            [3.0, 3.0, 1.0],
            [1.0, 1.0, 0.5],
            [2.0, 2.0, 0.5],
        ] {
            assert!(
                coarse.positions.iter().any(|p| [p.x, p.y, p.z] == corner),
                "{corner:?} is a junction"
            );
        }
        let line = |bump: f64| -> Vec<Vec3> {
            (0..=8)
                .map(|i| Vec3::new(f64::from(i), if i == 4 { bump } else { 0.0 }, 0.0))
                .collect()
        };
        let small = super::simplify_edge(&line(0.01), 0.15);
        assert_eq!(
            small.len(),
            2,
            "a bump of 0.01 under a tolerance of 0.15 goes, the ends stay"
        );
        let big = super::simplify_edge(&line(0.2), 0.15);
        assert_eq!(big.len(), 3, "a bump of 0.2 stays, with the ends");
        assert_eq!(big[1], Vec3::new(4.0, 0.2, 0.0));
        let ring: Vec<Vec3> = [
            [0.0, 0.0],
            [1.0, 0.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [0.0, 2.0],
            [0.0, 0.0],
        ]
        .iter()
        .map(|p| Vec3::new(p[0], p[1], 0.0))
        .collect();
        let closed = super::simplify_edge(&ring, 0.01);
        assert_eq!(
            closed.len(),
            5,
            "a closed outline keeps its corners and loses the point between two on a side"
        );
        assert_eq!(closed.first(), closed.last());
    }

    /// A wall of two rows (the side of an eight-sided prism, one face) is rebuilt as a strip
    /// between its thinned rims: 16 triangles for 8 sides, whatever the rims' points.
    #[test]
    fn a_two_row_wall_is_rebuilt_as_a_strip_between_its_thinned_rims() {
        let solid = prism(5);
        assert_eq!(solid.triangles.len(), 8 * 5 * 4);
        let out = thin(&solid, 0.0).expect("a closed prism thins");
        assert_eq!(
            out.triangles.len(),
            6 + 6 + 16,
            "two fans of six, the wall's 16"
        );
        let wall = out.tri_face.iter().filter(|f| **f == 2).count();
        assert_eq!(wall, 16);
        let v = volume(&out.positions, &out.triangles);
        let was = volume(&solid.positions, &solid.triangles);
        assert!(
            (v - was).abs() < 1e-9,
            "{v} against {was}: the same solid, wound the same way"
        );
        assert!(v > 0.0, "outward");
        let (a, b) = (
            area_of(&out.positions, &out.triangles, &out.tri_face, 2),
            area_of(&solid.positions, &solid.triangles, &solid.tri_face, 2),
        );
        assert!((a - b).abs() < 1e-9, "the wall's area is {a}, was {b}");
    }

    /// Two loops of a face that are closer than twice the tolerance keep that face as it is (with
    /// the chains round it); at a tolerance under half the gap the face is thinned.
    #[test]
    fn a_tolerance_over_half_the_gap_between_loops_leaves_the_face_alone() {
        // The pocket's wall is 0.25 from the plate's edge.
        let solid = plate(1, 5, 4, 8);
        let top_of = |out: &super::Simplified| out.tri_face.iter().filter(|f| **f == 1).count();
        let small = thin(&solid, 0.05).expect("thins");
        assert_eq!(
            top_of(&small),
            8,
            "twice 0.05 is under the gap of 0.25: the top is thinned"
        );
        let big = thin(&solid, 0.2).expect("thins, with that face left");
        assert!(
            top_of(&big) > 8,
            "twice 0.2 is over the gap: the top keeps its own triangles ({})",
            top_of(&big)
        );
        assert_eq!(
            top_of(&big),
            solid.tri_face.iter().filter(|f| **f == 1).count()
        );
        let v = volume(&big.positions, &big.triangles);
        assert!(
            (v - volume(&solid.positions, &solid.triangles)).abs() < 1e-9,
            "still the same closed solid"
        );
    }

    /// A mesh that is not closed, or has a point that is not a number, is not thinned.
    #[test]
    fn a_mesh_that_is_open_or_not_finite_is_left_alone() {
        let mut open = plate(4, 8, 4, 8);
        open.triangles.pop();
        open.tri_face.pop();
        assert!(FaceChains::new(&open.mesh()).is_none());
        let mut nan = plate(4, 8, 4, 8);
        nan.positions[0] = Vec3::new(f64::NAN, 0.0, 0.0);
        assert!(FaceChains::new(&nan.mesh()).is_none());
        assert!(FaceChains::new(&Solid::default().mesh()).is_none());
        assert!(thin(&plate(4, 8, 4, 8), f64::NAN).is_none());
    }
}
