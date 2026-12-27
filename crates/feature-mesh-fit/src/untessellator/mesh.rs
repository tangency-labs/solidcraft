//! Facets, adjacency and curvature of a triangle soup (js/meshCore.js, js/bodies.js pairEdges, js/curvature.js).

use super::geom::*;
use cad_geom::det::DetMath;
use solidcraft_math::sort::SliceSort as _;
use std::collections::HashMap;

/// One edge to a neighbouring facet and the dihedral angle across it, in degrees.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub neighbor: usize,
    pub angle: f64,
}

pub struct Curvature {
    pub k1: Vec<f64>,
    pub k2: Vec<f64>,
    pub valid: Vec<bool>,
}

/// Per-facet geometry of flat positions (9 per triangle).
pub struct Mesh {
    pub count: usize,
    pub positions: Vec<f64>,
    pub centroids: Vec<V3>,
    pub normals: Vec<V3>,
    pub areas: Vec<f64>,
    pub degenerate: Vec<bool>,
    pub adjacency: Vec<Vec<Edge>>,
    pub curvature: Curvature,
    /// Bounding-box diagonal.
    pub diagonal: f64,
    /// Median of sqrt(area): the growth's distance scale.
    pub median_size: f64,
    /// Median dihedral of the mesh's bending edges (1-60 degrees): a coarse mesh has a large one.
    pub step_angle: f64,
    /// The fits made on it so far (fit.rs).
    pub fits: super::fit::Cache,
    /// The tolerance, x the diagonal: a group is exact, and on its surface, when every vertex is within it
    /// (default PREFLIGHT_DEV, 1e-5; set_tolerance raises it for a part whose maker allows more).
    pub on_rel: f64,
    /// The freeform forms this run may fit (none by default; `untessellator --freeform`).
    pub freeform: super::freeform::FreeformKinds,
}

