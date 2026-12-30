//! The SolidCraft document: user and model parameters, and a parametric timeline of features
//! (sketches, extrudes, revolves, fillets, primitives, combines…). Evaluating the timeline with
//! the kernel produces the model (bodies and solved sketches). Evaluation is incremental: a
//! feature is recomputed only when it, a parameter it uses, or an earlier feature changed.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod annotations;
pub mod appearance;
pub mod appearance_pack;
mod assembly;
pub mod bend_notes;
mod blend_ends;
pub mod blob;
mod body_transfer;
mod body_transfer_sheet;
pub mod bom;
pub mod bore_start;
mod browser_tree;
pub mod newer_file;
pub mod newer_model;
pub mod pbr_appearance;
pub use body_transfer::carried_between;
pub use body_transfer::valid_transfer_matrix;
pub use body_transfer::validate_body_transfer;
pub mod canvas;
pub mod clash_review;
mod clipboard;
pub use clipboard::ClonePlacements;
pub use clipboard::FaceMap;
pub use clipboard::FrozenFaces;
pub use clipboard::clone_expression;
pub use clipboard::plane_expressions;
pub use clipboard::remap_plane_clone;
pub use clipboard::remap_topology;
pub use clipboard::remap_topology_faces;
pub mod component_color;
mod component_removal;
pub use component_removal::RemovedTree;
mod component_start;
pub mod config;
pub mod construct;
pub mod csv;
mod cut_later;
pub mod design_notes;
mod design_text;
pub mod display_opacity;
pub mod display_quality;
pub mod display_units;
mod document;
pub mod dogbone;
pub mod drafting_profile;
pub mod drawing;
pub mod drawing_view;
mod driven_own;
pub mod end_cap;
pub mod end_plate;
pub mod end_plate_mating;
mod envelope;
mod eval;
pub mod export_curves;
pub mod expr;
pub mod face_anchor;
pub mod face_numbers;
pub mod failure_location;
mod feature_geometry;
mod feature_refs;
mod flush_join;
pub use face_anchor::After;
pub use face_anchor::FaceAnchor;
pub use face_anchor::FaceAttachmentStatus;
pub use face_anchor::feature_face_anchor_bodies;
pub use face_anchor::feature_face_anchor_targets;
pub mod format;
mod format_offsets;
mod former_names;
pub mod forms;
pub mod frame;
pub mod frame_cope;
pub mod frame_corners;
pub mod frame_layout;
mod frame_multi_trim;
mod frame_plate;
mod frame_source;
pub mod gpu_plan;
pub mod gusset;
pub mod hardware_catalog;
mod history_names;
pub mod hole_clearance;
pub mod hole_reference;
pub mod ids;
pub mod import_defects;
mod inline_params;
pub use format_offsets::linked_faces_selection_from_value;
pub use format_offsets::sided_curves_selection_from_value;
pub use format_offsets::text_regions_selection_from_value;
pub use format_offsets::whole_profile_selection_from_value;
pub use frame_source::FrameSource;
pub use frame_source::{fill_frame_after_edit, fill_frame_after_move, fill_tools, frame_source};
pub use inline_params::Defined;
pub mod joint_plate;
pub mod joints;
pub mod json_budget;
pub mod json_layout;
pub mod kernel_stamp;
pub mod library_origin;
mod lineage;
pub mod lost_edge;
pub mod markup_image;
pub mod measured_face;
mod merged_side_names;
mod mesh_reconstruct;
pub mod metadata;
pub mod midsurface;
pub mod model_ref;
pub use metadata::Metadata;
pub mod motion;
pub mod notes;
pub use notes::Note;
pub mod bump_note;
mod name_lookup;
mod names;
pub mod naming;
pub mod occurrence_mirror;
mod occurrence_tree;
pub mod old_cap_names;
mod params;
pub mod parting_draft;
mod pattern_pieces;
pub use pattern_pieces::{PatternPieces, names_follow_copies, pattern_pieces, pattern_with_names_followed};
pub mod persistent_name;
pub mod physical_material;
mod pick_distances;
mod piece_names;
pub mod plugin_data;
pub mod point_cloud;
mod point_cloud_complex;
pub mod point_cloud_distribution;
mod point_expr;
mod points;
mod profile_places;
mod profile_refs;
pub mod progress;
mod refused_faces;
pub mod round_names;
pub use round_names::RenamedFaces;
pub mod routes;
pub mod unread_body;
pub mod worker_scope;
pub use thread_forms::ScrewThread;
pub use thread_forms::read_thread;
pub use thread_forms::series_sizes;
pub use thread_forms::tapped_thread;
pub use thread_forms::thread_series;
mod walk;
pub use profile_refs::MAX_SIDED_PROFILES;
pub use profile_refs::WHOLE_PROFILE_TOO_MANY_CURVES;
pub use profile_refs::crossing_loop_notes;
pub use profile_refs::profile_fallback_notes;
pub use profile_refs::profile_selection_indices;
pub use profile_refs::profile_selection_indices_lenient;
pub use profile_refs::{capture_patch_loops, patch_loop_mostly_new, patch_loops};
pub use profile_refs::{capture_profile_selection, keep_outlines_beside, picked_holes, picked_sides};
pub use profile_refs::{default_profile_selection, material_profiles};
pub use saved_radii::SavedRadii;
pub mod plastic;
mod plugin_screen;
pub use plugin_screen::PluginScreen;
mod print_face;
pub use print_face::PrintFace;
pub mod project;
mod project3d;
pub mod render_aging;
pub mod render_coat;
pub mod render_job;
pub mod render_optics;
pub mod render_resources;
pub mod render_settings;
pub mod render_surface;
pub mod render_texture_resources;
pub mod saved_net_corners;
pub mod saved_pieces;
pub mod saved_radii;
pub mod saved_sections;
mod scx_values;
pub mod tied_pieces;
pub use saved_sections::{SavedSection, SavedSectionPlane};
pub mod shaft_spline;
pub mod sheet;
mod sheet_bend_hold;
mod sheet_hardware;
pub mod sheet_library;
mod sheet_plain_threads;
mod sheet_surface;
mod sheet_surface_bead;
mod sheet_surface_clear;
mod sheet_surface_convert;
mod sheet_surface_cuts;
mod sheet_surface_features;
mod sheet_surface_fold;
mod sheet_surface_jog;
mod sheet_surface_junction;
mod sheet_surface_perforation;
mod sheet_surface_profile;
mod sheet_surface_shadow;
mod sheet_surface_sides;
mod sheet_surface_split;
mod sheet_surface_tab;
mod sheet_surface_through;
mod shell_outward;
mod size_places;
pub mod sketch_equation;
pub mod sketch_pmi;
pub use sheet_bend_hold::BendHold;
pub use sheet_plain_threads::plain_threaded_holes;
pub use sheet_surface_bead::MAX_BEADS;
pub use sheet_surface_bead::SurfaceBead;
pub use sheet_surface_convert::ConvertRule;
pub use sheet_surface_convert::RollEdge;
pub use sheet_surface_convert::RollInfo;
pub use sheet_surface_convert::RollLine;
pub use sheet_surface_convert::SheetFaces;
pub use sheet_surface_convert::SheetMeasure;
pub use sheet_surface_convert::SurfaceBendLine;
pub use sheet_surface_convert::SurfaceConversion;
pub use sheet_surface_convert::SurfaceSheet;
pub use sheet_surface_convert::convert_surfaces;
pub use sheet_surface_convert::measure_sheet_body;
pub use sheet_surface_convert::measure_sheet_to_recognize;
pub use sheet_surface_convert::recognized_gap;
pub use sheet_surface_cuts::Countersink;
pub use sheet_surface_cuts::Loose;
pub use sheet_surface_cuts::Recess;
pub use sheet_surface_features::{CornerJoinKind, CornerJoinParams, SheetEdgeName};
pub use sheet_surface_features::{HEM_STOPS_AT_BEND, OUTSIDE_BEND_OPEN};
pub use sheet_surface_profile::PROFILE_OFF_PLANE;
pub use sheet_surface_through::RUNS_THROUGH;
pub use surface_sheets::SurfaceSheets;
pub mod stitch_text;
mod surface_sheets;
mod symmetric_thicken_skin_names;
mod tangent_draft;
pub mod text_params;
pub mod thread_forms;
pub mod tolerance;
pub mod tspline_surface;
pub mod weld_beads;
pub mod weld_copy;
pub mod weld_follow;
// The weld builders live in solidcraft-feature-weld; doc keeps the paths they always had.
pub use solidcraft_feature_weld::{
    weld, weld_build, weld_contact, weld_edge, weld_fillet, weld_fillet_apart, weld_flare, weld_float, weld_fusion, weld_groove, weld_groove_bent,
    weld_groove_revolved, weld_joints, weld_passes, weld_plug, weld_process, weld_projection, weld_seam, weld_spot, weld_stake, weld_stud,
    weld_surfacing, weld_symbol_place, weld_tab_slot, weld_tack, weld_tolerance, weld_touch,
};
pub mod weld_import;
pub mod weld_import_place;
pub mod weld_path;

