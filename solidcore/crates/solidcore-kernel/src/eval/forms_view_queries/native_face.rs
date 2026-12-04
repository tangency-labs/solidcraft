//! Exact region and visibility proofs on retained native tensor patches.
use super::Projection as Proj;
use crate::eval::ray_tensor::{zip, Interval};
use crate::hlr::spline;
use crate::math::Vec3;
use crate::nurbs::math::CPoint as HPoint;
mod prepare;
mod screen;
pub use prepare::FaceBuilder;
use screen::region_contains_box;
pub use screen::{
    contains, project_hull, segment_touches_box, visibility_outside, Region, RegionBoundary,
};

fn project_controls(
    proj: &Proj,
    controls: &[HPoint],
) -> std::result::Result<Option<Vec<[f64; 3]>>, &'static str> {
    project_hull(proj, controls.iter().map(|p| p.to_array()))
}
/// A visibility callback can cancel an entire selection, including its remaining roots.
pub const CANCELLED: &str = "Form selection cancelled";
fn control([x, y, z, w]: [f64; 4]) -> HPoint {
    HPoint::new(x, y, z, w)
}
trait RationalControl {
    fn project(self) -> Option<Vec3>;
    fn is_finite(self) -> bool;
}
impl RationalControl for HPoint {
    fn project(self) -> Option<Vec3> {
        spline::project(&self.to_array())
    }
    fn is_finite(self) -> bool {
        self.to_array().iter().all(|v| v.is_finite())
    }
}
type Result<T> = std::result::Result<T, String>;
const MAX_CONTROLS: usize = 16_384;
const MAX_DEGREE: usize = 32;
const MAX_DEPTH: usize = 28;
const SCREEN_UNCERTAINTY: f64 = 0.25;

