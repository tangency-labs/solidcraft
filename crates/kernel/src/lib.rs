//! The kernel router: SolidCraft's one door to a B-rep kernel (docs/design/kernel-layer.md §1).
//!
//! Every app crate calls the kernel through this crate's paths (`solidcraft_kernel::fillet`,
//! `solidcraft_kernel::Body`, ...). It names no kernel itself: solidcore's adapter, the kernel we
//! ship, is `crates/kernel-solidcore`, and the other kernels compiled in reach the app through the
//! kernel interface (`crates/kernel-api`) and the router's registration (`held_kernel`).
//!
//! The router's own parts live here: [`held_kernel`], the registration of the kernels compiled in;
//! [`which`], the kernel that runs each operation; and the families whose dispatch moved up
//! ([`affine`], [`assemble`], [`curves`], [`developables`], [`dxf`], exchange ([`step_string`],
//! [`step_brep_with_forms`]), [`form_maths`], [`forms_view`], [`hatch`], [`mesh_edit`], [`midsurface`],
//! [`morph`], [`nets`], [`planar`], [`points`], [`probe`], [`profiles`], [`projection`], [`query`],
//! [`runtime`], [`sections`], [`tessellate`], [`threads`]; the primitives, [`box_solid`] and its kind; the
//! extrusions and revolutions, [`extrude`], [`revolve`] and their kinds; the [`boolean`]; the
//! fillets and chamfers, [`fillet`], [`chamfer`] and their kinds; [`shell`], [`thicken`],
//! [`offset_faces`], [`transform_face`], [`draft`]; the splits and [`trim_keep`]; the sweeps,
//! [`sweep`] and its kinds, and the lofts, [`loft`] and its kinds; the sheets made from curves,
//! [`extrude_sheet`] and its kin; the model cache's [`decode_native_body`]; what a report says of
//! the route, [`kernel_route`] and its kin; the blends solidcore's adapter used to route part-way
//! through, [`fillet_g2`] and its kin), each calling a kernel's adapter through the kernel
//! interface. Every other item is still the adapter's, re-exported under the path it always had
//! (§12, step 10: the split moved the code and changed no caller); an item defined here shadows the
//! adapter's of the same name. The rest of the dispatch moves up family by family.
//!
//! Some calls kernel-api has no method for yet are plain forwards to solidcore's adapter, whose
//! version stays the one implementation: the closest point on a body, [`point_closest`]; the cap
//! check after a split, [`splitface::has_cap_at`]; the rigid transform, [`transform`]; the offset
//! of faces picked by index, [`surfaces::offset_faces`]. Joining pieces apart from each other
//! ([`ops::join_pieces`], [`join_apart`], [`union_apart`]) asks a registered kernel first.
//!
//! solidcore comes with the `solidcore` feature, on by default. Without it (the stub build that
//! `cargo xtask kernel-stub` reads, §3 "The acceptance test") the router has no kernel: no
//! solidcore crate is in the build, [`which`] answers [`Which::Stub`], and only the registration
//! ([`held_kernel`]) is here, until the stub kernel answers the families too (§12 step 10d).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// The application's error, kernel-api's, in every build: the stub build's refusals and caught
/// panics are it too (solidcore's adapter, re-exported below, names the same type).
#[cfg(not(feature = "solidcore"))]
pub use solidcraft_kernel_api::error::{KernelError, Result};
/// Where converted imports are kept: kernel-api's trait, as the solidcore build names it.
#[cfg(not(feature = "solidcore"))]
pub use solidcraft_kernel_api::import::ImportStore;
/// The stub build's direction and frame measures and their refusal, under the solidcore build's names.
#[cfg(not(feature = "solidcore"))]
pub use solidcraft_kernel_api::measure::ParallelTurnError;
/// The stub build's STEP and IGES export, under the solidcore build's names: kernel-api's values,
/// every write refused.
#[cfg(not(feature = "solidcore"))]
pub use solidcraft_kernel_api::step_export::{
    Ap242Edition, CurveSet, LengthUnit, PmiDatum, PmiDatumRef, PmiDimension, PmiEdge, PmiFace, PmiFit, PmiItem, PmiMaterial, PmiMeasured,
    PmiQualifier, PmiSize, PmiTolerance, PmiToleranceKind, PmiVertex, PmiZone, RoundFeature, SetCurve, StepExport, StepHeader, StepPmi,
};
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::*;

