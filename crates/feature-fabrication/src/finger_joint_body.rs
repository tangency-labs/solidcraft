//! Finger-joint tool generation through the router's modelling.

use solidcraft_kernel::{Body, KernelError, Result};

/// Build each plate's cutters from two placed bodies. Placement matrices use the row-vector
/// convention of [`Body::transform`]. The tools returned are in each body's local coordinates.
///
/// `None` means the inputs have no positive-volume overlap or their plate axes are parallel. A
/// body that is not one closed manifold solid, or has no unique dominant plate axis, is an error.
/// The caller retains selection, expression evaluation, lineage and feature commits.
///
/// # Errors
/// The kernel's refusal or error.
pub fn pair_tools(
    first: &Body,
    second: &Body,
    first_world: [[f64; 4]; 4],
    second_world: [[f64; 4]; 4],
    feature_world: [[f64; 4]; 4],
    count: usize,
    clearance: f64,
    edge_offset: f64,
    inverted: bool,
) -> Result<Option<(Option<Body>, Option<Body>)>> {
    if first.is_mesh() || first.shell_count() != 1 || first.lumps()?.len() != 1 {
        return Err(KernelError::Failed("finger joint: the first body is not one closed solid".into()));
    }
    if second.is_mesh() || second.shell_count() != 1 || second.lumps()?.len() != 1 {
        return Err(KernelError::Failed("finger joint: the second body is not one closed solid".into()));
    }
    for (body, which) in [(first, "first"), (second, "second")] {
        let manifold = body.smlib().and_then(|brep| brep.is_manifold_solid().map_err(|error| KernelError::Failed(error.to_string())));
        if !manifold.map_err(|error| KernelError::Failed(format!("finger joint: {error}")))? {
            return Err(KernelError::Failed(format!("finger joint: the {which} body is not a manifold solid")));
        }
    }
    let Some((first_tools, second_tools)) = crate::ops::finger_joint::pair_tools(
        first,
        second,
        first_world,
        second_world,
        feature_world,
        count,
        clearance,
        edge_offset,
        inverted,
    )
    .map_err(|error| KernelError::Failed(format!("finger joint: {error}")))?
    else {
        return Ok(None);
    };
    Ok(Some((first_tools, second_tools)))
}

/// Whether the placed pair still intersects after the caller applies the generated cuts.
///
/// # Errors
/// The kernel's refusal or error.
pub fn pair_intersects(
    first: &Body,
    second: &Body,
    first_world: [[f64; 4]; 4],
    second_world: [[f64; 4]; 4],
    feature_world: [[f64; 4]; 4],
) -> Result<bool> {
    crate::ops::finger_joint::pair_intersects(first, second, first_world, second_world, feature_world)
        .map_err(|error| KernelError::Failed(format!("finger joint: {error}")))
}
