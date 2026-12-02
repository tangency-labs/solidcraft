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

pub mod planar;
pub mod rigid;
pub mod seg;
mod unit_vec3;
mod vec;

pub use cad_values::{Vec2, Vec3};
pub use unit_vec3::UnitVec3;
pub use vec::Vec2Geom;
pub use vec::Vec3Geom;

/// The maths traits, for a glob import.
pub mod prelude {
    pub use crate::Vec2Geom as _;
    pub use crate::Vec3Geom as _;
}
