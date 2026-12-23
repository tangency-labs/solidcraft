//! A drawing dimension of a new kind, `torus`: the radius of a torus's tube, the round of a round
//! part's edge, read on a view square to its axis (#32589). It is saved as `{"torus": {"face": …}}`
//! among a view's dimensions, as a cylinder's, a sphere's and a cone's are.
//!
//! An older drawing has none and is read as it was: nothing is rewritten, so there is no step.
//! The last release opens a drawing that has one with a warning about the newer format number and
//! keeps what it can't read.
