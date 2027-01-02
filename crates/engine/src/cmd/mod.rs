//! The command registry. Ids are SolidCraft's own dotted ids (`solid.extrude`,
//! `sketch.rectangle.two_point`); the toolbar placement (`tab`, `panel`) follows the familiar
//! Design workspace layout.

/// The params-doc note of every command that adds sketch geometry (see `sketch::created`).
macro_rules! created_doc {
    () => {
        ". Returns created: {points, curves, constraints, dimensions}: the ids of what it added (stable and never reused: usable right away in sketch.dimension, sketch.constraint.*, sketch.delete…)"
    };
}

/// The params-doc note of a sketch tool that takes `sketch` (see `CommandSpec::allowed_for`).
macro_rules! sketch_target_doc {
    () => {
        "; sketch?: id or name (the sketch to work in; with it the command works with no sketch open; default: the sketch being edited). A snap (\"mid:<line>\", \"on:<curve>:x,y\", \"x:<a>+<b>:x,y\", a model vertex or edge) is taken only in the sketch being edited, so give [x,y] in another sketch. While a drawing's sheet sketch is edited, `sketch` may only be that sketch's exact id. `enabled` in engine.commands describes the window's state: it is false while no sketch is open, and a call that names `sketch` still works"
    };
}

/// The params-doc note of the options every feature command shares (`FeatureCommon`, read by
/// `features::add_feature`). `participants` is left out on purpose: the engine writes it itself
/// when a feature is redefined.
///
/// - `feature_common_doc!()`: `name`, `body_name` and `body_names`.
/// - `feature_common_doc!(all_bodies_touched)`: those, and `all_bodies_touched`, for a command
///   whose contract takes it.
/// - `feature_common_doc!(body_names)`: `body_names` alone, for a note that describes `name` and
///   `body_name` in its own words because the command uses them differently.
macro_rules! feature_common_doc {
    () => {
        concat!(
            "; name?: string (the feature's name in the timeline; default: a numbered name such as Fillet1); ",
            "body_name?: string (the new body's name: the first of body_names)",
            feature_common_doc!(body_names)
        )
    };
    (all_bodies_touched) => {
        concat!(
            feature_common_doc!(),
            "; all_bodies_touched?: bool (the window's All. True with no targets: a Join, Cut or Intersect takes no default of the command's own, such as the body a profile's face is on or only the shown bodies, and changes every body it touches at each rebuild, hidden or not; a command with no such default works as without it)"
        )
    };
    (body_names) => {
        "; body_names?: [string] or one string (the new bodies' names, in the order the feature makes them, after body_name when that is given too; an empty entry keeps the default name; a name another body already has stays with that body, and the new body takes a default name; with the history rolled back, a name a later feature's body has is numbered: `B (2)`; bodies past the last name take numbered names, for most features after the first name: `Rib`, `Rib (2)`, `Rib (3)`…; with keep_removed, the names go to the bodies of the removed material; a feature that makes no new body ignores them). A body name has at most 128 characters and no control character (a line break, a tab)"
    };
}

/// A command that is designed and registered (id, toolbar place, icon, params doc) but not built
/// yet. It is disabled with the reason, so the toolbar greys it and says why, and its `run`
/// refuses too, however it is reached. `$issue` is the GitHub issue that tracks building it.
macro_rules! planned {
    ($id:literal, $label:literal, $issue:literal) => {
        CommandSpec::new($id, $label, |_, _| Err(crate::EngineError::Other(concat!("not supported yet: ", $label, " (issue #", $issue, ")").into())))
            .enabled(|_| Err(concat!("not supported yet (issue #", $issue, ")").into()))
            .planned($issue)
    };
}

