use super::equation::MAX_STEPS;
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
    assert_eq!(named(lower), [(1, Place::At(Limit::Upper), -0.4), (0, Place::At(Limit::Lower), -0.3)]);
    assert_eq!(named(upper), [(1, Place::At(Limit::Lower), 0.4), (0, Place::At(Limit::Upper), 0.3)]);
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

fn angle(name: &str, nominal: f64, tolerance: f64) -> Variable {
    let mut angle = Variable::new(name, nominal, Limits::symmetric(tolerance));
    angle.unit = Unit::Degree;
    angle
}

fn of(variable: usize) -> Amount {
    Amount::Variable(Term { variable, coefficient: 1.0 })
}

fn along_x(by: Amount) -> Step {
    Step::Move([Some(by), None, None])
}

fn about_z(by: Amount) -> Step {
    Step::Turn { about: Axis::Z, by }
}

const READ_X: Read = Read::Along([1.0, 0.0, 0.0]);

fn chain(variables: Vec<Variable>, steps: Vec<Step>, read: Read, requirement: Option<Requirement>) -> Study {
    let equation = Equation::Chain(Chain { plane: Some(Plane::Xy), steps, read });
    Study { variables, closing_dimensions: vec![ClosingDimension { name: "End".into(), equation, requirement }] }
}

/// The two arms of #36601: 3 ±0.1 and 4 ±0.1 mm at 90 ±1°.
fn two_arms(max: Option<f64>) -> ClosingResult {
    let variables =
        vec![Variable::new("First", 3.0, Limits::symmetric(0.1)), angle("Knee", 90.0, 1.0), Variable::new("Second", 4.0, Limits::symmetric(0.1))];
    let steps = vec![along_x(of(0)), about_z(of(1)), along_x(of(2))];
    only(&chain(variables, steps, Read::Distance, max.map(|max| Requirement { min: None, max: Some(max) })))
}

/// The end is (3, 4), 5 mm away. The way there is (0.6, 0.8), which the arms move along by 0.6 and
/// 0.8. The turn moves the end by 4 (-1, 0), so by -2.4 mm per radian. The free ends are
/// sqrt(2.9² + 3.9² + 2 * 2.9 * 3.9 cos 91°) = 4.819256 to 5.183015 mm apart, long arms at 89°.
#[test]
fn two_arms_at_a_right_angle_answer_as_the_concept_does() {
    let r = two_arms(None);
    assert!((r.closing.nominal - 5.0).abs() < 1e-12);
    for (influence, want) in r.closing.influences.iter().zip([0.6, -2.4, 0.8]) {
        assert!((influence.sensitivity.unwrap() - want).abs() < 1e-12, "{influence:?}: {want}");
    }
    assert!((r.closing.range.min - 4.819_256).abs() < 1e-6 && (r.closing.range.max - 5.183_015).abs() < 1e-6);
    let at = |place: fn(&Influence) -> Place| r.closing.influences.iter().map(place).collect::<Vec<_>>();
    assert_eq!(at(|i| i.min_at), [Limit::Lower, Limit::Upper, Limit::Lower].map(Place::At));
    assert_eq!(at(|i| i.max_at), [Limit::Upper, Limit::Lower, Limit::Upper].map(Place::At));
    // 5 ±(0.06 + 0.08 + 2.4 * 0.0174533), which misses the upper end.
    let estimate = r.closing.estimate.unwrap().range;
    assert!((estimate.min - 4.818_112).abs() < 1e-6 && (estimate.max - 5.181_888).abs() < 1e-6);
    for (max, satisfied, violations) in [(5.2, true, 0), (5.18, false, 1), (5.1833, true, 0), (5.1825, false, 1)] {
        let r = two_arms(Some(max));
        assert_eq!((r.satisfied(), r.violations.len(), r.undecided.len()), (satisfied, violations, 0), "{max}");
    }
}

/// The housing and the insert as moves there and back give what the sum gives, limits included,
/// and so with a turn of 0° between them. Steps of 0 leave the plane along no axis.
#[test]
fn a_straight_chain_agrees_with_the_sum() {
    for (housing, insert, min, max) in [(0.3, 0.4, 0.0, 1.0), (0.2, 0.2, 0.0, 0.8), (0.2, 0.2, 0.01, 0.79)] {
        let requirement = Some(Requirement { min: Some(min), max: Some(max) });
        let sum = only(&study(housing_and_insert(housing, insert), &[1.0, -1.0], requirement));
        let back = Amount::Variable(Term { variable: 1, coefficient: -1.0 });
        let nothing = Amount::Fixed(0.0);
        for steps in [
            vec![along_x(of(0)), along_x(back)],
            vec![along_x(of(0)), about_z(nothing), along_x(back)],
            vec![Step::Move([Some(of(0)), None, Some(nothing)]), Step::Turn { about: Axis::X, by: nothing }, along_x(back)],
        ] {
            let path = only(&chain(housing_and_insert(housing, insert), steps, READ_X, requirement));
            let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-12, "{a} is not {b}");
            near(path.closing.nominal, sum.closing.nominal);
            near(path.closing.range.min, sum.closing.range.min);
            near(path.closing.range.max, sum.closing.range.max);
            assert_eq!(path.undecided, []);
            assert_eq!(path.violations.len(), sum.violations.len());
            for (p, s) in path.violations.iter().zip(&sum.violations) {
                assert_eq!((p.limit, p.nominal_outside, p.causes.len()), (s.limit, s.nominal_outside, s.causes.len()));
                near(p.by, s.by);
                for (p, s) in p.causes.iter().zip(&s.causes) {
                    assert!(p.variable == s.variable || s.shift.abs() == 0.2, "equal shares may swap");
                    near(p.shift, s.shift);
                }
            }
        }
    }
}

