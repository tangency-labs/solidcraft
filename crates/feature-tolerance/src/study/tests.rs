use super::*;

fn study(variables: Vec<Variable>, coefficients: &[f64], requirement: Option<Requirement>) -> Study {
    let terms = coefficients.iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    Study {
        variables,
        closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation: Equation::Linear(Linear { terms }), requirement }],
        ..Study::default()
    }
}

fn housing_and_insert(housing: f64, insert: f64) -> Vec<Variable> {
    vec![Variable::new("Housing", 30.0, Limits::symmetric(housing)), Variable::new("Insert", 29.6, Limits::symmetric(insert))]
}

fn only(study: &Study) -> ClosingResult {
    let mut results = evaluate(study).unwrap();
    assert_eq!(results.len(), 1);
    results.remove(0)
}

/// The tracker's example (#36586): 30 ±0.3 less 29.6 ±0.4 is 0.4, from 29.7 - 30 = -0.3 to
/// 30.3 - 29.2 = 1.1.
#[test]
fn both_violated_limits_name_their_inputs() {
    let r = only(&study(housing_and_insert(0.3, 0.4), &[1.0, -1.0], Some(Requirement { min: Some(0.0), max: Some(1.0) })));
    assert!((r.closing.nominal - 0.4).abs() < 1e-12);
    assert!((r.closing.range.min + 0.3).abs() < 1e-12);
    assert!((r.closing.range.max - 1.1).abs() < 1e-12);
    let [lower, upper] = r.violations.as_slice() else { panic!("{:?}", r.violations) };
    assert_eq!((lower.limit, upper.limit), (Limit::Lower, Limit::Upper));
    assert!((lower.by - 0.3).abs() < 1e-12 && (upper.by - 0.1).abs() < 1e-12);
    assert!(!lower.nominal_outside && !upper.nominal_outside);
    // The insert moves the gap by 0.4, the housing by 0.3: too small at a large insert in a small housing.
    let named = |v: &Violation| v.causes.iter().map(|c| (c.variable, c.at, c.shift)).collect::<Vec<_>>();
    assert_eq!(named(lower), [(1, Limit::Upper, -0.4), (0, Limit::Lower, -0.3)]);
    assert_eq!(named(upper), [(1, Limit::Lower, 0.4), (0, Limit::Upper, 0.3)]);
}

/// 30 ±0.2 less 29.6 ±0.2 is 0 to 0.8: it reaches both limits and passes neither. In doubles both
/// ends miss by some 1e-15. One hundredth less and both are violated.
#[test]
fn reaching_a_limit_meets_it() {
    let at = |min: f64, max: f64| only(&study(housing_and_insert(0.2, 0.2), &[1.0, -1.0], Some(Requirement { min: Some(min), max: Some(max) })));
    let r = at(0.0, 0.8);
    assert!(r.closing.range.min != 0.0, "the case no longer tests rounding");
    assert_eq!(r.violations, []);
    assert_eq!(at(0.01, 0.79).violations.len(), 2);
    assert_eq!(at(1e-9, 0.8).violations.len(), 1);
}

/// A shaft whose limits are both below nominal moves the gap's maximum only, and a variable that
/// does not move the gap towards a limit is not blamed for it.
#[test]
fn a_variable_is_blamed_only_where_it_pushes() {
    let variables =
        vec![Variable::new("Bore", 20.0, Limits { lower: 0.0, upper: 0.02 }), Variable::new("Shaft", 20.0, Limits { lower: -0.05, upper: -0.02 })];
    let r = only(&study(variables, &[1.0, -1.0], Some(Requirement { min: Some(0.03), max: Some(0.06) })));
    // Gap 0.02 to 0.07.
    assert_eq!(r.violations.len(), 2);
    assert!(r.violations[0].nominal_outside);
    assert_eq!(r.violations[0].causes, [], "nothing pushes the gap below its nominal 0");
    assert_eq!(r.violations[1].causes.iter().map(|c| c.variable).collect::<Vec<_>>(), [1, 0]);
}

