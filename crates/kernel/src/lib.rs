//! The B-rep kernel boundary.
//!
//! Everything SolidCraft does with solids goes through this crate: building bodies from planar
//! regions (extrude, revolve) and primitives, booleans, fillets and chamfers, tessellation,
//! measurement and STEP export and import. The implementation calls the scx kernel directly
//! ([`scx`]); every B-rep body is one scx holds.
//!
//! Kernel work runs under [`guard`]: a panic inside it becomes a [`KernelError::Internal`]
//! instead of taking the application down.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod area_samples;
mod dome;
mod edge_rests;
mod face_boundary;
mod face_set;
pub mod lip_refusal;
pub use lip_refusal::LipRefusal;

/// The refusal of a sweep whose walls fold through themselves round a bend tighter than its
/// profile reaches, used other than as a cut (a join, an intersect or a new body): only a cut
/// takes such a sweep (`scx_paths::combine_folded`, sc-911 G16).
pub const FOLDED_SWEEP: &str = "the swept body folds through itself where the path bends tighter than the profile reaches; use a smaller profile, a path with gentler bends, or a cut";
/// The refusal of a Boolean where a sphere's pole lies between two faces of the other body, more
/// than the resolution apart but nearer one of them than the resolution (scx
/// `BooleanUnsupported::PoleBetweenFaces`, PF6219): the error is located at the pole. The app's
/// catalog translates it by these words (`diagnostic.boolean_pole_between_faces`).
pub const POLE_BETWEEN_FACES: &str = "a sphere's pole lies between two faces of the other body and almost touches one of them, closer than the model's resolution; move one body a little so the pole clearly touches that face or clearly clears it";
mod arc_fit;
/// main's cad-geom `arc_plane` (#33073: a planar 3D-sketch loop keeps its exact arcs), app maths.
pub mod arc_plane;
pub mod assemble;
pub mod bead;
pub use arc_fit::fit_arcs;
mod carried_section;
mod joint_chain;
pub mod mesh_distance;
pub mod strip;
pub use carried_section::{PathEnd, sweep_smooth};
mod blend;
mod blend_corner;
mod blend_variable;
#[cfg(test)]
mod blend_wrong_way_tests;
pub mod body;
mod boolean_record;
mod boundary;
mod boundary_network;
mod bridge;
pub mod build;
pub mod cadir;
#[cfg(test)]
mod chamfer_sides_curved_tests;
mod checks;
#[cfg(test)]
mod contact_meshes_tests;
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
/// The scx kernel: bodies scx holds ([`scx::ScxBody`]) and the operations SolidCraft runs on it.
pub mod scx;
pub mod scx_values;
pub use scx_algo::geom::endpoint_incidence;
mod eval_geometry;
mod extend_crossing;
pub mod face_cross;
mod face_debug;
#[cfg(test)]
mod face_source_tests;
mod faces_solid;
pub mod failure;
mod fair;
mod feature_simplify;
mod fill;
#[cfg(test)]
mod fillet_hole_corner_tests;
#[cfg(test)]
mod fillet_setback_tests;
pub mod rigor;
pub mod sampled_check;
pub use scx_forms::curves as form_curves;
#[cfg(test)]
mod edge_of_three_tests;
mod flat_region;
mod flat_subdivide;
pub mod form_queries;
mod freeform;
pub mod fuzz;
mod heal;
mod helix;
pub mod history;
pub mod hlr;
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
mod matchsurf;
mod measure;
mod memory;
mod mesh_cache;
pub mod mesh_fit;
mod meshbody;
pub mod midsurface_ops;
#[cfg(test)]
mod modify_history_tests;
pub mod native;
pub mod nets;
pub mod numbered;
pub mod offset;
mod offset_backend;
mod offset_curve;
#[cfg(test)]
mod offset_curve_tests;
pub mod ops;
#[cfg(test)]
mod outline_tests;
mod oversize;
mod par;
#[cfg(test)]
mod split_cone_tests;
#[cfg(test)]
mod split_curves3d_tests;
pub use memory::{available_memory_bytes, with_available_memory_for_test};
pub use mesh_cache::with_last_display_face_refused_for_test;
pub use par::KERNEL_STACK;
pub use par::for_each_on_threads;
pub use par::kernel_thread;
pub use par::map_on_threads;
pub use par::map_with_local_pools;
pub use sampled_display::{SampledDisplay, plan_heap_bytes};
/// main's cad-geom `axis_geom` (#36071: contact of analytic faces; #34811: 3D Line's axis snap), app maths.
pub mod axis_geom;
/// main's cad-geom `affine` (#33332: a body's box against a plane and in its canonical pose), app maths.
pub mod box_pose;
/// main's cad-geom `buffer` (#33402: a solder mask's openings; #30481 KiCad pads), app maths.
pub mod buffer;
/// main's cad-geom `cage_limit` (#36222: which rule weighs a control of a Form's cage), over scx's weights.
pub mod cage_limit;
/// main's cad-geom `cage_profile` (Forms: a cage extruded or revolved from a profile), app maths.
pub mod cage_profile;
/// main's cad-geom `dimension_snap` (#29986: a drawing dimension dragged on paper), app maths.
pub mod dimension_snap;
#[cfg(test)]
mod display_plan_tests;
mod foot_blend;
/// main's cad-geom `in_line` (#32542: extension lines in line with an edge on paper), app maths.
pub mod in_line;
/// main's cad-geom `junction` (sheet metal: where two bends of a split edge meet, flat), app maths.
pub mod junction;
/// main's cad-geom `mesh_radius` (a triangle mesh's least radius of curvature), app maths.
pub mod mesh_radius;
/// main's cad-geom `passing` (#41817: a member's section passing beside or across another), app maths.
pub mod passing;
#[cfg(test)]
mod pinch_tests;
mod placement;
#[cfg(test)]
mod planar_faces_tests;
mod planar_openings;
mod plane_fit;
pub mod point_path;
mod polybool;
mod polyhedron;
mod prism;
mod prism_curve;
mod prism_measure;
pub mod profile;
pub mod provenance;
/// main's cad-geom `raster` (#33455: a drawing drag's picture painted on the CPU as a GPU paints it), app maths.
pub mod raster;
mod ray_pick;
pub mod record;
mod repair;
pub mod result_versions;
/// Revolve-to-plane: the sweep angle's values, and its decision (unported).
pub mod revolve_plane;
pub mod route;
pub mod same_solid;
mod sampled_display;
mod seam_ends;
#[cfg(test)]
mod seam_ends_tests;
#[cfg(test)]
mod seam_faces_tests;
pub mod services;
mod sew;
/// main's cad-geom `sheet_round` (sheet conversion: a round's angles and motions), app maths.
pub mod sheet_round;
/// main's cad-geom `sheet_section` (sheet conversion: clearance of flat and bent pieces cut by a plane), app maths.
pub mod sheet_section;
mod smooth_edges;
#[cfg(test)]
mod sphere_area_tests;
#[cfg(test)]
mod sphere_lens_tests;
pub mod splitface;
mod step;
mod step_in;
mod step_out;
pub mod step_pmi;
#[cfg(test)]
mod step_probe_tests;
mod stitch_split;
pub mod stop;
mod support;
mod surface_extend;
mod surface_extend_beside;
#[cfg(test)]
mod surface_extend_ends_tests;
mod surface_kind;
mod surface_offset;
mod surface_replace;
mod surface_ruled;
mod surface_trim;
mod surface_untrim;
pub mod surfaces;
mod sweep_api;
mod sweep_path;
#[cfg(test)]
mod sweep_rails_tests;
mod sweeps;
#[cfg(test)]
mod sweeps_tests;
mod swept_volume;
#[cfg(test)]
mod test_repro;
/// main's cad-geom `torus_view::tangents_along` (a drawing's overall size to a round), app maths.
pub mod torus_reach;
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
/// T-spline sheets, and the T-spline Surface feature's cage calls (main's router module).
pub mod tspline;
#[cfg(test)]
mod untouched_faces_tests;
mod validation;
mod validity;
mod vertex_chamfer;
pub mod view;
pub mod watch;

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
pub use blend::chamfer_angle_builds;
pub use blend::chamfer_max;
pub use blend::chamfer_max_why;
pub use blend::chamfer_sides_max_why;
pub use blend::edge_beside;
pub use blend::fillet_g2;
pub use blend::fillet_g2_corners;
pub use blend::fillet_g2_corners_removing;
pub use blend::fillet_g2_with_g2_corners;
pub use blend::fillet_g2_with_g2_corners_removing;
pub use blend::fillet_keep_edge;
pub use blend::fillet_least_setback;
pub use blend::fillet_max;
pub use blend::fillet_max_each;
pub use blend::fillet_max_why;
pub use blend::fillet_two_distances;
pub use blend::found_fit_note;
pub use blend::largest_fit_note;
pub use blend::named_blend_fit;
pub use blend::named_fit;
pub use blend::names_largest_fit;
pub use blend::paired_riser_rounds;
pub use blend::scale_fit_note;
pub use blend::sewn_seam_changing_chamfer_side;
pub use blend::smooth_picks;
pub use blend::tangent_chain;
pub use blend::tangent_chain_beyond_points;
pub use blend::tangent_chain_closes;
pub use blend::tangent_chain_edges;
pub use blend::tangent_chain_sampled;
pub use blend::tangent_chains;
pub use blend::with_fit_note;
pub use blend::without_fit_note;
pub use blend::{EdgeBeside, EdgeSought};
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
pub use blend_variable::fillet_variable_spline_along;
pub use blend_variable::fillet_variable_spline_chain;
pub use blend_variable::taper;
pub use body::Body;
pub use body::BodyQueries;
pub use body::COLOUR_NAME_MAX;
pub use body::CapSignature;
pub use body::ContactMeshes;
pub use body::DISPLAY_ANGLE;
pub use body::DisplayShare;
pub use body::EdgeCurve;
pub use body::EdgeCurveKind;
pub use body::EdgeInfo;
pub use body::EdgeLines;
pub use body::FaceInfo;
pub use body::FaceOrderTies;
pub use body::FacePaint;
pub use body::FaceSource;
pub use body::KernelForms;
pub use body::MESH_MIN_ANGLE;
pub use body::MeshSpec;
pub use body::MeshTolerance;
pub use body::OUTLINE_TRIM_SAMPLES;
pub use body::Paint;
pub use body::PhysicalMaterial;
pub use body::PlanStats;
pub use body::PointClass;
pub use body::RayPick;
pub use body::SeamExtreme;
pub use body::SeamExtremes;
pub use body::SectionNearest;
pub use body::ShapeLimit;
pub use body::SketchPlane;
pub use body::SurfaceKind;
pub use body::Unshaped;
pub use body::WeakBodyIdentity;
pub use body::colour_name;
pub use body::display_tolerance;
pub use body::placed_mesh;
pub use body::straight_direction;
pub use body::transformed_plan;
pub use body::{CurvedFaces, FaceModes, PlanarFaces};
pub use boolean_record::one_face_per_surface;
pub use boundary::Boundary;
pub use boundary::boundary_patch;
pub use boundary_network::BoundaryCurve;
pub use boundary_network::BoundaryNote;
pub use boundary_network::CurveSource;
pub use boundary_network::MAX_CHAIN_CURVES;
pub use boundary_network::MAX_EDGE_PICKS;
pub use boundary_network::MAX_NETWORK_CURVES;
pub use boundary_network::MAX_TANGENT_STRENGTH;
pub use boundary_network::MIN_TANGENT_STRENGTH;
pub use boundary_network::boundary_join;
pub use boundary_network::boundary_surface;
pub use boundary_network::boundary_surface_noted;
pub use bridge::Frame;
pub use bridge::blend_between;
pub use bridge::bridge;
pub use bridge::chain;
pub use bridge::chain_closes;
pub use bridge::closed_loft::{ClosedLoft, ClosedLoftSection, closed_loft};
pub use bridge::curve_chain_of_edges;
pub use bridge::frames;
pub use bridge::frames_across;
pub use bridge::open_loop_of_edge;
pub use bridge::sample_grid;
pub use bridge::tangent_face_chain_of_faces;
pub use build::BUILD_PARAMETER_LIMIT;
pub use build::PathSeg;
pub use build::SEAM_ANGLE;
pub use build::canonical_revolve_axis;
pub use build::half_planes_about;
pub use build::level_on_plane;
pub use build::offset_loop;
pub use build::path_polyline;
pub use build::path_polyline_at_planes;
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
pub use continuity_order::Construction;
pub use continuity_order::Continuity;
pub use continuity_order::ContinuityLevels;
pub use continuity_order::built_by;
pub use continuity_order::continuity_levels;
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
pub use distance::Members;
pub use distance::WHOLE_BODY_PROBE_FACES;
pub use distance::bodies_touch;
pub use distance::body_distance;
pub use distance::body_distance_measured;
pub use distance::edges_closest;
pub use distance::faces_closest;
pub use distance::faces_meet_within;
pub use distance::faces_near;
pub use distance::first_overlap;
pub use distance::interiors_disjoint;
pub use distance::interiors_disjoint_measured;
pub use distance::overlap_out_of_bounds;
pub use distance::overlap_too_thin_to_tell;
pub use distance::overlap_witness;
pub use distance::penetration_at;
pub use distance::pieces_overlap;
pub use distance::point_closest;
pub use distance::point_farthest;
pub use distance::recentred_pair;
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
pub use eval_geometry::BoundaryEdge;
pub use eval_geometry::CurveGeometry;
pub use eval_geometry::FaceGeometry;
pub use eval_geometry::PatchDistance;
pub use eval_geometry::edge_geometry;
pub use eval_geometry::edge_wire_plane;
pub use eval_geometry::face_boundaries;
pub use eval_geometry::face_geometry;
pub use eval_geometry::face_parameter_span;
pub use eval_geometry::has_rectangular_trim;
pub use eval_geometry::trimmed_guides;
pub use extend_crossing::extension_crossings;
pub use face_debug::{BlendKind, CurveKind, FaceDebug, FaceKind, SplineNet, face_debug, face_kinds};
pub use face_set::{FaceSetRefusal, FaceSetTool, face_set_tool};
pub use faces_solid::solid_from_faces;
pub use failure::ErrorCode;
pub use failure::location::{CornerStyleRefusal, FailureLocation, LocatedEntity};
pub use fair::FairCurve;
pub use fair::FairNet;
pub use fair::FairOptions;
pub use fair::FairReport;
pub use fair::MAX_FAIR_ITERATIONS;
pub use fair::MAX_FAIR_POINTS;
pub use fair::fair_curve;
pub use fair::fair_faces;
pub use fair::fair_net;
pub use fair::fair_surface;
pub use fill::PATCH_ANGLE_TOL_DEG;
pub use fill::PatchReport;
pub use fill::PatchSpec;
pub use fill::crown_loop_sheet;
pub use fill::patch_alone;
pub use fill::patch_edges_across;
pub use fill::patch_edges_crowned;
pub use fill::patch_edges_report;
pub use fill::patch_edges_with;
pub use flat_region::flat_space_region;
pub use helix::HELIX_CURVE_MAX_TURNS;
pub use helix::MAX_HELIX_TURNS;
pub use helix::helix_curve;
pub use helix::require_unfolded_screw_section;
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
pub use loft_blend::loft_blend;
pub use loft_centerline::loft_along_centerline;
pub use loft_centerline::loft_rail_runs_through_middles;
pub use loft_centerline::loft_sheet_along_centerline;
pub use loft_rails::loft_rails_meet;
pub use loft_shape::{
    LoftAngleRule, LoftArrowsGiven, LoftEndFrame, LoftLeave, LoftPoint, LoftShape, LoftShown, loft_arrow_angle, loft_end_arrows,
    loft_outline_lengths, loft_outline_place, loft_paired_points, loft_rail_chord, loft_section_point, profile_curve_fraction, profile_curve_point,
    space_loft_rail_chord,
};
pub use matchsurf::match_surface_with_warning as match_surface;
pub use matchsurf::seam_continuity;
pub use measure::BodyMeasure;
pub use measure::MASS_ACCURACY;
pub use measure::MassMeasure;
pub use measure::box_clear_behind_plane;
pub use measure::box_levels;
pub use measure::cut_taken_volume;
pub use measure::exact_mass_properties;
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
pub use measure::{SaidVolume, Unsaid, volume_to_say};
pub use measure::{faces_on_pull_plane, normals_past, pull_side_facts, settle_tangent};
pub use meshbody::MAX_TRIANGLES;
pub use meshbody::mesh_body;
pub use meshbody::mesh_body_with_fan_diagonals;
pub use meshbody::mesh_body_with_normals;
pub use meshbody::reduce_mesh;
pub use meshbody::reduce_mesh_with_cleanup;
pub use native::brep_body;
pub use native::brep_record;
pub use native::encode_native_body;
pub use native::native_preview_mesh;
pub use native::shared_brep_record;
pub use native::{EncodedIdentity, encoded_identity};
pub use native::{SavedBody, decode_native_body, decode_saved_body};
pub use offset::with_same_surface;
pub use offset_backend::{DraftFrom, KeptRounds, kept_rounds_scope};
pub use offset_curve::CurveSide;
pub use offset_curve::FaceOffset;
pub use offset_curve::OffsetFrom;
pub use offset_curve::OffsetToward;
pub use offset_curve::offset_on_face;
pub use offset_curve::offset_on_face_to;
pub use ops::BoolOp;
pub use ops::EndChamfer;
pub use ops::chamfer_end;
pub use ops::mirror_symmetric;
pub use oversize::{BeadFit, Oversize};
// The boolean with its operands' roles carried over (face sources, regularization protection,
// split lines), its watch's cancel and its profiler span; it runs `route::boolean` inside.
pub use bead::RunArc;
pub use build::loft_sections_to_point;
pub use ops::apart;
pub use ops::behind_planes;
pub use ops::boolean;
pub use ops::half_space;
pub use ops::half_space_body_sized;
pub use ops::half_space_part;
pub use ops::intersect_prism;
pub use ops::join_apart;
pub use ops::overlapping_piece_pairs;
pub use ops::place_matrix;
pub use ops::split_by_plane;
pub use ops::transform;
pub use ops::transform_matrix;
pub use ops::union_all;
pub use ops::union_apart;
pub use placement::COORDINATE_CEILING;
pub use planar_openings::{buffer_planar_path, offset_planar_regions, subtract_planar_openings};
pub use point_path::EdgeLine;
pub use point_path::PARALLEL_ANGLE;
pub use point_path::PathPiece;
pub use point_path::PointPath;
pub use point_path::SpaceBezier;
pub use point_path::SpaceLoftPoint;
pub use point_path::along_path;
pub use point_path::curve_path;
pub use point_path::directions_parallel;
pub use point_path::edge_line;
pub use point_path::edge_path;
pub use point_path::face_section_along;
pub use point_path::path_segs;
pub use point_path::point_path_outline;
pub use point_path::polyline_fraction_at;
pub use point_path::polyline_point_at;
pub use point_path::project_onto_face;
pub use point_path::projection_folds;
pub use point_path::sketch_record_curve;
pub use point_path::sketch_record_ellipse;
pub use point_path::sketch_record_spline;
pub use point_path::space_loft_curve_point;
pub use point_path::{PastFace, Turning, project_onto_face_with_turns, project_past_face, projection_hidden};
pub use polybool::faceted_boolean;
pub use polyhedron::HalfSpace;
pub use polyhedron::convex_polyhedron;
pub use polyhedron::offset_solid;
pub use polyhedron::offset_tool;
pub use polyhedron::shell_with_walls;
pub use prism::PLANAR_FIT_TOL;
pub use prism::bridge_walls;
pub use prism::fill_channel;
pub use prism::fill_margin;
pub use prism::parallel_faces;
pub use prism::section_measure;
pub use prism::{
    BoundaryLoop, InputBoundary, RegionWithHistory, planar_faces_on, planar_regions_boolean, planar_regions_boolean_with_history,
    plane_section_regions, plane_section_regions_within, region_place, region_reach_lower, regions_overlap,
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
pub use route::affine;
pub use route::axes::{revolution_axis, weld_section_ends};
pub use route::box_solid;
pub use route::chamfer;
pub use route::chamfer_carrying_face;
pub use route::chamfer_sides;
pub use route::chamfer_sides_carrying_face;
pub use route::curves;
pub use route::cut_in_turn;
pub use route::cylinder;
pub use route::developables;
pub use route::draft;
pub use route::draft_faces;
pub use route::draft_from;
pub use route::dxf;
/// A surface's point at a parameter and a display plan's mesh, as `solidcraft_kernel::evaluate`.
pub use route::evaluate;
pub use route::extrude;
pub use route::extrude_planar_regions;
pub use route::extrude_tapered;
pub use route::extrude_tapered_between;
pub use route::extrude_whole_sides;
pub use route::fillet;
pub use route::fillet_cornered;
pub use route::fillet_each;
pub use route::fillet_removing;
pub use route::fillet_setback;
pub use route::hatch;
pub use route::held_kernel;
/// Where lines meet: two lines' closest points, a line's plane crossing (scx's line solves).
pub use route::lines;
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
/// Edits of a mesh's points: shape keys, placements, mirrors (scx's `mesh_edit`), with main's
/// signatures.
pub use route::mesh_edit;
pub use route::offset_faces;
pub use route::offset_faces_numbered;
pub use route::offset_faces_said;
pub use route::planar;
pub use route::points;
pub use route::probe;
pub use route::profiles;
pub use route::projection;
pub use route::query;
pub use route::revolve;
pub use route::revolve_joining_arcs;
pub use route::revolve_joining_arcs_and_curves;
pub use route::revolve_whole;
pub use route::revolve_whole_sides;
pub use route::runtime;
pub use route::sections;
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
pub use route::tessellate;
pub use route::thicken;
pub use route::thicken_to;
pub use route::threads;
pub use route::torus;
pub use route::transform_face;
pub use route::transform_face_at;
pub use route::wedge;
pub use route::which;
pub use scx_bodyq::AxisSpan;
pub use scx_bodyq::MaterialSides;
pub use scx_bodyq::Near;
pub use scx_bodyq::ParallelTurnError;
pub use scx_bodyq::coaxial_overlap;
pub use scx_bodyq::turn_to_parallel;
pub use scx_bodyq::{EdgeOnFace, FlushArcs, FlushEdges, OpenStretch, SideArc, flush_arcs, flush_edges};
pub use scx_bodyq::{Straight, StraightBy};
/// The most two lumps of a body share ([`Body::lump_contacts`]).
pub use scx_brep::Contact;
pub use scx_local::{DomeRefusal, DomeShape, Profile as DomeProfile};
pub use scx_tess::DisplayGuide;
pub use scx_tess::DisplayGuidePoint;
pub use sew::EdgeSpec;
pub use sew::FaceSpec;
pub use sew::MAX_CHAIN_POINTS;
pub use sew::SurfSpec;
pub use sew::sew;
pub use sew::sew_touching;
pub use sew::sew_touching_traced;
/// Whether two directions agree within a cosine: main's `solidcraft_kernel` name for it.
pub use solidcraft_geom::measure::directions_aligned;
/// How far apart two curves of a path may end and start and still run on.
pub use solidcraft_kernel_api::PATH_JOIN;
/// The cosine between two directions of any length: main's `solidcraft_kernel` name for it.
pub use solidcraft_math::affine::direction_cosine;
pub use support::{leaves_support_edge, trim_and_union};
pub use sweeps::{folded_sweep_said, folded_sweep_words};
pub use swept_volume::{TURN_AXIS_INSIDE, TURN_CORNER, TURN_GAP, WHOLE_TURN_TILTED};
pub use swept_volume::{swept_parts, swept_volume_along, swept_volume_direct};

/// A display mesh whose triangle sides run along the guides ([`Body::mesh_with_guides`]).
#[derive(Clone, Debug, Default)]
pub struct GuidedMesh {
    /// The mesh, each triangle's face by its index in the body.
    pub mesh: solidcraft_geom::Mesh,
    /// Each guide's points in the order given: its stations and every mesh node between.
    pub guides: Vec<Vec<solidcraft_values::Vec3>>,
}

/// Where an edge is and what it is, under main's module name: each by its index in the body.
pub mod picks {
    pub use crate::{
        CombTooth, EdgeBeside, EdgeCircle, EdgeSought, comb_edge_near, edge_beside, edge_circle, edge_closest_point, edge_distance, edge_middle,
        edge_middle_offset, face_edge_indices,
    };
}

/// The Forms editor's screen maths and stepped factors, under main's module name.
pub mod form_maths {
    pub use crate::form_queries::view::{
        BoundsIndex, Projection, curve_hits, distance2, occludes, pixel_component, pixel_distance, pixel_segment_distance, ring_angle, segment_hit,
        visibility,
    };
    pub use crate::services::form_transform::quantise_factors;
    use solidcraft_geom::prelude::*;
    use solidcraft_values::Vec3;

    /// The signed component of `vector` along `direction`; for two unit directions, their alignment.
    #[must_use]
    pub fn component_along(vector: Vec3, direction: Vec3) -> f64 {
        vector.dot(direction)
    }
}

/// The plane questions of the midsurface feature with main's names and arguments: the nearness
/// scx asks for ([`midsurface_ops::Near`]) is taken from the question itself.
pub mod midsurface {
    pub use crate::midsurface_ops::{Error, OutwardPlane, PlanesAngle, onto_plane};

    /// The coincidence a question over `reach` mm is asked to (a millionth of it, never under a
    /// millionth of a millimetre), as Joints asks it.
    fn near(reach: f64) -> Result<crate::midsurface_ops::Near, Error> {
        crate::midsurface_ops::near((reach * 1e-6).max(1e-6), reach)
    }

    /// How far from `point` along `axis` the plane `on` lies; `None` where the axis runs along it.
    ///
    /// # Errors
    /// A plane, point or axis scx refuses.
    pub fn along_axis_to_plane(on: &OutwardPlane, point: [f64; 3], axis: [f64; 3]) -> Result<Option<f64>, Error> {
        let reach = on.point.iter().zip(point).map(|(a, b)| (a - b).abs()).fold(1.0, f64::max);
        crate::midsurface_ops::along_axis_to_plane(on, point, axis, &near(reach)?)
    }

    /// The angle between the planes `a` and `b`, from 0 (parallel) to a right angle.
    ///
    /// # Errors
    /// A normal that is not finite or of zero length.
    pub fn planes_angle(a: &OutwardPlane, b: &OutwardPlane) -> Result<PlanesAngle, Error> {
        crate::midsurface_ops::planes_angle(a, b, &near(1.0)?)
    }
}

/// A body's straight edges ([`Body::side_edges`]).
pub type SideEdges = Vec<scx_bodyq::SideEdge>;
/// SolidCraft's kernel interface: the trait each kernel's adapter implements, its operations,
/// inputs and errors (kernel-api's items), with the kernel case a report carries, which this
/// crate defines ([`KernelCase`]).
pub mod api {
    pub use crate::KernelCase;
    pub use solidcraft_kernel_api::*;
    /// The kernels a route names (main's `kernel_api::route`): the port has one, scx, and no
    /// route to choose; main's preference names solidcore, which this build does not have.
    pub mod route {
        /// main's shipped kernel, as its routes name it: not in this build ([`crate::held_kernel::offered`]
        /// never lists it).
        pub const SOLIDCORE: &str = "solidcore";
    }
}
/// Which of an edge's two faces a chamfer measures from ([`chamfer_sides`]): kernel-api's.
pub use solidcraft_kernel_api::FirstFace;
/// A wall Shell left thicker than asked ([`shell_with_walls`]): kernel-api's.
pub use solidcraft_kernel_api::ThickWall;
/// The facts about a body's faces against a pull: kernel-api's types.
pub use solidcraft_kernel_api::pull_side;
/// An offset wall's facts.
pub use solidcraft_kernel_api::{AxialExtent, OffsetWall, WallLimits, WallRelation, WallSide};
/// How Surface Offset moves faces across a sharp edge, and the faces it moved apart: kernel-api's.
pub use solidcraft_kernel_api::{OffsetCorners, OffsetKeptApart, OffsetsCross};
/// A body's planar faces parallel to a plane ([`parallel_faces`]).
pub use solidcraft_kernel_api::{ParallelFace, ParallelFaces};
/// The inner loops Untrim takes away: kernel-api's.
pub use solidcraft_kernel_api::{UntrimHoles, UntrimOuter};
/// A wall scan's question and answers (the probe's `wall_scan`, end-plate mating).
pub use solidcraft_kernel_api::{WallQuery, WallRun, WallScan, WallVerdict};

/// The kernel providing the sampled-path and cage queries for a pipe sweep: scx's pipe networks
/// (`scx_forms::pipe`, `crate::scx::pipe`).
///
/// # Errors
/// None in this build: scx answers every pipe query (the `Result` is main's signature).
pub fn pipe_geometry() -> Result<&'static dyn solidcraft_kernel_api::pipe::PipeGeometry> {
    Ok(&scx::ScxKernel)
}

