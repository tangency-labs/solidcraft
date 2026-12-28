//! Joints a pick names beside the inside corners and flush joints
//! ([`joint_weld_type`](super::joint_weld_type)), for the weld type the Weld panel proposes: a flush
//! outside corner, two sheets with uneven ends, and the seams of one folded part. Each names a type
//! whose builder takes the joint.

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::{DEFAULT_REACH_MM, FoundJoint, JointKind, standing_face_to_face, to_segment};
use crate::weld_mitre::{flat_side_longer, square_beside, touching_mitre};

/// Whether flush joint `j` of `joints` between `parts` is an edge weld's rather than a butt weld's:
/// one of the two parts stands on end there. At a flush outside corner (a wall on a plate's edge, a
/// lid let in flush) only one of them does, and which was found first must not matter: a butt weld
/// is refused there (B37-U2, B47-U5).
pub(super) fn edge_joint(parts: [&Body; 2], j: &FoundJoint, joints: &[FoundJoint]) -> bool {
    if flat_mitre(parts, j) {
        return false;
    }
    if standing_face_to_face(parts[j.faces[0].part], j) {
        return true;
    }
    // (two faces flush along more than one side: a tab in a slot, whose gap a butt weld fills)
    let slot = joints.iter().filter(|k| k.kind == JointKind::Flush && k.faces == j.faces).count() > 1;
    !slot && turned(parts, j).is_some_and(|t| standing_face_to_face(parts[t.faces[0].part], &t))
}

/// Whether flush joint `j` between `parts` is the top or the underside of a flat frame's mitred corner: the
/// butt weld it is with the bars cut square (B4-U3). Not the short seam on its outside corner, nor bars
/// mitred on edge, a folded part's flange or a hollow section, whose seams are an edge weld's.
pub(super) fn flat_mitre(parts: [&Body; 2], j: &FoundJoint) -> bool {
    let (part, edge) = j.edge;
    let [body, other] = if part == 0 { parts } else { [parts[1], parts[0]] };
    let Some(top) = j.faces.iter().find(|f| f.part == part).map(|f| f.face) else { return false };
    let Some(cut) = body.topology().edge_face_pair(edge).and_then(|on| on.into_iter().map(|f| f as usize).find(|&f| f != top)) else {
        return false;
    };
    square_beside(body, cut, top) && flat_side_longer(body, cut) && (0..other.face_count()).any(|g| touching_mitre(body, cut, other, g))
}

/// Flush joint `j` read from its other part: along that part's own edge between its flush face and
/// a flat wall. `None` round a bend, and where that part's edge there is rounded.
fn turned(parts: [&Body; 2], j: &FoundJoint) -> Option<FoundJoint> {
    if j.arc.is_some() {
        return None;
    }
    let [first, tip] = j.faces;
    let body = parts[tip.part];
    let off = |points: &[Vec3]| {
        let (Some(s), Some(e)) = (points.first(), points.last()) else { return f64::INFINITY };
        j.path.iter().map(|&q| to_segment(q, [[s.x, s.y, s.z], [e.x, e.y, e.z]])).fold(0.0, f64::max)
    };
    let edges = body.edge_faces_and_points();
    let (edge, _) = edges
        .iter()
        .enumerate()
        .filter(|(_, (faces, _))| faces.contains(&(tip.face as u32)))
        .map(|(e, (_, points))| (e, off(points)))
        .filter(|&(_, d)| d <= DEFAULT_REACH_MM)
        .min_by(|x, y| x.1.total_cmp(&y.1))?;
    let wall = body.topology().edge_face_pair(edge)?.into_iter().map(|f| f as usize).find(|&f| f != tip.face)?;
    body.planar_face(wall)?;
    Some(FoundJoint { faces: [tip, first], edge: (tip.part, edge), ..j.clone() })
}
