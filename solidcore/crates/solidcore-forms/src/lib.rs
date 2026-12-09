//! solidcore's Forms layer: the maths computed on a subdivision control cage. The Catmull-Clark
//! stencils, cage generation and fitting, symmetry, Match, pipe networks and the Form curve helpers live
//! here, above `solidcore-kernel`; the `solidcore` facade re-exports each module.
#![forbid(unsafe_code)]

pub mod form_cage;
pub mod form_curves;
pub mod form_match;
pub mod form_pipe;
pub mod form_subdivision;
pub mod form_symmetry;
