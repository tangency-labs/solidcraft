//! Which roots, points and seams of a quad cage take part in the fit that ties the tangent planes
//! along the seams at smooth star points. The maths is solidcore's `form_seams`.
use super::*;
use solidcraft_kernel::form_services::form_subdivision::{SeamRing, tied_patches};

/// The roots that take part, by their place in `rings` and `seams`.
pub(crate) struct Ties {
    roots: Vec<usize>,
    /// Those with an exact patch: their neighbours follow them.
    fixed: Vec<bool>,
    rings: Vec<SeamRing>,
    seams: Vec<[(usize, usize); 2]>,
}

impl Cage {
    /// The roots fitted to samples and those they share a seam with.
    pub(super) fn ties(&self, stars: &[StarRing], exact: &[Option<NurbsSurface>]) -> Result<Ties> {
        let topology = self.topology()?;
        let creased: BTreeMap<_, _> = self.edge_creases.iter().map(|c| (super::super::key(c.edge[0], c.edge[1]), c.sharpness)).collect();
        let sharp: BTreeSet<_> = self.vertex_creases.iter().filter(|c| c.sharpness > 0.0).map(|c| c.vertex).collect();
        let is_exact = |root: usize| exact.get(root).is_some_and(Option::is_some);
        let corner = |root: usize, k: usize| self.faces.get(root).and_then(|f| f.get(k % 4)).copied().ok_or_else(|| bad("invalid root corner"));

        let mut rings: Vec<(StarRing, Option<[[Vec3; 4]; 2]>)> = stars.iter().map(|ring| (ring.clone(), None)).collect();
        let mut corners: BTreeMap<usize, BTreeMap<usize, (usize, usize)>> = BTreeMap::new();
        for (root, face) in self.faces.iter().enumerate() {
            for (k, (&v, &next)) in face.iter().zip(face.iter().cycle().skip(1)).enumerate() {
                corners.entry(v).or_default().insert(next, (root, k));
            }
        }
        for (v, edges) in topology.incident.iter().enumerate() {
            let smooth = |&e: &usize| {
                topology
                    .edges
                    .get(e)
                    .is_some_and(|edge| edge.faces.len() == 2 && creased.get(&super::super::key(edge.a, edge.b)).is_none_or(|&s| s <= 0.0))
            };
            let Some(corners) = corners.get(&v) else { continue };
            if edges.len() != 4
                || corners.len() != 4
                || sharp.contains(&v)
                || !edges.iter().all(smooth)
                || corners.values().all(|&(r, _)| is_exact(r))
            {
                continue;
            }
            let mut ring: StarRing = corners.values().take(1).copied().collect();
            while let Some(&(root, k)) = ring.last()
                && ring.len() < 4
            {
                ring.push(*corners.get(&corner(root, k + 3)?).ok_or_else(|| bad("vertex fan is not a closed cycle"))?);
            }
            let mut points = [[Vec3::ZERO; 4]; 2];
            for (i, &(root, k)) in ring.iter().enumerate() {
                for (points, step) in points.iter_mut().zip([1, 2]) {
                    *points.get_mut(i).ok_or_else(|| bad("invalid regular ring"))? = self.point(corner(root, k + step)?)?;
                }
            }
            rings.push((ring, Some(points)));
        }

        let ringed: BTreeSet<(usize, usize)> = rings.iter().flat_map(|(ring, _)| ring.iter().copied()).collect();
        // A point other than four edges meet at that has no ring is creased: no seam is tied to it.
        let open = |v: usize, at: (usize, usize)| {
            ringed.contains(&at)
                || topology
                    .incident
                    .get(v)
                    .is_some_and(|e| e.len() == 4 || e.iter().any(|&e| topology.edges.get(e).is_none_or(|e| e.faces.len() != 2)))
        };
        // Each seam once, between roots of which one at least is fitted.
        let mut seams = Vec::new();
        for edge in &topology.edges {
            if edge.faces.len() != 2 || creased.get(&super::super::key(edge.a, edge.b)).is_some_and(|&s| s >= 10.0) {
                continue;
            }
            let of = |from: usize, to: usize| corners.get(&from).and_then(|c| c.get(&to)).copied();
            // (in one root the edge runs from a to b, in the other from b to a)
            let (Some(next), Some((other, k))) = (of(edge.a, edge.b), of(edge.b, edge.a)) else { continue };
            if (!is_exact(next.0) || !is_exact(other)) && open(edge.a, next) && open(edge.b, (other, k)) {
                seams.push([next, (other, (k + 1) % 4)]);
            }
        }
        let fitted = (0..self.faces.len()).filter(|&r| !is_exact(r));
        let roots: BTreeSet<usize> = seams.iter().flatten().chain(&ringed).map(|&(root, _)| root).chain(fitted).collect();
        let roots: Vec<usize> = roots.into_iter().collect();
        let place = |(root, k): (usize, usize)| roots.binary_search(&root).ok().map(|at| (at, k));
        let mut placed = Vec::with_capacity(rings.len());
        for (ring, regular) in rings {
            match ring.iter().map(|&c| place(c)).collect::<Option<Vec<_>>>() {
                Some(corners) => placed.push(SeamRing { corners, regular }),
                None => return Err(bad("a seam ring misses a root")),
            }
        }
        let seams = seams.into_iter().filter_map(|[a, b]| Some([place(a)?, place(b)?])).collect();
        Ok(Ties { fixed: roots.iter().map(|&r| is_exact(r)).collect(), roots, rings: placed, seams })
    }
}

impl Ties {
    /// The patches of the roots that are fitted, through the samples at `indices` of their grids.
    pub(super) fn patches(
        &self,
        grids: &[Vec<Vec3>],
        width: usize,
        indices: &BTreeSet<usize>,
        parameters: &[f64],
    ) -> Result<BTreeMap<usize, NurbsSurface>> {
        let mut samples = Vec::with_capacity(self.roots.len());
        for &root in &self.roots {
            let grid = grids.get(root).ok_or_else(|| bad("invalid root sample grid"))?;
            let at = indices.iter().flat_map(|&i| indices.iter().map(move |&j| i * width + j));
            samples.push(at.map(|k| grid.get(k).copied().ok_or_else(|| bad("invalid root sample grid"))).collect::<Result<Vec<_>>>()?);
        }
        let tied = tied_patches(parameters, &samples, &self.fixed, &self.rings, &self.seams).map_err(|e| bad(&e.to_string()))?;
        let mut patches = BTreeMap::new();
        for ((&root, &fixed), fit) in self.roots.iter().zip(&self.fixed).zip(tied) {
            if !fixed {
                let points = fit.controls.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect::<Vec<_>>();
                let patch = NurbsSurface::new([3, 3], [fit.knots.clone(), fit.knots], &points, &vec![1.0; points.len()]);
                patches.insert(root, patch.map_err(|e| bad(&e.to_string()))?);
            }
        }
        Ok(patches)
    }
}
