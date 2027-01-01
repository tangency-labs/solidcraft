//! Symmetry of a control cage: moved to cad-geom (`cad_geom::cage_symmetry`), an open maths crate
//! applications name with no kernel, which this path re-exports.
#[doc = "moved to cad-geom"]
pub use cad_geom::cage_symmetry::*;

#[cfg(test)]
mod tests;
