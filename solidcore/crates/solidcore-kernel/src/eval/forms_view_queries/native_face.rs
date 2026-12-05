//! Exact region and visibility proofs on retained native tensor patches.
use super::Projection as Proj;
use crate::eval::ray_tensor::{zip, Interval};
use crate::hlr::spline;
use crate::math::Vec3;
use crate::nurbs::math::CPoint as HPoint;
mod enclosure;
mod prepare;
mod screen;
mod trim;
pub use prepare::FaceBuilder;
use screen::region_contains_box;
pub use screen::{
    contains, project_hull, segment_touches_box, visibility_outside, Region, RegionBoundary,
};
pub use trim::{restrict_trim, TrimEndpoint, TrimPiece};

fn enclosed_control(point: &HPoint) -> [Interval; 4] {
    point.to_array().map(Interval::point)
}
/// A visibility callback can cancel an entire selection, including its remaining roots.
pub const CANCELLED: &str = "Form selection cancelled";
fn control([x, y, z, w]: [f64; 4]) -> HPoint {
    HPoint::new(x, y, z, w)
}
trait RationalControl {
    fn project(self) -> Option<Vec3>;
    fn is_finite(&self) -> bool;
}
impl RationalControl for HPoint {
    fn project(self) -> Option<Vec3> {
        spline::project(&self.to_array())
    }
    fn is_finite(&self) -> bool {
        self.to_array().iter().all(|v| v.is_finite())
    }
}
/// Why a native face selection could not be decided.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    /// The caller stopped this selection.
    #[error("Form selection cancelled")]
    Cancelled,
    /// A required operation exceeds the remaining selection budget.
    #[error("Form face selection exceeded its work budget")]
    Budget,
    /// A surface, projection or trim did not qualify for an exact decision.
    #[error("{0}")]
    Geometry(String),
    /// Building the native surface evaluator failed.
    #[error("Form surface evaluation failed: {0}")]
    Surface(#[from] crate::eval::EvalError),
    /// The display visibility query could not certify a witness or hull.
    #[error("{0}")]
    Callback(String),
    /// An interval restriction failed during trim subdivision.
    #[error("Form trim clearance subdivision failed: {0}")]
    Subdivision(#[source] crate::eval::ray_tensor::ProofError),
    /// The kernel's rational trim parity proof failed.
    #[error("Form trim parity could not be certified: {0}")]
    TrimProof(#[source] crate::eval::ray_spline::SplineError),
}
impl From<crate::eval::form_guide_curves::RestrictionError<String>> for QueryError {
    fn from(error: crate::eval::form_guide_curves::RestrictionError<String>) -> Self {
        use crate::eval::form_guide_curves::RestrictionError;
        match error {
            RestrictionError::Budget => Self::Budget,
            RestrictionError::Geometry(message) => Self::Geometry(message),
        }
    }
}
impl From<&str> for QueryError {
    fn from(message: &str) -> Self {
        Self::Geometry(message.into())
    }
}
impl From<String> for QueryError {
    fn from(message: String) -> Self {
        Self::Geometry(message)
    }
}
type Result<T> = std::result::Result<T, QueryError>;
const MAX_CONTROLS: usize = 16_384;
const MAX_DEGREE: usize = 32;
const MAX_DEPTH: usize = 28;
const SCREEN_UNCERTAINTY: f64 = 0.25;

#[derive(Clone)]
struct Tile {
    degree: [usize; 2],
    uv: [[f64; 2]; 2],
    controls: Vec<HPoint>,
    enclosed: Option<Vec<[Interval; 4]>>,
}
impl Tile {
    /// None means every stored nominal homogeneous control is already exact.
    fn restriction(
        points: &[HPoint],
        bounds: Vec<[Interval; 4]>,
    ) -> Result<Option<Vec<[Interval; 4]>>> {
        if points.len() != bounds.len()
            || bounds
                .iter()
                .any(|p| p.iter().any(|x| !x.is_finite()) || p[3].lo <= 0.)
        {
            return Err("unresolved native Form coefficient enclosure".into());
        }
        let exact = points.iter().zip(&bounds).all(|(p, b)| {
            p.to_array()
                .into_iter()
                .zip(b)
                .all(|(x, b)| x == b.lo && x == b.hi)
        });
        Ok((!exact).then_some(bounds))
    }

    fn bounded_controls(&self) -> impl ExactSizeIterator<Item = [Interval; 4]> + '_ {
        self.controls
            .iter()
            .enumerate()
            .map(|(i, point)| self.bounded_control(i, point))
    }

    fn bounded_control(&self, index: usize, point: &HPoint) -> [Interval; 4] {
        self.enclosed
            .as_ref()
            .and_then(|bounds| bounds.get(index))
            .copied()
            .unwrap_or_else(|| enclosed_control(point))
    }

    fn occlusion_controls(&self, remaining: &mut usize) -> Result<Vec<[[f64; 2]; 4]>> {
        // Keep the control coordinates correlated. A single world AABB adds
        // corners far from tilted surfaces, preventing depth and footprint proofs.
        spend(remaining, self.controls.len())?;
        Ok(self
            .bounded_controls()
            .map(|h| h.map(Interval::pair))
            .collect())
    }

    #[cfg(test)]
    fn occluded<O>(&self, remaining: &mut usize, occluded: &mut O) -> Result<bool>
    where
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
    {
        let Some(bounds) = &self.enclosed else {
            return occluded(&self.controls, remaining);
        };
        // Positive rational weights place the complete tensor in the convex
        // hull of its Cartesian controls. Eight corners span their outward AABB.
        spend(remaining, 8 * bounds.len() + 8)?;
        let mut world = None;
        for &[x, y, z, w] in bounds {
            let cartesian = [x, y, z].map(|v| v.div(w));
            if cartesian.iter().any(|v| !v.is_finite()) {
                return Ok(false);
            }
            world = Some(world.map_or(cartesian, |b| zip(b, cartesian, Interval::hull)));
        }
        let [x, y, z] = world.ok_or("empty native Form occlusion box")?;
        let corners: [HPoint; 8] = std::array::from_fn(|i| {
            HPoint::new(
                if i & 1 == 0 { x.lo } else { x.hi },
                if i & 2 == 0 { y.lo } else { y.hi },
                if i & 4 == 0 { z.lo } else { z.hi },
                1.,
            )
        });
        occluded(&corners, remaining)
    }
}
#[derive(Clone)]
struct JoinBand {
    uv: [[f64; 2]; 2],
    world: [[f64; 2]; 3],
}
/// Retained exact trims, uncertainty bands, and rational surface patches of one face.
pub struct PreparedFace {
    /// Original face index in the source B-rep.
    pub native_face: usize,
    tiles: Vec<Tile>,
    /// Stored UV restrictions and certified pole or native-join connectors.
    trims: Vec<Vec<HPoint>>,
    trim_bounds: std::collections::BTreeMap<usize, Vec<crate::eval::ray_tensor::Control>>,
    // Native topology closes these independently rounded parameter endpoints.
    // The connector is never an exact boundary witness inside this band.
    joins: Vec<JoinBand>,
}
fn spend(remaining: &mut usize, work: usize) -> Result<()> {
    *remaining = remaining.checked_sub(work).ok_or(QueryError::Budget)?;
    Ok(())
}
fn valid_controls(controls: &[HPoint]) -> bool {
    !controls.is_empty()
        && controls.len() <= MAX_CONTROLS
        && controls
            .iter()
            .all(|point| point.is_finite() && point.w >= f64::MIN_POSITIVE)
}
impl PreparedFace {
    /// Crossing uses any material-point witness; window/lasso requires the
    /// complete trimmed image. UV subdivision covers interior silhouettes and
    /// folds as well as the visible boundary. Occlusion is a separate UI query.
    pub fn takes(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
    ) -> Result<bool> {
        screen::validate(region, remaining)?;
        self.qualify_join_bands(proj, region, remaining)?;
        let mut front = 0;
        for tile in &self.tiles {
            spend(remaining, tile.controls.len())?;
            front += usize::from(project_tile(proj, tile)?.is_some());
        }
        if front == 0 {
            return Ok(false);
        }
        if front != self.tiles.len() {
            return Err("the Form face crosses the camera near plane; rotate or zoom out".into());
        }
        let crossing = region.crossing() && region.vertices().len() == 0;
        let mut uncertain = None;
        for tile in &self.tiles {
            match self.classify(proj, region, tile, remaining, 0) {
                Ok(value) if value == crossing => return Ok(value),
                Ok(_) => {}
                Err(error) => uncertain = Some(error),
            }
        }
        uncertain.map_or(Ok(!crossing), Err)
    }

    /// Is there at least one exact material point inside this screen region
    /// that the display visibility query accepts? Drag direction does not affect
    /// this existential query. Hidden witnesses alone never prove full occlusion.
    #[cfg(test)]
    pub fn has_visible<V, O>(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
        visible: &mut V,
        occluded_hull: &mut O,
    ) -> Result<bool>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
    {
        Self::group_has_visible_for_test(
            std::slice::from_ref(self),
            proj,
            region,
            remaining,
            visible,
            occluded_hull,
        )
    }
    #[cfg(test)]
    fn group_has_visible_for_test<V, O>(
        faces: &[Self],
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
        visible: &mut V,
        occluded_hull: &mut O,
    ) -> Result<bool>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
    {
        Self::group_has_visible_with(faces, proj, region, remaining, visible, &mut |tile, w| {
            tile.occluded(w, occluded_hull)
        })
    }
    /// Search for a visible material point using the original homogeneous control enclosures.
    pub fn group_has_visible<V, O>(
        faces: &[Self],
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
        visible: &mut V,
        occluded_hull: &mut O,
    ) -> Result<bool>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool>,
    {
        Self::group_has_visible_with(faces, proj, region, remaining, visible, &mut |tile, w| {
            occluded_hull(&tile.occlusion_controls(w)?, w)
        })
    }
    /// Iterative deepening gives every native piece and root the same depth
    /// before descending farther. Roots remain borrowed. A pass retains only
    /// one depth-first branch and its siblings, at most `2 * (MAX_DEPTH + 1)`
    /// tiles. Each stores at most `(MAX_DEGREE + 1)^2` nominal coefficients and
    /// an equally sized interval net when rounding requires one. Thus a wide
    /// unresolved silhouette cannot evict a later exact visible witness.
    /// A bounded, query-local proof cache avoids reclassifying known subtrees.
    /// Eviction causes recomputation only; it never discards an unresolved path.
    /// Every pass, cache access and reconstruction debits the shared budget.
    fn group_has_visible_with<V, O>(
        faces: &[Self],
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
        visible: &mut V,
        occluded_hull: &mut O,
    ) -> Result<bool>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&Tile, &mut usize) -> Result<bool>,
    {
        screen::validate(region, remaining)?;
        if faces.is_empty() {
            return Err("no prepared native Form pieces for visibility".into());
        }
        let mut search = FaceVisibilitySearch {
            remaining,
            pages: Vec::new(),
        };
        for limit in 0..=MAX_DEPTH {
            let mut cutoff = false;
            let mut uncertain = None;
            let mut root = 0usize;
            for face in faces {
                let first_root = root;
                root = root
                    .checked_add(face.tiles.len())
                    .ok_or("native Form root ordinal overflowed")?;
                spend(search.remaining, 1)?;
                if face.tiles.is_empty() || face.tiles.len() > MAX_CONTROLS {
                    uncertain = Some("invalid prepared Form visibility tile count".into());
                    continue;
                }
                if let Err(error) = face.qualify_join_bands(proj, region, search.remaining) {
                    uncertain = Some(error);
                    continue;
                }
                for (index, tile) in face.tiles.iter().enumerate() {
                    let visit = FaceVisibilityVisit {
                        root: first_root + index,
                        path: 1,
                        depth: 0,
                        limit,
                    };
                    match face.visible_through(
                        proj,
                        region,
                        tile,
                        &mut search,
                        visible,
                        occluded_hull,
                        visit,
                    ) {
                        Ok(FaceVisibilityPass::Visible) => return Ok(true),
                        Ok(FaceVisibilityPass::Hidden) => {}
                        Ok(FaceVisibilityPass::Cutoff(error)) => {
                            cutoff = true;
                            if error.is_some() {
                                uncertain = error;
                            }
                        }
                        Err(error) if error == QueryError::Cancelled => return Err(error),
                        Err(error) => uncertain = Some(error),
                    }
                }
            }
            if !cutoff {
                return uncertain.map_or(Ok(false), Err);
            }
        }
        Err(
            "Form face visibility remains unresolved; move the selection boundary or view slightly"
                .into(),
        )
    }
    fn visible_through<V, O>(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        tile: &Tile,
        search: &mut FaceVisibilitySearch<'_>,
        visible: &mut V,
        occluded_hull: &mut O,
        visit: FaceVisibilityVisit,
    ) -> Result<FaceVisibilityPass>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&Tile, &mut usize) -> Result<bool>,
    {
        let node = match search.get(visit)? {
            Some(FaceVisibilityProof::Hidden) => return Ok(FaceVisibilityPass::Hidden),
            Some(FaceVisibilityProof::Split) => {
                let work = tile
                    .controls
                    .len()
                    .checked_mul(tile.degree[0] + tile.degree[1] + 2)
                    .ok_or("native Form reconstruction work overflowed")?;
                spend(search.remaining, work)?;
                FaceVisibilityNode::Split
            }
            None => self.visible_tile(
                proj,
                region,
                tile,
                search.remaining,
                visible,
                occluded_hull,
                visit,
            )?,
        };
        match node {
            FaceVisibilityNode::Visible => Ok(FaceVisibilityPass::Visible),
            FaceVisibilityNode::Hidden => {
                search.remember(visit, FaceVisibilityProof::Hidden)?;
                Ok(FaceVisibilityPass::Hidden)
            }
            FaceVisibilityNode::Split => {
                search.remember(visit, FaceVisibilityProof::Split)?;
                if visit.depth == visit.limit {
                    return Ok(FaceVisibilityPass::Cutoff(None));
                }
                spend(search.remaining, 2)?;
                let children = split_tile(tile, visit.depth % 2, search.remaining)?;
                let mut cutoff = false;
                let mut uncertain = None;
                for (index, child) in children.iter().enumerate() {
                    let path = visit
                        .path
                        .checked_mul(2)
                        .and_then(|path| path.checked_add(index as u32))
                        .ok_or("native Form subdivision path overflowed")?;
                    let child_visit = FaceVisibilityVisit {
                        path,
                        depth: visit.depth + 1,
                        ..visit
                    };
                    match self.visible_through(
                        proj,
                        region,
                        child,
                        search,
                        visible,
                        occluded_hull,
                        child_visit,
                    ) {
                        Ok(FaceVisibilityPass::Visible) => return Ok(FaceVisibilityPass::Visible),
                        Ok(FaceVisibilityPass::Hidden) => {}
                        Ok(FaceVisibilityPass::Cutoff(error)) => {
                            cutoff = true;
                            if error.is_some() {
                                uncertain = error;
                            }
                        }
                        Err(error) if error == QueryError::Cancelled => return Err(error),
                        Err(error) => uncertain = Some(error),
                    }
                }
                if cutoff {
                    Ok(FaceVisibilityPass::Cutoff(uncertain))
                } else if let Some(error) = uncertain {
                    Err(error)
                } else {
                    search.remember(visit, FaceVisibilityProof::Hidden)?;
                    Ok(FaceVisibilityPass::Hidden)
                }
            }
        }
    }
    fn visible_tile<V, O>(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        tile: &Tile,
        remaining: &mut usize,
        visible: &mut V,
        occluded_hull: &mut O,
        visit: FaceVisibilityVisit,
    ) -> Result<FaceVisibilityNode>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&Tile, &mut usize) -> Result<bool>,
    {
        let [p, q] = tile.degree;
        if p == 0
            || q == 0
            || p > MAX_DEGREE
            || q > MAX_DEGREE
            || tile.controls.len() != (p + 1) * (q + 1)
            || tile
                .uv
                .iter()
                .any(|range| !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1])
        {
            return Err("invalid prepared Form visibility tile shape".into());
        }
        // A split copies the two outer corners from its parent. That parent
        // checked their visibility before publishing its split proof.
        let inherited_edge =
            (visit.depth > 0).then(|| ((visit.depth - 1) % 2, f64::from(visit.path & 1)));
        let witnesses = if inherited_edge.is_some() { 3 } else { 5 };
        // One tensor midpoint evaluation, one split, projection of the
        // controls and up to five exact witness checks. Trims and rays charge
        // their own work.
        let work = tile
            .controls
            .len()
            .checked_mul(3 * (p + q + 2) + 16)
            .and_then(|work| {
                work.checked_add(region.vertices().len() * (2 + 2 * witnesses) + 4 * witnesses + 12)
            })
            .ok_or("Form visibility work size overflowed")?;
        spend(remaining, work)?;
        if !valid_controls(&tile.controls) {
            return Err("invalid prepared Form visibility coefficients".into());
        }
        let Some(bbox) = project_tile(proj, tile)? else {
            return Ok(FaceVisibilityNode::Hidden);
        };
        if visibility_outside(region, bbox) {
            return Ok(FaceVisibilityNode::Hidden);
        }
        let mut material = false;
        for (local, corner) in [
            ([0.0, 0.0], Some(0)),
            ([1.0, 0.0], Some(p)),
            ([0.0, 1.0], Some(q * (p + 1))),
            ([1.0, 1.0], Some(q * (p + 1) + p)),
            ([0.5, 0.5], None),
        ] {
            if inherited_edge.is_some_and(|(axis, side)| local.get(axis) == Some(&side)) {
                continue;
            }
            let uv = [
                tile.uv[0][0] * (1.0 - local[0]) + tile.uv[0][1] * local[0],
                tile.uv[1][0] * (1.0 - local[1]) + tile.uv[1][1] * local[1],
            ];
            if self.inside(uv, remaining)? != Some(true) {
                continue;
            }
            material = true;
            let (world, enclosed) = match corner {
                Some(index) => {
                    let point = tile
                        .controls
                        .get(index)
                        .ok_or("missing Form material corner")?;
                    (*point, tile.bounded_control(index, point))
                }
                None => (eval_tile(tile, local)?, enclosed_tile_value(tile, local)?),
            };
            if witness_visible(proj, region, world, enclosed, remaining, visible)? {
                return Ok(FaceVisibilityNode::Visible);
            }
        }
        if (!material && self.empty_tile(tile, remaining)?) || occluded_hull(tile, remaining)? {
            return Ok(FaceVisibilityNode::Hidden);
        }
        if visit.limit == 0
            && self.tiles.len() == 1
            && self.root_corner_visible(proj, region, tile, remaining, visible)?
        {
            return Ok(FaceVisibilityNode::Visible);
        }
        if visit.depth == MAX_DEPTH {
            return Err("Form face visibility remains unresolved; move the selection boundary or view slightly".into());
        }
        Ok(FaceVisibilityNode::Split)
    }

    fn root_corner_visible<V>(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        tile: &Tile,
        remaining: &mut usize,
        visible: &mut V,
    ) -> Result<bool>
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
    {
        // A narrow strip at a trim corner can contain a visible point while
        // the trim endpoints and the tile midpoint are hidden. Probe inward
        // at several scales before spending work on complete depth passes.
        // These probes can only supply a verified positive witness.
        let allowance = (*remaining / 16).min(16_384);
        let mut work = allowance;
        let found = (|| {
            let tensor = tile.controls.len() * (tile.degree[0] + tile.degree[1] + 2);
            for exponent in (3..=19).step_by(2) {
                let t = crate::math::det::powi(0.5, exponent);
                for local in [[t, t], [1.0 - t, t], [t, 1.0 - t], [1.0 - t, 1.0 - t]] {
                    spend(&mut work, 16)?;
                    let uv = zip(tile.uv, local, |[lo, hi], t| lo * (1. - t) + hi * t);
                    if self.inside(uv, &mut work)? != Some(true) {
                        continue;
                    }
                    spend(&mut work, 2 * tensor + region.vertices().len() * 2 + 16)?;
                    if witness_visible(
                        proj,
                        region,
                        eval_tile(tile, local)?,
                        enclosed_tile_value(tile, local)?,
                        &mut work,
                        visible,
                    )? {
                        return Ok(true);
                    }
                }
            }
            Ok::<_, QueryError>(false)
        })();
        spend(remaining, allowance - work)?;
        match found {
            Err(error) if error == QueryError::Cancelled => Err(error),
            Ok(found) => Ok(found),
            Err(_) => Ok(false),
        }
    }
    /// Failure diagnostics use a fresh, independent work account and cannot
    /// affect the real query's answer. Report actual tensor/trim witnesses,
    /// not rendered triangle stations or authored cage coordinates.
    pub fn visibility_diagnostic<V, O>(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        budget: usize,
        visible: &mut V,
        occluded_hull: &mut O,
    ) -> String
    where
        V: FnMut(Vec3, &mut usize) -> Result<bool>,
        O: FnMut(&[[[f64; 2]; 4]], &mut usize) -> Result<bool>,
    {
        let mut remaining = budget;
        let mut details = Vec::new();
        let (mut roots, mut material, mut in_region, mut hidden, mut certified) = (0, 0, 0, 0, 0);
        let mut witness = None;
        let mut failure = None;
        'roots: for (index, tile) in self.tiles.iter().take(MAX_CONTROLS).enumerate() {
            let mut root_material = 0;
            let mut root_region = 0;
            for j in 0..=4 {
                for i in 0..=4 {
                    let local = [f64::from(i) / 4.0, f64::from(j) / 4.0];
                    let uv = zip(tile.uv, local, |[lo, hi], t| lo * (1. - t) + hi * t);
                    let probe = (|| -> Result<Option<bool>> {
                        spend(
                            &mut remaining,
                            2 * tile.controls.len() * (tile.degree[0] + tile.degree[1] + 2)
                                + region.vertices().len() * 2
                                + 4,
                        )?;
                        if self.inside(uv, &mut remaining)? != Some(true) {
                            return Ok(None);
                        }
                        root_material += 1;
                        material += 1;
                        let world = eval_tile(tile, local)?;
                        let screen = screen::project_bounds(
                            proj,
                            std::iter::once(enclosed_tile_value(tile, local)?),
                        )?;
                        if !screen.is_some_and(|bounds| region_contains_box(region, bounds)) {
                            return Ok(None);
                        }
                        root_region += 1;
                        in_region += 1;
                        visible(
                            world.project().ok_or("invalid diagnostic tensor witness")?,
                            &mut remaining,
                        )
                        .map(Some)
                    })();
                    match probe {
                        Ok(Some(true)) => {
                            witness = Some(format!("root={index}, local={local:?}, raw_uv={uv:?}"));
                            break 'roots;
                        }
                        Ok(Some(false)) => hidden += 1,
                        Ok(None) => {}
                        Err(error) => {
                            failure = Some(error);
                            break 'roots;
                        }
                    }
                }
            }
            let certificate = tile
                .occlusion_controls(&mut remaining)
                .and_then(|h| occluded_hull(&h, &mut remaining));
            certified += usize::from(certificate == Ok(true));
            roots += 1;
            if index < 8 {
                details.push(format!("root={index}, raw_uv={:?}, material={root_material}, in_region={root_region}, hull={certificate:?}", tile.uv));
            }
            if let Err(error) = certificate {
                failure = Some(error);
                break;
            }
        }
        format!(
            "native={}, roots={roots}/{}, material={material}, in_region={in_region}, hidden_witnesses={hidden}, certified_roots={certified}, visible={witness:?}, failure={failure:?}, used={}: {}",
            self.native_face,
            self.tiles.len(),
            budget - remaining,
            details.join("; ")
        )
    }

    fn classify(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        tile: &Tile,
        remaining: &mut usize,
        depth: usize,
    ) -> Result<bool> {
        let [p, q] = tile.degree;
        let work = tile
            .controls
            .len()
            .checked_mul(p + q + 2)
            .and_then(|work| work.checked_add(region.vertices().len() * 12))
            .ok_or("Form face work size overflowed")?;
        spend(remaining, work)?;
        let bounds = project_tile(proj, tile)?
            .ok_or("Form face projection changed its near-plane coverage")?;
        let rect = region.rect_bounds();
        let crossing = region.crossing() && region.vertices().len() == 0;
        if disjoint(bounds, rect) && (crossing || self.empty_tile(tile, remaining)?) {
            return Ok(!crossing);
        }
        // Containment of the full untrimmed patch also contains its material subset.
        if !crossing && region_contains_box(region, bounds) {
            return Ok(true);
        }
        let midpoint = tile.uv.map(|range| range[0] * 0.5 + range[1] * 0.5);
        for local in [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0], [0.5, 0.5]] {
            let uv = [
                tile.uv[0][0] * (1.0 - local[0]) + tile.uv[0][1] * local[0],
                tile.uv[1][0] * (1.0 - local[1]) + tile.uv[1][1] * local[1],
            ];
            if self.inside(uv, remaining)? == Some(true) {
                let screen = screen::project_bounds(
                    proj,
                    std::iter::once(enclosed_tile_value(tile, local)?),
                )?
                .ok_or("Form material witness is behind the camera")?;
                if crossing && region_contains_box(region, screen) {
                    return Ok(true);
                }
                if !crossing && visibility_outside(region, screen) {
                    return Ok(false);
                }
            }
        }
        // With no trim boundary in this UV rectangle, midpoint membership is a
        // certificate for the entire connected rectangle, including a hole.
        if self.trim_clear(tile.uv, remaining)? && self.inside(midpoint, remaining)? == Some(false)
        {
            return Ok(!crossing);
        }
        if depth == MAX_DEPTH
            || (bounds[2] - bounds[0]).max(bounds[3] - bounds[1]) <= SCREEN_UNCERTAINTY
        {
            return Err(
                "a Form face lies too close to the selection boundary; move the boundary slightly"
                    .into(),
            );
        }
        let children = split_tile(tile, depth % 2, remaining)?;
        let left = self.classify(proj, region, &children[0], remaining, depth + 1);
        if left == Ok(crossing) {
            return left;
        }
        let right = self.classify(proj, region, &children[1], remaining, depth + 1);
        if right == Ok(crossing) {
            return right;
        }
        left.and(right)
    }
    fn qualify_join_bands(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
    ) -> Result<()> {
        for join in &self.joins {
            spend(remaining, 8 + region.vertices().len() * 4)?;
            let corners: Vec<_> = join.world[0]
                .into_iter()
                .flat_map(|x| {
                    join.world[1].into_iter().flat_map(move |y| {
                        join.world[2]
                            .into_iter()
                            .map(move |z| HPoint::weighted(Vec3::new(x, y, z), 1.0))
                    })
                })
                .collect();
            let Some(box_) = screen::project_bounds(proj, corners.iter().map(enclosed_control))?
            else {
                continue;
            };
            if !region_contains_box(region, box_) && !visibility_outside(region, box_) {
                return Err(
                    "selection boundary crosses a native Form vertex's recorded trim uncertainty"
                        .into(),
                );
            }
        }
        Ok(())
    }
    fn inside(&self, point: [f64; 2], remaining: &mut usize) -> Result<Option<bool>> {
        if point.iter().any(|value| !value.is_finite()) {
            return Err("invalid Form trim query point".into());
        }
        spend(remaining, self.joins.len())?;
        if self.joins.iter().any(|join| {
            point
                .into_iter()
                .zip(join.uv)
                .all(|(p, [lo, hi])| lo <= p && p <= hi)
        }) {
            return Ok(None);
        }
        let horizontal = self.trim_parity(point, 0, remaining)?;
        if horizontal.is_some() || self.trim_bounds.is_empty() {
            return Ok(horizontal);
        }
        // A ray through the uncertain y-coordinate of a shared spline knot can
        // be undecidable even far from the boundary. The perpendicular ray
        // measures the same closed-wire winding on the same work account.
        self.trim_parity(point, 1, remaining)
    }
    fn trim_parity(
        &self,
        point: [f64; 2],
        axis: usize,
        remaining: &mut usize,
    ) -> Result<Option<bool>> {
        let mut parity = false;
        for (i, curve) in self.trims.iter().enumerate() {
            let exact;
            let controls = if let Some(bounds) = self.trim_bounds.get(&i) {
                Some(bounds.as_slice())
            } else if axis != 0 {
                spend(remaining, curve.len())?;
                exact = curve.iter().map(enclosed_control).collect::<Vec<_>>();
                Some(exact.as_slice())
            } else {
                None
            };
            let crosses = if let Some(bounds) = controls {
                crate::eval::ray_spline::trim_parity_through(
                    bounds,
                    point.map(Interval::point),
                    point,
                    axis,
                    MAX_DEPTH,
                    remaining,
                )
                .map_err(QueryError::TrimProof)?
            } else {
                ray_crosses(curve, point, remaining, 0)?
            };
            match crosses {
                Some(crosses) => parity ^= crosses,
                None => return Ok(None),
            }
        }
        Ok(Some(parity))
    }
    fn trim_clear(&self, uv: [[f64; 2]; 2], remaining: &mut usize) -> Result<bool> {
        spend(remaining, self.joins.len())?;
        if self.joins.iter().any(|join| {
            uv.into_iter()
                .zip(join.uv)
                .all(|([lo, hi], [a, b])| lo <= b && a <= hi)
        }) {
            return Ok(false);
        }
        let rect = [uv[0][0], uv[1][0], uv[0][1], uv[1][1]];
        for (i, curve) in self.trims.iter().enumerate() {
            let clear = if let Some(bounds) = self.trim_bounds.get(&i) {
                enclosure::curve_clear(bounds, rect, remaining, 0)?
            } else {
                curve_clear(curve, rect, remaining, 0)?
            };
            if !clear {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn empty_tile(&self, tile: &Tile, remaining: &mut usize) -> Result<bool> {
        Ok(self.trim_clear(tile.uv, remaining)?
            && self.inside(
                tile.uv.map(|range| range[0] * 0.5 + range[1] * 0.5),
                remaining,
            )? == Some(false))
    }
}

enum FaceVisibilityNode {
    Visible,
    Hidden,
    Split,
}
enum FaceVisibilityPass {
    Visible,
    Hidden,
    Cutoff(Option<QueryError>),
}

#[derive(Clone, Copy)]
struct FaceVisibilityVisit {
    root: usize,
    /// Binary heap address: 1 is the root and children are 2*n and 2*n+1.
    /// The address includes depth; depth is also checked explicitly on lookup.
    path: u32,
    depth: usize,
    limit: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FaceVisibilityProof {
    Hidden,
    Split,
}
#[derive(Clone, Copy)]
struct FaceVisibilityMemo {
    root: usize,
    path: u32,
    depth: usize,
    proof: FaceVisibilityProof,
}
struct FaceVisibilitySearch<'a> {
    remaining: &'a mut usize,
    pages: Vec<Option<Vec<FaceVisibilityMemo>>>,
}
impl FaceVisibilitySearch<'_> {
    // At most 4096 compact entries, allocated in small pages as needed. The
    // full table fits below the former 4096-HPoint tensor frontier. A collision
    // evicts a memo only, never geometry or a pending traversal obligation.
    const SLOTS: usize = 4096;
    const PAGE: usize = 64;
    fn slot(visit: FaceVisibilityVisit) -> usize {
        let mut hash =
            (visit.path as usize).wrapping_mul(0x9e37_79b1) ^ visit.root.wrapping_mul(0x85eb_ca6b);
        hash ^= hash >> 16;
        hash = hash.wrapping_mul(0xc2b2_ae35);
        (hash ^ (hash >> 13) ^ visit.depth.rotate_left(5)) & (Self::SLOTS - 1)
    }
    fn get(&mut self, visit: FaceVisibilityVisit) -> Result<Option<FaceVisibilityProof>> {
        spend(self.remaining, 1)?;
        let slot = Self::slot(visit);
        let entry = self
            .pages
            .get(slot / Self::PAGE)
            .and_then(Option::as_ref)
            .and_then(|page| page.get(slot % Self::PAGE));
        Ok(entry
            .filter(|entry| {
                entry.root == visit.root && entry.path == visit.path && entry.depth == visit.depth
            })
            .map(|entry| entry.proof))
    }
    fn remember(&mut self, visit: FaceVisibilityVisit, proof: FaceVisibilityProof) -> Result<()> {
        let slot = Self::slot(visit);
        let directory = if self.pages.is_empty() {
            Self::SLOTS / Self::PAGE
        } else {
            0
        };
        let page = if self
            .pages
            .get(slot / Self::PAGE)
            .and_then(Option::as_ref)
            .is_none()
        {
            Self::PAGE
        } else {
            0
        };
        // A memo is optional even if the previous proof spent the last unit.
        // Charge only a write that can run to completion.
        if *self.remaining < 1 + directory + page {
            return Ok(());
        }
        spend(self.remaining, 1)?;
        if self.pages.is_empty() {
            let count = Self::SLOTS / Self::PAGE;
            spend(self.remaining, count)?;
            self.pages
                .try_reserve_exact(count)
                .map_err(|_| "native Form visibility memo allocation failed")?;
            self.pages.resize_with(count, || None);
        }
        let page = self
            .pages
            .get_mut(slot / Self::PAGE)
            .ok_or("native Form visibility memo page is missing")?;
        if page.is_none() {
            spend(self.remaining, Self::PAGE)?;
            let mut entries = Vec::new();
            entries
                .try_reserve_exact(Self::PAGE)
                .map_err(|_| "native Form visibility memo page allocation failed")?;
            entries.resize(
                Self::PAGE,
                FaceVisibilityMemo {
                    root: 0,
                    path: 0,
                    depth: 0,
                    proof: FaceVisibilityProof::Hidden,
                },
            );
            *page = Some(entries);
        }
        let entry = page
            .as_mut()
            .and_then(|page| page.get_mut(slot % Self::PAGE))
            .ok_or("native Form visibility memo entry is missing")?;
        *entry = FaceVisibilityMemo {
            root: visit.root,
            path: visit.path,
            depth: visit.depth,
            proof,
        };
        Ok(())
    }
}

impl PreparedFace {
    /// Prove that a linear native isoparametric curve intersects a screen-line
    /// drag and that the full world enclosure of that intersection is visible.
    /// An inconclusive candidate leaves the ordinary subdivision search available.
    pub fn visible_line_crossing(
        &self,
        proj: &Proj,
        region: &impl RegionBoundary,
        remaining: &mut usize,
        visible_box: &mut impl FnMut([[f64; 2]; 3], &mut usize) -> Result<bool>,
    ) -> Result<bool> {
        if !region.crossing() || region.vertices().next().is_some() {
            return Ok(false);
        }
        let rect = region.rect_bounds();
        let (vertical, coordinate, along) = match (rect[0] == rect[2], rect[1] == rect[3]) {
            (true, false) => (true, rect[0], [rect[1], rect[3]]),
            (false, true) => (false, rect[1], [rect[0], rect[2]]),
            _ => return Ok(false),
        };
        screen::validate(region, remaining)?;
        self.qualify_join_bands(proj, region, remaining)?;
        for tile in &self.tiles {
            let [du, dv] = tile.degree;
            for (along_u, degree, across) in [(true, du, dv), (false, dv, du)] {
                spend(remaining, 1)?;
                if degree != 1 {
                    continue;
                }
                spend(remaining, 8 * tile.controls.len() * (across + 2))?;
                let local = |t| if along_u { [t, 0.5] } else { [0.5, t] };
                let a = enclosed_tile_value(tile, local(0.0))?;
                let b = enclosed_tile_value(tile, local(1.0))?;
                let level = |h| screen::line_level(proj, vertical, coordinate, h);
                let (fa, fb) = (level(a), level(b));
                if !((fa.hi < 0. && fb.lo > 0.) || (fb.hi < 0. && fa.lo > 0.)) {
                    continue;
                }
                // The homogeneous numerator is affine in this parameter even
                // for a rational surface and perspective camera. Opposite signs
                // prove existence and enclose the unique zero at fa/(fa-fb).
                let Some(t) = fa.div(fa.sub(fb)).intersect(Interval::UNIT) else {
                    continue;
                };
                let pair = |a: Interval, b: Interval, t: Interval| a.add(t.mul(b.sub(a)));
                let h = zip(a, b, |a, b| pair(a, b, t));
                let Some(box_) = screen::project_bounds(proj, std::iter::once(h))? else {
                    continue;
                };
                let footprint = if vertical {
                    [box_[1], box_[3]]
                } else {
                    [box_[0], box_[2]]
                };
                if footprint[0] < along[0] || footprint[1] > along[1] {
                    continue;
                }
                let half = Interval::point(0.5);
                let weights = if along_u { [t, half] } else { [half, t] };
                let params = zip(tile.uv, weights, |range, weight| {
                    let [lo, hi] = range.map(Interval::point);
                    pair(lo, hi, weight)
                });
                if params.iter().any(|r| !r.is_finite())
                    || !self.trim_clear(params.map(Interval::pair), remaining)?
                    || self.inside(params.map(Interval::midpoint), remaining)? != Some(true)
                {
                    continue;
                }
                let [x, y, z, w] = h;
                let world = [x, y, z].map(|r| r.div(w));
                if world.iter().all(|r| r.is_finite())
                    && visible_box(world.map(Interval::pair), remaining)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

fn projected_bounds(controls: &[HPoint]) -> Result<[f64; 4]> {
    let mut result = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for point in controls {
        let point = point.project().ok_or("Form rational bound is nonfinite")?;
        result[0] = result[0].min(point.x);
        result[1] = result[1].min(point.y);
        result[2] = result[2].max(point.x);
        result[3] = result[3].max(point.y);
    }
    if result.iter().any(|value| !value.is_finite()) {
        return Err("empty Form rational bound".into());
    }
    Ok(result)
}
/// Ordinary fitted faces have exact unit-weight isoparametric trim segments.
/// Their boundary and winding can be decided without subdividing near a side.
fn axis_aligned_trim(controls: &[HPoint]) -> Option<[[f64; 2]; 2]> {
    let [a, b] = controls else { return None };
    (a.w == 1.0 && b.w == 1.0 && a.is_finite() && b.is_finite() && (a.x == b.x || a.y == b.y))
        .then_some([[a.x, a.y], [b.x, b.y]])
}
fn ray_crosses(
    controls: &[HPoint],
    query: [f64; 2],
    remaining: &mut usize,
    depth: usize,
) -> Result<Option<bool>> {
    spend(remaining, controls.len() * (controls.len() + 1) / 2)?;
    if let Some([a, b]) = axis_aligned_trim(controls) {
        if a.into_iter()
            .zip(b)
            .zip(query)
            .all(|((a, b), q)| a.min(b) <= q && q <= a.max(b))
        {
            return Ok(None);
        }
        return Ok(Some(
            a[0] > query[0] && (a[1] > query[1]) != (b[1] > query[1]),
        ));
    }
    // A strict comparison to a representable query survives correctly rounded
    // division. Equality is inconclusive, including at a rounded endpoint.
    let bounds = projected_bounds(controls)?;
    if bounds[2] < query[0] || bounds[1] > query[1] || bounds[3] < query[1] {
        return Ok(Some(false));
    }
    for endpoint in [controls.first(), controls.last()].into_iter().flatten() {
        let point = endpoint
            .project()
            .ok_or("invalid exact Form trim endpoint")?;
        if [point.x, point.y] == query {
            return Ok(None);
        }
    }
    let coefficients: Vec<_> = controls
        .iter()
        .map(|p| p.to_array().map(Interval::point))
        .collect();
    crate::eval::ray_spline::trim_parity_through(
        &coefficients,
        query.map(Interval::point),
        query,
        0,
        MAX_DEPTH.saturating_sub(depth),
        remaining,
    )
    .map_err(QueryError::TrimProof)
}
fn curve_clear(
    controls: &[HPoint],
    rect: [f64; 4],
    remaining: &mut usize,
    depth: usize,
) -> Result<bool> {
    spend(remaining, controls.len() * (controls.len() + 1) / 2)?;
    if let Some([a, b]) = axis_aligned_trim(controls) {
        return Ok(disjoint(
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[0].max(b[0]),
                a[1].max(b[1]),
            ],
            rect,
        ));
    }
    let enclosed = controls
        .iter()
        .map(|p| p.to_array().map(Interval::point))
        .collect::<Vec<_>>();
    enclosure::curve_clear(&enclosed, rect, remaining, depth)
}
fn witness_visible<V>(
    proj: &Proj,
    region: &impl RegionBoundary,
    world: HPoint,
    enclosed: [Interval; 4],
    remaining: &mut usize,
    visible: &mut V,
) -> Result<bool>
where
    V: FnMut(Vec3, &mut usize) -> Result<bool>,
{
    let point = world
        .project()
        .ok_or("invalid exact Form material visibility witness")?;
    let screen = screen::project_bounds(proj, std::iter::once(enclosed))?
        .ok_or("Form material visibility witness changed camera coverage")?;
    if region_contains_box(region, screen) {
        visible(point, remaining)
    } else {
        Ok(false)
    }
}
fn split_curve(controls: &[HPoint], fraction: f64) -> Result<(Vec<HPoint>, Vec<HPoint>)> {
    if !valid_controls(controls) {
        return Err("invalid Form Bezier coefficients".into());
    }
    let raw: Vec<_> = controls.iter().map(|p| p.to_array()).collect();
    let (a, b) = crate::eval::query::split_at(&raw, fraction);
    Ok((
        a.into_iter().map(control).collect(),
        b.into_iter().map(control).collect(),
    ))
}
fn split_tile(tile: &Tile, axis: usize, remaining: &mut usize) -> Result<[Tile; 2]> {
    let [start, end] = *tile
        .uv
        .get(axis)
        .ok_or("invalid Form tensor split direction")?;
    let middle = start.midpoint(end);
    if !(start < middle && middle < end) {
        return Err("Form surface has no representable interior cut in its native interval".into());
    }
    let sum = crate::geom::expansion::two_sum;
    let fraction = if sum(middle, -start) == sum(end, -middle) {
        Interval::point(0.5)
    } else {
        // The rounded middle can lie at another fraction of the parent. Use
        // that very UV cut for both restrictions; scale first for huge spans.
        let [a, b, m] = [start, end, middle].map(Interval::point);
        let [a, b, m] = if (end - start).is_finite() {
            [a, b, m]
        } else {
            [a, b, m].map(|x| x.scale(0.5))
        };
        m.sub(a)
            .div(b.sub(a))
            .intersect(Interval::UNIT)
            .ok_or("unresolved Form tensor split fraction")?
    };
    if !fraction.is_finite() || fraction.lo <= 0.0 || fraction.hi >= 1.0 {
        return Err("unresolved Form tensor split fraction".into());
    }
    let nominal = fraction.lo.midpoint(fraction.hi);
    let [p, q] = tile.degree;
    let mut nets = [Vec::new(), Vec::new()];
    if axis == 0 {
        for row in tile.controls.chunks_exact(p + 1) {
            let (left, right) = split_curve(row, nominal)?;
            nets[0].extend(left);
            nets[1].extend(right);
        }
    } else {
        nets = [
            vec![HPoint::ZERO; tile.controls.len()],
            vec![HPoint::ZERO; tile.controls.len()],
        ];
        for i in 0..=p {
            let column = (0..=q)
                .map(|j| {
                    tile.controls
                        .get(j * (p + 1) + i)
                        .copied()
                        .ok_or("missing Form surface column")
                })
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let (left, right) = split_curve(&column, nominal)?;
            for (net, points) in nets.iter_mut().zip([left, right]) {
                for (j, point) in points.into_iter().enumerate() {
                    *net.get_mut(j * (p + 1) + i)
                        .ok_or("missing split Form surface coefficient")? = point;
                }
            }
        }
    }
    let mut low = tile.uv;
    let mut high = tile.uv;
    low.get_mut(axis)
        .ok_or("invalid Form tensor split direction")?[1] = middle;
    high.get_mut(axis)
        .ok_or("invalid Form tensor split direction")?[0] = middle;
    let [left, right] = nets;
    let enclosed;
    let source = if let Some(bounds) = &tile.enclosed {
        bounds.as_slice()
    } else {
        enclosed = tile.bounded_controls().collect::<Vec<_>>();
        &enclosed
    };
    let [a, b] = crate::eval::ray_tensor::split_native_tensor(
        source,
        [p + 1, q + 1],
        axis,
        fraction,
        remaining,
    )
    .map_err(QueryError::Subdivision)?;
    Ok([
        Tile {
            degree: tile.degree,
            uv: low,
            enclosed: Tile::restriction(&left, a)?,
            controls: left,
        },
        Tile {
            degree: tile.degree,
            uv: high,
            enclosed: Tile::restriction(&right, b)?,
            controls: right,
        },
    ])
}
fn eval_curve(controls: &[HPoint], fraction: f64) -> Result<HPoint> {
    let raw: Vec<_> = controls.iter().map(|p| p.to_array()).collect();
    let (left, _) = crate::eval::query::split_at(&raw, fraction);
    left.last()
        .copied()
        .map(control)
        .filter(|point| point.is_finite() && point.w >= f64::MIN_POSITIVE)
        .ok_or_else(|| "invalid Form surface witness".into())
}
fn eval_tile(tile: &Tile, local: [f64; 2]) -> Result<HPoint> {
    let rows = tile
        .controls
        .chunks_exact(tile.degree[0] + 1)
        .map(|row| eval_curve(row, local[0]))
        .collect::<Result<Vec<_>>>()?;
    eval_curve(&rows, local[1])
}
/// Enclose the material point of the stored tensor before perspective division.
fn enclosed_tile_value(tile: &Tile, local: [f64; 2]) -> Result<[Interval; 4]> {
    use crate::eval::ray_tensor::value_in_place;
    let [u, v] = local.map(Interval::point);
    let mut rows = [[Interval::ZERO; 4]; MAX_DEGREE + 1];
    let outputs = rows
        .get_mut(..=tile.degree[1])
        .ok_or("invalid Form witness degree")?;
    let mut row = [[Interval::ZERO; 4]; MAX_DEGREE + 1];
    let controls = row
        .get_mut(..=tile.degree[0])
        .ok_or("invalid Form witness degree")?;
    let mut source = tile.bounded_controls();
    for out in outputs.iter_mut() {
        for enclosed in controls.iter_mut() {
            *enclosed = source.next().ok_or("missing Form witness coefficient")?;
        }
        *out = value_in_place(controls, u).ok_or("missing Form witness row")?;
    }
    value_in_place(outputs, v).ok_or_else(|| "missing Form witness controls".into())
}
fn project_tile(proj: &Proj, tile: &Tile) -> Result<Option<[f64; 4]>> {
    screen::project_bounds(proj, tile.bounded_controls())
}
fn disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    a[2] < b[0] || a[3] < b[1] || a[0] > b[2] || a[1] > b[3]
}
