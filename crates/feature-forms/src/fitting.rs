//! Tensor B-spline fitting of original logical subdivision patches.
//! Reported deviation is a sampled check on the next refinement level, not a bound: between points
//! at the same parameters, or to the nearest point of the patch where no fit passes that way.
use super::{Cage, Result, bad};
use crate::scx_values::{from_point, point as scx_point};
use solidcraft_geom::bspline::NurbsSurface;
use solidcraft_geom::form_services::form_subdivision as limits;
use solidcraft_geom::prelude::*;

/// scx's crease limit point (`form_subdivision::crease_limit`) on SolidCraft's vectors.
fn crease_limit(p: Vec3, [a, b]: [Vec3; 2]) -> Vec3 {
    from_point(limits::crease_limit(scx_point(p), [scx_point(a), scx_point(b)]))
}

/// scx's smooth limit point (`form_subdivision::smooth_limit`) on SolidCraft's vectors.
fn smooth_limit(p: Vec3, neighbors: impl IntoIterator<Item = Vec3>, diagonals: impl IntoIterator<Item = Vec3>, valence: usize) -> Vec3 {
    from_point(limits::smooth_limit(scx_point(p), neighbors.into_iter().map(scx_point), diagonals.into_iter().map(scx_point), valence))
}

/// scx's limit convergence test (`form_subdivision::converged_limit`).
fn converged_limit(current: Vec3, previous: Vec3) -> bool {
    limits::converged_limit(scx_point(current), scx_point(previous))
}
use solidcraft_values::Vec3;
use std::collections::{BTreeMap, BTreeSet};

mod regular;
pub(super) mod root_grid;

fn grid_samples_exceed_budget(roots: usize, width: usize) -> bool {
    roots.saturating_mul(width.saturating_mul(width)) > 500_000
}

fn fit_failure(detail: String, deviation: f64) -> super::SubdivisionError {
    if !(0.0..=1.0).contains(&deviation) {
        return super::SubdivisionError(detail);
    }
    // Round up at the displayed precision so entering the suggested value clears this check.
    let retry = ((deviation.next_up() * 1_000_000.0).ceil() / 1_000_000.0).min(1.0);
    super::SubdivisionError(format!("{detail}. Try a CAD fit tolerance of at least {retry:.6} mm"))
}

/// How the roots that meet at a smooth star point (an interior cage point where other than four
/// edges meet, none of them creased for good) are fitted. The limit surface has one tangent
/// plane there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StarFit {
    /// Each root on its own, as Finish fits: normals a few degrees apart at the point.
    Independent,
    /// With that tangent plane, as an offset needs it: the roots' boundary tangents at the point
    /// are brought into one plane and prescribed.
    SharedTangentPlane,
}

#[derive(Clone, Debug)]
pub struct Fit {
    pub root_basis: Option<RootBasis>,
    pub patches: Vec<NurbsSurface>,
    pub patch_roots: Vec<usize>,
    /// Source parameter rectangles, retained independently of logical face owners.
    pub charts: Vec<PatchChart>,
    pub sampled_deviation: f64,
    pub subdivision_level: usize,
}

impl Fit {
    /// Continue the original tensor fit through the ordered quad children of
    /// Catmull–Clark refinement. Evaluation-only trailing faces are excluded.
    pub fn continued_quad_patches(&self, core_faces: usize, levels: usize) -> Result<Self> {
        if levels > super::hierarchy::MAX_DEPTH || core_faces == 0 {
            return Err(bad("invalid continued tensor depth or face count"));
        }
        let children = 1usize << (2 * levels);
        let old = self.patches.get(..core_faces).ok_or_else(|| bad("missing original tensor patches"))?;
        if old.iter().enumerate().any(|(i, patch)| patch.domain() != [[0.0, 1.0], [0.0, 1.0]] || self.charts.get(i) != Some(&PatchChart::whole(i))) {
            return Err(bad("continued tensors require complete original quad charts"));
        }
        let coefficients = old.iter().fold(0usize, |sum, patch| sum.saturating_add(patch.homogeneous().len()));
        if coefficients.saturating_mul(children) > 1_000_000 {
            return Err(bad("continued tensor restriction exceeds its coefficient budget"));
        }
        let mut patches = Vec::with_capacity(core_faces * children);
        for patch in old {
            for child in 0..children {
                let mut corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
                for level in (0..levels).rev() {
                    let i = (child >> (2 * level)) & 3;
                    let a = corners[i];
                    let midpoint = |b: [f64; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                    corners = [a, midpoint(corners[(i + 1) % 4]), midpoint(corners[(i + 2) % 4]), midpoint(corners[(i + 3) % 4])];
                }
                patches.push(patch.restricted_chart(corners).map_err(|e| bad(&e.to_string()))?);
            }
        }
        Ok(Self {
            root_basis: None,
            patch_roots: (0..patches.len()).collect(),
            charts: (0..patches.len()).map(PatchChart::whole).collect(),
            patches,
            sampled_deviation: self.sampled_deviation,
            subdivision_level: self.subdivision_level,
        })
    }
}

/// One exact fitted patch's rectangle in its source quad chart.
#[derive(Clone, Debug, PartialEq)]
pub struct PatchChart {
    pub face: usize,
    pub domain: [f64; 4],
}
impl PatchChart {
    pub fn whole(face: usize) -> Self {
        Self { face, domain: [0.0, 0.0, 1.0, 1.0] }
    }
}
/// An oriented source-chart interval of one logical edge. Its parameter starts
/// at the lower logical vertex ID and is independent of display subdivision.
#[derive(Clone, Debug)]
pub struct EdgeChart {
    pub face: usize,
    pub uv: [[f64; 2]; 2],
    pub range: [f64; 2],
}

/// Fixed dyadic interpolation stations for linear control-response calculations.
/// Every neighboring root uses the same symmetric stations, including on reversal.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootBasis {
    pub level: usize,
    pub indices: Vec<usize>,
}
impl RootBasis {
    pub fn validate(&self) -> Result<()> {
        self.parameters().map(|_| ())
    }
    fn parameters(&self) -> Result<Vec<f64>> {
        if !(2..=6).contains(&self.level) || !(4..=33).contains(&self.indices.len()) {
            return Err(bad("root interpolation basis budget exceeded"));
        }
        let span = 1usize << self.level;
        if self.indices.first() != Some(&0)
            || self.indices.last() != Some(&span)
            || self.indices.windows(2).any(|p| p[0] >= p[1])
            || self.indices.iter().any(|i| *i > span || self.indices.binary_search(&(span - i)).is_err())
        {
            return Err(bad("root interpolation requires distinct symmetric dyadic stations"));
        }
        Ok(self.indices.iter().map(|i| *i as f64 / span as f64).collect())
    }
    /// Fit at fixed stations, without a tolerance check. This is linear in the controls
    /// and can also be applied to scalar influence cages packed into X/Y/Z coordinates.
    pub fn fit(&self, cage: &Cage) -> Result<Vec<NurbsSurface>> {
        let parameters = self.parameters()?;
        let width = (1usize << self.level) + 1;
        let exact = regular::patches(cage)?;
        cage.patch_grids(self.level)?
            .iter()
            .enumerate()
            .map(|(root, grid)| {
                if let Some(Some(patch)) = exact.get(root) {
                    return Ok(patch.clone());
                }
                let mut samples = Vec::with_capacity(self.indices.len() * self.indices.len());
                for &i in &self.indices {
                    for &j in &self.indices {
                        samples.push(*grid.get(i * width + j).ok_or_else(|| bad("invalid fixed root sample"))?);
                    }
                }
                fit_grid_parameters(&samples, &parameters, &NO_CORNER_TANGENTS)
            })
            .collect()
    }
    /// Independently validate the fitted geometry on the next subdivision grid.
    pub fn fit_checked(&self, cage: &Cage, tolerance: f64) -> Result<Fit> {
        if !tolerance.is_finite() || !(1e-6..=1.0).contains(&tolerance) {
            return Err(bad("CAD fit tolerance must be 0.000001..1 mm"));
        }
        let patches = self.fit(cage)?;
        let fine = cage.patch_grids(self.level + 1)?;
        let width = (1usize << (self.level + 1)) + 1;
        let mut deviation = 0.0_f64;
        for (patch, grid) in patches.iter().zip(fine) {
            for i in 0..width {
                for j in 0..width {
                    let point = patch.eval(i as f64 / (width - 1) as f64, j as f64 / (width - 1) as f64).map_err(|e| bad(&e.to_string()))?;
                    deviation = deviation.max(point.dist(*grid.get(i * width + j).ok_or_else(|| bad("invalid fixed root validation sample"))?));
                }
            }
        }
        if deviation > tolerance {
            return Err(bad(&format!("fixed root sampled deviation {deviation:.6} mm exceeds {tolerance:.6} mm")));
        }
        Ok(Fit {
            root_basis: Some(self.clone()),
            patch_roots: (0..patches.len()).collect(),
            charts: (0..patches.len()).map(PatchChart::whole).collect(),
            patches,
            sampled_deviation: deviation,
            subdivision_level: self.level,
        })
    }
}

