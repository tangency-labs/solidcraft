//! Display levels of detail for triangle meshes. Simplification and error measurement live in
//! solidcore-tess.

pub use solidcore_tess::simplify::{Level, MAX_TRIANGLES, is_flat_lit, levels, levels_from_indexed_facets};

#[cfg(test)]
#[path = "simplify_tests.rs"]
mod tests;
