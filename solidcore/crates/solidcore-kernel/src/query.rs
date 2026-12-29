//! Read-only queries on B-reps and geometry: closest point, point
//! classification, bounding boxes, adjacency lookups, manifold checks.
//!
//! Upstream: `SmPointClass`, `SmRayTracer`, `SmExtent*`, `SmPseudoBox`,
//! `SmTopologyTraverser` in `source/SMLib`, and `SM_API/SmApiQueries`.

pub mod api_queries;
pub mod boundary_points;
pub mod brep;
pub mod circle_edge;
pub mod contact;
pub mod continuity;
pub mod curve;
pub mod curve_folds;
pub mod curve_surface_gap;
pub mod deviation;
pub mod distance_bound;
pub mod dividing_cut;
pub mod edge;
pub mod edge_contacts;
pub mod edge_turn;
#[cfg(any(test, feature = "test-support"))]
#[allow(
    clippy::all,
    clippy::pedantic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code,
    missing_docs,
    reason = "test support: test code, built outside `cfg(test)` only for the unit tests of the layer crates above"
)]
pub mod exact;
pub mod face;
pub mod face_chart;
pub mod face_normal_angle;
mod face_surface;
pub mod faces_continue;
pub mod farthest_point;
pub mod flush_contact;
pub mod foot_lines;
pub mod joint_offset;
pub mod like_features;
pub mod line_contact;
mod line_meeting;
pub mod r#loop;
pub mod loop_nesting;
pub mod moved_face;
pub mod normal;
pub mod offset_wall;
pub mod open_slots;
pub mod overhangs;
pub mod path_plane;
mod planar_disjoint;
pub mod plane_touch;
pub mod point_identity;
pub mod poly;
pub mod poly_properties;
pub mod proved_pcurve;
pub mod pull_side;
pub mod reach_past;
pub mod rim_turn;
pub mod same_surface;
pub mod seam_bound;
pub mod section_corners;
pub mod self_intersection;
pub mod shared_edges;
pub mod sheet_bend;
pub mod tangent_edge;
pub mod tangent_side;
pub mod tess;
pub mod tool_fit;
pub mod tool_reach;
pub mod touching_faces;
pub mod trim_onto_domain;
pub mod vertex_meet;
pub mod walls_square;

pub use face_surface::{
    face_line_hits, face_surface_feet, face_surface_heights, face_surface_intersect, FaceLineHit,
    SurfaceFoot, SurfaceHeight,
};
pub use line_meeting::{
    distance_across_surface, line_unit_direction, nearer_line_meeting, nearest_line_hit,
    point_along_line,
};