#[test]
fn a_requirement_may_leave_one_side_open() {
    let with = |requirement| only(&study(housing_and_insert(0.3, 0.4), &[1.0, -1.0], requirement)).violations;
    assert_eq!(with(None), []);
    let only_min = with(Some(Requirement { min: Some(0.0), max: None }));
    assert_eq!(only_min.iter().map(|v| v.limit).collect::<Vec<_>>(), [Limit::Lower]);
    let only_max = with(Some(Requirement { min: None, max: Some(1.0) }));
    assert_eq!(only_max.iter().map(|v| v.limit).collect::<Vec<_>>(), [Limit::Upper]);
}

#[test]
fn a_refusal_names_the_row() {
    let variables = || housing_and_insert(0.3, 0.4);
    let said = |s: &Study| evaluate(s).unwrap_err().to_string();
    let mut s = study(variables(), &[1.0, -1.0], None);
    s.variables[1].name = "Housing".into();
    assert_eq!(said(&s), "variables[1] (`Housing`): variables[0] has the same name");
    s.variables[1].name = " ".into();
    assert_eq!(said(&s), "variables[1]: `name` must not be empty");
    s.variables[1] = Variable::new("Insert", f64::NAN, Limits::default());
    assert_eq!(said(&s), "variables[1] (`Insert`): `nominal` must be finite");
    s.variables[1] = Variable::new("Insert", 1.0, Limits { lower: 0.2, upper: 0.1 });
    assert_eq!(said(&s), "variables[1] (`Insert`): the lower limit (0.2) must be <= the upper limit (0.1)");
    s.variables[1] = Variable::new("Insert", 1.0, Limits { lower: 0.0, upper: f64::INFINITY });
    assert_eq!(said(&s), "variables[1] (`Insert`): the limits must be finite");
    s.variables[1] = Variable::new("ä".repeat(MAX_NAME + 1), 1.0, Limits::default());
    assert!(said(&s).ends_with("…`): `name` must have at most 200 characters"));

    assert_eq!(said(&study(variables(), &[], None)), "closing_dimensions[0] (`Gap`): `terms` must contain at least 1 term");
    assert_eq!(said(&study(variables(), &[1.0, 0.0], None)), "closing_dimensions[0] (`Gap`): terms[1]: `coefficient` must be finite and non-zero");
    assert_eq!(said(&study(variables(), &[1.0, 1.0, 1.0], None)), "closing_dimensions[0] (`Gap`): terms[2]: the study has no such variable");
    assert_eq!(said(&study(variables(), &[1e308, 1e308], None)), "closing_dimensions[0] (`Gap`): the values overflowed finite double precision");
    let crossed = Requirement { min: Some(1.0), max: Some(0.5) };
    assert_eq!(said(&study(variables(), &[1.0], Some(crossed))), "closing_dimensions[0] (`Gap`): `requirement`: `min` (1) must be <= `max` (0.5)");
    assert_eq!(
        said(&study(variables(), &[1.0], Some(Requirement::default()))),
        "closing_dimensions[0] (`Gap`): `requirement`: give `min`, `max` or both"
    );

    let mut twice = study(variables(), &[1.0], None);
    twice.closing_dimensions.push(twice.closing_dimensions[0].clone());
    assert_eq!(said(&twice), "closing_dimensions[1] (`Gap`): closing_dimensions[0] has the same name");
    assert_eq!(said(&Study::default()), "`variables` must contain at least 1 variable");
}

fn normal() -> Process {
    Process::Normal { mean: None, spread: NormalSpread::default() }
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-9, "{got} is not {want}");
}

