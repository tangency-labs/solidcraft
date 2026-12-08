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

pub mod numbered;
mod plane;
// `profile` and `rigid` move into cad-geom (#28568 and the fold after it); their transcendental
// calls go through `cad_geom::det` there.
#[allow(clippy::disallowed_methods)]
mod profile;
#[allow(clippy::disallowed_methods)]
pub mod rigid;

/// The unit vector is the neutral placement maths' (`cad-geom`), so a kernel's interface names
/// the same type.
pub use cad_geom::UnitVec3;
/// The boxes and chains are `cad-geom`'s too, named here until this crate's callers name them
/// there.
pub use cad_geom::ring::*;
/// The vector maths is `cad-geom`'s (`vec_geom`), named here until this crate's callers name it
/// there.
pub use cad_geom::vec_geom::{EPS, UNIT_ZERO_SQ, Vec2Geom, Vec3Geom, line_point_distance, span_along};
pub use cad_geom::{Aabb2, Box2};
pub use cad_values::{Loop2, MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Plane, Region2, Seg2, Vec2, Vec3};
pub use plane::PlaneGeom;
pub use profile::ArcMap;
pub use profile::Loop2Geom;
pub use profile::MAX_DERIVATIVE_ORDER;
pub use profile::Region2Geom;
pub use profile::Seg2Geom;
pub use profile::Similarity2;
pub use profile::bezier;
pub use profile::binom;
pub use profile::coordinates;
pub use profile::regions_apart;
pub use rigid::{Rigid2, Rigid3};

/// The maths traits, for a glob import.
pub mod prelude {
    pub use crate::Loop2Geom as _;
    pub use crate::PlaneGeom as _;
    pub use crate::Region2Geom as _;
    pub use crate::Seg2Geom as _;
    pub use cad_geom::det::DetMath as _;
    pub use cad_geom::prelude::*;
}
