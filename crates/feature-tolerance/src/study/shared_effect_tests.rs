use super::super::{ClosingDimension, ClosingResult, Equation, Limits, Linear, NormalSpread, Requirement, Shape, Term, evaluate};
use super::*;

fn part(name: &str, sigma: f64) -> Variable {
    let mut variable = Variable::new(name, 10.0, Limits::symmetric(0.1));
    variable.process = Process::Normal { mean: None, spread: NormalSpread::Sigma(sigma) };
    variable
}

fn effect(variables: &[usize], correlation: f64) -> SharedEffect {
    SharedEffect { variables: variables.to_vec(), correlation }
}

/// A of 0.02 mm and `sign` times B of `b`, with C of 0.01 mm in no equation.
fn pair(b: f64, sign: f64, shared_effects: Vec<SharedEffect>) -> Study {
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: sign }];
    Study {
        variables: vec![part("A", 0.02), part("B", b), part("C", 0.01)],
        closing_dimensions: vec![ClosingDimension {
            name: "Gap".into(),
            equation: Equation::Linear(Linear { terms }),
            requirement: Some(Requirement { min: Some(-0.05), max: None }),
        }],
        shared_effects,
        ..Study::default()
    }
}

fn result(study: &Study) -> ClosingResult {
    evaluate(study).unwrap().remove(0)
}

fn sigma(study: &Study) -> f64 {
    result(study).spread.unwrap().sigma
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-14, "{got}, not {want}");
}

/// `A - B` of 0.02 and 0.01 (#36592): `sqrt(4e-4 + 1e-4 - 2 r 2e-4)`, 0.022361 at 0 and 0.017321 at 0.5.
#[test]
fn a_shared_effect_narrows_a_difference() {
    close(sigma(&pair(0.01, -1.0, vec![])), 5e-4_f64.sqrt());
    close(sigma(&pair(0.01, -1.0, vec![effect(&[0, 1], 0.0)])), 5e-4_f64.sqrt());
    let half = pair(0.01, -1.0, vec![effect(&[1, 0], 0.5)]);
    close(sigma(&half), 3e-4_f64.sqrt());
    // 4e-4 - 1e-4 of 3e-4 is A's, 1e-4 - 1e-4 B's.
    let shares = result(&half).spread.unwrap().shares;
    assert_eq!(shares.iter().map(|s| s.variable).collect::<Vec<_>>(), [0, 1]);
    close(shares[0].share, 1.0);
    close(shares[1].share, 0.0);
}

/// Equal spreads that always go together leave nothing in a difference and 0.04 in a sum.
#[test]
fn equal_spreads_cancel_or_double() {
    let always = |sign| pair(0.02, sign, vec![effect(&[0, 1], 1.0)]);
    let difference = result(&always(-1.0)).spread.unwrap();
    assert_eq!((difference.sigma, difference.failures.unwrap().outside), (0.0, 0.0));
    close(sigma(&always(1.0)), 0.04);
}

#[test]
fn the_worst_case_reads_no_shared_effect() {
    let alone = result(&pair(0.02, -1.0, vec![]));
    for correlation in [-0.5, 0.3, 1.0] {
        let r = result(&pair(0.02, -1.0, vec![effect(&[0, 1, 2], correlation)]));
        assert_eq!((&r.closing, &r.violations), (&alone.closing, &alone.violations));
        assert_ne!(r.spread, alone.spread);
    }
    assert_eq!(alone.violations.len(), 1, "0 to -0.2 passes -0.05");
}

/// An effect on a variable outside the equation leaves the closing dimension as it was.
#[test]
fn only_variables_of_the_equation_count() {
    let alone = result(&pair(0.01, -1.0, vec![])).spread.unwrap();
    let other = result(&pair(0.01, -1.0, vec![effect(&[1, 2], 0.9)])).spread.unwrap();
    close(other.sigma, alone.sigma);
    close(other.range.min, alone.range.min);
    assert_eq!(other.shares.len(), 2);
}

#[test]
fn a_refused_effect_names_its_row() {
    let said = |study: &Study| evaluate(study).unwrap_err().to_string();
    for (effects, why) in [
        (vec![effect(&[0], 0.5)], "shared_effects[0]: `variables` must name at least 2 variables"),
        (vec![effect(&[0, 9], 0.5)], "shared_effects[0]: variables[1]: the study has no such variable"),
        (vec![effect(&[0, 1, 0], 0.5)], "shared_effects[0]: variables[2]: `A` is named twice"),
        (vec![effect(&[0, 1], 1.01)], "shared_effects[0]: `correlation` must be from -1 to 1"),
        (vec![effect(&[0, 1], f64::NAN)], "shared_effects[0]: `correlation` must be from -1 to 1"),
        (vec![effect(&[0, 1], 0.5), effect(&[1, 2, 0], 0.5)], "shared_effects[1]: shared_effects[0] already gives the correlation of `B` and `A`"),
        (vec![effect(&[0, 1], 0.5); MAX_SHARED_EFFECTS + 1], "`shared_effects` accepts at most 1024 items"),
    ] {
        assert_eq!(said(&pair(0.01, -1.0, effects)), why);
    }
    // Three parts cannot all oppose each other.
    let opposed = said(&pair(0.01, -1.0, vec![effect(&[0, 1, 2], -0.9)]));
    assert!(opposed.starts_with("`shared_effects`: no parts can vary like this: the correlations of variables["), "{opposed}");
    assert!(opposed.ends_with("contradict the others"), "{opposed}");

    let mut study = pair(0.01, -1.0, vec![effect(&[0, 1], 0.5)]);
    for process in [Process::LimitsOnly, Process::Bounded { shape: Shape::Uniform, min: None, max: None }] {
        study.variables[1].process = process;
        assert_eq!(said(&study), "shared_effects[0]: variables[1]: `B` needs a `process` of kind `normal` to vary together with others");
    }
}
