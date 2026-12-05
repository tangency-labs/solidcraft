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
        self.fit_root_patches_with(tolerance, minimum_level, StarFit::Independent)
    }
    /// [`Self::fit_root_patches_at`], with the roots at smooth star points fitted as `stars`
    /// says. Without star points, or [`StarFit::Independent`], both fits are the same.
    pub(in crate::subdivision) fn fit_root_patches_with(&self, tolerance: f64, minimum_level: usize, stars: StarFit) -> Result<Fit> {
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
        let rings = match stars {
            StarFit::Independent => Vec::new(),
            StarFit::SharedTangentPlane => self.star_rings()?,
        };
        let levels = |levels: std::ops::RangeInclusive<usize>, last: &mut f64| -> Result<Option<Fit>> {
            for level in levels {
                let [grids, fine] = self.patch_grid_pair(level)?;
                if let Some(fit) = fit(&grids, &fine, level, tolerance, last, Some(&exact), &rings)? {
                    return Ok(Some(fit));
                }
            }
            Ok(None)
        };
        let start = if rings.is_empty() { minimum_level } else { minimum_level.max(STAR_LEVEL) };
        match levels(start..=6, &mut last) {
            Ok(Some(fit)) => return Ok(fit),
            Ok(None) => {}
            Err(error) if start == minimum_level => return Err(error),
            // Beyond the sampling budget at the stars' level, the finest coarser level that
            // the budget allows still fits.
            Err(_) => {
                if let Some(fit) = finest_below(minimum_level, start, |level| levels(level..=level, &mut last))? {
                    return Ok(fit);
                }
            }
        }
        Err(bad(&format!("root surface sampled deviation {last:.6} mm exceeds {tolerance:.6} mm")))
    }
}

/// The fit of the finest level below `start`, down to `minimum`, that has one. A level beyond
/// the sampling budget (an error) and a level without a fit within tolerance are both passed
/// over, as the search upwards from `minimum` passes them: a coarser level is checked on a
/// coarser grid and can fit where a finer one did not. The error of `minimum` itself is the
/// search's.
fn finest_below<T>(minimum: usize, start: usize, mut fit: impl FnMut(usize) -> Result<Option<T>>) -> Result<Option<T>> {
    for level in (minimum..start).rev() {
        match fit(level) {
            Ok(Some(fit)) => return Ok(Some(fit)),
            Ok(None) => {}
            Err(error) if level == minimum => return Err(error),
            Err(_) => {}
        }
    }
    Ok(None)
}

/// Roots at a smooth extraordinary corner are sampled at level 5 at least, where the sampling
/// budget allows. The boundary end tangents' correction and the singular parameterization bend
/// neighbouring roots apart inside the first station interval; measured on the unedited Box
/// (#24961), the largest seam kink there is 0.25° at level 4 and 0.11° at level 5. The kernel
/// takes a seam for tangent within 0.5° and offsets it as one edge that both faces' offsets
/// share, the second face extended by about the wall times the kink; level 5 keeps the kink
/// well inside that angle.
const STAR_LEVEL: usize = 5;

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
    // roots meet with seam kinks unless stations 3 and 3/16 are taken too (on the unedited Box
    // at level 5, 0.10° with stations 3 and 6 against 0.26° without them).
    let star = if rings.is_empty() { Vec::new() } else { vec![3, 3 * span / 16] };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_budget_fallback_takes_the_finest_coarser_level_that_fits() {
        // Level 4 has no fit within tolerance and level 3 has one: taken, as the search
        // upwards from 2 takes it (#24961 review; the search used to stop at level 4).
        let mut tried = Vec::new();
        let found = finest_below(2, 5, |level| {
            tried.push(level);
            Ok((level == 3).then_some(level))
        });
        assert_eq!((found.unwrap(), tried), (Some(3), vec![4, 3]));
        // Level 4 is beyond the budget too: passed over as well.
        let found = finest_below(2, 5, |level| if level == 4 { Err(bad("budget")) } else { Ok(Some(level)) });
        assert_eq!(found.unwrap(), Some(3));
        // The finest level that fits wins over coarser ones.
        assert_eq!(finest_below(2, 5, |level| Ok(Some(level))).unwrap(), Some(4));
        // No level fits: none. The lowest level beyond the budget: its error.
        assert_eq!(finest_below(2, 5, |_| Ok(None::<usize>)).unwrap(), None);
        assert!(finest_below(2, 5, |level| if level == 2 { Err(bad("budget")) } else { Ok(None::<usize>) }).is_err());
    }
}