#[cfg(feature = "backend-occt")]
#[allow(unused_imports, hidden_glob_reexports)]
use solidcraft_kernel_solidcore::occt_exchange;
/// Makers of a body, and the modules of them, that the glob above would hand on past the router:
/// named here without `pub`, so nothing outside this crate reaches them. The app needs none of
/// them; one it comes to need gets a facade in `unrouted` (`cargo xtask layers` says which).
#[cfg(feature = "solidcore")]
#[allow(unused_imports, hidden_glob_reexports)]
use solidcraft_kernel_solidcore::{
    adopt, behind_planes_with, body_from_smlib, boundary_join_with, build, carried_section, chamfer_max, convex_polyhedron, decode_native_body_with,
    face_split_extended_with, fillet_g2_with_g2_corners, fillet_max, fillet_max_each, fillet_max_each_by, foot_blend_body,
    half_space_body_sized_with, half_space_part_with, half_space_with, heal_curve_cusps, heal_tolerance_defects, intersect_prism_with,
    loft_regions_joined, loft_sheet_space_with_rails, loft_sheet_with_rails_joined, loft_sheet_with_rails_legacy_sides, loft_with_rails_joined,
    match_surface_with_warning, native, neutral, offset_solid, patch_edges_crowned, patch_edges_with, patch_loops_across_with, plain_blend,
    point_path, replace_matched_face_with, ruled_surface, sew_blend, sew_touching, stitch_split_with, sweep_path, sweep_path_with,
    thicken_opposite_sides_with, trim, trim_sheet_keep_with, tspline_sheet, walls_of_loft,
};
/// Bodies through the exact exchange and back, for measuring it (the CLI's `exact_corpus` example).
#[cfg(feature = "solidcore")]
pub mod exact {
    pub use solidcraft_kernel_solidcore::exact::{body_from_exact, exact_exported};
}
// The geometry-making operations the line above would re-export unmarked: each marks its family.
#[cfg(feature = "solidcore")]
mod unrouted;
/// The stub build's paths of the STEP files the tests share, as the solidcore build names them:
/// the same files (this crate sits beside crates/kernel-solidcore). Their texts, which the
/// solidcore build stages as package inputs, are left to it: the stub reads no STEP.
#[cfg(not(feature = "solidcore"))]
pub const STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-regressions/block_edge_off_its_face.step");
#[cfg(not(feature = "solidcore"))]
#[doc = "As [`STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH`]: `tests/step-conformance/cylinder_seam.step`."]
pub const STEP_CYLINDER_SEAM_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-conformance/cylinder_seam.step");
#[cfg(not(feature = "solidcore"))]
#[doc = "As [`STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH`]: `tests/step-conformance/plate_100_holes.step`."]
pub const STEP_PLATE_100_HOLES_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-conformance/plate_100_holes.step");
#[cfg(not(feature = "solidcore"))]
#[doc = "As [`STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH`]: `tests/step-conformance/washer.step`."]
pub const STEP_WASHER_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/step-conformance/washer.step");
/// The stub build's bodies built face by face, as `solidcraft_kernel::assemble`.
#[cfg(not(feature = "solidcore"))]
pub use stub::assemble;
/// The stub build's weld beads, as `solidcraft_kernel::bead` as in the solidcore build.
#[cfg(not(feature = "solidcore"))]
pub use stub::bead;
/// The stub build's bodies and the operations on them, under the names the solidcore build
/// re-exports from its adapter, each refused.
#[cfg(not(feature = "solidcore"))]
pub use stub::body::*;
#[cfg(not(feature = "solidcore"))]
pub use stub::edge_turn::{angle_between_deg, coaxial_overlap, cone_radius, distance_to_line, frame_z_deviation, rigid_pose_delta, turn_to_parallel};
/// The stub build's exact face and edge reads, under the names the solidcore build re-exports from
/// its adapter, each refused.
#[cfg(not(feature = "solidcore"))]
pub use stub::eval_geometry::{CurveGeometry, FaceGeometry, edge_geometry, face_geometry};
#[cfg(not(feature = "solidcore"))]
pub use stub::export::{
    ExportBody, ExportProduct, iges_export_bodies, iges_export_bodies_with_curves, iges_to_step_bytes, like_features, step_export,
    step_export_bodies, step_export_bodies_with_curves, step_export_bodies_with_pmi, step_export_products, step_export_products_with_curves,
    step_export_with_face_ids,
};
/// The stub build's hidden lines, as `solidcraft_kernel::hlr` as in the solidcore build.
#[cfg(not(feature = "solidcore"))]
pub use stub::hlr;
/// The stub build's check of an import's parts and its heals, under the solidcore build's names.
#[cfg(not(feature = "solidcore"))]
pub use stub::import::{
    HealedBody, ImportChecks, ImportHeals, NativeRecordBody, NoTrims, StepReading, finish_kept_imports, forget_recent_step_imports,
    iges_native_system, iges_native_system_bytes, import_trims, record_note, records_digest, records_from_bodies, records_import,
    records_import_shared, records_import_shared_with_workers, records_noted, records_stating_their_gaps, records_text, set_iges_max_bytes,
    set_import_store, set_step_max_bytes, step_check_memory, step_check_uncertainty, step_import, step_import_of_design,
    step_import_selection_shared, step_import_selection_shared_mode, step_import_shared, step_import_shared_with_workers,
    step_import_shared_with_workers_mode, step_import_unchecked, step_read_callout_text, step_read_pmi, step_with_memory_to_spare,
    wait_for_kept_imports, with_import_store,
};
/// The stub build's analytic surfaces of a record's faces, as `solidcraft_kernel::offset`.
#[cfg(not(feature = "solidcore"))]
pub use stub::offset;
/// The stub build's modelling operations and reads the solidcore build names at the root, each
/// refused or unanswered.
#[cfg(not(feature = "solidcore"))]
pub use stub::ops::*;
/// The stub build's sweep path searches, under the names the solidcore build re-exports from its
/// adapter, each unanswered.
#[cfg(not(feature = "solidcore"))]
pub use stub::path::{path_nearest, path_plane_normal};
/// The stub build's process-level kernel calls, under the solidcore build's names.
#[cfg(not(feature = "solidcore"))]
pub use stub::process::{
    RecordReadSite, RecordReads, available_memory_bytes, crash_test, crash_test_worker_panic, crash_test_worker_panic_raw, fuzz, guarded,
    is_result_only_check_refusal, map_with_local_pools, native_call_in_flight, on_pool_thread, profile, record_reads, start, within_polls,
};
/// The stub build's exact record queries, as `solidcraft_kernel::query` as in the solidcore build.
#[cfg(not(feature = "solidcore"))]
pub use stub::query;
/// The stub build's checks of a feature's results, under the solidcore build's names.
#[cfg(not(feature = "solidcore"))]
pub use stub::validation::{
    KeptCheck, NotedFolds, check_kept, detach_kept, failing_check, kept_check_intact, not_recordable, noted_folds, validating, validating_recorded,
};
#[cfg(feature = "solidcore")]
pub use unrouted::{
    behind_planes, boundary_join, boundary_patch, boundary_side_seams, boundary_surface, boundary_surface_noted, bridge, chamfer_max_why,
    chamfer_sides_max_why, closed_loft, crown_loop_sheet, cut_to_next, dome, draft_corners, extrude_sheet_tapered, extrude_to_next,
    face_split_extended, face_split_if_on_face, faces_crossed_from, faceted_boolean, fair_faces, fillet_max_each_removing, fillet_max_why,
    fitted_nurbs_region_sheet, fitted_nurbs_sheet, half_space, half_space_body_sized, half_space_part, inset_face, intersect_prism,
    loft_along_centerline, loft_blend, loft_blend_strips, loft_regions_shaped, loft_sheet_along_centerline, loft_sheet_planar_g1,
    loft_sheet_relimited, loft_sheet_shaped, loft_sheet_space_connected, loft_sheet_space_with_rails_joined,
    loft_sheet_space_with_rails_legacy_sides, loft_sheet_square_ends, loft_with_rails_shaped, match_surface, mesh_body, nurbs_region_sheet,
    nurbs_region_sheet_with_planar_support, nurbs_sheet, offset_loop, offset_on_face, offset_on_face_to, offset_surface, offset_surface_with,
    offset_tool, paired_riser_rounds, patch_path, patch_region, planar_regions_boolean_with_history, reduce_mesh, reduce_mesh_with_cleanup, repair,
    replace_matched_face, revolve_about_axis, rounded_parts, ruled_chain_edge_direction, ruled_surface_noted, seam_ends_rejoined,
    seam_ends_set_apart, sew, sew_touching_traced, solid_from_faces, split_at_facing_side, split_body_not_continued, split_by_plane,
    split_sheet_where_it_cuts, stitch_split, stop_at_bodies, sweep_smooth, thicken_opposite_sides, thicken_tapered, touch_on_plane,
    trim_dropped_keep, trim_sheet_keep, untrim, wall_to_next,
};

