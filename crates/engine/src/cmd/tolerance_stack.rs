//! 1D dimensional fit and tolerance-stackup inspection (`inspect.tolerance_stack`, #24699).
//!
//! Evaluates a 1D chain of mating features (pins/bores, slots/tabs, stacked plates) with
//! bilateral/unilateral tolerances and optional surface coating buildup (such as hardcoat anodize
//! or dry-film lubricant) using three complementary methods:
//!
//! - **Worst-case limits:** exact arithmetic sum of extreme upper and lower limits across all
//!   contributors and coatings.
//! - **Root-sum-square (RSS):** exact combined mean and 1σ standard deviation
//!   `σ_G = sqrt(Σ σ_i²)`, with `±kσ` bounds and normal-approximation bind probability
//!   `P(G < g_min) = Φ((g_min − μ_G) / σ_G)`.
//! - **Deterministic-seed Monte Carlo:** reproducible SplitMix64 sampling (Box–Muller normal,
//!   uniform, and symmetric triangular) reporting sample statistics, percentiles (P01–P99), and
//!   empirical bind/interference probability.
//!
//! Sources: K. W. Chase & W. H. Greenwood, *Design Issues in Mechanical Tolerance Analysis*,
//! Manufacturing Review 1(1):50–59, 1988; B. R. Fischer, *Mechanical Tolerance Stackup and
//! Analysis*, 2nd ed., CRC Press, 2011, ch. 6–8; M. Abramowitz & I. A. Stegun, *Handbook of
//! Mathematical Functions*, NBS Applied Mathematics Series 55, 1964, eq. 7.1.26 (error function
//! rational approximation).

use std::collections::BTreeMap;

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::expr::{Kind, Value as ParameterValue};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::parameters::FailedFeature;
use crate::schema::tolerance_stack::{
    CoatingEffect, DrawingDimensionReference, MonteCarloSummary, RssSummary, StackContributorInput, StackContributorReport, ToleranceDistribution,
    ToleranceStackParams, ToleranceStackReply, WorstCaseSummary,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.tolerance_stack";
const MAX_CONTRIBUTORS: usize = 256;
const MAX_TRIALS: u64 = 500_000;
const DEFAULT_TRIALS: u64 = 10_000;
const DEFAULT_SEED: u64 = 42;
const DEFAULT_SIGMA: f64 = 3.0;
const MAX_SIGMA: f64 = 12.0;
const MAX_COATING_SURFACES: u32 = 16;

const CONTRACT: TypedContract<ToleranceStackParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    CMD,
    "Tolerance Stackup",
    crate::checked!("inspect.tolerance_stack", tolerance_stack),
)
.icon("measure")
.noundo()
.read_only()
.contract(&CONTRACT)
.output(output_schema_for::<ToleranceStackReply>)
.params(
    "contributors: [{name?, nominal? (mm) | parameter? (design length parameter name) | drawing_dimension?: {drawing: id, dimension: id, member?: zero-based chain/set member}, tolerance? (±mm) | plus?/minus? (mm), sign?: +1|-1|number (default 1), coating_thickness?: mm (default 0), coating_tolerance?: ±mm (default 0), coating_surfaces?: 0..=16, coating_effect?: reduce_clearance|add_to_dimension, distribution?: normal|uniform|triangular, sigma_level?: (0, 12] (default 3)}], min_clearance?: mm (default 0), rss_sigma?: (0, 12] (default 3), trials?: 1..=500000 (default 10000), seed?: u64 (default 42). Sources are resolved afresh; drawing values use the saved view, never overridden text or last_good. Broken links name their contributor. \
     → nominal, nominal_uncoated, coating_shift_total, min_clearance, worst_case: {min, max, half_band, binds}, rss: {mean, std_dev, sigma_multiplier, min, max, p_bind_analytical, binds}, monte_carlo: {trials, seed, mean, std_dev, min, max, p01, p05, p50, p95, p99, bind_count, p_bind}, contributors: [{...}]",
)];

/// Resolved and validated contributor ready for analytical and Monte Carlo evaluation.
struct ResolvedContributor {
    name: String,
    parameter: Option<String>,
    drawing_dimension: Option<DrawingDimensionReference>,
    nominal: f64,
    plus: f64,
    minus: f64,
    sign: f64,
    dim_mid: f64,
    dim_half: f64,
    dim_sigma: f64,
    coat_shift: f64,
    coat_half: f64,
    coat_sigma: f64,
    distribution: ToleranceDistribution,
}

impl ResolvedContributor {
    fn effective_mean(&self) -> f64 {
        self.sign * self.dim_mid + self.coat_shift + 0.0
    }

