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
//! region booleans and extrusion, prism sections),
//! [`cell_grid`] (the cells of a grid over a profile), [`profile`] (line families clipped to a
//! region), [`shaft_spline`] (the outlines of a splined shaft and its hub from plain numbers).
//!
//! Operations change the body they are given, as the kernel does. An application that keeps
//! its input copies it first ([`Body::copy`]).
#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]
#![cfg_attr(not(test), deny(clippy::float_arithmetic))]

pub mod affine;
pub mod axial_section;
pub mod bead;
pub mod blend;
pub mod blend_definition;
pub mod blend_surface;
pub mod board_drill;
pub mod body;
pub mod boolean;
pub mod bore_copies;
pub mod bspline;
pub mod cam;
pub mod cancel;
pub mod cap;
pub mod cell_grid;
pub mod check;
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
pub mod cylinder_wall;
pub mod datum;
pub mod develop;
pub mod dogbone;
pub mod dome;
pub mod dxf;
pub mod edge_contacts;
pub mod error;
pub mod eval_curve;
pub mod extend;
pub mod extended_levels;
pub mod face_pair;
pub mod face_surface;
pub mod faceted;
pub mod faceted_exchange;
pub mod facing_trough;
pub mod file;
pub mod finger_joint;
pub mod fit_projection;
pub mod footprint;
pub mod form_cage;
pub mod form_curves;
pub mod form_fill;
pub mod form_guide_curves;
pub mod form_match;
pub mod form_pipe;
pub mod form_subdivision;
pub mod form_surface_replace;
pub mod form_transform;
pub mod forms_view_queries;
pub mod frame_gusset;
pub mod frame_member;
pub mod frame_trim;
pub mod fuel;
pub mod gap_wedge;
pub mod heal;
pub mod history;
pub mod hlr;
pub mod hole_spacing;
pub mod hole_stacks;
pub mod joint_offset;
pub mod joint_turn;
pub mod keep_edge;
pub mod label;
pub mod lighten;
pub mod line_split;
pub mod measure;
pub mod mesh;
pub mod mesh_edit;
pub mod mid_joint;
pub mod mid_sheet;
pub mod morph;
pub mod network;
pub mod offset;
pub mod order;
pub mod ordered_solve;
pub mod outline;
pub mod paper_gaps;
pub mod parameter_line;
pub mod path_plane;
pub mod pcurve;
pub mod pick;
pub mod plate_contact;
pub mod point_identity;
pub mod prism;
pub mod profile;
pub mod provenance;
pub mod query;
pub mod rational_rim;
#[doc(hidden)]
pub use solidcore::eval::ray_spline;
#[doc(hidden)]
pub use solidcore::eval::ray_tensor;
pub mod record_check;
pub mod round_face;
pub mod ruled_strip;
pub mod scan_align;
pub mod section_corners;
pub mod section_reach;
pub mod session;
pub mod shaft_spline;
pub mod sketch_arc;
pub mod spline_projection;
pub mod spline_space;
pub mod split;
pub mod step_assembly;
pub mod stitch;
pub mod stop;
pub mod stroke_runs;
pub mod surface;
pub mod surface_cvs;
pub mod surface_intersection;
pub mod sweep;
pub mod sweep_definition;
pub mod tangent;
pub mod trim;
pub mod tube_cope;
pub mod untrim;
pub mod vertex_chamfer;
pub mod vertex_meet;

pub use blend::band_room;
pub use blend::blend;
pub use blend::blend_ordered;
pub use blend::blend_with;
pub use blend::carried_faces;
pub use blend::carried_faces_ordered;
pub use blend::chamfer_sides;
pub use blend::chamfer_sides_facing;
pub use blend::chamfer_sides_facing_with;
pub use blend::chamfer_sides_ordered;
pub use blend::chamfer_sides_ordered_with;
pub use blend::chamfer_sides_with;
pub use blend::edge_faces_along;
pub use blend::edge_faces_along_ordered;
pub use blend::edges_share_wedge;
pub use blend::fillet_variable;
pub use blend::fillet_variable_chain_from;
pub use blend::fillet_variable_from;
pub use blend::fillet_variable_from_with;
pub use blend::fillet_variable_ordered;
pub use blend::fillet_variable_ordered_with;
pub use blend::fillet_variable_with;
pub use blend::tangent_chain;
pub use blend::BandRoom;
pub use blend::Blend;
pub use blend::BlendOptions;
pub use blend::Blended;
pub use blend::CarriedFace;
pub use blend::ChamferCorner;
pub use blend::ChamferSecond;
pub use blend::Corners;
pub use blend::EndRoom;
pub use blend::Hole;
pub use blend::HoleEdge;
pub use blend::Room;
pub use blend::SetBack;
pub use blend::Turn;
pub use body::backward_sheet_faces;
pub use body::make_box;
pub use body::make_cone;
pub use body::make_cylinder;
pub use body::make_sphere;
pub use body::make_torus;
pub use body::Body;
pub use body::Contract;
pub use body::TurnedOver;
pub use boolean::BooleanOp;
pub use check::CheckLevel;
pub use check::CheckReport;
pub use contact::flush_contact_points;
pub use contact::Gap;
pub use error::Error;
pub use error::ErrorClass;
pub use error::FailureCode;
pub use error::FitKind;
pub use error::OffsetRefusal;
pub use error::OpenLoop;
pub use error::RecordEntity;
pub use error::Result;
pub use error::RoomReason;
pub use error::SolidTest;
pub use error::Unblendable;
pub use error::Unsoundness;
pub use faceted::faceted_volume;
pub use lighten::build_lighten_pockets;
pub use lighten::build_pocket_regions;
pub use lighten::cut_pockets;
pub use lighten::preview_pockets_with_locations;
pub use lighten::resolve_cut_depth;
pub use lighten::ChamferLocation;
pub use lighten::EdgeBlender;
pub use lighten::FilletLocation;
pub use lighten::LightenConfig;
pub use lighten::ManufacturingMethod;
pub use lighten::PocketDepthSpec;
pub use lighten::TaperExtruder;
pub use measure::centroid_and_mean_radius;
pub use measure::distance_across_surface;
pub use measure::nearer_line_meeting;
pub use measure::point_along_line;
pub use measure::point_displacement;
pub use measure::point_distance;
pub use measure::points_meet;
pub use measure::unit_direction;
pub use measure::ClassifiedPoint;
pub use measure::Distance;
pub use measure::EdgeCurve;
pub use measure::EdgePoint;
pub use measure::EdgeRayPoint;
pub use measure::FaceCentroid;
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
pub use measure::SquareFaceLevel;
pub use measure::EDGE_POINTS_MAX;
pub use offset::draft;
pub use offset::offset_faces;
pub use offset::offset_sheet;
pub use offset::offset_surface;
pub use offset::shell;
pub use offset::thicken;
pub use order::Order;
pub use solidcore::mesh_reduce::ReducedMesh;
pub use step_assembly::placed_bodies;
pub use step_assembly::PlacedBody;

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

#[cfg(test)]
mod ball_corner_tests;
#[cfg(test)]
mod dome_tests;
#[cfg(test)]
mod noisy_round_tests;
#[cfg(test)]
mod test_corpus;
#[cfg(test)]
mod tests;