pub use assembly::BomType;
pub use assembly::ExpressedAt;
pub use assembly::ExpressedMove;
pub use assembly::ExpressedShift;
pub use assembly::IDENTITY;
pub use assembly::MAX_EXPRESSED_MOVES;
pub use assembly::MAX_OCCURRENCES;
pub use assembly::MAX_PLACEMENT_DEPTH;
pub use assembly::MAX_PLACEMENTS;
pub use assembly::Mat;
pub use assembly::MoveSpace;
pub use assembly::Occurrence;
pub use assembly::OccurrenceBatch;
pub use assembly::SharedMat;
pub use assembly::WorldNameIndex;
pub use assembly::WorldNames;
pub use assembly::apply_point;
pub use assembly::apply_vector;
pub use assembly::capture_sketch_plane_placement;
pub use assembly::eval_captured_joint;
pub use assembly::exact_placement;
pub use assembly::is_composed_placement;
pub use assembly::is_direction;
pub use assembly::is_identity;
pub use assembly::is_placement;
pub use assembly::map_dir_expr;
pub use assembly::map_plane;
pub use assembly::map_plane_ref;
pub use assembly::map_point_expr;
pub use assembly::map_vector_expr;
pub use assembly::mat_inverse;
pub use assembly::mat_mul;
pub use assembly::mat_volume_scale;
pub use assembly::reframe_plane_placements;
pub use assembly::rigid;
pub use assembly::{ROTATION_TOLERANCE, check_box_turn, is_turn, nearest_rotation, normalise_box_turn, rotation_deviation};
pub use blend_ends::{BlendEnd, BlendEndAt, blend_ends_mut, blend_ends_of};
pub use document::*;
pub use eval::EdgeMeasure;
pub use eval::EdgeRef;
pub use eval::EvalCache;
pub use eval::ExtrudeEnds;
pub use eval::FailureCause;
pub use eval::FeatureChecksProgress;
pub use eval::FeatureResult;
pub use eval::GrownFaces;
pub use eval::HeldSampled;
pub use eval::KeptResults;
pub use eval::KeptSeparate;
pub use eval::MAX_ABANDONED;
pub use eval::MAX_PATTERN_INSTANCES;
pub use eval::MissingBody;
pub use eval::Model;
pub use eval::ModelBody;
pub use eval::ModelState;
pub use eval::ObjectEnd;
pub use eval::PatternBodyLayout;
pub use eval::PatternRow;
pub use eval::PatternRowValues;
pub use eval::PendingChecks;
pub use eval::PlacedBodies;
pub use eval::PreparedMeshImport;
pub use eval::RevolveExtent;
pub use eval::SAMPLED_BUDGET;
pub use eval::SAMPLED_LATE_LIMIT;
pub use eval::SampledWithin;
pub use eval::SketchCopy;
pub use eval::SolvedSketch;
pub use eval::THREAD_CLEARANCE_COSMETIC;
pub use eval::THREAD_CLEARANCE_NEGATIVE;
pub use eval::THREAD_CLEARANCE_TAPER;
pub use eval::THREAD_OFFSET_NEGATIVE;
pub use eval::THREAD_OFFSET_WITH_TIP;
pub use eval::ThreadInfo;
pub use eval::UsedPart;
pub use eval::abandoned_sampled_displays;
pub use eval::align_motion;
pub use eval::blend_edge_by_name;
pub use eval::blend_target;
pub use eval::bodies_centre;
pub use eval::body_frame_in;
pub use eval::boundary_notice;
pub use eval::cable_path_seg;
pub use eval::cell_grid::MAX_CUT_CELLS;
pub use eval::cell_grid::SLOW_CUT_CELLS;
pub use eval::cell_grid::cell_profile;
pub use eval::circular_pattern_places;
pub use eval::combine_used_parts;
pub use eval::curve_pick_error;
pub use eval::deleted_face_at_point;
pub use eval::disambiguated_body_name_base;
pub use eval::draft_corner_options;
pub use eval::edge_names_for;
pub use eval::edge_path_names;
pub use eval::edge_path_points;
pub use eval::edge_refs;
pub use eval::emboss_apart;
pub use eval::emboss_box;
pub use eval::emboss_middle;
pub use eval::emboss_placement;
pub use eval::extend_picks_now;
pub use eval::face_point_names;
pub use eval::face_point_state;
pub use eval::feature_pattern_matrices;
pub use eval::followed_setbacks;
pub use eval::followed_turn_point;
pub use eval::from_slope_height;
pub use eval::hold_sampled_display_for_tests;
pub use eval::hole_direction_at;
pub use eval::hole_on_surface;
pub use eval::hole_start;
pub use eval::import_body_names;
pub use eval::join_pieces_added;
pub use eval::keep_one_sided_direction;
pub use eval::keep_ruled_side;
pub use eval::living_hinge::HingeReport;
pub use eval::living_hinge::MAX_CUT_SLOTS;
pub use eval::living_hinge::SLOW_CUT_SLOTS;
pub use eval::loft_shape::{
    LoftHandleAt, LoftHandleConnector, LoftHandleEnd, LoftHandleLabel, LoftHandlePoint, LoftHandleSection, LoftHandles, loft_handles,
};
pub use eval::lost_blend_picks;
pub use eval::map_wire;
pub use eval::mesh_content_digest;
pub use eval::missing_copied_bodies;
pub use eval::object_height;
pub use eval::offset_face_names_one_piece;
pub use eval::on_a_face_exactly;
pub use eval::pattern_instance_markers;
pub use eval::pattern_matrices;
pub use eval::pattern_row;
pub use eval::pattern_row_shown;
pub use eval::reconcile_component_patterns;
pub use eval::refined_symmetric_uses_half_walls;
pub use eval::resent_edge_path_names;
pub use eval::resolve_sketch_pattern_rows;
pub use eval::revolve_axis_profiles;
pub use eval::revolve_extent;
pub use eval::revolve_extent_for_handle;
pub use eval::revolve_extent_with_convention;
pub use eval::revolve_to_plane_point;
pub use eval::same_extrude_from_face;
pub use eval::saved_edge_path_names;
pub use eval::second_side;
pub use eval::select_profiles;
pub use eval::shaft_radius_at;
pub use eval::sketch_hole_direction;
pub use eval::sketch_line_plane;
pub use eval::spline_start_at;
pub use eval::state_in_frame;
pub use eval::state_in_frame_at;
pub use eval::suggested_thread;
pub use eval::suggested_thread_in;
pub use eval::swept_cable_body;
pub use eval::tab_slot::TabSlotJoint;
pub use eval::tab_slot::TabSlotLeftOut;
pub use eval::tab_slot::TabSlotReport;
pub use eval::tab_slot::offset_plate_text as tab_slot_offset_plate_text;
pub use eval::tangent_face_chain;
pub use eval::thin_wall_paths;
pub use eval::through_all_distance;
pub use eval::through_all_kept_distance;
pub use eval::through_all_side;
pub use eval::to_end_is_flat;
pub use eval::to_object_body;
pub use eval::trusted_edge_name;
pub use eval::turned_profile_frame;
pub use eval::with_placed_copies;
pub use eval::world_axis_in_plane;
pub use eval::world_body_paths;
pub use eval::world_state;
pub use eval::world_state_as_designed;
pub use eval::world_state_moved_reusing;
pub use eval::world_state_reusing;
pub use eval::{BlendPick, blend_picks};
pub use eval::{HOLE_ALLOWANCE_MODELLED, HoleDrilled, hole_bolt_follows, hole_recess_text};
pub use eval::{KeptEvaluation, STEP_EVALUATION_BYTES, StepEvaluationLedger, UpgradeEvaluation, features_built_here, step_evaluation_bytes};
pub use eval::{LooseLettersText, loose_letters_parts};
pub use eval::{NoRoom, no_room_for_tests};
pub use eval::{ReadBody, SavedModel, UnreadName};
#[doc(hidden)]
pub use eval::{SpoiledImports, with_spoiled_imports};
#[doc(hidden)]
pub use eval::{cable_part_frame_salt, edge_flange_cut_salt, mirror_torus_salt, refold_cut_salt};
pub use eval::{feature_operation, keeps_removed_material, names_pieces_by_size, records_kept_piece};
pub use eval::{installation_now, part_frame, solved_shape};
pub use eval::{late_sampled_changed, late_sampled_running};
pub use eval::{patch_names_kept, surface_edge_names};
pub use eval::{pattern_marker_info, pattern_marker_info_within};
pub use eval::{pattern_member_catalogue, pattern_member_catalogue_at};
pub use eval::{sheet_walls, sheet_walls_in_use};
pub use expr::Expr;
pub use feature_geometry::restored_thread_pick;
pub use former_names::keeping_references;
pub use lineage::SplitBody;
pub use name_lookup::pick_reach;
pub use names::BodyName;
pub use names::FeatureId;
pub use names::FeatureName;
pub use names::SketchId;
pub use names::copy_name;
pub use params::DrivenParam;
pub use params::ParamRow;
pub use params::ParamUser;
pub use params::UserParameterGroup;
pub use params::UserParameterGroups;
pub use params::cycles;
pub use params::name_words_match;
pub use pick_distances::SavedInputs;
pub use pick_distances::SavedWith;
pub use pick_distances::in_file;
pub use pick_distances::settle_recorded;
pub use pick_distances::sheet_of_places;
pub use pick_distances::sheet_of_places_gone;
pub use points::Dir;
pub use points::FacePick;
pub use points::Position;
pub use points::plain;
pub use profile_places::RegionsToCheck;
pub use shaft_spline::SplineCorner;
pub use shaft_spline::SplineForm;
pub use shaft_spline::SplineMade;
pub use shaft_spline::SplineMake;
pub use shaft_spline::SplineMaster;
pub use shaft_spline::SplineNumbers;
pub use shaft_spline::SplinePlan;
pub use shaft_spline::SplineRefusal;
pub use shell_outward::{over_opening_notice, thin_wall_notice};
pub use size_places::SizePlace;
pub use size_places::SizePlaces;
pub use size_places::places_problem;
pub use solidcraft_feature_sheet_metal as develop;
pub use solidcraft_kernel as kernel;
pub use solidcraft_sketch as sketch;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DocError {
    #[error("expression: {0}")]
    Expr(String),
    #[error("{0}")]
    Invalid(String),
    /// What the feature reads from upstream is no longer there after an upstream edit: a sketch
    /// with no closed profile, a saved curve loop that no profile is bounded by now (or several
    /// are), no profile left to take, none of its saved edges left, the frame member, body or
    /// mirrored occurrence it was placed on no longer there. Said in its words, as
    /// [`DocError::Invalid`] is; typed so the cause is read from the kind, not the words
    /// (behaviour decision 100, [`DocError::lost_its_inputs`]).
    #[error("{0}")]
    InputsGone(String),
    #[error("the {axis} axis does not lie in the sketch plane")]
    WorldRevolveAxisOutsideSketchPlane { axis: &'static str },
    #[error("unknown {0}")]
    Unknown(String),
    #[error(transparent)]
    Sketch(#[from] solidcraft_sketch::SketchError),
    #[error(transparent)]
    Kernel(#[from] solidcraft_kernel::KernelError),
    /// A stored reference (a face or edge name, a piece of a split face) no longer finds exactly
    /// what it named: the feature using it fails, and the user picks it again. `feature` is
    /// empty until the evaluation of the feature fills it in ([`DocError::in_feature`]).
    /// `lost` describes what is gone by the features it came from, where the reference's own name
    /// would tell the user nothing.
    #[error("{}", reselect_message(feature, reference, lost.as_deref()))]
    Reselect { feature: String, reference: String, lost: Option<String> },
    /// An id or index read from a body's record or a sheet's own lists names no entry there:
    /// `what` (say "face") number `index`, where the list holds `count`. The data naming it is
    /// stale or corrupt; the operation fails instead of reading past the list.
    #[error("{what} {index} doesn't exist (there are {count}): the data naming it is stale or corrupt")]
    Missing { what: &'static str, index: usize, count: usize },
    /// A sketch's projections whose face or edge, kept by its persistent name, finds nothing any
    /// more: the sketch fails, naming them as the user sees them. `feature` as for `Reselect`.
    #[error("{}", lost_projections_message(feature, links))]
    LostProjections { feature: String, links: Vec<LostProjection> },
    /// A loft connector's point on a section names a curve or an edge the section no longer has
    /// (deleted, or no longer part of the section): the loft fails rather than drop the
    /// connector, and the user moves or removes it (#16528). `connector` and `section` count from
    /// 0; `what` is the curve or edge, as the user sees it.
    #[error("loft connector {} has no point on section {}: {what} is not on the section any more; move the connector or remove it", .connector + 1, .section + 1)]
    LoftConnectorLost { connector: usize, section: usize, what: String },
    /// Another error with where it is (decision 86, [`DocError::at`]), in the same words: the
    /// place travels with the error to the feature's result.
    #[error("{}", .0.0)]
    Located(Box<(DocError, kernel::FailureLocation)>),
    /// A feature refused some faces of its body: `message` says why in words, as the feature's
    /// error always reads; `faces` lists them, grouped by why, for a dialog to list and light;
    /// `code`, the failure code of the kernel call that refused them, where one did.
    #[error("{message}")]
    RefusedFaces { message: String, faces: Box<RefusedFaces>, code: Option<Box<solidcraft_kernel::ErrorCode>> },
}

/// Faces a feature refused ([`DocError::RefusedFaces`]), as faces of the body before the feature.
#[derive(Debug, Clone, PartialEq)]
pub struct RefusedFaces {
    /// The body the faces are on.
    pub body: String,
    /// What the feature was asked to do, for the short line a dialog shows above the list
    /// ("Can't draft one face at 20°."); the error's own words stay its message.
    pub head: RefusedHead,
    pub groups: Vec<RefusedGroup>,
}

/// What a feature that refused faces was asked to do ([`RefusedFaces`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum RefusedHead {
    /// Both sides refused faces at different angles (degrees). Positive groups come first.
    Parting { positive_groups: usize, positive: f64, negative: f64 },
    /// Draft faces by `degrees`.
    Draft { degrees: f64 },
    /// Draft the walls by `degrees` with Enlarge (Parting Draft).
    Enlarge { degrees: f64 },
    /// Keep the faces undrafted (Parting Draft: every face listed was picked in Keep undrafted
    /// and can't stay as drawn).
    Keep,
}

/// The faces refused for one reason ([`RefusedFaces`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RefusedGroup {
    /// Why: a dialog says it, and what to do, in its own words.
    pub why: RefusedWhy,
    pub faces: Vec<RefusedFace>,
    /// The features the refusing feature could be moved before in the History, so that these
    /// faces come after it (Parting Draft: the later features that made them); empty where
    /// moving it isn't the advice.
    pub move_before: Vec<String>,
    /// The features whose corners these faces round and that can draw them square instead, to
    /// round them after the refusing feature (Parting Draft: the body's own feature or a join,
    /// for corner rounds that aren't full rounds); empty where that isn't the advice.
    pub draw_square: Vec<String>,
    /// Where some of these faces can't be helped yet (Parting Draft: full rounds of the body's
    /// own feature or a join, which must get smaller to follow the drafted walls): the features
    /// that made them, empty when none is known; `None` where every face has advice.
    pub cannot_follow: Option<Vec<String>>,
}

/// Why faces were refused ([`RefusedGroup`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusedWhy {
    /// The face closes to nothing between the faces beside it as they move.
    Closes,
    /// An edge of the face closes to nothing as the faces move.
    EdgeVanishes,
    /// The moved faces' outlines cross.
    LoopsCross,
    /// A gap in the moved faces' outlines can't be bridged.
    LoopGap,
    /// The body built fails the kernel's check.
    FailsCheck,
    /// The body built isn't one solid.
    NotManifold,
    /// The kernel refused the face for a reason it doesn't name.
    Other,
    /// Part of the face has negative draft: it leans back toward the parting plane (an undercut).
    Undercut,
    /// Kept undrafted, but tangent to a drafted wall: it can't stay as drawn.
    KeptTangent,
    /// A hole or inside round whose axis runs across the pull.
    HoleAcross,
    /// Already leans away from the parting plane, but by less than the angle.
    DraftedLess,
    /// A wall almost square to the pull, but not exactly.
    NearlySquare,
    /// A freeform face (a spline: a loft's, a sweep's or a Form's side) with less than the angle
    /// somewhere: Parting Draft tilts only planes, cylinders and cones.
    FreeformLess,
    /// A round with less than the angle somewhere that can't follow the drafted walls.
    TooLittle,
    /// Its draft can't be checked (a surface the kernel can't bound).
    Unproved,
    /// Enlarged walls would run into each other: the face whose moved outline crossed, one
    /// involved (the kernel doesn't name the other).
    GrowsInto,
    /// As [`RefusedWhy::GrowsInto`], where that face is a floor (a top or a bottom) the
    /// features that would grow into each other stand on.
    GrowsIntoOnFloor,
    /// As [`RefusedWhy::GrowsInto`], where the kernel names no face of the body: the group lists
    /// none.
    GrowsIntoUnlisted,
}

/// What kind of face a refused face is ([`RefusedFace`]), in the words a dialog lists it by:
/// from its surface and how it lies against the pull, as the kernel reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefusedKind {
    /// A plane along the pull.
    Wall,
    /// A plane at a slant to the pull (one already tilted).
    TaperedWall,
    /// A plane across the pull, or a surface with no analytic form.
    Face,
    /// A cylinder across the pull with the material outside it: a hole or an inside round.
    HoleWall,
    /// A cylinder or cone along the pull: a hole's wall or a boss's (the kernel doesn't say
    /// which side its material is on yet).
    RoundWall,
    /// A fillet or edge round, a torus, or any other cylinder.
    Round,
    /// A sphere: where three rounds meet.
    CornerRound,
}