pub mod affine;
#[cfg(feature = "solidcore")]
pub mod assemble;
pub mod axes;
#[cfg(feature = "solidcore")]
pub mod bead;
#[cfg(feature = "solidcore")]
mod blends;
#[cfg(feature = "solidcore")]
pub use blends::{
    chamfer_vertices, fillet_chord, fillet_chord_removing, fillet_g2, fillet_g2_corners, fillet_g2_corners_removing,
    fillet_g2_with_g2_corners_removing, fillet_hold_line, fillet_radii, fillet_tapered, fillet_two_distances, fillet_variable,
    fillet_variable_points, fillet_variable_spline, fillet_variable_spline_chain, fillet_variable_spline_chains,
};
#[cfg(feature = "solidcore")]
mod closest;
#[cfg(feature = "solidcore")]
pub use closest::{point_closest, point_farthest};
pub mod continuity;
pub mod curves;
pub mod datum;
pub mod developables;
pub mod evaluate;
mod exchange;
pub mod failure;
pub use exchange::decode_native_body;
pub use exchange::{step_brep_with_forms, step_string};
/// An import's limits, which every reader of an assembly applies alike, in every build: the
/// deepest nesting followed, the most bodies, and the most occurrences visited.
pub use solidcraft_kernel_api::import_records::{
    MAX_ASSEMBLY_DEPTH as IMPORT_MAX_DEPTH, MAX_BODIES as IMPORT_MAX_BODIES, MAX_VISITS as IMPORT_MAX_VISITS,
};
pub mod dxf;
/// Open CASCADE beside solidcore, for measurement: which kernel runs what it takes.
#[cfg(feature = "backend-occt")]
pub mod foreign;
pub mod form_maths;
pub mod form_services;
pub mod forms_view;
pub mod hatch;
pub mod held_kernel;
pub mod history;
pub mod measure;
pub mod mesh_edit;
#[cfg(feature = "solidcore")]
mod modelling;
#[cfg(feature = "solidcore")]
pub use modelling::{
    boolean, box_solid, chamfer, chamfer_carrying_face, chamfer_end, chamfer_sides, chamfer_sides_carrying_face, cut_in_turn, cylinder, delete_faces,
    delete_faces_grown, draft, draft_faces, extended_to_meet, extrude, extrude_planar_regions, extrude_tapered, extrude_tapered_between,
    extrude_whole_sides, face_set_tool, fillet, fillet_each, fillet_removing, fillet_setback, further_ends, kept_ends_to_meet, loft, loft_regions,
    loft_sections_to_point, loft_to_point, loft_to_point_tangent, loft_to_point_with_rails, loft_with_rails, mirror_symmetric, mutual_trim,
    mutual_trim_extending_first, mutual_trim_noted, mutual_trim_part, offset_faces, offset_faces_numbered, revolve, revolve_joining_arcs,
    revolve_joining_arcs_and_curves, revolve_whole, revolve_whole_sides, rounds_left_on_edges, shell, shell_noted, shell_outward, sphere, split_body,
    split_body_by_faces, split_body_by_sheet_where_it_cuts, split_faces, split_faces_where_crossed, split_faces_with_map, sweep, sweep_helix,
    sweep_helix_radial, sweep_point_path_with, sweep_whole_sides, sweep_with, swept_parts, swept_volume, swept_volume_along, swept_volume_direct,
    thicken, torus, transform_face, trim_keep, union_all, wedge,
};