/// 100 mm at 0° ±1°: 100 cos a is highest at 0°, between the limits, so both limits of the angle
/// alone would claim 99.985 and pass a maximum of 99.99.
#[test]
fn an_extreme_between_the_limits_breaks_the_requirement() {
    let with = |max| {
        let steps = vec![about_z(of(0)), along_x(Amount::Fixed(100.0))];
        only(&chain(vec![angle("Turn", 0.0, 1.0)], steps, READ_X, Some(Requirement { min: None, max: Some(max) })))
    };
    let r = with(99.99);
    let [v] = r.violations.as_slice() else { panic!("{r:?}") };
    assert!((v.actual - 100.0).abs() < 1e-11 && v.nominal_outside);
    assert_eq!(v.causes, [], "nominal is the worst case");
    assert_eq!(r.closing.influences[0].max_at, Place::Inside(0.0));
    assert!(with(100.0).satisfied(), "reaching a limit meets it");
}

/// Out and back by 0.3 ±0.1 mm: 0 to 0.2 mm apart, and at 0 no variable has a sensitivity.
#[test]
fn a_distance_of_zero_has_a_range_and_no_sensitivity() {
    let variables = vec![Variable::new("Out", 0.3, Limits::symmetric(0.1)), Variable::new("Back", 0.3, Limits::symmetric(0.1))];
    let back = Amount::Variable(Term { variable: 1, coefficient: -1.0 });
    let steps = vec![along_x(of(0)), along_x(back)];
    let r = only(&chain(variables, steps, Read::Distance, Some(Requirement { min: Some(0.0), max: Some(0.21) })));
    assert!(r.satisfied(), "{r:?}");
    assert!(r.closing.estimate.is_none() && r.closing.influences.iter().all(|i| i.sensitivity.is_none()));
}

/// A limit between what is found and what is guaranteed is neither met nor violated.
#[test]
fn a_limit_that_is_not_proved_is_undecided() {
    let closing = Closing {
        nominal: 0.0,
        range: Range { min: -2.0, max: 2.0 },
        found: Range { min: -1.0, max: 1.0 },
        rounding: 0.0,
        influences: vec![],
        estimate: None,
    };
    let judged = |min: f64, max: f64| {
        let [lower, upper] = Requirement { min: Some(min), max: Some(max) }.checks(&closing)[..] else { panic!() };
        [(lower.status, lower.actual, lower.margin), (upper.status, upper.actual, upper.margin)]
    };
    assert_eq!(judged(-2.0, 2.5), [(Status::AtLimit, -2.0, 0.0), (Status::Met, 2.0, 0.5)]);
    assert_eq!(judged(-1.5, 1.0), [(Status::Undecided, -2.0, -0.5), (Status::Undecided, 2.0, -1.0)]);
    assert_eq!(judged(-0.5, 1.5), [(Status::Violated, -1.0, -0.5), (Status::Undecided, 2.0, -0.5)]);
    let undecided = ClosingResult { closing: closing.clone(), violations: vec![], undecided: vec![Limit::Upper] };
    assert!(!undecided.satisfied());
}

