//! Exact rationals from the numbers a lattice is given.

use cad_values::Vec3;
use num_rational::BigRational;

use crate::LatticeError;

/// `v` exactly, as a rational: every finite double is one.
pub(crate) fn q(v: f64) -> Result<BigRational, LatticeError> {
    BigRational::from_float(v).ok_or_else(|| LatticeError::Parameter(format!("{v} is not a finite number")))
}

/// The point `v` exactly.
pub(crate) fn qv(v: Vec3) -> Result<[BigRational; 3], LatticeError> {
    Ok([q(v.x)?, q(v.y)?, q(v.z)?])
}

/// The point `p` exactly.
pub(crate) fn qp(p: [f64; 3]) -> Result<[BigRational; 3], LatticeError> {
    Ok([q(p[0])?, q(p[1])?, q(p[2])?])
}
