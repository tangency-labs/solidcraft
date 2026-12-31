//! The curves on a body's faces along which they have one draft angle to a pull direction. The
//! geometry is the kernel's (`solidcore::query::isocline`, through `solidcore_ops::draft_curve`);
//! this gives it the body's faces by index and its answer as the app's values.

use solidcore_ops::draft_curve as ops;
use solidcore_record::Vec3;
use solidcraft_kernel_api::op_values::{DraftCurves, FaceDraft};

use crate::body::Body;
use crate::{KernelError, Result, guard};

/// The curves along which the faces `faces` of `body` have the draft angle `angle` (radians) to
/// `pull`: the angle whose sine is the outward normal's part along the pull, 0 on a wall along the
/// pull and less than 0 where the face hangs over. Lines and circles are exact, any other curve is
/// a cubic spline fitted to `tolerance` mm, measured at five places between each two of its knots.
///
/// # Errors
/// A mesh body, an index past the faces, a face with no outer side, a pull without a direction, an
/// angle of 90 degrees or more either way, a tolerance not above 0, and the kernel's.
pub fn draft_curves(body: &Body, faces: &[usize], pull: Vec3, angle: f64, tolerance: f64) -> Result<DraftCurves> {
    let what = "draft angle curve";
    let mesh = || KernelError::Invalid("a draft angle curve needs faces of a solid or surface body, not a mesh".into());
    let form = body.ops_body_result(what, mesh)?;
    let (held, order) = &*form;
    let found = guard(what, || {
        ops::draft_curves(held, order, faces, [pull.x, pull.y, pull.z], angle, tolerance).map_err(|e| crate::body::ops_failure(what, e))
    })?;
    Ok(DraftCurves {
        wires: found.wires,
        faces: (found.faces.iter())
            .map(|f| match f {
                ops::FaceDraft::Curves => FaceDraft::Curves,
                ops::FaceDraft::Everywhere => FaceDraft::Everywhere,
                ops::FaceDraft::Nowhere => FaceDraft::Nowhere,
                ops::FaceDraft::Unclear => FaceDraft::Unclear,
            })
            .collect(),
        unclear: found.unclear.into_iter().map(|(i, p)| (i, Vec3::from(p))).collect(),
    })
}
