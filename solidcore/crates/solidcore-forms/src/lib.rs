//! solidcore's Forms layer: the maths computed on a subdivision control cage. The Catmull-Clark
//! stencils, cage generation and fitting, symmetry, Match, pipe networks, the Form curve helpers and
//! the proof that a Form's limit surface keeps a distance from a body live here, above
//! `solidcore-kernel`; the `solidcore` facade re-exports each module.
#![forbid(unsafe_code)]

pub mod form_cage;
pub mod form_clearance;
pub mod form_curves;
pub mod form_limit;
pub mod form_match;
pub mod form_pipe;
pub mod form_seams;
pub mod form_subdivision;
pub mod form_symmetry;
