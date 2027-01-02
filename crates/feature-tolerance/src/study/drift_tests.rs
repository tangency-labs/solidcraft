//! Drift, shift shares and the planning factor (#36609), on half widths of 0.3 and 0.4 mm at three sigma.

use super::super::{
    ActsOn, ClosingDimension, ClosingResult, Equation, Limits, Linear, NormalWidth, Process, Requirement, Shape, SharedEffect, Study, Term, Variable,
    evaluate,
};
use super::Drift;

/// 30 ±0.3 less 29.6 ±0.4 with these drifts: 0.4, required from 0 to 1.
fn gap(drifts: [Drift; 2]) -> Study {
    let made = |name: &str, nominal: f64, tolerance: f64, drift: Drift| {
        let mut variable = Variable::new(name, nominal, Limits::symmetric(tolerance));
        variable.drift = drift;
        variable
    };
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    let [housing, insert] = drifts;
    Study {
        variables: vec![made("Housing", 30.0, 0.3, housing), made("Insert", 29.6, 0.4, insert)],
        closing_dimensions: vec![ClosingDimension {
            name: "Gap".into(),
            equation: Equation::Linear(Linear { terms, constant: 0.0 }),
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

/// The concept's example (#36588): ±0.1 on the insert widens -0.1 to 0.9 into -0.2 to 1.0. The mean is
/// then at worst 0.3, 1.8 sigma from 0: 3.593 % instead of 0.820 %.
#[test]
fn a_drift_adds_up_in_full() {
    let r = result(&gap([Drift::None, Drift::Limit(0.1)]));
    let still = result(&gap([Drift::None; 2]));
    let spread = r.spread.unwrap();
    close(spread.range.min, -0.2);
    close(spread.range.max, 1.0);
    close(spread.drift, 0.1);
    close(spread.sigma, 1.0 / 6.0);
    let failures = spread.failures.unwrap();
    assert!((failures.below - 0.035_930_319_113).abs() < 1e-9);
    // The mean is at one end at a time: at 0.3 the other limit is 4.2 sigma away, 1.3346e-5 more. At
    // 0.5 both are three away, 0.0027 together.
    assert!((failures.above - 0.001_349_898_032).abs() < 1e-9);
    assert!((failures.outside - 0.035_943_664_862).abs() < 1e-9, "{}", failures.outside);
    assert!(!spread.all_normal && still.spread.as_ref().unwrap().all_normal, "an upper bound, not an exact rate");
    assert!((still.spread.unwrap().failures.unwrap().below - 0.008_197_535_925).abs() < 1e-9);
    assert_eq!((r.closing, r.violations), (still.closing, still.violations));
}

/// In `x - x + y` and `0.1 x + 0.2 x - 0.3 x + y` a drift on `x` cancels with it: the answer is the one for
/// `y` alone, with exact rates.
#[test]
fn a_drift_that_cancels_changes_no_prediction() {
    let of = |terms: &[(usize, f64)]| {
        let mut study = gap([Drift::Limit(0.1), Drift::None]);
        let terms = terms.iter().map(|&(variable, coefficient)| Term { variable, coefficient }).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        study.closing_dimensions[0].requirement = Some(Requirement { min: Some(29.2), max: Some(30.0) });
        study.planning_factor = Some(1.5);
        result(&study)
    };
    for terms in [&[(0, 1.0), (0, -1.0), (1, 1.0)][..], &[(0, 0.1), (0, 0.2), (0, -0.3), (1, 1.0)]] {
        let (cancelling, alone) = (of(terms), of(&[(1, 1.0)]));
        assert_eq!(cancelling.planning, alone.planning);
        let (mut spread, mut alone) = (cancelling.spread.unwrap(), alone.spread.unwrap());
        assert!(spread.all_normal && spread.drift == 0.0);
        assert!(spread.drift_contributions.is_empty());
        // The insert's limits are three standard deviations away. The rates are equal but for the rounding of `x`,
        // which the limits allow for.
        let (rates, rates_alone) = (spread.failures.take().unwrap(), alone.failures.take().unwrap());
        assert!((rates.outside - 0.002_699_796_063).abs() < 1e-9);
        close(rates.below, rates_alone.below);
        close(rates.above, rates_alone.above);
        close(rates.outside, rates_alone.outside);
        // Only the row of `x` is more.
        assert_eq!((spread.shares[0].variable, spread.shares[0].share), (0, 0.0));
        spread.shares.remove(0);
        assert_eq!(spread, alone);
    }
}

/// A housing of exactly 30, but for a drift of 0.1, less an insert of 29.6 ±0.4 that never leaves its limits:
/// the gap ends at 0.4 ±0.5, although three standard deviations would reach 0.69 beyond the mean.
#[test]
fn a_drift_moves_the_ends_of_a_part_that_does_not_vary() {
    let mut study = gap([Drift::Limit(0.1), Drift::None]);
    study.variables[0].process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(0.0) };
    study.variables[1].process = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
    study.closing_dimensions[0].requirement = Some(Requirement { min: Some(-0.1), max: Some(0.9) });
    let spread = result(&study).spread.unwrap();
    close(spread.range.min, -0.1);
    close(spread.range.max, 0.9);
    // The ends cap the range but do not change the spread of the uniform part.
    close(spread.residual_half_width.unwrap(), 0.4 * 3.0_f64.sqrt());
    let failures = spread.failures.unwrap();
    assert!(spread.estimated);
    assert_eq!((failures.below, failures.above, failures.outside), (0.0, 0.0, 0.0));
}

/// Parts of exactly 30 and 29.6 for nominal sizes of 0 ±0.1, the first with a drift: the gap is 0.4 on paper
/// and 1.4e-15 less in doubles, give or take the drift. That meets a limit there, on either side. 1e-13 past
/// it is more than the `10 * 2^-53 * 59.7`, 6.6e-14, that rounding may do, and none meets it.
#[test]
fn a_prediction_reaches_a_limit_as_the_parts_are_made() {
    let failures = |drift, insert: f64, requirement| {
        let mut study = gap([drift, Drift::None]);
        for (variable, mean_offset) in study.variables.iter_mut().zip([30.0, insert]) {
            (variable.nominal, variable.limits) = (0.0, Limits::symmetric(0.1));
            variable.process = Process::Normal { mean_offset, width: NormalWidth::StdDev(0.0) };
        }
        study.closing_dimensions[0].requirement = Some(requirement);
        let failures = result(&study).spread.unwrap().failures.unwrap();
        (failures.below, failures.above, failures.outside)
    };
    for (drift, low, high) in [(Drift::None, 0.4, 0.4), (Drift::Limit(0.1), 0.3, 0.5)] {
        let (min, max) = (Requirement { min: Some(low), max: None }, Requirement { min: None, max: Some(high) });
        let both = Requirement { min: Some(low), max: Some(high) };
        for requirement in [min, max, both] {
            assert_eq!(failures(drift, 29.6, requirement), (0.0, 0.0, 0.0), "{drift:?} {requirement:?}");
        }
        assert_eq!(failures(drift, 29.6 + 1e-13, min), (1.0, 0.0, 1.0), "{drift:?}");
        assert_eq!(failures(drift, 29.6 - 1e-13, max), (0.0, 1.0, 1.0), "{drift:?}");
    }
}

/// `share 0.7 + (1 - share) 0.5`: 0.5, 0.6 and 0.7. The worst case, 0.7, stays. With all of the housing's
/// 0.3 as drift and none of the insert's 0.4 it is 0.3 + 0.4.
#[test]
fn a_shift_share_leads_from_the_statistical_range_to_the_worst_case() {
    let still = result(&gap([Drift::None; 2]));
    for (shares, half, drift) in [([0.0; 2], 0.5, 0.0), ([0.5; 2], 0.6, 0.35), ([1.0; 2], 0.7, 0.7), ([1.0, 0.0], 0.7, 0.3)] {
        let r = result(&gap(shares.map(Drift::Share)));
        let spread = r.spread.unwrap();
        close(spread.range.min, 0.4 - half);
        close(spread.range.max, 0.4 + half);
        close(spread.drift, drift);
        assert_eq!((&r.closing, &r.violations), (&still.closing, &still.violations));
    }
}

/// A shared effect is taken from the spread and never from the drift: it cancels, the drift stays.
#[test]
fn a_shared_effect_does_not_cancel_a_drift() {
    let mut study = gap([Drift::Limit(0.1), Drift::Limit(0.2)]);
    for variable in &mut study.variables {
        variable.process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(0.02) };
    }
    let acts_on = [0, 1].map(|variable| ActsOn { variable, factor: 1.0 }).to_vec();
    study.shared_effects = vec![SharedEffect { name: "Setup".into(), std_dev: 0.02, acts_on }];
    let spread = result(&study).spread.unwrap();
    assert_eq!((spread.sigma, spread.effective_count), (0.0, None));
    assert_eq!(spread.residual_half_width, Some(0.0));
    assert_eq!(spread.drift_contributions, [(0, 0.1), (1, 0.2)]);
    close(spread.range.min, 0.1);
    close(spread.range.max, 0.7);
}

/// 0.5 widened by 1.5 is 0.75: -0.35 to 1.15, wider than the worst case of -0.3 to 1.1. The spread with its
/// failure rates is the same with and without.
#[test]
fn a_planning_factor_enters_no_probability() {
    let plain = result(&gap([Drift::None; 2]));
    assert_eq!(plain.planning, None);
    let planned = |factor, drift| {
        let mut study = gap([drift; 2]);
        study.planning_factor = Some(factor);
        result(&study)
    };
    let r = planned(1.5, Drift::None);
    let planning = r.planning.unwrap();
    close(planning.allowance, 0.75);
    close(planning.extra_allowance, 0.25);
    close(planned(1.0, Drift::None).planning.unwrap().extra_allowance, 0.0);
    close(planning.range.min, -0.35);
    close(planning.range.max, 1.15);
    assert!(planning.wider_than_worst_case);
    assert_eq!(ClosingResult { planning: None, ..r }, plain);
    // 1.4 times 0.5 is the worst case's 0.7, not more.
    assert!(!planned(1.4, Drift::None).planning.unwrap().wider_than_worst_case);
    // The factor widens the spread and not the drift: 0.35 + 1.5 * 0.25.
    close(planned(1.5, Drift::Share(0.5)).planning.unwrap().range.max, 0.4 + 0.35 + 0.375);
    // Without a process nothing says how the dimension spreads.
    let mut unknown = gap([Drift::None; 2]);
    unknown.planning_factor = Some(1.5);
    for variable in &mut unknown.variables {
        variable.process = Process::LimitsOnly;
    }
    assert_eq!(result(&unknown).planning, None);
}

/// 10 times 0 ±1e307 with a sigma of 4e306 is planned with ±1.2e308 against a worst case of ±1e308:
/// both are wider than a double gets.
#[test]
fn a_planned_range_too_wide_for_a_double_is_still_compared() {
    let mut x = Variable::new("x", 0.0, Limits::symmetric(1e307));
    x.process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(4e306) };
    let equation = Equation::Linear(Linear { terms: vec![Term { variable: 0, coefficient: 10.0 }], constant: 0.0 });
    let study = Study {
        variables: vec![x],
        closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation, requirement: None }],
        planning_factor: Some(1.0),
        ..Study::default()
    };
    let r = result(&study);
    let planning = r.planning.unwrap();
    assert!(planning.range.max > 1.19e308 && r.closing.range.max < 1.01e308, "{planning:?}");
    assert!(planning.wider_than_worst_case);
}

