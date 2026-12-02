//! Common symmetric parameters keep reversed neighboring boundary curves identical.
use super::*;

impl Cage {
    /// One fitted tensor surface per quad source face. Validation uses the next
    /// subdivision grid, including samples between interpolation parameters.
    pub fn fit_root_patches(&self, tolerance: f64) -> Result<Fit> {
        self.fit_root_patches_at(tolerance, 2)
    }
    /// Keep at least the requested sampling level for derivative-sensitive fitting.
    pub fn fit_root_patches_at(&self, tolerance: f64, minimum_level: usize) -> Result<Fit> {
        if !tolerance.is_finite() || !(1e-6..=1.0).contains(&tolerance) {
            return Err(bad("CAD fit tolerance must be 0.000001..1 mm"));
        }
        if self.faces.iter().any(|f| f.len() != 4) {
            return Err(bad("root surface fitting requires quads"));
        }
        if !(2..=6).contains(&minimum_level) {
            return Err(bad("root fitting requires a sampling level in 2..6"));
        }
        let mut last = f64::INFINITY;
        let exact = super::regular::patches(self)?;
        let rings = self.star_rings()?;
        let levels = |levels: std::ops::RangeInclusive<usize>, last: &mut f64| -> Result<Option<Fit>> {
            for level in levels {
                let grids = self.patch_grids(level)?;
                let fine = self.patch_grids(level + 1)?;
                if let Some(fit) = fit(&grids, &fine, level, tolerance, last, Some(&exact), &rings)? {
                    return Ok(Some(fit));
                }
            }
            Ok(None)
        };
        // A point with two edges (the corner of a single face, or an inner point of valence 2)
        // is where the limit surface folds flat: its two tangents are opposite, and the kernel
        // recharts that patch knot cell by knot cell. Level-6 knots put cell corners into the
        // fold (on a pentagon sheet and a cube with a dissolved edge the recharted cells fail
        // the kernel's flat-corner and degenerate-point checks), so such cages stay at level 5.
        let mut neighbours = vec![BTreeSet::new(); self.points.len()];
        for face in &self.faces {
            for (k, &v) in face.iter().enumerate() {
                if let Some(set) = neighbours.get_mut(v) {
                    set.extend([face[(k + 1) % face.len()], face[(k + face.len() - 1) % face.len()]]);
                }
            }
        }
        let folds = neighbours.iter().any(|set| set.len() == 2);
        let start = if rings.is_empty() { minimum_level } else { minimum_level.max(if folds { STAR_LEVEL - 1 } else { STAR_LEVEL }) };
        match levels(start..=6, &mut last) {
            Ok(Some(fit)) => return Ok(fit),
            Ok(None) => {}
            Err(error) if start == minimum_level => return Err(error),
            // Beyond the sampling budget at the stars' level, the finest coarser level that
            // the budget allows still fits.
            Err(_) => {
                for level in (minimum_level..start).rev() {
                    match levels(level..=level, &mut last) {
                        Ok(Some(fit)) => return Ok(fit),
                        Ok(None) => break,
                        Err(error) if level == minimum_level => return Err(error),
                        Err(_) => {}
                    }
                }
            }
        }
        Err(bad(&format!("root surface sampled deviation {last:.6} mm exceeds {tolerance:.6} mm")))
    }
}

/// Stations beside a smooth extraordinary corner are spaced by 1/64 of the root (level 6)
/// where the sampling budget allows. The boundary end tangents' correction and the singular
/// parameterization bend neighbouring roots apart inside the first station interval;
/// measured on the unedited Box (#24961), the largest seam kink there is 0.25° at level 4,
/// 0.11° at level 5 and 0.047° at level 6. The kernel offsets a tangent seam as one shared
/// edge only while the two faces' offsets stay close, about twice the wall times that kink:
/// at level 5 a wall of 0.3 mm or more already splits every inner seam into some 19 pieces,
/// at level 6 the Box's walls of 0.8 and 2 mm keep 24 edges.
const STAR_LEVEL: usize = 6;

