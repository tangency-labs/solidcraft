//! A rational tensor-product surface read at a parameter, on plain knots and homogeneous controls:
//! the size check of its knots and controls ([`dimensions`]) and the point ([`point`]). Moved from
//! solidcore's `geom::form_fill::rechart::chart`, which calls these and maps their refusal and
//! point to its own error and vector; the arithmetic is the kernel's, unchanged.
use crate::basis::{local_basis_array, Side};

const MAX_POINTS: usize = 1 << 20;
const MAX_KNOTS: usize = 1 << 14;

/// Why a tensor's knots and controls are refused (in the kernel, the `NurbsFailure` of the same
/// name).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A degree outside `1..=16`.
    Degree,
    /// More knots than the tensor takes.
    Storage,
    /// Too few knots for the degree.
    Knots,
    /// The controls are not `count[0] × count[1]`, or too many.
    SurfaceDefinition,
}

/// The control counts `[u, v]` of a tensor of these degrees and knots with `len` controls.
///
/// # Errors
/// The [`Refusal`] its knots, degrees or control count meet.
pub fn dimensions(
    degree: [usize; 2],
    knots: &[Vec<f64>; 2],
    len: usize,
) -> Result<[usize; 2], Refusal> {
    let mut count = [0; 2];
    for ((out, degree), knots) in count.iter_mut().zip(degree).zip(knots) {
        if !(1..=16).contains(&degree) {
            return Err(Refusal::Degree);
        }
        if knots.len() > MAX_KNOTS {
            return Err(Refusal::Storage);
        }
        *out = knots
            .len()
            .checked_sub(degree + 1)
            .filter(|&n| n > degree)
            .ok_or(Refusal::Knots)?;
    }
    if count[0].checked_mul(count[1]) != Some(len) || len > MAX_POINTS {
        return Err(Refusal::SurfaceDefinition);
    }
    Ok(count)
}

/// Read a validated positive tensor at its original parameter, preserving the
/// local-basis and homogeneous accumulation order of the authoring evaluator.
pub fn point<C>(
    degree: [usize; 2],
    knots: &[Vec<f64>; 2],
    count: [usize; 2],
    controls: &[C],
    uv: [f64; 2],
    components: impl Fn(&C) -> [f64; 4],
) -> Option<[f64; 3]> {
    if dimensions(degree, knots, controls.len()).ok()? != count {
        return None;
    }
    let mut spans = [0; 2];
    let mut basis = [[0.0; 17]; 2];
    for (axis, parameter) in uv.into_iter().enumerate() {
        let p = *degree.get(axis)?;
        let n = *count.get(axis)?;
        let knots = knots.get(axis)?;
        let span = crate::find_span(knots, p, n, parameter)?;
        let (lo, hi) = (*knots.get(p)?, *knots.get(n)?);
        if !lo.is_finite() || !hi.is_finite() || lo >= hi {
            return None;
        }
        let t = parameter.max(lo).min(hi);
        let side = if t >= hi { Side::Left } else { Side::Right };
        *spans.get_mut(axis)? = span;
        for (offset, i) in (span.checked_sub(p)?..=span).enumerate() {
            *basis.get_mut(axis)?.get_mut(offset)? =
                local_basis_array(knots.get(i..i + p + 2)?, t, side, 0)[0];
        }
    }
    let mut sum = [0.0; 4];
    for (b, nj) in basis[1].iter().take(degree[1] + 1).enumerate() {
        for (a, ni) in basis[0].iter().take(degree[0] + 1).enumerate() {
            let u = spans[0].checked_sub(degree[0])?.checked_add(a)?;
            let v = spans[1].checked_sub(degree[1])?.checked_add(b)?;
            let h = components(controls.get(v.checked_mul(count[0])?.checked_add(u)?)?);
            for (out, value) in sum.iter_mut().zip(h) {
                *out += value * (ni * nj);
            }
        }
    }
    let p = [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]];
    (sum[3].abs() > f64::MIN_POSITIVE && p.iter().all(|v| v.is_finite())).then_some(p)
}
