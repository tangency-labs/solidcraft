//! # solidcore-ops
//!
//! The modelling operations applications built on solidcore call: each a sequence of kernel
//! calls, with the record converted through `solidcore-convert` (docs/layers.md). Ops chooses
//! (entities, parameters, defaults), sequences kernel calls, converts, and compares the numbers
//! the kernel returns with tolerances. It computes no geometric quantity of its own: no square
//! root, trigonometry, product, normalising or solve (clippy `disallowed-methods`, this crate's
//! `clippy.toml`). Arithmetic operators cannot be banned by clippy: review is the guard.
//!
//! What every family shares:
//! - [`session`]: the one process kernel, the fixes the application names, the panic guard, the
//!   call running now and the failure callback;
//! - [`cancel`]: stopping the calls of work nobody waits for any more ([`Error::Cancelled`]);
//! - [`fuel`]: a deterministic work budget per call, so a call going nowhere stops early
//!   ([`Error::OutOfFuel`]);
//! - [`Error`]: why an operation failed, as data (the application words it);
//! - [`Body`]: a kernel body, with primitives, copy and transform, counts and volume, `.smb`
//!   bytes ([`file`]) and the validity check ([`check`]), and the record both ways
//!   ([`Body::from_record`], [`Body::to_record`]) with the [`Order`] that takes record indices to
//!   the kernel's entities;
//! - `finish`: the result contract, from what the input was (crate-internal: the families use it);
//! - [`provenance`]: the hook an application's construction history rides on.
//! - [`affine`]: the maps a body or a curve is moved by, from an application's numbers.
//!
//! The families: [`measure`] (mass properties, area, box, point class, gap samples, the picks'
//! distances and normals), [`contact`] (whether bodies meet, their boundary distance),
//! [`pick`] (the edge or vertex nearest a point), [`boolean`], [`stitch`], [`prism`] (planar
//! region booleans and extrusion, prism sections), [`profile`] (line families clipped to a
//! region), [`lines`] (where two lines come closest, where a line crosses a plane).
//!
//! Operations change the body they are given, as the kernel does. An application that keeps
//! its input copies it first ([`Body::copy`]).
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), deny(clippy::float_arithmetic))]

pub mod affine;
pub mod axial_section;
pub mod bead;
pub mod beside;
pub mod blend;
pub mod blend_definition;
pub mod blend_feet;
pub mod blend_surface;
pub mod body;
pub mod boolean;
pub mod bspline;
pub mod cancel;
pub mod cap;
pub mod check;
pub mod cone_gap;
pub mod cone_plug;
pub mod conic_projection;
pub mod constraint;
pub mod contact;
pub mod continuity;
pub mod curve;
pub mod curve_fit;
pub mod curve_gap;
pub mod curve_knots;
pub mod curve_plane;
pub mod curve_sweep;
pub mod cylinder_circle;
pub mod cylinder_wall;
pub mod datum;
pub mod develop;
pub mod dome;
#[cfg(test)]
mod dome_tests;
pub mod dxf;
pub mod edge_contacts;
pub(crate) mod edge_convexity;
pub mod emboss;
pub mod endpoint_incidence;
pub mod error;
pub mod eval_curve;
pub mod eval_surface;
pub mod extend;
pub mod extended_levels;
pub mod face_pair;
pub mod face_surface;
pub mod faceted;
pub mod faceted_exchange;
pub mod facing_trough;
pub mod file;
pub mod fit_projection;
pub mod flat_cap;
pub mod foot_blend;
pub mod footprint;
pub mod form_cage;
pub mod form_clearance;
pub mod form_curves;
pub mod form_fill;
pub mod form_guide_curves;
pub mod form_match;
pub mod form_pipe;
pub mod form_subdivision;
pub mod form_surface_replace;
pub mod form_transform;
pub mod forms_view_queries;
pub mod fuel;
pub mod gap_wedge;
pub mod heal;
pub mod history;
pub mod hlr;
pub mod hole_support;
pub mod joint_offset;
pub mod joint_turn;
pub mod label;
pub mod like_features;
pub mod line_split;
pub mod lines;
pub mod loft_relimit;
pub mod lump;
pub mod measure;
pub mod mesh_edit;
pub mod mesh_fit;
pub mod mid_joint;
pub mod mid_outline;
pub mod mid_sheet;
pub mod morph;
pub mod narrow_sides;
pub mod net_sheet;
pub mod network;
pub mod offset;
pub mod offset_wall;
pub mod order;
pub mod ordered_solve;
pub mod outline;
pub mod parameter_line;
pub mod path_plane;
pub mod pcurve;
pub mod pick;
pub mod point_identity;
pub mod prism;
pub mod probe;
pub mod profile;
pub mod provenance;
pub mod pull_side;
pub mod query;
pub mod rational_rim;
/// The log of the construction paths each blend tries (feature `attempts`; off, nothing).
pub use solidcore::attempts;
#[doc(hidden)]
pub use solidcore::eval::ray_spline;
#[doc(hidden)]
pub use solidcore::eval::ray_tensor;
/// A display mesh thinned face by face within a bounded error.
pub use solidcore::feature_simplify;
/// The controls of a cage made symmetric, on the record's points.
pub use solidcore::form_symmetry;
pub mod record_check;
pub mod revolve_plane;
pub mod round_end;
pub mod ruled_strip;
pub mod seam_ends;
pub mod section_corners;
pub mod section_nearest;
pub mod session;
pub mod short_edges;
pub mod sketch_arc;
pub mod spline;
pub mod spline_projection;
pub mod spline_space;
pub mod split;
pub mod step_assembly;
pub mod stitch;
pub mod stop;
pub mod surface;
pub mod surface_cvs;
pub mod surface_intersection;
pub mod sweep;
pub mod sweep_definition;
pub mod swept_volume;
pub mod symmetry;
pub mod tangent;
pub mod terminals;
#[cfg(test)]
mod terminals_tests;
pub mod threads;
pub mod trim;
pub mod tspline_attach;
pub mod tspline_fill;
pub mod tspline_sheet;
pub mod untrim;
pub mod vertex_chamfer;
pub mod vertex_meet;
pub mod wall_scan;
#[cfg(test)]
mod wall_scan_tests;