/// The solid a set of faces stands for ([`face_set_tool`]).
#[derive(Clone, Debug)]
pub struct FaceSetTool {
    /// What the faces close in: the material of a boss, or the space of a pocket or hole.
    pub tool: Body,
    /// The body has `tool`'s material (a boss): a copy is joined. Otherwise the body lacks it (a
    /// pocket or hole): a copy is cut.
    pub joins: bool,
    /// The faces taken beyond the pick to close the gap ([`delete_faces_grown`]).
    pub added: Vec<usize>,
}

/// Why a set of faces stands for no solid ([`face_set_tool`]).
#[derive(Debug)]
pub enum FaceSetRefusal {
    /// The gap the faces leave cannot be healed, with the kernel's reason.
    Open(KernelError),
    /// The healed body is the body: the faces close in nothing.
    Empty,
    /// The faces are partly a recess and partly a raised shape.
    Mixed,
    /// The kernel failed on the healed body.
    Kernel(KernelError),
}

impl From<KernelError> for FaceSetRefusal {
    fn from(e: KernelError) -> FaceSetRefusal {
        FaceSetRefusal::Kernel(e)
    }
}

/// The cosine between two directions and whether two agree within a cosine (cad-geom's), in every
/// build.
pub use cad_geom::affine::direction_cosine;
pub use cad_geom::vector::directions_aligned;
/// SolidCraft's kernel interface: the trait each kernel's adapter implements, its operations,
/// inputs and errors. The router's own, so the stub build has it too.
pub use solidcraft_kernel_api as api;
/// The display mesh's facet angle (`cad-mesh`'s), in every build.
pub use solidcraft_kernel_api::DISPLAY_ANGLE;
/// A sweep path's segment, kernel-api's `PathSpan` under the name the applications use, in every
/// build: the type the solidcore adapter re-exports as `PathSeg` too.
pub use solidcraft_kernel_api::PathSpan as PathSeg;
/// A sweep's options (orientation, twist, end scale, guide rails), kernel-api's, in every build.
pub use solidcraft_kernel_api::SweepOptions;
/// A body's seam extremes and edge polylines, as values, in every build.
pub use solidcraft_kernel_api::body_values::{EdgeLines, SeamExtreme, SeamExtremes};
pub use solidcraft_kernel_api::brep_values::{record_curve_heap_bytes, sketch_record_curve, sketch_record_ellipse, sketch_record_spline};
/// What a measurement of a body's seams is asked and answers, as values, in every build.
pub use solidcraft_kernel_api::continuity::{
    ContinuityReport, ContinuityTolerances, DEFAULT_SAMPLES, EdgePick, MAX_SAMPLES, MIN_SAMPLES, SeamReport, SeamStation, SeamVerdict, SeamWorst,
};
pub use solidcraft_kernel_api::face_sources::{CapSignature, FaceSource};
/// The largest-size-that-fits words a refusal carries, read and written the same in every build.
pub use solidcraft_kernel_api::fit::{
    BlendFit, blend_too_large, built_fit_note, largest_fit_note, named_blend_fit, named_fit, names_largest_fit, scale_fit_note, with_fit_note,
    without_fit_note,
};
/// Whether imports and Repair heal a part's tolerance-scale defects: the app's preference, kept the
/// same in every build.
pub use solidcraft_kernel_api::heal_preference::{
    HealPreferenceForTests, heal_preference_for_tests, heals_tolerance_defects, set_heals_tolerance_defects,
};
pub use solidcraft_kernel_api::hlr::OUTLINE_TRIM_SAMPLES;
/// Why a face Surface Extend took back to its bounds was left apart from the others.
pub use solidcraft_kernel_api::op_values::BoundsApart;
/// The values of operations kernel-api's families do not hold yet, in every build.
pub use solidcraft_kernel_api::op_values::{
    Boundary, BoundaryNote, BridgedWalls, ChannelFill, ClosedLoftSection, Contact, ContactKind, Contour, CornerFill, CornerOption, CornerRefusal,
    CornerReport, CurveCuspHeal, EdgeSpec, ExtendMode, ExtendNote, FaceOffset, FaceSpec, FairOptions, FairReport, FillFailure, FillNote, FillOptions,
    FillRefusal, FillSide, Frame, GapRepair, Growth, Hole, IsoLine, LoftArrowsGiven, LoftEndFrame, LoftLeave, LoftPoint, LoftShape, LoftShown,
    LoopHeal, LooseFaces, MAX_CHAIN_DEGREE, MAX_CHAIN_POINTS, MAX_FAIR_ITERATIONS, MAX_LOFT_RAILS, MAX_NETWORK_CURVES, MAX_TRIANGLES, MatchSeam,
    MeetingEdge, MorphMapMode, MorphOptions, MorphProjection, OffsetFrom, OpenStretch, PLANAR_FIT_TOL, PastHeights, PatchReport, PatchSpec,
    PrismSection, RadiusSpline, RebuiltFace, RefusedFace, RepairOptions, RepairReport, Ruled, RuledCorners, RuledMode, RuledNote, RunArc, SeamHeal,
    SectionNearest, SewnGap, SidePart, SpaceLoftPoint, SpaceLoftSection, Straight, StraightBy, SurfSpec, SurfaceKind, TANGENT_FOLLOWS_THE_SURFACE,
    Taper, ToleranceHeal, UntrimHoles, UntrimOuter,
};
/// Which side of a curve an offset on a face goes to.
pub use solidcraft_kernel_api::op_values::{CurveSide, OffsetToward};
/// The record's planar region boundaries and their history, as solidcore's adapter names them.
pub use solidcraft_kernel_api::record::{BoundaryLoop, InputBoundary, RegionWithHistory};
/// Source records of a STEP table, including in builds without a reader.
pub use solidcraft_kernel_api::step_export::TableSource;
pub use solidcraft_kernel_api::validation::{Recorded, Validation};
pub use solidcraft_kernel_api::watch;
/// kernel-api's value types the application names at the root, in every build: the same items the
/// solidcore adapter re-exports, so the stub build has them too.
pub use solidcraft_kernel_api::{
    ChamferCorner, ChamferSide, Construction, Continuity, DraftCorner, EndChamfer, ErrorCode, FilletOverflow, FilletTurn, FirstFace, FurtherSide,
    OffsetCause, OffsetCorners, OffsetKeptApart, OffsetsCross, OtherThere, RailFit, SharpInside, ShellNotes, ShortSides, SweepOrientation, ThickWall,
    TrimKeep,
};
/// What a body's check found, kernel-api's, in every build.
pub use solidcraft_kernel_api::{Checked, NotChecked};
pub use solidcraft_kernel_api::{DomeRefusal, DomeShape};
/// What a file import brought in and its warnings, as values (kernel-api's), in every build.
pub use solidcraft_kernel_api::{
    FileMaterial, ImportCheckProgress, ImportCheckStage, ImportCheckWait, ImportIssue, IssueKind, LeftOut, PartShape, StepMetadata, StepNode,
};
/// An import kept as records, its bodies and the cache of its digest, as values, in every build.
pub use solidcraft_kernel_api::{ImportRecords, RecordBody, RecordMesh, RecordsDigest, SharedRecords, StepReadMode};
/// A sweep path through 3D sketch curves and its pieces, kernel-api's, in every build.
pub use solidcraft_kernel_api::{PATH_JOIN, PointPath, PointPiece};
/// What an import made of the file's parts, over this build's check of them.
pub type ImportReport = solidcraft_kernel_api::import::ImportReport<ImportChecks>;
/// What a STEP import read, over this build's body and check of the parts.
pub type StepImport = solidcraft_kernel_api::import::StepImport<Body, ImportChecks>;
/// A body read from a STEP file, over this build's body.
pub type ImportedBody = solidcraft_kernel_api::import::ImportedBody<Body>;