pub(in crate::subdivision) fn fit(
    grids: &[Vec<Vec3>],
    fine: &[Vec<Vec3>],
    level: usize,
    tolerance: f64,
    last: &mut f64,
    exact: Option<&[Option<NurbsSurface>]>,
    rings: &[StarRing],
) -> Result<Option<Fit>> {
    let span = 1_usize << level;
    let width = span + 1;
    let check = 2 * span + 1;
    let mut indices: BTreeSet<usize> = (0..=span.min(8)).map(|i| i * span / span.min(8)).collect();
    // Beside a smooth extraordinary corner the dyadic parameterization is singular: the fitted
    // roots meet with seam kinks unless the first six stations are all taken and every second
    // one up to 3/16 (on the unedited Box at level 5, 0.10° with stations 3 and 6 against 0.26°
    // without them).
    let star: Vec<usize> = match (rings.is_empty(), level >= STAR_LEVEL) {
        (true, _) => Vec::new(),
        (false, false) => vec![3, 3 * span / 16],
        (false, true) => (3..=6).chain((8..=3 * span / 16).step_by(2)).collect(),
    };
    for i in [1, 2, 4].into_iter().chain(star) {
        if i < span / 2 {
            indices.extend([i, span - i]);
        }
    }
    loop {
        let parameters: Vec<_> = indices.iter().map(|&i| i as f64 / span as f64).collect();
        let stations: Vec<_> = indices.iter().copied().collect();
        let tangents = corner_tangents(rings, grids, level, &stations, &parameters)?;
        let mut patches = Vec::with_capacity(grids.len());
        let mut worst = 0.0;
        let mut at = [0, 0];
        for (root, ((grid, reference), tangents)) in grids.iter().zip(fine).zip(&tangents).enumerate() {
            let mut samples = Vec::with_capacity(indices.len() * indices.len());
            for &i in &indices {
                for &j in &indices {
                    samples.push(*grid.get(i * width + j).ok_or_else(|| bad("invalid root sample grid"))?);
                }
            }
            let patch = if let Some(Some(patch)) = exact.and_then(|p| p.get(root)) {
                patch.clone()
            } else {
                fit_grid_parameters(&samples, &parameters, tangents)?
            };
            for i in 0..check {
                for j in 0..check {
                    let p = patch.eval(i as f64 / (check - 1) as f64, j as f64 / (check - 1) as f64).map_err(|e| bad(&e.to_string()))?;
                    let deviation = p.dist(*reference.get(i * check + j).ok_or_else(|| bad("invalid root validation grid"))?);
                    if deviation > worst {
                        worst = deviation;
                        at = [i, j];
                    }
                }
            }
            patches.push(patch);
        }
        *last = worst;
        if worst <= tolerance {
            return Ok(Some(Fit {
                root_basis: Some(RootBasis { level, indices: indices.iter().copied().collect() }),
                patch_roots: (0..patches.len()).collect(),
                charts: (0..patches.len()).map(PatchChart::whole).collect(),
                patches,
                sampled_deviation: worst,
                subdivision_level: level,
            }));
        }
        let previous = indices.len();
        for i in at {
            // A worst sample between source nodes may need both adjacent knots.
            for k in [i / 2, i.div_ceil(2)] {
                indices.extend([k, span - k]);
            }
        }
        if indices.len() == previous
            && let Some(next) =
                (1..span).filter(|i| !indices.contains(i)).min_by_key(|&i| at.iter().map(|&x| (2 * i).abs_diff(x)).min().unwrap_or(usize::MAX))
        {
            // The error may lie between two existing samples. Add nearby
            // constraints that can still change that first/last cubic span.
            indices.extend([next, span - next]);
        }
        if indices.len() == previous || indices.len() > 33 {
            return Ok(None);
        }
    }
}
