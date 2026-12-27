//! SolidCraft's shared maths on plain values.
//!
//! A feature's maths is the feature crate's own, on the plain values of `cad-values` ([`Vec2`],
//! [`Vec3`]). What several features need lives here once: dot and cross products, lengths,
//! directions and interpolation ([`Vec2Geom`], [`Vec3Geom`]) and the unit vector ([`UnitVec3`]).
//! No feature crate keeps a maths module of its own, and none calls a kernel crate for it: a
//! kernel is reached through `kernel-api` only, for work on bodies, curves and surfaces.
//!
//! `use solidcraft_math::prelude::*` brings the traits into scope.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod sort;
pub use sort::{CollectBTree, SliceSort, btree_map_from, btree_set_from, f64_total as sort_f64};

/// The unit vector is the neutral placement maths' (`cad-geom`), so a kernel's interface names
/// the same type.
pub use cad_geom::UnitVec3;
/// The spacing of copies along a path by a straight line (a Pattern on Path's chain links) is
/// `cad-geom`'s, named here as the other path maths.
pub use cad_geom::chord_step;
/// The profile and sketch-plane maths and the profile numbering are `cad-geom`'s, named here
/// until this crate's callers name them there.
pub use cad_geom::numbered;
pub use cad_geom::plane_geom::PlaneGeom;
pub use cad_geom::profile::{
    ArcMap, Loop2Geom, MAX_DERIVATIVE_ORDER, Region2Geom, Seg2Geom, Similarity2, TextCorner, bezier, binom, coordinates, cubic_cleanup_chord,
    cubic_cleanup_corners, cubic_cleanup_corners_for_diagonal, cubic_widest_placement, quadratic_cleanup_chord, regions_apart,
};
pub use cad_geom::rigid::{Rigid2, Rigid3};
/// The boxes and chains are `cad-geom`'s too, named here until this crate's callers name them
/// there.
pub use cad_geom::ring::*;
/// The vector maths is `cad-geom`'s (`vec_geom`), named here until this crate's callers name it
/// there.
pub use cad_geom::vec_geom::{EPS, UNIT_ZERO_SQ, Vec2Geom, Vec3Geom, line_point_distance, nearest_on_polylines, span_along};
pub use cad_geom::{Aabb2, Box2};
pub use cad_values::{Loop2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Plane, Region2, Seg2, Vec2, Vec3};

/// The maths traits, for a glob import.
pub mod prelude {
    pub use cad_geom::det::DetMath as _;
    pub use cad_geom::prelude::*;
}
