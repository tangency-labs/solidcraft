use super::*;
use crate::study::{Linear, Term, evaluate};

fn study(variables: Vec<Variable>, coefficients: &[f64], min: Option<f64>, max: Option<f64>) -> Study {
    let terms = coefficients.iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    Study {
        variables,
        closing_dimensions: vec![ClosingDimension {
            name: "Play".into(),
            equation: Equation::Linear(Linear { terms }),
            requirement: Some(Requirement { min, max }),
        }],
    }
}

/// A gap of 0.40 to 0.60 less a shim, which must leave 0.15 to 0.35.
fn shim(tolerance: f64) -> Study {
    let variables = vec![Variable::new("Gap", 0.5, Limits::symmetric(0.1)), Variable::new("Shim", 9.0, Limits::symmetric(tolerance))];
    study(variables, &[1.0, -1.0], Some(0.15), Some(0.35))
}

fn setting(study: &Study, variable: usize, available: Option<Available>) -> Setting {
    match solve(study, 0, variable, &Find::Setting { available }).unwrap() {
        Solution::Setting(s) => s,
        other => panic!("{other:?}"),
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-12
}

/// #36606: 0.40 - 0.25 = 0.15 and 0.60 - 0.25 = 0.35 reach both limits; 0.20 leaves up to 0.40 and
/// 0.30 down to 0.10. The shim's nominal value in the study (9 mm) plays no part.
#[test]
fn of_three_shims_only_the_exact_middle_one_works() {
    for available in [Available::List(vec![0.20, 0.25, 0.30]), Available::Steps { from: 0.2, to: 0.3, step: 0.05 }] {
        let s = setting(&shim(0.0), 1, Some(available));
        assert_eq!(s.choices.iter().map(|c| c.misses_by.is_none()).collect::<Vec<_>>(), [false, true, false], "{s:?}");
        assert!(near(s.choices[0].misses_by.unwrap(), 0.05) && near(s.choices[2].misses_by.unwrap(), 0.05));
        assert_eq!(s.best_choice, Some(1));
        let Fixed::Between { min: Some(min), max: Some(max) } = s.values else { panic!("{s:?}") };
        assert!(near(min, 0.25) && near(max, 0.25));
    }
    let s = setting(&shim(0.01), 1, Some(Available::List(vec![0.20, 0.25, 0.30])));
    assert!(s.choices.iter().all(|c| c.misses_by.is_some()), "{s:?}");
    assert!(near(s.choices[1].misses_by.unwrap(), 0.01));
    assert_eq!(s.best_choice, Some(1));
    assert!(matches!(s.values, Fixed::TooWide { closest, by } if near(closest, 0.25) && near(by, 0.01)), "{s:?}");
}

/// #36606: 0.50 ±0.40 is 0.80 wide and has 0.60 to stay in, so at any nominal value it passes a
/// limit by at least 0.10.
#[test]
fn no_shift_fixes_a_gap_that_is_too_wide() {
    let s = study(vec![Variable::new("Gap", 0.5, Limits::symmetric(0.4))], &[1.0], Some(0.2), Some(0.8));
    assert!(matches!(setting(&s, 0, None).values, Fixed::TooWide { closest, by } if near(closest, 0.5) && near(by, 0.1)));
    let Solution::Tolerance(Allowance::Between { lower: Some(lower), upper: Some(upper) }) = solve(&s, 0, 0, &Find::Tolerance).unwrap() else {
        panic!()
    };
    assert!(near(lower, -0.3) && near(upper, 0.3));
}

/// A screw set in each assembly: the gap is 0.1 to 0.9 and must become 0.45 to 0.55. ±0.01 of
/// setting error leaves 0.46 to 0.54, so it takes from 0.9 - 0.54 down to 0.1 - 0.46.
#[test]
fn travel_grows_with_the_setting_error() {
    let at = |error: f64| {
        let variables = vec![Variable::new("Gap", 0.5, Limits::symmetric(0.4)), Variable::new("Screw", 5.0, Limits::symmetric(error))];
        match solve(&study(variables, &[1.0, -1.0], Some(0.45), Some(0.55)), 0, 1, &Find::Travel).unwrap() {
            Solution::Travel(t) => t,
            other => panic!("{other:?}"),
        }
    };
    let Travel::Between { from, to } = at(0.01) else { panic!() };
    assert!(near(from, -0.36) && near(to, 0.36), "{from} {to}");
    assert!(matches!(at(0.07), Travel::TooWide { by } if near(by, 0.02)));
    let Solution::Travel(t) = solve(&shim(0.0), 0, 1, &Find::Travel).unwrap() else { panic!() };
    assert_eq!(t, Travel::NotNeeded);
}

#[test]
fn a_refusal_names_the_row() {
    let said = |s: &Study, variable: usize, find: &Find| solve(s, 0, variable, find).unwrap_err().to_string();
    let mut s = shim(0.0);
    s.variables.push(Variable::new("Lid", 1.0, Limits::default()));
    assert_eq!(said(&s, 2, &Find::Travel), "variables[2] (`Lid`): closing_dimensions[0] (`Play`) does not depend on it");
    match &mut s.closing_dimensions[0].equation {
        Equation::Linear(linear) => linear.terms.extend([0.1, 0.2, -0.3].map(|coefficient| Term { variable: 2, coefficient })),
    }
    assert_eq!(said(&s, 2, &Find::Tolerance), "variables[2] (`Lid`): closing_dimensions[0] (`Play`) does not depend on it");
    assert_eq!(said(&s, 3, &Find::Travel), "`solve`: the study has no such variable or closing dimension");
    s.closing_dimensions[0].requirement = None;
    assert_eq!(said(&s, 1, &Find::Travel), "closing_dimensions[0] (`Play`): `requirement` is needed to solve for a variable");

    let steps = |from: f64, to: f64, step: f64| Available::Steps { from, to, step };
    for (available, why) in [
        (Available::List(vec![]), "`values` must contain at least 1 value"),
        (Available::List(vec![0.0; MAX_CHOICES + 1]), "at most 1000 values can be tried"),
        (Available::List(vec![0.0, f64::NAN]), "values[1] must be finite"),
        (steps(0.0, f64::INFINITY, 1.0), "`from`, `to` and `step` must be finite"),
        (steps(0.0, 1.0, 0.0), "`step` must be > 0"),
        (steps(1.0, 0.0, 0.1), "`from` must be <= `to`"),
        (steps(0.0, 1.0, 1e-320), "at most 1000 values can be tried"),
        (steps(-1e308, 1e308, 1.0), "at most 1000 values can be tried"),
        (steps(0.0, 1000.0, 1.0), "at most 1000 values can be tried"),
    ] {
        assert_eq!(said(&shim(0.0), 1, &Find::Setting { available: Some(available) }), format!("`solve.available`: {why}"));
    }
    assert_eq!(setting(&shim(0.0), 1, Some(steps(1.0, 1000.0, 1.0))).choices.len(), 1000);
}

/// Every answer goes back into `evaluate`: it passes there, and a hair past it fails.
#[test]
fn answers_hold_when_put_back_into_the_study() {
    let mut state = 7_u64;
    let mut draw = |range: u64| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) % range) as f64
    };
    let (mut settings, mut tolerances, mut travels) = (0, 0, 0);
    for _ in 0..3_000 {
        let variables: Vec<_> = (0..4).map(|i| Variable::new(format!("v{i}"), draw(9_000) / 100.0, Limits::symmetric(draw(30) / 100.0))).collect();
        let coefficients: Vec<_> = (0..4).map(|_| (draw(20) + 1.0) / 10.0 * if draw(2) == 0.0 { -1.0 } else { 1.0 }).collect();
        let mut s = study(variables, &coefficients, None, None);
        let nominal = s.closing_dimensions[0].equation.closing(&s.variables).unwrap().nominal;
        let (min, max) = (nominal - draw(150) / 100.0, nominal + draw(150) / 100.0);
        s.closing_dimensions[0].requirement = Some(Requirement { min: Some(min), max: Some(max) });
        let passes = |nominal: f64, limits: Limits| {
            let mut s = s.clone();
            (s.variables[3].nominal, s.variables[3].limits) = (nominal, limits);
            evaluate(&s).unwrap()[0].violations.is_empty()
        };
        let own = s.variables[3].clone();
        if let Fixed::Between { min: Some(min), max: Some(max) } = setting(&s, 3, None).values {
            settings += 1;
            assert!(passes(min, own.limits) && passes(max, own.limits), "{s:?}");
            assert!(!passes(min - 1e-9, own.limits) && !passes(max + 1e-9, own.limits), "{s:?}");
            assert_eq!(solve(&s, 0, 3, &Find::Travel).unwrap(), Solution::Travel(Travel::NotNeeded));
        }
        if let Solution::Tolerance(Allowance::Between { lower: Some(lower), upper: Some(upper) }) = solve(&s, 0, 3, &Find::Tolerance).unwrap() {
            tolerances += 1;
            assert!(passes(own.nominal, Limits { lower, upper }), "{s:?}");
            assert!(!passes(own.nominal, Limits { lower: lower - 1e-9, upper }) && !passes(own.nominal, Limits { lower, upper: upper + 1e-9 }));
        }
        if let Solution::Travel(Travel::Between { from, to }) = solve(&s, 0, 3, &Find::Travel).unwrap() {
            travels += 1;
            // The others at one end of their worst case each: one end of the way serves, and no less.
            for at_max in [false, true] {
                let mut fixed = s.clone();
                for (v, c) in fixed.variables.iter_mut().zip(&coefficients).take(3) {
                    v.nominal += if (*c > 0.0) == at_max { v.limits.upper } else { v.limits.lower };
                    v.limits = Limits::default();
                }
                let passes = |x: f64| {
                    let mut s = fixed.clone();
                    s.variables[3].nominal = x;
                    evaluate(&s).unwrap()[0].violations.is_empty()
                };
                let (end, less) = if (coefficients[3] > 0.0) == at_max { (from, from + 1e-9) } else { (to, to - 1e-9) };
                assert!(passes(end) && !passes(less), "{fixed:?}");
            }
        }
    }
    assert!(settings > 300 && tolerances > 300 && travels > 300, "{settings} {tolerances} {travels}");
}
