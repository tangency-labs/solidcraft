use crate::prelude::*;
use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};

use cad_values::Vec3;

#[cfg(test)]
thread_local! {
    /// The edges [`Mesh::tangent_chain`] looked at to extend a chain, on this thread: the work a
    /// scan of every edge for every edge made quadratic (#3745), counted for the test that checks
    /// it stays linear, whatever else the machine is doing (#9901).
    pub(crate) static CHAIN_CANDIDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times a picking index cache entry was created on this thread (#28226).
    pub(crate) static PICK_INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Optional per-thread isolated cache used by unit tests asserting exact build/reuse counts.
    static TEST_PICK_CACHE_OVERRIDE: std::cell::RefCell<Option<std::sync::Arc<std::sync::Mutex<MeshPickCache>>>> =
        const { std::cell::RefCell::new(None) };
}

/// The angle, in radians (2°), a tangent chain continues through: the most two edges at a shared
/// vertex, or the two faces along an edge, may turn from tangent and still be one chain. The one
/// rule for fillet, chamfer, shell and the edge selection that picks a chain, so a near-smooth
/// outline (lines and arcs meeting a degree or so off tangent) chains whole. Drawing and hiding
/// edges is a different question with its own, tighter angle (`smooth_edges::ANGLE`, half a degree).
pub const TANGENT_CHAIN: f64 = 2.0 * std::f64::consts::PI / 180.0;

/// Axis-aligned bounding box: the neutral placement maths' (`cad-geom`), so a kernel's interface
/// names the same type.
pub use cad_geom::Aabb3;

/// The display mesh is solidcore-tess's: one type from the kernel's tessellation to the viewport,
/// with nothing converted on the way. Its geometry here is [`MeshGeom`].
pub use cad_mesh::{Mesh, MeshBufferLimits};

/// A triangle with its bounding box, as [`find_close_pair`] takes them.
pub type BoxedTriangle = ([Vec3; 3], Aabb3);

/// Most grid cells one triangle is filed under; a larger one is tested against every triangle.
const MAX_CELLS_PER_TRIANGLE: usize = 64;

/// The distance within which an exported mesh's vertices are welded (STL, 3MF and OBJ alike), for
/// a mesh of characteristic size (bounding box diagonal) `size`.
pub fn weld_distance(size: f64) -> f64 {
    (size * 1e-6).max(1e-7)
}

/// Calls `test` on pairs of triangles, one from `a` and one from `b`, whose boxes come within
/// `gap` of each other (each such pair once), until it returns true, and says whether it did.
/// The cost follows the number of close pairs, not `a.len() * b.len()`: `b` is filed in a sparse
/// grid of cells about its typical triangle's size, and each triangle of `a` meets only those in
/// its cells. The work counts against `budget`, one unit each: a grid cell a triangle of `b` is
/// filed under, a cell a triangle of `a` visits, and a call of `test`. `None` when the budget runs out.
pub fn find_close_pair(
    a: &[BoxedTriangle],
    b: &[BoxedTriangle],
    gap: f64,
    budget: &mut usize,
    test: impl FnMut(&BoxedTriangle, &BoxedTriangle) -> bool,
) -> Option<bool> {
    let work = std::cell::Cell::new(*budget);
    let mut test = test;
    let found = find_close_pair_within(a, b, gap, &work, |(_, t), (_, u)| test(t, u));
    *budget = work.get();
    found
}

fn find_close_pair_within(
    a: &[BoxedTriangle],
    b: &[BoxedTriangle],
    gap: f64,
    work: &std::cell::Cell<usize>,
    mut test: impl FnMut((usize, &BoxedTriangle), (usize, &BoxedTriangle)) -> bool,
) -> Option<bool> {
    let spend = |n: usize| -> Option<()> {
        work.set(work.get().checked_sub(n)?);
        Some(())
    };
    let gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
    let close = |x: &Aabb3, y: &Aabb3| {
        x.min.x <= y.max.x + gap
            && y.min.x <= x.max.x + gap
            && x.min.y <= y.max.y + gap
            && y.min.y <= x.max.y + gap
            && x.min.z <= y.max.z + gap
            && y.min.z <= x.max.z + gap
    };
    let mut call = |t: (usize, &BoxedTriangle), u: (usize, &BoxedTriangle)| -> Option<bool> {
        spend(1)?;
        Some(test(t, u))
    };
    let (Some(first), true) = (b.first(), !a.is_empty()) else { return Some(false) };
    // Cell size: the median extent of `b`'s boxes (so most of them span a few cells), at least `gap`.
    let mut extents: Vec<f64> = b
        .iter()
        .map(|(_, bx)| {
            let d = bx.size();
            d.x.max(d.y).max(d.z)
        })
        .filter(|e| e.is_finite())
        .collect();
    let mid = extents.len() / 2;
    let median = if extents.is_empty() { 0.0 } else { *extents.select_nth_unstable_by(mid, f64::total_cmp).1 };
    let origin = first.1.min;
    let cell = median.max(gap).max(1e-9);
    if !(origin.is_finite() && cell.is_finite()) {
        return Some(false);
    }
    let index = |v: f64, o: f64| ((v - o) / cell).floor() as i64;
    let span = |bx: &Aabb3, pad: f64| -> Option<[(i64, i64); 3]> {
        let r = [
            (index(bx.min.x - pad, origin.x), index(bx.max.x + pad, origin.x)),
            (index(bx.min.y - pad, origin.y), index(bx.max.y + pad, origin.y)),
            (index(bx.min.z - pad, origin.z), index(bx.max.z + pad, origin.z)),
        ];
        let count = r.iter().try_fold(1usize, |n, (lo, hi)| n.checked_mul(usize::try_from(hi.checked_sub(*lo)?.checked_add(1)?).ok()?))?;
        (count <= MAX_CELLS_PER_TRIANGLE).then_some(r)
    };
    let mut cells: std::collections::HashMap<(i64, i64, i64), Vec<u32>> = std::collections::HashMap::new();
    let mut big = Vec::new();
    for (j, (_, bx)) in b.iter().enumerate() {
        match span(bx, gap) {
            Some([x, y, z]) => {
                for ix in x.0..=x.1 {
                    for iy in y.0..=y.1 {
                        for iz in z.0..=z.1 {
                            spend(1)?;
                            cells.entry((ix, iy, iz)).or_default().push(j as u32);
                        }
                    }
                }
            }
            None => big.push(j),
        }
    }
    // Per triangle of `b`: the last triangle of `a` tested against it, plus one.
    let mut seen = vec![0usize; b.len()];
    for (i, t) in a.iter().enumerate() {
        for &j in &big {
            if let Some(u) = b.get(j).filter(|u| close(&t.1, &u.1)) {
                seen[j] = i + 1;
                if call((i, t), (j, u))? {
                    return Some(true);
                }
            }
        }
        let Some([x, y, z]) = span(&t.1, 0.0) else {
            // A large triangle of `a`: against all of `b`.
            for (j, u) in b.iter().enumerate() {
                if seen[j] != i + 1 && close(&t.1, &u.1) && call((i, t), (j, u))? {
                    return Some(true);
                }
            }
            continue;
        };
        for ix in x.0..=x.1 {
            for iy in y.0..=y.1 {
                for iz in z.0..=z.1 {
                    spend(1)?;
                    for &j in cells.get(&(ix, iy, iz)).into_iter().flatten() {
                        let (Some(mark), Some(u)) = (seen.get_mut(j as usize), b.get(j as usize)) else { continue };
                        if *mark == i + 1 {
                            continue;
                        }
                        *mark = i + 1;
                        if close(&t.1, &u.1) && call((i, t), (j as usize, u))? {
                            return Some(true);
                        }
                    }
                }
            }
        }
    }
    Some(false)
}

/// Two triangles that pass through each other (see [`Mesh::crosses`]).
/// Where two triangles pass through each other by more than `tol` (see [`Mesh::crosses`]): the
/// middle of the stretch of the line their planes share that both span, or `None`.
fn triangles_cross(t: &[Vec3; 3], u: &[Vec3; 3], tol: f64) -> Option<Vec3> {
    // Signed distances of one triangle's corners from the other's plane, when they lie more
    // than `tol` to both sides of it.
    let sides = |tri: &[Vec3; 3], plane: &[Vec3; 3]| -> Option<(Vec3, [f64; 3])> {
        let n = (plane[1] - plane[0]).cross(plane[2] - plane[0]).normalized()?;
        let d = [n.dot(tri[0] - plane[0]), n.dot(tri[1] - plane[0]), n.dot(tri[2] - plane[0])];
        let (lo, hi) = d.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        (lo < -tol && hi > tol).then_some((n, d))
    };
    let (Some((nu, dt)), Some((nt, du))) = (sides(t, u), sides(u, t)) else { return None };
    let line = nt.cross(nu).normalized()?;
    // Where a triangle's edges pass through the other's plane, measured along the line the
    // two planes share.
    // With the points there, for the middle of the stretch both span.
    let reach = |tri: &[Vec3; 3], d: &[f64; 3]| -> ((f64, Vec3), (f64, Vec3)) {
        let (mut lo, mut hi) = ((f64::INFINITY, Vec3::ZERO), (f64::NEG_INFINITY, Vec3::ZERO));
        for (i, j) in [(0, 1), (1, 2), (2, 0)] {
            let (p, q, dp, dq) = (tri[i], tri[j], d[i], d[j]);
            if (dp < 0.0) != (dq < 0.0) && dp != dq {
                let x = p + (q - p) * (dp / (dp - dq));
                let at = line.dot(x);
                if at < lo.0 {
                    lo = (at, x);
                }
                if at > hi.0 {
                    hi = (at, x);
                }
            }
        }
        (lo, hi)
    };
    let ((t0, t1), (u0, u1)) = (reach(t, &dt), reach(u, &du));
    let (from, to) = (if t0.0 > u0.0 { t0 } else { u0 }, if t1.0 < u1.0 { t1 } else { u1 });
    (to.0 - from.0 > tol).then(|| (from.1 + to.1) * 0.5)
}

/// Mass properties of a closed mesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeshMeasure {
    pub volume: f64,
    pub area: f64,
    pub centroid: Vec3,
}

/// Volume, centroid and inertia tensor of a closed mesh at unit density: the inertia is about
/// the centroid, in the mesh's axes (times a density, mass and inertia in that density's units).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MassProperties {
    pub volume: f64,
    pub centroid: Vec3,
    pub inertia: [[f64; 3]; 3],
}

