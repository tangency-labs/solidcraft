//! Topological offset executive, split by callgraph ownership.
//!
//! Upstream: `source/SMLib/inc/SmOffsetExecutive.h`,
//! `source/SMLib/src/SmOffsetExecutive.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`p1::OffsetExecutive`] | `SmOffsetExecutive` |
//!
//! Deviations: typed arena ids replace pointers; each part documents its dependency boundaries.

pub(in crate::offset) mod attributes;
mod breakthrough;
mod brick;
pub mod by_shell;
pub(in crate::offset) mod cancel;
mod cap_trims;
pub(in crate::offset) mod cavity;
pub(in crate::offset) mod clip;
mod closed_short;
pub mod closed_thicken;
pub(in crate::offset) mod consumed;
mod consumed_thread;
mod covered_opening;
mod covered_recess;
mod crossing_loops;
mod curved_strip;
mod edgeuse;
mod eliminated_strip;
mod empty;
mod empty_lens;
mod extinct_branches;
mod face;
mod foot_corner;
mod isolated;
mod left_recess;
mod lost_bores;
mod meeting_index;
mod merge;
pub(in crate::offset) mod narrow_ledge;
mod normal_sweep;
mod open_lens;
mod open_splits;
mod open_step;
pub(in crate::offset) mod overhang;
pub mod p1;
pub mod p2;
mod parted_edges;
pub mod past_axis;
pub(in crate::offset) mod past_opening;
pub(in crate::offset) mod patch_solid;
mod patch_walls;
mod periodic_boundary;
pub mod reach;
mod round_end;
mod short_wall;
mod spline_seams;
pub(in crate::offset) mod spurs;
mod step_gaps;
pub mod tube_pinch;
mod vertex;
pub mod written_net;

// Supported public paths; numbered modules are implementation partitions.
pub use p2::{
    api_offset_brep_full, api_shell_brep_full, OffsetNotifications, OffsetOptions,
    ShellCopyIdentities, ShellOptions,
};
