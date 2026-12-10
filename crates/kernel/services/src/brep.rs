//! The kernel's evaluation of the portable B-rep record's geometry (moved from solidcraft-geom's
//! `brep`, docs/design/kernel-layer.md §12 step 6; geom re-exports these under their old paths):
//! evaluation ([`eval`]), exact NURBS forms of analytic geometry ([`form`]) and normal sections
//! ([`normal_section`]).

// `eval` and `form` name the record's geometry through their parent (`super::Curve`).
use solidcore_record::brep::{Curve, Frame, Surface};

pub mod eval;
pub mod form;
pub mod normal_section;
