//! Renderer-independent product geometry. No modelling overlays or device resources.

use std::sync::Arc;

use solidcraft_geom::{Aabb3, Mesh};

#[derive(Clone, Debug, PartialEq)]
pub struct FaceAppearance {
    /// The existing mesh's B-rep face index, resolved by the document's appearance policy.
    pub face: u32,
    pub color: [u8; 3],
    pub opacity: f64,
    pub surface: Option<solidcraft_viewport::surface::OpaqueSurface>,
    pub transmission: Option<crate::transmission::Transmission>,
}

#[derive(Clone, Debug)]
pub struct ProductMesh {
    /// Existing computed body name, including occurrence identity where applicable.
    pub name: String,
    /// Established world-space mesh. Adapters must not apply occurrence transforms again.
    pub mesh: Arc<Mesh>,
    pub color: [u8; 3],
    pub opacity: f64,
    pub surface: Option<solidcraft_viewport::surface::OpaqueSurface>,
    pub transmission: Option<crate::transmission::Transmission>,
    pub faces: Vec<FaceAppearance>,
}

#[derive(Clone, Debug)]
pub struct ProductScene {
    pub meshes: Vec<ProductMesh>,
    pub bounds: Aabb3,
}

impl ProductScene {
    pub fn has_transmission(&self) -> bool {
        self.meshes.iter().any(|m| m.transmission.is_some() || m.faces.iter().any(|f| f.transmission.is_some()))
    }

    /// Whether the scene contains a fully metallic finish after applying face appearances.
    pub fn has_fully_metallic_surface(&self) -> bool {
        self.meshes.iter().any(|body| {
            if body.faces.iter().any(|face| face.surface.is_some_and(|surface| surface.metallic() == 1.0)) {
                return true;
            }
            let triangles = body.mesh.triangles.len();
            if triangles == 0 || body.surface.is_none_or(|surface| surface.metallic() != 1.0) {
                return false;
            }
            if body.faces.is_empty() || body.mesh.tri_face.len() < triangles {
                return true;
            }
            // A face appearance replaces the body finish for its triangles, even without PBR.
            let mut overrides: Vec<u32> = body.faces.iter().map(|face| face.face).collect();
            overrides.sort_unstable();
            body.mesh.tri_face.iter().take(triangles).any(|face| overrides.binary_search(face).is_err())
        })
    }

    pub fn required_features(&self) -> Vec<crate::RenderFeature> {
        if self.meshes.iter().any(|m| m.surface.is_some() || m.faces.iter().any(|f| f.surface.is_some())) {
            vec![crate::RenderFeature::Pbr]
        } else {
            Vec::new()
        }
    }
}