/// The ends of 2x fit even though three standard deviations of 2x do not.
#[test]
fn finite_ends_survive_an_overflowing_residual_half_width() {
    use super::super::BoundedShape;
    let mut study = gap([Drift::None; 2]);
    study.variables[0].process = Process::Bounded { shape: BoundedShape::Uniform, lower: -7e307, upper: 7e307 };
    let terms = vec![Term { variable: 0, coefficient: 2.0 }];
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    study.closing_dimensions[0].requirement = None;
    let spread = result(&study).spread.unwrap();
    assert_eq!(spread.residual_half_width, None);
    assert_eq!((spread.range.min, spread.range.max), (-1.4e308, 1.4e308));
}

/// 36 % and 64 %: `1 / (0.36^2 + 0.64^2)`.
#[test]
fn an_effective_count_shows_how_few_variables_matter() {
    close(result(&gap([Drift::None; 2])).spread.unwrap().effective_count.unwrap(), 1.0 / 0.5392);
}

#[test]
fn numbers_out_of_range_are_refused() {
    let said = |study: &Study| evaluate(study).unwrap_err().to_string();
    for (drift, why) in [
        (Drift::Limit(-0.1), "`drift` must be finite and >= 0"),
        (Drift::Limit(f64::INFINITY), "`drift` must be finite and >= 0"),
        (Drift::Share(1.1), "`shift_share` must be from 0 to 1"),
        (Drift::Share(f64::NAN), "`shift_share` must be from 0 to 1"),
    ] {
        assert_eq!(said(&gap([drift, Drift::None])), format!("row 1 `Housing`: `process`: {why}"));
    }
    let mut study = gap([Drift::None, Drift::Share(0.5)]);
    let known = "`shift_share` divides the limits between drift and spread, so it needs a process assumed from them: give `drift` in mm instead";
    for width in [NormalWidth::StdDev(0.1), NormalWidth::Cp(1.0)] {
        study.variables[1].process = Process::Normal { mean_offset: 0.0, width };
        assert_eq!(said(&study), format!("row 2 `Insert`: `process`: {known}"));
    }
    for process in [Process::LimitsOnly, Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 }] {
        study.variables[1].process = process;
        assert_eq!(said(&study), "row 2 `Insert`: `process`: a drifting mean needs a normal process");
    }
    for factor in [0.9, 10.1, f64::NAN, f64::INFINITY] {
        let study = Study { planning_factor: Some(factor), ..gap([Drift::None; 2]) };
        assert_eq!(said(&study), "`planning_factor` must be from 1 to 10");
    }
}

