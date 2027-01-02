//! Scalar production laws. The same cumulative probabilities drive both the plot and
//! inverse sampling. The moments are analytical, including the within-bin variance.

use crate::{det, normal_tail::standard_normal_above as tail};
use std::f64::consts::PI;

/// Density over a finite interval. The mode is a size and the plateau is a fraction
/// of the full width. Beta parameters in [1/2, 100] keep inversion well conditioned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Profile {
    /// Linear on each side of the mode.
    Triangle(f64),
    /// Centred plateau with straight ramps.
    Trapezoid(f64),
    /// Beta density rescaled to the interval.
    Beta(f64, f64),
    /// Proportional to cos(π x / 2) on normalized [-1, 1].
    HalfCosine,
    /// Proportional to sqrt(1 - x²) on normalized [-1, 1].
    SemiEllipse,
}

#[derive(Clone, Debug, PartialEq)]
enum Law {
    Bounded(Profile),
    Normal(f64, f64),
    Folded(f64, f64),
    Rayleigh(f64),
    Sample(Vec<f64>),
    Histogram(Vec<Bin>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bin {
    left: f64,
    width: f64,
    start: f64,
    end: f64,
}

/// Checked distribution of a scalar, including degenerate point masses.
#[derive(Clone, Debug, PartialEq)]
pub struct Distribution {
    law: Law,
    mean: f64,
    sigma: f64,
    lower: f64,
    upper: f64,
}

fn density(z: f64) -> f64 {
    det::exp(-0.5 * z * z) / (2.0 * PI).sqrt()
}

// Reflect intervals below the mean so neither tail rounds towards one.
// The density is even, so the signed moment formulas keep their original bounds.
fn normal_mass(a: f64, b: f64) -> f64 {
    if b <= 0.0 {
        tail(-b) - tail(-a)
    } else {
        tail(a) - tail(b)
    }
}

// On a narrow window subtracting E[Z]² from E[Z²] loses the variance even
// with accurate tails. Integrate around the midpoint in units of half the width.
// For z = mid + h*t the density is proportional to exp(-mid*h*t - h²*t²/2).
fn inspected_moments(a: f64, b: f64, kept: f64) -> (f64, f64) {
    let (mid, h) = ((a + b) * 0.5, (b - a) * 0.5);
    if mid.abs() * h + h * h * 0.5 > 1.0 {
        let shift = (density(a) - density(b)) / kept;
        let variance = 1.0 + (a * density(a) - b * density(b)) / kept - shift * shift;
        return (shift, variance);
    }
    // The exponent's absolute coefficients sum to at most one. Terms above
    // degree 36 need at least 19 factors, so their sum is bounded by e/19!.
    // Differentiate the exponential for the recurrence. Only even powers
    // survive integration on [-1, 1], with average 1/(power + 1).
    let (mut prev, mut term) = (0.0, 1.0);
    let (mut mass, mut first, mut second) = (1.0, 0.0, 1.0 / 3.0);
    for power in 1..=36 {
        let n = f64::from(power);
        (prev, term) = (term, (-mid * h * term - h * h * prev) / n);
        if power % 2 == 0 {
            mass += term / (n + 1.0);
            second += term / (n + 3.0);
        } else {
            first += term / (n + 2.0);
        }
    }
    let mean = first / mass;
    (mid + h * mean, h * h * (second / mass - mean * mean))
}

impl Distribution {
    fn checked(law: Law, mean: f64, sigma: f64, lower: f64, upper: f64) -> Option<Self> {
        (mean.is_finite()
            && sigma.is_finite()
            && sigma >= 0.0
            && lower <= mean
            && mean <= upper
            && (mean.abs() + 10.0 * sigma).is_finite())
        .then_some(Self {
            law,
            mean,
            sigma,
            lower,
            upper,
        })
    }

    /// The mean and the population standard deviation.
    #[must_use]
    pub fn moments(&self) -> (f64, f64) {
        (self.mean, self.sigma)
    }

    /// The ends of the support. A missing end is unbounded.
    #[must_use]
    pub fn support(&self) -> (Option<f64>, Option<f64>) {
        if self.sigma == 0.0 {
            return (Some(self.mean), Some(self.mean));
        }
        (
            self.lower.is_finite().then_some(self.lower),
            self.upper.is_finite().then_some(self.upper),
        )
    }

    /// One density between two explicit sizes, or none for invalid parameters.
    #[must_use]
    pub fn bounded(lower: f64, upper: f64, profile: Profile) -> Option<Self> {
        let width = upper - lower;
        if !(width >= 0.0 && width.is_finite()) {
            return None;
        }
        let (centre, variance) = match profile {
            Profile::Triangle(mode) if (lower..=upper).contains(&mode) => {
                let t = if width == 0.0 {
                    0.5
                } else {
                    (mode - lower) / width
                };
                ((1.0 + t) / 3.0, (1.0 - t + t * t) / 18.0)
            }
            Profile::Trapezoid(p) if (0.0..=1.0).contains(&p) => (0.5, (1.0 + p * p) / 24.0),
            Profile::Beta(a, b) if [a, b].iter().all(|v| (0.5..=100.0).contains(v)) => {
                let t = a / (a + b);
                (t, t * (1.0 - t) / (a + b + 1.0))
            }
            Profile::HalfCosine => (0.5, 0.25 - 2.0 / (PI * PI)),
            Profile::SemiEllipse => (0.5, 1.0 / 16.0),
            _ => return None,
        };
        Self::checked(
            Law::Bounded(profile),
            lower + width * centre,
            width * variance.sqrt(),
            lower,
            upper,
        )
    }

    /// Normal production, optionally conditioned on passing a separate incoming inspection.
    /// Reject intervals of negligible probability or accuracy instead of clamping draws.
    #[must_use]
    pub fn normal(mean: f64, sigma: f64, inspection: Option<(f64, f64)>) -> Option<Self> {
        let law = Law::Normal(mean, sigma);
        let Some((lo, hi)) = inspection else {
            return Self::checked(law, mean, sigma, f64::NEG_INFINITY, f64::INFINITY);
        };
        if !lo.is_finite() || !hi.is_finite() {
            return None;
        }
        if sigma == 0.0 {
            return Self::checked(law, mean, sigma, lo, hi);
        }
        // Beyond 40 standard deviations both tails underflow. Bound z*φ(z)
        // there as well, including when a finite endpoint divided by σ overflows.
        let z = |x: f64| ((x - mean) / sigma).clamp(-40.0, 40.0);
        let (a, b) = (z(lo), z(hi));
        let kept = normal_mass(a, b);
        if !(sigma > 0.0 && b - a >= 0.001 && kept >= 1e-8) {
            return None;
        }
        let (shift, variance) = inspected_moments(a, b, kept);
        if variance <= 0.0 {
            return None;
        }
        Self::checked(law, mean + sigma * shift, sigma * variance.sqrt(), lo, hi)
    }

    /// Absolute value of a normal variate. Its second moment is unchanged.
    #[must_use]
    pub fn folded(mean: f64, sigma: f64) -> Option<Self> {
        if sigma < 0.0 {
            return None;
        }
        let m = mean.abs();
        let z = if sigma == 0.0 { 0.0 } else { m / sigma };
        let (centre, sd) = if sigma == 0.0 || z > 9.0 {
            (m, sigma)
        } else {
            let v = 2.0 * density(z) + z * (1.0 - 2.0 * tail(z));
            (sigma * v, sigma * (1.0 + z * z - v * v).sqrt())
        };
        Self::checked(Law::Folded(m, sigma), centre, sd, 0.0, f64::INFINITY)
    }

    /// Magnitude of two independent centred normal components with this common sigma.
    #[must_use]
    pub fn rayleigh(sigma: f64) -> Option<Self> {
        Self::checked(
            Law::Rayleigh(sigma),
            sigma * (PI / 2.0).sqrt(),
            sigma * (2.0 - PI / 2.0).sqrt(),
            0.0,
            f64::INFINITY,
        )
    }

    /// Equally weighted observations. Repeated sizes retain their full weight.
    #[must_use]
    pub fn empirical(mut values: Vec<f64>) -> Option<Self> {
        values.sort_by(f64::total_cmp);
        let (lo, hi) = (*values.first()?, *values.last()?);
        let n = values.len() as f64;
        // Centre before squaring and normalize the differences so even an
        // intermediate sum of squares that exceeds f64 need not spoil the result.
        let width = hi - lo;
        let scale = if width == 0.0 { 1.0 } else { width };
        let offsets: Vec<_> = values.iter().map(|x| (x - lo) / scale).collect();
        let sigma = crate::scatter::mean_and_std_dev(&offsets).1 * scale * ((n - 1.0) / n).sqrt();
        if width > 0.0 && sigma * sigma == 0.0 {
            return None;
        }
        // Preserve the residual of signed observations that nearly cancel.
        let (mut sum, mut lost) = (0.0_f64, 0.0);
        for &x in &values {
            let next = sum + x;
            lost += if sum.abs() >= x.abs() {
                (sum - next) + x
            } else {
                (x - next) + sum
            };
            sum = next;
        }
        let mean = if lo == hi { lo } else { (sum + lost) / n };
        Self::checked(Law::Sample(values), mean, sigma, lo, hi)
    }

    /// Observations for exact evaluation of a finite population, including repeats.
    #[must_use]
    pub fn observations(&self) -> Option<&[f64]> {
        match &self.law {
            Law::Sample(values) => Some(values),
            _ => None,
        }
    }

    /// Each weight is a mass, spread uniformly between successive breaks. Zero mass
    /// leaves an empty interval. Breaks must increase strictly.
    #[must_use]
    pub fn histogram(breaks: &[f64], weights: &[f64]) -> Option<Self> {
        let total = weights.iter().sum::<f64>();
        if !(total > 0.0 && total.is_finite()) || weights.len().checked_add(1)? != breaks.len() {
            return None;
        }
        let mut bins = Vec::new();
        let mut sum = 0.0;
        for (pair, &w) in breaks.windows(2).zip(weights) {
            let &[left, right] = pair else { return None };
            let width = right - left;
            if w < 0.0 || width <= 0.0 || !width.is_finite() {
                return None;
            }
            if w > 0.0 {
                let start = sum / total;
                sum += w;
                let end = sum / total;
                if end <= start {
                    return None;
                }
                bins.push(Bin {
                    left,
                    width,
                    start,
                    end,
                });
            }
        }
        let lo = bins.first()?.left;
        let last = bins.last()?;
        let hi = last.left + last.width;
        let middle = |b: &Bin| b.left - lo + b.width * 0.5;
        let shift = bins
            .iter()
            .map(|b| middle(b) * (b.end - b.start))
            .sum::<f64>();
        let variance = bins
            .iter()
            .map(|b| {
                let d = middle(b) - shift;
                (d * d + b.width * b.width / 12.0) * (b.end - b.start)
            })
            .sum::<f64>();
        Self::checked(Law::Histogram(bins), lo + shift, variance.sqrt(), lo, hi)
    }

    /// Probability of a size at or below x.
    #[must_use]
    pub fn cdf(&self, x: f64) -> f64 {
        if self.sigma == 0.0 {
            return if x < self.mean { 0.0 } else { 1.0 };
        }
        if x < self.lower {
            return 0.0;
        }
        if x >= self.upper {
            return 1.0;
        }
        match &self.law {
            Law::Sample(v) => v.partition_point(|s| *s <= x) as f64 / v.len() as f64,
            Law::Histogram(bins) => bins
                .get(bins.partition_point(|b| b.left + b.width <= x))
                .map_or(1.0, |b| {
                    b.start + (b.end - b.start) * ((x - b.left) / b.width).max(0.0)
                }),
            Law::Normal(m, s) => {
                if self.lower.is_infinite() {
                    return tail((m - x) / s);
                }
                let a = (self.lower - m) / s;
                normal_mass(a, (x - m) / s) / normal_mass(a, (self.upper - m) / s)
            }
            Law::Rayleigh(s) => {
                let z = x / s;
                -det::exp_m1(-0.5 * z * z)
            }
            Law::Folded(m, s) => tail((m - x) / s) - tail((m + x) / s),
            Law::Bounded(shape) => {
                let width = self.upper - self.lower;
                let t = ((x - self.lower) / width).clamp(0.0, 1.0);
                let u = 2.0 * t - 1.0;
                match *shape {
                    Profile::Triangle(mode) => {
                        let p = (mode - self.lower) / width;
                        if t < p {
                            t * t / p
                        } else if p == 1.0 {
                            1.0
                        } else {
                            1.0 - (1.0 - t) * (1.0 - t) / (1.0 - p)
                        }
                    }
                    Profile::Trapezoid(p) => {
                        let r = (1.0 - p) * 0.5;
                        let d = t.min(1.0 - t);
                        let side = if d < r {
                            d * d / (2.0 * r)
                        } else {
                            d - 0.5 * r
                        };
                        let mass = side / (1.0 - r);
                        if t <= 0.5 { mass } else { 1.0 - mass }
                    }
                    Profile::HalfCosine => 0.5 * (1.0 + det::sin(u * PI / 2.0)),
                    Profile::SemiEllipse => 0.5 + (det::asin(u) + u * (1.0 - u * u).sqrt()) / PI,
                    Profile::Beta(a, b) => beta(a, b, t),
                }
            }
        }
        .clamp(0.0, 1.0)
    }

    /// Relative work for a draw, including the bounded iteration count for inversion.
    #[must_use]
    pub fn draw_steps(&self) -> u64 {
        match self.law {
            Law::Sample(_) | Law::Histogram(_) | Law::Rayleigh(_) => 32,
            Law::Bounded(Profile::Beta(..)) => 64 * 256,
            _ => 64 * 20,
        }
    }

    /// Lower quantile at a probability strictly between 0 and 1. The sample case
    /// selects an observation, with no interpolation between measurements.
    #[must_use]
    pub fn quantile(&self, p: f64) -> Option<f64> {
        if !(p > 0.0 && p < 1.0) {
            return None;
        }
        if self.sigma == 0.0 {
            return Some(self.mean);
        }
        if let Law::Sample(v) = &self.law {
            return v
                .get(((p * v.len() as f64).ceil() as usize).checked_sub(1)?)
                .copied();
        }
        if let Law::Histogram(bins) = &self.law {
            let b = bins.get(bins.partition_point(|b| b.end < p))?;
            return Some(b.left + b.width * ((p - b.start) / (b.end - b.start)));
        }
        if let Law::Rayleigh(s) = self.law {
            return Some(s * (-2.0 * det::ln_1p(-p)).sqrt());
        }
        // Very wide inspection limits can span many orders of magnitude.
        // Bracket the original normal before intersecting with the selection.
        let (mut lo, mut hi) = match self.law {
            Law::Normal(m, s) | Law::Folded(m, s) => {
                (self.lower.max(m - 12.0 * s), self.upper.min(m + 12.0 * s))
            }
            _ => (self.lower, self.upper),
        };
        for _ in 0..64 {
            let mid = lo * 0.5 + hi * 0.5;
            if mid == lo || mid == hi {
                break;
            }
            if self.cdf(mid) < p {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Some(hi)
    }
}

// Regularized incomplete beta, continued fraction (DLMF 8.17.22) on the smaller
// argument. Alternating even and odd coefficients, evaluated by Lentz's recurrence.
fn beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let flip = x > (a + 1.0) / (a + b + 2.0);
    let (a, b, x) = if flip { (b, a, 1.0 - x) } else { (a, b, x) };
    let scale = det::exp(
        a * det::ln(x) + b * det::ln_1p(-x) + det::ln_gamma(a + b)
            - det::ln_gamma(a)
            - det::ln_gamma(b),
    ) / a;
    let safe = |v: f64| if v.abs() < 1e-100 { 1e-100 } else { v };
    let mut c = 1.0;
    let mut d = 1.0 / safe(1.0 - (a + b) * x / (a + 1.0));
    let mut result = scale * d;
    for i in 1..=128 {
        let m = f64::from(i);
        let t = a + 2.0 * m;
        let old = result;
        for coef in [
            m * (b - m) * x / ((t - 1.0) * t),
            -(a + m) * (a + b + m) * x / (t * (t + 1.0)),
        ] {
            d = 1.0 / safe(1.0 + d * coef);
            c = safe(1.0 + coef / c);
            result *= c * d;
        }
        if (result - old).abs() <= result * 4.0 * f64::EPSILON {
            break;
        }
    }
    if flip { 1.0 - result } else { result }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 2e-12, "{actual} vs {expected}");
    }

    #[test]
    fn areas_moments_and_inverse() {
        use Profile::{Beta, HalfCosine, SemiEllipse, Trapezoid, Triangle};
        let bounded = |p| Distribution::bounded(-1.0, 1.0, p);
        // Independently integrated values. Beta(2,1) has cumulative t² on [0,1].
        for (distribution, mean, variance, x, p) in [
            (bounded(Trapezoid(1.0)), 0.0, 1.0 / 3.0, -0.5, 0.25),
            (bounded(Trapezoid(0.0)), 0.0, 1.0 / 6.0, -0.5, 0.125),
            (bounded(Trapezoid(0.5)), 0.0, 5.0 / 24.0, -0.5, 1.0 / 6.0),
            (bounded(Triangle(0.5)), 1.0 / 6.0, 13.0 / 72.0, 0.5, 0.75),
            (bounded(Beta(2.0, 1.0)), 1.0 / 3.0, 2.0 / 9.0, 0.0, 0.25),
            (
                bounded(HalfCosine),
                0.0,
                0.189_430_530_861_298,
                1.0 / 3.0,
                0.75,
            ),
            (
                bounded(SemiEllipse),
                0.0,
                0.25,
                0.5,
                0.804_498_890_522_114_7,
            ),
            (
                Distribution::folded(0.0, 1.0),
                0.797_884_560_802_865_4,
                1.0 - 2.0 / PI,
                1.0,
                0.682_689_492_137_085_9,
            ),
            (
                Distribution::rayleigh(1.0),
                1.253_314_137_315_500_1,
                2.0 - PI / 2.0,
                1.0,
                0.393_469_340_287_366_6,
            ),
            (
                Distribution::normal(0.0, 1.0, Some((-1.0, 1.0))),
                0.0,
                0.291_125_094_772_793_14,
                0.0,
                0.5,
            ),
            (
                Distribution::histogram(&[0.0, 1.0, 3.0], &[2.0, 4.0]),
                1.5,
                0.75,
                1.5,
                0.5,
            ),
        ] {
            let d = distribution.unwrap();
            let (m, s) = d.moments();
            close(m, mean);
            close(s * s, variance);
            close(d.cdf(x), p);
            close(d.quantile(p).unwrap(), x);
            close(d.cdf(-100.0), 0.0);
            close(d.cdf(100.0), 1.0);
            let (lo, hi) = d.support();
            for i in 1..100 {
                let u = f64::from(i) / 100.0;
                let v = d.quantile(u).unwrap();
                assert!(lo.is_none_or(|a| v >= a) && hi.is_none_or(|b| v <= b));
                close(d.cdf(v), u);
            }
        }
        let (m, s) = Distribution::rayleigh(2.0).unwrap().moments();
        close(m * m + s * s, 8.0);
    }

    #[test]
    fn lower_tail_inspection_matches_its_reflection() {
        let (lo, hi) = (-4.6241, -4.623);
        let lower = Distribution::normal(0.0, 1.0, Some((lo, hi))).unwrap();
        let upper = Distribution::normal(0.0, 1.0, Some((-hi, -lo))).unwrap();
        let (mean, sigma) = lower.moments();
        assert!((lo..=hi).contains(&mean));
        assert!(sigma * sigma <= (hi - lo) * (hi - lo) / 4.0);
        close(mean, -upper.moments().0);
        close(sigma / upper.moments().1, 1.0);
        // Integrate exp(-z²/2) term by term, then use the boundary densities
        // for the first two moments of the conditional distribution.
        close(mean, -4.623_549_533_792_261);
        close(sigma * sigma / 1.008_331_988_566_216e-7, 1.0);
        let mid = (lo + hi) / 2.0;
        close(lower.cdf(mid), 0.499_364_262_233_614_7);
        close(lower.cdf(mid) + upper.cdf(-mid), 1.0);
    }

    #[test]
    fn a_wide_inspection_preserves_the_central_quantiles() {
        let d = Distribution::normal(0.0, 1.0, Some((-1e100, 1e100))).unwrap();
        close(d.quantile(0.95).unwrap(), 1.644_853_626_951_472_2);
        close(d.moments().1, 1.0);
    }

    #[test]
    fn measured_masses_and_empty_bins() {
        let d = Distribution::empirical(vec![11.0, 9.0, 10.0]).unwrap();
        let (m, s) = d.moments();
        close(m, 10.0);
        close(s * s, 2.0 / 3.0);
        close(d.quantile(0.2).unwrap(), 9.0);
        close(d.quantile(0.8).unwrap(), 11.0);
        let h = Distribution::histogram(&[1.0, 2.0, 3.0, 4.0], &[1.0, 0.0, 3.0]).unwrap();
        close(h.cdf(2.5), 0.25);
        close(h.quantile(0.25).unwrap(), 2.0);
        close(h.quantile(0.625).unwrap(), 3.5);
        for d in [
            Distribution::folded(-3.0, 0.0),
            Distribution::empirical(vec![3.0]),
            Distribution::bounded(3.0, 3.0, Profile::Triangle(3.0)),
        ] {
            let point = d.unwrap();
            close(point.quantile(0.8).unwrap(), 3.0);
            close(point.moments().1, 0.0);
        }
    }

    #[test]
    fn reject_invalid_parameters() {
        for d in [
            Distribution::empirical(vec![]),
            Distribution::empirical(vec![f64::NAN]),
            Distribution::rayleigh(-1.0),
            Distribution::folded(0.0, -1.0),
            Distribution::bounded(0.0, 1.0, Profile::Triangle(-0.1)),
            Distribution::bounded(0.0, 1.0, Profile::Trapezoid(1.1)),
            Distribution::bounded(0.0, 1.0, Profile::Beta(1.0, 0.0)),
            Distribution::normal(4.0, 0.0, Some((1.0, 3.0))),
            Distribution::histogram(&[1.0, 1.0], &[1.0]),
            Distribution::histogram(&[1.0, 2.0], &[0.0]),
            Distribution::histogram(&[1.0, 2.0, 3.0], &[-1.0, 2.0]),
        ] {
            assert!(d.is_none());
        }
    }
}