pub mod also_export;
pub(crate) mod annotation;
mod annotation_audit;
pub(crate) mod annotation_check;
pub(crate) mod annotation_coverage;
pub(crate) mod annotation_mode;
pub(crate) mod annotation_query;
pub(crate) mod annotation_rebind;
mod annotation_review;
pub(crate) mod annotation_rules;
mod annotation_sketch;
mod annotation_zone;
mod annotation_zone_check;
pub(crate) mod assemble_mode;
pub mod assembly_stability;
mod bend_notes;
mod board_import;
mod board_layers;
mod bom;
pub(crate) mod browser;
pub use browser::bodies_hidden_in;
pub use browser::camera_of as named_view_camera;
mod cell_grid;
mod check_body;
mod clash_review;
pub(crate) mod clearance;
mod clipboard;
mod clipboard_foreign;
mod compare;
mod compare_picture;
#[cfg(test)]
mod compare_picture_tests;
mod component;
pub(crate) use clipboard_foreign::length_with_unit;
pub(crate) use component::inertia_about::{AboutForm, about_form};
pub use component::matrix::axis_angle as placement_axis_angle;
pub(crate) use component::mirror::{MirrorAs, follow as follow_mirrors, mirror_as_form, mirror_symmetry_form};
pub(crate) use selection::{follow_picks, shape_picks};
pub(crate) mod component_clone;
mod component_clone_assembly;
mod component_select;
mod construct;
mod construct_auto;
mod control_net;
pub(crate) mod delete;
mod design_notes;
pub(crate) mod diagnostics;
mod dogbone;
mod drag_scope;
mod drawing;
pub(crate) use drawing::resolve_view_label;
mod drawing_auto_mark;
mod drawing_balloon;
mod drawing_break;
mod drawing_centre_circle;
mod drawing_centre_line;
mod drawing_centre_mark;
mod drawing_check;
mod drawing_compare;
mod drawing_dimension;
pub(crate) mod drawing_export;
pub mod drawing_file;
mod drawing_fill;
pub(crate) mod drawing_gdt;
mod drawing_hardware_callout;
mod drawing_image;
mod drawing_manual_weld;
mod drawing_model_dimensions;
mod drawing_note;
mod drawing_object;
mod drawing_revision;
mod drawing_scene;
mod drawing_sheet;
mod drawing_sketch;
mod drawing_symbol;
mod drawing_table;
mod drawing_template_import;
mod drawing_ui;
mod drawing_view;
mod edge_profile;
mod edge_rail;
mod edit;
pub use edit::convert_blend_refusal;
pub use mesh::SECTION_STACK_END;
mod edit_face;
mod envelopes;
mod export_curves;
pub(crate) mod export_guard;
mod export_parts;
mod export_stamp;
mod extrude_component;
mod face;
mod face_dxf;
mod fastener_rationalize;
mod features;
pub(crate) use edge_rail::{centerline_of_edges, edges_as_curves};
pub(crate) use features::with_welded;
mod features_more;
mod help_text;
mod hole_stacks;
mod holes;
mod join_pieces;
mod living_hinge;
mod loft_handles;
pub(crate) mod managed_config;
mod tab_slot;
mod terminals;
mod thicken_faces;
pub(crate) use thicken_faces::{MAX_FACES, face_picks};
mod thread_engagement;
pub use annotation::PlaneNow;
pub use annotation::plane_now as annotation_plane_now;
pub use annotation::view_plane as annotation_view_plane;
pub use annotation_rules::annotation_shape_mismatch;
pub(crate) use bom::SAME_AS_COMPONENT;
pub(crate) use bom::occurrence_bom_type;
pub(crate) use bom::record_item_numbers;
pub(crate) use browser::find_kinds;
pub(crate) use browser::find_text;
pub use canvas_sketch::PreparedTrace;
pub use canvas_sketch::TracePlacement;
pub(crate) use compare::{caller_cancelled, within_time};
pub(crate) use component::follow_expressed_moves;
pub(crate) use component::path_ids;
pub(crate) use component::refuse_filled_virtual;
pub(crate) use config::{Failures, put_row};
pub(crate) use construct::GeoForm;
pub(crate) use construct::GeoFormError;
pub(crate) use construct::REF as GEO_REF_FORMS;
pub(crate) use construct::SKETCH_PART;
pub(crate) use construct::SketchPart;
pub(crate) use construct::geo_form;
pub(crate) use construct::is_model_axis;
pub(crate) use construct::is_sketch_curve_ref;
pub(crate) use construct::picked_axis_in;
pub use construct::picked_axis_refs;
pub(crate) use construct::picked_plane_in;
pub use construct::picked_plane_refs;
pub(crate) use construct::picked_point_in;
pub use construct::picked_point_refs;
pub use construct::point_has_other_side;
pub(crate) use construct::scan_point_form;
pub(crate) use construct::stored_axis_key;
pub use construct_auto::construct_method;
pub use construct_auto::construct_methods;
pub use construct_auto::is_construct_tool;
pub use control_net::NetOverlay;
pub use design_link::LinkProblem;
pub use design_link::LinkState;
pub use design_link::component_link_open_warning;
pub use drawing_dimension::DimensionDrag;
pub use drawing_dimension::Outline as DrawingOutline;
pub use drawing_dimension::ends_to_measure as drawing_ends_to_measure;
pub use drawing_dimension::followed_tolerance as drawing_followed_tolerance;
pub use drawing_dimension::picked_extreme as drawing_picked_extreme;
pub use drawing_dimension::picked_face_across as drawing_picked_face_across;
pub use drawing_dimension::picked_outline as drawing_picked_outline;
pub use drawing_dimension::preview_scene as drawing_dimension_preview;
pub use drawing_dimension::preview_snaps as drawing_dimension_preview_snaps;
pub use drawing_dimension::traced_edge as drawing_traced_edge;
pub(crate) use drawing_note::alone_on_view as note_alone_on_view;
pub(crate) use drawing_sketch::refuse_outside_drawing;
pub use drawing_table::new_size as drawing_table_new_size;
pub use drawing_ui::{icon as drawing_icon, pending_icon as drawing_pending_icon};
pub(crate) use edit::{built_to, pick_mode};
pub(crate) use face::FaceRefForm;
pub(crate) use face::face_ref_form;
pub(crate) use face::transform_face_owner;
pub(crate) use features::EdgeRefForm;
pub use features::HEAD_GAP_MM;
pub(crate) use features::MAX_LOFT_CONNECTORS;
pub use features::MirrorContact;
pub(crate) use features::PLANE_FORMS;
pub(crate) use features::ShownScope;
pub(crate) use features::active_ancestor_frame;
pub(crate) use features::and_list;
pub(crate) use features::append_reply_warning;
pub use features::auto_operation;
#[cfg(test)]
pub(crate) use features::auto_operation_point_tests;
pub(crate) use features::axis_dir_form;
pub(crate) use features::axis_expr_form;
pub(crate) use features::axis_line_object;
pub(crate) use features::axis_param;
pub(crate) use features::carry_looks_to_late_pieces;
pub use features::clearance_diameter;
pub use features::clearance_sizes;
pub(crate) use features::copy_pairs_for;
pub(crate) use features::copy_sources_of;
pub(crate) use features::edge_ref_form;
pub(crate) use features::explicit_plane;
pub use features::extrude_reach;
pub(crate) use features::feature_sketch;
pub use features::feature_to_object_target;
pub(crate) use features::find_sketch;
pub use features::head_counterbore;
pub use features::head_countersink;
pub use features::joinable_body;
pub(crate) use features::loft_centerline_curves;
pub(crate) use features::loft_connectors_form;
pub(crate) use features::loft_face_form;
pub(crate) use features::loft_handles;
pub(crate) use features::loft_handles_of;
pub(crate) use features::loft_leave_form;
pub(crate) use features::loft_sections_form;
pub(crate) use features::loft_tip_form;
pub(crate) use features::mixed_picks as mixed_profile_picks;
pub(crate) use features::move_matrix_params;
pub(crate) use features::plane_name_problem;
pub(crate) use features::profiles as feature_profiles;
pub use features::root_placements;
pub use features::shown_scope;
pub use features::shown_scope_for;
pub use features::sketch_hole_points;
pub use features::sketch_join_target;
pub(crate) use features::sketch_key;
pub(crate) use features::sketch_profiles as feature_sketch_profiles;
#[doc(hidden)]
pub use features::sweep_orientation;
pub(crate) use features::take_plastic_rule;
pub(crate) use features::transform_face_motion;
pub(crate) use features::{rail_curves_form, rail_fit_form};
pub(crate) use features_more::MAX_SKETCH_ID;
pub(crate) use features_more::SNAP_KINDS;
pub(crate) use features_more::SidePoint;
pub(crate) use features_more::SketchFrameId;
pub(crate) use features_more::axes_mask;
pub(crate) use features_more::coil_placed_edge;
pub use features_more::coil_sizing_holds;
pub(crate) use features_more::side_point;
pub(crate) use features_more::sketch_frame_id;
pub(crate) use file::GEOMETRY_MESSAGE;
pub(crate) use file::NAMES_MESSAGE;
pub(crate) use file::READER_MESSAGE;
pub(crate) use file::UP_MESSAGE;
pub(crate) use file::import::realign_imports;
pub(crate) use file::mesh_crease_angle;
pub(crate) use file::names_form;
pub use file::open_steps::OpenSteps;
pub(crate) use file::refuse_step_placement;
pub use file::runs_plugin_exporter;
pub use file::staged_step_body_index;
pub use file::threads::cosmetic_thread_count;
pub use file::threads::{ThreadNote, ThreadReason, thread_note, thread_warnings};
pub(crate) use file::up_form;
pub(crate) use file::usable_path;
pub use file::use_import_cache_dir;
pub use file::{becomes_a_new_design, runs_plugin_importer};
pub use file::{use_step_import_store, wait_for_kept_designs};
pub use frame::member_section_view;
pub use frame_end_plate::{MemberEndFace, end_plate_refusal, end_plate_refusals, member_end_faces};
pub use frame_gusset::gusset_largest_sizes;
pub use frame_rotate_member::{lines_to_touch, member_touching};
pub use gears::gear_diameters;
#[doc(hidden)]
pub use inspect::color_param;
pub use join_pieces::Addition;
pub use join_pieces::addition;
pub use joints::FRAME_BUDGET;
pub use joints::MAX_REACH_JOINTS;
pub use joints::automatic_joint_name;
pub use joints::automatic_joint_suffix;
pub use joints::drive_preview;
pub use joints::joint_name_for_kind;
pub use joints::kept_by_expressions;
pub use joints::posed_joints;
pub use joints::reach_from;
pub use joints::reach_preview;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use motion::drives_solved;
pub(crate) use open_on_kernel::opened_from_text;
pub use parameters::{completion_catalog, completion_rank, completion_word, is_taper_dimension, parameter_completions};
pub use parts::{part_diameter_mm, part_length_label};
pub use section::BOX_SPACE_MM;
pub use section::box_around;
pub use section::box_holds_a_part;
pub use section::saved_section_box;
pub use shaft_spline::SplineArc;
pub use shaft_spline::SplineCircle;
pub use shaft_spline::SplineMaster;
pub use shaft_spline::SplineOutline;
pub use shaft_spline::SplinePart;
pub use shaft_spline::SplinePreview;
pub use shaft_spline::SplineRefusal;
pub use shaft_spline::shaft_spline_preview;
pub use sheet::body_paths as flat_pattern_files;
pub use sketch::dimension_roles;
pub(crate) use sketch::face::face_pick_form;
pub(crate) use sketch::{finish_model_edit, qualify_selected_sketch_points};
pub use sketch_3d::extend_wire_preview;
pub use sketch_3d::trim_wire_piece;
pub use sketch_construction::ConstructionLine;
pub use sketch_construction::construction_line_choice;
pub use sketch_construction::construction_line_mode;
pub use sketch_construction::construction_line_solutions;
pub use sketch_construction::construction_line_takes_bounds;
pub use sketch_construction::construction_line_takes_length;
pub use sketch_construction::construction_segment;
pub use sketch_create::arc_start_toward;
pub use sketch_create::tangent_arc_preview;
pub use sketch_create::tangent_arc_starts_at;
pub use sketch_extend_freeform::{extend_conic_preview, extend_spline_preview};
pub(crate) use sketch_group::close_unedited;
pub use sketch_import::drawing_import_command;
pub use sketch_modify::BREAK_NEEDS_A_PLACE;
pub use sketch_modify::BREAK_NEEDS_TWO_PLACES;
pub use sketch_modify::BREAK_OR_POINTS;
pub use sketch_modify::TrimHover;
pub use sketch_modify::break_shared_end;
pub use sketch_modify::extend_arc_preview;
pub use sketch_modify::extend_end_at;
pub use sketch_modify::extend_preview;
pub use sketch_modify::offset_leaves_out;
pub use sketch_modify::trim_hover;
pub use sketch_modify::trim_piece;
pub use view_dxf::sketch::exportable as view_dxf_exportable;
#[doc(hidden)]
pub use view_navigation::camera_form;
pub use view_navigation::standard_view;
mod component_link;
pub(crate) use component_link::LinkedRead;
pub(crate) use component_link::kept_changed;
pub use component_link::resolve_design_links;
pub use design_link::resolve as resolve_design_link_path;
pub(crate) mod config;
mod design_link;
mod documents;
mod file;
pub use file::check_export_path;
#[cfg(test)]
pub(crate) use file::split_step::{test_fail_after_saves, test_fail_clear};
pub use file::{save_all_failure, save_all_skip_reason};
mod file_library;
pub(crate) use file_library::uses_file as file_library_uses_file;
mod file_locks;
mod forms_prototype;
pub mod frame;
mod frame_end_cap;
mod frame_end_plate;
mod frame_gusset;
mod frame_joint_plate;
pub mod frame_profile_file;
mod frame_rotate_member;
mod free_occurrences;
mod gear_profile;
mod gears;
mod generator;
mod hole_callout;
pub(crate) mod inspect;
mod intended_contacts;
pub(crate) mod interference;
pub(crate) mod joint_settings;
pub(crate) mod joints;
pub mod kept_body;
mod libraries;
mod library_copy;
mod limit_warnings;
mod machinability;
mod markups;
pub use markups::marked_body;
pub mod mass_properties;
mod material_properties;
mod materials;
mod measure_exact;
mod measure_loop;
mod measure_moments;
pub(crate) mod measure_sel;
pub(crate) mod measure_shape;
mod measured_body;
pub(crate) mod measurements;
pub(crate) mod mesh;
pub(crate) use mesh::nearest_facet;
pub(crate) mod cap_names;
mod metadata;
pub mod mode;
mod model_select;
mod model_selection;
pub(crate) mod motion;
mod motion_simulate;
pub mod motion_warm;
pub(crate) mod named_picks;
mod named_selection;
mod net_edits;
mod notes;
pub(crate) mod old_sections;
#[cfg(test)]
mod open_kept_tests;
mod open_on_kernel;
pub(crate) mod open_saved_model;
#[cfg(test)]
mod open_saved_model_pass_tests;
mod parting_draft;
mod parts;
pub mod pick_history;
pub(crate) mod piece_axes;
pub(crate) mod piece_names;
mod round_names;
pub use piece_names::{KEPT_AS_ONE, STEPS_TO_CHECK};
mod plugin;
#[cfg(test)]
pub(crate) use plugin::shared_corners as plugin_shared_corners;
mod plugin_storage;
mod point_cloud;
mod point_cloud_deviation;
mod pulleys;
#[cfg(test)]
mod pulleys_tests;
pub mod scale_size;
pub(crate) mod scan_align;
mod scan_mesh;
mod script;
mod section;
mod section_curves;
mod selection;
pub mod settings;
mod shaft_spline;
pub use clipboard::CopiedFeatures;
pub(crate) use clipboard::component_path_form;
pub(crate) use clipboard::copy_keys;
pub(crate) use clipboard::{CopiedProfile, MadeIn};
pub(crate) use component::base_transform;
pub(crate) use component::matrix::rigid as rigid_matrix;
pub(crate) use component::matrix::tolerance as matrix_tolerance;
pub(crate) use component::matrix::with_exprs as matrix_with_exprs;
pub(crate) use component::move_vector;
pub(crate) use measure_sel::measure_selections;
pub(crate) use measure_sel::{face_surface_of, shape_of};
pub(crate) use measure_shape::Shape;
pub use measurements::NotKept;
pub(crate) use point_cloud::filters as point_cloud_filters;
pub(crate) use script::recorded_step_params;
pub(crate) use script::step_params;
mod package_flatten;
mod panels;
mod parameter_sweep;
mod parameters;
mod plastic;
mod print_face;
mod remove_history;
mod render;
pub(crate) use render::PreparedCapture;
pub(crate) use render::prepare_capture_with_metadata;
pub(crate) use render::read_render_request;
pub(crate) use render::render_cancel_params;
pub(crate) use render::render_form_refusal;
pub(crate) use render::render_saved_job_refusal;
pub(crate) use render::render_started;
pub(crate) use render_ui::{BatchTarget, batch_count, batch_inputs, saved_batch_rows};
mod render_ui;
#[cfg(test)]
mod save_refresh_tests;
#[cfg(test)]
mod script_tests;
mod sheet;
pub(crate) use sheet::DxfCurves;
pub(crate) use sheet::DxfText;
pub(crate) use sheet::DxfUnits;
pub(crate) use sheet::FlangeType;
pub(crate) use sheet::ThenStep;
pub(crate) use sheet::bend_table_format;
pub(crate) use sheet::dxf_curves;
pub(crate) use sheet::dxf_layers;
pub(crate) use sheet::dxf_note_height;
pub(crate) use sheet::dxf_text;
pub(crate) use sheet::dxf_units;
pub(crate) use sheet::flange_edge;
pub(crate) use sheet::flange_edge_list;
pub(crate) use sheet::flange_position;
pub(crate) use sheet::flange_type;
pub(crate) use sheet::flat_hardware;
pub(crate) use sheet::flat_perforation;
pub(crate) use sheet::flat_reply;
#[cfg(test)]
pub(crate) use sheet::flats_worked_out;
pub(crate) use sheet::fold_points;
pub(crate) use sheet::fold_position;
pub(crate) use sheet::fold_stays;
pub(crate) use sheet::jog_measure;
pub(crate) use sheet::jog_position;
pub(crate) use sheet::material_side;
pub(crate) use sheet::perforation_cut;
pub(crate) use sheet::perforation_pattern;
pub(crate) use sheet::sheet_points;
pub(crate) use sheet::sheet_rule_name;
pub(crate) use sheet::then_list;
mod silhouette;
mod sketch;
pub(crate) use sketch::CORNER_MUST;
pub(crate) use sketch::PLANE_REF_FORMS;
pub use sketch::SNAP_PREFIXES;
pub use sketch::TANGENT_TWO_LINES;
pub(crate) use sketch::author_path_for_rebind;
pub(crate) use sketch::conflict_probe;
pub(crate) use sketch::created as sketch_created;
pub(crate) use sketch::custom_plane_form;
pub(crate) use sketch::dimensions_holding;
pub(crate) use sketch::held_in_conflict;
pub(crate) use sketch::is_snap;
pub(crate) use sketch::point_arg_form;
pub(crate) use sketch::{collapse_reason, round_too_large};
mod canvas_sketch;
mod canvas_svg;
mod sketch_3d;
mod sketch_canvas;
pub mod sketch_clipboard;
mod sketch_constraints;
mod sketch_construction;
mod sketch_corner_freeform;
mod sketch_create;
mod sketch_cut_notes;
mod sketch_group;
mod sketch_helix;
pub(crate) use sketch_create::MAX_TEXT_EDITS;
#[doc(hidden)]
pub use sketch_create::{AT_MUST, WIDTH_MUST};
mod sketch_divide;
mod sketch_ends;
mod sketch_equation;
mod sketch_extend_freeform;
mod sketch_freeform;
mod sketch_import;
mod sketch_inspect;
mod sketch_links;
mod sketch_merge_lines;
mod sketch_modify;
mod sketch_pierce;
mod sketch_project;
pub(crate) use sketch_project::MAX_PROJECTED_ENTITIES;
pub(crate) use sketch_project::RefForm;
pub use sketch_project::dimension_operands;
pub(crate) use sketch_project::model_ref;
pub(crate) use sketch_project::ref_form;
mod sketch_rational;
mod sketch_rebuild;
pub mod sketch_selection;
mod sketch_store;
/// What the command family crates (crates/engine-*) use from this module's private ones. Not
/// API: it grows and shrinks as families move.
#[doc(hidden)]
pub mod family_support {
    pub use super::sketch::edit as sketch_edit;
    pub use super::sketch_store::{active as active_sketch, read as read_sketch};
}
mod socket_reach;
mod solid_sweep;
mod split_files;
pub(crate) mod split_picks;
pub mod state;
pub(crate) mod step_material;
mod surface;
mod surface_analysis;
pub use surface_analysis::ThicknessJob;
pub use surface_tspline::{
    feature_after as tspline_feature_after, made_after as tspline_made_after, net as tspline_net, weight_range as tspline_weight_range,
    whole as tspline_whole,
};
pub use weld_on::outline::{
    WeldPartAsked, WeldPartDim, WeldPartGhost, WeldPartGhosts, WeldPartInk, WeldPartOutline, WeldPartTop, weld_part_ghosts, weld_part_outline,
};
pub use weld_on::place_sketch::weld_part_step;
pub use weld_on::weld_part_dimension_keys;
mod surface_boundary;
mod surface_match;
mod surface_mirror;
mod surface_morph;
mod surface_offset_curve;
mod surface_tspline;
mod sweep_clearance;
mod tab_layouts;
mod tab_views;
pub(crate) mod threads;
mod tolerance_simulation;
mod tolerance_stack;
mod tolerance_study;
mod undercuts;
mod varying_size;
mod vertex_chamfer;
mod view_dxf;
mod view_navigation;
mod view_pick;
pub(crate) mod weld;
pub(crate) mod weld_along;
mod weld_check;
mod weld_cover;
mod weld_export;
mod weld_import;
mod weld_library;
mod weld_limits;
pub(crate) mod weld_on;
pub mod weld_papers;
mod weld_procedure;
mod where_used;