fn at(points: &[Vec3], i: usize) -> Result<Vec3> {
    points.get(i).copied().ok_or_else(|| bad("invalid vertex"))
}

impl super::Net<'_> {
    /// [`Cage::limit_vertices`] of an all-quad net with its points at `points`.
    pub(super) fn limit_vertices(&self, points: &[Vec3], topology: &super::Topology) -> Result<Vec<Vec3>> {
        let sharp_edges: BTreeSet<_> = self.edge_creases.iter().filter(|c| c.sharpness >= 10.0).map(|c| super::key(c.edge[0], c.edge[1])).collect();
        let sharp_vertices: BTreeSet<_> = self.vertex_creases.iter().filter(|c| c.sharpness >= 10.0).map(|c| c.vertex).collect();
        let edge_values: BTreeMap<_, _> = self.edge_creases.iter().map(|c| (super::key(c.edge[0], c.edge[1]), c.sharpness)).collect();
        let vertex_values: BTreeMap<_, _> = self.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        // The creases at each point, in their order, for its corner fan.
        let mut edge_creases_at = vec![Vec::new(); points.len()];
        for (i, crease) in self.edge_creases.iter().enumerate() {
            for &v in &crease.edge {
                if let Some(list) = edge_creases_at.get_mut(v).filter(|list: &&mut Vec<usize>| list.last() != Some(&i)) {
                    list.push(i);
                }
            }
        }
        let mut vertex_creases_at = vec![Vec::new(); points.len()];
        for (i, crease) in self.vertex_creases.iter().enumerate() {
            if let Some(list) = vertex_creases_at.get_mut(crease.vertex) {
                list.push(i);
            }
        }
        let mut out = Vec::with_capacity(points.len());
        for (v, &p) in points.iter().enumerate() {
            let edges = topology.incident.get(v).ok_or_else(|| bad("invalid vertex"))?;
            let mut boundary = Vec::new();
            let mut neighbors = Vec::with_capacity(edges.len());
            let mut faces = BTreeSet::new();
            let mut sharp_neighbors = Vec::new();
            let mut has_finite = vertex_values.get(&v).is_some_and(|s| *s > 0.0 && *s < 10.0);
            let mut positive_edges = 0;
            for &ei in edges {
                let edge = topology.edges.get(ei).ok_or_else(|| bad("invalid edge"))?;
                let q = at(points, if edge.a == v { edge.b } else { edge.a })?;
                let s = if edge.faces.len() == 1 { 10.0 } else { edge_values.get(&super::key(edge.a, edge.b)).copied().unwrap_or(0.0) };
                if s > 0.0 {
                    positive_edges += 1;
                    if s < 10.0 {
                        has_finite = true;
                    }
                }
                neighbors.push(q);
                faces.extend(edge.faces.iter().copied());
                if edge.faces.len() == 1 {
                    boundary.push(q);
                }
                if edge.faces.len() == 1 || sharp_edges.contains(&super::key(edge.a, edge.b)) {
                    sharp_neighbors.push(q);
                }
            }
            if has_finite || positive_edges == 1 {
                // The faces on `v` are those of its edges, in index order as `corner_fan` takes them.
                let round: Vec<usize> = faces.iter().copied().collect();
                let none = Vec::new();
                let fan = self.fan_of(points, v, &round, edge_creases_at.get(v).unwrap_or(&none), vertex_creases_at.get(v).unwrap_or(&none))?;
                out.push(corner_limit(fan)?);
                continue;
            }
            if sharp_neighbors.len() > 2 || sharp_vertices.contains(&v) {
                out.push(p);
                continue;
            }
            if let [a, b] = sharp_neighbors.as_slice() {
                out.push(crease_limit(p, [*a, *b]));
                continue;
            }
            if let [a, b] = boundary.as_slice() {
                out.push(crease_limit(p, [*a, *b]));
                continue;
            }
            let mut diagonals = Vec::with_capacity(faces.len());
            for f in faces {
                let face = self.faces.get(f).ok_or_else(|| bad("invalid face"))?;
                let corner = face.iter().position(|&i| i == v).ok_or_else(|| bad("vertex is not on its face"))?;
                diagonals.push(at(points, face[(corner + 2) % 4])?);
            }
            out.push(smooth_limit(p, neighbors, diagonals, edges.len()));
        }
        Ok(out)
    }

    /// The limit points of an all-quad net as a linear map of its controls: for each point, the
    /// controls round it (those of the faces it is on: [`Self::limit_vertices`] reads no other)
    /// with their weights. Read off [`Self::limit_vertices`] itself with unit controls, so the
    /// masks stay in one place: the controls are coloured so that no point has two of one colour
    /// round it, and each evaluation sets three colours at once, one in each coordinate (a limit
    /// point's x is made of the controls' x alone). Nine colours on a grid numbered row by row,
    /// so three evaluations; at least 129 round a point of 64 edges.
    pub(super) fn limit_rows(&self, topology: &super::Topology) -> Result<Vec<Vec<(usize, f64)>>> {
        let mut round = vec![BTreeSet::new(); self.points];
        for face in self.faces {
            for &v in face {
                round.get_mut(v).ok_or_else(|| bad("invalid vertex"))?.extend(face.iter().copied());
            }
        }
        let mut colour = vec![usize::MAX; self.points];
        let mut colours = 0;
        for (j, near) in round.iter().enumerate() {
            let taken: BTreeSet<usize> = near.iter().flat_map(|&v| round[v].iter().map(|&k| colour[k])).collect();
            let free = (0..).find(|c| !taken.contains(c)).unwrap_or(colours);
            colour[j] = free;
            colours = colours.max(free + 1);
        }
        let mut rows: Vec<Vec<(usize, f64)>> = round.iter().map(|r| Vec::with_capacity(r.len())).collect();
        for first in (0..colours).step_by(3) {
            let unit = |c: usize, k: usize| if c == first + k { 1.0 } else { 0.0 };
            let probe: Vec<Vec3> = colour.iter().map(|&c| Vec3::new(unit(c, 0), unit(c, 1), unit(c, 2))).collect();
            let limit = self.limit_vertices(&probe, topology)?;
            for ((row, near), at) in rows.iter_mut().zip(&round).zip(&limit) {
                for &j in near {
                    let weight = match colour[j].checked_sub(first) {
                        Some(0) => at.x,
                        Some(1) => at.y,
                        Some(2) => at.z,
                        _ => continue,
                    };
                    if weight != 0.0 {
                        row.push((j, weight));
                    }
                }
            }
        }
        Ok(rows)
    }

    // Refining only the incident fan preserves exactly the next incident fan: its
    // vertices are the old corner, radial edge points and incident face centres.
    // Outer vertices are discarded before their artificial boundary rules can reach it.
    fn corner_fan(&self, points: &[Vec3], vertex: usize) -> Result<(Cage, usize)> {
        let faces: Vec<usize> = (0..self.faces.len()).filter(|&f| self.faces[f].contains(&vertex)).collect();
        let edges: Vec<usize> = (0..self.edge_creases.len()).filter(|&i| self.edge_creases[i].edge.contains(&vertex)).collect();
        let vertices: Vec<usize> = (0..self.vertex_creases.len()).filter(|&i| self.vertex_creases[i].vertex == vertex).collect();
        self.fan_of(points, vertex, &faces, &edges, &vertices)
    }
    /// [`Self::corner_fan`] of `vertex` from the faces on it and the edge and point creases at
    /// it, each given as indices in their order.
    fn fan_of(&self, points: &[Vec3], vertex: usize, faces: &[usize], edges: &[usize], vertices: &[usize]) -> Result<(Cage, usize)> {
        at(points, vertex)?;
        let faces: Vec<&Vec<usize>> = faces.iter().map(|&f| self.faces.get(f).ok_or_else(|| bad("invalid face"))).collect::<Result<_>>()?;
        let used: BTreeSet<_> = faces.iter().copied().flatten().copied().collect();
        if used.len() > 256 || faces.is_empty() {
            return Err(bad("corner fan budget exceeded"));
        }
        let ids: BTreeMap<_, _> = used.iter().enumerate().map(|(i, &v)| (v, i)).collect();
        let points = used.into_iter().map(|v| at(points, v)).collect::<Result<Vec<_>>>()?;
        let faces = faces.into_iter().map(|f| f.iter().map(|v| ids[v]).collect()).collect();
        let edge_creases = edges
            .iter()
            .filter_map(|&i| self.edge_creases.get(i))
            .map(|e| super::EdgeCrease { edge: e.edge.map(|v| ids[&v]), sharpness: e.sharpness })
            .collect();
        let vertex_creases = vertices
            .iter()
            .filter_map(|&i| self.vertex_creases.get(i))
            .map(|v| super::VertexCrease { vertex: ids[&vertex], sharpness: v.sharpness })
            .collect();
        Ok((Cage { points, faces, edge_creases, vertex_creases }, ids[&vertex]))
    }
}