/// One refused face ([`RefusedGroup`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RefusedFace {
    /// The face, in the body's face order.
    pub face: usize,
    /// Its name in the design (`F15:side`), for hover text and copied details.
    pub name: String,
    /// The feature that made it, when the design has it.
    pub feature: Option<String>,
    /// What kind of face it is.
    pub kind: RefusedKind,
}

/// A projection of a sketch whose named face or edge is gone ([`DocError::LostProjections`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LostProjection {
    pub link: String,
    /// What it projects: `projected face of Tray`.
    pub what: String,
    /// The ids of the sketch curves it gives.
    pub curves: Vec<String>,
    /// The ids of its points, named when it gives no curve.
    pub points: Vec<String>,
    /// The persistent name that finds nothing, never shown.
    pub name: String,
    /// The names of the features in the design that made the lost face, edge or vertex, as
    /// `name` gives them, each once: where to look for the edit that lost it (#5048).
    pub from: Vec<String>,
}

impl LostProjection {
    /// `projected face of Tray (curve l1; made by Extrude1, Fillet2)`.
    pub fn label(&self) -> String {
        const SHOWN: usize = 4;
        let (ids, one, several) = if self.curves.is_empty() { (&self.points, "point", "points") } else { (&self.curves, "curve", "curves") };
        let listed = ids.iter().take(SHOWN).map(String::as_str).collect::<Vec<_>>().join(", ");
        let entities = match ids.len() {
            0 => None,
            1 => Some(format!("{one} {listed}")),
            n if n > SHOWN => Some(format!("{several} {listed}, …")),
            _ => Some(format!("{several} {listed}")),
        };
        let from = (!self.from.is_empty()).then(|| format!("made by {}", self.from.join(", ")));
        match (entities, from) {
            (Some(e), Some(f)) => format!("{} ({e}; {f})", self.what),
            (Some(x), None) | (None, Some(x)) => format!("{} ({x})", self.what),
            (None, None) => self.what.clone(),
        }
    }

