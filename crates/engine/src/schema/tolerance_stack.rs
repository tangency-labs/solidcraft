//! Contract and reply types for `inspect.tolerance_stack` in `cmd/tolerance_stack.rs` (#24699).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

/// Statistical distribution assumed across a contributor's tolerance band.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToleranceDistribution {
    /// Gaussian distribution centred on the tolerance band midpoint with `±sigma_level·σ` spanning
    /// the band (default: `3σ`, `C_p = 1.0`).
    #[default]
    Normal,
    /// Uniform distribution over `[midpoint − half_band, midpoint + half_band]`.
    Uniform,
    /// Symmetric triangular distribution over `[midpoint − half_band, midpoint + half_band]`.
    Triangular,
}

/// How surface coating buildup shifts the 1D stackup clearance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CoatingEffect {
    /// Coating adds material on every coated surface and always reduces mating clearance
    /// (shrinks internal bores/slots and enlarges external pins/tabs) by
    /// `−|sign| · coating_surfaces · coating_thickness`.
    #[default]
    ReduceClearance,
    /// Coating increases this contributor's dimension by `+coating_surfaces · coating_thickness`
    /// before multiplying by `sign` (for spacers or shims whose coating opens a gap).
    AddToDimension,
}

/// A live measurement in one saved drawing. IDs keep the source independent of the open view.
#[derive(Debug, Clone, PartialEq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingDimensionReference {
    /// The drawing's stable ID, as `drawing.create` or `drawing.inspect` reports it.
    #[serde(with = "solidcraft_doc::ids")]
    #[schemars(with = "super::drawing_dimension::DimensionIdParam")]
    pub drawing: u64,
    /// The dimension's stable ID, as `drawing.dimension.add` reports it.
    #[serde(with = "solidcraft_doc::ids")]
    #[schemars(with = "super::drawing_dimension::DimensionIdParam")]
    pub dimension: u64,
    /// Zero-based member of a chain, baseline or ordinate dimension; required for those kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<usize>,
}

/// One dimensional contributor in a 1D tolerance stackup chain.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct StackContributorInput {
    /// Display name for this contributor (defaults to `item_<index>`).
    #[serde(default)]
    pub name: Option<String>,
    /// Fixed nominal dimension in mm. Give exactly one of `nominal`, `parameter` or `drawing_dimension`.
    #[serde(default)]
    pub nominal: Option<f64>,
    /// Name of a design length parameter, evaluated at full precision in mm. Unitless values retain their mm interpretation.
    #[serde(default)]
    pub parameter: Option<String>,
    /// A drawing dimension resolved from its named geometry each time the stack is inspected.
    /// Reads the current measurement in model mm, never overridden text or a historical value.
    #[serde(default)]
    pub drawing_dimension: Option<DrawingDimensionReference>,
    /// Symmetric bilateral tolerance `±t` in mm (non-negative). Cannot be combined with `plus` or
    /// `minus`.
    #[serde(default)]
    #[schemars(range(min = 0.0))]
    pub tolerance: Option<f64>,
    /// Upper tolerance deviation in mm (e.g. `+0.025`, or `0.0` / negative for ISO shaft fits).
    /// Must satisfy `minus <= plus`.
    #[serde(default)]
    pub plus: Option<f64>,
    /// Lower tolerance deviation in mm (e.g. `-0.025`, or positive for ISO interference fits).
    /// Must satisfy `minus <= plus`.
    #[serde(default)]
    pub minus: Option<f64>,
    /// Sensitivity / direction coefficient in the stack equation `G = Σ sign_i · x_i` (default
    /// `+1.0`; use `+1` for gap-opening features like bores/slots and `-1` for gap-closing
    /// features like pins/tabs). Must be finite and non-zero.
    #[serde(default)]
    pub sign: Option<f64>,
    /// Nominal coating buildup thickness per coated surface in mm (non-negative, default `0.0`;
    /// e.g. `0.025` mm for Type III hardcoat anodize buildup).
    #[serde(default)]
    #[schemars(range(min = 0.0))]
    pub coating_thickness: Option<f64>,
    /// Symmetric `±` tolerance on per-surface coating thickness in mm (non-negative, at most
    /// `coating_thickness`, default `0.0`).
    #[serde(default)]
    #[schemars(range(min = 0.0))]
    pub coating_tolerance: Option<f64>,
    /// Number of coated surfaces on this contributor (0 to 16; defaults to `1` when
    /// `coating_thickness > 0`, else `0`; use `2` for a cylindrical diameter).
    #[serde(default)]
    #[schemars(range(min = 0, max = 16))]
    pub coating_surfaces: Option<u32>,
    /// How coating buildup affects the stack clearance (default `reduce_clearance`).
    #[serde(default)]
    pub coating_effect: Option<CoatingEffect>,
    /// Statistical distribution across this contributor's tolerance band (default `normal`).
    #[serde(default)]
    pub distribution: Option<ToleranceDistribution>,
    /// Process sigma level spanning the tolerance half-width for `normal` contributors (e.g. `3.0`
    /// for `±3σ` / `C_p = 1.0`, `6.0` for Six Sigma; default `3.0`, range `(0, 12]`).
    #[serde(default)]
    #[schemars(schema_with = "sigma_schema")]
    pub sigma_level: Option<f64>,
}

/// More than 0 and at most 12, as the command takes a sigma: `range` can only say "from 0".
fn sigma_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": 12})
}

