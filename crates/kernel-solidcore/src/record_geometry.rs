//! solidcore's evaluation of the record ([`ExactCurve`], [`ExactSurface`]) behind kernel-api's
//! read-only eval traits ([`solidcraft_kernel_api::eval`]).
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{Domain, ExactSurface, Form, FormFrame, MAX_PARTIAL_ORDER};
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

fn surface_form(form: Form<'_>) -> api::SurfaceForm<'_> {
    let frame = |f: FormFrame| api::FormFrame { origin: f.origin, x: f.x, y: f.y, z: f.z };
    match form {
        Form::Plane { origin, du, dv } => api::SurfaceForm::Plane { origin, du, dv },
        Form::Cylinder { frame: f, radius } => api::SurfaceForm::Cylinder { frame: frame(f), radius },
        Form::Cone { frame: f, radius_at_origin, slope } => api::SurfaceForm::Cone { frame: frame(f), radius_at_origin, slope },
        Form::Sphere { frame: f, radius } => api::SurfaceForm::Sphere { frame: frame(f), radius },
        Form::Torus { frame: f, major, minor, tube } => api::SurfaceForm::Torus { frame: frame(f), major, minor, tube },
        Form::Nurbs { degree, knots, count, ctrl } => api::SurfaceForm::Nurbs { degree, knots, count, ctrl },
        Form::Other => api::SurfaceForm::Other,
    }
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
    fn form(&self) -> api::SurfaceForm<'_> {
        surface_form(self.0.form())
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
    fn form(&self) -> api::SurfaceForm<'_> {
        surface_form(self.0.form())
    }
}

#[cfg(test)]
mod tests {
    use super::RecordGeometry;
    use solidcore_record::Vec3;
    use solidcore_record::brep::{Frame, Surface};
    use solidcraft_kernel_api::eval::{RecordEval as _, SurfaceEval as _, SurfaceForm};

    #[test]
    fn a_surface_reads_back_its_record_form() {
        let plane = Surface::Plane { origin: [1.0, 2.0, 3.0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
        let SurfaceForm::Plane { origin, du, dv } = RecordGeometry.surface(&plane).unwrap().form() else { panic!("a plane") };
        assert_eq!((origin, du, dv), (Vec3::new(1.0, 2.0, 3.0), Vec3::X, Vec3::Y));
        let frame = Frame { origin: [0.0, 0.0, 5.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
        let cylinder = Surface::Cylinder { frame, radius: 2.5 };
        let SurfaceForm::Cylinder { frame, radius } = RecordGeometry.surface(&cylinder).unwrap().form() else { panic!("a cylinder") };
        assert_eq!((frame.origin, frame.z, radius), (Vec3::new(0.0, 0.0, 5.0), Vec3::Z, 2.5));
    }
}
