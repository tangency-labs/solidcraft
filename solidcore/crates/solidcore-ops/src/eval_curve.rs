//! Exact evaluation of a portable curve in its record parameters.

use solidcore::eval::{CurveEval, EvalError};
use solidcore_convert::record_vec3;
use solidcore_record::{brep::Curve, Vec3};
use std::cmp::Ordering;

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

    /// The point of the curve over `range` that lies farthest along `direction`, where the curve
    /// turns back along it ([`solidcore::query::curve_folds::farthest_turn`]). `None` for a straight
    /// curve, where the curve is only cut off at its farthest point, where it runs square to the
    /// direction all along, and where its turns are not known.
    #[must_use]
    pub fn farthest_turn(&self, range: [f64; 2], direction: Vec3) -> Option<Vec3> {
        solidcore::query::curve_folds::farthest_turn(
            &self.0,
            range,
            solidcore_convert::vec3(direction),
        )
        .map(record_vec3)
    }

    /// Which of the curve's two turns, the one farthest along `way` (`Greater`) or against it
    /// (`Less`), is the one that was farthest along `picked`; `Equal` when it is as near to both
    /// ([`solidcore::query::curve_folds::turn_side`]). `None` when that is not known.
    #[must_use]
    pub fn turn_side(&self, range: [f64; 2], way: Vec3, picked: Vec3) -> Option<Ordering> {
        solidcore::query::curve_folds::turn_side(
            &self.0,
            range,
            solidcore_convert::vec3(way),
            solidcore_convert::vec3(picked),
        )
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

    /// The nearest point on the curve over `range` to `q` and its 3D distance
    /// ([`CurveEval::closest_point`]).
    pub fn closest_point(&self, range: [f64; 2], q: Vec3) -> Option<(f64, Vec3)> {
        self.0
            .closest_point(range, solidcore_convert::vec3(q))
            .map(|(d, p)| (d, record_vec3(p)))
    }
}

/// Certifies that a spline or rational spline curve of the record lies on the sphere of `centre`
/// and `radius`, as [`crate::eval_surface::on_sphere`] does a surface, with the same tolerance and
/// answer: solidcore's [`solidcore::eval::sphere::curve_on_sphere`].
///
/// # Errors
///
/// Those of the kernel's certificate, which say what is off the sphere and by how much; a record
/// the kernel cannot read is [`EvalError::Invalid`].
pub fn on_sphere(
    curve: &Curve,
    centre: [f64; 3],
    radius: f64,
) -> std::result::Result<f64, EvalError> {
    use solidcore::eval::sphere::{curve_on_sphere, ON_SPHERE_REL_TOL};
    let curve = solidcore_convert::curve(curve).map_err(|e| EvalError::Invalid(e.0.to_string()))?;
    curve_on_sphere(&curve, centre, radius, ON_SPHERE_REL_TOL).map(|()| ON_SPHERE_REL_TOL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_is_on_the_spheres_through_it() {
        // A quarter of the circle of radius 3 about (0, 0, 4), square to z: on the sphere of
        // radius 5 about the origin, and on the one of radius 3 about its own centre.
        let half = core::f64::consts::FRAC_1_SQRT_2;
        let quarter = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [3.0, 0.0, 4.0, 1.0],
                [3.0 * half, 3.0 * half, 4.0 * half, half],
                [0.0, 3.0, 4.0, 1.0],
            ],
        };
        for (centre, radius) in [([0.0; 3], 5.0), ([0.0, 0.0, 4.0], 3.0)] {
            let tolerance = on_sphere(&quarter, centre, radius).unwrap();
            assert!(tolerance > 0.0 && tolerance <= 1e-11, "{tolerance}");
            assert!(on_sphere(&quarter, centre, radius + 1e-6).is_err());
        }
        // Its chord has both ends on the sphere and nothing between them.
        let chord = Curve::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[3.0, 0.0, 4.0], [0.0, 3.0, 4.0]],
        };
        assert!(on_sphere(&chord, [0.0; 3], 5.0).is_err());
    }
}