/// The geometry of a display mesh (solidcore-tess's [`Mesh`]): its measures, point and ray
/// queries, and the edge chains and face patches picking extends to. In scope with
/// `use solidcraft_geom::prelude::*`.
pub trait MeshGeom {
    /// Generate angle-weighted corner normals without changing positions or connectivity.
    /// Only opposite, two-face manifold edges join a smoothing fan. A group of zero
    /// stays flat; different groups, boundaries and creases never share a normal.
    /// Degenerate faces do not join or weight a fan; their corner metadata uses
    /// a unit fallback so mesh-body validation can discard repeated-index faces.
    /// `groups == None` is an explicitly requested crease policy for unannotated meshes.
    fn crease_corner_normals(&self, angle: f64, groups: Option<&[u32]>) -> Result<Vec<[Vec3; 3]>, String>;
    /// [`MassProperties`] of a closed mesh, by the divergence theorem over the tetrahedra its
    /// triangles make with one mesh vertex. `None` unless every edge (by vertex index: weld first) is
    /// shared by exactly two triangles that cross it in opposite directions (closed, consistently
    /// oriented), or for a mesh without volume or with non-finite values.
    fn mass_properties(&self) -> Option<MassProperties>;

    /// Pieces of one surface joined across hidden seams, including `face` itself.
    fn surface_patch(&self, face: usize) -> Vec<usize>;

    /// A complete circular rim may be split into several kernel edges. Keep its pieces
    /// together for picking, without joining other tangent curves or changing edge indices.
    fn circular_rim(&self, edge: usize) -> Vec<usize>;

    /// The edges reached from `e` through vertices where the next edge continues smoothly
    /// (angle between the end tangents below `max_angle`), including `e` itself.
    fn tangent_chain(&self, e: usize, max_angle: f64) -> Vec<usize>;

    /// Whether the two faces at edge `i` meet tangentially (within `max_angle` radians) there: the
    /// join [`MeshGeom::tangent_chain`] passes through. A crease the model protects is never one.
    fn tangent_join(&self, i: usize, max_angle: f64) -> bool;

    fn bounds(&self) -> Aabb3;

    /// Signed volume (divergence theorem), surface area and volume centroid.
    fn measure(&self) -> MeshMeasure;

    /// Append another mesh (face ids offset by `face_offset`).
    fn append(&mut self, o: &Mesh, face_offset: u32);

    /// Number of triangles a ray crosses (for inside/outside tests on closed meshes), each
    /// crossing counted once ([`ray_crosses`]).
    fn ray_crossings(&self, o: Vec3, dir: Vec3) -> usize;

    /// Point inside a closed mesh (majority vote of three skewed rays).
    fn contains(&self, p: Vec3) -> bool;

    /// Whether the surfaces of two meshes pass through each other by more than `tol`: some
    /// triangle of one has corners more than `tol` to both sides of a triangle of the other,
    /// and the reverse, and they share a stretch of the line where their planes meet longer
    /// than `tol`. Faces that only touch, lie on each other or stop on the other surface don't
    /// count, nor do two facetings of one curved surface that are within `tol` of it. Bodies
    /// can still overlap without crossing: one inside the other, or sharing a slab between
    /// faces that are parallel or in one plane.
    fn crosses(&self, o: &Mesh, tol: f64) -> bool;

    /// [`Mesh::crosses`], leaving out the crossings for which `ignored` holds, asked with the
    /// middle of the stretch the two triangles share and the faces of this mesh's and `o`'s
    /// triangle (`u32::MAX` where a mesh has no face for it): where both meshes stand for one
    /// surface of both bodies, and their facets cross by the facetings' error alone.
    fn crosses_except(&self, o: &Mesh, tol: f64, ignored: impl Fn(Vec3, u32, u32) -> bool) -> bool;

    /// Closest intersection of a ray with the mesh: (distance along `dir`, triangle index).
    ///
    /// Watertight (Woop, Benthin & Wald, "Watertight Ray/Triangle Intersection", JCGT 2(1),
    /// 2013): the vertices are moved into a frame where the ray runs along +z through the
    /// origin, and each edge's side test is computed from those per-vertex values alone, so the
    /// two triangles that share an edge get exactly opposite values there. A ray through a
    /// shared edge or vertex hits at least one of them; it never slips between them.
    fn raycast(&self, o: Vec3, dir: Vec3) -> Option<(f64, usize)>;

    /// An index for many `contains` queries on this mesh.
    fn inside_index(&self) -> InsideIndex<'_>;
}

impl MeshGeom for Mesh {
    /// Generate angle-weighted corner normals without changing positions or connectivity.
    /// Only opposite, two-face manifold edges join a smoothing fan. A group of zero
    /// stays flat; different groups, boundaries and creases never share a normal.
    /// Degenerate faces do not join or weight a fan; their corner metadata uses
    /// a unit fallback so mesh-body validation can discard repeated-index faces.
    /// `groups == None` is an explicitly requested crease policy for unannotated meshes.
    fn crease_corner_normals(&self, angle: f64, groups: Option<&[u32]>) -> Result<Vec<[Vec3; 3]>, String> {
        if !angle.is_finite() || !(0.0..=std::f64::consts::PI).contains(&angle) || groups.is_some_and(|g| g.len() != self.triangles.len()) {
            return Err("invalid mesh smoothing angle or group count".into());
        }
        let corners = self.triangles.len().checked_mul(3).ok_or("mesh smoothing size overflow")?;
        let mut parent = Vec::new();
        parent.try_reserve_exact(corners).map_err(|_| "could not reserve mesh smoothing fans")?;
        parent.extend(0..corners);
        let mut weld = std::collections::HashMap::new();
        weld.try_reserve(self.positions.len()).map_err(|_| "could not reserve mesh smoothing vertices")?;
        let mut canonical = Vec::new();
        canonical.try_reserve_exact(self.positions.len()).map_err(|_| "could not reserve mesh smoothing vertex indices")?;
        for p in &self.positions {
            if !p.is_finite() {
                return Err("non-finite mesh smoothing position".into());
            }
            let next = weld.len();
            canonical.push(*weld.entry([(p.x + 0.0).to_bits(), (p.y + 0.0).to_bits(), (p.z + 0.0).to_bits()]).or_insert(next));
        }
        let mut normals = Vec::new();
        normals.try_reserve_exact(self.triangles.len()).map_err(|_| "could not reserve mesh smoothing normals")?;
        // A third incident face makes an edge non-manifold and prevents a join.
        let mut edges = std::collections::HashMap::<(usize, usize), (usize, Option<usize>, usize)>::new();
        edges.try_reserve(corners).map_err(|_| "could not reserve mesh smoothing edges")?;
        for (i, t) in self.triangles.iter().enumerate() {
            let [a, b, c] = t.map(|v| self.positions.get(v as usize).copied());
            let (Some(a), Some(b), Some(c)) = (a, b, c) else { return Err("mesh smoothing index is missing".into()) };
            let n = (b - a)
                .cross(c - a)
                .normalized()
                .filter(|n| n.is_finite() && [b - a, c - b, a - c].iter().all(|edge| edge.normalized().is_some_and(|v| v.is_finite())));
            let Some(n) = n else {
                // An unusable face must not turn its neighbours' shared edge into
                // a non-manifold edge or contribute a fabricated fan direction.
                normals.push(Vec3::ZERO);
                continue;
            };
            normals.push(n);
            for k in 0..3 {
                let (a, b) = (canonical[t[k] as usize], canonical[t[(k + 1) % 3] as usize]);
                edges
                    .entry((a.min(b), a.max(b)))
                    .and_modify(|e| {
                        e.1 = Some(i * 3 + k);
                        e.2 += 1;
                    })
                    .or_insert((i * 3 + k, None, 1));
            }
        }
        fn root(parent: &mut [usize], mut k: usize) -> usize {
            while parent[k] != k {
                parent[k] = parent[parent[k]];
                k = parent[k];
            }
            k
        }
        let cosine = angle.det_cos();
        for (_, (first, second, count)) in edges {
            let Some(second) = second.filter(|_| count == 2) else { continue };
            let (a, b) = (first / 3, second / 3);
            if normals[a].dot(normals[b]) < cosine || groups.is_some_and(|g| g[a] == 0 || g[a] != g[b]) {
                continue;
            }
            let (ak, bk) = (first % 3, second % 3);
            // Consistent winding is required; do not smooth across an ambiguous join.
            if canonical[self.triangles[a][ak] as usize] != canonical[self.triangles[b][(bk + 1) % 3] as usize]
                || canonical[self.triangles[a][(ak + 1) % 3] as usize] != canonical[self.triangles[b][bk] as usize]
            {
                continue;
            }
            for (x, y) in [(first, b * 3 + (bk + 1) % 3), (a * 3 + (ak + 1) % 3, second)] {
                let (x, y) = (root(&mut parent, x), root(&mut parent, y));
                parent[y] = x;
            }
        }
        let mut sums = Vec::new();
        sums.try_reserve_exact(corners).map_err(|_| "could not reserve mesh smoothing sums")?;
        sums.resize(corners, Vec3::ZERO);
        for (i, t) in self.triangles.iter().enumerate() {
            if normals[i] == Vec3::ZERO {
                continue;
            }
            for k in 0..3 {
                let p = self.positions[t[k] as usize];
                let a = (self.positions[t[(k + 1) % 3] as usize] - p).normalized().ok_or("degenerate smoothing corner")?;
                let b = (self.positions[t[(k + 2) % 3] as usize] - p).normalized().ok_or("degenerate smoothing corner")?;
                let weight = a.dot(b).clamp(-1.0, 1.0).det_acos();
                let r = root(&mut parent, i * 3 + k);
                sums[r] += normals[i] * weight;
            }
        }
        let mut out = Vec::new();
        out.try_reserve_exact(self.triangles.len()).map_err(|_| "could not reserve mesh shading result")?;
        for (i, n) in normals.into_iter().enumerate() {
            if n == Vec3::ZERO {
                out.push([Vec3::Z; 3]);
                continue;
            }
            out.push(std::array::from_fn(|k| {
                let r = root(&mut parent, i * 3 + k);
                sums[r].normalized().filter(|v| v.dot(n) > 0.0).unwrap_or(n)
            }));
        }
        Ok(out)
    }

    fn mass_properties(&self) -> Option<MassProperties> {
        let m = cad_geom::mass::closed_mesh_mass_properties(&self.positions, self.triangle_indices())?;
        Some(MassProperties { volume: m.volume, centroid: Vec3::from(m.centroid), inertia: m.inertia })
    }

