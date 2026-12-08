//! The B-rep kernel boundary.
//!
//! Everything SolidCraft does with solids goes through this crate: building bodies from planar
//! regions (extrude, revolve) and primitives, booleans, fillets and chamfers, tessellation,
//! measurement and STEP export and import. The implementation uses the vendored `solidcore`
//! kernel (Apache-2.0, `solidcore`) plus our own local operations (edge fillets and
//! chamfers in `blend.rs`), but no solidcore type appears in the public API, so the kernel can
//! be replaced without touching the rest of the workspace.
//!
//! Every call into the vendored kernel runs under [`guard`]: a panic inside it becomes a
//! [`KernelError::Internal`] instead of taking the application down.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod dome;
pub mod lip_refusal;
pub use lip_refusal::LipRefusal;
pub mod assemble;
pub mod backend;
pub mod bead;
mod blend;
mod blend_corner;
mod blend_smlib;
mod blend_variable;
#[cfg(test)]
mod blend_wrong_way_tests;
pub mod body;
mod boolean_record;
mod boundary;
mod boundary_network;
mod bridge;
pub mod build;
#[cfg(test)]
mod chamfer_sides_curved_tests;
mod continuity;
mod continuity_order;
#[cfg(test)]
mod coplanar_tests;
mod corner_g2;
mod curvature_comb;
mod cylinder_clear;
pub mod datum;
#[cfg(test)]
mod datum_tests;
mod delete_face;
mod distance;
mod draft_corners;
pub use solidcore_ops::endpoint_incidence;
mod eval_geometry;
pub mod exact;
mod face_flux;
#[cfg(test)]
mod face_source_tests;
mod faces_solid;
pub mod failure;
mod fair;
mod fill;
#[cfg(test)]
mod fillet_setback_tests;
mod form_cell;
pub mod rigor;
pub use solidcore_ops::form_curves;
mod freeform;
/// The kernel's count of polar boxes computed on this thread (a count of work, for tests).
pub use solidcore_ops::fuel::polar_boxes_built;
pub mod fuzz;
mod heal;
mod held;
mod helix;
pub mod history;
pub mod hlr;
mod iges_in;
mod iges_out;
mod intersection;
#[cfg(test)]
mod intersection_curve_tests;
mod iso;
#[cfg(test)]
mod issue_1038_tests;
#[cfg(test)]
mod issue_1080_tests;
#[cfg(test)]
mod issue_12126_tests;
#[cfg(test)]
mod issue_13455_tests;
#[cfg(test)]
mod issue_1510_tests;
#[cfg(test)]
mod issue_2005_tests;
#[cfg(test)]
mod issue_616_tests;
#[cfg(test)]
mod issue_674_tests;
#[cfg(test)]
mod issue_679_tests;
#[cfg(test)]
mod issue_788_tests;
#[cfg(test)]
mod issue_851_tests;
#[cfg(test)]
mod issue_871_tests;
#[cfg(test)]
mod join_between_caps_tests;
pub use solidcore_ops::joint_offset;
pub mod loft_blend;
mod loft_centerline;
#[cfg(test)]
mod loft_centerline_tests;
mod loft_rails;
#[cfg(test)]
mod loft_rails_tests;
#[cfg(test)]
mod loft_region_tests;
mod loft_shape;
#[cfg(feature = "backend-loopback")]
pub mod loopback;
mod matchsurf;
mod measure;
mod memory;
mod mesh_cache;
mod meshbody;
#[cfg(test)]
mod modify_history_tests;
pub mod native;
pub mod numbered;
pub mod offset;
mod offset_backend;
mod offset_curve;
#[cfg(test)]
mod offset_curve_tests;
pub mod ops;
#[cfg(test)]
mod outline_tests;
mod par;
#[cfg(test)]
mod split_cone_tests;
#[cfg(test)]
mod split_curves3d_tests;
pub use memory::{available_memory_bytes, with_available_memory_for_test};
pub use par::KERNEL_STACK;
pub use par::for_each_on_threads;
pub use par::kernel_thread;
pub use par::map_on_threads;
pub use par::map_with_local_pools;
#[cfg(test)]
mod display_plan_tests;
mod foot_blend;
#[cfg(test)]
mod pinch_tests;
mod placement;
#[cfg(test)]
mod planar_faces_tests;
mod plane_fit;
pub mod point_path;
mod polybool;
mod polyhedron;
mod prism;
mod prism_curve;
mod prism_measure;
pub mod profile;
pub mod provenance;
mod ray_pick;
pub mod record;
#[cfg(test)]
mod record_eval_tests;
mod repair;
pub mod route;
#[cfg(test)]
mod seam_faces_tests;
pub mod services;
mod sew;
mod smlib_boolean;
mod smlib_sweeps;
#[cfg(test)]
mod smlib_sweeps_tests;
mod smooth_edges;
#[cfg(test)]
mod sphere_area_tests;
#[cfg(test)]
mod sphere_lens_tests;
pub mod splitface;
mod step;
mod step_in;
mod step_out;
mod stitch_split;
mod surface_extend;
mod surface_kind;
mod surface_offset;
mod surface_replace;
mod surface_ruled;
#[cfg(test)]
mod surface_second_derivative_tests;
mod surface_trim;
mod surface_untrim;
pub mod surfaces;
mod sweep_api;
mod sweep_path;
#[cfg(test)]
mod sweep_rails_tests;
mod swept_volume;
pub use foot_blend::foot_blend_body;
mod tangent_edge;
mod text;
#[cfg(test)]
mod thin_face_tests;
#[cfg(test)]
mod thread_display_tests;
#[cfg(test)]
mod thread_tests;
mod tolerance_heal;
mod topo;
pub mod topology;
mod tspline;
#[cfg(test)]
mod untouched_faces_tests;
mod validation;
mod validity;
mod vertex_chamfer;
pub mod watch;