    /// `projected face of Tray (curve l1) is lost; delete the projection or project it again`.
    pub fn warning(&self) -> String {
        format!("{}{LOST_ONE}", self.label())
    }
}

impl DocError {
    /// A feature's `reference` that no longer finds what it named ([`DocError::Reselect`]), for
    /// the feature being evaluated.
    pub fn reselect(reference: impl Into<String>) -> Self {
        DocError::Reselect { feature: String::new(), reference: reference.into(), lost: None }
    }

    /// [`DocError::reselect`], also saying what was lost ([`reselect_lost`] reads it back).
    pub fn reselect_described(reference: impl Into<String>, lost: impl Into<String>) -> Self {
        DocError::Reselect { feature: String::new(), reference: reference.into(), lost: Some(lost.into()) }
    }

    /// This error with where it is (decision 86): the place of `at`, in the same words, what an
    /// earlier place it carries names first. A kernel error carries it in its own value.
    #[must_use]
    pub fn at(self, at: impl Into<kernel::FailureLocation>) -> Self {
        let at = at.into();
        match self {
            e if at.is_empty() => e,
            DocError::Kernel(e) => DocError::Kernel(e.at(at)),
            DocError::Located(l) => {
                let (e, was) = *l;
                DocError::Located(Box::new((e, was.or(at))))
            }
            e => DocError::Located(Box::new((e, at))),
        }
    }

