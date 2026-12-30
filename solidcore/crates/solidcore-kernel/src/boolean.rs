//! Boolean operations (union, intersection, difference) on solids, plus the
//! classification and merge steps they are built from.
//!
//! Upstream: `SmTopologySolver`, `SmMerge`, `SmRegion`, `SmBrepCutting` and related
//! files in `source/SMLib`, and the boolean entry points of `SM_API/SmApiBrep`.

pub mod apart;
mod apart_across;
pub mod api_brep;
pub mod band_pieces;
pub mod edge_history;
mod gathered;
pub mod merge;
pub mod operand_tolerances;
mod rim_start;
pub mod screw_edge_run;
pub mod topology_intersector;
pub mod wall_strips;