pub use backend::Solidcore;
pub use blend::BlendFit;
pub use blend::ChamferSide;
pub use blend::FilletTurn;
pub use blend::FitSearch;
pub use blend::SETBACK_AT_LEAST;
pub use blend::blend_edge_middles;
pub use blend::blend_edges;
pub use blend::built_fit_note;
pub use blend::chamfer_max;
pub use blend::chamfer_max_why;
pub use blend::chamfer_sides_max_why;
pub use blend::fillet_g2;
pub use blend::fillet_g2_corners;
pub use blend::fillet_g2_with_g2_corners;
pub use blend::fillet_least_setback;
pub use blend::fillet_max;
pub use blend::fillet_max_each;
pub use blend::fillet_max_why;
pub use blend::fillet_two_distances;
pub use blend::largest_fit_note;
pub use blend::named_blend_fit;
pub use blend::named_fit;
pub use blend::names_largest_fit;
pub use blend::scale_fit_note;
pub use blend::smooth_picks;
pub use blend::tangent_chain;
pub use blend::tangent_chain_beyond_points;
pub use blend::tangent_chain_closes;
pub use blend::tangent_chain_edges;
pub use blend::with_fit_note;
pub use blend::without_fit_note;
pub use blend_corner::fillet_radii;
pub use blend_variable::RadiusSpline;
pub use blend_variable::Taper;
pub use blend_variable::fillet_chord;
pub use blend_variable::fillet_tapered;
pub use blend_variable::fillet_variable;
pub use blend_variable::fillet_variable_points;
pub use blend_variable::fillet_variable_spline;
pub use blend_variable::fillet_variable_spline_chain;
pub use blend_variable::taper;
pub use body::Body;
pub use body::COLOUR_NAME_MAX;
pub use body::CapSignature;
pub use body::DISPLAY_ANGLE;
pub use body::DisplayShare;
pub use body::EdgeCurve;
pub use body::EdgeCurveKind;
pub use body::EdgeInfo;
pub use body::EdgeLines;
pub use body::FaceInfo;
pub use body::FacePaint;
pub use body::FaceSource;
pub use body::MESH_MIN_ANGLE;
pub use body::MeshSpec;
pub use body::MeshTolerance;
pub use body::OUTLINE_TRIM_SAMPLES;
pub use body::Paint;
pub use body::PlanStats;
pub use body::PointClass;
pub use body::RayPick;
pub use body::Refusal;
pub use body::SeamExtreme;
pub use body::SeamExtremes;
pub use body::SectionNearest;
pub use body::ShapeLimit;
pub use body::SketchPlane;
pub use body::SurfaceKind;
pub use body::Unshaped;
pub use body::colour_name;
pub use body::display_tolerance;
pub use body::open_stretches_among;
pub use body::placed_mesh;
pub use body::record_curve_heap_bytes;
pub use body::straight_direction;
pub use body::{KernelFormMask, KernelForms, WeakBodyIdentity};
pub use boundary::Boundary;
pub use boundary::boundary_patch;
pub use boundary_network::BoundaryCurve;
pub use boundary_network::CurveSource;
pub use boundary_network::MAX_CHAIN_CURVES;
pub use boundary_network::MAX_EDGE_PICKS;
pub use boundary_network::MAX_NETWORK_CURVES;
pub use boundary_network::MAX_TANGENT_STRENGTH;
pub use boundary_network::MIN_TANGENT_STRENGTH;
pub use boundary_network::boundary_join;
pub use boundary_network::boundary_surface;
pub use bridge::Frame;
pub use bridge::blend_between;
pub use bridge::bridge;
pub use bridge::chain;
pub use bridge::chain_closes;
pub use bridge::curve_chain_of_edges;
pub use bridge::frames;
pub use bridge::frames_across;
pub use bridge::sample_grid;
pub use bridge::tangent_face_chain_of_faces;
pub use build::PathSeg;
pub use build::canonical_revolve_axis;
pub use build::level_on_plane;
pub use build::offset_loop;
pub use build::path_polyline;
pub use build::planar_face_record;
pub use build::plane_gap;
pub use build::plane_raised;
pub use build::plane_rise;
pub use build::revolve_about_axis;
pub use build::slab_sides;
pub use build::symmetric_offset_intervals;
pub use build::symmetric_offset_probe_points;
pub use continuity::ContinuityReport;
pub use continuity::ContinuityTolerances;
pub use continuity::DEFAULT_SAMPLES;
pub use continuity::EdgePick;
pub use continuity::MAX_SAMPLES;
pub use continuity::MIN_SAMPLES;
pub use continuity::SeamReport;
pub use continuity::SeamStation;
pub use continuity::SeamVerdict;
pub use continuity::SeamWorst;
pub use continuity::pick_edges;
pub use continuity::seam_diagnostics;
pub use continuity_order::Builds;
pub use continuity_order::BuiltBy;
pub use continuity_order::Construction;
pub use continuity_order::Continuity;
pub use continuity_order::ContinuityLevels;
pub use continuity_order::continuity_levels;
pub use continuity_order::solidcore_levels;
pub use corner_g2::CURVATURE_SHARE;
pub use corner_g2::DEFAULT_SETBACK_FACTOR;
pub use curvature_comb::CombTooth;
pub use curvature_comb::MAX_COMB_TEETH;
pub use curvature_comb::MIN_COMB_TEETH;
pub use curvature_comb::comb_edge_near;
pub use curvature_comb::edge_comb;
pub use curvature_comb::edge_distance;
pub use curvature_comb::edge_middle;
pub use curvature_comb::edge_middle_offset;
pub use curvature_comb::iso_comb;
pub use delete_face::{Grown, Growth, delete_faces, delete_faces_grown};
pub use distance::BodyDistance;
pub use distance::DistanceShape;
pub use distance::Members;
pub use distance::body_distance;
pub use distance::edges_closest;
pub use distance::faces_closest;
pub use distance::interiors_disjoint;
pub use distance::overlap_witness;
pub use distance::point_closest;
pub use distance::segment_closest;
pub use dome::dome;
pub use draft_corners::CornerFill;
pub use draft_corners::CornerOption;
pub use draft_corners::CornerRefusal;
pub use draft_corners::CornerReport;
pub use draft_corners::DraftCorner;
pub use draft_corners::draft_corners;
pub use eval_geometry::BoundaryEdge;
pub use eval_geometry::CurveGeometry;
pub use eval_geometry::FaceGeometry;
pub use eval_geometry::edge_geometry;
pub use eval_geometry::edge_wire_plane;
pub use eval_geometry::face_boundaries;
pub use eval_geometry::face_geometry;
pub use eval_geometry::face_parameter_span;
pub use eval_geometry::has_rectangular_trim;
pub use eval_geometry::trimmed_guides;
pub use faces_solid::solid_from_faces;
pub use failure::ErrorCode;
pub use fair::FairCurve;
pub use fair::FairNet;
pub use fair::FairOptions;
pub use fair::FairReport;
pub use fair::MAX_FAIR_ITERATIONS;
pub use fair::MAX_FAIR_POINTS;
pub use fair::fair_bspline_curve;
pub use fair::fair_bspline_surface;
pub use fair::fair_curve;
pub use fair::fair_faces;
pub use fair::fair_net;
pub use fair::fair_nurbs_curve;
pub use fair::fair_nurbs_surface;
pub use fair::fair_surface;
pub use fill::PATCH_ANGLE_TOL_DEG;
pub use fill::PatchReport;
pub use fill::PatchSpec;
pub use fill::patch_edges_across;
pub use fill::patch_edges_crowned;
pub use fill::patch_edges_report;
pub use fill::patch_edges_with;
pub use held::RecordReadSite;
pub use held::RecordReads;
pub use held::record_reads;
pub use helix::MAX_HELIX_TURNS;
pub use helix::require_unfolded_screw_section;
pub use helix::sweep_helix_mesh;
pub use iges_in::MAX_IGES_BYTES;
pub use iges_in::iges_import;
pub use iges_in::iges_native_system;
pub use iges_in::iges_native_system_bytes;
pub use iges_in::iges_to_step;
pub use iges_in::iges_to_step_bytes;
pub use iges_in::max_bytes as iges_max_bytes;
pub use iges_in::set_max_bytes as set_iges_max_bytes;
pub use iges_out::iges_export_bodies;
pub use intersection::MeetingEdge;
pub use intersection::meeting_edges;
pub use iso::IsoLine;
pub use iso::MAX_ISO_COUNT;
pub use iso::iso_curves;
pub use iso::iso_grid;
pub use loft_blend::loft_blend;
pub use loft_centerline::loft_along_centerline;
pub use loft_shape::{
    LoftArrowsGiven, LoftEndFrame, LoftLeave, LoftPoint, LoftShape, LoftShown, loft_arrow_angle, loft_end_arrows, loft_outline_lengths,
    loft_outline_place, loft_paired_points, loft_section_point, profile_curve_fraction, profile_curve_point,
};
pub use matchsurf::match_surface;
pub use matchsurf::seam_continuity;
pub use measure::BodyMeasure;
pub use measure::MassMeasure;
pub use measure::box_levels;
pub use measure::levels_along;
pub use measure::levels_along_direction;
pub use measure::line_meets_box;
pub use measure::measure;
pub use measure::measure_inertia;
pub use measure::measure_many;
pub use measure::measure_mass;
pub use measure::measure_mass_many;
pub use measure::past_plane_by_box_or_vertex;
pub use measure::reach_past;
pub use measure::reaches_past_plane;
pub use meshbody::MAX_TRIANGLES;
pub use meshbody::mesh_body;
pub use meshbody::mesh_body_with_fan_diagonals;
pub use meshbody::mesh_body_with_normals;
pub use meshbody::reduce_mesh;
pub use native::body_from_smlib;
pub use native::brep_record;
pub use native::decode_native_body;
pub use native::encode_native_body;
pub use native::native_preview_mesh;
pub use native::shared_brep_record;
pub use native::smlib_body;
pub use offset::with_same_surface;
pub use offset_curve::FaceOffset;
pub use offset_curve::OffsetFrom;
pub use offset_curve::offset_on_face;
pub use ops::BoolOp;
pub use ops::apart;
pub use ops::behind_planes;
pub use ops::half_space;
pub use ops::intersect_prism;
pub use ops::join_apart;
pub use ops::overlapping_piece_pairs;
pub use ops::place_matrix;
pub use ops::split_by_plane;
pub use ops::transform;
pub use ops::transform_matrix;
pub use ops::union_all;
pub use ops::union_apart;
pub use point_path::EdgeLine;
pub use point_path::PARALLEL_ANGLE;
pub use point_path::PathPiece;
pub use point_path::PointPath;
pub use point_path::SpaceBezier;
pub use point_path::along_path;
pub use point_path::curve_path;
pub use point_path::directions_parallel;
pub use point_path::edge_line;
pub use point_path::edge_path;
pub use point_path::face_section_along;
pub use point_path::polyline_fraction_at;
pub use point_path::polyline_point_at;
pub use point_path::project_onto_face;
pub use point_path::sketch_record_curve;
pub use polybool::faceted_boolean;
pub use polyhedron::HalfSpace;
pub use polyhedron::convex_polyhedron;
pub use polyhedron::offset_solid;
pub use polyhedron::offset_tool;
pub use prism::PLANAR_FIT_TOL;
pub use prism::bridge_walls;
pub use prism::fill_channel;
pub use prism::fill_margin;
pub use prism::{
    BoundaryLoop, InputBoundary, RegionWithHistory, planar_faces_on, planar_regions_boolean, planar_regions_boolean_with_history,
    plane_section_regions, region_place, region_reach_lower, regions_overlap,
};
pub use prism::{BridgedWalls, ChannelFill, Contour, FillFailure, FillNote, FillOptions, FillRefusal, FillSide};
pub use prism_curve::PlanarPiece;
pub use prism_curve::PlanarSpline;
pub use prism_measure::PrismSection;
pub use prism_measure::certified_prism_equivalent;
pub use prism_measure::certified_prism_section;
pub use ray_pick::BodyRayHit;
pub use ray_pick::fire_rays_at;
pub use repair::Hole;
pub use repair::RebuiltFace;
pub use repair::RefusedFace;
pub use repair::RepairOptions;
pub use repair::RepairRefusal;
pub use repair::RepairReport;
pub use repair::SewnGap;
pub use repair::repair;
pub use route::Which;
pub use route::boolean;
pub use route::box_solid;
pub use route::chamfer;
pub use route::chamfer_carrying_face;
pub use route::chamfer_sides;
pub use route::chamfer_sides_carrying_face;
pub use route::cylinder;
pub use route::draft;
pub use route::extrude;
pub use route::extrude_planar_regions;
pub use route::extrude_tapered;
pub use route::extrude_tapered_between;
pub use route::extrude_whole_sides;
pub use route::fillet;
pub use route::fillet_each;
pub use route::fillet_removing;
pub use route::fillet_setback;
#[cfg(any(test, feature = "backend-loopback"))]
pub(crate) use route::held_kernel;
pub use route::loft;
pub use route::loft_end_frames;
pub use route::loft_regions;
pub use route::loft_regions_joined;
pub use route::loft_regions_shaped;
pub use route::loft_sheet_end_frames;
pub use route::loft_shown;
pub use route::loft_to_point;
pub use route::loft_to_point_tangent;
pub use route::loft_to_point_with_rails;
pub use route::loft_with_rails;
pub use route::loft_with_rails_joined;
pub use route::loft_with_rails_shaped;
pub use route::offset_faces;
pub use route::query;
pub use route::revolve;
pub use route::revolve_joining_arcs;
pub use route::revolve_whole;
pub use route::revolve_whole_sides;
pub use route::shell;
pub use route::sphere;
pub use route::step_brep_with_forms;
pub use route::step_string;
pub use route::sweep;
pub use route::sweep_helix;
pub use route::sweep_helix_radial;
pub use route::sweep_point_path_with;
pub use route::sweep_whole_sides;
pub use route::sweep_with;
pub use route::swept_volume;
pub use route::thicken;
pub use route::torus;
pub use route::transform_face;
pub use route::wedge;
pub use route::which;
pub use sew::EdgeSpec;
pub use sew::FaceSpec;
pub use sew::MAX_CHAIN_POINTS;
pub use sew::SurfSpec;
pub use sew::sew;
pub use sew::sew_touching;
pub use sew::sew_touching_traced;
pub use solidcore_ops::MaterialSides;
pub use solidcore_ops::affine::direction_cosine;
pub use solidcore_ops::edge_contacts::{Contact, ContactKind, EdgeOnFace, FlushEdges, OpenStretch, SideEdges, flush_edges};
pub use solidcore_ops::error::{DomeRefusal, DomeShape};
pub use solidcore_ops::measure::ParallelTurnError;
pub use solidcore_ops::measure::angle_between_deg;
pub use solidcore_ops::measure::box_max_distance_to_point;
pub use solidcore_ops::measure::coaxial_overlap;
pub use solidcore_ops::measure::cone_radius;
pub use solidcore_ops::measure::directions_aligned;
pub use solidcore_ops::measure::distance_to_line;
pub use solidcore_ops::measure::frame_z_deviation;
pub use solidcore_ops::measure::rigid_pose_delta;
pub use solidcore_ops::measure::turn_to_parallel;
pub use solidcore_ops::measure::{Straight, StraightBy};
pub use solidcore_tess::DisplayGuide;
pub use solidcore_tess::DisplayGuidePoint;
pub use solidcore_tess::GuidedMesh;
/// SolidCraft's kernel interface: the trait each kernel's adapter implements, its operations,
/// inputs and errors.
pub use solidcraft_kernel_api as api;
pub use solidcraft_kernel_api::EdgeExact;
pub use solidcraft_kernel_api::FaceExact;
pub use solidcraft_smlib::hold_a_kernel;
pub use solidcraft_smlib::start;
pub use solidcraft_smlib::stop::Stop;
/// A limit on the kernel work of a call, in the kernel's checks for a stop (a count of work, the
/// same on every machine): for work that may go nowhere, stopped rather than left to run.
pub use solidcraft_smlib::stop::within_polls;