    fn surface_patch(&self, face: usize) -> Vec<usize> {
        if self.seams.is_empty() || self.edge_faces.is_empty() {
            return vec![face];
        }
        let adj = mesh_seam_adj(self);
        surface_patch_from_adj(&adj, face)
    }

    fn circular_rim(&self, edge: usize) -> Vec<usize> {
        let single = vec![edge];
        let Some(p) = self.edges.get(edge).filter(|p| p.len() >= 3) else { return single };
        let (Some(&a), Some(&b), Some(&c)) = (p.first(), p.get(p.len() / 2), p.last()) else { return single };
        let (u, v) = (b - a, c - a);
        let n = u.cross(v);
        if !(n.len2() > u.len2() * v.len2() * 1e-12) {
            return single;
        }
        let center = a + (v.cross(n) * u.len2() + n.cross(u) * v.len2()) / (2.0 * n.len2());
        let radius = center.dist(a);
        let normal = n.normalized().unwrap_or(Vec3::ZERO);
        let tol = (radius * 1e-6).max(1e-9);
        let mut rim = self.tangent_chain(edge, TANGENT_CHAIN);
        if rim.len() < 2 || !radius.is_finite() {
            return single;
        }
        // The two surfaces an edge separates, seam-split pieces counted as one surface.
        // Seam-connected patches partition faces into disjoint components, so two faces belong to
        // the same patch iff their component's canonical representative (minimum face id) matches.
        let mut seam_adj: Option<std::sync::Arc<std::collections::HashMap<usize, Vec<usize>>>> = None;
        let mut patch_rep: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut sides = |i: usize| -> Option<Vec<usize>> {
            let fs = self.edge_faces.get(i)?;
            let mut s: Vec<usize> = if self.seams.is_empty() {
                fs.iter().map(|&f| f as usize).collect()
            } else {
                let adj = std::sync::Arc::clone(seam_adj.get_or_insert_with(|| mesh_seam_adj(self)));
                fs.iter()
                    .map(|&f| {
                        let f = f as usize;
                        if let Some(&rep) = patch_rep.get(&f) {
                            return rep;
                        }
                        if !adj.contains_key(&f) {
                            return f;
                        }
                        let patch = surface_patch_from_adj(&adj, f);
                        let rep = patch.first().copied().unwrap_or(f);
                        for member in patch {
                            patch_rep.insert(member, rep);
                        }
                        rep
                    })
                    .collect()
            };
            s.sort_unstable();
            Some(s)
        };
        let first = sides(edge);
        // All samples must lie on this circle, every end must join exactly one other piece,
        // and every piece must separate the same two surfaces. Open arcs, ellipses, branching
        // tangent chains, and a circle shared by two different face pairs stay separate.
        let mut rim_ends: Vec<(usize, Vec3)> = Vec::with_capacity(rim.len().saturating_mul(2));
        for &i in &rim {
            if sides(i) != first {
                return single;
            }
            let Some(points) = self.edges.get(i) else { return single };
            if points.iter().any(|q| !q.is_finite() || (q.dist(center) - radius).abs() > tol || (*q - center).dot(normal).abs() > tol) {
                return single;
            }
            for end in [points.first(), points.last()].into_iter().flatten() {
                rim_ends.push((i, *end));
            }
        }
        let mut grid = EndpointGrid::try_new(tol, rim.len());
        if let Some(g) = &mut grid {
            for &(i, end) in &rim_ends {
                if !g.insert(end, (i, end)) {
                    grid = None;
                    break;
                }
            }
        }
        for &(i, end) in &rim_ends {
            let mut joins = 0usize;
            let queried = grid.as_ref().is_some_and(|g| {
                g.for_each_near(end, |&(j, q)| {
                    if j != i && q.dist(end) < tol {
                        joins += 1;
                    }
                })
            });
            if !queried {
                joins = rim_ends.iter().filter(|&&(j, q)| j != i && q.dist(end) < tol).count();
            }
            if joins != 1 {
                return single;
            }
        }
        rim.sort_unstable();
        rim
    }
    /// Whether the two faces at edge `i` meet tangentially (within `max_angle` radians) there: the
    /// join [`MeshGeom::tangent_chain`] passes through. A crease the model protects is never one.
    fn tangent_join(&self, i: usize, max_angle: f64) -> bool {
        smooth_seam(self, i, max_angle.det_cos(), None)
    }

    fn tangent_chain(&self, e: usize, max_angle: f64) -> Vec<usize> {
        // (end point, direction leaving the edge there). A polyline's end chord leans inward
        // on a curve by half the turn to the next chord; extrapolating the two end chords
        // recovers the curve's end tangent.
        let end_dir = |p0: Vec3, p1: Vec3, p2: Option<Vec3>| -> Option<Vec3> {
            let u1 = (p0 - p1).normalized()?;
            match p2.and_then(|p2| (p1 - p2).normalized()) {
                Some(u2) => (u1 * 1.5 - u2 * 0.5).normalized(),
                None => Some(u1),
            }
        };
        let ends = |i: usize| -> Option<[(Vec3, Vec3); 2]> {
            let p = self.edges.get(i)?;
            let n = p.len();
            let (a, a1, a2) = (*p.first()?, *p.get(1)?, p.get(2).copied().filter(|_| n > 2));
            let (b, b1) = (*p.last()?, *p.get(n.checked_sub(2)?)?);
            let b2 = n.checked_sub(3).and_then(|k| p.get(k)).copied();
            Some([(a, end_dir(a, a1, a2)?), (b, end_dir(b, b1, b2)?)])
        };
        let size = self.bounds().diagonal().max(1e-9);
        let tol = size * 1e-7;
        let cos = max_angle.det_cos();
        let mut chain = vec![e];
        let mut face_tris: Option<std::sync::Arc<FaceTriIndex>> = None;
        if smooth_seam(self, e, cos, Some(&mut face_tris)) {
            return chain;
        }
        // The edges by the grid cell of each end, so each step looks only at the edges that end
        // near it (#3745: scanning every edge for every edge of a long helical chain held a hover
        // for seconds). Cells are twice the join tolerance: two ends within it share a cell or
        // touch neighbouring ones.
        let at_end = mesh_endpoint_grid(self, tol);
        let mut in_chain: std::collections::HashSet<usize> = chain.iter().copied().collect();
        let mut seam_cache: Vec<Option<bool>> = vec![None; self.edges.len()];
        let mut todo = vec![e];
        while let Some(cur) = todo.pop() {
            let Some(ce) = ends(cur) else { continue };
            // The edges with an end near one of `cur`'s, in edge order (as a scan of every edge
            // meets them).
            let mut near: Vec<usize> = Vec::new();
            let indexed = Option::as_ref(&at_end).is_some_and(|grid| ce.iter().all(|(p, _)| grid.for_each_near(*p, |&i| near.push(i))));
            if indexed {
                near.sort_unstable();
                near.dedup();
            } else {
                near.clear();
                near.extend(0..self.edges.len());
            }
            for i in near {
                #[cfg(test)]
                CHAIN_CANDIDATES.with(|n| n.set(n.get() + 1));
                if in_chain.contains(&i) || !self.edge_pickable(i) {
                    continue;
                }
                let is_smooth_seam = seam_cache.get(i).copied().flatten().unwrap_or_else(|| {
                    let v = smooth_seam(self, i, cos, Some(&mut face_tris));
                    if let Some(slot) = seam_cache.get_mut(i) {
                        *slot = Some(v);
                    }
                    v
                });
                if is_smooth_seam {
                    continue;
                }
                let Some(ne) = ends(i) else { continue };
                // Smooth: leaving `cur` at a shared end continues into `i` (opposite directions).
                let smooth = ce.iter().any(|(p, d)| ne.iter().any(|(q, dn)| p.dist(*q) < tol && d.dot(-*dn) > cos));
                if smooth && chain.len() < 10_000 {
                    chain.push(i);
                    in_chain.insert(i);
                    todo.push(i);
                }
            }
        }
        chain
    }

    fn bounds(&self) -> Aabb3 {
        let mut b = Aabb3::EMPTY;
        for p in &self.positions {
            b.add(*p);
        }
        b
    }

    fn measure(&self) -> MeshMeasure {
        let (mut v6, mut area, mut c) = (0.0, 0.0, Vec3::ZERO);
        for t in &self.triangles {
            let Some([a, b, cc]) = self.tri(t) else { continue };
            let d = a.dot(b.cross(cc));
            v6 += d;
            c += (a + b + cc) * d;
            area += (b - a).cross(cc - a).len() * 0.5;
        }
        // A closed mesh's volume and centre come from a point on it, so they don't lose to
        // rounding far from the origin. An open mesh's volume depends on the point it is measured
        // from, so it keeps the coordinate origin: one that measures inside out from there still
        // does, and its mass stays unknown.
        if let Some((volume, centroid)) = cad_geom::mass::closed_surface_volume(&self.positions, self.triangle_indices()) {
            let centroid = centroid.map_or_else(|| self.bounds().center(), Vec3::from);
            return MeshMeasure { volume, area, centroid };
        }
        let volume = v6 / 6.0;
        let centroid = if v6.abs() > 1e-12 { c / (4.0 * v6) } else { self.bounds().center() };
        MeshMeasure { volume, area, centroid }
    }

    fn append(&mut self, o: &Mesh, face_offset: u32) {
        let base = u32::try_from(self.positions.len()).unwrap_or(u32::MAX);
        self.positions.extend_from_slice(&o.positions);
        self.normals.extend_from_slice(&o.normals);
        self.triangles.extend(o.triangles.iter().map(|t| [t[0].saturating_add(base), t[1].saturating_add(base), t[2].saturating_add(base)]));
        self.tri_face.extend(o.tri_face.iter().map(|f| f.saturating_add(face_offset)));
        self.edges.extend(o.edges.iter().cloned());
    }

    fn ray_crossings(&self, o: Vec3, dir: Vec3) -> usize {
        self.triangles.iter().filter_map(|t| self.tri(t)).filter(|&[a, b, c]| ray_crosses(a, b, c, o, dir)).count()
    }

    fn contains(&self, p: Vec3) -> bool {
        let dirs = [Vec3::new(0.5773, 0.5774, 0.5776), Vec3::new(-0.6123, 0.3141, 0.7254), Vec3::new(0.2718, -0.8414, 0.4673)];
        dirs.iter().filter(|d| self.ray_crossings(p, **d) % 2 == 1).count() >= 2
    }

