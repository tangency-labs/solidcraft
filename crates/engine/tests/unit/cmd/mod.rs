//! Tests of `solidcraft_engine::cmd` that need only its public API.

#[allow(unused_imports)]
pub use solidcraft_engine::cmd::*;

/// [`solidcraft_engine::cmd::command_specs`], with every command family installed first (a test
/// that lists the commands before making a session would otherwise see the lookup panic).
#[allow(dead_code)]
pub(crate) fn command_specs() -> Vec<&'static CommandSpec> {
    solidcraft_engine_app::install();
    solidcraft_engine::cmd::command_specs()
}

/// [`solidcraft_engine::cmd::find_command`], with every command family installed first.
#[allow(dead_code)]
pub(crate) fn find_command(id: &str) -> Option<&'static CommandSpec> {
    solidcraft_engine_app::install();
    solidcraft_engine::cmd::find_command(id)
}

#[path = "."]
pub(crate) mod assembly_stability {
    #[allow(unused_imports)]
    pub use solidcraft_engine::cmd::assembly_stability::*;
    #[path = "assembly_stability_tests.rs"]
    mod tests;
}
mod cam_tests;
#[path = "."]
pub(crate) mod cell_grid {
    #[path = "cell_grid_tests.rs"]
    mod tests;
}
mod chamfer_smooth_pick_tests;
mod off_body_pick_tests;
#[path = "."]
pub(crate) mod living_hinge {
    #[path = "living_hinge_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod solid_sweep {
    #[path = "solid_sweep_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod component {
    #[path = "."]
    pub(crate) mod drag {
        #[path = "component_drag_tests.rs"]
        mod tests;
    }
    #[path = "."]
    pub(crate) mod foreign {
        #[path = "component_foreign_tests.rs"]
        mod tests;
    }
    #[path = "component_history_tests.rs"]
    mod history_tests;
}
mod component_link_saved_tests;
#[path = "."]
pub(crate) mod config {
    #[path = "config_certificate_tests.rs"]
    mod certificate_tests;
    #[path = "config_style_tests.rs"]
    mod style_tests;
}
#[path = "."]
pub(crate) mod control_net {
    #[path = "control_net_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod dogbone {
    #[path = "dogbone_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_object {
    #[path = "drawing_object_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod extrude_component {
    #[path = "extrude_component_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod face {
    #[path = "face_join_tests.rs"]
    mod join_tests;
}
#[path = "."]
pub(crate) mod fastener_rationalize {
    #[path = "fastener_rationalize_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod features {
    mod chamfered_notch_round_tests;
    mod extrude_profile_offset_tests;
    mod finger_joint_tests;
    mod lineage_face_tests;
    mod loft_ball_cut_tests;
    mod loft_centerline_tests;
    mod loft_halves_tests;
    mod loft_rails_tests;
    mod loft_shell_tests;
    mod loft_spacing_tests;
    mod model_axis_tests;
    mod move_in_sketch_tests;
    mod nicked_wall_round_tests;
    mod offset_chain_tangent_tests;
    mod offset_edit_guard_tests;
    mod offset_ends_tests;
    mod offset_identity_tests;
    mod offset_plane_face_tests;
    mod offset_topology_tests;
    mod prism_local_tests;
    mod revolve_axis_sketch_tests;
    mod revolve_convention_tests;
    mod ring_default_tests;
    mod shelled_ring_round_tests;
    mod single_hole_tests;
    mod split_body_cavity_tests;
    mod stable_profiles_sides_tests;
    mod stacked_face_tests;
    mod sweep_options_tests;
    mod sweep_rails_tests;
    mod thickened_loft_round_tests;
    mod thin_extrude_tests;
}
#[path = "."]
pub(crate) mod file {
    mod sdf_tests;
    /// The helpers of src/cmd/urdf_tests.rs that sdf_tests uses; the URDF tests stay in the library.
    #[allow(dead_code)]
    mod urdf_tests {
        include!("../../../src/cmd/urdf_test_helpers.rs");
    }
}
#[path = "."]
pub(crate) mod free_occurrences {
    #[path = "free_occurrences_tests.rs"]
    mod tests;
}
mod gears_tests;
mod generator_tests;
#[path = "."]
pub(crate) mod hole_callout {
    #[path = "hole_callout_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod hole_stacks {
    #[path = "hole_stacks_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod holes {
    #[path = "holes_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod inspect {
    #[path = "pbr_appearance_tests.rs"]
    mod pbr_tests;
}
mod kernel_heal_tests;
#[path = "."]
pub(crate) mod machinability {
    #[path = "machinability_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod materials {
    #[path = "material_card_persistence_tests.rs"]
    mod persistence_tests;
}
#[path = "."]
pub(crate) mod named_selection {
    #[path = "named_selection_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod notes {
    #[path = "notes_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod parameter_sweep {
    #[path = "parameter_sweep_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod parts {
    #[path = "countersunk_insert_tests.rs"]
    mod countersunk_insert_tests;
    #[path = "parts_library_tests.rs"]
    mod library_tests;
}
pub(crate) mod render {
    mod light_union_tests;
}
#[path = "."]
pub(crate) mod sheet {
    #[path = "sheet_batch_cuts_tests.rs"]
    mod batch_cuts_tests;
    #[path = "sheet_face_names_tests.rs"]
    mod face_names_tests;
    #[path = "sheet_parity_tests.rs"]
    mod parity_tests;
    #[path = "sheet_surface_jog_tests.rs"]
    mod surface_jog_tests;
    #[path = "sheet_surface_tab_tests.rs"]
    mod surface_tab_tests;
    #[path = "sheet_upgrade_tests.rs"]
    mod upgrade_tests;
}
#[path = "."]
pub(crate) mod sketch {
    #[path = "sketch_axis_ref_tests.rs"]
    mod axis_ref_tests;
    #[path = "sketch_centre_align_tests.rs"]
    mod centre_align_tests;
    #[path = "sketch_circle_edge_tests.rs"]
    mod circle_edge_tests;
    #[path = "sketch_flip_tests.rs"]
    mod flip_tests;
    #[path = "sketch_ids_tests.rs"]
    mod ids_tests;
    #[path = "sketch_infinite_tests.rs"]
    mod infinite_tests;
    #[path = "sketch_line_circle_tests.rs"]
    mod line_circle_tests;
    #[path = "sketch_pierce_tests.rs"]
    mod pierce_tests;
    #[path = "sketch_point_expr_tests.rs"]
    mod point_expr_tests;
    #[path = "sketch_rect_tests.rs"]
    mod rect_tests;
    #[path = "sketch_redundant_tests.rs"]
    mod redundant_tests;
    #[path = "sketch_rounded_rect_tests.rs"]
    mod rounded_rect_tests;
    #[path = "sketch_symmetry_point_tests.rs"]
    mod symmetry_point_tests;
}
#[path = "."]
pub(crate) mod sketch_clipboard {
    #[allow(unused_imports)]
    pub use solidcraft_engine::cmd::sketch_clipboard::*;
    #[path = "sketch_clipboard_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_constraints {
    #[path = "sketch_fuzz_tests.rs"]
    mod fuzz;
    #[path = "sketch_perf_tests.rs"]
    mod perf;
}
#[path = "."]
pub(crate) mod sketch_create {
    #[path = "sketch_fit_tolerance_tests.rs"]
    mod fit_tolerance_tests;
    #[path = "sketch_knots_tests.rs"]
    mod knots_tests;
    #[path = "sketch_spline_degree_tests.rs"]
    mod spline_degree_tests;
    #[path = "sketch_text_expr_tests.rs"]
    mod text_expr_tests;
}
#[path = "."]
pub(crate) mod sketch_divide {
    #[path = "sketch_divide_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_ends {
    #[path = "sketch_ends_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_helix {
    #[path = "sketch_helix_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_links {
    #[path = "sketch_placed_link_tests.rs"]
    mod placed_tests;
}
#[path = "."]
pub(crate) mod sketch_modify {
    mod offset_param_name_tests;
    #[path = "sketch_trim_path_tests.rs"]
    mod trim_path_tests;
}
#[path = "."]
pub(crate) mod sketch_project {
    #[path = "sketch_project_edge_tests.rs"]
    mod edge_tests;
    #[path = "sketch_model_plane_tests.rs"]
    mod model_plane_tests;
    #[path = "sketch_project_side_tests.rs"]
    mod side_tests;
}
#[path = "."]
pub(crate) mod sketch_rebuild {
    #[path = "sketch_rebuild_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_offset_curve {
    #[path = "surface_offset_curve_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sweep_clearance {
    #[path = "sweep_clearance_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tab_slot {
    #[path = "tab_slot_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod thread_engagement {
    #[path = "thread_engagement_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tolerance_simulation {
    #[path = "tolerance_simulation_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tolerance_stack {
    #[path = "tolerance_stack_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tolerance_study {
    #[path = "tolerance_study_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod undercuts {
    #[path = "undercuts_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod vertex_chamfer {
    #[path = "vertex_chamfer_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod component_clone {
    #[path = "component_clone_annotations_tests.rs"]
    mod annotations_tests;
}
#[path = "."]
pub(crate) mod component_link {
    #[path = "."]
    pub(crate) mod extract {
        #[path = "."]
        pub(crate) mod annotations {
            #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
            #[path = "component_extract_annotations_tests.rs"]
            mod tests;
        }
        #[path = "."]
        pub(crate) mod references {
            #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
            #[path = "component_extract_references_tests.rs"]
            mod tests;
        }
    }
}
pub(crate) mod forms_prototype {
    mod bridge_edges_tests;
    mod cage_check_tests;
    mod corner_tests;
    mod edit_curve_tests;
    mod freeze_tests;
    mod inset_tests;
    mod spin_tests;
}
#[path = "."]
pub(crate) mod join_pieces {
    #[allow(unused_imports)]
    pub use solidcraft_engine::cmd::{Addition, addition};
    #[path = "join_pieces_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod joints {
    #[path = "joints_keep_tests.rs"]
    mod keep_tests;
}
#[path = "."]
pub(crate) mod model_select {
    #[path = "model_select_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_simulate {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_simulate::SimulateResult;
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    #[path = "motion_limits_tests.rs"]
    mod limits_tests;
}
#[path = "."]
pub(crate) mod parting_draft {
    #[path = "parting_draft_tests.rs"]
    mod tests;
}
mod save_refresh_tests;
#[path = "."]
pub(crate) mod shaft_spline {
    #[allow(unused_imports)]
    pub use solidcraft_engine::cmd::{SplinePart, shaft_spline_preview};
    #[path = "shaft_spline_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_cut_notes {
    #[path = "sketch_cut_notes_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_equation {
    #[path = "sketch_equation_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod split_files {
    #[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
    #[path = "split_files_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_tspline {
    #[path = "surface_tspline_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod terminals {
    #[path = "terminals_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod weld_cover {
    #[path = "weld_cover_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod weld_papers {
    #[allow(unused_imports)]
    pub use solidcraft_engine::cmd::weld_papers::*;
    #[path = "weld_papers_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod weld_procedure {
    #[path = "weld_procedure_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod weld {
    #[path = "weld_tests.rs"]
    mod tests;
}