impl Mesh {
    /// The mesh of `positions`, nine coordinates per facet (three corners); an error when they are not whole facets.
    pub fn new(positions: Vec<f64>) -> Result<Mesh, String> {
        if !positions.len().is_multiple_of(9) {
            return Err(format!("{} coordinates are not whole facets (nine each)", positions.len()));
        }
        let count = positions.len() / 9;
        let mut centroids = vec![[0.0; 3]; count];
        let mut normals = vec![[0.0; 3]; count];
        let mut areas = vec![0.0; count];
        let mut degenerate = vec![false; count];
        for t in 0..count {
            let p = &positions[t * 9..t * 9 + 9];
            let u = [p[3] - p[0], p[4] - p[1], p[5] - p[2]];
            let v = [p[6] - p[0], p[7] - p[1], p[8] - p[2]];
            let n = cross(u, v);
            let len = norm(n);
            areas[t] = 0.5 * len;
            if !(len > 1e-20) {
                degenerate[t] = true;
            } else {
                normals[t] = scale(n, 1.0 / len);
            }
            centroids[t] = [(p[0] + p[3] + p[6]) / 3.0, (p[1] + p[4] + p[7]) / 3.0, (p[2] + p[5] + p[8]) / 3.0];
        }
        let (lo, hi) = bounds(&positions);
        let diagonal = hypot3(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
        let mut sizes: Vec<f64> = areas.iter().map(|a| a.max(0.0).sqrt()).collect();
        sizes.sort_by_erased(|a, b| cmp_f64(*a, *b));
        let median_size = sizes.get(count / 2).copied().filter(|v| *v > 0.0).unwrap_or(1.0);
        let mut mesh = Mesh {
            count,
            positions,
            centroids,
            normals,
            areas,
            degenerate,
            adjacency: Vec::new(),
            curvature: Curvature { k1: vec![], k2: vec![], valid: vec![] },
            diagonal,
            median_size,
            step_angle: 0.0,
            fits: Default::default(),
            on_rel: super::deviation::PREFLIGHT_DEV,
            freeform: super::freeform::FreeformKinds::NONE,
        };
        mesh.adjacency = build_adjacency(&mesh);
        mesh.step_angle = step_angle(&mesh.adjacency);
        mesh.curvature = facet_curvature(&mesh);
        Ok(mesh)
    }

    /// The tolerance in model units: on_rel x the diagonal.
    pub fn exact(&self) -> f64 {
        self.on_rel * self.diagonal
    }

    /// Sets the tolerance to `mm` (model units), before painting: at least the default, PREFLIGHT_DEV x the
    /// diagonal, and at most MAX_TOL (1e-2) x the diagonal (a scanned or coarse mesh may need more than DOUBT_DEV).
    pub fn set_tolerance(&mut self, mm: f64) -> Result<(), String> {
        // past DOUBT_DEV the likely-wrong bar rises with it (deviation::doubt_rel)
        use super::deviation::{MAX_TOL, PREFLIGHT_DEV};
        let rel = mm / self.diagonal;
        if !(rel.is_finite() && rel > 0.0) {
            return Err(format!("tolerance {mm} is not a positive length"));
        }
        if rel > MAX_TOL {
            return Err(format!(
                "tolerance {mm} is past {:.3e} ({MAX_TOL:.0e} x the diagonal), where a surface holds what it should not",
                MAX_TOL * self.diagonal
            ));
        }
        // below the default the fitters' own precision decides; the default stays the floor
        self.on_rel = rel.max(PREFLIGHT_DEV);
        Ok(())
    }

    /// The connected parts of a set of facets, each sorted.
    pub fn parts(&self, tris: &[usize]) -> Vec<Vec<usize>> {
        let set: std::collections::HashSet<usize> = tris.iter().copied().collect();
        let mut seen = std::collections::HashSet::new();
        let mut parts = Vec::new();
        for &s in tris {
            if !seen.insert(s) {
                continue;
            }
            let mut part = vec![s];
            let mut i = 0;
            while i < part.len() {
                for e in &self.adjacency[part[i]] {
                    if set.contains(&e.neighbor) && seen.insert(e.neighbor) {
                        part.push(e.neighbor);
                    }
                }
                i += 1;
            }
            part.sort_unstable();
            parts.push(part);
        }
        parts
    }

    /// `f` of each distinct vertex of `tris`, in order of first appearance.
    pub fn vertex_values(&self, tris: &[usize], f: impl Fn(V3) -> f64) -> Vec<f64> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for &t in tris {
            for k in 0..3 {
                let q = self.corner(t, k);
                if seen.insert(exact_key(q)) {
                    out.push(f(q));
                }
            }
        }
        out
    }

    #[inline]
    pub fn corner(&self, t: usize, k: usize) -> V3 {
        let o = t * 9 + k * 3;
        [self.positions[o], self.positions[o + 1], self.positions[o + 2]]
    }
}

fn bounds(p: &[f64]) -> (V3, V3) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for i in (0..p.len()).step_by(3) {
        for a in 0..3 {
            lo[a] = lo[a].min(p[i + a]);
            hi[a] = hi[a].max(p[i + a]);
        }
    }
    (lo, hi)
}

/// Exact key of a corner (its bits), for welding identical positions.
pub fn exact_key(p: V3) -> [u64; 3] {
    [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]
}

