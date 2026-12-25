//! 1D dimensional fit and tolerance-stackup inspection (`inspect.tolerance_stack`, #24699).
//!
//! Reads the request, resolves parameters and drawing dimensions and writes the reply. The
//! calculation (worst case, root-sum-square, seeded Monte Carlo) is
//! [`solidcraft_feature_tolerance::stack`]'s, its statistics `cad_geom::scatter`'s.

use std::collections::BTreeMap;

use cad_geom::scatter::Distribution;
use serde_json::Value;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::expr::{Kind, Value as ParameterValue};
use solidcraft_feature_tolerance::stack::{self, Row, RowInput, RowShare, Settings, Stack, StackRefusal};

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

/// A contributor's checked numbers and what the reply says about its source.
struct ResolvedContributor {
    name: String,
    parameter: Option<String>,
    drawing_dimension: Option<DrawingDimensionReference>,
    row: Row,
}

fn distribution(d: ToleranceDistribution) -> Distribution {
    match d {
        ToleranceDistribution::Normal => Distribution::Normal,
        ToleranceDistribution::Uniform => Distribution::Uniform,
        ToleranceDistribution::Triangular => Distribution::Triangular,
    }
}

fn reported_distribution(d: Distribution) -> ToleranceDistribution {
    match d {
        Distribution::Normal => ToleranceDistribution::Normal,
        Distribution::Uniform => ToleranceDistribution::Uniform,
        Distribution::Triangular => ToleranceDistribution::Triangular,
    }
}

fn refused(why: StackRefusal) -> EngineError {
    bad(CMD, why.to_string())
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

    let numbers = RowInput {
        tolerance: input.tolerance,
        plus: input.plus,
        minus: input.minus,
        sign: input.sign,
        coating_thickness: input.coating_thickness,
        coating_tolerance: input.coating_tolerance,
        coating_surfaces: input.coating_surfaces,
        coating_effect: match input.coating_effect.unwrap_or_default() {
            CoatingEffect::ReduceClearance => stack::CoatingEffect::ReduceClearance,
            CoatingEffect::AddToDimension => stack::CoatingEffect::AddToDimension,
        },
        distribution: distribution(input.distribution.unwrap_or_default()),
        sigma_level: input.sigma_level,
    };
    let row = Row::new(nominal, &numbers).map_err(|why| bad(CMD, format!("{link}: {why}")))?;
    Ok(ResolvedContributor { name: label, parameter, drawing_dimension, row })
}

fn report(item: ResolvedContributor, share: &RowShare) -> StackContributorReport {
    StackContributorReport {
        name: item.name,
        parameter: item.parameter,
        drawing_dimension: item.drawing_dimension,
        nominal: share.nominal,
        plus: share.plus,
        minus: share.minus,
        sign: share.sign,
        effective_mean: share.effective_mean,
        worst_case_half_band: share.worst_case_half_band,
        coating_shift: share.coating_shift,
        std_dev: share.std_dev,
        variance_share_pct: share.variance_share_pct,
        distribution: reported_distribution(share.distribution),
    }
}

fn reply(result: Stack, items: Vec<ResolvedContributor>) -> ToleranceStackReply {
    let Stack { nominal, nominal_uncoated, coating_shift_total, min_clearance, worst_case, rss, monte_carlo: mc, rows } = result;
    ToleranceStackReply {
        nominal,
        nominal_uncoated,
        coating_shift_total,
        min_clearance,
        worst_case: WorstCaseSummary { min: worst_case.min, max: worst_case.max, half_band: worst_case.half_band, binds: worst_case.binds },
        rss: RssSummary {
            mean: rss.mean,
            std_dev: rss.std_dev,
            sigma_multiplier: rss.sigma_multiplier,
            min: rss.min,
            max: rss.max,
            p_bind_analytical: rss.p_bind_analytical,
            binds: rss.binds,
        },
        monte_carlo: MonteCarloSummary {
            trials: mc.trials,
            seed: mc.seed,
            mean: mc.mean,
            std_dev: mc.std_dev,
            min: mc.min,
            max: mc.max,
            p01: mc.p01,
            p05: mc.p05,
            p50: mc.p50,
            p95: mc.p95,
            p99: mc.p99,
            bind_count: mc.bind_count,
            p_bind: mc.p_bind,
        },
        contributors: items.into_iter().zip(&rows).map(|(item, share)| report(item, share)).collect(),
    }
}

fn tolerance_stack(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStackParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    stack::check_row_count(params.contributors.len()).map_err(refused)?;
    let settings = Settings::new(params.min_clearance, params.rss_sigma, params.trials, params.seed).map_err(refused)?;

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

    let rows: Vec<Row> = items.iter().map(|item| item.row.clone()).collect();
    let result = stack::evaluate(&rows, &settings).map_err(refused)?;
    serde_json::to_value(reply(result, items)).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
