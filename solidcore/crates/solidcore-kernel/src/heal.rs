//! B-rep healing and stitching: closing gaps, merging coincident topology and
//! repairing tolerances of imported models.
//!
//! Upstream: `SmHealData`, `SmHealProbArray`, `SmStitch`, `SmGap` in `source/SMLib`, and
//! `SM_API/SmApiHeal`.

pub mod bad_gaps;
pub mod coincident_edges;
pub mod curve_cusps;
pub mod face_loops;
pub mod face_props;
pub mod gap;
pub mod heal_data;
pub mod narrow_sides;
pub mod partial_coincidence;
pub mod periodic_seams;
pub mod short_edges;
pub mod stitch;
pub mod tolerance_defects;
