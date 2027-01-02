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
/// A body another kernel made, adopted as solidcore names its own (the router hands it here).
pub mod adopt;
pub mod assemble;
pub mod backend;
mod bar_ends;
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
pub mod carried_section;
pub mod checks;
/// solidcore's fillets and chamfers, made by solidcore: the router's (`crates/kernel`) ask a
/// registered kernel first.
pub use blend::{
    chamfer, chamfer_carrying_face, chamfer_end, chamfer_sides, chamfer_sides_carrying_face, fillet, fillet_each, fillet_removing, fillet_setback,
};
/// solidcore's primitives, made by solidcore: the router's (`crates/kernel`) ask a registered
/// kernel first.
pub use build::{box_solid, cylinder, sphere, torus, wedge};
/// solidcore's extrusions and revolutions, made by solidcore: the router's (`crates/kernel`) ask
/// a registered kernel first.
pub use build::{
    extrude, extrude_tapered, extrude_tapered_between, extrude_whole_sides, revolve, revolve_joining_arcs, revolve_whole, revolve_whole_sides,
};
/// solidcore's sweeps and lofts, made by solidcore: the router's (`crates/kernel`) ask a
/// registered kernel first.
pub use build::{
    loft, loft_end_frames, loft_regions, loft_regions_joined, loft_regions_shaped, loft_with_rails, loft_with_rails_joined, loft_with_rails_shaped,
    sweep, sweep_whole_sides, sweep_with,
};
pub use carried_section::{PathEnd, sweep_smooth};
pub use helix::{loft_sections_to_point, loft_to_point, loft_to_point_tangent, loft_to_point_with_rails, sweep_helix, sweep_helix_radial};
/// solidcore's shells, thickened sheets and face moves, made by solidcore: the router's
/// (`crates/kernel`) ask a registered kernel first.
pub use offset_backend::transform_face;
/// solidcore's boolean, made by solidcore: the router's (`crates/kernel`) asks a registered kernel
/// first.
pub use ops::boolean;
pub use ops::cut_in_turn;
pub use point_path::sweep_point_path_with;
pub use polyhedron::{draft, draft_faces, offset_faces, offset_faces_numbered, shell};
pub use prism::extrude_planar_regions;
/// solidcore's splits and trims, made by solidcore: the router's (`crates/kernel`) ask a
/// registered kernel first.
pub use splitface::{
    split_body, split_body_by_faces, split_body_by_sheet_where_it_cuts, split_body_not_continued, split_faces, split_faces_where_crossed,
    split_faces_with_map, touch_on_plane,
};
pub use surface_trim::trim_keep;
pub use surfaces::thicken;
pub use surfaces::{loft_sheet_end_frames, loft_shown};
pub use swept_volume::{swept_parts, swept_volume, swept_volume_along, swept_volume_direct};
pub use thicken_taper::thicken_tapered;
#[cfg(test)]
mod chamfer_sides_curved_tests;
#[cfg(test)]
mod closing_groups_tests;
mod continuity;
mod continuity_order;
#[cfg(test)]
mod coplanar_tests;
mod corner_g2;
mod crossing;
#[cfg(test)]
mod crossing_tests;
mod curvature_comb;
mod cylinder_clear;
#[cfg(test)]
mod datum_tests;
mod delete_face;
mod distance;
mod draft_corners;
mod eval_geometry;
pub mod exact;
mod extend_crossing;
mod face_debug;
mod face_flux;
#[cfg(test)]
mod face_source_tests;
mod faces_solid;
pub mod failure;
mod fair;
mod fill;
#[cfg(test)]
mod fillet_hole_corner_tests;
#[cfg(test)]
mod fillet_left_out_tests;
#[cfg(test)]
mod fillet_setback_tests;
mod form_cell;
pub mod revolve_plane;
pub mod rigor;
pub use solidcore_ops::form_curves;
mod freeform;
/// The kernel's count of polar boxes computed on this thread (a count of work, for tests).
pub use solidcore_ops::fuel::polar_boxes_built;
pub mod fuzz;
mod heal;
mod held;
mod held_kernel;
pub mod held_query;
mod helix;
pub mod history;
pub mod hlr;
mod hole_wall;
mod iges_in;
mod iges_out;
mod inset;
#[cfg(test)]
mod inset_tests;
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
mod issue_29693_tests;
#[cfg(test)]
mod issue_29710_tests;
#[cfg(test)]
mod issue_29879_tests;
#[cfg(test)]
mod issue_29948_tests;
#[cfg(test)]
mod issue_32240_tests;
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
pub use solidcore_ops::with_searched_sizes;
pub use solidcore_ops::with_voids_kept;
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
mod match_sheet;
mod matchsurf;
mod measure;
mod memory;
mod mesh_cache;
mod mesh_centres;
mod mesh_export;
mod meshbody;
#[cfg(test)]
mod modify_history_tests;
pub mod native;
pub mod neutral;
pub mod numbered;
pub mod offset;
mod offset_backend;
mod offset_curve;
#[cfg(test)]
mod offset_curve_tests;
pub mod ops;
#[cfg(test)]
mod outline_tests;
mod own_order;
mod par;
mod pull_side;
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
mod kernel_case;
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
pub mod record_geometry;
mod repair;
mod seam_ends;
#[cfg(test)]
mod seam_ends_tests;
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
mod step_crossing;
mod step_in;
mod step_out;
mod stitch_split;
mod surface_extend;
mod surface_extend_beside;
#[cfg(test)]
mod surface_extend_ends_tests;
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
mod sweep_faces;
#[cfg(test)]
mod sweep_faces_tests;
mod sweep_path;
#[cfg(test)]
mod sweep_rails_tests;
mod swept_face;
mod swept_volume;
pub use foot_blend::foot_blend_body;
mod text;
mod thicken_taper;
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
pub use blend::MAX_BLEND_EDGES;
pub use blend::SETBACK_AT_LEAST;
pub use blend::blend_edge_groups;
pub use blend::blend_edge_middles;
pub use blend::blend_edges;
pub use blend::blend_edges_along;
pub use blend::blend_too_large;
pub use blend::built_fit_note;
pub use blend::chamfer_angle_builds;
pub use blend::chamfer_max;
pub use blend::chamfer_max_why;
pub use blend::chamfer_sides_max_why;
pub use blend::fillet_g2;
pub use blend::fillet_g2_corners;
pub use blend::fillet_g2_corners_removing;
pub use blend::fillet_g2_with_g2_corners;
pub use blend::fillet_g2_with_g2_corners_removing;
pub use blend::fillet_least_setback;
pub use blend::fillet_max;
pub use blend::fillet_max_each;
pub use blend::fillet_max_each_by;
pub use blend::fillet_max_each_removing;
pub use blend::fillet_max_why;
pub use blend::fillet_two_distances;
pub use blend::largest_fit_note;
pub use blend::named_blend_fit;
pub use blend::named_fit;
pub use blend::names_largest_fit;
pub use blend::paired_riser_rounds;
pub use blend::scale_fit_note;
pub use blend::sewn_seam_changing_chamfer_side;
pub use blend::smooth_picks;
/// `[largest, asked]` of a carried-on round this thread built cut off at a sharp edge, forgetting it.
pub use blend::take_cut_off_round;
pub use blend::tangent_chain;
pub use blend::tangent_chain_beyond_points;
pub use blend::tangent_chain_closes;
pub use blend::tangent_chain_edges;
pub use blend::tangent_chains;
pub use blend::with_fit_note;
pub use blend::without_fit_note;
pub use blend::{ChamferCorner, FilletOverflow, chamfer_corner_scope, chamfers_as_before_scope, fillet_overflow_scope};
pub use blend_corner::fillet_radii;
pub use blend_variable::RadiusSpline;
pub use blend_variable::Taper;
pub use blend_variable::fillet_chord;
pub use blend_variable::fillet_chord_removing;
pub use blend_variable::fillet_hold_line;
pub use blend_variable::fillet_tapered;
pub use blend_variable::fillet_variable;
pub use blend_variable::fillet_variable_points;
pub use blend_variable::fillet_variable_spline;
pub use blend_variable::fillet_variable_spline_chain;
pub use blend_variable::fillet_variable_spline_chains;
pub use blend_variable::taper;
pub use body::Body;
pub use body::COLOUR_NAME_MAX;
pub use body::CapSignature;
pub use body::DISPLAY_ANGLE;
pub use body::DisplayShare;
pub use body::EdgeCurve;
pub use body::EdgeInfo;
pub use body::FaceInfo;
pub use body::FacePaint;
pub use body::FaceSource;
pub use body::MESH_MIN_ANGLE;
pub use body::MeshSpec;
pub use body::MeshTolerance;
pub use body::OUTLINE_TRIM_SAMPLES;
pub use body::Paint;
pub use body::PhysicalMaterial;
pub use body::PlanStats;
pub use body::PointClass;
pub use body::RayPick;
pub use body::Refusal;
pub use body::SectionNearest;
pub use body::ShapeLimit;
pub use body::SketchPlane;
pub use body::SurfaceKind;
pub use body::Unshaped;
pub use body::colour_name;
pub use body::display_tolerance;
pub use body::first_support_distance;
pub use body::leaves_support_edge;
pub use body::open_stretches_among;
pub use body::placed_mesh;
pub use body::record_curve_heap_bytes;
pub use body::straight_direction;
pub use body::transformed_plan;
pub use body::{CurvedFaces, FaceModes, PlanarFaces};
pub use body::{KernelFormMask, KernelForms, LetGoForm, WeakBodyIdentity};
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
pub use boundary_network::boundary_join_with;
pub use boundary_network::boundary_side_seams;
pub use boundary_network::boundary_surface;
pub use boundary_network::boundary_surface_noted;
pub use boundary_network::{adapt_boundary_guide, align_boundary_guide};
pub use bridge::Frame;
pub use bridge::blend_between;
pub use bridge::bridge;
pub use bridge::chain;
pub use bridge::chain_closes;
pub use bridge::curve_chain_of_edges;
pub use bridge::frames;
pub use bridge::frames_across;
pub use bridge::open_loop_of_edge;
pub use bridge::plain_blend;
pub use bridge::sample_grid;
pub use bridge::sew_blend;
pub use bridge::tangent_face_chain_and_undecided;
pub use bridge::tangent_face_chain_of_faces;
pub use build::BUILD_PARAMETER_LIMIT;
pub use build::PathSeg;
pub use build::SEAM_ANGLE;
pub use build::canonical_revolve_axis;
pub use build::half_planes_about;
pub use build::level_on_plane;
pub use build::offset_loop;
pub use build::path_nearest;
pub use build::path_plane_normal;
pub use build::path_polyline;
pub use build::path_polyline_at_planes;
pub use build::planar_face_record;
pub use build::plane_gap;
pub use build::plane_raised;
pub use build::plane_rise;
pub use build::revolve_about_axis;
pub use build::slab_sides;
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
pub use continuity_order::Construction;
pub use continuity_order::Continuity;
pub use continuity_order::ContinuityLevels;
pub use continuity_order::solidcore_levels;
pub use continuity_order::solidcore_shipped;
pub use corner_g2::CURVATURE_SHARE;
pub use corner_g2::DEFAULT_SETBACK_FACTOR;
pub use curvature_comb::CombTooth;
pub use curvature_comb::MAX_COMB_TEETH;
pub use curvature_comb::MIN_COMB_TEETH;
pub use curvature_comb::comb_edge_near;
pub use curvature_comb::edge_closest_point;
pub use curvature_comb::edge_comb;
pub use curvature_comb::edge_distance;
pub use curvature_comb::edge_middle;
pub use curvature_comb::edge_middle_offset;
pub use curvature_comb::face_min_radius;
pub use curvature_comb::iso_comb;
pub use delete_face::{Grown, Growth, delete_faces, delete_faces_grown, knowing_earlier_bodies};
pub use distance::BodyDistance;
pub use distance::DistanceShape;
pub use distance::GapSolid;
pub use distance::Members;
pub use distance::WHOLE_BODY_PROBE_FACES;
pub use distance::body_distance;
pub use distance::body_distance_from_mesh;
pub use distance::edges_closest;
pub use distance::faces_closest;
pub use distance::faces_within;
pub use distance::first_overlap;
pub use distance::interiors_disjoint;
pub use distance::overlap_out_of_bounds;
pub use distance::overlap_witness;
pub use distance::path_closest;
pub use distance::path_point_closest;
pub use distance::paths_closest;
pub use distance::penetration_at;
pub use distance::pieces_overlap;
pub use distance::point_closest;
pub use distance::point_farthest;
pub use distance::segment_closest;
pub use distance::solid_gap_at;
pub use distance::whole_body_overlap_contradicted;
pub use dome::dome;
pub use draft_corners::CornerFill;
pub use draft_corners::CornerOption;
pub use draft_corners::CornerRefusal;
pub use draft_corners::CornerReport;
pub use draft_corners::DraftCorner;
pub use draft_corners::draft_corners;
pub use eval_geometry::CurveGeometry;
pub use eval_geometry::FaceGeometry;
pub use eval_geometry::edge_geometry;
pub use eval_geometry::edge_wire_plane;
pub use eval_geometry::face_boundaries;
pub use eval_geometry::face_geometry;
pub use eval_geometry::face_parameter_span;
pub use eval_geometry::has_rectangular_trim;
pub use eval_geometry::trimmed_guides;
pub use face_debug::BlendKind;
pub use face_debug::CurveKind;
pub use face_debug::FaceDebug;
pub use face_debug::FaceKind;
pub use face_debug::SplineNet;
pub use face_debug::face_debug;
pub use face_debug::face_kinds;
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
pub use fill::crown_loop_sheet;
pub use fill::patch_edges_across;
pub use fill::patch_edges_crowned;
pub use fill::patch_edges_report;
pub use fill::patch_edges_with;
pub use fill::patch_loops_across_with;
pub use fill::patch_parts;
pub use fill::patch_path;
pub use held::RecordReadSite;
pub use held::RecordReads;
pub use held::record_reads;
pub use helix::HELIX_CURVE_MAX_TURNS;
pub use helix::MAX_HELIX_TURNS;
pub use helix::helix_curve;
pub use helix::require_unfolded_screw_section;
pub use hole_wall::{HoleWall, hole_wall, solid_along};
pub use iges_in::MAX_IGES_BYTES;
pub use iges_in::iges_import;
pub use iges_in::iges_native_system;
pub use iges_in::iges_native_system_bytes;
pub use iges_in::iges_to_step;
pub use iges_in::iges_to_step_bytes;
pub use iges_in::max_bytes as iges_max_bytes;
pub use iges_in::set_max_bytes as set_iges_max_bytes;
pub use iges_out::iges_export_bodies;
pub use iges_out::iges_export_bodies_with_curves;
pub use inset::inset_face;
pub use intersection::MeetingEdge;
pub use intersection::meeting_edges;
pub use iso::IsoLine;
pub use iso::MAX_ISO_COUNT;
pub use iso::iso_curves;
pub use iso::iso_grid;
pub use loft_blend::closed_loft;
pub use loft_blend::{loft_blend, loft_blend_strips};
pub use loft_centerline::loft_along_centerline;
pub use loft_centerline::loft_rail_runs_through_middles;
pub use loft_centerline::{loft_sheet_along_centerline, walls_of_loft};
pub use loft_rails::loft_rails_meet;
pub use loft_shape::{
    LoftArrowsGiven, LoftEndFrame, LoftLeave, LoftPoint, LoftShape, LoftShown, loft_arrow_angle, loft_end_arrows, loft_outline_lengths,
    loft_outline_place, loft_paired_points, loft_section_point, profile_curve_fraction, profile_curve_point,
};
pub use matchsurf::match_surface_with_warning;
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
pub use measure::turn_to_parallel;
pub use meshbody::MAX_TRIANGLES;
pub use meshbody::mesh_body;
pub use meshbody::mesh_body_with_fan_diagonals;
pub use meshbody::mesh_body_with_normals;
pub use meshbody::reduce_mesh;
pub use meshbody::reduce_mesh_with_cleanup;
pub use native::body_from_smlib;
pub use native::brep_record;
pub use native::encode_native_body;
pub use native::native_preview_mesh;
pub use native::shared_brep_record;
pub use native::smlib_body;
pub use native::{EncodedIdentity, encoded_identity};
pub use native::{RestoreHeld, decode_native_body, decode_native_body_with};
pub use offset::with_same_surface;
pub use offset_curve::FaceOffset;
pub use offset_curve::OffsetFrom;
pub use offset_curve::offset_on_face;
pub use offset_curve::offset_on_face_to;
pub use ops::BoolOp;
pub use ops::apart;
pub use ops::behind_planes;
pub use ops::behind_planes_with;
pub use ops::half_space;
pub use ops::half_space_body_sized;
pub use ops::half_space_body_sized_with;
pub use ops::half_space_part;
pub use ops::half_space_part_with;
pub use ops::half_space_with;
pub use ops::intersect_prism;
pub use ops::intersect_prism_with;
pub use ops::join_apart;
pub use ops::overlapping_piece_pairs;
pub use ops::place_matrix;
pub use ops::split_by_plane;
pub use ops::transform;
pub use ops::transform_matrix;
pub use ops::union_all;
pub use ops::union_apart;
pub use point_path::EdgeLine;
pub use point_path::PastFace;
pub use point_path::PointPath;
pub use point_path::PointPiece;
pub use point_path::SpaceBezier;
pub use point_path::Turning;
pub use point_path::along_path;
pub use point_path::curve_path;
pub use point_path::drop_path_onto_face;
pub use point_path::edge_line;
pub use point_path::edge_path;
pub use point_path::face_section_along;
pub use point_path::path_segs;
pub use point_path::piece_points;
pub use point_path::piece_spans;
pub use point_path::point_path_outline;
pub use point_path::point_path_points;
pub use point_path::point_path_points_at_planes;
pub use point_path::project_onto_face;
pub use point_path::project_onto_face_with_turns;
pub use point_path::project_past_face;
pub use point_path::project_path_onto_face;
pub use point_path::projection_folds;
pub use point_path::projection_hidden;
pub use point_path::sketch_record_curve;
pub use polybool::faceted_boolean;
pub use polyhedron::HalfSpace;
pub use polyhedron::convex_polyhedron;
pub use polyhedron::offset_solid;
pub use polyhedron::offset_tool;
pub use prism::PLANAR_FIT_TOL;
pub use prism::bridge_walls;
pub use prism::buffer_planar_path;
pub use prism::fill_channel;
pub use prism::fill_margin;
pub use prism::offset_planar_regions;
pub use prism::subtract_planar_openings;
pub use prism::{
    BoundaryLoop, InputBoundary, RegionWithHistory, parallel_faces, planar_faces_on, planar_regions_boolean, planar_regions_boolean_with_history,
    plane_section_regions, plane_section_regions_within, region_place, region_reach_lower, regions_overlap, section_measure,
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
pub use repair::repair;
pub use repair::{LooseFaces, SewnGap};
pub use sew::EdgeSpec;
pub use sew::FaceSpec;
pub use sew::MAX_CHAIN_POINTS;
pub use sew::SurfSpec;
pub use sew::sew;
pub use sew::sew_touching;
pub use sew::sew_touching_traced;
/// What [`chamfers_as_before_scope`] holds.
pub use solidcore_ops::ChamfersAsBeforeScope;
/// `[width, asked]` of a chamfer this thread built narrower than asked, forgetting it.
pub use solidcore_ops::blend::take_narrow_rim_chamfer;
pub use solidcore_ops::boolean::trim_and_union;
pub use solidcore_ops::edge_contacts::{EdgeOnFace, FlushEdges, SideEdges, flush_edges};
pub use solidcore_ops::error::{DomeRefusal, DomeShape};
pub use solidcore_ops::measure::angle_between_deg;
pub use solidcore_ops::measure::coaxial_overlap;
pub use solidcore_ops::measure::cone_radius;
pub use solidcore_ops::measure::distance_to_line;
pub use solidcore_ops::measure::frame_z_deviation;
pub use solidcore_ops::measure::rigid_pose_delta;
/// Variable rounds without the shorter ways past a nearly closed rim's ends, and what it holds.
pub use solidcore_ops::{NoOtherRunOnsScope, no_other_run_ons};
pub use solidcore_tess::DisplayGuide;
pub use solidcore_tess::DisplayGuidePoint;
pub use solidcore_tess::GuidedMesh;
/// SolidCraft's kernel interface: the trait each kernel's adapter implements, its operations,
/// inputs and errors.
pub use solidcraft_kernel_api as api;
pub use solidcraft_kernel_api::EdgeExact;
pub use solidcraft_kernel_api::FaceExact;
pub use solidcraft_kernel_api::body_values::BoundaryEdge;
pub use solidcraft_kernel_api::body_values::EdgeCurveKind;
pub use solidcraft_kernel_api::body_values::EdgeLines;
pub use solidcraft_kernel_api::body_values::MaterialSides;
pub use solidcraft_kernel_api::body_values::{SeamExtreme, SeamExtremes};
pub use solidcraft_kernel_api::measure::ParallelTurnError;
pub use solidcraft_kernel_api::op_values::{Contact, ContactKind, OpenStretch, RunArc};
pub use solidcraft_kernel_api::op_values::{Straight, StraightBy};
/// What [`chamfer_corner_scope`] holds.
pub use solidcraft_smlib::ChamferCornerScope;
/// What [`fillet_overflow_scope`] holds.
pub use solidcraft_smlib::OverflowScope as OverflowScopeHandle;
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

pub use extend_crossing::extension_crossings;
pub use kernel_case::traced_case;
pub use offset_backend::rounds_left_on_edges;
pub use rigor::with_rigor;
pub use seam_ends::{SeamEndsSetApart, seam_ends_rejoined, seam_ends_set_apart};
pub use solidcraft_kernel_api::OffsetCorners;
pub use solidcraft_kernel_api::OffsetKeptApart;
pub use solidcraft_kernel_api::OffsetsCross;
pub use solidcraft_kernel_api::op_values::ClosedLoftSection;
pub use solidcraft_kernel_api::{FurtherSide, OtherThere, ShortSides};
/// [`solidcraft_smlib::profiled`]: each solidcore-ops call's kernel profile, scoped per call
/// (feature `solidcore-profile`).
#[cfg(feature = "solidcore-profile")]
pub use solidcraft_smlib::profiled;
pub use splitface::face_split_extended;
pub use splitface::face_split_extended_with;
pub use splitface::face_split_if_on_face;
pub use splitface::has_cap_at;
pub use splitface::has_sweep_end_cap_at;
pub use splitface::split_at_facing_side;
pub use splitface::{FieldKind, PieceSides, split_piece_sides};
pub use splitface::{SplitTool, SweptCurve, curves3d_on_faces, curves3d_tool};
pub use step::step_export;
pub use step::step_export_with_face_ids;
pub use step_crossing::SolidcoreStepCrossing;
pub use step_in::FileMaterial;
pub use step_in::HealedBody;
pub use step_in::ImportCheckProgress;
pub use step_in::ImportCheckStage;
pub use step_in::ImportCheckWait;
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
pub use step_in::PartShape;
pub use step_in::ReadPmi;
pub use step_in::StepImport;
pub use step_in::StepMetadata;
pub use step_in::StepNode;
pub use step_in::StepReading;
pub use step_in::finish_kept_imports;
pub use step_in::forget_recent_step_imports;
/// The memory a STEP file may need, checked before it is opened to warn about it (#15588).
pub use step_in::p21::check_memory as step_check_memory;
pub use step_in::p21::check_uncertainty as step_check_uncertainty;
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
pub use step_in::records::record_note;
pub use step_in::records::records_digest;
pub use step_in::records::records_from_bodies;
pub use step_in::records::records_import;
pub use step_in::records::records_import_shared;
pub use step_in::records::records_import_shared_with_workers;
pub use step_in::records::records_noted;
pub use step_in::records::records_stating_their_gaps;
pub use step_in::records::records_text;
pub use step_in::set_import_store;
pub use step_in::step_cache_alive;
pub use step_in::step_import;
pub use step_in::step_import_of_design;
pub use step_in::step_import_selection_shared;
pub use step_in::step_import_selection_shared_mode;
pub use step_in::step_import_shared;
pub use step_in::step_import_shared_with_workers;
pub use step_in::step_import_shared_with_workers_mode;
pub use step_in::step_import_unchecked;
pub use step_in::step_orientation_errors;
pub use step_in::step_read_callout_text;
pub use step_in::step_read_pmi;
pub use step_in::step_validate;
pub use step_in::wait_for_kept_imports;
pub use step_in::with_import_store;
pub use step_out::ExportBody;
pub use step_out::ExportProduct;
pub use step_out::PmiDatum;
pub use step_out::PmiDatumRef;
pub use step_out::PmiDimension;
pub use step_out::PmiEdge;
pub use step_out::PmiFace;
pub use step_out::PmiFit;
pub use step_out::PmiItem;
pub use step_out::PmiMaterial;
pub use step_out::PmiMeasured;
pub use step_out::PmiQualifier;
pub use step_out::PmiSize;
pub use step_out::PmiTolerance;
pub use step_out::PmiToleranceKind;
pub use step_out::PmiVertex;
pub use step_out::PmiZone;
pub use step_out::SetCurve;
pub use step_out::StepExport;
pub use step_out::StepHeader;
pub use step_out::StepPmi;
pub use step_out::step_export_bodies;
pub use step_out::step_export_bodies_with_curves;
pub use step_out::step_export_bodies_with_face_ids;
pub use step_out::step_export_bodies_with_face_names;
pub use step_out::step_export_bodies_with_pmi;
pub use step_out::step_export_products;
pub use step_out::step_export_products_with_curves;
pub use step_out::{Ap242Edition, CurveSet, LengthUnit};
pub use stitch_split::stitch_split;
pub use stitch_split::stitch_split_with;
pub use surface_extend::ExtendLimit;
pub use surface_extend::ExtendMode;
pub use surface_extend::ExtendOptions;
pub use surface_extend::LAW_ANGLE_LIMIT;
pub use surface_extend::TANGENT_FOLLOWS_THE_SURFACE;
pub use surface_extend::extend_surface;
pub use surface_extend::extend_surface_growing_target;
pub use surface_extend::extend_surface_noted;
pub use surface_extend_beside::side_parted;
pub use surface_kind::AxialPiece;
pub use surface_kind::AxisSpread;
pub use surface_kind::CommonAxis;
pub use surface_kind::EdgeCircle;
pub use surface_kind::FaceLabel;
pub use surface_kind::FaceSurface;
pub use surface_kind::FaceSurfaceKind;
pub use surface_kind::RimCircle;
pub use surface_kind::RoundFeature;
pub use surface_kind::Terminal;
pub use surface_kind::TerminalKind;
pub use surface_kind::axial_face_section;
pub use surface_kind::circle_edge_at;
pub use surface_kind::common_axis;
pub use surface_kind::edge_circle;
pub use surface_kind::extended_levels;
pub use surface_kind::extended_rounds;
pub use surface_kind::face_cones;
pub use surface_kind::face_edge_indices;
pub use surface_kind::face_label;
pub use surface_kind::face_neighbours;
pub use surface_kind::face_surface;
pub use surface_kind::face_surface_kind;
pub use surface_kind::face_surface_kind_of_found;
pub use surface_kind::faces_about_axis;
pub use surface_kind::farthest_turn_about;
pub use surface_kind::like_features;
pub use surface_kind::meeting_levels;
pub use surface_kind::meeting_levels_on_axis;
pub use surface_kind::points_round_axis;
pub use surface_kind::revolved_face_section;
pub use surface_kind::rim_circle;
pub use surface_kind::same_exact_surface;
pub use surface_kind::same_face_record_surface;
pub use surface_kind::same_record_surface;
pub use surface_kind::same_surface;
pub use surface_kind::sweep_face_count;
pub use surface_kind::terminals;
pub use surface_kind::turns_about;
pub use surface_kind::walls_draft_to;
pub use surface_kind::weld_section_ends;
pub use surface_offset::{offset_surface, offset_surface_picks, offset_surface_with, offsets_that_cross};
pub use surface_replace::replace_matched_face;
pub use surface_replace::replace_matched_face_with;
pub use surface_ruled::Ruled;
pub use surface_ruled::RuledCorners;
pub use surface_ruled::RuledMode;
pub use surface_ruled::ruled_chain_edge_direction;
pub use surface_ruled::ruled_far_handles;
pub use surface_ruled::ruled_surface;
pub use surface_ruled::ruled_surface_noted;
pub use surface_trim::SecondTrim;
pub use surface_trim::SheetTrimOps;
pub use surface_trim::ToNextEnd;
pub use surface_trim::TrimKeep;
pub use surface_trim::cut_to_next;
pub use surface_trim::extended_to_meet;
pub use surface_trim::extrude_to_next;
pub use surface_trim::further_ends;
pub use surface_trim::kept_ends_to_meet;
pub use surface_trim::mutual_trim;
pub use surface_trim::mutual_trim_extending_first;
pub use surface_trim::mutual_trim_noted;
pub use surface_trim::mutual_trim_part;
pub use surface_trim::split_sheet_where_it_cuts;
pub use surface_trim::stop_at_bodies;
pub use surface_trim::trim;
pub use surface_trim::trim_dropped_keep;
pub use surface_trim::trim_sheet_keep;
pub use surface_trim::trim_sheet_keep_with;
pub use surface_trim::wall_to_next;
pub use surface_untrim::UntrimHoles;
pub use surface_untrim::untrim;
pub use surfaces::SpaceLoftPoint;
pub use surfaces::SpaceLoftSection;
pub use surfaces::as_surface;
pub use surfaces::copy_faces;
pub use surfaces::extend;
pub use surfaces::extrude_sheet;
pub use surfaces::extrude_sheet_tapered;
pub use surfaces::extrude_sheet_whole_curves;
pub use surfaces::fill_closed_shells;
pub use surfaces::flat_space_region;
pub use surfaces::loft_section_closed;
pub use surfaces::loft_section_spans_plane;
pub use surfaces::loft_sheet;
pub use surfaces::loft_sheet_planar_g1;
pub use surfaces::loft_sheet_relimited;
pub use surfaces::loft_sheet_shaped;
pub use surfaces::loft_sheet_space_connected;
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
pub use surfaces::space_loft_curve_point;
pub use surfaces::space_loft_section_closed;
pub use surfaces::space_loft_section_meets;
pub use surfaces::stitch;
pub use surfaces::sweep_sheet;
pub use surfaces::sweep_sheet_point_path_whole_curves;
pub use surfaces::sweep_sheet_point_path_with;
pub use surfaces::sweep_sheet_points;
pub use surfaces::sweep_sheet_points_with;
pub use surfaces::sweep_sheet_whole_curves;
pub use surfaces::sweep_sheet_with;
pub use surfaces::thicken_opposite_sides;
pub use surfaces::thicken_opposite_sides_with;
pub use surfaces::unstitch;
pub use surfaces::unstitch_edges;
pub use surfaces::{
    check_round_picks, faces_crossed_from, rounded_parts, rounded_parts_land_on_faces, sewn_along_whole_edges, sewn_beside_shared_edge, sewn_seams,
    stitch_distance,
};
pub use surfaces::{loft_edge_section, loft_sheet_merge_tangent};
pub use surfaces::{loft_space_paired, loft_space_shown};
pub use sweep_faces::{PATH_ON_FACES, sweep_over_faces, sweep_over_faces_point_path};
pub use sweep_path::RailFit;
pub use sweep_path::SweepOptions;
pub use sweep_path::SweepOrientation;
pub use sweep_path::sweep_path;
pub use sweep_path::sweep_path_with;
pub use tolerance_heal::CurveCuspHeal;
pub use tolerance_heal::GapRepair;
pub use tolerance_heal::HealFailure;
pub use tolerance_heal::HealPreferenceForTests;
pub use tolerance_heal::LoopHeal;
pub use tolerance_heal::SeamHeal;
pub use tolerance_heal::ToleranceHeal;
pub use tolerance_heal::heal_curve_cusps;
pub use tolerance_heal::heal_preference_for_tests;
pub use tolerance_heal::heal_tolerance_defects;
pub use tolerance_heal::heals_tolerance_defects;
pub use tolerance_heal::set_heals_tolerance_defects;
pub use topo::CylinderFace;
pub use topo::CylinderStart;
pub use topo::RunningOn;
pub use topo::TopoCounts;
pub use topo::cone_face;
pub use topo::cylinder_between_rims;
pub use topo::cylinder_end_at;
pub use topo::cylinder_face;
pub use topo::cylinder_face_at;
pub use topo::cylinder_start_at;
pub use topo::material_in_ring;
pub use topo::merged_topology;
pub use topo::running_on_vertices;
pub use topo::seam_face_pairs;
pub use topo::seam_flags;
pub use topo::whole_edge;
#[doc(hidden)]
pub use tspline::TensorSurface;
pub use tspline::fitted_nurbs_region_sheet;
pub use tspline::fitted_nurbs_sheet;
pub use tspline::nurbs_region_sheet;
pub use tspline::nurbs_region_sheet_with_planar_support;
pub use tspline::nurbs_sheet;
pub use tspline::tspline_sheet;
pub use validation::CheckFailure;
pub use validation::Checked;
pub use validation::FailedTest;
pub use validation::KeptCheck;
pub use validation::NotChecked;
pub use validation::NotedFolds;
pub use validation::Recorded;
pub use validation::Validation;
pub use validation::check_kept;
pub use validation::detach_kept;
pub use validation::failing_check;
pub use validation::is_result_only_check_refusal;
pub use validation::kept_check_intact;
pub use validation::not_recordable;
pub use validation::noted_folds;
pub use validation::validating;
pub use validation::validating_recorded;
pub use validity::SmlibCheck;
pub use validity::Validity;
pub use validity::blend_attempts_jsonl;
pub use validity::largest_gap;
pub use validity::smlib_dump_dir;
pub use validity::validity;
pub use vertex_chamfer::chamfer_vertices;

pub(crate) use solidcraft_kernel_api::error::{BREP_COORDINATE_CEILING, wrapper_words};
/// The application's error, kernel-api's ([`solidcraft_kernel_api::error`]): solidcore's causes
/// turn into it here (`smlib_error`, `call_error`, `tess_error`).
pub use solidcraft_kernel_api::error::{KernelError, Result};

/// A failed call of the solidcore wrapper as the interface keeps it ([`KernelError::Wrapper`]):
/// its words, and what a caller acts on: whether the operation failed without a size or input to
/// change ([`solidcraft_smlib::Error::is_failed_operation`]), and why an offset was refused.
pub(crate) fn call_error(error: &solidcraft_smlib::Error) -> solidcraft_kernel_api::CallError {
    use solidcraft_smlib::Error as SmError;
    let offset = match error {
        SmError::Refused(refusal) | SmError::RefusedWithDiagnostic { refusal, .. } => offset_cause(refusal),
        _ => None,
    };
    // The face is the adapter's to name, in the record's numbering ([`crate::offset_backend`]).
    solidcraft_kernel_api::CallError { words: error.to_string(), operation_failed: error.is_failed_operation(), offset, face: None }
}

/// The interface's cause of solidcore's refusal to move faces, for those it names.
fn offset_cause(refusal: &solidcore_ops::Error) -> Option<solidcraft_kernel_api::OffsetCause> {
    use solidcore_ops::error::{OffsetRefusal as Why, Unsoundness};
    use solidcraft_kernel_api::OffsetCause as Cause;
    let solidcore_ops::Error::OffsetRefused { why, .. } = refusal else { return None };
    Some(match why {
        Why::FaceCloses { .. } => Cause::FaceCloses,
        Why::EdgeVanishes { .. } => Cause::EdgeVanishes,
        Why::LoopsCross { .. } | Why::Unsound { what: Unsoundness::LoopCrossesItself } => Cause::LoopsCross,
        Why::LoopGapUncertified | Why::LoopGapOpen { .. } => Cause::LoopGap,
        Why::Unsound { what: Unsoundness::Check { .. } } => Cause::FailsCheck,
        Why::Unsound { what: Unsoundness::NotManifoldSolid } => Cause::NotManifold,
        _ => return None,
    })
}

/// Most guide rails a loft takes: kernel-api's, so every build names it.
pub use solidcraft_kernel_api::op_values::MAX_LOFT_RAILS;

/// The mesher's error as the kernel's: the same words.
pub(crate) fn tess_error(e: solidcore_tess::TessError) -> KernelError {
    match e {
        solidcore_tess::TessError::Invalid(m) => KernelError::Invalid(m),
        solidcore_tess::TessError::Failed(m) => KernelError::Failed(m),
        solidcore_tess::TessError::Internal(m) => KernelError::Internal(m),
        e @ solidcore_tess::TessError::TooManyVertices { .. } => KernelError::TooLarge(e.to_string()),
    }
}

/// Why a kernel step failed: a message, or an error of the solidcore wrapper, which may be a
/// panic the wrapper caught ([`solidcraft_smlib::Error::Internal`]).
pub(crate) trait Cause: std::fmt::Display {
    /// The panic's message, when the cause is one.
    fn panic(&self) -> Option<&str> {
        None
    }

    /// The wrapper's error, when the cause is one: [`smlib_error`] keeps it whole.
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
impl Cause for solidcore_ops::eval_surface::EvalError {}
impl<T: Cause + ?Sized> Cause for &T {
    fn panic(&self) -> Option<&str> {
        (**self).panic()
    }

    fn wrapper(&self) -> Option<&solidcraft_smlib::Error> {
        (**self).wrapper()
    }
}

/// Whether the wrapper's error `e` is work that was stopped (cancelled, or out of fuel) rather
/// than an answer about the input ([`solidcraft_smlib::Error::is_stopped`]); a call made inside
/// another stays a failure, as for [`crate::body::ops_stopped`].
pub(crate) fn smlib_stopped(e: &solidcraft_smlib::Error) -> bool {
    e.is_stopped()
}

/// A kernel step's failure, `context` before its cause: a panic the solidcore wrapper caught
/// (its kernel replaced by a fresh one) stays an internal error ([`KernelError::Internal`]),
/// so the engine reports it as one; work that was stopped ([`smlib_stopped`]) is
/// [`KernelError::Stopped`], so the caller passes it on; any other error of the wrapper is the
/// operation's failure with that error kept whole ([`KernelError::Wrapper`]), and any other
/// cause the operation's failure in its words.
pub(crate) fn smlib_error(context: impl std::fmt::Display, e: impl Cause) -> KernelError {
    match (e.panic(), e.wrapper()) {
        (Some(m), _) => KernelError::Internal(format!("{context}: {m}")),
        // Stopped work is no answer: passed on as a stop, in the words the wrapper's error had.
        (None, Some(error)) if smlib_stopped(error) => KernelError::Stopped(format!("{context}: {error}")),
        (None, Some(error)) => KernelError::Wrapper { call: context.to_string(), error: call_error(error), note: String::new() },
        (None, None) => KernelError::Failed(format!("{context}: {e}")),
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
    solidcraft_smlib::crash_test().map_err(|e| crate::smlib_error("crash test", e))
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

// Open CASCADE compiled in beside solidcore, for measurement (`backend-occt`): the exchange the
// router's `foreign` calls when it chooses that kernel.
#[cfg(feature = "backend-occt")]
pub mod occt_exchange;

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
