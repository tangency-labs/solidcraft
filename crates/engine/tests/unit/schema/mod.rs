//! Tests of `solidcraft_engine::schema` that need only its public API.

#[allow(unused_imports)]
pub use solidcraft_engine::schema::*;

#[path = "."]
pub(crate) mod align {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::align::*;
    #[path = "align_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod appearance {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::appearance::*;
    #[path = "appearance_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod assembly_stability {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::assembly_stability::*;
    #[path = "assembly_stability_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod board_import {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::board_import::*;
    #[path = "board_import_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod bom {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::bom::*;
    #[path = "bom_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod browser {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::browser::*;
    #[path = "browser_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod cam {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::cam::*;
    #[path = "cam_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod canvas {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::canvas::*;
    #[path = "canvas_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod cell_grid {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::cell_grid::*;
    #[path = "cell_grid_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod living_hinge {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::living_hinge::*;
    #[path = "living_hinge_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod clearance {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::clearance::*;
    #[path = "clearance_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod compare {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::compare::*;
    #[path = "compare_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod component {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::component::*;
    #[path = "component_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod config {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::config::*;
    #[path = "config_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod construct {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::construct::*;
    #[path = "construct_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod control_net {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::control_net::*;
    #[path = "control_net_tests.rs"]
    mod tests;
}
mod coverage_tests;
#[path = "."]
pub(crate) mod delete {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::delete::*;
    #[path = "delete_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod dogbone {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::dogbone::*;
    #[path = "dogbone_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing::*;
    #[path = "drawing_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_balloon {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_balloon::*;
    #[path = "drawing_balloon_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_centre_mark {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_centre_mark::*;
    #[path = "drawing_centre_mark_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_check {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_check::*;
    #[path = "drawing_check_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_model_dimensions {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_model_dimensions::*;
    #[path = "drawing_model_dimensions_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_revision {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_revision::*;
    #[path = "drawing_revision_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_sheet {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_sheet::*;
    #[path = "drawing_sheet_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_table {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_table::*;
    #[path = "drawing_table_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod drawing_view {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::drawing_view::*;
    #[path = "drawing_view_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod face_edits {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::face_edits::*;
    #[path = "face_edits_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod fastener_rationalize {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::fastener_rationalize::*;
    #[path = "fastener_rationalize_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod features_more {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::features_more::*;
    #[path = "features_more_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod file {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::file::*;
    #[path = "file_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod file_library {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::file_library::*;
    #[path = "file_library_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod file_locks {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::file_locks::*;
    #[path = "file_locks_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod frame {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::frame::*;
    #[path = "frame_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod frame_plate {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::frame_plate::*;
    #[path = "frame_plate_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod hole_callout {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::hole_callout::*;
    #[path = "hole_callout_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod insert_mesh {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::insert_mesh::*;
    #[path = "insert_mesh_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod interference {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::interference::*;
    #[path = "interference_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod joint_sweep {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::joint_sweep::*;
    #[path = "joint_sweep_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod joints {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::joints::*;
    #[path = "joints_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod libraries {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::libraries::*;
    #[path = "libraries_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod machinability {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::machinability::*;
    #[path = "machinability_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod mass_properties {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::mass_properties::*;
    #[path = "mass_properties_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod material_properties {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::material_properties::*;
    #[path = "material_properties_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod materials {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::materials::*;
    #[path = "materials_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod mesh {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::mesh::*;
    #[path = "mesh_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod metadata {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::metadata::*;
    #[path = "metadata_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_analysis {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_analysis::*;
    #[path = "motion_analysis_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_end_stops {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_end_stops::*;
    #[path = "motion_end_stops_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_load_case {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_load_case::*;
    #[path = "motion_load_case_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_motor_check {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_motor_check::*;
    #[path = "motion_motor_check_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_play {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_play::*;
    #[path = "motion_play_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_simulate {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_simulate::*;
    #[path = "motion_simulate_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod motion_trace {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::motion_trace::*;
    #[path = "motion_trace_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod new_design {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::new_design::*;
    #[path = "new_design_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod parameter_sweep {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::parameter_sweep::*;
    #[path = "parameter_sweep_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod parameters {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::parameters::*;
    #[path = "parameters_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod parts {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::parts::*;
    #[path = "parts_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod plastic {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::plastic::*;
    #[path = "plastic_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod point_cloud {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::point_cloud::*;
    #[path = "point_cloud_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_bindings {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_bindings::*;
    #[path = "render_bindings_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_camera {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_camera::*;
    #[path = "render_camera_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_hdr {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_hdr::*;
    #[path = "render_hdr_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_info {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_info::*;
    #[path = "render_info_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_jobs {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_jobs::*;
    #[path = "render_jobs_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_library {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_library::*;
    #[path = "render_library_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_presets {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_presets::*;
    #[path = "render_presets_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_shots {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_shots::*;
    #[path = "render_shots_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_stage {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_stage::*;
    #[path = "render_stage_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod render_ui {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::render_ui::*;
    #[path = "render_ui_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod route_check {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::route_check::*;
    #[path = "route_check_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod routes {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::routes::*;
    #[path = "routes_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod save {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::save::*;
    #[path = "save_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod select {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::select::*;
    #[path = "select_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod selection {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::selection::*;
    #[path = "selection_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod settings {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::settings::*;
    #[path = "settings_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod shaft_spline {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::shaft_spline::*;
    #[path = "shaft_spline_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod silhouette {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::silhouette::*;
    #[path = "silhouette_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch::*;
    #[path = "sketch_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_3d {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_3d::*;
    #[path = "sketch_3d_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_clipboard {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_clipboard::*;
    #[path = "sketch_clipboard_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_constraints {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_constraints::*;
    #[path = "sketch_constraints_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_dimension {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_dimension::*;
    #[path = "sketch_dimension_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_dimensioned {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_dimensioned::*;
    #[path = "sketch_dimensioned_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_divide {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_divide::*;
    #[path = "sketch_divide_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_ends {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_ends::*;
    #[path = "sketch_ends_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_equation {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_equation::*;
    #[path = "sketch_equation_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_group {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_group::*;
    #[path = "sketch_group_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_inspect {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_inspect::*;
    #[path = "sketch_inspect_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_links {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_links::*;
    #[path = "sketch_links_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_modify {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_modify::*;
    #[path = "sketch_modify_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_project {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_project::*;
    #[path = "sketch_project_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_shapes {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_shapes::*;
    #[path = "sketch_shapes_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod split {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::split::*;
    #[path = "split_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface::*;
    #[path = "surface_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_analysis {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_analysis::*;
    #[path = "surface_analysis_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_blend {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_blend::*;
    #[path = "surface_blend_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_boundary {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_boundary::*;
    #[path = "surface_boundary_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_match {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_match::*;
    #[path = "surface_match_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_midsurface {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_midsurface::*;
    #[path = "surface_midsurface_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_profile {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_profile::*;
    #[path = "surface_profile_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_ruled {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_ruled::*;
    #[path = "surface_ruled_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod surface_tspline {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::surface_tspline::*;
    #[path = "surface_tspline_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sweep_clearance {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sweep_clearance::*;
    #[path = "sweep_clearance_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tab_slot {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::tab_slot::*;
    #[path = "tab_slot_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tab_views {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::tab_views::*;
    #[path = "tab_views_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod timeline_clipboard {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::timeline_clipboard::*;
    #[path = "timeline_clipboard_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tolerance_simulation {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::tolerance_simulation::*;
    #[path = "tolerance_simulation_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tolerance_stack {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::tolerance_stack::*;
    #[path = "tolerance_stack_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod tolerance_study {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::tolerance_study::*;
    #[path = "tolerance_study_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod undercuts {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::undercuts::*;
    #[path = "undercuts_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod view_navigation {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::view_navigation::*;
    #[path = "view_navigation_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod view_pick {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::view_pick::*;
    #[path = "view_pick_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod where_used {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::where_used::*;
    #[path = "where_used_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod component_link {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::component_link::*;
    #[path = "component_link_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod hole {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::hole::*;
    #[path = "hole_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod save_mesh {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::save_mesh::*;
    #[path = "save_mesh_tests.rs"]
    mod tests;
}
#[path = "."]
pub(crate) mod sketch_import {
    #[allow(unused_imports)]
    pub use solidcraft_engine::schema::sketch_import::*;
    #[path = "sketch_import_tests.rs"]
    mod tests;
}
/// [`solidcraft_engine::schema::issues`], with every command family installed first (it looks the
/// command up, and a test that checks parameters before making a session would see the lookup panic).
#[allow(dead_code)]
pub(crate) fn issues(id: &str, params: &serde_json::Value) -> Vec<Issue> {
    solidcraft_engine_app::install();
    solidcraft_engine::schema::issues(id, params)
}

/// A new session for the shared helpers (test_helpers.rs), with every command family installed.
fn new_session() -> solidcraft_engine::Session {
    crate::session()
}

/// The helpers the schema tests share, at the path the tests in src/ use them by.
#[path = "../../../src/schema/test_helpers.rs"]
pub(crate) mod tests;
