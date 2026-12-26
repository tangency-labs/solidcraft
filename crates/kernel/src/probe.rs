//! The router's body probes and surface evaluation ([`solidcraft_kernel_api::Probes`]), as
//! `solidcraft_kernel::probe`: one body in one kernel session ([`probe`]), where a ray meets its
//! faces, a face's outward normal, whether a point lies on a face and whether a point is in the
//! material; a surface evaluated by its parameters.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Probes;
use solidcraft_kernel_api::record::brep::Surface;

pub use solidcraft_kernel_api::probe::{BodyProbe, PointMaterial, ProbeHit, SplineNet};

use crate::Result;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// A surface made ready for evaluation ([`surface_eval`]), in the form of the kernel answering
/// queries (solidcore's: this build holds that kernel only).
#[cfg(feature = "solidcore")]
pub type SurfaceEval = <Solidcore as Probes>::SurfaceEval;
/// The stub build evaluates no surface ([`surface_eval`] gives none), so it holds none.
#[cfg(not(feature = "solidcore"))]
pub type SurfaceEval = crate::stub::Never;

/// `f` with `body` in one kernel session; `call` names the session in reports. A caller that asks
/// many questions in a row asks them in one session.
///
/// # Errors
/// The kernel's refusal of a body it cannot take (a mesh body, one it holds no exact form of).
pub fn probe<T>(body: &crate::Body, call: &'static str, f: impl FnOnce(&mut dyn BodyProbe) -> T) -> Result<T> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.probe(body, call, f),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("{call}: {}", crate::stub::NO_KERNEL))),
    }
}

/// `surface` made ready for evaluation; `None` for one the kernel cannot evaluate.
#[must_use]
pub fn surface_eval(surface: &Surface) -> Option<SurfaceEval> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.surface_eval(surface),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The point and its first derivatives along u and v at `(u, v)`.
#[must_use]
pub fn surface_derivs(surface: &SurfaceEval, u: f64, v: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.surface_derivs(surface, u, v),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => match *surface {},
    }
}

/// The parameters of the point of the surface nearest `p`, accepted within `accept` (mm).
#[must_use]
pub fn surface_project(surface: &SurfaceEval, p: [f64; 3], accept: f64) -> Option<[f64; 2]> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.surface_project(surface, p, accept),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => match *surface {},
    }
}

/// The surface's control net when it evaluates as a B-spline, else `None`.
#[must_use]
pub fn surface_net(surface: &SurfaceEval) -> Option<SplineNet> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.surface_net(surface),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => match *surface {},
    }
}
