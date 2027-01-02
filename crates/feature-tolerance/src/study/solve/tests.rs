use super::*;
use crate::study::{Linear, Term, evaluate};

fn study(variables: Vec<Variable>, coefficients: &[f64], min: Option<f64>, max: Option<f64>) -> Study {
    let terms = coefficients.iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    Study {
        variables,
        closing_dimensions: vec![ClosingDimension {
            name: "Play".into(),
            equation: Equation::Linear(Linear { terms, constant: 0.0 }),
            requirement: Some(Requirement { min, max }),
        }],
        shared_effects: Vec::new(),
        planning_factor: None,
    }
}

/// `space` less a part that is made or set to ±`part`. The part's nominal size plays no part.
fn less_part(space: (f64, f64), part: f64, min: f64, max: f64) -> Study {
    let variables = vec![Variable::new("Space", space.0, Limits::symmetric(space.1)), Variable::new("Part", 99.0, Limits::symmetric(part))];
    study(variables, &[1.0, -1.0], Some(min), Some(max))
}

fn setting(study: &Study, variable: usize, adjust: Option<&Adjust>) -> Setting {
    match solve(study, 0, variable, Find::Setting, adjust).unwrap() {
        Solution::Setting(s) => s,
        other => panic!("{other:?}"),
    }
}

fn travel(study: &Study, variable: usize, adjust: Option<&Adjust>) -> Travel {
    match solve(study, 0, variable, Find::Travel, adjust).unwrap() {
        Solution::Travel(t) => t,
        other => panic!("{other:?}"),
    }
}

