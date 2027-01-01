//! Robustness checks on random inputs (`solidcraft-cli fuzz`, docs/robustness.md), as values: what
//! one check found ([`BoolCase`]). The seeded generator ([`Rng`]) and the primitives the boolean
//! check places on a coarse grid ([`Shape`], [`boolean_shapes`]) are cad-geom's
//! (`cad_geom::random_shapes`); building the primitives and running the booleans stay the kernel's.

use serde::Serialize;

/// The seeded generator and the sampled primitives are plain maths, cad-geom's, so every build
/// draws the same shapes for a seed.
pub use cad_geom::random_shapes::{Rng, Shape, boolean_shapes};

/// One boolean check: the shapes, what went wrong (none when the identity holds).
#[derive(Clone, Debug, Serialize)]
pub struct BoolCase {
    pub seed: u64,
    pub a: Shape,
    pub b: Shape,
    /// "ok", or the kind of failure: "error", "invalid", "identity".
    pub outcome: String,
    pub detail: String,
}