/// A failed operation's kernel case: its name, its entry (`<name>.json`) and its operand records
/// (`<name>.bodies.json.gz`), and the failing call's stable code. The kernel that ran the operation
/// makes it ([`kernel_case`]); the application only carries the bytes, to a report whose box is
/// ticked.
#[derive(Clone, Debug, PartialEq)]
pub struct KernelCase {
    pub name: String,
    pub entry: Vec<u8>,
    pub bodies: Vec<u8>,
    pub code: Option<ErrorCode>,
}

impl KernelCase {
    /// The entry's file name.
    #[must_use]
    pub fn entry_name(&self) -> String {
        format!("{}.json", self.name)
    }

    /// The operand records' file name.
    #[must_use]
    pub fn bodies_name(&self) -> String {
        format!("{}.bodies.json.gz", self.name)
    }
}

/// The kernel case of the failure `run` gives ([`KernelCase`]): main traces the operation
/// through solidcore's rig. scx's rig entries are not written from SolidCraft yet, so this build
/// gives none, saying why.
///
/// # Errors
/// Always: no kernel case is traced through scx yet.
pub fn kernel_case<T, E: std::fmt::Display>(
    command: &str,
    commit: &str,
    run: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<KernelCase, String> {
    let _ = (command, commit, run);
    Err(scx::gaps::unported(scx::gaps::Gap::Helper, "a kernel case: the operation traced into a scx rig entry").to_string())
}
/// How the rounds made while the scope is held end on a curved face that stops at the wall under
/// them, as scx's `BlendOptions` takes it (scx PF6136, behaviour decision 182).
pub use scx::ops::blend::ends::{EndRulesScope, end_rules_not_used, end_rules_scope, offered_ends};
/// How this thread's equal chamfers close their corners while the scope is held, as scx's
/// `BlendOptions::chamfer_corner` (#14244).
pub use scx::ops::blend::{ChamferCornerScope, chamfer_corner_scope};
/// What this thread's chamfers on both edges of a flat narrower than the two leave of it while the
/// scope is held, as scx's `BlendOptions::chamfers_meet` (scx PF8849, behaviour decision 168).
pub use scx::ops::blend::{ChamfersMeetScope, chamfers_meet_scope};
/// The overflow this thread's fillets take while the scope is held, as scx's
/// `BlendOptions::edge_overflow`, and whether a blend made meanwhile kept an edge.
pub use scx::ops::blend::{FilletOverflowScope, fillet_overflow_scope};
pub use scx::ops::blend::{RoundEndScope, round_end_scope};

/// Main: `[width, asked]` of a chamfer this thread built narrower than asked, on a rim that leaves no
/// room for its whole width, forgetting it. scx builds a chamfer of the width asked or refuses it by
/// name, so there is none to tell of.
#[must_use]
pub fn take_narrow_rim_chamfer() -> Option<[f64; 2]> {
    None
}

/// What [`chamfers_as_before_scope`] holds: nothing to restore, as scx's chamfers have one way.
#[must_use = "the setting holds only while the scope is kept"]
#[derive(Debug)]
pub struct ChamfersAsBeforeScope;

/// Main: every chamfer this thread makes until the returned scope is dropped is made as chamfers
/// saved before their sizes were measured exactly were built, where `as_before` (a knife edge by
/// the ball). The port has no legacy chamfer: scx's chamfer measures a knife edge's distances
/// along its faces, as on any other edge, for every design (decision 90), so the scope changes
/// nothing.
pub fn chamfers_as_before_scope(as_before: bool) -> ChamfersAsBeforeScope {
    let _ = as_before;
    ChamfersAsBeforeScope
}

/// Why the kernel refused to move faces (a draft, a shell, an offset of faces), for a caller that
/// advises by the cause (main's `CallError::offset`). More get names of their own, so match it
/// with a wildcard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum OffsetCause {
    /// A face closes to nothing between the faces beside it as they move.
    FaceCloses,
    /// An edge closes to nothing: a vertex moves onto or past the edge's other end.
    EdgeVanishes,
    /// The moved faces' loops cross in a way the kernel does not resolve.
    LoopsCross,
    /// A gap in the moved faces' loops cannot be bridged within tolerance: two faces have no edge,
    /// or the faces round a corner no point, in common any more.
    LoopGap,
    /// The body built fails the kernel's check where its input did not.
    FailsCheck,
    /// The body built is not a manifold solid, as its input was.
    NotManifold,
}