/// The kernel case of the failure `run` gives ([`solidcraft_kernel_api::KernelCase`]): the
/// operation (the command `command`, run again with nothing taken from a cache) traced by the
/// kernel that runs it, its failing call and the calls that made its operands written as one
/// entry of that kernel's rig. `commit` names the build.
///
/// # Errors
/// Why there is no case: the operation builds now, its failure is no kernel call's, or this build
/// has no kernel that traces.
pub fn kernel_case<T, E: std::fmt::Display>(
    command: &str,
    commit: &str,
    run: impl FnOnce() -> std::result::Result<T, E>,
) -> std::result::Result<solidcraft_kernel_api::KernelCase, String> {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::traced_case(command, commit, run)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = (command, commit, run);
        Err("this build has no kernel that traces its operations".into())
    }
}

/// What [`chamfers_as_before_scope`] holds: this thread's chamfers are made as before until it
/// is dropped.
#[cfg(feature = "solidcore")]
pub type ChamfersAsBeforeScope = solidcraft_kernel_solidcore::ChamfersAsBeforeScope;
/// What [`chamfers_as_before_scope`] holds (the stub build makes no chamfer).
#[cfg(not(feature = "solidcore"))]
#[derive(Debug)]
pub struct ChamfersAsBeforeScope;

/// Every chamfer this thread makes until the returned scope is dropped is made as chamfers saved
/// before their sizes were measured exactly were built, where `as_before`: a knife edge (two
/// faces tangent along it, folded back on each other) by the ball, the chord between the
/// contacts of the ball of radius the distance. With none held, or `false`, the sizes asked: a
/// knife edge's distances measured along its faces from the edge, as on any other edge.
#[must_use = "the setting holds only while the scope is kept"]
pub fn chamfers_as_before_scope(as_before: bool) -> ChamfersAsBeforeScope {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::chamfers_as_before_scope(as_before)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = as_before;
        ChamfersAsBeforeScope
    }
}