/// The limit of a corner fan's point (`(fan, index)`), refining only the fan round it until it
/// settles.
fn corner_limit((mut fan, mut index): (Cage, usize)) -> Result<Vec3> {
    let mut previous = fan.point(index)?;
    for step in 0..96 {
        let next = fan.step()?;
        let point = next.point(index)?;
        if step > 12 && converged_limit(point, previous) {
            return Ok(point);
        }
        (fan, index) = next.net().corner_fan(&next.points, index)?;
        previous = point;
    }
    Err(bad("crease corner limit did not converge within its evaluation budget"))
}

impl Cage {
    /// Limit positions, using closed masks for smooth/fully sharp corners and bounded
    /// local refinement for semi-sharp corners and darts.
    pub fn limit_vertices(&self) -> Result<Vec<Vec3>> {
        if self.faces.iter().any(|f| f.len() != 4) {
            return Ok(self.step()?.limit_vertices()?.into_iter().take(self.points.len()).collect());
        }
        let topology = self.topology()?;
        self.net().limit_vertices(&self.points, &topology)
    }
    fn patch_grids(&self, level: usize) -> Result<Vec<Vec<Vec3>>> {
        if self.faces.iter().any(|f| f.len() != 4) {
            return Err(bad("CAD fitting currently requires quad root patches"));
        }
        self.refined_budget_at(level, 7, super::MAX_EVAL_FACES)?;
        let n = 1_usize << level;
        let width = n + 1;
        if grid_samples_exceed_budget(self.faces.len(), width) {
            return Err(bad("patch sample budget exceeded"));
        }
        let tags: Vec<_> = (0..self.faces.len()).map(|f| (f, [[0, 0], [n, 0], [n, n], [0, n]])).collect();
        sample_grids(self.clone(), tags, level, n, self.faces.len())
    }

    pub fn fit_patches(&self, tolerance: f64) -> Result<Fit> {
        self.fit_patches_with(tolerance, StarFit::Independent)
    }
    /// [`Self::fit_patches`], with the roots at smooth star points fitted as `stars` says.
    pub fn fit_patches_with(&self, tolerance: f64, stars: StarFit) -> Result<Fit> {
        if !tolerance.is_finite() || !(1e-6..=1.0).contains(&tolerance) {
            return Err(bad("CAD fit tolerance must be 0.000001..1 mm"));
        }
        if self.faces.iter().any(|f| f.len() != 4) {
            self.validate()?;
            let mut fit = self.step()?.fit_patches_with(tolerance, stars)?;
            fit.root_basis = None;
            let roots: Vec<_> = self.faces.iter().enumerate().flat_map(|(i, f)| std::iter::repeat_n(i, f.len())).collect();
            for root in &mut fit.patch_roots {
                *root = *roots.get(*root).ok_or_else(|| bad("invalid non-quad patch root"))?;
            }
            fit.subdivision_level += 1;
            return Ok(fit);
        }
        // Prefer a compact common root basis. Tiled fitting remains a bounded
        // fallback for cages whose interior detail needs more tensor controls.
        match self.fit_root_patches_with(tolerance, 2, stars) {
            Ok(fit) => return Ok(fit),
            // Tiles are fitted each on its own, without the tangent plane asked for.
            Err(error) if stars == StarFit::SharedTangentPlane => return Err(error),
            Err(_) => {}
        }
        let tiled = self.fit_tiled_patches(tolerance, 2..=6);
        if tiled.is_err()
            && let Ok(Some(fit)) = regular::fit_neighborhood(self, tolerance)
        {
            return Ok(fit);
        }
        if tiled.is_err()
            && let Ok(fit) = self.fit_root_patches_across_surface(tolerance)
        {
            return Ok(fit);
        }
        tiled
    }
    fn fit_tiled_patches(&self, tolerance: f64, levels: std::ops::RangeInclusive<usize>) -> Result<Fit> {
        let mut best = f64::INFINITY;
        for level in levels {
            let grids = self.patch_grids(level)?;
            let fine = match self.patch_grids(level + 1) {
                Ok(g) => g,
                Err(e) => {
                    return Err(fit_failure(
                        format!("CAD fit validation budget: {e}; best sampled deviation {best:.6} mm, requested {tolerance:.6} mm"),
                        best,
                    ));
                }
            };
            let n = (1_usize << level) + 1;
            let check = 2 * n - 1;
            // Keep CAD surface evaluators small at the highest sampling density.
            // Tiles share the same limit samples along every boundary; their physical
            // faces still map to the original editable face through patch_roots.
            let span = (n - 1).min(16);
            let tiles = (n - 1) / span;
            let mut patches = Vec::with_capacity(grids.len() * tiles * tiles);
            let mut patch_roots = Vec::with_capacity(patches.capacity());
            let mut charts = Vec::with_capacity(patches.capacity());
            let mut worst = 0.0_f64;
            for (root, (grid, reference)) in grids.iter().zip(fine).enumerate() {
                for u in 0..tiles {
                    for v in 0..tiles {
                        let mut samples = Vec::with_capacity((span + 1) * (span + 1));
                        for i in 0..=span {
                            for j in 0..=span {
                                samples.push(*grid.get((u * span + i) * n + v * span + j).ok_or_else(|| bad("invalid tile sample"))?);
                            }
                        }
                        let patch = fit_grid(&samples, span + 1)?;
                        for i in 0..=2 * span {
                            for j in 0..=2 * span {
                                let p = patch.eval(i as f64 / (2 * span) as f64, j as f64 / (2 * span) as f64).map_err(|e| bad(&e.to_string()))?;
                                let k = (2 * u * span + i) * check + 2 * v * span + j;
                                worst = worst.max(p.dist(*reference.get(k).ok_or_else(|| bad("invalid validation grid"))?));
                            }
                        }
                        patches.push(patch);
                        patch_roots.push(root);
                        charts.push(PatchChart {
                            face: root,
                            domain: [u as f64 / tiles as f64, v as f64 / tiles as f64, (u + 1) as f64 / tiles as f64, (v + 1) as f64 / tiles as f64],
                        });
                    }
                }
            }
            if worst <= tolerance {
                return Ok(Fit { root_basis: None, patches, patch_roots, charts, sampled_deviation: worst, subdivision_level: level });
            }
            best = best.min(worst);
        }
        Err(fit_failure(format!("sampled CAD fit deviation {best:.6} mm exceeds {tolerance:.6} mm at the supported refinement budget"), best))
    }
}

