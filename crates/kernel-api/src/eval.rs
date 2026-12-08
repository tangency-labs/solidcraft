//! Read-only evaluation of the record's curves and surfaces at their own parameters, for code
//! below the router that needs a point or a derivative of a record's geometry and nothing else
//! (docs/design/kernel-layer.md §12). A kernel's adapter supplies a [`RecordEval`]; a build with
//! no kernel answers [`Unavailable`], whose every request is [`EvalRefused::Unavailable`].
//!
//! This module computes nothing.
use cad_values::Vec3;
use solidcore_record::brep::{Curve, Surface};

/// The highest order [`SurfaceEval::partials`] fills.
pub const MAX_PARTIAL_ORDER: usize = 4;

/// A surface's partial derivatives at a point: `d[i][j]` is `∂^(i+j) S / ∂u^i ∂v^j`, filled for
/// `i + j ≤` [`MAX_PARTIAL_ORDER`] and zero past it.
pub type Partials = [[Vec3; MAX_PARTIAL_ORDER + 1]; MAX_PARTIAL_ORDER + 1];

/// A surface's parameter box and periods, per parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamDomain {
    /// Bounded ranges (`None`: unbounded, as a plane's).
    pub range: [Option<(f64, f64)>; 2],
    /// Periods (`None`: not periodic).
    pub period: [Option<f64>; 2],
}

/// A curve record ready to evaluate. `None` when the point cannot be had (outside the curve's
/// domain, a vanishing weight, a step that does not converge).
pub trait CurveEval {
    /// The point at `t`.
    fn point(&self, t: f64) -> Option<Vec3>;
    /// The point and first derivative at `t`.
    fn derivs(&self, t: f64) -> Option<(Vec3, Vec3)>;
}

/// A surface record ready to evaluate, with the same `None` as [`CurveEval`].
pub trait SurfaceEval {
    /// The point at `uv`.
    fn point(&self, uv: [f64; 2]) -> Option<Vec3>;
    /// The point and both first partials at (u, v).
    fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)>;
    /// The partials up to [`MAX_PARTIAL_ORDER`] at (u, v).
    fn partials(&self, u: f64, v: f64) -> Option<Partials>;
    /// The parameter box and periods.
    fn domain(&self) -> ParamDomain;
    /// The parameters of `p`, a point within `accept` of the surface, from `near` when given.
    fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]>;
}

/// Why a record's curve or surface was not made ready to evaluate.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EvalRefused {
    /// This build has no kernel that evaluates record geometry (the stub build).
    #[error("this build has no kernel that evaluates record geometry")]
    Unavailable,
    /// The kernel could not read the record, in its own words.
    #[error("{0}")]
    Unreadable(String),
}

/// What makes records ready to evaluate: a kernel's adapter, or [`Unavailable`].
pub trait RecordEval {
    /// A curve ready to evaluate.
    type Curve: CurveEval;
    /// A surface ready to evaluate.
    type Surface: SurfaceEval;
    /// Make `curve` ready to evaluate.
    fn curve(&self, curve: &Curve) -> Result<Self::Curve, EvalRefused>;
    /// Make `surface` ready to evaluate.
    fn surface(&self, surface: &Surface) -> Result<Self::Surface, EvalRefused>;
}

/// No kernel: every request is [`EvalRefused::Unavailable`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unavailable;

/// The curve [`Unavailable`] never makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoEval {}

/// The surface [`Unavailable`] never makes: a type of its own, so a caller with both eval traits
/// in scope reads a curve's `point` and a surface's `point` unambiguously, as in a kernel's build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSurfaceEval {}

impl CurveEval for NoEval {
    fn point(&self, _: f64) -> Option<Vec3> {
        match *self {}
    }
    fn derivs(&self, _: f64) -> Option<(Vec3, Vec3)> {
        match *self {}
    }
}

impl SurfaceEval for NoSurfaceEval {
    fn point(&self, _: [f64; 2]) -> Option<Vec3> {
        match *self {}
    }
    fn derivs(&self, _: f64, _: f64) -> Option<(Vec3, Vec3, Vec3)> {
        match *self {}
    }
    fn partials(&self, _: f64, _: f64) -> Option<Partials> {
        match *self {}
    }
    fn domain(&self) -> ParamDomain {
        match *self {}
    }
    fn project(&self, _: Vec3, _: Option<[f64; 2]>, _: f64) -> Option<[f64; 2]> {
        match *self {}
    }
}

impl RecordEval for Unavailable {
    type Curve = NoEval;
    type Surface = NoSurfaceEval;
    fn curve(&self, _: &Curve) -> Result<NoEval, EvalRefused> {
        Err(EvalRefused::Unavailable)
    }
    fn surface(&self, _: &Surface) -> Result<NoSurfaceEval, EvalRefused> {
        Err(EvalRefused::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_without_a_kernel_refuses_as_unavailable() {
        let line = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
        assert_eq!(Unavailable.curve(&line).err(), Some(EvalRefused::Unavailable));
    }
}