    fn worst_case_half_band(&self) -> f64 {
        self.sign.abs() * self.dim_half + self.coat_half
    }

    fn total_variance(&self) -> f64 {
        let s_dim = self.sign * self.dim_sigma;
        s_dim * s_dim + self.coat_sigma * self.coat_sigma
    }
}

/// Deterministic 64-bit SplitMix64 PRNG (zero external dependencies, bit-identical on x86_64,
/// ARM64 and wasm32).
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform sample strictly inside `(0, 1)` so `ln(u)` is always finite.
    fn next_open_unit(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / ((1u64 << 53) as f64);
        let bits = self.next_u64() >> 11;
        (bits as f64 + 0.5) * SCALE
    }

    /// Standard normal `N(0, 1)` sample via Box–Muller transform.
    fn next_normal(&mut self) -> f64 {
        let u1 = self.next_open_unit();
        let u2 = self.next_open_unit();
        (-2.0 * u1.det_ln()).sqrt() * (std::f64::consts::TAU * u2).det_cos()
    }

    /// Sample a zero-mean offset for `dist` with half-band `half` and standard deviation `sigma`.
    fn sample_offset(&mut self, dist: ToleranceDistribution, half: f64, sigma: f64) -> f64 {
        if half == 0.0 {
            return 0.0;
        }
        match dist {
            ToleranceDistribution::Normal => self.next_normal() * sigma,
            ToleranceDistribution::Uniform => (2.0 * self.next_open_unit() - 1.0) * half,
            ToleranceDistribution::Triangular => {
                // Sum of two independent U(0, 1) minus 1 has exact symmetric triangular PDF on
                // [-1, 1] with variance 1/6.
                let t = self.next_open_unit() + self.next_open_unit() - 1.0;
                t * half
            }
        }
    }
}

/// Complementary error function `erfc(x)` via Abramowitz & Stegun (1964) eq. 7.1.26
/// (maximum absolute error `< 1.5e-7` for all real `x`).
fn erfc_approx(x: f64) -> f64 {
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * ax);
    let poly = t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let r = poly * (-ax * ax).det_exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

/// Standard normal CDF `Φ(z) = P(Z <= z) = 0.5 · erfc(-z / sqrt(2))`.
fn normal_cdf(z: f64) -> f64 {
    if z.is_nan() {
        return 0.0;
    }
    (0.5 * erfc_approx(-z / std::f64::consts::SQRT_2)).clamp(0.0, 1.0)
}

/// Linear-interpolated quantile `q` in `[0, 1]` from a non-empty sorted slice.
fn quantile(sorted: &[f64], q: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return sorted.first().copied().unwrap_or(0.0);
    }
    let pos = q.clamp(0.0, 1.0) * (n - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(n - 1);
    let frac = pos - lo as f64;
    let a = sorted.get(lo).copied().unwrap_or(0.0);
    let b = sorted.get(hi).copied().unwrap_or(a);
    a + frac * (b - a)
}

fn std_dev_from_half_band(half: f64, dist: ToleranceDistribution, sigma_level: f64) -> f64 {
    if half == 0.0 {
        return 0.0;
    }
    match dist {
        ToleranceDistribution::Normal => half / sigma_level,
        ToleranceDistribution::Uniform => half / 3.0_f64.sqrt(),
        ToleranceDistribution::Triangular => half / 6.0_f64.sqrt(),
    }
}

