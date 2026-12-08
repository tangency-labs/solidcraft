//! Exact evaluation of a portable curve in its record parameters.

use solidcore::eval::CurveEval;
use solidcore_record::{brep::Curve, Vec3};

use crate::{Error, Result};

/// A curve evaluator that owns its geometry.
#[derive(Clone, Debug)]
pub struct ExactCurve(CurveEval);

impl ExactCurve {
    /// Read a portable curve record.
    pub fn new(curve: &Curve) -> Result<Self> {
        let curve = solidcore_convert::curve(curve).map_err(|_| Error::Argument)?;
        CurveEval::new(&curve)
            .map(Self)
            .map_err(|_| Error::Argument)
    }

    /// Whether the curve has linear geometry.
    pub fn is_linear(&self) -> bool {
        matches!(self.0, CurveEval::Line { .. })
            || matches!(&self.0, CurveEval::Spline(c) if c.degree() == 1 && c.ctrl().len() == 2)
    }

    /// Position and derivative at a fraction of an oriented record interval.
    pub fn at(&self, range: [f64; 2], fraction: f64) -> Option<(Vec3, Vec3)> {
        self.0
            .interval_derivs(range, fraction)
            .map(solidcore_convert::record_pair)
    }

    /// The first derivative at parameter `t` on the curve itself, in its record parameter (a
    /// traced intersection's along its leader's normal planes); `None` for a parameter that is
    /// not finite or a derivative the curve does not give.
    pub fn derivative(&self, t: f64) -> Option<[f64; 3]> {
        self.0.parameter_derivs(t).map(|(_, d)| [d.x, d.y, d.z])
    }

    /// The point at parameter `t` on the curve itself (not an interval's fraction); `None` for
    /// a parameter that is not finite or a point the curve does not give.
    pub fn point(&self, t: f64) -> Option<[f64; 3]> {
        self.0.point(t).map(|p| [p.x, p.y, p.z])
    }
}
