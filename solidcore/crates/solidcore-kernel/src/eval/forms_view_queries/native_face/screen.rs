//! Screen-space predicates for projected rational tensor hulls.
use super::{Proj, Result, MAX_DEGREE};
/// Screen-space selection, with a rectangular enclosure for the optional lasso.
pub struct Region {
    /// Left, top, right, bottom.
    pub bounds: [f64; 4],
    /// Polygon in screen coordinates; empty for a rectangular selection.
    pub lasso: Vec<[f64; 2]>,
    /// True for crossing selection.
    pub crossing: bool,
}
/// Screen boundary shared by native-face and curve region queries.
pub trait RegionBoundary {
    /// Whether touching part of the rectangular region suffices.
    fn crossing(&self) -> bool;
    /// Rectangle enclosing the selection.
    fn rect_bounds(&self) -> [f64; 4];
    /// Polygon vertices in traversal order, or no vertices for a rectangle.
    fn vertices(&self) -> impl ExactSizeIterator<Item = [f64; 2]> + Clone;
}
impl RegionBoundary for Region {
    fn crossing(&self) -> bool {
        self.crossing
    }
    fn rect_bounds(&self) -> [f64; 4] {
        self.bounds
    }
    fn vertices(&self) -> impl ExactSizeIterator<Item = [f64; 2]> + Clone {
        self.lasso.iter().copied()
    }
}
/// Reject malformed bounds or a malformed lasso within the shared query budget.
pub(super) fn validate(region: &impl RegionBoundary, remaining: &mut usize) -> Result<()> {
    let [left, top, right, bottom] = region.rect_bounds();
    let mut vertices = region.vertices();
    let n = vertices.len();
    if [left, top, right, bottom].iter().any(|v| !v.is_finite())
        || left > right
        || top > bottom
        || (n != 0 && !(3..=4096).contains(&n))
    {
        return Err("invalid Form face selection region".into());
    }
    super::spend(remaining, n)?;
    if vertices.any(|p| p.into_iter().any(|v| !v.is_finite())) {
        return Err("invalid Form face selection region".into());
    }
    Ok(())
}

/// Project an exact world-space homogeneous Bezier restriction. A curve wholly
/// behind the near plane contributes nothing. Mixed coverage is refused until
/// the adapter can clip its exact parameter interval.
pub fn project_hull(
    proj: &Proj,
    controls: impl ExactSizeIterator<Item = [f64; 4]>,
) -> std::result::Result<Option<Vec<[f64; 3]>>, &'static str> {
    let count = controls.len();
    if !(2..=MAX_DEGREE + 1).contains(&count)
        || proj.origin.iter().chain(&proj.size).any(|x| !x.is_finite())
        || proj.size.iter().any(|x| *x <= 0.)
    {
        return Err("invalid Form curve projection input");
    }
    let mut result = Vec::with_capacity(count);
    let mut front = 0;
    for world in controls {
        if world.iter().any(|v| !v.is_finite()) || world[3] < f64::MIN_POSITIVE {
            return Err("invalid Form curve projection input");
        }
        let clip = proj.clip_homogeneous(world);
        if clip.iter().any(|v| !v.is_finite()) {
            return Err("Form curve projection overflowed");
        }
        front += usize::from(clip[3] > 1e-9 * world[3]);
        result.push([
            f64::from(proj.origin[0]) * clip[3]
                + (clip[0] + clip[3]) * f64::from(proj.size[0]) * 0.5,
            f64::from(proj.origin[1]) * clip[3]
                + (clip[3] - clip[1]) * f64::from(proj.size[1]) * 0.5,
            clip[3],
        ]);
    }
    if front == 0 {
        return Ok(None);
    }
    if front != count {
        return Err("the Form selection crosses the camera near plane; rotate or zoom out");
    }
    if result.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Form curve projection overflowed");
    }
    Ok(Some(result))
}

/// The rectangle encloses the complete projected image. No polygon boundary in
/// that connected rectangle makes membership constant; an outside probe then
/// proves that the whole image misses even a concave or self-intersecting lasso.
pub fn visibility_outside(region: &impl RegionBoundary, bounds: [f64; 4]) -> bool {
    if bounds.iter().any(|value| !value.is_finite())
        || bounds[0] > bounds[2]
        || bounds[1] > bounds[3]
    {
        return false;
    }
    let rect = region.rect_bounds();
    if bounds[2] < rect[0] || bounds[3] < rect[1] || bounds[0] > rect[2] || bounds[1] > rect[3] {
        return true;
    }
    if region.vertices().len() == 0 {
        return false;
    }
    // Probe the intersection with rect, so a caller's conservative rect need
    // not exactly equal the lasso's bounds.
    let probe = [bounds[0].max(rect[0]), bounds[1].max(rect[1])];
    !contains(region, probe)
        && region
            .vertices()
            .zip(region.vertices().cycle().skip(1))
            .all(|(a, b)| !segment_touches_box(a, b, bounds))
}
/// Whether a screen point is within the rectangle and its optional even-odd polygon.
pub fn contains(region: &impl RegionBoundary, point: [f64; 2]) -> bool {
    let rect = region.rect_bounds();
    if point.iter().any(|value| !value.is_finite())
        || point[0] < rect[0]
        || point[1] < rect[1]
        || point[0] > rect[2]
        || point[1] > rect[3]
    {
        return false;
    }
    if region.vertices().len() == 0 {
        return true;
    }
    let mut inside = false;
    for (a, b) in region.vertices().zip(region.vertices().cycle().skip(1)) {
        if (a[1] > point[1]) != (b[1] > point[1])
            && point[0] < (b[0] - a[0]) * (point[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}
pub(super) fn region_contains_box(region: &impl RegionBoundary, bounds: [f64; 4]) -> bool {
    if !contains(region, [bounds[0], bounds[1]]) || !contains(region, [bounds[2], bounds[3]]) {
        return false;
    }
    if region.vertices().len() == 0 {
        return true;
    }
    region
        .vertices()
        .zip(region.vertices().cycle().skip(1))
        .all(|(a, b)| !segment_touches_box(a, b, bounds))
}
/// Whether a closed line segment intersects the closed screen rectangle.
pub fn segment_touches_box(a: [f64; 2], b: [f64; 2], rect: [f64; 4]) -> bool {
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    for ((start, end), [min, max]) in a
        .into_iter()
        .zip(b)
        .zip([[rect[0], rect[2]], [rect[1], rect[3]]])
    {
        let delta = end - start;
        if delta == 0.0 {
            if start < min || start > max {
                return false;
            }
        } else {
            let x = (min - start) / delta;
            let y = (max - start) / delta;
            low = low.max(x.min(y));
            high = high.min(x.max(y));
            if low > high {
                return false;
            }
        }
    }
    true
}
