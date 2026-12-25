//! Compatible rational boundary rows blended into a bounded Coons tensor net.
//! Boundary rows are used without fitting; bottom/top controls own tolerated corner joins.
//!
//! Moved from solidcore's `geom::form_fill` (with the guided fit's tensor basis, [`basis`]),
//! which keeps thin wrappers in its own vectors and errors. Points are plain `[x, y, z]` here;
//! the vector arithmetic is the kernel vector's, operation for operation (`distance`,
//! [`basis::TensorBasis::apply`] and [`basis::TensorBasis::normal`] say how).

pub mod basis;
pub mod linkage;
pub mod ring;

/// Why a fill operation is refused: the words the kernel's error gave, under the same
/// operation name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The input is not valid (the kernel's invalid-input error).
    Invalid {
        /// The operation, as the kernel named it.
        operation: &'static str,
        /// What is wrong with the input.
        reason: &'static str,
    },
    /// Storage for the result could not be allocated (the kernel's NURBS memory failure).
    Memory {
        /// The operation, as the kernel named it.
        operation: &'static str,
    },
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { operation, reason } => {
                write!(f, "{operation}: invalid input: {reason}")
            }
            Self::Memory { operation } => {
                write!(
                    f,
                    "{operation}: the memory for the result cannot be allocated"
                )
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// A fill result.
pub type Result<T> = core::result::Result<T, Refusal>;

/// The distance between two points as the kernel vector takes it: the squared differences
/// summed x, y, z, and its square root, 0 for a sum that is not positive.
pub(crate) fn distance([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> f64 {
    let squared = (ax - bx) * (ax - bx) + (ay - by) * (ay - by) + (az - bz) * (az - bz);
    if squared <= 0.0 {
        0.0
    } else {
        squared.sqrt()
    }
}

const OP: &str = "geom::form_fill::coons";
const MAX_POINTS: usize = 1 << 20;
/// Paired Coons corner positions may differ by at most this many model units.
pub const CORNER_JOIN_MM: f64 = 1e-9;
const CORNER_WEIGHT_ULPS: f64 = 256.0 * f64::EPSILON;

/// Scale the fairing weight by the tolerance relative to the extent of all
/// control and guide points. With no guide constraints, use ordinary fairing.
pub fn guide_regularization(
    controls: impl Iterator<Item = [f64; 3]>,
    mut guides: impl Iterator<Item = [f64; 3]>,
    tolerance: f64,
) -> f64 {
    const UNCONSTRAINED: f64 = 1e-7;
    let Some(first) = guides.next() else {
        return UNCONSTRAINED;
    };
    // the axis-aligned extent, grown point by point as the kernel's `Extent3d::add_point`
    let (mut min, mut max) = (first, first);
    for point in controls.chain(guides) {
        for ((lo, hi), value) in min.iter_mut().zip(max.iter_mut()).zip(point) {
            if value < *lo {
                *lo = value;
            }
            if value > *hi {
                *hi = value;
            }
        }
    }
    UNCONSTRAINED.min(0.01 * tolerance / distance(min, max).max(tolerance))
}

/// How far the sum of a fill's fairing energies (one per control point) may exceed what it would
/// be with all of them as the middle one, before the largest decide it.
const UNEVEN: f64 = 3.0;

/// The sum a fill's fairing energies `own` (each control point's own, positive) would have with
/// all of them as the middle one, where a few large ones make up most of their real sum: `None`
/// where they don't.
///
/// The fairing's weight is a share of that sum. A control point's energy goes with the third
/// power of its spans' inverse width, so on edges with a few narrow spans those alone make the sum,
/// and all the others are held a thousand times too weakly.
pub fn typical_energy(mut own: Vec<f64>) -> Option<f64> {
    let sum: f64 = own.iter().sum();
    let middle = own.len() / 2;
    own.sort_unstable_by(f64::total_cmp);
    let typical = own.get(middle)? * own.len() as f64;
    (typical > 0.0 && UNEVEN * typical < sum).then_some(typical)
}

/// The turn between two steps of a control net past which it counts as doubling back: the
/// cosine of the 170 degrees of the B-rep check (`SmBSplineSurface` test 5).
const DOUBLED_BACK: f64 = -0.984_807_753_012_208;

/// Whether a row or a column of the control net `net` (`row` points to a row) doubles back on
/// itself, as the B-rep check asks: a stitched body with such a face is refused, though the
/// surface itself may turn so little that a grid of its normals does not show it. A step within
/// the rounding of the two points it is between has no direction and is passed over.
pub fn net_doubles_back(net: &[[f64; 3]], row: usize) -> bool {
    if row == 0 {
        return false;
    }
    let turns = |start: usize, stride: usize, count: usize| {
        let points = || net.iter().skip(start).step_by(stride).take(count);
        let mut last: Option<([f64; 3], f64)> = None;
        for (p, q) in points().zip(points().skip(1)) {
            let (origin, length) = ([0.0; 3], distance(*p, *q));
            if length <= 8.0 * f64::EPSILON * (distance(origin, *p) + distance(origin, *q)) {
                continue;
            }
            let step = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            if let Some((before, was)) = last {
                let along = step[0] * before[0] + step[1] * before[1] + step[2] * before[2];
                if along < DOUBLED_BACK * length * was {
                    return true;
                }
            }
            last = Some((step, length));
        }
        false
    };
    let rows = net.len() / row;
    (0..rows).any(|r| turns(r * row, 1, row)) || (0..row).any(|c| turns(c, row, rows))
}

/// What a linear condition of a fill comes to on given control points: the sum over its terms of
/// each one's coefficient vector dotted with its point, `(coefficient, point)`.
pub fn row_value(terms: impl Iterator<Item = ([f64; 3], [f64; 3])>) -> f64 {
    terms.fold(0.0, |sum, ([a, b, c], [x, y, z])| {
        sum + (a * x + b * y + c * z)
    })
}

/// Cartesian net plus its separately retained positive weights.
pub struct CoonsNet {
    /// U-varying-fastest Cartesian controls.
    pub points: Vec<[f64; 3]>,
    /// Positive homogeneous weights.
    pub weights: Vec<f64>,
    /// Whether any weight differs from one.
    pub rational: bool,
}

fn bad(reason: &'static str) -> Refusal {
    Refusal::Invalid {
        operation: OP,
        reason,
    }
}

fn reserved<T>(count: usize) -> Result<Vec<T>> {
    let mut output = Vec::new();
    output
        .try_reserve_exact(count)
        .map_err(|_| Refusal::Memory { operation: OP })?;
    Ok(output)
}

fn greville(degree: usize, knots: &[f64]) -> Result<Vec<f64>> {
    let count = basis::validate_space(degree, knots)?;
    if knots.first() != Some(&0.0) || knots.last() != Some(&1.0) {
        return Err(bad(
            "Coons knot domains must be normalized to the unit interval",
        ));
    }
    let mut stations = reserved(count)?;
    for i in 0..count {
        let row = knots
            .get(i + 1..=i + degree)
            .ok_or_else(|| bad("incomplete Coons knot support"))?;
        let value = row.iter().sum::<f64>() / degree as f64;
        if !value.is_finite() {
            return Err(bad("nonfinite Coons station"));
        }
        stations.push(value);
    }
    Ok(stations)
}

fn blend(a: [f64; 4], b: [f64; 4], t: f64) -> [f64; 4] {
    let mut output = [0.; 4];
    for (out, (a, b)) in output.iter_mut().zip(a.into_iter().zip(b)) {
        *out = a * (1. - t) + b * t;
    }
    output
}

/// Whether two homogeneous corners join: projected within [`CORNER_JOIN_MM`], weights within
/// 256 ulps of the larger.
#[must_use]
pub fn compatible_corner(a: [f64; 4], b: [f64; 4]) -> bool {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    distance([ax / aw, ay / aw, az / aw], [bx / bw, by / bw, bz / bw]) <= CORNER_JOIN_MM
        && (aw - bw).abs() <= CORNER_WEIGHT_ULPS * aw.max(bw)
}

/// Blend bottom, top, left, right rows running with their normalized parameters.
/// Both knot domains must be [0,1], and every supplied homogeneous control must
/// have a finite Cartesian projection and a weight greater than `f64::MIN_POSITIVE`.
/// Paired corner positions may differ by at most 1e-9 model units, with relative
/// weight disagreement at most `256*f64::EPSILON`. Bottom/top own such corner joins,
/// preserving the existing directed fill policy; larger disagreements are refused.
pub fn coons(degree: [usize; 2], knots: [&[f64]; 2], sides: [&[[f64; 4]]; 4]) -> Result<CoonsNet> {
    let [ku, kv] = knots;
    let [pu, pv] = degree;
    let u = greville(pu, ku)?;
    let v = greville(pv, kv)?;
    let [bottom, top, left, right] = sides;
    if [bottom.len(), top.len()] != [u.len(); 2]
        || [left.len(), right.len()] != [v.len(); 2]
        || sides.iter().any(|row| {
            row.iter().any(|&[x, y, z, w]| {
                ![x, y, z, w].into_iter().all(f64::is_finite)
                    || w <= f64::MIN_POSITIVE
                    || ![x / w, y / w, z / w].into_iter().all(f64::is_finite)
            })
        })
    {
        return Err(bad("Coons rows do not match their knot spaces"));
    }
    let count = u
        .len()
        .checked_mul(v.len())
        .filter(|&n| n <= MAX_POINTS)
        .ok_or_else(|| bad("Coons tensor exceeds its control budget"))?;
    let [p00, p10, p01, p11] = [
        *bottom.first().ok_or_else(|| bad("empty Coons side"))?,
        *bottom.last().ok_or_else(|| bad("empty Coons side"))?,
        *top.first().ok_or_else(|| bad("empty Coons side"))?,
        *top.last().ok_or_else(|| bad("empty Coons side"))?,
    ];
    let corners = [
        (p00, left.first()),
        (p10, right.first()),
        (p01, left.last()),
        (p11, right.last()),
    ];
    if corners.into_iter().any(|(owned, supplied)| {
        supplied.is_none_or(|&supplied| !compatible_corner(owned, supplied))
    }) {
        return Err(bad(
            "Coons corner positions or homogeneous weights disagree",
        ));
    }
    let mut points = reserved(count)?;
    let mut weights = reserved(count)?;
    for (j, &y) in v.iter().enumerate() {
        let d0 = *left.get(j).ok_or_else(|| bad("incomplete Coons side"))?;
        let d1 = *right.get(j).ok_or_else(|| bad("incomplete Coons side"))?;
        for (i, &x) in u.iter().enumerate() {
            let c0 = *bottom.get(i).ok_or_else(|| bad("incomplete Coons side"))?;
            let c1 = *top.get(i).ok_or_else(|| bad("incomplete Coons side"))?;
            let homogeneous = if j == 0 {
                c0
            } else if j + 1 == v.len() {
                c1
            } else if i == 0 {
                d0
            } else if i + 1 == u.len() {
                d1
            } else {
                let a = blend(c0, c1, y);
                let b = blend(d0, d1, x);
                let c = blend(blend(p00, p10, x), blend(p01, p11, x), y);
                let mut output = [0.; 4];
                for (out, ((a, b), c)) in output.iter_mut().zip(a.into_iter().zip(b).zip(c)) {
                    *out = a + b - c;
                }
                output
            };
            let [x, y, z, w] = homogeneous;
            let point = [x / w, y / w, z / w];
            if !homogeneous.iter().all(|x| x.is_finite())
                || w <= f64::MIN_POSITIVE
                || !point.into_iter().all(f64::is_finite)
            {
                return Err(bad("a rational Coons patch needs positive finite weights"));
            }
            points.push(point);
            weights.push(w);
        }
    }
    let rational = weights.iter().any(|&w| w != 1.);
    Ok(CoonsNet {
        points,
        weights,
        rational,
    })
}

#[cfg(test)]
mod tests {
    use super::{net_doubles_back, row_value, typical_energy};

    /// A flat net of 4 by 3 points; one point moved past its neighbour along its row, or along
    /// its column; a point on its neighbour (no direction); and a square corner.
    #[test]
    fn a_net_that_doubles_back_is_told() {
        let net = |at: usize, p: [f64; 3]| {
            let mut net: Vec<[f64; 3]> = (0..12)
                .map(|i| [(i % 4) as f64, (i / 4) as f64, 0.0])
                .collect();
            net[at] = p;
            net
        };
        assert!(!net_doubles_back(&net(5, [1.0, 1.0, 0.0]), 4));
        assert!(net_doubles_back(&net(5, [2.5, 1.0, 0.0]), 4));
        assert!(net_doubles_back(&net(5, [1.0, 2.5, 0.0]), 4));
        assert!(!net_doubles_back(&net(5, [2.0, 1.0, 0.0]), 4));
        assert!(!net_doubles_back(&net(5, [2.0, 1.0, 1.0]), 4));
        assert!(!net_doubles_back(&[], 4) && !net_doubles_back(&net(0, [0.0; 3]), 0));
    }

    /// Nine energies of 1 and one of 1000 add up to 1009, and to 10 with all as the middle one.
    /// Energies alike, one of 20 among ten (a sum of 29, under three times 10), and none at all
    /// have no such few.
    #[test]
    fn a_few_large_energies_are_told_from_their_sum() {
        let with = |x: f64| {
            let mut own = vec![1.0; 9];
            own.insert(4, x);
            own
        };
        assert_eq!(typical_energy(with(1000.0)), Some(10.0));
        for own in [with(1.0), with(20.0), Vec::new(), vec![0.0; 4]] {
            assert_eq!(typical_energy(own.clone()), None, "{own:?}");
        }
    }

    /// `(1, 2, 3)·(4, 5, 6) + (0, -1, 2)·(7, 8, 9) = 32 + 10`, and nothing for no terms.
    #[test]
    fn a_row_sums_its_terms_dots() {
        let terms = [
            ([1.0, 2.0, 3.0], [4.0, 5.0, 6.0]),
            ([0.0, -1.0, 2.0], [7.0, 8.0, 9.0]),
        ];
        assert_eq!(row_value(terms.into_iter()), 42.0);
        assert_eq!(row_value(std::iter::empty()), 0.0);
    }
}