/// The cause `e` names for a refusal to move faces ([`OffsetCause`]), carried with the place the
/// refusal names. scx's refusals of crossing loops, of a closed edge or an arc that shrinks to
/// nothing and of a cone past its apex say it; its refusal of a gap that does not close
/// says which of a vanished edge, a closed face and a gap it is (PF7212). A refusal with no cause
/// is passed on in the kernel's words.
#[must_use]
pub fn offset_cause(e: &KernelError) -> Option<OffsetCause> {
    match e {
        KernelError::Located(l) => l.at.cause,
        _ => None,
    }
}

/// What a constant round bigger than a face beside its edge does at that face's far edge
/// (#30466): kernel-api's value, the Fillet feature's setting.
pub use solidcraft_kernel_api::modelling::{
    AtPlate, BuiltEnds, ChamferCorner, ChamfersMeet, EndRule, EndRules, EndStyle, FilletOverflow, OfferedEnd, RoundEnd,
};
/// How rounds close where they meet at a vertex, for the whole blend and per corner.
pub use solidcraft_kernel_api::modelling::{CornerStyle, CornerStyles};
pub use stop::Stop;
/// A limit on the kernel work of a call (a count of work, the same on every machine): for work
/// that may go nowhere, stopped rather than left to run.
pub use stop::within_polls;