    fn crosses(&self, o: &Mesh, tol: f64) -> bool {
        self.crosses_except(o, tol, |_, _, _| false)
    }

    fn crosses_except(&self, o: &Mesh, tol: f64, ignored: impl Fn(Vec3, u32, u32) -> bool) -> bool {
        if !tol.is_finite() {
            return false;
        }
        let tol = tol.max(0.0);
        let (ba, bb) = (self.bounds(), o.bounds());
        let region = Aabb3 { min: ba.min.max(bb.min), max: ba.max.min(bb.max) };
        if region.is_empty() {
            return false;
        }
        // The triangles near the other mesh, with their faces.
        let near = |m: &Mesh| -> (Vec<BoxedTriangle>, Vec<u32>) {
            m.triangles
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let t = m.tri(t)?;
                    let mut bx = Aabb3::EMPTY;
                    t.iter().for_each(|p| bx.add(*p));
                    (!bx.is_empty() && bx.meets(&region)).then(|| ((t, bx), m.tri_face.get(i).copied().unwrap_or(u32::MAX)))
                })
                .unzip()
        };
        let ((ta, fa), (tb, fb)) = (near(self), near(o));
        if ta.is_empty() || tb.is_empty() {
            return false;
        }
        let work = std::cell::Cell::new(usize::MAX);
        let face = |faces: &[u32], i: usize| faces.get(i).copied().unwrap_or(u32::MAX);
        find_close_pair_within(&ta, &tb, 0.0, &work, |(i, (t, _)), (j, (u, _))| {
            triangles_cross(t, u, tol).is_some_and(|at| !ignored(at, face(&fa, i), face(&fb, j)))
        })
        .unwrap_or(false)
    }

    fn raycast(&self, o: Vec3, dir: Vec3) -> Option<(f64, usize)> {
        let frame = RayFrame::new(o, dir)?;
        frame.nearest(self.triangle_indices().iter().map(|t| self.tri(t)))
    }

    fn inside_index(&self) -> InsideIndex<'_> {
        let rays = RAY_DIRS
            .iter()
            .map(|d| {
                let u = d.any_perp();
                let v = d.cross(u);
                let tris: Vec<[(f64, f64); 3]> = self
                    .triangles
                    .iter()
                    .map(|t| match self.tri(t) {
                        Some([a, b, c]) => [(a.dot(u), a.dot(v)), (b.dot(u), b.dot(v)), (c.dot(u), c.dot(v))],
                        None => [(0.0, 0.0); 3],
                    })
                    .collect();
                let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
                for t in &tris {
                    for p in t {
                        lo = (lo.0.min(p.0), lo.1.min(p.1));
                        hi = (hi.0.max(p.0), hi.1.max(p.1));
                    }
                }
                let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(1e-9);
                let side = ((tris.len() as f64).sqrt().ceil() as usize).clamp(1, 256);
                let cell = span / side as f64 * (1.0 + 1e-9);
                let n = (side + 1, side + 1);
                let mut cells = vec![Vec::new(); n.0 * n.1];
                if lo.0.is_finite() {
                    for (i, t) in tris.iter().enumerate() {
                        let (x0, x1) = (t.iter().map(|p| p.0).fold(f64::INFINITY, f64::min), t.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max));
                        let (y0, y1) = (t.iter().map(|p| p.1).fold(f64::INFINITY, f64::min), t.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max));
                        let c = |x: f64, o: f64, m: usize| (((x - o) / cell).floor().max(0.0) as usize).min(m - 1);
                        for gx in c(x0, lo.0, n.0)..=c(x1, lo.0, n.0) {
                            for gy in c(y0, lo.1, n.1)..=c(y1, lo.1, n.1) {
                                if let Some(slot) = cells.get_mut(gx * n.1 + gy) {
                                    slot.push(i as u32);
                                }
                            }
                        }
                    }
                }
                RayGrid { dir: *d, u, v, min: lo, cell, n, cells }
            })
            .collect();
        InsideIndex { mesh: self, rays }
    }
}

/// Face-to-face adjacency across hidden (non-sharp) seam edges.
///
/// Connecting each qualifying seam's first face to every other face on that edge induces the same
/// connected components as linking every pair, in `O(sum |edge_faces|)` time and space.
fn seam_face_adj(mesh: &Mesh) -> std::collections::HashMap<usize, Vec<usize>> {
    let mut adj: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for (ei, (fs, &is_seam)) in mesh.edge_faces.iter().zip(&mesh.seams).enumerate() {
        if !is_seam || mesh.sharp_edges.get(ei).copied().unwrap_or(false) {
            continue;
        }
        let Some((&first, rest)) = fs.split_first() else { continue };
        let first = first as usize;
        for &other in rest {
            let other = other as usize;
            if other != first {
                adj.entry(first).or_default().push(other);
                adj.entry(other).or_default().push(first);
            }
        }
    }
    adj
}

fn surface_patch_from_adj(adj: &std::collections::HashMap<usize, Vec<usize>>, face: usize) -> Vec<usize> {
    if !adj.contains_key(&face) {
        return vec![face];
    }
    let mut patch = vec![face];
    let mut seen = std::collections::HashSet::from([face]);
    let mut todo = vec![face];
    while let Some(f) = todo.pop() {
        if let Some(neighbors) = adj.get(&f) {
            for &next in neighbors {
                if seen.insert(next) {
                    patch.push(next);
                    todo.push(next);
                }
            }
        }
    }
    patch.sort_unstable();
    patch
}

/// 3D spatial hash grid with cell width `2 * tol`, so any two points within `tol` share a cell or
/// lie in adjacent cells of the 3×3×3 neighborhood. Returns `None` / `false` when `tol` or a
/// coordinate cannot be quantized safely (`!(tol > 0.0 && tol.is_finite())`, non-finite point, or
/// `|coord| >= 1e11 * tol`), allowing callers to fall back to an exact linear scan.
struct EndpointGrid<T> {
    cell: f64,
    max_coord: f64,
    cells: std::collections::HashMap<[i64; 3], Vec<T>>,
}

impl<T> EndpointGrid<T> {
    fn try_new(tol: f64, capacity: usize) -> Option<Self> {
        let cell = tol * 2.0;
        if !(tol > 0.0 && tol.is_finite() && cell > 0.0 && cell.is_finite()) {
            return None;
        }
        Some(Self { cell, max_coord: 1e11 * tol, cells: std::collections::HashMap::with_capacity(capacity) })
    }

    fn key(&self, p: Vec3) -> Option<[i64; 3]> {
        if !p.is_finite() || p.x.abs() >= self.max_coord || p.y.abs() >= self.max_coord || p.z.abs() >= self.max_coord {
            return None;
        }
        let (gx, gy, gz) = ((p.x / self.cell).floor(), (p.y / self.cell).floor(), (p.z / self.cell).floor());
        if !(gx.is_finite() && gy.is_finite() && gz.is_finite()) {
            return None;
        }
        Some([gx as i64, gy as i64, gz as i64])
    }

    fn insert(&mut self, p: Vec3, value: T) -> bool {
        let Some(k) = self.key(p) else { return false };
        self.cells.entry(k).or_default().push(value);
        true
    }

    fn insert_dedup(&mut self, p: Vec3, value: T) -> bool
    where
        T: PartialEq,
    {
        let Some(k) = self.key(p) else { return false };
        let slot = self.cells.entry(k).or_default();
        if slot.last() != Some(&value) {
            slot.push(value);
        }
        true
    }

    fn for_each_near(&self, p: Vec3, mut f: impl FnMut(&T)) -> bool {
        let Some([x, y, z]) = self.key(p) else { return false };
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = self.cells.get(&[x + dx, y + dy, z + dz]) {
                        for item in bucket {
                            f(item);
                        }
                    }
                }
            }
        }
        true
    }
}

/// Per-face triangle index built lazily on the first unflagged `smooth_seam` fallback in
/// [`MeshGeom::tangent_chain`]. Preserves ascending triangle index order so closest-vertex
/// tie-breaking matches a linear scan of the mesh triangles.
enum FaceTriIndex {
    Dense { offsets: Vec<usize>, tri_ids: Vec<usize> },
    Sparse(std::collections::HashMap<u32, Vec<usize>>),
}

impl FaceTriIndex {
    fn build(tri_face: &[u32]) -> Self {
        let count = tri_face.len();
        let Some(max_face) = tri_face.iter().copied().max() else {
            return Self::Dense { offsets: Vec::new(), tri_ids: Vec::new() };
        };
        let dense_limit = count.saturating_mul(4).clamp(1024, 1 << 20);
        if let Ok(max_face) = usize::try_from(max_face)
            && max_face < dense_limit
        {
            let num_faces = max_face + 1;
            let mut offsets = vec![0usize; num_faces + 1];
            for &f in tri_face {
                offsets[f as usize + 1] += 1;
            }
            for i in 1..offsets.len() {
                offsets[i] += offsets[i - 1];
            }
            let mut write = offsets[..num_faces].to_vec();
            let mut tri_ids = vec![0usize; count];
            for (ti, &f) in tri_face.iter().enumerate() {
                let slot = &mut write[f as usize];
                tri_ids[*slot] = ti;
                *slot += 1;
            }
            Self::Dense { offsets, tri_ids }
        } else {
            let mut map: std::collections::HashMap<u32, Vec<usize>> = std::collections::HashMap::new();
            for (ti, &f) in tri_face.iter().enumerate() {
                map.entry(f).or_default().push(ti);
            }
            Self::Sparse(map)
        }
    }

    fn for_face(&self, face: u32) -> &[usize] {
        match self {
            Self::Dense { offsets, tri_ids } => {
                let Ok(f) = usize::try_from(face) else { return &[] };
                let (Some(&start), Some(&end)) = (offsets.get(f), f.checked_add(1).and_then(|next| offsets.get(next))) else {
                    return &[];
                };
                tri_ids.get(start..end).unwrap_or(&[])
            }
            Self::Sparse(map) => map.get(&face).map(Vec::as_slice).unwrap_or(&[]),
        }
    }
}

fn build_endpoint_grid(mesh: &Mesh, tol: f64) -> Option<EndpointGrid<usize>> {
    let mut at_end = EndpointGrid::try_new(tol, mesh.edges.len())?;
    for (i, p) in mesh.edges.iter().enumerate() {
        for q in [p.first(), p.last()].into_iter().flatten().filter(|q| q.is_finite()) {
            if !at_end.insert_dedup(*q, i) {
                return None;
            }
        }
    }
    Some(at_end)
}

