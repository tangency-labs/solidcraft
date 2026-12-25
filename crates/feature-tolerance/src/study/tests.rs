use super::equation::MAX_LINKS;
use super::*;

fn study(variables: Vec<Variable>, coefficients: &[f64], requirement: Option<Requirement>) -> Study {
    let terms = coefficients.iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    Study { variables, closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation: Equation::Linear(Linear { terms }), requirement }] }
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

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

fn angle(name: &str, nominal: f64, tolerance: f64) -> Variable {
    let mut angle = Variable::new(name, nominal, Limits::symmetric(tolerance));
    angle.unit = Unit::Degree;
    angle
}

fn shift(variable: usize, axis: [f64; 3]) -> Link {
    Link { motion: Motion::Shift, variable, axis }
}

fn turn(variable: usize) -> Link {
    Link { motion: Motion::Turn, variable, axis: Z }
}

fn chain(variables: Vec<Variable>, links: Vec<Link>, measure: Measure, requirement: Option<Requirement>) -> Study {
    Study {
        variables,
        closing_dimensions: vec![ClosingDimension { name: "End".into(), equation: Equation::Chain(Chain { links, measure }), requirement }],
    }
}

/// 3 mm, then 4 mm at a relative 90° (#36601): the end is (3, 4), 5 mm away. The way there is
/// (0.6, 0.8), which the arms move along by 0.6 and 0.8. The turn moves the end by 4 (-1, 0), so
/// by -2.4 mm per radian.
#[test]
fn an_arm_after_a_right_angle_ends_at_three_and_four() {
    let at = |measure| {
        let variables =
            vec![Variable::new("First", 3.0, Limits::default()), angle("Bend", 90.0, 0.0), Variable::new("Second", 4.0, Limits::default())];
        only(&chain(variables, vec![shift(0, X), turn(1), shift(2, X)], measure, None)).closing
    };
    assert!((at(Measure::Along(X)).nominal - 3.0).abs() < 1e-12);
    assert!((at(Measure::Along(Y)).nominal - 4.0).abs() < 1e-12);
    let distance = at(Measure::Distance);
    assert!((distance.nominal - 5.0).abs() < 1e-12);
    for (influence, want) in distance.influences.iter().zip([0.6, -2.4, 0.8]) {
        assert!((influence.sensitivity - want).abs() < 1e-12, "{influence:?}: {want}");
        assert_eq!((influence.to_min, influence.to_max), (0.0, 0.0));
    }
}

/// The housing and the insert as shifts there and back give what the sum gives, limits included.
#[test]
fn a_straight_chain_agrees_with_the_sum() {
    for (housing, insert, min, max) in [(0.3, 0.4, 0.0, 1.0), (0.2, 0.2, 0.0, 0.8), (0.2, 0.2, 0.01, 0.79)] {
        let requirement = Some(Requirement { min: Some(min), max: Some(max) });
        let sum = only(&study(housing_and_insert(housing, insert), &[1.0, -1.0], requirement));
        let links = vec![shift(0, X), shift(1, [-1.0, 0.0, 0.0])];
        let path = only(&chain(housing_and_insert(housing, insert), links, Measure::Along(X), requirement));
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

/// 100 mm at 0° ±1°: 100 cos a is highest at 0°, between the limits, so both limits of the angle
/// alone would claim 99.985 and pass a maximum of 99.99.
#[test]
fn an_extreme_between_the_limits_breaks_the_requirement() {
    let with = |max| {
        let variables = vec![angle("Turn", 0.0, 1.0), Variable::new("Link", 100.0, Limits::default())];
        only(&chain(variables, vec![turn(0), shift(1, X)], Measure::Along(X), Some(Requirement { min: None, max: Some(max) })))
    };
    let r = with(99.99);
    let [v] = r.violations.as_slice() else { panic!("{r:?}") };
    assert!((v.actual - 100.0).abs() < 1e-11 && v.nominal_outside);
    assert_eq!(v.causes, [], "nominal is the worst case");
    assert_eq!(r.closing.influences[0].max_at, Place::Inside(0.0));
    assert!(with(100.0).satisfied(), "reaching a limit meets it");
}

/// A limit between what is reached and what is proved is neither met nor violated.
#[test]
fn a_limit_that_is_not_proved_is_undecided() {
    let influences = vec![];
    let closing = Closing { nominal: 0.0, range: Range { min: -2.0, max: 2.0 }, reached: Range { min: -1.0, max: 1.0 }, rounding: 0.0, influences };
    let judged = |min: f64, max: f64| {
        let (violations, undecided) = Requirement { min: Some(min), max: Some(max) }.judge(&closing);
        let result = ClosingResult { closing: closing.clone(), violations, undecided };
        (result.violations.len(), result.undecided.len(), result.satisfied())
    };
    assert_eq!(judged(-2.0, 2.0), (0, 0, true));
    assert_eq!(judged(-1.5, 1.0), (0, 2, false));
    assert_eq!(judged(-0.5, 1.5), (1, 1, false));
    let (_, open) = Requirement { min: None, max: Some(1.5) }.judge(&closing);
    assert_eq!(open, [Undecided { limit: Limit::Upper, required: 1.5, reached: 1.0, proved: 2.0 }]);
}

#[test]
fn a_refused_chain_names_its_link() {
    let variables = || vec![Variable::new("Arm", 3.0, Limits::default()), angle("Bend", 90.0, 1.0)];
    let said = |links: Vec<Link>, measure| evaluate(&chain(variables(), links, measure, None)).unwrap_err().to_string();
    for (links, measure, why) in [
        (vec![], Measure::Distance, "`links` must contain at least 1 link"),
        (vec![shift(0, X); MAX_LINKS + 1], Measure::Distance, "`links` accepts at most 256 items"),
        (vec![shift(0, X), shift(7, X)], Measure::Distance, "links[1]: the study has no such variable"),
        (vec![shift(0, X), shift(1, X)], Measure::Distance, "links[1]: a shift takes a length, but the variable is an angle"),
        (vec![turn(0)], Measure::Distance, "links[0]: a turn takes an angle, but the variable is a length"),
        (vec![shift(0, [0.0; 3])], Measure::Distance, "links[0]: `axis` must be finite and have a length"),
        (vec![shift(0, [f64::NAN, 0.0, 1.0])], Measure::Distance, "links[0]: `axis` must be finite and have a length"),
        (vec![shift(0, X)], Measure::Along([0.0; 3]), "`measure`: `direction` must be finite and have a length"),
        (
            vec![shift(0, X), shift(0, [-1.0, 0.0, 0.0])],
            Measure::Distance,
            "`measure`: the chain ends on its start at nominal size, where a distance has no direction; measure along a direction instead",
        ),
    ] {
        assert_eq!(said(links, measure), format!("closing_dimensions[0] (`End`): {why}"));
    }
    let many = (0..65).map(|i| Variable::new(format!("v{i}"), 1.0, Limits::default())).collect();
    let links = (0..65).map(|i| shift(i, X)).collect();
    let e = evaluate(&chain(many, links, Measure::Distance, None)).unwrap_err().to_string();
    assert!(e.ends_with("`links` may use at most 64 different variables"), "{e}");
    let e = evaluate(&study(variables(), &[1.0, 1.0], None)).unwrap_err().to_string();
    assert!(e.ends_with("terms[1]: the variable is an angle; a linear equation adds lengths"), "{e}");
    let e = evaluate(&chain(vec![angle("Bend", 719.5, 1.0)], vec![turn(0)], Measure::Distance, None)).unwrap_err().to_string();
    assert!(e.ends_with("an angle must stay between -720 and 720 degrees"), "{e}");
}
