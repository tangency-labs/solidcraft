use super::super::{ActsOn, ClosingDimension, Drift, Equation, Limits, Linear, NormalWidth, Process, Shape, SharedEffect, Term, Variable};
use super::*;

const NEVER: &dyn Fn() -> bool = &|| false;

fn made(name: &str, nominal: f64, tolerance: f64, process: Process) -> Variable {
    let mut variable = Variable::new(name, nominal, Limits::symmetric(tolerance));
    variable.process = process;
    variable
}

/// 30 ±0.3 less 29.6 ±0.4, both normal at three sigma: 0.4 with a sigma of 0.166667.
fn gap(requirement: Requirement) -> Study {
    let normal = Process::Normal { mean_offset: 0.0, width: NormalWidth::Cp(1.0) };
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    Study {
        variables: vec![made("Housing", 30.0, 0.3, normal), made("Insert", 29.6, 0.4, normal)],
        closing_dimensions: vec![ClosingDimension {
            name: "Gap".into(),
            equation: Equation::Linear(Linear { terms, constant: 0.0 }),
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

// Supply outcomes the linear solver cannot produce through the same accumulator and reduction.
fn with_outcomes(plan: &Plan, dimensions: usize, build: &dyn Fn(&Parts, &mut [Attempt])) -> Simulation {
    let mut samples = Samples::new(Vec::new(), dimensions, plan.trials);
    while samples.result.assembly.trials() < plan.trials {
        samples.batch(plan, plan.batch, &[], &[], build);
    }
    for _ in 0..dimensions {
        samples.reduce();
    }
    samples.result
}

fn mixed_run(plan: &Plan) -> Simulation {
    let attempt = std::cell::Cell::new(0);
    with_outcomes(plan, 1, &|_, attempts| {
        attempts[0] = mixed(attempt.replace(attempt.get() + 1));
    })
}

/// The tracker's example (#36593): the yield is between 90 % and 92 %.
#[test]
fn attempts_that_end_differently_are_counted_apart() {
    let plan = Plan { trials: 100, ..Plan::new(1) };
    let r = mixed_run(&plan);
    let expected = TrialCounts { good: 90, outside: 5, not_assembled: 3, unsolved: 2 };
    assert_eq!((r.assembly, r.closing_dimensions[0].counts), (expected, expected));
    assert_eq!((r.closing_dimensions[0].below, r.closing_dimensions[0].above), (5, 0));
    assert_eq!(r.assembly.good_share(), Some(RateRange { min: 0.90, max: 0.92 }));
    // Only what was built has a value.
    assert_eq!(r.closing_dimensions[0].values.unwrap().seen, Range { min: -0.5, max: 0.5 });
}

#[test]
fn one_failed_dimension_fails_the_assembly() {
    let (good, outside) = (Attempt::Good(1.0), Attempt::Outside(2.0, Limit::Upper));
    let (apart, unsolved) = (Attempt::Unbuilt(Unbuilt::NotAssembled), Attempt::Unbuilt(Unbuilt::Unsolved));
    for (attempts, expected) in [
        ([good, good], TrialCounts { good: 1, ..TrialCounts::default() }),
        ([good, unsolved], TrialCounts { unsolved: 1, ..TrialCounts::default() }),
        ([unsolved, outside], TrialCounts { outside: 1, ..TrialCounts::default() }),
        ([outside, outside], TrialCounts { outside: 1, ..TrialCounts::default() }),
        ([outside, apart], TrialCounts { not_assembled: 1, ..TrialCounts::default() }),
    ] {
        let r = with_outcomes(&Plan { trials: 1, ..Plan::new(1) }, 2, &|_, out| out.copy_from_slice(&attempts));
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
    let values = gap.values.unwrap();
    let (mean, sigma) = (values.mean, values.sigma);
    let error = (1.0 / 6.0) / (trials as f64).sqrt();
    assert!((mean - 0.4).abs() < 5.0 * error, "{mean}");
    assert!((sigma - 1.0 / 6.0).abs() < 5.0 * error, "{sigma}");
    // 1 % of a normal distribution is below -2.326348 sigma. A quantile's standard error there is
    // sqrt(0.01 * 0.99) / 0.026652 = 3.73 of the mean's.
    for (at, z) in [(0, -2.326_348), (2, 0.0), (4, 2.326_348)] {
        assert!((values.quantiles[at] - (0.4 + z / 6.0)).abs() < 5.0 * 3.8 * error, "{values:?}");
    }
}

/// Reordering the variables or adding one draws the same parts; a draw number keeps them when a
/// name changes, and another name or number draws others.
#[test]
fn a_draw_belongs_to_its_variable() {
    let plan = Plan { trials: 2_000, ..Plan::new(7) };
    let of = |study: &Study| simulate(study, &plan, NEVER).unwrap().closing_dimensions[0].values.unwrap();
    let study = gap(ZERO_TO_ONE);
    let first = of(&study);
    let mut moved = study.clone();
    moved.variables.swap(0, 1);
    moved.variables.insert(0, made("Lid", 2.0, 0.1, Process::default()));
    let terms = vec![Term { variable: 2, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    moved.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    assert_eq!(of(&moved), first);
    let mut renamed = study.clone();
    renamed.variables[1].name = "Plug".into();
    assert_ne!(of(&renamed), first);
    renamed.variables[1].draw_number = Some(draw_number("Insert"));
    assert_eq!(of(&renamed), first);

    // Two variables with the same draws would not be independent.
    renamed.variables[1].draw_number = Some(draw_number("Housing"));
    assert_eq!(
        simulate(&renamed, &plan, NEVER).unwrap_err().to_string(),
        "row 2 `Plug`: draws the same random values as row 1: give one of them another `draw_number`"
    );
}

/// No failure in 10,000 attempts still allows 299.5 ppm.
#[test]
fn zero_failures_leave_a_limit_above_zero() {
    let r = simulate(&gap(Requirement { min: Some(-10.0), max: None }), &Plan::new(42), NEVER).unwrap();
    assert_eq!((r.assembly.good, r.assembly.failed()), (10_000, 0));
    let limits = r.assembly.failure_limits(0.95).unwrap();
    assert!((limits.rate.max * 1e6 - 299.53).abs() < 0.01 && limits.one_sided);
}

/// Stopped before the first batch, between two and after the last: no result to take for a pass.
#[test]
fn a_cancelled_run_has_no_result() {
    let study = gap(Requirement { min: Some(-10.0), max: None });
    let plan = Plan { trials: 1_000, batch: 100, ..Plan::new(1) };
    // It looks 11 times: before each of 10 batches and after the last.
    for looks in [0, 3, 10, 11] {
        let left = std::cell::Cell::new(looks);
        let stop = || {
            let now = left.get() == 0;
            left.set(left.get().max(1) - 1);
            now
        };
        let r = simulate(&study, &plan, &stop);
        assert_eq!(r.err(), (looks < 11).then_some(SimulationRefusal::Cancelled), "after {looks} looks");
    }
}

/// Three dimensions of one batch: a stop that comes in while the values of any of them are summed up is
/// still one.
#[test]
fn a_run_stopped_while_it_sums_up_has_no_result() {
    let mut study = gap(ZERO_TO_ONE);
    for name in ["Second", "Third"] {
        let dimension = ClosingDimension { name: name.into(), ..study.closing_dimensions[0].clone() };
        study.closing_dimensions.push(dimension);
    }
    let plan = Plan { trials: 100, ..Plan::new(1) };
    // It looks 4 times: before the batch and after each dimension.
    for stopped_at in 1..=4 {
        let looks = std::cell::Cell::new(0);
        let stop = || looks.replace(looks.get() + 1) == stopped_at;
        let r = simulate(&study, &plan, &stop);
        assert_eq!(r.err(), (stopped_at < 4).then_some(SimulationRefusal::Cancelled), "stopped at look {stopped_at}");
        assert_eq!(looks.get(), 4.min(stopped_at + 1));
    }
}

/// Parts that never vary close at 0.4 every time, which rounding puts at 0.39999999999999858.
#[test]
fn reaching_a_limit_is_good() {
    let mut study = gap(Requirement { min: Some(0.4), max: Some(0.4) });
    for variable in &mut study.variables {
        variable.process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(0.0) };
    }
    let r = simulate(&study, &Plan::new(1), NEVER).unwrap();
    assert_ne!(r.closing_dimensions[0].values.unwrap().seen.min, 0.4, "the case no longer tests rounding");
    assert_eq!(r.assembly.good, 10_000);
}

/// A fixed 11 less a part of exactly 10.
#[test]
fn a_fixed_length_counts_in_every_attempt() {
    let mut study = gap(Requirement { min: Some(1.0), max: Some(1.0) });
    study.variables[0] = Variable::new("Part", 10.0, Limits::default());
    let terms = vec![Term { variable: 0, coefficient: -1.0 }];
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 11.0 });
    let r = simulate(&study, &Plan::new(1), NEVER).unwrap();
    assert_eq!((r.assembly.good, r.closing_dimensions[0].values.unwrap().mean), (10_000, 1.0));
}

/// Two bounded parts whose gap is -0.3 to 1.1 at worst never pass it, and come out over most of it.
#[test]
fn bounded_parts_never_pass_their_worst_case() {
    let mut study = gap(Requirement { min: Some(-0.3), max: Some(1.1) });
    study.variables[0].process = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
    study.variables[1].process = Process::FromLimits { shape: Shape::Triangular, sigma_level: 3.0 };
    let r = simulate(&study, &Plan { trials: 50_000, ..Plan::new(3) }, NEVER).unwrap();
    assert_eq!(r.assembly.good, 50_000);
    let Range { min, max } = r.closing_dimensions[0].values.unwrap().seen;
    assert!((-0.3..0.0).contains(&min) && max > 0.8 && max <= 1.1, "{min} to {max}");
}

/// Values whose squares or whose sum pass a double have no spread or mean to report.
#[test]
fn sizes_too_large_to_average_are_refused() {
    for (nominal, tolerance) in [(30.0, 1e200), (1e305, 0.3)] {
        let mut study = gap(ZERO_TO_ONE);
        study.variables[0] = made("Housing", nominal, tolerance, Process::default());
        assert!(super::super::evaluate(&study).is_ok(), "the worst case still has numbers");
        let said = simulate(&study, &Plan::new(1), NEVER).unwrap_err().to_string();
        assert_eq!(said, "measure `Gap`: the values overflowed finite double precision", "{nominal} {tolerance}");
    }
}

#[test]
fn a_refused_run_says_what_to_change() {
    let study = gap(ZERO_TO_ONE);
    let said = |study: &Study, plan: Plan| simulate(study, &plan, NEVER).unwrap_err().to_string();
    let plan = Plan::new(1);
    for trials in [0, MAX_TRIALS + 1, u64::MAX] {
        assert_eq!(said(&study, Plan { trials, ..plan }), "`trials` must be 1 to 500000");
    }
    for confidence in [0.0, 0.79, 1.0, f64::NAN] {
        assert_eq!(said(&study, Plan { confidence, ..plan }), "`confidence` must be at least 0.8 and at most 0.999999");
    }
    // Only a variable the study uses needs a process.
    let mut unknown = study.clone();
    unknown.variables.push(made("Lid", 2.0, 0.1, Process::LimitsOnly));
    assert!(simulate(&unknown, &plan, NEVER).is_ok());
    unknown.variables[1].process = Process::LimitsOnly;
    assert_eq!(said(&unknown, plan), "row 2 `Insert`: only its limits are known, so no parts can be drawn: give it another `process`");

    // 64 dimensions of 256 terms and two variables: 2e9 / (2 * 20 + 64 * 256).
    let mut large = study;
    let terms = vec![Term { variable: 0, coefficient: 1.0 }; 255].into_iter().chain([Term { variable: 1, coefficient: 1.0 }]).collect();
    let dimension = ClosingDimension { name: String::new(), equation: Equation::Linear(Linear { terms, constant: 0.0 }), requirement: None };
    large.closing_dimensions = (0..64).map(|i| ClosingDimension { name: format!("Gap {i}"), ..dimension.clone() }).collect();
    assert_eq!(said(&large, Plan { trials: MAX_TRIALS, ..plan }), "`trials`: a study of this size takes at most 121773");
    // 8e6 values kept / 64.
    for dimension in &mut large.closing_dimensions {
        dimension.equation = Equation::Linear(Linear { terms: vec![Term { variable: 0, coefficient: 1.0 }], constant: 0.0 });
    }
    assert_eq!(said(&large, Plan { trials: MAX_TRIALS, ..plan }), "`trials`: a study of this size takes at most 125000");
}

/// `x - x + y` draws the parts of `y`, whatever is known of `x`. Where `x` moves another dimension it
/// is drawn, so it needs a process there.
#[test]
fn a_variable_that_cancels_is_not_drawn() {
    let equation = |terms: &[(usize, f64)]| {
        let terms = terms.iter().map(|&(variable, coefficient)| Term { variable, coefficient }).collect();
        Equation::Linear(Linear { terms, constant: 0.0 })
    };
    let with = |process, terms| {
        let mut study = gap(Requirement { min: Some(29.4), max: Some(29.8) });
        study.variables[0].process = process;
        study.closing_dimensions[0].equation = equation(terms);
        study
    };
    let run = |study: &Study| simulate(study, &Plan { trials: 2_000, ..Plan::new(7) }, NEVER);
    let alone = run(&with(Process::LimitsOnly, &[(1, 1.0)])).unwrap();
    assert!(alone.assembly.good > 0 && alone.assembly.outside > 0);
    let cancelling = [(0, 1.0), (0, -1.0), (1, 1.0)];
    for process in [Process::LimitsOnly, Process::default()] {
        assert_eq!(run(&with(process, &cancelling)).unwrap(), alone, "{process:?}");
    }
    let mut study = with(Process::LimitsOnly, &cancelling);
    study.closing_dimensions.push(ClosingDimension { name: "Bore".into(), equation: equation(&[(0, 1.0)]), requirement: None });
    assert_eq!(run(&study), Err(SimulationRefusal::NoProcess { index: 0, name: "Housing".into() }));
}

/// `0.1 x + 0.2 x - 0.3 x + y` draws the parts of `y` too: on paper nothing is left of `x`.
#[test]
fn a_variable_that_cancels_on_paper_is_not_drawn() {
    let with = |process, factors: &[f64]| {
        let mut study = gap(Requirement { min: Some(29.4), max: Some(29.8) });
        study.variables[0].process = process;
        let own = factors.iter().map(|&coefficient| Term { variable: 0, coefficient });
        let terms = own.chain([Term { variable: 1, coefficient: 1.0 }]).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        simulate(&study, &Plan { trials: 2_000, ..Plan::new(7) }, NEVER)
    };
    let alone = with(Process::LimitsOnly, &[]).unwrap();
    for factors in [&[0.1, 0.2, -0.3][..], &[1.0, 0.1, -1.0, -0.1]] {
        for process in [Process::LimitsOnly, Process::default()] {
            let r = with(process, factors).unwrap();
            assert_eq!(r.assembly, alone.assembly, "{factors:?} {process:?}");
            let sigma = |r: &Simulation| r.closing_dimensions[0].values.unwrap().sigma;
            assert!((sigma(&r) - sigma(&alone)).abs() < 1e-12, "{factors:?} {process:?}");
        }
    }
    let left = with(Process::LimitsOnly, &[1.0, -0.999_999]);
    assert_eq!(left, Err(SimulationRefusal::NoProcess { index: 0, name: "Housing".into() }));
}

/// Where `x` moves another dimension it is drawn, and `0.1 x + 0.2 x - 0.3 x + y` is still `y` to the last
/// bit: both take the factors added up.
#[test]
fn a_variable_drawn_for_another_dimension_cancels_too() {
    let equation = |factors: &[f64], insert: f64| {
        let own = factors.iter().map(|&coefficient| Term { variable: 0, coefficient });
        let terms = own.chain([Term { variable: 1, coefficient: insert }]).collect();
        Equation::Linear(Linear { terms, constant: 0.0 })
    };
    let run = |factors: &[f64]| {
        let mut study = gap(Requirement { min: Some(29.4), max: Some(29.8) });
        study.closing_dimensions[0].equation = equation(factors, 1.0);
        study.closing_dimensions.push(ClosingDimension { name: "Housing less insert".into(), equation: equation(&[1.0], -1.0), requirement: None });
        simulate(&study, &Plan { trials: 2_000, ..Plan::new(7) }, NEVER).unwrap()
    };
    let alone = run(&[]);
    assert!(alone.closing_dimensions[1].values.unwrap().sigma > alone.closing_dimensions[0].values.unwrap().sigma, "the housing is drawn");
    for factors in [&[1.0, -1.0][..], &[0.1, 0.2, -0.3], &[1.0, 0.1, -1.0, -0.1], &[0.1, 1.0, -0.1, -1.0]] {
        assert_eq!(run(factors), alone, "{factors:?}");
    }
}

/// Parts made at 30 and 29.6 for nominal sizes of 0 ±0.1, which say nothing of how large they are.
fn far_from_nominal(insert: f64, width: f64, requirement: Requirement) -> Study {
    let made_at = |mean_offset| Process::Normal { mean_offset, width: NormalWidth::StdDev(width) };
    let mut study = gap(requirement);
    study.variables = vec![made("Housing", 0.0, 0.1, made_at(30.0)), made("Insert", 0.0, 0.1, made_at(insert))];
    study
}

/// 30 less 29.6 is 0.4 on paper and 1.4e-15 less in doubles, which meets a limit of 0.4. An insert larger
/// by 1e-13 does not: it is past the `9 * 2^-53 * 59.6`, 6.0e-14, that rounding may do.
#[test]
fn a_limit_is_reached_by_the_parts_as_they_are_made() {
    let at = |min, max| Requirement { min, max };
    let run = |study: &Study| simulate(study, &Plan { trials: 100, ..Plan::new(1) }, NEVER).unwrap();
    let r = run(&far_from_nominal(29.6, 0.0, at(Some(0.4), None)));
    assert!(r.closing_dimensions[0].values.unwrap().seen.max < 0.4, "the case no longer tests rounding");
    assert_eq!(r.assembly.good, 100);
    let short = run(&far_from_nominal(29.6 + 1e-13, 0.0, at(Some(0.4), None)));
    assert_eq!((short.assembly.outside, short.closing_dimensions[0].below), (100, 100));
    let long = run(&far_from_nominal(29.6 - 1e-13, 0.0, at(None, Some(0.4))));
    assert_eq!((long.assembly.outside, long.closing_dimensions[0].above), (100, 100));
}

/// Factors of 10.1 and -10 are 0.1 on paper and 3.6e-16 less in doubles, as 10.1 is rounded at its own size:
/// 30 mm come to 3 less 1.1e-14.
#[test]
fn factors_that_nearly_cancel_keep_their_rounding() {
    let mut study = far_from_nominal(29.6, 0.0, Requirement { min: Some(3.0), max: None });
    let terms = [10.1, -10.0].map(|coefficient| Term { variable: 0, coefficient }).to_vec();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    let r = simulate(&study, &Plan { trials: 100, ..Plan::new(1) }, NEVER).unwrap();
    assert!(r.closing_dimensions[0].values.unwrap().seen.max < 3.0, "the case no longer tests rounding");
    assert_eq!(r.assembly.good, 100);
}

/// Both parts take all of their spread from one cause, so the gap is 0.4 in every attempt. Some draws
/// bring both near 0, where their own size no longer says what rounding did at 30.
#[test]
fn a_small_part_keeps_the_rounding_of_what_it_is_added_up_from() {
    let mut study = far_from_nominal(29.6, 10.0, Requirement { min: Some(0.4), max: Some(0.4) });
    study.shared_effects = vec![cause(10.0, &[(0, 1.0), (1, 1.0)])];
    let r = simulate(&study, &Plan { trials: 100_000, ..Plan::new(1) }, NEVER).unwrap();
    assert_eq!(r.assembly.good, 100_000);
}

fn cause(sigma: f64, acts_on: &[(usize, f64)]) -> SharedEffect {
    let acts_on = acts_on.iter().map(|&(variable, factor)| ActsOn { variable, factor }).collect();
    SharedEffect { name: format!("Cause {sigma}"), std_dev: sigma, acts_on }
}

/// Parts of 0.02 and `b` that share a cause of `shared`; `factor` is the second one's.
fn sharing(b: f64, shared: f64, factor: f64) -> Study {
    let mut study = gap(ZERO_TO_ONE);
    for (variable, sigma) in study.variables.iter_mut().zip([0.02, b]) {
        variable.process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(sigma) };
    }
    study.shared_effects = vec![cause(shared, &[(0, 1.0), (1, factor)])];
    study
}

/// The difference of 0.02 and 0.01 with a shared 0.01 is 0.017321 wide, with opposite factors
/// `sqrt(7e-4)`, and each within five standard errors. Parts that share everything leave no spread.
#[test]
fn a_shared_effect_is_drawn_once_an_attempt() {
    let trials = 100_000;
    let sigma = |study: &Study| simulate(study, &Plan { trials, ..Plan::new(42) }, NEVER).unwrap().closing_dimensions[0].values.unwrap().sigma;
    for (shared, factor, want) in [(0.0, 1.0, 5e-4_f64.sqrt()), (0.01, 1.0, 3e-4_f64.sqrt()), (0.01, -1.0, 7e-4_f64.sqrt())] {
        let got = sigma(&sharing(0.01, shared, factor));
        assert!((got / want - 1.0).abs() < 5.0 / (2.0 * trials as f64).sqrt(), "{shared}, {factor}: {got}, not {want}");
    }
    // Every gap is the same, to the rounding of sizes near 30.
    let same = simulate(&sharing(0.02, 0.02, 1.0), &Plan { trials, ..Plan::new(42) }, NEVER).unwrap().closing_dimensions[0].values.unwrap().seen;
    assert!(same.max - same.min < 1e-13, "{same:?}");
}

/// The batch changes nothing, and neither does an effect on variables no closing dimension uses.
#[test]
fn a_shared_effect_keeps_a_run_repeatable() {
    let normal = Process::default();
    let mut study = gap(ZERO_TO_ONE);
    study.variables.push(made("Lid", 2.0, 0.1, normal));
    let plan = Plan { trials: 3_000, ..Plan::new(7) };
    let alone = simulate(&study, &plan, NEVER).unwrap();
    study.shared_effects = vec![cause(0.01, &[(2, 1.0)])];
    assert_eq!(simulate(&study, &plan, NEVER).unwrap(), alone);
    study.shared_effects.push(cause(0.05, &[(0, 1.0), (1, 1.0)]));
    let together = simulate(&study, &plan, NEVER).unwrap();
    assert_ne!(together, alone);
    for batch in [1, 999] {
        assert_eq!(simulate(&study, &Plan { batch, ..plan }, NEVER).unwrap(), together, "batches of {batch}");
    }
}

/// It changes no part, so a run has no use for it, but a wrong one is refused all the same.
#[test]
fn a_planning_factor_changes_no_run() {
    let mut study = gap(ZERO_TO_ONE);
    let plan = Plan { trials: 1_000, ..Plan::new(1) };
    let plain = simulate(&study, &plan, NEVER).unwrap();
    study.planning_factor = Some(1.5);
    assert_eq!(simulate(&study, &plan, NEVER).unwrap(), plain);
    study.planning_factor = Some(0.5);
    assert_eq!(simulate(&study, &plan, NEVER).unwrap_err().to_string(), "`planning_factor` must be from 1 to 10");
}

/// Drawing at the middle of a drift would hide it.
#[test]
fn a_drifting_mean_is_not_simulated() {
    let mut study = gap(ZERO_TO_ONE);
    study.variables[1].drift = Drift::Limit(0.1);
    let said = simulate(&study, &Plan::new(1), NEVER).unwrap_err().to_string();
    assert!(said.starts_with("row 2 `Insert`: nobody knows how often its mean is where in its drift"), "{said}");
}

/// `x - x + y` never draws `x`, nor does `0.1 x + 0.2 x - 0.3 x + y`, so its drift is in nobody's way.
#[test]
fn a_drift_that_cancels_is_simulated() {
    let with = |drift, factors: &[f64]| {
        let mut study = gap(Requirement { min: Some(29.4), max: Some(29.8) });
        study.variables[0].drift = drift;
        let own = factors.iter().map(|&coefficient| Term { variable: 0, coefficient });
        let terms = own.chain([Term { variable: 1, coefficient: 1.0 }]).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        simulate(&study, &Plan { trials: 2_000, ..Plan::new(7) }, NEVER)
    };
    for factors in [&[1.0, -1.0][..], &[0.1, 0.2, -0.3]] {
        assert_eq!(with(Drift::Limit(0.1), factors).unwrap(), with(Drift::None, factors).unwrap(), "{factors:?}");
    }
}

/// An effect draws by its name: its place changes nothing, and a variable of the same name has
/// other values. Were both the same, the effect and the housing's own part would add up straight.
#[test]
fn a_shared_effect_draws_by_its_name() {
    let run = |study: &Study| simulate(study, &Plan { trials: 2_000, ..Plan::new(3) }, NEVER);
    let mut study = sharing(0.01, 0.005, 1.0);
    study.shared_effects.push(cause(0.004, &[(0, 1.0)]));
    let r = run(&study).unwrap();
    study.shared_effects.reverse();
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(close(run(&study).unwrap().closing_dimensions[0].values.unwrap().sigma, r.closing_dimensions[0].values.unwrap().sigma));
    study.shared_effects[0].name = "Housing".into();
    assert_ne!(study.shared_effects[0].draw_number(), draw_number(&study.variables[0].name));
    study.variables[0].draw_number = Some(study.shared_effects[0].draw_number());
    assert_eq!(
        run(&study).unwrap_err().to_string(),
        "shared effect `Housing`: draws the same random values as row 1 `Housing`: give it another `name`"
    );
}

/// The case of `factors_scale_and_turn_an_effect`, 0.008225 of variance, within five standard errors.
#[test]
fn a_drawn_effect_moves_each_part_by_its_factor() {
    let trials = 100_000;
    let mut study = gap(ZERO_TO_ONE);
    study.variables =
        vec![made("A", 30.0, 0.15, Process::default()), made("B", 20.0, 0.12, Process::default()), made("C", 10.0, 0.09, Process::default())];
    let terms = [2.0, 1.0, -1.5].iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    study.shared_effects = vec![cause(0.02, &[(0, 1.5), (1, -2.0), (2, 0.5)])];
    let sigma = simulate(&study, &Plan { trials, ..Plan::new(42) }, NEVER).unwrap().closing_dimensions[0].values.unwrap().sigma;
    assert!((sigma / 0.008_225_f64.sqrt() - 1.0).abs() < 5.0 / (2.0 * trials as f64).sqrt(), "{sigma}");
}

/// Sizes of 29.7 to 30.3 that share all of their spread are the same in every attempt.
#[test]
fn parts_that_share_all_never_differ() {
    let mut study = gap(Requirement { min: Some(0.0), max: None });
    let limits = Limits { lower: 29.7 - 30.0, upper: 30.3 - 30.0 };
    study.variables = vec![Variable::new("A", 30.0, limits), Variable::new("B", 30.0, limits)];
    study.shared_effects = vec![cause(0.1, &[(0, 1.0), (1, 1.0)])];
    assert_eq!(simulate(&study, &Plan::new(1), NEVER).unwrap().assembly.good, 10_000);
}

#[test]
fn resume_keeps_the_same_parts_and_quantiles_across_changing_batches() {
    let study = gap(ZERO_TO_ONE);
    let plan = Plan { trials: 10_003, ..Plan::new(42) };
    let whole = simulate(&study, &plan, NEVER).unwrap();
    let mut run = Run::new(&study, &plan).unwrap();
    assert_eq!(run.progress(), Progress::default());
    for batch in [1, 23, 1024, 117].into_iter().cycle().take(100) {
        let before = run.progress().assembly.trials();
        if run.advance(batch, NEVER).unwrap() {
            break;
        }
        let completed = run.progress().assembly.trials();
        assert_eq!(completed, (before + batch as u64).min(plan.trials));
    }
    let resumed = run.finish().unwrap();
    assert_eq!(whole, resumed);
    assert_eq!(resumed.convergence.len(), 16);
    for (i, counts) in resumed.convergence.iter().enumerate() {
        let trials = ((i as u64 + 1) * plan.trials.div_ceil(16)).min(plan.trials);
        assert_eq!(counts.trials(), trials);
        assert_eq!(*counts, simulate(&study, &Plan { trials, ..plan }, NEVER).unwrap().assembly);
    }
    let values = resumed.closing_dimensions[0].values.unwrap();
    // Independent normal inputs have mean difference 0.4 and sigma hypot(0.3, 0.4) / 3.
    let error = (1.0 / 6.0) / (plan.trials as f64).sqrt();
    assert!((values.mean - 0.4).abs() < 5.0 * error);
    assert!((values.sigma - 1.0 / 6.0).abs() < 5.0 * error);
    assert!((values.quantiles[2] - 0.4).abs() < 7.0 * error);
}

#[test]
fn neither_an_incomplete_nor_a_cancelled_reduction_can_finish() {
    let study = gap(ZERO_TO_ONE);
    let plan = Plan { trials: 3, ..Plan::new(42) };
    let mut run = Run::new(&study, &plan).unwrap();
    assert!(!run.advance(1, NEVER).unwrap());
    assert!(run.finish().is_none());
    let mut run = Run::new(&study, &plan).unwrap();
    assert!(!run.advance(3, NEVER).unwrap());
    assert_eq!(run.progress().assembly.trials(), 3);
    assert_eq!(run.advance(1, &|| true), Err(SimulationRefusal::Cancelled));
    assert_eq!(run.advance(1, NEVER), Err(SimulationRefusal::Cancelled));
    assert!(run.finish().is_none());
}

#[test]
fn a_non_finite_equation_result_is_unsolved_even_with_finite_inputs() {
    let mut study = gap(ZERO_TO_ONE);
    // A deliberately extreme process tests numerical failure through the actual linear equation.
    study.variables[0].process = Process::Normal { mean_offset: 1e305, width: NormalWidth::StdDev(0.0) };
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms: vec![Term { variable: 0, coefficient: 10_000.0 }], constant: 0.0 });
    let r = simulate(&study, &Plan { trials: 13, ..Plan::new(42) }, NEVER).unwrap();
    let unknown = TrialCounts { unsolved: 13, ..TrialCounts::default() };
    assert_eq!(r.assembly, unknown);
    assert_eq!(r.closing_dimensions[0].counts, unknown);
    assert!(r.closing_dimensions[0].values.is_none());
    assert_eq!(r.assembly.good_share_of_solved(), None);
    assert_eq!(r.assembly.good_share(), Some(RateRange { min: 0.0, max: 1.0 }));
    assert_eq!(r.assembly.failure_limits(0.95).unwrap().rate, RateRange { min: 0.0, max: 1.0 });
}