pub use route::runtime::stop_token;

pub use rigor::with_rigor;
pub use seam_ends::{SeamEndsSetApart, seam_ends_rejoined, seam_ends_set_apart};

/// `f`, with a round or chamfer it makes refused where it reaches a closed cavity, for a caller
/// that answers the refusal with a smaller or a tapered blend, which keeps the cavity closed for
/// the features after it (main's `with_voids_kept`, #34666; scx's `Voids::Keep`, PF7217). Outside
/// it a blend that reaches a closed cavity opens the cavity into its face.
pub fn with_voids_kept<T>(f: impl FnOnce() -> T) -> T {
    scx::ops::blend::within_voids(true, f)
}
pub use edge_rests::rounds_left_on_edges;
pub use route::split_body;
pub use route::split_body_by_faces;
pub use route::split_body_by_sheet_where_it_cuts;
pub use route::split_faces;
pub use route::split_faces_where_crossed;
pub use route::split_faces_with_map;
pub use route::trim_keep;
pub use splitface::face_split_extended;
pub use splitface::face_split_if_on_face;
pub use splitface::has_cap_at;
pub use splitface::has_sweep_end_cap_at;
pub use splitface::split_at_facing_side;
pub use splitface::split_body_not_continued;
pub use splitface::{FieldKind, PieceSides, split_piece_sides};
pub use splitface::{SplitTool, SweptCurve, curves3d_on_faces, curves3d_tool, touch_on_plane};
pub use step::step_export;
pub use step::step_export_with_face_ids;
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
pub use step_in::StepImport;
pub use step_in::StepMetadata;
pub use step_in::StepNode;
pub use step_in::StepReadAs;
pub use step_in::StepReading;
pub use step_in::finish_kept_imports;
pub use step_in::forget_recent_step_imports;
pub use step_in::frozen::records_frozen;
/// The memory a STEP file may need, checked before it is opened to warn about it (#15588).
pub use step_in::p21::check_memory as step_check_memory;
/// The largest STEP text the importer parses; `solidcraft_io::limits` keeps it at the limit in force (#13329).
pub use step_in::p21::max_bytes as step_max_bytes;
pub use step_in::p21::memory_to_spare as step_memory_to_spare;
pub use step_in::p21::parse as step_parse_p21;
pub use step_in::p21::set_max_bytes as set_step_max_bytes;
pub use step_in::p21::with_memory_to_spare as step_with_memory_to_spare;
pub use step_in::records::ImportRecords;
pub use step_in::records::NativeRecordBody;
pub use step_in::records::RecordBody;
pub use step_in::records::RecordMesh;
pub use step_in::records::RecordsDigest;
pub use step_in::records::SharedRecords;
pub use step_in::records::body_of_scx_record_text;
pub use step_in::records::record_note;
pub use step_in::records::records_digest;
pub use step_in::records::records_from_bodies;
pub use step_in::records::records_import;
pub use step_in::records::records_import_shared;
pub use step_in::records::records_import_shared_with_workers;
pub use step_in::records::records_noted;
pub use step_in::records::records_stating_their_gaps;
pub use step_in::records::records_text;
pub use step_in::records::scx_record_text;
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
pub use step_in::step_validate;
pub use step_in::wait_for_kept_imports;
pub use step_in::with_import_store;
pub use step_out::Ap242Edition;
pub use step_out::CurveSet;
pub use step_out::ExportBody;
pub use step_out::ExportProduct;
pub use step_out::SetCurve;
pub use step_out::StepExport;
pub use step_out::StepHeader;
pub use step_out::step_export_bodies;
pub use step_out::step_export_bodies_with_curves;
pub use step_out::step_export_bodies_with_face_ids;
pub use step_out::step_export_bodies_with_face_names;
pub use step_out::step_export_bodies_with_pmi;
pub use step_out::step_export_products;
pub use step_out::step_export_products_with_curves;
pub use step_pmi::PmiDatum;
pub use step_pmi::PmiDatumIds;
pub use step_pmi::PmiDatumRef;
pub use step_pmi::PmiDimension;
pub use step_pmi::PmiEdge;
pub use step_pmi::PmiFace;
pub use step_pmi::PmiFit;
pub use step_pmi::PmiItem;
pub use step_pmi::PmiMaterial;
pub use step_pmi::PmiMeasured;
pub use step_pmi::PmiQualifier;
pub use step_pmi::PmiSize;
pub use step_pmi::PmiTolerance;
pub use step_pmi::PmiToleranceKind;
pub use step_pmi::PmiVertex;
pub use step_pmi::PmiZone;
pub use step_pmi::ReadPmi;
pub use step_pmi::StepPmi;
pub use step_pmi::step_read_pmi;
pub use stitch_split::stitch_split;
pub use surface_extend::ExtendLimit;
pub use surface_extend::ExtendMode;
pub use surface_extend::ExtendNote;
pub use surface_extend::ExtendOptions;
pub use surface_extend::LAW_ANGLE_LIMIT;
pub use surface_extend::TANGENT_FOLLOWS_THE_SURFACE;
pub use surface_extend::extend_surface;
pub use surface_extend::extend_surface_growing_target;
pub use surface_extend::extend_surface_noted;
pub use surface_extend_beside::{SidePart, side_parted};
pub use surface_kind::AxialPiece;
pub use surface_kind::AxisSpread;
pub use surface_kind::CommonAxis;
pub use surface_kind::EdgeCircle;
pub use surface_kind::FaceLabel;
pub use surface_kind::FaceSurface;
pub use surface_kind::FaceSurfaceKind;
pub use surface_kind::RoundFeature;
pub use surface_kind::Terminal;
pub use surface_kind::TerminalKind;
pub use surface_kind::axial_face_section;
pub use surface_kind::common_axis;
pub use surface_kind::edge_circle;
pub use surface_kind::extended_levels;
pub use surface_kind::extended_rounds;
pub use surface_kind::face_edge_indices;
pub use surface_kind::face_label;
pub use surface_kind::face_neighbours;
pub use surface_kind::face_surface;
pub use surface_kind::face_surface_kind;
pub use surface_kind::faces_about_axis;
pub use surface_kind::like_features;
pub use surface_kind::meeting_levels;
pub use surface_kind::meeting_levels_on_axis;
pub use surface_kind::offset_sweep_faces;
pub use surface_kind::points_round_axis;
pub use surface_kind::revolved_face_section;
pub use surface_kind::same_exact_surface;
pub use surface_kind::same_face_record_surface;
pub use surface_kind::same_record_surface;
pub use surface_kind::same_surface;
pub use surface_kind::same_surface_bounded;
pub use surface_kind::sweep_face_count;
pub use surface_kind::sweep_faces;
pub use surface_kind::terminals;
pub use surface_kind::turns_about;
pub use surface_kind::walls_draft_to;
pub use surface_kind::{RimCircle, circle_edge_at, rim_circle};
pub use surface_offset::{offset_surface, offset_surface_with, offsets_that_cross};
pub use surface_replace::replace_matched_face;
pub use surface_ruled::Ruled;
pub use surface_ruled::RuledCorners;
pub use surface_ruled::RuledMode;
pub use surface_ruled::ruled_chain_ways;
pub use surface_ruled::ruled_far_handles;
pub use surface_ruled::ruled_surface;
pub use surface_ruled::ruled_surface_with;
pub use surface_trim::ToNextEnd;
pub use surface_trim::TrimKeep;
pub use surface_trim::UnprovedSide;
pub use surface_trim::extended_to_meet;
pub use surface_trim::further_ends;
pub use surface_trim::kept_ends_to_meet;
pub use surface_trim::mutual_trim;
pub use surface_trim::mutual_trim_noted;
pub use surface_trim::mutual_trim_noted_telling;
pub use surface_trim::mutual_trim_part_telling;
pub use surface_trim::note_unproved_sides;
pub use surface_trim::split_sheet_where_it_cuts;
pub use surface_trim::stop_at_bodies;
pub use surface_trim::trim;
pub use surface_trim::trim_dropped_keep;
pub use surface_trim::trim_sheet_keep;
pub use surface_trim::{FurtherSide, OtherThere, ShortSides};
pub use surface_trim::{extrude_to_next, wall_to_next};
pub use surface_untrim::untrim;
pub use surfaces::SheetFacings;
pub use surfaces::SpaceLoftSection;
pub use surfaces::as_surface;
pub use surfaces::closed_sheet_records_its_inside;
pub use surfaces::copy_faces;
pub use surfaces::every_face_shown;
pub use surfaces::extend;
pub use surfaces::extrude_sheet;
pub use surfaces::extrude_sheet_tapered;
pub use surfaces::extrude_sheet_whole_curves;
pub use surfaces::faces_turned_over;
pub use surfaces::fill_closed_shells;
pub use surfaces::loft_section_closed;
pub use surfaces::loft_section_spans_plane;
pub use surfaces::loft_sheet;
pub use surfaces::loft_sheet_planar_g1;
pub use surfaces::loft_sheet_shaped;
pub use surfaces::loft_sheet_space_connected;
pub use surfaces::loft_sheet_space_with_rails;
pub use surfaces::loft_sheet_space_with_rails_joined;
pub use surfaces::loft_sheet_space_with_rails_legacy_sides;
pub use surfaces::loft_sheet_square_ends;
pub use surfaces::loft_sheet_with_rails;
pub use surfaces::loft_sheet_with_rails_joined;
pub use surfaces::loft_sheet_with_rails_legacy_sides;
pub use surfaces::loft_space_paired;
pub use surfaces::loft_space_shown;
pub use surfaces::morph_surface;
pub use surfaces::patch_edges;
pub use surfaces::patch_edges_on_face;
pub use surfaces::patch_region;
pub use surfaces::remove_faces;
pub use surfaces::reverse_faces;
pub use surfaces::revolve_sheet;
pub use surfaces::revolve_sheet_legacy_sides;
pub use surfaces::revolve_sheet_whole_curves;
pub use surfaces::sheet_facings;
pub use surfaces::space_loft_section_closed;
pub use surfaces::space_loft_section_meets;
pub use surfaces::stitch;
pub use surfaces::stitch_at_requested_tolerance;
pub use surfaces::stitch_sheets;
pub use surfaces::stitch_sheets_at_requested_tolerance;
pub use surfaces::sweep_sheet;
pub use surfaces::sweep_sheet_point_path_whole_curves;
pub use surfaces::sweep_sheet_point_path_with;
pub use surfaces::sweep_sheet_points;
pub use surfaces::sweep_sheet_points_with;
pub use surfaces::sweep_sheet_whole_curves;
pub use surfaces::sweep_sheet_with;
pub use surfaces::unstitch;
pub use surfaces::{ThickenSide, thicken_opposite_sides};
pub use surfaces::{check_round_picks, face_pieces, faces_crossed_from, rounded_parts};
pub use surfaces::{loft_sheet_relimited, stitch_as_surface, stitch_order, stitch_ranked, unstitch_edges};
pub use surfaces::{sewn_along_whole_edges, sewn_meet, sewn_seams};
pub use sweep_path::RailFit;
pub use sweep_path::SweepControl;
pub use sweep_path::SweepOrientation;
pub use sweep_path::sweep_path;
pub use sweep_path::sweep_path_with;
pub use thicken_taper::{thicken_tapered, thicken_tapered_to};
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
pub use topo::CylinderStart;
pub use topo::EndOpening;
pub use topo::RunningOn;
pub use topo::TopoCounts;
pub use topo::cone_face;
pub use topo::cylinder_between_rims;
pub use topo::cylinder_end_at;
pub use topo::cylinder_face;
pub use topo::cylinder_face_at;
pub use topo::cylinder_start_at;
pub use topo::end_opening;
pub use topo::exact_cylinder_face;
pub use topo::material_in_ring;
pub use topo::merged_topology;
pub use topo::running_on_vertices;
pub use topo::seam_face_pairs;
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
pub use validation::NotedFolds;
pub use validation::Recorded;
pub use validation::Validation;
pub use validation::check_kept;
pub use validation::check_kept_since;
pub use validation::detach_kept;
pub use validation::detach_kept_since;
pub use validation::failing_check;
pub use validation::is_result_only_check_refusal;
pub use validation::kept_check_intact;
pub use validation::largest_gap;
pub use validation::not_recordable;
pub use validation::noted_folds;
pub use validation::signed_degrees;
pub use validation::take_check_warnings;
pub use validation::take_export_provenance;
pub use validation::take_feature_notes;
pub use validation::take_feature_notices;
pub use validation::take_warning_places;
pub use validation::validating;
pub use validation::validating_recorded;
pub use validation::warned_at;
pub use validation::warning_at;
pub use validation::{Checked, NotChecked};
pub use validation::{EndedWhat, FeatureNote, with_feature_notes};
pub use validation::{FeatureNotes, noted, renote};
pub use validation::{FullCheckReport, full_check_findings, full_check_report, with_full_check};
pub use validity::Validity;
pub use validity::validity;
pub use validity::{Crossing, crossing};
pub use vertex_chamfer::chamfer_vertices;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum KernelError {
    #[error("invalid input: {0}")]
    Invalid(String),
    /// A stored B-rep number failed the coordinate ceiling check.
    #[error("invalid input: {BREP_COORDINATE_CEILING}")]
    CoordinateCeiling,
    /// The half-space tool would exceed the extrusion builder's allowed reach: the plane is too
    /// far from the body. Callers word it for their command and the design's unit.
    #[error("the plane is out of range")]
    HalfSpaceOutOfRange,
    /// A revolve's profile lies on both sides of the axis: it reaches `past` mm past it, on the
    /// side it reaches less far, near the point `near` of the profile's plane. A caller that knows
    /// the design's unit words it with [`crossing_words`] (main's #36303).
    #[error("invalid input: {}", crossing_words_in_mm(*.past, *.near))]
    ProfileCrossesAxis { past: f64, near: [f64; 2] },
    #[error("the operation failed: {0}")]
    Failed(String),
    /// The contact query could not prove whether the bodies meet. Carries the query's bounds in
    /// words (main's #32820).
    #[error("the operation failed: {0}")]
    ContactUndecided(String),
    /// Work that stopped before it gave an answer: cancelled, out of budget, or a call made
    /// inside another. Not a refusal of the input: a caller passes it on rather than reading it
    /// as an answer. The same words as [`KernelError::Failed`] of the same words, so what a user
    /// reads is unchanged.
    #[error("the operation failed: {0}")]
    Stopped(String),
    /// A blend or other size too large for the geometry around it (a smaller size may work), or
    /// work past one of the kernel's caps. A refusal of the input, not a missing feature
    /// (decision 38 in `docs/scx-behaviour-decisions.md`).
    #[error("too large: {0}")]
    TooLarge(Oversize),
    /// A sheet loft whose strip between curve `curve` of section `section` and the same curve of
    /// the section after it has no area: the two lie on one straight line, so the skin through
    /// them is a line, not a surface (both counted from 0). With `column`, the skin is of a degree
    /// above 1 and passes through that curve of every section, so the whole column lies on the
    /// line (`section` is 0 then). Shown like any feature that isn't supported yet; a caller with
    /// another construction may build it that way (main's #32997).
    #[error("the operation failed: {}", strip_words(*.section, *.curve, *.column))]
    DegenerateStrip { section: usize, curve: usize, column: bool },
    /// The input's geometry refuses the operation, for the reason the kernel gives in its own
    /// words (a knife edge, faces that fold, a rail that grazes an edge): decision 38.
    #[error("refused: {0}")]
    Refused(String),
    /// What the kernel does not build yet.
    #[error("not supported yet: {0}")]
    Unsupported(String),
    /// Not ported to scx: `gap` names the missing piece (`docs/scx-gaps.md`), `why` what the
    /// operation needed of it.
    #[error("unported ({gap}): {why}")]
    Unported { gap: String, why: String },
    /// The kernel panicked; the model is unchanged.
    #[error("kernel internal error: {0}")]
    Internal(String),
    /// A lip's band that leaves no sound face beside it.
    #[error("the operation failed: raising a band: {0}")]
    Lip(#[from] LipRefusal),
    /// A repair that has nothing it can do: the part needs none, or the check fails it for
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
    /// so the face's offset would fold: the kernel's refusal, with the
    /// largest wall that works on that side and a point where the fold is proved, where the
    /// kernel names them. The same words as an invalid input.
    #[error("invalid input: {}", fold_words(.op, .largest, .at))]
    WallFolds { op: String, largest: Option<f64>, at: Option<[f64; 3]> },
    /// A datum construction the inputs do not allow (parallel planes, a curve that is not a
    /// circle, ...), as scx states it: the caller words it for the construct asked.
    #[error("invalid input: {0}")]
    Datum(crate::datum::DatumRefusal),
    /// Another error with where it is: the point, edge and face it names (decision 86,
    /// [`KernelError::at`]), in the same words. A caller that reads the error's kind reads
    /// [`KernelError::peeled`]; the place travels with the error wherever it goes.
    #[error("{}", .0.error)]
    Located(Box<LocatedError>),
}

/// An error with where it is ([`KernelError::Located`]).
#[derive(Debug, Clone, PartialEq)]
pub struct LocatedError {
    /// The error.
    pub error: KernelError,
    /// Where it is, its shapes sampled when asked for ([`KernelError::location`]).
    pub at: failure::location::Placed,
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
            "{op}: the wall is thicker than the face curves{place}, so the face's offset would fold there; the largest wall that works on that side is {} mm",
            mm(*w)
        ),
        None => format!("{op}: the wall is thicker than a face curves{place}, so the face's offset would fold there"),
    }
}

