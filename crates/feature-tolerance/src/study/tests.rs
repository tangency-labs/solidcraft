use super::*;

fn study(variables: Vec<Variable>, coefficients: &[f64], requirement: Option<Requirement>) -> Study {
    let terms = coefficients.iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    Study {
        variables,
        closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation: Equation::Linear(Linear { terms, constant: 0.0 }), requirement }],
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
    assert_eq!(said(&s), "row 2 `Housing`: row 1 has the same name");
    s.variables[1].name = " ".into();
    assert_eq!(said(&s), "row 2: `name` must not be empty");
    s.variables[1] = Variable::new("Insert", f64::NAN, Limits::default());
    assert_eq!(said(&s), "row 2 `Insert`: `nominal` must be finite");
    s.variables[1] = Variable::new("Insert", 1.0, Limits { lower: 0.2, upper: 0.1 });
    assert_eq!(said(&s), "row 2 `Insert`: the lower limit (0.2) must be <= the upper limit (0.1)");
    s.variables[1] = Variable::new("Insert", 1.0, Limits { lower: 0.0, upper: f64::INFINITY });
    assert_eq!(said(&s), "row 2 `Insert`: the limits must be finite");
    s.variables[1] = Variable::new("ä".repeat(MAX_NAME + 1), 1.0, Limits::default());
    assert!(said(&s).ends_with("…`: `name` must have at most 200 characters"));

    assert_eq!(said(&study(variables(), &[], None)), "measure `Gap`: the equation must have at least 1 row");
    assert_eq!(said(&study(variables(), &[1.0, 0.0], None)), "measure `Gap`: row 2: the factor must be finite and non-zero");
    assert_eq!(said(&study(variables(), &[1.0, 1.0, 1.0], None)), "measure `Gap`: row 3: the variable is not defined in this study");
    assert_eq!(said(&study(variables(), &[1e308, 1e308], None)), "measure `Gap`: the values overflowed finite double precision");
    let crossed = Requirement { min: Some(1.0), max: Some(0.5) };
    assert_eq!(
        said(&study(variables(), &[1.0], Some(crossed))),
        "measure `Gap`: `requirement`: the lower limit (1) must be <= the upper limit (0.5)"
    );
    assert_eq!(
        said(&study(variables(), &[1.0], Some(Requirement::default()))),
        "measure `Gap`: `requirement`: give a lower limit, an upper limit or both"
    );

    let mut twice = study(variables(), &[1.0], None);
    twice.closing_dimensions.push(twice.closing_dimensions[0].clone());
    assert_eq!(said(&twice), "measure `Gap`: measure 1 has the same name");
    assert_eq!(said(&Study::default()), "`variables` must contain at least 1 variable");
}

/// Finite numbers can be further apart than a double holds.
#[test]
fn a_distance_past_the_largest_double_is_refused() {
    let said = |v: Variable, r: Requirement| evaluate(&study(vec![v], &[0.5], Some(r))).unwrap_err().to_string();
    let below = Requirement { min: None, max: Some(-1.5e308) };
    let far = Variable::new("Far", 1.5e308, Limits::default());
    assert_eq!(said(far, below), "measure `Gap`: the values overflowed finite double precision");
    let wide = Variable::new("Wide", 1.5e308, Limits::symmetric(1e308));
    assert_eq!(said(wide, below), "row 1 `Wide`: the sizes at the limits overflowed finite double precision");
}

/// Margins of the tracker's example against 0 to 1: -0.3 and -0.1. A limit reached has none left,
/// a limit left open is not checked.
#[test]
fn checks_give_signed_margins() {
    let at = |tolerance: f64, requirement: Requirement| {
        let variables = vec![Variable::new("Housing", 30.0, Limits::symmetric(0.3)), Variable::new("Insert", 29.6, Limits::symmetric(tolerance))];
        requirement.checks(&only(&study(variables, &[1.0, -1.0], None)).closing)
    };
    let both = Requirement { min: Some(0.0), max: Some(1.0) };
    let [lower, upper] = at(0.4, both)[..] else { panic!() };
    assert_eq!((lower.status, upper.status), (Status::Violated, Status::Violated));
    assert!((lower.margin + 0.3).abs() < 1e-12 && (upper.margin + 0.1).abs() < 1e-12);
    // ±0.1 on the insert: 0 to 0.8.
    let [lower, upper] = at(0.1, both)[..] else { panic!() };
    assert_eq!((lower.status, lower.margin, upper.status), (Status::AtLimit, 0.0, Status::Met));
    assert!((upper.margin - 0.2).abs() < 1e-12);
    assert_eq!(at(0.4, Requirement { min: None, max: Some(2.0) }).len(), 1);
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-9, "{got} is not {want}");
}