    /// Where this error is, when it names a place ([`DocError::at`], a kernel error's own).
    #[must_use]
    pub fn location(&self) -> Option<kernel::FailureLocation> {
        match self {
            DocError::Located(l) => Some(match l.0.location() {
                Some(inner) => l.1.clone().or(inner),
                None => l.1.clone(),
            }),
            DocError::Kernel(e) => e.location(),
            _ => None,
        }
    }

    /// The error itself, a kernel error's too, without the place it carries, and that place.
    #[must_use]
    pub fn into_parts(self) -> (DocError, Option<kernel::FailureLocation>) {
        let at = self.location();
        let e = match self {
            DocError::Located(l) => l.0.into_parts().0,
            DocError::Kernel(k) => DocError::Kernel(k.into_parts().0),
            e => e,
        };
        (e, at)
    }

    /// The error made by `f` from this one without its place, keeping the place.
    #[must_use]
    pub fn map_peeled(self, f: impl FnOnce(DocError) -> DocError) -> DocError {
        match self.into_parts() {
            (e, Some(at)) => f(e).at(at),
            (e, None) => f(e),
        }
    }

    /// The error itself, without the place it carries: what a caller reads its kind from.
    #[must_use]
    pub fn peeled(&self) -> &DocError {
        match self {
            DocError::Located(l) => l.0.peeled(),
            e => e,
        }
    }

    /// Whether this error says an upstream edit took the feature's inputs away, rather than its
    /// own build failing (behaviour decision 100): a pick on a face of a feature that failed this
    /// way keeps main's "reselect it" and is listed to drop (#26245); one whose maker failed in
    /// its own build is told the maker failed. Read from the kind, never the words.
    #[must_use]
    pub fn lost_its_inputs(&self) -> bool {
        match self.peeled() {
            // A stored face or edge name no longer finds what it named: the upstream geometry it
            // was picked on was edited away.
            DocError::Reselect { .. } => true,
            // A sketch's projected references whose source edges or faces are gone upstream.
            DocError::LostProjections { .. } => true,
            // A feature, body, sketch, point or reference it names is no longer in the design.
            DocError::Unknown(_) => true,
            // Its profile, edges or placing member are gone: no closed profile (its curves were
            // deleted or opened), the saved curves bound no profile (or several), no profile or
            // edge left to take, the member, body or occurrence it sat on removed.
            DocError::InputsGone(_) => true,
            // Everything else is the feature's own build failing with its inputs present: the
            // kernel's refusal or failure, a value out of range, an expression, a stale record.
            _ => false,
        }
    }

    /// This error in other words, `words` given the error, keeping what its kind says of the
    /// cause (behaviour decision 100): one that says an upstream edit took the feature's inputs
    /// away ([`DocError::lost_its_inputs`]) stays an input loss, [`DocError::InputsGone`]; any
    /// other is [`DocError::Invalid`]. For a caller that names where an error came from ("the
    /// capped end face: …"): a prefix must not turn a lost pick into the feature's own failure.
    #[must_use]
    pub fn reworded(self, words: impl FnOnce(&DocError) -> String) -> DocError {
        let text = words(&self);
        if self.lost_its_inputs() { DocError::InputsGone(text) } else { DocError::Invalid(text) }
    }

    /// This error, raised while feature `feature` was evaluated: a [`DocError::Reselect`] or
    /// [`DocError::LostProjections`] names it.
    pub fn in_feature(self, feature: &str) -> Self {
        match self {
            DocError::Located(l) => {
                let (e, at) = *l;
                DocError::Located(Box::new((e.in_feature(feature), at)))
            }
            DocError::Reselect { feature: f, reference, lost } if f.is_empty() => DocError::Reselect { feature: feature.into(), reference, lost },
            DocError::LostProjections { feature: f, links } if f.is_empty() => DocError::LostProjections { feature: feature.into(), links },
            other => other,
        }
    }
}

/// How the edge a round or chamfer beside a patch asks for is named in an upgraded design, before the
/// patches' names and a `)` (`format/v99/patch-3d-loop-arc-names.rs`).
pub(crate) const LOST_CHAIN: &str = "lost-tangent-chain(";

