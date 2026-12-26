//! A plane split of sheet stock. The saw line is the intersection on the
//! shorter skin of each piece. A normal cut loses no width. An oblique cut
//! leaves a strip between those intersections so both edges stay square.

use crate::route::region_extent_along;
use crate::{Joint, JointKind, Relief, Rigid3, ZoneEnds};
use solidcraft_math::plane_geom::{slab_clip_masks, transverse_cut};
use solidcraft_values::{Plane, Region2};

/// Keep only full-thickness material on each side, positive side first.
/// Leave a plane that misses the panel or one of its skins to the solid split.
pub fn panel_halves(region: &Region2, at: &Rigid3, thickness: f64, plane: &Plane) -> Option<([Region2; 2], f64)> {
    slab_clip_masks(at, thickness, plane, |direction| region_extent_along(region, direction, 1e-9))
}

/// A transverse cut divides both anchors of a straight bend at the same
/// station. Keep the original radius, angle, allowance and outer end
/// treatments. Other cuts through bends need a different development.
pub fn bend_halves(joint: &Joint, at: &Rigid3, plane: &Plane) -> Option<[Joint; 2]> {
    let JointKind::Bend(bend) = &joint.kind else { return None };
    let cut = transverse_cut(at, joint.a.origin, joint.a.dir, bend.length, plane)?;
    let [first_near, last_near] = cut.split_span(bend.ends.near)?;
    let [first_far, last_far] = cut.split_span(bend.ends.far)?;
    let mut start = joint.clone();
    let mut end = joint.clone();
    let (JointKind::Bend(first), JointKind::Bend(last)) = (&mut start.kind, &mut end.kind) else { return None };
    first.length = cut.before;
    first.ends = ZoneEnds { near: first_near, far: first_far };
    first.relief.1 = Relief::None;
    for anchor in [&mut end.a, &mut end.b] {
        anchor.origin = cut.point_on(anchor.origin, anchor.dir);
    }
    last.length = cut.after;
    last.ends = ZoneEnds { near: last_near, far: last_far };
    last.relief.0 = Relief::None;
    Some(if cut.start_positive { [start, end] } else { [end, start] })
}
