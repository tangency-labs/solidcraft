//! The router's body probes and surface evaluation ([`solidcraft_kernel_api::Probes`]), as
//! `solidcraft_kernel::probe`: one body in one kernel session ([`probe`]), where a ray meets its
//! faces, a face's outward normal, whether a point lies on a face and whether a point is in the
//! material; a surface evaluated by its parameters.

use solidcore_record::brep::Surface;
use solidcraft_kernel_api::{OpKind, Probes};

pub use solidcraft_kernel_api::probe::{BodyProbe, PointMaterial, ProbeHit, SplineNet};

use super::{Which, which};
use crate::Result;
use crate::backend::Solidcore;

/// A surface made ready for evaluation ([`surface_eval`]), in the form of the kernel answering
/// queries (solidcore's: this build holds that kernel only).
pub type SurfaceEval = <Solidcore as Probes>::SurfaceEval;

/// `f` with `body` in one kernel session; `call` names the session in reports. A caller that asks
/// many questions in a row asks them in one session.
///
/// # Errors
/// The kernel's refusal of a body it cannot take (a mesh body, one it holds no exact form of).
pub fn probe<T>(body: &crate::Body, call: &'static str, f: impl FnOnce(&mut dyn BodyProbe) -> T) -> Result<T> {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore.probe(body, call, f),
    }
}

/// `surface` made ready for evaluation; `None` for one the kernel cannot evaluate.
#[must_use]
pub fn surface_eval(surface: &Surface) -> Option<SurfaceEval> {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore.surface_eval(surface),
    }
}

/// The point and its first derivatives along u and v at `(u, v)`.
#[must_use]
pub fn surface_derivs(surface: &SurfaceEval, u: f64, v: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore.surface_derivs(surface, u, v),
    }
}

/// The parameters of the point of the surface nearest `p`, accepted within `accept` (mm).
#[must_use]
pub fn surface_project(surface: &SurfaceEval, p: [f64; 3], accept: f64) -> Option<[f64; 2]> {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore.surface_project(surface, p, accept),
    }
}

/// The surface's control net when it evaluates as a B-spline, else `None`.
#[must_use]
pub fn surface_net(surface: &SurfaceEval) -> Option<SplineNet> {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore.surface_net(surface),
    }
}

/// The surface's periods in u and v, `None` in a parameter it does not turn round in.
#[must_use]
pub fn surface_periods(surface: &SurfaceEval) -> [Option<f64>; 2] {
    match which(OpKind::Query) {
        Which::Solidcore => Solidcore.surface_periods(surface),
    }
}