fn drawing_nominal(s: &Session, sessions: &mut crate::drawing_view::ViewSessions<'_>, source: &DrawingDimensionReference, link: &str) -> Result<f64> {
    let drawing_id = solidcraft_doc::ids::encode(source.drawing);
    let dimension_id = solidcraft_doc::ids::encode(source.dimension);
    let link = format!("{link}: drawing `{drawing_id}`, dimension `{dimension_id}`");
    let drawing =
        s.doc.drawing(source.drawing).ok_or_else(|| bad(CMD, format!("{link}: drawing not found; restore it or relink this contributor")))?;
    let dimension =
        drawing.dimension(source.dimension).ok_or_else(|| bad(CMD, format!("{link}: dimension not found; restore it or relink this contributor")))?;
    if dimension.kind.is_angle() {
        return Err(bad(CMD, format!("{link}: an angular dimension cannot supply a length")));
    }
    let view = drawing.resolve_view(dimension.view).map_err(|why| bad(CMD, format!("{link}: {why}")))?;
    let source_session = s.drawn(drawing, view.source).map_err(|why| bad(CMD, format!("{link}: {why}")))?;
    // A view whose state cannot be built must not fall back to the currently placed model.
    let from = sessions.of(&view).map_err(|why| bad(CMD, format!("{link}: view cannot be evaluated: {why}")))?;
    // View copies only report failures added by the row. A placed model or a failed sketch
    // can still retain measurable geometry, so inspect the complete resolved rebuild.
    let failing: Vec<_> = FailedFeature::of(&from.model.results).into_iter().map(|f| f.feature).collect();
    if let Some(why) = crate::drawing_view::state_reason(source_session, &view, &failing) {
        return Err(bad(CMD, format!("{link}: repair the view's references: {why}")));
    }
    if let Some(name) = failing.first() {
        return Err(bad(CMD, format!("{link}: repair the failing feature `{name}` before measuring this view")));
    }
    let resolved = from
        .doc
        .resolve_dimensions(&from.model, drawing, &[source.dimension])
        .map_err(|why| bad(CMD, format!("{link}: {why}")))?
        .into_iter()
        .next()
        .ok_or_else(|| bad(CMD, format!("{link}: dimension could not be read")))?;
    if !matches!(resolved.status, Status::Ok | Status::Overridden) {
        let (status, why, _) = super::drawing_dimension::status_words(resolved.status);
        return Err(bad(
            CMD,
            format!(
                "{link}: {status}{}. Inspect with drawing.dimension.inspect; repair lost geometry with drawing.dimension.repair",
                why.map(|why| format!(": {why}")).unwrap_or_default()
            ),
        ));
    }
    if !resolved.exact {
        return Err(bad(
            CMD,
            format!("{link}: unverified geometry reference. Restore an exact reference or add a new dimension and relink this contributor"),
        ));
    }
    let measured = match source.member {
        Some(member) => {
            resolved.members.get(member).map(|member| member.measured).ok_or_else(|| bad(CMD, format!("{link}: member {member} not found")))?
        }
        None if resolved.members.is_empty() => resolved.measured.ok_or_else(|| bad(CMD, format!("{link}: no current measurement")))?,
        None => return Err(bad(CMD, format!("{link}: a chain, baseline or ordinate requires an explicit member"))),
    };
    if !measured.value.is_finite() {
        return Err(bad(CMD, format!("{link}: measurement is not finite")));
    }
    Ok(measured.value)
}

