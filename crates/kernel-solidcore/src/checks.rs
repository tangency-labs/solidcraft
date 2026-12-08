//! solidcore's checks of an operation's inputs, the same whichever kernel runs it: the router
//! (`crates/kernel`) runs them before it asks a registered kernel, and solidcore's own operation
//! before it builds. Each refuses what it checks with [`KernelError::Invalid`].

use solidcore_record::Vec3;

use crate::{KernelError, Result};

/// A G2 fillet of `edges` (points on them) of `radius`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_g2(edges: &[Vec3], radius: f64) -> Result<()> {
    if !(radius.is_finite() && radius > 1e-6 && radius < 1e6) {
        return Err(KernelError::Invalid("G2 fillet size must be positive and finite".into()));
    }
    if edges.is_empty() || edges.len() > 1000 || edges.iter().any(|p| ![p.x, p.y, p.z].into_iter().all(f64::is_finite)) {
        return Err(KernelError::Invalid("G2 fillet needs 1 to 1000 finite edge points".into()));
    }
    Ok(())
}

/// A fillet of `radius` with G2 corner patches, with or without curvature-continuous sections: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_g2_corners(radius: f64) -> Result<()> {
    if !(radius.is_finite() && radius > 0.0) {
        return Err(KernelError::Invalid("the blend radius must be finite and positive".into()));
    }
    Ok(())
}

/// A conic fillet of `edges` set back `distances` on the two faces: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_two_distances(edges: &[Vec3], distances: [f64; 2]) -> Result<()> {
    if !distances.into_iter().all(|d| d.is_finite() && d > 1e-6 && d < 1e6) {
        return Err(KernelError::Invalid("fillet distances must be positive".into()));
    }
    if edges.is_empty() || edges.len() > 1000 {
        return Err(KernelError::Invalid("select 1…1000 edges".into()));
    }
    Ok(())
}

/// A fillet of the edge at `edge_at` with the radius `spline` along it from `start`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_variable(edge_at: Vec3, start: Vec3, spline: &crate::RadiusSpline) -> Result<()> {
    spline.check()?;
    if !(edge_at.is_finite() && start.is_finite()) {
        return Err(KernelError::Invalid("the edge pick and the start point must be finite".into()));
    }
    Ok(())
}

/// A fillet of the chain of `edges` with the radius `spline` along it from `start`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_variable_chain(edges: &[Vec3], start: Vec3, spline: &crate::RadiusSpline) -> Result<()> {
    spline.check()?;
    if edges.is_empty() || !(edges.iter().all(|p| p.is_finite()) && start.is_finite()) {
        return Err(KernelError::Invalid("the edge picks and the start point must be finite, and at least one edge picked".into()));
    }
    Ok(())
}

/// A fillet of `edges` `chord` wide: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_chord(edges: &[Vec3], chord: f64) -> Result<()> {
    if !(chord.is_finite() && chord > 1e-6 && chord < 1e6) {
        return Err(KernelError::Invalid("the chord length must be positive".into()));
    }
    if edges.is_empty() || edges.len() > 1000 {
        return Err(KernelError::Invalid("select 1…1000 edges".into()));
    }
    Ok(())
}

/// A fillet of each edge with its own radius: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn fillet_radii(edges: &[(Vec3, f64)]) -> Result<()> {
    if edges.is_empty() || edges.len() > 1000 {
        return Err(KernelError::Invalid("select 1…1000 edges".into()));
    }
    if edges.iter().any(|(p, r)| !(p.is_finite() && r.is_finite() && *r > 1e-6 && *r < 1e6)) {
        return Err(KernelError::Invalid("fillet size must be positive".into()));
    }
    Ok(())
}

/// A chamfer of the corners at `vertices`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn chamfer_vertices(vertices: &[Vec3]) -> Result<()> {
    if vertices.is_empty() {
        return Err(KernelError::Invalid("Vertex Chamfer: pick a vertex".into()));
    }
    Ok(())
}