use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

use crate::schema::edit::FailingFeature;
use crate::schema::parameters::WarnedFeature;
use crate::{Result, Session};

/// Record only features that actually built, so skipped features and existing errors stay out of edit replies.
pub(crate) fn working_features(s: &Session) -> BTreeSet<u64> {
    s.model.results.iter().filter(|r| !r.skipped && r.error.is_none()).map(|r| r.id).collect()
}

pub(crate) fn newly_failing_features(s: &Session, worked: &BTreeSet<u64>) -> Vec<FailingFeature> {
    failing_where(s, |id| worked.contains(&id))
}

/// The features that fail now, for [`failing_except`]. What the last evaluation found; nothing is evaluated.
pub(crate) fn failed_features(s: &Session) -> BTreeSet<u64> {
    s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect()
}

/// [`failed_features`] before Undo or Redo. While a sketch is open for an edit the features after it are not
/// built, nor are they after another edit or its closed view finished it, until the next evaluation: one of
/// them that failed when the sketch was opened counts as failed. One that was after the marker then does not.
/// Any other design not evaluated yet is compared with the last one that was.
pub(crate) fn failed_before_history_step(s: &Session) -> BTreeSet<u64> {
    let mut failed = failed_features(s);
    let open = s.sketch_entry.as_ref().filter(|entry| s.active_sketch == Some(entry.sketch) && entry.restore_marker.is_some());
    let finished = s.sketch_finish_pending.then_some(&s.sketch_finish_failed);
    if let Some(older) = open.map(|entry| &entry.failed_features).or(finished) {
        let waiting = |id: u64| s.doc.feature(id).is_some_and(|f| !f.suppressed);
        let results = s.model.results.iter().filter(|r| r.skipped && waiting(r.id));
        failed.extend(results.map(|r| r.id).filter(|id| older.contains(id)));
    }
    failed
}

