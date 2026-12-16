//! The indexed triangle mesh a plan evaluates to. The type is the neutral display mesh
//! (`cad-mesh`, docs/design/kernel-layer.md §3), re-exported here so solidcore's paths keep
//! naming it; what turning it into another form needs of the kernel stays here.

pub use cad_mesh::{Mesh, MeshBufferLimits};

/// The triangles of `mesh` as the indexed mesh exchange formats carry: positions and
/// triangles, no normals, edges or face ids.
#[must_use]
pub fn faceted(mesh: &Mesh) -> solidcore::faceted_exchange::mesh::Mesh {
    solidcore::faceted_exchange::mesh::Mesh::new(
        mesh.positions.iter().map(|p| [p.x, p.y, p.z]).collect(),
        mesh.triangles.clone(),
    )
}

/// A point well inside facet `facet` of `mesh` (its `tri_face` id), off the facet's boundary: the
/// centroid of its largest triangle, so a pick there falls in the facet's own region (a profile
/// drawn from a mesh body's face). In `mesh`'s own frame. `None` for a facet with no triangle.
#[must_use]
pub fn facet_inside(mesh: &Mesh, facet: u32) -> Option<crate::eval::Vec3> {
    use cad_geom::prelude::*;
    mesh.triangles
        .iter()
        .zip(&mesh.tri_face)
        .filter(|(_, tf)| **tf == facet)
        .filter_map(|(t, _)| mesh.tri(t))
        .max_by(|[a, b, c], [x, y, z]| {
            ((*b - *a).cross(*c - *a).len()).total_cmp(&((*y - *x).cross(*z - *x).len()))
        })
        .map(|[a, b, c]| (a + b + c) / 3.0)
}