fn cp(mean_offset: f64, cp: f64) -> Process {
    Process::Normal { mean_offset, width: NormalWidth::Cp(cp) }
}

/// The tracker's example (#36588): ±0.3 and ±0.4 at three sigma are 0.1 and 0.1333, together
/// 0.166667, so 0.4 ±0.5. Shares 0.01 and 0.017778 of 0.027778. A Cp of 1 says the same as the
/// default, and no process changes the worst case.
#[test]
fn normal_processes_add_their_variances() {
    let requirement = Some(Requirement { min: Some(0.0), max: Some(1.0) });
    let with = |process: Process| {
        let mut variables = housing_and_insert(0.3, 0.4);
        variables.iter_mut().for_each(|v| v.process = process);
        only(&study(variables, &[1.0, -1.0], requirement))
    };
    let known = with(Process::LimitsOnly);
    assert_eq!(known.spread, None);
    for r in [with(Process::default()), with(cp(0.0, 1.0))] {
        assert_eq!((&r.closing, &r.violations), (&known.closing, &known.violations));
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
}

/// The issue's numbers: [9.7, 10.3] at Cp 1 gives 0.1; uniform [-1, 1] has variance 1/3 and the
/// triangle 1/6. A normal process states what falls outside its limits: 1,350 ppm on each side at
/// Cp 1, and 0.1 off centre two and four sigma.
#[test]
fn a_process_in_numbers() {
    let made = |process| {
        let mut variable = Variable::new("Pin", 10.0, Limits::symmetric(0.3));
        variable.process = process;
        variable.spread().unwrap().unwrap()
    };
    let centred = made(cp(0.0, 1.0));
    near(centred.sigma, 0.1);
    let (below, above) = centred.outside_limits.unwrap();
    assert_eq!(((below * 1e6).round(), (above * 1e6).round()), (1350.0, 1350.0));
    let off = made(cp(0.1, 1.0));
    near(off.mean, 10.1);
    let (below, above) = off.outside_limits.unwrap();
    assert_eq!(((below * 1e6).round(), (above * 1e6).round()), (32.0, 22750.0));
    assert!(!off.from_limits && made(Process::default()).from_limits);
    for (shape, variance) in [(BoundedShape::Uniform, 1.0 / 3.0), (BoundedShape::Triangular, 1.0 / 6.0)] {
        let r = made(Process::Bounded { shape, lower: -1.0, upper: 1.0 });
        near(r.sigma * r.sigma, variance);
        near(r.mean, 0.0);
        assert_eq!(r.outside_limits, None);
    }
    near(made(Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 }).sigma, 0.3 / 3.0_f64.sqrt());
    // The default never refuses a size the worst case takes.
    assert_eq!(Variable::new("Orbit", 1e308, Limits::symmetric(0.3)).spread().unwrap().unwrap().mean, 1e308);
    // A point on its limit keeps it: 10 + 0.3 rounds.
    let point = made(Process::Normal { mean_offset: 0.3, width: NormalWidth::StdDev(0.0) });
    assert_eq!(point.outside_limits, Some((0.0, 0.0)));
}

/// A process off centre and wider than its limits is used as measured; its limits stay the limits.
/// A variable known only by its limits counts in full, as in the worst case.
#[test]
fn a_process_is_not_its_limits() {
    let mut variables = housing_and_insert(0.3, 0.4);
    variables[0].process = Process::Normal { mean_offset: 0.5, width: NormalWidth::StdDev(0.2) };
    variables[1].process = Process::LimitsOnly;
    let r = only(&study(variables, &[1.0, -1.0], None));
    near(r.closing.range.max, 1.1);
    let spread = r.spread.unwrap();
    // 30.5 - 29.6 = 0.9, moved by 0.4 to either side.
    near(spread.mean.min, 0.5);
    near(spread.mean.max, 1.3);
    near(spread.sigma, 0.2);
    near(spread.range.min, -0.1);
    near(spread.range.max, 1.9);
    assert_eq!((spread.limits_only, spread.failures), (vec![1], None));
}

/// The housing 0.1 around 30, the insert anywhere in 29.6 ±0.4: the gap's mean is 0 or 0.8 at worst.
/// Against 0 to 0.8 half of the gaps are outside at either, and never all of them.
#[test]
fn limits_only_is_at_one_end_at_a_time() {
    let mut variables = housing_and_insert(0.3, 0.4);
    variables[0].process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(0.1) };
    variables[1].process = Process::LimitsOnly;
    let requirement = Some(Requirement { min: Some(0.0), max: Some(0.8) });
    let spread = only(&study(variables, &[1.0, -1.0], requirement)).spread.unwrap();
    let failures = spread.failures.unwrap();
    near(failures.below, 0.5);
    near(failures.above, 0.5);
    near(failures.outside, 0.5);
    assert!(!spread.all_normal, "an upper bound, not an exact rate");
}