/// The words of [`KernelError::DegenerateStrip`] after "the operation failed: ".
pub fn strip_words(section: usize, curve: usize, column: bool) -> String {
    // A skin through three or more sections passes through the whole column.
    let which = if column {
        format!("curve {} of every section", curve.saturating_add(1))
    } else {
        format!("curve {} of sections {} and {}", curve.saturating_add(1), section.saturating_add(1), section.saturating_add(2))
    };
    format!("not supported yet: a loft strip with no area: {which} lies on one straight line")
}

/// The words of [`KernelError::ProfileCrossesAxis`] after "invalid input: ", each length written by
/// `show`: a length in mm as its number and its unit. A distance too small to show in six decimals
/// of a millimetre is said to be under the least one that does, not 0.
pub fn crossing_words(past: f64, near: [f64; 2], show: &dyn Fn(f64) -> (String, String)) -> String {
    const LEAST: f64 = 1e-6;
    let (under, shown) = if past < LEAST { ("under ", LEAST) } else { ("", past) };
    let (length, unit) = show(shown);
    let [x, y] = near.map(|v| show(if v.abs() < LEAST / 2.0 { 0.0 } else { v }).0);
    format!("the profile crosses the revolve axis: it reaches {under}{length} {unit} past it, near ({x}, {y})")
}

