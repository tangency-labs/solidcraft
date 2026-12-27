//! Boolean operations (union, intersection, difference) on solids, plus the
//! classification and merge steps they are built from.
//!
//! Upstream: `SmTopologySolver`, `SmMerge`, `SmRegion`, `SmBrepCutting` and related
//! files in `source/SMLib`, and the boolean entry points of `SM_API/SmApiBrep`.

pub mod apart;
pub mod api_brep;
pub(crate) mod ball_seats;
pub mod edge_history;
pub mod merge;
pub mod operand_tolerances;
pub mod screw_edge_run;
pub mod topology_intersector;
pub mod wall_strips;
