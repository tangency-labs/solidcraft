use super::*;

fn study(variables: Vec<Variable>, coefficients: &[f64], requirement: Option<Requirement>) -> Study {
    let terms = coefficients.iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    Study {
        variables,
        closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation: Equation::Linear(Linear { terms, constant: 0.0 }), requirement }],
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

/// 9.9 to 10.2 around 10 is -0.1/+0.2. Beside 1e8 doubles are 2^-26 (1.5e-8) apart and 0.1 falls 0.4 of
/// that from one, 6e-9: too far. Beside 1e7 they are 2^-29 apart and 0.1 falls 0.2 of that from one,
/// 4e-10. Whole numbers are exact beside both, and none is beside 1e20.
#[test]
fn sizes_give_deviations_that_give_them_back() {
    let r = Limits::between(10.0, 9.9, 10.2).unwrap();
    assert!((r.lower + 0.1).abs() < 1e-12 && (r.upper - 0.2).abs() < 1e-12, "{r:?}");
    assert_eq!(Limits::between(1e8, 1.0, 2.0), Ok(Limits { lower: -99_999_999.0, upper: -99_999_998.0 }));
    let r = Limits::between(1e7, 0.1, 1e7).unwrap();
    assert!((1e7 + r.lower - 0.1).abs() < 1e-9 && r.upper == 0.0, "{r:?}");
    assert_eq!(Limits::between(1e8, 0.1, 1e8), Err(VariableRefusal::SizeLost { nominal: 1e8, size: 0.1 }));
    assert_eq!(Limits::between(1e20, 1e20, 2.0), Err(VariableRefusal::SizeLost { nominal: 1e20, size: 2.0 }));
    let past = Limits::between(1.5e308, -1.5e308, 0.0).unwrap_err().to_string();
    assert_eq!(past, "the nominal size (1.5e308) is too far from the size -1.5e308 to work out their difference to 1e-9 mm");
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