/// The features that fail now, `failed` left out: those that failed before a step of the history or a move of
/// its marker. One that was not built then, as it was after the marker or not there, is named (#30933).
pub(crate) fn failing_except(s: &Session, failed: &BTreeSet<u64>) -> Vec<FailingFeature> {
    failing_where(s, |id| !failed.contains(&id))
}

fn failing_where(s: &Session, named: impl Fn(u64) -> bool) -> Vec<FailingFeature> {
    let failing = s.model.results.iter().filter(|r| named(r.id));
    failing.filter_map(|r| Some(FailingFeature { feature: r.name.clone(), error: r.error.clone()? })).collect()
}

/// Add to the `warnings` of a command's reply the features whose warning is not the one they had
/// `before` the command ([`WarnedFeature::before`]), after the texts it may hold already. A
/// feature that is not built now (suppressed, or after the history marker) is left out: that it
/// has no warning says nothing about it.
pub(crate) fn add_changed_warnings(reply: &mut Value, s: &Session, mut before: HashMap<u64, Option<String>>) {
    for r in s.model.results.iter().filter(|r| r.skipped) {
        before.remove(&r.id);
    }
    let changed = WarnedFeature::changed(&before, &s.model.results);
    let Some(out) = reply.as_object_mut().filter(|_| !changed.is_empty()) else { return };
    if let Some(warnings) = out.entry("warnings").or_insert_with(|| serde_json::json!([])).as_array_mut() {
        warnings.extend(changed.iter().map(|warned| serde_json::json!(warned)));
    }
}

/// The joints (mates and constraints too) the solve cannot apply now, by id: a joint whose face,
/// edge or origin no longer exists. Empty without joints, so a design without them pays nothing.
pub(crate) fn failing_joint_ids(s: &Session) -> BTreeSet<u64> {
    if s.doc.assembly.joints.is_empty() {
        return BTreeSet::new();
    }
    solidcraft_doc::joints::solve(&s.doc, &s.model.state()).errors.into_iter().map(|(id, ..)| id).collect()
}

/// The joints the solve cannot apply now that it could before (`before`: [`failing_joint_ids`] from
/// before the change), with why, as `joint.solve` reports them in `errors`.
pub(crate) fn newly_failing_joints(s: &Session, before: &BTreeSet<u64>) -> Vec<crate::schema::joints::JointProblem> {
    if s.doc.assembly.joints.is_empty() {
        return Vec::new();
    }
    let sol = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
    sol.errors
        .into_iter()
        .filter(|(id, ..)| !before.contains(id))
        .map(|(joint, name, why)| crate::schema::joints::JointProblem::plain(joint, name, why))
        .collect()
}

/// Put in a command's `reply` the joints the solve cannot apply now that it could `before` the
/// command, as `failing_joints`, the field and the words of [`newly_failing_joints`]; nothing when
/// there are none. Read from what the session's own solve after the command found, so it costs no
/// solve of its own; `before` costs one, for the first such command after a design is opened.
pub(crate) fn add_failing_joints(reply: &mut Value, s: &Session, before: &crate::JointIssues) {
    let broken = s.joint_issues().errors.iter().filter(|(id, _)| !before.errors.contains_key(id));
    let failing: Vec<_> = broken
        .filter_map(|(id, why)| {
            let joint = s.doc.assembly.joints.iter().find(|joint| joint.id == *id)?;
            Some(crate::schema::joints::JointProblem::plain(*id, joint.name.clone(), why.clone()))
        })
        .collect();
    if let Some(out) = reply.as_object_mut().filter(|_| !failing.is_empty()) {
        out.insert("failing_joints".into(), serde_json::json!(failing));
    }
}

/// [`newly_failing_features`] with the history rolled back: the features after the marker are
/// not built, so the whole history is checked, as it was (`before_doc`, its model `before`) and as
/// it is now (#3471).
pub(crate) fn newly_failing_in_history(s: &Session, before_doc: &solidcraft_doc::Document, before: &solidcraft_doc::Model) -> Vec<FailingFeature> {
    edit::newly_broken_in_history(before_doc, before, &s.doc, &s.model)
        .into_iter()
        .map(|(feature, error)| FailingFeature { feature, error })
        .collect()
}

pub type Run = fn(&mut Session, &Value) -> Result<Value>;
/// A command's form for one frame of an interactive gesture: its result and the sketch it
/// changed, for [`Session::execute`] to show without evaluating the rest of the model (`None`:
/// evaluate as usual).
pub type LiveRun = fn(&mut Session, &Value) -> Result<(Value, Option<crate::LiveEdit>)>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;
pub type SchemaFn = fn() -> schemars::Schema;
/// The parameters that apply a command to the session's selection, or `None` when the
/// selection is not exactly what it takes.
pub type FromSelection = fn(&Session) -> Option<Value>;

/// The part of the design a command works on (#3890): the model (most commands, with a drawing
/// open or not), the open drawing, or either (files, undo, selection, diagnostics, choosing a
/// drawing).
/// [`CommandSpec::allowed`] checks it before the command's own `enabled`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Model,
    Drawing,
    /// A shared sketch tool: model or the explicitly active sheet sketch.
    Sketch,
    Any,
    /// Either, and what it changes is a step of the part open: a delete of what is selected.
    Open,
}

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Toolbar tab (`SOLID`, `SKETCH`…); empty = not on the toolbar.
    pub tab: &'static str,
    /// Toolbar panel (`CREATE`, `MODIFY`…).
    pub panel: &'static str,
    /// Icon name for the UI (drawn in code).
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
    /// One-line parameter documentation.
    pub params: &'static str,
    pub enabled: Enabled,
    pub run: Run,
    pub undoable: bool,
    /// Reviewed edit entry semantics, independent of undoability or authority.
    pub edit_start: crate::EditStart,
    /// Command authority, independent of undo history. New commands require edit authority.
    pub effect: craft_plugin::Effect,
    /// Only changes what is shown, selected or measured, so its key also works in the view-only
    /// web embed. Off unless the command says so ([`CommandSpec::for_viewing`]).
    pub viewing: bool,
    /// What runs instead of `run` when the command is given `live: true` (a frame of an
    /// interactive gesture, see [`Session::execute`]).
    pub live: Option<LiveRun>,
    /// Reads the evaluated model (the default). A command that reads only the document and the
    /// session's history runs on a model left stale by a live gesture without evaluating it first.
    pub reads_model: bool,
    /// Registered but not built yet (see `planned!`): the GitHub issue number that tracks it.
    pub planned: Option<&'static str>,
    /// The command's typed parameter contract, which carries its input schema; `None` until
    /// the command is converted (see `crate::schema`).
    pub contract: Option<&'static dyn crate::schema::Contract>,
    /// The JSON Schema of a successful result; `None` until described.
    pub output: Option<SchemaFn>,
    /// The parameters the current selection gives the command, when the selection is exactly
    /// what the command takes (see [`CommandSpec::for_selection`]); `None`: no such form.
    pub selection: Option<FromSelection>,
    /// The part of the design it works on: the model unless it says otherwise.
    pub part: Part,
}

