//! Typed parameter contracts for commands.
//!
//! A converted command declares a [`Contract`]: a Rust type its parameters must deserialize
//! into, from which the input JSON Schema is generated. The contract is checked *in front of*
//! the unchanged handler, which still reads the raw parameters, so a command's behaviour does
//! not change unless the session's [`ParamCheck`] level asks for warnings or refusals.
//!
//! - **Off** (the default): nothing is parsed or checked; the handler runs as before.
//! - **Warn**: the handler runs; a successful object result gains `param_warnings`.
//! - **Strict**: a call with an unknown key or a parameter of the wrong shape is refused, and
//!   nothing runs.
//!
//! Unknown keys are the top-level keys a call sends that the contract's schema does not list.
//! Keys the engine reads around a command count too: `frames::to_local` reads `body` for
//! commands with picks (extrude's `face`), which the extrude contract declares; it otherwise
//! rewrites only keys a call already has. `live` is read only for commands with `.live(…)`, and
//! `timeline.redefine` adds only `convention` and `participants`, which the contracts declare.
//!
//! The shared field types in [`types`] decide acceptance by calling the same helpers the
//! handlers use (`params::vec3`, `params::expr`, `Operation::parse`, `features::profiles`…), so
//! "the contract accepts it" means "the handler's own reader accepts it". Where the handler is
//! more lenient (a value of the wrong type read as if the key were absent), the contract is the
//! stricter of the two; that difference is what warn and strict surface.
//!
//! Contracts live in one module per command file: `features.rs` for `cmd/features.rs`,
//! `inspect.rs` for `cmd/inspect.rs`, and so on, each with its own tests (`features_tests.rs`),
//! so conversions of different command files touch different files (apart from a new
//! module's line below).
//!
//! To convert a command: declare its parameters type in the module for its command file (and
//! its reply type, for an output schema), creating the module if it is the file's first
//! contract, from the shared types in [`types`] (the keys every feature takes come from
//! [`FeatureCommon`], which `solid.box` and `solid.extrude` predate); give its `CommandSpec`
//! `checked!(…)`, `.contract(…)` and `.output(…)` as `solid.extrude` does; and add it to that
//! module's `schemas_and_the_key_check_agree` and, for messages it already gives,
//! `strict_keeps_todays_errors`. Then run the whole test suite with the audit recorder (see
//! `record.rs`): a call that succeeds today but breaks the contract is either a form the
//! contract is missing or a caller's mistake.
//!
//! New commands come with both schemas: `coverage_tests.rs` warns about a command without a
//! contract or an output type (it will fail once `SCHEMA_RULE_STRICT` flips), unless it is a `planned!` placeholder or listed in
//! `unconverted.txt`, which holds the commands that predate the rule. That list only shrinks:
//! converting a command removes its line, and nothing is added to it. How to write a contract,
//! with the shared types and a checklist: docs/book/src/dev/schemas.md.

pub mod assembly_stability;
#[doc(hidden)]
pub mod check;
#[doc(hidden)]
pub mod path_de;
#[cfg_attr(target_arch = "wasm32", path = "record_wasm.rs")]
mod record;
#[doc(hidden)]
pub mod types;

#[cfg(test)]
pub(crate) mod tests;