/// What [`split_lines_scope`] holds: this thread's rounds keep or join split flat faces as it
/// says until it is dropped.
#[cfg(feature = "solidcore")]
pub type SplitLinesScope = solidcraft_kernel_solidcore::SplitLinesScope;
/// What [`split_lines_scope`] holds (the stub build makes no round).
#[cfg(not(feature = "solidcore"))]
#[derive(Debug)]
pub struct SplitLinesScope;

/// Whether every round this thread makes until the returned scope is dropped keeps a line that
/// splits a flat face and ends where two of its edges meet, as one drawn with Split Face, where
/// it can (`stay`), or joins the two faces: for a feature to which they are one face with a seam
/// in it, as the coplanar faces of a sheet, and one saved before such lines stayed. With none
/// held it stays.
#[must_use = "the setting holds only while the scope is kept"]
pub fn split_lines_scope(stay: bool) -> SplitLinesScope {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::split_lines_scope(stay)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = stay;
        SplitLinesScope
    }
}

/// What [`no_other_run_ons`] holds, until it is dropped.
#[cfg(feature = "solidcore")]
pub type NoOtherRunOnsScope = solidcraft_kernel_solidcore::NoOtherRunOnsScope;
/// What [`no_other_run_ons`] holds (the stub build makes no round).
#[cfg(not(feature = "solidcore"))]
#[derive(Debug)]
pub struct NoOtherRunOnsScope;

/// Every variable round this thread makes until the returned scope is dropped is refused where
/// only one of the shorter ways past the ends of a nearly closed rim would build it (#29650).
#[must_use = "the setting holds only while the scope is kept"]
pub fn no_other_run_ons() -> NoOtherRunOnsScope {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::no_other_run_ons()
    }
    #[cfg(not(feature = "solidcore"))]
    {
        NoOtherRunOnsScope
    }
}

/// What [`chamfer_corner_scope`] holds: this thread's chamfers close their corners as it says
/// until it is dropped.
#[cfg(feature = "solidcore")]
pub type ChamferCornerScope = solidcraft_kernel_solidcore::ChamferCornerScope;
/// `[width, asked]` of a chamfer built narrower than asked (the stub build makes no chamfer).
#[cfg(not(feature = "solidcore"))]
#[must_use]
pub fn take_narrow_rim_chamfer() -> Option<[f64; 2]> {
    None
}

/// What [`chamfer_corner_scope`] holds (the stub build makes no chamfer).
#[cfg(not(feature = "solidcore"))]
#[derive(Debug)]
pub struct ChamferCornerScope;

/// Every equal chamfer this thread makes until the returned scope is dropped closes a corner
/// where every edge meeting it is chamfered as `corner` says (#14244): the chamfer faces meeting
/// in a point ([`ChamferCorner::Mitre`], also with none held, as chamfers were built before the
/// choice) or the corner cut off flat ([`ChamferCorner::Facet`]).
#[must_use = "the corner type holds only while the scope is kept"]
pub fn chamfer_corner_scope(corner: ChamferCorner) -> ChamferCornerScope {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::chamfer_corner_scope(corner)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = corner;
        ChamferCornerScope
    }
}

