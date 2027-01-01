//! Geometry obtained from a bounded expression. No implicit periodic wrapping.
use super::parse::Op;
use super::{Law, ValidationError, Value};
use crate::{
    law::{Error, Patch},
    vector,
};

/// Local differential properties of a plane or space curve.
#[derive(Debug, Clone, Copy)]
pub struct CurveFrame {
    /// Length per parameter unit.
    pub speed: f64,
    /// Oriented unit tangent. The third component is zero for plane curves.
    pub tangent: [f64; 3],
    /// Unsigned curvature in inverse millimetres.
    pub curvature: f64,
}

impl<const N: usize> Law<'_, 1, N> {
    /// Evaluate a regular curve. Stationary points have no frame.
    pub fn frame(&self, t: f64) -> Result<CurveFrame, Error> {
        if N < 2 {
            return Err(Error::Parameters);
        }
        let j = self.derivatives([t]).map_err(as_geometry)?;
        let mut d = [0.; 3];
        let mut dd = [0.; 3];
        for ((a, b), p) in d.iter_mut().zip(&mut dd).zip(j) {
            *a = p.u;
            *b = p.uu;
        }
        let (speed, tangent) = vector::length_and_unit(d).ok_or(Error::Singular)?;
        let cross = vector::cross(tangent, dd);
        let numerator = if cross == [0.; 3] {
            0.
        } else {
            vector::length_and_unit(cross).ok_or(Error::NonFinite)?.0
        };
        let curvature = numerator / speed / speed;
        if !speed.is_finite() || !curvature.is_finite() {
            return Err(Error::NonFinite);
        }
        Ok(CurveFrame {
            speed,
            tangent,
            curvature,
        })
    }
}

fn as_geometry(e: super::Error) -> Error {
    match e {
        super::Error::Expression {
            reason: super::Reason::Numeric,
            ..
        } => Error::NonFinite,
        _ => Error::Domain,
    }
}

/// A checked expression accessible to the existing patch algorithms.
/// Range validation does not establish injectivity or regularity.
#[derive(Clone, Copy)]
pub struct Surface<'law, 'names>(&'law Law<'names, 2, 3>);

impl<'names> Law<'names, 2, 3> {
    /// Sufficient condition for a single bicubic Hermite patch to reproduce
    /// each coordinate polynomial in real arithmetic. This checks degree,
    /// not regularity, sewing or floating-point errors.
    pub fn is_bicubic(&self) -> bool {
        self.code.iter().all(|code| {
            let mut degrees: Vec<[u8; 2]> = Vec::new();
            for node in code {
                let get = |i: usize| degrees.get(i).copied().unwrap_or([4, 4]);
                let degree = match node.op {
                    Op::Var(0) => [1, 0],
                    Op::Var(1) => [0, 1],
                    Op::Num(_) | Op::Var(_) => [0, 0],
                    Op::Neg(a) => get(a),
                    Op::Add(a, b) | Op::Sub(a, b) => {
                        let ([u, v], [s, t]) = (get(a), get(b));
                        [u.max(s), v.max(t)]
                    }
                    Op::Mul(a, b) => {
                        let ([u, v], [s, t]) = (get(a), get(b));
                        [u + s, v + t]
                    }
                    Op::Sin(_) | Op::Cos(_) | Op::Ln(_) | Op::Exp(_) | Op::Sqrt(_) => return false,
                };
                if degree.into_iter().any(|d| d > 3) {
                    return false;
                }
                degrees.push(degree);
            }
            true
        })
    }

    /// Check the whole expression domain before exposing the chart for fitting.
    pub fn surface(&self) -> Result<Surface<'_, 'names>, ValidationError> {
        self.validate_for(true)?;
        Ok(Surface(self))
    }
}

impl Patch for Surface<'_, '_> {
    fn domain(&self) -> [[f64; 2]; 2] {
        self.0.domain
    }
    fn formula<T: Value>(&self, u: T, v: T) -> Result<[T; 3], Error> {
        self.0
            .evaluate(
                [u, v],
                |i| self.0.parameters.get(i).map(|p| T::from(p.value)),
                true,
            )
            .map_err(as_geometry)
    }
}
