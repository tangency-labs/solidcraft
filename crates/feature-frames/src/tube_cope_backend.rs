//! [`TubeCopes`] for solidcore: each method is the route function of its name
//! (`crate::tube_cope_route`). Nothing calls the trait; for deletion with it.

use cad_values::{Plane, Vec3};
use solidcraft_kernel::backend::Solidcore;

use crate::tube_cope_api::{CopeFailed, CopeRefusal, TemplateRefusal, TubeCopes};
use crate::tube_cope_data::{Box3, Cope, Fit, Mate, Template, Terminal};
use crate::tube_cope_route as route;

impl TubeCopes for Solidcore {
    const MIN_SINE: f64 = route::MIN_SINE;

    fn terminal_at(&self, plane: &Plane, length: f64, at_end: bool) -> Result<Terminal, CopeFailed> {
        route::terminal_at(plane, length, at_end)
    }

    fn terminal_ok(&self, t: &Terminal) -> bool {
        route::terminal_ok(t)
    }

    fn mate_ok(&self, m: &Mate) -> bool {
        route::mate_ok(m)
    }

    fn line_box(&self, a: Vec3, b: Vec3, pad: f64) -> Box3 {
        route::line_box(a, b, pad)
    }

    fn arc_box(&self, a: Vec3, center: Vec3, pad: f64) -> Box3 {
        route::arc_box(a, center, pad)
    }

    fn fit(&self, t: &Terminal, radius: f64, m: &Mate, others: &[Box3]) -> Result<Result<Fit, CopeRefusal>, CopeFailed> {
        route::fit(t, radius, m, others)
    }

    fn template(
        &self,
        cope: &Cope<'_>,
        seam: f64,
        tolerance: f64,
        max_segments: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Result<Template, TemplateRefusal>, CopeFailed> {
        route::template(cope, seam, tolerance, max_segments, cancelled)
    }

    fn ends_cross(&self, start: f64, end: f64, length: f64) -> bool {
        route::ends_cross(start, end, length)
    }
}