#[derive(Clone)]
struct Tile {
    degree: [usize; 2],
    uv: [[f64; 2]; 2],
    controls: Vec<HPoint>,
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
    // Native topology closes these independently rounded parameter endpoints.
    // The connector is never an exact boundary witness inside this band.
    joins: Vec<JoinBand>,
}
fn spend(remaining: &mut usize, work: usize) -> Result<()> {
    *remaining = remaining
        .checked_sub(work)
        .ok_or("Form face selection exceeded its work budget")?;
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
        Self::group_has_visible(
            std::slice::from_ref(self),
            proj,
            region,
            remaining,
            visible,
            occluded_hull,
        )
    }
    /// Iterative deepening gives every native piece and root the same depth
    /// before descending farther. Roots remain borrowed. A pass retains only
    /// one depth-first branch and its siblings: at most 2 * (MAX_DEPTH + 1)
    /// owned nets, each bounded by (MAX_DEGREE + 1)^2 coefficients. Thus a wide
    /// unresolved silhouette cannot evict a later exact visible witness.
    /// A bounded, query-local proof cache avoids reclassifying known subtrees.
    /// Eviction causes recomputation only; it never discards an unresolved path.
    /// Every pass, cache access and reconstruction debits the shared budget.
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
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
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
                        Err(error) if error == CANCELLED => return Err(error),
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
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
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
                FaceVisibilityNode::Split(split_tile(tile, visit.depth % 2)?)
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
            FaceVisibilityNode::Split(children) => {
                search.remember(visit, FaceVisibilityProof::Split)?;
                if visit.depth == visit.limit {
                    return Ok(FaceVisibilityPass::Cutoff(None));
                }
                spend(search.remaining, 2)?;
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
                        Err(error) if error == CANCELLED => return Err(error),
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
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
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
            .checked_mul(2 * (p + q + 2) + 16)
            .and_then(|work| {
                work.checked_add(region.vertices().len() * (2 + witnesses) + 4 * witnesses + 12)
            })
            .ok_or("Form visibility work size overflowed")?;
        spend(remaining, work)?;
        if !valid_controls(&tile.controls) {
            return Err("invalid prepared Form visibility coefficients".into());
        }
        let Some(projected) = project_tile(proj, tile)? else {
            return Ok(FaceVisibilityNode::Hidden);
        };
        let bbox = bounds(&projected)?;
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
            let world = match corner {
                Some(index) => *tile
                    .controls
                    .get(index)
                    .ok_or("missing Form material corner")?,
                None => eval_tile(tile, local)?,
            };
            if witness_visible(proj, region, world, remaining, visible)? {
                return Ok(FaceVisibilityNode::Visible);
            }
        }
        if (!material && self.empty_tile(tile, remaining)?)
            || occluded_hull(&tile.controls, remaining)?
        {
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
        let children = split_tile(tile, visit.depth % 2)?;
        Ok(FaceVisibilityNode::Split(children))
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
                    spend(&mut work, tensor + region.vertices().len() + 16)?;
                    if witness_visible(proj, region, eval_tile(tile, local)?, &mut work, visible)? {
                        return Ok(true);
                    }
                }
            }
            Ok::<_, String>(false)
        })();
        spend(remaining, allowance - work)?;
        match found {
            Err(error) if error == CANCELLED => Err(error),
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
        O: FnMut(&[HPoint], &mut usize) -> Result<bool>,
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
                            tile.controls.len() * (tile.degree[0] + tile.degree[1] + 2)
                                + region.vertices().len()
                                + 4,
                        )?;
                        if self.inside(uv, &mut remaining)? != Some(true) {
                            return Ok(None);
                        }
                        root_material += 1;
                        material += 1;
                        let world = eval_tile(tile, local)?;
                        let projected =
                            project_controls(proj, &[world, world]).map_err(str::to_owned)?;
                        let Some(screen) = projected.as_ref().and_then(|points| points.first())
                        else {
                            return Ok(None);
                        };
                        if !contains(region, [screen[0] / screen[2], screen[1] / screen[2]]) {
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
            let certificate = occluded_hull(&tile.controls, &mut remaining);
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
            .and_then(|work| work.checked_add(region.vertices().len() * 6))
            .ok_or("Form face work size overflowed")?;
        spend(remaining, work)?;
        let projected = project_tile(proj, tile)?
            .ok_or("Form face projection changed its near-plane coverage")?;
        let bounds = bounds(&projected)?;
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
                let world = eval_tile(tile, local)?;
                let screen = project_controls(proj, &[world, world])
                    .map_err(str::to_owned)?
                    .ok_or("Form material witness is behind the camera")?;
                let point = screen.first().ok_or("missing projected Form witness")?;
                let point = [point[0] / point[2], point[1] / point[2]];
                if point.iter().any(|value| !value.is_finite()) {
                    return Err("Form material witness projection overflowed".into());
                }
                let inside = contains(region, point);
                if inside == crossing {
                    return Ok(inside);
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
        let children = split_tile(tile, depth % 2)?;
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
            let Some(projected) = project_controls(proj, &corners).map_err(str::to_owned)? else {
                continue;
            };
            let box_ = bounds(&projected)?;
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
        let mut parity = false;
        for curve in &self.trims {
            match ray_crosses(curve, point, remaining, 0)? {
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
        for curve in &self.trims {
            if !curve_clear(curve, rect, remaining, 0)? {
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
    Split([Tile; 2]),
}
enum FaceVisibilityPass {
    Visible,
    Hidden,
    Cutoff(Option<String>),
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
        spend(self.remaining, 1)?;
        let slot = Self::slot(visit);
        if self.pages.is_empty() {
            let count = Self::SLOTS / Self::PAGE;
            // Memoization is optional. A small remaining work account can
            // continue the exact traversal without initializing a cache.
            if *self.remaining < count {
                return Ok(());
            }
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
            if *self.remaining < Self::PAGE {
                return Ok(());
            }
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
    .map_err(|error| format!("Form trim parity could not be certified: {error:?}"))
}
fn curve_clear(
    controls: &[HPoint],
    rect: [f64; 4],
    remaining: &mut usize,
    depth: usize,
) -> Result<bool> {
    spend(remaining, controls.len() * (controls.len() + 1) / 2)?;
    let bbox = projected_bounds(controls)?;
    if disjoint(bbox, rect) {
        return Ok(true);
    }
    if axis_aligned_trim(controls).is_some()
        || depth == 12
        || (bbox[0] >= rect[0] && bbox[1] >= rect[1] && bbox[2] <= rect[2] && bbox[3] <= rect[3])
    {
        return Ok(false);
    }
    let (left, right) = split_curve(controls)?;
    Ok(curve_clear(&left, rect, remaining, depth + 1)?
        && curve_clear(&right, rect, remaining, depth + 1)?)
}
fn witness_visible<V>(
    proj: &Proj,
    region: &impl RegionBoundary,
    world: HPoint,
    remaining: &mut usize,
    visible: &mut V,
) -> Result<bool>
where
    V: FnMut(Vec3, &mut usize) -> Result<bool>,
{
    let point = world
        .project()
        .ok_or("invalid exact Form material visibility witness")?;
    let screen = project_controls(proj, &[world, world])
        .map_err(str::to_owned)?
        .ok_or("Form material visibility witness changed camera coverage")?;
    let screen = screen
        .first()
        .ok_or("missing Form material visibility projection")?;
    if screen[2] < f64::MIN_POSITIVE {
        return Err("Form material visibility witness has a vanishing projected weight".into());
    }
    let screen = [screen[0] / screen[2], screen[1] / screen[2]];
    if screen.iter().any(|v| !v.is_finite()) {
        return Err("Form material visibility projection overflowed".into());
    }
    if contains(region, screen) {
        visible(point, remaining)
    } else {
        Ok(false)
    }
}
fn split_curve(controls: &[HPoint]) -> Result<(Vec<HPoint>, Vec<HPoint>)> {
    if !valid_controls(controls) {
        return Err("invalid Form Bezier coefficients".into());
    }
    let raw: Vec<_> = controls.iter().map(|p| p.to_array()).collect();
    let (a, b) = crate::eval::query::halves(&raw);
    Ok((
        a.into_iter().map(control).collect(),
        b.into_iter().map(control).collect(),
    ))
}
fn split_tile(tile: &Tile, axis: usize) -> Result<[Tile; 2]> {
    let [p, q] = tile.degree;
    let mut nets = [Vec::new(), Vec::new()];
    if axis == 0 {
        for row in tile.controls.chunks_exact(p + 1) {
            let (left, right) = split_curve(row)?;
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
            let (left, right) = split_curve(&column)?;
            for (net, points) in nets.iter_mut().zip([left, right]) {
                for (j, point) in points.into_iter().enumerate() {
                    *net.get_mut(j * (p + 1) + i)
                        .ok_or("missing split Form surface coefficient")? = point;
                }
            }
        }
    }
    let [start, end] = *tile
        .uv
        .get(axis)
        .ok_or("invalid Form tensor split direction")?;
    let middle = start * 0.5 + end * 0.5;
    let mut low = tile.uv;
    let mut high = tile.uv;
    low.get_mut(axis)
        .ok_or("invalid Form tensor split direction")?[1] = middle;
    high.get_mut(axis)
        .ok_or("invalid Form tensor split direction")?[0] = middle;
    let [left, right] = nets;
    Ok([
        Tile {
            degree: tile.degree,
            uv: low,
            controls: left,
        },
        Tile {
            degree: tile.degree,
            uv: high,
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
fn project_tile(proj: &Proj, tile: &Tile) -> Result<Option<Vec<[f64; 3]>>> {
    let mut projected = Vec::new();
    let mut front = 0;
    let mut behind = 0;
    for row in tile.controls.chunks_exact(tile.degree[0] + 1) {
        match project_controls(proj, row).map_err(str::to_owned)? {
            Some(row) => {
                front += 1;
                projected.extend(row);
            }
            None => behind += 1,
        }
    }
    if front != 0 && behind != 0 {
        return Err("the Form face crosses the camera near plane; rotate or zoom out".into());
    }
    if front == 0 {
        return Ok(None);
    }
    if projected.iter().any(|point| point[2] < f64::MIN_POSITIVE) {
        return Err("Form surface projection has vanishing rational weights".into());
    }
    Ok(Some(projected))
}
fn bounds(controls: &[[f64; 3]]) -> Result<[f64; 4]> {
    projected_bounds(
        &controls
            .iter()
            .map(|point| HPoint {
                x: point[0],
                y: point[1],
                z: 0.0,
                w: point[2],
            })
            .collect::<Vec<_>>(),
    )
}
fn disjoint(a: [f64; 4], b: [f64; 4]) -> bool {
    a[2] < b[0] || a[3] < b[1] || a[0] > b[2] || a[1] > b[3]
}
