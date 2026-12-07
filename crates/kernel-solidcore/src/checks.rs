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

/// A patch over the loop of edges picked at `at`: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn patch_edges(at: &[Vec3]) -> Result<()> {
    if at.is_empty() || at.len() > 10_000 {
        return Err(KernelError::Invalid("pick the edges of a closed loop".into()));
    }
    Ok(())
}

/// A cap over the rim picked at `at` on a support face, to `tolerance`: refused unless its inputs
/// are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn patch_edges_on_face(at: &[Vec3], tolerance: f64) -> Result<()> {
    if at.is_empty() || at.len() > 4096 || at.iter().any(|p| !p.is_finite()) || !tolerance.is_finite() || !(1e-9..=1.0).contains(&tolerance) {
        return Err(KernelError::Invalid("a supported cap needs 1..4096 finite edge picks and a bounded tolerance".into()));
    }
    Ok(())
}

/// The faces picked at `at` copied out: refused unless some are picked.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn copy_faces(at: &[Vec3]) -> Result<()> {
    if at.is_empty() {
        return Err(KernelError::Invalid("pick the faces to copy".into()));
    }
    Ok(())
}

/// Faces of a body turned over: refused on a solid (`surface` false), whose faces face out.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn reverse_faces(surface: bool) -> Result<()> {
    if !surface {
        return Err(KernelError::Invalid("a solid's faces face out: unstitch it into surfaces first".into()));
    }
    Ok(())
}

/// The faces `faces` deleted: refused unless some are given.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn remove_faces(faces: &[usize]) -> Result<()> {
    if faces.is_empty() {
        return Err(KernelError::Invalid("no faces given".into()));
    }
    Ok(())
}

/// `bodies` (how many) sewn together: refused when there are none.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn stitch(bodies: usize) -> Result<()> {
    if bodies == 0 {
        return Err(KernelError::Invalid("nothing to stitch".into()));
    }
    Ok(())
}

/// Edges of a surface moved out by `distance`: refused unless it is finite and positive.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn extend(distance: f64) -> Result<()> {
    if !(distance.is_finite() && distance > 0.0) {
        return Err(KernelError::Invalid("the extension distance must be positive".into()));
    }
    Ok(())
}

/// A blend between two edge chains sampled at `samples` stations, aligned and seamed at the
/// points given: refused unless its inputs are ones solidcore takes.
///
/// # Errors
/// [`KernelError::Invalid`] naming the input refused.
pub fn blend_between(samples: usize, align: Option<[Vec3; 2]>, seam: Option<[Vec3; 2]>) -> Result<()> {
    if !(5..=401).contains(&samples) {
        return Err(KernelError::Invalid("a blend needs 5 to 401 stations".into()));
    }
    if align.iter().chain(&seam).flatten().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("`align` and `seam` points must be finite".into()));
    }
    Ok(())
}