pub(super) fn sample_grids(
    mut cage: Cage,
    mut tags: Vec<(usize, [[usize; 2]; 4])>,
    steps: usize,
    span: usize,
    roots: usize,
) -> Result<Vec<Vec<Vec3>>> {
    let width = span + 1;
    if grid_samples_exceed_budget(roots, width) {
        return Err(bad("patch sample budget exceeded"));
    }
    for _ in 0..steps {
        let mut next = Vec::with_capacity(tags.len() * 4);
        for (root, uv) in tags {
            let center = [(uv[0][0] + uv[1][0] + uv[2][0] + uv[3][0]) / 4, (uv[0][1] + uv[1][1] + uv[2][1] + uv[3][1]) / 4];
            for i in 0..4 {
                let a = uv[i];
                let b = uv[(i + 1) % 4];
                let c = uv[(i + 3) % 4];
                next.push((root, [a, [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2], center, [(a[0] + c[0]) / 2, (a[1] + c[1]) / 2]]));
            }
        }
        cage = cage.step()?;
        tags = next;
    }
    let limit = cage.limit_vertices()?;
    let mut grids = vec![vec![None; width * width]; roots];
    for (face, (root, uv)) in cage.faces.iter().zip(tags) {
        let grid = grids.get_mut(root).ok_or_else(|| bad("invalid root patch"))?;
        for (&vertex, uv) in face.iter().zip(uv) {
            let slot = grid.get_mut(uv[0] * width + uv[1]).ok_or_else(|| bad("patch parameter outside its grid"))?;
            *slot = Some(*limit.get(vertex).ok_or_else(|| bad("invalid limit vertex"))?);
        }
    }
    grids.into_iter().map(|g| g.into_iter().map(|p| p.ok_or_else(|| bad("incomplete patch sample grid"))).collect()).collect()
}

fn fit_grid(samples: &[Vec3], n: usize) -> Result<NurbsSurface> {
    let parameters: Vec<_> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    fit_grid_parameters(samples, &parameters, &NO_CORNER_TANGENTS)
}
/// One root's prescribed boundary tangents at its corners: `[c][0]` towards the next corner,
/// `[c][1]` towards the previous one.
type CornerTangents = [[Option<Vec3>; 2]; 4];
const NO_CORNER_TANGENTS: CornerTangents = [[None; 2]; 4];
fn fit_grid_parameters(samples: &[Vec3], parameters: &[f64], tangents: &CornerTangents) -> Result<NurbsSurface> {
    let tangents = tangents.map(|pair| pair.map(|t| t.map(|t| [t.x, t.y, t.z])));
    let fit =
        solidcraft_geom::form_services::form_fit::fit_cubic_tensor_with_end_tangents(&crate::scx_values::points(samples), parameters, &tangents)
            .map_err(|error| bad(&error.to_string()))?;
    NurbsSurface::from_scx(&fit).map_err(|e| bad(&e.to_string()))
}

/// The root corners `(root, corner)` around a smooth star point, in cyclic order: the edge to
/// one's previous corner is the edge to the following one's next corner.
type StarRing = Vec<(usize, usize)>;

impl Cage {
    /// The patches of a [`StarFit::SharedTangentPlane`] fit and the edges between them. `None`
    /// where it is the [`StarFit::Independent`] one.
    pub fn star_fit_counts(&self) -> Result<Option<(usize, usize)>> {
        let quads = if self.faces.iter().all(|f| f.len() == 4) { self } else { &self.step()? };
        Ok(if quads.star_rings()?.is_empty() { None } else { Some((quads.faces.len(), quads.topology()?.edges.len())) })
    }
    /// The rings of a quad cage's smooth star points. None for a cage with a point where only two
    /// edges meet: Finish gives its roots exact pole charts, a CAD face for every knot cell, which
    /// the denser star fit would multiply (a cube with one dissolved edge: 38 faces to 926).
    fn star_rings(&self) -> Result<Vec<StarRing>> {
        let topology = self.topology()?;
        if topology.incident.iter().any(|edges| edges.len() == 2) {
            return Ok(Vec::new());
        }
        // A smaller sharpness decays: the limit surface is smooth there.
        let creased: BTreeSet<_> = self.edge_creases.iter().filter(|c| c.sharpness >= 10.0).map(|c| super::key(c.edge[0], c.edge[1])).collect();
        let pinned: BTreeSet<_> = self.vertex_creases.iter().filter(|c| c.sharpness >= 10.0).map(|c| c.vertex).collect();
        // Each point's root corners, by the next point along the root.
        let mut corners = vec![BTreeMap::new(); self.points.len()];
        for (root, face) in self.faces.iter().enumerate() {
            for (corner, (&v, &next)) in face.iter().zip(face.iter().cycle().skip(1)).enumerate() {
                corners.get_mut(v).ok_or_else(|| bad("invalid vertex"))?.insert(next, (root, corner));
            }
        }
        let mut rings = Vec::new();
        for (v, (edges, corners)) in topology.incident.iter().zip(&corners).enumerate() {
            let smooth =
                |&e: &usize| topology.edges.get(e).is_some_and(|edge| edge.faces.len() == 2 && !creased.contains(&super::key(edge.a, edge.b)));
            if edges.len() == 4 || pinned.contains(&v) || !edges.iter().all(smooth) {
                continue;
            }
            let mut ring: StarRing = corners.values().take(1).copied().collect();
            while let Some(&(root, corner)) = ring.last()
                && ring.len() < edges.len()
            {
                let previous = self.faces.get(root).and_then(|f| f.get((corner + 3) % 4)).ok_or_else(|| bad("invalid root corner"))?;
                ring.push(*corners.get(previous).ok_or_else(|| bad("vertex fan is not a closed cycle"))?);
            }
            rings.push(ring);
        }
        Ok(rings)
    }
}