impl CommandSpec {
    pub const fn new(id: &'static str, label: &'static str, run: Run) -> Self {
        CommandSpec {
            id,
            label,
            tab: "",
            panel: "",
            icon: "",
            shortcut: None,
            params: "",
            enabled: always,
            run,
            undoable: true,
            edit_start: crate::EditStart::Preserve,
            effect: craft_plugin::Effect::Edit,
            viewing: false,
            live: None,
            reads_model: true,
            planned: None,
            contract: None,
            output: None,
            selection: None,
            part: Part::Model,
        }
    }
    /// This registered operation starts a new edit and commits any open sketch first.
    pub const fn begins_edit(mut self) -> Self {
        self.edit_start = crate::EditStart::Begin;
        self
    }
    /// Mixed setters use an explicit reviewed parameter predicate for edit entry.
    pub const fn begins_edit_when(mut self, predicate: fn(&Value) -> bool) -> Self {
        self.edit_start = crate::EditStart::Conditional(predicate);
        self
    }
    /// Whether this request enters an edit; toolbar/effect metadata never decides this.
    pub fn starts_edit(&self, params: &Value) -> bool {
        self.edit_start.starts(params)
    }
    pub(crate) const fn selection_edit(mut self) -> Self {
        self.edit_start = crate::EditStart::SelectionDelete;
        self
    }

    /// Not built yet; `issue` tracks building it.
    pub const fn planned(mut self, issue: &'static str) -> Self {
        self.planned = Some(issue);
        self
    }
    /// Takes `live: true`, run by `run`.
    pub const fn live(mut self, run: LiveRun) -> Self {
        self.live = Some(run);
        self
    }
    /// Reads only the document (and history), never the evaluated model.
    pub const fn doc_only(mut self) -> Self {
        self.reads_model = false;
        self
    }
    pub const fn at(mut self, tab: &'static str, panel: &'static str) -> Self {
        self.tab = tab;
        self.panel = panel;
        self
    }
    pub const fn icon(mut self, i: &'static str) -> Self {
        self.icon = i;
        self
    }
    pub const fn key(mut self, k: &'static str) -> Self {
        self.shortcut = Some(k);
        self
    }
    /// The command's typed parameter contract (see `crate::schema`).
    pub const fn contract(mut self, c: &'static dyn crate::schema::Contract) -> Self {
        self.contract = Some(c);
        self
    }
    /// The JSON Schema of a successful result.
    pub const fn output(mut self, f: SchemaFn) -> Self {
        self.output = Some(f);
        self
    }
    /// How the command takes the current selection (see [`CommandSpec::for_selection`]).
    pub const fn from_selection(mut self, f: FromSelection) -> Self {
        self.selection = Some(f);
        self
    }
    pub const fn params(mut self, p: &'static str) -> Self {
        self.params = p;
        self
    }
    pub const fn enabled(mut self, e: Enabled) -> Self {
        self.enabled = e;
        self
    }
    /// Explicitly reviewed to leave the design and authoring state unchanged.
    pub const fn read_only(mut self) -> Self {
        self.effect = craft_plugin::Effect::Read;
        self
    }
    /// Only for looking at the design: what is shown or selected, the camera, or a measurement.
    /// Never for a command that changes geometry, handles files or opens Preferences.
    pub const fn for_viewing(mut self) -> Self {
        self.viewing = true;
        self
    }
    pub const fn noundo(mut self) -> Self {
        self.undoable = false;
        self
    }
    /// Works with a drawing open or with none.
    pub const fn any_part(mut self) -> Self {
        self.part = Part::Any;
        self
    }
    /// Works with a drawing open or with none, and its undo step belongs to the part it changes:
    /// the open drawing's for a delete of its objects, else the model's.
    pub const fn open_part(mut self) -> Self {
        self.part = Part::Open;
        self
    }
    /// Works on the open drawing.
    pub const fn in_drawing(mut self) -> Self {
        self.part = Part::Drawing;
        self
    }
    /// Uses the shared sketch tool on its active model or explicit sheet receiver.
    pub const fn in_sketch_part(mut self) -> Self {
        self.part = Part::Sketch;
        self
    }
    /// Whether the command can run in `s` now: on the part open, and enabled. The one check
    /// running a command, running it inside another and listing it make.
    pub fn allowed(&self, s: &Session) -> std::result::Result<(), String> {
        if let Some(entry) = &s.active_sheet_sketch
            && matches!(self.id, "drawing.create" | "drawing.open" | "drawing.close" | "drawing.delete")
            && !(entry.view.is_some() && matches!(self.id, "drawing.open" | "drawing.close"))
        {
            return Err("finish or cancel the sheet sketch before switching drawings".into());
        }
        // Nothing a drawing does holds the model's commands: an open drawing, or a sheet sketch
        // being edited in it, leaves them working, and the views they change wait for the
        // drawing's Update. The model drives the drawing, never the reverse.
        match (self.part, s.open_drawing.is_some()) {
            // A tool of the model's sketch has no sketch to work on while the sheet's is the one
            // being edited (and the model's isn't): it isn't offered on a sheet. That holds no
            // model command: entering a model sketch ends the sheet's (`Session::execute`).
            (Part::Model, true) if s.sheet_sketching() && s.active_sketch.is_none() && std::ptr::fn_addr_eq(self.enabled, in_sketch as Enabled) => {
                Err("not available on a sheet sketch".into())
            }
            (Part::Drawing, false) => Err("open a drawing first (drawing.open, or drawing.create)".into()),
            // A mode open (Assemble) refuses the commands its row blocks (`mode.rs`).
            _ => mode::gate(s, self).and_then(|()| (self.enabled)(s)),
        }
    }
    /// [`CommandSpec::allowed`] for one call: a model sketch tool whose `sketch` parameter names
    /// a sketch works on that sketch with none open, and leaves the editing state as it was
    /// (#25959). Listing the command, with no call, still asks for an open sketch.
    pub fn allowed_for(&self, s: &Session, p: &Value) -> std::result::Result<(), String> {
        let names_sketch = p.get("sketch").is_some_and(|v| !v.is_null());
        if names_sketch
            && self.part != Part::Drawing
            && !s.sheet_sketching()
            && std::ptr::fn_addr_eq(self.enabled, in_sketch as Enabled)
            && self.contract.is_some_and(|c| c.allowed_keys().contains("sketch"))
        {
            return Ok(());
        }
        // Look At on a plane of the section, named in the call, needs nothing selected.
        if self.id == "view.normal_to" && p.get("section").is_some_and(|v| !v.is_null()) {
            return mode::gate(s, self);
        }
        self.allowed(s)
    }
    /// Run inside another command: when it is allowed, its `run` (the caller's command owns the
    /// undo step and the evaluation).
    #[doc(hidden)]
    pub fn run_nested(&self, s: &mut Session, p: &Value) -> Result<Value> {
        s.run_nested_edit(self, p, false)
    }
    /// Rebuild/continue an existing operation without entering another edit mode.
    pub(crate) fn run_nested_continuing(&self, s: &mut Session, p: &Value) -> Result<Value> {
        s.run_nested_edit(self, p, true)
    }
    /// The refusal this command gives when it is not available in this session: none when it
    /// is. It is the engine's own wording (`EngineError::Disabled`), so a caller that only has
    /// the message can tell it from a failure of the command itself.
    pub fn disabled_refusal(&self, s: &Session) -> Option<String> {
        self.allowed(s).err().map(|why| crate::EngineError::Disabled(self.id.to_string(), why).to_string())
    }
    /// The parameters the session's selection gives this command, when it is enabled and the
    /// selection is complete and unambiguous for it; menus offer the command for the selection
    /// only then. A sketch constraint's are complete, so a toolbar start runs it straight away;
    /// a command with a dialog gets what the selection fills in, and its dialog asks for the rest.
    pub fn for_selection(&self, s: &Session) -> Option<Value> {
        let take = self.selection?;
        (self.enabled)(s).ok()?;
        take(s)
    }
    pub fn info(&self, s: &Session) -> CommandInfo {
        let e = self.allowed(s);
        CommandInfo {
            id: self.id,
            label: self.label,
            tab: self.tab,
            panel: self.panel,
            ribbon: crate::ribbon::placements(self.id),
            icon: self.icon,
            shortcut: self.shortcut,
            params: self.params,
            enabled: e.is_ok(),
            state: state::command_state(s, &state::StateOverlay::default(), self.id),
            disabled_reason: e.err(),
            planned: self.planned,
        }
    }
}

