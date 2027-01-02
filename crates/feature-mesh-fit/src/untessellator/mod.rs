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
    pub brep: brep::Brep,
    /// The tolerance the surfaces were fitted to (mm), after the limits [`reconstruct`] states.
    pub tolerance: f64,
    /// Places read as one or two bands of cylinders or cones whose corners are on one sphere or torus too.
    pub also_round: usize,
    /// Spheres and tori read as one round face whose two rows of facets may as well be two bands of cylinders or cones.
    pub also_bands: usize,
    /// How far the middles of the sides of those faces' facets are from them, at most (mm).
    pub also_bands_off: f64,
    mesh: mesh::Mesh,
    /// The next painting to try ([`Reconstruction::or_else`]).
    or_else: Option<Box<paint::Painted>>,
}

impl Reconstruction {
    /// The same mesh in the next choice of faces, for a caller whose kernel does not build [`Reconstruction::brep`]:
    /// with no round read by the rows of facets beside it ([`refine::round_beside_bands`]), then with single rows of
    /// facets left on the spheres they were fitted ([`refine::single_rows`]), last with the rows beside flat ends as facets
    /// ([`refine::flat_ends`]); each with a round kept in two uneven rows is followed by the same with its two cones
    /// ([`refine::without_made_rounds`]). None when there is no other.
    ///
    /// A choice may stand further off the mesh than the ones before it, so its volume may differ from the mesh's by no
    /// more than theirs may.
    ///
    /// # Errors
    /// As [`reconstruct_watched`].
    pub fn or_else(self, watch: &watch::Watch) -> Result<Option<Self>, watch::Error> {
        let gap = self.brep.volume_gap;
        let next = self.or_else.map(|painted| joined(self.mesh, *painted, watch)).transpose()?;
        Ok(next.map(|mut next| {
            next.brep.volume_gap = next.brep.volume_gap.min(gap);
            next
        }))
    }
}

/// `painted`, a painting of `mesh`, as one closed solid.
fn joined(mesh: mesh::Mesh, mut painted: paint::Painted, watch: &watch::Watch) -> Result<Reconstruction, watch::Error> {
    let brep = brep::build_watched(&mesh, &painted, watch)?;
    if brep.bodies != 1 {
        return Err(format!("the mesh is {} separate bodies: reconstruct rebuilds one", brep.bodies).into());
    }
    // two groups a place, or one
    let typed = |by: &str| painted.groups.iter().filter(|g| g.typed_by == by).count();
    let also_round = typed(refine::ALSO_ROUND) / 2 + typed(refine::ALSO_ONE_ROUND);
    let also_bands: Vec<f64> = painted
        .groups
        .iter()
        .filter(|g| g.typed_by == refine::ALSO_BANDS)
        .filter_map(|g| g.fit.map(|f| refine::middle_off(&g.tris, &mesh, &f.surface)))
        .collect();
    Ok(Reconstruction {
        brep,
        tolerance: mesh.exact(),
        also_round,
        also_bands: also_bands.len(),
        also_bands_off: also_bands.into_iter().fold(0.0, f64::max),
        or_else: painted.or_else.take(),
        mesh,
    })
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
    joined(mesh, painted, watch)
}

#[cfg(test)]
mod tests;