pub use blend::band_room;
pub use blend::blend;
pub use blend::blend_ordered;
pub use blend::blend_ordered_with_turns;
pub use blend::blend_over_holes;
pub use blend::blend_with;
pub use blend::blend_with_turns;
pub use blend::candidate_under;
pub use blend::carried_faces;
pub use blend::carried_faces_ordered;
pub use blend::carried_loop_ordered;
pub use blend::carry_on;
pub use blend::carry_on_loop;
pub use blend::chamfer_first_faces_ordered;
pub use blend::chamfer_first_faces_steady_ordered;
pub use blend::chamfer_reaches;
pub use blend::chamfer_sides;
pub use blend::chamfer_sides_facing;
pub use blend::chamfer_sides_facing_each;
pub use blend::chamfer_sides_facing_with;
pub use blend::chamfer_sides_ordered;
pub use blend::chamfer_sides_ordered_with;
pub use blend::chamfer_sides_with;
pub use blend::chamfer_size_estimate;
pub use blend::chamfers_cut_past;
pub use blend::edge_faces_along;
pub use blend::edge_faces_along_ordered;
pub use blend::edge_rides_left;
pub use blend::edges_kept;
pub use blend::edges_share_wedge;
pub use blend::fill_past_rim;
pub use blend::fill_past_rim_ordered;
pub use blend::fillet_measured_chain_from;
pub use blend::fillet_variable;
pub use blend::fillet_variable_chain_from;
pub use blend::fillet_variable_chain_from_section;
pub use blend::fillet_variable_chains_from;
pub use blend::fillet_variable_from;
pub use blend::fillet_variable_from_section;
pub use blend::fillet_variable_from_with;
pub use blend::fillet_variable_ordered;
pub use blend::fillet_variable_ordered_with;
pub use blend::fillet_variable_with;
pub use blend::fit_step;
pub use blend::flares_run_on;
pub use blend::hold_line_radii;
pub use blend::largest_that_fits;
pub use blend::largest_that_fits_near;
pub use blend::largest_that_serves;
pub use blend::lost_beside;
pub use blend::may_have_cones;
pub use blend::plane_face_survives;
pub use blend::raised_ordered;
pub use blend::rolled_off_other_face;
pub use blend::rounds_rolled_past;
pub use blend::run_on_turns_ordered;
pub use blend::square_wall_refusals;
pub use blend::tangent_chain;
pub use blend::tangent_chain_with;
pub use blend::tangent_chains_with;
pub use blend::then_at_end_rims;
pub use blend::with_bores_unread;
pub use blend::with_searched_sizes;
pub use blend::with_voids_kept;
pub use blend::BandFeatureKind;
pub use blend::BandRoom;
pub use blend::Blend;
pub use blend::BlendOptions;
pub use blend::Blended;
pub use blend::Carried;
pub use blend::CarriedFace;
pub use blend::CarriedLoop;
pub use blend::CarryOnBool;
pub use blend::CarryOnOps;
pub use blend::ChamferCorner;
pub use blend::ChamferSecond;
pub use blend::Corners;
pub use blend::EdgeOverflow;
pub use blend::EdgeTurn;
pub use blend::EndRoom;
pub use blend::FillPastRim;
pub use blend::FitRefusal;
pub use blend::FitSearch;
pub use blend::Hole;
pub use blend::HoleEdge;
pub use blend::Lids;
pub use blend::OverHoles;
pub use blend::PastTurn;
pub use blend::Raised;
pub use blend::RimBound;
pub use blend::Room;
pub use blend::RoundSection;
pub use blend::SetBack;
pub use blend::StepCause;
pub use blend::StepFailure;
pub use blend::Turn;
pub use blend::FIT_CANDIDATES;
pub use blend::{chamfers_as_before, ChamfersAsBeforeScope};
pub use blend::{estimated_sizes, with_estimated_sizes};
pub use blend::{no_other_run_ons, NoOtherRunOnsScope};
pub use blend::{open_holes_ordered, OpenHole};
pub use blend::{rim_chamfer_scales, with_rim_chamfers, RimChamfers};
pub use body::backward_sheet_faces;
pub use body::make_box;
pub use body::make_cone;
pub use body::make_cylinder;
pub use body::make_point;
pub use body::make_sphere;
pub use body::make_tetrahedron;
pub use body::make_torus;
pub use body::make_wedge;
pub use body::make_wire;
pub use body::Body;
pub use body::Contract;
pub use body::TurnedOver;
pub use boolean::BooleanOp;
pub use check::CheckLevel;
pub use check::CheckReport;
pub use contact::bodies_touch_along_line;
pub use contact::flush_contact_points;
pub use contact::Gap;
pub use contact::TouchingFace;
pub use error::EdgeCloses;
pub use error::Error;
pub use error::ErrorClass;
pub use error::FailureCode;
pub use error::FitKind;
pub use error::OffsetRefusal;
pub use error::OpenLoop;
pub use error::RecordEntity;
pub use error::RefusedAt;
pub use error::Result;
pub use error::RoomReason;
pub use error::SolidTest;
pub use error::Unblendable;
pub use error::UncertifiedWhy;
pub use error::Unsoundness;
pub use faceted::faceted_volume;
pub use foot_blend::foot_blend_body;
pub use measure::centroid_and_mean_radius;
pub use measure::distance_across_surface;
pub use measure::nearer_line_meeting;
pub use measure::point_along_line;
pub use measure::point_displacement;
pub use measure::point_distance;
pub use measure::points_meet;
pub use measure::unit_direction;
pub use measure::BodyQueries;
pub use measure::ClassifiedPoint;
pub use measure::Distance;
pub use measure::EdgeCurve;
pub use measure::EdgePoint;
pub use measure::EdgeRayPoint;
pub use measure::FaceCentroid;
pub use measure::FaceIn;
pub use measure::FaceRayHit;
pub use measure::GapSample;
pub use measure::MassPropertiesEstimate;
pub use measure::MaterialSides;
pub use measure::MembersClosest;
pub use measure::Normal;
pub use measure::PointClass;
pub use measure::PointLocation;
pub use measure::PointNormalFace;
pub use measure::PointSetSummary;
pub use measure::RayEntity;
pub use measure::RayHit;
pub use measure::RimCircle;
pub use measure::SquareFaceLevel;
pub use measure::EDGE_POINTS_MAX;
pub use offset::draft;
pub use offset::offset_faces;
pub use offset::offset_sheet;
pub use offset::offset_surface;
pub use offset::shell;
pub use offset::thicken;
pub use offset::thicken_closed;
pub use order::Order;
pub use solidcore::mesh_cut;
pub use solidcore::mesh_reduce::ReducedMesh;
pub use step_assembly::placed_bodies;
pub use step_assembly::PlacedBody;
pub use tangent::ChainAngles;

