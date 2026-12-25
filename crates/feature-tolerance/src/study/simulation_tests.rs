use super::super::{ClosingDimension, Equation, Limits, Linear, NormalSpread, Process, Shape, SharedEffect, Term, Variable};
use super::*;

const NEVER: &dyn Fn() -> bool = &|| false;

fn made(name: &str, nominal: f64, tolerance: f64, process: Process) -> Variable {
    let mut variable = Variable::new(name, nominal, Limits::symmetric(tolerance));
    variable.process = process;
    variable
}

/// 30 ±0.3 less 29.6 ±0.4, both normal at three sigma: 0.4 with a sigma of 0.166667.
fn gap(requirement: Requirement) -> Study {
    let normal = Process::Normal { mean: None, spread: NormalSpread::default() };
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    Study {
        variables: vec![made("Housing", 30.0, 0.3, normal), made("Insert", 29.6, 0.4, normal)],
        closing_dimensions: vec![ClosingDimension {
            name: "Gap".into(),
            equation: Equation::Linear(Linear { terms }),
            requirement: Some(requirement),
        }],
        ..Study::default()
    }
}

const ZERO_TO_ONE: Requirement = Requirement { min: Some(0.0), max: Some(1.0) };

/// 100 attempts of which 90 are good, 5 outside, 3 not assembled and 2 unsolved, in a shuffled order.
fn mixed(attempt: usize) -> Attempt {
    match attempt * 37 % 100 {
        0..90 => Attempt::Good(0.5),
        90..95 => Attempt::Outside(-0.5, Limit::Lower),
        95..98 => Attempt::Unbuilt(Unbuilt::NotAssembled),
        _ => Attempt::Unbuilt(Unbuilt::Unsolved),
    }
}

fn mixed_run(plan: &Plan, stop: &dyn Fn() -> bool) -> Simulation {
    let attempt = std::cell::Cell::new(0);
    run(plan, &[], None, Vec::new(), 1, stop, &|_, attempts| {
        attempts[0] = mixed(attempt.replace(attempt.get() + 1));
    })
}

/// The tracker's example (#36593): the yield is between 90 % and 92 %.
#[test]
fn attempts_that_end_differently_are_counted_apart() {
    let plan = Plan { trials: 100, ..Plan::new(1) };
    let r = mixed_run(&plan, NEVER);
    let expected = TrialCounts { good: 90, outside: 5, not_assembled: 3, unsolved: 2 };
    assert_eq!((r.assembly, r.closing_dimensions[0].counts), (expected, expected));
    assert_eq!((r.closing_dimensions[0].below, r.closing_dimensions[0].above), (5, 0));
    assert_eq!(r.assembly.good_share(), Some(RateRange { min: 0.90, max: 0.92 }));
    // Only what was built has a value.
    assert_eq!(r.closing_dimensions[0].values.ends(), Some((-0.5, 0.5)));
    assert_eq!(r.verdict, None);
}

#[test]
fn one_failed_dimension_fails_the_assembly() {
    let (good, outside) = (Attempt::Good(1.0), Attempt::Outside(2.0, Limit::Upper));
    let (apart, unsolved) = (Attempt::Unbuilt(Unbuilt::NotAssembled), Attempt::Unbuilt(Unbuilt::Unsolved));
    for (attempts, expected) in [
        ([good, good], TrialCounts { good: 1, ..TrialCounts::default() }),
        ([good, unsolved], TrialCounts { unsolved: 1, ..TrialCounts::default() }),
        ([unsolved, outside], TrialCounts { outside: 1, ..TrialCounts::default() }),
        ([outside, apart], TrialCounts { not_assembled: 1, ..TrialCounts::default() }),
    ] {
        let r = run(&Plan { trials: 1, ..Plan::new(1) }, &[], None, Vec::new(), 2, NEVER, &|_, out| out.copy_from_slice(&attempts));
        assert_eq!(r.assembly, expected, "{attempts:?}");
    }
}

