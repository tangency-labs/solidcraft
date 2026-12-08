//! The router's bodies from profiles ([`solidcraft_kernel_api::profiles::Profiles`]), as
//! `solidcraft_kernel::profiles`: a profile of curves in space revolved or extruded, a sheet of
//! planar faces, a ball, the pieces a record curve gives a profile, and a planar segment's Bézier
//! spans.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::affine::Matrix;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::profiles::Profiles;
use solidcraft_kernel_api::record::Seg2;
use solidcraft_kernel_api::record::brep::Curve;

pub use solidcraft_kernel_api::profiles::{ProfileCurve, ProfileRefused};

use crate::Body;
#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The largest coordinate a profile's body may reach (mm).
#[cfg(feature = "solidcore")]
pub const MAX_COORD: f64 = <Solidcore as Profiles>::MAX_COORD;
/// The stub build makes no profile's body, so no coordinate is in range.
#[cfg(not(feature = "solidcore"))]
pub const MAX_COORD: f64 = f64::NAN;

/// The kernel's zone tolerance: how near two points are the same point (mm).
///
/// # Errors
///
/// The kernel's refusal.
pub fn zone_tolerance() -> Result<f64, ProfileRefused> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.zone_tolerance(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProfileRefused(NO_KERNEL.into())),
    }
}

/// The closed `profile` turned `angle` (radians) about the line through `origin` along `axis`;
/// `cap` closes the ends of a turn short of a whole one. With `place`, the body is then moved by
/// that affine map (rows the images of x, y and z, then the translation), by the kernel's own move
/// of the body it made.
///
/// # Errors
///
/// The kernel's refusal: a profile that is not closed or not planar, an axis of no length, a
/// turn out of range, numbers that are not finite.
pub fn revolve_curves(
    profile: &[ProfileCurve],
    origin: [f64; 3],
    axis: [f64; 3],
    angle: f64,
    cap: bool,
    place: Option<&Matrix>,
) -> Result<Body, ProfileRefused> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.revolve_curves(profile, origin, axis, angle, cap, place),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProfileRefused(NO_KERNEL.into())),
    }
}

/// The closed `profile` moved `distance` along `direction`, its walls straight; `cap` closes
/// both ends.
///
/// # Errors
///
/// The kernel's refusal: a profile that is not closed or not planar, a distance out of range, a
/// direction of no length.
pub fn extrude_curves(profile: &[ProfileCurve], direction: [f64; 3], distance: f64, cap: bool) -> Result<Body, ProfileRefused> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.extrude_curves(profile, direction, distance, cap),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProfileRefused(NO_KERNEL.into())),
    }
}

/// A sheet of planar faces bounded by the closed `loops`.
///
/// # Errors
///
/// The kernel's refusal of the curves, or nothing made.
pub fn planar_faces(loops: &[ProfileCurve]) -> Result<Body, ProfileRefused> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.planar_faces(loops),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProfileRefused(NO_KERNEL.into())),
    }
}

/// A ball of `radius` about `center`, moved by `place` as [`revolve_curves`] moves its body.
///
/// # Errors
///
/// The kernel's refusal: a centre that is not finite, a radius that is not positive, a map that
/// is not a regular one.
pub fn ball(center: [f64; 3], radius: f64, place: Option<&Matrix>) -> Result<Body, ProfileRefused> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.ball(center, radius, place),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProfileRefused(NO_KERNEL.into())),
    }
}

/// Record curve `curve` over `interval`, as the profile curves that are it.
///
/// # Errors
///
/// The kernel's refusal: an interval that is not finite and increasing, a curve no profile
/// takes (an intersection curve).
pub fn curve_pieces(curve: &Curve, interval: [f64; 2]) -> Result<Vec<ProfileCurve>, ProfileRefused> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.curve_pieces(curve, interval),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProfileRefused(NO_KERNEL.into())),
    }
}

/// A planar segment's homogeneous Bézier spans `(x w, y w, w)`, in the direction it runs: a
/// line one span of degree 1, an arc rational quadratics of at most a quarter turn each, the
/// others their own control points. `None` for a segment the kernel's profile does not read
/// (an arc past two turns, a Bézier of no degree).
pub fn seg_spans(seg: &Seg2) -> Option<Vec<Vec<[f64; 3]>>> {
    match which(OpKind::Profiles) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.seg_spans(seg),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}
