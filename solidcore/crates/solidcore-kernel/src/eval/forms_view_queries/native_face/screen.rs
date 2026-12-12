//! Screen-space predicates for projected rational tensor hulls.
use super::{Interval, Proj, Result, MAX_DEGREE};
use std::cmp::Ordering;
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

fn clip_coordinate(proj: &Proj, world: [Interval; 4], row: impl Fn([f64; 4]) -> f64) -> Interval {
    world
        .into_iter()
        .zip(proj.matrix)
        .fold(Interval::ZERO, |s, (v, column)| s.add(v.scale(row(column))))
}

// Homogeneous numerator of (screen[axis] - coordinate). A zero with positive
// clip weight is exactly on the user's line, regardless of perspective.
pub(super) fn line_level(
    proj: &Proj,
    vertical: bool,
    coordinate: f64,
    world: [Interval; 4],
) -> Interval {
    let (size, origin, clip) = if vertical {
        (
            proj.size[0],
            proj.origin[0],
            clip_coordinate(proj, world, |c| c[0]),
        )
    } else {
        (
            proj.size[1],
            proj.origin[1],
            clip_coordinate(proj, world, |c| c[1]),
        )
    };
    let half = f64::from(size) * 0.5;
    let centre = Interval::point(f64::from(origin)).sub(Interval::point(-half));
    centre
        .sub(Interval::point(coordinate))
        .mul(clip_coordinate(proj, world, |c| c[3]))
        .add(clip.scale(if vertical { half } else { -half }))
}

/// Positive clip weights make the projection of the rational patch a convex
/// combination of the projected controls. Enclose each matrix product and sum,
/// perspective division and viewport mapping before taking their coordinate hull.
pub(super) fn project_bounds(
    proj: &Proj,
    controls: impl ExactSizeIterator<Item = [Interval; 4]>,
) -> Result<Option<[f64; 4]>> {
    if controls.len() == 0
        || controls.len() > (MAX_DEGREE + 1) * (MAX_DEGREE + 1)
        || proj.origin.iter().chain(&proj.size).any(|x| !x.is_finite())
        || proj.size.iter().any(|x| *x <= 0.0)
        || proj.matrix.iter().flatten().any(|x| !x.is_finite())
    {
        return Err("invalid Form face projection input".into());
    }
    let mut bounds: Option<[Interval; 2]> = None;
    let mut behind = false;
    for world in controls {
        if world.iter().any(|v| !v.is_finite()) || world[3].lo < f64::MIN_POSITIVE {
            return Err("invalid Form surface projection coefficients".into());
        }
        let cx = clip_coordinate(proj, world, |c| c[0]);
        let cy = clip_coordinate(proj, world, |c| c[1]);
        let cw = clip_coordinate(proj, world, |c| c[3]);
        let near = world[3].scale(1e-9);
        if cw.hi <= near.lo {
            behind = true;
            continue;
        }
        if cw.lo <= near.hi {
            return Err("the Form face crosses the camera near plane; rotate or zoom out".into());
        }
        // Centre + (clip coordinate / w) * half size. Keeping the viewport
        // centre independent of the clip coordinate preserves small offsets
        // when an identity projection is centred at screen zero.
        let screen = |v: Interval, origin: f32, size: f32, flip: f64| {
            let half = f64::from(size) * 0.5;
            let origin = f64::from(origin);
            let centre = Interval::point(origin).sub(Interval::point(-half));
            centre.add(v.div(cw).scale(flip * half))
        };
        let point = [
            screen(cx, proj.origin[0], proj.size[0], 1.0),
            screen(cy, proj.origin[1], proj.size[1], -1.0),
        ];
        if point.iter().any(|v| !v.is_finite()) {
            return Err("Form surface projection overflowed".into());
        }
        bounds = Some(match bounds {
            None => point,
            Some([x, y]) => [x.hull(point[0]), y.hull(point[1])],
        });
    }
    if behind && bounds.is_some() {
        return Err("the Form face crosses the camera near plane; rotate or zoom out".into());
    }
    Ok(bounds.map(|[x, y]| [x.lo, y.lo, x.hi, y.hi]))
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
        if (a[1] > point[1]) != (b[1] > point[1]) && point[0] < a[0].max(b[0]) {
            // Half-open vertical range and a strict rightward ray: a zero
            // orientation is no crossing, in either traversal direction.
            if point[0] < a[0].min(b[0]) || orientation(a, b, point) == b[1].total_cmp(&a[1]) {
                inside = !inside;
            }
        }
    }
    inside
}
pub(super) fn region_contains_box(region: &impl RegionBoundary, bounds: [f64; 4]) -> bool {
    let rect = region.rect_bounds();
    if bounds[0] < rect[0] || bounds[1] < rect[1] || bounds[2] > rect[2] || bounds[3] > rect[3] {
        return false;
    }
    if region.vertices().len() == 0 {
        return true;
    }
    // With no boundary touching the connected rectangle, the membership
    // of one corner proves membership of every point in the rectangle.
    contains(region, [bounds[0], bounds[1]])
        && region
            .vertices()
            .zip(region.vertices().cycle().skip(1))
            .all(|(a, b)| !segment_touches_box(a, b, bounds))
}
// Sign of (b-a) x (c-a). A clear interval sign is cheap. At an ambiguous
// or overflowed determinant compare the exact six signed binary64 products.
fn orientation(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Ordering {
    let [ax, ay] = a.map(Interval::point);
    let [bx, by] = b.map(Interval::point);
    let [cx, cy] = c.map(Interval::point);
    let det = bx.sub(ax).mul(cy.sub(ay)).sub(by.sub(ay).mul(cx.sub(ax)));
    if det.lo > 0.0 {
        return Ordering::Greater;
    }
    if det.hi < 0.0 {
        return Ordering::Less;
    }
    // Validation excludes nonfinite vertices. An undecidable orientation
    // in the stand-alone contact predicate must still allow contact.
    crate::geom::expansion::orient2d_sign(a, b, c).unwrap_or(Ordering::Equal)
}

/// The segment and the box have three possible separating axes: the two
/// coordinate axes and the normal to the segment. Strict separation leaves
/// boundary contact intact, including for a zero-length segment or thin box.
pub fn segment_touches_box(a: [f64; 2], b: [f64; 2], rect: [f64; 4]) -> bool {
    let [l, t, r, d] = rect;
    if a[0].max(b[0]) < l || a[0].min(b[0]) > r || a[1].max(b[1]) < t || a[1].min(b[1]) > d {
        return false;
    }
    // The extrema of orientation over the rectangle lie at opposite
    // corners selected by the signs of its x and y coefficients.
    let (xmin, xmax) = if b[1] >= a[1] { (r, l) } else { (l, r) };
    let (ymin, ymax) = if b[0] >= a[0] { (t, d) } else { (d, t) };
    orientation(a, b, [xmin, ymin]) != Ordering::Greater
        && orientation(a, b, [xmax, ymax]) != Ordering::Less
}