/// Every count and value to the last bit, whatever the batch. Another seed differs.
#[test]
fn the_same_seed_gives_the_same_counts_in_any_batches() {
    let study = gap(ZERO_TO_ONE);
    let plan = Plan { trials: 5_000, ..Plan::new(7) };
    let whole = simulate(&study, &plan, NEVER).unwrap();
    assert_eq!(whole.assembly.trials(), 5_000);
    for batch in [0, 1, 7, 999, usize::MAX] {
        assert_eq!(simulate(&study, &Plan { batch, ..plan }, NEVER).unwrap(), whole, "batches of {batch}");
    }
    assert_ne!(simulate(&study, &Plan { seed: 8, ..plan }, NEVER).unwrap(), whole);
}

/// The counts agree with the closed form: 8,198 ppm below 0 and 159 above 1 in 200,000 attempts are
/// 1,640 ±40 and 32 ±5.6, and the mean and sigma are 0.4 and 0.166667. Each within five standard errors.
#[test]
fn a_simulation_agrees_with_the_closed_form() {
    let trials = 200_000;
    let r = simulate(&gap(ZERO_TO_ONE), &Plan { trials, ..Plan::new(42) }, NEVER).unwrap();
    let gap = &r.closing_dimensions[0];
    assert!(gap.below.abs_diff(1_640) < 5 * 41, "{}", gap.below);
    assert!(gap.above.abs_diff(32) < 5 * 6, "{}", gap.above);
    assert_eq!(gap.counts.outside, gap.below + gap.above);
    let (mean, sigma) = gap.values.mean_and_sigma().unwrap();
    let error = (1.0 / 6.0) / (trials as f64).sqrt();
    assert!((mean - 0.4).abs() < 5.0 * error, "{mean}");
    assert!((sigma - 1.0 / 6.0).abs() < 5.0 * error, "{sigma}");
}

/// No failure in 10,000 attempts still allows 299.5 ppm, so 300 ppm pass and 299 do not yet.
#[test]
fn zero_failures_leave_a_limit_above_zero() {
    let study = gap(Requirement { min: Some(-10.0), max: None });
    let at = |ppm: f64| simulate(&study, &Plan { max_failure_rate: Some(ppm / 1e6), ..Plan::new(42) }, NEVER).unwrap();
    let r = at(300.0);
    assert_eq!(r.assembly.good, 10_000);
    assert!((r.assembly.failure_limits(0.95).unwrap().max * 1e6 - 299.53).abs() < 0.01);
    assert_eq!(r.verdict, Some(Verdict::Pass));
    assert_eq!(at(299.0).verdict, Some(Verdict::Undecided));
}

/// Unsolved attempts keep a run from passing: 8 to 10 of 100 failed.
#[test]
fn a_verdict_needs_the_whole_range_on_one_side() {
    let at = |rate| mixed_run(&Plan { trials: 100, max_failure_rate: Some(rate), ..Plan::new(1) }, NEVER).verdict.unwrap();
    // One-sided 95 % limits of 8 and 10 in 100 are 4.0 % and 16.4 %.
    assert_eq!(at(0.17), Verdict::Pass);
    assert_eq!(at(0.16), Verdict::Undecided);
    assert_eq!(at(0.05), Verdict::Undecided);
    assert_eq!(at(0.03), Verdict::Fail);
}

/// Stopped before the first batch, between two and after the last: never a pass, though no attempt
/// failed and the accepted rate is easily met.
#[test]
fn a_cancelled_run_never_passes() {
    let study = gap(Requirement { min: Some(-10.0), max: None });
    let plan = Plan { trials: 1_000, max_failure_rate: Some(0.5), batch: 100, ..Plan::new(1) };
    assert_eq!(simulate(&study, &plan, NEVER).unwrap().verdict, Some(Verdict::Pass));
    for (looks, built) in [(0, 0), (3, 300), (10, 1_000)] {
        let left = std::cell::Cell::new(looks);
        let stop = || {
            let now = left.get() == 0;
            left.set(left.get().max(1) - 1);
            now
        };
        let r = simulate(&study, &plan, &stop).unwrap();
        assert_eq!((r.cancelled, r.verdict, r.assembly.trials()), (true, Some(Verdict::Cancelled), built));
        let without = simulate(&study, &Plan { max_failure_rate: None, ..plan }, &|| true).unwrap();
        assert_eq!(without.verdict, Some(Verdict::Cancelled));
    }
}

