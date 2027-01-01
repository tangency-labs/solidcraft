//! Resolve one production choice, independently of the drawing limits.

use cad_geom::process_spread::ProcessKind;
use cad_geom::production::{Distribution, Profile};
use solidcraft_feature_tolerance::study::{Limit, NormalWidth, Process, Variable};

use super::{Lengths, mating, preview};
use crate::schema::tolerance_study::{
    MeasurementPreview, ProductionInput as Input, StudyPlot, StudyProcessInput, StudyProduction, StudyQuantity, StudySides, StudyVariableInput,
};

fn samples(rows: &MeasurementPreview) -> Option<Distribution> {
    Distribution::empirical(rows.accepted.iter().map(|r| r.size_mm).collect())
}

pub(super) fn read(model: &Input, row: &StudyVariableInput, nominal: f64, lengths: &mut Lengths) -> Result<Distribution, String> {
    if row.process.is_none() && matches!(model, Input::Empirical(_) | Input::FitNormal(_) | Input::Mating(_)) {
        return Err("select measured data on the physical variable itself".into());
    }
    let mut length = |text: &str| lengths.read(text);
    let law = match model {
        Input::Triangle { lower, mode, upper } => Distribution::bounded(length(lower)?, length(upper)?, Profile::Triangle(length(mode)?)),
        Input::Trapezoid { lower, upper, plateau } => Distribution::bounded(length(lower)?, length(upper)?, Profile::Trapezoid(*plateau)),
        Input::Beta { lower, upper, alpha, beta } => Distribution::bounded(length(lower)?, length(upper)?, Profile::Beta(*alpha, *beta)),
        Input::HalfCosine { lower, upper } => Distribution::bounded(length(lower)?, length(upper)?, Profile::HalfCosine),
        Input::SemiEllipse { lower, upper } => Distribution::bounded(length(lower)?, length(upper)?, Profile::SemiEllipse),
        Input::Histogram { breaks, weights } => {
            if breaks.len() > 4097 || weights.len() > 4096 {
                return Err("give at most 4096 histogram bins".into());
            }
            let ends = breaks.iter().map(|s| length(s)).collect::<Result<Vec<_>, _>>()?;
            Distribution::histogram(&ends, weights)
        }
        Input::FoldedNormal { component_mean, component_std_dev } => Distribution::folded(length(component_mean)?, length(component_std_dev)?),
        Input::Rayleigh { component_std_dev } => Distribution::rayleigh(length(component_std_dev)?),
        Input::InspectedNormal { mean, std_dev, lower, upper } => {
            Distribution::normal(length(mean)?, length(std_dev)?, Some((length(lower)?, length(upper)?)))
        }
        Input::Empirical(input) | Input::FitNormal(input) => {
            if input.variable != row.id {
                return Err("select the measured variable itself".into());
            }
            if input.csv.len() > preview::MAX_BYTES {
                return Err("give at most 256 KiB of CSV".into());
            }
            let data = preview::read(input.clone(), nominal)?;
            if matches!(model, Input::FitNormal(_)) {
                let variance = data.sample_variance_mm2.ok_or("a fit needs at least two measurements")?;
                Distribution::normal(data.mean_mm, variance.sqrt(), None)
            } else {
                samples(&data)
            }
        }
        Input::Mating(input) => {
            let set = mating::population(input)?;
            if set.eligible.is_empty() {
                return Err(format!("no eligible pair, check mating_preview: {}", set.excluded.join(", ")));
            }
            Distribution::empirical(set.pairs.iter().filter(|p| p.weight > 0.0).map(|p| p.clearance_mm).collect())
        }
    };
    let law = law.ok_or("invalid bounds, shape, weights, spread or inspection probability")?;
    let magnitude = row.quantity == Some(StudyQuantity::Magnitude);
    if !magnitude && matches!(model, Input::FoldedNormal { .. } | Input::Rayleigh { .. }) {
        return Err("select magnitude for a radial law".into());
    }
    if magnitude && matches!(model, Input::Mating(_)) {
        return Err("a clearance is signed".into());
    }
    Ok(law)
}

pub(super) fn check_quantity(variable: &Variable, input: &StudyVariableInput) -> Result<(), String> {
    if input.quantity == Some(StudyQuantity::Magnitude) {
        let spread = variable.spread().map_err(|why| why.to_string())?;
        let lower = if let Some(law) = &variable.distribution {
            law.support().0
        } else if let Some(s) = spread {
            s.ends.map(|r| r.min).or_else(|| (s.sigma == 0.0).then_some(s.mean - s.drift))
        } else {
            Some(variable.at(Limit::Lower))
        };
        if variable.nominal < 0.0 || variable.at(Limit::Lower) < 0.0 || lower.is_none_or(|x| x < 0.0) {
            return Err("a magnitude needs nonnegative limits and nonnegative process support".into());
        }
    }
    Ok(())
}

