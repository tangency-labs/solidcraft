//! Untessellator's geometry in Rust, math only (no files, no processes): auto-paint a triangle mesh into face groups,
//! fit each group an analytic surface (plane, cylinder, cone, sphere, torus) or a freeform one, and rebuild the part
//! as a solid ([`reconstruct`] does all of it for a mesh given as points and triangles). A port of the studio's JavaScript (js/meshCore.js, js/gaussMap.js, js/regionGrow.js, js/autoPaint.js,
//! js/paintCore.js) without its learned models.
//!
//! It never panics on purpose: no unwrap, expect, panic, assert or unreachable outside the tests; what can fail
//! returns its error to the caller (`reconstruct`, `Mesh::new`, `brep::build`, `Mesh::set_tolerance`). `ci/check.sh` enforces it
//! with these lints.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::manual_assert,
        clippy::unwrap_in_result,
        clippy::get_unwrap
    )
)]

pub mod brep;
pub mod deviation;
pub mod fit;
pub mod freeform;
pub mod geom;
pub mod grow;
pub mod guide;
pub mod mesh;
pub mod paint;
mod par;
pub mod precision;
pub mod refine;
pub mod smooth;
pub mod supergroup;
pub mod surface;
pub mod validate;
pub mod watch;

/// What [`reconstruct`] made of a mesh: the part as faces on fitted surfaces, with their edges and
/// vertices, and the tolerance the surfaces were fitted to.
pub struct Reconstruction {
    /// Each sphere with its axis upright and every corner the facets part kept apart. Where that
    /// can't be laid out at all, this is [`Reconstruction::turned`]'s.
    pub brep: brep::Brep,
    /// The tolerance the surfaces were fitted to (mm), after the limits [`reconstruct`] states.
    pub tolerance: f64,
    mesh: mesh::Mesh,
    painted: paint::Painted,
}

impl Reconstruction {
    /// The same painted faces with each sphere turned to keep its poles and seam clear of its
    /// face's edges, and the corners that are one point of all their surfaces joined: a second
    /// choice, for a caller whose kernel doesn't build [`Reconstruction::brep`] soundly.
    ///
    /// # Errors
    /// As [`reconstruct_watched`].
    pub fn turned(&self, watch: &watch::Watch) -> Result<brep::Brep, watch::Error> {
        brep::build_watched(&self.mesh, &self.painted, watch)
    }
}

/// `triangles` over `positions` (mm) painted into face groups, each fitted a plane, cylinder,
/// cone, sphere or torus that holds its vertices within `tolerance` (or, for a fit that is only
/// doubtful, within the doubt band of [`deviation`]), and described as one closed solid on those
/// surfaces. Freeform forms are not fitted: a face no primitive holds stays the mesh's planar
/// facets. The tolerance is kept at most 1e-2 of the mesh's diagonal (beyond that a surface holds
/// what it should not), and at least 1e-5 of it.
///
/// # Errors
/// The input is hostile: no triangles, a tolerance that is not a positive length, a triangle naming
/// a vertex past `positions`, a vertex that is not a finite point, a mesh with no extent, an open
/// or inconsistently oriented mesh, or one of several separate bodies.
pub fn reconstruct(positions: &[[f64; 3]], triangles: &[[u32; 3]], tolerance: f64) -> Result<Reconstruction, String> {
    reconstruct_watched(positions, triangles, tolerance, &watch::Watch::none()).map_err(|e| e.to_string())
}

/// [`reconstruct`], watched: it stops when `watch` says to, and tells it its progress by stage (painting, fitting,
/// joining, building; see [`watch`]). With a watch that never cancels its result is reconstruct's exactly.
///
/// # Errors
/// [`watch::Error::Cancelled`] when the watch said to stop; [`watch::Error::Refused`] for what reconstruct refuses.
pub fn reconstruct_watched(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    tolerance: f64,
    watch: &watch::Watch,
) -> Result<Reconstruction, watch::Error> {
    if triangles.is_empty() {
        return Err(String::from("the mesh has no triangles").into());
    }
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(String::from("the tolerance must be a positive length").into());
    }
    let mut flat = Vec::with_capacity(triangles.len() * 9);
    for tri in triangles {
        for &i in tri {
            let p = usize::try_from(i)
                .ok()
                .and_then(|i| positions.get(i))
                .ok_or_else(|| format!("a triangle names vertex {i}, past the mesh's {}", positions.len()))?;
            if !p.iter().all(|c| c.is_finite()) {
                return Err(String::from("the mesh has a vertex that is not a finite point").into());
            }
            flat.extend(p);
        }
    }
    let mut mesh = mesh::Mesh::new(flat)?;
    if !(mesh.diagonal.is_finite() && mesh.diagonal > 0.0) {
        return Err(String::from("the mesh has no extent").into());
    }
    mesh.set_tolerance(tolerance.min(deviation::MAX_TOL * mesh.diagonal))?;
    mesh.freeform = freeform::FreeformKinds::NONE;
    let painted = paint::auto_paint_watched(&mesh, watch)?;
    let brep = match brep::build_upright_watched(&mesh, &painted, watch) {
        Err(watch::Error::Refused(why)) => brep::build_watched(&mesh, &painted, watch).map_err(|e| match e {
            watch::Error::Cancelled => watch::Error::Cancelled,
            watch::Error::Refused(_) => watch::Error::Refused(why),
        })?,
        built => built?,
    };
    if brep.bodies != 1 {
        return Err(format!("the mesh is {} separate bodies: reconstruct rebuilds one", brep.bodies).into());
    }
    Ok(Reconstruction { brep, tolerance: mesh.exact(), mesh, painted })
}

#[cfg(test)]
mod tests;
