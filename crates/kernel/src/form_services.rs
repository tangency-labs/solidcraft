//! The Forms maths `solidcraft-feature-forms` computes with, as `solidcraft_kernel::form_services`:
//! control cages ([`form_cage`]: primitives, extrusion, bevels, projection, smoothing,
//! interpolation, the curve that carries a chain of points, the circle of a ring, a bridge's rings,
//! offsets, cubic tensor fits, and Pull's landings in `form_cage::pull`), Catmull-Clark subdivision
//! ([`form_subdivision`]: stencils, limits, display normals, trim walls), Match ([`form_match`]),
//! the Form curve checks ([`form_curves`]) and the values of the proof that a Form keeps an offset
//! from a body ([`form_clearance`]). A cage's symmetry and the cage of an extruded or revolved
//! profile are open maths the feature names directly (`cad_geom::cage_symmetry`,
//! `cad_geom::cage_profile`).
//!
//! Forms maths is solidcore's (docs/design/kernel-layer.md §3, "Forms maths is solidcore's"), and
//! the feature reaches it through the router. The solidcore build re-exports solidcore's, through
//! its adapter, so there is one implementation. The stub build has no kernel: its stand-ins
//! (`stub::form_services`) keep the same names and refuse, or answer a value no caller takes for
//! a real one.

#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::services::{form_cage, form_clearance, form_curves, form_match, form_subdivision};

#[cfg(not(feature = "solidcore"))]
pub use crate::stub::form_services::{form_cage, form_clearance, form_curves, form_match, form_subdivision};
