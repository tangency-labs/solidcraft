//! A plane split of sheet stock. The saw line is the intersection on the
//! shorter skin of each piece. A normal cut loses no width. An oblique cut
//! leaves a strip between those intersections so both edges stay square.

use crate::route::region_extent_along;
use crate::{Joint, JointKind, Relief, Rigid2, Rigid3, ZoneEnds};
use cad_geom::affine::distance_along;
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_math::prelude::*;

/// The two clipping masks in panel coordinates and the gap between them.
/// Positive side first, as for a solid split. A point stays on a side only
/// when the entire thickness at that point lies on that side. The height
/// above the plane is affine through the stock, so the two skins suffice.
///
/// None for a plane missing or parallel to the panel, or one that leaves
/// no full thickness on one side. The caller handles these as solid splits.
pub fn panel_halves(region: &Region2, at: &Rigid3, thickness: f64, plane: &Plane) -> Option<([Region2; 2], f64)> {
    let local = at.inverse().vector(plane.normal());
    let u = cad_geom::sketch::line_direction(Vec2::ZERO, Vec2::new(local.x, local.y))?;
    let v = u.perp();
    let (left, right) = region_extent_along(region, u, 1e-9)?;
    let (bottom, top) = region_extent_along(region, v, 1e-9)?;
    let direction = at.vector(u.extend(0.0));
    let intercept = |depth| {
        let origin = at.point(Vec3::new(0.0, 0.0, depth));
        let point = plane.intersect_ray(origin, direction)?;
        Some(distance_along(origin.into(), direction.into(), point.into()))
    };
    let (a, b) = (intercept(0.0)?, intercept(thickness)?);
    if !(left < a.min(b) && a.max(b) < right) {
        return None;
    }
    // The other three edges lie strictly beyond the panel's exact bounds.
    let axes = Rigid2::along_unit(u, Vec2::ZERO);
    let point = |x, y| axes.point(Vec2::new(x, y));
    let strip = |lo, hi| Region2 {
        outer: Loop2::polygon(&[point(lo, bottom - 1.0), point(hi, bottom - 1.0), point(hi, top + 1.0), point(lo, top + 1.0)]),
        holes: Vec::new(),
    };
    Some(([strip(a.max(b), right + 1.0), strip(left - 1.0, a.min(b))], (a - b).abs()))
}

/// A plane normal to a straight bend axis crosses the entire bend at a
/// single distance along both anchors. Divide the bend there. Keep its
/// original radius, angle, allowance and end treatments at the outer ends.
/// Other cuts through bends need a different development.
pub fn bend_halves(joint: &Joint, at: &Rigid3, plane: &Plane) -> Option<[Joint; 2]> {
    let JointKind::Bend(bend) = &joint.kind else { return None };
    let axis = at.vector(joint.a.dir.extend(0.0));
    let n = plane.normal();
    if solidcraft_math::line_point_distance(Vec3::ZERO, axis, n) > 1e-12 {
        return None;
    }
    let origin = at.point(joint.a.origin.extend(0.0));
    let point = plane.intersect_ray(origin, axis)?;
    let cut = distance_along(origin.into(), axis.into(), point.into());
    let (near, far) = (bend.ends.near, bend.ends.far);
    if !(cut > near.0.max(far.0).max(0.0) && cut < near.1.min(far.1).min(bend.length)) {
        return None;
    }
    let mut start = joint.clone();
    let mut end = joint.clone();
    let (JointKind::Bend(first), JointKind::Bend(last)) = (&mut start.kind, &mut end.kind) else { return None };
    first.length = cut;
    first.ends = ZoneEnds { near: (near.0, cut), far: (far.0, cut) };
    first.relief.1 = Relief::None;
    for anchor in [&mut end.a, &mut end.b] {
        anchor.origin = Rigid2::along_unit(anchor.dir, anchor.origin).point(Vec2::new(cut, 0.0));
    }
    last.length -= cut;
    last.ends = ZoneEnds { near: (0.0, near.1 - cut), far: (0.0, far.1 - cut) };
    last.relief.0 = Relief::None;
    Some(if plane.height(origin) < 0.0 { [end, start] } else { [start, end] })
}