/// The tracker's example (#36588): ±0.3 and ±0.4 at three sigma are 0.1 and 0.1333, together
/// 0.166667, so 0.4 ±0.5. Shares 0.01 and 0.017778 of 0.027778. The worst case stays as it was.
#[test]
fn normal_processes_add_their_variances() {
    let mut variables = housing_and_insert(0.3, 0.4);
    let requirement = Some(Requirement { min: Some(0.0), max: Some(1.0) });
    let plain = only(&study(variables.clone(), &[1.0, -1.0], requirement));
    assert_eq!(plain.spread, None);
    variables.iter_mut().for_each(|v| v.process = normal());
    let r = only(&study(variables, &[1.0, -1.0], requirement));
    assert_eq!((r.closing, r.violations), (plain.closing, plain.violations));
    let spread = r.spread.unwrap();
    near(spread.sigma, 1.0 / 6.0);
    near(spread.range.min, -0.1);
    near(spread.range.max, 0.9);
    assert_eq!(spread.shares.iter().map(|s| s.variable).collect::<Vec<_>>(), [0, 1]);
    near(spread.shares[0].share, 0.36);
    near(spread.shares[1].share, 0.64);
    assert!(spread.all_normal && spread.limits_only.is_empty());
    let failures = spread.failures.unwrap();
    // 2.4 and 3.6 standard deviations away.
    assert_eq!((failures.below * 1e6).round(), 8198.0);
    assert_eq!((failures.above * 1e6).round(), 159.0);
    near(failures.outside, failures.below + failures.above);
}

/// A process off centre and wider than its limits is used as measured; its limits stay the limits.
#[test]
fn a_process_is_not_its_limits() {
    let mut variables = housing_and_insert(0.3, 0.4);
    variables[0].process = Process::Normal { mean: Some(30.5), spread: NormalSpread::Sigma(0.2) };
    let r = only(&study(variables, &[1.0, -1.0], None));
    near(r.closing.range.max, 1.1);
    let spread = r.spread.unwrap();
    // The insert has only limits: 30.5 - 29.6 = 0.9, moved by 0.4 to either side.
    near(spread.mean.min, 0.5);
    near(spread.mean.max, 1.3);
    near(spread.sigma, 0.2);
    near(spread.range.min, -0.1);
    near(spread.range.max, 1.9);
    assert_eq!((spread.limits_only, spread.failures), (vec![1], None));
}

/// Sorted to 29.9..30.2: mean 30.05, half width 0.15. The gap's range cannot leave the ends, which
/// three standard deviations of one uniform value would.
#[test]
fn a_bounded_process_never_leaves_its_ends() {
    let mut variables = housing_and_insert(0.3, 0.0);
    variables[0].process = Process::Bounded { shape: Shape::Uniform, min: Some(29.9), max: Some(30.2) };
    variables[1].process = Process::Bounded { shape: Shape::Triangular, min: None, max: None };
    let at_ends = Some(Requirement { min: Some(0.3), max: Some(0.6) });
    let spread = only(&study(variables, &[1.0, -1.0], at_ends)).spread.unwrap();
    near(spread.mean.min, 0.45);
    near(spread.sigma, 0.15 / 3.0_f64.sqrt());
    near(spread.range.min, 0.3);
    near(spread.range.max, 0.6);
    assert!(!spread.all_normal);
    assert_eq!(spread.failures.unwrap().outside, 0.0);
}

#[test]
fn a_refused_process_names_its_row() {
    let said = |process| {
        let mut variables = housing_and_insert(0.3, 0.4);
        variables[1].process = process;
        let text = evaluate(&study(variables, &[1.0, -1.0], None)).unwrap_err().to_string();
        text.strip_prefix("variables[1] (`Insert`): `process`: ").unwrap().to_string()
    };
    let with = |mean, spread| said(Process::Normal { mean, spread });
    assert_eq!(with(Some(f64::NAN), NormalSpread::default()), "`mean` must be finite");
    for sigma in [-0.1, f64::NAN, f64::INFINITY] {
        assert_eq!(with(None, NormalSpread::Sigma(sigma)), "`sigma` must be finite and >= 0");
    }
    for level in [0.0, -1.0, 12.1, f64::NAN] {
        assert_eq!(with(None, NormalSpread::Level(level)), "`sigma_level` must be above 0 and at most 12");
    }
    let bounded = |min, max| said(Process::Bounded { shape: Shape::Uniform, min, max });
    assert_eq!(bounded(Some(2.0), Some(1.0)), "`min` (2) must be <= `max` (1)");
    assert_eq!(bounded(Some(f64::NEG_INFINITY), None), "`min` and `max` must be finite");
    assert_eq!(bounded(Some(-1.7e308), Some(1.7e308)), "the values overflowed finite double precision");
}