/// Parts that never vary close at 0.4 every time, which rounding puts at 0.39999999999999858.
#[test]
fn reaching_a_limit_is_good() {
    let mut study = gap(Requirement { min: Some(0.4), max: Some(0.4) });
    for variable in &mut study.variables {
        variable.process = Process::Normal { mean: Some(variable.nominal), spread: NormalSpread::Sigma(0.0) };
    }
    assert!(30.0 - 29.6 != 0.4, "the case no longer tests rounding");
    assert_eq!(simulate(&study, &Plan::new(1), NEVER).unwrap().assembly.good, 10_000);
}

/// Two bounded parts whose gap is -0.3 to 1.1 at worst never pass it, and come out over most of it.
#[test]
fn bounded_parts_never_pass_their_worst_case() {
    let mut study = gap(Requirement { min: Some(-0.3), max: Some(1.1) });
    study.variables[0].process = Process::Bounded { shape: Shape::Uniform, min: None, max: None };
    study.variables[1].process = Process::Bounded { shape: Shape::Triangular, min: None, max: None };
    let r = simulate(&study, &Plan { trials: 50_000, ..Plan::new(3) }, NEVER).unwrap();
    assert_eq!(r.assembly.good, 50_000);
    let (min, max) = r.closing_dimensions[0].values.ends().unwrap();
    assert!((-0.3..0.0).contains(&min) && max > 0.8 && max <= 1.1, "{min} to {max}");
}

#[test]
fn a_refused_run_says_what_to_change() {
    let study = gap(ZERO_TO_ONE);
    let said = |study: &Study, plan: Plan| simulate(study, &plan, NEVER).unwrap_err().to_string();
    let plan = Plan::new(1);
    for trials in [0, MAX_TRIALS + 1, u64::MAX] {
        assert_eq!(said(&study, Plan { trials, ..plan }), "`trials` must be 1 to 1000000");
    }
    for confidence in [0.0, 0.49, 1.0, f64::NAN] {
        assert_eq!(said(&study, Plan { confidence, ..plan }), "`confidence` must be at least 0.5 and at most 0.999999");
    }
    for rate in [0.0, -1.0, 1.0, f64::NAN] {
        assert_eq!(said(&study, Plan { max_failure_rate: Some(rate), ..plan }), "the accepted failure rate must be above 0 and below 1");
    }
    let mut unchecked = study.clone();
    unchecked.closing_dimensions[0].requirement = None;
    let judged = Plan { max_failure_rate: Some(0.1), ..plan };
    assert_eq!(said(&unchecked, judged), "an accepted failure rate needs a closing dimension with a `requirement`");

    // Only a variable the study uses needs a process.
    let mut unknown = study.clone();
    unknown.variables.push(Variable::new("Lid", 2.0, Limits::symmetric(0.1)));
    assert!(simulate(&unknown, &plan, NEVER).is_ok());
    unknown.variables[1].process = Process::LimitsOnly;
    assert_eq!(said(&unknown, plan), "variables[1] (`Insert`): only its limits are known, so no parts can be drawn: give it a `process`");

    // 64 dimensions of 256 terms and two variables: 2e9 / (2 * 20 + 64 * 256).
    let mut large = study;
    let terms = vec![Term { variable: 0, coefficient: 1.0 }; 255].into_iter().chain([Term { variable: 1, coefficient: 1.0 }]).collect();
    let dimension = ClosingDimension { name: String::new(), equation: Equation::Linear(Linear { terms }), requirement: None };
    large.closing_dimensions = (0..64).map(|i| ClosingDimension { name: format!("Gap {i}"), ..dimension.clone() }).collect();
    assert_eq!(said(&large, Plan { trials: MAX_TRIALS, ..plan }), "`trials`: a study of this size takes at most 121773");
}

