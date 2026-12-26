//! Finger-joint tool generation through the router's modelling.

use solidcraft_kernel::{Body, KernelError, Result};

/// Refuses a body the joint cannot cut as one plate, saying which it is (`which`: "first" or
/// "second") and why: a mesh body, a body of several separate pieces, or one with an enclosed
/// cavity. Those two are closed solids, so the refusal names them, not "not closed" (#31877).
fn one_plate(body: &Body, which: &str) -> Result<()> {
    let refuse = |why: &str| Err(KernelError::Failed(format!("finger joint: the {which} body {why}")));
    if body.is_mesh() {
        return refuse("is a mesh body, not a solid (convert it to a solid first)");
    }
    let (shells, pieces) = (body.shell_count(), body.lumps()?.len());
    if pieces > 1 {
        return refuse(&format!("is made of {pieces} separate pieces (split it into bodies and join the plate itself)"));
    }
    if shells > 1 {
        return refuse("has an enclosed cavity (open the cavity to a face, or fill it)");
    }
    if shells != 1 || pieces != 1 {
        return refuse("is not one closed solid");
    }
    Ok(())
}

/// Build each plate's cutters from two placed bodies. Placement matrices use the row-vector
/// convention of [`Body::transform`]. The tools returned are in each body's local coordinates.
///
/// `None` means the inputs have no positive-volume overlap or their plate axes are parallel. A
/// body that is not one closed manifold solid in one piece without an enclosed cavity
/// ([`one_plate`]), or has no unique dominant plate axis, is an error.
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
    one_plate(first, "first")?;
    one_plate(second, "second")?;
    for (body, which) in [(first, "first"), (second, "second")] {
        let manifold = body.is_manifold_solid();
        if !manifold.map_err(|error| KernelError::Failed(format!("finger joint: {error}")))? {
            return Err(KernelError::Failed(format!("finger joint: the {which} body is not a manifold solid")));
        }
    }
    let Some((first_tools, second_tools)) =
        crate::ops::finger_joint::pair_tools(first, second, first_world, second_world, feature_world, count, clearance, edge_offset, inverted)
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