#[test]
fn one_measured_population_with_cancelled_or_fixed_terms() {
    let mut d = Variable::new("Measured", 10.0, Limits::symmetric(1.0));
    d.distribution = Some(cad_geom::production::Distribution::empirical(vec![9.0, 10.0, 11.0]).unwrap());
    let mut y = Variable::new("Reference", 1.0, Limits::default());
    let rates = |reference: &Variable, factors: &[f64], max| {
        let mut s = study(vec![d.clone(), reference.clone()], &[], Some(Requirement { min: None, max: Some(max) }));
        let terms = std::iter::once(Term { variable: 0, coefficient: 1.0 })
            .chain(factors.iter().map(|&coefficient| Term { variable: 1, coefficient }))
            .collect();
        s.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        only(&s).spread.unwrap().failures.unwrap().above
    };
    assert_eq!(rates(&y, &[1.0], 11.5), 1.0 / 3.0);
    y.limits = Limits::symmetric(1.0);
    y.process = Process::LimitsOnly;
    assert_eq!(rates(&y, &[1.0, -1.0], 10.5), 1.0 / 3.0);
    assert!(rates(&y, &[1.0], 11.5) > 0.5);
    // The reference is always 1.25. Subtracting it twice gives 6.5, 7.5, 8.5.
    y.process = Process::Normal { mean_offset: 0.25, width: NormalWidth::StdDev(0.0) };
    assert_eq!(rates(&y, &[-2.0], 7.5), 1.0 / 3.0);
    y.drift = Drift::Limit(0.25);
    assert!(rates(&y, &[-2.0], 7.5) > 0.5);
}

/// `x - x + y` is `y`, whatever is known of `x`: it stays among the influences and moves nothing.
#[test]
fn a_variable_that_cancels_changes_no_prediction() {
    let with = |process: Process, terms: &[(usize, f64)], requirement| {
        let mut variables = housing_and_insert(0.3, 0.4);
        variables[0].process = process;
        let mut study = study(variables, &[1.0], requirement);
        let terms = terms.iter().map(|&(variable, coefficient)| Term { variable, coefficient }).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        only(&study)
    };
    let cancelling = [(0, 1.0), (0, -1.0), (1, 1.0)];
    let r = with(Process::LimitsOnly, &cancelling, None);
    let moves: Vec<_> = r.closing.influences.iter().map(|i| (i.variable, i.sensitivity, i.to_min, i.to_max)).collect();
    assert_eq!(moves, [(0, 0.0, 0.0, 0.0), (1, 1.0, -0.4, 0.4)]);
    let alone = with(Process::LimitsOnly, &[(1, 1.0)], None).spread.unwrap();
    assert!(alone.all_normal);
    assert_eq!(r.spread, Some(alone.clone()));
    // The insert's limits are three standard deviations away: 1,350 ppm on each side.
    let at_limits = Some(Requirement { min: Some(29.2), max: Some(30.0) });
    let failures = with(Process::LimitsOnly, &cancelling, at_limits).spread.unwrap().failures.unwrap();
    assert_eq!([failures.below, failures.above, failures.outside].map(|rate| (rate * 1e6).round()), [1350.0, 1350.0, 2700.0]);

    // With a process it has a share of 0, and its shape makes no rate an estimate.
    let uniform = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
    let spread = with(uniform, &cancelling, None).spread.unwrap();
    assert_eq!(spread.shares.iter().map(|s| (s.variable, s.share)).collect::<Vec<_>>(), [(0, 0.0), (1, 1.0)]);
    assert_eq!(ClosingSpread { shares: alone.shares.clone(), ..spread }, alone);
    assert_eq!(with(Process::LimitsOnly, &cancelling[..2], None).spread, None);
}