/// Two parts of 0.02 and 0.01 whose difference is 0.022361 mm wide when independent and 0.017321 mm at
/// 0.5, both within five standard errors; equal parts that always vary together leave no spread.
#[test]
fn parts_that_vary_together_are_drawn_together() {
    let trials = 100_000;
    let sigma = |b: f64, correlation: f64| {
        let mut study = gap(ZERO_TO_ONE);
        for (variable, sigma) in study.variables.iter_mut().zip([0.02, b]) {
            variable.process = Process::Normal { mean: None, spread: NormalSpread::Sigma(sigma) };
        }
        study.shared_effects = vec![SharedEffect { variables: vec![1, 0], correlation }];
        simulate(&study, &Plan { trials, ..Plan::new(42) }, NEVER).unwrap().closing_dimensions[0].values.mean_and_sigma().unwrap().1
    };
    for (correlation, want) in [(0.0, 5e-4_f64.sqrt()), (0.5, 3e-4_f64.sqrt()), (-1.0, 0.03)] {
        let got = sigma(0.01, correlation);
        assert!((got / want - 1.0).abs() < 5.0 / (2.0 * trials as f64).sqrt(), "{correlation}: {got}, not {want}");
    }
    assert!(sigma(0.02, 1.0) < 1e-13);
}

/// The batch changes nothing, and neither does an effect on variables no closing dimension uses.
#[test]
fn a_shared_effect_keeps_a_run_repeatable() {
    let normal = Process::Normal { mean: None, spread: NormalSpread::default() };
    let mut study = gap(ZERO_TO_ONE);
    study.variables.extend([made("Lid", 2.0, 0.1, normal), made("Seal", 1.0, 0.1, normal)]);
    let plan = Plan { trials: 3_000, ..Plan::new(7) };
    let alone = simulate(&study, &plan, NEVER).unwrap();
    study.shared_effects = vec![SharedEffect { variables: vec![2, 3], correlation: 0.7 }];
    assert_eq!(simulate(&study, &plan, NEVER).unwrap(), alone);
    study.shared_effects.push(SharedEffect { variables: vec![0, 1], correlation: 0.7 });
    let together = simulate(&study, &plan, NEVER).unwrap();
    assert_ne!(together, alone);
    for batch in [1, 999] {
        assert_eq!(simulate(&study, &Plan { batch, ..plan }, NEVER).unwrap(), together, "batches of {batch}");
    }
}

/// 256 parts that all vary together, each with something of its own: 2e9 / (256 * (20 + 256) + 1).
#[test]
fn many_shared_effects_shorten_a_run() {
    let normal = Process::Normal { mean: None, spread: NormalSpread::default() };
    let mut study = gap(ZERO_TO_ONE);
    study.variables = (0..256).map(|i| made(&format!("Plate {i}"), 1.0, 0.1, normal)).collect();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms: vec![Term { variable: 0, coefficient: 1.0 }] });
    study.shared_effects = vec![SharedEffect { variables: (0..256).collect(), correlation: 0.5 }];
    let said = simulate(&study, &Plan { trials: MAX_TRIALS, ..Plan::new(1) }, NEVER).unwrap_err().to_string();
    assert_eq!(said, "`trials`: a study of this size takes at most 28305");
}

/// Drawing at the middle of a drift would hide it.
#[test]
fn a_drifting_mean_is_not_simulated() {
    let mut study = gap(ZERO_TO_ONE);
    study.variables[1].shift_share = 0.5;
    let said = simulate(&study, &Plan::new(1), NEVER).unwrap_err().to_string();
    assert!(said.starts_with("variables[1] (`Insert`): nobody knows how often its mean is where in its drift"), "{said}");
}