/// [`crossing_words`] in millimetres.
fn crossing_words_in_mm(past: f64, near: [f64; 2]) -> String {
    crossing_words(past, near, &|v| (blend::trimmed_mm(v), "mm".to_string()))
}

pub type Result<T> = std::result::Result<T, KernelError>;

/// The words each kind of the kernel's refusal or failure begins with ([`KernelError`]'s
/// `Display`), other than a refusal of the input's values ("invalid input: "): for a caller that
/// holds only an error's words, as a dialog does, to tell the kernel's answer by its kind.
pub const KERNEL_ERROR_PREFIXES: [&str; 6] =
    ["too large: ", "refused: ", "not supported yet: ", "unported (", "the operation failed", "kernel internal error"];

const BREP_COORDINATE_CEILING: &str = "non-finite or excessive coordinate";

/// Most guide rails a loft takes.
pub const MAX_LOFT_RAILS: usize = 16;

/// The mesher's error as the kernel's.
impl From<scx_tess::TessError> for KernelError {
    fn from(e: scx_tess::TessError) -> KernelError {
        match e {
            scx_tess::TessError::Refused(_) => KernelError::Invalid(e.to_string()),
            scx_tess::TessError::Defect(_) => KernelError::Internal(e.to_string()),
            _ => KernelError::Failed(e.to_string()),
        }
    }
}

