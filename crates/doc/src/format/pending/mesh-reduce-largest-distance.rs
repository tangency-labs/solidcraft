//! Reduce Mesh saves the largest distance that the reduced mesh may stray from its source as
//! `max_deviation`, when one is set (#19309). A reduction saved before has none and is made to its
//! count alone, as before. The last release opens a design saved by this build with a warning about
//! its newer format number, ignores `max_deviation`, and reduces the mesh to the count asked for.
