//! Display levels of detail for triangle meshes. Simplification and error measurement are the open
//! maths crate's (`cad_geom::simplify`), so a build with no kernel thins a large mesh the same way.

pub use cad_geom::simplify::{Level, MAX_TRIANGLES, levels, levels_from_indexed_facets};

#[cfg(test)]
#[path = "simplify_tests.rs"]
mod tests;