/// Whether the two faces at edge `i` meet tangentially there (a smooth seam, with no corner).
fn smooth_seam(mesh: &Mesh, i: usize, cos: f64, face_tris: Option<&mut Option<std::sync::Arc<FaceTriIndex>>>) -> bool {
    if mesh.sharp_edges.get(i).copied().unwrap_or(false) {
        return false;
    }
    if mesh.smooth_edges.get(i).copied().unwrap_or(false) {
        return true;
    }
    let Some([a, b]) = mesh.edge_faces.get(i).map(Vec::as_slice) else { return false };
    if a == b {
        return false;
    }
    let Some(p) = mesh.edges.get(i) else { return false };
    let (Some(&first), Some(&mid)) = (p.first(), p.get(p.len() / 2)) else { return false };
    let owned;
    let index = match face_tris {
        Some(slot) => slot.get_or_insert_with(|| mesh_face_tris(mesh)),
        None => {
            owned = mesh_face_tris(mesh);
            &owned
        }
    };
    let normal_near = |f: u32, q: Vec3| -> Option<Vec3> {
        index
            .for_face(f)
            .iter()
            .filter_map(|&ti| mesh.triangles.get(ti))
            .flat_map(|t| t.iter().copied())
            .filter_map(|v| Some((mesh.positions.get(v as usize)?.dist(q), *mesh.normals.get(v as usize)?)))
            .min_by(|x, y| x.0.total_cmp(&y.0))
            .and_then(|(_, n)| n.normalized())
    };
    let both = [first, mid];
    let sample = if p.len() == 2 { &both[..] } else { std::slice::from_ref(&mid) };
    sample.iter().all(|&q| matches!((normal_near(*a, q), normal_near(*b, q)), (Some(na), Some(nb)) if na.dot(nb) > cos))
}

const MESH_PICK_CACHE_CAP: usize = 128;
const MESH_PICK_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct BufferTag {
    ptr: usize,
    len: usize,
}

impl BufferTag {
    fn of<T>(slice: &[T]) -> Self {
        Self { ptr: slice.as_ptr() as usize, len: slice.len() }
    }
}

struct Hasher128 {
    h1: u64,
    h2: u64,
}

impl Hasher128 {
    fn new(seed: u64) -> Self {
        Self { h1: 0x517c_c1b7_2722_0a95 ^ seed, h2: 0x9e37_79b9_7f4a_7c15 ^ seed.rotate_left(17) }
    }

    #[inline]
    fn mix_u64(&mut self, v: u64) {
        self.h1 = self.h1.wrapping_add(v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.h1 ^= self.h1 >> 30;
        self.h2 = (self.h2 ^ v.wrapping_mul(0xbf58_476d_1ce4_e5b9)).wrapping_mul(0x94d0_49bb_1331_11eb);
        self.h2 ^= self.h2 >> 29;
    }

    #[inline]
    fn mix_vec3(&mut self, p: Vec3) {
        self.mix_u64(p.x.to_bits());
        self.mix_u64(p.y.to_bits());
        self.mix_u64(p.z.to_bits());
    }
}

/// Complete content key for [`seam_face_adj`]: hashes every qualifying seam edge and its face
/// list without sampling.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SeamAdjKey {
    edge_faces: BufferTag,
    seams: BufferTag,
    sharp_edges: BufferTag,
    qualifying: usize,
    h1: u64,
    h2: u64,
}

impl SeamAdjKey {
    fn from_mesh(mesh: &Mesh) -> Self {
        let mut hasher = Hasher128::new(0x1111_2222_3333_4444);
        let mut qualifying = 0usize;
        for (ei, (fs, &is_seam)) in mesh.edge_faces.iter().zip(&mesh.seams).enumerate() {
            if !is_seam || mesh.sharp_edges.get(ei).copied().unwrap_or(false) {
                continue;
            }
            qualifying += 1;
            hasher.mix_u64(ei as u64);
            hasher.mix_u64(fs.len() as u64);
            for &f in fs {
                hasher.mix_u64(f as u64);
            }
        }
        Self {
            edge_faces: BufferTag::of(&mesh.edge_faces),
            seams: BufferTag::of(&mesh.seams),
            sharp_edges: BufferTag::of(&mesh.sharp_edges),
            qualifying,
            h1: hasher.h1,
            h2: hasher.h2,
        }
    }
}

/// Complete content key for [`FaceTriIndex`]: hashes every entry of `tri_face[..count]` without
/// sampling.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct FaceTriKey {
    tri_face: BufferTag,
    h1: u64,
    h2: u64,
}

impl FaceTriKey {
    fn from_mesh(mesh: &Mesh) -> Self {
        let count = mesh.triangle_count().min(mesh.tri_face.len());
        let slice = &mesh.tri_face[..count];
        let mut hasher = Hasher128::new(0x5555_6666_7777_8888);
        hasher.mix_u64(count as u64);
        let (chunks, remainder) = slice.as_chunks::<2>();
        for &[a, b] in chunks {
            hasher.mix_u64(((a as u64) << 32) | (b as u64));
        }
        if let Some(&tail) = remainder.first() {
            hasher.mix_u64(tail as u64);
        }
        Self { tri_face: BufferTag::of(slice), h1: hasher.h1, h2: hasher.h2 }
    }
}

/// Complete content key for [`build_endpoint_grid`]: hashes `tol` and both endpoints of every edge
/// without sampling.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct EndpointGridKey {
    edges: BufferTag,
    tol_bits: u64,
    h1: u64,
    h2: u64,
}

impl EndpointGridKey {
    fn from_mesh(mesh: &Mesh, tol: f64) -> Self {
        let tol_bits = tol.to_bits();
        let mut hasher = Hasher128::new(0x9999_aaaa_bbbb_cccc);
        hasher.mix_u64(tol_bits);
        hasher.mix_u64(mesh.edges.len() as u64);
        for (i, p) in mesh.edges.iter().enumerate() {
            hasher.mix_u64(i as u64);
            for q in [p.first(), p.last()] {
                match q {
                    Some(pt) if pt.is_finite() => {
                        hasher.mix_u64(2);
                        hasher.mix_vec3(*pt);
                    }
                    Some(_) => hasher.mix_u64(1),
                    None => hasher.mix_u64(0),
                }
            }
        }
        Self { edges: BufferTag::of(&mesh.edges), tol_bits, h1: hasher.h1, h2: hasher.h2 }
    }
}

struct CacheEntry<V> {
    last_used: u64,
    bytes: usize,
    value: std::sync::Arc<V>,
}

fn seam_adj_bytes(map: &std::collections::HashMap<usize, Vec<usize>>) -> usize {
    std::mem::size_of::<SeamAdjKey>()
        .saturating_add(std::mem::size_of::<CacheEntry<std::collections::HashMap<usize, Vec<usize>>>>())
        .saturating_add(map.capacity().saturating_mul(std::mem::size_of::<usize>() + std::mem::size_of::<Vec<usize>>() + 8))
        .saturating_add(map.values().map(|v| v.capacity().saturating_mul(std::mem::size_of::<usize>())).sum())
}

fn face_tri_index_bytes(idx: &FaceTriIndex) -> usize {
    let payload = match idx {
        FaceTriIndex::Dense { offsets, tri_ids } => offsets
            .capacity()
            .saturating_mul(std::mem::size_of::<usize>())
            .saturating_add(tri_ids.capacity().saturating_mul(std::mem::size_of::<usize>())),
        FaceTriIndex::Sparse(map) => map
            .capacity()
            .saturating_mul(std::mem::size_of::<u32>() + std::mem::size_of::<Vec<usize>>() + 8)
            .saturating_add(map.values().map(|v| v.capacity().saturating_mul(std::mem::size_of::<usize>())).sum()),
    };
    std::mem::size_of::<FaceTriKey>().saturating_add(std::mem::size_of::<CacheEntry<FaceTriIndex>>()).saturating_add(payload)
}

fn endpoint_grid_bytes(grid: &Option<EndpointGrid<usize>>) -> usize {
    let payload = grid.as_ref().map_or(0, |g| {
        g.cells
            .capacity()
            .saturating_mul(std::mem::size_of::<[i64; 3]>() + std::mem::size_of::<Vec<usize>>() + 8)
            .saturating_add(g.cells.values().map(|v| v.capacity().saturating_mul(std::mem::size_of::<usize>())).sum())
    });
    std::mem::size_of::<EndpointGridKey>().saturating_add(std::mem::size_of::<CacheEntry<Option<EndpointGrid<usize>>>>()).saturating_add(payload)
}

fn oldest_in_map<K: Copy, V>(map: &std::collections::HashMap<K, CacheEntry<V>>) -> Option<(K, u64)> {
    map.iter().min_by_key(|(_, entry)| entry.last_used).map(|(k, entry)| (*k, entry.last_used))
}

enum CacheKind {
    Seam(SeamAdjKey),
    Face(FaceTriKey),
    Grid(EndpointGridKey),
}

struct MeshPickCache {
    stamp: u64,
    total_bytes: usize,
    max_bytes: usize,
    seam_adj: std::collections::HashMap<SeamAdjKey, CacheEntry<std::collections::HashMap<usize, Vec<usize>>>>,
    face_tris: std::collections::HashMap<FaceTriKey, CacheEntry<FaceTriIndex>>,
    endpoint_grid: std::collections::HashMap<EndpointGridKey, CacheEntry<Option<EndpointGrid<usize>>>>,
}

impl Default for MeshPickCache {
    fn default() -> Self {
        Self::with_max_bytes(MESH_PICK_CACHE_MAX_BYTES)
    }
}

impl MeshPickCache {
    fn with_max_bytes(max_bytes: usize) -> Self {
        Self {
            stamp: 0,
            total_bytes: 0,
            max_bytes,
            seam_adj: std::collections::HashMap::new(),
            face_tris: std::collections::HashMap::new(),
            endpoint_grid: std::collections::HashMap::new(),
        }
    }

    fn next_stamp(&mut self) -> u64 {
        self.stamp = self.stamp.wrapping_add(1);
        self.stamp
    }

