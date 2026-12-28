//! The side of the standing part a fillet's size up to a pick is measured on
//! ([`size_up_to`](super::size_up_to), W477): the arrow side's corner, or the one behind the standing part.

use cad_geom::det::DetMath;
use solidcraft_kernel::Body;

use super::{dot, edge_break, far_pick, fillet_joints, joint_faces, picked};
use crate::weld::WeldSettings;

/// How many times a fillet's throat its equal legs are, in the corner of the first joint its picks name, on
/// the side the weld is on (the arrow side's, for a weld on both): 1 / cos(θ / 2) at the angle θ its faces
/// make, √2 where they are square; at a floating fillet's own angle. `None` for another weld, and where a
/// face is not flat (the angle changes along the joint).
pub fn fillet_leg_per_throat(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    leg_per_throat(s, parts, s.side == "other" && !s.both_sides)
}

/// The most of [`fillet_leg_per_throat`] on the sides the weld is laid on.
pub(super) fn longest_leg_per_throat(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<f64> {
    if s.both_sides || s.all_around {
        return [false, true].into_iter().filter_map(|far| leg_per_throat(s, parts, far)).reduce(f64::max);
    }
    fillet_leg_per_throat(s, parts)
}

/// [`fillet_leg_per_throat`] in the corner picked, or with `far` in the one behind the standing part.
fn leg_per_throat(s: &WeldSettings, parts: &[(&str, &Body)], far: bool) -> Option<f64> {
    if s.weld_type != "fillet" {
        return None;
    }
    if s.path.is_some() {
        let half = (s.angle.unwrap_or(90.0).to_radians() / 2.0).det_cos();
        return (half > 1e-6).then(|| 1.0 / half);
    }
    if let Some(sharp) = edge_break::sharp(s, parts, far) {
        return leg_per_throat(&sharp.asked, &sharp.parts(parts), far);
    }
    let line = picked(s, "line", parts).ok()?;
    let near = *fillet_joints(&line, parts).0.first()?;
    let pick = if far { far_pick(&near, parts)? } else { near };
    let (_, on) = joint_faces(&pick, parts)?;
    if on.iter().any(|&(part, f, _)| parts[part].1.planar_face(f).is_none()) {
        return None;
    }
    // the outward normals open by 180° less θ
    let half = ((1.0 - dot(on[0].2, on[1].2)) / 2.0).max(0.0).sqrt();
    (half > 1e-6).then(|| 1.0 / half)
}