/// `inspect.tolerance_stack`: 1D worst-case, RSS and Monte Carlo fit/clearance stackup analysis.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStackParams {
    /// Ordered list of 1 to 256 dimensional contributors forming the 1D chain.
    pub contributors: Vec<StackContributorInput>,
    /// Minimum required clearance in mm below which a build is counted as binding/interfering
    /// (default `0.0`).
    #[serde(default)]
    pub min_clearance: Option<f64>,
    /// Sigma multiplier for the RSS interval `mean ± rss_sigma · std_dev` (default `3.0`, range
    /// `(0, 12]`).
    #[serde(default)]
    #[schemars(schema_with = "sigma_schema")]
    pub rss_sigma: Option<f64>,
    /// Number of deterministic Monte Carlo trials (1 to 500000, default `10000`).
    #[serde(default)]
    #[schemars(range(min = 1, max = 500000))]
    pub trials: Option<u64>,
    /// Deterministic PRNG seed for the Monte Carlo simulation (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
}

/// Worst-case clearance summary.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct WorstCaseSummary {
    /// Minimum possible clearance in mm.
    pub min: f64,
    /// Maximum possible clearance in mm.
    pub max: f64,
    /// Half-width `(max − min) / 2` in mm.
    pub half_band: f64,
    /// Whether `min < min_clearance` (worst-case bind or interference).
    pub binds: bool,
}

/// Root-sum-square (statistical) clearance summary.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct RssSummary {
    /// Mean clearance in mm (using each contributor's tolerance-band midpoint and coating shift).
    pub mean: f64,
    /// Combined 1σ standard deviation in mm.
    pub std_dev: f64,
    /// Sigma multiplier applied for `min` and `max`.
    pub sigma_multiplier: f64,
    /// Statistical lower bound `mean − sigma_multiplier · std_dev` in mm.
    pub min: f64,
    /// Statistical upper bound `mean + sigma_multiplier · std_dev` in mm.
    pub max: f64,
    /// Normal-approximation probability `P(clearance < min_clearance)` (exact for all-normal
    /// chains).
    pub p_bind_analytical: f64,
    /// Whether `min < min_clearance`.
    pub binds: bool,
}

/// Deterministic-seed Monte Carlo simulation summary.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct MonteCarloSummary {
    /// Number of trials simulated.
    pub trials: u64,
    /// PRNG seed used.
    pub seed: u64,
    /// Sample mean clearance in mm.
    pub mean: f64,
    /// Sample standard deviation in mm.
    pub std_dev: f64,
    /// Minimum observed clearance across all trials in mm.
    pub min: f64,
    /// Maximum observed clearance across all trials in mm.
    pub max: f64,
    /// 1st percentile clearance in mm.
    pub p01: f64,
    /// 5th percentile clearance in mm.
    pub p05: f64,
    /// 50th percentile (median) clearance in mm.
    pub p50: f64,
    /// 95th percentile clearance in mm.
    pub p95: f64,
    /// 99th percentile clearance in mm.
    pub p99: f64,
    /// Count of trials with `clearance < min_clearance`.
    pub bind_count: u64,
    /// Empirical bind probability `bind_count / trials`.
    pub p_bind: f64,
}

/// Per-contributor breakdown in the stackup reply.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct StackContributorReport {
    /// Contributor name.
    pub name: String,
    /// Linked design parameter name when resolved from the open document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    /// The drawing measurement that supplies this contributor's current nominal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_dimension: Option<DrawingDimensionReference>,
    /// Nominal dimension in mm.
    pub nominal: f64,
    /// Upper tolerance deviation in mm.
    pub plus: f64,
    /// Lower tolerance deviation in mm.
    pub minus: f64,
    /// Sensitivity / direction coefficient.
    pub sign: f64,
    /// Mean contribution to the stack clearance (including coating shift) in mm.
    pub effective_mean: f64,
    /// Worst-case half-band contributed to the stack (dimension + coating) in mm.
    pub worst_case_half_band: f64,
    /// Net shift applied to the stack clearance by surface coating buildup in mm.
    pub coating_shift: f64,
    /// 1σ standard deviation contributed to the stack clearance in mm.
    pub std_dev: f64,
    /// Share of total stack variance (`σ_i² / σ_total² × 100`, or `0` if total variance is zero).
    pub variance_share_pct: f64,
    /// Distribution used for this contributor.
    pub distribution: ToleranceDistribution,
}

/// `inspect.tolerance_stack`'s reply.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ToleranceStackReply {
    /// Nominal clearance in mm including surface coating buildup.
    pub nominal: f64,
    /// Nominal clearance in mm before surface coating buildup.
    pub nominal_uncoated: f64,
    /// Total clearance shift from surface coating buildup in mm.
    pub coating_shift_total: f64,
    /// Clearance threshold below which a build is counted as binding/interfering in mm.
    pub min_clearance: f64,
    /// Worst-case bounds and interference flag.
    pub worst_case: WorstCaseSummary,
    /// Root-sum-square statistical bounds and analytical normal-sum bind probability.
    pub rss: RssSummary,
    /// Deterministic-seed Monte Carlo simulation results.
    pub monte_carlo: MonteCarloSummary,
    /// Per-contributor breakdown and variance sensitivity shares.
    pub contributors: Vec<StackContributorReport>,
}
