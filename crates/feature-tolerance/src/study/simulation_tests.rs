use super::super::{ClosingDimension, Equation, Limits, Linear, NormalWidth, Process, Shape, Term, Variable};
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

fn mixed_run(plan: &Plan) -> Simulation {
    let attempt = std::cell::Cell::new(0);
    run(plan, &[], Vec::new(), 1, NEVER, &|_, attempts| {
        attempts[0] = mixed(attempt.replace(attempt.get() + 1));
    })
    .unwrap()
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
        let r = run(&Plan { trials: 1, ..Plan::new(1) }, &[], Vec::new(), 2, NEVER, &|_, out| out.copy_from_slice(&attempts)).unwrap();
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