/// Why a kernel step failed: a message, or a panic caught there.
pub(crate) trait Cause: std::fmt::Display {
    /// The panic's message, when the cause is one.
    fn panic(&self) -> Option<&str> {
        None
    }
}

impl Cause for str {}
impl Cause for String {}
impl Cause for solidcraft_kernel_api::history::Failed {}
impl Cause for solidcraft_kernel_api::BackendError {}
impl<T: Cause + ?Sized> Cause for &T {
    fn panic(&self) -> Option<&str> {
        (**self).panic()
    }
}

impl KernelError {
    /// This error with where it is (decision 86): the point, edge and face of `at`, in the same
    /// words. A place it carries already comes first; `at` fills in what that one lacks. A caught
    /// panic or a stop has no place; an empty `at` changes nothing.
    #[must_use]
    pub fn at(self, at: impl Into<failure::location::Placed>) -> KernelError {
        let at = at.into();
        match self {
            e @ (KernelError::Internal(_) | KernelError::Stopped(_)) => e,
            e if at.is_empty() => e,
            KernelError::Located(l) => {
                let LocatedError { error, at: was } = *l;
                KernelError::Located(Box::new(LocatedError { error, at: was.or(at) }))
            }
            error => KernelError::Located(Box::new(LocatedError { error, at })),
        }
    }

    /// Where this error is, when it names a place: the place it carries
    /// ([`KernelError::Located`]), or the point a fold names ([`KernelError::WallFolds`]).
    #[must_use]
    pub fn location(&self) -> Option<failure::location::FailureLocation> {
        match self {
            KernelError::Located(l) => Some(l.at.located()),
            KernelError::WallFolds { at: Some(p), .. } => Some(failure::location::FailureLocation { point: Some(*p), ..Default::default() }),
            _ => None,
        }
    }

    /// This error with its corner refusal's picks ([`CornerStyleRefusal::picks`]) counted again
    /// by `index`: picks counted in the part of a feature's corner styles one body was given,
    /// counted in the feature's own list (`index[i]` is where the part's `i` stands there).
    #[must_use]
    pub fn corner_picks_in(self, index: &[usize]) -> KernelError {
        match self {
            KernelError::Located(mut l) => {
                if let Some(c) = l.at.at.corner.as_mut() {
                    c.picks = c.picks.iter().filter_map(|i| index.get(*i).copied()).collect();
                }
                KernelError::Located(l)
            }
            e => e,
        }
    }

    /// Whether it carries a place ([`KernelError::Located`]), without sampling its shapes.
    #[must_use]
    pub fn is_located(&self) -> bool {
        matches!(self, KernelError::Located(_))
    }

    /// The error itself, without the place it carries: what a caller reads its kind from.
    #[must_use]
    pub fn peeled(&self) -> &KernelError {
        match self {
            KernelError::Located(l) => l.error.peeled(),
            e => e,
        }
    }

    /// The error itself and the place it carries.
    #[must_use]
    pub fn into_parts(self) -> (KernelError, Option<failure::location::Placed>) {
        match self {
            KernelError::Located(l) => {
                let LocatedError { error, at } = *l;
                let (error, inner) = error.into_parts();
                (error, Some(inner.map_or_else(|| at.clone(), |i| at.clone().or(i))))
            }
            e => (e, None),
        }
    }

    /// The error made by `f` from this one without its place, keeping the place.
    #[must_use]
    pub fn map_peeled(self, f: impl FnOnce(KernelError) -> KernelError) -> KernelError {
        match self.into_parts() {
            (e, Some(at)) => f(e).at(at),
            (e, None) => f(e),
        }
    }

    /// The operation's failure ([`KernelError::Failed`]) with `words` said after its own. Any other
    /// error as it is ([`failure::and_said`] also extends a refusal of the input or the size).
    #[must_use]
    pub fn failed_and(self, words: &str) -> KernelError {
        if matches!(self, KernelError::Located(_)) {
            return self.map_peeled(|e| e.failed_and(words));
        }
        match self {
            KernelError::Failed(m) => KernelError::Failed(m + words),
            KernelError::Stopped(m) => KernelError::Stopped(m + words),
            KernelError::Refused(m) => KernelError::Refused(m + words),
            KernelError::Unsupported(m) => KernelError::Unsupported(m + words),
            KernelError::Unported { gap, why } => KernelError::Unported { gap, why: why + words },
            e => e,
        }
    }

    /// Whether this is the operation's failure ([`KernelError::Failed`],
    /// [`KernelError::Unsupported`], [`KernelError::Unported`]) or the geometry's refusal
    /// ([`KernelError::Refused`]): not a refusal of the input's values or of its size, nor a
    /// panic. All four were [`KernelError::Failed`] before decision 38 gave each its own kind, so
    /// a caller that tries another way to build where the operation failed (a face carried on,
    /// a smaller size) reads all four alike.
    #[must_use]
    pub fn failed_or_refused(&self) -> bool {
        matches!(self.peeled(), KernelError::Failed(_) | KernelError::Refused(_) | KernelError::Unsupported(_) | KernelError::Unported { .. })
    }

    /// A kernel step's failure, `context` before its cause: a caught panic stays an internal
    /// error ([`KernelError::Internal`]), so the engine reports it as one; any other cause is the
    /// operation's failure in its words.
    pub(crate) fn step_failure(context: impl std::fmt::Display, e: impl Cause) -> KernelError {
        match e.panic() {
            Some(m) => KernelError::Internal(format!("{context}: {m}")),
            None => KernelError::Failed(format!("{context}: {e}")),
        }
    }

    /// The words after "the operation failed: " of the operation's failure
    /// ([`KernelError::Failed`]), and the whole words of the others
    /// [`KernelError::failed_or_refused`] takes. `None` for any other error.
    pub fn failed_words(&self) -> Option<String> {
        match self.peeled() {
            KernelError::Failed(m) | KernelError::Stopped(m) => Some(m.clone()),
            e if e.failed_or_refused() => Some(e.to_string()),
            _ => None,
        }
    }

    /// The largest fitting size in mm named by a [`KernelError::TooLarge`] refusal, if any.
    pub fn largest_fit(&self) -> Option<f64> {
        match self.peeled() {
            KernelError::TooLarge(why) => blend::named_fit(why),
            _ => None,
        }
    }

    /// The largest leg or face height of a weld bead that fits, where a [`KernelError::TooLarge`]
    /// refusal carries one from scx.
    pub fn bead_fit(&self) -> Option<BeadFit> {
        match self.peeled() {
            KernelError::TooLarge(why) => why.bead(),
            _ => None,
        }
    }

    /// The typed largest fitting size named by a [`KernelError::TooLarge`] refusal, if any.
    pub fn blend_fit(&self) -> Option<BlendFit> {
        match self.peeled() {
            KernelError::TooLarge(why) => blend::named_blend_fit(why),
            _ => None,
        }
    }
}

/// The native kernel call running right now, for crash reports: scx is Rust, so none.
pub fn native_call_in_flight() -> Option<String> {
    None
}

