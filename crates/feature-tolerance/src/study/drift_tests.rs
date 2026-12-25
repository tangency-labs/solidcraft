//! Drifting means and the planning factor (#36609), on half widths of 0.3 and 0.4 mm at three sigma.

use super::super::{
    ClosingDimension, ClosingResult, Equation, Limits, Linear, NormalSpread, Process, Requirement, SharedEffect, Study, Term, Variable, evaluate,
};
use super::*;

/// 30 ±0.3 less 29.6 ±0.4, whose means drift by `share`: 0.4, required from 0 to 1.
fn gap(share: f64) -> Study {
    let made = |name: &str, nominal: f64, tolerance: f64| {
        let mut variable = Variable::new(name, nominal, Limits::symmetric(tolerance));
        variable.process = Process::Normal { mean: None, spread: NormalSpread::default() };
        variable.shift_share = share;
        variable
    };
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    Study {
        variables: vec![made("Housing", 30.0, 0.3), made("Insert", 29.6, 0.4)],
        closing_dimensions: vec![ClosingDimension {
            name: "Gap".into(),
            equation: Equation::Linear(Linear { terms }),
            requirement: Some(Requirement { min: Some(0.0), max: Some(1.0) }),
        }],
        ..Study::default()
    }
}

fn result(study: &Study) -> ClosingResult {
    evaluate(study).unwrap().remove(0)
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-12, "{got}, not {want}");
}

/// `share 0.7 + (1 - share) 0.5`: 0.5, 0.6 and 0.7. The worst case, 0.7, stays.
#[test]
fn a_shift_share_leads_from_the_statistical_range_to_the_worst_case() {
    let still = result(&gap(0.0));
    for (share, half) in [(0.0, 0.5), (0.5, 0.6), (1.0, 0.7)] {
        let r = result(&gap(share));
        let spread = r.spread.unwrap();
        close(spread.range.min, 0.4 - half);
        close(spread.range.max, 0.4 + half);
        close(spread.drift, 0.7 * share);
        close(spread.sigma, (1.0 - share) / 6.0);
        assert_eq!((&r.closing, &r.violations), (&still.closing, &still.violations));
    }
}

/// At a share of 0.5 the mean is 0.05 to 0.75 with sigma 1/12: 0.6 sigma from 0 and three from 1.
#[test]
fn failure_rates_take_the_mean_at_its_worst() {
    let rates = result(&gap(0.5)).spread.unwrap().failures.unwrap();
    assert!((rates.below - 0.274_253_117_750).abs() < 1e-9 && (rates.above - 0.001_349_898_032).abs() < 1e-9, "{rates:?}");
}

/// A measured sigma stays: only the mean drifts, about the measured mean. Shared effects act on the
/// spread and not on the drift.
#[test]
fn a_measured_spread_is_not_reduced() {
    let mut study = gap(0.5);
    study.variables[0].process = Process::Normal { mean: Some(30.1), spread: NormalSpread::Sigma(0.02) };
    study.variables[1].process = Process::Normal { mean: Some(29.6), spread: NormalSpread::Sigma(0.02) };
    assert!(study.variables[0].spread().unwrap().unwrap().from_limits, "the drift comes from the limits");
    let spread = result(&study).spread.unwrap();
    close(spread.sigma, 8e-4_f64.sqrt());
    close(spread.mean.min, 0.5 - 0.35);
    close(spread.mean.max, 0.5 + 0.35);
    study.shared_effects = vec![SharedEffect { variables: vec![0, 1], correlation: 1.0 }];
    let spread = result(&study).spread.unwrap();
    assert_eq!(spread.sigma, 0.0);
    close(spread.range.max, 0.85);
}

/// 0.5 widened by 1.5 is 0.75. The spread with its failure rates is the same with and without.
#[test]
fn a_planning_factor_enters_no_probability() {
    let plain = result(&gap(0.0));
    assert_eq!(plain.planning, None);
    let mut study = gap(0.0);
    study.planning_factor = Some(1.5);
    let planned = result(&study);
    let planning = planned.planning.unwrap();
    close(planning.allowance, 0.75);
    close(planning.range.min, -0.35);
    close(planning.range.max, 1.15);
    assert_eq!(ClosingResult { planning: None, ..planned }, plain);
    // The factor widens the spread and not the drift: 0.35 + 1.5 * 0.25.
    let mut drifting = gap(0.5);
    drifting.planning_factor = Some(1.5);
    close(result(&drifting).planning.unwrap().range.max, 0.4 + 0.35 + 0.375);
    // Without a process nothing says how the dimension spreads.
    for variable in &mut study.variables {
        variable.process = Process::LimitsOnly;
    }
    assert_eq!(result(&study).planning, None);
}

#[test]
fn numbers_out_of_range_are_refused() {
    let said = |study: &Study| evaluate(study).unwrap_err().to_string();
    for share in [-0.1, 1.1, f64::NAN] {
        assert_eq!(said(&gap(share)), "variables[0] (`Housing`): `process`: `shift_share` must be from 0 to 1");
    }
    let mut study = gap(0.5);
    study.variables[1].process = Process::LimitsOnly;
    assert_eq!(said(&study), "variables[1] (`Insert`): `process`: `shift_share` needs a process of kind `normal`");
    for factor in [0.9, 10.1, f64::NAN, f64::INFINITY] {
        let study = Study { planning_factor: Some(factor), ..gap(0.0) };
        assert_eq!(said(&study), "`planning_factor` must be from 1 to 10");
    }
}