/// Each root's corner tangents for the stations `indices` of grids `span` wide: around each ring,
/// the plain boundary interpolants' end tangents brought into one plane. Both roots along an edge
/// get the same tangent, so their boundary curves stay one.
fn corner_tangents(
    rings: &[StarRing],
    grids: &[Vec<Vec3>],
    span: usize,
    indices: &BTreeSet<usize>,
    parameters: &[f64],
) -> Result<Vec<CornerTangents>> {
    use solidcraft_geom::form_services::form_fit::{cubic_start_tangent, star_tangents};
    let mut tangents = vec![NO_CORNER_TANGENTS; grids.len()];
    for ring in rings {
        let mut plain = Vec::with_capacity(ring.len());
        for &(root, corner) in ring {
            let grid = grids.get(root).ok_or_else(|| bad("invalid root sample grid"))?;
            let boundary = indices.iter().map(|&s| {
                let (u, v) = match corner {
                    0 => (s, 0),
                    1 => (span, s),
                    2 => (span - s, span),
                    _ => (0, span - s),
                };
                grid.get(u * (span + 1) + v).copied().ok_or_else(|| bad("invalid root boundary sample"))
            });
            let boundary: Vec<[f64; 3]> = boundary.map(|p| p.map(|p| [p.x, p.y, p.z])).collect::<Result<_>>()?;
            plain.push(cubic_start_tangent(parameters, &boundary).map_err(|e| bad(&e.to_string()))?);
        }
        let shared = star_tangents(&plain);
        for ((&(root, corner), next), previous) in ring.iter().zip(&shared).zip(shared.iter().cycle().skip(1)) {
            *tangents.get_mut(root).and_then(|t| t.get_mut(corner)).ok_or_else(|| bad("invalid root corner"))? =
                [Some(Vec3::from(*next)), Some(Vec3::from(*previous))];
        }
    }
    Ok(tangents)
}