/// What [`fillet_overflow_scope`] holds: this thread's fillets take its overflow until it is
/// dropped.
#[cfg(feature = "solidcore")]
pub type FilletOverflowScope = solidcraft_kernel_solidcore::OverflowScopeHandle;
/// What [`fillet_overflow_scope`] holds (the stub build makes no fillet).
#[cfg(not(feature = "solidcore"))]
#[derive(Debug)]
pub struct FilletOverflowScope;

#[cfg(not(feature = "solidcore"))]
impl FilletOverflowScope {
    /// What `build` gives on a worker thread (the stub build makes no fillet there either).
    pub fn on_worker<T>(&self, build: impl FnOnce() -> T) -> T {
        build()
    }

    /// Whether a fillet made meanwhile kept edges: always, as far as this build tells.
    #[must_use]
    pub fn kept_edges(&self) -> bool {
        true
    }

    /// Whether a fillet made meanwhile left a ride on an edge out: never, no fillet is made.
    #[must_use]
    pub fn left_a_ride(&self) -> bool {
        false
    }

    /// Whether a chamfer made meanwhile cut past an edge it was to keep: none is made.
    #[must_use]
    pub fn cut_past(&self) -> bool {
        false
    }

    /// Whether a round made meanwhile rolled past an edge it was to keep: none is made.
    #[must_use]
    pub fn rolled_past(&self) -> bool {
        false
    }
}

/// Every fillet this thread makes takes `overflow` until the returned scope is dropped: what a
/// lone constant round bigger than a face beside its edge does at that face's far edge (#30466).
/// With none held a fillet rolls past it ([`FilletOverflow::RollPast`]), as before the choice.
#[must_use = "the overflow holds only while the scope is kept"]
pub fn fillet_overflow_scope(overflow: FilletOverflow) -> FilletOverflowScope {
    #[cfg(feature = "solidcore")]
    {
        solidcraft_kernel_solidcore::fillet_overflow_scope(overflow)
    }
    #[cfg(not(feature = "solidcore"))]
    {
        let _ = overflow;
        FilletOverflowScope
    }
}
pub use solidcraft_kernel_api::{EdgeExact, FaceExact};
/// What splits faces or bodies (a plane, a face, a body, curves swept), over this build's body.
pub type SplitTool<'a> = solidcraft_kernel_api::SplitTool<'a, Body>;
/// Where lines meet: two lines' closest points, a line's plane crossing, by the kernel that runs
/// the call.
pub mod lines;
/// Meshes fitted as solids and repaired, by the kernel that runs the call.
pub mod mesh_fit;
/// The midsurface feature's geometry, answered by the kernel that runs the call.
pub mod midsurface;
/// A morph's checks, answered by the kernel that runs the call.
pub mod morph;
pub mod nets;
#[cfg(feature = "solidcore")]
pub mod ops;
#[cfg(feature = "solidcore")]
pub use ops::{join_apart, transform, union_apart};
pub mod picks;
pub mod planar;
pub mod points;
pub mod probe;
pub mod profiles;
pub mod projection;
#[cfg(feature = "solidcore")]
pub mod query;
pub mod record_eval;
pub use record_eval::{RecordCurve, RecordEvaluator, RecordSurface, record_curve, record_eval, record_surface};
mod report;
pub mod result_versions;
pub mod rigor;
pub mod runtime;
pub use report::{
    KernelRoute, active_backend, kernel_route, persistent_cache_backend, persistent_cache_kernel, route_spelling, route_spelling_words,
};
pub mod sections;
#[cfg(feature = "solidcore")]
mod sheets;
#[cfg(feature = "solidcore")]
pub use sheets::{
    extrude_sheet, extrude_sheet_whole_curves, loft_sheet, loft_sheet_with_rails, revolve_sheet, revolve_sheet_legacy_sides,
    revolve_sheet_whole_curves, sweep_sheet, sweep_sheet_point_path_whole_curves, sweep_sheet_point_path_with, sweep_sheet_points,
    sweep_sheet_points_with, sweep_sheet_whole_curves, sweep_sheet_with,
};
#[cfg(feature = "solidcore")]
pub mod splitface;
/// The stub kernel: the router's answers in a build without solidcore (§3, "The acceptance test").
#[cfg(not(feature = "solidcore"))]
pub mod stub;
#[cfg(feature = "solidcore")]
mod surface_ops;
#[cfg(feature = "solidcore")]
pub use surface_ops::{
    as_surface, blend_between, copy_faces, extend, extend_surface, extend_surface_growing_target, extend_surface_noted, extension_crossings,
    fill_closed_shells, morph_surface, patch_edges, patch_edges_across, patch_edges_on_face, patch_edges_report, patch_loops_across, remove_faces,
    reverse_faces, stitch, stitch_at_requested_tolerance, stitch_order, stitch_ranked, stitch_sheets, stitch_sheets_at_requested_tolerance, unstitch,
    unstitch_edges,
};
#[cfg(feature = "solidcore")]
pub mod surfaces;
#[cfg(feature = "solidcore")]
pub use surface_ops::stitch_as_surface;
pub mod tessellate;
pub mod threads;
pub mod topology;
/// T-splines: cages built, read, split and merged, and their sheets, by the kernel that runs the
/// call.
pub mod tspline;
pub mod validity;