/// `0.1 x + 0.2 x - 0.3 x + y` is `y` on paper, though doubles leave 5.6e-17 of `x`. For `y` evenly spread
/// over 29.6 ±0.4 that is 29.2 to 30 and nothing outside, whatever is known of `x`.
#[test]
fn factors_that_cancel_on_paper_change_no_prediction() {
    let with = |x: Process, y: Process, factors: &[f64]| {
        let mut variables = housing_and_insert(0.3, 0.4);
        variables[0].process = x;
        variables[1].process = y;
        let mut study = study(variables, &[1.0], Some(Requirement { min: Some(29.2), max: Some(30.0) }));
        let own = factors.iter().map(|&coefficient| Term { variable: 0, coefficient });
        let terms = own.chain([Term { variable: 1, coefficient: 1.0 }]).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        only(&study)
    };
    let (normal, uniform) = (Process::default(), Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 });
    for factors in [&[0.1, 0.2, -0.3][..], &[1.0, 0.1, -1.0, -0.1], &[0.1, 1.0, -0.1, -1.0]] {
        for x in [normal, uniform, Process::LimitsOnly] {
            let r = with(x, uniform, factors);
            assert_eq!((r.closing.influences[0].sensitivity, r.closing.influences[0].to_max), (0.0, 0.0));
            let spread = r.spread.unwrap();
            near(spread.range.min, 29.2);
            near(spread.range.max, 30.0);
            assert_eq!((spread.failures.unwrap().outside, spread.limits_only), (0.0, vec![]), "{factors:?} {x:?}");
            // Beside a normal `y`, `x` makes no rate an estimate or an upper bound.
            assert!(with(x, normal, factors).spread.unwrap().all_normal, "{factors:?} {x:?}");
        }
    }
    // A millionth of `x` is no rounding: it moves the sum by 3e-7 to each side.
    let r = with(Process::LimitsOnly, uniform, &[1.0, -0.999_999]);
    let spread = r.spread.unwrap();
    assert_eq!(spread.limits_only, [0]);
    near(spread.mean.max - spread.mean.min, 6e-7);
}

/// Parts of exactly 1.75e308 for a nominal size of -1e307 are further from it than a double holds. In
/// `x - x + y` that changes nothing but the row of `x`; where `x` counts, there is no number to give.
#[test]
fn a_variable_that_cancels_may_be_made_anywhere() {
    let with = |terms: &[(usize, f64)]| {
        let mut variables = housing_and_insert(0.3, 0.4);
        variables[0].nominal = -1e307;
        variables[0].process = Process::Bounded { shape: BoundedShape::Uniform, lower: 1.75e308, upper: 1.75e308 };
        let mut study = study(variables, &[1.0], None);
        let terms = terms.iter().map(|&(variable, coefficient)| Term { variable, coefficient }).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        evaluate(&study).map(|mut results| results.remove(0).spread.unwrap())
    };
    let (cancelling, alone) = (with(&[(0, 1.0), (0, -1.0), (1, 1.0)]).unwrap(), with(&[(1, 1.0)]).unwrap());
    assert_eq!(cancelling.shares.iter().map(|s| (s.variable, s.share)).collect::<Vec<_>>(), [(0, 0.0), (1, 1.0)]);
    assert_eq!(ClosingSpread { shares: alone.shares.clone(), ..cancelling }, alone);
    let why = ClosingRefusal::Overflow;
    assert_eq!(with(&[(0, 1.0), (1, 1.0)]), Err(StudyRefusal::Closing { index: 0, name: "Gap".into(), why }));
}

/// What never varies takes no ends away: with a normal `x`, `x - x + y` reaches no further than the
/// bounded `y`, and a part of exactly 30.1 less `y` is 0.1 to 0.9.
#[test]
fn a_part_that_never_varies_leaves_the_ends_of_the_others() {
    let with = |process: Process, terms: &[(usize, f64)], [min, max]: [f64; 2]| {
        let mut variables = housing_and_insert(0.3, 0.4);
        variables[0].process = process;
        variables[1].process = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
        let mut study = study(variables, &[1.0], Some(Requirement { min: Some(min), max: Some(max) }));
        let terms = terms.iter().map(|&(variable, coefficient)| Term { variable, coefficient }).collect();
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
        only(&study).spread.unwrap()
    };
    let alone = with(Process::default(), &[(1, 1.0)], [29.2, 30.0]);
    near(alone.range.min, 29.2);
    near(alone.range.max, 30.0);
    assert_eq!(alone.failures.unwrap().outside, 0.0);
    let cancelling = with(Process::default(), &[(0, 1.0), (0, -1.0), (1, 1.0)], [29.2, 30.0]);
    assert_eq!((cancelling.mean, cancelling.sigma), (alone.mean, alone.sigma));
    assert_eq!((cancelling.range, cancelling.failures), (alone.range, alone.failures));

    let fixed = Process::Normal { mean_offset: 0.1, width: NormalWidth::StdDev(0.0) };
    let gap = with(fixed, &[(0, 1.0), (1, -1.0)], [0.1, 0.9]);
    near(gap.range.min, 0.1);
    near(gap.range.max, 0.9);
    assert_eq!(gap.failures.unwrap().outside, 0.0);
}

