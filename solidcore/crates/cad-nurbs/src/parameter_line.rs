//! The knot-vector half of an exact straight parameter-line restriction: one local basis split by
//! a new knot ([`split_basis`]) and one local basis's Bernstein coefficients on a knot-free interval
//! ([`basis_bezier`]), on plain knots. Moved unchanged from solidcore's `geom::parameter_line`,
//! which re-exports them (and keeps the tensor restriction, which needs the kernel's vectors).
use crate::MAX_SPLINE_DEGREE;

/// Most knots a parameter-line knot vector takes.
pub const MAX_KNOTS: usize = 1 << 14;

/// Failure categories retained by the spline authoring adapter.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Malformed source or extraction parameters.
    Invalid(String),
    /// The source cannot be represented by one supported continuous curve.
    Unsupported(String),
    /// An explicit storage or shared work budget was exceeded.
    TooLarge(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) | Self::Unsupported(message) | Self::TooLarge(message) => {
                write!(f, "{message}")
            }
        }
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;
fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::Invalid(message.into()))
}

/// Refuse a knot vector that is too long, not finite or decreasing.
///
/// # Errors
/// [`Error::TooLarge`] past [`MAX_KNOTS`]; [`Error::Invalid`] for a non-finite or decreasing knot.
pub fn check_knots(knots: &[f64]) -> Result<()> {
    if knots.len() > MAX_KNOTS {
        return Err(Error::TooLarge(format!(
            "{} knots (at most {MAX_KNOTS})",
            knots.len()
        )));
    }
    if knots.iter().any(|value| !value.is_finite()) {
        return invalid("a knot is not a finite number");
    }
    if knots.windows(2).any(|w| matches!(w, [a,b] if b<a)) {
        return invalid("knots must not decrease");
    }
    Ok(())
}

/// Coefficients when a single local basis is split by one new knot.
pub fn split_basis(knots: &[f64], knot: f64) -> Option<(f64, f64)> {
    let degree = knots.len().checked_sub(2)?;
    let (first, second, before_last, last) = (
        *knots.first()?,
        *knots.get(1)?,
        *knots.get(degree)?,
        *knots.get(degree + 1)?,
    );
    if !(knot >= first && knot <= last) {
        return None;
    }
    Some((
        if knot >= before_last {
            1.0
        } else {
            (knot - first) / (before_last - first)
        },
        if knot <= second {
            1.0
        } else {
            (last - knot) / (last - second)
        },
    ))
}

/// Insert one local knot and retain the first and last original-size vectors.
fn split_knots<T: Copy + PartialOrd>(knots: &[T], knot: T) -> [Vec<T>; 2] {
    let at = knots
        .iter()
        .position(|value| *value > knot)
        .unwrap_or(knots.len());
    let merged: Vec<_> = knots
        .iter()
        .take(at)
        .copied()
        .chain(std::iter::once(knot))
        .chain(knots.iter().skip(at).copied())
        .collect();
    [
        merged
            .get(..knots.len())
            .map(<[T]>::to_vec)
            .unwrap_or_default(),
        merged.get(1..).map(<[T]>::to_vec).unwrap_or_default(),
    ]
}

/// Bernstein coefficients of one local B-spline basis on a knot-free interval.
pub fn basis_bezier(knots: &[f64], a: f64, b: f64) -> Result<Vec<f64>> {
    let Some(degree) = knots.len().checked_sub(2) else {
        return invalid("a basis function needs at least two knots");
    };
    if degree > MAX_SPLINE_DEGREE {
        return Err(Error::Unsupported(format!(
            "degree {degree} (at most {MAX_SPLINE_DEGREE})"
        )));
    }
    check_knots(knots)?;
    if !(a.is_finite() && b.is_finite() && a < b) {
        return invalid("a Bézier interval must be finite and non-empty");
    }
    if knots.iter().any(|&value| value > a && value < b) {
        return invalid("a knot lies inside the Bézier interval");
    }
    let mut output = vec![0.0; degree + 1];
    let mut work = vec![(knots.to_vec(), 1.0)];
    let mut steps = 0usize;
    while let Some((knots, coefficient)) = work.pop() {
        steps += 1;
        if steps > 1 << 12 {
            return Err(Error::TooLarge("Bézier extraction did not converge".into()));
        }
        let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
            continue;
        };
        if hi <= a || lo >= b || coefficient == 0.0 {
            continue;
        }
        let insert = if knots.iter().any(|&value| value < a) {
            Some(a)
        } else if knots.iter().any(|&value| value > b) {
            Some(b)
        } else {
            None
        };
        if let Some(knot) = insert {
            let (first, second) = split_basis(&knots, knot)
                .ok_or_else(|| Error::Invalid("knot insertion outside the support".into()))?;
            let [left, right] = split_knots(&knots, knot);
            work.push((left, coefficient * first));
            work.push((right, coefficient * second));
        } else {
            let count = knots.iter().filter(|&&value| value == b).count();
            if let Some(slot) = count.checked_sub(1).and_then(|index| output.get_mut(index)) {
                *slot += coefficient;
            }
        }
    }
    Ok(output)
}

/// One homogeneous control row of degree `p` restricted exactly to `[a, b]`, with clamped
/// knots there: the authored-row restriction of solidcore's `eval::pcurve` (its `segment_guide`), for
/// the app's spline charts. A refusal reads as the kernel's error did
/// (`eval::pcurve::segment_guide: <kind>: <reason>`).
///
/// # Errors
/// Malformed knots or controls, or `[a, b]` not a nonempty interval inside the domain.
pub fn restrict_row(
    p: usize,
    knots: &[f64],
    ctrl: &[[f64; 4]],
    [a, b]: [f64; 2],
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    check_knots(knots)?;
    crate::knot_cut::segment_guide_data(p, knots, ctrl, a, b).map_err(|error| {
        let (kind, reason) = error.kernel_reason();
        Error::Invalid(format!(
            "eval::pcurve::segment_guide: {}: {reason}",
            kind.words()
        ))
    })
}
