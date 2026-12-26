//! The check that a knot vector is clamped and usable for `count` controls: its degree, its
//! domain, end knots repeated `degree + 1` times and no interior knot repeated more than `degree`
//! times, under a shared work budget. Moved unchanged from solidcore's ray spline axis
//! (`eval::ray_spline::Axis`), which maps [`Refusal`] to its own error; the spline spaces of
//! spline fitting use the same check.
use crate::MAX_SPLINE_DEGREE;

/// Most controls along one axis.
pub const MAX_CONTROLS: usize = 16_384;
/// Most knots along one axis.
pub const MAX_KNOTS: usize = MAX_CONTROLS + MAX_SPLINE_DEGREE + 1;

/// Why a knot vector is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// More controls or knots than the bounds.
    Budget,
    /// Not a clamped knot vector of a supported degree for these controls.
    Invalid,
    /// The shared work budget ran out (charged one unit per knot).
    WorkExhausted,
}

/// The degree and domain of a nondecreasing finite knot vector for `count` controls.
///
/// # Errors
/// The [`Refusal`].
pub fn basis(knots: &[f64], count: usize, work: &mut usize) -> Result<(usize, [f64; 2]), Refusal> {
    if count > MAX_CONTROLS || knots.len() > MAX_KNOTS {
        return Err(Refusal::Budget);
    }
    *work = work
        .checked_sub(knots.len())
        .ok_or(Refusal::WorkExhausted)?;
    let degree = knots
        .len()
        .checked_sub(count + 1)
        .filter(|n| (1..=MAX_SPLINE_DEGREE).contains(n))
        .ok_or(Refusal::Invalid)?;
    if count <= degree
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|k| matches!(k, [a, b] if a > b))
    {
        return Err(Refusal::Invalid);
    }
    let lo = *knots.get(degree).ok_or(Refusal::Invalid)?;
    let hi = *knots.get(count).ok_or(Refusal::Invalid)?;
    if lo >= hi {
        return Err(Refusal::Invalid);
    }
    Ok((degree, [lo, hi]))
}

/// [`basis`], and the vector is clamped: both ends repeated `degree + 1` times, interior knots at
/// most `degree` times.
///
/// # Errors
/// The [`Refusal`].
pub fn validate(
    knots: &[f64],
    count: usize,
    work: &mut usize,
) -> Result<(usize, [f64; 2]), Refusal> {
    let (degree, [lo, hi]) = basis(knots, count, work)?;
    if knots
        .get(..=degree)
        .ok_or(Refusal::Invalid)?
        .iter()
        .any(|&k| k != lo)
        || knots
            .get(count..)
            .ok_or(Refusal::Invalid)?
            .iter()
            .any(|&k| k != hi)
    {
        return Err(Refusal::Invalid);
    }
    for run in knots.chunk_by(|a, b| a == b) {
        let first = *run.first().ok_or(Refusal::Invalid)?;
        let limit = degree + usize::from(first == lo || first == hi);
        if run.len() > limit {
            return Err(Refusal::Invalid);
        }
    }
    Ok((degree, [lo, hi]))
}