// The contracts, by command file.
pub mod align;
pub mod annotation;
pub mod annotation_audit;
pub mod annotation_query;
pub mod annotation_rebind;
pub mod annotation_review;
pub mod annotation_standard;
pub mod annotation_zone;
pub mod annotation_zone_check;
pub mod appearance;
pub mod apps;
pub mod assemble_mode;
pub mod bend_notes;
pub mod board_import;
pub mod bom;
pub mod browser;
pub mod cam;
pub mod canvas;
pub mod cell_grid;
pub mod check_body;
pub mod clash_review;
pub mod clearance;
pub mod compare;
pub mod component;
pub mod component_link;
pub mod config;
pub mod construct;
pub mod control_net;
pub mod delete;
pub mod design_notes;
pub mod diagnostics;
pub mod documents;
pub mod dogbone;
pub mod drag_scope;
pub mod drawing;
pub mod drawing_auto_mark;
pub mod drawing_balloon;
pub mod drawing_break;
pub mod drawing_centre_circle;
pub mod drawing_centre_line;
pub mod drawing_centre_mark;
pub mod drawing_check;
pub mod drawing_dimension;
pub mod drawing_export;
pub mod drawing_file;
pub mod drawing_fill;
pub mod drawing_gdt;
pub mod drawing_hardware_callout;
pub mod drawing_image;
pub mod drawing_manual_weld;
pub mod drawing_model_dimensions;
pub mod drawing_note;
pub mod drawing_object;
pub mod drawing_revision;
pub mod drawing_scene;
pub mod drawing_sheet;
pub mod drawing_sketch;
pub mod drawing_symbol;
pub mod drawing_table;
pub mod drawing_template_import;
pub mod drawing_view;
pub mod edit;
pub mod edit_face;
pub mod end_cap;
pub mod end_plate;
pub mod export_parts;
pub mod export_stamp;
pub mod face_dxf;
pub mod face_edits;
pub mod fastener_rationalize;
pub mod features;
pub mod features_more;
pub mod file;
pub mod file_library;
pub mod file_locks;
pub mod forms_prototype;
pub mod frame;
pub mod frame_plate;
pub mod free_occurrences;
pub mod gears;
pub mod generator;
pub mod gusset;
pub mod hole;
pub mod hole_callout;
pub mod hole_stacks;
pub mod holes;
pub mod insert_mesh;
pub mod insert_step;
pub mod inspect;
pub mod intended_contacts;
pub mod interference;
pub mod joint_plate;
pub mod joint_settings;
pub mod joint_sweep;
pub mod joints;
pub mod libraries;
pub mod living_hinge;
pub mod loft_handles;
pub mod machinability;
pub mod markups;
pub mod mass_properties;
pub mod material_properties;
pub mod materials;
pub mod measurements;
pub mod mesh;
pub mod metadata;
pub mod model_select;
pub mod motion;
pub mod motion_analysis;
pub mod motion_animation;
pub mod motion_end_stops;
pub mod motion_load_case;
pub mod motion_motor_check;
pub mod motion_play;
pub mod motion_simulate;
pub mod motion_trace;
pub mod named_selection;
pub mod net_edits;
pub mod new_design;
pub mod notes;
pub mod panels;
pub mod parameter_sweep;
pub mod parameters;
pub mod parting_draft;
pub mod parts;
pub mod plastic;
pub mod plugin;
pub mod plugin_storage;
pub mod point_cloud;
pub mod point_cloud_deviation;
pub mod print_face;
pub mod pulleys;
pub mod render;
pub mod render_bindings;
pub mod render_camera;
pub mod render_hdr;
pub mod render_info;
pub mod render_jobs;
pub mod render_library;
pub mod render_lighting_map;
pub mod render_lights;
pub mod render_presets;
pub mod render_settings;
pub mod render_shots;
pub mod render_stage;
pub mod render_start;
pub mod render_surface_resources;
pub mod render_ui;
pub mod rotate_member;
pub mod route_check;
pub mod routes;
pub mod save;
pub mod save_mesh;
pub mod scan_align;
pub mod scan_mesh;
pub mod section;
pub mod section_curves;
pub mod select;
pub mod selection;
pub mod settings;
pub mod shaft_spline;
pub mod sheet;
pub mod silhouette;
pub(crate) mod sizes;
pub mod sketch;
pub mod sketch_3d;
pub mod sketch_clipboard;
pub mod sketch_constraints;
pub mod sketch_create;
pub mod sketch_dimension;
pub mod sketch_dimensioned;
pub mod sketch_divide;
pub mod sketch_ends;
pub mod sketch_equation;
pub mod sketch_group;
pub mod sketch_helix;
pub mod sketch_import;
pub mod sketch_inspect;
pub mod sketch_links;
pub mod sketch_merge_lines;
pub mod sketch_modify;
pub mod sketch_pierce;
pub mod sketch_project;
pub mod sketch_rebuild;
pub mod sketch_session;
pub mod sketch_shapes;
pub mod slicers;
pub mod socket_reach;
pub mod solid_sweep;
pub mod split;
pub mod split_files;
pub mod surface;
pub mod surface_analysis;
pub mod surface_blend;
pub mod surface_boundary;
pub mod surface_fillet;
pub mod surface_match;
pub mod surface_midsurface;
pub mod surface_mirror;
pub mod surface_morph;
pub mod surface_offset_curve;
pub mod surface_profile;
pub mod surface_ruled;
pub mod surface_tspline;
pub mod sweep_clearance;
pub mod tab_layouts;
pub mod tab_slot;
pub mod tab_views;
pub mod tab_windows;
pub mod terminals;
pub mod timeline_clipboard;
pub mod tolerance_simulation;
pub mod tolerance_stack;
pub mod tolerance_study;
pub mod ui_prefs;
pub mod undercuts;
pub mod vertex_chamfer;
pub mod view_navigation;
pub mod view_pick;
pub mod weld;
pub mod weld_along;
pub mod weld_check;
pub mod weld_cover;
pub mod weld_import;
pub mod weld_library;
pub mod weld_on;
pub mod weld_procedure;
pub mod where_used;

pub use check::Contract;
pub use check::Issue;
pub use check::ParamCheck;
pub use check::TypedContract;
pub use check::input_schema_for;
pub(crate) use check::is_raw_serde;
pub use check::issues;
pub use check::output_schema_for;
pub use check::published_output_schema;
pub(crate) use check::read;
pub(crate) use check::reword_raw_serde;
pub use check::run_checked;
pub use check::run_checked_as;
pub(crate) use check::run_detached_checked;
pub use check::run_read_query_checked;
#[doc(hidden)]
pub use check::schema_keys;
pub use types::*;

/// A command's `run` that checks the call against the contract command `$id` publishes
/// (`.contract(…)` on its `CommandSpec`) before running `$handler` (see [`run_checked_as`]), so
/// the contract enforced is always the one described. Expands to a non-capturing closure, which
/// coerces to the registry's `Run` function pointer.
#[macro_export]
#[doc(hidden)]
macro_rules! checked {
    ($id:literal, $handler:path) => {
        |s: &mut $crate::Session, p: &serde_json::Value| $crate::schema::run_checked_as(s, p, $id, $handler)
    };
}