/// What a feature that lost a reference says ([`DocError::Reselect`]): the name without the marks
/// that the file keeps on it ([`naming::Marked`]), with what is gone where that is known, and the
/// way to pick it again where the feature has none of the usual ones.
fn reselect_message(feature: &str, reference: &str, lost: Option<&str>) -> String {
    let feature = if feature.is_empty() { "this feature" } else { feature };
    let reference = naming::plain_name(reference);
    if let Some(patches) = reference.split_once(LOST_CHAIN).and_then(|(_, rest)| rest.strip_suffix(')')) {
        return format!(
            "{feature}: it was saved with a side of `{patches}` and with other edges it followed round their outlines, and can't keep both; edit it and select the rest of those outlines"
        );
    }
    let lost = lost.map(|lost| format!("{RESELECT_LOST}{lost}{RESELECT_LOST_END}")).unwrap_or_default();
    format!("{feature}: the reference `{reference}{RESELECT_END}{lost}{}", reselect_tip(reference))
}

const RESELECT_END: &str = "` no longer exists as it was picked; reselect it";
const RESELECT_LOST: &str = " (lost: ";
const RESELECT_LOST_END: &str = ")";

/// How a [`DocError::Reselect`] message ends, where the feature has a way of its own to pick the
/// reference again.
fn reselect_tip(reference: &str) -> String {
    tspline_surface::LostTip::of(reference).map_or_else(String::new, |tip| format!(". Tip: {}", tip.text()))
}

/// A [`DocError::Reselect`] message read back: the feature, the reference, and the description of
/// what is gone where it has one. The tip may be missing: a design saved before there was one keeps
/// its message as it was.
fn read_reselect(text: &str) -> Option<(&str, &str, Option<&str>)> {
    let (feature, rest) = text.split_once(": the reference `")?;
    // The reference can be a name the user typed, so it ends where the sentence goes on.
    let (reference, rest) = rest.split_once(RESELECT_END)?;
    let rest = rest.strip_suffix(reselect_tip(reference).as_str()).unwrap_or(rest);
    if rest.is_empty() {
        return Some((feature, reference, None));
    }
    let lost = rest.strip_prefix(RESELECT_LOST)?.strip_suffix(RESELECT_LOST_END)?;
    Some((feature, reference, Some(lost)))
}

/// The feature and the reference of a [`DocError::Reselect`] message, read back from its text
/// (a feature's error is kept as text): `None` for any other message. The tip may be missing: a
/// design saved before there was one keeps its message as it was.
pub fn reselect_parts(text: &str) -> Option<(&str, &str)> {
    read_reselect(text).map(|(feature, reference, _)| (feature, reference))
}

/// The description of what is gone in a [`DocError::Reselect`] message, where it has one.
pub fn reselect_lost(text: &str) -> Option<&str> {
    read_reselect(text)?.2
}

/// The words of a feature whose pick (`reference`) names a face that the feature `maker` makes,
/// where `maker` failed in the same evaluation (behaviour decision 100): the pick is the user's
/// and is kept; it cannot be found until `maker` builds, and picking again would not help, so
/// this is said instead of [`DocError::Reselect`]'s "reselect it".
#[must_use]
pub fn maker_failed_message(feature: &str, reference: &str, maker: &str) -> String {
    let feature = if feature.is_empty() { "this feature" } else { feature };
    let reference = naming::plain_name(reference);
    format!(
        "{feature}: the reference `{reference}` is on a face `{maker}` makes, and `{maker}` failed; the pick is kept and is found again once `{maker}` builds"
    )
}

/// The feature, the reference and the failed feature of a [`maker_failed_message`], read back from
/// its text: `None` for any other message.
pub fn maker_failed_parts(text: &str) -> Option<(&str, &str, &str)> {
    let (feature, rest) = text.split_once(": the reference `")?;
    let (reference, rest) = rest.rsplit_once("` is on a face `")?;
    let (maker, rest) = rest.split_once("` makes, and `")?;
    let rest = rest.strip_prefix(maker)?.strip_prefix("` failed; the pick is kept and is found again once `")?;
    (rest.strip_prefix(maker)? == "` builds").then_some((feature, reference, maker))
}

const UNREADABLE: &str =
    " can't be read by this version of SolidCraft. The data is kept in the file, and the build that saved it can still open it. Details: ";

/// The words of an import that brings in none of its bodies because this build cannot read the
/// records the design keeps them as (behaviour decision 112): `bodies` as the user names them,
/// `detail` the reader's own reason.
#[must_use]
pub fn unreadable_bodies_message(bodies: &[&str], detail: &str) -> String {
    let bodies = bodies.iter().map(|b| format!("`{b}`")).collect::<Vec<_>>().join(", ");
    format!("{bodies}{UNREADABLE}{detail}")
}

/// The bodies (each in backticks, as written) and the reason of an [`unreadable_bodies_message`],
/// read back from its text: `None` for any other message.
pub fn unreadable_bodies_parts(text: &str) -> Option<(&str, &str)> {
    text.split_once(UNREADABLE).filter(|(bodies, _)| bodies.starts_with('`') && bodies.ends_with('`'))
}

const LOST_ONE: &str = " is lost; delete the projection or project it again";
const LOST_SEVERAL: &str = " projected references are lost: ";
const LOST_MORE: &str = " and ";
const LOST_SEVERAL_END: &str = "; delete each projection or project it again";
/// The projections a lost-projections message lists by name; the rest are counted.
const LOST_LISTED: usize = 3;

/// The text holds a lost-projections message ([`DocError::LostProjections`]) wherever it sits in
/// it: a feature's error in a reply, a list of the features that fail.
pub fn mentions_lost_projection(text: &str) -> bool {
    text.contains(LOST_ONE) || text.contains(LOST_SEVERAL_END)
}

/// What a sketch whose projections are lost says ([`DocError::LostProjections`]).
fn lost_projections_message(feature: &str, links: &[LostProjection]) -> String {
    let feature = if feature.is_empty() { "this sketch" } else { feature };
    match links {
        [one] => format!("{feature}: {}", one.warning()),
        _ => {
            let listed = links.iter().take(LOST_LISTED).map(LostProjection::label).collect::<Vec<_>>().join(", ");
            let more = match links.len().saturating_sub(LOST_LISTED) {
                0 => String::new(),
                n => format!("{LOST_MORE}{n} more"),
            };
            format!("{feature}: {}{LOST_SEVERAL}{listed}{more}{LOST_SEVERAL_END}", links.len())
        }
    }
}

/// A [`DocError::LostProjections`] message read back ([`lost_projection_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LostProjectionsText<'a> {
    /// What comes before the projections: the sketch's name, after whatever a downstream feature
    /// put in front of it (`sketch `Outline` failed: Outline`).
    pub feature: &'a str,
    pub count: usize,
    /// The projections it names.
    pub listed: &'a str,
    /// How many more it only counts.
    pub more: usize,
}