fn resolve_contributor(
    s: &Session,
    sessions: &mut crate::drawing_view::ViewSessions<'_>,
    idx: usize,
    input: &StackContributorInput,
    param_values: &BTreeMap<String, ParameterValue>,
    param_errors: &BTreeMap<String, String>,
) -> Result<ResolvedContributor> {
    let label = match &input.name {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        Some(_) => return Err(bad(CMD, format!("contributors[{idx}]: `name` must not be empty"))),
        None => format!("item_{}", idx + 1),
    };

    let link = format!("contributors[{idx}] (`{label}`)");
    let (nominal, parameter, drawing_dimension) = match (input.nominal, &input.parameter, &input.drawing_dimension) {
        (Some(v), None, None) => {
            if !v.is_finite() {
                return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `nominal` must be finite")));
            }
            (v, None, None)
        }
        (None, Some(param_name), None) => {
            let trimmed = param_name.trim();
            if trimmed.is_empty() {
                return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `parameter` must not be empty")));
            }
            if let Some(why) = param_errors.get(trimmed) {
                return Err(bad(CMD, format!("{link}: parameter `{trimmed}` cannot be evaluated: {why}")));
            }
            let value = param_values
                .get(trimmed)
                .ok_or_else(|| bad(CMD, format!("{link}: parameter `{trimmed}` not found in design; restore it or relink this contributor")))?;
            let v = value.to_kind(Kind::Length).map_err(|why| bad(CMD, format!("{link}: parameter `{trimmed}` must be a length: {why}")))?;
            if !v.is_finite() {
                return Err(bad(CMD, format!("{link}: parameter `{trimmed}` does not have a finite numeric value")));
            }
            (v, Some(trimmed.to_string()), None)
        }
        (None, None, Some(source)) => (drawing_nominal(s, sessions, source, &link)?, None, Some(source.clone())),
        _ => return Err(bad(CMD, format!("{link}: give exactly one of `nominal`, `parameter` or `drawing_dimension`"))),
    };

    let (plus, minus) = match (input.tolerance, input.plus, input.minus) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) => {
            return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): give `tolerance` or `plus`/`minus`, not both")));
        }
        (Some(t), None, None) => {
            if !t.is_finite() || t < 0.0 {
                return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `tolerance` must be finite and >= 0")));
            }
            (t, 0.0 - t)
        }
        (None, plus_opt, minus_opt) => {
            let plus = plus_opt.unwrap_or(0.0);
            let minus = minus_opt.unwrap_or(0.0);
            if !plus.is_finite() || !minus.is_finite() {
                return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `plus` and `minus` must be finite")));
            }
            if minus > plus {
                return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `minus` ({minus}) must be <= `plus` ({plus})")));
            }
            (plus, minus)
        }
    };

    let sign = input.sign.unwrap_or(1.0);
    if !sign.is_finite() || sign == 0.0 {
        return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `sign` must be finite and non-zero")));
    }

    let coating_thickness = input.coating_thickness.unwrap_or(0.0);
    if !coating_thickness.is_finite() || coating_thickness < 0.0 {
        return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `coating_thickness` must be finite and >= 0")));
    }
    let coating_tolerance = input.coating_tolerance.unwrap_or(0.0);
    if !coating_tolerance.is_finite() || coating_tolerance < 0.0 {
        return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `coating_tolerance` must be finite and >= 0")));
    }
    if coating_tolerance > coating_thickness {
        return Err(bad(
            CMD,
            format!(
                "contributors[{idx}] (`{label}`): `coating_tolerance` ({coating_tolerance}) cannot exceed `coating_thickness` ({coating_thickness})"
            ),
        ));
    }
    let coating_surfaces = match input.coating_surfaces {
        Some(n) if n > MAX_COATING_SURFACES => {
            return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `coating_surfaces` must be <= {MAX_COATING_SURFACES}")));
        }
        Some(n) => n,
        None => u32::from(coating_thickness > 0.0),
    };
    let coating_effect = input.coating_effect.unwrap_or_default();

    let distribution = input.distribution.unwrap_or_default();
    let sigma_level = input.sigma_level.unwrap_or(DEFAULT_SIGMA);
    if !sigma_level.is_finite() || sigma_level <= 0.0 || sigma_level > MAX_SIGMA {
        return Err(bad(CMD, format!("contributors[{idx}] (`{label}`): `sigma_level` must be in (0, {MAX_SIGMA}]")));
    }

    let dim_mid = nominal + 0.5 * (plus + minus);
    let dim_half = 0.5 * (plus - minus);
    let dim_sigma = std_dev_from_half_band(dim_half, distribution, sigma_level);

    let coat_mag = f64::from(coating_surfaces) * coating_thickness;
    // `+ 0.0` turns a negative zero (no coating, or a zero dimension times a negative sign) into a plain zero.
    let coat_shift = match coating_effect {
        CoatingEffect::ReduceClearance => -sign.abs() * coat_mag,
        CoatingEffect::AddToDimension => sign * coat_mag,
    } + 0.0;
    let coat_half = sign.abs() * f64::from(coating_surfaces) * coating_tolerance;
    let coat_sigma = std_dev_from_half_band(coat_half, distribution, sigma_level);

    Ok(ResolvedContributor {
        name: label,
        parameter,
        drawing_dimension,
        nominal,
        plus,
        minus,
        sign,
        dim_mid,
        dim_half,
        dim_sigma,
        coat_shift,
        coat_half,
        coat_sigma,
        distribution,
    })
}