/// Sorted to 29.9..30.2: mean 30.05, half width 0.15. The gap's range cannot leave the ends, which
/// three standard deviations of one uniform value would.
#[test]
fn a_bounded_process_never_leaves_its_ends() {
    let mut variables = housing_and_insert(0.3, 0.0);
    variables[0].process = Process::Bounded { shape: BoundedShape::Uniform, lower: 29.9, upper: 30.2 };
    variables[1].process = Process::FromLimits { shape: Shape::Triangular, sigma_level: 3.0 };
    let at_ends = Some(Requirement { min: Some(0.3), max: Some(0.6) });
    let spread = only(&study(variables, &[1.0, -1.0], at_ends)).spread.unwrap();
    near(spread.mean.min, 0.45);
    near(spread.sigma, 0.15 / 3.0_f64.sqrt());
    near(spread.range.min, 0.3);
    near(spread.range.max, 0.6);
    assert!(!spread.all_normal);
    assert_eq!(spread.failures.unwrap().outside, 0.0);
}

/// Sorted to 30..30.2, for a nominal size of 0, less a part of exactly 29.6: 0.4 to 0.6. A limit at either
/// end is met by all of it, and one 1e-13 inside is not.
#[test]
fn a_bounded_process_ends_where_it_is_made() {
    let failures = |insert, min, max| {
        let mut variables = vec![Variable::new("Housing", 0.0, Limits::symmetric(0.1)), Variable::new("Insert", 0.0, Limits::symmetric(0.1))];
        variables[0].process = Process::Bounded { shape: BoundedShape::Uniform, lower: 30.0, upper: 30.2 };
        variables[1].process = Process::Normal { mean_offset: insert, width: NormalWidth::StdDev(0.0) };
        only(&study(variables, &[1.0, -1.0], Some(Requirement { min: Some(min), max: Some(max) }))).spread.unwrap().failures.unwrap()
    };
    let at_ends = failures(29.6, 0.4, 0.6);
    assert_eq!((at_ends.below, at_ends.above, at_ends.outside), (0.0, 0.0, 0.0));
    assert!(failures(29.6 + 1e-13, 0.4, 0.6).below > 0.04);
    assert!(failures(29.6 - 1e-13, 0.4, 0.6).above > 0.04);
}

/// The limits of these shapes are their ends, so there is no level to choose or to refuse.
#[test]
fn only_a_normal_shape_reads_the_sigma_level() {
    for shape in [Shape::Uniform, Shape::Triangular] {
        let made = |sigma_level| {
            let mut variables = housing_and_insert(0.3, 0.4);
            variables[1].process = Process::FromLimits { shape, sigma_level };
            only(&study(variables, &[1.0, -1.0], None))
        };
        for sigma_level in [0.0, -1.0, 12.1, f64::NAN] {
            assert_eq!(made(sigma_level), made(3.0), "{shape:?} {sigma_level}");
        }
    }
}

#[test]
fn a_refused_process_names_its_row() {
    let said_at = |tolerance, process| {
        let mut variables = housing_and_insert(0.3, tolerance);
        variables[1].process = process;
        let text = evaluate(&study(variables, &[1.0, -1.0], None)).unwrap_err().to_string();
        text.strip_prefix("row 2 `Insert`: `process`: ").unwrap().to_string()
    };
    let said = |process| said_at(0.4, process);
    assert_eq!(said(cp(f64::NAN, 1.0)), "`mean_offset` must be finite");
    for std_dev in [-0.1, f64::NAN, f64::INFINITY] {
        assert_eq!(said(Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(std_dev) }), "`std_dev` must be finite and >= 0");
    }
    for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(said(cp(0.0, value)), "`cp` must be finite and > 0");
    }
    assert_eq!(said_at(0.0, cp(0.0, 1.0)), "`cp` needs a lower and an upper limit that differ: give `std_dev` instead");
    for sigma_level in [0.0, -1.0, 12.1, f64::NAN] {
        assert_eq!(said(Process::FromLimits { shape: Shape::Normal, sigma_level }), "`sigma_level` must be above 0 and at most 12");
    }
    let bounded = |lower, upper| said(Process::Bounded { shape: BoundedShape::Uniform, lower, upper });
    assert_eq!(bounded(2.0, 1.0), "`lower` (2) must be <= `upper` (1)");
    assert_eq!(bounded(f64::NEG_INFINITY, 1.0), "`lower` and `upper` must be finite");
    assert_eq!(bounded(-1.7e308, 1.7e308), "the values overflowed finite double precision");
}
