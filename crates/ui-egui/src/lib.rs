//! The SolidCraft egui front end.
//!
//! A thin shell over [`solidcraft_engine::Session`]: panels read engine state and act through
//! commands ([`SolveApp::run`]). Nothing here owns design data. The layout follows the familiar
//! parametric-CAD desktop: application bar, a toolbar of workspace tabs and panels, the browser
//! on the left, the 3D viewport with an axis view and navigation bar, the command dialog on the
//! right of the viewport, the command palette and a bottom or left-sidebar feature timeline.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]
// `msg!`: a message named by its id, checked against the English catalog when this crate
// compiles and turned into its number, in every module.
#[macro_use]
extern crate solidcraft_ui_text_macros;

/// The message macros, for the apps: a crate that reads messages with them depends on this one,
/// so it is compiled again when this crate's build script sees the catalogs change, and its
/// numbers are counted in the list of ids the tables here were made for.
pub use solidcraft_ui_text_macros::{msg, template, tr};

use crate::ui_kit::recent_colors;

pub mod access;
pub mod agent_chat;
pub mod agent_cursor;
pub mod agent_label;
pub mod ai_connect;
pub(crate) mod also_export;
pub use solidcraft_ui_kit::app_bar;
pub(crate) mod assemble_snap;
#[cfg(feature = "bench-support")]
#[doc(hidden)]
pub mod bench_support;
pub use solidcraft_ui_kit::blur;
pub mod bom_panel;
mod boundary_curves;
mod break_links;
pub mod broken_view_preview;
pub mod browser;
pub mod browser_canvas;
mod browser_defects;
pub mod browser_links;
pub mod browser_prompts;
pub mod browser_search;
#[cfg(test)]
mod browser_search_tests;
mod brush_3d;
mod cage_edit;
pub mod canvas;
mod card_resize;
pub mod cli_link;
#[cfg(test)]
mod colour_tokens_tests;
#[cfg(test)]
mod colour_vision_tests;
pub mod command_help;
pub mod command_sketch;
pub mod context_menu;
mod context_menu_browser;
mod context_menu_history;
mod context_menu_selection;
mod context_menu_view;
pub mod control;
mod control_click;
#[cfg(test)]
mod control_click_view_tests;
pub mod control_job;
mod control_joint_drive;
mod control_joint_pose;
mod control_params;
pub mod control_switch;
pub mod crash_ui;
pub(crate) mod cut_face;
pub mod deferred;
pub mod delete;
pub mod design_properties;
pub mod design_report;
pub mod design_tab_prefs;
pub mod design_view_ui;
mod dialog_descriptor;
mod dialog_drag_undo;
mod dialog_pulled_parameter;
pub mod dialogs;
pub mod dialogs_align;
pub mod dialogs_appearance;
pub mod dialogs_assembly;
pub mod dialogs_capture;
pub mod dialogs_cell_grid;
pub mod dialogs_check_body;
pub mod dialogs_clash;
pub mod dialogs_combine;
pub mod dialogs_constrain;
pub mod dialogs_coupling;
pub mod dialogs_dogbone;
pub mod dialogs_end_cap;
pub mod dialogs_end_plate;
mod dialogs_fabrication_rules;
pub mod dialogs_frame;
pub mod dialogs_frame_plate;
pub mod dialogs_gear;
pub mod dialogs_generator;
pub mod dialogs_gusset;
pub mod dialogs_helix;
mod dialogs_hole;
pub mod dialogs_insert_airfoil;
pub mod dialogs_insert_design;
pub mod dialogs_insert_drawing;
pub mod dialogs_joint_plate;
pub mod dialogs_library;
pub mod dialogs_living_hinge;
pub mod dialogs_midsurface;
pub mod dialogs_motion;
pub mod dialogs_move;
mod dialogs_new_component;
pub mod dialogs_offset_curve;
pub mod dialogs_package;
pub mod dialogs_part_size;
pub mod dialogs_parts;
pub mod dialogs_plastic;
pub mod dialogs_pulley;
pub mod dialogs_rotate_member;
pub mod dialogs_save_mesh;
pub mod dialogs_scan_align;
pub mod dialogs_sdf;
pub mod dialogs_shaft_spline;
pub mod dialogs_sheet;
pub mod dialogs_surface;
pub mod dialogs_sweep;
pub mod dialogs_tab_slot;
mod dialogs_thread;
pub mod dialogs_tspline;
pub mod dialogs_urdf;
pub mod dialogs_view_dxf;
pub mod dialogs_weld;
pub mod dialogs_weld_library;
pub mod dialogs_weld_part;
pub mod dialogs_weld_several;
pub mod dim_view;
#[cfg(test)]
mod dimension_create_ui_tests;
#[cfg(test)]
mod dock_dialog_ui_tests;
pub mod documents;
#[cfg(test)]
mod documents_close_tests;
pub mod drag_extrude;
pub(crate) mod drag_scope;
pub mod drag_snap;
pub mod easyprint_ui;
pub mod edit_clipboard;
pub mod edit_in_place;
pub mod end_plate_canvas;
mod end_plate_geom;
mod environment;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod export_held_tests;
pub(crate) mod feature_dims;
mod feature_edit;
mod finish_field;
mod follow_sketch;
#[cfg(test)]
mod font_literals_tests;
pub(crate) mod font_preview;
pub mod fonts;
pub mod forms_prototype;
mod paste_job;
pub use solidcraft_ui_kit::frame;
pub mod frame_rate;
pub mod frame_section_picker;
pub mod gizmo;
pub mod gpu;
pub mod help;
pub use solidcraft_ui_kit::history_bar;
mod history_folds;
pub(crate) mod history_rows;
#[cfg(test)]
mod hole_direction_ui_tests;
pub(crate) mod hole_folder;
pub(crate) mod hole_params;
pub(crate) mod hole_place;
#[cfg(test)]
mod hole_place_ui_tests;
#[cfg(test)]
mod hole_placement_ui_tests;
pub mod hole_presets;
pub(crate) mod hole_refs;
#[cfg(test)]
mod hole_refs_ui_tests;
pub mod home;
pub mod i18n;
#[cfg(test)]
mod i18n_menu_tests;
#[cfg(test)]
mod i18n_painted_tests;
#[cfg(test)]
mod i18n_ui_tests;
pub mod icon_svg;
pub mod icons;
pub mod import_options;
mod inertia_about_row;
pub mod inference;
pub mod input_sources;
mod insert_design_options;
pub mod insert_handles;
pub mod install;
pub mod issue_report;
pub mod joint_drag;
pub(crate) mod joint_handles;
pub(crate) mod joint_references;
pub mod joint_rule_sets;
pub(crate) mod joint_symbols;
mod kept_measurements;
pub(crate) mod keyboard_profiles;
pub mod keymap;
#[cfg(test)]
mod kit_gallery_tests;
#[cfg(test)]
mod kit_host_tests;
mod length_input;
mod library_picks;
mod library_places;
#[cfg(test)]
mod library_places_tests;
pub mod link_folders_prompt;
mod linked_source;
pub mod links;
#[cfg(test)]
mod loft_centerline_dialog_tests;
pub(crate) mod loft_handles;
#[cfg(test)]
mod loft_rails_dialog_tests;
pub(crate) mod loft_sections;
pub mod log_file;
#[cfg(test)]
mod look_at_tests;
#[cfg(test)]
mod manage_dialogs_tests;
mod material_card_review;
mod material_editor;
mod material_picker;
#[cfg(test)]
mod patch_dialog_tests;

#[cfg(test)]
mod measurement_ui_tests;
#[cfg(test)]
mod menu_tests;
pub(crate) mod mesh_lod;
pub(crate) mod mesh_refusal;
pub mod mesh_units;
pub mod messages;
pub(crate) mod mirror_edges;
pub(crate) mod model_annotations;
pub(crate) mod model_gdt;
pub(crate) mod model_notes;
pub(crate) mod model_weld_symbols;
pub(crate) mod motion;
pub(crate) mod motion_study_job;
pub mod occurrence_drag;
pub mod occurrence_rotate;
#[cfg(test)]
mod pattern_arrow_tests;
#[cfg(test)]
mod perf_big_tests;
#[cfg(test)]
mod prompt_cards_tests;
#[cfg(test)]
mod scale_tests;
#[cfg(test)]
mod surface_errors_tests;
#[cfg(test)]
mod surface_fullness_tests;
#[cfg(test)]
mod timeline_dependents_tests;
#[cfg(test)]
mod timeline_marks_tests;
#[cfg(test)]
mod status_tests {
    #[test]
    fn the_status_bar_names_commands_by_label() {
        crate::i18n::install();
        assert_eq!(super::command_label("solid.fillet"), "Fillet");
        assert_eq!(
            super::friendly_error("solid.shell", "invalid parameters for `solid.shell`: offset: must be positive"),
            "Shell: offset: must be positive"
        );
        assert_eq!(super::friendly_error("edit.undo", "nothing to undo"), "Undo: nothing to undo");
        {
            // The label follows the interface language; the engine's words stay English.
            let _polish = solidcraft_ui_text::scope("pl");
            assert_eq!(super::friendly_error("edit.undo", "nothing to undo"), "Cofnij: nothing to undo");
            assert_eq!(
                super::friendly_error("sketch.dimension", "invalid parameters for `sketch.dimension`: value: `mm` is a unit name"),
                "Wymiar szkicu: value: `mm` is a unit name"
            );
        }
        assert_eq!(super::friendly_error("edit.undo", "nothing to undo"), "Undo: nothing to undo");
        {
            // The label is the command's own: "Export" is also the caption of the settings
            // profile's button, "Exportar perfil" in Spanish (#20610).
            let _spanish = solidcraft_ui_text::scope("es");
            assert_eq!(
                super::friendly_error("file.export", "nothing to export: the design has no bodies"),
                "Exportar: nothing to export: the design has no bodies"
            );
        }
        let mut app = super::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.run("solid.box", serde_json::json!({"length": 5, "width": 5, "height": 5})).unwrap();
        assert_eq!(app.session.log.last().map(String::as_str), Some("Box done"));
        let _ = app.run("edit.redo", serde_json::json!({}));
        assert!(app.session.log.last().is_some_and(|l| l.starts_with("Redo: ") && !l.contains("edit.redo")), "{:?}", app.session.log.last());
    }
}
mod app_bar_custom;
mod app_plugins;
#[cfg(test)]
mod apply_off_thread_tests;
#[cfg(test)]
mod copy_read_audit_tests;
#[cfg(test)]
mod edit_value_selected_tests;
mod export_name;
mod expression_complete;
#[cfg(test)]
mod extrude_auto_to_object_tests;
#[cfg(test)]
mod extrude_edit_tests;
mod extrude_face_snap;
#[cfg(test)]
mod extrude_new_sketch_tests;
mod extrude_preview;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod file_copy_tests;
mod file_kind_start;
mod file_load;
mod file_picker;
pub(crate) mod frame_watch;
#[cfg(test)]
mod history_off_thread_tests;
#[cfg(test)]
mod insert_design_ahead_tests;
mod move_preview;
pub use file_load::running_summary as file_load_running_summary;
pub use file_picker::{FilePickerFuture, FilesPickerFuture, OpenFilter};
#[cfg(test)]
mod blend_arrow_tests;
#[cfg(test)]
mod blend_dialog_tests;
#[cfg(test)]
mod boundary_dialog_tests;
pub(crate) mod display_lod;
mod drawing_balloon_tool_panel;
mod drawing_center_line_tool_panel;
mod drawing_check_job;
mod drawing_detail_tool_panel;
pub mod drawing_jobs;
mod drawing_parts_list_tool_panel;
mod drawing_placed_symbol_tool_panel;
mod drawing_revision_tag_tool_panel;
pub mod drawing_sheet_page;
mod drawing_tool_panel;
pub mod drawing_workspace;
pub(crate) mod edge_detail;
#[cfg(test)]
mod file_load_ui_tests;
#[cfg(test)]
mod fillet_spline_handle_tests;
pub(crate) mod import_report;
#[cfg(test)]
mod joint_drive_ahead_tests;
mod module_host;
mod modules;
pub mod mouse_gesture;
#[cfg(test)]
mod split_face_dialog_tests;
use solidcraft_ui_kit::nav_bar;
pub(crate) mod navigation;
pub use solidcraft_ui_kit::navigation_bar;
#[cfg(test)]
mod navigation_bar_tests;
mod navigation_bar_view;
pub mod navigation_slots;
mod new_linked;
pub mod new_window;
pub use navigation::WebWheelGestures;
pub mod network_prompt;
mod notice_host;
pub mod op_auto;
pub mod opacity_menu;
pub mod open_elsewhere;
pub(crate) mod open_meshing;
pub mod operations;
pub mod panel_runtime;
mod parameter_hover;
pub mod params_dialog;
pub mod parts_gallery;
pub mod parts_library;
pub(crate) mod pattern_components;
mod pattern_skip;
pub mod pen_buttons;
pub mod pen_detection;
pub mod pen_offer;
pub(crate) mod pen_wheel;
pub mod pencil;
mod per_view;
pub mod personal_sheet_rules;
pub(crate) mod pick_frame;
pub(crate) mod pick_index;
pub(crate) mod pick_policy;
pub(crate) mod place_gizmo;
mod plane_resize;
mod plugin_events;
mod plugin_images;
pub mod plugin_install;
pub(crate) mod plugin_menu;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod plugin_panels;
pub(crate) mod plugin_run_failures;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod plugin_screen_shader;
pub(crate) mod plugin_screens;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod plugin_shaders;
mod plugin_slots;
pub(crate) mod plugin_themes;
#[cfg(test)]
mod plugin_themes_tests;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod plugin_tint;
pub(crate) mod plugin_updates;
pub(crate) mod plugin_workspaces;
pub(crate) mod plugins;
pub mod point_clouds;
pub mod policy;
pub mod prefs;
pub mod prefs_notice;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod ui_surfaces;
pub use solidcraft_ui_kit::prefs_window;
#[cfg(test)]
mod preselect_tests;
pub(crate) mod press_pull;
pub mod preview;
#[cfg(test)]
mod preview_placement_tests;
mod primitive_placement;
#[cfg(test)]
mod primitive_units_tests;
mod print_face_ui;
pub(crate) mod quick_measure;
#[cfg(test)]
mod quick_measure_tests;
pub(crate) mod quick_menu;
mod radial_context;
pub mod recovery_ui;
pub mod ref_images;
pub(crate) mod refused_part;
mod render_ui;
pub mod render_workspace;
pub mod resume_ui;
mod review_pins;
pub mod revision_dialog;
#[cfg(test)]
mod revolve_edit_tests;
#[cfg(test)]
mod revolve_manipulator_tests;
pub use solidcraft_ui_kit::ribbon;
#[cfg(test)]
mod round_pick_tests;
mod row_rename;
mod rule_editor;
#[cfg(test)]
mod rule_editor_tests;
pub mod safe_graphics;
pub mod save_job;
mod save_typed;
mod scale_bar;
pub mod scenario;
pub(crate) mod scene_palette;
pub(crate) mod section_look_at;
pub mod select_other;
pub mod selection;
pub(crate) mod selection_mode;
pub mod semantic_content;
pub mod settings_profiles;
#[cfg(test)]
mod settings_profiles_tests;
pub mod sheet_rule_library;
pub(crate) mod sheet_views;
pub mod shell;
#[cfg(test)]
mod shell_face_sketch_ui_tests;
pub mod shortcut_box;
pub mod sketch3d;
#[cfg(test)]
mod sketch3d_frame_ui_tests;
mod sketch_attachment_ui;
#[cfg(test)]
mod sketch_attachment_ui_tests;
#[cfg(test)]
mod sketch_cloud_snap_ui_tests;
mod sketch_construction;
mod sketch_cursor_readout;
pub mod sketch_dims;
pub(crate) mod sketch_display;
#[cfg(test)]
mod sketch_display_ui_tests;
#[cfg(test)]
mod sketch_drag_ui_tests;
#[cfg(test)]
mod sketch_edit_tests;
mod sketch_families;
mod sketch_freedom;
mod sketch_group_canvas;
mod sketch_group_tree;
#[cfg(test)]
mod sketch_guidance_ui_tests;
pub(crate) mod sketch_line_arc;
mod sketch_link_tree;
pub mod sketch_modify_ui;
#[cfg(test)]
mod sketch_modify_ui_tests;
mod sketch_move_ui;
#[cfg(test)]
mod sketch_moving_click_tests;
mod sketch_notice;
pub mod sketch_palette;
mod sketch_pattern_tree;
mod sketch_pick_scope;
pub mod sketch_report;
#[cfg(test)]
mod sketch_side_ui_tests;
mod sketch_state;
pub(crate) mod sketch_text;
mod sketch_text_handles;
mod sketch_text_move;
pub mod sketch_tools;
mod sketch_transform_ui;
mod sketch_view;
pub(crate) mod small_window;
pub mod smart_extrude;
#[cfg(test)]
mod smart_extrude_ui_tests;
mod snap_cycle;
pub mod snap_wake;
pub mod space_mouse;
pub mod space_mouse_calibration;
pub mod space_mouse_model;
pub mod space_mouse_offer;
pub mod stand_up;
pub(crate) mod thickness_job;
pub(crate) mod verify_job;
pub use solidcraft_ui_kit::start_page;
pub mod starting;
mod status_bar;
mod step_pmi_preview;
pub(crate) mod surface_types_view;
#[cfg(test)]
mod sweep_dialog_tests;
pub(crate) mod test_boat;
pub mod theme;
pub use solidcraft_ui_kit::theme_accent;
pub use solidcraft_ui_kit::theme_files;
#[cfg(test)]
mod theme_files_tests;
use solidcraft_ui_kit::theme_options;
#[cfg(test)]
mod test_pictures;
#[cfg(test)]
mod thin_extrude_tests;
pub mod thread_sizes;
pub mod tickets;
pub mod timeline;
pub mod timeline_2d;
mod timeline_fold;
mod timeline_folders;
pub mod timeline_left;
mod timeline_pick;
mod timeline_scope;
pub mod titlebar;
pub mod tool_cursor;
mod tool_form;
pub mod tool_modifiers;
pub mod toolbar;
pub mod toolbar_custom;
pub mod tools;
mod touch_keyboard;
mod touchpad_auto;
pub mod tspline_edit;
mod tspline_rim;
use solidcraft_ui_intent as ui_intent;
pub use solidcraft_ui_kit as ui_kit;
#[cfg(test)]
mod ui_kit_guard_tests;
pub(crate) mod undo_merge;
pub mod update;
#[cfg(feature = "usage-stats")]
pub mod usage_stats;
mod value_step;
pub(crate) mod view_angles;
pub use solidcraft_ui_kit::view_compass;
mod view_confirm;
pub mod view_gizmo;
mod view_memory;
pub mod view_pick;
mod view_setups;
mod view_setups_ui;
mod view_tiles;
mod view_window_drag;
mod view_window_scale;
pub mod view_windows;
#[cfg(test)]
mod view_windows_tests;
mod view_work;
pub mod viewport;
mod viewport_details;
mod viewport_layout;
mod viewport_status;
mod viewport_status_fixture;
mod weld_check_view;
mod weld_drag;
mod weld_export;
mod weld_figures;
mod weld_import;
#[doc(hidden)]
pub mod weld_panel;
mod weld_part_definition;
mod weld_part_hover;
mod weld_part_pictures;
mod weld_part_sketch;
pub mod weld_symbol_paint;
mod weld_wait;
pub mod wheel_hint;
pub use solidcraft_ui_kit::window_chrome;
mod wireframe_silhouettes;
pub mod worker;
pub mod workshop;
pub mod workspace;

use std::sync::mpsc::Receiver;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_viewport::{Camera, CameraAnim, StandardView};

pub(crate) use control::ControlRequest;

/// How close (radians) the camera must be to a standard axis view for the #2682 mode
/// (`auto_ortho_faces`) to snap the projection to orthographic. One degree: exact axis views
/// and Shift-snapped orbits land inside it, free orbiting does not linger in it.
pub const ORTHO_FACE_TOLERANCE: f64 = 1.0_f64.to_radians();

/// UI state that automation can read and set (`ui.set`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UiState {
    /// Effective shell mode; automation can override the saved preference for this session.
    pub layout: ui_kit::LayoutMode,
    /// Ribbon tab; SHEET METAL and the contextual SKETCH join the seven design tabs.
    pub tab: String,
    /// The toolbar tab a sketch or Assemble mode was started from; finishing goes back to it
    /// (#3250). Not saved: it only lives while a sketch or Assemble mode is open.
    #[serde(skip)]
    pub mode_return_tab: Option<String>,
    /// The folded ribbon's panels are open over the view (`ribbon_tabs_only`, #10112). Not saved:
    /// a tab click opens them, and a command starting or the pointer leaving closes them.
    #[serde(skip)]
    pub ribbon_open: bool,
    /// The Degree row of the sketch palette while Control Point Spline runs (#12323): the text
    /// typed there, kept for the next spline. Not saved: each session starts with the cubic.
    #[serde(skip)]
    pub spline_degree: String,
    /// The last degree from 1 to 9 that row held: a new Control Point Spline starts at it, also
    /// while the row holds text that is no degree (#12323). Not saved.
    #[serde(skip)]
    pub spline_degree_last: u8,
    /// The Continuity row of the sketch palette while Blend Curve runs: the level, 1 (Tangent,
    /// G1, the command's default) to 4, kept for the next blend curve. Not saved.
    #[serde(skip)]
    pub blend_curve_continuity: usize,
    /// Last contextual body/sketch, only used to select on entry.
    #[serde(skip)]
    pub ribbon_context: Option<String>,
    pub show_browser: bool,
    pub show_timeline: bool,
    pub show_grid: bool,
    pub show_navigation_bar: bool,
    pub perspective: bool,
    /// Perspective while orbiting, orthographic when the camera faces a standard axis view
    /// (#2682). Off by default; when on it decides the projection instead of `perspective`.
    pub auto_ortho_faces: bool,
    /// View angles card locks (#4581): a locked angle stays put while orbiting, turning with the
    /// arrow keys or using a 3D mouse, and its field and zero button in the card go inert.
    pub view_angles_lock_yaw: bool,
    pub view_angles_lock_pitch: bool,
    pub view_angles_lock_roll: bool,
    pub palette_open: bool,
    /// Whether sketch and Show Dimensions labels omit the design's length unit (#16315).
    /// A Sketch Palette display choice, never a saved Preferences row or geometry edit.
    #[serde(skip)]
    pub dimension_hide_design_unit: bool,
    /// Show only constraints of selected geometry in the Sketch Palette (view-only).
    #[serde(skip)]
    pub constraint_glyphs_selected_only: bool,
    /// Show the open sketch's grid on the face it lies on (#6799), which hides it otherwise: the grid
    /// is drawn under the bodies. A Sketch Palette display choice, off by default.
    #[serde(skip)]
    pub sketch_grid_on_faces: bool,
    /// Which camera to reuse when reopening an existing sketch; chosen in the Sketch Palette.
    /// The saved design and Preferences remain unchanged.
    #[serde(skip)]
    pub sketch_open_view: sketch_palette::SketchOpenView,
    /// Dark theme (the default); a preference kept between runs.
    pub dark: bool,
    /// Selection filter: kinds a click doesn't pick (`vertices`, `edges`, `faces`, `sketch`).
    pub pick_off: Vec<String>,
    /// The Render workspace's own Body / Face / Component choice: `"body"`, `"face"` or
    /// `"component"`. It is kept apart from Modelling's `pick_mode` so a Body chosen in Render
    /// does not leave Modelling picking whole bodies, nor reach the preferences file.
    pub render_pick: String,
    /// The selection shape (#4376): a drag in the view draws a freehand lasso that takes what is
    /// wholly inside it, instead of the window/crossing rectangle. Off by default.
    pub lasso_select: bool,
    /// What a click on the model picks (#4255, `select.mode`).
    pub pick_mode: solidcraft_engine::PickMode,
    /// 0: shaded with edges, 1: shaded, 2: wireframe, 3: shaded with hidden edges, 4: shaded with sharp edges, 5: shaded with faint tangents.
    pub visual_style: u8,
    /// Use the visual styles saved on individual bodies. This switch lasts for the session.
    pub use_body_styles: bool,
    /// The shading to restore when leaving Wireframe. A view opened in Wireframe
    /// starts with Shaded with edges as its return style.
    #[serde(skip)]
    pub last_shaded_style: u8,
    /// What a left drag on a part moves (`assembly.drag_scope`, the Navigation Bar's Drag): kept
    /// for the session.
    pub drag_scope: solidcraft_engine::schema::drag_scope::DragScope,
    /// Forms: the points picked and dragged are the control cage's own, drawn off the surface,
    /// instead of the points on the surface. A view setting, kept for the session; no Form saves it.
    pub forms_cage: bool,
    /// Forms, Display → Cage only, an option of `forms_cage`: the cage's faces are drawn, flat, in
    /// place of the smooth surface, as the triangles the cage editor picks, so what is drawn is what
    /// is picked (also for what is behind). While an insertion tool, a tool panel or an extrusion
    /// preview is on, or with Surface chosen, the surface is drawn; the choice stays. A combined
    /// preview waits while the cage is drawn. Kept for the session; no Form saves it.
    pub forms_cage_only: bool,
    /// A soft shadow on the ground under the model (seen from above).
    pub ground_shadow: bool,
    /// The world's up axis (Z or Y; #3): the camera, axis view, home view and ground follow it.
    pub up_axis: solidcraft_viewport::UpAxis,
    /// The agent cursor: shown, speed, follow camera (#35).
    pub agent_cursor: agent_cursor::Settings,
    /// The running tool's icon rides beside the pointer in the viewport (View settings; off by
    /// default).
    pub tool_cursor: bool,
    /// The colours picked last in any colour picker, newest first (#9234); kept between runs.
    pub recent_colors: Vec<[u8; 3]>,
}

impl UiState {
    fn shaded_style(&self) -> u8 {
        match self.visual_style {
            0 | 1 | 3 | 4 | 5 => self.visual_style,
            _ => self.last_shaded_style,
        }
    }

    fn set_visual_style(&mut self, style: u8) {
        if style == solidcraft_engine::schema::view_navigation::VisualStyle::Wireframe.index() {
            self.last_shaded_style = self.shaded_style();
        }
        self.visual_style = style;
    }

    /// Keeps the session-only fields (`#[serde(skip)]`) of `now`: `ui.set` reads the rest from
    /// JSON, which never carries them, so without this a `ui.set {perspective}` turned the Sketch
    /// Palette's display choices and the open ribbon state back to their defaults.
    pub(crate) fn keep_session_only(&mut self, now: &UiState) {
        let UiState {
            mode_return_tab,
            ribbon_open,
            spline_degree,
            spline_degree_last,
            blend_curve_continuity,
            ribbon_context,
            dimension_hide_design_unit,
            constraint_glyphs_selected_only,
            sketch_grid_on_faces,
            sketch_open_view,
            ..
        } = now;
        self.mode_return_tab.clone_from(mode_return_tab);
        self.ribbon_open = *ribbon_open;
        self.spline_degree.clone_from(spline_degree);
        self.spline_degree_last = *spline_degree_last;
        self.blend_curve_continuity = *blend_curve_continuity;
        self.ribbon_context.clone_from(ribbon_context);
        self.dimension_hide_design_unit = *dimension_hide_design_unit;
        self.constraint_glyphs_selected_only = *constraint_glyphs_selected_only;
        self.sketch_grid_on_faces = *sketch_grid_on_faces;
        self.sketch_open_view = *sketch_open_view;
        self.last_shaded_style = now.shaded_style();
    }
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            layout: Default::default(),
            tab: "MODEL".into(),
            ribbon_context: None,
            mode_return_tab: None,
            ribbon_open: false,
            spline_degree: "3".into(),
            spline_degree_last: 3,
            blend_curve_continuity: 1,
            show_browser: true,
            show_timeline: true,
            show_grid: true,
            show_navigation_bar: true,
            perspective: false,
            auto_ortho_faces: false,
            view_angles_lock_yaw: false,
            view_angles_lock_pitch: false,
            view_angles_lock_roll: false,
            palette_open: false,
            dimension_hide_design_unit: false,
            constraint_glyphs_selected_only: false,
            sketch_grid_on_faces: false,
            sketch_open_view: Default::default(),
            dark: true,
            pick_off: Vec::new(),
            render_pick: "face".into(),
            lasso_select: false,
            pick_mode: Default::default(),
            visual_style: 0,
            use_body_styles: true,
            last_shaded_style: 0,
            drag_scope: Default::default(),
            forms_cage: false,
            forms_cage_only: false,
            ground_shadow: true,
            up_axis: Default::default(),
            agent_cursor: Default::default(),
            tool_cursor: false,
            recent_colors: Vec::new(),
        }
    }
}

/// Host services injected by the app so this crate stays portable.
#[derive(Default)]
pub struct Services {
    /// HTTP for the agent chat's API agents (OpenAI-compatible and Anthropic-compatible endpoints); None: no API agents.
    pub agent_http: Option<agent_chat::backend::HttpFn>,
    /// Optional streaming (SSE) HTTP for API agents; when `None`, falls back to `agent_http`.
    pub agent_http_stream: Option<agent_chat::backend::HttpStreamFn>,
    /// Show the designs the browser keeps for itself; None: the host has no such store.
    pub browser_files: Option<Box<dyn Fn()>>,
    /// The page runs in Safari, the one browser that reports a two-finger twist (Preferences
    /// offers the twist there only, #22848).
    pub browser_safari: bool,
    /// Whether a recent design that is not in memory can be brought back by the host (the browser
    /// build remembers files it saved to the disk); None: it can't.
    pub can_restore: Option<Box<dyn Fn(&str) -> bool>>,
    /// The desktop's dark (`Some(true)`) or light preference as the host reads it, for Theme:
    /// System where the window toolkit does not report it (Linux desktops, #7944). Called every
    /// frame, so it only reads a value kept up to date elsewhere. None, or `None` from it: the
    /// window toolkit's theme.
    pub desktop_dark: Option<Box<dyn Fn() -> Option<bool>>>,
    /// Hand a design's bytes to the user as a downloaded file (name, bytes); the browser build's
    /// File > Download design. None: the host saves real files, so there is nothing to offer.
    pub download_design: Option<Box<dyn Fn(&str, &[u8]) -> Result<(), String>>>,
    /// Upload a model to EasyPrint (Printables' slicer in the browser) and answer with the address
    /// to open (`easyprint_ui`); None: this host can't, and the menu doesn't offer it.
    pub easyprint_upload: Option<easyprint_ui::Upload>,
    /// Adapter names and descriptive labels from the desktop renderer's chosen backends.
    pub graphics_adapters: Vec<(String, String)>,
    /// The graphics card saved in Preferences when the window's adapter was chosen (empty:
    /// Automatic); a card chosen since applies at the next start. None: the host did not say
    /// (tests, the browser), and the saved choice is taken as the window's.
    pub graphics_adapter_at_start: Option<String>,
    /// Graphics API that opened the current window; the saved preference applies next start.
    pub graphics_backend: Option<&'static str>,
    /// An explicit process override is controlling the API instead of the saved preference.
    pub graphics_backend_override: bool,
    /// Where the host reads the anti-aliasing preference at start (a small JSON file).
    pub graphics_path: Option<String>,
    /// The host's ordinary restart command, run only after unsaved designs are handled.
    pub graphics_restart: Option<(std::path::PathBuf, Vec<String>)>,
    /// HTTPS download to a file, with progress, for one-click updates (`update::install`).
    pub http_download: Option<update::install::HttpDownload>,
    /// HTTPS GET for the update check (`update`); None: never check (browser, tests).
    pub http_get: Option<update::HttpGet>,
    /// The browser's offer to install the web app (`install`); None: no Install button (desktop).
    pub install_app: Option<install::InstallApp>,
    /// A browser: open a document made in memory (its name, its media type, its bytes) in a new tab.
    pub open_bytes: Option<Box<dyn Fn(&str, &str, &[u8]) -> Result<(), String>>>,
    /// The folder [`Self::pick_open`] or [`Self::pick_open_many`] is asked to open in, written just
    /// before the call: the one set for Insert Design, Insert STEP or Insert Mesh (#23906). Empty,
    /// or a folder that is gone: the host's usual one. The browser has no folders.
    pub open_dialog_folder: std::rc::Rc<std::cell::RefCell<String>>,
    /// Open a file in the program the system opens its kind with (a PDF in its viewer, to print).
    pub open_path: Option<Box<dyn Fn(&str) -> Result<(), String>>>,
    /// A browser persists prepared design bytes and acknowledges them after the write ends.
    pub persist_design: Option<save_job::PersistDesign>,
    /// Open a dialog for one file of a kind (its name, its extensions): on macOS a dialog allows
    /// only the types it names, so the agent chat's files need a dialog of their own. `None`: the
    /// Open dialog.
    pub pick_file: Option<Box<dyn Fn(&str, &[&str]) -> FilePickerFuture>>,
    /// Open a dialog for several files at once (the agent chat's files): the types it names listed
    /// under its label, or any type when it names none (a coding agent reads them itself). `None`:
    /// one file, with `pick_file`.
    pub pick_files: Option<Box<dyn Fn(&str, &[&str]) -> FilesPickerFuture>>,
    /// Open one dialog for files and folders together, several at once, where the system's dialog
    /// can (macOS). `None` elsewhere: the chat offers files and folders apart.
    pub pick_files_or_folders: Option<Box<dyn Fn() -> FilesPickerFuture>>,
    /// Open a dialog asking for a folder, starting in the one given (empty: the folder last used):
    /// a plugin field's Browse button, the document library's folder, or one the agent chat
    /// attaches. `None` on the web build and when the host has no folder picker: a plugin field
    /// shows no Browse button and the text field still accepts a pasted path, the document library
    /// cannot choose a folder, and Settings › Design hides the folder settings.
    pub pick_folder: Option<Box<dyn Fn(&str) -> FilePickerFuture>>,
    /// Open a dialog for several folders at once (the agent chat's files). `None`: one, with
    /// `pick_folder`.
    pub pick_folders: Option<Box<dyn Fn() -> FilesPickerFuture>>,
    /// Ask for a file to open. The groups are what the picker offers first, the first one being
    /// what it opens on, each with the label it shows: the command's own type ([`OpenFilter::unnamed`]),
    /// or the kinds of file a person picks one of (Insert PCB), and `&[]` for designs, CAD files and
    /// meshes (#1801). The host adds the kinds of file every Open offers after them.
    pub pick_open: Option<Box<dyn Fn(&[OpenFilter]) -> FilePickerFuture>>,
    /// Ask for several files to open. Insert Mesh uses this so the dialog allows several meshes.
    /// `None`: [`Self::pick_open`] (one file).
    pub pick_open_many: Option<Box<dyn Fn(&[OpenFilter]) -> FilesPickerFuture>>,
    /// Open a dialog asking for a program (a slicer or an app), titled as given; `None` when the
    /// host has no such dialog.
    pub pick_program: Option<Box<dyn Fn(&str) -> FilePickerFuture>>,
    pub pick_save: Option<Box<dyn Fn(&str, &[&str]) -> FilePickerFuture>>,
    /// The files of the design [`Self::pick_save`] is asked for (its own and its drawings'),
    /// written just before the call. A host with no dialog to ask before a file is replaced, the
    /// browser's storage, replaces only these.
    pub save_dialog_own: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    /// Lazy background observation; `needed` arms polling, the return is cached only.
    pub reduce_transparency: Option<Box<dyn Fn(bool) -> Option<bool>>>,
    /// Bring such a design back and open it when it arrives (asks the user for access, so call it
    /// in the click that chose it).
    pub restore_file: Option<Box<dyn Fn(&str)>>,
    /// Told how the window's Save As ended, before anything else opens a file dialog, so the next
    /// dialog opens in a folder that took the file (#36253). `None`: the host remembers no folder.
    pub save_as_ended: Option<Box<dyn Fn(save_job::SaveAsEnd)>>,
    /// The system keychain, for API agents' keys; None: keys can't be stored.
    pub secrets: Option<std::sync::Arc<dyn agent_chat::backend::Secrets>>,
    /// Show a file in its folder, in the system's file manager; a folder is opened itself.
    pub show_in_folder: Option<Box<dyn Fn(&str)>>,
    /// Where the ticket server's sign-in is kept: the system keyring (the browser's storage on
    /// the web). Never a plain file.
    pub ticket_secrets: Option<std::sync::Arc<dyn agent_chat::backend::Secrets>>,
    /// HTTP to the ticket server, for problem reports and My tickets (`tickets`); None: reports
    /// open a GitHub draft instead.
    pub tickets_http: Option<tickets::Http>,
    /// HTTP for anonymous usage statistics (`usage_stats`), posting only to its one endpoint;
    /// None: nothing is sent.
    #[cfg(feature = "usage-stats")]
    pub usage_http: Option<tickets::Http>,
    /// Linux: the window system this run uses, `wayland` or `x11` (Preferences shows it, #3083).
    pub window_system: Option<&'static str>,
    /// HTTPS GET to workshop.solidcraft.io with the signature headers, for Workshop links
    /// (`workshop`); None: links are not opened (browser, tests).
    pub workshop_get: Option<workshop::HttpGet>,
}

impl Services {
    /// Streaming HTTP transport for API agents: uses `agent_http_stream` when provided, otherwise
    /// wraps `agent_http` in a non-streaming fallback so WASM, test stubs, and mocks need no
    /// changes.
    pub fn agent_http_stream_or_fallback(&self) -> Option<agent_chat::backend::HttpStreamFn> {
        self.agent_http_stream.clone().or_else(|| self.agent_http.clone().map(agent_chat::backend::http_stream_fallback))
    }
}

/// How a person opens an existing sketch. The 3D brush keeps the current camera.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchOpen {
    Edit,
    InPlace,
    KeepView,
}

/// The view before a sketch opened and the view that faced the sketch then (#7038).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreSketchView {
    pub sketch: u64,
    pub view: u64,
    pub before: Camera,
    pub facing: Camera,
}

/// Cameras left by each sketch in the active design tab. Kept in that design's slot on tab
/// switches, never shared with a different design's same-numbered feature (#18998).
#[derive(Default)]
pub(crate) struct SketchLastViews {
    /// Most recent exit, including Cancel.
    last: std::collections::BTreeMap<u64, Camera>,
    /// Most recent Finish: cancelling a later edit must not replace this camera.
    finished: std::collections::BTreeMap<u64, Camera>,
}

impl SketchLastViews {
    fn to_open(&self, sketch: u64, mode: sketch_palette::SketchOpenView) -> Option<Camera> {
        match mode {
            sketch_palette::SketchOpenView::Face => None,
            sketch_palette::SketchOpenView::Last => self.last.get(&sketch).copied(),
            sketch_palette::SketchOpenView::LastFinished => self.finished.get(&sketch).copied(),
        }
    }

    pub(crate) fn closed(&mut self, sketch: u64, cam: Camera, finished: bool) {
        self.last.insert(sketch, cam);
        if finished {
            self.finished.insert(sketch, cam);
        }
    }

    pub(crate) fn forget(&mut self, sketch: u64) {
        self.last.remove(&sketch);
        self.finished.remove(&sketch);
    }

    pub(crate) fn retain_existing(&mut self, exists: impl Fn(u64) -> bool) {
        self.last.retain(|id, _| exists(*id));
        self.finished.retain(|id, _| exists(*id));
    }
}

/// The active component (and placement) before a sketch opened inside another one (#8127), and
/// the component the sketch opened in.
#[derive(Clone, Debug, PartialEq)]
pub struct PreSketchComponent {
    pub sketch: u64,
    pub component: u64,
    pub path: Option<Vec<u64>>,
    pub opened_in: u64,
}

/// The active component (and placement) before a feature row inside a placed component was
/// double-clicked in the Browser, which activates the feature's own component (#12720), and the
/// component the editor opened in.
#[derive(Clone, Debug, PartialEq)]
pub struct PreEditComponent {
    pub feature: u64,
    pub component: u64,
    pub path: Option<Vec<u64>>,
    pub opened_in: u64,
}

/// Which late UI handler has first refusal of this frame's Escape. Reserving input
/// is distinct from having performed cancellation (`esc_handled`).
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum EscapeOwner {
    Dialog,
    Overlay,
}

/// The viewport's pipelines, compiled off the window's thread ([`SolveApp::build_wgpu_split`]) and
/// waiting for [`SolveApp::adopt_wgpu`].
pub struct WgpuBuilt {
    built: solidcraft_viewport_egui::Built,
    /// Whether the scene is drawn offscreen (the view's blur reads it then).
    blur: bool,
    /// The anti-aliasing check failed at the asked samples and passed at 1x.
    msaa_fallback: bool,
}

/// The portable preferences last built for a save ([`SolveApp::try_prefs`]), with what they
/// were built from.
pub(crate) struct PortablePrefs {
    layout: Option<Value>,
    inputs: panel_runtime::PortableInputs,
    portable: Option<Value>,
    /// How many times they have been built (a reused build does not count).
    pub(crate) builds: u64,
}

/// Lost graphics devices replaced in this session without a restart (the desktop host's own
/// window runner does that; `SolveApp::graphics`).
#[derive(Clone, Copy, Debug, Default)]
pub struct GraphicsRecovery {
    /// Lost devices replaced so far.
    pub replaced: u32,
    /// The session draws on the software renderer since a replacement.
    pub software: bool,
    /// `ui.gpu_fixture lose_device`: the host destroys the window's device on its next frame.
    pub lose_device: bool,
}

pub struct SolveApp {
    notice_frame: notice_host::NoticeFrame,
    ui_runtime: ui_intent::Runtime<SolveApp>,
    module_presentation: module_host::DesktopState,
    /// Common panel foundation, internal opt-in; stays on the app across document tabs.
    pub(crate) panel_runtime: Option<panel_runtime::AppPanelRuntime>,
    /// Current immutable geometry while production content borrows the app.
    pub(crate) panel_content_frame: Option<panel_runtime::HostFrame>,
    pub(crate) panel_layout_preferences: panel_runtime::PanelLayoutPreferences,
    pub blur: blur::State,
    pub(crate) blur_session: blur::Session,
    /// Draws the still drawing sheet once into a texture on the window's GPU (#32723): None without a
    /// device, or where the window's target is sRGB.
    pub(crate) mesh_pictures: Option<gpu::mesh_picture::MeshPictures>,
    pub(crate) viewport_status: ui_kit::StatusPresentation,
    pub(crate) viewport_status_fixture: viewport_status_fixture::Fixture,
    pub(crate) forms_prototype: Box<forms_prototype::State>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) browser_form_check: Option<std::rc::Rc<dyn forms_prototype::BrowserCheckHost>>,
    /// The web app's worker that evaluates history commands ahead of the page
    /// ([`deferred::BrowserAheadHost`]); the desktop uses a thread.
    #[cfg(target_arch = "wasm32")]
    pub(crate) browser_ahead: Option<std::rc::Rc<dyn deferred::BrowserAheadHost>>,
    /// Compact browser embed: retain model panels and joint controls without application chrome.
    pub embedded: bool,
    /// Editing embed (#8517): the host page owns the files and the window's chrome. No
    /// application bar, no start page, no New/Open/Save/Close or Preferences shortcuts; the
    /// ribbon, browser, timeline and properties stay, and the host reads and replaces the
    /// design through `document.export` / `document.import`.
    pub embed_editor: bool,
    pub session: Session,
    pub ui: UiState,
    pub(crate) shell: shell::State,
    pub cam: Camera,
    /// A view change in progress (axis view, Home, Fit); any mouse navigation cancels it.
    pub cam_anim: Option<CameraAnim>,
    pub(crate) sketch_camera_target: Option<Camera>,
    pub(crate) sketch_notices: sketch_notice::State,
    pub(crate) prepared_edit_starts: std::collections::BTreeMap<u64, String>,
    pub(crate) sketch_finish_processing: bool,
    /// Session and sketch whose plane field is hovered.
    pub(crate) hovered_sketch_plane: Option<(u64, u64)>,
    /// Operation serial, session and sketch for a pending Finish from the plane field.
    redefine_after_finish: Option<(u64, u64, u64)>,
    pub(crate) sketch_refreshes: std::collections::BTreeMap<u64, sketch_view::ModelRefresh>,
    pub(crate) stopped_sketch_refreshes: std::collections::BTreeSet<u64>,
    pub(crate) sketch_edit_sequences: std::collections::BTreeMap<u64, u64>,
    pub(crate) view_ribbons: std::collections::BTreeMap<(u64, u64), workspace::ViewRibbon>,
    /// The custom view navigator's body (kept with the preferences).
    pub view_gizmo: view_gizmo::State,
    /// Seconds since start, as of this frame.
    pub now: f64,
    /// How far apart the frames are, to know when the computer woke up.
    pace: resume_ui::Pace,
    /// The views around opening the open sketch. Leaving it goes back to the earlier one as the
    /// "When a sketch ends" preference says (#7038).
    pub pre_sketch_cam: Option<PreSketchView>,
    /// Per-sketch last and last-finished views of this design tab (not saved into the model).
    pub(crate) sketch_last_views: SketchLastViews,
    /// The command now running named the view to open its sketch in, so that view turns to face it.
    sketch_view_named: bool,
    /// The view from before Extrude turned it to isometric (#9176); the view goes back to it when
    /// the dialog closes, as the "and back when it closes" preference says.
    pub pre_extrude_cam: Option<Camera>,
    /// The view a command that ends an open sketch was clicked in (#10571), taken before the
    /// sketch's own end turns the view: that turn must not become the view Extrude goes back to.
    pre_command_cam: Option<Camera>,
    /// The component active before Edit Sketch activated the one the sketch is in (#8127);
    /// leaving the sketch makes it active again.
    pub pre_sketch_component: Option<PreSketchComponent>,
    /// The component active before a Browser double-click activated the one a feature is in
    /// (#12720); the end of that feature's editor makes it active again.
    pub pre_edit_component: Option<PreEditComponent>,
    /// A feature dialog waiting while the sketch it asked for is drawn (New Sketch, #6383).
    pub inline_sketch: Option<command_sketch::InlineSketch>,
    pub services: Services,
    file_picker: Option<file_picker::Pending>,
    /// A slicer started alone and waited for before the file is sent (Send to Slicer).
    pub(crate) slicer_wait: Option<dialogs_save_mesh::SlicerWait>,
    /// Send to App: the programs just started, whose early exits are read without blocking the window.
    pub(crate) app_exits: Vec<dialogs_save_mesh::AppExit>,
    /// Open with EasyPrint: the upload in flight and the question before the first one.
    pub(crate) easyprint: easyprint_ui::State,
    /// Install plugin…: the plugin waiting for the user's answer.
    pub(crate) plugin_install: plugin_install::State,
    /// Plugin updates found at start, and the one being downloaded or reviewed.
    pub(crate) plugin_updates: plugin_updates::State,
    /// A Workshop link being looked up, downloaded or asked about (`workshop`).
    pub(crate) workshop: workshop::State,
    /// What an importer plugin could not carry over from the file it just opened.
    pub(crate) import_report: Option<import_report::Shown>,
    /// A Save or Save As being written on a worker (see [`save_job`]).
    saving: Option<save_job::Saving>,
    /// The agent's `engine.batch` being run, while it runs, when the save it ends with may be
    /// written on the worker (`control::handle_saving_off_thread`).
    batch_save_caller: Option<save_job::BatchCaller>,
    /// The tab opened for the batch running now, whose first step starts another design over
    /// unsaved work (`control::batch_beside`).
    batch_beside: Option<documents::Beside>,
    /// The files Also save as STL, 3MF and STEP is writing beside designs just saved (see
    /// [`also_export`]).
    also_exports: Vec<also_export::Running>,
    host_saves: Vec<save_job::HostSaving>,
    host_save_left_dirty: std::collections::HashSet<u64>,
    /// A signature check running on a worker (see [`verify_job`]).
    verifying: Option<verify_job::Verifying>,
    /// A Thickness analysis measuring beside the window ([`thickness_job`]).
    pub(crate) thickness_measuring: Option<thickness_job::Measuring>,
    /// The kept measurements as the Measure window lists them ([`kept_measurements`]).
    kept_measurements: kept_measurements::Kept,
    /// The drawing views being drawn on workers (see [`drawing_jobs`]).
    drawing_jobs: Vec<drawing_jobs::Drawing>,
    /// Check Drawing checking beside the window ([`drawing_check_job`]).
    drawing_check: Option<drawing_check_job::Checking>,
    /// A dropped check's worker, still running.
    drawing_check_dropped: Option<std::sync::mpsc::Receiver<drawing_check_job::Checked>>,
    /// What STEP options says the file will leave out ([`step_pmi_preview`]).
    step_pmi_preview: step_pmi_preview::Preview,
    /// A drawing being read for the Insert SVG/DXF window, on a worker (see
    /// [`dialogs_insert_drawing`]); the operations panel shows it while it runs.
    pub(crate) insert_read: Option<dialogs_insert_drawing::InsertRead>,
    /// A file dropped on the window that the next Open dialog answers with, without showing: a
    /// dropped SVG starts Insert SVG or File Open as if it had been picked there (#34522). It is
    /// set only for that one [`Self::start`] and cleared straight after it.
    pub(crate) dropped_pick: Option<String>,
    /// A drop's command is being started: the drawing it reads, and its placement window, are
    /// marked as dropped ([`dialogs_insert_drawing::dropped_placing`]).
    pub(crate) starting_drop: bool,
    /// That drawing being measured again for a new Resolution, also on a worker.
    pub(crate) insert_remeasure: Option<dialogs_insert_drawing::Remeasure>,
    pub viewport: viewport::ViewportState,
    pub render_workspace: render_workspace::State,
    pub drawing_workspace: drawing_workspace::State,
    pub tool: Option<tools::Tool>,
    pub(crate) ink_color: Option<[u8; 3]>,
    pub(crate) ink_diameter: f64,
    pub(crate) ink_sketches: std::collections::BTreeMap<u64, u64>,
    pub dialog: Option<dialogs::Dialog>,
    /// The joint dialogs' picked and hovered snaps ([`dialogs_assembly::picked_snap`]).
    pub(crate) snaps: dialogs_assembly::SnapMemo,
    /// Face matching in Joint, remembered only while this app instance is running.
    pub(crate) joint_match_faces: bool,
    /// Each command dialog's options and values as last applied (this session only).
    pub(crate) remembered_commands: Vec<dialogs::RememberedCommand>,
    /// The settings of the last weld of each type, without its place (this session only).
    pub(crate) last_welds: Vec<solidcraft_engine::doc::weld::WeldSettings>,
    /// Radius of the last new Fillet applied this session, for the next new Fillet dialog.
    pub(crate) last_fillet_radius: String,
    /// Font and height of the last text the Text tool placed this session, for the next one.
    pub(crate) last_text: Option<sketch_text::LastText>,
    /// The Flange window's last Profile Sketch choice for a new edge flange, read once from
    /// egui's persisted memory (where it is kept across sessions) when the window first draws.
    pub(crate) flange_profile_sketch: Option<bool>,
    /// The Change Parameters window, when open.
    pub params: Option<params_dialog::ParamsDialog>,
    /// The Design Properties window, when open.
    pub design_properties: Option<design_properties::DesignProperties>,
    /// A design file to draw and the drawing file already beside it, while New Drawing File asks
    /// whether to open that drawing or make another (`new_linked`).
    pub existing_drawing: Option<(String, String)>,
    /// The design New Drawing File opens and the drawing file to keep its new drawing in, until the
    /// design is shown (`new_linked::after_open`).
    pub pending_drawing_file: Option<(String, String)>,
    /// The Sketch report window (`sketch.inspect` from the ribbon), when open.
    pub sketch_report: Option<sketch_report::SketchReport>,
    /// The Inspect Design window, when it is open (#20662).
    pub design_report: Option<design_report::DesignReport>,
    /// The Bill of Materials window, when open.
    pub bom: Option<bom_panel::BomPanel>,
    material_card_review: Option<material_card_review::ReviewWindow>,
    /// Context menus, rename box and Properties window.
    pub menu: context_menu::MenuState,
    /// Mouse gestures: the ring of tools and its customization window.
    pub gesture: mouse_gesture::State,
    /// Browser tree state (reveal, groups being edited, occurrence moves).
    pub tree: browser::TreeState,
    /// A saved design copied for insertion into another open document.
    pub linked_design_clipboard: Option<String>,
    /// The S box (command search at the cursor): recent and pinned commands.
    pub sbox: shortcut_box::ShortcutBox,
    /// Keyboard shortcuts the user changed.
    pub keymap: keymap::Keymap,
    /// The Help menu and the About window.
    pub help: help::HelpState,
    /// Every status message of this run, for the Messages window ([`messages`], #2763).
    pub messages: messages::Messages,
    /// An editable local issue draft and optional captured app frame.
    pub issue_report: issue_report::ReportState,
    /// Review pins over the view (`view.review`); window state, never saved in the design.
    pub(crate) review: review_pins::State,
    /// Problem reports on the ticket server: sign-in, sending, the offline queue.
    pub tickets: tickets::Tickets,
    /// The Crash Reports window.
    pub crashes: crash_ui::CrashUi,
    /// The update check and its window (`update`).
    pub updater: update::Updater,
    /// What this computer's administrator set (`policy`). The host loads it at start; the default
    /// is an unmanaged computer.
    pub policy: policy::Policy,
    /// Anonymous usage statistics (`usage_stats`): what is kept and the report on its way.
    #[cfg(feature = "usage-stats")]
    pub usage: usage_stats::UsageStats,
    /// Safari's steps for installing the web app, while their window is open (`install`).
    pub install_steps: Option<install::Steps>,
    /// Toolbar buttons the user pinned, removed or reordered.
    pub toolbar_custom: toolbar_custom::ToolbarCustom,
    /// Named settings profiles (#6237).
    pub settings_profiles: settings_profiles::Profiles,
    /// The library places every session reads, and their scans (#12982).
    library_places: library_places::Places,
    /// Preferences kept between runs, and their window.
    pub preferences: prefs::Prefs,
    pub prefs_window: prefs::PrefsWindow,
    /// The slicers the Save as mesh dialog offers.
    pub slicer_menu: dialogs_save_mesh::SlicerMenu,
    pub preview: preview::PreviewState,
    /// OK pressed on a feature that takes a while: its evaluation runs off the window thread.
    pub applying: Option<dialogs::Applying>,
    pub(crate) editing_state: Option<dialogs::EditingState>,
    /// A linked component's design edited in place, with its assembly around it.
    pub edit_in_place: edit_in_place::EditInPlace,
    pub(crate) pending_feature_edit: Option<feature_edit::PendingFeatureEdit>,
    /// The feature being reopened from a click and where, until its dialog opens (UI state only).
    edit_anchor_hint: Option<(u64, cad_values::Vec3)>,
    /// The open feature window's check of what its material does (#6901).
    pub op_check: op_auto::OpCheck,
    /// The open window's Cut, evaluated beside it to say when it leaves a closed cavity (#35111).
    pub cut_check: op_auto::OpCheck,
    /// A command recomputing the history (the marker moved, undo) computing off the window
    /// thread, and those asked for meanwhile ([`deferred`]).
    pub deferred: Option<deferred::Deferred>,
    /// Since when (ms) commands of the active design wait for a weld's bead, or behind one that does
    /// ([`weld_wait`]); they stand in `deferred_queue`.
    pub(crate) weld_wait: Option<f64>,
    /// The command being run waits for no bead: a program's, the queue's own, a frame of a drag.
    pub(crate) runs_now: bool,
    /// Commands of the active design that Undo took out of the queue, for Redo ([`weld_wait`]).
    pub(crate) weld_undone: Vec<weld_wait::Undone>,
    /// The animations being saved beside the window, each with its file ([`dialogs_motion::tick_animations`]).
    pub(crate) animations: Vec<(String, motion_study_job::Beside<serde_json::Value>)>,
    /// The parts of the active design shown where a drag brought them, while the move waits ([`weld_drag`]).
    pub(crate) weld_ahead: weld_drag::Ahead,
    /// Save All was asked for while a move in some tab waits for a weld's bead: it is done after them.
    pub(crate) save_all_waits: bool,
    /// Commands waiting their turn, each with its operation's serial ([`operations::serial`]).
    pub deferred_queue: Vec<(String, Value, u64)>,
    /// The copies of a paste that landed with the one before them, and their replies, until each is
    /// finished in turn.
    pub(crate) landed_with: Vec<((String, Value, u64), Value)>,
    /// Dimension values whose change computes off the window thread, their boxes waiting for the
    /// outcome ([`dim_view::Waiting`], #29138).
    pub(crate) dim_waiting: Vec<dim_view::Waiting>,
    /// A save asked for from inside a text box, until the box's value is in ([`save_typed`]).
    pub(crate) save_typed: Option<save_typed::SaveTyped>,
    /// Links being broken off the window thread, or waiting their turn ([`break_links`], #37964).
    pub(crate) breaking_links: Vec<break_links::BreakLinks>,
    /// Pastes whose copies compute off the window thread, or wait their turn ([`paste_job`], #35940).
    pub(crate) pastes: Vec<paste_job::Paste>,
    /// A part drag's release computing off the window thread ([`joint_drag::Released`]).
    pub(crate) released: Option<joint_drag::Released>,
    /// Commands asked for while a tab showed its saved model during a rebuild, each with that
    /// tab: they run, in order, once the rebuilt design is in it ([`file_load::run_after_rebuild`]).
    pub(crate) rebuild_queue: Vec<(u64, String, Value)>,
    /// A feature started from a sketch while the marker rolls back, and that sketch: it starts
    /// once the marker is back.
    pub start_after_roll: Option<(String, Option<u64>)>,
    /// The ribbon tab before the current `start` moved it to the command's home tab. A command
    /// that starts nothing (refused with a parameter or status error) puts it back (#10540).
    pub(crate) command_tab_before_start: Option<String>,
    pub(crate) timeline_playback: Option<timeline::Playback>,
    pub(crate) pick_history: Option<timeline_pick::Panel>,
    /// A delete's check of what it takes with it or breaks, computing off the window thread
    /// ([`deferred::DeleteCheck`], #2678).
    pub delete_check: Option<deferred::DeleteCheck>,
    /// How long OK waits for a feature before computing it off the window thread, saying so;
    /// `None`: it waits as long as it takes (headless use, tests). The desktop app sets it.
    pub apply_off_thread: Option<std::time::Duration>,
    /// While an agent's batch runs here: the answers of the readings it starts with, computed
    /// ahead on a copy ([`control_job::ReadAnswers`]), which those steps take rather than
    /// computing them on the window thread.
    pub(crate) read_answers: Option<std::sync::Arc<control_job::ReadAnswers>>,
    /// One bounded native render proof/retirement owner, independent of tab state.
    /// Boxed: about 60 KB, a quarter of the app, which tests keep on the stack several times over.
    pub(crate) render_preparation: Box<render_workspace::prepare::State>,
    /// Tests: work started off the window thread (a feature's evaluation, a Properties
    /// measurement) waits for this before it reports done.
    #[cfg(test)]
    pub(crate) apply_gate: Option<std::sync::Arc<std::sync::Mutex<std::sync::mpsc::Receiver<()>>>>,
    /// The last command started interactively (id, label), for Repeat.
    pub last_command: Option<(String, String)>,
    /// Bodies copied with Copy (by name), pasted into the active component by Paste.
    pub copied_bodies: Vec<String>,
    pub(crate) copied_ink: Vec<solidcraft_engine::schema::sketch_3d::CopiedInk>,
    /// Text a copy left for the system clipboard, written on the next frame (so a paste event
    /// follows: the window system sends one only while the clipboard holds text).
    pub(crate) clipboard_text: Option<String>,
    /// Component placements copied with Copy (by path): Paste places new instances of them in
    /// the active component, Paste New (Ctrl+Shift+V) independent copies.
    pub copied_placements: Vec<Vec<u64>>,
    /// Components, timeline features and bodies cut with Cut: they stay until Paste moves them
    /// into a component.
    pub cut: edit_clipboard::CutSet,
    /// Counts copies and cuts in every open design: the last one is what pastes.
    pub clipboard_stamp: u64,
    /// The copy or cut this design made last (`clipboard_stamp` then): when it isn't the last
    /// one, what this design copied is stale and another design's copy pastes.
    pub own_clipboard_stamp: u64,
    /// The bodies (or components) the last copy or cut took, with the design they were in, to
    /// paste into another design (`component.paste_from_design`).
    pub foreign_copy: Option<std::sync::Arc<solidcraft_engine::ForeignCopy>>,
    /// The sketch geometry the last copy or cut took, when it was sketch geometry: a sketch of
    /// another design pastes it (#9258).
    pub foreign_sketch_clip: Option<solidcraft_engine::cmd::sketch_clipboard::SketchClip>,
    /// Esc was already acted on this frame (by the shortcuts), so later handlers skip it.
    pub esc_handled: bool,
    pub(crate) escape_owner: Option<EscapeOwner>,
    /// When Esc was last pressed (input time): a second press soon after finishes the sketch.
    pub last_escape: Option<f64>,
    pub status: Option<(String, f64, bool)>,
    /// Interactive tool guidance is presented only where the tool receives input.
    pub(crate) status_is_tool_hint: bool,
    /// The status message offers Undo (a click on it undoes the last step), as after an automatic stand-up.
    pub status_undo: bool,
    /// The status message is a refused JSON save of a design with binary data in it, and offers
    /// Save as .sc, so that data is never left out.
    pub status_save_sc: bool,
    /// The last toast is about a body kept as it was saved, and offers the rebuilt one.
    pub status_use_rebuilt: bool,
    /// The bodies it names, to switch those alone; empty for every kept one.
    pub(crate) status_rebuilt_bodies: Vec<String>,
    /// The mesh body the status message refuses: the toast offers Convert Mesh on it ([`mesh_refusal`]).
    pub(crate) status_refused_mesh: Option<String>,
    /// The design (by session and revision) last looked at for an edit a kept body ignores.
    pub(crate) kept_seen: Option<(u64, u64)>,
    /// The status message that came at this time stays until it is dismissed, instead of going
    /// after a few seconds (an export that left bodies out).
    pub status_sticky_at: Option<f64>,
    /// The clock the status message ages on, in ms ([`SolveApp::status_now_ms`]): `None` is the
    /// wall clock. The scenario harness sets it to its own frame clock, so a message lasts the
    /// same number of frames however slowly they run.
    pub status_clock_ms: Option<f64>,
    pub quit_requested: bool,
    /// The host is closing the app, asked or not ([`SolveApp::force_close`]).
    close_forced: bool,
    /// How long quitting has waited for queued view memories (`view_memory::quit_may_proceed`).
    quit_wait: std::cell::Cell<view_memory::QuitWait>,
    /// Autosave into the recovery folder (the desktop app turns it on).
    pub autosave: Option<recovery_ui::Autosaves>,
    /// Lock files next to the open designs (the desktop app turns them on; #5467).
    pub locks: Option<open_elsewhere::Locks>,
    /// Opens waiting for "this design is open elsewhere" to be answered, first asked first.
    pub lock_prompts: Vec<open_elsewhere::LockPrompt>,
    /// The answer of the thread that looks at the read-only-on-disk designs again on window focus
    /// (#42728), until it comes.
    pub writable_check: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    /// A Save waiting for "the file changed on disk" to be answered.
    pub disk_prompt: bool,
    /// Update Links, Open Linked Design or Reload from file waiting for a network server to be allowed.
    pub network_prompt: Option<network_prompt::NetworkPrompt>,
    /// The servers an action needs are being looked up, before the question about them.
    #[cfg(not(target_arch = "wasm32"))]
    network_look: network_prompt::Look,
    /// Designs just opened whose out-of-date links are in other folders, asking whether to load
    /// them: one question per design, shown while its tab is.
    pub link_folders_prompt: Vec<link_folders_prompt::LinkFoldersPrompt>,
    /// Links held back by Not now, by design ([`solidcraft_engine::Session::uid`]) and component:
    /// not read by themselves, nor asked about again, until their folder is allowed.
    pub link_folders_held: Vec<(u64, u64)>,
    /// Designs left by crashed apps, offered for recovery.
    pub recoverable: Vec<solidcraft_engine::recovery::Entry>,
    /// The recovery folder holding this launch's reopen-guard marker (#5064); `None` when
    /// there is no recovery folder. A reopened design that finishes opening is taken off it.
    pub reopen_guard_dir: Option<std::path::PathBuf>,
    /// Discard all was clicked in the recovery window: its confirmation is showing (#9299).
    pub recovery_discard_all: bool,
    /// The selection's measurement in the view's corner (#7000).
    pub(crate) quick_measure: quick_measure::QuickMeasure,
    /// Finding a section's cut faces for the picks and the highlight (#6620).
    pub(crate) cut_faces: cut_face::Finder,
    /// An STL or OBJ file waiting for the unit its coordinates are in (`mesh_units`).
    pub mesh_units: Option<mesh_units::Ask>,
    /// A STEP, IGES, FreeCAD, Rhino or glTF file waiting for its import options (`import_options`).
    /// Add Drawing Revision's window, while it is open.
    pub revision_dialog: Option<revision_dialog::AddRevision>,
    /// Import Weld Points' window, while it is open.
    pub(crate) weld_import: Option<weld_import::ImportWeldPoints>,
    pub import_options: Option<import_options::Ask>,
    /// Files waiting for the current import dialog, in the order they were received.
    pub(crate) import_options_waiting: std::collections::VecDeque<import_options::Prompt>,
    /// The picks of several files in File > Open that wait for a file's answer.
    pub(crate) open_picks: Vec<import_options::Pick>,
    /// A linked design waiting for the configuration chosen in its saved file.
    pub(crate) insert_design_options: Option<insert_design_options::Ask>,
    /// Keep its components, as last chosen in Insert Design's panel (`dialogs_insert_design`):
    /// a paste of a copied occurrence brings its design the same way. Off at start; not saved.
    pub(crate) insert_design_keeps_components: bool,
    /// The Plugins menu and the open plugin entry dialog (`plugin_menu`).
    pub(crate) plugin_menu: plugin_menu::State,
    /// Running live plugin screens (`screen@0.1`) and where their faces are.
    pub(crate) plugin_screens: plugin_screens::State,
    /// The view background a plugin draws (`shaders@0.1`), when one is chosen.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) plugin_shaders: plugin_shaders::State,
    /// The ribbon and panel tint a plugin gives (`shaders@0.2`), when one is chosen.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) plugin_tint: plugin_tint::State,
    /// The panel shader a plugin draws (`shaders@0.2`), when one is chosen.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) plugin_panels: plugin_panels::State,
    /// The colour themes plugins offer (`themes@0.1`), read again when the plugins change.
    pub(crate) plugin_themes: plugin_themes::State,
    /// The bodies of a just-opened Y-up file, offered to be stood up (`stand_up`).
    pub stand_up: Option<Vec<String>>,
    /// The placement of the component that file came in as: the offer turns it.
    pub stand_up_occurrence: Option<u64>,
    /// Original file digest for the pending stand-up answer.
    pub stand_up_digest: Option<String>,
    /// The file's header names an exporter that saves Y up (SolidWorks): the offer says so.
    pub stand_up_reason: bool,
    /// The file brought more than one body or a component tree: the offer says "assembly".
    pub stand_up_assembly: bool,
    /// The offer is the small note over the view, not the dialog (a file from a program not known
    /// to save Y up, Preferences › Design, #7717).
    pub stand_up_note: bool,
    /// When the note was first drawn (the window's clock), or since the pointer was last on it; it
    /// goes after `stand_up::NOTE_SECONDS`.
    pub stand_up_note_since: Option<f64>,
    /// An offer to stand bodies up that waits for their estimate (`stand_up::tick`).
    pub(crate) stand_up_later: Option<stand_up::Later>,
    /// The anti-aliasing sample counts the scene colour/depth formats support (empty without a GPU).
    pub msaa_supported: Vec<u32>,
    /// The anti-aliasing choice the 3D view was set up with; another one chosen since applies at
    /// the next start. None: the host did not say (tests), and the choice is taken as the view's.
    pub msaa_at_setup: Option<u32>,
    /// The startup check selected 1x; Graphics explains the workaround.
    pub msaa_compatibility: bool,
    /// Startup fallback diagnostic, also shown in Graphics preferences.
    pub graphics_fallback: Option<String>,
    /// Settings put back at start because they kept SolidCraft from starting, one line each,
    /// shown until dismissed (`prefs::show_reset_notice`).
    pub settings_reset: Vec<prefs::SettingReset>,
    /// The last command was a big operation: autosave after it.
    pub big_operation: bool,
    /// Autosave interval (minutes; 0 = only after big operations). A preference.
    pub autosave_minutes: f64,
    /// The application bar is the window's title bar (Windows, Linux: no OS decorations).
    pub custom_titlebar: bool,
    /// The OS hit test already offers the resize border ([`titlebar`]; the Windows desktop app),
    /// so no egui resize zones are laid out.
    pub native_resize_border: bool,
    /// macOS: the traffic lights sit over the application bar's left end.
    pub integrated_titlebar: bool,
    /// The desktop host installed native menus alongside the application bar controls.
    pub native_file_menu: bool,
    /// Where the application bar puts search, Report a bug and the version (set by the host).
    pub header: toolbar::HeaderLayout,
    /// Build bodies' display meshes on the CPU even where the GPU could (safe mode). Read by
    /// [`SolveApp::set_wgpu`].
    pub cpu_meshing: bool,
    /// This launch runs in safe graphics mode (set by the desktop host after a launch that failed
    /// to come up or lost its device): ambient occlusion, blur behind panels, studio shading and
    /// the GPU path tracer stay off whatever the saved settings say, and the view says so in one
    /// line with a Try full graphics button ([`safe_graphics`]).
    pub safe_graphics: bool,
    /// The desktop host's graphics start-up test failed (now or as kept), so this launch draws on
    /// the software renderer; the view says so with Try again ([`safe_graphics`]).
    pub graphics_probe_failed: bool,
    /// Lost graphics devices replaced in this session, as the desktop host reports them, and the
    /// `ui.gpu_fixture` test request.
    pub graphics: GraphicsRecovery,
    /// The safe graphics line (or the start-up test's) was closed for this launch.
    pub safe_graphics_dismissed: bool,
    /// Try full graphics was clicked: the next start uses full graphics (the line offers a restart).
    pub safe_graphics_full_next: bool,
    /// Preferences › Graphics › Start in safe graphics mode, for the next launch only.
    pub safe_graphics_next: bool,
    pub frame_ms: f64,
    /// The viewport's frame-rate readout ([`frame_rate`]).
    pub frame_rate: frame_rate::FrameRate,
    /// The operations under way, in the view's corner ([`operations`]).
    pub operations: operations::Panel,
    pub synthetic: Vec<egui::Event>,
    /// The window's time and the time egui was given in the last frame that took queued input
    /// ([`SolveApp::synthetic_input`]); none between bursts.
    synthetic_clock: Option<(f64, f64)>,
    /// Whether this frame's control-channel input began a primary gesture.
    synthetic_primary_press: bool,
    /// Whether this frame's input came from [`SolveApp::synthetic`], in whole or in part.
    pub(crate) scripted_input: bool,
    /// The modifiers of the synthetic press in progress (a Ctrl-drag keeps Ctrl while it moves).
    pub synthetic_mods: egui::Modifiers,
    /// A click that came in the same frame as typing before it, or what came after Esc or the end of
    /// a size arrow's pull there, held for the next frame.
    held_click: Vec<egui::Event>,
    control_click: control_click::ControlClick,
    /// The platform's pointers with their source kept (mouse, pen, eraser, touch), followed from
    /// frame to frame (`input_sources`, docs/input-sources.md).
    pub pointers: input_sources::Pointers,
    /// What the pen's buttons with a job are doing (`pen_buttons`).
    pub(crate) pen_buttons: pen_buttons::State,
    /// Optional platform permission request for the pen descriptor.
    pub pen_detector: pen_detection::Detector,
    /// Pen-tip release positions from the platform, for this frame and for a held click.
    pen_release: Option<egui::Pos2>,
    /// Touchscreen navigation as the last frame left it (`pencil::pen_turns_on_touch`).
    touch_nav_seen: Option<bool>,
    /// A pen tip has touched since the app started: the pen does the tools' work, so fingers move
    /// the view during a tool or a dialog too (`navigation::handle`).
    pub(crate) pen_seen: bool,
    /// The desktop app reads a pen as a pen here (the X11 reader runs); the web app always does.
    pub desktop_pen_reader: bool,
    held_pen_release: Option<egui::Pos2>,
    held_pen_line_press: Option<egui::Pos2>,
    /// The pen contact whose bare tip press goes on from the last frame (`Pointers::bare_tip_press`).
    tip_pressing: Option<i64>,
    /// egui's click distance before a pen press widened it, to put back when the press ends.
    click_dist_before_pen: Option<f32>,
    /// A synthetic press is held: its drag never moves the real cursor (`navigation::wrap_cursor`).
    pub(crate) synthetic_press: bool,
    /// The synthetic buttons held, one bit per `egui::PointerButton`.
    synthetic_buttons: u8,
    /// The preset the user chose, while the Touchpad preset stands in for it (`touchpad_auto`).
    pub(crate) touchpad_borrowed: Option<String>,
    /// A bracketed touchpad swipe goes on (`touchpad_auto`).
    touchpad_swiping: bool,
    control_rx: Option<Receiver<ControlRequest>>,
    /// The app's control channel turned on and off from the settings ([`control_switch`]).
    pub control_switch: control_switch::ControlSwitch,
    /// Control requests that change the design, held while a file loads or an agent's design
    /// change computes.
    control_held: std::collections::VecDeque<ControlRequest>,
    /// A request on the active design waits held for the SMLib checks the window's last refresh
    /// left running ([`SolveApp::control_checks_wait`], #29136): newer requests on the active
    /// design wait held behind it until the held requests have had their turn, so they run in the
    /// order they came, as when the window waited for the checks. A request for a design in
    /// another tab, or one that only lists the open designs, does not read the design being
    /// checked: it is taken and answered meanwhile.
    control_checks_waiting: bool,
    /// An agent's design change computing off the window thread ([`control_job`]).
    control_job: Option<control_job::ControlJob>,
    control_joint_drive: control_joint_drive::State,
    /// Deferred `assistant.wait` requests waiting for an Assistant tab to settle or time out (#24085).
    pub(crate) assistant_waits: Vec<agent_chat::bridge::PendingWait>,
    /// Replies of agents' commands run after computing off the window thread, on their way to
    /// the agent ([`control_job`]): each is passed on as it comes, its outcome noted.
    agent_replies: Vec<(std::sync::mpsc::Receiver<serde_json::Value>, std::sync::mpsc::Sender<serde_json::Value>)>,
    /// Agent exports computing on copies of the design.
    control_answering: Vec<control_job::ControlJob>,
    /// Per-tab Assistant tool queue and off-thread jobs; swapped with [`documents::DocSlot`]
    /// on tab switch so per-tab chats keep running independently in the background.
    pub(crate) chat_jobs: deferred::ChatJobs,
    /// Native Form CAD reads awaiting an immutable input or a bounded answer slot.
    #[cfg(not(target_arch = "wasm32"))]
    control_form_validation: std::collections::VecDeque<control_job::FormValidationRequest>,
    /// Plugin state kept between frames. New plugin state goes in [`app_plugins::State`].
    pub(crate) plugins: app_plugins::State,
    plugin_slots: plugin_slots::State,
    pub(crate) plugin_workspaces: plugin_workspaces::State,
    /// The agent cursor acting out control requests.
    pub agent: agent_cursor::AgentCursor,
    /// The agent chat panel (docs/design/in-app-agent-chat.md).
    pub agent_chat: agent_chat::AgentChat,
    /// Making SolidCraft available to the AI apps installed here ([`ai_connect`]).
    pub ai_connect: ai_connect::State,
    /// The window's screenshots in flight: control requests' and the issue report's.
    shots: solidcraft_control_egui::screenshot::Shots,
    /// Per-token `(authorized_document_id, caller_scope)` for confined `ui.screenshot` requests so
    /// switching tabs or saving the active design outside the caller's folders before capture or
    /// collection refuses the screenshot rather than capturing another design (#26031).
    shot_guards: std::collections::HashMap<u64, (String, solidcraft_engine::io::vfs::PathScope)>,
    /// The folders of each `ui.screenshot` request that names a file: the picture is written on a later
    /// frame, and there the file is judged by them once more (#42449 review).
    shot_scopes: std::collections::HashMap<u64, solidcraft_engine::io::vfs::PathScope>,
    styled: bool,
    fitted: bool,
    /// A framing to settle once the viewport's layout is known: the camera to frame from, the
    /// bounds, whether to glide there, and whether it is the navigators' shared-zoom framing.
    pending_fit: Option<(Camera, solidcraft_engine::geom::Aabb3, bool, bool)>,
    /// Frames a pending fit has waited for a layout that can frame it (`resolve_fit`).
    fit_waits: u32,
    /// The sheet metal flat pattern's own pan and zoom.
    pub flat_view: dialogs_sheet::FlatView,
    /// The start page.
    pub home: home::HomeState,
    /// The parts library panel's folder listing and pictures.
    pub parts_library: parts_library::LibraryState,
    /// The Insert Part gallery: the library as cards, and the search over it (`parts_gallery`).
    pub parts_gallery: parts_gallery::Gallery,
    /// What the gallery picked, for the Insert Part dialog to open on (`parts_gallery`).
    pub parts_pick: Option<parts_gallery::Pick>,
    /// The 3D mouse: which device, its reading, and the calibration window.
    pub space_mouse: space_mouse::Input,
    /// The first-pen offer of Pencil mode, for this run (`pen_offer`).
    pub(crate) pen_offer: pen_offer::State,
    /// The one-time question to make a smooth-scrolling mouse wheel zoom (`wheel_hint`).
    pub wheel_hint: wheel_hint::State,
    pub file_load: file_load::FileLoad,
    /// An opened design's bodies still being meshed, off the UI thread.
    pub(crate) open_meshing: Option<open_meshing::Meshing>,
    /// A design is being put in the window and will be meshed after it: framing it uses outlines.
    pub(crate) open_meshing_next: bool,
    /// How long each frame takes on the window thread, by phase.
    pub(crate) frame_watch: frame_watch::Watch,
    /// Materials created here, persisted by the host alongside other app-wide data.
    pub(crate) personal_materials: Vec<solidcraft_engine::doc::UserMaterial>,
    /// Unknown top-level and `preferences` keys read from storage (from a newer version), kept so
    /// rolling back to this version never deletes them (#33554).
    pub(crate) unknown_top_prefs: std::collections::BTreeMap<String, Value>,
    pub(crate) unknown_inner_prefs: std::collections::BTreeMap<String, Value>,
    /// The panel layout the last portable preferences were built from, and that result: the
    /// host's auto-save (eframe's 30 s `App::save`) otherwise decodes every retained command
    /// record again on the window thread, which took ~0.9 s on a large design.
    pub(crate) portable_prefs: std::sync::Mutex<Option<PortablePrefs>>,
    /// The other open designs (tabs).
    pub docs: documents::Documents,
    /// Where the control channel's design events go ([`control::publish_design`]): the shared
    /// channel, or a test's own.
    pub(crate) design_watch: &'static control::DocumentWatch,
    /// The open designs as the last frame with a subscriber saw them (`document_id`, path,
    /// read-only); `None` while nobody is subscribed.
    pub(crate) open_designs_seen: Option<Vec<(String, Option<String>, bool)>>,
    view_window_drag: view_window_drag::State,
    view_windows: view_windows::Windows,
    /// Last OS title inputs; unchanged frames allocate nothing and send no title command.
    pub(crate) window_title: documents::WindowTitle,
    /// The language the installed font fallback chain is ordered for (`ui_kit::type_face::fallback_order`);
    /// changing `preferences.language` re-installs the fonts on the next frame.
    applied_fonts_language: String,
    /// Whether the Japanese or the Chinese fallback leads, after the text on screen.
    cjk_lead: fonts::CjkLead,
    /// The interface font the fonts were last set up with (`Prefs::ui_font`).
    applied_ui_font: String,
    /// The fonts installed include the system's fallback faces.
    applied_system_fonts: bool,
}

impl Drop for SolveApp {
    /// The Home pictures it started are drawn before it goes: one still on the GPU as the
    /// process exits can crash the graphics driver.
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        home::finish_pictures(&mut self.home, std::time::Duration::from_secs(10));
    }
}

impl SolveApp {
    /// Tells the threads drawing the Home pictures to stop, without waiting for them: for a host about
    /// to start the app again, which may end this process at once. Only the mark of a recent design cut off
    /// by it is waited for, shortly: left behind, it would keep the design from being built at the next start.
    /// [`Self::finish_gpu_work`] or dropping the app then waits for the threads.
    ///
    /// `within` is how long it waits for the mark. A host that closes calls this first with no wait at all, before
    /// anything a build needs is shut down: a design that finds no renderer then would be marked as having no
    /// picture.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stop_home_pictures(&self, within: std::time::Duration) {
        home::stop_pictures_within(&self.home, within);
    }

    /// For a host that ends the process without dropping the app: waits for the GPU work
    /// dropping it waits for, the Home pictures and the plan evaluation's compile. Either one cut
    /// off can crash the graphics driver.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn finish_gpu_work(&mut self) {
        // One wait for both.
        let within = std::time::Duration::from_secs(10);
        let start = std::time::Instant::now();
        home::finish_pictures(&mut self.home, within);
        if let Some(rs) = self.plugin_shaders.render_state()
            && !solidcraft_viewport_egui::finish_tessellation(rs, within.saturating_sub(start.elapsed()))
        {
            log::warn!("the GPU tessellation was still compiling as the app closed");
        }
    }

    /// What a click on a face picks now, seen as the selection filter's `"face"`, `"body"` or
    /// `"component"`. In the Render workspace that is Render's own choice; elsewhere Modelling's
    /// selection mode ([`selection_mode::picks`]).
    pub(crate) fn pick_mode(&self) -> &'static str {
        selection_mode::render_filter(selection_mode::picks(self))
    }
    /// A click on a face picks its whole body ([`SolveApp::pick_mode`]).
    pub(crate) fn picks_bodies(&self) -> bool {
        self.pick_mode() == "body"
    }
    /// A click on a face picks its component occurrence ([`SolveApp::pick_mode`]).
    pub(crate) fn picks_components(&self) -> bool {
        self.pick_mode() == "component"
    }

    /// Publish this frame's tab accent from the open tab, the sketch being edited and the active
    /// tool or dialog, the three values [`theme::publish_tab`] takes, and the text cursor's blink
    /// for the renderer ([`safe_graphics::steady_cursor`]).
    pub(crate) fn publish_tab_accent(&self, ctx: &egui::Context) {
        theme::publish_tab(&self.ui.tab, self.session.active_sketch.is_some(), self.tool.is_some() || self.dialog.is_some(), ctx);
        safe_graphics::steady_cursor(self, ctx);
    }

    /// Every program calls `solidcraft_engine_app::install()` before this, as its `main` does, so the
    /// command families that live in crates of their own are found. This crate doesn't depend on
    /// engine-app, so an edit to a family rebuilds the programs, not the UI.
    pub fn new(mut session: Session, services: Services) -> Self {
        session.model_focus = true;
        // Long work asked for on this thread is left to workers ([`thickness_job`]).
        solidcraft_engine::mark_window_thread();
        // The app's catalogs, once per process; later calls find them installed.
        i18n::install();
        // The app's look (icons, glyphs and built-in theme files), likewise, before the first frame.
        solidcraft_look::install_tables();
        // The tab table theme files are read against, likewise.
        workspace::install_tabs();
        // The navigation slots stored bars are read against, likewise.
        navigation_slots::install();
        #[cfg(test)]
        solidcraft_engine::use_import_cache_dir(std::env::temp_dir().join(format!("solidcraft-ui-test-imports-{}", std::process::id())));
        #[cfg(test)]
        let image_host = Some(solidcraft_engine::render::job::CpuHost::cooperative());
        #[cfg(not(test))]
        let image_host = solidcraft_engine::render::job::CpuHost::for_platform().map_err(|e| log::error!("render image host: {e}")).ok();
        if let Err(e) = session.set_render_job_host(image_host.clone()) {
            log::error!("render image host: {e}");
        }
        let mut render_workspace = render_workspace::State::default();
        render_workspace.image_host = image_host;
        #[cfg(not(target_arch = "wasm32"))]
        solidcraft_engine::slicer_files::clean_old();
        let tree = browser::TreeState::for_session(session.uid);
        let mut app = SolveApp {
            panel_runtime: None,
            notice_frame: Default::default(),
            ui_runtime: modules::runtime(),
            module_presentation: Default::default(),
            panel_content_frame: None,
            panel_layout_preferences: panel_runtime::PanelLayoutPreferences::default(),
            viewport_status: Default::default(),
            blur: Default::default(),
            mesh_pictures: None,
            blur_session: Default::default(),
            viewport_status_fixture: Default::default(),
            forms_prototype: Default::default(),
            #[cfg(target_arch = "wasm32")]
            browser_form_check: None,
            #[cfg(target_arch = "wasm32")]
            browser_ahead: None,
            session,
            ui: UiState::default(),
            shell: Default::default(),
            cam: Camera::default(),
            cam_anim: None,
            sketch_camera_target: None,
            sketch_notices: Default::default(),
            prepared_edit_starts: Default::default(),
            sketch_edit_sequences: Default::default(),
            view_ribbons: Default::default(),
            sketch_finish_processing: false,
            hovered_sketch_plane: None,
            redefine_after_finish: None,
            sketch_refreshes: Default::default(),
            stopped_sketch_refreshes: Default::default(),
            view_gizmo: view_gizmo::State::default(),
            now: 0.0,
            pace: Default::default(),
            pre_sketch_cam: None,
            sketch_last_views: Default::default(),
            sketch_view_named: false,
            pre_extrude_cam: None,
            pre_command_cam: None,
            pre_sketch_component: None,
            pre_edit_component: None,
            inline_sketch: None,
            services,
            file_picker: None,
            slicer_wait: None,
            app_exits: Vec::new(),
            easyprint: Default::default(),
            plugin_install: Default::default(),
            plugin_updates: Default::default(),
            workshop: Default::default(),
            import_report: None,
            saving: None,
            batch_save_caller: None,
            batch_beside: None,
            also_exports: Vec::new(),
            host_saves: Vec::new(),
            host_save_left_dirty: Default::default(),
            verifying: None,
            thickness_measuring: None,
            kept_measurements: Default::default(),
            drawing_jobs: Vec::new(),
            drawing_check: None,
            drawing_check_dropped: None,
            step_pmi_preview: Default::default(),
            insert_read: None,
            dropped_pick: None,
            starting_drop: false,
            insert_remeasure: None,
            viewport: viewport::ViewportState::default(),
            render_workspace,
            drawing_workspace: Default::default(),
            tool: None,
            ink_color: None,
            ink_diameter: solidcraft_engine::sketch::DEFAULT_INK_DIAMETER,
            ink_sketches: Default::default(),
            dialog: None,
            snaps: Default::default(),
            joint_match_faces: false,
            remembered_commands: Vec::new(),
            last_welds: Vec::new(),
            last_fillet_radius: String::new(),
            last_text: None,
            flange_profile_sketch: None,
            params: None,
            design_properties: None,
            existing_drawing: None,
            pending_drawing_file: None,
            sketch_report: None,
            design_report: None,
            bom: None,
            material_card_review: None,
            menu: context_menu::MenuState::default(),
            gesture: mouse_gesture::State::default(),
            tree,
            linked_design_clipboard: None,
            sbox: shortcut_box::ShortcutBox::default(),
            keymap: keymap::Keymap::default(),
            help: help::HelpState::default(),
            messages: messages::Messages::default(),
            issue_report: issue_report::ReportState::default(),
            review: review_pins::State::default(),
            tickets: tickets::Tickets::new(),
            crashes: crash_ui::CrashUi::default(),
            updater: update::Updater::default(),
            policy: policy::Policy::default(),
            #[cfg(feature = "usage-stats")]
            usage: usage_stats::UsageStats::new(None),
            install_steps: None,
            toolbar_custom: toolbar_custom::ToolbarCustom::default(),
            settings_profiles: settings_profiles::Profiles::default(),
            library_places: library_places::Places::default(),
            preferences: prefs::Prefs::default(),
            prefs_window: prefs::PrefsWindow::default(),
            slicer_menu: dialogs_save_mesh::SlicerMenu::default(),
            preview: preview::PreviewState::default(),
            applying: None,
            editing_state: None,
            edit_in_place: Default::default(),
            pending_feature_edit: None,
            edit_anchor_hint: None,
            op_check: op_auto::OpCheck::default(),
            cut_check: op_auto::OpCheck::default(),
            deferred: None,
            weld_wait: None,
            runs_now: false,
            weld_undone: Vec::new(),
            animations: Vec::new(),
            weld_ahead: weld_drag::Ahead::default(),
            save_all_waits: false,
            deferred_queue: Vec::new(),
            landed_with: Vec::new(),
            dim_waiting: Vec::new(),
            save_typed: None,
            breaking_links: Vec::new(),
            pastes: Vec::new(),
            released: None,
            rebuild_queue: Vec::new(),
            start_after_roll: None,
            command_tab_before_start: None,
            timeline_playback: None,
            pick_history: None,
            delete_check: None,
            apply_off_thread: None,
            read_answers: None,
            render_preparation: Default::default(),
            #[cfg(test)]
            apply_gate: None,
            last_command: None,
            copied_bodies: Vec::new(),
            copied_ink: Vec::new(),
            clipboard_text: None,
            copied_placements: Vec::new(),
            cut: Default::default(),
            clipboard_stamp: 0,
            own_clipboard_stamp: 0,
            foreign_copy: None,
            foreign_sketch_clip: None,
            esc_handled: false,
            escape_owner: None,
            last_escape: None,
            status: None,
            status_is_tool_hint: false,
            status_undo: false,
            status_save_sc: false,
            status_use_rebuilt: false,
            status_rebuilt_bodies: Vec::new(),
            status_refused_mesh: None,
            kept_seen: None,
            status_sticky_at: None,
            status_clock_ms: None,
            quit_requested: false,
            close_forced: false,
            quit_wait: std::cell::Cell::new(view_memory::QuitWait::default()),
            autosave: None,
            locks: None,
            lock_prompts: Vec::new(),
            writable_check: None,
            disk_prompt: false,
            network_prompt: None,
            #[cfg(not(target_arch = "wasm32"))]
            network_look: Default::default(),
            link_folders_prompt: Vec::new(),
            link_folders_held: Vec::new(),
            recoverable: Vec::new(),
            reopen_guard_dir: None,
            recovery_discard_all: false,
            quick_measure: Default::default(),
            cut_faces: Default::default(),
            mesh_units: None,
            revision_dialog: None,
            weld_import: None,
            import_options: None,
            import_options_waiting: Default::default(),
            open_picks: Vec::new(),
            insert_design_options: None,
            insert_design_keeps_components: false,
            plugin_menu: Default::default(),
            plugin_screens: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            plugin_shaders: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            plugin_tint: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            plugin_panels: Default::default(),
            plugin_themes: Default::default(),
            stand_up: None,
            stand_up_occurrence: None,
            stand_up_digest: None,
            stand_up_reason: false,
            stand_up_assembly: false,
            stand_up_note: false,
            stand_up_note_since: None,
            stand_up_later: None,
            msaa_supported: Vec::new(),
            msaa_at_setup: None,
            msaa_compatibility: false,
            graphics_fallback: None,
            settings_reset: Vec::new(),
            big_operation: false,
            autosave_minutes: 5.0,
            custom_titlebar: false,
            native_resize_border: false,
            integrated_titlebar: false,
            native_file_menu: false,
            header: toolbar::HeaderLayout::DESKTOP,
            cpu_meshing: false,
            safe_graphics: false,
            graphics_probe_failed: false,
            graphics: GraphicsRecovery::default(),
            safe_graphics_dismissed: false,
            safe_graphics_full_next: false,
            safe_graphics_next: false,
            frame_ms: 0.0,
            frame_rate: frame_rate::FrameRate::default(),
            personal_materials: Vec::new(),
            unknown_top_prefs: std::collections::BTreeMap::new(),
            unknown_inner_prefs: std::collections::BTreeMap::new(),
            portable_prefs: std::sync::Mutex::new(None),
            operations: operations::Panel::default(),
            synthetic: Vec::new(),
            synthetic_clock: None,
            synthetic_primary_press: false,
            scripted_input: false,
            synthetic_mods: egui::Modifiers::default(),
            held_click: Vec::new(),
            control_click: control_click::ControlClick::default(),
            pointers: input_sources::Pointers::default(),
            pen_detector: pen_detection::Detector::default(),
            tip_pressing: None,
            click_dist_before_pen: None,
            pen_buttons: pen_buttons::State::default(),
            pen_release: None,
            touch_nav_seen: None,
            pen_seen: false,
            desktop_pen_reader: false,
            held_pen_release: None,
            held_pen_line_press: None,
            synthetic_press: false,
            synthetic_buttons: 0,
            touchpad_borrowed: None,
            touchpad_swiping: false,
            control_rx: None,
            control_switch: Default::default(),
            agent_chat: Default::default(),
            ai_connect: Default::default(),
            control_held: Default::default(),
            control_checks_waiting: false,
            control_job: None,
            control_joint_drive: Default::default(),
            assistant_waits: Vec::new(),
            agent_replies: Vec::new(),
            control_answering: Vec::new(),
            chat_jobs: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            control_form_validation: Default::default(),
            plugins: Default::default(),
            plugin_slots: Default::default(),
            plugin_workspaces: Default::default(),
            agent: Default::default(),
            shots: solidcraft_control_egui::screenshot::Shots::new("no frame was presented (window hidden?); use ui.render"),
            shot_guards: std::collections::HashMap::new(),
            shot_scopes: std::collections::HashMap::new(),
            styled: false,
            fitted: false,
            pending_fit: None,
            fit_waits: 0,
            flat_view: Default::default(),
            embedded: false,
            embed_editor: false,
            home: home::HomeState::default(),
            parts_library: parts_library::LibraryState::default(),
            parts_gallery: parts_gallery::Gallery::default(),
            parts_pick: None,
            space_mouse: Default::default(),
            pen_offer: Default::default(),
            wheel_hint: Default::default(),
            file_load: file_load::FileLoad::default(),
            open_meshing: None,
            open_meshing_next: false,
            frame_watch: Default::default(),
            docs: documents::Documents::default(),
            design_watch: &control::DOCUMENT_WATCH,
            open_designs_seen: None,
            view_window_drag: view_window_drag::State::default(),
            view_windows: view_windows::Windows::default(),
            window_title: Default::default(),
            applied_fonts_language: "en".into(),
            cjk_lead: Default::default(),
            applied_ui_font: String::new(),
            applied_system_fonts: false,
        };
        easyprint_ui::install(&mut app);
        // Test-owned view memory: never the developer's per-user data folder.
        #[cfg(test)]
        {
            app.docs.view_memory =
                view_memory::Store::Folder(std::env::temp_dir().join(format!("solidcraft-ui-test-view-memory-{}", std::process::id())));
        }
        app
    }

    /// Translate text using the active language preference: a checked message, `tr!(app, "id")`.
    /// A string id (`app.tr("ui.x")`, from before `tr!`) still reads as [`Self::tr_by_id`] does,
    /// so older branches keep compiling; new code writes `tr!` (see `solidcraft_ui_text::Key`).
    pub fn tr<'a>(&self, msg: impl solidcraft_ui_text::Key<'a>) -> &'a str {
        msg.read(solidcraft_ui_text::Locale::for_language(&self.preferences.language))
    }

    /// The message with the id `id` in the active language, for an id built at run time. An id
    /// written in the code is `tr!(app, "id")`, which checks it against the English catalog.
    pub fn tr_by_id<'a>(&self, id: &'a str) -> &'a str {
        solidcraft_ui_text::Locale::for_language(&self.preferences.language).text(id)
    }

    /// A message with its placeholders' values (`msg!("id", name = value)`), in the active language.
    pub fn fill<const N: usize>(&self, filled: solidcraft_ui_text::Filled<'_, N>) -> String {
        solidcraft_ui_text::Locale::for_language(&self.preferences.language).fill(filled)
    }

    /// Translate a display label supplied by the engine, without changing its identifier.
    pub fn tr_label<'a>(&self, text: &'a str) -> &'a str {
        solidcraft_ui_text::Locale::for_language(&self.preferences.language).label(text)
    }

    /// The label of the command `id`, from the command's own catalog entry
    /// (`solidcraft_ui_text::Locale::command`): `label` is its English label, or what it
    /// shows in its place.
    pub fn tr_command<'a>(&self, id: &str, label: &'a str) -> &'a str {
        solidcraft_ui_text::Locale::for_language(&self.preferences.language).command(id, label)
    }

    /// Draw the viewport on the GPU (eframe's wgpu render state, with the app's depth and
    /// stencil buffer bits and MSAA sample count). Without it the viewport renders on the CPU.
    /// The scene is drawn in a pass of the same kind as the window's.
    pub fn set_wgpu(&mut self, rs: &egui_wgpu::RenderState, depth_bits: u8, stencil_bits: u8, samples: u32) {
        let target = crate::gpu::GpuTarget {
            format: rs.target_format,
            depth: egui_wgpu::depth_format_from_bits(depth_bits, stencil_bits),
            samples: samples.max(1),
            tess: false,
            oit: false,
            edges: false,
        };
        let built = Self::build_wgpu(rs, target, target, !self.cpu_meshing);
        self.adopt_wgpu(rs, built);
    }

    /// Draw the viewport on the GPU with the scene drawn offscreen: `depth_bits`/`stencil_bits`
    /// and `samples` are the scene's, while the window's pass (egui's) has no depth and one
    /// sample. Native hosts check the installed renderer and fall back to 1x only when that
    /// succeeds where multisampling fails. Returns the effective scene sample count.
    pub fn set_wgpu_split(&mut self, rs: &egui_wgpu::RenderState, depth_bits: u8, stencil_bits: u8, samples: u32) -> u32 {
        let built = Self::build_wgpu_split(rs, depth_bits, stencil_bits, samples, !self.cpu_meshing);
        self.adopt_wgpu(rs, built);
        self.viewport.gpu.map_or(samples, |g| g.samples)
    }

    /// [`Self::set_wgpu_split`]'s slow half: the viewport's shader compile and the anti-aliasing
    /// check. It takes no app, so the desktop app runs it on a worker thread while the window keeps
    /// drawing (#1210); [`Self::adopt_wgpu`] then puts the pipelines in use. `gpu_meshing` is
    /// `!cpu_meshing`.
    pub fn build_wgpu_split(rs: &egui_wgpu::RenderState, depth_bits: u8, stencil_bits: u8, samples: u32, gpu_meshing: bool) -> WgpuBuilt {
        let scene = crate::gpu::GpuTarget {
            format: rs.target_format,
            depth: egui_wgpu::depth_format_from_bits(depth_bits, stencil_bits),
            samples: samples.max(1),
            tess: false,
            oit: false,
            edges: false,
        };
        let window = crate::gpu::GpuTarget { format: rs.target_format, depth: None, samples: 1, tess: false, oit: false, edges: false };
        Self::build_wgpu(rs, scene, window, gpu_meshing)
    }

    /// The pipelines for `scene` shown in a pass like `window`, and (native, offscreen scene) the
    /// anti-aliasing check that falls back to 1x where multisampling draws nothing.
    fn build_wgpu(rs: &egui_wgpu::RenderState, scene: crate::gpu::GpuTarget, window: crate::gpu::GpuTarget, gpu_meshing: bool) -> WgpuBuilt {
        #[cfg(not(target_arch = "wasm32"))]
        let force_cpu = solidcraft_gpu::env::force_cpu_tessellation();
        #[cfg(target_arch = "wasm32")]
        let force_cpu = false;
        #[allow(unused_mut)] // Only native hosts can wait for the startup readback.
        let mut built = solidcraft_viewport_egui::build(rs, scene, window, gpu_meshing, force_cpu, gpu::report_gpu_error);
        #[allow(unused_mut)]
        let mut msaa_fallback = false;
        #[cfg(not(target_arch = "wasm32"))]
        if scene.depth.is_some() && window.depth.is_none() && window.samples == 1 {
            match built.renderer.check_msaa_watching(&rs.device, &rs.queue, &solidcraft_viewport_egui::window_device(rs).lost) {
                Ok(solidcraft_viewport_gpu::view::MsaaCheck::Passed) => {}
                Ok(solidcraft_viewport_gpu::view::MsaaCheck::Fallback) => {
                    built.target.samples = 1;
                    msaa_fallback = true;
                    solidcraft_engine::note!(
                        "SolidCraft graphics: anti-aliasing check failed at {}x and passed at 1x; using 1x for this session",
                        scene.samples
                    );
                }
                Ok(solidcraft_viewport_gpu::view::MsaaCheck::FailedAtOne) => {
                    solidcraft_engine::note!("SolidCraft graphics: anti-aliasing check also failed at 1x; keeping {}x", scene.samples);
                }
                Err(error) => solidcraft_engine::note!("SolidCraft graphics: anti-aliasing check error; keeping {}x: {error}", scene.samples),
            }
        }
        WgpuBuilt { built, blur: scene.depth.is_some() && window.depth.is_none() && window.samples == 1, msaa_fallback }
    }

    /// The view's pipelines could not be built (the thread compiling them failed, #1210): the view
    /// says so where the model would be, and the status line says it too.
    pub fn gpu_unavailable(&mut self) {
        self.viewport.gpu_unavailable = true;
        self.viewport.gpu_preparing = false;
        let text = tr!(self, "starting.view_unavailable").to_owned();
        self.set_status(text, true);
    }

    /// The window's device was replaced after a loss (the desktop host's own runner): what the
    /// views uploaded went with the old device, so their scenes are built again now and wait in
    /// their upload slots until the new pipelines take them ([`Self::adopt_wgpu`]).
    pub fn device_replaced(&mut self) {
        // The temporary card has no source geometry left once its upload is consumed.
        self.docs.selection_preview = None;
        // Its pictures were drawn on the old device: the sheet paints its meshes until the new one.
        self.mesh_pictures = None;
        documents::forget_view_uploads(self);
        self.view_windows.forget_uploads();
        self.viewport.gpu_preparing = true;
    }

    /// Draw the viewport with pipelines [`Self::build_wgpu_split`] made, perhaps on another thread.
    pub fn adopt_wgpu(&mut self, rs: &egui_wgpu::RenderState, built: WgpuBuilt) {
        // Safe graphics mode draws no blur behind panels: it never gets a device.
        if safe_graphics::blur(self) {
            self.blur.install(rs, built.blur);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.plugin_shaders.install(rs);
        #[cfg(not(target_arch = "wasm32"))]
        self.plugin_tint.install(rs);
        #[cfg(not(target_arch = "wasm32"))]
        self.plugin_panels.install(rs);
        if built.msaa_fallback {
            self.msaa_compatibility = true;
        }
        // Both runners make the window's renderer with egui-wgpu's default options but for its
        // samples (own_runner.rs, eframe), which a picture doesn't take.
        self.mesh_pictures = gpu::mesh_picture::MeshPictures::new(rs, egui_wgpu::RendererOptions::default());
        let (installed, stats, tess_ready) = solidcraft_viewport_egui::adopt(rs, built.built);
        self.viewport.gpu = Some(installed);
        // wgpu rewrites each depth as `2z - w` there.
        self.viewport.rounded_depth = rs.adapter.get_info().backend == egui_wgpu::wgpu::Backend::Gl;
        self.viewport.gpu_preparing = false;
        self.viewport.tess_ready = tess_ready;
        self.viewport.draw_stats = Some(stats);
        // The device's own limits (what it was created with), not the adapter's: uploads are split
        // at the device's buffer size.
        self.render_workspace.geometry_budget = render_workspace::geometry_budget(rs.device.limits().max_buffer_size, cfg!(target_arch = "wasm32"));
        render_workspace::invalidate_scene(self);
        let (samples, has_depth) = self.viewport.gpu.map_or((1, false), |g| (g.samples.max(1), g.depth.is_some()));
        self.render_workspace.host = match render_workspace::host_executor(rs.device.limits().max_texture_dimension_2d, has_depth, samples) {
            Ok(executor) => Some(executor),
            Err(error) => {
                self.set_status(error, true);
                None
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let adapter = rs.adapter.clone();
            let key = render_workspace::adapter_key(&adapter.get_info());
            // Next to the graphics settings: a setup that stops the app is not run again by itself.
            let marker = self.services.graphics_path.as_deref().map(|p| std::path::Path::new(p).with_file_name(render_workspace::SETUP_MARKER));
            self.render_workspace.watch_setup(marker);
            // Safe graphics mode never sets up the GPU path tracer.
            if safe_graphics::path_tracer(self) {
                self.render_workspace.defer_path_host(key, move || solidcraft_gpu::path::host_on_adapter(&adapter).map_err(|e| e.to_string()));
            }
        }
        render_workspace::sync_backend(self);
        ai_connect::tick(self);
        let info = rs.adapter.get_info();
        self.help.gpu = Some(format!("{} ({:?}, {:?})", info.name.trim(), info.backend, info.device_type));
        self.viewport.adapter = format!("{:?} · {}", info.backend, info.name);
    }

    /// Preferences as JSON for inspection and compatibility. Storage hosts use
    /// `try_prefs` and retain the stored panel record if portable conversion refuses.
    pub fn prefs(&self) -> String {
        self.try_prefs().unwrap_or_else(|reason| {
            log::warn!("Preferences export retained recovery data: {reason}");
            self.prefs_with_panel_layout(prefs::held_panel_layout(self).unwrap_or_else(|| panel_runtime::preferences_value(self)))
        })
    }

    /// Take in the usage statistics the host stored under `usage_stats::STORAGE_KEY`.
    #[cfg(feature = "usage-stats")]
    pub fn load_usage_stats(&mut self, stored: Option<&str>) {
        self.usage.store = usage_stats::Store::from_stored(stored);
        // Kept between runs from now on: the first start (nothing stored) shows the notice.
        self.usage.hosted = true;
    }

    /// The usage statistics for the host to store under `usage_stats::STORAGE_KEY`.
    #[cfg(feature = "usage-stats")]
    pub fn usage_stats_for_storage(&self) -> String {
        self.usage.store.to_stored()
    }

    /// Portable preferences for storage. On refusal the host retains its stored panel record.
    pub fn try_prefs(&self) -> Result<String, String> {
        let layout = prefs::held_panel_layout(self).unwrap_or_else(|| panel_runtime::preferences_value(self));
        // Rebuilding decodes every retained command record in the layout, which is expensive and
        // only necessary when the layout changed: an auto-save with the same layout reuses it.
        // Keyed on every input of the conversion (recovery can keep a saved record, and panels
        // can register), so a reused build is the one a fresh conversion would make.
        let inputs = panel_runtime::portable_inputs(self);
        let mut cache = self.portable_prefs.lock().unwrap_or_else(|e| e.into_inner());
        let portable = match cache.as_ref().filter(|c| c.layout == layout && c.inputs == inputs) {
            Some(c) => c.portable.clone(),
            None => {
                let portable =
                    panel_runtime::portable_preferences_value(self, layout.clone()).map_err(solidcraft_engine::panels::commands::error_text)?;
                let builds = cache.as_ref().map_or(0, |c| c.builds) + 1;
                *cache = Some(PortablePrefs { layout, inputs, portable: portable.clone(), builds });
                portable
            }
        };
        drop(cache);
        Ok(self.prefs_with_panel_layout(portable))
    }

    /// Save ordinary settings after portable layout conversion refuses, retaining the
    /// exact previous panel record (including null or absence). Invalid stored JSON
    /// refuses the whole write rather than replacing recovery data.
    pub fn prefs_with_stored_panel_layout(&self, previous: Option<&str>) -> Result<String, String> {
        let panel_layout = match previous {
            None => None,
            Some(previous) => {
                let value: Value = serde_json::from_str(previous).map_err(|reason| format!("stored preferences are invalid: {reason}"))?;
                let object = value.as_object().ok_or_else(|| "stored preferences must be an object".to_owned())?;
                object.get(panel_runtime::PREFERENCES_KEY).cloned()
            }
        };
        Ok(self.prefs_with_panel_layout(panel_layout))
    }

    fn prefs_with_panel_layout(&self, panel_layout: Option<Value>) -> String {
        let (browser_collapsed, browser_expanded) = browser::saved_folds(self);
        let mut v = json!({
            "dark": self.ui.dark,
            "grid": self.ui.show_grid,
            "navigation_bar": self.ui.show_navigation_bar,
            "tool_cursor": self.ui.tool_cursor,
            "perspective": self.ui.perspective,
            "auto_ortho_faces": self.ui.auto_ortho_faces,
            "pick_mode": self.ui.pick_mode,
            "auto_project": self.session.auto_project,
            "project_construction": self.session.project_construction,
            "visual_style": self.ui.visual_style,
            "browser_collapsed": browser_collapsed,
            "browser_expanded": browser_expanded,
            "history_folds": history_folds::prefs(self),
            "recent": self.home.recent,
            "recent_opened_at": self.home.opened_at,
            "recent_forgotten": self.home.forgotten,
            "shortcut_box": self.sbox.prefs(),
            "shortcuts": self.keymap.prefs(),
            "toolbar": self.toolbar_custom.prefs(),
            "settings_profiles": self.settings_profiles.prefs(),
            "autosave_minutes": self.autosave_minutes,
            "ground_shadow": self.ui.ground_shadow,
            "agent_cursor": self.ui.agent_cursor,
            "recent_colors": self.ui.recent_colors,
            "personal_materials": self.personal_materials,
            "preferences": self.preferences,
            "view_gizmo": self.view_gizmo.stored(),
            "gpu_path_setup_seconds": self.render_workspace.setup_seconds,
        });
        if let Some(layout) = panel_layout
            && let Some(obj) = v.as_object_mut()
        {
            obj.insert(panel_runtime::PREFERENCES_KEY.into(), layout);
        }
        // While the Preferences dialog is open the file holds what Cancel would restore: a change
        // that was never applied must not reach disk through the periodic save, a quit or a
        // window close (#9730). One change covers every writer — desktop save and on_exit, the
        // web app's save, and the control channel.
        if let Some(held) = prefs::held_overlay(self)
            && let Some(obj) = v.as_object_mut()
        {
            for (key, value) in held {
                obj.insert(key, value);
            }
        }
        // Restore retained unknown keys after `held_overlay`, which replaces `preferences` with a
        // typed snapshot that would otherwise omit them (#33554).
        if let Some(obj) = v.get_mut("preferences").and_then(Value::as_object_mut) {
            for (key, value) in &self.unknown_inner_prefs {
                obj.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        if let Some(obj) = v.as_object_mut() {
            for (key, value) in &self.unknown_top_prefs {
                obj.entry(key.clone()).or_insert_with(|| value.clone());
            }
        }
        // A Touchpad preset borrowed while the touchpad is in use is never saved (#22442),
        // nor through the overlay's snapshot taken while it was borrowed.
        if let Some(chosen) = touchpad_auto::saved_nav(self)
            && let Some(prefs) = v.get_mut("preferences").and_then(Value::as_object_mut)
        {
            prefs.insert("nav".into(), json!(chosen));
        }
        // A setting the organization's policy sets is saved with the person's own value.
        policy::keep_own(self, &mut v);
        v.to_string()
    }

    /// Restore preferences saved with [`SolveApp::prefs`].
    pub fn load_prefs(&mut self, prefs: &str) {
        let Ok(v) = serde_json::from_str::<Value>(prefs) else { return };
        if let Some(materials) = v.get("personal_materials").and_then(Value::as_array) {
            self.personal_materials = materials
                .iter()
                .take(solidcraft_engine::doc::MAX_USER_MATERIALS)
                .filter_map(|value| serde_json::from_value::<solidcraft_engine::doc::UserMaterial>(value.clone()).ok())
                .filter(|m| !m.name.trim().is_empty() && m.name.chars().count() <= 128 && solidcraft_engine::doc::valid_density(m.density))
                .collect();
        }
        let flag = |k: &str| v.get(k).and_then(Value::as_bool);
        self.home.opened_at = v.get("recent_opened_at").and_then(|x| serde_json::from_value(x.clone()).ok()).unwrap_or_default();
        if let Some(d) = flag("dark") {
            self.ui.dark = d;
        }
        if let Some(t) = v.get("gpu_path_setup_seconds") {
            self.render_workspace.setup_seconds = render_workspace::load_setup_seconds(t);
        }
        if let Some(g) = flag("grid") {
            self.ui.show_grid = g;
        }
        if let Some(visible) = flag("navigation_bar") {
            self.ui.show_navigation_bar = visible;
        }
        if let Some(visible) = flag("tool_cursor") {
            self.ui.tool_cursor = visible;
        }
        if let Some(p) = flag("perspective") {
            self.ui.perspective = p;
        }
        if let Some(a) = flag("auto_ortho_faces") {
            self.ui.auto_ortho_faces = a;
        }
        if let Some(mode) = selection_mode::from_prefs(&v) {
            self.ui.pick_mode = mode;
        }
        if let Some(a) = flag("auto_project") {
            self.session.auto_project = a;
        }
        if let Some(c) = flag("project_construction") {
            self.session.project_construction = c;
        }
        if let Some(m) = v.get("autosave_minutes").and_then(Value::as_f64).filter(|m| m.is_finite()) {
            self.autosave_minutes = m.clamp(0.0, 600.0);
        }
        if let Some(s) = v.get("visual_style").and_then(Value::as_u64) {
            self.ui.set_visual_style(u8::try_from(s.min(navigation_slots::VISUAL_STYLES.len() as u64 - 1)).unwrap_or(0));
        }
        // Browser folders the user opened or closed.
        (self.tree.collapsed, self.tree.expanded) = browser::folds_from_prefs(&v);
        let keys = |k: &str| -> std::collections::BTreeSet<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().take(10_000).filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        history_folds::load_prefs(self, &v);
        self.home.recent = v
            .get("recent")
            .and_then(Value::as_array)
            .map(|a| {
                // A path listed twice (saved by an older version, or written by two pages) is
                // shown once (#23033), also when it is spelt two ways (#27583).
                let mut recent: Vec<String> = Vec::new();
                for p in a.iter().filter_map(Value::as_str) {
                    if recent.len() < home::MAX_RECENT && !recent.iter().any(|r| solidcraft_engine::io::vfs::same_path_text(r, p)) {
                        recent.push(p.to_string());
                    }
                }
                recent
            })
            .unwrap_or_default();
        self.home.forgotten = keys("recent_forgotten");
        // The Mac App Store build starts access to the recent files through their bookmarks
        // before anything reads them (thumbnails, Open Recent, reopening). A no-op elsewhere.
        for path in &self.home.recent {
            solidcraft_bookmarks::restore(std::path::Path::new(path));
        }
        if let Some(s) = v.get("shortcut_box") {
            self.sbox.load(s);
        }
        if let Some(s) = v.get("shortcuts") {
            self.keymap.load(s);
        }
        if let Some(t) = v.get("toolbar") {
            self.toolbar_custom.load(t);
        }
        if let Some(p) = v.get("settings_profiles") {
            self.settings_profiles.load(p);
        }
        self.view_gizmo.load(v.get("view_gizmo"));
        let replaced = v.get("preferences").is_some_and(Value::is_object);
        if let Some(mut p) = v.get("preferences").filter(|p| p.is_object()).map(prefs::lenient) {
            if !prefs::MSAA.contains(&p.msaa) {
                p.msaa = prefs::Prefs::default().msaa;
            }
            // Before the selection menu existed, the stock bar was saved as an explicit slot list.
            // Newer saves record pick_mode even if the user deliberately removed the menu.
            if v.get("pick_mode").is_none() && flag("pick_bodies").is_some() {
                navigation_slots::upgrade_legacy_bar(&mut p.navigation_bar);
            }
            self.ui.layout = p.layout;
            self.preferences = p;
            self.touchpad_borrowed = None;
        }
        // 0.43 removed the cube navigator (#17003), and a cube saved before reads as the signed
        // axes. Said once: the next save keeps the axes, so the note doesn't come back (#19749).
        if v.pointer("/preferences/navigator_style").and_then(Value::as_str) == Some("cube") {
            let note = tr!(self, "ui.navigator.cube_removed").to_string();
            self.set_status(note, false);
        }
        // Before a design given at start opens: its paths follow the network preferences.
        prefs::sync_surface_analysis(self);
        crate::plugins::sync_policy(self);
        prefs::apply_network(&self.preferences);
        // Before a file given at start opens: the largest file it may be (#4086).
        prefs::apply_file_limits(&self.preferences);
        render_workspace::apply_memory_policy(self);
        // Before a design given at start opens: the largest sketch it may build (#10874).
        prefs::apply_sketch_limit(&self.preferences);
        // Before a file given at start is read: whether its parts are healed (#17689).
        prefs::apply_tolerance_heal(&self.preferences);
        // Saved before the theme was a preference: the Dark/Light flag says which.
        if v.get("preferences").and_then(|p| p.get("theme")).is_none() && v.get("theme_default").and_then(Value::as_bool) != Some(true) {
            self.preferences.theme = if self.ui.dark { "dark" } else { "light" }.into();
        }
        if let Some(g) = flag("ground_shadow") {
            self.ui.ground_shadow = g;
        }
        if let Some(a) = v.get("agent_cursor").and_then(|a| serde_json::from_value(a.clone()).ok()) {
            self.ui.agent_cursor = a;
        }
        // Colours that do not read (not three bytes) are left out; the list is capped.
        self.ui.recent_colors = v
            .get("recent_colors")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|c| serde_json::from_value::<[u8; 3]>(c.clone()).ok()).take(recent_colors::MAX_RECENT_COLORS).collect())
            .unwrap_or_default();
        panel_runtime::load_preferences(self, &v);
        // Loaded preferences are the person's own; the organization's policy still sets its
        // settings. A load without preferences leaves the kept choices as they were.
        if replaced {
            policy::load_choices(self, &v);
            policy::enforce_loaded(self);
        } else {
            policy::enforce(self);
        }
        // Loaded settings (another tab's, or an older build's that never saw a pen) are where the
        // pen's check starts from, not a change the user made here: a choice made in another tab
        // comes with its own `touchscreen_navigation_set_by_user`. A change after this is the user's.
        self.touch_nav_seen = Some(self.preferences.touchscreen_navigation);
        // Retain keys this version does not recognize (for example from a newer release) so a
        // rollback never deletes them when saving (#33554). Replaced wholesale so loading another
        // tab's settings converges cleanly.
        const MAX_UNKNOWN_PREFS: usize = 256;
        self.unknown_top_prefs.clear();
        self.unknown_inner_prefs.clear();
        if let Some(src) = v.as_object() {
            let known_top = serde_json::from_str::<Value>(&self.prefs_with_panel_layout(None)).ok();
            let known_top_obj = known_top.as_ref().and_then(Value::as_object);
            for (k, val) in src {
                if self.unknown_top_prefs.len() >= MAX_UNKNOWN_PREFS {
                    break;
                }
                if k == panel_runtime::PREFERENCES_KEY || k == "pick_bodies" || k == "theme_default" || k == "document_library" {
                    continue;
                }
                if known_top_obj.is_some_and(|o| o.contains_key(k)) {
                    continue;
                }
                self.unknown_top_prefs.insert(k.clone(), val.clone());
            }
            if let Some(inner) = src.get("preferences").and_then(Value::as_object) {
                let known_inner = serde_json::to_value(prefs::Prefs::default()).ok();
                let known_inner_obj = known_inner.as_ref().and_then(Value::as_object);
                for (k, val) in inner {
                    if self.unknown_inner_prefs.len() >= MAX_UNKNOWN_PREFS {
                        break;
                    }
                    let key = k.as_str();
                    let gone = prefs::RETIRED_PREFERENCES.contains(&key) || prefs::DROPPED_PREFERENCES.contains(&key);
                    if gone || prefs::is_legacy_panel_field(k) {
                        continue;
                    }
                    if known_inner_obj.is_some_and(|o| o.contains_key(k)) {
                        continue;
                    }
                    self.unknown_inner_prefs.insert(k.clone(), val.clone());
                }
            }
        }
    }

    /// Keep approved plugin grants in the plugins folder's grant store, which the command line and
    /// headless MCP read and write too, instead of in these preferences alone. Once the store
    /// exists it is the whole truth; the first time, the grants approved in this app move to it.
    /// Call after [`Self::load_prefs`].
    pub fn share_plugin_grants(&mut self) {
        crate::plugins::share_grants(self);
    }

    pub fn with_control(mut self, rx: Receiver<ControlRequest>) -> Self {
        self.control_rx = Some(rx);
        self
    }

    /// Run `steps` as one gesture: all of them or none, and one undo step for all. The engine runs
    /// them on a copy of the design (`compute_commands`, as a feature dialog's OK does) and the copy
    /// is kept only when every step ran. So a refused step leaves the design and its undo history as
    /// they were, and one Undo takes the whole paste or fill back, however many steps it had: the
    /// undo history's length (`MAX_UNDO`) plays no part.
    pub(crate) fn run_as_one(&mut self, steps: &[(&str, Value)]) -> Result<(), String> {
        self.run_as_one_with_replies(steps).map(drop)
    }

    /// [`Self::run_as_one`], answering each step's reply in order: what a tool that keeps the ids
    /// it made needs.
    pub(crate) fn run_as_one_with_replies(&mut self, steps: &[(&str, Value)]) -> Result<Vec<Value>, String> {
        let [(first, params), rest @ ..] = steps else { return Ok(Vec::new()) };
        if rest.is_empty() {
            return self.run(first, params.clone()).map(|reply| vec![reply]);
        }
        if let Some(why) = weld_wait::refusal(self) {
            return Err(why);
        }
        // The steps go to one drawing or the model: the view that takes the first takes them all.
        workspace::command_receiver(self, first, params)?;
        let commands: Vec<(String, Value)> = steps.iter().map(|(id, params)| ((*id).to_string(), params.clone())).collect();
        if weld_wait::come_too_early(self, &commands) {
            return Err(weld_wait::too_early(self, first));
        }
        let mut prepared = self.session.scratch().compute_commands(&commands, None).map_err(|e| e.to_string())?;
        prepared.coalesce_undo(solidcraft_engine::find_command(first).map_or(*first, |spec| spec.label));
        let mut replies = Vec::with_capacity(steps.len());
        for (id, reply) in self.session.accept_commands(prepared).map_err(|e| e.to_string())? {
            self.command_completed(&id, Ok(reply.clone()))?;
            replies.push(reply);
        }
        Ok(replies)
    }

    #[cfg(target_arch = "wasm32")]
    pub fn with_browser_form_check(mut self, host: std::rc::Rc<dyn forms_prototype::BrowserCheckHost>) -> Self {
        self.browser_form_check = Some(host);
        self
    }

    /// The web app's worker for history commands ([`deferred::BrowserAheadHost`]).
    #[cfg(target_arch = "wasm32")]
    pub fn with_browser_ahead(mut self, host: std::rc::Rc<dyn deferred::BrowserAheadHost>) -> Self {
        self.browser_ahead = Some(host);
        self
    }

    /// Copy the personal library into a new design without replacing its definitions.
    pub(crate) fn seed_personal_materials(&mut self) {
        Self::seed_personal_materials_on(&self.personal_materials, &mut self.session);
    }

    /// Copy `materials` into `session` without replacing existing definitions or dirtying a clean design.
    pub(crate) fn seed_personal_materials_on(materials: &[solidcraft_engine::doc::UserMaterial], session: &mut solidcraft_engine::Session) {
        // Copy definitions into the design: moving it to another computer must retain them.
        // Never replace a definition already owned by this design.
        let saved = !session.is_dirty();
        for material in materials {
            if session.doc.user_materials.len() >= solidcraft_engine::doc::MAX_USER_MATERIALS {
                break;
            }
            if session.doc.material_name(&material.name).is_none() {
                session.doc_mut().user_materials.push(material.clone());
            }
        }
        if saved {
            session.mark_saved();
        }
    }

    /// [`Self::run`] of a command that waits for no weld's bead ([`weld_wait`]): a program's, a frame of a drag.
    pub(crate) fn run_now(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.at_once(|app| app.run(id, params))
    }

    /// `run`, none of whose commands waits for a weld's bead ([`weld_wait`]).
    pub(crate) fn at_once<R>(&mut self, run: impl FnOnce(&mut Self) -> R) -> R {
        let outer = std::mem::replace(&mut self.runs_now, true);
        let result = run(self);
        self.runs_now = outer;
        result
    }

    /// Run a command programmatically (JSON parameters, no dialogs).
    pub fn run(&mut self, id: &str, mut params: Value) -> Result<Value, String> {
        // The rules below name registered ids; a command spelled in another case is the same
        // command (the engine runs it), so it meets the same rules.
        let id = solidcraft_engine::find_command(id).map_or(id, |spec| spec.id);
        // A save or a close takes the design with the part where a release still computing puts it.
        if (id.starts_with("file.") || matches!(id, "doc.open" | "document.close"))
            && !control_job::refused_export(id, &params, solidcraft_engine::io::vfs::current_scope().as_ref())
        {
            joint_drag::land(self);
        }

        if let Some(answer) = weld_wait::before(self, id, &params) {
            return answer;
        }
        crate::sketch_view::sync(self)?;
        self.sketch_view_named = params.get("view").is_some_and(|view| !view.is_null());
        let finished_sketch = crate::sketch_view::prepare_edit(self, id, &params)?;
        if matches!(id, "sketch.create" | "sketch.create3d" | "sketch.edit") {
            let explicit = match params.get("view") {
                None | Some(Value::Null) => None,
                Some(value) => Some(value.as_u64().ok_or_else(|| "view must be an unsigned integer identifying an open Model view".to_string())?),
            };
            let target = crate::sketch_view::prepare_start(self, explicit)?;
            if let Some(params) = params.as_object_mut() {
                params.insert("view".into(), json!(target));
            }
        }
        if matches!(id, "drawing.sketch.create" | "drawing.sketch.edit") {
            crate::sketch_view::prepare_sheet_start(self, id, &mut params)?;
        }
        crate::sketch_tools::projection_policy(self, id, &mut params);
        crate::sketch_palette::construction_policy(self, id, &mut params);
        crate::plugins::sync_policy(self);
        if plugins::busy(self) && matches!(id.to_ascii_lowercase().as_str(), "plugin.install" | "plugin.remove") {
            return Err(plugins::busy_message(self));
        }
        if id.eq_ignore_ascii_case("plugin.run")
            || solidcraft_engine::plugin::resolve_call(&self.session, id, &params).map_err(|e| e.to_string())?.is_some()
        {
            let key = if cfg!(target_arch = "wasm32") { "ui.plugins_desktop" } else { "ui.plugin_standalone" };
            return Err(self.tr_by_id(key).into());
        }
        if solidcraft_engine::panels::commands::is_command(id) {
            return self.run_panel_command(id, &params).map_err(solidcraft_engine::panels::commands::error_text);
        }
        // Reading which designs are open is no file operation: it answers while one runs.
        if id == "document.list" {
            return documents::command(self, id, &params);
        }
        if self.file_load_holds() || self.file_picker.is_some() || self.saving.is_some() || edit_in_place::saving_finish_host(self) {
            return Err("a file operation is in progress".into());
        }
        if self.session.forms_prototype.is_some() {
            if id == "edit.undo" && forms_prototype::undo_insert_point(self) {
                return self.session.execute("form.prototype.inspect", &params).map_err(|e| e.to_string());
            }
            let prototype_command = match id {
                "edit.undo" => Some("form.prototype.undo"),
                "edit.redo" => Some("form.prototype.redo"),
                _ => None,
            };
            if let Some(command) = prototype_command {
                let result = self.session.execute(command, &params).map_err(|e| e.to_string());
                if result.is_ok() {
                    // It told of the edit now taken back or redone, as with the panel's buttons.
                    self.status = None;
                }
                return self.command_completed(command, result);
            }
        }
        // The window has the design tabs, which the engine does not: it shows or closes the design asked for.
        if id == "document.activate" {
            return documents::command(self, id, &params);
        }
        if id == "document.close" {
            return documents::close_clean(self, &params);
        }
        if id == "file.save_all" {
            return save_job::run_save_all(self, &params);
        }
        // A tab showing its saved model while this build rebuilds the design: what would act on
        // it waits for the rebuild and runs then, in the order asked, instead of being refused.
        let behind = !self.runs_now && file_load::rebuild_pending(self);
        if (self.session.provisional || behind) && solidcraft_engine::waits_for_rebuild(id) {
            return file_load::wait_for_rebuild(self, id, params);
        }
        if matches!(id, "view.next_tab" | "view.previous_tab")
            && (self.agent_chat.following_document || agent_chat::dispatching_turn(self).is_some())
            && !self.preferences.agent_shared_session
        {
            return Err(documents::per_tab_cycle_refusal(id));
        }
        // `new_tab`: the design opens in a tab of its own and the active one stays as it was.
        if matches!(id, "file.new" | "doc.open") && documents::take_new_tab(&mut params) {
            return documents::run_in_new_tab(self, id, params);
        }
        // The editor's own marker moves come through here, so only Undo, Redo and Play close it.
        if matches!(id, "edit.undo" | "edit.redo" | "timeline.play") {
            self.close_editor_for_history()?;
        }
        if id == "doc.open"
            && let Some(params) = params.as_object_mut()
        {
            params.entry("reuse_import").or_insert(Value::Bool(self.preferences.reuse_imports));
        }
        // Commands may start only detected slicers and the programs the user added under Custom….
        if matches!(id, "file.save_mesh" | "file.send_to_slicer") {
            solidcraft_engine::slicers::set_chosen_programs(&self.preferences.custom_slicers);
        }
        // Commands may start only the apps the user added in Send to App.
        // Every command, so a question asked before an agent's send can show what would start.
        solidcraft_engine::apps::set_targets(&self.preferences.app_targets);
        self.session.set_validation(self.preferences.validation);
        self.session.view_up_axis = self.cam.up;
        plugin_events::note_camera(self);
        workspace::command_receiver(self, id, &params)?;
        print_face_ui::sync(&mut self.session, &self.preferences);
        dialogs_library::sync(&mut self.session, &self.preferences);
        library_picks::sync(&mut self.session, &self.preferences);
        library_places::give(&mut self.session, &self.library_places);
        if id == "timeline.play" {
            let reply = self.session.execute(id, &params).map_err(|e| e.to_string())?;
            let action = serde_json::from_value(reply["action"].clone()).map_err(|e| e.to_string())?;
            timeline::request_playback(self, action)?;
            return Ok(reply);
        }
        let params = if id == "drawing.create" { prefs::new_drawing_params(self, params) } else { params };
        let t0 = now_ms();
        let revision = self.session.revision;
        if matches!(id, "render.lights.solo" | "render.lights.mute") {
            render_workspace::light::validate_visibility(self, &params)?;
        }
        let params = if matches!(id, "render.start" | "render.preflight") { render_workspace::light::filter_request(self, params)? } else { params };
        let selected_before = self.session.selection.clone();
        // File commands may also arrive through shortcuts, scripts, or the control
        // channel. Protect every open tab here, including after asynchronous pickers.
        let removes_open_file = matches!(id, "file.move" | "file.trash")
            && params.get("path").and_then(Value::as_str).is_some_and(|path| documents::uses_file(self, path));
        // The file the design had before a save, for the `design.saved` event.
        let saved_from = if matches!(id, "file.save" | "file.save_as") { self.session.path.clone() } else { None };
        let sketch_picks = (id == "sketch.create").then(|| plugin_menu::before_sketch(self));
        let r = if removes_open_file {
            Err("Close designs using this file before renaming, moving, or trashing it".into())
        } else {
            // A reading of an agent's batch already answered on a copy takes that answer.
            let answered = match self.read_ahead_answer(id, &params) {
                Some(reply) => Ok(reply),
                None => self.session.execute(id, &params).map_err(|e| e.to_string()),
            };
            answered.and_then(|reply| {
                panel_runtime::apply_placement_command(self, id, &reply).map_err(solidcraft_engine::panels::commands::error_text)?;
                render_workspace::apply_command(self, id, &reply)?;
                Ok(reply)
            })
        };
        self.big_operation |= now_ms() - t0 >= recovery_ui::BIG_OPERATION_MS;
        if let Some(picks) = sketch_picks
            && r.is_ok()
        {
            plugin_menu::pause_for_sketch(self, picks);
        }
        if matches!(id, "file.save" | "file.save_as") && r.is_ok() {
            let document_id = self.session.document_id.clone();
            control::post_design_saved(self, &document_id, saved_from);
        }
        let r = r.map(|mut reply| {
            if let Some(event) = finished_sketch
                && let Some(reply) = reply.as_object_mut()
            {
                reply.insert("finished_sketch".into(), json!(event.name));
            }
            reply
        });
        self.after_command(id, &params, revision, selected_before, r)
    }

    /// Commit already prepared rendering through the same window post-hooks,
    /// without executing capture or admission again on the window.
    pub(crate) fn finish_render_preparation(
        &mut self,
        id: &str,
        params: &Value,
        finish: impl FnOnce(&mut Session) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let revision = self.session.revision;
        let selected_before = self.session.selection.clone();
        let result = finish(&mut self.session).and_then(|reply| {
            render_workspace::apply_command(self, id, &reply)?;
            Ok(reply)
        });
        self.after_command(id, params, revision, selected_before, result)
    }

    fn after_command(
        &mut self,
        id: &str,
        params: &Value,
        revision: u64,
        selected_before: Vec<solidcraft_engine::Sel>,
        r: Result<Value, String>,
    ) -> Result<Value, String> {
        self.drop_stale_undo(revision);
        let done = self.command_completed_with_params(id, Some(params), r);
        if done.is_ok()
            && id == "view.navigate"
            && params.get("action").and_then(Value::as_str) == Some("turn_around")
            && params.get("direction").is_none()
            && params.get("motion").is_none()
        {
            // The custom navigator turns about the model's middle, not about the camera's target:
            // the animation keeps that point where it is on screen all the way round (#27674).
            let pivot = params.get("pivot").and_then(solidcraft_engine::params::vec3);
            self.cam_anim = self.cam_anim.map(|animation| Self::screen_up_turn(animation).about(pivot));
        }
        issue_report::ticket::step_params(self, id, params);
        if self.session.revision != revision {
            timeline::stop_playback(self);
        }
        let selection_changed = self.session.selection != selected_before
            || matches!(
                id,
                "select.set" | "select.clear" | "select.same_look" | "select.same_surface" | "select.components" | "select.invert" | "select.all"
            );
        if done.is_ok() && selection_changed {
            self.tree.clear_folder_pick();
            if id == "select.set" {
                sketch_attachment_ui::selection_picked(self);
            }
            // It replaces the selection: what was picked in the Browser before is not part of it,
            // and Delete would take that too.
            if id == "select.components" {
                browser::let_go_of_picks(self);
                self.tree.picked_components.clear();
            }
        }
        // Render focus already applies its semantic selection after clearing object picks.
        // A tab switch brings in the other design's own Render selection.
        if done.is_ok() && !matches!(id, "view.render_select" | "view.next_tab" | "view.previous_tab") && selection_changed {
            let selection = render_workspace::object_selection(self);
            if render_workspace::active(self) {
                render_workspace::selection_editor(self, &selection);
            } else {
                self.render_workspace.view.selection = selection;
            }
        }
        if let Ok(v) = &done {
            if matches!(id, "render.lights.solo" | "render.lights.mute") {
                render_workspace::light::apply_visibility(self, id, v);
            }
            if matches!(id, "render.lights.set" | "render.lights.add" | "render.lights.duplicate" | "render.lights.remove") {
                render_workspace::light::edited(self, id, params, v);
            }
        }
        done
    }

    /// An Undo offered by the last toast is stale once another command changed the design, which
    /// stood at `revision` before it.
    pub(crate) fn drop_stale_undo(&mut self, revision: u64) {
        if self.status_undo && revision != self.session.revision {
            self.status_undo = false;
            self.status = None;
        }
    }

    /// Host effects shared by directly executed and already evaluated commands.
    pub(crate) fn command_completed(&mut self, id: &str, r: Result<Value, String>) -> Result<Value, String> {
        self.command_completed_with_params(id, None, r)
    }

    fn command_completed_with_params(&mut self, id: &str, params: Option<&Value>, r: Result<Value, String>) -> Result<Value, String> {
        if id == "material.create"
            && let Some(name) = r.as_ref().ok().and_then(|v| v.get("name")).and_then(Value::as_str)
            && let Some(material) = self.session.doc.user_material(name).cloned()
        {
            if let Some(saved) = self.personal_materials.iter_mut().find(|m| m.name.eq_ignore_ascii_case(&material.name)) {
                *saved = material;
            } else if self.personal_materials.len() < solidcraft_engine::doc::MAX_USER_MATERIALS {
                self.personal_materials.push(material);
            } else {
                self.set_status(tr!(self, "ui.material_saved_design_only", limit = &solidcraft_engine::doc::MAX_USER_MATERIALS.to_string()), false);
            }
        }
        if self.dialog.as_ref().is_some_and(|dialog| dialog.command() == Some(id)) {
            self.sketch_edit_sequences.insert(self.session.uid, self.session.edit_start_sequence());
        }
        crate::sketch_view::consume_finishes(self);
        // The engine has no edit in place to start or finish; the window does, and says when it can't.
        let r = match solidcraft_engine::find_command(id).map(|spec| spec.id) {
            // `queued`: it waits for the end of the agent's turn.
            Some("component.edit_in_place") => r.and_then(|v| edit_in_place::command_ran(self, &v).map(|queued| with_queued(v, queued))),
            Some("component.finish_edit") => r.and_then(|v| edit_in_place::finish_command(self).map(|queued| with_queued(v, queued))),
            Some("edit.undo" | "edit.redo") if r.is_ok() => {
                self.agent_chat.clear_model_changes();
                if let Some(mut tool) = self.tool.take() {
                    crate::sketch_line_arc::rejoin(self, &mut tool);
                    if !tool.pts.is_empty() && !tool.dims.is_empty() {
                        tool.dims_focus = true;
                    }
                    self.tool = Some(tool);
                }
                r
            }
            Some("sketch.line.segment_kind") => r.map(|v| sketch_line_arc::command_ran(self, v)),
            Some(layout) if layout.starts_with("tab.layout.") => r.and_then(|v| view_setups::command(self, layout, v)),
            Some("view.set_compass") => r.and_then(|v| documents::set_compass(self, v)),
            Some(view) if view.starts_with("tab.view.") => r.and_then(|v| documents::view_command(self, view, v)),
            Some(window) if window.starts_with("tab.window.") || window == "window.options.use_as_default" => {
                r.and_then(|v| view_windows::command(self, window, v))
            }
            _ => r,
        };
        // A grant taken back here that the shared store still holds is not taken back: say so.
        let r = match r {
            Ok(v) if matches!(id.to_ascii_lowercase().as_str(), "plugin.install" | "plugin.remove" | "plugin.revoke") => {
                if id.eq_ignore_ascii_case("plugin.remove")
                    && let Some(plugin) = v.get("id").and_then(Value::as_str)
                {
                    plugin_menu::forget_options(self, plugin);
                }
                self.plugin_themes.signature = None;
                let saved = plugins::persist_grants(self);
                plugin_slots::invalidate(self);
                saved.map(|()| v)
            }
            r => r,
        };
        if let Ok(v) = &r {
            if id == "drawing.close" {
                sheet_views::command_closed(self, v);
            }
            sheet_views::command_opened(self, id, v);
            brush_3d::forget_picks(self);
            // What an edit says of the feature it changed: a Delete Face's own message, or the
            // reply's note.
            if matches!(id, "face.delete" | "timeline.redefine")
                && let Some(note) = delete::grown_note(self, v).or_else(|| v.get("note").and_then(Value::as_str).map(str::to_string))
            {
                self.set_status(note, false);
            }
            if matches!(id, "form.prototype.weld" | "form.prototype.unweld" | "form.prototype.tool.apply") && v["symmetry_off"] == true {
                self.set_status(tr!(self, "forms.symmetry.turned_off").to_owned(), false);
            }
            // A sketch id can be reused after undo or deletion. Its predecessor's view
            // must never become the starting camera of the newly created sketch.
            if id == "sketch.create"
                && let Some(sketch) = v.get("sketch").and_then(Value::as_u64)
            {
                self.sketch_last_views.forget(sketch);
            }
            if matches!(id, "edit.undo" | "edit.redo" | "timeline.delete") {
                let doc = &self.session.doc;
                self.sketch_last_views.retain_existing(|sketch| doc.feature(sketch).is_some());
            }
            if id.eq_ignore_ascii_case("plugin.inspect")
                && let Some(id) = v.pointer("/manifest/id").and_then(Value::as_str)
            {
                self.plugins.inspection_versions.insert((self.session.uid, id.to_owned()), control_job::next_plugin_inspection());
            }
            forms_prototype::command_completed(self, id);
            if matches!(
                id,
                "form.prototype.create"
                    | "form.edit"
                    | "form.repair"
                    | "form.surface"
                    | "form.pipe"
                    | "form.extrude"
                    | "form.revolve"
                    | "form.blend.import"
                    | "form.edit_face"
            ) {
                forms_prototype::opened(self);
            }
            if v.get("form_restored").and_then(Value::as_bool) == Some(true)
                && solidcraft_engine::find_command(id).is_some_and(|spec| spec.id == "edit.restore_checkpoint")
            {
                *self.forms_prototype = Default::default();
                self.viewport.invalidate_view_uploads();
                if self.session.forms_prototype.is_some() {
                    forms_prototype::opened(self);
                }
            }
            // A step brought back that an older version may have built on another piece (#38721). An open says
            // it with its own warnings.
            if id != "doc.open" {
                for w in v.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                    if w.contains(solidcraft_engine::cmd::STEPS_TO_CHECK) {
                        self.set_status(w.to_string(), false);
                    }
                }
            }
            match id {
                "parameters.change" => {
                    for note in v.get("sketch_notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        self.set_status(note.to_string(), false);
                    }
                }
                "ui.appBarReset" => self.toolbar_custom.reset_app_bar(),
                "plugin.screen_run" => plugin_screens::run_command(self, v),
                "sketch.create" | "sketch.edit" => {
                    let before = self.settled_cam();
                    let named = std::mem::take(&mut self.sketch_view_named);
                    self.open_sketch_camera(before, named);
                }
                "sketch.finish" | "sketch.cancel" => self.sketch_closed(v.get("sketch").and_then(Value::as_u64), id == "sketch.finish"),
                // The sketch being edited has all new contents: a tool's picks named the old ones.
                "sketch.replace" if v.get("sketch_id").and_then(Value::as_u64).is_some_and(|id| self.session.active_sketch == Some(id)) => {
                    if let Some(tool) = self.tool.as_mut() {
                        tool.pts.clear();
                        tool.hover = None;
                        tool.picks.clear();
                        tool.point_picks.clear();
                    }
                }
                "view.fit" if self.session.forms_prototype.is_some() => forms_prototype::fit(self),
                "view.home" if self.session.forms_prototype.is_some() => forms_prototype::home(self),
                // A drawing inserted with curves kept as drawn that the curve check refuses says so,
                // as other imports' warnings do (#16190).
                "sketch.insert_svg" | "sketch.insert_dxf" => {
                    timeline::keep_warnings(self, v);
                    if let Some(w) = v.get("warnings").and_then(Value::as_array).filter(|w| !w.is_empty()) {
                        use i18n::LocaleNames as _;
                        let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                        let status = tr!(
                            language,
                            "ui.import_warning_status",
                            count = &w.len().to_string(),
                            warning = &language.diagnostic(w.first().and_then(Value::as_str).unwrap_or(""))
                        );
                        self.set_status(status, false);
                    }
                }
                // A flat export says what it left out: the file is written, so nothing else would (#32451).
                "sketch.export_dxf" | "sketch.export_svg" => {
                    if let Some(w) = v.get("warnings").and_then(Value::as_array).and_then(|w| w.first()).and_then(Value::as_str) {
                        use i18n::LocaleNames as _;
                        let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                        self.set_status(language.diagnostic(w).to_string(), false);
                    }
                }
                // A joint that can't move its parts (both in one import that is still locked), or that
                // moved one to a limit, says so (#40329). One that doesn't hold says why below, as an
                // error (`joint_conflict_status`), so its reason isn't given twice.
                "joint.create" | "joint.as_built" if joint_conflict(v).is_none() => {
                    for w in v.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        self.set_status(w.to_string(), false);
                    }
                }
                // A linked design that couldn't be read keeps its bodies without history, the joints
                // a flexible occurrence had go, and the kept parts move on their own: say each, so
                // every one is in Messages and the last is on the status line (#34020). Its notices,
                // such as a configuration table that stays in the linked file (#36025), come first,
                // so a warning keeps the line; they name files and rows, shown as they are.
                "component.break_link" => {
                    for n in v.get("notices").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        self.set_localized_status(n.to_string(), false);
                    }
                    for w in v.get("warnings").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        self.set_status(w.to_string(), false);
                    }
                }
                // It gave up with freedom left: the sketch alone doesn't say that more can be had.
                id if deferred::auto_constrains(id) && v["stopped"] == true => {
                    let count = v["dof"].as_u64().unwrap_or(0).to_string();
                    let status = tr!(self, "ui.auto_constrain_stopped", count = &count).to_owned();
                    self.set_localized_status(status, false);
                }
                // Saved items an edit or a delete took away are not selected: say how many.
                "named_selection.apply" => {
                    if let (Some(name), Some(skipped)) = (v.get("selection").and_then(Value::as_str), v.get("skipped").and_then(Value::as_u64))
                        && skipped > 0
                    {
                        use i18n::LocaleNames as _;
                        let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                        let status = tr!(language, "ui.named_selection_skipped", name = &language.given_name(name), count = &skipped.to_string());
                        self.set_localized_status(status, false);
                    }
                }
                // What a paste left out (a body transfer) or left attached outside the copy: the
                // features are pasted, so nothing else would say it. A body whose history could not
                // go into its new component with it: the component is made, and says so too (#37135).
                "timeline.paste" | "component.from_bodies" => {
                    for n in v.get("notices").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        self.set_status(n.to_string(), false);
                    }
                }
                // Welds whose symbol the new standard cannot draw (JIS, GB/T or GOST): say each in
                // the active locale, keeping the weld's name literal as typed, so every one is in
                // Messages and the last is on the status line.
                "weld.standard" => {
                    let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                    let code = v.get("standard").and_then(Value::as_str);
                    let standard = match code {
                        Some("iso2553_2019_a") => Some(tr!(language, "ui.weld.standard.iso_a")),
                        Some("iso2553_2019_b") => Some(tr!(language, "ui.weld.standard.iso_b")),
                        Some("aws_a2_4_2020") => Some(tr!(language, "ui.weld.standard.aws")),
                        Some("jis_z_3021_2016") => Some(tr!(language, "ui.weld.standard.jis_z_3021")),
                        Some("gb_t_324_2008") => Some(tr!(language, "ui.weld.standard.gb_t_324")),
                        Some("gost_2_312_72") => Some(tr!(language, "ui.weld.standard.gost_2_312")),
                        _ => None,
                    };
                    let sep = code.map(|code| format!(" has no symbol under {code}: "));
                    for note in v.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
                        let text = match (sep.as_deref().and_then(|sep| note.split_once(sep)), standard) {
                            (Some((name, rest)), Some(standard)) => {
                                let reason = rest.strip_suffix('.').unwrap_or(rest);
                                let reason = weld_standard_reason(reason, language);
                                tr!(language, "ui.weld.standard.no_symbol", name = name, standard = standard, reason = &reason)
                            }
                            _ => note.to_owned(),
                        };
                        self.set_localized_status(text, false);
                    }
                }
                "mesh.reduce" => {
                    if let (Some(original), Some(target), Some(achieved)) = (
                        v.get("original_triangles").and_then(Value::as_u64),
                        v.get("target_triangles").and_then(Value::as_u64),
                        v.get("achieved_triangles").and_then(Value::as_u64),
                    ) {
                        let key = if achieved > target { "ui.mesh_reduce_shortfall" } else { "ui.mesh_reduce_result" };
                        self.set_status(
                            solidcraft_ui_text::Locale::for_language(&self.preferences.language).format(
                                key,
                                &[("original", &original.to_string()), ("target", &target.to_string()), ("achieved", &achieved.to_string())],
                            ),
                            false,
                        );
                    }
                }
                // Sections left without a slab are drawn like the others: say so, and why.
                "mesh.section_stack" => {
                    let mut left = v
                        .get("skipped")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|s| s.get("reason").and_then(Value::as_str))
                        .filter(|reason| *reason != solidcraft_engine::cmd::SECTION_STACK_END);
                    if let Some(first) = left.next() {
                        use i18n::LocaleNames as _;
                        let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                        let status = tr!(
                            language,
                            "ui.section_stack_not_extruded",
                            count = &(1 + left.count()).to_string(),
                            reason = &language.diagnostic(first)
                        );
                        self.set_localized_status(status, false);
                    }
                }
                // Some of them may be in folded rows or hidden: say how many there are.
                "select.components" => {
                    if let Some(count) = v.get("selected").and_then(Value::as_u64) {
                        let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                        self.set_localized_status(tr!(language, "ui.instances_selected", count = &count.to_string()), false);
                    }
                }
                "view.fit" | "view.home" => self.frame_view(id == "view.home"),
                "view.level" => crate::navigation::level(self),
                "view.roll_left" | "view.roll_right" => crate::navigation::roll(self, id == "view.roll_right", crate::navigation::ROLL_STEP_DEGREES),
                "sketch.snap.next" | "sketch.snap.previous" => crate::snap_cycle::step(self, if id == "sketch.snap.next" { 1 } else { -1 }),
                crate::snap_cycle::HOLD => crate::snap_cycle::hold(self),
                "view.tool" => {
                    self.viewport.nav = match v.get("tool").and_then(Value::as_str) {
                        Some("orbit") => Some(viewport::NavMode::Orbit),
                        Some("pan") => Some(viewport::NavMode::Pan),
                        Some("zoom") => Some(viewport::NavMode::Zoom),
                        _ => None,
                    };
                }
                "view.tool.zoom" => {
                    let active = self.viewport.nav == Some(viewport::NavMode::Zoom);
                    if v.get("on").and_then(Value::as_bool).unwrap_or(!active) {
                        self.viewport.nav = Some(viewport::NavMode::Zoom);
                    } else if active {
                        self.viewport.nav = None;
                    }
                }
                mode_id if navigation::toggle_mode(mode_id).is_some() => {
                    let mode = navigation::toggle_mode(mode_id);
                    let active = self.viewport.nav_toggle == mode;
                    if v.get("on").and_then(Value::as_bool).unwrap_or(!active) {
                        self.viewport.nav_toggle = mode;
                    } else if active {
                        self.viewport.nav_toggle = None;
                        self.viewport.nav_toggle_at = None;
                    }
                }
                "view.spin" => {
                    self.cancel_view_animation();
                    self.viewport.spin = v.get("on").and_then(Value::as_bool).unwrap_or(!self.viewport.spin);
                }
                crate::drag_scope::COMMAND => crate::drag_scope::applied(self, v),
                "view.visual_style" => {
                    if let Some(index) = v.get("index").and_then(Value::as_u64).and_then(|n| u8::try_from(n).ok()) {
                        self.ui.set_visual_style(index);
                    }
                }
                "view.wireframe" => {
                    let wire = solidcraft_engine::schema::view_navigation::VisualStyle::Wireframe.index();
                    let active = self.ui.visual_style == wire;
                    if v.get("on").and_then(Value::as_bool).unwrap_or(!active) != active {
                        self.ui.set_visual_style(if active { self.ui.last_shaded_style } else { wire });
                    }
                }
                "view.body_styles" => {
                    if let Some(enabled) = v.get("enabled").and_then(Value::as_bool) {
                        self.ui.use_body_styles = enabled;
                    }
                }
                // The command and the preference are one setting.
                "diagnostics.validation" => self.preferences.validation = self.session.validation(),
                "view.grid" => {
                    // A sketch's own grid is saved in the design, which the view-only embed leaves alone.
                    if !self.embedded
                        && let Some(sketch) = crate::sketch_view::active_sketch(self)
                    {
                        let current = !viewport::active_view(self).hide_grid;
                        let on = v.get("on").and_then(Value::as_bool).unwrap_or(!current);
                        if on != current
                            && let Err(error) = self.run("sketch.options", json!({"sketch": sketch, "grid": on}))
                        {
                            self.set_status(error, true);
                        } else {
                            // Kept for the next new sketch, as the Sketch Palette's own box is.
                            prefs::remember_send_choice(self, |p| p.sketch_grid_hidden = !on);
                        }
                    } else {
                        self.ui.show_grid = v.get("on").and_then(Value::as_bool).unwrap_or(!self.ui.show_grid);
                    }
                }
                "view.quick_measure" => {
                    self.preferences.quick_measure = v.get("on").and_then(Value::as_bool).unwrap_or(!self.preferences.quick_measure);
                    // A command commits this setting independently of Preferences. The Graphics
                    // tile edits the live draft only. Cancel and automatic saves use this snapshot.
                    if let Some(snapshot) = self.prefs_window.shell.snapshot_mut() {
                        snapshot.prefs.quick_measure = self.preferences.quick_measure;
                    }
                }
                "view.ground_shadow" if v.get("mode").is_none() => {
                    self.ui.ground_shadow = v.get("on").and_then(Value::as_bool).unwrap_or(!self.ui.ground_shadow);
                }
                "view.navigation_bar" => {
                    self.ui.show_navigation_bar = v.get("visible").and_then(Value::as_bool).unwrap_or(!self.ui.show_navigation_bar)
                }
                "view.parts_library" => {
                    self.preferences.library_open = v.get("visible").and_then(Value::as_bool).unwrap_or(!self.preferences.library_open)
                }
                // The Browser tree panel is a panel of the layout: closing it from its host menu
                // leaves no way back, so this command opens it again (#16058). Closing it here
                // closes it in the layout too, so a second toggle reads the closed state.
                "view.browser" => {
                    let visible = v.get("visible").and_then(Value::as_bool).unwrap_or(!browser::panel_open(self));
                    self.ui.show_browser = visible;
                    if visible {
                        browser::reveal_shared_panel(self, "browser");
                    } else {
                        browser::close_shared_panel(self, "browser");
                    }
                }
                "view.review" => review_pins::set_open(self, v.get("visible").and_then(Value::as_bool)),
                "view.next_tab" | "view.previous_tab" => {
                    let from_assistant = self.agent_chat.following_document || agent_chat::dispatching_turn(self).is_some();
                    if from_assistant && !self.preferences.agent_follow_opened_tabs {
                        documents::cycle_background(self, id == "view.next_tab");
                    } else {
                        documents::cycle(self, id == "view.next_tab");
                    }
                }
                "view.toolbar_reset_all" => toolbar_custom::reset_all(self),
                "select.dimensions_on_click" => {
                    let on = v.get("on").and_then(Value::as_bool).unwrap_or(!self.preferences.dimensions_on_face_click);
                    self.preferences.dimensions_on_face_click = on;
                }
                "view.ribbon_tabs_only" => {
                    let on = v.get("on").and_then(Value::as_bool).unwrap_or(!self.preferences.ribbon_tabs_only);
                    self.preferences.ribbon_tabs_only = on;
                    self.ui.ribbon_open = false;
                }
                // An edit OK'd on a feature behind the history marker changes nothing in the view:
                // say why, or the edit looks as if it had silently failed (#8100).
                "timeline.redefine" if v.get("rolled_back").and_then(Value::as_bool) == Some(true) => {
                    let feature = v.get("feature").and_then(Value::as_u64).and_then(|f| self.session.doc.feature(f));
                    let name = feature.map(|f| f.name.clone()).unwrap_or_default();
                    self.set_status(tr!("timeline.edited_rolled_back", name = &name), false);
                }
                _ => {}
            }
            // (a stud or a nut now over another weld's: no panel is open that would say so)
            // (each of several by itself: together, joined by "; ", they are no text of the languages)
            let told = v.get("warning").and_then(Value::as_str).into_iter().flat_map(|all| all.split("; "));
            let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
            let words = |one: &str| dialogs_weld::by_command(one, language).unwrap_or_else(|| one.to_owned());
            let over: Vec<String> = told.filter(|one| one.contains(" stands over stud ")).map(words).collect();
            if !over.is_empty() {
                self.set_localized_status(over.join(" "), false);
            }
            // (once, at the first change to a library that held welders' certificates: it stays until dismissed)
            if id.starts_with("weld.library.")
                && let Some(kept) = v.get("warning").and_then(Value::as_str)
            {
                let kept = words(kept);
                self.set_localized_status_sticky(kept);
            }
            if id == "view.render_inspector" {
                if v.get("visible").and_then(Value::as_bool).unwrap_or(true) {
                    render_workspace::reveal_inspector(self);
                } else {
                    render_workspace::request_inspector_visibility(self, false);
                }
            }
            if id == "view.render_live"
                && let Some(paused) = v.get("paused").and_then(Value::as_bool)
            {
                render_workspace::live::set_paused(self, paused);
            }
            if id == "view.render_browser" {
                render_workspace::apply_browser_controls(self, v);
            }
            if id == "view.render_frame" {
                render_workspace::shot::apply_frame(self, v);
            }
            if id == "view.render_select" {
                use render_workspace::RenderSelection;
                let selected = match v.get("kind").and_then(Value::as_str) {
                    Some("environment") => RenderSelection::Environment,
                    Some("wear") => RenderSelection::Wear,
                    Some("lighting") => RenderSelection::Lighting,
                    Some("output") => RenderSelection::Output,
                    Some("sampling") => RenderSelection::Sampling,
                    Some("effects") => RenderSelection::Effects,
                    Some("check") => RenderSelection::Check,
                    Some("light") => RenderSelection::Light(v.get("id").and_then(Value::as_str).unwrap_or_default().into()),
                    Some("shot") => RenderSelection::Shot(v.get("id").and_then(Value::as_str).unwrap_or_default().into()),
                    _ => RenderSelection::Nothing,
                };
                render_workspace::selection_editor(self, &selected);
            }
            // The organization's layout stays; the command changes nothing while a policy sets it.
            if id == "view.layout" && !self.policy.locks("layout") {
                let layout =
                    if v.get("mode").and_then(Value::as_str) == Some("compact") { ui_kit::LayoutMode::Docked } else { ui_kit::LayoutMode::Floating };
                self.preferences.layout = layout;
                self.ui.layout = layout;
            }
            if matches!(id, "browser.expand_all" | "browser.expand_visible" | "browser.collapse_all") {
                // The engine bounds the lists together. Borrow every key in the
                // accepted reply so no list is copied or silently cut short.
                let strings = |key: &str| v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
                let open_by_default = strings("open_by_default");
                let mut closed_by_default = strings("closed_by_default");
                let mut close = strings("close");
                if id == "browser.expand_visible" && !self.origin_shown() {
                    let before = closed_by_default.len();
                    closed_by_default.retain(|k| *k != "origin");
                    // Keep `close` sorted: `apply_fold` searches it.
                    if closed_by_default.len() != before
                        && let Err(at) = close.binary_search(&"origin")
                    {
                        close.insert(at, "origin");
                    }
                }
                browser::apply_fold(
                    self,
                    v.get("open").and_then(Value::as_bool).unwrap_or(id != "browser.collapse_all"),
                    &open_by_default,
                    &closed_by_default,
                    &close,
                );
            }
            if id == "view.render_focus"
                && let Some(on) = v.get("on").and_then(Value::as_bool)
            {
                self.shell.render_focus = on;
                render_ui::reset_shell(self);
                self.shell.content = None;
            }
            if id == "view.render_browser"
                && let Some(open) = v.get("open").and_then(Value::as_bool)
            {
                self.render_workspace.view.browser_open = open;
            }
            if id == "view.render_stage"
                && let Some(stage) = v.get("stage").and_then(Value::as_str)
            {
                render_workspace::select_stage(self, stage);
            }
            if id == "select.filter" {
                let mode = v.get("mode").and_then(Value::as_str);
                // In Render the choice is Render's own: it must not leave Modelling picking whole
                // bodies once Render is left, nor reach the preferences file.
                if render_workspace::active(self) {
                    self.ui.render_pick = mode.unwrap_or("face").to_string();
                } else {
                    self.ui.pick_mode = selection_mode::from_render_filter(mode);
                }
                self.ui.pick_off.retain(|kind| kind != "faces");
            }
            if id == "view.shots_strip"
                && let Some(visible) = v.get("visible").and_then(Value::as_bool)
            {
                self.preferences.render_shots_strip = visible;
            }
            if id == "view.perspective"
                && let Some(perspective) = v.get("enabled").and_then(Value::as_bool)
            {
                self.ui.perspective = perspective;
            }
            if id == "view.angle_readout" {
                self.preferences.show_view_angles = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            }
            if id == "view.ground_shadow" {
                match v.get("mode").and_then(Value::as_str) {
                    Some("off") => self.ui.ground_shadow = false,
                    Some(mode) => {
                        self.ui.ground_shadow = true;
                        self.preferences.ground_shadow_style =
                            if mode == "projected" { prefs::GroundShadowStyle::Projected } else { prefs::GroundShadowStyle::Ellipse };
                    }
                    None => {}
                }
            }
            if id == "view.origin_axes_across_view" {
                self.preferences.origin_axes_across_view = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            }
            if id == "view.isolate_others" {
                if let Some(show) = v.get("show").and_then(|s| serde_json::from_value(s.clone()).ok()) {
                    self.preferences.isolate_others = show;
                }
                if let Some(pick) = v.get("pick").and_then(Value::as_bool) {
                    self.preferences.isolate_others_pick = pick;
                }
            }
            if id == "view.scale_bar" {
                self.preferences.scale_bar = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            }
            if id == "select.mode"
                && let Some(mode) = v.get("mode").and_then(|m| serde_json::from_value(m.clone()).ok())
            {
                self.ui.pick_mode = mode;
            }
            if matches!(id, "view.ambient_occlusion" | "view.graphics_preset") {
                self.preferences.ambient_occlusion = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                if id == "view.graphics_preset" {
                    self.preferences.display_quality = v.get("display_quality").and_then(Value::as_str).unwrap_or("normal").to_string();
                    self.preferences.supersampling = v.get("supersampling").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                    self.preferences.supersampling_adaptive = v.get("supersampling_adaptive").and_then(Value::as_bool).unwrap_or(true);
                    // Performance draws weld beads plainly, for big frames (W66); Quality with their lines and textures.
                    self.preferences.weld_section_lines = self.preferences.ambient_occlusion;
                    self.preferences.process_textures = self.preferences.ambient_occlusion;
                }
            }
            if id == "view.navigate" {
                let to: Camera = serde_json::from_value(v.get("camera").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
                // A locked view angle (#4581) never moves with the mouse or the arrow keys.
                let to = crate::view_angles::keep_locked(self, self.cam, to);
                if v.get("continuous").and_then(Value::as_bool).unwrap_or(false) {
                    // A pan or zoom keeps a view change under way going; an orbit stops it.
                    self.pan_or_zoom_view(|app| app.cam = to);
                } else if v.get("fit").and_then(Value::as_bool).unwrap_or(false) {
                    self.animate_to_fitted(to);
                } else {
                    self.animate_to(to);
                }
            }
            // Curves drawn in construction (or centerline) mode take that line type. In
            // Construction mode a command that says `construction` itself (Project and
            // Intersect's checkbox) keeps its own choice; Centerline and Infinite still apply (#9945).
            let explicit = params.and_then(|p| p.get("construction")).and_then(Value::as_bool).is_some();
            if !(explicit && sketch_palette::mode(self) == 1) {
                sketch_palette::apply_mode(self, id, v);
            }
            sketch_palette::apply_mirror(self, id, params.and_then(|p| p.get("sketch")), v);
            sketch_palette::apply_grid_choice(self, id);
        }
        // Settings profiles live in the app: the engine only checked the parameters.
        let r = match r {
            Ok(v) if id.starts_with("settings.profile.") => settings_profiles::command(self, id, &v),
            // So do the library places.
            Ok(v) if id.starts_with("library.places.") => {
                library_places::command(&mut self.session, &mut self.preferences, &mut self.library_places, id, &v)
            }
            // A library write read its library again: the app keeps that.
            Ok(v) if library_places::writes(id) => {
                library_places::adopt(&self.session, &mut self.library_places);
                Ok(v)
            }
            // And the user's library picks: a star, and a copy of a library entry.
            Ok(v) if library_picks::takes(id) => library_picks::keep(&mut self.preferences, id, &v).map(|starred_look| {
                if starred_look {
                    render_workspace::library::favorites_changed(self);
                }
                library_picks::sync(&mut self.session, &self.preferences);
                v
            }),
            // The view navigator is the app's too.
            Ok(v) if id == "view.navigator" => view_gizmo::command(self, &v),
            // The History timeline bar is a panel of the layout: closing it from its host menu
            // left no way back, so this command opens or closes it (#25216). If the layout refuses
            // the reopen (e.g. dock full or panel unavailable), propagate the error so the caller
            // and status bar see the failure instead of reporting success.
            Ok(v) if id == "view.timeline" => {
                let visible = v.get("visible").and_then(Value::as_bool).unwrap_or(!timeline::panel_open(self));
                if visible {
                    panel_runtime::reopen_history_panel(self).map(|()| v).map_err(solidcraft_engine::panels::commands::error_text)
                } else {
                    self.ui.show_timeline = false;
                    browser::close_shared_panel(self, "history");
                    Ok(v)
                }
            }
            r => r,
        };
        let r = r.and_then(|value| {
            crate::sketch_view::sync(self)?;
            Ok(value)
        });
        crate::sketch_view::project(self);
        if workspace::sheet_scope(self) {
            workspace::sync_context(self);
        }
        sheet_views::drop_deleted(self);
        crate::drawing_sheet_page::retire_closed(self);
        if r.is_ok() && self.session.active_sketch.is_some() && !self.sketch_finish_processing {
            // A sketch some command left open: remember the view to go back to, as a command run from
            // a script does. Only the UI turns the view, and only when it starts the sketch.
            let before = self.settled_cam();
            self.open_sketch_camera(before, false);
        }
        self.finish_command(id, &r);
        plugin_events::command_completed(self, id, r.is_ok());
        if matches!(id, "select.mode" | "select.filter") {
            // Parts and Components pick through the placements' walk: have it before the next frame draws.
            selection_mode::prepare(self);
        }
        if render_workspace::active(self)
            && matches!(id, "appearance.assign" | "appearance.paste")
            && let Ok(value) = &r
        {
            render_workspace::assign::assigned(self, value);
        }
        r
    }

    /// What follows a command's run, whether it ran here or on a worker (a save): its echo,
    /// the status line when it failed, what opening and saving update, and the toolbar tab.
    pub(crate) fn finish_command(&mut self, id: &str, r: &Result<Value, String>) {
        self.finish_command_inner(id, r, true, None);
    }

    /// [`Self::finish_command`] for a save: when it failed, the message also names `try_folder`.
    pub(crate) fn finish_save(&mut self, id: &str, r: &Result<Value, String>, try_folder: Option<&str>) {
        self.finish_command_inner(id, r, true, try_folder);
    }

    /// Host-save variant of [`finish_command`]: `save_job::finish_host` already reported the
    /// exact saved snapshot to `edit_in_place`, so do not overwrite it with the live document.
    pub(crate) fn finish_host_command(&mut self, id: &str, r: &Result<Value, String>) {
        self.finish_command_inner(id, r, false, None);
    }

    fn finish_command_inner(&mut self, id: &str, r: &Result<Value, String>, notify_live_save: bool, try_folder: Option<&str>) {
        let id = solidcraft_engine::find_command(id).map_or(id, |spec| spec.id);
        issue_report::ticket::record_step(self, id, r);
        match r {
            Ok(v) => {
                // Programmatic callers (the control channel, scripts) run outside a render
                // language scope, so resolve the echo from the saved preference instead of the
                // thread-local scope. The command's own label is translated too, so the echo
                // reads the same way the toolbar button it came from does.
                let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                let label = &crate::agent_label::name_in(language, id);
                // Frames of a gesture (a continuous view move, a part dragged by its joints) are
                // not echoed one by one.
                if v.get("continuous").and_then(Value::as_bool) != Some(true) {
                    self.session.echo(tr!(language, "ui.command_done", command = label));
                }
                if id == "sketch.move" {
                    released_status(self, language, v);
                }
                if id == "sketch.fillet" {
                    used_up_status(self, language, v);
                }
                if matches!(id, "sketch.delete" | "selection.delete")
                    && v.get("released_patterns").and_then(Value::as_array).is_some_and(|patterns| !patterns.is_empty())
                {
                    // Part of a sketch pattern went, and the copies left are loose (#39672): say so, with Undo.
                    self.set_status(tr!(language, "sketch.delete_pattern_released"), false);
                    self.status_undo = true;
                }
                if matches!(id, "sketch.trim" | "sketch.trim.path" | "sketch.break")
                    && v.get("dry_run").and_then(Value::as_bool) != Some(true)
                    && v.get("released_patterns").and_then(Value::as_array).is_some_and(|patterns| !patterns.is_empty())
                {
                    // Cutting one curve of a sketch pattern leaves all its copies loose too.
                    self.set_status(tr!(language, "sketch.pattern_released"), false);
                    // A script can cut a model sketch beside an open drawing, where Undo is the drawing's.
                    self.status_undo = self.session.history_part().is_none() || self.session.sheet_sketching();
                }
                if matches!(id, "parameters.change" | "sketch.pattern.rectangular" | "sketch.pattern.circular")
                    && let Some(lost) = v.get("lost_with_copies").and_then(Value::as_array).filter(|lost| !lost.is_empty())
                {
                    // What was on copies that a pattern no longer makes, or made anew, went with them (#39672).
                    let count = lost.len().to_string();
                    self.set_status(tr!(language, "sketch.lost_with_pattern_copies", count = &count), false);
                    self.status_undo = true;
                }
                if id == "sketch.extend" && v.get("offset_released").and_then(Value::as_array).is_some_and(|curves| !curves.is_empty()) {
                    // Extending an offset's copy released the offset (#39342): say so, with Undo.
                    self.set_status(tr!(language, "sketch.extend_offset_released"), false);
                    self.status_undo = true;
                }
                if id == "occurrence.ground" {
                    unground_joint_status(self, language, v);
                }
                // A template asked for as .json or .scdwg is saved as .scdwgt beside it: say so.
                if id == "drawing.template.save"
                    && v.get("renamed_from").is_some_and(|from| !from.is_null())
                    && let Some(path) = v.get("path").and_then(Value::as_str)
                {
                    let name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.set_localized_status(tr!(language, "drawing.template_saved_as_scdwgt", name = &name), false);
                }
                if matches!(id, "joint.create" | "joint.as_built" | "joint.edit" | "assembly.constraint.create" | "assembly.constraint.edit") {
                    joint_conflict_status(self, language, v);
                }
                if id == "file.new" {
                    // `file.new` starts from millimetres. Units of new designs still apply (#1205).
                    prefs::apply_new_design(self);
                }
                if matches!(id, "file.new" | "doc.open" | "doc.recover" | "file.revert_saved") {
                    // Commands can replace the document inside this tab without switching
                    // tabs. Its feature ids must not inherit views from the old design.
                    documents::forget_sketch_views(self);
                    documents::release_panels(self);
                    documents::reset_chat(self);
                    // The design in the tab now reads its links by itself within the folders of
                    // whoever replaced it, when that is a model that reaches files only through the
                    // app; none for the user, an MCP client or an agent program, and never those
                    // of who opened the last one.
                    self.docs.link_scope = solidcraft_engine::io::vfs::current_scope().filter(|_| self.docs.app_only_caller);
                    self.edit_in_place.active = None;
                    render_workspace::reset_document(self);
                    drawing_workspace::reset_document(self);
                    dim_view::cancel();
                    self.bom = None;
                    design_properties::close_object(self);
                    documents::close_design_windows(self);
                    timeline::stop_playback(self);
                    self.menu.props = None;
                    sketch_attachment_ui::clear(self);
                    stand_up::clear_offer(self);
                    // The old document is already replaced: discard its editor without
                    // applying cancellation hooks (such as restoring its timeline marker).
                    self.dialog = None;
                    self.inline_sketch = None;
                    self.applying = None;
                    self.editing_state = None;
                    self.pending_feature_edit = None;
                    self.pre_edit_component = None;
                    // So does what it had computing: none of it may land in the new design, nor is
                    // that one told what was pasted into the old.
                    self.pastes.clear();
                    self.cancel_computing();
                    self.tool = None;
                    self.preview.reset();
                    // A design opens at its own Home: its orientation, when it has one.
                    self.cam = Camera { frame: self.session.doc.view_frame, ..Camera::default() };
                    *self.forms_prototype = Default::default();
                    forms_prototype::opened(self);
                    self.fit_view();
                    history_folds::load(self);
                    timeline_scope::reset(self);
                    // A design read from its file comes up at its own Home view (#28968), and gets
                    // back the views it was closed with, as the window's own open gives them (the
                    // browser runs `doc.open` here, #23271).
                    if id == "doc.open" {
                        documents::show_opened_home(self);
                    }
                    if id == "doc.open"
                        && let Some(path) = self.session.path.clone()
                    {
                        documents::design_opened(self, &path);
                    }
                }
                if matches!(id, "file.save" | "file.save_as") {
                    history_folds::remember(self);
                }
                if matches!(id, "doc.open" | "file.save" | "file.save_as")
                    && let Some(p) = self.session.path.clone()
                {
                    self.home.add_recent(&p);
                    if matches!(id, "file.save" | "file.save_as") {
                        if id == "file.save" && notify_live_save {
                            edit_in_place::on_file_saved(self, &p, &self.session.doc.clone());
                        }
                        home::remember_session(&mut self.home, &self.session);
                        // Say where it went, as an export does (#8693), who signed it, and when
                        // an earlier signature is in the file but does not cover this save.
                        let signature = v.get("signature").and_then(Value::as_object);
                        let earlier = signature.is_none() && self.session.provenance_chain.as_ref().is_some_and(|chain| !chain.records.is_empty());
                        let shown = display_user_path(&p);
                        let saved = match signature {
                            Some(signature) => {
                                let key = signature
                                    .get("user_id")
                                    .and_then(Value::as_str)
                                    .or_else(|| signature.get("fingerprint").and_then(Value::as_str))
                                    .unwrap_or("");
                                tr!(self, "ui.design_saved_signed", path = shown, key = key)
                            }
                            None if earlier => tr!(self, "ui.design_saved_earlier_signature", path = shown),
                            None => tr!(self, "ui.design_saved", path = shown),
                        };
                        self.set_localized_status(saved, false);
                        self.say_link_open_warning(v);
                    }
                }
            }
            Err(e) => {
                // The native menu runs Undo and Redo before `logic` installs the frame scope, so
                // the error would be translated with the thread default.
                let _language = solidcraft_ui_text::scope(&self.preferences.language);
                let msg = friendly_error(id, e);
                self.session.echo(msg.clone());
                match try_folder {
                    Some(folder) => save_job::say_try_folder(self, &msg, folder),
                    None => self.set_status(msg, true),
                }
            }
        }
        if self.session.active_sketch.is_none() && self.ui.tab == "SKETCH" {
            self.tool = None;
        }
        sketch_palette::end_left_mirror(self);
        workspace::sync_context(self);
    }

    /// Start the last tool or dialog started again, with its defaults (Repeat in the menus,
    /// the `edit.repeat` command and its key, Shift+R by default; #3045, #7077). `false` when
    /// none was started yet: the status line says so.
    pub fn repeat_last(&mut self) -> bool {
        let Some((id, _)) = self.last_command.clone() else {
            self.set_status(tr!(self, "ui.repeat_nothing").to_string(), false);
            return false;
        };
        // A sketch tool once the sketch is gone (Undo took it back) has nothing to draw in: say
        // so as guidance, not as a failure of the tool (#28162).
        if let Some(why) = self.repeat_refusal() {
            self.set_status(why, false);
            return false;
        }
        self.start(&id);
        true
    }

    /// Why Repeat can't start the last command here: it is refused because no sketch is being
    /// edited, and starting it would not open one first.
    pub(crate) fn repeat_refusal(&self) -> Option<String> {
        let (id, label) = self.last_command.as_ref()?;
        let spec = solidcraft_engine::find_command(id)?;
        // On the ANNOTATE tab, Dimension dimensions the model: it needs no sketch.
        if workspace::starts_a_sketch(self, id) || (id == "sketch.dimension" && model_gdt::dimensions_on_a_plane(self)) {
            return None;
        }
        // The refusal is compared, not the predicate: the 3D sketch tools give the same one.
        let why = (spec.enabled)(&self.session).err()?;
        if solidcraft_engine::cmd::in_sketch(&self.session).err().as_ref() != Some(&why) {
            return None;
        }
        Some(format!("{}: {}", self.tr_command(id, label), self.tr_label(&why)))
    }

    /// Start a command the way a toolbar click does: interactive tools, menus and dialogs for commands
    /// that have them, otherwise run it with defaults.
    pub fn start(&mut self, id: &str) {
        self.start_at(id, None);
    }

    /// A command that started nothing puts the ribbon back on the tab `start` was called from,
    /// the way a disabled command never leaves it (#10540). Only a `start` that moved the tab
    /// has anything to put back.
    pub(crate) fn restore_command_tab(&mut self) {
        if let Some(tab) = self.command_tab_before_start.take() {
            self.ui.tab = tab;
        }
    }

    /// Insert Design's file picker: another design becomes a linked component, as its panel
    /// says (`dialogs_insert_design`); a STEP or mesh
    /// file picked here is inserted the way Insert STEP or Insert Mesh would (#1240), and a KiCad
    /// board asks for its import options and opens as a design of its own (`import_options`).
    pub(crate) fn pick_design_to_insert(&mut self) {
        let folder = self.preferences.insert_design_folder.clone();
        self.pick_open_in(&folder, |app, path| {
            let Some(path) = path else { return };
            if solidcraft_engine::io::is_design_path(&path) {
                dialogs_insert_design::open(app, &path, None);
            } else if matches!(solidcraft_engine::plugin::importer_for(&app.session, &path, None), Ok(Some(_)))
                && !solidcraft_engine::io::is_step_path(&path)
            {
                app.insert_design_async(&path, None, &[]);
            } else {
                app.insert_path_async(&path);
            }
        });
    }

    /// Insert the saved design at `path` as a linked component, read beside the window as Insert
    /// STEP is: a large design rebuilds for a while, the window keeps drawing and Cancel changes
    /// nothing (#11593). The user chose the file, so its network server is allowed. `note`: the
    /// status line once it is in; `options`: how a linked design that has components comes in
    /// ([`linked_source::insert_design_options`]).
    pub(crate) fn insert_design_async(&mut self, path: &str, note: Option<String>, options: &[(&str, bool)]) {
        let mut request = file_load::Request::new(path, file_load::Kind::InsertDesign);
        request.picked = true;
        request.note = note;
        request.choose_configuration = true;
        request.tab = Some(self.docs.active_tab());
        for (key, on) in options {
            request.options.insert((*key).into(), json!(on));
        }
        // A request that could not be queued has said why in the status line.
        let _ = file_load::begin_request(self, request);
    }

    /// A command that needs one choice from a short list: its menu under the button that started it
    /// (a second click closes it), or in the middle of the viewport when started without one
    /// (command search, a shortcut, `ui.start`).
    pub(crate) fn open_choice_menu(&mut self, opener: Option<egui::Rect>, target: context_menu::Target) {
        if let Some(rect) = opener {
            context_menu::toggle_for(self, rect, rect.left_bottom(), target);
        } else {
            let at = self.viewport.rect.map(|rect| rect.center()).unwrap_or(egui::pos2(300.0, 200.0));
            context_menu::open_for(self, at, target);
        }
    }

    /// The innermost linked component on a placement's path: the placement's own component, or
    /// the nearest one above it that is linked to a file.
    fn linked_component_on(&self, path: &[u64]) -> Option<u64> {
        (1..=path.len()).rev().find_map(|n| {
            let placement = self.session.occurrence_placement(path.get(..n)?).ok()?;
            self.session.doc.links.contains_key(&placement.component).then_some(placement.component)
        })
    }

    /// Break the link of each linked component among what is selected: a selected placement, or
    /// a body, face, edge or vertex picked in the view, stands for the innermost linked
    /// component on its path (a linked component inside one that is not linked is found, where
    /// Ground's outermost placement would be the one around it), and a component picked in the
    /// Browser for itself. Its bodies stay, and it no longer follows its file. The status line
    /// says which links were broken, as nothing else on the screen changes. With no linked
    /// component among them it says what to pick.
    fn break_links_of_selected_components(&mut self) {
        let frames = self.session.doc.body_frames(&self.session.model.state());
        let mut components: Vec<u64> = Vec::new();
        for sel in &self.session.selection {
            use solidcraft_engine::Sel;
            let path = match sel {
                Sel::Occurrence { path } => Some(path.clone()),
                Sel::Body { name: body } | Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => {
                    frames.iter().find(|frame| frame.0 == *body).map(|frame| frame.2.clone())
                }
                _ => None,
            };
            components.extend(path.and_then(|path| self.linked_component_on(&path)));
        }
        components.extend(self.tree.picked_components.iter().copied());
        let mut seen = std::collections::BTreeSet::new();
        components.retain(|component| self.session.doc.links.contains_key(component) && seen.insert(*component));
        if components.is_empty() {
            self.set_status(tr!(self, "ui.break_link_select_first"), false);
            return;
        }
        break_links::start(self, components, false);
    }

    /// Ground (or, when every one is already grounded, unground) the selected placements, the
    /// placements owning the bodies or faces picked in the view, and the components picked in the
    /// Browser, the way the Browser's Ground row toggles one. With
    /// nothing to act on it says what to pick.
    fn ground_selected_occurrences(&mut self) {
        let mut targets: Vec<(u64, bool)> = Vec::new();
        // Select All grounds the placements of every shown body.
        for sel in &self.session.selected_items().unwrap_or_default() {
            use solidcraft_engine::Sel;
            // A body, face, edge or vertex picked in the view stands for the placement that owns
            // it, the one a drag on it would move (the outermost inside the active component).
            let path = match sel {
                Sel::Occurrence { path } => Some(path.clone()),
                Sel::Body { name: body } | Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => {
                    occurrence_drag::placement_of(self, body)
                }
                _ => None,
            };
            if let Some(placement) = path.and_then(|path| self.session.occurrence_placement(&path).ok()) {
                targets.push((placement.occurrence, placement.grounded));
            }
        }
        for &component in &self.tree.picked_components {
            if let Some(occurrence) = self.session.doc.occurrence_of(component).filter(|_| component != 0) {
                targets.push((occurrence.id, occurrence.grounded));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        targets.retain(|(occurrence, _)| seen.insert(*occurrence));
        if targets.is_empty() {
            self.set_status(tr!(self, "ui.ground_select_first"), false);
            return;
        }
        let grounded = !targets.iter().all(|(_, grounded)| *grounded);
        for (occurrence, _) in targets {
            if let Err(why) = self.run("occurrence.ground", json!({ "occurrence": occurrence, "grounded": grounded })) {
                self.set_status(why, true);
                return;
            }
        }
    }

    /// Start an interactive command with its menu anchored below the invoking button.
    pub(crate) fn start_at(&mut self, id: &str, opener: Option<egui::Rect>) {
        self.start_with_variant_memory(id, true, opener, false);
    }

    /// A dedicated toolbar button starts its exact tool without replacing the sketch family's
    /// main button. Choosing a variant from a menu still uses `start` and remembers that choice.
    pub(crate) fn start_pinned(&mut self, id: &str, opener: Option<egui::Rect>) {
        self.start_with_variant_memory(id, false, opener, false);
    }

    /// Existing Section editor uses the normal command-start lifecycle, with explicit edit intent.
    pub(crate) fn start_section_edit(&mut self) {
        self.start_with_variant_memory("inspect.section", true, None, true);
    }

    fn start_with_variant_memory(&mut self, id: &str, remember_variant: bool, opener: Option<egui::Rect>, section_edit: bool) {
        // A tool can be started outside the frame's scope (a direct `start`, a shortcut in
        // `logic`): build its hint in the user's language, not the thread default.
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        if id == brush_3d::ERASE {
            brush_3d::select_mode(self, brush_3d::Mode::Erase);
            return;
        }
        if id == brush_3d::COMMAND && brush_3d::select_mode(self, brush_3d::Mode::Draw) {
            return;
        }
        // Form mode's header buttons start the Form panel's own tools.
        if forms_prototype::start_from_header(self, id) {
            return;
        }
        // Undo and Redo from a menu, as from their keys: an open dialog's last pick or drag, or a
        // spline's last point, goes back before the design does.
        if matches!(id, "edit.undo" | "edit.redo")
            && (dialog_drag_undo::button(self, id == "edit.undo") || (id == "edit.undo" && tools::undo_spline_point(self)))
        {
            return;
        }
        self.viewport.edit_dimensions = None;
        self.viewport.edit_feature = None;
        // A held drag of a feature value is given up, so its release changes nothing (#6642).
        feature_dims::cancel();
        let id = if id == "solid.scale" && brush_3d::has_stroke_selection(self) { brush_3d::SCALE } else { id };
        if solidcraft_engine::panels::commands::is_command(id) {
            if let Err(why) = self.run(id, json!({})) {
                self.report_layout_error(id, &why);
            }
            return;
        }
        // From the command search, as the File menu and its key do: a design of its own, beside the
        // one shown. Run as a command it takes that one's place, unsaved work and all.
        if id == "file.new" {
            documents::new_design(self);
            return;
        }
        // Before the folder pick is cleared: a clicked Browser folder is what Show/Hide acts on.
        // With a menu open, this runs that menu's Show/Hide on what the menu is for.
        // Show/Hide (`browser.visibility`) started with nothing to act on, from a 3D mouse button,
        // the command search or a key bound to it, does the same: it used to run with no
        // parameters and answer "`visible` must be true or false" (#17912).
        if matches!(id, "ui.toggle_visibility" | "browser.visibility") {
            if !context_menu::press_shortcut(self, "V") {
                context_menu::toggle_visibility(self);
            }
            return;
        }
        if id == "browser.opacity" {
            opacity_menu::ask_for_selection(self);
            return;
        }
        if id == "browser.see_through" {
            opacity_menu::toggle_see_through(self);
            return;
        }
        // Swap Shown and Hidden judges the Origin by what the view shows, which the Origin
        // preference decides while the design keeps no choice of its own.
        if id == "browser.swap_visibility" {
            if let Err(why) = self.run(id, json!({"origin_shown": self.origin_shown()})) {
                self.set_status(why, true);
            }
            return;
        }
        // Started by its key or from command search, it shows the hidden body under the cursor
        // (#24208): the ray the view casts there.
        if id == "browser.show_hidden_at" {
            viewport::show_hidden_under_cursor(self);
            return;
        }
        // Dialog OK runs OK in the open dialog and starts nothing (#17416).
        if id == "ui.dialog_ok" {
            dialogs::confirm(self);
            return;
        }
        // Dialog Apply runs its Apply (#24180).
        if id == "ui.dialog_apply" {
            dialogs::confirm_again(self);
            return;
        }
        // A tool or dialog started, for usage statistics (`usage_stats`), even if it is cancelled.
        #[cfg(feature = "usage-stats")]
        if self.session.count_usage
            && let Some(spec) = solidcraft_engine::find_command(id)
        {
            solidcraft_engine::usage::note(solidcraft_engine::usage::Bucket::Tools, spec.id);
            // Timed from here until it is applied or cancelled (`usage_stats::tick`).
            self.usage.started_tool = Some(spec.id);
        }
        self.tree.clear_folder_pick();
        // A command started from the folded ribbon's open panels closes them (#10112).
        self.ui.ribbon_open = false;
        // Folding the ribbon, or showing it whole, keeps the tab it shows (no switch to VIEW).
        if id == "view.ribbon_tabs_only" {
            let _ = self.run(id, json!({}));
            return;
        }
        // The View ribbon's Save View captures the on-screen camera, like the Browser's
        // New Named View action. Programmatic view.save still takes an explicit camera.
        if id == "view.save" {
            let _ = browser::save_view(self, None);
            return;
        }
        if id == "timeline.play" {
            if let Err(why) = self.run(id, json!({})) {
                self.set_status(why, true);
            }
            return;
        }
        if id == "ui.appBarCustomize" {
            match self.run(id, json!({})) {
                Ok(_) => self.toolbar_custom.app_bar_customizing = !self.toolbar_custom.app_bar_customizing,
                Err(why) => self.set_status(why, true),
            }
            return;
        }
        if id == "ui.appBarReset" {
            if let Err(why) = self.run(id, json!({})) {
                self.set_status(why, true);
            }
            return;
        }
        if id == "ui.assistant" {
            if agent_chat::shown(self) {
                agent_chat::toggle(self);
            }
            return;
        }
        if matches!(id, "form.blend.import" | "form.blend.export") {
            forms_prototype::pick_blend(self, id == "form.blend.import");
            return;
        }
        if id == "ui.palette" {
            shortcut_box::open(self, None);
            return;
        }
        timeline::stop_playback(self);
        // A file is loading: the design waits for it.
        if self.file_load_holds() || self.file_picker.is_some() {
            return;
        }
        if id == "file.save_all" {
            toolbar::save_all(self);
            return;
        }
        if matches!(id, "drawing.sheet_sketch" | "drawing.sketch.create")
            || (id == "sketch.create" && self.docs.views.active().kind == solidcraft_views::ViewKind::Sheet)
        {
            if let Err(error) = crate::sketch_view::start_sheet(self) {
                self.set_status(error, true);
            }
            return;
        }
        if drawing_workspace::start_from(self, id, opener) {
            return;
        }
        if drawing_workspace::active(self)
            && !(self.session.active_sheet_sketch.is_some() && id.starts_with("sketch."))
            && !id.starts_with("drawing.")
            && !matches!(id, "assembly.bom" | "sheet.flat_pattern" | "document.metadata" | "document.metadata.set" | "view.layout")
            && !matches!(id, "view.fit" | "view.home" | "view.tool" | "view.tool.zoom")
            // Undo and Redo take the open drawing's steps here, from a menu as from their keys.
            && !matches!(id, "edit.undo" | "edit.redo")
        {
            self.set_status(self.tr_label("Return to Design to use this command.").to_string(), true);
            return;
        }
        if id != "occurrence.move" {
            joint_handles::close(self);
        }
        // Repeat Last Command starts the tool it names; it is never the one repeated itself.
        if id == "edit.repeat" {
            self.repeat_last();
            return;
        }
        // Modify ▸ Delete deletes what is selected, as the Delete key does (#9079). With nothing
        // selected it opens Delete in its Bodies mode, beside Faces (#22513), or with no body to
        // pick says what to pick instead of running with no features.
        if id == "timeline.delete" {
            if delete::nothing_to_delete(self) && self.tree.picked_timeline_groups.is_empty() {
                if self.session.active_sketch.is_none()
                    && self.dialog.is_none()
                    && self.tool.is_none()
                    && !crate::open_meshing::session_world(&self.session).bodies.is_empty()
                {
                    self.start("solid.remove");
                    return;
                }
                self.set_status(tr!(self, "ui.delete_select_first"), false);
            } else if !timeline_left::delete_selected_folders(self) {
                delete::delete_selection(self);
            }
            return;
        }
        // The Dependents button of INSPECT ▸ HISTORY asks for the dependents of ONE
        // feature, so it needs a target. With nothing selected it used to run the
        // command with no feature and the engine answered "Feature Dependents:
        // `feature` must be an id or name". The status line names the features
        // that use what is selected.
        if id == "timeline.dependents" {
            let selected = timeline::selected_feature_ids(self);
            if selected.is_empty() {
                self.set_status(tr!(self, "ui.dependents_select_first"), false);
                return;
            }
            timeline::show_dependents(self, &selected);
            return;
        }
        // Toggle Driven Dimension and Toggle Radius / Diameter take the dimension to act on as
        // `constraint`: from a shortcut or the command search that is the selected one, as in the
        // context menu (#17189). With none selected they say what to pick, where they used to
        // answer "`constraint` must be a dimension id".
        if matches!(id, "sketch.toggle_driven" | "sketch.toggle_diameter") {
            let mut dimensions: Vec<String> = self
                .session
                .selection
                .iter()
                .filter_map(|s| match s {
                    solidcraft_engine::Sel::SketchConstraint { id } => Some(id.clone()),
                    _ => None,
                })
                .collect();
            if id == "sketch.toggle_diameter" && dimensions.is_empty() {
                if let [solidcraft_engine::Sel::SketchCurve { id: curve_id, sketch }] = self.session.selection.as_slice()
                    && sketch.is_none_or(|s| Some(s) == self.session.active_sketch)
                    && let Some(sid) = self.session.active_sketch
                {
                    let state = crate::open_meshing::session_world(&self.session);
                    if let Some(cid) = state.sketch(sid).and_then(|ss| crate::dim_view::single_radial_dimension(&ss.sketch, curve_id)) {
                        dimensions.push(cid);
                    }
                } else if crate::dim_view::toggle_radial_placement(self) {
                    return;
                }
            }
            if dimensions.is_empty() {
                self.set_status(tr!(self, "ui.toggle_dimension_select_first"), false);
                return;
            }
            for constraint in dimensions {
                if let Err(why) = self.run(id, json!({ "constraint": constraint })) {
                    self.set_status(why, true);
                }
            }
            return;
        }
        // Front … Isometric (Ctrl+1…7 by default) turn the view as the navigator's faces do. The
        // flat pattern is a 2D page: it has no other side to turn to.
        if solidcraft_engine::standard_view(id).is_some() {
            if !dialogs_sheet::flat_active(self) {
                // `view.isometric` → "isometric", which `StandardView::parse` reads as Iso.
                self.animate_view(id.trim_start_matches("view."));
                self.home.open = false;
            }
            return;
        }
        // Print Face (Ctrl+B) acts on the selected face at once: it has no dialog.
        if id == "body.print_face" {
            print_face_ui::toggle(self);
            return;
        }
        if id == "view.normal_to" {
            if self.run(id, json!({"camera": self.cam})).is_ok() {
                self.show_normal_view(viewport::selection_bounds(self));
            }
            return;
        }
        // In Annotate mode, Dimension (its Annotate button, its key) dimensions on an annotation
        // plane (RFC 0025): one Dimension command, as the shared controls have it.
        if id == model_gdt::DIMENSION && model_gdt::dimensions_on_a_plane(self) {
            // An open editor puts its timeline back first, then the mode begins.
            if self.editing_state.is_some() || self.applying.is_some() {
                dialogs::cancel(self);
            }
            model_gdt::enter_mode_for(self, id);
            model_gdt::start_dimension(self);
            return;
        }
        // A drawing tool on the SKETCH tab kept shown outside a sketch (#7904) starts Create
        // Sketch, on the selected plane or planar face or else on the plane picked next, and then
        // the tool, as the tool's shortcut does outside a sketch (`keymap::press`).
        if workspace::starts_a_sketch(self, id)
            && let Some(then) = solidcraft_engine::find_command(id).map(|c| c.id)
        {
            self.start("sketch.create");
            if let Some(d) = self.dialog.as_mut().filter(|d| matches!(d.kind, dialogs::Kind::Sketch)) {
                d.then_start = Some(then);
            }
            // The ribbon stays on SKETCH while the plane is picked, not on Create Sketch's MODEL.
            self.ui.tab = "SKETCH".into();
            return;
        }
        // The command whose dialog waits for this sketch goes back to it.
        if command_sketch::start_hook(self, id) {
            return;
        }
        // A disabled command starts nothing, however it was reached. The toolbar greys its
        // button, but a shortcut, the command palette and the control channel all land here.
        // Its reason goes to the status line, so the refusal is never silent.
        if let Some(info) = solidcraft_engine::find_command(id).map(|c| c.info(&self.session))
            && let Some(why) = info.disabled_reason
        {
            let label = self.tr_command(id, info.label).to_string();
            let why = self.tr_label(&why).to_string();
            self.set_status(format!("{label}: {why}"), true);
            return;
        }
        // The ribbon's Ground acts on the selected placements, or the components picked in the
        // Browser, as the Browser's Placement ▸ Ground does (#14911). It used to run with no
        // occurrence and the engine answered "`occurrence` must be an id or name".
        if id == "occurrence.ground" {
            self.ground_selected_occurrences();
            return;
        }
        // The ribbon's Break Link acts on the linked components among what is selected, as
        // Ground does on the placements. It used to run with no component and the engine
        // answered "`component` must be a component id or name".
        if id == "component.break_link" {
            self.break_links_of_selected_components();
            return;
        }
        // The window asks for the file; run with no parameters the command could only fail.
        if id == weld_import::COMMAND {
            weld_import::open(self);
            return;
        }
        // The name is typed in its box; run with no weld and no name the command could only fail.
        if id == "weld.rename" {
            browser::rename_picked_weld(self);
            return;
        }
        // Run with no class the command only reads it: say it, and where it is set.
        if id == "weld.execution_class" {
            let class = self.session.doc.weld_execution_class.map_or(solidcraft_ui_text::tr_label("None"), |c| c.name());
            self.set_localized_status(tr!(self, "ui.weld.execution_class_now", class = class), false);
            return;
        }
        // From the command search: the weld list of every weld, once its file is chosen.
        if id == weld_export::COMMAND {
            weld_export::save(self, json!({}));
            return;
        }
        if render_workspace::start_interactive(self, id) {
            return;
        }
        match id {
            "tab.view.pop_out" => {
                let view = self.docs.views.active().id;
                crate::design_view_ui::move_to_window(self, view, json!("new"));
                return;
            }
            "tab.view.move_to_window" => {
                crate::view_windows::cycle_view(self);
                return;
            }
            // with no values they act on every weld of the design
            "weld.to_bodies" | "weld.symbol.look" => {
                browser::start_on_welds(self, id);
                return;
            }
            "weld.next" | "weld.previous" => {
                browser::step_weld(self, id);
                return;
            }
            "browser.isolate" if browser::isolate_picked_welds(self) => return,
            _ => {}
        }
        if id == "view.body_styles" {
            let _ = self.run(id, json!({"enabled": !self.ui.use_body_styles}));
            return;
        }
        // Set Current View as Home captures the on-screen camera, like the ViewCube menu's
        // `ui.setHome` action (#35165), leaving the active tool and ribbon tab untouched.
        // Programmatic `view.set_home` still takes an explicit camera.
        if id == "view.set_home" {
            view_gizmo::set_home(self);
            return;
        }
        // A rendered result pans and zooms only: rolling would turn the model's view, which it hides.
        if (id == "view.level" || crate::navigation::rolls_view(id).is_some()) && render_workspace::result_active(self) {
            self.set_status(tr!(self, "render.result_navigation"), false);
            return;
        }
        // A display toggle leaves the current modelling tool and camera in place, and the ribbon
        // where it is: F6, the navigation bar and the navigator never went through `start`, so
        // command search and the VIEW tab's menus must not move the tab either (#10540).
        if matches!(
            id,
            "view.fit"
                | "view.home"
                | "view.level"
                | "view.roll_left"
                | "view.roll_right"
                | "select.dimensions_on_click"
                | "view.tool.zoom"
                | "view.pan_mode"
                | "view.orbit_mode"
                | "view.zoom_mode"
                | "view.spin"
                | "view.wireframe"
                | "view.grid"
                | "view.quick_measure"
                | "view.ground_shadow"
                | "view.navigation_bar"
                | "view.browser"
                | "view.timeline"
                | "view.parts_library"
                | "view.review"
                | "view.next_tab"
                | "view.previous_tab"
                | "sketch.line.segment_kind"
                | "sketch.snap.next"
                | "sketch.snap.previous"
                | crate::snap_cycle::HOLD
                | "tab.view.open"
                | "tab.view.preview_selection"
                | "tab.view.reopen"
                | "browser.expand_all"
                | "browser.expand_visible"
                | "browser.collapse_all"
        ) {
            let _ = self.run(id, json!({}));
            return;
        }
        // They act on the selected features and folders, and the ribbon keeps its tab.
        if matches!(id, "timeline.group" | "timeline.move_to_group") {
            timeline_folders::start(self, id, opener);
            return;
        }
        // A display choice opens its choices, as the navigation bar's menus do: run with no
        // parameters it could only fail (#8868); so does the selection filter's mode (#11505). The choices menu is not the command's ribbon
        // place, so the ribbon keeps its tab however the menu was opened (#10540).
        let choice = match id {
            "view.visual_style" => Some(context_menu::Target::VisualStyle),
            crate::drag_scope::COMMAND => Some(context_menu::Target::DragScope),
            "view.apply" => Some(context_menu::Target::RestoreView),
            "view.frame" => Some(context_menu::Target::SetViewOrientation),
            "view.tool" => Some(context_menu::Target::ViewTool),
            "select.filter" => Some(context_menu::Target::SelectionFilter),
            "select.mode" => Some(context_menu::Target::SelectionMode),
            _ => None,
        };
        if let Some(target) = choice {
            self.open_choice_menu(opener, target);
            return;
        }
        // The ribbon moves to the command's tab; a command that starts nothing puts it back, so
        // a refusal is answered on the tab the user started from, as a disabled command above
        // already is (#10540).
        // Measure only reads the model, so it opens where the user is, the Sketch tab in a sketch
        // included, and leaves the ribbon there (#25368). So do Save Mesh and the Send to commands,
        // which write the bodies out and change nothing in the design (#31430).
        if id != "inspect.measure" && !dialogs_save_mesh::opens(id) {
            self.command_tab_before_start = Some(self.ui.tab.clone());
            workspace::select_command_tab(self, id);
        }
        if id == "occurrence.move" {
            joint_handles::start(self);
            return;
        }
        // One selected placement opens Move/Copy on it the same way as its Browser menu (it
        // moves by its placement), retaining the exact instance path and the grounding and
        // rigid-group restrictions, and asking nothing about its pending move first. Selected
        // bodies, or a component picked in the tree, open Move/Copy on those.
        if id == "solid.move"
            && let [solidcraft_engine::Sel::Occurrence { path }] = self.session.selection.as_slice()
        {
            let target = context_menu::Target::Occurrence { path: path.clone() };
            if let Some(item) = context_menu::items(self, &target).into_iter().find(|item| item.id == "ui.moveOccurrence") {
                context_menu::run_item(self, &item, egui::Pos2::ZERO);
            }
            return;
        }
        if matches!(id, "inspect.colored_components" | "inspect.surface_types" | "inspect.weld_check") {
            drop(self.run(id, serde_json::json!({})));
            return;
        }
        if id == "material.properties.validate" {
            self.material_card_review = Some(material_card_review::ReviewWindow::default());
            self.home.open = false;
            return;
        }
        if id == "library.export" {
            dialogs_library::start_export(self);
            return;
        }
        if id == "view.layout" {
            let mode = if self.ui.layout == ui_kit::LayoutMode::Floating { "compact" } else { "floating" };
            let _ = self.run(id, json!({"mode":mode}));
            return;
        }
        if id == "view.render_focus" {
            let _ = self.run(id, json!({"on": !self.shell.render_focus}));
            return;
        }
        if id == "view.render_browser" {
            let _ = self.run(id, json!({"open": !self.render_workspace.view.browser_open}));
            return;
        }
        if id == "view.shots_strip" {
            let _ = self.run(id, json!({"visible": !self.preferences.render_shots_strip}));
            return;
        }
        if id == "view.history_layout" {
            let _ = self.run(id, json!({}));
            return;
        }
        // Profiles are named and picked in Preferences.
        if id.starts_with("settings.profile.") {
            prefs::open_at(self, prefs::PAGE_GENERAL);
            return;
        }
        if id == "view.ambient_occlusion" {
            let _ = self.run(id, json!({"enabled": !self.preferences.ambient_occlusion}));
            return;
        }
        // Send to Slicer always asks which slicer (the dialog pre-selects the last one).
        if matches!(id, "file.send_to_slicer" | "file.open_in_easyprint") && !dialogs_save_mesh::available(self) {
            self.set_status(tr!(self, "ui.send_to_slicer_unavailable").to_string(), true);
            self.restore_command_tab();
            return;
        }
        if id == "file.send_to_app" && !dialogs_save_mesh::apps_available(self) {
            self.set_status(tr!(self, "ui.send_to_app_unavailable").to_string(), true);
            self.restore_command_tab();
            return;
        }
        if id == "view.perspective" {
            let _ = self.run(id, json!({"enabled": !self.ui.perspective}));
            return;
        }
        if id == "view.angle_readout" {
            let _ = self.run(id, json!({"enabled": !self.preferences.show_view_angles}));
            return;
        }
        if id == "view.origin_axes_across_view" {
            let _ = self.run(id, json!({"enabled": !self.preferences.origin_axes_across_view}));
            return;
        }
        if id == "view.scale_bar" {
            let _ = self.run(id, json!({"enabled": !self.preferences.scale_bar}));
            return;
        }
        // Another command ends Edit Text (its dialog is not a feature edit to keep).
        sketch_text_move::cancel_drag(self);
        if sketch_text::editing(self) || self.dialog.as_ref().is_some_and(|d| matches!(d.kind, dialogs::Kind::TextMove(_))) {
            dialogs::cancel(self);
        }
        // Moving selected placements can continue from their pending positions. A tool that
        // edits geometry still asks whether to capture or revert them first.
        let moving_placements = id == "solid.move"
            && !self.session.selection.is_empty()
            && self.session.selection.iter().all(|sel| matches!(sel, solidcraft_engine::Sel::Occurrence { .. }));
        if !moving_placements && !(id == "sketch.dimension" && self.session.active_sketch.is_some()) && browser::asks_capture(self, id) {
            self.tree.capture_prompt = Some(id.to_string());
            return;
        }
        // A line-type toggle changes the current drawing, including a partly picked shape.
        // Handle it before cancelling tools or inline dimensions.
        if id == "sketch.construction" {
            sketch_palette::toggle_construction(self);
            return;
        }
        if id == "sketch.merge_lines" {
            sketch_modify_ui::merge_selected_lines(self);
            return;
        }
        if id == "doc.open" {
            self.file_load.home_at_start = self.home.open;
        }
        dim_view::cancel();
        // Finish Sketch adds the spline still being placed, so it has to reach `finish_sketch`
        // with its drawing tool (#7958). Every other command ends the tool it replaces.
        if id != "sketch.finish" {
            self.tool = None;
        }
        self.home.open = false;
        if dialogs_sheet::start_export(self, id) || toolbar::start_export(self, id) {
            return;
        }
        if id == "component.finish_edit" {
            edit_in_place::finish(self);
            return;
        }
        // The picked section is placed (chord, pivot, position, angle, previewed) before OK adds it.
        if id == "sketch.insert_airfoil" {
            self.pick_file(tr!("insert_airfoil.filter"), &["dat"], |app, path| {
                if let Some(path) = path {
                    dialogs_insert_airfoil::open(app, path);
                }
            });
            return;
        }
        // The picked drawing is placed (position and scale, previewed) before OK adds it.
        if let Some(ext) = id.strip_prefix("sketch.insert_").filter(|e| matches!(*e, "dxf" | "svg")) {
            let command = id.to_string();
            self.pick_open_for(&[ext], move |app, path| {
                if let Some(path) = path {
                    dialogs_insert_drawing::start(app, &command, path);
                }
            });
            return;
        }
        if id == "file.insert_gerber" {
            // Every board goes in here, whatever it comes as: a KiCad board with its own options, or
            // a board's fabrication files as one (a zip, a folder, or any file in its folder, each
            // file's layer found from what it says). The picker offers them all first, as any board
            // file does, then each kind on its own for someone narrowing it down (#26309). On the web
            // only the chosen file is uploaded, not its folder.
            let fabrication: &[&str] = if cfg!(target_arch = "wasm32") { &["zip"] } else { &solidcraft_engine::io::BOARD_EXTENSIONS };
            // On the web the picked file is the only one uploaded, and a project file stands for a
            // board beside it: there a board is the board itself.
            let kicad: Vec<&str> = solidcraft_engine::io::formats::find("kicad")
                .map(|format| format.extensions)
                .unwrap_or_default()
                .iter()
                .copied()
                .filter(|extension| !(cfg!(target_arch = "wasm32") && *extension == "kicad_pro"))
                .collect();
            let mut any = fabrication.to_vec();
            for extension in &kicad {
                if !any.contains(extension) {
                    any.push(extension);
                }
            }
            let filters = [
                OpenFilter::named(tr!("ui.insert_pcb.filter_any"), &any),
                OpenFilter::named(tr!("ui.insert_pcb.filter_fabrication"), fabrication),
                OpenFilter::named(tr!("ui.insert_pcb.filter_kicad"), &kicad),
            ];
            self.pick_open_filters(&filters, |app, path| {
                if let Some(path) = path {
                    file_load::insert_board(app, &path, cfg!(target_arch = "wasm32"));
                }
            });
            return;
        }
        if id == "component.update_links" && self.edit_in_place.active.is_some() {
            // In a part edited in place it also refreshes the assembly around it.
            edit_in_place::refresh(self);
            if self.session.doc.links.is_empty() {
                return;
            }
        }
        if id == "component.update_links" && !self.session.doc.links.is_empty() {
            // Reading the linked designs again takes a while in a large assembly: off the window
            // thread, the overlay naming the one being read (#5329). A link on a network server
            // not allowed yet asks first.
            network_prompt::update_links(self);
            return;
        }
        if id == "component.insert_design" {
            // The designs open in other tabs first, each a click away, then Browse… (#8570).
            if self.preferences.insert_lists_open_designs && !documents::other_designs(self).is_empty() {
                if let Some(rect) = opener {
                    context_menu::toggle_for(self, rect, rect.left_bottom(), context_menu::Target::InsertDesign);
                } else {
                    let at = self.viewport.rect.map(|rect| rect.center()).unwrap_or(egui::pos2(300.0, 200.0));
                    context_menu::open_for(self, at, context_menu::Target::InsertDesign);
                }
            } else {
                self.pick_design_to_insert();
            }
            return;
        }
        if id == "doc.open" {
            // Open asks for the file (and a board for its import options) rather than running
            // the command with no path.
            self.pick_open_file();
            return;
        }
        if id == "component.relink" {
            linked_source::start_selected(self);
            return;
        }
        if id == "file.insert_mesh" {
            // Insert Mesh is an explicit ask for a mesh: a PLY chosen here is read as one (its
            // faces), after asking its unit, where any other way of inserting it is a point cloud.
            // Like Insert SVG it asks the host for its own kind of file (on the web a file dialog,
            // not the window that also opens and downloads designs), so the file comes straight
            // back here and nothing has to remember which command asked.
            use solidcraft_engine::io::formats::{ImportTarget, extensions_read_as};
            let folder = self.preferences.insert_mesh_folder.clone();
            self.in_open_folder(&folder, |app| {
                app.pick_open_many_for(&extensions_read_as(ImportTarget::Mesh), |app, paths| {
                    mesh_units::insert_chosen(app, paths);
                });
            });
            return;
        }
        if matches!(id, "file.insert_step" | "pointcloud.insert") {
            let folder = if id == "file.insert_step" { self.preferences.insert_step_folder.clone() } else { String::new() };
            self.pick_open_in(&folder, |app, path| {
                if let Some(path) = path {
                    app.insert_path_async(&path);
                }
            });
            return;
        }
        if !section_edit && !sketch_tools::start_hook(self, id) {
            return;
        }
        if remember_variant && solidcraft_engine::find_command(id).is_some_and(|c| c.info(&self.session).enabled) {
            self.preferences.sketch_variants.remember(id);
        }
        if id == "document.units" {
            if let Some(rect) = opener {
                context_menu::toggle_for(self, rect, rect.left_bottom(), context_menu::Target::Units);
            } else {
                let at = self.viewport.rect.map(|rect| rect.center()).unwrap_or(egui::pos2(300.0, 200.0));
                context_menu::open_for(self, at, context_menu::Target::Units);
            }
            return;
        }
        if id == "parameters.change" {
            if self.session.forms_prototype.is_some() {
                self.set_status(tr!(self, "forms.context.finish_before_parameters").to_owned(), true);
            } else {
                params_dialog::open(self);
            }
            return;
        }
        if matches!(id, "document.metadata" | "document.metadata.set") {
            if self.session.forms_prototype.is_some() {
                self.set_status(tr!(self, "forms.context.finish_before_properties").to_owned(), true);
            } else {
                design_properties::open(self);
            }
            return;
        }
        // Form mode: a tool that would change the design waits until the Form is finished.
        if forms_prototype::waits_for_form(self, id) {
            self.restore_command_tab();
            return;
        }
        if id == "sketch.inspect" {
            sketch_report::open(self);
            return;
        }
        if id == "document.inspect" {
            design_report::open(self);
            return;
        }
        if id == "assembly.bom" {
            if bom_panel::available(self) {
                bom_panel::set_focus_pending(self, true);
            } else {
                bom_panel::open(self);
            }
            return;
        }
        // Inspect → Measure → Properties: the window, not a reply nobody sees (#8095).
        if matches!(id, "component.properties" | "occurrence.properties") {
            design_properties::open_selected(self);
            return;
        }
        if id == "sketch.edit" {
            self.start_sketch_edit(opener);
            return;
        }
        // Joint Limits and Reach Point used to run with no joint or part, and the engine answered
        // "`joint` must be an id or name" (#39151).
        if id == "joint.limits" {
            self.start_joint_limits(opener);
            return;
        }
        // Reach Point in the window is dragging the part: `joint_drag` runs it on the release.
        if id == "joint.reach" {
            self.restore_command_tab();
            let hint = if self.dialog.is_some() || self.tool.is_some() || sketch_view::active_sketch(self).is_some() {
                tr!(self, "ui.reach_finish_edit")
            } else if !dialogs_assembly::any_joint_moves(self) {
                tr!(self, "ui.joints_none_move")
            } else if !drag_scope::moves_parts(self) {
                tr!(self, "ui.reach_enable_drag")
            } else {
                tr!(self, "ui.reach_by_dragging")
            };
            self.set_status(hint, false);
            return;
        }
        // Edit Feature from a key or command search: the selected feature opens for editing, as
        // the History bar's own Edit Feature does, rather than running with no feature (#35580).
        if matches!(id, "timeline.edit" | "timeline.redefine") {
            self.start_feature_edit();
            return;
        }
        if id == "sketch.finish" {
            self.finish_sketch();
            return;
        }
        if id == "sketch.cancel" {
            self.cancel_sketch();
            return;
        }
        // Press Pull: edges get a fillet, a fillet's round faces or a chamfer's flat ones alone reopen
        // their feature (its size changes, as `solid.press_pull` does: #1932, #4986), other curved
        // faces an offset, flat faces an offset or an extrude (#20226), profiles an extrude.
        if id == "solid.press_pull" {
            if let Some(pending) = &mut self.pending_feature_edit {
                pending.then_start(id);
                return;
            }
            if self.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Edge { .. })) {
                return self.start("solid.fillet");
            }
            let sel = &self.session.selection;
            let mut blends = sel.iter().filter_map(|s| match s {
                solidcraft_engine::Sel::Face { body, index, point } => Some((dialogs::blend_feature(&self.session, body, *index), *point)),
                _ => None,
            });
            // Its arrow sits on the edge of the face clicked. Beside other faces a round is one of
            // the walls to move: a groove cut by a rounded part has that part's rounds in it.
            if let Some((Some(blend), point)) = blends.next()
                && blends.all(|(other, _)| other == Some(blend))
            {
                return self.edit_feature_at(blend, Some(point));
            }
            let curved = sel.iter().any(
                |s| matches!(s, solidcraft_engine::Sel::Face { body, index, .. } if dialogs::planar_face(&self.session, body, *index).is_none()),
            );
            if curved {
                return self.start("solid.offset_face");
            }
            press_pull::open(self);
            return;
        }
        let interactive = self.interactive(id);
        if interactive && let Some(pending) = &mut self.pending_feature_edit {
            pending.then_start(id);
            return;
        }
        // Cancel before finishing a sketch or waiting for its history marker.
        if interactive && (self.editing_state.is_some() || self.applying.is_some()) {
            dialogs::cancel(self);
        }
        // The Annotate tab's tools enter Annotate mode first, as a sketch tool opens its sketch;
        // after an open editor is cancelled, so it puts its timeline back first.
        model_gdt::enter_mode_for(self, id);
        let starts_edit = solidcraft_engine::find_command(id).is_some_and(|spec| self.session.command_starts_edit(spec, &Value::Null));
        let previous_sketch = self.session.active_sketch.filter(|_| starts_edit);
        self.pre_command_cam = previous_sketch.is_some().then(|| self.settled_cam());
        if let (Some(sketch), "solid.box" | "solid.sphere" | "solid.torus" | "solid.wedge") = (previous_sketch, id) {
            let open = self.session.doc.sketch(sketch).ok();
            for sel in &mut self.session.selection {
                if let solidcraft_engine::Sel::SketchPoint { id } = sel {
                    // A point kept from a sketch finished before names that sketch, not this one,
                    // unless this one has a point of that whole id.
                    let id = id.as_str();
                    let own = open.is_some_and(|open| open.resolve_point(id).is_some());
                    let named = solidcraft_engine::Sel::point_sketch(id).filter(|_| !own);
                    let (sketch, id) = named.unwrap_or((sketch, id));
                    *sel = solidcraft_engine::Sel::ExternalSketchPoint { sketch, id: id.to_string() };
                }
            }
        }
        // A curve selected in the open sketch names no sketch. Once the sketch is finished, another
        // sketch's curve can have the same id, so a construction command gets it with its sketch.
        if let Some(sketch) = previous_sketch.filter(|_| id.starts_with("construct.")) {
            for sel in &mut self.session.selection {
                if let solidcraft_engine::Sel::SketchCurve { sketch: owner @ None, .. } = sel {
                    *owner = Some(sketch);
                }
            }
        }
        self.prepared_edit_starts.remove(&self.session.uid);
        // Finishing the sketch puts the timeline back and drops the selection, because a face
        // picked on a later feature would no longer exist. A profile of this sketch still does,
        // and Extrude and Revolve are started to use it (#22673); a point of this sketch likewise
        // places Box, Sphere, Torus and Wedge (#9403).
        let kept_sketch_sels: Vec<_> = match (previous_sketch, id) {
            (Some(sketch), "solid.extrude" | "solid.revolve") => self
                .session
                .selection
                .iter()
                .filter(|sel| matches!(sel, solidcraft_engine::Sel::Profile { sketch: owner, .. } if *owner == sketch))
                .cloned()
                .collect(),
            (Some(sketch), "solid.box" | "solid.sphere" | "solid.torus" | "solid.wedge") => self
                .session
                .selection
                .iter()
                .filter(|sel| matches!(sel, solidcraft_engine::Sel::ExternalSketchPoint { sketch: owner, .. } if *owner == sketch))
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        let finished = match crate::sketch_view::prepare_edit(self, id, &Value::Null) {
            Ok(event) => event,
            Err(error) => {
                self.set_status(error, true);
                return;
            }
        };
        for sel in kept_sketch_sels {
            if !self.session.selection.iter().any(|have| crate::selection::same_item(have, &sel)) {
                self.session.selection.push(sel);
            }
        }
        let finished_sketch = finished.filter(|event| matches!(event.domain, solidcraft_engine::SketchDomain::Model)).map(|event| event.sketch);
        if starts_edit {
            self.prepared_edit_starts.insert(self.session.uid, id.into());
        }
        crate::sketch_view::refresh_model(self);
        if self.session.needs_sketch_finish_evaluation() {
            self.start_after_roll = Some((id.to_string(), finished_sketch));
            self.command_tab_before_start = None;
            return;
        }
        self.start_interactive(id, finished_sketch);
    }

    /// The rest of [`SolveApp::start`], once any sketch `id` ends is finished.
    pub(crate) fn start_interactive(&mut self, id: &str, finished_sketch: Option<u64>) {
        if let Some(spec) = solidcraft_engine::find_command(id)
            && self.interactive(id)
            && id != "sketch.create"
        {
            self.last_command = Some((spec.id.to_string(), spec.label.to_string()));
        }
        if matches!(id, "form.pipe" | "form.extrude" | "form.revolve" | "form.surface") {
            forms_prototype::start_source(self, id);
            return;
        }
        if id == "form.edit_face" {
            // Convert to Freeform: the selected face's net opens in Form mode. The button is the
            // user's explicit choice, so an analytic face goes onto its exact NURBS form.
            let face = match self.session.selection.as_slice() {
                [solidcraft_engine::Sel::Face { body, point, .. }] => {
                    Some(json!({"body": body, "face": [point.x, point.y, point.z], "freeform": true}))
                }
                _ => None,
            };
            match face {
                Some(params) => {
                    if let Err(error) = self.run(id, params) {
                        self.set_status(error, true);
                    }
                }
                None => self.set_status(self.tr(msg!("forms.edit_face.pick_face")).to_owned(), false),
            }
            return;
        }
        if id == "form.prototype.create" {
            // One Form mode with two doors: the Model tab starts a solid Form, the Surface tab a
            // surface Form. The Form's card switches it after.
            let result = if self.ui.tab == "SURFACE" { "surface" } else { "solid" };
            if let Err(error) = self.run(id, json!({"result": result})) {
                self.set_status(error, true);
            }
            return;
        }
        if id == "sketch.project"
            && self.preferences.project_options_dialog
            && let Some(mut d) = dialogs::Dialog::for_command(self, id)
        {
            if let Some(sketch) = finished_sketch {
                d.take_sketch_profile(&self.session, sketch);
            }
            d.take_preselection(&mut self.session);
            self.view_windows.start_tool_panel(self.docs.current_tab());
            self.dialog = Some(d);
            return;
        }
        // 3D Sketch has no plane to pick (#19426): the sketch opens at once with 3D Line running
        // in it. The view stays as it is, as there is no plane to turn to.
        if id == "sketch.create3d" {
            if self.run(id, json!({})).is_ok() {
                // A person started it, so an empty one goes when it finishes, as after Create Sketch.
                self.session.mark_sketch_entered_by_person();
                self.start("sketch.line3d");
            } else {
                self.restore_command_tab();
            }
            return;
        }
        let id = sketch3d::tool_command(self, id);
        if let Some(mut t) = tools::Tool::for_command(id) {
            if id == brush_3d::COMMAND && self.session.active_sketch.is_none() {
                let name = self.session.doc.unique_name("Brush");
                if let Err(error) = self.run("sketch.create3d", json!({"name": name})) {
                    self.set_status(error, true);
                    self.restore_command_tab();
                    return;
                }
                self.session.mark_sketch_entered_by_person();
            }
            if t.kind == tools::Kind::Brush3d {
                let Some(sketch) = self.session.active_sketch else { return };
                self.ink_sketches.insert(self.session.uid, sketch);
                // Started from the Annotate tab, it stays there: its panel has Done.
                if self.ui.tab == "SKETCH" && self.ui.mode_return_tab.as_deref() == Some("ANNOTATE") {
                    self.ui.tab = "ANNOTATE".into();
                }
            }
            t.classic = self.preferences.construction_line_classic;
            t.arc_modes = self.preferences.sketch_arc_tangent_snap;
            if t.classic && solidcraft_engine::cmd::construction_line_mode(id).is_some() {
                // The classic switch starts at Construction, whatever the palette chose last.
                t.line_type = 3;
            }
            // A selection the constraint takes whole runs it at once (`CommandSpec::for_selection`).
            if let Some(params) = solidcraft_engine::find_command(id).and_then(|c| c.for_selection(&self.session)) {
                if let Ok(reply) = self.run(id, params) {
                    let _ = self.session.execute("select.clear", &json!({}));
                    // What the command had to say comes first, as in the tool (#30210).
                    let applied = tr!(self, "sketch.constraint_applied");
                    self.set_status(tools::result_note(&reply).unwrap_or(applied), false);
                }
                return;
            }
            if id == "sketch.project"
                && let Some(refs) = tools::projection_preselection(&self.session.doc, &self.session.selection)
            {
                if self.run(id, json!({"refs":refs})).is_ok() {
                    let _ = self.session.execute("select.clear", &json!({}));
                    self.set_status(tr!(self, "sketch.projection_applied"), false);
                }
                return;
            }
            // Collinear and Tangent also take a curve and an origin axis from the selection
            // (#15461): the axis as the sketch's own x / y, or its reference, which the command
            // projects. Two curves are taken by the commands' own selection hooks above.
            let active = self.session.active_sketch;
            if tools::takes_axis_curve(id)
                && let [first, second] = self.session.selection.as_slice()
                && let Some((curve, s, axis, curve_first)) = match (first, second) {
                    (solidcraft_engine::Sel::SketchCurve { id: c, sketch: s }, solidcraft_engine::Sel::Axis { name, .. }) => Some((c, s, name, true)),
                    (solidcraft_engine::Sel::Axis { name, .. }, solidcraft_engine::Sel::SketchCurve { id: c, sketch: s }) => {
                        Some((c, s, name, false))
                    }
                    _ => None,
                }
                && s.is_none_or(|sid| Some(sid) == active)
                && {
                    let state = crate::open_meshing::session_world(&self.session);
                    let sketch = active.and_then(|sid| state.sketch(sid)).map(|ss| &ss.sketch);
                    sketch.is_none_or(|sk| sk.wire_index(curve).is_none()) && tools::curve_compatible_with_constraint(id, sketch, curve)
                }
                && let Some(axis) = tools::axis_operand(self, axis)
                && axis != json!(curve)
            {
                let params = if curve_first { json!({ "a": curve, "b": axis }) } else { json!({ "a": axis, "b": curve }) };
                if self.run(id, params).is_ok() {
                    let _ = self.session.execute("select.clear", &json!({}));
                    self.set_status(tr!(self, "sketch.constraint_applied"), false);
                }
                return;
            }
            if tools::is_constraint_pick_tool(&t)
                && let Some(sid) = self.session.active_sketch
            {
                let state = crate::open_meshing::session_world(&self.session);
                if let Some(ss) = state.sketch(sid) {
                    t.spline_handles = crate::viewport::selected_spline_handle_parents(&ss.sketch, &self.session.selection);
                }
            }
            if id == "sketch.dimension" {
                if tools::seed_dimension_preselection(self, &mut t) {
                    t.preselected = true;
                    let _ = self.session.execute("select.clear", &json!({}));
                } else if !self.session.selection.is_empty() {
                    let _ = self.session.execute("select.clear", &json!({}));
                }
            } else if tools::seed_constraint_preselection(self, &mut t) {
                t.preselected = true;
                let _ = self.session.execute("select.clear", &json!({}));
            } else if tools::is_constraint_pick_tool(&t) && !self.session.selection.is_empty() {
                let _ = self.session.execute("select.clear", &json!({}));
            }
            if self.session.has_selection()
                && (matches!(t.kind, tools::Kind::Draw(_) | tools::Kind::Brush3d) || crate::sketch_tools::is_drawing_tool(id))
            {
                let _ = self.session.execute("select.clear", &json!({}));
            }
            // An open sketch window would keep the keyboard from the tool's size boxes.
            if self.dialog.as_ref().is_some_and(|d| matches!(d.kind, dialogs::Kind::SketchModify(_))) {
                dialogs::cancel(self);
            }
            sketch_tools::clear_snap();
            t.spline_degree = sketch_palette::spline_degree(self);
            self.tool = Some(t);
            self.set_tool_hint(tools::hint(id));
            sketch3d::tool_started(self);
            return;
        }
        // Insert Fastener and Standard Parts open the parts gallery first: a part is picked there,
        // by looking at it or by searching for it, and the Insert Part dialog then opens on it.
        // `parts.insert` keeps opening the dialog straight away, for a script, the control channel
        // and MCP, which pick the parameters themselves.
        if matches!(id, "parts.fastener" | "parts.library") && self.parts_pick.is_none() {
            // A dialog that is already open would keep the gallery from opening at all: it closes
            // first, as Esc would, and the gallery takes its place.
            if self.dialog.is_some() {
                dialogs::cancel(self);
            }
            parts_gallery::open(self);
            return;
        }
        let dialog = dialogs::Dialog::for_command(self, id);
        // The gallery's choice is spent opening the dialog; the next one starts there again.
        self.parts_pick = None;
        if let Some(mut d) = dialog {
            if let Some(sketch) = finished_sketch {
                d.take_sketch_profile(&self.session, sketch);
                d.name_finished_sketch(&self.session, sketch);
            }
            d.take_centreline_axis(&self.session, finished_sketch);
            // Not in `for_command`, which also builds the dialog an edit fills in.
            hole_presets::recall_last(self, &mut d);
            d.take_preselection(&mut self.session);
            let extrude = matches!(d.kind, dialogs::Kind::Extrude { .. });
            self.view_windows.start_tool_panel(self.docs.current_tab());
            self.dialog = Some(d);
            if extrude {
                self.turn_for_extrude();
            }
            return;
        }
        // Undo and redo can recompute much of the history: off the window thread when slow.
        if matches!(id, "edit.undo" | "edit.redo") {
            let _ = self.run_heavy(id, json!({}));
            return;
        }
        // Check Mesh repairs a copy of the mesh, seconds on a large scan: off the window thread too.
        // The run here then finds the report kept. Auto Constrain solves the sketch many times
        // over: off the window thread when slow.
        if id == "mesh.check" || deferred::auto_constrains(id) {
            if self.run_heavy(id, json!({})).is_err() {
                self.restore_command_tab();
            }
            return;
        }
        // Move Features to Component takes the features selected in the Browser or the History,
        // into the active component; started with none, it says so instead of the command's
        // "`features` must list 1...1000 features" (#18702).
        if id == "component.move_features" {
            let features = timeline::selected_feature_ids(self);
            if features.is_empty() {
                let hint = tr!(self, "ui.move_features_needs_features").to_owned();
                self.set_status(hint, true);
                self.restore_command_tab();
            } else if self.run(id, json!({ "features": features })).is_err() {
                self.restore_command_tab();
            }
            return;
        }
        // Installed Slicers only answers with what it found: started from command search or a
        // key the user bound, it says so in the status line instead of doing nothing visible
        // (#29524).
        if id == "file.slicers" {
            match self.run(id, json!({})) {
                Ok(found) => {
                    let text = self.slicers_found_status(&found);
                    self.set_localized_status(text, false);
                }
                Err(_) => self.restore_command_tab(),
            }
            return;
        }
        // Change Part Size with no standard part selected (its dialog had nothing to open on).
        if matches!(id, "parts.resize" | "weld.part.edit") {
            dialogs_part_size::needs_a_part(self);
            self.restore_command_tab();
            return;
        }
        // The command either runs or starts nothing: a refusal (a missing parameter, nothing to
        // work on) leaves the ribbon on the tab it was started from, as a disabled command does
        // (#10540).
        if self.run(id, json!({})).is_err() {
            self.restore_command_tab();
        }
    }

    /// The status line for Installed Slicers' result: the slicers' names, or that none was found.
    pub(crate) fn slicers_found_status(&self, found: &Value) -> String {
        let names: Vec<&str> = found["slicers"].as_array().into_iter().flatten().filter_map(|s| s["name"].as_str()).collect();
        if names.is_empty() {
            tr!(self, "ui.no_slicer_found").to_owned()
        } else {
            tr!(self, "ui.slicers_found", slicers = &names.join(", ")).to_owned()
        }
    }

    /// Does starting `id` open a tool or a dialog?
    pub(crate) fn interactive(&self, id: &str) -> bool {
        matches!(id, "form.prototype.create" | "form.pipe" | "form.extrude" | "form.revolve" | "form.surface")
            || tools::Tool::for_command(id).is_some()
            || dialogs::Dialog::opens_for(self, id)
    }

    /// Does `start` do something of its own with `id`, rather than run it with no values: open a
    /// tool or a dialog, go to its settings in the Render workspace, or give it its values (a
    /// toggle's new state, the selection)? Command search lists such a command (#9734).
    pub(crate) fn starts_its_own_way(&self, id: &str) -> bool {
        STARTED_WITH_VALUES.contains(&id)
            || STARTED_BY_PREFIX.iter().any(|prefix| id.starts_with(prefix))
            || toolbar::file_menu_row(id).is_some()
            || render_workspace::ribbon_starts(id)
            || self.interactive(id)
    }

    /// The ribbon has no sketch argument: use one unambiguous sketch pick, otherwise ask.
    fn start_sketch_edit(&mut self, opener: Option<egui::Rect>) {
        use solidcraft_engine::{Sel, doc::FeatureKind};
        let mut sketches: Vec<u64> = self
            .session
            .selection
            .iter()
            .filter_map(|s| match s {
                Sel::Feature { id } => Some(*id),
                Sel::Profile { sketch, .. } | Sel::ExternalSketchCurve { sketch, .. } | Sel::ExternalSketchPoint { sketch, .. } => Some(*sketch),
                Sel::SketchCurve { sketch, .. } => *sketch,
                _ => None,
            })
            .filter(|id| self.session.doc.feature(*id).is_some_and(|f| matches!(f.kind, FeatureKind::Sketch { .. })))
            .collect();
        sketches.sort_unstable();
        sketches.dedup();
        let sketch = match sketches.as_slice() {
            [id] => Some(*id),
            [] => self.session.active_sketch,
            _ => None,
        };
        if let Some(id) = sketch {
            self.edit_feature(id);
        } else {
            dialogs::cancel(self);
            self.tool = None;
            self.open_choice_menu(opener, context_menu::Target::EditSketch);
        }
    }

    /// Joint Limits started without a joint: Edit Joint opens on the limits of the one picked in
    /// the Browser or the History, or of the only one that moves; otherwise a list asks which.
    fn start_joint_limits(&mut self, opener: Option<egui::Rect>) {
        if let Some(pending) = &mut self.pending_feature_edit {
            pending.then_start("joint.limits");
            return;
        }
        let movable: Vec<u64> = dialogs_assembly::limit_choices(self).into_iter().map(|(id, _)| id).collect();
        if movable.is_empty() {
            self.restore_command_tab();
            self.set_status(tr!(self, "ui.joints_none_move"), false);
            return;
        }
        let picked: Vec<u64> = movable.iter().copied().filter(|id| self.tree.picked_joints.contains(id)).collect();
        let joint = match (picked.as_slice(), movable.as_slice()) {
            ([id], _) => Some(*id),
            ([], [id]) if self.tree.picked_joints.is_empty() => Some(*id),
            _ => None,
        };
        dialogs::cancel(self);
        self.tool = None;
        match joint.and_then(|id| dialogs_assembly::edit_joint_limits(self, id)) {
            Some(dialog) => {
                self.view_windows.start_tool_panel(self.docs.current_tab());
                self.dialog = Some(dialog);
            }
            None => self.open_choice_menu(opener, context_menu::Target::JointLimits),
        }
    }

    /// Edit Feature started without a feature (a key, command search): the one selected feature,
    /// else a status line asking for one. While a change to the design is still being worked out
    /// (a Cancel Sketch or Finish Sketch rebuilding the history), it waits and says so: opening
    /// the editor first would take the sketch as it was, and a cancelled sketch's changes with it.
    fn start_feature_edit(&mut self) {
        match timeline::selected_feature_ids(self).as_slice() {
            [id] => self.edit_feature(*id),
            _ => self.set_status(tr!(self, "timeline.select_one_feature").to_owned(), true),
        }
    }

    /// Edit a feature: sketches open in sketch mode; other features roll the
    /// timeline back to just before themselves and reopen their dialog, filled in.
    pub fn edit_feature(&mut self, id: u64) {
        self.edit_feature_at(id, None);
    }

    /// [`Self::edit_feature`] from a feature row inside one placement of a component (the
    /// Browser's Features folder): that component is active while the feature is edited, so the
    /// edit happens in its placement, and the one active before comes back when the editor ends
    /// (#12720), as a sketch opened the same way does (#8127). A feature of the design itself, or
    /// of the component already active, is edited as it is.
    pub fn edit_feature_in(&mut self, id: u64, placement: Option<(u64, &[u64])>) {
        let Some((component, path)) = placement.filter(|(_, path)| !path.is_empty()) else {
            self.edit_feature(id);
            return;
        };
        // An editor still open from an earlier double-click ends first, giving back its own
        // component, so the one remembered here is the one the user sees before this click.
        dialogs::cancel(self);
        self.return_from_feature_edit();
        // A sketch opened from a placement's row would give its component back as the editor
        // finishes it, so the editor would open outside that component. The editor takes that
        // over: the component active before the sketch comes back once the editor ends.
        let active_sketch = self.session.active_sketch;
        let active_component = self.session.active_component;
        let sketch_return = self.pre_sketch_component.take_if(|pre| Some(pre.sketch) == active_sketch && pre.opened_in == active_component);
        let context = match &sketch_return {
            Some(pre) => (pre.component, pre.path.clone()),
            None => (self.session.active_component, self.session.active_occurrence_path.clone()),
        };
        let _ = self.run("component.activate", json!({"component": component, "occurrence": path.last(), "path": path}));
        let opened_in = self.session.active_component;
        let moved = (opened_in, &self.session.active_occurrence_path) != (context.0, &context.1);
        self.pre_edit_component = moved.then_some(PreEditComponent { feature: id, component: context.0, path: context.1, opened_in });
        self.edit_feature(id);
        // Nothing opened and the sketch is still open: it gives its component back itself.
        if sketch_return.is_some() && self.session.active_sketch.is_some() {
            self.pre_sketch_component = sketch_return;
            self.pre_edit_component = None;
            return;
        }
        // Nothing opened (a feature without an editor goes to the command palette): the
        // component comes back at once.
        self.return_from_feature_edit();
    }

    /// Once the editor of the feature a Browser double-click activated a component for has ended,
    /// however it ended (OK, Cancel, another command, a sketch finished), the component active
    /// before the double-click is active again (#12720). Unless another component was activated
    /// meanwhile: that one stays, as after a sketch.
    fn return_from_feature_edit(&mut self) {
        let Some(id) = self.pre_edit_component.as_ref().map(|pre| pre.feature) else { return };
        let open = self.dialog.as_ref().is_some_and(|d| d.editing.is_some_and(|(feature, _)| feature == id))
            || self.pending_feature_edit.as_ref().is_some_and(|pending| pending.feature() == Some(id))
            || self.session.active_sketch == Some(id)
            || forms_prototype::editing_feature(self, id)
            || self.dialog.as_ref().is_some_and(|d| matches!(&d.kind, dialogs::Kind::TsplineEdit(e) if e.feature == id));
        if open {
            return;
        }
        if let Some(pre) = self.pre_edit_component.take().filter(|pre| pre.opened_in == self.session.active_component) {
            self.restore_component(pre.component, pre.path);
        }
    }

    /// [`Self::edit_feature`] opened from a click at `at` on what the feature made: the dialog's
    /// arrow sits by that point (a fillet's or chamfer's edge nearest it).
    pub(crate) fn edit_feature_at(&mut self, id: u64, at: Option<cad_values::Vec3>) {
        use solidcraft_engine::doc::FeatureKind;
        // A Cancel or Finish Sketch still rebuilding the history in the background ends first:
        // opening an editor now would finish the sketch as it was and keep cancelled changes
        // (#35580). The status line says to wait, as the in-place editors do.
        if self.deferred.is_some() {
            self.set_status(tr!(self, "ui.edit_in_place_wait").to_owned(), true);
            return;
        }
        // A non-finite point (over the control channel) keeps the first edge.
        self.edit_anchor_hint = at.filter(|p| p.is_finite()).map(|p| (id, p));
        dialogs::cancel(self);
        // A feature edited in a contextual environment (a sketch, a Form) opens it there.
        if let Some(env) = self.session.doc.feature(id).and_then(|f| environment::for_feature(&f.kind)) {
            env.enter_feature(self, id);
            return;
        }
        let Some(f) = self.session.doc.feature(id) else { return };
        if matches!(f.kind, FeatureKind::Form { .. }) {
            forms_prototype::enter(self, id);
            return;
        }
        // A T-spline Surface opens its cage editor: redefining it would rebuild a flat grid. A
        // sketch being drawn is finished first (Finish Sketch, as Forms' editor does) and its tool
        // ends; when the finish is refused, the sketch stays open and no editor opens.
        if matches!(f.kind, FeatureKind::SurfaceTspline { .. }) {
            if self.session.active_sketch.is_some() {
                self.finish_sketch();
                if self.session.active_sketch.is_some() {
                    return;
                }
            }
            self.tool = None;
            tspline_edit::open(self, id);
            return;
        }
        if matches!(f.kind, FeatureKind::Sketch { .. }) {
            self.edit_sketch(id);
            return;
        }
        // Nothing here knows what it holds: it says so, and waits for the build that does.
        if let FeatureKind::NewerFileFeature { raw } = &f.kind {
            let why = raw.why();
            self.set_status(why, true);
            return;
        }
        let Some(idx) = self.session.doc.feature_index(id) else { return };
        let marker = self.finish_sketch_for_edit();
        let prepared = self.session.prepare_feature_edit_start(id).map_err(|error| error.to_string());
        if prepared.is_ok() {
            self.sketch_notices.dismiss(self.session.uid);
        }
        crate::sketch_view::consume_finishes(self);
        if let Err(error) = prepared {
            self.set_status(error, true);
            return;
        }
        self.tool = None;
        if self.session.doc.marker != marker || self.session.needs_sketch_finish_evaluation() {
            self.prepare_feature_edit(id, idx, marker);
            return;
        }
        let original = self.session.scratch();
        if dialogs::roll_marker(self, Some(idx)).is_err() {
            return;
        }
        self.open_feature_edit(id, marker, original);
    }

    /// Undo, Redo and the History bar would change the design under an open feature editor (Edit
    /// Hole, Edit Box, …), whose OK and Cancel then refuse it (#10688). They cancel the editor
    /// first, putting its marker back, as starting another tool does; while it is still opening
    /// they wait for it.
    pub(crate) fn close_editor_for_history(&mut self) -> Result<(), String> {
        if self.pending_feature_edit.is_some() {
            let why = tr!("ui.history_waits_for_editor").to_string();
            self.set_status(why.clone(), true);
            return Err(why);
        }
        if self.editing_state.is_some() || self.dialog.as_ref().is_some_and(|d| d.editing.is_some()) {
            dialogs::cancel(self);
        }
        Ok(())
    }

    fn open_feature_edit(&mut self, id: u64, marker: Option<usize>, original: Session) {
        self.editing_state = Some(dialogs::EditingState { source: self.session.scratch(), original });
        // The id check matters while another feature's reopening is still pending: a later call
        // for a feature id that is gone returns before it drops that pending edit.
        let hint = self.edit_anchor_hint.take().filter(|(f, _)| *f == id).map(|(_, p)| p);
        match dialogs::for_feature(self, id, marker) {
            Some(mut d) => {
                d.anchor_hint = hint;
                if !d.previews() {
                    self.editing_state = None;
                }
                self.dialog = Some(d);
            }
            None => {
                dialogs::restore_editing(self, marker);
                if let Some(f) = self.session.doc.feature(id) {
                    use solidcraft_engine::doc::FeatureKind;
                    let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                    // A loft with a section on a flat 3D sketch loop has an editor, which cannot
                    // show that section yet (#32026): say so, and what edits it.
                    if let FeatureKind::Loft { sections, .. } = &f.kind
                        && sections.iter().any(|sec| !sec.loop_3d.is_empty())
                    {
                        self.set_status(tr!(language, "ui.loft_3d_loop_no_editor"), false);
                        return;
                    }
                    let kind = match &f.kind {
                        FeatureKind::Import { .. } => language.text("ui.feature_kind.import"),
                        FeatureKind::MeshImport { .. } => language.text("ui.feature_kind.mesh_import"),
                        FeatureKind::MeshConvert { .. } => language.text("ui.feature_kind.mesh_convert"),
                        FeatureKind::MeshReduce { .. } => language.text("ui.feature_kind.mesh_reduce"),
                        FeatureKind::Repair { .. } => language.text("ui.feature_kind.repair"),
                        FeatureKind::Align { .. } => language.text("ui.feature_kind.align"),
                        FeatureKind::BodyTransfer { .. } => language.text("ui.feature_kind.body_transfer"),
                        FeatureKind::ConstructionAxis { .. } => language.text("ui.feature_kind.construction_axis"),
                        FeatureKind::ConstructionPoint { .. } => language.text("ui.feature_kind.construction_point"),
                        FeatureKind::CapturePosition { .. } => language.text("cmd.component_capture_position"),
                        _ => f.kind.base_name(),
                    };
                    self.set_status(tr!(language, "ui.feature_nothing_to_edit", kind = kind), false);
                }
            }
        }
    }

    /// Edit a sketch: roll the timeline to just after it (back, so later features don't hide
    /// it, or forward from before it, where it isn't built yet: #2716), turn the camera to face
    /// it, and remember the marker so Finish Sketch puts it back. Editing the sketch that is already open does nothing; editing another one
    /// finishes the current sketch first, so edit sessions never nest.
    pub fn edit_sketch(&mut self, id: u64) {
        self.edit_sketch_in(id, None);
    }

    /// Edit a sketch as [`SolveApp::edit_sketch`] does, in one placement of its component (a
    /// sketch row inside a component in the browser): that component is active while the sketch
    /// is open, and the one active before comes back when the sketch ends (#8127).
    pub fn edit_sketch_in(&mut self, id: u64, placement: Option<(u64, &[u64])>) {
        self.edit_sketch_at_view(id, placement, None);
    }

    pub(crate) fn edit_sketch_at_view(&mut self, id: u64, placement: Option<(u64, &[u64])>, view: Option<u64>) {
        self.open_sketch(id, placement, view, SketchOpen::Edit);
    }

    /// A sketch past the marker or suppressed has no geometry to edit without moving the marker.
    /// Finishing a rolled-back sketch or feature edit would restore its temporary marker.
    pub(crate) fn can_edit_sketch_in_place(&self, id: u64) -> bool {
        self.session.active_sketch != Some(id)
            && self.session.sketch_restore_marker().is_none()
            && self.pending_feature_edit.is_none()
            && self.dialog.as_ref().is_none_or(|dialog| dialog.editing.is_none())
            && self.session.model.state().sketch(id).is_some()
    }

    pub(crate) fn open_sketch(&mut self, id: u64, placement: Option<(u64, &[u64])>, view: Option<u64>, how: SketchOpen) {
        if how == SketchOpen::InPlace && !self.can_edit_sketch_in_place(id) {
            return;
        }
        let activate = |app: &mut Self| {
            if let Some((component, path)) = placement {
                let _ = app.run("component.activate", json!({"component": component, "occurrence": path.last(), "path": path}));
            }
        };
        if let solidcraft_engine::doc::FaceAttachmentStatus::Lost { message, .. } =
            self.session.placed_document().sketch_face_attachment(id, &self.session.model)
        {
            activate(self);
            browser::redefine_sketch(self, id);
            self.set_status(message, true);
            return;
        }
        if self.session.active_sketch == Some(id) {
            return;
        }
        if self.session.doc.feature_index(id).is_none() {
            return;
        }
        let marker = if how == SketchOpen::InPlace { json!(false) } else { json!(self.finish_sketch_for_edit()) };
        if let Err(error) = crate::sketch_view::prepare_edit(self, "sketch.edit", &json!({"sketch":id})) {
            self.set_status(error, true);
            return;
        }
        self.prepared_edit_starts.insert(self.session.uid, "sketch.edit".into());
        let before = self.settled_cam();
        let context = (self.session.active_component, self.session.active_occurrence_path.clone());
        self.tool = None;
        self.dialog = None;
        activate(self);
        if self.run("sketch.edit", json!({ "sketch": id, "restore_marker": marker, "view": view })).is_err() {
            self.restore_component(context.0, context.1);
            return;
        }
        // `sketch.edit` itself activates the component a face-attached sketch was drawn in.
        let opened_in = self.session.active_component;
        let moved = (opened_in, &self.session.active_occurrence_path) != (context.0, &context.1);
        self.pre_sketch_component = moved.then_some(PreSketchComponent { sketch: id, component: context.0, path: context.1, opened_in });
        self.session.mark_sketch_entered_by_person();
        // Rolling to a sketch clears the pick in the engine. Leave the in-place editor with
        // the same empty selection so Delete cannot act on the row that opened it.
        if how == SketchOpen::InPlace && !self.session.selection.is_empty() {
            let _ = self.run("select.clear", json!({}));
        }
        if how != SketchOpen::KeepView {
            self.open_sketch_camera(before, true);
        }
    }

    /// Make a component active again, in the placement it was active in.
    fn restore_component(&mut self, component: u64, path: Option<Vec<u64>>) {
        if (self.session.active_component, &self.session.active_occurrence_path) == (component, &path) {
            return;
        }
        let mut p = json!({ "component": component });
        if let Some(path) = path {
            p["occurrence"] = json!(path.last());
            p["path"] = json!(path);
        }
        let _ = self.run("component.activate", p);
    }

    /// Turn the view to face the sketch just opened, unless the "Turn to face a sketch when it
    /// opens" preference is off, and remember the view from `before` it and the one facing it for
    /// when the sketch ends (#7038). Returns whether the view turned.
    pub(crate) fn look_at_opened_sketch(&mut self, before: Camera) -> bool {
        // Only the UI calls this: the person is the one sketching, so an empty sketch goes when
        // it finishes.
        self.session.mark_sketch_entered_by_person();
        self.open_sketch_camera(before, true)
    }

    /// [`Self::look_at_opened_sketch`], turning the view only when `turn` asks for it. A command run
    /// from a script or an agent only remembers the view to go back to: the person or the agent that
    /// started the sketch there, or named its view, is the one to turn it.
    pub(crate) fn open_sketch_camera(&mut self, before: Camera, turn: bool) -> bool {
        let Some((view, sketch)) = self.session.sketching_view.zip(self.session.active_sketch) else { return false };
        if self.pre_sketch_cam.is_some_and(|pre| pre.sketch == sketch && pre.view == view && (!turn || pre.facing != pre.before)) {
            return false;
        }
        let painted = self.viewport.compass_view.unwrap_or_else(|| self.docs.views.active().id);
        // The Palette choice only changes how a person opens an existing sketch.
        // Scripted edits and new sketches retain the previous view behaviour.
        let remembered =
            if turn { self.sketch_last_views.to_open(sketch, self.ui.sketch_open_view).filter(|camera| camera.up == self.ui.up_axis) } else { None };
        let turn = turn && (remembered.is_some() || self.preferences.sketch_open_look_at);
        let _ = documents::with_sketch_camera(self, view, |app| {
            let before = if painted == view { before } else { app.settled_cam() };
            if let Some(to) = remembered {
                app.animate_to(to);
            } else if turn {
                dialogs::look_at_sketch(app);
            }
            let facing = app.settled_cam();
            app.sketch_camera_target = Some(facing);
            app.pre_sketch_cam = Some(PreSketchView { sketch, view, before, facing });
        });
        turn
    }

    /// Extrude opened: turn the view to isometric when Preferences say so, and remember the view
    /// from before for when the dialog closes (#9176).
    fn turn_for_extrude(&mut self) {
        if !self.preferences.extrude_view_isometric {
            return;
        }
        let before = self.pre_command_cam.take().unwrap_or_else(|| self.settled_cam());
        let mut to = before;
        to.set_view(StandardView::Iso);
        self.pre_extrude_cam = self.preferences.extrude_view_return.then_some(before);
        self.animate_to(to);
    }

    /// Once Extrude has closed, however it closed, the view goes back to where it was before
    /// Extrude turned it (#9176). Going back keeps the projection, as at the end of a sketch.
    fn return_from_extrude_view(&mut self) {
        // Put aside for its New Sketch, Extrude is still open (#6383).
        let parked = self.inline_sketch.as_ref().and_then(command_sketch::InlineSketch::parked);
        if self.dialog.iter().chain(parked).any(|d| matches!(d.kind, dialogs::Kind::Extrude { .. })) {
            return;
        }
        if let Some(before) = self.pre_extrude_cam.take() {
            self.animate_to(Camera { fov: self.settled_cam().fov, ..before });
        }
    }

    /// Where the camera is going: the end of the running camera animation, else where it is.
    pub(crate) fn settled_cam(&self) -> Camera {
        self.cam_anim.map_or(self.cam, |a| a.end())
    }

    /// Pass the original marker to the next editor. Restoring it between editors could finish
    /// in the background after the next rollback, moving the marker out from under that edit.
    fn finish_sketch_for_edit(&mut self) -> Option<usize> {
        self.pending_feature_edit
            .take()
            .map(|pending| pending.marker)
            .unwrap_or_else(|| self.session.sketch_restore_marker().unwrap_or(self.session.doc.marker))
    }

    /// Finish the active sketch: stop editing and restore the history marker Edit Sketch moved.
    /// The camera goes where the "When a sketch ends" preference says (#7038); by default it
    /// stays where it is, however the sketch is left.
    pub fn finish_sketch(&mut self) {
        self.leave_sketch("sketch.finish", None);
    }

    /// Cancel Sketch (#3838): leave the sketch without its changes. When the command refuses (the
    /// undo history no longer leads back to where the sketch was opened), the sketch stays open.
    pub fn cancel_sketch(&mut self) {
        self.leave_sketch("sketch.cancel", None);
    }

    fn leave_sketch(&mut self, command: &str, redefine: Option<(u64, u64)>) {
        // Finish Sketch adds a spline that is still being placed, as a right-click does (#7958);
        // a spline the command refuses keeps the sketch open with its points. Cancel Sketch
        // leaves without what was not finished.
        if command == "sketch.finish" && !sketch_tools::commit_pending_spline(self) {
            return;
        }
        self.prepare_sketch_exit();
        // Finish Sketch waits for an Auto Constrain still computing; Cancel Sketch gives it up.
        if command == "sketch.cancel" {
            self.drop_auto_constrain();
        }
        let serial = operations::serial();
        let result = if self.session.sketch_restore_marker().is_some() || self.auto_constraining() {
            // Finishing now restores the marker in the engine: evaluate the complete
            // command ahead so rebuilding later features stays off the window thread.
            self.run_heavy_as(command, json!({}), serial)
        } else {
            self.run(command, json!({}))
        };
        if let Some((uid, sketch)) = redefine {
            self.redefine_after_finish = Some((serial, uid, sketch));
            if !self.heavy_waiting(serial) {
                self.finish_plane_change(serial, &result);
            }
        }
    }

    /// A Finish may run now, wait behind a dimension edit, or compute again.
    /// Only the operation confirmed in the palette can open the plane picker.
    fn finish_plane_change(&mut self, serial: u64, result: &Result<Value, String>) {
        if let Some((_, uid, sketch)) = self.redefine_after_finish.take_if(|(pending, _, _)| *pending == serial)
            && uid == self.session.uid
            && let Ok(out) = result
            && out.get("sketch").and_then(Value::as_u64) == Some(sketch)
            && self.session.doc.feature(sketch).is_some()
        {
            browser::redefine_sketch(self, sketch);
        }
    }

    fn prepare_sketch_exit(&mut self) {
        sketch_text_move::cancel_drag(self);
        if sketch_text::editing(self) || self.dialog.as_ref().is_some_and(|d| matches!(d.kind, dialogs::Kind::TextMove(_))) {
            dialogs::cancel(self);
        }
        dim_view::cancel();
        self.tool = None;
    }

    /// Successful UI and programmatic exits share the same window cleanup.
    fn sketch_closed(&mut self, open: Option<u64>, finished: bool) {
        // Capture the actual editing tile before the existing exit preference restores
        // its earlier camera. A cancelled new sketch has no surviving feature to remember.
        if let Some(sketch) = open.filter(|sketch| self.session.doc.feature(*sketch).is_some())
            && let Some(view) = self.pre_sketch_cam.as_ref().filter(|pre| pre.sketch == sketch).map(|pre| pre.view)
        {
            let _ = documents::with_sketch_camera(self, view, |app| {
                let camera = app.settled_cam();
                app.sketch_last_views.closed(sketch, camera, finished);
            });
        }
        self.sketch_closed_in(open, None);
    }

    fn sketch_closed_in(&mut self, open: Option<u64>, owner: Option<u64>) {
        if self.ink_sketches.get(&self.session.uid).copied() == open {
            self.ink_sketches.remove(&self.session.uid);
        }
        self.take_sketch_exit();
        self.drop_auto_constrain();
        self.tool = None;
        // A dialog whose command works only in a sketch (Offset, Mirror, Project...) has nothing
        // left to work on: it closes instead of staying open with a refused OK (#7424). Its picks
        // are in the sketch that closed, so it closes too when a plugin run opened another one.
        let sketch_only = |spec: &solidcraft_engine::cmd::CommandSpec| {
            std::ptr::fn_addr_eq(spec.enabled, solidcraft_engine::cmd::in_sketch as solidcraft_engine::cmd::Enabled)
        };
        if self
            .dialog
            .as_ref()
            .and_then(|d| d.command())
            .and_then(solidcraft_engine::find_command)
            .is_some_and(|spec| spec.disabled_refusal(&self.session).is_some() || (sketch_only(spec) && self.session.active_sketch != open))
        {
            dialogs::cancel(self);
        }
        dim_view::cancel();
        // Unless another component was activated meanwhile: that one stays.
        if let Some(pre) = self.pre_sketch_component.take().filter(|pre| Some(pre.sketch) == open && pre.opened_in == self.session.active_component) {
            self.restore_component(pre.component, pre.path);
        }
        // Only the views saved when this sketch opened: one opened another way saved none.
        if let Some(view) = self.pre_sketch_cam.take().filter(|v| Some(v.sketch) == open && owner.is_none_or(|owner| owner == v.view)) {
            let _ = documents::with_sketch_camera(self, view.view, |app| {
                if let Some(to) = app.preferences.sketch_exit_view.view_after(view.before, view.facing, app.settled_cam()) {
                    app.sketch_camera_target = Some(to);
                    app.animate_to(to);
                }
            });
        }
    }

    /// Visibility in the editor's scene: hidden face-profile sources are temporarily shown
    /// without changing the session's visibility or either history stack.
    pub(crate) fn body_visible(&self, name: &str) -> bool {
        self.session.body_visible(name) || self.edits_source(name)
    }

    /// How much of its appearance's opacity the modelling view draws a body with, 0 to 1
    /// (`browser.opacity`). The Render workspace draws bodies as their appearances say, and a body
    /// at 0% that the open dialog takes its source from is drawn so too.
    #[inline]
    pub(crate) fn display_opacity(&self, name: &str) -> f64 {
        // the open Weld panel's preview bead: a ghost; a ghost corner on it fainter still
        if crate::dialogs_weld::is_ghost(self, name) {
            return crate::dialogs_weld::GHOST_OPACITY;
        }
        if crate::dialogs_weld::is_preview(self, name) {
            return crate::dialogs_weld::PREVIEW_OPACITY;
        }
        if self.session.visibility.opacity.is_empty() || render_workspace::active(self) {
            return 1.0;
        }
        match self.session.display_opacity(name) {
            shown if shown <= 0.0 && self.edits_source(name) => 1.0,
            shown => shown,
        }
    }

    /// Does the open dialog take its source from this body, shown for it though it is hidden?
    fn edits_source(&self, name: &str) -> bool {
        self.dialog.as_ref().is_some_and(|d| d.edit_source_bodies.iter().any(|source| source == name))
    }

    /// Is a body drawn in the view, and picked there? A shown body at 0% ([`Self::display_opacity`])
    /// is neither, though the Browser shows it as shown.
    pub(crate) fn body_drawn(&self, name: &str) -> bool {
        self.body_visible(name) && self.display_opacity(name) > 0.0
    }

    /// Everything shown as selected, including the Assistant's temporary highlights.
    pub fn highlighted(&self) -> Vec<solidcraft_engine::Sel> {
        // A colour previewed on the picked objects shows as it is, not under the selection's blue.
        if matches!(self.dialog.as_ref().map(|d| &d.kind), Some(dialogs::Kind::Appearance(k)) if k.live.is_some()) {
            return Vec::new();
        }
        let mut v = self.session.selection.clone();
        if joint_handles::began_on(self).is_some() || joint_drag::released_on(self).is_some() {
            // While dragging a Move handle on the GPU motion table, or while a release computes, sub-body highlights
            // (face/edge/vertex) would stay at the pre-drag pose and force a CPU world rebuild;
            // highlight their whole body instead so it moves with the GPU motion table.
            for item in &mut v {
                if let solidcraft_engine::Sel::Face { body, .. }
                | solidcraft_engine::Sel::Edge { body, .. }
                | solidcraft_engine::Sel::Vertex { body, .. } = item
                {
                    *item = solidcraft_engine::Sel::Body { name: std::mem::take(body) };
                }
            }
        }
        if let Some(lit) = kept_measurements::lit(self) {
            v.extend(lit.iter().cloned());
        } else if let Some(d) = &self.dialog {
            if dialogs_surface::loft_guides(self).is_empty() {
                v.extend(d.highlighted(&self.session));
            } else if let Some(sections) = d.inputs.first() {
                // The viewport draws the adapted guide in place of its source curve's highlight.
                v.extend(sections.items.iter().cloned());
            }
        }
        v.extend(agent_chat::hovered_chip(self).iter().cloned());
        v.extend(agent_chat::model_changes_targets(self));
        v.extend(sketch_text::highlighted(self));
        v.extend(sketch_tools::highlighted(self));
        v.extend(sketch_text_move::highlighted(self));
        v.extend(dialogs_move::contact::highlighted(self));
        // Redefine Sketch Plane lights the face or plane the sketch is on now (#30297).
        v.extend(sketch_attachment_ui::highlighted(self));
        // A picked joint lights the faces, edges and planes it uses (#27919).
        if !self.tree.picked_joints.is_empty() {
            v.extend(joint_references::references_of(self, self.tree.picked_joints.iter().copied()));
        }
        v
    }

    /// Is the browser's Origin folder shown? The design keeps it once it is toggled; until then
    /// the Origin visibility preference decides. Automatic follows the model as shown, so it saves
    /// nothing in the design ([`control::automatic_origin_shown`]). While a dialog edits a feature
    /// it follows the design from before that edit's own rollback, so editing the first body
    /// leaves the Origin hidden.
    pub fn origin_shown(&self) -> bool {
        if let Some(hidden) = self.session.visibility.origin_hidden {
            return !hidden;
        }
        match self.preferences.hide_origin {
            prefs::OriginDisplay::Shown => true,
            prefs::OriginDisplay::Automatic => {
                let session = self.editing_state.as_ref().map_or(&self.session, |editing| &editing.original);
                control::automatic_origin_shown(session)
            }
            prefs::OriginDisplay::Hidden => false,
        }
    }

    /// Show or hide the browser's Origin folder (saved with the design).
    pub fn set_origin_shown(&mut self, on: bool) {
        self.session.visibility.origin_hidden = Some(!on);
    }

    /// Is the origin widget shown? Origin planes and axes are drawn and pickable. While a dialog
    /// picks a plane ([`SolveApp::picking_plane`]) the Origin is always shown, drawn through the
    /// model (a plane inside a body stays visible), even when the browser hides it — except the
    /// origin planes for Project ([`SolveApp::picking_project_geometry`], #10778), which keep a
    /// hidden Origin hidden. While a dialog picks an axis ([`SolveApp::picking_axis`]) the origin
    /// axes are shown the same way (#28555); the planes stay as they are. Measure (#31093),
    /// Joint (#32218), and Joint Origin (#35040) never bring a hidden Origin back.
    pub fn origin_visible(&self) -> bool {
        self.origin_shown() || ((self.picking_plane() || self.picking_axis()) && !self.keeps_hidden_origin())
    }

    /// Does the open dialog leave a hidden Origin completely hidden (planes, axes and origin
    /// point)? Measure (#31093), Joint (#32218), and Joint Origin (#35040) all accept planes and
    /// axes among their picks, so without this they would force a hidden Origin back into the view
    /// whenever opened.
    fn keeps_hidden_origin(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| {
            matches!(
                d.kind,
                dialogs::Kind::Measure { .. } | dialogs::Kind::Assembly(dialogs_assembly::Asm::Joint(_) | dialogs_assembly::Asm::JointOrigin { .. })
            )
        })
    }

    /// Is a dialog waiting for an axis: one whose active input takes origin axes (Circular
    /// Pattern's axis, Revolve's, Plane at Angle's)? The origin axes are shown for it, drawn
    /// through the model, so one can be picked in the view rather than only in the browser, as
    /// the origin planes are for a plane (#28555).
    pub fn picking_axis(&self) -> bool {
        self.tree.redefine_draft.as_ref().is_some_and(|d| d.attachment_pick == Some(1))
            || self.dialog.as_ref().and_then(|d| d.active_input()).is_some_and(|i| i.accept & selection::AXES != 0)
    }

    /// Is Create Sketch open, waiting for its plane?
    pub fn picking_sketch_plane(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| matches!(d.kind, dialogs::Kind::Sketch) && d.active == 0)
    }

    /// Is a dialog waiting for a plane: Create Sketch, or a dialog whose active input takes origin
    /// planes (Mirror's plane, Offset Plane, Midplane, the construct tools)? The origin planes are
    /// shown for it, so they can be picked in the view rather than only in the browser (#2581).
    pub fn picking_plane(&self) -> bool {
        self.picking_sketch_plane()
            || (self.tree.redefine.is_some() && self.tree.redefine_draft.as_ref().is_none_or(|d| d.attachment_pick.is_none()))
            || self.dialog.as_ref().is_some_and(|d| d.inputs.get(d.active).is_some_and(|i| i.accept & selection::PLANES != 0))
    }

    /// Is the Sketch Project or Intersect dialog open, picking its geometry? Their picks take
    /// origin planes, but they must not bring hidden origin planes back (#10778, #40752): every
    /// line a plane gives, an origin axis already gives, so the planes only add noise over the
    /// geometry being picked. Other dialogs that pick a plane keep the reveal
    /// ([`Self::picking_plane`], #2581).
    pub fn picking_project_geometry(&self) -> bool {
        self.dialog.as_ref().is_some_and(|d| matches!(d.kind, dialogs::Kind::SketchProject { .. } | dialogs::Kind::SketchIntersect { .. }))
    }

    /// Does the open dialog take origin planes without bringing hidden ones back? Project
    /// (#10778), Measure (#25368), Joint (#32218), and Joint Origin (#35040), whose picks accept
    /// origin planes and axes without forcing a hidden Origin visible.
    pub fn keeps_hidden_origin_planes(&self) -> bool {
        self.picking_project_geometry() || self.keeps_hidden_origin()
    }

    /// The field of view the view is drawn with: the `perspective_fov` preference while the view is
    /// in perspective ([`Self::perspective_view`]), and 0 (parallel) otherwise. The one place the
    /// drawn angle is decided.
    pub fn view_fov(&self) -> f64 {
        if self.perspective_view() { prefs::perspective_fov(&self.preferences) } else { 0.0 }
    }

    /// Is the view drawn in perspective? The perspective preference, except while a sketch is
    /// open (always orthographic) or when the #2682 mode is on: then the view is orthographic
    /// exactly when the camera faces a standard axis view, and perspective otherwise.
    pub fn perspective_view(&self) -> bool {
        // A preview always navigates in its own orthographic projection. Other tiles
        // keep their projection even while a sketch is open in the editing view.
        if self.viewport.selection_preview_centre.is_some() || crate::sketch_view::active_sketch(self).is_some() {
            return false;
        }
        if self.ui.auto_ortho_faces {
            return self.cam.aligned_standard_view(ORTHO_FACE_TOLERANCE).is_none();
        }
        self.ui.perspective
    }

    /// Whether the grid is shown in the painted or active view: the open sketch's Sketch Grid
    /// option while editing a sketch in that view, or the viewport's Grid switch otherwise (#28838).
    pub fn grid_shown(&self) -> bool {
        if crate::sketch_view::active_sketch(self).is_some() { !viewport::active_view(self).hide_grid } else { self.ui.show_grid }
    }

    /// Now on the clock the status message ages on: the wall clock ([`now_ms`]), or the frame
    /// clock of whatever drives the frames ([`SolveApp::status_clock_ms`]).
    pub fn status_now_ms(&self) -> f64 {
        #[cfg(test)]
        let fallback = test_support::harness_status_clock().unwrap_or_else(now_ms);
        #[cfg(not(test))]
        let fallback = now_ms();
        self.status_clock_ms.unwrap_or(fallback)
    }

    pub fn set_status(&mut self, s: impl Into<String>, error: bool) {
        let text = s.into();
        let mesh = if error { mesh_refusal::refused(self, &text) } else { None };
        self.set_localized_status(i18n::tr_diagnostic(&text), error);
        self.status_refused_mesh = mesh;
    }

    /// Show text exactly as built. A status that carries a file path or a name the user chose
    /// goes through here: [`i18n::tr_diagnostic`] looks for engine sentences anywhere in a text,
    /// so a file named like one would be rewritten. Translate any engine error that is part of
    /// the text with [`i18n::tr_diagnostic`] before building it.
    pub(crate) fn set_localized_status(&mut self, text: String, error: bool) {
        self.notice_frame.status_revision = self.notice_frame.status_revision.wrapping_add(1);
        self.messages.push(&text, error, now_ms());
        self.status = Some((text, self.status_now_ms(), error));
        // Stickiness is matched by time; a frame clock gives two messages one time, so a new
        // message is never sticky until [`Self::set_status_sticky`] says so.
        self.status_sticky_at = None;
        self.status_is_tool_hint = false;
        self.status_undo = false;
        self.status_save_sc = false;
        self.status_use_rebuilt = false;
        self.status_rebuilt_bodies.clear();
        self.status_refused_mesh = None;
        self.notice_frame.status_history = self.undo_history();
    }

    /// The history Undo goes through now: the design's session and, in it, the open drawing or
    /// the model ([`solidcraft_engine::Session::history_part`]).
    fn undo_history(&self) -> (u64, Option<u64>) {
        (self.session.uid, self.session.history_part())
    }

    /// Whether the status message offers Undo now. Undo takes back the last step of what is open,
    /// so a message offers it only while the design and the drawing (or the model) it is about are:
    /// opening another one changes no revision, which is what [`Self::drop_stale_undo`] goes by.
    pub(crate) fn offers_undo(&self) -> bool {
        self.status_undo && self.notice_frame.status_history == self.undo_history()
    }

    /// Whether the status message offers Use Rebuilt Body now: only while the design it is about is
    /// the one open, since the button changes the open one.
    pub(crate) fn offers_rebuilt(&self) -> bool {
        self.status_use_rebuilt && self.notice_frame.status_history.0 == self.session.uid
    }

    /// Whether the toast's Save as .sc is still about the design in front: the button saves that
    /// one, so it is not offered over another tab's design (#39411).
    pub(crate) fn offers_save_sc(&self) -> bool {
        self.status_save_sc && self.notice_frame.status_history.0 == self.session.uid
    }

    /// The mesh body the status message offers Convert Mesh on now: only while the design it is
    /// about is the one open and the body in it is still a mesh.
    pub(crate) fn offers_convert_mesh(&self) -> Option<&str> {
        let body = self.status_refused_mesh.as_deref()?;
        (self.notice_frame.status_history.0 == self.session.uid && mesh_refusal::offered(self, body)).then_some(body)
    }

    /// [`Self::set_status`] for a warning that must not be missed: it stays until dismissed.
    pub fn set_status_sticky(&mut self, s: impl Into<String>) {
        self.set_localized_status_sticky(i18n::tr_diagnostic(&s.into()));
    }

    /// [`Self::set_status_sticky`] for text that carries a file path or a name the user chose:
    /// shown exactly as built, as [`Self::set_localized_status`] does.
    pub(crate) fn set_localized_status_sticky(&mut self, text: String) {
        self.set_localized_status(text, true);
        self.status_sticky_at = self.status.as_ref().map(|(_, at, _)| *at);
    }

    /// Retain tool guidance while its owner is suspended, without hiding ordinary statuses.
    pub(crate) fn set_tool_hint(&mut self, text: impl Into<String>) {
        self.set_status(text, false);
        self.status_is_tool_hint = true;
    }

    /// Tell the user when a newer SolidCraft saved the design or one of its drawings.
    /// The status line carries the first notice, and the messages name what could not be read.
    pub(crate) fn say_newer_file(&mut self) {
        let notice = |format: u32, reads: u32, changes: &[String], drawing: Option<&str>| {
            let change = changes.first().filter(|_| format <= reads);
            let format = format.to_string();
            match (drawing, change) {
                (None, Some(change)) => tr!("document.newer_file_change", format = &format, change = change),
                (None, None) => tr!("document.newer_file", format = &format, reads = &reads.to_string()),
                (Some(name), Some(change)) => {
                    tr!("document.newer_drawing_change", drawing = name, format = &format, change = change)
                }
                (Some(name), None) => {
                    tr!("document.newer_drawing", drawing = name, format = &format, reads = &reads.to_string())
                }
            }
        };
        let mut status = self.session.doc.newer_file.as_ref().map(|file| {
            for what in &file.not_understood {
                let text = tr!("document.newer_file_not_read", what = what);
                self.messages.push(&text, false, now_ms());
            }
            notice(file.format, file.reads_up_to, &file.unknown_changes, None)
        });
        for drawing in &self.session.doc.drawings {
            let Some(file) = &drawing.newer_file else { continue };
            for what in &file.not_understood {
                let text = tr!("document.newer_drawing_not_read", drawing = &drawing.name, what = what);
                self.messages.push(&text, false, now_ms());
            }
            let text = notice(file.format, file.reads_up_to, &file.unknown_changes, Some(&drawing.name));
            if status.is_some() {
                self.messages.push(&text, false, now_ms());
            } else {
                status = Some(text);
            }
        }
        // its welds in a symbol standard this version doesn't know: they have a bead but no symbol
        for (name, count) in solidcraft_engine::doc::weld_standard_unknown::named(&self.session.doc.welds) {
            let text = tr!("ui.weld.notice.standards_unknown", name = &name, count = &count.to_string());
            if status.is_some() {
                self.messages.push(&text, false, now_ms());
            } else {
                status = Some(text);
            }
        }
        if let Some(text) = status {
            self.set_status(text, false);
        }
    }

    /// Tell the user when the open design keeps data of a plugin that can't change it here: one
    /// that isn't installed, is turned off, or is older than the data. The data is kept and saved
    /// back unchanged either way; nothing is installed or run.
    pub(crate) fn say_plugin_data(&mut self) {
        if !self.session.doc.plugin_data.is_empty()
            && let Ok(listed) = self.session.execute("storage.list", &serde_json::json!({}))
        {
            for plugin in listed.get("plugins").and_then(serde_json::Value::as_array).into_iter().flatten() {
                let text = |key: &str| plugin.get(key).and_then(serde_json::Value::as_str).unwrap_or_default();
                let key = match (text("status"), text("plugin_version").is_empty()) {
                    ("missing", false) => "plugin_data.missing",
                    ("missing", true) => "plugin_data.missing_unversioned",
                    ("disabled", _) => "plugin_data.disabled",
                    ("older", _) => "plugin_data.older",
                    _ => continue,
                };
                let message = solidcraft_ui_text::format(key, &[("name", text("name")), ("version", text("plugin_version"))]);
                self.messages.push(&message, false, now_ms());
                self.set_status(message, false);
            }
        }
        if let Some((count, file, reason)) = self.session.doc.plugin_data.omission_summary() {
            let warning = tr!("plugin_data.not_loaded", count = &count.to_string(), file = file, reason = reason);
            self.set_localized_status(warning, false);
        }
    }

    /// Say why an opened design kept its saved linked bodies, or that the link check for an
    /// opened or newly saved design stopped at its limit.
    pub(crate) fn say_link_open_warning(&mut self, result: &Value) {
        if let Some(warning) = result.get("link_warning").and_then(Value::as_str) {
            let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
            self.set_status(language.format("document.link_warning", &[("warning", warning)]), false);
        }
    }

    /// Say what a design's signature check found (a `doc.open {verify: true}` or `file.verify`).
    pub(crate) fn say_signature(&mut self, result: &serde_json::Value) {
        let Some(signature) = result.get("signature") else { return };
        let status = signature.get("status").and_then(serde_json::Value::as_str).unwrap_or("");
        let key = signature
            .get("records")
            .and_then(serde_json::Value::as_array)
            .and_then(|records| records.last())
            .map(|record| {
                record
                    .get("user_id")
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| record.get("key_id").and_then(serde_json::Value::as_str))
                    .unwrap_or("")
                    .to_owned()
            })
            .unwrap_or_default();
        let text = match status {
            "valid" => {
                let fingerprint = signature
                    .get("records")
                    .and_then(serde_json::Value::as_array)
                    .and_then(|records| records.last())
                    .and_then(|record| record.get("key_id"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let trusted = self
                    .preferences
                    .trusted_signing_keys
                    .split(|c: char| c == ',' || c.is_ascii_whitespace())
                    .filter(|entry| !entry.is_empty())
                    .any(|entry| entry.eq_ignore_ascii_case(fingerprint));
                if trusted { tr!("ui.open_signature_valid", key = &key) } else { tr!("ui.open_signature_valid_untrusted", key = fingerprint) }
            }
            "not_covered" => tr!("ui.open_signature_not_covered").to_string(),
            "invalid" => {
                let reason = signature.get("reason").and_then(serde_json::Value::as_str).unwrap_or("");
                tr!("ui.open_signature_invalid", reason = reason)
            }
            "unsupported" => tr!("ui.open_signature_unsupported").to_string(),
            _ => return,
        };
        self.set_status(text, status == "invalid");
    }

    /// Open the design (or file) at `path` here and now: it is read and evaluated before this
    /// returns, which blocks the thread for a large design. The app opens through
    /// [`Self::open_path_async`] or [`Self::open_path_answered`] (progress and Cancel, #10198);
    /// this is for tests.
    #[cfg(test)]
    pub(crate) fn open_path(&mut self, path: &str) {
        let _ = self.open_path_with(path, &Default::default());
    }

    /// Open the design (or file) at `path` here and now, with the import options of the request
    /// (`units` of an STL or OBJ file). The web file loader uses it for its own formats that have
    /// no staged open, and answers its request with the result.
    pub fn open_path_with(&mut self, path: &str, options: &serde_json::Map<String, Value>) -> Result<(), String> {
        self.open_path_with_name(path, options, None)
    }

    /// Open a synchronous linked import as a clean copy, preserving edits in reused tabs.
    pub fn open_linked_path_with(&mut self, path: &str, options: &serde_json::Map<String, Value>, name: String) -> Result<(), String> {
        self.open_path_with_name(path, options, Some(name))
    }

    fn open_path_with_name(&mut self, path: &str, options: &serde_json::Map<String, Value>, linked_name: Option<String>) -> Result<(), String> {
        match documents::reuse_path(self, path) {
            Ok(true) => return Ok(()),
            Err(e) => {
                self.set_status(e.clone(), true);
                return Err(e);
            }
            Ok(false) => {}
        }
        self.home.open = false;
        documents::prepare_open(self);
        let params = self.load_params(path, options);
        self.docs.camera_recalled = false;
        let r = self.run("doc.open", params)?;
        // An opened design comes up at the home view, not at the angle the design before it
        // was left at: `prepare_open` keeps the camera when it reuses a blank design. One that
        // got back the camera it was closed with keeps that (#23271), and one with a Home view
        // of its own is already at it (#28968).
        if !self.docs.camera_recalled {
            self.cam.set_view(StandardView::Iso);
            self.fit_view();
        }
        if let Some(name) = linked_name {
            file_load::adopt_linked_design(&mut self.session, name);
        }
        stand_up::offer(self, path, &[], Some(&r));
        // Print faces the open left out (#30189), before the notices that follow, which keep the
        // status line over it.
        let left_out = print_face_ui::left_out_names(self, &r).map(|bodies| tr!(self, "file_load.print_faces_left_out", bodies = &bodies));
        let mut said = left_out.is_some();
        // The import's warnings, as the desktop's open says them (`file_load`), before the
        // notices that follow it there too.
        timeline::keep_warnings(self, &r);
        if let Some(summary) = timeline::import_warning_status(self, &r) {
            said = true;
            self.set_status(summary, false);
            timeline::offer_rebuilt(self, &r);
            if let Some(text) = left_out {
                print_face_ui::say_left_out(self, text, false);
            }
        } else if let Some(text) = left_out {
            print_face_ui::say_left_out(self, text, true);
        }
        toolbar::say_pmi_read(self, &r, said);
        self.say_newer_file();
        self.say_plugin_data();
        self.say_signature(&r);
        self.say_link_open_warning(&r);
        Ok(())
    }

    pub fn open_path_async(&mut self, path: &str) {
        file_load::begin(self, path, false);
    }
    /// Open `path` as [`Self::open_path_async`] does, for a caller that has more to do once the
    /// design is in (the web app's design links, #10198): the receiver gets `{"ok": true, ...}`
    /// when it is, or `{"ok": false, "error"}`; it is dropped unanswered when the load is.
    /// Importer refusals also include `plugin_error` with `kind`, `plugin` and `reason`.
    pub fn open_path_answered(&mut self, path: &str) -> std::sync::mpsc::Receiver<Value> {
        self.open_answered(path, None)
    }

    /// Open a downloaded copy under its link name, detached from its temporary file.
    pub fn open_linked_design(&mut self, path: &str, name: String) -> std::sync::mpsc::Receiver<Value> {
        self.open_answered(path, Some(name))
    }

    fn open_answered(&mut self, path: &str, linked_name: Option<String>) -> std::sync::mpsc::Receiver<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut request = file_load::Request::new(path, file_load::Kind::Open);
        request.linked_name = linked_name;
        request.reply = Some(tx);
        if let Err(e) = file_load::begin_request(self, request) {
            self.set_status(e, true);
        }
        rx
    }

    /// Open `path` asynchronously with the command's options (a KiCad board's import settings).
    pub fn open_path_async_with_options(&mut self, path: &str, options: serde_json::Value) {
        let mut request = file_load::Request::new(path, file_load::Kind::Open);
        if let Some(map) = options.as_object() {
            request.options = map.clone();
        }
        let _ = file_load::begin_request(self, request);
    }

    /// Ask for one or more files to open: designs, CAD or mesh files, or KiCad boards.
    pub fn pick_open_file(&mut self) {
        self.pick_open_many_for(&[], |app, paths| match paths.as_slice() {
            [] => app.file_load.home_at_start = false,
            [path] => {
                if app.asks_svg_placement(path) {
                    dialogs_insert_drawing::start_open(app, path.clone());
                } else {
                    app.open_chosen_file(path);
                }
            }
            // Several: each asks what it asks when picked alone, and they open in the order picked.
            _ => import_options::open_several(app, paths),
        });
    }

    /// Whether opening `path` shows the SVG placement window first: an SVG, with Preferences'
    /// "Ask for a file's import options" on, outside the browser.
    fn asks_svg_placement(&self, path: &str) -> bool {
        cfg!(not(target_arch = "wasm32"))
            && self.preferences.ask_import_options
            && solidcraft_engine::cmd::drawing_import_command(path) == Some("sketch.insert_svg")
    }

    /// Open a chosen file; one whose format has import options (a STEP file, a KiCad board) asks
    /// them first (`import_options`).
    pub fn open_chosen_file(&mut self, path: &str) {
        self.open_path_async(&whole_path(path));
    }

    /// Open the files the system hands over (at launch, from a second launch or a macOS open), each
    /// with whether it opens read-only. An importer's form that already holds a file keeps it: a
    /// later file of its kind opens without the form, as in File > Open of several files.
    pub fn open_handed_files(&mut self, files: impl IntoIterator<Item = (String, bool)>) {
        self.plugin_menu.keeps_form_file = true;
        for (path, read_only) in files {
            if read_only {
                self.open_chosen_file_read_only(&path);
            } else {
                self.open_chosen_file(&path);
            }
        }
        self.plugin_menu.keeps_form_file = false;
    }

    /// Open a chosen file read-only (`solidcraft --read-only`): a design's Save then asks for a new
    /// file. A file the format registry imports (STEP, mesh, KiCad, DXF, ...) opens as
    /// [`Self::open_chosen_file`] opens it: it becomes a new, unsaved design, with no file of its own
    /// to protect, and so does a file an installed importer plugin claims (it takes the same route as
    /// File > Open, including a `file_first` importer's form). Any other file is read as a design,
    /// whatever its name (`part.sc.bak`), so it opens read-only too.
    pub fn open_chosen_file_read_only(&mut self, path: &str) {
        use solidcraft_engine::io::formats::{ImportTarget, import_for_path};
        let path = &whole_path(path);
        let import = import_for_path(path).and_then(|f| f.import.as_ref()).map(|i| i.target);
        let plugin = solidcraft_engine::cmd::runs_plugin_importer(&self.session, "doc.open", &json!({"path": path}));
        if !plugin && import.is_none_or(|target| target == ImportTarget::Design) {
            self.open_path_async_with_options(path, json!({"read_only": true}));
        } else {
            self.open_chosen_file(path);
        }
    }
    pub fn insert_path_async(&mut self, path: &str) {
        file_load::begin(self, path, true);
    }

    /// The parameters of opening or inserting `path` here: the path, and for a STEP file whether
    /// it gets a history folder (`file_load::step_folder_option`).
    fn load_params(&self, path: &str, options: &serde_json::Map<String, Value>) -> Value {
        let mut params = options.clone();
        params.insert("path".into(), json!(path));
        // The preferences' import options (a FreeCAD file's `history`), unless the caller chose.
        for (k, v) in file_load::preferred_options(self, path) {
            params.entry(k).or_insert(v);
        }
        file_load::step_folder_option(self, path, &mut params);
        if self.preferences.verify_opened_designs && solidcraft_engine::io::is_design_path(path) {
            params.insert("verify".into(), json!(true));
        }
        Value::Object(params)
    }

    /// Insert CAD bodies, meshes or sketch drawing geometry into the current design.
    pub fn insert_path(&mut self, path: &str) {
        let _ = self.insert_path_with(path, &Default::default(), false);
    }

    /// [`Self::insert_path`] with the import options of the request (`units` of an STL or OBJ file).
    /// `mesh`: insert it as a mesh whatever its extension says (a PLY with faces). The result is
    /// the insert command's, which the web file loader answers its request with.
    pub fn insert_path_with(&mut self, path: &str, options: &serde_json::Map<String, Value>, mesh: bool) -> Result<(), String> {
        let cmd = if mesh {
            "file.insert_mesh"
        } else if solidcraft_engine::io::is_point_cloud_path(path) {
            "pointcloud.insert"
        } else {
            file_load::insert_command(path)
        };
        let before: Vec<String> = crate::open_meshing::session_world(&self.session).bodies.iter().map(|b| b.name.clone()).collect();
        let params = self.load_params(path, options);
        let r = self.run(cmd, params)?;
        self.fit_view();
        stand_up::offer(self, path, &before, Some(&r));
        timeline::keep_warnings(self, &r);
        let warning = timeline::import_warning_status(self, &r);
        let said = warning.is_some();
        if let Some(summary) = warning {
            self.set_status(summary, false);
        }
        toolbar::say_pmi_read(self, &r, said);
        Ok(())
    }

    /// A dropped mesh joins the design shown, as Insert Mesh does, even when that design is new
    /// and empty: dropping two meshes at once leaves one design holding both, not a tab each with
    /// only the newest one shown (#25908). Another CAD, drawing or point cloud file joins a design
    /// that has features or point clouds, and otherwise opens, as a mesh dropped on Home over a new
    /// design does: there Home shows no design to join.
    /// A dropped PNG or JPEG is a canvas to place, not a design to open: it starts the Canvas
    /// tool with that image chosen (#13926).
    /// A dropped ZIP goes through the plugin install review, which validates its contents
    /// instead of trying to open it as a design (#18761).
    /// A dropped SVG shows the SVG placement window first, as Insert SVG and File Open do
    /// ([`Self::drop_starts_svg_command`]).
    pub fn drop_path(&mut self, path: &str) {
        self.drop_paths(&[path.to_string()]);
    }

    /// The files of one drop, in order, each as [`Self::drop_path`] takes it. Only an SVG dropped
    /// on its own asks for its placement: two placements started at once would replace each
    /// other's read, so in a drop of several files an SVG goes in as it is drawn. While a dropped
    /// SVG is being placed, another drop is refused with a message: going in, it could open a
    /// design or start a sketch and so cancel that placement. Of several pictures only the last is
    /// placed, and a message names the others.
    pub fn drop_paths(&mut self, paths: &[String]) {
        let paths: Vec<String> = paths.iter().filter(|p| !p.is_empty()).cloned().collect();
        if paths.is_empty() {
            return;
        }
        if let Some(placing) = dialogs_insert_drawing::dropped_placing(self) {
            let placing = std::path::Path::new(placing).file_name().map_or_else(|| placing.to_string(), |n| n.to_string_lossy().into_owned());
            self.set_localized_status(tr!("ui.drop_finish_svg_placement", placing = &placing).to_string(), true);
            return;
        }
        let alone = paths.len() == 1;
        // Dropped together, a second file for one importer's form would replace the first.
        self.plugin_menu.keeps_form_file = !alone;
        for path in &paths {
            self.drop_one(path, alone);
        }
        self.plugin_menu.keeps_form_file = false;
        // The Canvas tool holds one picture: of several, the last stays and the others are named.
        let pictures: Vec<String> = paths
            .iter()
            .filter(|p| sketch_tools::is_canvas_image(p))
            .map(|p| std::path::Path::new(p).file_name().map_or_else(|| p.clone(), |n| n.to_string_lossy().into_owned()))
            .collect();
        if let Some((placing, left)) = pictures.split_last()
            && !left.is_empty()
        {
            let left = left.join(", ");
            self.set_localized_status(tr!("ui.drop_one_picture", placing = placing, left = &left).to_string(), true);
        }
    }

    fn drop_one(&mut self, path: &str, alone: bool) {
        if plugin_install::available()
            && std::path::Path::new(path).extension().and_then(std::ffi::OsStr::to_str).is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            plugin_install::review(self, path.to_string());
            return;
        }
        if sketch_tools::is_canvas_image(path) {
            sketch_tools::start_image_placement(self, "canvas.insert", path.to_string());
            return;
        }
        let import = solidcraft_engine::io::is_step_path(path)
            || solidcraft_engine::io::is_mesh_path(path)
            || solidcraft_engine::io::is_point_cloud_path(path)
            || solidcraft_engine::cmd::drawing_import_command(path).is_some();
        let joins = !self.session.doc.features.is_empty() || !self.session.doc.point_clouds.is_empty();
        if alone && let Some(id) = self.drop_starts_svg_command(path, joins) {
            self.dropped_pick = Some(path.to_string());
            self.starting_drop = true;
            self.start(id);
            self.starting_drop = false;
            // Taken by the command's Open dialog: the placement window is on its way. A command
            // that stopped before asking for its file leaves it, and the file goes in as before.
            if self.dropped_pick.take().is_none() {
                return;
            }
        }
        let mesh = solidcraft_engine::io::is_mesh_path(path);
        if import && (joins || (mesh && !self.home.open)) {
            self.insert_path_async(path);
        } else {
            self.open_path_async(path);
        }
    }

    /// The command a dropped SVG starts, with the file already picked (#34522): Insert SVG when
    /// the drop `joins` the design shown, else File Open, which a drop on Home always starts, so
    /// Cancel goes back to Home; each shows the SVG placement window, as they do from the menu.
    /// `None` keeps the drop's direct import: with "Ask for a file's import options" off, in the
    /// browser, and whenever something else is under way that the command would refuse to start
    /// over, ask about first, or race with: a file loading or waiting, a picker, save or disk
    /// question, another drawing being read or placed (a cancelled read no longer counts), a
    /// dialog or a feature editor still opening, a question whose answer opens, reloads or imports
    /// a file ([`Self::file_question_open`]), a Capture Position question (pending, or one the
    /// command would ask), or the Drawing workspace.
    fn drop_starts_svg_command(&self, path: &str, joins: bool) -> Option<&'static str> {
        let id = if joins && !self.home.open { "sketch.insert_svg" } else { "doc.open" };
        let quiet = !self.file_load_holds()
            && !self.file_picker_busy()
            && self.file_load.idle()
            && self.insert_read.as_ref().is_none_or(|read| read.cancelled)
            && self.dialog.is_none()
            && self.pending_feature_edit.is_none()
            && !self.file_question_open()
            && self.tree.capture_prompt.is_none()
            && !browser::needs_capture(self, id)
            && !drawing_workspace::active(self);
        (self.asks_svg_placement(path) && quiet).then_some(id)
    }

    /// Whether a file is being picked or read, or waits for a question or an open dialog that may
    /// still read it. The browser keeps every file it was given until this is false.
    pub fn imports_waiting(&self) -> bool {
        !self.file_load.idle()
            || self.file_picker_busy()
            || self.file_question_open()
            || self.dialog.is_some()
            || self.insert_read.is_some()
            || self.dropped_pick.is_some()
    }

    /// A question is waiting whose answer opens, reloads or imports a file, and so could change
    /// the design shown: a file's import options or mesh unit (shown or waiting), an importer
    /// plugin's form or refusal, a plugin install review, a network access question, save changes,
    /// revert, a design opened elsewhere, a workshop link, an existing drawing, linked files in
    /// other folders, or designs to recover.
    fn file_question_open(&self) -> bool {
        self.mesh_units.is_some()
            || self.import_options.is_some()
            || !self.import_options_waiting.is_empty()
            || !self.plugin_menu.dialogs.is_empty()
            || self.file_load.has_refusal()
            || self.plugin_install.ask.is_some()
            || self.network_prompt.is_some()
            || self.docs.save_prompt_busy()
            || self.docs.reverting
            || !self.lock_prompts.is_empty()
            || self.workshop.ask.is_some()
            || self.existing_drawing.is_some()
            || self.link_folders_prompt.iter().any(|p| p.session == self.session.uid)
            || !recovery_ui::offered(self).is_empty()
    }

    /// The design's own FRONT and TOP changed (#6455): the camera takes them and keeps the picture
    /// it shows, roll included. A Set as turns it to the face itself (`view.frame` sets the camera).
    pub fn follow_view_frame(&mut self) {
        let (right, _, back) = self.cam.basis();
        self.cam_anim = None;
        self.cam.frame = self.session.doc.view_frame;
        if let Some(turned) = self.cam.with_frame(right, back) {
            self.cam = turned;
        }
    }

    /// Frame the model at once (programmatic use; the toolbar animates).
    /// Make `up` the world's up axis: the camera turns to the same standard view in that world
    /// (home) and frames the model.
    pub fn set_up_axis(&mut self, up: solidcraft_viewport::UpAxis) {
        self.ui.up_axis = up;
        self.cam_anim = None;
        self.cam.up = up;
        self.cam.set_view(StandardView::Iso);
        self.fit_view();
    }

    /// How many frames a fit waits for a viewport that can frame it before it gives up (about
    /// two seconds): a window that never draws its viewport must not ask for frames forever.
    const FIT_WAITS: u32 = 120;

    pub fn fit_view(&mut self) {
        if self.session.forms_prototype.is_some() {
            forms_prototype::fit(self);
            return;
        }
        if render_workspace::result_active(self) {
            render_workspace::fit_result(self);
            return;
        }
        if dialogs_sheet::flat_active(self) {
            self.flat_view.fitted = false;
            return;
        }
        if drawing_workspace::active(self) {
            drawing_sheet_page::fit(self);
            return;
        }
        if render_workspace::active(self) {
            self.cancel_view_animation();
            match render_workspace::product_scene(self) {
                Ok(scene) if !scene.bounds.is_empty() => self.fit_bounds(scene.bounds),
                Err(e) => self.set_status(e.to_string(), true),
                _ => {}
            }
            return;
        }
        self.cam_anim = None;
        self.viewport.orbit_free = None;
        // Fit frames the model afresh, as `animate_to` does: a CATIA middle click's centre goes.
        navigation::set_centred_pivot(self, None);
        let bounds = viewport::view_bounds(self);
        // Framed as the Home button frames: with the navigators' Fit on, that is their shared
        // zoom and centre, so a design opens the way Home shows it (#10091).
        let shared = self.preferences.navigation.navigator_fit;
        self.pending_fit = Some((self.cam, bounds, false, shared));
        self.fit_waits = 0;
        self.cam = if shared { self.navigator_fitted(self.cam) } else { self.fitted(self.cam) };
    }

    /// Frame `bounds` at once, keeping the view direction (programmatic use).
    pub fn fit_bounds(&mut self, bounds: solidcraft_engine::geom::Aabb3) {
        self.cancel_view_animation();
        self.viewport.orbit_free = None;
        navigation::set_centred_pivot(self, None);
        self.pending_fit = Some((self.cam, bounds, false, false));
        self.fit_waits = 0;
        self.cam = self.fitted_bounds(self.cam, &bounds);
    }

    /// `cam` moved to frame the whole model.
    pub fn fitted(&self, mut cam: Camera) -> Camera {
        let b = viewport::view_bounds(self);
        if b.is_empty() {
            cam.target = cad_values::Vec3::ZERO;
            cam.distance = 150.0;
        } else {
            cam = self.fitted_bounds(cam, &b);
        }
        cam
    }

    /// `cam` framing `bounds` in the viewport as it is laid out now, or `None` when this layout
    /// can't frame it: the viewport has not been drawn since the fit was asked for, so the
    /// rectangle to frame into is the one from before the Home screen or a dialog covered it.
    fn try_fitted_bounds(&self, cam: Camera, bounds: &solidcraft_engine::geom::Aabb3) -> Option<Camera> {
        let layout = self.viewport.layout.as_ref()?;
        if self.universal_panel_frame().is_some() {
            let usable = shell::host_usable(self).ok()?;
            if render_workspace::active(self) {
                return render_workspace::fit_host_product_bounds(self, cam, bounds, layout, &usable);
            }
            return viewport_layout::fit_host_bounds(
                cam,
                bounds,
                layout,
                &usable,
                self.view_fov(),
                f64::from(self.preferences.navigation.home_fit_size),
            );
        }
        if render_workspace::active(self) {
            return viewport_layout::fit_product_bounds(cam, bounds, &render_workspace::picture_layout(self, layout));
        }
        viewport_layout::fit_bounds_sized(cam, bounds, layout, self.view_fov(), f64::from(self.preferences.navigation.home_fit_size))
    }

    /// `cam` framing the whole model the navigators' way (#10091): looking at the middle of the
    /// model from the distance that fits its bounding sphere in the free part of the view, at
    /// the Fit size. The sphere looks the same from every side, so Home and every face,
    /// corner, arrow or axis clicked after it keep one zoom and one centre; only the direction
    /// changes.
    fn navigator_fitted(&self, cam: Camera) -> Camera {
        let bounds = viewport::view_bounds(self);
        self.navigator_fitted_bounds(cam, &bounds).unwrap_or_else(|| self.fitted(cam))
    }

    /// [`Self::navigator_fitted`] for `bounds`, or `None` when the layout can't frame it yet.
    fn navigator_fitted_bounds(&self, mut cam: Camera, bounds: &solidcraft_engine::geom::Aabb3) -> Option<Camera> {
        use solidcraft_engine::geom::Vec3Geom as _;

        if bounds.is_empty() || !bounds.min.is_finite() || !bounds.max.is_finite() {
            return None;
        }
        let centre = bounds.center();
        let radius = (bounds.diagonal() * 0.5).max(0.5);
        // A cube around the sphere, seen square-on from any axis, projects to the sphere's own
        // square, so the layout fit of that cube is the sphere's.
        let offset = cad_values::Vec3::new(radius, radius, radius);
        let sphere = solidcraft_engine::geom::Aabb3 { min: centre - offset, max: centre + offset };
        let mut probe = cam;
        probe.set_view(StandardView::Front);
        let framed = self.try_fitted_bounds(probe, &sphere)?;
        cam.target = centre;
        cam.distance = framed.distance;
        if self.universal_panel_frame().is_some() {
            // Carry the sphere's one screen centre into the requested basis too.
            // Recentring its cube in each direction would choose different footprints.
            let offset = framed.target - centre;
            let (front_right, front_up, _) = framed.basis();
            let (right, up, _) = cam.basis();
            cam.target = centre + right * offset.dot(front_right) + up * offset.dot(front_up);
        }
        cam.is_valid().then_some(cam)
    }

    fn fitted_bounds(&self, mut cam: Camera, bounds: &solidcraft_engine::geom::Aabb3) -> Camera {
        if self.viewport.layout.is_some() {
            return self.try_fitted_bounds(cam, bounds).unwrap_or(cam);
        }
        // Framed at the angle the view draws with, keeping the camera's own.
        let previous = cam;
        cam.fov = self.view_fov();
        cam.fit(&solidcraft_engine::render::view_bounds(bounds));
        cam.fov = previous.fov;
        if cam.is_valid() { cam } else { previous }
    }

    fn resolve_fit(&mut self, ctx: &egui::Context) {
        viewport::refresh_layout(self, ctx);
        if self.fit_waits < Self::FIT_WAITS && render_workspace::wait_entry_fit_layout(self) {
            self.fit_waits += 1;
            ctx.request_repaint();
            return;
        }
        if self.viewport.layout.is_some()
            && let Some((cam, bounds, animate, shared)) = self.pending_fit.take()
        {
            // Nothing to frame: the camera goes to the empty design's own distance.
            let want = if bounds.is_empty() { viewport::view_bounds(self) } else { bounds };
            let to = if want.is_empty() {
                Some(self.fitted(cam))
            } else if shared {
                self.navigator_fitted_bounds(cam, &want)
            } else {
                self.try_fitted_bounds(cam, &want)
            };
            let Some(to) = to else {
                // The viewport hasn't been drawn since the fit was asked for (the Home screen was
                // over it, as when a sample or a file is opened from it), so framing it now would
                // frame it into the rectangle of whatever was there before and leave the design
                // wherever the camera happened to be. Keep the request and frame it when the
                // viewport is drawn; give up only if that never comes.
                if self.fit_waits < Self::FIT_WAITS {
                    self.fit_waits += 1;
                    self.pending_fit = Some((cam, bounds, animate, shared));
                } else {
                    self.fit_waits = 0;
                    let previous = self.cam;
                    self.cam = self.fitted_bounds(cam, &want);
                    render_workspace::settle_entry_fit(self, cam, bounds, previous);
                }
                ctx.request_repaint();
                return;
            };
            self.fit_waits = 0;
            if animate {
                let screen_up_turn = self.cam_anim.as_ref().is_some_and(CameraAnim::is_screen_up_turn);
                self.animate_to(to);
                if screen_up_turn {
                    self.cam_anim = self.cam_anim.map(Self::screen_up_turn);
                }
            } else {
                let previous = self.cam;
                self.cam = to;
                self.cam_anim = None;
                render_workspace::settle_entry_fit(self, cam, bounds, previous);
                // An open's framing settles here, once the layout is known. An open still meshing
                // takes this as the camera it framed from the outlines, so the framing it does
                // when the last body is ready isn't mistaken for the user having moved the view.
                open_meshing::note_framed(self);
            }
            ctx.request_repaint();
        }
    }

    /// Select the screen-up turn through the kernel adapter; the shared viewport owns timing.
    fn screen_up_turn(animation: CameraAnim) -> CameraAnim {
        if !animation.from.is_valid() || !animation.to.is_valid() || animation.from.up != animation.to.up {
            return animation.around_screen_up(None);
        }
        let (_, up, back) = animation.from.basis();
        let (_, to_up, to_back) = animation.to.basis();
        if !matches!(solidcraft_kernel::points::points_meet(up.into(), to_up.into(), 1e-9), Ok(true)) {
            return animation.around_screen_up(None);
        }
        let angle = solidcraft_kernel::affine::signed_unit_angle(up.into(), back.into(), to_back.into()).ok();
        animation.around_screen_up(angle)
    }

    /// Move the camera to `to` over half a second (ease in-out, orientation slerped).
    pub fn animate_to(&mut self, to: Camera) {
        self.pending_fit = None;
        self.viewport.orbit_free = None;
        // A view change (Home, Fit, a standard view) lets go of a CATIA middle click's centre.
        navigation::set_centred_pivot(self, None);
        if !to.is_valid() {
            return;
        }
        // Preferences › Navigation: animated (at a chosen speed) or immediate.
        if !self.preferences.navigation.look_at_anim {
            self.cam = to;
            self.cam_anim = None;
            return;
        }
        let mut anim = CameraAnim::new(self.cam, to, self.now);
        let speed = f64::from(self.preferences.navigation.look_at_speed);
        if speed.is_finite() && speed > 0.0 {
            anim.duration /= speed;
        }
        self.cam_anim = Some(anim);
    }

    /// Frame everything shown, keeping the orientation (animated; the selection is ignored).
    pub fn animate_fit_all(&mut self) {
        if dialogs_sheet::flat_active(self) {
            self.animate_view("fit");
            return;
        }
        if drawing_workspace::active(self) {
            drawing_sheet_page::fit(self);
            return;
        }
        if render_workspace::active(self) {
            // The Render preview frames its product scene (see `fit_view`).
            self.fit_view();
            return;
        }
        self.pending_fit = None;
        let request = Some((self.cam, viewport::view_bounds(self), true, false));
        let to = self.fitted(self.cam);
        self.animate_to(to);
        self.pending_fit = request;
    }

    /// Move to `to` and frame the whole model from there at Home's zoom (animated): the
    /// navigators' Home, faces, corners, arrows and axes (`navigator_fitted`).
    pub fn animate_to_fitted(&mut self, to: Camera) {
        let Ok(bounds) = solidcraft_engine::view::bounds(&self.session) else { return };
        let shared = self.preferences.navigation.navigator_fit;
        let framed = if shared { self.navigator_fitted(to) } else { self.fitted(to) };
        self.animate_to(framed);
        self.pending_fit = Some((to, bounds, true, shared));
    }

    /// Animated view changes for the axis view and navigation bar.
    pub fn animate_view(&mut self, v: &str) {
        if drawing_workspace::active(self) && !dialogs_sheet::flat_active(self) && matches!(v, "fit" | "home") {
            drawing_sheet_page::fit(self);
            return;
        }
        if drawing_workspace::active(self) && !(dialogs_sheet::flat_active(self) && matches!(v, "fit" | "home")) {
            return;
        }
        if matches!(v, "fit" | "home") {
            let _ = self.run(if v == "fit" { "view.fit" } else { "view.home" }, json!({}));
        } else if let Some(view) = StandardView::parse(v) {
            self.pending_fit = None;
            let mut to = self.cam;
            to.set_view(view);
            self.animate_to(to);
        }
    }

    /// Apply view.fit / view.home to the active canvas, retaining each canvas's framing policy.
    fn frame_view(&mut self, home: bool) {
        self.frame_view_bounds(home, None);
    }

    /// Frame a preview's result through the same path, using its bounds before it is committed.
    fn frame_view_bounds(&mut self, home: bool, preview_bounds: Option<solidcraft_engine::geom::Aabb3>) {
        if render_workspace::result_active(self) {
            render_workspace::fit_result(self);
            return;
        }
        // The flat pattern is a 2D view: Fit and Home frame it, and the Design camera stays put.
        if dialogs_sheet::flat_active(self) {
            self.flat_view.fitted = false;
            return;
        }
        // The sheet page: Fit and Home both show the whole sheet.
        if drawing_workspace::active(self) {
            drawing_sheet_page::fit(self);
            return;
        }
        // The design's own Home view: its camera as it was set, not fitted again (#19972).
        if home && let Some(to) = solidcraft_engine::view::home_view(&self.session) {
            self.pending_fit = None;
            self.animate_to(to);
            return;
        }
        if render_workspace::active(self) {
            if home {
                self.cam.set_view(StandardView::Iso);
            }
            self.fit_view();
            return;
        }
        self.pending_fit = None;
        let mut to = self.cam;
        if home {
            to.set_view(StandardView::Iso);
        }
        if let Some(bounds) = preview_bounds {
            let shared = home && self.preferences.navigation.navigator_fit;
            self.pending_fit = Some((to, bounds, true, shared));
            to = if shared {
                self.navigator_fitted_bounds(to, &bounds).unwrap_or_else(|| self.fitted_bounds(to, &bounds))
            } else {
                self.fitted_bounds(to, &bounds)
            };
        } else if home {
            // With the navigators' Fit on, Home shares their zoom, so a face clicked after it
            // keeps the zoom (#10091).
            let shared = self.preferences.navigation.navigator_fit;
            self.pending_fit = Some((to, viewport::view_bounds(self), true, shared));
            to = if shared { self.navigator_fitted(to) } else { self.fitted(to) };
        } else {
            // With something selected, Fit frames the selection.
            match viewport::selection_bounds(self) {
                Some(bounds) => {
                    self.pending_fit = Some((to, bounds, true, false));
                    to = self.fitted_bounds(to, &bounds);
                }
                None => {
                    self.pending_fit = Some((to, viewport::view_bounds(self), true, false));
                    to = self.fitted(to);
                }
            }
        }
        let request = self.pending_fit.take();
        self.animate_to(to);
        self.pending_fit = request;
    }

    /// Frame `bounds` as Fit frames the selection, leaving the selection as it is.
    pub(crate) fn frame_bounds(&mut self, bounds: solidcraft_engine::geom::Aabb3) {
        let from = self.cam;
        let to = self.fitted_bounds(from, &bounds);
        self.pending_fit = None;
        self.animate_to(to);
        self.pending_fit = Some((from, bounds, true, false));
    }

    /// Show the camera `view.normal_to` turned to, what it faces in the middle of the free view:
    /// the box `bounds`, else the camera's target.
    pub(crate) fn show_normal_view(&mut self, bounds: Option<solidcraft_engine::geom::Aabb3>) {
        if let (Some(mut camera), Some(layout), Ok(usable)) = (self.session.camera, self.viewport.layout.as_ref(), shell::host_usable(self)) {
            // Match the established follow-view up-axis semantics before
            // calculating the exact full-domain projection offset.
            if !render_workspace::active(self) {
                camera.up = self.cam.up;
            }
            let centred = if render_workspace::active(self) {
                render_workspace::centre_host_product_camera(self, camera, bounds.as_ref(), layout, &usable)
            } else {
                viewport_layout::centre_host_camera(camera, bounds.as_ref(), layout, &usable, self.view_fov())
            };
            if let Some(centred) = centred {
                self.session.camera = Some(centred);
            }
        }
        self.follow_view_request(true);
        // A second pick sets the top of the view (#38905). Turning to the other side, the view keeps
        // it up all the way: from straight above to straight below it would tip over on the way.
        if self.session.selection.len() > 1 {
            self.cam_anim = self.cam_anim.map(Self::screen_up_turn);
        }
        self.home.open = false;
    }

    /// Move the viewport to the camera a command asked for (`view.apply`): animated like a view
    /// change, or at once (control requests, so a screenshot right after shows it).
    pub fn follow_view_request(&mut self, animate: bool) {
        let Some(mut to) = self.session.camera.take() else { return };
        if render_workspace::active(self) {
            self.ui.up_axis = to.up;
        } else {
            to.up = self.cam.up;
        }
        if animate {
            self.animate_to(to);
        } else if to.is_valid() {
            self.cancel_view_animation();
            self.viewport.orbit_free = None;
            self.cam = to;
        }
    }

    /// Stop any view animation where it is (the user took over the camera).
    pub fn cancel_view_animation(&mut self) {
        render_workspace::cancel_entry_fit(self);
        self.pending_fit = None;
        self.cam_anim = None;
    }

    /// Pan or zoom the view with `navigate`, which moves only the camera's target and distance.
    /// A view change under way (a new sketch turning to face the user, a standard view) keeps
    /// turning with the pan and zoom carried along, so it still ends exactly on its direction: a
    /// pan used to stop it half way, leaving the sketch seen at a slant (owner, 2026-12-11). If
    /// `navigate` turned the view after all, the user took it over and the change stops there, as
    /// an orbit stops it.
    pub(crate) fn pan_or_zoom_view(&mut self, navigate: impl FnOnce(&mut Self)) {
        let animation = self.cam_anim.take();
        self.cancel_view_animation();
        let shown = self.cam;
        navigate(self);
        if self.cam_anim.is_none()
            && let Some(mut animation) = animation
            && animation.carry(&shown, &self.cam)
        {
            self.cam_anim = Some(animation);
        }
    }

    /// Is the 3D view dark? As the window, unless Preferences give the view its own (#4146).
    pub fn viewport_dark(&self) -> bool {
        self.preferences.viewport_theme.dark().unwrap_or(self.ui.dark)
    }

    /// Hand the view to an external navigation device without a pending mouse orbit or spin
    /// immediately taking it back on the next frame.
    pub fn begin_external_navigation(&mut self) {
        self.cancel_view_animation();
        self.viewport.orbit_free = None;
        self.viewport.spin = false;
    }

    fn step_view_animation(&mut self, ctx: &egui::Context) {
        let Some(anim) = self.cam_anim else { return };
        let (cam, done) = anim.sample(self.now);
        self.cam = if cam.is_valid() { cam } else { anim.to };
        if done {
            self.cam_anim = None;
        } else {
            ctx.request_repaint();
        }
    }

    /// Per-frame logic before layout.
    pub fn logic(&mut self, ctx: &egui::Context) {
        // The frame starts first: a frame stuck anywhere in its logic is written down (#32464).
        frame_watch::begin(self);
        sketch_palette::end_left_mirror(self);
        if self.hovered_sketch_plane.is_some()
            && !solidcraft_ui_registry::rect_of("sketch_palette:plane").is_some_and(|rect| ctx.pointer_hover_pos().is_some_and(|p| rect.contains(p)))
        {
            self.hovered_sketch_plane = None;
        }
        prefs::level_key::track(self, ctx);
        prefs::axis_orbit::track(self, ctx);
        let fresh_input = take_fresh_pass_input(ctx);
        self.control_click.enabled = ctx.os() == egui::os::OperatingSystem::Mac;
        self.control_click.keeps = value_step::control_click_steps(ctx);
        pattern_skip::update(self, ctx);
        params_dialog::install_expressions(ctx);
        ui_kit::set_viewport_half_height(ctx, self.cam.half_height());
        // The orbit's wrap setting covers label drags too; a synthetic drag (control channel,
        // scripts) has no real cursor to move.
        ui_kit::set_scrub_cursor_wrap(ctx, self.preferences.navigation.orbit_cursor_wrap && !self.synthetic_press);
        // Tab or Shift+Tab into any text or number box selects its text, app-wide.
        ui_kit::install_keyboard_focus(ctx);
        // A setting the organization's policy sets keeps its value, whatever changed it.
        policy::enforce(self);
        let swiping = &mut self.touchpad_swiping;
        let (device, held) =
            ctx.input(|i| (touchpad_auto::device(&i.events, swiping, cfg!(target_arch = "wasm32")), touchpad_auto::held(&i.pointer)));
        touchpad_auto::follow(self, device, held);
        // Shortcuts run here, before `ui` installs the language scope: a tool started by its
        // key must build its translated hint in the user's language, not in English.
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        panel_runtime::tick_app(self, ctx);
        // A plugin screen with the keys takes them before any shortcut sees them.
        plugin_screens::tick(self, ctx, fresh_input);
        if fresh_input {
            render_ui::focus_shortcut(self, ctx);
            sketch_modify_ui::tab_between_picks(self, ctx);
        }
        // Sleep/wake often skips frames without a device-lost signal; refresh egui GPU textures
        // when the frame clock jumps so the chrome is not stuck blank (#8749).
        let frame_time = ctx.input(|i| i.time);
        if self.pace.wakes(frame_time) {
            resume_ui::after_long_pause(ctx);
        }
        frame_watch::step(self, "before the ticks");
        refused_part::next_frame(self, ctx);
        gpu::tick_tessellation(self);
        file_picker::tick(self, ctx);
        forms_prototype::background_tick(self, ctx);
        dialogs_save_mesh::tick_wait(self, ctx);
        dialogs_save_mesh::tick_app_exit(self, ctx);
        easyprint_ui::tick(self, ctx);
        render_workspace::sync_backend(self);
        render_workspace::tick(self, ctx);
        parts_library::tick(self, ctx);
        file_load::tick(self, ctx);
        #[cfg(not(target_arch = "wasm32"))]
        network_prompt::tick(self, ctx);
        dialogs_insert_drawing::tick(self);
        save_job::tick(self, false);
        also_export::tick(self, ctx);
        verify_job::tick(self);
        thickness_job::tick(self, ctx);
        kept_measurements::tick(self);
        drawing_check_job::tick(self, ctx);
        step_pmi_preview::tick(self, ctx);
        timeline::tick_import_checks(self, ctx);
        timeline::tick_open_rebuild(self, ctx);
        timeline::tick_last_edited(self);
        timeline::tick_kept_bodies(self);
        timeline::tick_feature_checks(self, ctx);
        edit_in_place::tick(self);
        browser_links::refresh(self, ctx, fresh_input);
        context_menu::refresh_extract_trial(self, ctx);
        if fresh_input {
            let typing = ctx.egui_wants_keyboard_input();
            if ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1) || (i.key_pressed(egui::Key::BrowserBack) && !typing)) {
                edit_in_place::back(self);
            }
        }
        if self.saving.is_some() || self.verifying.is_some() || self.edit_in_place.refreshing() || self.insert_read.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        open_meshing::tick(self, ctx);
        stand_up::tick(self, ctx);
        open_meshing::refresh(self, ctx.input(|i| i.time));
        // weld beads being built off the window thread: look again soon, to draw them when ready
        if self.session.weld_beads_building() || self.session.weld_vents_reading() {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
        // (and while it is found out which welds of an opened design lie on another part: their rows say so)
        if self.session.welds_looked_over() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        dialogs_weld::tell_news(self);
        // Routing survives a layout re-pass, but never the next input frame. The legacy
        // policy retains its original per-pass cancellation flag behavior.
        if fresh_input {
            let first_pass = ctx.current_pass_index() == 0;
            if first_pass {
                self.escape_owner = None;
            }
            if first_pass || !crate::viewport_status::enabled(self) {
                self.esc_handled = false;
            }
            if parts_library::takes_esc(ctx) {
                self.esc_handled = true;
            }
        }
        prefs::apply(self, ctx);
        library_places::sync(self, ctx);
        library_picks::sync(&mut self.session, &self.preferences);
        control_switch::tick(self, ctx.input(|i| i.time), Some(ctx));
        self.apply_look(ctx);
        self.publish_tab_accent(ctx);
        if !self.fitted {
            self.fit_view();
            self.fitted = true;
        }
        self.now = ctx.input(|i| i.time);
        plugin_events::read_clock(self);
        if self.cam.up != self.ui.up_axis {
            self.set_up_axis(self.ui.up_axis);
        }
        if self.cam.frame != self.session.doc.view_frame {
            self.follow_view_frame();
        }
        self.step_view_animation(ctx);
        // An agent's requests: a step of their own, which a frame stuck in them names (#29140).
        frame_watch::step(self, "background ticks");
        frame_watch::enters(self, "control jobs");
        weld_drag::for_a_program(self, |app| {
            app.poll_control_jobs(ctx);
            app.drain_control(ctx);
        });
        // Panel replies must progress even when a clean view hides the plugin UI.
        plugin_menu::poll(self);
        frame_watch::step(self, "control jobs");
        self.follow_view_request(true);
        self.return_from_extrude_view();
        self.return_from_feature_edit();
        agent_cursor::step(self, ctx);
        if fresh_input {
            browser::eye_drag_frame(self, ctx);
        } else {
            semantic_content::ensure_session(self, ctx);
        }
        if !self.synthetic.is_empty() || !self.held_click.is_empty() || self.pointers.has_held_tool_tap() {
            ctx.request_repaint();
        }
        issue_report::tick(self, ctx);
        tickets::tick(self, ctx);
        self.collect_screenshots(ctx);
        self.issue_screenshots(ctx);
        if fresh_input && self.issue_report.draft.is_none() && self.file_picker.is_none() && !self.toolbar_custom.app_bar_customizing {
            // Completion owns its keys before either CAD shortcuts or text editors see them.
            panel_runtime::reserve_host_input(self, ctx);
            if !keymap::capturing(self) {
                expression_complete::begin_frame(ctx);
            }
            agent_chat::toggle_shortcut(self, ctx);
            // A digit for a construction line's Length box is not a shortcut (#10258).
            if !self.preferences.workspace_follows_view || workspace::focused_sketch(self).is_some() {
                sketch_construction::claim_typed_length(self, ctx);
            }
            // The Endplate Connector sketch's keys, while the pointer is over it.
            end_plate_canvas::claim_keys(self, ctx);
            if self.pick_history.is_none() {
                toolbar::shortcuts(self, ctx);
            }
        } else if !fresh_input {
            // A logic-only pass reads no UI input, yet clipboard text left by a menu or control
            // command still reaches the system clipboard.
            edit_clipboard::flush(self, ctx);
        }
        if let Some(delay) = recovery_ui::tick(self, ctx) {
            ctx.request_repaint_after(delay);
        }
        open_elsewhere::tick(self, ctx);
        open_elsewhere::recheck_on_focus(self, ctx);
        update::tick(self, ctx);
        #[cfg(feature = "usage-stats")]
        usage_stats::tick(self, ctx);
        plugin_updates::tick(self, ctx);
        workshop::tick(self, ctx);
        if fresh_input && self.issue_report.draft.is_none() && self.file_picker.is_none() {
            // Files dropped on the theme Import tile are themes (#8226).
            prefs::take_theme_drops(self, ctx);
            // Files dropped on the agent chat attach to its next message instead.
            agent_chat::take_drops(self, ctx);
            // Files dropped on the tab bar open in tabs of their own there.
            #[cfg(not(target_arch = "wasm32"))]
            documents::take_file_drops(self, ctx);
            let dropped: Vec<String> =
                ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)).iter().map(|f| f.path().to_string_lossy().to_string()).collect();
            self.drop_paths(&dropped);
        }
        let watch = self.design_watch;
        if ctx.input(|i| i.viewport().visible() == Some(false)) {
            tool_form::adapter::expire_pending(ctx);
        }
        control::publish_design(self, watch);
        // The end of the logic (requests followed, updates, the design published) is a step of
        // its own: a pass of logic alone ends here, and a frame held there is placed.
        frame_watch::step(self, "after the logic");
        if !fresh_input {
            frame_watch::logic_only_ends(self);
        }
    }

    /// Input for another viewport of the same app. Shared jobs are serviced by the root window.
    pub(crate) fn view_window_logic(&mut self, ctx: &egui::Context) {
        // The Keep level key is read in the window that has the keyboard (#29141).
        prefs::level_key::track(self, ctx);
        prefs::axis_orbit::track(self, ctx);
        let fresh_input = take_fresh_pass_input(ctx);
        let _language = solidcraft_ui_text::scope(&self.preferences.language);
        self.now = ctx.input(|i| i.time);
        plugin_events::read_clock(self);
        if fresh_input {
            self.escape_owner = None;
            self.esc_handled = false;
        }
        self.step_view_animation(ctx);
        // This window's own rings (a refused-faces list's row, Repair Part's face), asked while
        // it was last drawn, as the main window's logic hands its own over.
        refused_part::next_frame(self, ctx);
        ui_kit::install_keyboard_focus(ctx);
        if fresh_input && self.issue_report.draft.is_none() && self.file_picker.is_none() {
            panel_runtime::reserve_host_input(self, ctx);
            if !keymap::capturing(self) {
                expression_complete::begin_frame(ctx);
            }
            if !self.preferences.workspace_follows_view || workspace::focused_sketch(self).is_some() {
                sketch_construction::claim_typed_length(self, ctx);
            }
            toolbar::shortcuts(self, ctx);
        }
    }

    /// The frame's input before the app reads it: synthetic events, then what is typed while a
    /// capture hides the report waits for it (the control channel's typing too).
    pub fn raw_input_hook(&mut self, raw: &mut egui::RawInput) {
        self.raw_input_hook_with_pen(raw, None);
    }

    /// Process a frame with the platform's raw pointer events (`input_sources`): the taps Pencil
    /// mode and pen clicks need are read from them, and they stay readable in [`Self::pointers`]
    /// for navigation and tools. The web and desktop apps call this before each frame.
    pub fn raw_input_hook_with_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput, input: input_sources::PointerFrame) {
        if input.lost {
            select_other::cancel_area_chip_touch(self, raw);
        } else {
            select_other::area_chip_input(self, raw);
        }
        pencil::pen_turns_on_touch(&mut self.preferences, &mut self.touch_nav_seen, &input);
        // A pen tip that touched does the tools' work from then on; a pen hovering nearby doesn't.
        self.pen_seen |= input.events.iter().any(|e| e.is_pen() && e.phase == input_sources::Phase::Down);
        let taps = self.pointers.begin_frame(input, &raw.events);
        // A bare tip's press gets more room to slide than a mouse click, from the frame it lands in
        // to the frame it lifts in; then the old distance comes back. egui uses the same distance
        // for a double click's nearness, so a pen's double tap gets the room too. The distance is
        // egui's one setting for its one pointer, so while the pen is down a mouse or finger click
        // gets it too, and so does anything else that reads it (Select Other's hold-still slop).
        // Judging the tap from the pen contact's own travel would mean holding back its moves until
        // it went 12 points, which would make every pen drag start late.
        let (pressing, after) = self.pointers.bare_tip_press(self.tip_pressing);
        self.tip_pressing = after;
        match (pressing, self.click_dist_before_pen) {
            (true, None) => {
                self.click_dist_before_pen = Some(ctx.options(|o| o.input_options.max_click_dist));
                ctx.options_mut(|o| o.input_options.max_click_dist = input_sources::PEN_CLICK_DIST);
            }
            // A click held back after typing (`hold_click_after_typing`) replays this frame: it keeps
            // the distance it was pressed with.
            (false, Some(before)) if self.held_click.is_empty() => {
                self.click_dist_before_pen = None;
                ctx.options_mut(|o| o.input_options.max_click_dist = before);
            }
            _ => {}
        }
        pen_buttons::apply(self, ctx, raw);
        self.raw_input_hook_with_taps(ctx, raw, taps);
    }

    /// Process a frame with what the platform says about its taps (a pen tip lifted, a finger
    /// down): Pencil mode first keeps a finger in the view from clicking there.
    pub fn raw_input_hook_with_taps(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput, taps: pencil::PlatformTaps) {
        if taps.lost {
            select_other::cancel_area_chip_touch(self, raw);
        } else {
            select_other::area_chip_input(self, raw);
        }
        pencil::filter(self, ctx, raw, &taps);
        pencil::pen_hold_menu(self, ctx, raw);
        self.raw_input_hook_with_pen_press(raw, taps.pen_release, taps.pen_press.filter(|_| !taps.lost), taps.lost);
        self.pen_line_input(&taps);
    }

    /// A lost stroke is discarded before painting: its owning tile may be hidden. It cancels
    /// whichever path owns it, the one-segment line or the draw-on-a-face stroke.
    fn pen_line_input(&mut self, taps: &pencil::PlatformTaps) {
        if taps.lost {
            pencil::cancel_sketch_stroke(self);
            self.viewport.pen_line_press = None;
            self.held_pen_line_press = None;
        }
        self.viewport.pen_line_lost = taps.lost && self.viewport.pen_line_stroke.is_some();
        if self.viewport.pen_line_lost {
            self.pen_release = None;
            if let Some((_, _, previous)) = self.viewport.pen_line_stroke.take()
                && self.tool.as_ref().is_some_and(|t| t.cmd == "sketch.line" && t.pts.len() == 1)
            {
                self.tool = Some(previous);
            }
        }
    }

    /// Process a frame with a platform-identified pen-tip release in egui coordinates.
    pub fn raw_input_hook_with_pen(&mut self, raw: &mut egui::RawInput, pen_release: Option<egui::Pos2>) {
        self.raw_input_hook_with_pen_press(raw, pen_release, None, false);
    }

    fn raw_input_hook_with_pen_press(
        &mut self,
        raw: &mut egui::RawInput,
        pen_release: Option<egui::Pos2>,
        pen_press: Option<egui::Pos2>,
        lost: bool,
    ) {
        if lost && self.held_pen_line_press.take().is_some() {
            // The held frame may also carry keys or text; only its pointer contact is invalid.
            self.held_click.retain(|event| {
                !matches!(
                    event,
                    egui::Event::PointerButton { .. } | egui::Event::PointerMoved(_) | egui::Event::PointerGone | egui::Event::Touch { .. }
                )
            });
            self.held_pen_release = None;
        }
        select_other::area_chip_input(self, raw);
        self.pen_release = pen_release;
        self.viewport.pen_line_press = pen_press;
        self.viewport.pen_line_lost = false;
        let later = self.control_click.remap(&mut raw.events);
        self.synthetic_input(raw);
        finite_input(raw);
        self.hold_click_after_typing(raw);
        self.hold_second_primary_gesture(raw);
        self.hold_after_pull_or_escape(raw);
        self.held_click.extend(later);
        issue_report::hold_input(self, raw);
        self.pointers.hold_tool_tap(!self.held_click.is_empty() || raw.events.iter().any(issue_report::typing));
        // Over a quiet view, pointer motion asks egui for no frame after this one: the window
        // asked for this one only if the motion lit up something new
        // (`viewport::follow_pointer_without_frame`). Queued control-channel input keeps the frames
        // coming as before, one pointer event a frame.
        raw.repaint_on_pointer_move = self.viewport.quiet_motion.is_none() || !self.synthetic.is_empty() || !self.held_click.is_empty();
    }

    /// A pointer button after typing in the same frame (a slow frame) waits for the next frame,
    /// with the events after it. egui 0.37 drops a field's focus on a click elsewhere before the
    /// field reads the frame's typing, which lost what was typed. Drop once emilk/egui#8763 is fixed.
    fn hold_click_after_typing(&mut self, raw: &mut egui::RawInput) {
        if !self.held_click.is_empty() {
            let mut events = std::mem::take(&mut self.held_click);
            events.append(&mut raw.events);
            raw.events = events;
            self.pen_release = self.pen_release.or(self.held_pen_release.take());
            self.viewport.pen_line_press = self.viewport.pen_line_press.or(self.held_pen_line_press.take());
        }
        let button = raw.events.iter().position(|e| matches!(e, egui::Event::PointerButton { .. }));
        if let Some(i) = button {
            let tool_tap = self.pointers.tool_tap(true).is_some() || self.pointers.has_held_tool_tap();
            let trailing = tool_tap && raw.events[i..].iter().any(issue_report::typing);
            if raw.events[..i].iter().any(issue_report::typing) || trailing {
                self.held_click = raw.events.split_off(i);
                if trailing {
                    // A pen or finger tap waits for typing after its button too.
                    let (typing, clicks): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held_click).into_iter().partition(issue_report::typing);
                    raw.events.extend(typing);
                    self.held_click = clicks;
                }
                self.held_pen_release = self.pen_release.take();
                self.held_pen_line_press = self.viewport.pen_line_press.take();
            }
        }
    }

    /// With the Dimension tool on, a frame takes one whole Primary gesture: a press that follows
    /// a Primary release in the same frame (a slow frame) waits for the next frame, with the
    /// events after it. Each value drag is then handled in its own frame, in order, and its press
    /// is matched against the values as the frame before drew them: two drags batched in one
    /// frame were paired press to release out of order, and the second press was matched against
    /// where the first value had been before it moved (#29997 review).
    fn hold_second_primary_gesture(&mut self, raw: &mut egui::RawInput) {
        if !self.held_click.is_empty() || !self.tool.as_ref().is_some_and(|t| t.kind == tools::Kind::Dimension) {
            return;
        }
        let mut released = false;
        let second = raw.events.iter().position(|e| match e {
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: true, .. } => released,
            egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. } => {
                released = true;
                false
            }
            _ => false,
        });
        if let Some(i) = second {
            self.held_click = raw.events.split_off(i);
        }
    }

    /// While a size arrow is held, letting go of it and Esc in one frame (a slow frame) are taken
    /// one a frame, in their order. The keys are read before the view and a window's own after it,
    /// so in one frame Esc would take back a pull that had ended, or close the window over one
    /// that had not (#41203 review).
    fn hold_after_pull_or_escape(&mut self, raw: &mut egui::RawInput) {
        if !self.held_click.is_empty() || !self.dialog.as_ref().is_some_and(|d| d.drag_undo.pulled()) {
            return;
        }
        let let_go = |e: &egui::Event| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. });
        let escape = |e: &egui::Event| matches!(e, egui::Event::Key { key: egui::Key::Escape, pressed: true, .. });
        if let (Some(let_go), Some(escape)) = (raw.events.iter().position(let_go), raw.events.iter().position(escape)) {
            self.held_click = raw.events.split_off(let_go.max(escape));
        }
    }

    /// Inject synthetic events (one pointer event per frame).
    fn synthetic_input(&mut self, raw: &mut egui::RawInput) {
        self.synthetic_primary_press = false;
        // Input a frame holds back is still scripted in the frame that gets it.
        let held = !self.held_click.is_empty() || self.issue_report.holds_input();
        self.scripted_input = !self.synthetic.is_empty() || (self.scripted_input && held);
        if self.synthetic.is_empty() {
            self.synthetic_clock = None;
            return;
        }
        // Queued input keeps a clock of its own: a frame that takes it comes at most one 60 Hz step
        // after the last frame that did, as a window drawing at 60 Hz sees it. So a slow window (safe
        // graphics) can't spread a click past egui's click time, or a double-click's second click past
        // its double-click delay. The clock never runs ahead of the window's, so time never goes back.
        if let Some(window) = raw.time {
            let given =
                self.synthetic_clock.map_or(window, |(last_window, last_given)| last_given + (window - last_window).clamp(0.0, SYNTHETIC_STEP));
            raw.time = Some(given);
            self.synthetic_clock = Some((window, given));
        }
        // Text and modifier prefixes may precede a pointer event. Never drain past that event.
        let n = self
            .synthetic
            .iter()
            .position(|e| {
                matches!(
                    e,
                    egui::Event::PointerMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::PointerGone
                        | egui::Event::MouseWheel { .. }
                        | egui::Event::Key { pressed: false, .. }
                )
            })
            .map_or(self.synthetic.len(), |i| i + 1);
        let follow = self.ui.agent_cursor.show;
        for event in self.synthetic.drain(..n) {
            // The agent cursor shows the agent's own pointer input too, not only its commands.
            match &event {
                egui::Event::PointerMoved(at) if follow => self.agent.follow_input(*at, false, self.now),
                egui::Event::PointerButton { pos, pressed, .. } if follow => self.agent.follow_input(*pos, *pressed, self.now),
                _ => {}
            }
            match &event {
                egui::Event::ModifiersChanged(modifiers) => self.synthetic_mods = *modifiers,
                egui::Event::PointerButton { pos, modifiers, button, pressed } => {
                    self.synthetic_primary_press = *button == egui::PointerButton::Primary && *pressed;
                    raw.events.push(egui::Event::PointerMoved(*pos));
                    raw.events.push(egui::Event::ModifiersChanged(*modifiers));
                    // A drag keeps its press's modifiers until its last button is let go: a chord's
                    // second button (`ui.drag` `chord_tap`) coming up first keeps them.
                    let bit = 1u8 << (*button as u8);
                    self.synthetic_buttons = if *pressed { self.synthetic_buttons | bit } else { self.synthetic_buttons & !bit };
                    if *pressed {
                        self.synthetic_mods = *modifiers;
                    } else if self.synthetic_buttons == 0 {
                        self.synthetic_mods = egui::Modifiers::NONE;
                    }
                    self.synthetic_press = self.synthetic_buttons != 0;
                }
                egui::Event::Key { modifiers, .. } => raw.events.push(egui::Event::ModifiersChanged(*modifiers)),
                egui::Event::PointerMoved(_) => raw.events.push(egui::Event::ModifiersChanged(self.synthetic_mods)),
                _ => {}
            }
            raw.events.push(event);
        }
    }

    /// The saved language and interface font, for a frame's text: the fonts are set up for them
    /// when they change, and again once the system's CJK, Hangul and Thai faces (read on a thread)
    /// are there. Returns the frame's language; text drawn while it lives is in that language.
    /// The starting page uses it too, before the app's own frames (#1210).
    pub fn prepare_text(&mut self, ctx: &egui::Context) -> solidcraft_ui_text::LanguageScope {
        // The first frames draw with the bundled faces while the system's CJK, Hangul and Thai
        // faces are read on a thread; the fonts are installed again once they are there.
        crate::fonts::load_system_fonts_in_background(ctx);
        let system_fonts = crate::fonts::system_fonts_ready();
        if self.preferences.language != self.applied_fonts_language
            || self.preferences.ui_font != self.applied_ui_font
            || (system_fonts && !self.applied_system_fonts)
        {
            self.applied_fonts_language.clone_from(&self.preferences.language);
            self.applied_ui_font.clone_from(&self.preferences.ui_font);
            self.applied_system_fonts = system_fonts;
            crate::fonts::setup_fonts_without_waiting(
                ctx,
                solidcraft_ui_text::effective_language(&self.preferences.language),
                &self.preferences.ui_font,
            );
        }
        solidcraft_ui_text::scope(&self.preferences.language)
    }

    /// The light or dark theme, colour-vision mode and view background the preferences ask for,
    /// once they change.
    fn apply_look(&mut self, ctx: &egui::Context) {
        // The view's own dark or light only changes tokens, not egui's visuals: no restyle.
        solidcraft_theme::set_viewport_dark(self.preferences.viewport_theme.dark());
        solidcraft_theme::set_viewport_background(self.preferences.viewport_background_colours());
        solidcraft_theme::set_classic_view(self.preferences.viewport_look == prefs::ViewportLook::Classic);
        if !self.styled || solidcraft_theme::is_dark() != self.ui.dark || solidcraft_theme::vision() != self.preferences.color_vision {
            solidcraft_theme::set_dark(self.ui.dark);
            solidcraft_theme::set_vision(self.preferences.color_vision);
            solidcraft_theme::apply(ctx);
            self.styled = true;
        }
    }

    /// The preferences that set how the window looks (zoom, theme, colour vision), for the
    /// starting page, which draws before the app's own frames (#1210).
    pub fn apply_preferences(&mut self, ctx: &egui::Context) {
        prefs::apply(self, ctx);
        self.apply_look(ctx);
    }

    /// Release pictures whose views no longer belong to any window. Native hosts call this
    /// after all child scopes restore the root; Web calls it after its single root UI pass.
    /// Keeping hidden/live slots avoids consuming their pending CPU scenes a second time.
    pub fn retain_view_pictures(&mut self, state: Option<&egui_wgpu::RenderState>) {
        if self.view_windows.is_child() {
            return;
        }
        let mut slots = documents::live_view_picture_slots(self);
        slots.extend(view_windows::retain_picture_slots(self));
        // The last design's picture goes with it: the blank design has the same slot, but behind
        // the start page its view draws nothing to replace it.
        if std::mem::take(&mut self.docs.last_closed) {
            slots.clear();
        }
        if let Some(state) = state
            && let Some(renderer) = state.renderer.write().callback_resources.get_mut::<solidcraft_viewport_gpu::view::Renderer>()
        {
            renderer.retain_views(&slots);
        }
    }

    /// Lay out the whole window.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        frame_watch::ui_begins(self);
        recovery_ui::advance_offer(self, ui.ctx());
        // Each drawing asks for its rings again: a layout re-pass whose pointer moved to another
        // row asks for that row's face alone, not both ([`refused_part::next_frame`]).
        self.viewport.refused_ring_drawn = true;
        self.viewport.refused_ring_next.clear();
        let host = self.view_windows.current_window();
        let opening_host = self.view_windows.opening_host(Some(host));
        plugins::tick(self, ui.ctx(), false);
        // The folders the user allowed linked files to be read from (Preferences, General): an importer
        // plugin's link outside its design's folder is read only from one of them. The user's own
        // setting, never the design's.
        let allowed: Vec<std::path::PathBuf> = self.preferences.linked_file_folders.iter().map(std::path::PathBuf::from).collect();
        if self.session.plugin_state.link_folders != allowed {
            self.session.plugin_state.link_folders = allowed;
        }
        documents::give_up_renames_of_other_designs(self);
        params_dialog::install_expressions(ui.ctx());
        ui_kit::set_viewport_half_height(ui.ctx(), self.cam.half_height());
        prefs::prepare_blur(self, ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        plugin_panels::prepare(self, ui.ctx());
        render_workspace::displayed::begin(self);
        let _blur_scope = self.blur.begin(ui.ctx());
        let set = &self.preferences;
        value_step::configure(ui.ctx(), set.step_values, set.wheel_steps_values(), set.wheel_focused_only);
        value_step::set_fine_key(ui.ctx(), self.preferences.fine_step_key);
        canvas::set_boxes_shown(ui.ctx(), self.preferences.value_boxes_in_view);
        canvas::share_box_drag(ui.ctx());
        if let Some(dock) = canvas::take_box_dock_change(ui.ctx()) {
            let dock = canvas::BarDock::pref(dock);
            prefs::remember_send_choice(self, |p| dock.clone_into(&mut p.value_box_dock));
        }
        canvas::set_box_dock(ui.ctx(), canvas::BarDock::from_pref(&self.preferences.value_box_dock));
        // #9841: dialog buttons answer their first letter only when the preference says so;
        // off is the old behaviour, so the kit default and this preference default agree.
        ui_kit::set_dialog_mnemonics(self.preferences.dialog_first_letter_buttons);
        recent_colors::share(ui.ctx(), &mut self.ui.recent_colors);
        let t0 = now_ms();
        let _language = self.prepare_text(ui.ctx());
        let mut report_input = None;
        issue_report::CadInput::block(self, ui, &mut report_input);
        semantic_content::begin(self, ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        plugin_tint::begin(self, ui.ctx());
        self.cad_ui(ui, &mut report_input);
        semantic_content::finalize(self, ui.ctx());
        #[cfg(not(target_arch = "wasm32"))]
        if !self.view_windows.is_child() {
            panel_runtime::show_desktop_windows(self, ui.ctx());
        }
        drop(report_input);
        // After everything else, on every page (the start page too, which returns early from
        // `cad_ui`): the window's edges resize it (#1381).
        if self.custom_titlebar && !self.native_resize_border {
            titlebar::resize_zones(ui);
        }
        if self.file_picker.is_none() {
            issue_report::show(self, ui.ctx());
        }
        if !self.home.open {
            keymap::show_first(self, ui.ctx());
            agent_cursor::paint(self, ui.ctx());
        }
        if self.file_picker_busy() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        let watch = self.design_watch;
        tool_form::adapter::finish_paint(ui.ctx());
        control::publish_design(self, watch);
        // Last, over everything drawn: a plugin's tint over the panels, then its pass for the frame.
        #[cfg(not(target_arch = "wasm32"))]
        plugin_tint::end(self, ui.ctx());
        // The fonts are shared by all windows, so the main one decides.
        if !self.view_windows.is_child() {
            self.cjk_lead.follow_painted_text(ui.ctx(), solidcraft_ui_text::effective_language(&self.preferences.language));
        }
        self.frame_ms = now_ms() - t0;
        frame_watch::step(self, "the rest of the frame");
        render_workspace::displayed::finish(self, ui.ctx());
        documents::sync_linked_active(self);
        documents::sync_views(self);
        documents::sync_window_title(self, ui.ctx());
        plugin_events::tick(self, ui.ctx());
        touch_keyboard::hold(self, ui.ctx());
        self.view_windows.opening_host(opening_host);
        shortcut_box::read_schemas_ahead();
        // The frame ends last: a frame stuck after its panels is written down too (#32464).
        frame_watch::end(self);
    }

    /// Renders the main CAD workspace UI including ribbon, sidebar browser, timeline, and 3D viewport.
    fn cad_ui(&mut self, ui: &mut egui::Ui, report_input: &mut Option<issue_report::CadInput>) {
        if self.embedded {
            self.ui.layout = ui_kit::LayoutMode::Docked;
            self.home.open = false;
            self.ui.show_browser = true;
            self.ui.show_timeline = true;
        }
        if self.embed_editor {
            // The host shows one design and has its own way to start one.
            self.ui.layout = ui_kit::LayoutMode::Docked;
            self.home.open = false;
        }
        self.ui.layout.publish(ui.ctx());
        small_window::update(self, ui.ctx());
        self.preferences.dialog_buttons.publish(ui.ctx());
        self.preferences.toast_place.publish(ui.ctx());
        scenario::clear_handles();
        self.poll_feature_edit(ui.ctx());
        self.poll_deferred(ui.ctx());
        weld_wait::tick_save_all(self, ui.ctx());
        dialogs_motion::tick_animations(self, ui.ctx());
        self.poll_delete_check(ui.ctx());
        timeline::tick_playback(self, ui.ctx());
        if !self.home.open && view_windows::is_clean(self) {
            view_windows::show_clean(self, ui);
            if matches!(self.dialog.as_ref().map(|dialog| &dialog.kind), Some(dialogs::Kind::InsertDesign(_))) {
                dialogs::show(self, ui.ctx());
            } else {
                dialogs::poll_apply(self, ui.ctx());
            }
            insert_design_options::show(self, ui.ctx());
            network_prompt::show(self, ui.ctx());
            // Quitting waits for an export, then for its answer, clean view or not. The operations
            // panel is in the clean view too; the card is there for when it can't show the export.
            if self.quit_waits_for_export() {
                file_load::show(self, ui.ctx());
            }
            update::at_quit::show(self, ui.ctx());
            return;
        }
        if !self.embedded && !self.embed_editor {
            toolbar::app_bar(self, ui);
        }
        app_bar_custom::shield(self, ui.ctx());
        if self.toolbar_custom.app_bar_customizing {
            ui.disable();
        }
        issue_report::CadInput::block(self, ui, report_input);
        file_load::show(self, ui.ctx());
        // A file's import options are asked on Home too, where Open and Import start.
        import_options::show(self, ui.ctx());
        insert_design_options::show(self, ui.ctx());
        revision_dialog::show(self, ui.ctx());
        weld_import::show(self, ui.ctx());
        parts_gallery::show(self, ui.ctx());
        open_meshing::show(self, ui.ctx());
        documents::prompt(self, ui.ctx());
        open_elsewhere::show(self, ui.ctx());
        network_prompt::show(self, ui.ctx());
        forms_prototype::repair_prompt(self, ui.ctx());
        link_folders_prompt::show(self, ui.ctx());
        update::show(self, ui.ctx());
        update::at_quit::show(self, ui.ctx());
        install::show(self, ui.ctx());
        // Settings › AI's Add agent dialog: Settings opens over Home too (#3483).
        if agent_chat::shown(self) {
            agent_chat::settings::dialog(self, ui.ctx());
        }
        if self.home.open {
            let workspace = ui.available_rect_before_wrap();
            panel_runtime::hide_app_host(self);
            self.agent_chat.clear_model_changes();
            app_bar_custom::home_escape(self, ui.ctx());
            home::show(self, ui);
            if self.home.open {
                dialogs::poll_apply(self, ui.ctx());
                // Agent detection runs in the background and is only received by `agent_chat::poll`
                // Polling here is required for the detection to complete on Home
                agent_chat::poll(self, ui.ctx());
                // Preferences and Keyboard Shortcuts open from Home too (its links, the gear, Ctrl+,).
                let settings_open = self.prefs_window.shell.open;
                if settings_open {
                    self.prepare_workspace_panels(ui, workspace, false);
                }
                ui_kit::outside_design(ui.ctx(), || prefs::show(self, ui.ctx()));
                if matches!(self.menu.target, context_menu::Target::AppBar { .. }) {
                    context_menu::show(self, ui.ctx());
                }
                app_bar_custom::show(self, ui.ctx());
                radial_context::show_editor(self, ui.ctx());
                if settings_open {
                    panel_runtime::hide_app_host(self);
                }
                browser::editors(self, ui);
                // File › Install plugin… is offered on Home too: its question must show there.
                plugin_install::show(self, ui.ctx());
                // A Workshop link can arrive while Home shows: its question shows there too.
                workshop::show(self, ui.ctx());
                // The recovery banner's Discard all asks here (File view lists the designs inline).
                recovery_ui::show(self, ui.ctx());
                // Entry dialogs from every plugin slot are available on Home too.
                plugin_menu::show(self, ui.ctx());
                // The unit of an imported mesh is asked on the screen the import starts: the
                // start page asks it too, or the file would wait for an answer nobody sees (#15598).
                mesh_units::show(self, ui.ctx());
                // New Drawing File's question about a drawing file already there, asked from the File view too.
                new_linked::show(self, ui.ctx());
                file_load::show_refusal(self, ui.ctx());
                return;
            }
        }
        // Populate expression completions before dialogs/editors draw only when a focused box is
        // actively receiving identifier-editing input (#24011).
        params_dialog::publish_if_typing(self, ui.ctx());
        self.universal_workspace_ui(ui);
        semantic_content::finalize(self, ui.ctx());
        browser::editors(self, ui);
        if render_workspace::active(self) {
            render_workspace::inspector_panel::owner_overlays(self, ui.ctx());
            render_ui::overlays(self, ui);
        }
        // Refresh persistent chrome before the host's early confirmation pair.
        self.viewport.host_windows = ui_kit::Container::host_window_regions(ui.ctx());
        viewport::refresh_layout(self, ui.ctx());
        // Before the dialog: a click on the view's OK or Cancel is for this frame's dialog.
        let tool_here = self.view_windows.child_tool_owner(self.docs.current_tab()).is_none();
        if tool_here {
            view_confirm::show(self, ui.ctx());
        } else {
            self.viewport.host_confirm = None;
        }
        // After the confirm, whose footprint the buttons keep clear of; before the dialog.
        small_window::show_buttons(self, ui.ctx());
        if tool_here {
            dialogs::show(self, ui.ctx());
        }
        issue_report::CadInput::block(self, ui, report_input);
        params_dialog::show(self, ui.ctx());
        design_properties::show(self, ui.ctx());
        new_linked::show(self, ui.ctx());
        sketch_report::show(self, ui.ctx());
        design_report::show(self, ui.ctx());
        material_card_review::show(self, ui.ctx());
        recovery_ui::show(self, ui.ctx());
        mesh_units::show(self, ui.ctx());
        plugin_menu::show(self, ui.ctx());
        stand_up::show(self, ui.ctx());
        prefs_notice::show(self, ui.ctx());
        file_load::show_refusal(self, ui.ctx());
        context_menu::show(self, ui.ctx());
        mouse_gesture::show(self, ui.ctx());
        delete::show(self, ui.ctx());
        opacity_menu::show(self, ui.ctx());
        easyprint_ui::show(self, ui.ctx());
        plugin_install::show(self, ui.ctx());
        workshop::show(self, ui.ctx());
        import_report::show(self, ui.ctx());
        timeline_pick::show(self, ui.ctx());
        linked_source::show_copies(self, ui.ctx());
        joint_handles::show_warning(self, ui.ctx());
        toolbar::command_search(self, ui.ctx());
        ui_kit::outside_design(ui.ctx(), || prefs::show(self, ui.ctx()));
        radial_context::show_editor(self, ui.ctx());
        toolbar_custom::window(self, ui.ctx());
        app_bar_custom::show(self, ui.ctx());
        // All persistent producers have now registered this pass's actual
        // visible paint. Place independent controls and finish result navigation
        // against those footprints; the render domain stays unchanged.
        self.viewport.host_windows = ui_kit::Container::host_window_regions(ui.ctx());
        if let Some(rect) = self.viewport.rect.filter(|rect| rect.is_positive() && rect.is_finite()) {
            if view_tiles::shown(self) {
                view_tiles::card_controls(self, ui);
            }
            let ctx = ui.ctx().clone();
            view_tiles::with_visible_ground(self, &ctx, |app| {
                let mut controls = view_tiles::controls_ui(ui, app.session.uid, app.docs.views.active().id, rect);
                render_workspace::host_result_overlays(app, &mut controls);
                viewport::show_host_controls(app, &mut controls, rect);
            });
        }
        crate::sketch_view::show_notice(self, ui);
        view_tiles::placement_overlay(self, ui.ctx());
        view_tiles::show_selection_preview(self, ui.ctx());
        self.resolve_fit(ui.ctx());
        panel_runtime::finish_app_host(self, ui);
        if view_tiles::focus_pressed(self) {
            ui.ctx().request_repaint();
        }
    }

    /// A close nobody chose: the system is stopping, or the graphics device is lost for good.
    /// It doesn't wait for an export, since unsaved changes have to be kept while there is time,
    /// nor for an answer about the background programs still at work (`update::at_quit`).
    pub fn force_close(&mut self) {
        self.quit_requested = true;
        self.close_forced = true;
        update::at_quit::system_quit(self);
    }

    /// Quitting the person chose waits for an export still to be written. A close the host forces
    /// doesn't, also one that comes while a chosen quit is waiting.
    pub(crate) fn quit_waits_for_export(&self) -> bool {
        self.quit_requested && self.docs.quit_chosen && !self.close_forced && self.file_load.exporting(self.docs.current_tab())
    }

    /// Whether the host can close: an export the person's quit waits for is on disk (the window stays, with
    /// its progress and Cancel); queued view preferences have reached disk, or quitting has
    /// waited `view_memory::QUIT_WAIT` (10 s) for them (another process may hold their file); and
    /// what quitting does about the other programs from this installation is decided
    /// (`update::at_quit`).
    pub fn ready_to_quit(&self) -> bool {
        self.quit_requested
            && !self.quit_waits_for_export()
            && crate::view_memory::quit_may_proceed(&self.quit_wait)
            && update::at_quit::settled(self)
    }

    /// The person chose to quit and has been asked about unsaved changes: until the window closes,
    /// also in the frames after what it waits for ([`SolveApp::ready_to_quit`]), nothing may change
    /// a design any more. The browser app has no window of its own to close.
    pub(crate) fn quit_under_way(&self) -> bool {
        !cfg!(target_arch = "wasm32") && self.quit_requested && self.docs.quit_chosen && !self.close_forced
    }

    fn show_workspace(&mut self, ui: &mut egui::Ui) {
        // Form mode's jobs run first, whichever views draw the cage: a Finish or preview started
        // from the card in a tiled window lands there too. The view then draws the cage with the
        // design, as it draws an open sketch (`viewport::show_view`).
        if forms_prototype::open(self) {
            forms_prototype::tick(self, ui.ctx());
        }
        if view_tiles::shown(self) && (self.preferences.workspace_follows_view || !drawing_workspace::active(self)) {
            view_tiles::show(self, ui);
        } else if self.docs.views.active().kind == solidcraft_views::ViewKind::Sheet && !dialogs_sheet::flat_active(self) {
            dim_view::set_model_drawn(Vec::new());
            let id = self.docs.views.active().id;
            drawing_sheet_page::show_view(self, ui, id);
        } else if drawing_workspace::active(self) {
            if dialogs_sheet::flat_active(self) {
                viewport::show(self, ui);
            } else {
                dim_view::set_model_drawn(Vec::new());
                drawing_workspace::show(self, ui);
            }
        } else if view_window_drag::unanchored(self, ui.ctx(), self.docs.views.active().id) {
            self.viewport.rect = Some(ui.max_rect());
            let t = solidcraft_theme::Tokens::get();
            solidcraft_viewport_egui::paint_background(ui.painter(), ui.max_rect(), t.viewport_top, t.viewport_middle, t.viewport_bottom);
        } else if render_workspace::active(self) {
            // The model view is not drawn, so no shown dimension can be double-clicked.
            dim_view::set_model_drawn(Vec::new());
            render_workspace::show(self, ui);
        } else {
            viewport::show(self, ui);
        }
        view_window_drag::paint_hover_outline(self, ui);
    }

    fn control_waits(&self) -> bool {
        // A file loading (also when the person can go on working: an agent's open and the edit
        // after it go in that order), a ready file result waiting to land on the active tab, a
        // save being written, a quit under way, an agent's design change computing, or the agent
        // cursor acting one out: commands that change the design wait their turn (the window,
        // inspection and screenshots still answer, #1989). `engine.script` runs directly, past `SolveApp::run`'s
        // guard, so without the save here it changed the design the save was taken up for (#6003).
        self.file_load.holds_tab(self.docs.current_tab(), self.session.path.as_deref())
            || self.file_picker.is_some()
            || self.insert_design_options.is_some()
            || self.quit_under_way()
            || self.saving.is_some()
            || self.control_job.is_some()
            || self.chat_jobs.job.is_some()
            || self.agent.busy()
    }

    /// A request on the active design would wait for the SMLib checks the window's last refresh
    /// left running, on the window thread (`control::handle` reads and answers with every
    /// feature checked): in the desktop app (which works off the window thread,
    /// [`SolveApp::apply_off_thread`]), unless agents leave the checks running
    /// (`SOLIDCRAFT_AGENT_BACKGROUND_CHECKS=1`), it waits held instead (`control_held`), and runs
    /// on the frame that settles them (`timeline::tick_feature_checks`), with the same answer
    /// (#29136). Headless use and tests wait in `control::handle`, as before.
    fn control_checks_wait(&self) -> bool {
        self.apply_off_thread.is_some() && !control::agent_background_checks() && self.session.model.checking_features()
    }

    /// Whether a request on the active design that would run now waits held for the checks
    /// ([`SolveApp::control_checks_wait`]). Checks that end within [`dialogs::APPLY_AT_ONCE`] (the
    /// time OK gives a feature before computing it off the window thread) are waited for here and
    /// settled as a frame settles them, so the request runs in the frame it came, as before; the
    /// window waits for them once, not again while requests are held for them.
    fn control_checks_hold(&mut self) -> bool {
        if !self.control_checks_wait() {
            return false;
        }
        if self.control_checks_waiting || cfg!(target_arch = "wasm32") {
            return true;
        }
        let deadline = std::time::Instant::now() + dialogs::APPLY_AT_ONCE;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.session.settle_feature_checks(false);
            if !self.control_checks_wait() {
                return false;
            }
        }
        true
    }

    fn control_shot_waits(&self) -> bool {
        open_meshing::active(self)
            && (self.control_held.front().is_some_and(|r| r.method == "ui.screenshot")
                || self.chat_jobs.held.front().is_some_and(|r| r.method == "ui.screenshot"))
    }

    fn request_must_hold(&self, req: &ControlRequest, waits: bool, shot_waits: bool) -> bool {
        self.request_must_hold_for(req, control_job::JobTarget::App, waits, shot_waits)
    }

    fn request_must_hold_for(&self, req: &ControlRequest, target: control_job::JobTarget, waits: bool, shot_waits: bool) -> bool {
        shot_waits
            // Panel entries must snapshot the committed feature, even when its apply result
            // is ready but the dialog has not adopted it yet in this frame.
            || (self.applying.is_some() && plugin_menu::is_panel_run(self, req.serial))
            || (!control_job::is_read_only_request(req) && waits && control_job::changes_the_design(&req.method))
            // An in-place link or point-cloud reload updates the shown design asynchronously (e.g.
            // after `component.finish_edit`), so follow-up design inspections wait for it to land
            // rather than reading stale geometry.
            || (control_job::reads_design_contents(req)
                && self.file_load.updating_tab(self.docs.current_tab(), self.session.path.as_deref()))
            // The design's text has the part where a release puts it, which a file operation holds.
            || (req.method == "document.export" && self.released.is_some() && self.file_operation_runs())
            || self.copy_read_answering_full(req, target)
            || control_job::waits_for_a_file_copy(
                req,
                self.session.uid,
                self.control_answering.iter().chain(&self.chat_jobs.answering).filter_map(control_job::file_copy_uid),
            )
            || (req.chat_turn.is_some() && agent_chat::is_busy_in_background(self))
            || (self.file_picker_busy() && matches!(req.method.as_str(), "ui.file" | "ui.home"))
            // A screenshot shows the whole design: it waits until an opened one is meshed.
            || (open_meshing::active(self) && req.method == "ui.screenshot")
    }

    pub(crate) fn is_mutating_existing_tab(req: &ControlRequest) -> bool {
        if control_job::is_read_only_request(req) || !control_job::changes_the_design(&req.method) {
            return false;
        }
        if matches!(req.method.as_str(), "engine.execute" | "command")
            && let Some(cmd) = req.params.get("command").or_else(|| req.params.get("id")).and_then(Value::as_str)
            && let Some(id) = solidcraft_engine::find_command(cmd).map(|s| s.id)
            && matches!(
                id,
                "document.list"
                    | "document.activate"
                    | "doc.open"
                    | "file.new"
                    | "view.next_tab"
                    | "view.previous_tab"
                    | "edit.checkpoint"
                    | "edit.restore_checkpoint"
            )
        {
            return false;
        }
        true
    }

    fn dispatch_control_request(&mut self, ctx: &egui::Context, req: ControlRequest, target: control_job::JobTarget) {
        let was = frame_watch::request_begins(self, &req);
        self.dispatch_control_request_now(ctx, req, target);
        frame_watch::request_ends(self, was);
    }

    fn dispatch_control_request_now(&mut self, ctx: &egui::Context, mut req: ControlRequest, target: control_job::JobTarget) {
        if req.refuse_cancelled_chat() || agent_chat::refuse_stale_review(&mut self.session, &req) {
            return;
        }
        if Self::is_mutating_existing_tab(&req)
            && let Some(reason) = documents::linked_hierarchy_reserved(self, self.docs.current_tab(), req.chat_turn.as_ref())
        {
            let _ = req.reply.send(json!({"ok": false, "error": reason}));
            return;
        }
        // A Plugins-menu run is for the design its dialog was opened on (`plugin_menu`).
        if target == control_job::JobTarget::App
            && let Err(error) = plugin_menu::check_dispatch(self, &req)
        {
            let _ = req.reply.send(json!({"ok":false,"error":error}));
            return;
        }
        if let Err(error) = plugins::normalize_request(&self.session, &req.method, &mut req.params) {
            let _ = req.reply.send(json!({"ok":false,"error":error}));
            return;
        }
        // Its client cancelled it while it waited (`control.cancel`): it does not run.
        if !req.ticket.take() {
            let _ = req.reply.send(control_job::cancelled_reply(&req.method));
            return;
        }
        req.started.store(true, std::sync::atomic::Ordering::Relaxed);
        // Opening or importing a file: answered when the file is in, without freezing the window.
        let Some(req) = file_load::control(self, req) else {
            ctx.request_repaint();
            return;
        };
        if agent_cursor::intercept(self, &req) {
            ctx.request_repaint();
            return;
        }
        // A slow design change or export: computed off the window thread (#1989).
        let Some(req) = self.offload_control_into(ctx, req, target) else {
            ctx.request_repaint();
            return;
        };
        self.run_control(ctx, req);
        control::post_request_open_close(self);
    }

    fn is_doc_close_request(req: &ControlRequest) -> bool {
        req.method == "document.close"
            || (matches!(req.method.as_str(), "engine.execute" | "command")
                && req
                    .params
                    .get("command")
                    .or_else(|| req.params.get("id"))
                    .and_then(Value::as_str)
                    .and_then(solidcraft_engine::find_command)
                    .is_some_and(|spec| spec.id == "document.close"))
    }

    fn doc_close_activates_another_tab(req: &ControlRequest) -> bool {
        if !Self::is_doc_close_request(req) {
            return false;
        }
        let params = if req.method == "document.close" { Some(&req.params) } else { req.params.get("params") };
        params.and_then(|p| p.get("then_activate")).is_some_and(|v| !v.is_null())
    }

    fn route_background_tab_request(&mut self, ctx: &egui::Context, tab_id: u64, mut req: ControlRequest, max_held: usize) {
        documents::strip_document_param(&req.method, &mut req.params);
        if Self::is_mutating_existing_tab(&req)
            && let Some(reason) = documents::linked_hierarchy_reserved(self, tab_id, req.chat_turn.as_ref())
        {
            let _ = req.reply.send(json!({"ok": false, "error": reason}));
            return;
        }
        if Self::is_doc_close_request(&req) {
            let reply = match control::request_scope(self, &req.params) {
                Ok(scope) => {
                    let mut params =
                        if req.method == "document.close" { req.params.clone() } else { req.params.get("params").cloned().unwrap_or(Value::Null) };
                    if let Some(o) = params.as_object_mut() {
                        o.remove("allow_paths");
                        o.remove("design_folders");
                        o.remove("allow_open_design");
                        o.remove("param_check");
                    }
                    solidcraft_engine::io::vfs::scoped(scope, || match documents::close_clean_tab(self, tab_id, &params, req.chat_turn.as_ref()) {
                        Ok(result) => json!({"ok": true, "result": result}),
                        Err(error) => json!({"ok": false, "error": error}),
                    })
                }
                Err(error) => json!({"ok": false, "error": error}),
            };
            let _ = req.reply.send(reply);
            return;
        }
        let (apply_off_thread, agent_off_thread) = (self.apply_off_thread, self.preferences.agent_off_thread);
        if control_job::is_read_only_request(&req)
            && !(control_job::reads_design_contents(&req)
                && self.docs.slot_for_tab(tab_id).is_some_and(|s| self.file_load.holds_tab(tab_id, s.session.path.as_deref())))
            && !(self.apply_off_thread.is_some()
                && self.docs.slot_for_tab(tab_id).is_some_and(|s| {
                    s.jobs.chat_jobs.answering.len() >= control_job::MAX_ANSWERING && control_job::copy_read_for(&s.session, &req).is_some()
                }))
            // Requests for that design wait held (for its checks, an answering place or a job): the
            // read waits behind them, so a read sent after a design change reads the design
            // changed. A read answered on a copy now does not wait behind held reads alone.
            && !self.docs.slot_for_tab(tab_id).is_some_and(|s| {
                let held = &s.jobs.chat_jobs.held;
                !held.is_empty()
                    && (held.iter().any(|r| !control_job::is_read_only_request(r))
                        || !(apply_off_thread.is_some()
                            && control_job::answered_on_a_copy_now(&s.session, s.jobs.chat_jobs.answering.len(), &req, agent_off_thread)))
            })
            // It would wait for that design's checks on the window thread: it waits held instead.
            && !self.docs.slot_for_tab_mut(tab_id).is_some_and(|s| {
                control_job::background_checks_hold(
                    &mut s.session,
                    &mut s.jobs.chat_jobs.checks_waiting,
                    s.jobs.chat_jobs.answering.len(),
                    &req,
                    apply_off_thread,
                    agent_off_thread,
                )
            })
        {
            self.run_background_control_request(ctx, tab_id, req);
            return;
        }
        if let Some(slot) = self.docs.slot_for_tab_mut(tab_id) {
            if slot.jobs.chat_jobs.held.len() < max_held {
                slot.jobs.chat_jobs.held.push_back(req);
                ctx.request_repaint();
            } else {
                let _ = req.reply.send(json!({"ok": false, "error": "too many requests queued for background design"}));
            }
        } else {
            let _ = req.reply.send(json!({"ok": false, "error": "no open design matches `document` (document.list names the open designs)"}));
        }
    }

    fn dispatch_held_request(&mut self, ctx: &egui::Context, mut req: ControlRequest, target: control_job::JobTarget, max_held: usize) {
        match documents::resolve_request_tab(self, &req) {
            Ok(documents::RequestTab::Active) => {
                documents::keep_named_design(&self.session, &mut req);
                self.dispatch_control_request(ctx, req, target);
            }
            Ok(documents::RequestTab::Background(tab_id)) => {
                self.route_background_tab_request(ctx, tab_id, req, max_held);
            }
            Err(error) => {
                let _ = req.reply.send(json!({"ok": false, "error": error}));
            }
        }
    }

    fn drain_control(&mut self, ctx: &egui::Context) {
        /// Requests run on this thread, so a flood would starve rendering. The rest stay
        /// queued for the next frame.
        const PER_FRAME: usize = 64;

        /// Held requests beyond this are refused rather than kept.
        const MAX_HELD: usize = 256;

        control_joint_drive::poll(self, ctx);
        agent_chat::bridge::poll_waits(self, ctx);
        let has_background_chat = self.docs.background_mut().any(|slot| !slot.jobs.chat_jobs.held.is_empty());
        if self.control_held.is_empty() && self.chat_jobs.held.is_empty() {
            self.control_checks_waiting = false;
        }
        // Held requests (and the agent chat's, which it hands over here) run even when the app
        // has no control channel of its own.
        if self.control_rx.is_none() && self.control_held.is_empty() && self.chat_jobs.held.is_empty() && !has_background_chat {
            return;
        }
        let rx = self.control_rx.take();
        for _ in 0..PER_FRAME {
            // Requests held for the checks run first, in the order they came: newer ones on the
            // active design wait held behind them, and stay on the channel once the queue is full.
            if self.control_checks_waiting && self.control_held.len() >= MAX_HELD {
                break;
            }
            let Some(mut req) = rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { break };
            if req.refuse_cancelled_chat() || agent_chat::refuse_stale_review(&mut self.session, &req) {
                continue;
            }
            let target_tab = match documents::resolve_request_tab(self, &req) {
                Ok(tab) => tab,
                Err(error) => {
                    let _ = req.reply.send(json!({"ok": false, "error": error}));
                    continue;
                }
            };
            // A chosen quit has asked about unsaved changes: one made now would be lost, in any tab.
            if self.quit_under_way() && control_job::lost_by_a_quit(&req) {
                let _ = req.reply.send(control_job::closing());
                continue;
            }
            // Another tab's design is not the one being checked: its requests go there as usual,
            // also while requests wait held for the checks — except a close that switches the
            // active tab (`then_activate`), which must wait in order behind held requests so an
            // earlier active-design request cannot land in the newly activated tab.
            if let documents::RequestTab::Background(tab_id) = target_tab {
                if Self::doc_close_activates_another_tab(&req)
                    && (self.control_checks_waiting || !self.control_held.is_empty() || !self.chat_jobs.held.is_empty())
                {
                    if self.control_held.len() < MAX_HELD {
                        if let Some(slot) = self.docs.slot_for_tab(tab_id) {
                            documents::keep_named_design(&slot.session, &mut req);
                        }
                        self.control_held.push_back(req);
                    } else {
                        let _ = req.reply.send(json!({"ok": false, "error": "a file operation is in progress"}));
                    }
                    continue;
                }
                self.route_background_tab_request(ctx, tab_id, req, MAX_HELD);
                continue;
            }
            documents::keep_named_design(&self.session, &mut req);
            // While requests wait held for the checks, a newer one that reads the active design
            // waits behind them; `document.list` reads none and is answered now.
            if self.control_checks_waiting && !control_job::lists_designs(&req) {
                self.control_held.push_back(req);
                continue;
            }
            if Self::is_mutating_existing_tab(&req)
                && let Some(reason) = documents::linked_hierarchy_reserved(self, self.docs.current_tab(), req.chat_turn.as_ref())
            {
                let _ = req.reply.send(json!({"ok": false, "error": reason}));
                continue;
            }
            let waits = self.control_waits();
            let shot_waits = self.control_shot_waits();
            let older_held_waits = (!self.control_held.is_empty() || !self.chat_jobs.held.is_empty())
                && control_job::changes_the_design(&req.method)
                && !control_job::is_read_only_request(&req);
            if older_held_waits || self.request_must_hold(&req, waits, shot_waits) {
                if self.control_held.len() < MAX_HELD {
                    self.control_held.push_back(req);
                } else {
                    let _ = req.reply.send(json!({"ok": false, "error": "a file operation is in progress"}));
                }
                continue;
            }
            // It would wait for the checks on this thread (`control::handle`): unless they end
            // at once, it waits held, first in line, and runs on the frame that settles them (#29136).
            if self.control_held.len() < MAX_HELD && !control_job::lists_designs(&req) && self.control_checks_hold() {
                self.control_held.push_front(req);
                self.control_checks_waiting = true;
                continue;
            }
            self.dispatch_control_request(ctx, req, control_job::JobTarget::App);
        }
        self.control_rx = rx;
        // Drain held external MCP requests (`control_held`) and foreground per-tab Assistant
        // requests (`chat_jobs.held`) fairly in FIFO `serial` order while nothing holds them.
        let mut hit_held_budget = true;
        for _ in 0..PER_FRAME {
            while self.control_held.front().is_some_and(|r| control::chat_turn_cancelled(r.chat_turn.as_deref())) {
                if let Some(req) = self.control_held.pop_front() {
                    req.refuse_cancelled_chat();
                }
            }
            while self.chat_jobs.held.front().is_some_and(|r| control::chat_turn_cancelled(r.chat_turn.as_deref())) {
                if let Some(req) = self.chat_jobs.held.pop_front() {
                    req.refuse_cancelled_chat();
                }
            }
            // A request cancelled while it waited is answered now: it does not wait for an
            // answering place.
            control_job::answer_cancelled_fronts(&mut self.control_held);
            control_job::answer_cancelled_fronts(&mut self.chat_jobs.held);
            let waits = self.control_waits();
            let shot_waits = self.control_shot_waits();
            let control_ready = self
                .control_held
                .front()
                .filter(|req| !self.request_must_hold_for(req, control_job::JobTarget::App, waits, shot_waits))
                .map(|r| r.serial);
            let chat_ready = self
                .chat_jobs
                .held
                .front()
                .filter(|req| {
                    !matches!(documents::resolve_request_tab(self, req), Ok(documents::RequestTab::Active))
                        || !self.request_must_hold_for(req, control_job::JobTarget::Chat, waits, shot_waits)
                })
                .map(|r| r.serial);
            let next = match (control_ready, chat_ready) {
                (Some(a), Some(b)) => Some(if a <= b { control_job::JobTarget::App } else { control_job::JobTarget::Chat }),
                (Some(_), None) => Some(control_job::JobTarget::App),
                (None, Some(_)) => Some(control_job::JobTarget::Chat),
                (None, None) => None,
            };
            // The next in line would wait for the checks on this thread: it and the rest wait,
            // held, for the frame that settles them (#29136).
            let next_on_the_active_design = match next {
                Some(control_job::JobTarget::App) => self.control_held.front(),
                Some(control_job::JobTarget::Chat) => self.chat_jobs.held.front(),
                None => None,
            }
            .is_some_and(|req| {
                !control_job::lists_designs(req) && matches!(documents::resolve_request_tab(self, req), Ok(documents::RequestTab::Active))
            });
            if next_on_the_active_design && self.control_checks_hold() {
                self.control_checks_waiting = true;
                hit_held_budget = false;
                break;
            }
            match next {
                Some(control_job::JobTarget::App) => {
                    if let Some(req) = self.control_held.pop_front() {
                        self.dispatch_held_request(ctx, req, control_job::JobTarget::App, MAX_HELD);
                    }
                }
                Some(control_job::JobTarget::Chat) => {
                    if let Some(req) = self.chat_jobs.held.pop_front() {
                        self.dispatch_held_request(ctx, req, control_job::JobTarget::Chat, MAX_HELD);
                    }
                }
                None => {
                    hit_held_budget = false;
                    break;
                }
            }
        }
        // Only lower the barrier when the held loop did not stop on its per-frame cap (or when
        // both queues are now empty) so newer channel reads stay behind queued edits (#29136).
        if (!hit_held_budget || (self.control_held.is_empty() && self.chat_jobs.held.is_empty())) && !self.control_checks_wait() {
            self.control_checks_waiting = false;
        }
        self.drain_background_chat_jobs(ctx);
    }

    /// Run a control request here, now, and reply (or queue the screenshot it asks for).
    pub(crate) fn run_control(&mut self, ctx: &egui::Context, req: ControlRequest) {
        let was = frame_watch::request_begins(self, &req);
        self.run_control_now(ctx, req);
        frame_watch::request_ends(self, was);
    }

    fn run_control_now(&mut self, ctx: &egui::Context, req: ControlRequest) {
        if req.refuse_cancelled_chat() || agent_chat::refuse_stale_review(&mut self.session, &req) {
            return;
        }
        if req.method == control_joint_drive::METHOD {
            control_joint_drive::run(self, ctx, req);
            return;
        }
        let Some(req) = render_workspace::prepare::control(self, req) else {
            ctx.request_repaint();
            return;
        };
        if control::host_save(self, &req) {
            ctx.request_repaint();
            return;
        }
        let reply = req.reply.clone();
        match control::handle_saving_off_thread(self, ctx, &req) {
            control::Outcome::Done(v) => {
                if self.preferences.plugin_grants != self.session.plugin_state.grants {
                    if let Err(e) = plugins::persist_grants(self) {
                        log::warn!("plugins: {e}");
                    }
                    plugin_slots::invalidate(self);
                }
                let _ = reply.send(v);
            }
            control::Outcome::Screenshot { path } => {
                let (guard, writes) = match control::screenshot_scopes(&self.session, &req, path.is_some()) {
                    Ok(scopes) => scopes,
                    // Without the folders there is nothing to hold the picture to: none is taken.
                    Err(e) => {
                        let _ = reply.send(json!({"ok": false, "error": e}));
                        ctx.request_repaint();
                        return;
                    }
                };
                if let Some(token) = self.shots.request_token(ctx, path, reply, req.chat_turn, now_ms()) {
                    if let Some(scope) = guard {
                        self.shot_guards.insert(token, (self.session.document_id.clone(), scope));
                    }
                    if let Some(scope) = writes {
                        self.shot_scopes.insert(token, scope);
                    }
                }
            }
            control::Outcome::Deferred => {}
        }
        ctx.request_repaint();
    }

    /// Refuse any pending confined screenshot whose active design changed or moved outside its
    /// caller's folders since the request was accepted (#26031).
    pub(crate) fn refuse_out_of_scope_shots(&mut self) {
        if self.shot_guards.is_empty() {
            return;
        }
        let doc_id = &self.session.document_id;
        let path = self.session.path.as_deref();
        let guards = &mut self.shot_guards;
        self.shots.refuse_matching(|token| {
            let (authorized_id, scope) = guards.get(&token)?;
            let changed = authorized_id != doc_id || path.is_some_and(|p| scope.check(p).is_err());
            if changed {
                guards.remove(&token);
                Some(json!({"ok": false, "error": control::OUTSIDE_ACTIVE_DESIGN_ERR}))
            } else {
                None
            }
        });
        let pending = &self.shots.pending;
        self.shot_guards.retain(|token, _| pending.iter().any(|(t, ..)| t == token));
    }

    fn issue_screenshots(&mut self, ctx: &egui::Context) {
        self.refuse_out_of_scope_shots();
        // A view that just moved is drawn with fewer AO samples and coarser instanced edges:
        // shoot the full-quality frame that follows (#7165), or after half a second a view that
        // keeps moving (an animation, a motion study) as it is, rather than never.
        let settled = viewport::ao_settled(self, ctx);
        self.shots.issue(ctx, settled, now_ms());
    }

    fn collect_screenshots(&mut self, ctx: &egui::Context) {
        self.refuse_out_of_scope_shots();
        let report = issue_report::pending(self) || review_pins::pending(self);
        let scopes = &self.shot_scopes;
        let shots = self.shots.collect(ctx, now_ms(), report, |token, image, path| control::save_requested_screenshot(scopes, token, image, path));
        let pending = &self.shots.pending;
        self.shot_scopes.retain(|token, _| pending.iter().any(|(t, ..)| t == token));
        for (token, image) in shots {
            review_pins::receive(self, token, image.clone());
            issue_report::receive(self, token, image);
        }
    }
}

/// Drop pointer, wheel and gesture events that carry a non-finite number: egui 0.37 asserts on them.
fn finite_input(raw: &mut egui::RawInput) {
    // A touch's force is only extra: one that isn't a number goes, and the touch stays. A browser
    // can report NaN for a touchscreen that measures no force (Chrome on Linux does), and dropping
    // the whole touch for it left every finger out of the app there.
    for event in &mut raw.events {
        if let egui::Event::Touch { force, .. } = event
            && force.is_some_and(|f| !f.is_finite())
        {
            *force = None;
        }
    }
    raw.events.retain(|event| match event {
        egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } | egui::Event::MiddleClickPaste { pos, .. } => pos.is_finite(),
        egui::Event::MouseMoved(delta) | egui::Event::MouseWheel { delta, .. } => delta.is_finite(),
        egui::Event::Zoom(amount) | egui::Event::Rotate(amount) => amount.is_finite(),
        egui::Event::Touch { pos, .. } => pos.is_finite(),
        _ => true,
    });
}

/// How far apart two frames of queued input are at most, in seconds: one frame at 60 Hz.
const SYNTHETIC_STEP: f64 = 1.0 / 60.0;

/// After a sketch Move that let go of constraints tying the moved geometry to what stays (a
/// corner on the origin; #2980): the status line names them, and its Undo button undoes the move.
fn released_status(app: &mut SolveApp, language: solidcraft_ui_text::Locale, v: &Value) {
    let Some((released, names)) = released_names(language, v) else { return };
    let id = if released == 1 { "sketch.move_released_one" } else { "sketch.move_released" };
    let msg = language.format(id, &[("count", &released.to_string()), ("names", &names)]);
    app.set_status(msg, false);
    app.status_undo = true;
}

/// How many constraints a sketch command's reply says it let go (`released`), and their kinds in
/// the app's language, each once. `None` when it let none go.
fn released_names(language: solidcraft_ui_text::Locale, v: &Value) -> Option<(usize, String)> {
    let released = v.get("released").and_then(Value::as_array).filter(|r| !r.is_empty())?;
    let mut names: Vec<&str> = Vec::new();
    for kind in released.iter().filter_map(|c| c.get("kind").and_then(Value::as_str)).take(64) {
        let name = language.label(if kind.ends_with("Dimension") { "Dimension" } else { kind });
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Some((released.len(), names.join(", ")))
}

/// After a sketch Fillet whose radius needed the whole length of a line (#35963): the status line
/// names the lines removed and the kinds of constraint that went with them, and its Undo button
/// brings them back, which a smaller radius does not.
fn used_up_status(app: &mut SolveApp, language: solidcraft_ui_text::Locale, v: &Value) {
    let lines: Vec<&str> =
        v.get("used_up_lines").and_then(Value::as_array).into_iter().flatten().filter_map(|l| l.get("line").and_then(Value::as_str)).collect();
    if lines.is_empty() {
        return;
    }
    let id = if lines.len() == 1 { "sketch.fillet_used_up_one" } else { "sketch.fillet_used_up" };
    let mut msg = language.format(id, &[("lines", &lines.join(", "))]);
    if let Some((_, names)) = released_names(language, v) {
        msg.push(' ');
        msg.push_str(&language.format("sketch.fillet_used_up_released", &[("names", &names)]));
    }
    // Shown as built: it carries line ids, which can be any text.
    app.set_localized_status(msg, false);
    app.status_undo = true;
}

/// Grounding succeeds even when a joint has lost its origin or conflicts with another joint.
/// Keep every reported issue in Messages without treating an unchanged placement as a failure.
fn unground_joint_status(app: &mut SolveApp, language: solidcraft_ui_text::Locale, v: &Value) {
    use i18n::LocaleNames;

    if v.get("grounded").and_then(Value::as_bool) != Some(false) {
        return;
    }
    let Some(id) = v.get("occurrence").and_then(Value::as_u64) else { return };
    let occurrence = app.session.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_else(|| id.to_string());
    let occurrence = language.given_name(&occurrence);
    for problem in ["errors", "conflicts"].iter().filter_map(|key| v.get(key).and_then(Value::as_array)).flatten() {
        let (Some(joint), Some(reason)) = (problem.get("name").and_then(Value::as_str), problem.get("why").and_then(Value::as_str)) else {
            continue;
        };
        let msg = tr!(
            language,
            "joint.unground_issue",
            occurrence = &occurrence,
            joint = &language.given_name(joint),
            reason = &language.diagnostic(reason)
        );
        app.session.echo(msg.clone());
        app.set_status(msg, false);
    }
}

/// The drawing-refusal reason in a `weld.standard` notice, in `language` (falling back to any
/// weld-command translation or the original English text for an unrecognized reason).
fn weld_standard_reason(reason: &str, language: solidcraft_ui_text::Locale) -> String {
    match reason {
        "GB/T 324 has no sign for a stud weld" => tr!(language, "ui.weld.standard.reason.gb_stud").to_owned(),
        "GB/T 324 has no sign for a stake weld" => tr!(language, "ui.weld.standard.reason.gb_stake").to_owned(),
        "GB/T 324 has no sign for a root reinforcement (melt-through)" => tr!(language, "ui.weld.standard.reason.gb_melt_through").to_owned(),
        "a backing strip has no sign without M or MR in this standard" => tr!(language, "ui.weld.standard.reason.backing_letters").to_owned(),
        "a fillet with two different legs has no form in this standard" => tr!(language, "ui.weld.standard.reason.unequal_legs").to_owned(),
        "lengths have no form without their count in this standard" => tr!(language, "ui.weld.standard.reason.needs_count").to_owned(),
        "the joint standard's number and the weld code are not given" => tr!(language, "ui.weld.standard.reason.missing_joint_and_code").to_owned(),
        "the joint standard's number is not given" => tr!(language, "ui.weld.standard.reason.missing_joint_standard").to_owned(),
        "the weld code is not given" => tr!(language, "ui.weld.standard.reason.missing_weld_code").to_owned(),
        "lengths that no one length and pitch say, and a single one, have no form in this standard" => {
            tr!(language, "ui.weld.standard.reason.single_or_uneven_lengths").to_owned()
        }
        "stud and surfacing welds have no form in this standard; say them in the drawing's notes" => {
            tr!(language, "ui.weld.standard.reason.stud_or_surfacing").to_owned()
        }
        "tack welds and a hole welded shut have no form in this standard; say them in the drawing's notes" => {
            tr!(language, "ui.weld.standard.reason.tack_or_hole_shut").to_owned()
        }
        "two sides that differ have no form in this standard: make them two welds" => {
            tr!(language, "ui.weld.standard.reason.different_sides").to_owned()
        }
        "two different fillets over one groove weld have no form in this standard: make them two welds" => {
            tr!(language, "ui.weld.standard.reason.different_groove_fillets").to_owned()
        }
        "holes in a row have no form in this standard; give each a symbol" => tr!(language, "ui.weld.standard.reason.holes_in_row").to_owned(),
        "a staggered resistance seam has no form in this standard" => tr!(language, "ui.weld.standard.reason.staggered_seam").to_owned(),
        "the diameter of the spot is not given" => tr!(language, "ui.weld.standard.reason.missing_spot_diameter").to_owned(),
        "the width of the seam is not given" => tr!(language, "ui.weld.standard.reason.missing_seam_width").to_owned(),
        _ => dialogs_weld::by_command(reason, language).unwrap_or_else(|| reason.to_owned()),
    }
}

/// The joint a command's reply `v` is about, with its conflict, when it doesn't hold.
fn joint_conflict(v: &Value) -> Option<(u64, &Value)> {
    let id = v.get("joint").and_then(Value::as_u64)?;
    let conflicts = v.get("conflicts").and_then(Value::as_array)?;
    conflicts.iter().find(|c| c.get("joint").and_then(Value::as_u64) == Some(id)).map(|c| (id, c))
}

/// A joint just made or changed that doesn't hold says why in Messages, as an error: the joint
/// is kept, but nothing moved (#12867). Between two grounded parts, or a grounded part and the
/// root, it says so, and how to let it place one; any other conflict gives the solver's reason.
fn joint_conflict_status(app: &mut SolveApp, language: solidcraft_ui_text::Locale, v: &Value) {
    use i18n::LocaleNames;

    let Some((id, conflict)) = joint_conflict(v) else { return };
    let doc = &app.session.doc;
    let Some(joint) = doc.assembly.joints.iter().find(|j| j.id == id) else { return };
    let grounded = |o: u64| doc.occurrences.iter().find(|x| x.id == o && x.grounded).map(|x| language.given_name(&x.name));
    let name = language.given_name(&joint.name);
    let (a, b) = (joint.a.occurrence, joint.b.occurrence);
    let msg = match (grounded(a), grounded(b)) {
        (Some(ga), Some(gb)) if a != b => tr!(language, "joint.moves_neither", joint = &name, a = &ga, b = &gb),
        // The root's own bodies never move: a grounded part joined to them is held the same way.
        (Some(g), None) | (None, Some(g)) if a == 0 || b == 0 => tr!(language, "joint.moves_neither_root", joint = &name, occurrence = &g),
        _ => {
            let reason = conflict.get("why").and_then(Value::as_str).unwrap_or_default();
            tr!(language, "joint.does_not_hold", joint = &name, reason = &language.diagnostic(reason))
        }
    };
    app.set_status(msg, true);
}

/// An edit in place command's result, saying when it waits for the end of the agent's turn.
fn with_queued(mut result: Value, queued: bool) -> Value {
    if queued && let Some(o) = result.as_object_mut() {
        o.insert("queued".into(), Value::Bool(true));
    }
    result
}

/// A command's name as people see it (its label), for the status bar.
pub fn command_label(id: &str) -> &str {
    solidcraft_engine::find_command(id).map_or(id, |c| c.label)
}

/// `path` as a whole path. A file named on the command line may be relative to the folder
/// SolidCraft was started in, while the tab's file is also kept for the recent list, the designs
/// reopened at the next start and recovery, which are read from any folder.
fn whole_path(path: &str) -> String {
    let typed = std::path::Path::new(path);
    if cfg!(target_arch = "wasm32") || !typed.is_relative() || path.contains("://") {
        return path.to_string();
    }
    std::path::absolute(typed).ok().and_then(|p| p.into_os_string().into_string().ok()).unwrap_or_else(|| path.to_string())
}

/// Format a file path for user-facing notices and labels.
///
/// Native OS paths are returned unchanged. Browser virtual-filesystem mount
/// prefixes (`/disk/<id>/...`, `/opfs/...`, `/downloads/...`, `/upload/...`)
/// are stripped so internal mount tokens never appear in save or export toasts.
pub fn display_user_path(path: &str) -> &str {
    if let Some(rest) = path.strip_prefix("/disk/")
        && let Some((id, tail)) = rest.split_once('/')
        && !id.is_empty()
        && !tail.is_empty()
        && !tail.starts_with('/')
    {
        return tail;
    }
    for prefix in ["/opfs/", "/downloads/", "/upload/"] {
        if let Some(tail) = path.strip_prefix(prefix)
            && !tail.is_empty()
            && !tail.starts_with('/')
        {
            return tail;
        }
    }
    path
}

/// An engine error with the command's label instead of its id: "Shell: offset must be …".
/// The command label and catalogued engine messages follow the interface language.
/// A panel or layout command's structured error reads as a sentence, not as its JSON (#31020).
pub fn friendly_error(id: &str, e: &str) -> String {
    if let Some(message) = panel_runtime::panel_command_message(id, e) {
        return message;
    }
    let label = solidcraft_ui_text::tr_command(id, command_label(id));
    let msg = e.replace(&format!("invalid parameters for `{id}`: "), "").replace(&format!("{id}: "), "").replace(&format!("`{id}`"), label);
    let msg = i18n::tr_engine_error(&msg);
    let msg = solidcraft_ui_text::tr_label(&msg);
    if msg.starts_with(label) { msg.to_string() } else { format!("{label}: {msg}") }
}

pub fn now_ms() -> f64 {
    use web_time::{SystemTime, UNIX_EPOCH};
    let ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
    #[cfg(test)]
    let ms = test_support::wall_clock_stopped_at().unwrap_or(ms) + test_support::wall_clock_skipped_ms();
    ms
}

/// Tracks which viewports have freshly begun UI passes whose input `logic` has not read yet (#26078).
///
/// `egui::Context::run_logic` runs between painted frames without calling `begin_pass`, leaving
/// the last painted pass's `InputState` (keyboard events, clicks, dropped files) in place. This
/// plugin marks a viewport fresh on `begin_pass`, clears it and drops stale events/dropped files
/// once the pass ends, and lets `SolveApp::logic` read each pass's input at most once.
#[derive(Default)]
struct LogicPassInput {
    stack: Vec<egui::ViewportId>,
    fresh: std::collections::HashSet<egui::ViewportId>,
}

impl egui::Plugin for LogicPassInput {
    fn debug_name(&self) -> &'static str {
        "solidcraft_logic_pass_input"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        self.stack.push(input.viewport_id);
        self.fresh.insert(input.viewport_id);
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        self.fresh.remove(&ui.ctx().viewport_id());
    }

    fn output_hook(&mut self, ctx: &egui::Context, _output: &mut egui::FullOutput) {
        let id = self.stack.pop().unwrap_or_else(|| ctx.viewport_id());
        self.fresh.remove(&id);
        ctx.input_mut_for(id, |i| {
            i.events.clear();
            i.raw.events.clear();
            i.raw.dropped_files.clear();
        });
    }
}

/// Install the pass-input guard on `ctx` before its first pass so logic-only passes between
/// painted frames never replay stale keyboard shortcuts, clicks or file drops (#26078).
pub fn install_logic_input_guard(ctx: &egui::Context) {
    ctx.add_plugin(LogicPassInput::default());
}

fn take_fresh_pass_input(ctx: &egui::Context) -> bool {
    let id = ctx.viewport_id();
    if let Some(fresh) = ctx.with_plugin::<LogicPassInput, _>(|p| p.fresh.remove(&id)) {
        return fresh;
    }
    ctx.add_plugin(LogicPassInput::default());
    true
}

#[cfg(test)]
mod picker_test_support;
#[cfg(test)]
mod test_support;

/// Commands that `SolveApp::start` runs with values it works out itself (a toggle's new state,
/// the selected component or body), or offers a menu of (the selection filter's mode), although
/// their schema requires them. Command search lists
/// them (#9734); `start_special_cases_stay_in_command_search` keeps this list in step with
/// `start`.
const STARTED_WITH_VALUES: &[&str] = &[
    "body.print_face",
    "browser.opacity",
    "browser.show_hidden_at",
    "browser.visibility",
    "component.move_features",
    "component.relink",
    "drawing.sketch.create",
    "joint.limits",
    "joint.reach",
    "occurrence.properties",
    "select.filter",
    "select.mode",
    "sketch.toggle_diameter",
    "sketch.toggle_driven",
    "tab.view.move_to_window",
    "timeline.edit",
    "timeline.move_to_group",
    "timeline.redefine",
    "view.ambient_occlusion",
    "view.angle_readout",
    "view.body_styles",
    "view.layout",
    "view.origin_axes_across_view",
    "view.perspective",
    "view.render_focus",
    "view.scale_bar",
    "view.set_home",
    "view.shots_strip",
    "weld.import_points",
    "weld.part.edit",
    "weld.rename",
];

/// Command id prefixes `SolveApp::start` handles as a group (Settings profiles open Preferences
/// on their page), so command search lists their commands too (#9734).
const STARTED_BY_PREFIX: &[&str] = &["settings.profile."];