pub use axes::{
    AxialPiece, AxisSpread, CommonAxis, axial_face_section, common_axis, extended_levels, face_neighbours, faces_about_axis, farthest_turn_about,
    meeting_levels, meeting_levels_on_axis, points_round_axis, revolution_axis, revolved_face_section, same_exact_surface, same_surface, turns_about,
    walls_draft_to, weld_section_ends,
};
pub use continuity::{Builds, built_by, continuity_levels};
pub use measure::{
    BodyMeasure, MassMeasure, TopoCounts, box_levels, faces_on_pull_plane, levels_along, levels_along_direction, measure, measure_inertia,
    measure_many, measure_mass, measure_mass_many, normals_past, pull_side_facts, reach_past, reaches_past_plane,
};
pub use picks::{
    CylinderFace, CylinderStart, EdgeBeside, EdgeCircle, EdgeSought, EndOpening, FieldKind, FlatHoleSupport, PieceSides, comb_edge_near, cone_face,
    cylinder_between_rims, cylinder_end_at, cylinder_face, cylinder_face_at, edge_beside, edge_circle, edge_closest_point, edge_distance,
    edge_middle, edge_middle_offset, end_opening, exact_cylinder_face, face_edge_indices, flat_hole_support, material_in_ring, split_piece_sides,
};
pub use projection::{PlanarPiece, PlanarSpline};
pub use rigor::with_rigor;
pub use runtime::{Stop, for_each_on_threads, kernel_thread, map_on_threads, stop_token};
/// The facts about a body's faces against a pull ([`pull_side_facts`]): kernel-api's types.
pub use solidcraft_kernel_api::pull_side;
pub use validity::{Crossing, SmlibCheck, Validity, crossing, largest_gap, validity};

use solidcraft_kernel_api::OpKind;

/// A kernel compiled into this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// solidcore, through its adapter (`solidcraft_kernel_solidcore::backend::Solidcore`): the
    /// kernel SolidCraft maintains, and the default.
    #[cfg(feature = "solidcore")]
    Solidcore,
    /// No kernel: the stub build (`--no-default-features`, `cargo xtask kernel-stub`), which has
    /// solidcore removed and runs no modelling operation.
    #[cfg(not(feature = "solidcore"))]
    Stub,
}

/// The kernel providing the sampled-path and cage queries for a pipe sweep.
pub fn pipe_geometry() -> Result<&'static dyn solidcraft_kernel_api::pipe::PipeGeometry> {
    match which(solidcraft_kernel_api::OpKind::Sweep) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(&solidcraft_kernel_solidcore::backend::Solidcore),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(KernelError::Failed(stub::NO_KERNEL.into())),
    }
}

/// The kernel that runs `op`. Only solidcore is compiled in, so it runs every operation; the stub
/// build has none. Marks `op`'s family used on this thread ([`result_versions::take_used`]).
#[must_use]
pub fn which(op: OpKind) -> Which {
    result_versions::mark(op);
    #[cfg(feature = "solidcore")]
    return Which::Solidcore;
    #[cfg(not(feature = "solidcore"))]
    return Which::Stub;
}

#[cfg(test)]
#[cfg(feature = "backend-loopback")]
mod handover_tests;

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    #[test]
    fn this_build_runs_every_operation_on_solidcore() {
        for &op in OpKind::ALL {
            assert_eq!(which(op), Which::Solidcore, "{}", op.name());
        }
    }
}

/// `bead` gives what the weld features call, under the same names and signatures, in both builds.
#[cfg(test)]
mod bead_names {
    use crate::bead::{
        self, AngleRange, BeadFace, BeadStop, BeadStretch, Chain, CornerRead, End, HoleUnder, JointRead, Meet, MeetRead, OutsideCorners, Placed,
        PlacedStop, Run, Size, StopCause, ToeUnproved,
    };
    use crate::{Body, Result};

    #[test]
    fn bead_gives_what_welds_call_in_both_builds() {
        type Within<'a> = &'a [Option<Vec<[f64; 2]>>];
        type Among = (Body, Vec<PlacedStop>, Vec<CornerRead>, Vec<ToeUnproved>);
        let _ = |b: &Body, r: &[Run], s: &[[f64; 2]], w: Within, e: [End; 2]| -> Result<(Body, Vec<CornerRead>, Vec<ToeUnproved>)> {
            bead::weld(b, r, BeadFace::Arc(0.0), s, w, e, &OutsideCorners::default())
        };
        let _ = |p: &[&Body], j: &[Placed], s: &[[f64; 2]], e: [End; 2], w: Within| -> Result<Among> {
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
        let _: fn(&[&Body], [(Placed, BeadFace); 2], Option<[usize; 2]>) -> Result<Body> = bead::corner_between;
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
