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
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The largest coordinate a profile's body may reach (mm).
#[cfg(feature = "solidcore")]
pub const MAX_COORD: f64 = <Solidcore as Profiles>::MAX_COORD;
/// The stub build makes no profile's body, so no coordinate is in range.
#[cfg(not(feature = "solidcore"))]
pub const MAX_COORD: f64 = f64::NAN;

/// The body the kernel the route asks first for profiles makes (`ask`), adopted as a body made
/// from no operands; else solidcore's (`solidcore`), a refusal both make counted as that
/// ([`crate::held_kernel::reran`]).
#[cfg(feature = "solidcore")]
fn held(
    ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<std::sync::Arc<dyn HeldBody>, BackendError>>,
    solidcore: impl FnOnce() -> Result<Body, ProfileRefused>,
) -> Result<Body, ProfileRefused> {
    let what = OpKind::Profiles.name();
    let refused = |e: crate::KernelError| ProfileRefused(e.to_string());
    if let Some(made) = crate::held_kernel::ask(what, ask) {
        return made.and_then(solidcraft_kernel_solidcore::adopt::made_from_nothing).map_err(refused);
    }
    // solidcore's refusal keeps its own words: only its rerun is counted.
    let mut words = None;
    let made = crate::held_kernel::reran(what, || {
        solidcore().map_err(|e| {
            let kernel = crate::KernelError::Failed(e.0.clone());
            words = Some(e);
            kernel
        })
    });
    made.map_err(|e| words.unwrap_or_else(|| refused(e)))
}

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
        Which::Solidcore => {
            let ask = |k: &dyn HeldKernel| k.revolve_curves(profile, origin, axis, angle, cap, place);
            held(ask, || Solidcore.revolve_curves(profile, origin, axis, angle, cap, place))
        }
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
        Which::Solidcore => {
            held(|k| k.extrude_curves(profile, direction, distance, cap), || Solidcore.extrude_curves(profile, direction, distance, cap))
        }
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
        Which::Solidcore => held(|k| k.planar_faces(loops), || Solidcore.planar_faces(loops)),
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
        Which::Solidcore => held(|k| k.ball(center, radius, place), || Solidcore.ball(center, radius, place)),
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

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;

    /// A square of side 2 in the xz plane, from x = 3 to 5, as profile lines.
    fn square() -> Vec<ProfileCurve> {
        let p = [[3.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 0.0, 2.0], [3.0, 0.0, 2.0]];
        (0..4).map(|i| ProfileCurve::Line { start: p[i], end: p[(i + 1) % 4] }).collect()
    }

    /// A quarter turn about z, then a move by (1, 2, 3).
    fn turned() -> Matrix {
        [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [1.0, 2.0, 3.0, 1.0]]
    }

    /// Each body from profiles the router makes, and a refusal, as solidcore's.
    fn made() -> Vec<Result<Body, ProfileRefused>> {
        let place = turned();
        vec![
            revolve_curves(&square(), [0.0; 3], [0.0, 0.0, 1.0], 1.0, true, Some(&place)),
            extrude_curves(&square(), [0.0, 1.0, 0.0], 4.0, true),
            planar_faces(&square()),
            ball([1.0, 2.0, 3.0], 2.5, Some(&place)),
            ball([0.0; 3], -1.0, None),
        ]
    }

    /// With no kernel registered, the bodies from profiles are solidcore's own, and so is a
    /// refusal, word for word.
    #[test]
    fn routed_profiles_are_solidcores() {
        let records = |b: &Result<Body, ProfileRefused>| b.as_ref().map(|b| b.record().clone()).map_err(Clone::clone);
        let want = [
            Solidcore.revolve_curves(&square(), [0.0; 3], [0.0, 0.0, 1.0], 1.0, true, Some(&turned())),
            Solidcore.extrude_curves(&square(), [0.0, 1.0, 0.0], 4.0, true),
            Solidcore.planar_faces(&square()),
            Solidcore.ball([1.0, 2.0, 3.0], 2.5, Some(&turned())),
            Solidcore.ball([0.0; 3], -1.0, None),
        ];
        for (i, (got, want)) in made().iter().zip(&want).enumerate() {
            assert_eq!(records(got), records(want), "body {i}");
        }
        assert!(want[4].is_err(), "a ball of negative radius is refused");
    }

    /// With the loopback registered, it makes every body from profiles: the same faces, edges and
    /// record as solidcore's, held by it; a refusal keeps solidcore's words.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_loopback_makes_the_bodies_from_profiles() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let want = made();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), made);
        for (i, (got, want)) in got.iter().zip(&want).enumerate() {
            match (got, want) {
                (Ok(got), Ok(want)) => {
                    assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "body {i}: the loopback holds it");
                    assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "body {i}");
                    assert_eq!(got.record(), want.record(), "body {i}: solidcore's record");
                }
                (Err(got), Err(want)) => assert_eq!(got, want, "body {i}: solidcore's refusal"),
                _ => panic!("body {i}: {got:?} against solidcore's {want:?}"),
            }
        }
    }
}