#[derive(Clone, Debug, Serialize, schemars::JsonSchema)]
pub struct CommandInfo {
    pub id: &'static str,
    /// The command’s own label, not its ribbon caption.
    pub label: &'static str,
    pub tab: &'static str,
    /// The command’s category, not its ribbon placement.
    pub panel: &'static str,
    /// Default built-in ribbon placements; empty when absent from the ribbon.
    pub ribbon: Vec<crate::ribbon::Placement>,
    pub icon: &'static str,
    pub shortcut: Option<&'static str>,
    pub params: &'static str,
    pub enabled: bool,
    pub state: state::CommandState,
    pub disabled_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planned: Option<&'static str>,
}

pub fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

pub fn in_sketch(s: &Session) -> std::result::Result<(), String> {
    if s.sheet_sketching() || s.active_sketch.is_some() {
        Ok(())
    } else {
        Err("no sketch is being edited (Create Sketch or Edit Sketch first)".into())
    }
}

/// Lifecycle actions address the one active edit even when its owning tile is not focused.
pub fn has_sketch_edit(s: &Session) -> std::result::Result<(), String> {
    if s.active_sketch.is_some() || s.active_sheet_sketch.is_some() { Ok(()) } else { in_sketch(s) }
}

/// The mirror of [`in_sketch`], for a command that acts on bodies and has nothing to offer the
/// geometry under the cursor while a sketch is open.
pub fn not_in_sketch(s: &Session) -> std::result::Result<(), String> {
    if s.active_sketch.is_none() { Ok(()) } else { Err("a sketch is being edited (this works on bodies: Finish Sketch first)".into()) }
}

/// Every command, in toolbar order.
pub fn command_specs() -> Vec<&'static CommandSpec> {
    all_command_specs().to_vec()
}

/// Every command, in toolbar order, gathered once: the window looks commands up by id many
/// times a frame (its buttons, menus and shortcuts), and gathering them from every module each
/// time was most of what a lookup cost.
fn all_command_specs() -> &'static [&'static CommandSpec] {
    static ALL: std::sync::OnceLock<Vec<&'static CommandSpec>> = std::sync::OnceLock::new();
    ALL.get_or_init(gather_command_specs)
}

/// The command families that live in crates of their own (crates/engine-*), as `solidcraft_engine_app::install`
/// hands them over: each family's key and its commands. Set once, before the first lookup.
static FAMILIES: std::sync::OnceLock<Vec<(&'static str, &'static [CommandSpec])>> = std::sync::OnceLock::new();

/// The keys of the families [`gather_command_specs`] reads, in toolbar order. `install` must
/// hand over exactly these.
const FAMILY_KEYS: &[&str] = &["cam"];

/// Hands the engine the commands of the families that live in crates of their own. Call it
/// through `solidcraft_engine_app::install()`, first thing in every program: the engine can't
/// name those crates. Test binaries get the call when they load, from engine-app's `test-support`
/// feature (dev-dependencies only). A second call with the same families does nothing.
///
/// # Panics
///
/// When `families` doesn't name exactly the keys the registry reads, or a second call hands
/// over different commands.
#[doc(hidden)]
pub fn install(families: &[(&'static str, &'static [CommandSpec])]) {
    let mut keys: Vec<&str> = families.iter().map(|(k, _)| *k).collect();
    keys.sort_unstable();
    let mut want = FAMILY_KEYS.to_vec();
    want.sort_unstable();
    assert_eq!(keys, want, "install(): the command families handed over are not the ones the registry reads");
    let installed = FAMILIES.get_or_init(|| families.to_vec());
    let same = installed.len() == families.len() && installed.iter().zip(families).all(|((a, ac), (b, bc))| a == b && std::ptr::eq(*ac, *bc));
    assert!(same, "install(): called again with different commands");
}

/// The commands of family `key`, installed by [`install`].
///
/// # Panics
///
/// When nothing was installed, in every build but this crate's own unit tests (which can't see
/// the family crates, and run without their commands). The panic is deliberate: a program that
/// skipped the install would otherwise run without those commands and nothing would say so.
#[allow(clippy::panic)]
fn family(key: &str) -> &'static [CommandSpec] {
    match FAMILIES.get() {
        Some(families) => families.iter().find(|(k, _)| *k == key).map(|(_, c)| *c).unwrap_or(&[]),
        None if cfg!(test) => &[],
        None => panic!("no command families installed: add `solidcraft_engine_app::install();` as the first line of `main`, or of the test"),
    }
}

