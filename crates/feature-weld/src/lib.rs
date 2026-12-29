//! SolidCraft welds: the saved weld settings and their record-to-bodies entry point
//! ([`weld_build::build_weld`]), the bead builders of every weld type, weld joints and tolerances,
//! and weld symbol marks and their drawing.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod edge_place;
pub mod symbol_drawing;
pub mod symbol_mark;
pub mod symbol_place;
pub mod symbol_standard;
pub mod up_to;
pub mod weld;
pub mod weld_build;
pub mod weld_certificate;
pub mod weld_contact;
pub mod weld_cover;
pub mod weld_edge;
pub mod weld_fillet;
pub mod weld_fillet_apart;
pub mod weld_flare;
pub mod weld_float;
pub mod weld_fusion;
pub mod weld_grade;
pub mod weld_groove;
pub mod weld_groove_bent;
mod weld_groove_broken;
pub mod weld_groove_revolved;
pub mod weld_inspected;
pub mod weld_interface;
pub mod weld_joints;
pub mod weld_limits;
pub mod weld_mitre;
pub mod weld_ndt;
pub mod weld_on_paper;
pub mod weld_passes;
pub mod weld_plug;
pub mod weld_procedure;
pub mod weld_process;
pub mod weld_projected;
pub mod weld_projection;
mod weld_repeat;
mod weld_rolled;
pub mod weld_seam;
pub mod weld_spot;
pub mod weld_spot_rules;
pub mod weld_stake;
pub mod weld_standard_unknown;
pub mod weld_stud;
pub mod weld_surfacing;
pub mod weld_symbol;
mod weld_symbol_built;
pub mod weld_symbol_by_hand;
pub mod weld_symbol_place;
mod weld_symbol_text;
pub mod weld_tab_slot;
pub mod weld_tack;
pub mod weld_tolerance;
pub mod weld_touch;
pub mod weld_vents;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod weld_click_type_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod weld_motion_tests;