/// ±0.3 at three sigma: 1350 in a million parts pass each limit. A mean that moves by 0.1 is two
/// sigma from the nearer one: 22750.
#[test]
fn parts_outside_their_limits_are_counted_at_the_worse_end() {
    for (drift, share) in [(Drift::None, 0.001_349_898_032), (Drift::Limit(0.1), 0.022_750_131_948)] {
        let (below, above) = gap([drift, Drift::None]).variables[0].spread().unwrap().unwrap().outside_limits.unwrap();
        assert!((below - share).abs() < 1e-9 && (above - share).abs() < 1e-9, "{drift:?}: {below}, {above}");
    }
}

/// All of the limits as drift puts the mean on either limit, and every part with it. The middle of
/// -0.05 and 0.6 less half their width is -0.05 only but for rounding.
#[test]
fn a_part_on_its_limit_is_not_outside() {
    for (nominal, lower, upper) in [(0.0, -0.05, 0.6), (0.0, -0.6, 0.05), (30.0, -0.05, 0.6)] {
        let mut variable = Variable::new("Pin", nominal, Limits { lower, upper });
        variable.drift = Drift::Share(1.0);
        assert_eq!(variable.spread().unwrap().unwrap().outside_limits, Some((0.0, 0.0)), "{nominal} {lower} {upper}");
    }
}