fn gather_command_specs() -> Vec<&'static CommandSpec> {
    let mut v: Vec<&'static CommandSpec> = Vec::new();
    v.extend(sketch::COMMANDS.iter());
    v.extend(sketch_create::COMMANDS.iter());
    v.extend(sketch_construction::COMMANDS.iter());
    v.extend(sketch_divide::COMMANDS.iter());
    v.extend(sketch_rebuild::COMMANDS.iter());
    v.extend(sketch_merge_lines::COMMANDS.iter());
    v.extend(sketch_equation::COMMANDS.iter());
    v.extend(sketch_constraints::COMMANDS.iter());
    v.extend(sketch_group::COMMANDS.iter());
    v.extend(sketch_pierce::COMMANDS.iter());
    v.extend(sketch_import::COMMANDS.iter());
    v.extend(sketch_inspect::COMMANDS.iter());
    v.extend(sketch_ends::COMMANDS.iter());
    v.extend(sketch_canvas::COMMANDS.iter());
    v.extend(canvas_sketch::COMMANDS.iter());
    v.extend(point_cloud::COMMANDS.iter());
    v.extend(point_cloud_deviation::COMMANDS.iter());
    v.extend(scan_align::COMMANDS.iter());
    v.extend(scan_mesh::COMMANDS.iter());
    v.extend(sketch_3d::COMMANDS.iter());
    v.extend(sketch_3d::ink::COMMANDS.iter());
    v.extend(surface_analysis::COMMANDS.iter());
    v.extend(surface_boundary::COMMANDS.iter());
    v.extend(surface::COMMANDS.iter());
    v.extend(surface_match::COMMANDS.iter());
    v.extend(surface_morph::COMMANDS.iter());
    v.extend(surface_tspline::COMMANDS.iter());
    v.extend(surface_offset_curve::COMMANDS.iter());
    v.extend(sketch_modify::COMMANDS.iter());
    v.extend(sketch_project::COMMANDS.iter());
    v.extend(sketch_helix::COMMANDS.iter());
    v.extend(sketch_links::COMMANDS.iter());
    v.extend(features::COMMANDS.iter());
    v.extend(dogbone::COMMANDS.iter());
    v.extend(parting_draft::COMMANDS.iter());
    v.extend(vertex_chamfer::COMMANDS.iter());
    v.extend(features_more::COMMANDS.iter());
    v.extend(family("cam"));
    v.extend(cell_grid::COMMANDS.iter());
    v.extend(living_hinge::COMMANDS.iter());
    v.extend(solid_sweep::COMMANDS.iter());
    v.extend(tab_slot::COMMANDS.iter());
    v.extend(mesh::COMMANDS.iter());
    v.extend(construct_auto::COMMANDS.iter());
    v.extend(control_net::COMMANDS.iter());
    v.extend(net_edits::COMMANDS.iter());
    v.extend(edit_face::COMMANDS.iter());
    v.extend(plugin::COMMANDS.iter());
    v.extend(plugin_storage::COMMANDS.iter());
    v.extend(construct::COMMANDS.iter());
    v.extend(sheet::COMMANDS.iter());
    v.extend(plastic::COMMANDS.iter());
    v.extend(frame::COMMANDS.iter());
    v.extend(forms_prototype::COMMANDS.iter());
    v.extend(frame_end_cap::COMMANDS.iter());
    v.extend(frame_end_plate::COMMANDS.iter());
    v.extend(frame_gusset::COMMANDS.iter());
    v.extend(frame_joint_plate::COMMANDS.iter());
    v.extend(frame_rotate_member::COMMANDS.iter());
    v.extend(weld::COMMANDS.iter());
    v.extend(weld_along::COMMANDS.iter());
    v.extend(weld_check::COMMANDS.iter());
    v.extend(weld_export::COMMANDS.iter());
    v.extend(weld_import::COMMANDS.iter());
    v.extend(weld_library::COMMANDS.iter());
    v.extend(weld_procedure::COMMANDS.iter());
    v.extend(weld_on::COMMANDS.iter());
    v.extend(component::COMMANDS.iter());
    v.extend(component_link::COMMANDS.iter());
    v.extend(section_curves::COMMANDS.iter());
    v.extend(where_used::COMMANDS.iter());
    v.extend(joints::COMMANDS.iter());
    v.extend(joints::constraint::COMMANDS.iter());
    v.extend(check_body::COMMANDS.iter());
    v.extend(clearance::COMMANDS.iter());
    v.extend(free_occurrences::COMMANDS.iter());
    v.extend(hole_stacks::COMMANDS.iter());
    v.extend(loft_handles::COMMANDS.iter());
    v.extend(holes::COMMANDS.iter());
    v.extend(machinability::COMMANDS.iter());
    v.extend(undercuts::COMMANDS.iter());
    v.extend(fastener_rationalize::COMMANDS.iter());
    v.extend(intended_contacts::COMMANDS.iter());
    v.extend(clash_review::COMMANDS.iter());
    v.extend(socket_reach::COMMANDS.iter());
    v.extend(sweep_clearance::COMMANDS.iter());
    v.extend(terminals::COMMANDS.iter());
    v.extend(tolerance_simulation::COMMANDS.iter());
    v.extend(tolerance_stack::COMMANDS.iter());
    v.extend(tolerance_study::COMMANDS.iter());
    v.extend(motion::COMMANDS.iter());
    v.extend(motion_simulate::COMMANDS.iter());
    v.extend(motion_simulate::load_case::COMMANDS.iter());
    v.extend(motion_simulate::motor_check::COMMANDS.iter());
    v.extend(panels::COMMANDS.iter());
    v.extend(config::COMMANDS.iter());
    v.extend(gears::COMMANDS.iter());
    v.extend(parts::COMMANDS.iter());
    v.extend(pulleys::COMMANDS.iter());
    v.extend(shaft_spline::COMMANDS.iter());
    v.extend(bom::COMMANDS.iter());
    v.extend(assembly_stability::COMMANDS.iter());
    v.extend(mass_properties::COMMANDS.iter());
    v.extend(browser::COMMANDS.iter());
    v.extend(remove_history::COMMANDS.iter());
    v.extend(notes::COMMANDS.iter());
    v.extend(bend_notes::COMMANDS.iter());
    v.extend(design_notes::COMMANDS.iter());
    v.extend(annotation::COMMANDS.iter());
    v.extend(annotation_audit::COMMANDS.iter());
    v.extend(annotation_check::COMMANDS.iter());
    v.extend(annotation_mode::COMMANDS.iter());
    v.extend(annotation_query::COMMANDS.iter());
    v.extend(annotation_rebind::COMMANDS.iter());
    v.extend(annotation_review::COMMANDS.iter());
    v.extend(annotation_zone::COMMANDS.iter());
    v.extend(annotation_zone_check::COMMANDS.iter());
    v.extend(assemble_mode::COMMANDS.iter());
    v.extend(drag_scope::COMMANDS.iter());
    v.extend(markups::COMMANDS.iter());
    v.extend(measurements::COMMANDS.iter());
    v.extend(delete::COMMANDS.iter());
    v.extend(edit::COMMANDS.iter());
    v.extend(kept_body::COMMANDS.iter());
    v.extend(selection::COMMANDS.iter());
    v.extend(named_selection::COMMANDS.iter());
    v.extend(clipboard::COMMANDS.iter());
    v.extend(sketch_clipboard::COMMANDS.iter());
    v.extend(script::COMMANDS.iter());
    v.extend(parameters::COMMANDS.iter());
    v.extend(parameter_sweep::COMMANDS.iter());
    v.extend(file::COMMANDS.iter());
    v.extend(file_library::COMMANDS.iter());
    v.extend(file_locks::COMMANDS.iter());
    v.extend(board_import::COMMANDS.iter());
    v.extend(print_face::COMMANDS.iter());
    v.extend(metadata::COMMANDS.iter());
    v.extend(inspect::COMMANDS.iter());
    v.extend(model_select::COMMANDS.iter());
    v.extend(component_select::COMMANDS.iter());
    v.extend(hole_callout::COMMANDS.iter());
    v.extend(compare::COMMANDS.iter());
    v.extend(compare_picture::COMMANDS.iter());
    v.extend(silhouette::COMMANDS.iter());
    v.extend(materials::COMMANDS.iter());
    v.extend(material_properties::COMMANDS.iter());
    v.extend(libraries::COMMANDS.iter());
    v.extend(section::COMMANDS.iter());
    v.extend(view_navigation::COMMANDS.iter());
    v.extend(tab_layouts::COMMANDS.iter());
    v.extend(tab_views::COMMANDS.iter());
    v.extend(documents::COMMANDS.iter());
    v.extend(generator::COMMANDS.iter());
    v.extend(view_pick::COMMANDS.iter());
    v.extend(view_dxf::COMMANDS.iter());
    v.extend(face_dxf::COMMANDS.iter());
    v.extend(drawing::COMMANDS.iter());
    v.extend(split_files::COMMANDS.iter());
    v.extend(export_parts::COMMANDS.iter());
    v.extend(drawing_balloon::COMMANDS.iter());
    v.extend(drawing_break::COMMANDS.iter());
    v.extend(drawing_auto_mark::COMMANDS.iter());
    v.extend(drawing_centre_circle::COMMANDS.iter());
    v.extend(drawing_centre_line::COMMANDS.iter());
    v.extend(drawing_centre_mark::COMMANDS.iter());
    v.extend(drawing_check::COMMANDS.iter());
    v.extend(drawing_compare::COMMANDS.iter());
    v.extend(drawing_gdt::COMMANDS.iter());
    v.extend(drawing_manual_weld::COMMANDS.iter());
    v.extend(drawing_image::COMMANDS.iter());
    v.extend(drawing_hardware_callout::COMMANDS.iter());
    v.extend(drawing_note::COMMANDS.iter());
    v.extend(drawing_object::COMMANDS.iter());
    v.extend(drawing_symbol::COMMANDS.iter());
    v.extend(drawing_dimension::COMMANDS.iter());
    v.extend(drawing_model_dimensions::COMMANDS.iter());
    v.extend(drawing_export::COMMANDS.iter());
    v.extend(drawing_file::COMMANDS.iter());
    v.extend(export_stamp::COMMANDS.iter());
    v.extend(drawing_fill::COMMANDS.iter());
    v.extend(drawing_revision::COMMANDS.iter());
    v.extend(drawing_table::COMMANDS.iter());
    v.extend(drawing_template_import::COMMANDS.iter());
    v.extend(drawing_scene::COMMANDS.iter());
    v.extend(drawing_sheet::COMMANDS.iter());
    v.extend(drawing_sketch::COMMANDS.iter());
    v.extend(drawing_view::COMMANDS.iter());
    v.extend(settings::COMMANDS.iter());
    v.extend(managed_config::COMMANDS.iter());
    v.extend(diagnostics::COMMANDS.iter());
    v.extend(drawing_ui::COMMANDS.iter());
    v.extend(render::COMMANDS.iter());
    v.extend(render_ui::COMMANDS.iter());
    v
}

/// The command an id names: its exact id, else the one it spells in another case. Surrounding
/// whitespace is ignored. Command ids are ASCII, so an id with any other character names none
/// (a look-alike letter such as a Cyrillic `е` or a fullwidth `ｆ` is never a command).
///
/// Everything that decides what a command id may do (the agent chat's gate, the read-only
/// classification, a host's check) decides on the id this returns, never the id as sent, so it
/// and the engine cannot disagree about which command a request runs.
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    static BY_ID: std::sync::OnceLock<std::collections::HashMap<&'static str, &'static CommandSpec>> = std::sync::OnceLock::new();
    let id = normalize_command_id(id)?;
    let by_id = BY_ID.get_or_init(|| {
        let mut by_id = std::collections::HashMap::new();
        // The first command of an id wins, as a search in toolbar order finds it.
        for c in all_command_specs() {
            by_id.entry(c.id).or_insert(*c);
        }
        by_id
    });
    by_id.get(id).copied().or_else(|| all_command_specs().iter().find(|c| c.id.eq_ignore_ascii_case(id)).copied())
}