    fn evict_oldest(&mut self) -> bool {
        let mut best: Option<(u64, CacheKind)> = None;
        if let Some((k, used)) = oldest_in_map(&self.seam_adj) {
            best = Some((used, CacheKind::Seam(k)));
        }
        if let Some((k, used)) = oldest_in_map(&self.face_tris)
            && best.as_ref().is_none_or(|(best_used, _)| used < *best_used)
        {
            best = Some((used, CacheKind::Face(k)));
        }
        if let Some((k, used)) = oldest_in_map(&self.endpoint_grid)
            && best.as_ref().is_none_or(|(best_used, _)| used < *best_used)
        {
            best = Some((used, CacheKind::Grid(k)));
        }
        let Some((_, kind)) = best else {
            return false;
        };
        let removed_bytes = match kind {
            CacheKind::Seam(k) => self.seam_adj.remove(&k).map_or(0, |e| e.bytes),
            CacheKind::Face(k) => self.face_tris.remove(&k).map_or(0, |e| e.bytes),
            CacheKind::Grid(k) => self.endpoint_grid.remove(&k).map_or(0, |e| e.bytes),
        };
        self.total_bytes = self.total_bytes.saturating_sub(removed_bytes);
        true
    }

    fn get_in<K: Eq + std::hash::Hash, V>(
        &mut self,
        select: fn(&mut Self) -> &mut std::collections::HashMap<K, CacheEntry<V>>,
        key: &K,
    ) -> Option<std::sync::Arc<V>> {
        let stamp = self.next_stamp();
        let entry = select(self).get_mut(key)?;
        entry.last_used = stamp;
        Some(std::sync::Arc::clone(&entry.value))
    }

    fn insert_in<K: Eq + std::hash::Hash + Copy, V>(
        &mut self,
        select: fn(&mut Self) -> &mut std::collections::HashMap<K, CacheEntry<V>>,
        key: K,
        bytes: usize,
        value: std::sync::Arc<V>,
    ) -> (std::sync::Arc<V>, bool) {
        let stamp = self.next_stamp();
        if let Some(entry) = select(self).get_mut(&key) {
            entry.last_used = stamp;
            return (std::sync::Arc::clone(&entry.value), false);
        }
        if bytes > self.max_bytes {
            return (value, true);
        }
        while self.total_bytes.saturating_add(bytes) > self.max_bytes {
            if !self.evict_oldest() {
                break;
            }
        }
        let evicted_for_cap = {
            let map = select(self);
            if map.len() >= MESH_PICK_CACHE_CAP
                && let Some((evict_key, _)) = oldest_in_map(map)
            {
                map.remove(&evict_key).map_or(0, |e| e.bytes)
            } else {
                0
            }
        };
        self.total_bytes = self.total_bytes.saturating_sub(evicted_for_cap);
        select(self).insert(key, CacheEntry { last_used: stamp, bytes, value: std::sync::Arc::clone(&value) });
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        (value, true)
    }
}

static MESH_PICK_CACHE: std::sync::OnceLock<std::sync::Mutex<MeshPickCache>> = std::sync::OnceLock::new();

fn pick_cache_mutex() -> &'static std::sync::Mutex<MeshPickCache> {
    MESH_PICK_CACHE.get_or_init(|| std::sync::Mutex::new(MeshPickCache::default()))
}

fn with_active_cache<R>(f: impl FnOnce(&mut MeshPickCache) -> R) -> R {
    #[cfg(test)]
    if let Some(override_cache) = TEST_PICK_CACHE_OVERRIDE.with(|slot| slot.borrow().as_ref().map(std::sync::Arc::clone)) {
        let mut cache = override_cache.lock().unwrap_or_else(|e| e.into_inner());
        return f(&mut cache);
    }
    let mut cache = pick_cache_mutex().lock().unwrap_or_else(|e| e.into_inner());
    f(&mut cache)
}

fn cached_or_build<K: Eq + std::hash::Hash + Copy, V>(
    select: fn(&mut MeshPickCache) -> &mut std::collections::HashMap<K, CacheEntry<V>>,
    key: K,
    bytes: impl FnOnce(&V) -> usize,
    build: impl FnOnce() -> V,
) -> std::sync::Arc<V> {
    if let Some(hit) = with_active_cache(|cache| cache.get_in(select, &key)) {
        return hit;
    }
    let built = build();
    let entry_bytes = bytes(&built);
    let value = std::sync::Arc::new(built);
    let (entry, inserted) = with_active_cache(|cache| cache.insert_in(select, key, entry_bytes, value));
    #[cfg(test)]
    if inserted {
        PICK_INDEX_BUILDS.with(|n| n.set(n.get() + 1));
    }
    #[cfg(not(test))]
    let _ = inserted;
    entry
}

fn mesh_seam_adj(mesh: &Mesh) -> std::sync::Arc<std::collections::HashMap<usize, Vec<usize>>> {
    let key = SeamAdjKey::from_mesh(mesh);
    cached_or_build(|cache| &mut cache.seam_adj, key, seam_adj_bytes, || seam_face_adj(mesh))
}

fn mesh_face_tris(mesh: &Mesh) -> std::sync::Arc<FaceTriIndex> {
    let key = FaceTriKey::from_mesh(mesh);
    let count = mesh.triangle_count().min(mesh.tri_face.len());
    cached_or_build(|cache| &mut cache.face_tris, key, face_tri_index_bytes, || FaceTriIndex::build(&mesh.tri_face[..count]))
}

fn mesh_endpoint_grid(mesh: &Mesh, tol: f64) -> std::sync::Arc<Option<EndpointGrid<usize>>> {
    let key = EndpointGridKey::from_mesh(mesh, tol);
    cached_or_build(|cache| &mut cache.endpoint_grid, key, endpoint_grid_bytes, || build_endpoint_grid(mesh, tol))
}

pub(crate) use cad_geom::ray_frame::RayFrame;

/// Point-in-mesh queries in bulk: for each of `Mesh::contains`'s three ray directions, the
/// triangles binned on a grid in the plane square to it, so a ray tests only the triangles
/// whose shadow covers its cell. Answers exactly as `Mesh::contains` does.
pub struct InsideIndex<'a> {
    mesh: &'a Mesh,
    rays: Vec<RayGrid>,
}

struct RayGrid {
    dir: Vec3,
    u: Vec3,
    v: Vec3,
    min: (f64, f64),
    cell: f64,
    n: (usize, usize),
    cells: Vec<Vec<u32>>,
}

const RAY_DIRS: [Vec3; 3] = [Vec3::new(0.5773, 0.5774, 0.5776), Vec3::new(-0.6123, 0.3141, 0.7254), Vec3::new(0.2718, -0.8414, 0.4673)];

impl InsideIndex<'_> {
    fn crossings(&self, g: &RayGrid, o: Vec3) -> usize {
        let (x, y) = (o.dot(g.u), o.dot(g.v));
        if !(g.min.0.is_finite()) {
            return 0;
        }
        let (fx, fy) = ((x - g.min.0) / g.cell, (y - g.min.1) / g.cell);
        if fx < 0.0 || fy < 0.0 {
            return 0;
        }
        let (gx, gy) = (fx.floor() as usize, fy.floor() as usize);
        if gx >= g.n.0 || gy >= g.n.1 {
            return 0;
        }
        let Some(list) = g.cells.get(gx * g.n.1 + gy) else { return 0 };
        list.iter()
            .filter_map(|&i| self.mesh.triangles.get(i as usize))
            .filter_map(|t| self.mesh.tri(t))
            .filter(|&[a, b, c]| ray_crosses(a, b, c, o, g.dir))
            .count()
    }

    /// Same answer as `Mesh::contains`.
    pub fn contains(&self, p: Vec3) -> bool {
        self.rays.iter().filter(|g| self.crossings(g, p) % 2 == 1).count() >= 2
    }
}

/// Whether the ray from `o` along `dir` crosses the triangle `a b c` in front of `o`. Watertight:
/// a ray through an edge two triangles share crosses exactly one of them. Each edge's side of the
/// ray is the signed volume `dir · ((p - o) × (q - o))`, exactly antisymmetric in floating point
/// (swapping `p` and `q` negates every rounded term), so both triangles see one value with
/// opposite signs; a ray exactly on the edge's line is put on one side by the edge's endpoints
/// in lexicographic order, the same for both. A triangle the ray runs along is not crossed.
fn ray_crosses(a: Vec3, b: Vec3, c: Vec3, o: Vec3, dir: Vec3) -> bool {
    if !ray_meets_triangle_bounds(a, b, c, o, dir) {
        return false;
    }
    let side = |p: Vec3, q: Vec3| {
        let v = dir.dot((p - o).cross(q - o));
        if v != 0.0 { v > 0.0 } else { (p.x, p.y, p.z) < (q.x, q.y, q.z) }
    };
    let normal = (b - a).cross(c - a);
    let along = dir.dot(normal);
    if along == 0.0 || !along.is_finite() {
        return false;
    }
    let s = side(a, b);
    side(b, c) == s && side(c, a) == s && (a - o).dot(normal) / along > 0.0
}

