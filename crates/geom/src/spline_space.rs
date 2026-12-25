//! Spline function spaces and the linear operators surface construction is built from: a clamped
//! B-spline space ([`Space`]), interpolation in it with derivative (Hermite) conditions
//! ([`Interpolant`]), carrying a spline into a larger space that contains it ([`embed`]: Bézier
//! degree elevation and Boehm knot insertion, exact).
//!
//! These are the pieces that make several splines *compatible* (one degree, one knot vector) so
//! that their control points can be combined linearly: lofting, Coons and Gordon surfaces, and
//! cross-boundary derivative conditions all reduce to them.
//!
//! References: Piegl & Tiller, *The NURBS Book* (2nd ed.) — §2.2–2.3 (basis functions and
//! their derivatives), §5.2 (knot insertion), §5.5 (degree elevation; the Bézier case), §9.2.1
//! (global interpolation, knots by averaging the parameters) and §9.2.2 (interpolation with
//! end derivatives).
//!
//! Input is hostile: constructors check sizes and finiteness and return [`SplineError`]; no
//! function here panics.

use crate::bspline::{HPoint, SplineError, SplineResult};
use cad_values::Vec3;

/// Most basis functions a space used for interpolation may have (its systems are solved densely).
pub const MAX_SPACE_DIMENSION: usize = solidcore_nurbs::spline_space::MAX_SPACE_DIMENSION;

/// Values a spline can carry: numbers and points (vectors).
pub trait Linear: Copy {
    fn zero() -> Self;
    fn plus(self, o: Self) -> Self;
    fn times(self, s: f64) -> Self;
    /// The value as a homogeneous point of weight one (knot insertion works on those).
    fn to_h(self) -> HPoint;
    fn from_h(h: HPoint) -> Self;
    /// Raw linear components for the kernel; unused scalar/vector slots are zero.
    fn raw_components(self) -> [f64; 4] {
        let h = self.to_h();
        [h.x, h.y, h.z, h.w]
    }
    fn is_finite(self) -> bool;
}

impl Linear for f64 {
    fn raw_components(self) -> [f64; 4] {
        [self, 0.0, 0.0, 0.0]
    }
    fn zero() -> Self {
        0.0
    }
    fn plus(self, o: Self) -> Self {
        self + o
    }
    fn times(self, s: f64) -> Self {
        self * s
    }
    fn to_h(self) -> HPoint {
        HPoint { x: self, y: 0.0, z: 0.0, w: 1.0 }
    }
    fn from_h(h: HPoint) -> Self {
        h.x
    }
    fn is_finite(self) -> bool {
        f64::is_finite(self)
    }
}

impl Linear for Vec3 {
    fn raw_components(self) -> [f64; 4] {
        [self.x, self.y, self.z, 0.0]
    }
    fn zero() -> Self {
        Vec3::ZERO
    }
    fn plus(self, o: Self) -> Self {
        self + o
    }
    fn times(self, s: f64) -> Self {
        self * s
    }
    fn to_h(self) -> HPoint {
        HPoint::weighted(self, 1.0)
    }
    fn from_h(h: HPoint) -> Self {
        h.xyz()
    }
    fn is_finite(self) -> bool {
        Vec3::is_finite(self)
    }
}

/// Homogeneous points as they are: a rational spline's control values `(x·w, y·w, z·w, w)`
/// combine linearly, so carrying one into a larger space (degree elevation, knot insertion) is
/// exact on them.
impl Linear for HPoint {
    fn zero() -> Self {
        HPoint::ZERO
    }
    fn plus(self, o: Self) -> Self {
        self + o
    }
    fn times(self, s: f64) -> Self {
        self * s
    }
    fn to_h(self) -> HPoint {
        self
    }
    fn from_h(h: HPoint) -> Self {
        h
    }
    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite() && self.w.is_finite()
    }
}