/// Reduce a mesh under the current cooperative cancellation context.
pub fn reduce_mesh(
    positions: &[[f64; 3]],
    indices: &[u32],
    corner_normals: Option<&[[f64; 3]]>,
    target_triangles: usize,
) -> Result<ReducedMesh> {
    solidcore::mesh_reduce::reduce_mesh_normalized_outward_with_cancel(
        positions,
        indices,
        corner_normals,
        target_triangles,
        cancel::is_cancelled,
    )
    .map_err(error::status)
}

/// Cut a mesh with the plane given by its origin and normal, under the current cooperative
/// cancellation context, and with a `fill` cap the loops of the cut on every side kept.
pub fn cut_mesh(
    source: mesh_cut::Source<'_>,
    [origin, normal]: [[f64; 3]; 2],
    keep: mesh_cut::Keep,
    limit: usize,
    fill: Option<impl mesh_cut::cap::Fill>,
) -> Result<(mesh_cut::Cut, mesh_cut::cap::Capped)> {
    let stop = cancel::is_cancelled;
    let mut cut =
        mesh_cut::cut(source, origin, normal, keep, limit, stop).map_err(error::status)?;
    let capped = match fill {
        Some(fill) => {
            mesh_cut::cap::cap(&mut cut, normal, limit, stop, fill).map_err(error::status)?
        }
        None => mesh_cut::cap::Capped::default(),
    };
    Ok((cut, capped))
}

#[cfg(test)]
mod ball_corner_tests;
#[cfg(test)]
mod noisy_round_tests;
#[cfg(test)]
mod test_corpus;
#[cfg(test)]
mod tests;