/// A [`DocError::LostProjections`] message read back from its text, found by its own wording, so
/// a sketch name holding ": " or the words of a projection's kind, and a feature failing because
/// of that sketch, still read back (a body name holding them as well does not). `None` for any
/// other message.
pub fn lost_projection_parts(text: &str) -> Option<LostProjectionsText<'_>> {
    if let Some(rest) = text.strip_suffix(LOST_SEVERAL_END) {
        let (head, listed) = rest.split_once(LOST_SEVERAL)?;
        let (feature, count) = head.rsplit_once(": ")?;
        let counted = listed.rsplit_once(LOST_MORE).and_then(|(named, n)| Some((named, n.strip_suffix(" more")?.parse().ok()?)));
        let (listed, more) = counted.unwrap_or((listed, 0));
        return Some(LostProjectionsText { feature, count: count.parse().ok()?, listed, more });
    }
    let rest = text.strip_suffix(LOST_ONE)?;
    let at = [": projected ", ": intersected ", ": included "].iter().filter_map(|kind| rest.rfind(kind)).max()?;
    Some(LostProjectionsText { feature: rest.get(..at)?, count: 1, listed: rest.get(at + 2..)?, more: 0 })
}

/// Which of the profile fallback notes a text holds ([`profile_fallback_parts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileFallbackKind {
    /// A loop of curves now cuts the picked region; its pieces are taken.
    CutByCurve,
    /// The closest loop by shared curves is taken, with a list of what changed.
    SharedCurves,
    /// A hairline piece the profile search no longer routes through was left out.
    Hairline,
    /// A sided pick whose region was cut; its pieces are taken.
    SidedCut,
    /// A sided pick whose closest loop by shared curves is taken.
    SidedShared,
    /// A loop none of whose curves is drawn any more was left out.
    Gone,
}

/// A profile fallback note read back from a feature's warning text, with the untouched text
/// before and after it (several notes from one evaluation are joined with `"; "`). `None` for
/// any other message. The curve ids are returned exactly as written, so a translation can keep
/// them while translating the wording around them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileFallbackText<'a> {
    pub kind: ProfileFallbackKind,
    pub before: &'a str,
    pub after: &'a str,
    pub sketch: &'a str,
    /// Backtick-quoted curve ids the saved loop named.
    pub curves: &'a str,
    /// The `no longer on it` / `new` changes of [`ProfileFallbackKind::SharedCurves`].
    pub changes: &'a str,
    /// The curves left out by [`ProfileFallbackKind::Hairline`].
    pub gone: &'a str,
    /// The saved sides (`inside \`l1\`, outside \`l2\``) of a sided fallback.
    pub sides: &'a str,
    pub count: usize,
    pub shared: usize,
    pub total: usize,
}

fn profile_fallback_number(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A saved side clause always starts with one of the sided-pick wordings and names a curve.
fn profile_fallback_looks_sided(text: &str) -> bool {
    ["inside ", "outside ", "left of ", "right of ", "on both sides of "].iter().any(|prefix| text.starts_with(prefix)) && text.contains('`')
}

/// A note's own text ends at its terminator. A later note's marker inside that span means the
/// terminator belongs to the later warning, so this candidate must be rejected and the next note
/// start tried; the rejected prefix then stays in `before`.
fn profile_fallback_crosses_note(between: &str) -> bool {
    between.contains("; no profile of ") || between.contains("; the profile of ")
}

/// Find the last occurrence of `needle` outside backticks. Curve ids are entered as given, so one
/// may itself contain the phrase inside its quotes; a sketch name may contain it unquoted too, and
/// only the last unquoted clause belongs to the note. Compare bytes, never slice `str` at an
/// arbitrary offset: a UTF-8 name such as `Équerre` must not panic the parser.
fn profile_fallback_clause_at(text: &str, needle: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let pat = needle.as_bytes();
    let mut quoted = false;
    let mut found = None;
    let mut at = 0;
    while at + pat.len() <= bytes.len() {
        if bytes[at] == b'`' {
            quoted = !quoted;
            at += 1;
        } else if !quoted && &bytes[at..at + pat.len()] == pat {
            found = Some(at);
            // Advance one byte, not `pat.len()`: consecutive needles can share a space
            // (`Plate bounded by bounded by `), and the last one is the structural clause.
            // Byte indexing never slices `str`, so stepping into a UTF-8 name is safe.
            at += 1;
        } else {
            at += 1;
        }
    }
    found
}

/// Read a cut / sided-cut note that starts at `start`. Every terminator is tried in order so a
/// phrase inside a sketch name cannot steal the structural one.
fn profile_fallback_cut_note(text: &str, start: usize) -> Option<ProfileFallbackText<'_>> {
    const CUT: &str = " is cut by another curve now; using the ";
    const PIECES: &str = " pieces inside it (";
    const MARKER: &str = "the profile of ";
    let body = start + MARKER.len();
    for (rel, _) in text[body..].match_indices(CUT) {
        let at = body + rel;
        let between = &text[body..at];
        if profile_fallback_crosses_note(between) {
            continue;
        }
        // Choose the structural clause nearest the cut terminator: a sketch name can itself
        // contain ` bounded by ` / ` that lies ` wording, and only the last one is structural.
        let sided = profile_fallback_clause_at(between, " that lies ");
        let bounded = profile_fallback_clause_at(between, " bounded by ");
        let (kind, sketch, curves, sides) = match (bounded, sided) {
            (bounded, Some(sided)) if bounded.is_none_or(|b| sided > b) => {
                let (sketch, sides) = between.split_at(sided);
                let sides = &sides[" that lies ".len()..];
                if sketch.is_empty() || !profile_fallback_looks_sided(sides) {
                    continue;
                }
                (ProfileFallbackKind::SidedCut, sketch, "", sides)
            }
            (Some(bounded), _) => {
                let (sketch, curves) = between.split_at(bounded);
                let curves = &curves[" bounded by ".len()..];
                if sketch.is_empty() || !curves.starts_with('`') {
                    continue;
                }
                (ProfileFallbackKind::CutByCurve, sketch, curves, "")
            }
            _ => continue,
        };
        if sketch.is_empty() {
            continue;
        }
        let Some((count, tail)) = text[at + CUT.len()..].split_once(PIECES) else { continue };
        let Some(count) = profile_fallback_number(count) else { continue };
        let Some(after) = tail.strip_prefix("islands inside it stay holes").and_then(|after| after.strip_prefix(')')) else { continue };
        return Some(ProfileFallbackText {
            kind,
            before: &text[..start],
            after,
            sketch,
            curves,
            changes: "",
            gone: "",
            sides,
            count,
            shared: 0,
            total: 0,
        });
    }
    None
}