/// The application's error for a spline-space refusal: the words it gave through the kernel's
/// spline-space categories (degree -> unsupported, storage and memory -> too large, the rest
/// invalid by kind).
pub(crate) fn failure(error: solidcore_nurbs::spline_space::Refusal) -> SplineError {
    use solidcore_nurbs::spline_space::Refusal;
    match error {
        Refusal::Input | Refusal::Index => SplineError::Invalid("spline-space arguments are invalid".into()),
        Refusal::Knots => SplineError::Invalid("the knot spaces are invalid or incompatible".into()),
        Refusal::CurveDefinition => SplineError::Invalid("control, condition, or matrix dimensions do not match".into()),
        Refusal::Parameter => SplineError::Invalid("an interpolation parameter is invalid".into()),
        Refusal::Singular => SplineError::Invalid("the interpolation conditions do not determine a spline".into()),
        Refusal::Numerical => SplineError::Invalid("spline-space calculation did not give finite values".into()),
        Refusal::Degree => SplineError::Unsupported("degree is unsupported for the requested spline-space operation".into()),
        Refusal::Storage => SplineError::TooLarge("spline-space operation exceeds its dimension bound".into()),
        Refusal::Memory => SplineError::TooLarge("spline-space storage could not be allocated".into()),
    }
}
fn raw<T: Linear>(values: &[T]) -> Vec<[f64; 4]> {
    values.iter().map(|v| v.raw_components()).collect()
}
fn value<T: Linear>([x, y, z, w]: [f64; 4]) -> T {
    T::from_h(HPoint { x, y, z, w })
}

/// Opaque clamped space; its numerical operators are solidcore-nurbs'.
#[derive(Clone, Debug, PartialEq)]
pub struct Space(solidcore_nurbs::spline_space::Space);
impl Space {
    pub fn new(degree: usize, knots: Vec<f64>) -> SplineResult<Self> {
        solidcore_nurbs::spline_space::Space::new(degree, knots).map(Self).map_err(failure)
    }
    pub fn polynomial(degree: usize, a: f64, b: f64) -> SplineResult<Self> {
        solidcore_nurbs::spline_space::Space::polynomial(degree, a, b).map(Self).map_err(failure)
    }
    pub fn with_breaks(degree: usize, breaks: &[f64]) -> SplineResult<Self> {
        solidcore_nurbs::spline_space::Space::with_breaks(degree, breaks).map(Self).map_err(failure)
    }
    pub fn degree(&self) -> usize {
        self.0.degree()
    }
    pub fn knots(&self) -> &[f64] {
        self.0.knots()
    }
    pub fn count(&self) -> usize {
        self.0.count()
    }
    pub fn domain(&self) -> [f64; 2] {
        self.0.domain()
    }
    pub fn basis(&self, t: f64, der: usize) -> SplineResult<(usize, Vec<f64>)> {
        self.0.basis(t, der).map_err(failure)
    }
    pub fn basis_left(&self, t: f64, der: usize) -> SplineResult<(usize, Vec<f64>)> {
        self.0.basis_left(t, der).map_err(failure)
    }
    pub fn eval<T: Linear>(&self, ctrl: &[T], t: f64, der: usize) -> SplineResult<T> {
        self.0.eval_mapped(ctrl, t, der, |p| p.raw_components()).map(value).map_err(failure)
    }
    /// The control values of one factor of a crown's rise in this space (solidcore's
    /// `crown_rise`).
    pub(crate) fn crown_rise(&self, held: usize, reach: solidcore_nurbs::crown_rise::Reach) -> SplineResult<Vec<f64>> {
        solidcore_nurbs::crown_rise::crown_rise(&self.0, held, reach).map_err(failure)
    }
    pub fn refined(&self, breaks: &[f64]) -> SplineResult<Self> {
        self.0.refined(breaks).map(Self).map_err(failure)
    }
}
pub use solidcore_nurbs::spline_space::Cond;
/// A factored interpolation operator retaining the application's borrowed-space interface.
#[derive(Clone, Debug)]
pub struct Interpolant {
    space: Space,
    operator: solidcore_nurbs::spline_space::Interpolant,
}
impl Interpolant {
    pub fn new(space: Space, conds: Vec<Cond>) -> SplineResult<Self> {
        let operator = solidcore_nurbs::spline_space::Interpolant::new(space.0.clone(), conds).map_err(failure)?;
        Ok(Self { space, operator })
    }
    pub fn lowest(conds: Vec<Cond>, a: f64, b: f64) -> SplineResult<Self> {
        let operator = solidcore_nurbs::spline_space::Interpolant::lowest(conds, a, b).map_err(failure)?;
        let space = Space(operator.space().clone());
        Ok(Self { space, operator })
    }
    pub fn space(&self) -> &Space {
        &self.space
    }
    pub fn conds(&self) -> &[Cond] {
        self.operator.conds()
    }
    pub fn fit<T: Linear>(&self, data: &[T]) -> SplineResult<Vec<T>> {
        if data.len() != self.conds().len() {
            return Err(failure(solidcore_nurbs::spline_space::Refusal::CurveDefinition));
        }
        self.operator.fit(&raw(data)).map(|v| v.into_iter().map(value).collect()).map_err(failure)
    }
}
/// Carry values into an exactly containing spline space (solidcore-nurbs).
pub fn embed<T: Linear>(from: &Space, ctrl: &[T], to: &Space) -> SplineResult<Vec<T>> {
    if ctrl.len() != from.count() {
        return Err(failure(solidcore_nurbs::spline_space::Refusal::CurveDefinition));
    }
    solidcore_nurbs::spline_space::embed(&from.0, &raw(ctrl), &to.0).map(|v| v.into_iter().map(value).collect()).map_err(failure)
}

