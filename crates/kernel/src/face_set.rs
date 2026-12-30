//! The solid a set of faces stands for: the material of a boss or the space of a pocket or hole,
//! for copying features by their faces (#32536).

use crate::delete_face::delete_faces_grown_whole;
use crate::{Body, BoolOp, KernelError, boolean, measure};

/// The solid a set of faces stands for ([`face_set_tool`]).
#[derive(Clone, Debug)]
pub struct FaceSetTool {
    /// What the faces close in: the material of a boss, or the space of a pocket or hole.
    pub tool: Body,
    /// The body has `tool`'s material (a boss): a copy is joined. Otherwise the body lacks it (a
    /// pocket or hole): a copy is cut.
    pub joins: bool,
    /// The faces taken beyond the pick to close the gap ([`crate::delete_faces_grown`]).
    pub added: Vec<usize>,
}

/// Why a set of faces stands for no solid ([`face_set_tool`]).
#[derive(Debug)]
pub enum FaceSetRefusal {
    /// The gap the faces leave cannot be healed, with the kernel's reason.
    Open(KernelError),
    /// The healed body is the body: the faces close in nothing.
    Empty,
    /// The faces are partly a recess and partly a raised shape.
    Mixed,
    /// The kernel failed on the healed body.
    Kernel(KernelError),
}

impl From<KernelError> for FaceSetRefusal {
    fn from(e: KernelError) -> FaceSetRefusal {
        FaceSetRefusal::Kernel(e)
    }
}

/// The solid that the faces `faces` of `body` (indices in its face order) stand for: what differs
/// between the body and the body with those faces deleted and healed ([`crate::delete_faces_grown`]).
///
/// # Errors
/// A [`FaceSetRefusal`].
pub fn face_set_tool(body: &Body, faces: &[usize]) -> std::result::Result<FaceSetTool, FaceSetRefusal> {
    let healed = delete_faces_grown_whole(body, faces).map_err(FaceSetRefusal::Open)?;
    // Smaller than this is the noise of measuring, not material.
    let least = measure(body)?.volume.abs() * 1e-9;
    let difference = |a: &Body, b: &Body| -> crate::Result<Option<Body>> {
        let Some(rest) = boolean(a, b, BoolOp::Cut)? else { return Ok(None) };
        let holds = rest.face_count() > 0 && measure(&rest)?.volume.abs() > least;
        Ok(holds.then_some(rest))
    };
    let (space, material) = (difference(&healed.body, body)?, difference(body, &healed.body)?);
    let (tool, joins) = match (space, material) {
        (Some(space), None) => (space, false),
        (None, Some(material)) => (material, true),
        (None, None) => return Err(FaceSetRefusal::Empty),
        (Some(_), Some(_)) => return Err(FaceSetRefusal::Mixed),
    };
    Ok(FaceSetTool { tool, joins, added: healed.added })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::box_solid;
    use solidcraft_values::Vec3;

    /// A pocket's faces stand for the space it takes (800), a boss's for its material (500).
    #[test]
    fn a_face_sets_tool_is_the_pocket_or_boss_its_faces_close_in() {
        let v = Vec3::new;
        let plate = box_solid(v(0.0, 0.0, 0.0), v(120.0, 120.0, 10.0)).unwrap();
        let cases = [
            (box_solid(v(30.0, 30.0, 6.0), v(50.0, 40.0, 10.0)).unwrap(), BoolOp::Cut, false, 800.0),
            (box_solid(v(30.0, 30.0, 10.0), v(40.0, 40.0, 15.0)).unwrap(), BoolOp::Union, true, 500.0),
        ];
        for (other, op, joins, volume) in cases {
            let body = boolean(&plate, &other, op).unwrap().unwrap();
            // The faces that lie on none of the plate's own planes: their centres tell.
            let inner = |face: &usize| {
                let (_, c) = body.face_centroid(*face).unwrap().unwrap();
                let side = [c.x, c.y].iter().any(|v| v.abs() < 1e-6 || (v - 120.0).abs() < 1e-6);
                !side && c.z.abs() > 1e-6 && (c.z - 10.0).abs() > 1e-6
            };
            let faces: Vec<usize> = (0..body.face_count()).filter(inner).collect();
            assert_eq!(faces.len(), 5);
            let set = face_set_tool(&body, &faces).unwrap();
            assert_eq!(set.joins, joins);
            assert!(set.added.is_empty(), "{:?}", set.added);
            let measured = measure(&set.tool).unwrap().volume;
            assert!((measured - volume).abs() < 1e-6, "{measured} != {volume}");
        }
    }
}