/// Certify a possible crossing before using signed volumes. Subtracting a distant ray origin
/// can hide almost-point triangles' edge differences: cancellation then gives three agreeing
/// side signs for a ray nowhere near the triangle. Intersect the triangle's three coordinate
/// slabs, rounding each subtraction and division outwards, so this guard excludes only rays
/// that cannot reach its box. No triangle-size tolerance discards genuine small triangles;
/// the half-open edge ownership above still decides shared-edge and shared-vertex crossings.
fn ray_meets_triangle_bounds(a: Vec3, b: Vec3, c: Vec3, o: Vec3, dir: Vec3) -> bool {
    let coordinates = |p: Vec3| [p.x, p.y, p.z];
    cad_geom::interval::ray_meets_triangle_bounds([a, b, c].map(coordinates), coordinates(o), coordinates(dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::sync::Arc;

    fn pick_builds() -> usize {
        PICK_INDEX_BUILDS.with(Cell::get)
    }

    fn with_isolated_pick_cache<R>(max_bytes: usize, f: impl FnOnce() -> R) -> R {
        struct Guard(Option<Arc<std::sync::Mutex<MeshPickCache>>>);
        impl Drop for Guard {
            fn drop(&mut self) {
                TEST_PICK_CACHE_OVERRIDE.with(|slot| *slot.borrow_mut() = self.0.take());
            }
        }
        let cache = Arc::new(std::sync::Mutex::new(MeshPickCache::with_max_bytes(max_bytes)));
        let prev = TEST_PICK_CACHE_OVERRIDE.with(|slot| slot.borrow_mut().replace(Arc::clone(&cache)));
        let _guard = Guard(prev);
        f()
    }

    fn build_picking_fixture() -> Mesh {
        let arcs = 12usize;
        let steps = 4usize;
        let total = arcs * steps;
        let radius = 15.0;
        let pt = |k: usize| {
            let a = std::f64::consts::TAU * (k % total) as f64 / total as f64;
            Vec3::new(radius * cad_geom::det::cos(a), radius * cad_geom::det::sin(a), 0.0)
        };
        let cap_face = arcs as u32;
        let mut m = Mesh::default();
        // Seed triangles and normals for wall faces (0..arcs) and cap face (arcs).
        for k in 0..arcs {
            let p0 = pt(k * steps);
            let p1 = pt(k * steps + steps);
            let top = Vec3::new(0.0, 0.0, 0.0);
            let base = m.positions.len() as u32;
            m.positions.extend_from_slice(&[p0, p1, p0 + Vec3::new(0.0, 0.0, 5.0), top]);
            let radial = Vec3::new(p0.x, p0.y, 0.0).normalized().unwrap_or(Vec3::X);
            m.normals.extend_from_slice(&[radial, radial, radial, Vec3::Z]);
            m.triangles.push([base, base + 1, base + 2]);
            m.tri_face.push(k as u32);
            m.triangles.push([base, base + 1, base + 3]);
            m.tri_face.push(cap_face);
        }
        // Circular rim edges (0..arcs): sharp edges between wall faces (0..arcs) and cap_face.
        for k in 0..arcs {
            m.edges.push((0..=steps).map(|s| pt(k * steps + s)).collect());
            m.edge_faces.push(vec![k as u32, cap_face]);
            m.seams.push(false);
            m.sharp_edges.push(true);
            m.smooth_edges.push(false);
        }
        // Hidden seam edges (arcs..2*arcs) connecting wall faces into one cylindrical surface patch.
        for k in 0..arcs {
            let base = pt(k * steps);
            m.edges.push(vec![base, base + Vec3::new(0.0, 0.0, 2.5), base + Vec3::new(0.0, 0.0, 5.0)]);
            m.edge_faces.push(vec![k as u32, ((k + 1) % arcs) as u32]);
            m.seams.push(true);
            m.sharp_edges.push(false);
            m.smooth_edges.push(false);
        }
        // Unflagged edge at the end to exercise FaceTriIndex inside smooth_seam / tangent_join.
        m.edges.push(vec![Vec3::new(100.0, 0.0, 0.0), Vec3::new(105.0, 0.0, 0.0), Vec3::new(110.0, 0.0, 0.0)]);
        m.edge_faces.push(vec![0, cap_face]);
        m.seams.push(false);
        m.sharp_edges.push(false);
        m.smooth_edges.push(false);
        m
    }

    #[test]
    fn pick_index_cache_reuses_across_queries_and_rebuilds_on_buffer_change() {
        with_isolated_pick_cache(MESH_PICK_CACHE_MAX_BYTES, || {
            let mesh = Arc::new(build_picking_fixture());
            let seam_edge = 12usize;
            let unflagged_edge = 24usize;
            let before = pick_builds();

            let cold_patch = mesh.surface_patch(0);
            assert_eq!(pick_builds() - before, 1, "first query builds seam_adj cache entry");
            let cold_rim = mesh.circular_rim(0);
            assert_eq!(pick_builds() - before, 2, "circular_rim builds endpoint_grid and reuses seam_adj");
            let cold_chain = mesh.tangent_chain(0, TANGENT_CHAIN);
            assert_eq!(pick_builds() - before, 2, "tangent_chain reuses endpoint_grid");
            let cold_join = mesh.tangent_join(unflagged_edge, TANGENT_CHAIN);
            assert_eq!(pick_builds() - before, 3, "unflagged tangent_join builds face_tris");
            let cold_rim_join = mesh.tangent_join(0, TANGENT_CHAIN);
            assert_eq!(pick_builds() - before, 3, "sharp tangent_join avoids face_tris build");
            assert_eq!(cold_patch, (0..12).collect::<Vec<_>>());
            assert_eq!(cold_rim, (0..12).collect::<Vec<_>>());
            assert_eq!(cold_chain.len(), 12);

            for iter in 0..20 {
                let edge = iter % 12;
                let face = iter % 12;
                assert_eq!(mesh.surface_patch(face), cold_patch);
                assert_eq!(mesh.circular_rim(edge), cold_rim);
                if edge == 0 {
                    assert_eq!(mesh.tangent_chain(0, TANGENT_CHAIN), cold_chain);
                } else {
                    let mut chain = mesh.tangent_chain(edge, TANGENT_CHAIN);
                    chain.sort_unstable();
                    let mut expected_chain = cold_chain.clone();
                    expected_chain.sort_unstable();
                    assert_eq!(chain, expected_chain);
                }
                assert_eq!(mesh.tangent_join(unflagged_edge, TANGENT_CHAIN), cold_join);
                assert_eq!(mesh.tangent_join(edge, TANGENT_CHAIN), cold_rim_join);
            }
            assert_eq!(pick_builds() - before, 3, "PICK_INDEX_BUILDS must stay 3 across 20 consecutive query rounds");

            // Cloned mesh has distinct Vec buffers -> rebuilds seam_adj, endpoint_grid, face_tris once each.
            let mut cloned = (*mesh).clone();
            assert_eq!(cloned.surface_patch(0), cold_patch);
            assert_eq!(pick_builds() - before, 4);
            assert_eq!(cloned.circular_rim(0), cold_rim);
            assert_eq!(pick_builds() - before, 5);
            assert_eq!(cloned.tangent_chain(0, TANGENT_CHAIN), cold_chain);
            assert_eq!(cloned.tangent_join(unflagged_edge, TANGENT_CHAIN), cold_join);
            assert_eq!(pick_builds() - before, 6);

            // In-place sharp_edges flip (without ptr/len change) must invalidate seam_adj and rebuild.
            cloned.sharp_edges[seam_edge] = true;
            let split_patch = cloned.surface_patch(0);
            assert_eq!(split_patch, cold_patch, "circle of 12 seams stays connected via the other 11 seams");
            assert_eq!(pick_builds() - before, 7);
            cloned.sharp_edges[seam_edge + 6] = true;
            let half_patch = cloned.surface_patch(0);
            assert_ne!(half_patch, cold_patch);
            assert_eq!(pick_builds() - before, 8);
            assert_eq!(cloned.circular_rim(0), vec![0]);

            // Vector reallocation / push on edges must rebuild endpoint_grid and keep outputs valid.
            cloned.edges.push(vec![Vec3::new(200.0, 0.0, 0.0), Vec3::new(205.0, 0.0, 0.0)]);
            cloned.edge_faces.push(vec![99]);
            cloned.seams.push(false);
            cloned.sharp_edges.push(true);
            cloned.smooth_edges.push(false);
            assert_eq!(cloned.tangent_chain(cloned.edges.len() - 1, TANGENT_CHAIN), vec![cloned.edges.len() - 1]);
            assert_eq!(pick_builds() - before, 9);

            // In-place edge endpoint edit must also invalidate endpoint_grid.
            let last = cloned.edges[0].len() - 1;
            cloned.edges[0][0] += Vec3::new(50.0, 0.0, 0.0);
            cloned.edges[0][last] += Vec3::new(50.0, 0.0, 0.0);
            let broken = cloned.tangent_chain(0, TANGENT_CHAIN);
            assert_eq!(broken, vec![0]);
            assert_eq!(pick_builds() - before, 10);
        });
    }

    #[test]
    fn pick_index_cache_is_thread_safe_and_bounded() {
        let mesh = Arc::new(build_picking_fixture());
        let expected_patch = mesh.surface_patch(0);
        let expected_rim = mesh.circular_rim(0);
        let expected_chain = mesh.tangent_chain(0, TANGENT_CHAIN);
        let expected_join = mesh.tangent_join(24, TANGENT_CHAIN);

        let handles: Vec<_> = (0..4)
            .map(|t| {
                let m = Arc::clone(&mesh);
                let ep = expected_patch.clone();
                let er = expected_rim.clone();
                let ec = expected_chain.clone();
                std::thread::spawn(move || {
                    for i in 0..10 {
                        assert_eq!(m.surface_patch((t + i) % 12), ep);
                        assert_eq!(m.circular_rim((t + i) % 12), er);
                        let mut c = m.tangent_chain(0, TANGENT_CHAIN);
                        c.sort_unstable();
                        let mut ec_sorted = ec.clone();
                        ec_sorted.sort_unstable();
                        assert_eq!(c, ec_sorted);
                        assert_eq!(m.tangent_join(24, TANGENT_CHAIN), expected_join);
                    }
                })
            })
            .collect();
        for h in handles {
            assert!(h.join().is_ok());
        }

        // Bounded capacity: both count safety cap (MESH_PICK_CACHE_CAP per map) and shared byte
        // budget (MESH_PICK_CACHE_MAX_BYTES) are enforced on an isolated cache so parallel unit
        // tests never evict each other's entries.
        let mut local = MeshPickCache::with_max_bytes(usize::MAX);
        let mut meshes = Vec::with_capacity(MESH_PICK_CACHE_CAP + 16);
        let mut seam_keys = Vec::with_capacity(MESH_PICK_CACHE_CAP + 16);
        let mut face_keys = Vec::with_capacity(MESH_PICK_CACHE_CAP + 16);
        let mut grid_keys = Vec::with_capacity(MESH_PICK_CACHE_CAP + 16);
        for i in 0..(MESH_PICK_CACHE_CAP + 16) {
            let mut m = build_picking_fixture();
            m.edge_faces[12][0] += i as u32;
            m.tri_face[0] += i as u32;
            m.edges[0][0].x += i as f64 * 1e-3;
            let sk = SeamAdjKey::from_mesh(&m);
            let s_val = seam_face_adj(&m);
            let s_bytes = seam_adj_bytes(&s_val);
            let (_, sb) = local.insert_in(|c| &mut c.seam_adj, sk, s_bytes, Arc::new(s_val));
            assert!(sb);
            seam_keys.push(sk);

            let fk = FaceTriKey::from_mesh(&m);
            let count = m.triangle_count().min(m.tri_face.len());
            let f_val = FaceTriIndex::build(&m.tri_face[..count]);
            let f_bytes = face_tri_index_bytes(&f_val);
            let (_, fb) = local.insert_in(|c| &mut c.face_tris, fk, f_bytes, Arc::new(f_val));
            assert!(fb);
            face_keys.push(fk);

            let tol = m.bounds().diagonal().max(1e-9) * 1e-7;
            let gk = EndpointGridKey::from_mesh(&m, tol);
            let g_val = build_endpoint_grid(&m, tol);
            let g_bytes = endpoint_grid_bytes(&g_val);
            let (_, gb) = local.insert_in(|c| &mut c.endpoint_grid, gk, g_bytes, Arc::new(g_val));
            assert!(gb);
            grid_keys.push(gk);
            meshes.push(m);
        }
        assert_eq!(local.seam_adj.len(), MESH_PICK_CACHE_CAP);
        assert_eq!(local.face_tris.len(), MESH_PICK_CACHE_CAP);
        assert_eq!(local.endpoint_grid.len(), MESH_PICK_CACHE_CAP);
        assert!(local.get_in(|c| &mut c.seam_adj, &seam_keys[0]).is_none(), "oldest seam entry evicted");
        assert!(local.get_in(|c| &mut c.face_tris, &face_keys[0]).is_none(), "oldest face entry evicted");
        assert!(local.get_in(|c| &mut c.endpoint_grid, &grid_keys[0]).is_none(), "oldest grid entry evicted");
        assert!(local.get_in(|c| &mut c.seam_adj, seam_keys.last().unwrap()).is_some(), "newest seam entry retained");
        assert!(local.get_in(|c| &mut c.face_tris, face_keys.last().unwrap()).is_some(), "newest face entry retained");
        assert!(local.get_in(|c| &mut c.endpoint_grid, grid_keys.last().unwrap()).is_some(), "newest grid entry retained");
        let empty = std::collections::HashMap::new();
        let empty_bytes = seam_adj_bytes(&empty);
        let (_, rebuilt) = local.insert_in(|c| &mut c.seam_adj, seam_keys[0], empty_bytes, Arc::new(empty));
        assert!(rebuilt);
        assert_eq!(local.seam_adj.len(), MESH_PICK_CACHE_CAP);

        // Shared byte budget: inserting across maps keeps total_bytes <= max_bytes, evicts globally
        // oldest entries across maps, and returns oversized entries uncached without clearing the cache.
        let one_seam = seam_face_adj(&meshes[0]);
        let one_seam_bytes = seam_adj_bytes(&one_seam);
        let one_face = FaceTriIndex::build(&meshes[0].tri_face[..meshes[0].triangle_count()]);
        let one_face_bytes = face_tri_index_bytes(&one_face);
        let budget = one_seam_bytes + one_face_bytes;
        let mut byte_cache = MeshPickCache::with_max_bytes(budget);
        let (_, b0) = byte_cache.insert_in(|c| &mut c.seam_adj, seam_keys[0], one_seam_bytes, Arc::new(one_seam));
        let (_, b1) = byte_cache.insert_in(|c| &mut c.face_tris, face_keys[0], one_face_bytes, Arc::new(one_face));
        assert!(b0 && b1);
        assert_eq!(byte_cache.total_bytes, budget);
        // Oversized single entry (> max_bytes) is returned directly without evicting cached entries.
        let oversized_idx = FaceTriIndex::build(&vec![0u32; 4096]);
        let oversized_bytes = face_tri_index_bytes(&oversized_idx);
        assert!(oversized_bytes > budget);
        let (_, over_ins) = byte_cache.insert_in(|c| &mut c.face_tris, face_keys[1], oversized_bytes, Arc::new(oversized_idx));
        assert!(over_ins);
        assert!(byte_cache.get_in(|c| &mut c.face_tris, &face_keys[1]).is_none());
        assert_eq!(byte_cache.total_bytes, budget);
        assert!(byte_cache.get_in(|c| &mut c.seam_adj, &seam_keys[0]).is_some());
        // Inserting an entry that exceeds remaining budget evicts globally oldest across maps (`face_keys[0]`).
        let second_seam = seam_face_adj(&meshes[1]);
        let second_seam_bytes = seam_adj_bytes(&second_seam);
        let (_, b2) = byte_cache.insert_in(|c| &mut c.seam_adj, seam_keys[1], second_seam_bytes, Arc::new(second_seam));
        assert!(b2);
        assert!(byte_cache.total_bytes <= budget);
        assert!(byte_cache.get_in(|c| &mut c.face_tris, &face_keys[0]).is_none(), "globally oldest entry across maps evicted");
    }

    #[test]
    fn pick_index_cache_invalidates_on_unsampled_in_place_edits() {
        with_isolated_pick_cache(MESH_PICK_CACHE_MAX_BYTES, || {
            let mut mesh = Mesh::default();
            // >= 256 positions, triangles, tri_face, edges, seams, sharp_edges, and smooth_edges.
            for i in 0..300usize {
                let x = i as f64;
                let base = mesh.positions.len() as u32;
                mesh.positions.extend_from_slice(&[Vec3::new(x, 0.0, 0.0), Vec3::new(x + 0.5, 1.0, 0.0), Vec3::new(x + 1.0, 0.0, 0.0)]);
                mesh.normals.extend_from_slice(&[Vec3::Z, Vec3::Z, Vec3::Z]);
                mesh.triangles.push([base, base + 1, base + 2]);
                mesh.tri_face.push((i / 2) as u32);
            }
            // Triangle 17 (vertices 51..54) starts on unused face 998 near edge 299 with +Z normals.
            mesh.positions[51] = Vec3::new(204.0, 0.0, 0.0);
            mesh.positions[52] = Vec3::new(205.0, 1.0, 0.0);
            mesh.positions[53] = Vec3::new(206.0, 0.0, 0.0);
            mesh.tri_face[17] = 998;

            // Triangle 300 gives face 500 a distant -Z normal at x=230 so tangent_join(299) starts false.
            let base_opp = mesh.positions.len() as u32;
            mesh.positions.extend_from_slice(&[Vec3::new(230.0, 0.0, 0.0), Vec3::new(231.0, 1.0, 0.0), Vec3::new(232.0, 0.0, 0.0)]);
            mesh.normals.extend_from_slice(&[-Vec3::Z, -Vec3::Z, -Vec3::Z]);
            mesh.triangles.push([base_opp, base_opp + 1, base_opp + 2]);
            mesh.tri_face.push(500);

            for i in 0..300usize {
                let x = i as f64 * 10.0;
                mesh.edges.push(vec![Vec3::new(x, 0.0, 0.0), Vec3::new(x + 5.0, 0.0, 0.0), Vec3::new(x + 10.0, 0.0, 0.0)]);
                mesh.edge_faces.push(vec![i as u32, (i + 1) as u32]);
                let is_seam = (15..=25).contains(&i);
                mesh.seams.push(is_seam);
                mesh.sharp_edges.push(!is_seam);
                mesh.smooth_edges.push(false);
            }
            // Unflagged edge at index 299 adjacent to face 0 (+Z) and face 500 (-Z).
            mesh.edges[299] = vec![Vec3::new(200.0, 0.0, 0.0), Vec3::new(205.0, 0.0, 0.0), Vec3::new(210.0, 0.0, 0.0)];
            mesh.edge_faces[299] = vec![0, 500];
            mesh.seams[299] = false;
            mesh.sharp_edges[299] = false;

            let before = pick_builds();
            let initial_bounds = mesh.bounds();
            assert_eq!(mesh.surface_patch(16), (15..=26).collect::<Vec<_>>());
            assert_eq!(mesh.tangent_chain(0, TANGENT_CHAIN).len(), 15);
            assert!(!mesh.tangent_join(299, TANGENT_CHAIN), "faces 0 (+Z) and 500 (-Z) do not meet tangentially");
            assert_eq!(pick_builds() - before, 3);

            // 1. In-place mutation of positions[17] updates bounds() and rebuilds endpoint_grid (tol changed).
            mesh.positions[17] = Vec3::new(100_000.0, 0.0, 0.0);
            let updated_bounds = mesh.bounds();
            assert_ne!(updated_bounds, initial_bounds);
            assert!(updated_bounds.max.x >= 100_000.0);
            assert_eq!(mesh.tangent_chain(0, TANGENT_CHAIN).len(), 15);
            assert_eq!(pick_builds() - before, 4);

            // 2. In-place mutation of seams[17] and sharp_edges[20] splits the seam patch immediately.
            mesh.seams[17] = false;
            assert_eq!(mesh.surface_patch(16), vec![15, 16, 17]);
            assert_eq!(pick_builds() - before, 5);
            mesh.sharp_edges[20] = true;
            assert_eq!(mesh.surface_patch(21), (21..=26).collect::<Vec<_>>());
            assert_eq!(pick_builds() - before, 6);

            // 3. In-place mutation of edges[30] endpoint updates endpoint_grid immediately.
            assert!(mesh.tangent_chain(30, TANGENT_CHAIN).contains(&31));
            assert_eq!(pick_builds() - before, 6);
            mesh.edges[30][2] += Vec3::new(0.0, 50.0, 0.0);
            assert!(!mesh.tangent_chain(30, TANGENT_CHAIN).contains(&31));
            assert_eq!(pick_builds() - before, 7);

            // 4. In-place mutation of tri_face[17] (assigning +Z triangle 17 near edge 299 to face 500)
            //    updates FaceTriIndex immediately.
            mesh.tri_face[17] = 500;
            assert!(mesh.tangent_join(299, TANGENT_CHAIN), "in-place tri_face[17] update must invalidate face_tris");
            assert_eq!(pick_builds() - before, 8);
        });
    }

    #[test]
    fn pick_index_cache_avoids_aba_across_dropped_stack_meshes() {
        let make_line_or_bend = |bend_deg: f64| {
            let mut m = Mesh { positions: vec![Vec3::ZERO, Vec3::new(10.0, 10.0, 0.0)], ..Default::default() };
            let mut p = Vec3::ZERO;
            let mut a = 0.0f64;
            for _ in 0..4 {
                let q = p + Vec3::new(cad_geom::det::cos(a), cad_geom::det::sin(a), 0.0) * 5.0;
                m.edges.push(vec![p, q]);
                m.edge_faces.push(vec![0]);
                (p, a) = (q, a + bend_deg.to_radians());
            }
            m
        };
        for _ in 0..8 {
            let smooth = make_line_or_bend(1.0);
            assert_eq!(smooth.tangent_chain(0, TANGENT_CHAIN).len(), 4);
            drop(smooth);
            let sharp = make_line_or_bend(15.0);
            assert_eq!(sharp.tangent_chain(0, TANGENT_CHAIN), vec![0]);
        }
    }
}