#[test]
fn a_refused_chain_names_its_step() {
    let variables = || vec![Variable::new("Arm", 3.0, Limits::default()), angle("Bend", 90.0, 1.0)];
    let said = |steps: Vec<Step>, read| evaluate(&chain(variables(), steps, read, None)).unwrap_err().to_string();
    let arm = along_x(of(0));
    let times = |variable, coefficient| Amount::Variable(Term { variable, coefficient });
    let crowded = "`steps` accepts at most 256 steps, a move counted once for each axis it goes along";
    for (steps, read, why) in [
        (vec![], Read::Distance, "`steps` must contain at least 1 step"),
        (vec![arm; MAX_STEPS + 1], Read::Distance, crowded),
        (vec![Step::Move([Some(of(0)), Some(of(0)), None]); MAX_STEPS / 2 + 1], Read::Distance, crowded),
        (vec![arm, along_x(of(7))], Read::Distance, "step 2: the variable is not defined in this study"),
        (vec![arm, along_x(of(1))], Read::Distance, "step 2: a move takes a length, but the variable is an angle"),
        (vec![about_z(of(0))], Read::Distance, "step 1: a turn takes an angle, but the variable is a length"),
        (vec![arm, Step::Move([None; 3])], Read::Distance, "step 2: a move needs `x`, `y` or `z`"),
        (vec![along_x(Amount::Fixed(f64::NAN))], Read::Distance, "step 1: a fixed amount must be finite"),
        (vec![along_x(times(0, 0.0))], Read::Distance, "step 1: the factor must be finite and non-zero"),
        (vec![about_z(times(1, 8.0))], Read::Distance, "step 1: a turn must stay between -720 and 720 degrees"),
        (vec![about_z(Amount::Fixed(1e9))], Read::Distance, "step 1: a turn must stay between -720 and 720 degrees"),
        (vec![arm, Step::Move([None, None, Some(of(0))])], Read::Distance, "step 2: a move along z leaves the plane xy"),
        (vec![arm, Step::Turn { about: Axis::X, by: of(1) }], Read::Distance, "step 2: a turn about x leaves the plane xy"),
        (vec![arm], Read::Along([0.0; 3]), "`read`: `along` must be finite and have a length"),
        (vec![arm], Read::Along([1.0, 0.0, 1.0]), "`read`: `along` leaves the plane xy"),
    ] {
        assert_eq!(said(steps, read), format!("measure `End`: {why}"));
    }
    let many = (0..63).map(|i| Variable::new(format!("v{i}"), 1.0, Limits::default())).collect();
    let e = evaluate(&chain(many, (0..63).map(|i| along_x(of(i))).collect(), Read::Distance, None)).unwrap_err().to_string();
    assert!(e.ends_with("`steps` may use at most 62 different variables"), "{e}");
    let e = evaluate(&study(variables(), &[1.0, 1.0], None)).unwrap_err().to_string();
    assert!(e.ends_with("row 2: the variable is an angle, but a sum takes lengths"), "{e}");
    let e = evaluate(&chain(vec![angle("Bend", 719.5, 1.0)], vec![about_z(of(0))], Read::Distance, None)).unwrap_err().to_string();
    assert!(e.ends_with("an angle must stay between -720 and 720 degrees"), "{e}");
}

/// An eccentricity of 0 to 0.1 mm turned by ±180° passes x = -0.05. Neither does so alone, so both
/// are named.
#[test]
fn variables_that_only_act_together_are_both_blamed() {
    let variables = vec![angle("Turn", 0.0, 180.0), Variable::new("Offset", 0.0, Limits { lower: 0.0, upper: 0.1 })];
    let r = only(&chain(variables, vec![about_z(of(0)), along_x(of(1))], READ_X, Some(Requirement { min: Some(-0.05), max: None })));
    let [v] = r.violations.as_slice() else { panic!("{r:?}") };
    assert_eq!(v.causes.iter().map(|c| c.variable).collect::<Vec<_>>(), [0, 1]);
    assert!((v.causes[0].shift + 0.2).abs() < 1e-12 && (v.causes[1].shift + 0.1).abs() < 1e-12);
}

/// Numbers whose rounding could decide a limit are refused, never called at the limit.
#[test]
fn a_chain_too_large_to_compare_is_refused() {
    let said = |variables, steps| evaluate(&chain(variables, steps, Read::Distance, None)).unwrap_err().to_string();
    let mut held = angle("Turn", 1.0, 0.0);
    held.limits = Limits { lower: -1.0, upper: -1.0 };
    let arm = along_x(Amount::Fixed(10.0));
    let far = about_z(Amount::Variable(Term { variable: 0, coefficient: 1e16 }));
    assert_eq!(said(vec![held], vec![arm, far, arm]), "measure `End`: step 2: a turn must stay between -720 and 720 degrees");
    let long = Variable::new("Long", 0.0, Limits { lower: 1e200, upper: 2e200 });
    let up = Step::Move([None, Some(Amount::Fixed(1.0)), None]);
    assert_eq!(
        said(vec![long], vec![along_x(of(0)), up]),
        "measure `End`: the chain is too long or its numbers are too large to check to a millionth of a millimetre"
    );
}

/// 24 arms of 10 mm at 15° close to a ring: a distance of 0 is at an upper limit of 0. 100 arms at
/// 45° are 10 / sin 22.5° = 26.131 mm away, which the enclosures cannot tell: refused, not guessed.
#[test]
fn a_closed_ring_is_at_its_limit_and_a_chain_too_long_to_know_is_refused() {
    let curl = |n: usize, by: f64| {
        let steps = (0..n).flat_map(|_| [about_z(Amount::Fixed(by)), along_x(Amount::Fixed(10.0))]).collect();
        evaluate(&chain(
            vec![Variable::new("Unused", 1.0, Limits::default())],
            steps,
            Read::Distance,
            Some(Requirement { min: None, max: Some(0.0) }),
        ))
    };
    let ring = curl(24, 15.0).unwrap().remove(0);
    assert!(ring.satisfied(), "{ring:?}");
    let checks = Requirement { min: None, max: Some(0.0) }.checks(&ring.closing);
    assert_eq!(checks[0].status, Status::AtLimit);
    let e = curl(100, 45.0).unwrap_err().to_string();
    assert_eq!(e, "measure `End`: the chain is too long or its numbers are too large to check to a millionth of a millimetre");
}