impl Cage {
    /// Exact source chart pieces of an edge, parameterized from its lower ID.
    pub fn edge_charts(&self, edge: [usize; 2]) -> Result<Vec<EdgeChart>> {
        self.edge_charts_many(&[edge])?.pop().ok_or_else(|| bad("source edge chart is missing"))
    }
    pub fn edge_charts_many(&self, edges: &[[usize; 2]]) -> Result<Vec<Vec<EdgeChart>>> {
        if edges.is_empty() || edges.len() > 65_536 {
            return Err(bad("source edge chart request exceeds its topology budget"));
        }
        if self.faces.iter().any(|face| face.len() != 4) {
            // The fitter quadrangulates every face once when any root is an
            // n-gon. Preserve that exact child chart order and the two dyadic
            // halves of each original edge; logical IDs remain unchanged.
            let topology = self.topology()?;
            let paths = edges
                .iter()
                .map(|edge| {
                    let midpoint = topology.lookup.get(&super::key(edge[0], edge[1])).copied().ok_or_else(|| bad("select a visible source edge"))?;
                    Ok(vec![edge[0].min(edge[1]), self.points.len() + midpoint, edge[0].max(edge[1])])
                })
                .collect::<Result<Vec<_>>>()?;
            edge_charts(&self.step()?, &paths, None, None)
        } else {
            let paths: Vec<_> = edges.iter().map(|e| vec![e[0].min(e[1]), e[0].max(e[1])]).collect();
            edge_charts(self, &paths, None, None)
        }
    }
}
type ChartCorners = (usize, [[f64; 2]; 4]);
type PathSpan = (usize, usize, [usize; 2]);
pub(crate) fn edge_charts(
    cage: &Cage,
    paths: &[Vec<usize>],
    owners: Option<&[Option<usize>]>,
    origins: Option<&[ChartCorners]>,
) -> Result<Vec<Vec<EdgeChart>>> {
    if paths.is_empty() || paths.len() > 65_536 || paths.iter().map(Vec::len).sum::<usize>() > 262_144 {
        return Err(bad("source edge chart request exceeds its topology budget"));
    }
    if owners.is_some_and(|o| o.len() != cage.faces.len()) || origins.is_some_and(|o| o.len() != cage.faces.len()) {
        return Err(bad("source chart ownership does not match the evaluator"));
    }
    let mut spans = BTreeMap::<_, Vec<PathSpan>>::new();
    for (path_index, path) in paths.iter().enumerate() {
        if !(2..=1025).contains(&path.len()) || path.first() >= path.last() {
            return Err(bad("logical edge needs a bounded path oriented from its lower vertex ID"));
        }
        let mut unique = BTreeSet::new();
        for (index, pair) in path.windows(2).enumerate() {
            let key = super::key(pair[0], pair[1]);
            if pair[0] == pair[1] || pair.iter().any(|&v| v >= cage.points.len()) || !unique.insert(key) {
                return Err(bad("logical edge has an invalid or repeated evaluator segment"));
            }
            spans.entry(key).or_default().push((path_index, index, [pair[0], pair[1]]));
        }
    }
    let mut result = vec![Vec::new(); paths.len()];
    let mut covered = vec![BTreeSet::new(); paths.len()];
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    for (face_id, face) in cage.faces.iter().enumerate() {
        if owners.is_some_and(|owners| owners[face_id].is_none()) {
            continue;
        }
        for side in 0..face.len() {
            let (a, b) = (face[side], face[(side + 1) % face.len()]);
            let Some(entries) = spans.get(&super::key(a, b)) else { continue };
            if face.len() != 4 {
                return Err(bad("source edge charts require quad faces"));
            }
            let (root, uv) = origins.map_or((face_id, corners), |origins| origins[face_id]);
            for &(path, span, directed) in entries {
                let pair = if directed == [a, b] { [side, (side + 1) % 4] } else { [(side + 1) % 4, side] };
                let count = (paths[path].len() - 1) as f64;
                result[path].push(EdgeChart { face: root, uv: [uv[pair[0]], uv[pair[1]]], range: [span as f64 / count, (span + 1) as f64 / count] });
                covered[path].insert(span);
            }
        }
    }
    if covered.iter().zip(paths).any(|(covered, path)| covered.len() != path.len() - 1) {
        return Err(bad("logical edge is not on the visible source topology"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::prelude::*;

    #[test]
    fn corner_limits_from_a_points_own_faces_equal_those_from_the_whole_cage() {
        // `limit_vertices` hands each semi-sharp point's faces and creases to its corner fan;
        // `corner_fan` finds them by scanning the whole cage. The limits must be the same bits.
        use super::super::{Cage, primitives::Parameters};
        use solidcraft_math::det::DetMath;
        let mut wavy = Parameters { kind: "face".into(), dimensions: [60.0, 40.0, 1.0], segments: [6, 4, 1], ..Default::default() }.build().unwrap();
        for p in &mut wavy.points {
            p.z = 4.0 * (p.x / 13.0).det_sin() * (p.y / 9.0).det_cos();
        }
        let at =
            |x: f64, y: f64| (0..wavy.points.len()).find(|&i| (wavy.points[i].x - x).abs() < 1e-9 && (wavy.points[i].y - y).abs() < 1e-9).unwrap();
        let semi: Vec<[usize; 2]> = [-20.0, -10.0, 0.0, 10.0].iter().map(|&y| [at(0.0, y), at(0.0, y + 10.0)]).collect();
        let dart: Vec<[usize; 2]> = [-30.0, -20.0, -10.0].iter().map(|&x| [at(x, 0.0), at(x + 10.0, 0.0)]).collect();
        let point = at(20.0, -10.0);
        let wavy = wavy.with_creases(&semi, &[], 2.5).unwrap().with_creases(&dart, &[], 10.0).unwrap().with_creases(&[], &[point], 1.5).unwrap();
        let cube = Parameters::default().build().unwrap();
        let cube = cube.with_creases(&cube.edges().unwrap(), &[0], 2.5).unwrap();
        let mut sheet = Parameters { kind: "face".into(), dimensions: [60.0, 60.0, 1.0], segments: [6, 6, 1], ..Default::default() }.build().unwrap();
        for p in &mut sheet.points {
            p.z = 6.0 * (p.x / 17.0).det_sin() * (p.y / 23.0).det_cos();
        }
        let rim: Vec<usize> = sheet.boundary_loops().unwrap().concat();
        let inner: Vec<[usize; 2]> = sheet.edges().unwrap().into_iter().filter(|e| !e.iter().all(|v| rim.contains(v))).collect();
        let sheet = sheet.with_creases(&inner, &[], 5.0).unwrap();
        let cages: Vec<Cage> = vec![wavy.clone(), wavy.step().unwrap(), cube.clone(), cube.step().unwrap(), sheet.clone(), sheet.step().unwrap()];
        let mut compared = 0;
        for cage in &cages {
            let limit = cage.limit_vertices().unwrap();
            let net = cage.net();
            for (v, &reached) in limit.iter().enumerate() {
                let finite = |s: f64| s > 0.0 && s < 10.0;
                if !cage.edge_creases.iter().any(|c| c.edge.contains(&v) && finite(c.sharpness))
                    && !cage.vertex_creases.iter().any(|c| c.vertex == v && finite(c.sharpness))
                {
                    continue;
                }
                let scanned = super::corner_limit(net.corner_fan(&cage.points, v).unwrap()).unwrap();
                let bits = |p: solidcraft_values::Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
                assert_eq!(bits(reached), bits(scanned), "point {v}");
                compared += 1;
            }
        }
        assert!(compared > 100, "only {compared} semi-sharp points compared");
    }

    #[test]
    fn a_form_fit_budget_error_names_a_tolerance_that_passes() {
        for (kind, size, requested, reason) in
            [("sphere", 50.0, 0.001, "CAD fit validation budget"), ("box", 2_000.0, 0.001, "supported refinement budget")]
        {
            let cage = super::super::primitives::Parameters { kind: kind.into(), dimensions: [size; 3], ..Default::default() }.build().unwrap();
            let error = cage.fit_patches(requested).unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
            let (_, retry) = error.split_once("Try a CAD fit tolerance of at least ").unwrap_or_else(|| panic!("missing retry tolerance: {error}"));
            let retry: f64 = retry.trim_end_matches(" mm").parse().unwrap();
            assert!(retry > requested && retry <= 1.0, "{error}");
            let fit = cage.fit_patches(retry).unwrap();
            assert!(fit.sampled_deviation <= retry, "{fit:?}");
        }
    }

    /// 0.01 mm is refused at the same parameters (0.035 mm apart at best), though the patches lie
    /// closer than that to the surface.
    #[test]
    fn a_form_whose_fit_only_slides_along_its_surface_is_not_refused() {
        let sphere = super::super::primitives::Parameters { kind: "sphere".into(), dimensions: [50.0; 3], ..Default::default() };
        let cage = sphere.build().unwrap();
        let fit = cage.fit_patches(0.01).unwrap();
        assert!(fit.sampled_deviation <= 0.01, "{}", fit.sampled_deviation);
        // Neither a common root basis nor level 5's four tiles a face.
        assert!(fit.root_basis.is_none() && fit.subdivision_level == 5 && fit.patches.len() == cage.faces.len());
    }

    /// #37130: a cylinder's 16-sided opening filled by quads that meet at one point, and by quads
    /// that all start at one rim point.
    #[test]
    fn a_filled_cylinder_end_fits_at_the_default_tolerance_with_shared_seams() {
        use super::super::topology_tools::FillMode;
        let cylinder = super::super::primitives::Parameters { kind: "cylinder".into(), dimensions: [40.0, 40.0, 60.0], ..Default::default() };
        let open = cylinder.build().unwrap().delete_faces(&(32..48).collect::<Vec<_>>()).unwrap();
        let [rim] = <[_; 1]>::try_from(open.boundary_loops().unwrap()).unwrap();
        assert_eq!(rim.len(), 16);
        for mode in [FillMode::Automatic, FillMode::Minimal] {
            let cage = open.fill_boundaries(&[[rim[0], rim[1]]], mode).unwrap();
            let fit = cage.fit_patches(0.05).unwrap();
            assert!(fit.sampled_deviation <= 0.05 && fit.patches.len() == cage.faces.len(), "{}", fit.sampled_deviation);
            for charts in cage.edge_charts_many(&cage.edges().unwrap()).unwrap() {
                let [a, b] = charts.as_slice() else { panic!("a closed cage has two charts at each edge") };
                let gap = fit.patches[a.face].widest_gap_along(a.uv, &fit.patches[b.face], b.uv, 32).unwrap();
                assert!(gap < 1e-10, "{gap}");
            }
        }
    }

    #[test]
    fn fitted_tile_charts_and_hierarchical_edge_parameters_preserve_source_intervals() {
        let cage = super::super::primitive("box", 10.0, 1).unwrap();
        let fit = cage.fit_tiled_patches(1.0, 5..=5).unwrap();
        assert_eq!(fit.patches.len(), 24);
        assert_eq!(fit.charts.len(), fit.patches.len());
        for root in 0..6 {
            let tiles: Vec<_> = fit.charts.iter().filter(|chart| chart.face == root).map(|chart| chart.domain).collect();
            assert_eq!(tiles, vec![[0.0, 0.0, 0.5, 0.5], [0.0, 0.5, 0.5, 1.0], [0.5, 0.0, 1.0, 0.5], [0.5, 0.5, 1.0, 1.0]]);
        }
        let h = super::super::hierarchy::Hierarchy::new(cage).unwrap().subdivide(&[0], [2, 2]).unwrap();
        let layout = h.layout().unwrap();
        let (edge, path) = layout.paths.iter().find(|(_, path)| path.len() > 2).unwrap();
        let forward = h.edge_charts(*edge, true).unwrap();
        let reverse = h.edge_charts([edge[1], edge[0]], true).unwrap();
        assert_eq!(forward.len(), reverse.len());
        for (a, b) in forward.iter().zip(reverse) {
            assert_eq!(a.face, b.face);
            assert_eq!(a.range, b.range);
            assert_eq!(a.uv, b.uv);
            assert!(a.uv[0][0] == a.uv[1][0] || a.uv[0][1] == a.uv[1][1]);
        }
        assert!(forward.iter().any(|c| c.range == [0.0, 1.0 / (path.len() - 1) as f64]));
        let evaluated = h.edge_charts(*edge, false).unwrap();
        assert!(evaluated.iter().all(|c| c.uv.iter().flatten().all(|&v| v == 0.0 || v == 1.0)));
    }

    #[test]
    fn regular_tensor_patches_match_dense_subdivision_even_beside_an_open_boundary() {
        let mut plane = super::super::primitives::Parameters { kind: "face".into(), dimensions: [2.0; 3], segments: [4; 3], ..Default::default() }
            .build()
            .unwrap();
        for (i, p) in plane.points.iter_mut().enumerate() {
            p.z = 0.2 * p.x * p.y + 0.1 * p.x * p.x + (i % 3) as f64 * 0.07;
        }
        let torus =
            super::super::primitives::Parameters { kind: "torus".into(), radii: [3.0, 0.8], segments: [2; 3], ..Default::default() }.build().unwrap();
        for cage in [plane, torus] {
            let patches = super::regular::patches(&cage).unwrap();
            assert!(patches.iter().any(Option::is_some));
            let grids = cage.patch_grids(5).unwrap();
            let mut count = 0;
            for (patch, grid) in patches.iter().zip(grids) {
                if let Some(patch) = patch {
                    assert_eq!(patch.count(), [4, 4]);
                    for i in 0..33 {
                        for j in 0..33 {
                            let actual = patch.eval(i as f64 / 32.0, j as f64 / 32.0).unwrap();
                            assert!(actual.dist(grid[i * 33 + j]) < 1e-10, "exact regular patch drift: {:?}", actual - grid[i * 33 + j]);
                        }
                    }
                    count += 1;
                }
            }
            assert!(count > 0);
        }
    }

    /// #23996: measure the normal angle across every interior seam of a finished Form. A regular
    /// face gets an exact tensor patch, so its seams are smooth; a face touching a star point (a
    /// cage vertex whose valence is not 4) falls to the independent per-face fit, which ties
    /// positions but not cross-boundary derivatives. This pins the current behaviour; the fix
    /// lowers the star-point bound.
    #[test]
    fn star_point_seams_are_only_positional_today() {
        use solidcraft_math::det::DetMath;
        use solidcraft_values::Vec3;
        // Four spans a side: interior faces have all vertices valence 4 (regular), corners have
        // valence 3 (star points) and the seams beside them are the issue's other kinds.
        let cage = super::super::primitive("box", 2.0, 4).unwrap();
        let fit = cage.fit_root_patches(0.05).unwrap();
        let topo = cage.topology().unwrap();
        let boundary = |face: &[usize], a: usize, b: usize| -> Option<(usize, bool)> {
            (0..face.len()).find_map(|i| {
                let (x, y) = (face[i], face[(i + 1) % face.len()]);
                if x == a && y == b {
                    Some((i, false))
                } else if x == b && y == a {
                    Some((i, true))
                } else {
                    None
                }
            })
        };
        // A whole-face patch maps the face's corners to (u, v) = (0,0), (1,0), (1,1), (0,1).
        let sample = |patch: &super::NurbsSurface, corner: usize, reversed: bool, t: f64| -> (Vec3, Vec3) {
            let s = if reversed { 1.0 - t } else { t };
            let (u, v) = match corner {
                0 => (s, 0.0),
                1 => (1.0, s),
                2 => (1.0 - s, 1.0),
                _ => (0.0, 1.0 - s),
            };
            let jet = patch.jet([u, v]).unwrap();
            (jet.point, jet.normal().expect("a fitted patch is not singular"))
        };
        let regular_face = |f: usize| cage.faces[f].iter().all(|&v| topo.incident[v].len() == 4);
        let (mut regular_worst, mut beside_worst, mut star_worst) = (0.0f64, 0.0f64, 0.0f64);
        let (mut regular, mut beside, mut star) = (0, 0, 0);
        for edge in &topo.edges {
            if edge.faces.len() != 2 {
                continue;
            }
            let (fa, fb) = (edge.faces[0], edge.faces[1]);
            let (Some((ca, ra)), Some((cb, rb))) = (boundary(&cage.faces[fa], edge.a, edge.b), boundary(&cage.faces[fb], edge.a, edge.b)) else {
                panic!("an interior edge is not on both of its faces");
            };
            let kind = if topo.incident[edge.a].len() != 4 || topo.incident[edge.b].len() != 4 {
                2
            } else if !regular_face(fa) || !regular_face(fb) {
                1
            } else {
                0
            };
            for k in 0..=16 {
                let t = k as f64 / 16.0;
                let (pa, na) = sample(&fit.patches[fa], ca, ra, t);
                let (pb, nb) = sample(&fit.patches[fb], cb, rb, t);
                assert!(pa.dist(pb) < 1e-6, "the seam is closed: {pa:?} versus {pb:?}");
                let angle = na.dot(nb).clamp(-1.0, 1.0).det_acos().to_degrees();
                match kind {
                    2 => star_worst = star_worst.max(angle),
                    1 => beside_worst = beside_worst.max(angle),
                    _ => regular_worst = regular_worst.max(angle),
                }
            }
            match kind {
                2 => star += 1,
                1 => beside += 1,
                _ => regular += 1,
            }
        }
        eprintln!(
            "{regular} regular, worst G1 {regular_worst} deg; {beside} beside a star-point face, worst G1 {beside_worst} deg; {star} ending at a star point, worst G1 {star_worst} deg"
        );
        assert!(regular > 0 && star > 0, "the case has both seam kinds");
        assert!(regular_worst < 0.01, "regular seams are smooth: {regular_worst} deg");
        assert!(star_worst > 1.0, "a star-point seam still kinks today: {star_worst} deg");
    }

    #[test]
    fn fixed_root_basis_is_linear_and_rechecks_the_geometry_independently() {
        use solidcraft_values::Vec3;
        let cage = super::super::primitive("box", 2.0, 1).unwrap();
        let fit = cage.fit_root_patches_at(0.02, 3).unwrap();
        let basis = fit.root_basis.as_ref().unwrap();
        assert!(basis.level >= 3);
        let checked = basis.fit_checked(&cage, 0.02).unwrap();
        assert_eq!(checked.patches, fit.patches);
        let transform = |p: Vec3| Vec3::new(1.4 * p.x + 3.0, 0.8 * p.y - 2.0, 1.1 * p.z + 4.0);
        let mut moved = cage.clone();
        for p in &mut moved.points {
            *p = transform(*p);
        }
        for (a, b) in basis.fit(&moved).unwrap().iter().zip(&fit.patches) {
            for (p, q) in a.homogeneous().iter().zip(b.homogeneous()) {
                assert!(p.project().unwrap().dist(transform(q.project().unwrap())) < 1e-10);
            }
        }
        let mut influence = cage.clone();
        influence.points.fill(Vec3::ZERO);
        influence.points[0].x = 1.0;
        let response = basis.fit(&influence).unwrap();
        let mut pulled = cage.clone();
        pulled.points[0] += Vec3::new(0.3, 0.2, -0.1);
        for ((a, b), response) in basis.fit(&pulled).unwrap().iter().zip(&fit.patches).zip(response) {
            for ((p, q), r) in a.homogeneous().iter().zip(b.homogeneous()).zip(response.homogeneous()) {
                let expected = q.project().unwrap() + Vec3::new(0.3, 0.2, -0.1) * r.project().unwrap().x;
                assert!(p.project().unwrap().dist(expected) < 1e-10);
            }
        }
        let encoded = serde_json::to_string(basis).unwrap();
        assert_eq!(serde_json::from_str::<super::RootBasis>(&encoded).unwrap(), *basis);
        for invalid in [
            super::RootBasis { level: usize::MAX, indices: vec![] },
            super::RootBasis { level: 3, indices: vec![0, 1, 4, 9] },
            super::RootBasis { level: 3, indices: vec![0, 2, 2, 8] },
        ] {
            assert!(invalid.fit(&cage).is_err());
        }
        assert!(cage.fit_root_patches_at(0.02, usize::MAX).is_err());
    }
    #[test]
    fn root_fits_keep_one_surface_per_face_and_validate_between_samples() {
        let c = super::super::primitive("box", 40.0, 2).unwrap();
        for cage in [
            c.clone(),
            c.extrude_faces(&[0], solidcraft_values::Vec3::Z * 8.0).unwrap(),
            c.extrude_faces(&[0], solidcraft_values::Vec3::X * 8.0).unwrap(),
        ] {
            let fit = cage.fit_root_patches(0.01).unwrap();
            assert_eq!(fit.patches.len(), cage.faces.len());
            assert!(fit.sampled_deviation <= 0.01);
            assert!(fit.patches.iter().all(|p| p.count().iter().all(|&n| n <= 33)));
            solidcraft_geom::note!(
                "root fit: {} faces, level{}, controls{:?}, deviation{}",
                fit.patches.len(),
                fit.subdivision_level,
                fit.patches.iter().map(|p| p.count()).max(),
                fit.sampled_deviation
            );
        }
    }
    #[test]
    fn compact_sphere_fit_matches_full_cage_samples_and_preserves_shared_seams() {
        let cage = super::super::primitives::Parameters { kind: "sphere".into(), dimensions: [10.0; 3], segments: [4, 4, 2], ..Default::default() }
            .build()
            .unwrap();
        let fit = super::regular::fit_neighborhood(&cage, 0.01).unwrap().unwrap();
        assert!(fit.root_basis.is_none(), "a compact fit cannot reuse the full-cage fixed basis");
        assert!(fit.sampled_deviation <= 0.01);
        assert_eq!(fit.patches.len(), cage.faces.len());
        assert_eq!(fit.patch_roots, (0..cage.faces.len()).collect::<Vec<_>>());
        let full_reference = cage.patch_grids(4).unwrap();
        for (patch, grid) in fit.patches.iter().zip(full_reference) {
            for u in 0..=16 {
                for v in 0..=16 {
                    let point = patch.eval(u as f64 / 16.0, v as f64 / 16.0).unwrap();
                    assert!(point.dist(grid[u * 17 + v]) <= fit.sampled_deviation + 1e-10);
                }
            }
        }
        for charts in cage.edge_charts_many(&cage.edges().unwrap()).unwrap() {
            let [a, b] = charts.as_slice() else { panic!("closed Sphere needs both source charts") };
            let gap = fit.patches[a.face].widest_gap_along(a.uv, &fit.patches[b.face], b.uv, 32).unwrap();
            assert!(gap < 1e-10, "{gap}");
        }
    }
    #[test]
    fn a_fit_for_an_offset_has_one_tangent_plane_at_each_smooth_star_point() {
        use super::StarFit::{Independent, SharedTangentPlane};
        let normal = |patch: &super::NurbsSurface, uv: [f64; 2]| {
            let (_, du, dv) = patch.derivs(uv).unwrap();
            crate::scx_values::from_vector(
                solidcraft_geom::form_services::form_curves::selection_normal(crate::scx_values::vector(du), crate::scx_values::vector(dv)).unwrap(),
            )
        };
        // The widest angle between the normals of the patches at one of `stars`.
        let widest = |cage: &super::Cage, fit: super::StarFit, stars: &[usize]| {
            let fit = cage.fit_patches_with(0.02, fit).unwrap();
            assert!(fit.sampled_deviation <= 0.02 && fit.patches.len() == cage.faces.len());
            let at = |v: usize| {
                let corner = |face: &Vec<usize>| face.iter().position(|&x| x == v).map(|c| [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]][c]);
                let normals: Vec<_> = cage.faces.iter().zip(&fit.patches).filter_map(|(f, patch)| Some(normal(patch, corner(f)?))).collect();
                assert_ne!(normals.len(), 4);
                normals.iter().flat_map(|a| normals.iter().map(|b| a.dist(*b))).fold(0.0, f64::max)
            };
            stars.iter().map(|&v| at(v)).fold(0.0, f64::max)
        };
        let stars = |cage: &super::Cage| -> Vec<usize> {
            (0..cage.points.len()).filter(|v| cage.faces.iter().filter(|f| f.contains(v)).count() != 4).collect()
        };
        let cube = super::super::primitive("box", 40.0, 1).unwrap();
        let edge = [cube.faces[0][0], cube.faces[0][1]];
        // A semi-sharp crease decays, so its ends are smooth.
        let semi_sharp = cube.with_creases(&[edge], &[], 1.0).unwrap();
        let ridged = super::super::primitive("box", 40.0, 2).unwrap().extrude_faces(&[0], super::Vec3::Z * 8.0).unwrap();
        for (name, cage) in [
            ("cube", &cube),
            ("straight seams", &super::super::primitive("box", 40.0, 3).unwrap()),
            ("semi-sharp", &semi_sharp),
            ("five edges", &ridged),
        ] {
            let stars = stars(cage);
            assert!(stars.len() >= 8, "{name}");
            assert!(widest(cage, SharedTangentPlane, &stars) < 1e-9, "{name}");
            assert!(widest(cage, Independent, &stars) > 1e-3, "{name}");
        }
        // Along a seam of the cube too the roots meet within 0.2°: the kernel offsets one within
        // 0.5° as one edge of both faces.
        let fit = cube.fit_patches_with(0.02, SharedTangentPlane).unwrap();
        let (other, j) = cube
            .faces
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(f, face)| (0..4).find(|&j| [face[(j + 1) % 4], face[j]] == edge).map(|j| (f, j)))
            .unwrap();
        for k in 1..128 {
            let t = k as f64 / 128.0;
            let along = [[1.0 - t, 0.0], [1.0, 1.0 - t], [t, 1.0], [0.0, t]][j];
            let kink = normal(&fit.patches[0], [t, 0.0]).dist(normal(&fit.patches[other], along));
            assert!(kink < 0.2_f64.to_radians(), "{:.3}° at {t}", kink.to_degrees());
        }

        // Past the sampling budget of the stars' level (118 roots) it is fitted at a coarser one.
        let large = super::super::primitives::Parameters { kind: "box".into(), dimensions: [40.0; 3], segments: [5; 3], ..Default::default() };
        let fit = large.build().unwrap().fit_patches_with(0.02, SharedTangentPlane).unwrap();
        assert!(fit.subdivision_level < 5 && fit.sampled_deviation <= 0.02, "level {}", fit.subdivision_level);

        // Past its reach it says so. Tiles, tried next for any other fit, do not share the plane.
        let failed = cube.fit_patches_with(0.001, SharedTangentPlane).unwrap_err().to_string();
        assert!(failed.contains("root surface sampled deviation"), "{failed}");

        // No smooth star point: where a crease for good ends or passes, at a point sharp for good,
        // and anywhere in a cage with a point where two edges meet (here faces of six edges).
        let rings = |cage: super::Cage| cage.star_rings().unwrap().len();
        assert_eq!(rings(cube.with_creases(&[edge], &[], 10.0).unwrap()), 6);
        assert_eq!(rings(cube.with_creases(&[], &[edge[0]], 10.0).unwrap()), 7);
        let dissolved = cube.dissolve_edge(edge).unwrap();
        assert!(cube.star_fit_counts().unwrap() == Some((6, 12)) && dissolved.star_fit_counts().unwrap().is_none());
    }

    #[test]
    fn smooth_cube_limit_and_shared_fitted_edges() {
        let c = super::super::primitive("box", 2.0, 1).unwrap();
        for p in c.limit_vertices().unwrap() {
            assert!((p.x.abs() - 0.5).abs() < 1e-12);
            assert!((p.y.abs() - 0.5).abs() < 1e-12);
            assert!((p.z.abs() - 0.5).abs() < 1e-12);
        }
        let fit = c.fit_patches(0.02).unwrap();
        assert_eq!(fit.patches.len(), 6);
        assert!(fit.sampled_deviation <= 0.02);
        for (fi, f) in c.faces.iter().enumerate() {
            for i in 0..4 {
                let (a, b) = (f[i], f[(i + 1) % 4]);
                let other = c
                    .faces
                    .iter()
                    .enumerate()
                    .find_map(|(fj, g)| if fj == fi { None } else { (0..4).find(|&j| g[j] == b && g[(j + 1) % 4] == a).map(|j| (fj, j)) })
                    .unwrap();
                let uv = |edge, t| match edge {
                    0 => (t, 0.),
                    1 => (1., t),
                    2 => (1. - t, 1.),
                    _ => (0., 1. - t),
                };
                for k in 0..=20 {
                    let t = k as f64 / 20.;
                    let (u, v) = uv(i, t);
                    let (s, w) = uv(other.1, 1. - t);
                    assert!(fit.patches[fi].eval(u, v).unwrap().dist(fit.patches[other.0].eval(s, w).unwrap()) < 1e-10);
                }
            }
        }
    }
}