/// The matrix of [`embed`] from `from` to `to`: for each control value in `to`, the control
/// values of `from` it combines and their coefficients (solidcore's
/// `spline_space::embedding`).
pub fn embedding(from: &Space, to: &Space) -> SplineResult<Vec<Vec<(usize, f64)>>> {
    solidcore_nurbs::spline_space::embedding(&from.0, &to.0).map_err(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;
    use cad_geom::det::DetMath;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-10
    }

    /// Hermite interpolation reproduces a cubic from its values and end derivatives, and the
    /// lowest-degree interpolant through two values is the straight line.
    #[test]
    fn interpolation_meets_values_and_derivatives() {
        let f = |t: f64| 1.0 + 2.0 * t - 3.0 * t * t + 0.5 * t * t * t;
        let df = |t: f64| 2.0 - 6.0 * t + 1.5 * t * t;
        let d2f = |t: f64| -6.0 + 3.0 * t;
        let conds = vec![Cond { t: 0.0, der: 0 }, Cond { t: 0.0, der: 1 }, Cond { t: 0.0, der: 2 }, Cond { t: 2.0, der: 0 }];
        let it = Interpolant::lowest(conds, 0.0, 2.0).unwrap();
        let c = it.fit(&[f(0.0), df(0.0), d2f(0.0), f(2.0)]).unwrap();
        for k in 0..=10 {
            let t = k as f64 * 0.2;
            assert!(close(it.space().eval(&c, t, 0).unwrap(), f(t)), "{t}");
        }
        let line = Interpolant::lowest(vec![Cond { t: 0.0, der: 0 }, Cond { t: 1.0, der: 0 }], 0.0, 1.0).unwrap();
        let c = line.fit(&[2.0, 5.0]).unwrap();
        assert!(close(line.space().eval(&c, 0.25, 0).unwrap(), 2.75));
        let constant = Interpolant::lowest(vec![Cond { t: 0.3, der: 0 }], 0.0, 1.0).unwrap();
        let c = constant.fit(&[4.0, 0.0]).unwrap();
        assert!(close(constant.space().eval(&c, 0.9, 0).unwrap(), 4.0));
    }

    /// Many conditions: a cubic spline with averaged knots through samples of a smooth function
    /// with derivative conditions at both ends (values exact at the samples).
    #[test]
    fn spline_interpolation_with_end_derivatives() {
        let f = |t: f64| (2.0 * t).det_sin();
        let df = |t: f64| 2.0 * (2.0 * t).det_cos();
        let ts: Vec<f64> = (0..=8).map(|k| k as f64 / 8.0).collect();
        let mut conds: Vec<Cond> = ts.iter().map(|&t| Cond { t, der: 0 }).collect();
        conds.push(Cond { t: 0.0, der: 1 });
        conds.push(Cond { t: 1.0, der: 1 });
        let it = Interpolant::lowest(conds, 0.0, 1.0).unwrap();
        let mut data: Vec<f64> = ts.iter().map(|&t| f(t)).collect();
        data.push(df(0.0));
        data.push(df(1.0));
        let c = it.fit(&data).unwrap();
        for &t in &ts {
            assert!(close(it.space().eval(&c, t, 0).unwrap(), f(t)));
        }
        assert!(close(it.space().eval(&c, 0.0, 1).unwrap(), df(0.0)));
        assert!(close(it.space().eval(&c, 1.0, 1).unwrap(), df(1.0)));
        assert!((it.space().eval(&c, 0.53, 0).unwrap() - f(0.53)).abs() < 1e-4);
    }

    /// Embedding is exact: a quadratic polynomial raised to a cubic with knots inserted, and a
    /// cubic spline refined, evaluate the same everywhere; a space that does not contain the
    /// spline is refused.
    #[test]
    fn embedding_keeps_the_spline() {
        let from = Space::polynomial(2, 0.0, 1.0).unwrap();
        let ctrl = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 0.0), Vec3::new(3.0, -1.0, 1.0)];
        let to = Space::with_breaks(3, &[0.0, 0.2, 0.5, 0.7, 1.0]).unwrap();
        let out = embed(&from, &ctrl, &to).unwrap();
        let spline = Space::with_breaks(3, &[0.0, 0.5, 1.0]).unwrap();
        let sctrl: Vec<f64> = (0..spline.count()).map(|i| (i as f64 * 1.7).det_sin()).collect();
        let finer = spline.refined(&[0.25, 0.5, 0.8]).unwrap();
        let sout = embed(&spline, &sctrl, &finer).unwrap();
        for k in 0..=20 {
            let t = k as f64 / 20.0;
            assert!(from.eval(&ctrl, t, 0).unwrap().dist(to.eval(&out, t, 0).unwrap()) < 1e-12);
            assert!(close(spline.eval(&sctrl, t, 0).unwrap(), finer.eval(&sout, t, 0).unwrap()));
        }
        assert!(embed(&finer, &sout, &spline).is_err(), "a coarser space");
        assert!(embed(&spline, &sctrl, &Space::with_breaks(3, &[0.0, 0.4, 1.0]).unwrap()).is_err(), "a knot missing");
        assert!(embed(&spline, &sctrl, &Space::with_breaks(3, &[0.0, 0.5, 2.0]).unwrap()).is_err(), "another domain");
    }

    #[test]
    fn hostile_spaces_are_refused() {
        assert!(Space::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).is_ok());
        assert!(Space::new(3, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).is_err(), "too few knots");
        assert!(Space::new(3, vec![0.0, 0.0, 0.0, 0.1, 1.0, 1.0, 1.0, 1.0]).is_err(), "not clamped");
        assert!(Space::new(1, vec![0.0, 0.0, 0.5, 0.5, 1.0, 1.0]).is_err(), "a discontinuous space");
        assert!(Space::new(0, vec![0.0, 1.0]).is_err());
        assert!(Space::with_breaks(3, &[0.0, 0.5, 0.5, 1.0]).is_err());
        assert!(Space::with_breaks(3, &[0.0, f64::NAN, 1.0]).is_err());
        let s = Space::with_breaks(3, &[0.0, 1.0]).unwrap();
        assert!(s.eval(&[1.0, 2.0], 0.5, 0).is_err(), "wrong control count");
        assert!(s.basis(f64::NAN, 0).is_err());
        // Repeated conditions do not determine a spline.
        assert!(Interpolant::new(s.clone(), vec![Cond { t: 0.5, der: 0 }; 4]).is_err());
        assert!(Interpolant::lowest(vec![Cond { t: 2.0, der: 0 }], 0.0, 1.0).is_err());
    }

    #[test]
    fn kernel_space_failures_keep_existing_public_error_variants() {
        assert!(matches!(Space::polynomial(usize::MAX, 0.0, 1.0), Err(SplineError::Unsupported(_))));
        assert!(matches!(Space::with_breaks(1, &vec![0.0; MAX_SPACE_DIMENSION + 1]), Err(SplineError::TooLarge(_))));
        assert!(matches!(Space::new(1, vec![0.0, 0.0, f64::NAN, 1.0]), Err(SplineError::Invalid(_))));
    }

    #[test]
    fn malformed_fit_and_embed_counts_refuse_before_converting_any_values() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static CONVERSIONS: AtomicUsize = AtomicUsize::new(0);
        #[derive(Clone, Copy)]
        struct Counted(f64);
        impl Linear for Counted {
            fn zero() -> Self {
                Self(0.0)
            }
            fn plus(self, other: Self) -> Self {
                Self(self.0 + other.0)
            }
            fn times(self, scalar: f64) -> Self {
                Self(self.0 * scalar)
            }
            fn to_h(self) -> HPoint {
                CONVERSIONS.fetch_add(1, Ordering::Relaxed);
                HPoint { x: self.0, y: 0.0, z: 0.0, w: 1.0 }
            }
            fn from_h(h: HPoint) -> Self {
                Self(h.x)
            }
            fn is_finite(self) -> bool {
                self.0.is_finite()
            }
        }
        let space = Space::polynomial(1, 0.0, 1.0).unwrap();
        let operator = Interpolant::new(space.clone(), vec![Cond { t: 0.0, der: 0 }, Cond { t: 1.0, der: 0 }]).unwrap();
        let wrong = vec![Counted(1.0); 3];
        assert!(matches!(operator.fit(&wrong), Err(SplineError::Invalid(_))));
        assert!(matches!(embed(&space, &wrong, &space), Err(SplineError::Invalid(_))));
        assert_eq!(CONVERSIONS.load(Ordering::Relaxed), 0, "shape refusals must precede raw conversion and allocation");
    }
}