/// Twice the housing less 1.5 inserts: drifts of 0.1 and 0.2 add 0.2 and 0.3 to each side, the spreads of
/// 0.1 and 0.4 / 3 become 0.2 each, and three times `0.2 sqrt 2` is 0.848528. The mean is 60 - 44.4.
#[test]
fn a_drift_counts_by_its_factor() {
    let mut study = gap([Drift::Limit(0.1), Drift::Limit(0.2)]);
    let terms = vec![Term { variable: 0, coefficient: 2.0 }, Term { variable: 1, coefficient: -1.5 }];
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    let spread = result(&study).spread.unwrap();
    close(spread.drift, 0.5);
    assert_eq!(spread.drift_contributions.len(), 2);
    close(spread.drift_contributions[0].1, 0.2);
    close(spread.drift_contributions[1].1, 0.3);
    close(spread.sigma, 0.08_f64.sqrt());
    close(spread.mean.min, 15.1);
    close(spread.mean.max, 16.1);
    close(spread.range.min, 15.1 - 0.72_f64.sqrt());
    close(spread.range.max, 16.1 + 0.72_f64.sqrt());
}

#[test]
fn the_effective_count_uses_independent_nonzero_variance_only() {
    let mut study = gap([Drift::None; 2]);
    for i in 2..4 {
        study.variables.push(Variable::new(format!("part {i}"), 1.0, Limits::symmetric(0.3)));
    }
    let terms = (0..4).map(|variable| Term { variable, coefficient: if variable % 2 == 0 { 1.0 } else { -1.0 } }).collect();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    for v in &mut study.variables {
        v.limits = Limits::symmetric(0.3);
    }
    let count = |s: &Study| result(s).spread.unwrap().effective_count;
    close(count(&study).unwrap(), 4.0);
    for v in study.variables.iter_mut().skip(1) {
        v.drift = Drift::Share(1.0);
    }
    close(count(&study).unwrap(), 1.0);
    study.variables[0].drift = Drift::Share(1.0);
    assert_eq!(count(&study), None);
}

#[test]
fn a_long_term_case_changes_the_mean_once_and_never_resizes_the_residual() {
    use super::super::Centre;
    let mut study = gap([Drift::None; 2]);
    let still = result(&study);
    for (centre, mean) in [(Centre::LongTermHigh, 0.55), (Centre::LongTermLow, 0.25)] {
        study.variables[0].centre = centre;
        let case = result(&study);
        assert_eq!(case.closing, still.closing);
        let prediction = case.spread.unwrap();
        close(prediction.mean.min, mean);
        close(prediction.mean.max, mean);
        close(prediction.drift, 0.0);
        close(prediction.sigma, 0.5 / 3.0);
        assert!(prediction.all_normal);
    }
    study.variables[0].drift = Drift::Limit(0.1);
    assert!(evaluate(&study).is_err());
    study.variables[0].process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(0.1) };
    study.variables[0].centre = Centre::Overall;
    assert!(evaluate(&study).is_err());
    study.variables[0].drift = Drift::None;
    close(result(&study).spread.unwrap().sigma, 0.5 / 3.0);
}
