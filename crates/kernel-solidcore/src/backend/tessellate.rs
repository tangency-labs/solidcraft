//! solidcore's planar fills ([`Tessellate`]): the solidcore-tess calls this crate's callers made
//! before the interface existed, their refusals' words kept whole.

use solidcraft_kernel_api::tessellate::{PlanarFill, TessRefused, Tessellate};

use super::Solidcore;

impl Tessellate for Solidcore {
    fn thin_mesh_to_fit(
        &self,
        mesh: &solidcraft_kernel_api::Mesh,
        max_triangles: usize,
        fractions: &[f64],
        planar: &dyn Fn(u32) -> Option<bool>,
        accept: &dyn Fn(&solidcraft_kernel_api::Mesh) -> bool,
    ) -> Option<solidcraft_kernel_api::Mesh> {
        solidcore_faceted::feature_simplify::thin_mesh_to_fit(
            mesh,
            max_triangles,
            fractions,
            planar,
            &|loops| solidcore_tess::triangulate_planar(loops).ok(),
            accept,
        )
    }

    fn triangulate_planar(&self, loops: &[Vec<[f64; 2]>]) -> Result<PlanarFill, TessRefused> {
        solidcore_tess::triangulate_planar(loops).map_err(|e| TessRefused(e.to_string()))
    }

    fn triangulate_union(&self, regions: &[Vec<Vec<[f64; 2]>>]) -> Result<PlanarFill, TessRefused> {
        solidcore_tess::triangulate_union(regions).map_err(|e| TessRefused(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_adapters_fills_are_solidcore_tess() {
        let square = vec![[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]];
        let hole = vec![[1.0, 1.0], [1.0, 2.0], [2.0, 2.0], [2.0, 1.0]];
        let loops = vec![square.clone(), hole];
        assert_eq!(Solidcore.triangulate_planar(&loops).ok(), solidcore_tess::triangulate_planar(&loops).ok());
        let other = vec![[3.0, 0.0], [6.0, 0.0], [6.0, 3.0], [3.0, 3.0]];
        let regions = vec![vec![square], vec![other]];
        assert_eq!(Solidcore.triangulate_union(&regions).ok(), solidcore_tess::triangulate_union(&regions).ok());
        // a refusal carries solidcore's words whole
        let words = solidcore_tess::triangulate_planar(&[]).unwrap_err().to_string();
        assert_eq!(Solidcore.triangulate_planar(&[]), Err(TessRefused(words)));
    }
}
