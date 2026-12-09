//! solidcore's evaluation of the record ([`ExactCurve`], [`ExactSurface`]) behind kernel-api's
//! read-only eval traits ([`solidcraft_kernel_api::eval`]).
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{Domain, ExactSurface, MAX_PARTIAL_ORDER};
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Surface};
use solidcraft_kernel_api::eval::{self as api, EvalRefused};

/// The record evaluator the router hands out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordGeometry;

/// A record curve ready to evaluate.
#[derive(Clone, Debug)]
pub struct RecordCurve(pub ExactCurve);

/// A record surface ready to evaluate.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordSurface(pub ExactSurface);

/// A borrowed record surface behind kernel-api's [`api::SurfaceEval`], for code below the
/// router that takes the trait (geom's linkage jets).
#[derive(Clone, Copy, Debug)]
pub struct SurfaceRef<'a>(pub &'a ExactSurface);

const _: () = assert!(api::MAX_PARTIAL_ORDER == MAX_PARTIAL_ORDER);

fn param_domain(d: Domain) -> api::ParamDomain {
    let Domain { range, period } = d;
    api::ParamDomain { range, period }
}

impl api::RecordEval for RecordGeometry {
    type Curve = RecordCurve;
    type Surface = RecordSurface;
    fn curve(&self, curve: &Curve) -> Result<RecordCurve, EvalRefused> {
        ExactCurve::read(curve).map(RecordCurve).map_err(|e| EvalRefused::Unreadable(e.to_string()))
    }
    fn surface(&self, surface: &Surface) -> Result<RecordSurface, EvalRefused> {
        ExactSurface::new(surface).map(RecordSurface).map_err(|e| EvalRefused::Unreadable(e.to_string()))
    }
}

impl api::CurveEval for RecordCurve {
    fn point(&self, t: f64) -> Option<Vec3> {
        self.0.point(t)
    }
    fn derivs(&self, t: f64) -> Option<(Vec3, Vec3)> {
        self.0.derivs(t)
    }
}

impl api::SurfaceEval for RecordSurface {
    fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.0.point(uv)
    }
    fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.derivs(u, v)
    }
    fn partials(&self, u: f64, v: f64) -> Option<api::Partials> {
        self.0.partials(u, v)
    }
    fn domain(&self) -> api::ParamDomain {
        param_domain(self.0.domain())
    }
    fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project(p, near, accept)
    }
}

impl api::SurfaceEval for SurfaceRef<'_> {
    fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.0.point(uv)
    }
    fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.derivs(u, v)
    }
    fn partials(&self, u: f64, v: f64) -> Option<api::Partials> {
        self.0.partials(u, v)
    }
    fn domain(&self) -> api::ParamDomain {
        param_domain(self.0.domain())
    }
    fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project(p, near, accept)
    }
}