fn tolerance_stack(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStackParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;

    if params.contributors.is_empty() {
        return Err(bad(CMD, "`contributors` must contain at least 1 contributor"));
    }
    if params.contributors.len() > MAX_CONTRIBUTORS {
        return Err(bad(CMD, format!("`contributors` accepts at most {MAX_CONTRIBUTORS} items")));
    }

    let min_clearance = params.min_clearance.unwrap_or(0.0);
    if !min_clearance.is_finite() {
        return Err(bad(CMD, "`min_clearance` must be finite"));
    }

    let rss_sigma = params.rss_sigma.unwrap_or(DEFAULT_SIGMA);
    if !rss_sigma.is_finite() || rss_sigma <= 0.0 || rss_sigma > MAX_SIGMA {
        return Err(bad(CMD, format!("`rss_sigma` must be in (0, {MAX_SIGMA}]")));
    }

    let trials = params.trials.unwrap_or(DEFAULT_TRIALS);
    if trials == 0 || trials > MAX_TRIALS {
        return Err(bad(CMD, format!("`trials` must be between 1 and {MAX_TRIALS}")));
    }
    let seed = params.seed.unwrap_or(DEFAULT_SEED);

    let needs_params = params.contributors.iter().any(|c| c.parameter.is_some());
    let (param_values, param_errors) = if needs_params {
        let live_driven = s.model.state().driven_params();
        s.doc.param_values_with(Some(&live_driven))
    } else {
        (BTreeMap::new(), BTreeMap::new())
    };

    let mut sessions = crate::drawing_view::ViewSessions::new(s);
    let mut items = Vec::with_capacity(params.contributors.len());
    for (i, c) in params.contributors.iter().enumerate() {
        items.push(resolve_contributor(s, &mut sessions, i, c, &param_values, &param_errors)?);
    }

    // Exact nominal, worst-case, and RSS calculations.
    let mut nominal_uncoated = 0.0;
    let mut coating_shift_total = 0.0;
    let mut mean_gap = 0.0;
    let mut wc_half_total = 0.0;
    let mut total_var = 0.0;

    for item in &items {
        nominal_uncoated += item.sign * item.nominal;
        coating_shift_total += item.coat_shift;
        mean_gap += item.effective_mean();
        wc_half_total += item.worst_case_half_band();
        total_var += item.total_variance();
    }
    let nominal = nominal_uncoated + coating_shift_total;
    if !(nominal.is_finite() && mean_gap.is_finite() && wc_half_total.is_finite() && total_var.is_finite()) {
        return Err(bad(CMD, "stackup values overflowed finite double precision"));
    }

    let wc_min = mean_gap - wc_half_total;
    let wc_max = mean_gap + wc_half_total;
    let worst_case = WorstCaseSummary { min: wc_min, max: wc_max, half_band: wc_half_total, binds: wc_min < min_clearance };

    let std_dev = total_var.sqrt();
    let rss_min = mean_gap - rss_sigma * std_dev;
    let rss_max = mean_gap + rss_sigma * std_dev;
    let p_bind_analytical = if std_dev > 0.0 {
        normal_cdf((min_clearance - mean_gap) / std_dev)
    } else if mean_gap < min_clearance {
        1.0
    } else {
        0.0
    };
    let rss = RssSummary {
        mean: mean_gap,
        std_dev,
        sigma_multiplier: rss_sigma,
        min: rss_min,
        max: rss_max,
        p_bind_analytical,
        binds: rss_min < min_clearance,
    };

    // Deterministic-seed Monte Carlo simulation.
    let mut rng = SplitMix64::new(seed);
    let mut samples = Vec::with_capacity(trials as usize);
    let mut mc_sum = 0.0;
    let mut bind_count: u64 = 0;

    for _ in 0..trials {
        let mut g = mean_gap;
        for item in &items {
            let d_dim = rng.sample_offset(item.distribution, item.dim_half, item.dim_sigma);
            let d_coat = rng.sample_offset(item.distribution, item.coat_half, item.coat_sigma);
            g += item.sign * d_dim + d_coat;
        }
        if g < min_clearance {
            bind_count += 1;
        }
        mc_sum += g;
        samples.push(g);
    }

    let mc_mean = mc_sum / trials as f64;
    let mc_var = if trials > 1 {
        let sum_sq: f64 = samples
            .iter()
            .map(|&x| {
                let d = x - mc_mean;
                d * d
            })
            .sum();
        sum_sq / (trials - 1) as f64
    } else {
        0.0
    };
    samples.sort_by(f64::total_cmp);

    let monte_carlo = MonteCarloSummary {
        trials,
        seed,
        mean: mc_mean,
        std_dev: mc_var.sqrt(),
        min: samples.first().copied().unwrap_or(mean_gap),
        max: samples.last().copied().unwrap_or(mean_gap),
        p01: quantile(&samples, 0.01),
        p05: quantile(&samples, 0.05),
        p50: quantile(&samples, 0.50),
        p95: quantile(&samples, 0.95),
        p99: quantile(&samples, 0.99),
        bind_count,
        p_bind: bind_count as f64 / trials as f64,
    };

    let contributors = items
        .iter()
        .map(|item| {
            let var = item.total_variance();
            StackContributorReport {
                name: item.name.clone(),
                parameter: item.parameter.clone(),
                drawing_dimension: item.drawing_dimension.clone(),
                nominal: item.nominal,
                plus: item.plus,
                minus: item.minus,
                sign: item.sign,
                effective_mean: item.effective_mean(),
                worst_case_half_band: item.worst_case_half_band(),
                coating_shift: item.coat_shift,
                std_dev: var.sqrt(),
                variance_share_pct: if total_var > 0.0 { 100.0 * var / total_var } else { 0.0 },
                distribution: item.distribution,
            }
        })
        .collect();

    solidcraft_doc::json_layout::to_value(ToleranceStackReply {
        nominal,
        nominal_uncoated,
        coating_shift_total,
        min_clearance,
        worst_case,
        rss,
        monte_carlo,
        contributors,
    })
    .map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