thread_local! {
    static GUARDED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Is this thread inside [`guard`]? (A panic now will be caught and turned into an error; the
/// engine's crash reports mark it recovered.)
pub fn guarded() -> bool {
    GUARDED.with(std::cell::Cell::get) > 0
}

/// A panic inside a kernel call, caught there and reported as the kernel's internal error
/// ([`KernelError::Internal`]): the crash-report check (`diagnostics.crash_test`'s kernel mode).
#[allow(clippy::panic)]
pub fn crash_test() -> Result<()> {
    guard("crash test", || panic!("crash test: an internal error in the kernel"))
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

/// Run kernel code, converting a panic into an error.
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

// A second kernel compiled in beside scx, for measurement (`backend-occt`): choosing it.
#[cfg(feature = "backend-occt")]
pub use route::foreign;

/// scx's results epoch (`scx_epoch::KEY`): the digest scx keeps of its own kernel source, which
/// keys caches of its results.
#[must_use]
pub fn scx_epoch() -> String {
    scx_epoch::KEY.to_string()
}

/// What a stored result of this build's kernel is keyed by: [`scx_epoch`], and the digest of the
/// reader of bodies saved before scx ([`solidcraft_solidcore_compat::SOURCE`]), which is not scx's
/// source and can make another body of an old record while scx stays the same.
#[must_use]
pub fn results_key() -> String {
    results_key_of(&scx_epoch(), solidcraft_solidcore_compat::SOURCE)
}

/// [`results_key`] of the scx epoch and the reader given.
#[must_use]
pub fn results_key_of(scx_epoch: &str, reader: &str) -> String {
    format!("{scx_epoch} reader {reader}")
}

/// The selected geometry backend for this process, including the opt-in measurement backend: its
/// bodies are stored in its own form, so the caches it writes are its own.
pub fn active_backend() -> &'static str {
    #[cfg(feature = "backend-occt")]
    {
        foreign::kernel().name()
    }
    #[cfg(not(feature = "backend-occt"))]
    {
        "scx"
    }
}

/// Which kernels make this process's bodies, as a bug report, a crash report and the
/// diagnostics record it (`docs/design/kernel-layer.md` §5): so triage knows which kernel made
/// a body.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct KernelRoute {
    /// The route in words: "all scx" on the route every build we ship runs.
    pub route: String,
    /// Each kernel on the route by name, with its version (the app's: the kernels are built in;
    /// the commit the report gives names their source).
    pub versions: std::collections::BTreeMap<String, String>,
}

impl KernelRoute {
    /// One line of a report's text: `Kernel: all scx (scx 0.59.0)`.
    pub fn line(&self) -> String {
        let versions: Vec<String> = self.versions.iter().map(|(name, version)| format!("{name} {version}")).collect();
        format!("Kernel: {} ({})", self.route, versions.join(", "))
    }
}

/// This process's [`KernelRoute`]: the backend it runs ([`active_backend`]), which makes every
/// body.
pub fn kernel_route() -> KernelRoute {
    let backend = active_backend();
    let versions = std::collections::BTreeMap::from([(backend.to_owned(), env!("CARGO_PKG_VERSION").to_owned())]);
    KernelRoute { route: format!("all {backend}"), versions }
}

/// The route this process runs, as a design records it (`docs/design/kernel-layer.md` §5): each
/// operation not on solidcore by name, `*` for the kernel asked first for the rest. Every
/// operation runs on [`active_backend`] (scx unless a measurement backend is chosen), so it is
/// `*` for that backend: a design built here records that it was not built on solidcore.
pub fn route_spelling() -> std::collections::BTreeMap<String, String> {
    std::collections::BTreeMap::from([("*".to_owned(), active_backend().to_owned())])
}

/// A route a design records ([`route_spelling`]) in words, for what a report says: `all
/// solidcore` for an empty one (a design that records no route was built on solidcore), `all
/// <kernel>` for one kernel asked first for everything, else the operations each kernel runs.
pub fn route_spelling_words(spelling: &std::collections::BTreeMap<String, String>) -> String {
    let first = spelling.get("*");
    let ops: Vec<String> = spelling.iter().filter(|(o, _)| o.as_str() != "*").map(|(o, k)| format!("{o} on {k}")).collect();
    match (first, ops.is_empty()) {
        (None, true) => "all solidcore".to_owned(),
        (Some(k), true) => format!("all {k}"),
        (Some(k), false) => format!("{}, {k} the rest", ops.join(", ")),
        (None, false) => format!("{}, solidcore the rest", ops.join(", ")),
    }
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

/// The kernel a persistent geometry cache records as the one that computed it, and is taken only
/// under: [`persistent_cache_backend`]. scx runs every operation on one route, so it is the
/// backend's name alone, the name every cache has. `None` as [`persistent_cache_backend`].
pub fn persistent_cache_kernel() -> Option<String> {
    persistent_cache_backend().map(str::to_owned)
}

/// Shared compile-time input: `tests/step-regressions/block_edge_off_its_face.step`.
pub const STEP_BLOCK_EDGE_OFF_ITS_FACE: &str =
    include_str!(concat!(env!("OUT_DIR"), "/package-inputs/tests/step-regressions/block_edge_off_its_face.step"));
/// Path for file-based readers of `tests/step-regressions/block_edge_off_its_face.step`.
pub const STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/block_edge_off_its_face.step");
/// A STEP file of the block `[0, 10]^3` whose top face a slit cuts (scx PF4969,
/// `scx_check::faulty::STEP_BLOCK_WITH_A_SLIT`): scx's import reads it with the slit and no
/// accuracy raised, and the full check fails it (`Slit`). For tests of a file-reading path that
/// wants a part the check fails after import, which [`STEP_BLOCK_EDGE_OFF_ITS_FACE`] no longer
/// gives (import takes up its 2 um gap).
pub const STEP_BLOCK_WITH_A_SLIT: &str = scx_check::faulty::STEP_BLOCK_WITH_A_SLIT;

/// A unit block with one straight edge lifted off its face (scx PF4877,
/// `scx_check::faulty::edge_off_face`: 10 zones, 1e-5 mm at the default resolution): the
/// kernel's check fails it (`EdgeOffFace`) at every scope. scx's STEP import heals
/// [`STEP_BLOCK_EDGE_OFF_ITS_FACE`] (its 2 um gap is within the accuracy a reader may take up),
/// so a test that wants a body the check fails after it is made takes this one. For tests.
///
/// # Errors
///
/// The block or the lift refused (neither is expected for a unit block).
pub fn faulty_block() -> Result<Body> {
    let good = box_solid(solidcraft_values::Vec3::new(0.0, 0.0, 0.0), solidcraft_values::Vec3::new(1.0, 1.0, 1.0))?;
    let made = scx_check::faulty::edge_off_face(good.scx()?).map_err(|e| KernelError::Invalid(format!("faulty block: {e}")))?;
    Ok(Body::of_brep(made.body))
}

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
/// `bead` gives what the weld features call, under the same names and signatures, in both builds.
#[cfg(test)]
mod bead_names {
    use crate::bead::{
        self, AngleRange, BeadFace, BeadStop, BeadStretch, Chain, CornerRead, End, HoleUnder, JointRead, Meet, MeetRead, OutsideCorners, Placed,
        PlacedStop, Run, Size, StopCause,
    };
    use crate::{Body, Result};

    #[test]
    fn bead_gives_what_welds_call_in_both_builds() {
        type Within<'a> = &'a [Option<Vec<[f64; 2]>>];
        let _ = |b: &Body, r: &[Run], s: &[[f64; 2]], w: Within, e: [End; 2]| -> Result<(Body, Vec<CornerRead>)> {
            bead::weld(b, r, BeadFace::Arc(0.0), s, w, e, &OutsideCorners::default())
        };
        let _ = |p: &[&Body], j: &[Placed], s: &[[f64; 2]], e: [End; 2], w: Within| -> Result<(Body, Vec<PlacedStop>, Vec<CornerRead>)> {
            bead::weld_among(p, j, BeadFace::Arc(0.0), s, e, &[], w, &OutsideCorners::default())
        };
        let _: fn(&Body, &Run, BeadFace, f64) -> Result<Vec<BeadStretch>> = bead::run_stretches;
        let _: fn(&Body, usize, Option<[usize; 2]>) -> Result<AngleRange> = bead::angle_range;
        let _: fn(&[[[f64; 3]; 2]], &[f64], f64) -> Option<Chain> = bead::chain;
        let _: fn(&Chain, &[f64], &[[f64; 2]]) -> Vec<Option<Vec<[f64; 2]>>> = bead::chain_stretches;
        let _: fn(&Chain, &[Vec<[f64; 3]>], &[f64], f64) -> [f64; 3] = bead::chain_point;
        let _: fn(&Chain, &[Vec<[f64; 3]>], &[f64], [f64; 3]) -> f64 = bead::chain_place;
        let _ = |p: &[&Body], j: &[Placed], s: &[[f64; 2]]| -> Result<Vec<HoleUnder>> { bead::holes_under(p, j, BeadFace::Arc(0.0), s) };
        let _ = |p: &[&Body], j: &[Placed], s: &[[f64; 2]]| -> Result<Vec<HoleUnder>> { bead::holes_under(p, j, 0.0, s) };
        let _: fn(&Body, &[[f64; 3]]) -> Result<Vec<usize>> = bead::edges_at;
        let _: fn(&Body, usize) -> Result<Vec<[usize; 2]>> = bead::corners;
        let _: fn(&Body, usize, Option<[usize; 2]>) -> Result<f64> = bead::angle;
        let _: fn(&Body, usize, Option<[usize; 2]>) -> Result<AngleRange> = bead::angle_range;
        let _: fn(&Body, &Run, BeadFace, f64) -> Result<Vec<BeadStretch>> = bead::run_stretches;
        // The weld features build a stop of their own where a joint is left out.
        let _ = BeadStop { angle: 1.0, cause: StopCause::Angle };
        let _: fn(&[&Body], &Meet) -> Result<Option<MeetRead>> = bead::meet_read;
        let _: fn(&[&Body], &Meet) -> Result<Option<f64>> = bead::meet_angle;
        let _: Option<([f64; 2], f64)> = bead::legs_and_throat(Size::Legs([1.0, 1.0]), 1.5, 0.0);
        let _: Option<([f64; 2], f64)> = bead::legs_and_throat(Size::Legs([1.0, 1.0]), 1.5, BeadFace::Halves([0.1, -0.1]));
        // Two joints 2 apart are two stretches; a third that closes the gap makes them one.
        let joint = |a: f64, b: f64| JointRead { ends: [[a, 0.0, 0.0], [b, 0.0, 0.0]], length: b - a };
        assert_eq!(bead::stretches(&[joint(0.0, 1.0), joint(3.0, 4.0)], 0.1), (2, 2.0));
        assert_eq!(bead::stretches(&[joint(0.0, 1.0), joint(3.0, 4.0), joint(1.0, 3.0)], 0.1), (1, 4.0));
    }
}