/// Facets across each edge, with the dihedral angle: corners welded to 1e-6 of the diagonal, and edges with more than
/// two facets paired by their angular order round the edge (each facet to its neighbour in the same solid).
fn build_adjacency(mesh: &Mesh) -> Vec<Vec<Edge>> {
    let n = mesh.count;
    let quant = if mesh.diagonal > 0.0 && mesh.diagonal.is_finite() { 1e6 / mesh.diagonal } else { 1e4 };
    let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
    let mut verts: Vec<V3> = Vec::new();
    let mut idx = vec![0u32; n * 3];
    for t in 0..n {
        for k in 0..3 {
            let p = mesh.corner(t, k);
            // Math.round: halves round up
            let key = [(p[0] * quant + 0.5).floor() as i64, (p[1] * quant + 0.5).floor() as i64, (p[2] * quant + 0.5).floor() as i64];
            let id = *ids.entry(key).or_insert_with(|| {
                verts.push(p);
                (verts.len() - 1) as u32
            });
            idx[t * 3 + k] = id;
        }
        if mesh.degenerate[t] {
            idx[t * 3 + 1] = idx[t * 3];
            idx[t * 3 + 2] = idx[t * 3];
        }
    }
    let across = pair_edges(&idx, &verts);
    let mut adjacency = vec![Vec::new(); n];
    for a in 0..n {
        for k in 0..3 {
            let b = across[a * 3 + k];
            if b < 0 || (b as usize) <= a {
                continue;
            }
            let b = b as usize;
            let d = dot(mesh.normals[a], mesh.normals[b]).clamp(-1.0, 1.0);
            let angle = d.det_acos().to_degrees();
            adjacency[a].push(Edge { neighbor: b, angle });
            adjacency[b].push(Edge { neighbor: a, angle });
        }
    }
    adjacency
}