pub use solidcraft_smlib::trace as smlib_trace;
/// Solidcore's own profiler, written as JSON Lines (feature `solidcore-profile`): the kernel's
/// scopes and counted work of the calls this process made.
#[cfg(feature = "solidcore-profile")]
pub use solidcraft_smlib::write_kernel_profiles;

pub use rigor::with_rigor;
pub use route::split_body;
pub use route::split_body_by_faces;
pub use route::split_body_by_sheet_where_it_cuts;
pub use route::split_faces;
pub use route::split_faces_where_crossed;
pub use route::split_faces_with_map;
pub use route::trim_keep;
/// [`solidcraft_smlib::profiled`]: each solidcore-ops call's kernel profile, scoped per call
/// (feature `solidcore-profile`).
#[cfg(feature = "solidcore-profile")]
pub use solidcraft_smlib::profiled;
pub use splitface::face_split_extended;
pub use splitface::face_split_if_on_face;
pub use splitface::has_cap_at;
pub use splitface::split_at_facing_side;
pub use splitface::{FieldKind, PieceSides, split_piece_sides};
pub use splitface::{SplitTool, SweptCurve, curves3d_tool};
pub use step::step_export;
pub use step::step_export_with_face_ids;
pub use step_in::HealedBody;
pub use step_in::ImportCheckProgress;
pub use step_in::ImportCheckStage;
pub use step_in::ImportChecks;
pub use step_in::ImportHeals;
pub use step_in::ImportIssue;
pub use step_in::ImportReport;
pub use step_in::ImportStore;
pub use step_in::ImportedBody;
pub use step_in::IssueKind;
pub use step_in::LeftOut;
/// An import's limits, which every reader of an assembly applies alike: the deepest nesting
/// followed, the most bodies, and the most occurrences visited.
pub use step_in::MAX_ASSEMBLY_DEPTH as IMPORT_MAX_DEPTH;
pub use step_in::MAX_BODIES as IMPORT_MAX_BODIES;
pub use step_in::MAX_VISITS as IMPORT_MAX_VISITS;
pub use step_in::StepImport;
pub use step_in::StepMetadata;
pub use step_in::StepNode;
pub use step_in::StepReading;
pub use step_in::forget_recent_step_imports;
/// The memory a STEP file may need, checked before it is opened to warn about it (#15588).
pub use step_in::p21::check_memory as step_check_memory;
/// The largest STEP text the importer parses; `solidcraft_io::limits` keeps it at the limit in force (#13329).
pub use step_in::p21::max_bytes as step_max_bytes;
pub use step_in::p21::memory_to_spare as step_memory_to_spare;
pub use step_in::p21::set_max_bytes as set_step_max_bytes;
pub use step_in::p21::with_memory_to_spare as step_with_memory_to_spare;
pub use step_in::records::ImportRecords;
pub use step_in::records::NativeRecordBody;
pub use step_in::records::RecordBody;
pub use step_in::records::RecordMesh;
pub use step_in::records::RecordsDigest;
pub use step_in::records::SharedRecords;
pub use step_in::records::import_trims;
pub use step_in::records::records_from_bodies;
pub use step_in::records::records_import;
pub use step_in::records::records_import_shared;
pub use step_in::records::records_import_shared_with_workers;
pub use step_in::records::records_noted;
pub use step_in::records::records_text;
pub use step_in::set_import_store;
pub use step_in::step_cache_alive;
pub use step_in::step_import;
pub use step_in::step_import_selection_shared;
pub use step_in::step_import_shared;
pub use step_in::step_import_shared_with_workers;
pub use step_in::step_import_unchecked;
pub use step_in::step_orientation_errors;
pub use step_in::step_validate;
pub use step_in::wait_for_kept_imports;
pub use step_in::with_import_store;
pub use step_out::ExportBody;
pub use step_out::ExportProduct;
pub use step_out::StepExport;
pub use step_out::StepHeader;
pub use step_out::step_export_bodies;
pub use step_out::step_export_bodies_with_face_ids;
pub use step_out::step_export_bodies_with_face_names;
pub use step_out::step_export_products;
pub use stitch_split::stitch_split;
pub use surface_extend::ExtendLimit;
pub use surface_extend::ExtendMode;
pub use surface_extend::ExtendOptions;
pub use surface_extend::LAW_ANGLE_LIMIT;
pub use surface_extend::extend_surface;
pub use surface_kind::AxialPiece;
pub use surface_kind::AxisSpread;
pub use surface_kind::CommonAxis;
pub use surface_kind::EdgeCircle;
pub use surface_kind::FaceLabel;
pub use surface_kind::FaceSurface;
pub use surface_kind::FaceSurfaceKind;
pub use surface_kind::axial_face_section;
pub use surface_kind::common_axis;
pub use surface_kind::edge_circle;
pub use surface_kind::extended_levels;
pub use surface_kind::face_edge_indices;
pub use surface_kind::face_label;
pub use surface_kind::face_neighbours;
pub use surface_kind::face_surface;
pub use surface_kind::face_surface_kind;
pub use surface_kind::faces_about_axis;
pub use surface_kind::meeting_levels;
pub use surface_kind::meeting_levels_on_axis;
pub use surface_kind::points_round_axis;
pub use surface_kind::revolved_face_section;
pub use surface_kind::same_exact_surface;
pub use surface_kind::same_face_record_surface;
pub use surface_kind::same_record_surface;
pub use surface_kind::same_surface;
pub use surface_kind::turns_about;
pub use surface_kind::walls_draft_to;
pub use surface_offset::offset_surface;
pub use surface_replace::replace_matched_face;
pub use surface_ruled::Ruled;
pub use surface_ruled::RuledCorners;
pub use surface_ruled::RuledMode;
pub use surface_ruled::ruled_far_handles;
pub use surface_ruled::ruled_surface;
pub use surface_ruled::ruled_surface_with;
pub use surface_trim::TrimKeep;
pub use surface_trim::mutual_trim;
pub use surface_trim::split_sheet_where_it_cuts;
pub use surface_trim::stop_at_bodies;
pub use surface_trim::trim;
pub use surface_trim::trim_dropped_keep;
pub use surface_trim::trim_sheet_keep;
pub use surface_untrim::UntrimHoles;
pub use surface_untrim::untrim;
pub use surfaces::SpaceLoftSection;
pub use surfaces::copy_faces;
pub use surfaces::extend;
pub use surfaces::extrude_sheet;
pub use surfaces::extrude_sheet_tapered;
pub use surfaces::extrude_sheet_whole_curves;
pub use surfaces::loft_section_closed;
pub use surfaces::loft_section_spans_plane;
pub use surfaces::loft_sheet;
pub use surfaces::loft_sheet_planar_g1;
pub use surfaces::loft_sheet_shaped;
pub use surfaces::loft_sheet_space_with_rails;
pub use surfaces::loft_sheet_space_with_rails_joined;
pub use surfaces::loft_sheet_space_with_rails_legacy_sides;
pub use surfaces::loft_sheet_square_ends;
pub use surfaces::loft_sheet_with_rails;
pub use surfaces::loft_sheet_with_rails_joined;
pub use surfaces::loft_sheet_with_rails_legacy_sides;
pub use surfaces::morph_surface;
pub use surfaces::patch_edges;
pub use surfaces::patch_edges_on_face;
pub use surfaces::patch_region;
pub use surfaces::remove_faces;
pub use surfaces::reverse_faces;
pub use surfaces::revolve_sheet;
pub use surfaces::revolve_sheet_legacy_sides;
pub use surfaces::revolve_sheet_whole_curves;
pub use surfaces::stitch;
pub use surfaces::sweep_sheet;
pub use surfaces::sweep_sheet_point_path_whole_curves;
pub use surfaces::sweep_sheet_point_path_with;
pub use surfaces::sweep_sheet_points;
pub use surfaces::sweep_sheet_points_with;
pub use surfaces::sweep_sheet_whole_curves;
pub use surfaces::sweep_sheet_with;
pub use surfaces::thicken_opposite_sides;
pub use surfaces::unstitch;
pub use surfaces::{check_round_picks, rounded_parts};
pub use sweep_path::RailFit;
pub use sweep_path::SweepControl;
pub use sweep_path::SweepOrientation;
pub use sweep_path::sweep_path;
pub use sweep_path::sweep_path_with;
pub use tolerance_heal::CurveCuspHeal;
pub use tolerance_heal::GapRepair;
pub use tolerance_heal::HealFailure;
pub use tolerance_heal::HealPreferenceForTests;
pub use tolerance_heal::ToleranceHeal;
pub use tolerance_heal::heal_curve_cusps;
pub use tolerance_heal::heal_preference_for_tests;
pub use tolerance_heal::heal_tolerance_defects;
pub use tolerance_heal::heals_tolerance_defects;
pub use tolerance_heal::set_heals_tolerance_defects;
pub use topo::CylinderFace;
pub use topo::RunningOn;
pub use topo::TopoCounts;
pub use topo::cone_face;
pub use topo::cylinder_between_rims;
pub use topo::cylinder_end_at;
pub use topo::cylinder_face;
pub use topo::cylinder_face_at;
pub use topo::material_in_ring;
pub use topo::merged_topology;
pub use topo::running_on_vertices;
pub use topo::seam_flags;
pub use topo::whole_edge;
pub use tspline::fitted_nurbs_region_sheet;
pub use tspline::fitted_nurbs_sheet;
pub use tspline::nurbs_region_sheet;
pub use tspline::nurbs_region_sheet_with_planar_support;
pub use tspline::nurbs_sheet;
pub use tspline::tspline_sheet;
pub use validation::CheckFailure;
pub use validation::FailedTest;
pub use validation::KeptCheck;
pub use validation::Recorded;
pub use validation::Validation;
pub use validation::check_kept;
pub use validation::detach_kept;
pub use validation::failing_check;
pub use validation::is_result_only_check_refusal;
pub use validation::kept_check_intact;
pub use validation::not_recordable;
pub use validation::validating;
pub use validation::validating_recorded;
pub use validity::SmlibCheck;
pub use validity::Validity;
pub use validity::largest_gap;
pub use validity::smlib_dump_dir;
pub use validity::validity;
pub use vertex_chamfer::chamfer_vertices;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum KernelError {
    #[error("invalid input: {0}")]
    Invalid(String),
    /// A stored B-rep number failed the coordinate ceiling check.
    #[error("invalid input: {cause}", cause = solidcore_record::brep::Invalid(BREP_COORDINATE_CEILING))]
    CoordinateCeiling,
    #[error("the operation failed: {0}")]
    Failed(String),
    /// A call of the solidcore wrapper that failed, with the wrapper's error kept as the
    /// interface's data ([`call_error`]: its words and the status it stands for): `call` names
    /// the step (`SMLib chamfer: operation`), `error` is what the wrapper gave, and `note` is what
    /// a caller said after it (the tangent chain a blend cannot end at, a hint), empty where none
    /// did. The same words as [`KernelError::Failed`] of `{call}: {error}{note}`, so a caller
    /// reads the cause from `error`'s status and never from the words.
    #[error("the operation failed: {}", wrapper_words(.call, .error, .note))]
    Wrapper { call: String, error: solidcraft_kernel_api::CallError, note: String },
    /// A blend or other size too large for the geometry around it (a smaller size may work);
    /// shown like any feature that isn't supported yet.
    #[error("the operation failed: not supported yet: {0}")]
    TooLarge(String),
    /// The vendored kernel panicked; the model is unchanged.
    #[error("kernel internal error: {0}")]
    Internal(String),
    /// A lip's band that leaves no sound face beside it.
    #[error("the operation failed: raising a band: {0}")]
    Lip(#[from] LipRefusal),
    /// A repair that has nothing it can do: the part needs none, or SMLib's check fails it for
    /// what the repair does not fix.
    #[error("the operation failed: {0}")]
    Repair(#[from] RepairRefusal),
    /// A heal of a part's tolerance-scale defects that gave no answer: stopped, or it could not
    /// run ([`heal_tolerance_defects`]).
    #[error("the operation failed: {0}")]
    Heal(#[from] HealFailure),
    /// A dome the face or the height cannot take.
    #[error("the operation failed: {0}")]
    Dome(#[from] DomeRefusal),
    /// An offset (`op`: a thicken, a shell, an offset) whose wall is thicker than a face curves,
    /// so the face's offset would fold: SMLib's refusal from solidcore's one construction, with the
    /// face's least radius of curvature on that side (the kernel's largest wall; the words name it
    /// as a bound the wall must be under, not as a wall that builds) and a point where the fold
    /// is proved, where the kernel names them. The same words as an invalid input.
    #[error("invalid input: {}", fold_words(.op, .largest, .at))]
    WallFolds { op: String, largest: Option<f64>, at: Option<[f64; 3]> },
    /// A datum construction the inputs do not allow (parallel planes, a curve that is not a
    /// circle, ...), as solidcore-ops states it: the caller words it for the construct asked.
    #[error("invalid input: {0}")]
    Datum(solidcore_ops::datum::DatumRefusal),
    /// An operation the route sends to another kernel (`kernel`) that it did not make (`why`:
    /// it does not take it, failed, or an operand is not its body), refused because the run
    /// asks for no fallback to solidcore (`SOLIDCRAFT_KERNEL_FALLBACK=refuse`, a measurement).
    #[error("the operation failed: {op}: the kernel {kernel} {why}, and this run takes no fallback to solidcore")]
    Refused { op: String, kernel: String, why: String },
}

/// The words of [`KernelError::WallFolds`] after "invalid input: ". A largest wall that rounds
/// to 0 mm is a crease or a point where the face has no radius to speak of on that side (two
/// control points that coincide make one): no wall works there, which the words say instead.
pub(crate) fn fold_words(op: &str, largest: &Option<f64>, at: &Option<[f64; 3]>) -> String {
    let mm = blend::trimmed_mm;
    let place = at.map(|[x, y, z]| format!(" at ({}, {}, {})", mm(x), mm(y), mm(z))).unwrap_or_default();
    match largest {
        Some(w) if mm(*w) == "0" => format!(
            "{op}: the face comes to a sharp crease or point{place}, where it curves with a radius under 0.000001 mm on that side, so the face's offset would fold there at any wall on that side (control points that coincide make such a crease); make the face smooth there by moving those control points apart"
        ),
        Some(w) => format!(
            "{op}: the wall is thicker than the face curves{place}, so the face's offset would fold there; on that side the wall must be thinner than {} mm",
            mm(fold_wall_bound(*w))
        ),
        None => format!("{op}: the wall is thicker than a face curves{place}, so the face's offset would fold there"),
    }
}

/// The bound a fold refusal names for a face whose least radius of curvature on the wall's side
/// is `radius` (the kernel's largest wall): a wall must be thinner than the radius, since a wall
/// of the radius or more folds or collapses the face's offset there (#20781). It is a bound, not
/// a wall that builds: under it the face's offset does not fold, and the rest of the offset is
/// still to be built. Rounded UP to a hundredth of a millimetre (to two significant figures under
/// 0.1 mm), so that "thinner than" stays true of the radius itself: the least multiple of that
/// step at or above `radius`. 0.668634 names 0.67, 0.25 names 0.25.
pub(crate) fn fold_wall_bound(radius: f64) -> f64 {
    if !(radius.is_finite() && radius > 0.0) {
        return radius;
    }
    // the step in micrometres: 10 from 0.1 mm up, else a tenth of the radius's leading digit
    let um = radius * 1000.0;
    let step = if radius >= 0.1 { 10.0 } else { 10f64.powf(um.log10().floor() - 1.0) };
    (um / step).ceil() * step / 1000.0
}

/// A failed call of the solidcore wrapper as the interface keeps it ([`KernelError::Wrapper`]):
/// its words, and the status it stands for: SMLib's own ([`solidcraft_smlib::Error::Status`]), or
/// solidcore-ops' (its `Status`, and the status a `BlendFailed` stands for) that a refusal
/// carries; `None` where it names none.
#[allow(deprecated)] // solidcore-ops' bare status, until #25054 moves this reader
pub(crate) fn call_error(error: &solidcraft_smlib::Error) -> solidcraft_kernel_api::CallError {
    use solidcore_ops::Error as Ops;
    use solidcraft_smlib::Error as SmError;
    let status = match error {
        SmError::Status(s)
        | SmError::Refused(Ops::Status(s) | Ops::BlendFailed { status: s, .. })
        | SmError::RefusedWithDiagnostic { refusal: Ops::Status(s) | Ops::BlendFailed { status: s, .. }, .. } => Some(*s),
        _ => None,
    };
    solidcraft_kernel_api::CallError { words: error.to_string(), status }
}

/// The words of [`KernelError::Wrapper`] after "the operation failed: ".
pub(crate) fn wrapper_words(call: &str, error: &solidcraft_kernel_api::CallError, note: &str) -> String {
    format!("{call}: {error}{note}")
}

pub type Result<T> = std::result::Result<T, KernelError>;

const BREP_COORDINATE_CEILING: &str = "non-finite or excessive coordinate";

/// Most guide rails a loft takes. solidcore states the same limit (`solidcore::sweep::loft_rails`);
/// the kernel does not depend on solidcore, so the number is repeated here.
pub const MAX_LOFT_RAILS: usize = 16;

/// The mesher's error as the kernel's: the same words.
/// An order the kernels do not build (`Continuity::built_by`) is invalid input.
impl From<solidcraft_kernel_api::NotBuilt> for KernelError {
    fn from(e: solidcraft_kernel_api::NotBuilt) -> Self {
        KernelError::Invalid(e.0)
    }
}

impl From<solidcore_tess::TessError> for KernelError {
    fn from(e: solidcore_tess::TessError) -> KernelError {
        match e {
            solidcore_tess::TessError::Invalid(m) => KernelError::Invalid(m),
            solidcore_tess::TessError::Failed(m) => KernelError::Failed(m),
            solidcore_tess::TessError::Internal(m) => KernelError::Internal(m),
            e @ solidcore_tess::TessError::TooManyVertices { .. } => KernelError::TooLarge(e.to_string()),
        }
    }
}

/// Why a kernel step failed: a message, or an error of the solidcore wrapper, which may be a
/// panic the wrapper caught ([`solidcraft_smlib::Error::Internal`]).
pub(crate) trait Cause: std::fmt::Display {
    /// The panic's message, when the cause is one.
    fn panic(&self) -> Option<&str> {
        None
    }

    /// The wrapper's error, when the cause is one: [`KernelError::smlib`] keeps it whole.
    fn wrapper(&self) -> Option<&solidcraft_smlib::Error> {
        None
    }
}

impl Cause for solidcraft_smlib::Error {
    fn panic(&self) -> Option<&str> {
        match self {
            solidcraft_smlib::Error::Internal(m) => Some(m),
            _ => None,
        }
    }

    fn wrapper(&self) -> Option<&solidcraft_smlib::Error> {
        Some(self)
    }
}

impl Cause for str {}
impl Cause for String {}
impl Cause for solidcraft_smlib::CheckReport {}
impl Cause for solidcraft_smlib::export::ExportError {}
impl Cause for solidcore_record::brep::history::Failed {}
impl Cause for solidcore_ops::pcurve::Error {}
impl Cause for solidcraft_kernel_services::brep::eval::Error {}
impl<T: Cause + ?Sized> Cause for &T {
    fn panic(&self) -> Option<&str> {
        (**self).panic()
    }

    fn wrapper(&self) -> Option<&solidcraft_smlib::Error> {
        (**self).wrapper()
    }
}

impl KernelError {
    /// A kernel step's failure, `context` before its cause: a panic the solidcore wrapper caught
    /// (its kernel replaced by a fresh one) stays an internal error ([`KernelError::Internal`]),
    /// so the engine reports it as one; any other error of the wrapper is the operation's failure
    /// with that error kept whole ([`KernelError::Wrapper`]), and any other cause the operation's
    /// failure in its words.
    pub(crate) fn smlib(context: impl std::fmt::Display, e: impl Cause) -> KernelError {
        match (e.panic(), e.wrapper()) {
            (Some(m), _) => KernelError::Internal(format!("{context}: {m}")),
            (None, Some(error)) => KernelError::Wrapper { call: context.to_string(), error: call_error(error), note: String::new() },
            (None, None) => KernelError::Failed(format!("{context}: {e}")),
        }
    }

    /// The words after "the operation failed: " of the operation's failure:
    /// [`KernelError::Failed`]'s, or a failed call of the solidcore wrapper's
    /// ([`KernelError::Wrapper`]). `None` for any other error.
    pub fn failed_words(&self) -> Option<String> {
        match self {
            KernelError::Failed(m) => Some(m.clone()),
            KernelError::Wrapper { call, error, note } => Some(wrapper_words(call, error, note)),
            _ => None,
        }
    }

    /// The operation's failure ([`KernelError::Failed`], [`KernelError::Wrapper`]) with `words`
    /// said after its own; a failed wrapper call keeps its error whole. Any other error as it is.
    #[must_use]
    pub fn failed_and(self, words: &str) -> KernelError {
        match self {
            KernelError::Failed(m) => KernelError::Failed(m + words),
            KernelError::Wrapper { call, error, note } => KernelError::Wrapper { call, error, note: note + words },
            e => e,
        }
    }

    /// [`Self::failed_and`] for a refusal of the input or the size as well, and for a fold, which
    /// says `words` after its operation. It keeps its kind and its code ([`failure::code_for`]).
    #[must_use]
    pub fn and_said(self, words: &str) -> KernelError {
        let code = failure::code_for(&self);
        let error = match self {
            KernelError::Invalid(m) => KernelError::Invalid(m + words),
            KernelError::TooLarge(m) => KernelError::TooLarge(m + words),
            KernelError::WallFolds { op, largest, at } => KernelError::WallFolds { op: op + words, largest, at },
            e => e.failed_and(words),
        };
        failure::remember(error, code)
    }

    /// The status a failed call of the solidcore wrapper ([`KernelError::Wrapper`]) stands for,
    /// as [`call_error`] read it from the wrapper's error. `None` for a wrapper error that names
    /// none, and for every other error.
    pub fn wrapper_status(&self) -> Option<i32> {
        let KernelError::Wrapper { error, .. } = self else { return None };
        error.status
    }

    /// The largest fitting size in mm named by a [`KernelError::TooLarge`] refusal, if any.
    pub fn largest_fit(&self) -> Option<f64> {
        match self {
            KernelError::TooLarge(why) => blend::named_fit(why),
            _ => None,
        }
    }

    /// The typed largest fitting size named by a [`KernelError::TooLarge`] refusal, if any.
    pub fn blend_fit(&self) -> Option<BlendFit> {
        match self {
            KernelError::TooLarge(why) => blend::named_blend_fit(why),
            _ => None,
        }
    }
}

/// The native kernel call running right now (SMLib), for crash reports.
pub fn native_call_in_flight() -> Option<String> {
    solidcraft_smlib::current_call()
}

thread_local! {
    static GUARDED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Is this thread inside [`guard`], an SMLib call or the mesher's own guard? (A panic now will be
/// caught and turned into an error; the engine's crash reports mark it recovered.)
pub fn guarded() -> bool {
    GUARDED.with(std::cell::Cell::get) > 0 || solidcraft_smlib::in_call() || solidcore_tess::guarded()
}

/// A panic inside a solidcore call, caught there and reported as the kernel's internal error
/// ([`KernelError::Internal`]): the crash-report check (`diagnostics.crash_test`'s kernel mode).
pub fn crash_test() -> Result<()> {
    solidcraft_smlib::crash_test().map_err(|e| KernelError::smlib("crash test", e))
}

/// Is this thread a Rayon pool thread?
///
/// Pool workers do not inherit the calling thread's [`guarded`] flag. Crash reports use this so
/// a panic there during a command is held with that command, instead of being written at once.
/// The browser build has no pool.
pub fn on_pool_thread() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        rayon::current_thread_index().is_some()
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

/// Panic on a Rayon worker and catch it here, as parallel meshing does: the worker runs the
/// panic hook, then the panic resumes on this thread inside [`guard`] and becomes
/// [`KernelError::Internal`].
///
/// `diagnostics.crash_test` mode `worker` uses this. Not a modelling operation.
#[doc(hidden)]
pub fn crash_test_worker_panic(message: &str) -> Result<()> {
    let caught = catch_worker_panic(message)?;
    guard("crash test", || match caught {
        Ok(()) => Ok(()),
        Err(payload) => std::panic::resume_unwind(payload),
    })
}

/// Panic on a Rayon worker and resume that panic on this thread, outside [`guard`].
///
/// `diagnostics.crash_test` mode `worker_raw` uses this. Not a modelling operation.
#[doc(hidden)]
pub fn crash_test_worker_panic_raw(message: &str) -> Result<()> {
    let caught = catch_worker_panic(message)?;
    match caught {
        Ok(()) => Ok(()),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

/// Run `message` as a panic on a private one-thread pool and return what the worker caught.
/// The panic hook runs on that worker before this returns.
#[allow(clippy::panic)]
fn catch_worker_panic(message: &str) -> Result<std::thread::Result<()>> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = message;
        Err(KernelError::Failed("no worker pool in this build".into()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let message = message.to_string();
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .thread_name(|i| format!("solidcraft-kernel-{i}"))
            .build()
            .map_err(|e| KernelError::Failed(format!("cannot start worker: {e}")))?;
        let (tx, rx) = std::sync::mpsc::channel();
        pool.spawn(move || {
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                std::panic::panic_any(message);
            }));
            let _ = tx.send(caught);
        });
        rx.recv().map_err(|_| KernelError::Failed("worker ended without a result".into()))
    }
}

/// Run vendored kernel code, converting a panic into an error.
pub fn guard<T>(what: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    struct Depth;
    impl Drop for Depth {
        fn drop(&mut self) {
            GUARDED.with(|g| g.set(g.get().saturating_sub(1)));
        }
    }
    GUARDED.with(|g| g.set(g.get() + 1));
    let depth = Depth;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    drop(depth);
    match r {
        Ok(r) => r,
        Err(p) => {
            let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            log::warn!("kernel panic in {what}: {msg}");
            Err(KernelError::Internal(format!("{what}: {msg}")))
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod trimmed_face_mesh_tests;

// A second kernel compiled in beside solidcore, for measurement (`backend-occt`): choosing it.
#[cfg(feature = "backend-occt")]
pub use route::foreign;

/// The selected geometry backend for this process, including the opt-in measurement backend and
/// the loopback (`SOLIDCRAFT_KERNEL=loopback`): its bodies are stored in its own form, so the
/// caches it writes are its own, never solidcore's.
pub fn active_backend() -> &'static str {
    #[cfg(feature = "backend-occt")]
    {
        foreign::kernel().name()
    }
    #[cfg(not(feature = "backend-occt"))]
    {
        #[cfg(feature = "backend-loopback")]
        if loopback::on() {
            return loopback::NAME;
        }
        "solidcore"
    }
}

/// Which kernels make this process's bodies, as a bug report, a crash report and the
/// diagnostics record it (`docs/design/kernel-layer.md` §5, "Bug and crash reports record the
/// kernel too"), the default route included: so triage knows which kernel made a body.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct KernelRoute {
    /// The route in words: "all solidcore" on the route every build we ship runs, else which
    /// kernel makes the bodies ("loopback", or "probe first, solidcore the rest").
    pub route: String,
    /// Each kernel on the route by name, with its version (the app's, for solidcore and the
    /// kernels the router builds in; the commit the report gives names their source).
    pub versions: std::collections::BTreeMap<String, String>,
}

impl KernelRoute {
    /// One line of a report's text: `Kernel: all solidcore (solidcore 0.57.0)`.
    pub fn line(&self) -> String {
        let versions: Vec<String> = self.versions.iter().map(|(name, version)| format!("{name} {version}")).collect();
        format!("Kernel: {} ({})", self.route, versions.join(", "))
    }
}

/// This process's [`KernelRoute`]: the backend it runs ([`active_backend`]) and the kernel the
/// composition root registered, if any.
pub fn kernel_route() -> KernelRoute {
    let built_in = env!("CARGO_PKG_VERSION").to_owned();
    let mut versions = std::collections::BTreeMap::from([("solidcore".to_owned(), built_in.clone())]);
    let backend = active_backend();
    if backend != "solidcore" {
        versions.insert(backend.to_owned(), built_in);
    }
    let routed = solidcraft_kernel_api::asked::route();
    let route = match route::held_kernel::registered() {
        Some((name, version)) => {
            versions.insert(name.0.to_owned(), version.unwrap_or_else(|| "unknown".to_owned()));
            // The route in words (which operations go where), its rest on this backend.
            let words = if routed.is_all_solidcore() { format!("{} first, solidcore the rest", name.0) } else { routed.words() };
            match words.strip_suffix("solidcore the rest") {
                Some(head) => format!("{head}{backend} the rest"),
                None => words,
            }
        }
        None if backend == "solidcore" => "all solidcore".to_owned(),
        // The loopback holds every body; Open CASCADE takes only the operations it supports.
        None if backend == "loopback" => backend.to_owned(),
        None => format!("{backend} first, solidcore the rest"),
    };
    KernelRoute { route, versions }
}

/// The route this process runs, as a design records it (`docs/design/kernel-layer.md` §5): each
/// operation not on solidcore by name, `*` for the kernel asked first for the rest
/// ([`solidcraft_kernel_api::route::Route::spelling`]). Empty on the all-solidcore route, so a
/// design built on it records nothing; a backend the router runs itself (the loopback, Open
/// CASCADE) is `*` then.
pub fn route_spelling() -> std::collections::BTreeMap<String, String> {
    let spelling = solidcraft_kernel_api::asked::route().spelling();
    match active_backend() {
        backend if spelling.is_empty() && backend != "solidcore" => std::collections::BTreeMap::from([("*".to_owned(), backend.to_owned())]),
        _ => spelling,
    }
}

/// A route a design records ([`route_spelling`]) in words, for what a report says: `all
/// solidcore` for an empty one.
pub fn route_spelling_words(spelling: &std::collections::BTreeMap<String, String>) -> String {
    solidcraft_kernel_api::route::Route::from_spelling(spelling).0.words()
}

/// The backend whose persistent geometry caches can be trusted. An experimental
/// process that explicitly changes kernels cannot safely label older geometry.
pub fn persistent_cache_backend() -> Option<&'static str> {
    #[cfg(feature = "backend-occt")]
    {
        foreign::cache_kernel().map(|k| k.name())
    }
    #[cfg(not(feature = "backend-occt"))]
    {
        Some(active_backend())
    }
}

/// Shared compile-time input: `tests/step-regressions/block_edge_off_its_face.step`.
pub const STEP_BLOCK_EDGE_OFF_ITS_FACE: &str =
    include_str!(concat!(env!("OUT_DIR"), "/package-inputs/tests/step-regressions/block_edge_off_its_face.step"));
/// Path for file-based readers of `tests/step-regressions/block_edge_off_its_face.step`.
pub const STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/block_edge_off_its_face.step");
/// Shared compile-time input: `tests/step-conformance/cylinder_seam.step`.
pub const STEP_CYLINDER_SEAM: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/tests/step-conformance/cylinder_seam.step"));
/// Path for file-based readers of `tests/step-conformance/cylinder_seam.step`.
pub const STEP_CYLINDER_SEAM_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-conformance/cylinder_seam.step");
/// Shared compile-time input: `tests/step-conformance/plate_100_holes.step`.
pub const STEP_PLATE_100_HOLES: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/tests/step-conformance/plate_100_holes.step"));
/// Path for file-based readers of `tests/step-conformance/plate_100_holes.step`.
pub const STEP_PLATE_100_HOLES_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-conformance/plate_100_holes.step");
/// Shared compile-time input: `tests/step-conformance/washer.step`.
pub const STEP_WASHER: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/tests/step-conformance/washer.step"));
/// Path for file-based readers of `tests/step-conformance/washer.step`.
pub const STEP_WASHER_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-conformance/washer.step");