fn tolerance(study: &Study, variable: usize) -> Tolerance {
    match solve(study, 0, variable, Find::Tolerance, None).unwrap() {
        Solution::Tolerance(t) => t,
        other => panic!("{other:?}"),
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

fn is(range: Option<(f64, f64)>, from: f64, to: f64) -> bool {
    range.is_some_and(|(a, b)| near(a, from) && near(b, to))
}

fn closed(range: Option<(Option<f64>, Option<f64>)>) -> Option<(f64, f64)> {
    range.and_then(|(min, max)| min.zip(max))
}

/// The first two rows of the concept's table: 9 to 11 less a spring keeps 0.9 to 1.1 when the
/// spring adjusts from 9 - 0.9 = 8.1 to 11 - 1.1 = 9.9, and exactly 1 from 8 to 10.
#[test]
fn a_spring_adjusts_where_no_one_length_fits() {
    let loose = less_part((10.0, 1.0), 0.0, 0.9, 1.1);
    assert!(is(travel(&loose, 1, None).way, 8.1, 9.9));
    // 2 mm vary and 0.2 are allowed.
    let s = setting(&loose, 1, None);
    assert!(s.values.is_none() && s.best.is_none() && near(s.short_by, 1.8));

    let exact = less_part((10.0, 1.0), 0.0, 1.0, 1.0);
    let spring = Adjust::Travel { from: 8.5, to: 10.0, step: None };
    let t = travel(&exact, 1, Some(&spring));
    assert!(is(t.way, 8.0, 10.0));
    assert_eq!(t.missing, Some(Missing { low: 0.5, high: 0.0, between: 0.0 }));
    // With 1 ±0.1 to keep, 0.5 mm steps leave out the space of 9.65, which needs 8.55 to 8.75.
    let steps = Adjust::Travel { from: 8.0, to: 10.0, step: Some(0.5) };
    let m = travel(&loose, 1, Some(&steps)).missing.unwrap();
    assert!((m.low, m.high) == (0.0, 0.0) && near(m.between, 0.15), "{m:?}");
    let steps = Adjust::Travel { from: 8.0, to: 10.0, step: Some(0.2) };
    assert_eq!(travel(&loose, 1, Some(&steps)).missing, Some(Missing { low: 0.0, high: 0.0, between: 0.0 }));
}

/// The last two rows: 0.40 to 0.60 must keep 0.15 to 0.35 after the shim. Only 0.25 does, exactly.
/// Shims of ±0.01 are short by 0.02, and picked after measuring they go from 0.24 to 0.26.
#[test]
fn of_three_shims_only_the_exact_middle_one_works() {
    let exact = less_part((0.5, 0.1), 0.0, 0.15, 0.35);
    let list = Adjust::Choices(vec![0.20, 0.25, 0.30]);
    for adjust in [list.clone(), Adjust::Travel { from: 0.2, to: 0.3, step: Some(0.05) }] {
        let s = setting(&exact, 1, Some(&adjust));
        assert_eq!(s.choices.iter().map(|c| c.misses_by.is_none()).collect::<Vec<_>>(), [false, true, false], "{s:?}");
        assert!(near(s.choices[0].misses_by.unwrap(), 0.05) && near(s.choices[2].misses_by.unwrap(), 0.05));
        assert!(is(closed(s.values), 0.25, 0.25) && near(s.best.unwrap(), 0.25) && s.short_by == 0.0);
    }
    let t = travel(&exact, 1, None);
    assert!(is(closed(t.one_setting), 0.25, 0.25) && t.way.is_none());

    let varying = less_part((0.5, 0.1), 0.01, 0.15, 0.35);
    let s = setting(&varying, 1, Some(&list));
    assert!(s.choices.iter().all(|c| c.misses_by.is_some()) && s.best.is_none(), "{s:?}");
    assert!(near(s.short_by, 0.02) && near(s.closest.unwrap(), 0.25));
    assert!(is(travel(&varying, 1, None).way, 0.24, 0.26));
}

/// #36606: 0.50 ±0.40 is 0.80 wide and has 0.60 to stay in. At the best nominal size it passes each
/// limit by 0.10, so no shift fixes it.
#[test]
fn no_shift_fixes_a_gap_that_is_too_wide() {
    let s = study(vec![Variable::new("Gap", 0.5, Limits::symmetric(0.4))], &[1.0], Some(0.2), Some(0.8));
    let found = setting(&s, 0, Some(&Adjust::Choices(vec![0.4, 0.5, 0.6])));
    assert!(found.values.is_none() && near(found.short_by, 0.2) && near(found.closest.unwrap(), 0.5));
    assert!(near(found.choices[1].misses_by.unwrap(), 0.1) && near(found.choices[0].misses_by.unwrap(), 0.2));
}

/// The concept's example: 29.6 ±0.4 uses 0.8 of the 1 mm from 0 to 1, so 0.2 is left for the
/// housing, from 30.0 + 0 to 29.2 + 1.
#[test]
fn a_tolerance_is_what_the_others_leave() {
    let of = |insert: f64, min, max| {
        let variables = vec![Variable::new("Housing", 30.0, Limits::symmetric(0.3)), Variable::new("Insert", 29.6, Limits::symmetric(insert))];
        tolerance(&study(variables, &[1.0, -1.0], min, max), 0)
    };
    let left = of(0.4, Some(0.0), Some(1.0));
    assert!(is(closed(left.sizes), 30.0, 30.2));
    assert!(left.band.is_some_and(|b| near(b.middle, 30.1) && near(b.half, 0.1) && near(b.width, 0.2)), "{left:?}");
    let none = of(0.6, Some(0.0), Some(1.0));
    assert!(none.sizes.is_none() && none.band.is_none() && near(none.short_by, 0.2));
    let open = of(0.4, Some(0.0), None);
    let Some((Some(min), None)) = open.sizes else { panic!() };
    assert!(near(min, 30.0) && open.band.is_none());
}

/// 10 ±1 less 0.5 x the part keeps 0.9 to 1.1 from 2 x 8.1 to 2 x 9.9; set to ±0.1 it is off by 0.05
/// and needs 0.1 more at each end; set to ±0.3 it is off by 0.15, 0.3 wide against 0.2.
#[test]
fn fractions_and_the_setting_error_count() {
    let at = |error: f64, c: f64| {
        let variables = vec![Variable::new("Space", 10.0, Limits::symmetric(1.0)), Variable::new("Part", 0.0, Limits::symmetric(error))];
        travel(&study(variables, &[1.0, c], Some(0.9), Some(1.1)), 1, None)
    };
    assert!(is(at(0.0, -0.5).way, 16.2, 19.8));
    assert!(is(at(0.0, 0.5).way, -19.8, -16.2));
    assert!(is(at(0.1, -0.5).way, 16.1, 19.9));
    let none = at(0.3, -0.5);
    assert!(none.way.is_none() && near(none.short_by, 0.1));
}

/// 10 ±1 less a stop set to ±0.1 keeps 0.5 to 1.5: a space of 9 takes it from 7.6 to 8.4 and one of
/// 11 from 9.6 to 10.4. 7.5 serves none, the others all of them.
#[test]
fn the_setting_error_does_not_add_assemblies() {
    let s = less_part((10.0, 1.0), 0.1, 0.5, 1.5);
    let t = travel(&s, 1, Some(&Adjust::Choices(vec![7.5, 8.4, 9.2, 10.0])));
    assert_eq!(t.choices, [(7.5, false), (8.4, true), (9.2, true), (10.0, true)]);
    assert_eq!(t.missing, Some(Missing { low: 0.0, high: 0.0, between: 0.0 }));
}

/// 10 less a part must leave 9, so the part is 1. In steps of 0.6 from 0 it goes no higher than 0.6.
#[test]
fn a_travel_ends_at_its_last_step() {
    let s = less_part((10.0, 0.0), 0.0, 9.0, 9.0);
    let found = |step| setting(&s, 1, Some(&Adjust::Travel { from: 0.0, to: 1.0, step }));
    let stepped = found(Some(0.6));
    let (low, high) = stepped.missing.unwrap();
    assert!(low == 0.0 && near(high, 0.4) && stepped.best.is_none(), "{stepped:?}");
    assert_eq!((found(None).missing, found(None).best), (Some((0.0, 0.0)), Some(1.0)));
}

/// 0 to 0.9999999995 holds no whole step of 1, 0.2 to 0.3 two of 0.05.
#[test]
fn a_step_that_does_not_fit_is_no_size() {
    let sizes = |from, to, step| Adjust::Travel { from, to, step: Some(step) }.sizes().unwrap();
    assert_eq!(sizes(0.0, 0.999_999_999_5, 1.0), [0.0]);
    assert_eq!(sizes(0.2, 0.3, 0.05).len(), 3);
    assert_eq!(sizes(1e308, 1e308, 1.0), [1e308]);
}

/// ±1 cannot keep to exactly 0, whatever the nominal size, which plays no part.
#[test]
fn the_nominal_size_does_not_hide_the_setting_error() {
    for nominal in [0.0, 1e16] {
        let variables = vec![Variable::new("Stop", nominal, Limits::symmetric(1.0)), Variable::new("Space", 0.0, Limits::default())];
        let t = travel(&study(variables, &[1.0, 1.0], Some(0.0), Some(0.0)), 0, None);
        assert!(near(t.short_by, 2.0) && t.one_setting.is_none() && t.way.is_none(), "{t:?}");
    }
}

/// Both ends are numbers and the width between them is not.
#[test]
fn a_width_past_the_largest_double_is_refused() {
    let s = study(vec![Variable::new("Part", 0.0, Limits::default())], &[1.0], Some(-1e308), Some(1e308));
    let e = solve(&s, 0, 0, Find::Tolerance, None).unwrap_err().to_string();
    assert_eq!(e, "row 1 `Part`: the answer overflowed finite double precision");
}

#[test]
fn a_refusal_names_the_row() {
    let said = |s: &Study, variable: usize, adjust: Option<&Adjust>| solve(s, 0, variable, Find::Travel, adjust).unwrap_err().to_string();
    let mut s = less_part((0.5, 0.1), 0.0, 0.15, 0.35);
    s.variables.push(Variable::new("Lid", 1.0, Limits::default()));
    let independent = "measure `Play`: `Lid` has the factor 0, so no setting can change the result";
    assert_eq!(said(&s, 2, None), independent);
    match &mut s.closing_dimensions[0].equation {
        Equation::Linear(linear) => linear.terms.extend([0.1, 0.2, -0.3].map(|coefficient| Term { variable: 2, coefficient })),
    }
    assert_eq!(said(&s, 2, None), independent);
    assert_eq!(said(&s, 3, None), "the study has no such variable or measure");

    let steps = |from: f64, to: f64, step: f64| Adjust::Travel { from, to, step: Some(step) };
    for (adjust, why) in [
        (Adjust::Choices(vec![]), "`choices` must contain at least 1 size"),
        (Adjust::Choices(vec![0.0; MAX_CHOICES + 1]), "at most 1000 sizes can be tried"),
        (Adjust::Choices(vec![0.0, f64::NAN]), "choices[1] must be finite"),
        (Adjust::Travel { from: 0.0, to: f64::INFINITY, step: None }, "`from`, `to` and `step` must be finite"),
        (Adjust::Travel { from: 1.0, to: 0.0, step: None }, "`from` must be <= `to`"),
        (steps(0.0, 1.0, f64::NAN), "`from`, `to` and `step` must be finite"),
        (steps(0.0, 1.0, 0.0), "`step` must be > 0"),
        (steps(0.0, 1.0, 1e-320), "at most 1000 sizes can be tried"),
        (steps(-1e308, 1e308, 1.0), "at most 1000 sizes can be tried"),
        (steps(0.0, 1000.0, 1.0), "at most 1000 sizes can be tried"),
    ] {
        assert_eq!(said(&s, 1, Some(&adjust)), format!("row 2 `Part`: `adjust`: {why}"));
    }
    assert_eq!(setting(&s, 1, Some(&steps(1.0, 1000.0, 1.0))).choices.len(), 1000);
    s.closing_dimensions[0].requirement = None;
    assert_eq!(said(&s, 1, None), "measure `Play`: `requirement` is needed to solve for a variable");
}

/// Every answer goes back into `evaluate`: it passes there, and a hair past it fails.
#[test]
fn answers_hold_when_put_back_into_the_study() {
    let mut state = 7_u64;
    let mut draw = |range: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) % range) as f64
    };
    let (mut settings, mut tolerances, mut travels, mut covered) = (0, 0, 0, [0, 0]);
    for _ in 0..3_000 {
        let variables: Vec<_> = (0..4).map(|i| Variable::new(format!("v{i}"), draw(9_000) / 100.0, Limits::symmetric(draw(30) / 100.0))).collect();
        let coefficients: Vec<_> = (0..4).map(|_| (draw(20) + 1.0) / 10.0 * if draw(2) == 0.0 { -1.0 } else { 1.0 }).collect();
        let mut s = study(variables, &coefficients, None, None);
        let nominal = s.closing_dimensions[0].equation.closing(&s.variables).unwrap().nominal;
        let (min, max) = (nominal - draw(150) / 100.0, nominal + draw(150) / 100.0);
        s.closing_dimensions[0].requirement = Some(Requirement { min: Some(min), max: Some(max) });
        let passes = |s: &Study, nominal: f64, limits: Limits| {
            let mut s = s.clone();
            (s.variables[3].nominal, s.variables[3].limits) = (nominal, limits);
            evaluate(&s).unwrap()[0].violations.is_empty()
        };
        let own = s.variables[3].limits;
        let found = travel(&s, 3, None);
        if let Some((min, max)) = closed(setting(&s, 3, None).values) {
            settings += 1;
            assert!(passes(&s, min, own) && passes(&s, max, own), "{s:?}");
            assert!(!passes(&s, min - 1e-9, own) && !passes(&s, max + 1e-9, own), "{s:?}");
            assert!(found.way.is_none() && found.one_setting.is_some());
        }
        if let Some((min, max)) = closed(tolerance(&s, 3).sizes) {
            tolerances += 1;
            let (middle, half) = (f64::midpoint(min, max), (max - min) / 2.0);
            assert!(passes(&s, middle, Limits::symmetric(half)) && !passes(&s, middle, Limits::symmetric(half + 1e-9)), "{s:?}");
        }
        let Some((from, to)) = found.way else { continue };
        travels += 1;
        // The study with the others fixed `t` of the way from their lowest to their highest result.
        let assembly = |t: f64| {
            let mut one = s.clone();
            for (v, c) in one.variables.iter_mut().zip(&coefficients).take(3) {
                let t = if *c > 0.0 { t } else { 1.0 - t };
                v.nominal += v.limits.lower + t * (v.limits.upper - v.limits.lower);
                v.limits = Limits::default();
            }
            one
        };
        // One end of the way serves each extreme assembly, and a hair less does not.
        for t in [0.0, 1.0] {
            let (end, less) = if (coefficients[3] > 0.0) == (t > 0.5) { (from, from + 1e-9) } else { (to, to - 1e-9) };
            assert!(passes(&assembly(t), end, own) && !passes(&assembly(t), less, own), "{s:?}");
        }
        // Five sizes over the way: they lack nothing just when every assembly finds one.
        let step = (to - from) / 4.0;
        let sizes: Vec<f64> = (0..5).map(|i| from + f64::from(i) * step).collect();
        let missing = travel(&s, 3, Some(&Adjust::Choices(sizes.clone()))).missing.unwrap();
        assert!((missing.low, missing.high) == (0.0, 0.0), "{missing:?} {s:?}");
        let all_served = (0..=100).all(|t| sizes.iter().any(|&x| passes(&assembly(f64::from(t) / 100.0), x, own)));
        covered[usize::from(all_served)] += 1;
        if missing.between == 0.0 {
            assert!(all_served, "{s:?}");
        } else if missing.between > step / 20.0 {
            assert!(!all_served, "{missing:?} {s:?}");
        }
    }
    assert!(settings > 300 && tolerances > 300 && travels > 300 && covered.iter().all(|&n| n > 50), "{settings} {tolerances} {travels} {covered:?}");
}
