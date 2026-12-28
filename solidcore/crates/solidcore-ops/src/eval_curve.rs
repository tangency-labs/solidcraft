//! Exact evaluation of a portable curve in its record parameters.

use cad_geom::vec_geom::Vec3Geom;
use solidcore::eval::{CurveEval, EvalError};
use solidcore_convert::record_vec3;
use solidcore_record::{brep::Curve, Vec3};

use crate::{Error, Result};

/// Recognise a circular rational spline using the kernel's whole-curve certificate.
pub use solidcore::eval::circle::spline_circle;

/// A curve's differential geometry at one parameter, in the record's vectors
/// ([`solidcore::eval::CurveJet`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveJet {
    /// The point.
    pub point: Vec3,
    /// The unit tangent, along the curve's parameter.
    pub tangent: Vec3,
    /// The curvature vector `κ N`, 1/mm: towards the centre of curvature, its length the
    /// curvature; zero where the curve is straight.
    pub curvature: Vec3,
}

/// A curve evaluator that owns its geometry.
#[derive(Clone, Debug)]
pub struct ExactCurve(CurveEval);

impl ExactCurve {
    /// Read a portable curve record.
    pub fn new(curve: &Curve) -> Result<Self> {
        Self::read(curve).map_err(|_| Error::Argument)
    }

    /// Read a portable curve record, saying why one is refused.
    pub fn read(curve: &Curve) -> std::result::Result<Self, EvalError> {
        let curve =
            solidcore_convert::curve(curve).map_err(|e| EvalError::Invalid(e.0.to_string()))?;
        CurveEval::new(&curve).map(Self)
    }

    /// The kernel's evaluator.
    pub fn eval(&self) -> &CurveEval {
        &self.0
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
    pub fn point(&self, t: f64) -> Option<Vec3> {
        self.0.point(t).map(record_vec3)
    }

    /// The point and first derivative at parameter `t`; `None` for a traced intersection (its
    /// tangent is not held) or a parameter that is not finite.
    pub fn derivs(&self, t: f64) -> Option<(Vec3, Vec3)> {
        self.0.derivs(t).map(solidcore_convert::record_pair)
    }

    /// The parameters inside `range` where the curve, seen along `direction`, turns back on
    /// itself ([`solidcore::query::curve_folds::folds_along`]): where a curve projected along
    /// `direction` onto a surface crosses the surface's outline, from its near side to its far
    /// side. Ascending; `None` when they could not all be isolated.
    pub fn folds_along(&self, range: [f64; 2], direction: Vec3) -> Option<Vec<f64>> {
        solidcore::query::curve_folds::folds_along(
            &self.0,
            range,
            solidcore_convert::vec3(direction),
        )
    }

    /// Parameters inside `range` that hold every place where the curve stops running up
    /// `direction` and starts running down it, or the other way
    /// ([`solidcore::query::curve_folds::turns_along`]): with the two ends, its least and greatest
    /// reach that way are among its points there. Ascending; `None` when they are not known.
    pub fn turns_along(&self, range: [f64; 2], direction: Vec3) -> Option<Vec<f64>> {
        solidcore::query::curve_folds::turns_along(
            &self.0,
            range,
            solidcore_convert::vec3(direction),
        )
    }

    /// The point of the curve over `[a, b]` that lies farthest along `direction`, where the curve
    /// turns back along it: a round pipe's mitred end reaches farthest at such a point of its
    /// ellipse. `None` for a straight curve, where the curve is only cut off at its farthest point
    /// (it would run on past it), where it runs square to the direction all along (every point is
    /// as far), and where its turns are not known ([`ExactCurve::turns_along`]).
    #[must_use]
    pub fn farthest_turn(&self, [a, b]: [f64; 2], direction: Vec3) -> Option<Vec3> {
        /// How far off square to the direction, as a cosine, the curve may run at an end that is
        /// its turn: such an end is within 5e-9 of the curve's radius as far along as the turn.
        const TURNS: f64 = 1e-4;
        if self.is_linear() {
            return None;
        }
        let way = *direction.unit()?;
        let square = |t: f64, below: bool| {
            self.jet_from(t, below)
                .is_some_and(|j| j.tangent.dot(way).abs() <= TURNS)
        };
        // Each place it can be farthest at, with whether it turns back there: at an end, only
        // where it runs square to the direction.
        let mut places = vec![(a, square(a, false)), (b, square(b, true))];
        let turns = self.turns_along([a, b], way)?;
        places.extend(turns.into_iter().map(|t| (t, true)));
        let points = places
            .into_iter()
            .map(|(t, turns)| {
                let p = self.point(t).filter(|p| p.is_finite())?;
                Some((p, p.dot(way), turns))
            })
            .collect::<Option<Vec<_>>>()?;
        let (nearest, ..) = *points.iter().min_by(|p, q| p.1.total_cmp(&q.1))?;
        // A closed curve's two ends are one point: it counts if the curve is square at either.
        let (point, _, turns) = points
            .into_iter()
            .max_by(|p, q| p.1.total_cmp(&q.1).then(p.2.cmp(&q.2)))?;
        // A curve level all along is no farther at one point than at another, but for rounding.
        let rounding = (point * 1e-9).len().max(1e-9);
        (turns && (point - nearest).dot(way) > rounding).then_some(point)
    }

    /// The point, unit tangent and curvature vector at `t` ([`CurveEval::jet`]).
    pub fn jet(&self, t: f64) -> Option<CurveJet> {
        self.jet_from(t, false)
    }

    /// [`ExactCurve::jet`], at a spline's knot from the span that ends there with `below`, else
    /// from the one that starts there ([`CurveEval::jet_from`]).
    pub fn jet_from(&self, t: f64, below: bool) -> Option<CurveJet> {
        self.0.jet_from(t, below).map(|j| CurveJet {
            point: record_vec3(j.point),
            tangent: record_vec3(j.tangent),
            curvature: record_vec3(j.curvature),
        })
    }

    /// The point and the derivatives up to `order` at `t` in the record parameter (element `k`
    /// the `k`-th, [`CurveEval::derivatives`]); `None` past what the curve gives (a traced
    /// intersection's first derivative, the fourth for any curve) or a value that is not finite.
    /// At a spline's knot, `below` takes the span that ends there, else the one that starts there.
    #[must_use]
    pub fn derivatives(&self, t: f64, order: usize, below: bool) -> Option<Vec<Vec3>> {
        self.0
            .derivatives(t, order, below)
            .map(|d| d.into_iter().map(record_vec3).collect())
    }
}
