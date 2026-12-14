//! The design's joints and motion links resolved for an OpenUSD export that asks for physics
//! ([`crate::CadmpegOptions::physics`]): each joint's connector frames, the placements it joins
//! and the one it moves. `crates/cadmpeg` writes them as `UsdPhysics` joints, rigid bodies and
//! mass.

use solidcraft_cadmpeg::{ExportJoint, ExportPhysics, Side};
use solidcraft_doc::joints::{self, Joint};
use solidcraft_doc::{Document, Mat, ModelState, mat_inverse, mat_mul};

/// The joints (with the rigid groups') and motion links of `doc`; `model` is the model before
/// placing, holding each component's bodies in its frame.
pub(super) fn physics(doc: &Document, model: &ModelState) -> ExportPhysics {
    let linked: std::collections::HashSet<u64> = doc.assembly.links.iter().flat_map(|l| [l.a, l.b]).collect();
    let side = |occurrence: u64| Side { occurrence, path: if occurrence == 0 { Vec::new() } else { crate::urdf::canonical(doc, occurrence) } };
    let joints = doc
        .joints_with_rigid_groups()
        .iter()
        .map(|j| ExportJoint {
            joint: j.clone(),
            frames: frames(doc, model, j),
            a: side(j.a.occurrence),
            b: side(j.b.occurrence),
            // Only a motion link asks which side moves.
            moving: if linked.contains(&j.id) { side(joints::cam::moving_occurrence(doc, j)) } else { Side::default() },
        })
        .collect();
    ExportPhysics { joints, links: doc.assembly.links.clone() }
}

/// The two connector frames of `j`, each in its placement's component frame: A's frame with its
/// lateral offset, and B's frame with the mate taken off, so the two coincide at the joint's zero.
fn frames(doc: &Document, model: &ModelState, j: &Joint) -> Option<[Mat; 2]> {
    let a = j.offset_frame_a(joints::resolve_origin(doc, model, &j.a).ok()?);
    let b = mat_mul(&joints::resolve_origin(doc, model, &j.b).ok()?, &mat_inverse(&joints::flip_of(j))?);
    Some([a, b])
}
