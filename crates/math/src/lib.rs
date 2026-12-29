//! SolidCraft's shared maths on plain values.
//!
//! A feature's maths is the feature crate's own, on the plain values of `solidcraft-values` ([`Vec2`],
//! [`Vec3`]). What several features need lives here once: dot and cross products, lengths,
//! directions and interpolation ([`Vec2Geom`], [`Vec3Geom`]) and the unit vector ([`UnitVec3`]).
//! No feature crate keeps a maths module of its own, and none calls a kernel crate for it: a
//! kernel is reached through `kernel-api` only, for work on bodies, curves and surfaces.
//!
//! `use solidcraft_math::prelude::*` brings the traits into scope.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod aabb2;
pub mod affine;
pub mod analytic;
pub mod annotation;
pub mod arc_bands;
pub mod arc_start;
pub mod axis_geom;
pub mod bands;
pub mod bend_side;
pub mod box_parts;
mod chain;
/// The spacing of copies along a path by a straight line (a Pattern on Path's chain links).
pub mod chord_step;
pub mod circle_points;
pub mod close_points;
pub mod conic_segment;
pub mod cover;
pub mod curve_joins;
pub mod cylinder;
pub mod det;
pub mod dimension;
pub mod edge_ends;
pub mod ellipse_distance;
pub mod exact;
pub mod extrude;
pub mod facet_side;
pub mod facing;
pub mod frame;
pub mod interval;
pub mod label_place;
pub mod lay_against;
pub mod least_width;
pub mod line_pair;
pub mod loop_close;
pub mod loop_corner;
pub mod loop_flatten;
pub mod loop_lines;
pub mod mass;
pub mod moved_end;
pub mod narrow_bump;
pub mod offset_ends;
pub mod panel_drill;
pub mod parted;
pub mod path;
pub mod placed_copy;
pub mod planar;
mod plane;
pub mod plane_geom;
pub mod plate_samples;
pub mod polyline;
mod profile;
pub mod rigid;
pub mod rigid_match;
pub mod round_step;
pub mod runs_along;
pub mod sheet_crossing;
pub mod sheet_tear;
pub mod simplify;
pub mod sketch;
pub mod space_section;
pub mod split_curve;
pub mod spread;
pub mod stepped_lines;
pub mod symmetry;
pub mod tangent_chain;
pub mod tangent_draft;
mod text_corner;
pub mod thickness_ramp;
pub mod torus_view;
pub mod touch;
mod unit_vec3;
mod vec;
/// The vector maths under main's module name (`cad_geom::vec_geom`).
pub mod vec_geom {
    pub use crate::EPS;
    pub use crate::vec::*;
}
pub mod vector;
pub mod view_orientation;

pub use aabb2::Aabb2;
pub use chain::*;
pub use planar::Box2;
pub use plane::PlaneGeom;
pub use profile::ArcMap;
pub use profile::Loop2Geom;
pub use profile::MAX_DERIVATIVE_ORDER;
pub use profile::PreparedRegion2;
pub use profile::Region2Geom;
pub use profile::RegionClip;
pub use profile::Seg2Geom;
pub use profile::Similarity2;
pub use profile::bezier;
pub use profile::binom;
pub use profile::coordinates;
pub use profile::regions_apart;
pub use rigid::{Rigid2, Rigid3};
pub use solidcraft_values::{Loop2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Plane, Region2, Seg2, Vec2, Vec3};
pub use text_corner::{TextCorner, WidestPlacement, cubic_cleanup_corners, cubic_cleanup_corners_for_diagonal, cubic_widest_placement};
pub use unit_vec3::UnitVec3;
pub use vec::UNIT_ZERO_SQ;
pub use vec::Vec2Geom;
pub use vec::Vec3Geom;
pub use vec::{line_point_distance, nearest_on_polylines, span_along};

/// A computation refused for its input (numbers that are not finite, a map that cannot be
/// formed): main's `cad_geom::Refused`, for the maths moved here from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("invalid argument")
    }
}

impl std::error::Error for Refused {}

/// What two lengths or coordinates may differ by and still be taken as equal.
pub const EPS: f64 = 1e-9;

/// The maths traits, for a glob import.
pub mod prelude {
    pub use crate::Loop2Geom as _;
    pub use crate::PlaneGeom as _;
    pub use crate::Region2Geom as _;
    pub use crate::Seg2Geom as _;
    pub use crate::Vec2Geom as _;
    pub use crate::Vec3Geom as _;
    pub use crate::det::DetMath as _;
}