fn label(model: &Input) -> &'static str {
    match model {
        Input::Triangle { .. } => "triangle",
        Input::Trapezoid { .. } => "trapezoid",
        Input::Beta { .. } => "beta",
        Input::HalfCosine { .. } => "half_cosine",
        Input::SemiEllipse { .. } => "semi_ellipse",
        Input::Histogram { .. } => "histogram",
        Input::FoldedNormal { .. } => "folded_normal",
        Input::Rayleigh { .. } => "rayleigh",
        Input::InspectedNormal { .. } => "inspected_normal",
        Input::Empirical(_) => "empirical",
        Input::FitNormal(_) => "fit_normal",
        Input::Mating(_) => "mating",
    }
}

fn bars(masses: &[f64], peak: f64) -> String {
    masses
        .iter()
        .map(|mass| {
            let level = if peak > 0.0 { (mass / peak * 8.0).round() as usize } else { 0 };
            " ▁▂▃▄▅▆▇█".chars().nth(level).unwrap_or(' ')
        })
        .collect()
}

fn plot(law: &Distribution, actual: Option<&Distribution>) -> Option<StudyPlot> {
    let (lo, hi) = law.support();
    let mut lower_mm = lo.unwrap_or(law.quantile(0.001)?);
    let mut upper_mm = hi.unwrap_or(law.quantile(0.999)?);
    if let Some((Some(min), Some(max))) = actual.map(Distribution::support) {
        lower_mm = lower_mm.min(min);
        upper_mm = upper_mm.max(max);
    }
    let bins = |d: &Distribution| {
        let mut previous = 0.0;
        let n = if lower_mm == upper_mm { 1 } else { 16 };
        (1..=n)
            .map(|i| {
                let x = f64::from(i) / f64::from(n);
                let end = if i == n { 1.0 } else { d.cdf(lower_mm * (1.0 - x) + upper_mm * x) };
                let mass = end - previous;
                previous = end;
                mass
            })
            .collect::<Vec<_>>()
    };
    let model = bins(law);
    let actual = actual.map(bins);
    let peak = model.iter().chain(actual.iter().flatten()).copied().fold(0.0, f64::max);
    Some(StudyPlot { lower_mm, upper_mm, bars: bars(&model, peak), actual_bars: actual.as_ref().map(|v| bars(v, peak)), model, actual })
}

pub(super) fn report(
    input: &StudyVariableInput,
    choice: Option<&StudyProcessInput>,
    variable: &Variable,
) -> (Option<String>, Option<StudyProduction>) {
    let Ok(Some(spread)) = variable.spread() else { return (None, None) };
    let explicit = match choice {
        Some(StudyProcessInput::Production(model)) => Some(model.as_ref()),
        _ => None,
    };
    let (name, standard) = match spread.kind {
        Some(ProcessKind::Normal) => ("normal", Distribution::normal(spread.mean, spread.sigma, None)),
        Some(kind) => {
            let (name, p) = if kind == ProcessKind::Uniform { ("uniform", 1.0) } else { ("triangular", 0.0) };
            (name, spread.ends.and_then(|r| Distribution::bounded(r.min, r.max, Profile::Trapezoid(p))))
        }
        None => (explicit.map_or("unknown", label), None),
    };
    let details = variable.distribution.as_ref().or(standard.as_ref()).and_then(|law| {
        let observations = match explicit {
            Some(Input::FitNormal(data) | Input::Empirical(data)) => Some(preview::read(data.clone(), variable.nominal).ok()?),
            _ => None,
        };
        let population = match explicit {
            Some(Input::Mating(data)) => Some(mating::population(data).ok()?),
            _ => None,
        };
        let fit = matches!(explicit, Some(Input::FitNormal(_)));
        let actual = observations.as_ref().filter(|_| fit).and_then(samples);
        let mean_standard_error_mm = observations.as_ref().filter(|_| fit).map(|m| spread.sigma / (m.count as f64).sqrt());
        let (min, max) = (variable.at(Limit::Lower), variable.at(Limit::Upper));
        let offset = spread.mean - (0.5 * min + 0.5 * max);
        let normal = spread.kind == Some(ProcessKind::Normal) || fit;
        let assumed_cp = match variable.process {
            Process::Normal { width: NormalWidth::Cp(cp), .. } => Some(cp),
            _ => None,
        };
        let implied_cpk = (normal && spread.sigma > 0.0 && max > min)
            .then(|| ((max - spread.mean).min(spread.mean - min) / spread.sigma) / 3.0)
            .filter(|x| x.is_finite());
        let (lower, upper) = law.support();
        Some(StudyProduction {
            part: input.part.clone(),
            quantity: input.quantity.unwrap_or(StudyQuantity::Signed),
            mean_offset_mm: offset.is_finite().then_some(offset),
            assumed_cp,
            implied_cpk,
            support: StudySides { lower, upper },
            quantiles_mm: [law.quantile(0.05)?, law.quantile(0.5)?, law.quantile(0.95)?],
            plot: plot(law, actual.as_ref())?,
            observations,
            mean_standard_error_mm,
            population,
        })
    });
    (Some(explicit.map_or(name, label).to_owned()), details)
}