/// Read a shared / hairline / sided-shared note that starts at `start`. Terminators are tried in
/// position order, so a ` any more (` inside a sketch name cannot hide the structural one.
fn profile_fallback_no_profile_note(text: &str, start: usize) -> Option<ProfileFallbackText<'_>> {
    const MORE: &str = " any more (";
    const SIDED_MORE: &str = " any more; using the profile that lies the same way on ";
    const HAIRLINE: &str = " no longer on it, a hairline piece the profile search now leaves out); using the profile with the rest of its curves";
    const GONE: &str = "each of those curves deleted or made construction); leaving it out of the feature";
    const SHARED: &str = "); using the profile that shares ";
    const CUT: &str = " is cut by another curve now; using the ";
    const MARKER: &str = "no profile of ";
    let body = start + MARKER.len();

    let mut ends: Vec<(usize, bool)> = Vec::new();
    ends.extend(text[body..].match_indices(MORE).map(|(rel, _)| (body + rel, false)));
    ends.extend(text[body..].match_indices(SIDED_MORE).map(|(rel, _)| (body + rel, true)));
    ends.sort_unstable_by_key(|&(at, _)| at);

    for (at, sided) in ends {
        let between = &text[body..at];
        if profile_fallback_crosses_note(between) {
            continue;
        }
        if sided {
            let Some((sketch, sides)) = between.rsplit_once(" lies ").filter(|(_, sides)| profile_fallback_looks_sided(sides)) else { continue };
            if sketch.is_empty() {
                continue;
            }
            let Some((shared, tail)) = text[at + SIDED_MORE.len()..].split_once(" of those ") else { continue };
            let Some((total, after)) = tail.split_once(" curves") else { continue };
            let (Some(shared), Some(total)) = (profile_fallback_number(shared), profile_fallback_number(total)) else { continue };
            return Some(ProfileFallbackText {
                kind: ProfileFallbackKind::SidedShared,
                before: &text[..start],
                after,
                sketch,
                curves: "",
                changes: "",
                gone: "",
                sides,
                count: 0,
                shared,
                total,
            });
        }
        let Some((sketch, curves)) = between.rsplit_once(" is bounded by exactly ").filter(|(_, curves)| curves.starts_with('`')) else { continue };
        if sketch.is_empty() {
            continue;
        }
        let tail = &text[at + MORE.len()..];
        // Read first: the other tails are searched for, so they could reach into a later note.
        if let Some(after) = tail.strip_prefix(GONE) {
            return Some(ProfileFallbackText {
                kind: ProfileFallbackKind::Gone,
                before: &text[..start],
                after,
                sketch,
                curves,
                changes: "",
                gone: "",
                sides: "",
                count: 0,
                shared: 0,
                total: 0,
            });
        }
        let (kind, changes, gone, shared, total, after) = if let Some((gone, after)) = tail.split_once(HAIRLINE)
            && !gone.contains(SHARED)
            && !gone.contains(MARKER)
            && !gone.contains(CUT)
            && !gone.contains(SIDED_MORE)
        {
            (ProfileFallbackKind::Hairline, "", gone, 0, 0, after)
        } else {
            let Some((changes, tail)) = tail.split_once(SHARED) else { continue };
            let Some((shared, tail)) = tail.split_once(" of its ") else { continue };
            let Some((total, after)) = tail.split_once(" curves") else { continue };
            let (Some(shared), Some(total)) = (profile_fallback_number(shared), profile_fallback_number(total)) else { continue };
            (ProfileFallbackKind::SharedCurves, changes, "", shared, total, after)
        };
        return Some(ProfileFallbackText { kind, before: &text[..start], after, sketch, curves, changes, gone, sides: "", count: 0, shared, total });
    }
    None
}

/// The profile fallback notes a feature warns with, read back from their English wording so the
/// interface can say the same thing in its own language while keeping curve ids and names as
/// given. A sketch name may itself contain the wording, so each note's start is the last matching
/// marker before the phrase that identifies it; the text outside the note is returned untouched.
pub fn profile_fallback_parts(text: &str) -> Option<ProfileFallbackText<'_>> {
    const START_CUT: &str = "the profile of ";
    const START_NO_PROFILE: &str = "no profile of ";

    // Select by position, not by parser priority: a note joined before a cut note must be read
    // first so that the interface loop can translate every note in its original order.
    let cut_starts = text.match_indices(START_CUT).filter_map(|(at, _)| text[..at].strip_suffix("no profile of ").is_none().then_some(at));
    let no_profile_starts = text.match_indices(START_NO_PROFILE).map(|(at, _)| at);
    let mut starts: Vec<usize> = cut_starts.chain(no_profile_starts).filter(|&at| at == 0 || text[..at].ends_with("; ")).collect();
    starts.sort_unstable();

    for start in starts {
        if text[start..].starts_with(START_CUT) {
            if let Some(note) = profile_fallback_cut_note(text, start) {
                return Some(note);
            }
        } else if let Some(note) = profile_fallback_no_profile_note(text, start) {
            return Some(note);
        }
    }
    None
}

pub type Result<T> = std::result::Result<T, DocError>;

#[cfg(test)]
mod coil_tests;
#[cfg(test)]
mod drafting_profile_tests;
#[cfg(test)]
mod feature_walk_tests;
#[cfg(test)]
mod living_hinge_tests;
#[cfg(test)]
mod named_projection_tests;
#[cfg(test)]
mod old_cap_anchor_tests;
#[cfg(test)]
mod param_lookup_tests;
#[cfg(test)]
mod profile_fallback_l10n_tests;
#[cfg(test)]
mod prune_params_tests;
#[cfg(test)]
mod saved_text_font_tests;
#[cfg(test)]
mod tab_slot_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tolerance_tests;

mod anchor_frame;
pub use anchor_frame::{state_for_face_anchor_bodies, state_for_face_anchor_only, state_in_face_anchor_frame};

/// Shared compile-time input: `crates/doc/inputs/assets/render/starter/materials/exports/SURF-027/base_color.png`.
pub const SURF_027_BASE_COLOR: &[u8] = include_bytes!("../inputs/assets/render/starter/materials/exports/SURF-027/base_color.png");
/// Path for file-based readers of `crates/doc/inputs/assets/render/starter/materials/exports/SURF-027/base_color.png`.
pub const SURF_027_BASE_COLOR_PATH: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/inputs/assets/render/starter/materials/exports/SURF-027/base_color.png");

/// Behaviour decision 100: which kinds of error say an upstream edit took a feature's inputs away,
/// read from the kind alone, whatever the words.
#[cfg(test)]
mod lost_inputs_tests {
    use super::DocError;

    #[test]
    fn the_kinds_that_lose_inputs_are_read_from_the_kind_not_the_words() {
        let lost = [
            DocError::reselect("F4:side:l1|F4:top"),
            DocError::LostProjections { feature: "Sketch2".into(), links: Vec::new() },
            DocError::Unknown("body `Body1`".into()),
            DocError::InputsGone("Sketch1 has no closed profiles".into()),
            DocError::InputsGone("worded any other way".into()),
        ];
        for e in &lost {
            assert!(e.lost_its_inputs(), "{e:?}");
            assert!(e.clone().in_feature("Round").lost_its_inputs(), "{e:?}");
        }
        let built = [
            DocError::Invalid("Sketch1 has no closed profiles".into()),
            DocError::Kernel(solidcraft_kernel::KernelError::Invalid("radius must be positive".into())),
            DocError::Kernel(solidcraft_kernel::KernelError::Failed("no profile selected".into())),
            DocError::Expr("1 /".into()),
        ];
        for e in &built {
            assert!(!e.lost_its_inputs(), "{e:?}");
        }
    }
}