/// Whether two ids use common alternative verbs in the same namespace (`note.create`,
/// `note.add`), or the same verb in namespaces that both name the design file (`doc.save`,
/// `file.save`; `file.open`, `doc.open`). This only ranks suggestions; it never makes either id
/// an execution alias for the other.
pub fn command_verb_alternative(id: &str, candidate: &str) -> bool {
    let Some((namespace, verb)) = id.rsplit_once('.') else { return false };
    let Some((other_namespace, other_verb)) = candidate.rsplit_once('.') else { return false };
    if namespace.is_empty() || verb.is_empty() {
        return false;
    }
    let same = |words: &[&str], a: &str, b: &str| words.iter().any(|w| a.eq_ignore_ascii_case(w)) && words.iter().any(|w| b.eq_ignore_ascii_case(w));
    if verb.eq_ignore_ascii_case(other_verb) {
        return !namespace.eq_ignore_ascii_case(other_namespace) && same(&["doc", "document", "file"], namespace, other_namespace);
    }
    if !namespace.eq_ignore_ascii_case(other_namespace) {
        return false;
    }
    let groups: &[&[&str]] = &[&["add", "create", "new"], &["delete", "remove"]];
    groups.iter().any(|words| same(words, verb, other_verb))
}

/// A command id as [`find_command`] reads it: without surrounding whitespace, and `None` when it
/// holds anything but printable ASCII (no command id does).
pub fn normalize_command_id(id: &str) -> Option<&str> {
    let id = id.trim();
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_graphic())).then_some(id)
}

/// The end of an unknown command's error: up to three ids like `id`. Alternative verbs in
/// the same namespace (`note.create` → `note.add`) come first. Otherwise, ids a few
/// letters away (`solid.extrud` → `solid.extrude`) come before ids that end in the same word
/// (`file.open` → `doc.open`). The command an MCP tool of that name stands for comes first
/// (`set_parameter` → `parameters.change`). Empty when nothing is close.
///
/// An id that is the start of real ids (`sketch.rectangle`, of `sketch.rectangle.center`) names
/// those first, the shortest first: nothing is a few letters from it, and it ends in another word
/// (#31963). An MCP tool that is no command (`body_topology`) says so and to call the tool itself,
/// with the commands a script uses in its place where there are some (#38024).
pub(crate) fn did_you_mean(id: &str) -> String {
    let id = id.to_ascii_lowercase();
    if id.len() > 64 {
        return String::new();
    }
    let tool_name = id.replace(['-', ' '], "_");
    let tool = crate::agent_tools::tool_command(&tool_name);
    if tool.is_none() && crate::agent_tools::MESSAGE_TOOLS.contains(&tool_name.as_str()) {
        let instead = crate::agent_tools::commands_instead(&tool_name).map(|c| format!(", or use {c} in a script")).unwrap_or_default();
        return format!(" (`{tool_name}` is an MCP tool, not a command: call the tool itself{instead})");
    }
    let last = |s: &str| s.rsplit('.').next().unwrap_or(s).to_string();
    let near = (id.chars().count() / 4).max(2);
    let longer = |c: &str| c.strip_prefix(id.as_str()).is_some_and(|rest| rest.starts_with('.'));
    let mut found: Vec<(bool, bool, bool, usize, &str)> = command_specs()
        .iter()
        .filter_map(|c| {
            let d = edit_distance(&id, c.id);
            let alternative = command_verb_alternative(&id, c.id);
            let longer = longer(c.id);
            (alternative || longer || d <= near || last(&id) == last(c.id)).then_some((!alternative, !longer, d > near, d, c.id))
        })
        .collect();
    if let Some(c) = tool {
        found.push((false, false, false, 0, c));
    }
    found.sort();
    found.dedup_by_key(|(_, _, _, _, c)| *c);
    let ids: Vec<String> = found.iter().take(3).map(|(_, _, _, _, c)| format!("`{c}`")).collect();
    match ids.as_slice() {
        [] => String::new(),
        [one] => format!(" (did you mean {one}?)"),
        [rest @ .., end] => format!(" (did you mean {} or {end}?)", rest.join(", ")),
    }
}

/// The longest name the "did you mean" search compares, in bytes: a body name of 128 characters
/// (up to 512 bytes) still gets its suggestion, and a longer text costs no edit-distance work.
const MAX_SUGGESTED_NAME_BYTES: usize = 512;

/// "no body `name`", and the closest of `bodies` when it is near enough to be a typo or another
/// case of the same name (`b` for `B`): `no body `Bdy`; did you mean `Body`?` (#9740).
pub fn no_body<'a>(name: &str, bodies: impl IntoIterator<Item = &'a str>) -> String {
    let want = name.to_lowercase();
    let near = (want.chars().count() / 3).max(1);
    let closest = (want.len() <= MAX_SUGGESTED_NAME_BYTES)
        .then(|| bodies.into_iter().map(|b| (edit_distance(&want, &b.to_lowercase()), b)).filter(|(d, _)| *d <= near).min_by_key(|(d, _)| *d))
        .flatten();
    match closest {
        Some((_, b)) => format!("no body `{name}`; did you mean `{b}`?"),
        None => format!("no body `{name}`"),
    }
}

/// Levenshtein distance: the single-character edits that turn `a` into `b`.
pub(crate) fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

/// An optional true/false under `key`: `default` when absent or null; any other value (such as
/// the string "false") is refused rather than read as absent, so it cannot flip to the default.
pub(crate) fn optional_flag(p: &Value, key: &str, default: bool, cmd: &str) -> Result<bool> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(crate::params::bad(cmd, format!("`{key}` must be true or false"))),
    }
}

pub(super) fn alignment_param(p: &Value, key: &str, cmd: &str) -> Result<solidcraft_sketch::PatternAlignment> {
    p.get(key).map_or(Ok(solidcraft_sketch::PatternAlignment::default()), |value| {
        serde_json::from_value(value.clone()).map_err(|_| crate::params::bad(cmd, format!("`{key}` must be left, center or right")))
    })
}

/// A rectangular sketch pattern direction's distance type under `key` (#23878), the words a solid
/// Rectangular Pattern takes. Left out or `null`: count and spacing.
pub(super) fn pattern_distance_param(p: &Value, key: &str, cmd: &str) -> Result<solidcraft_sketch::PatternDistance> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(solidcraft_sketch::PatternDistance::default()),
        Some(value) => value
            .as_str()
            .and_then(solidcraft_sketch::PatternDistance::from_word)
            .filter(|d| *d != solidcraft_sketch::PatternDistance::CountTotal)
            .ok_or_else(|| crate::params::bad(cmd, format!("`{key}` must be count_spacing, count_extent, spacing_extent or count_list"))),
    }
}

/// A sketch pattern length under `key` as the expression the pattern keeps: a number is in mm.
/// Left out or `null`: none.
pub(super) fn pattern_length_param(p: &Value, key: &str, cmd: &str) -> Result<Option<String>> {
    pattern_length(p.get(key)).map_err(|()| crate::params::bad(cmd, format!("`{key}` must be a finite number or a length expression")))
}

fn pattern_length(value: Option<&Value>) -> std::result::Result<Option<String>, ()> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n.as_f64().filter(|v| v.is_finite()).map(|v| Some(format!("{v} mm"))).ok_or(()),
        Some(Value::String(text)) if !text.trim().is_empty() && text.len() <= 4096 => Ok(Some(text.trim().to_string())),
        Some(_) => Err(()),
    }
}

/// A sketch pattern's spacing list under `key`: numbers (mm) and length expressions. Left out or
/// `null`: empty.
pub(super) fn pattern_spacing_list_param(p: &Value, key: &str, cmd: &str) -> Result<Vec<String>> {
    let malformed =
        || crate::params::bad(cmd, format!("`{key}` must be a list of at most 500 spacings, each a finite number or a length expression"));
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) if items.len() <= 500 => {
            items.iter().map(|item| pattern_length(Some(item)).ok().flatten().ok_or_else(malformed)).collect()
        }
        Some(_) => Err(malformed()),
    }
}

pub(super) fn reversed_param(p: &Value, key: &str, cmd: &str) -> Result<bool> {
    p.get(key).map_or(Ok(false), |value| {
        serde_json::from_value(value.clone()).map_err(|_| crate::params::bad(cmd, format!("`{key}` must be true or false")))
    })
}
