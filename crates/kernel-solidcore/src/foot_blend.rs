//! The foot blend as a body ([`foot_blend_body`]): a blend along one edge set by its two legs,
//! not a rolling ball, built as a solid of its own beside the body (solidcore's,
//! [`solidcore_ops::foot_blend_body`]). The body is only read.

use solidcore_record::Vec3;

use crate::body::Body;
use crate::{KernelError, Result, guard};

const WHAT: &str = "foot blend";

fn kernel_error(e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Argument => KernelError::Invalid(format!("{WHAT}: a leg that is not a positive number or a sagitta that is no number")),
        e @ (solidcore_ops::Error::Refused { .. } | solidcore_ops::Error::Unsupported(_)) => KernelError::Invalid(format!("{WHAT}: {e}")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("{WHAT}: {m}")),
        e => KernelError::Failed(format!("{WHAT}: {e}")),
    }
}

/// The foot blend along the edge of `body` nearest `edge`, as a closed solid of its own: on each
/// of the edge's two faces a foot at that face's leg from the edge (`legs`, the first on the
/// face the kernel reads first at the edge), measured straight from it in the plane square to
/// the edge; between the feet the chord or, for a sagitta that is not zero, the arc that far off
/// it at its middle (positive: rising out of the corner); square ends. `body` is not changed.
///
/// # Errors
/// [`KernelError::Invalid`] for a mesh body, a pick that takes no edge, a leg that is not a
/// positive number, a sagitta that is no number, an edge not between two faces meeting in an
/// inside corner, or legs that do not build there (the kernel names a size that does where it
/// can); [`KernelError::Failed`] for a body the kernel cannot take.
pub fn foot_blend_body(body: &Body, edge: Vec3, legs: [f64; 2], sagitta: f64) -> Result<Body> {
    if body.is_mesh() {
        return Err(KernelError::Invalid(format!("{WHAT}: a mesh body has no edges to blend")));
    }
    let (picked, _) = crate::blend_smlib::picked_edges(body, &[edge])?;
    let [e] = picked.as_slice() else {
        return Err(KernelError::Invalid(format!("{WHAT}: the pick takes no edge")));
    };
    let form = body.ops_body().ok_or_else(|| KernelError::Failed(format!("{WHAT}: the kernel could not take the body")))?;
    let (ops, order) = &*form;
    let made = guard(WHAT, || solidcore_ops::foot_blend_body(ops, order, *e, legs, sagitta).map_err(kernel_error))?;
    let (record, _) = made.to_record().map_err(kernel_error)?;
    Body::from_record(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall on a plate as one body.
    fn ell() -> Body {
        let plate = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 2.0)).unwrap();
        let wall = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 10.0, 12.0)).unwrap();
        crate::boolean(&plate, &wall, crate::BoolOp::Union).unwrap().unwrap()
    }

    /// Along the inside corner, 3 mm legs and no sagitta make the prism under the chord: half of
    /// 3 × 3 over the 10 mm corner, 45 mm³; the body is unchanged; a leg of zero is refused.
    #[test]
    fn a_chord_foot_blend_in_a_corner_is_the_prism_under_its_chord() {
        let body = ell();
        let before = crate::measure(&body).unwrap().volume;
        let bead = foot_blend_body(&body, Vec3::new(2.0, 5.0, 2.0), [3.0, 3.0], 0.0).unwrap();
        let v = crate::measure(&bead).unwrap().volume;
        assert!((v - 45.0).abs() < 1e-6, "{v}");
        assert_eq!(crate::measure(&body).unwrap().volume, before);
        assert!(matches!(foot_blend_body(&body, Vec3::new(2.0, 5.0, 2.0), [0.0, 3.0], 0.0), Err(KernelError::Invalid(_))));
    }
}