/// The triangle across edge k (corner k to k + 1) of each triangle; -1 if none (bodies.pairEdges).
pub fn pair_edges(idx: &[u32], v: &[V3]) -> Vec<i64> {
    let nt = idx.len() / 3;
    let mut across = vec![-1i64; nt * 3];
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    let mut order: Vec<(u32, u32)> = Vec::new();
    for t in 0..nt {
        let (a, b, c) = (idx[t * 3], idx[t * 3 + 1], idx[t * 3 + 2]);
        if a == b || b == c || a == c {
            continue;
        }
        for k in 0..3 {
            let (u, w) = (idx[t * 3 + k], idx[t * 3 + (k + 1) % 3]);
            let key = if u < w { (u, w) } else { (w, u) };
            edges
                .entry(key)
                .or_insert_with(|| {
                    order.push(key);
                    Vec::new()
                })
                .push(t * 3 + k);
        }
    }
    for key in order {
        let list = &edges[&key];
        if list.len() < 2 {
            continue;
        }
        if list.len() == 2 {
            across[list[0]] = (list[1] / 3) as i64;
            across[list[1]] = (list[0] / 3) as i64;
            continue;
        }
        // more than two facets on the edge: sort them by angle round it, and pair each facet running the edge
        // backwards with the next one running it forwards
        let (ea, eb) = (key.0 as usize, key.1 as usize);
        let e = normalize(sub(v[eb], v[ea]));
        let reference = if e[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
        let b1 = normalize(cross(e, reference));
        let b2 = cross(e, b1);
        let mut items: Vec<(f64, i32, usize, usize)> = list
            .iter()
            .map(|&corner| {
                let (t, k) = (corner / 3, corner % 3);
                let u = idx[t * 3 + k] as usize;
                let w = idx[t * 3 + (k + 2) % 3] as usize;
                let r = sub(v[w], v[ea]);
                let angle = dot(r, b2).det_atan2(dot(r, b1));
                let forward = if u == ea { 1 } else { -1 };
                (angle, forward, t, corner)
            })
            .collect();
        items.sort_by_erased(|x, y| cmp_f64(x.0, y.0).then(((x.1 != 1) as i32).cmp(&((y.1 != 1) as i32))).then(x.2.cmp(&y.2)));
        let n = items.len();
        for i in 0..n {
            if items[i].1 != -1 {
                continue;
            }
            let next = items[(i + 1) % n];
            if next.1 == 1 {
                across[items[i].3] = next.2 as i64;
                across[next.3] = items[i].2 as i64;
            }
        }
    }
    across
}

/// Median dihedral of the edges bending 1-60 degrees (regionGrow.meshStepAngle).
fn step_angle(adjacency: &[Vec<Edge>]) -> f64 {
    let mut angles: Vec<f64> = Vec::new();
    for (a, edges) in adjacency.iter().enumerate() {
        for e in edges {
            if e.neighbor > a && e.angle >= 1.0 && e.angle < 60.0 {
                angles.push(e.angle);
            }
        }
    }
    angles.sort_by_erased(|p, q| cmp_f64(*p, *q));
    if angles.is_empty() { 0.0 } else { angles[angles.len() / 2] }
}

/// Principal curvatures per facet from the change of area-weighted vertex normals across it (curvature.js).
fn facet_curvature(mesh: &Mesh) -> Curvature {
    let n = mesh.count;
    // vertex normals keyed by exact position
    let mut acc: HashMap<[u64; 3], usize> = HashMap::new();
    let mut list: Vec<V3> = Vec::new();
    let mut ids = vec![usize::MAX; n * 3];
    for t in 0..n {
        if mesh.degenerate[t] {
            continue;
        }
        let w = mesh.areas[t];
        for k in 0..3 {
            let key = exact_key(mesh.corner(t, k));
            let e = *acc.entry(key).or_insert_with(|| {
                list.push([0.0; 3]);
                list.len() - 1
            });
            list[e] = add(list[e], scale(mesh.normals[t], w));
            ids[t * 3 + k] = e;
        }
    }
    let vn: Vec<V3> = list
        .iter()
        .map(|v| {
            let l = norm(*v);
            if l > 1e-20 { scale(*v, 1.0 / l) } else { [0.0; 3] }
        })
        .collect();

    let mut k1 = vec![0.0; n];
    let mut k2 = vec![0.0; n];
    let mut valid = vec![false; n];
    for t in 0..n {
        if mesh.degenerate[t] {
            continue;
        }
        let p = [mesh.corner(t, 0), mesh.corner(t, 1), mesh.corner(t, 2)];
        let nrm = mesh.normals[t];
        let u0 = sub(p[1], p[0]);
        let ul = norm(u0);
        if !(ul > 1e-20) {
            continue;
        }
        let u = scale(u0, 1.0 / ul);
        let v = cross(nrm, u);
        let vn_of = |i: usize| {
            let id = ids[t * 3 + i];
            if id == usize::MAX { nrm } else { vn[id] }
        };
        let (n0, n1, n2) = (vn_of(0), vn_of(1), vn_of(2));
        let edges = [(sub(p[2], p[1]), sub(n2, n1)), (sub(p[0], p[2]), sub(n0, n2)), (sub(p[1], p[0]), sub(n1, n0))];
        let mut a = [[0.0; 3]; 3];
        let mut rhs = [0.0; 3];
        let mut addrow = |row: V3, r: f64| {
            for i in 0..3 {
                rhs[i] += row[i] * r;
                for j in 0..3 {
                    a[i][j] += row[i] * row[j];
                }
            }
        };
        for (e, dn) in edges {
            let (eu, ev) = (dot(e, u), dot(e, v));
            let (du, dv) = (dot(dn, u), dot(dn, v));
            addrow([eu, ev, 0.0], du);
            addrow([0.0, eu, ev], dv);
        }
        let Some([sa, sb, sc]) = solve_scaled::<3>(a, rhs) else {
            continue;
        };
        let tr = sa + sc;
        let det = sa * sc - sb * sb;
        let rt = (tr * tr / 4.0 - det).max(0.0).sqrt();
        let (e1, e2) = (tr / 2.0 + rt, tr / 2.0 - rt);
        if !e1.is_finite() || !e2.is_finite() {
            continue;
        }
        if e1.abs() >= e2.abs() {
            k1[t] = e1;
            k2[t] = e2;
        } else {
            k1[t] = e2;
            k2[t] = e1;
        }
        valid[t] = true;
    }
    Curvature { k1, k2, valid }
}
