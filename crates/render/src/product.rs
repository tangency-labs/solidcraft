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

impl ProductMesh {
    /// Leaves out the triangles drawn see-through (opacity below 1) and makes the rest opaque,
    /// for a renderer that traces opaque surfaces only. A face look replaces the body look; the
    /// first look for a face wins. A body with authored transmission is left as it is. Returns
    /// whether a triangle was left out.
    pub fn leave_out_see_through(&mut self) -> bool {
        if self.transmission.is_some() || self.faces.iter().any(|f| f.transmission.is_some()) {
            return false;
        }
        if self.opacity == 1.0 && self.faces.iter().all(|f| f.opacity == 1.0) {
            return false;
        }
        // The first look for a face wins, as the ray tracer reads them; a stable sort keeps it first.
        let mut looks: Vec<(u32, f64)> = self.faces.iter().map(|look| (look.face, look.opacity)).collect();
        looks.sort_by_key(|look| look.0);
        looks.dedup_by_key(|look| look.0);
        let see_through =
            |face: u32| looks.binary_search_by_key(&face, |look| look.0).ok().and_then(|at| looks.get(at)).map_or(self.opacity, |look| look.1) != 1.0;
        let mut mesh = (*self.mesh).clone();
        let Ok(()) = mesh.remap_faces(|face| Ok::<_, std::convert::Infallible>((!see_through(face)).then_some(face)));
        let left_out = mesh.triangle_count() != self.mesh.triangle_count();
        if left_out {
            self.mesh = Arc::new(mesh);
        }
        self.opacity = 1.0;
        for face in &mut self.faces {
            face.opacity = 1.0;
        }
        left_out
    }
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
