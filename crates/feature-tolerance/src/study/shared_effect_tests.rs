use super::super::{
    ClosingDimension, ClosingResult, EffectShare, Equation, Limits, Linear, NormalWidth, Process, Requirement, Shape, Term, evaluate,
};
use super::*;

fn seat(name: &str, sigma: f64) -> Variable {
    let mut variable = Variable::new(name, 10.0, Limits::symmetric(0.1));
    variable.process = Process::Normal { mean_offset: 0.0, width: NormalWidth::StdDev(sigma) };
    variable
}

fn effect(name: &str, sigma: f64, acts_on: &[(usize, f64)]) -> SharedEffect {
    SharedEffect { name: name.into(), std_dev: sigma, acts_on: acts_on.iter().map(|&(variable, factor)| ActsOn { variable, factor }).collect() }
}

/// Seat A of 0.02 mm and `sign` times seat B of `b`, with C of 0.01 mm in no equation.
fn seats(b: f64, sign: f64, shared_effects: Vec<SharedEffect>) -> Study {
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: sign }];
    Study {
        variables: vec![seat("A", 0.02), seat("B", b), seat("C", 0.01)],
        closing_dimensions: vec![ClosingDimension {
            name: "Offset".into(),
            equation: Equation::Linear(Linear { terms, constant: 0.0 }),
            requirement: Some(Requirement { min: Some(-0.05), max: None }),
        }],
        shared_effects,
        ..Study::default()
    }
}

fn clamping(sigma: f64) -> SharedEffect {
    effect("Same clamping", sigma, &[(0, 1.0), (1, 1.0)])
}

fn result(study: &Study) -> ClosingResult {
    evaluate(study).unwrap().remove(0)
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-14, "{got}, not {want}");
}

/// The concept's table (#36588): seats of 0.02 and 0.01 with a shared 0.01, which is a correlation of
/// `0.01^2 / (0.02 0.01)` = 0.5. A - B is `sqrt(3e-4)` = 0.017321, A + B `sqrt(7e-4)` = 0.026458, and
/// both 0.022361 when independent.
#[test]
fn a_shared_effect_cancels_in_a_difference_and_adds_up_in_a_sum() {
    for sign in [-1.0, 1.0] {
        close(result(&seats(0.01, sign, vec![])).spread.unwrap().sigma, 5e-4_f64.sqrt());
    }
    let difference = result(&seats(0.01, -1.0, vec![clamping(0.01)])).spread.unwrap();
    close(difference.sigma, 3e-4_f64.sqrt());
    assert_eq!(difference.effect_shares, [EffectShare { effect: 0, share: 0.0 }]);
    let sum = result(&seats(0.01, 1.0, vec![clamping(0.01)])).spread.unwrap();
    close(sum.sigma, 7e-4_f64.sqrt());
    // Of 7e-4, 3e-4 are A's own, none B's and `0.02^2` the clamping's.
    close(sum.shares[0].share, 3.0 / 7.0);
    close(sum.shares[1].share, 0.0);
    close(sum.effect_shares[0].share, 4.0 / 7.0);
}

/// Equal spreads that share everything (a correlation of 1) leave nothing in a difference and 0.04 in
/// a sum. An opposite factor turns the two around.
#[test]
fn equal_spreads_cancel_or_double() {
    let r = |sign, factor| result(&seats(0.02, sign, vec![effect("Setup", 0.02, &[(0, 1.0), (1, factor)])])).spread.unwrap();
    for (sign, factor) in [(-1.0, 1.0), (1.0, -1.0)] {
        let spread = r(sign, factor);
        assert_eq!((spread.sigma, spread.range.max - spread.range.min), (0.0, 0.0));
    }
    close(r(1.0, 1.0).sigma, 0.04);
    close(r(-1.0, -1.0).sigma, 0.04);
}

/// Beside C, evenly spread over 10 ±0.1, seats of 0.02 that share everything. In A - B + C the effect
/// cancels and the sum keeps the ends of C. In A + B + C neither seat has a spread of its own, but the
/// effect adds 0.04 without ends: `sqrt(0.04^2 + 0.1^2 / 3)`, three times it to each side.
#[test]
fn only_an_effect_that_cancels_leaves_the_ends_of_the_others() {
    let with_c = |sign: f64| {
        let mut study = seats(0.02, sign, vec![clamping(0.02)]);
        study.variables[2] = Variable::new("C", 10.0, Limits::symmetric(0.1));
        study.variables[2].process = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
        let terms = [1.0, sign, 1.0].iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
        // Less its nominal size, so that it is about 0.
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: -20.0 - 10.0 * sign });
        study.closing_dimensions[0].requirement = Some(Requirement { min: Some(-0.1), max: Some(0.1) });
        let spread = result(&study).spread.unwrap();
        assert_eq!(spread.shares.iter().take(2).map(|s| s.share).collect::<Vec<_>>(), [0.0, 0.0]);
        spread
    };
    let difference = with_c(-1.0);
    assert_eq!(difference.effect_shares, [EffectShare { effect: 0, share: 0.0 }]);
    close(difference.range.min, -0.1);
    close(difference.range.max, 0.1);
    assert_eq!(difference.failures.unwrap().outside, 0.0);

    let sum = with_c(1.0);
    let three_sigmas = 3.0 * (0.0016 + 0.01 / 3.0_f64).sqrt();
    close(sum.range.min, -three_sigmas);
    close(sum.range.max, three_sigmas);
    assert!(sum.failures.unwrap().outside > 0.0);
}

/// Seats that share everything, with factors of 0.1, 0.2 and -0.3 in the sum or in the effect, beside a
/// lid evenly spread over 10 ±0.1: the effect cancels on paper, so the sum keeps the ends of the lid.
#[test]
fn an_effect_that_cancels_on_paper_leaves_the_ends_of_the_others() {
    let with = |coefficients: [f64; 3], factors: [f64; 3]| {
        let mut study = seats(0.01, 1.0, vec![]);
        study.variables = ["A", "B", "C"].iter().zip(factors).map(|(name, factor)| seat(name, 0.02 * factor.abs())).collect();
        study.variables.push(Variable::new("Lid", 10.0, Limits::symmetric(0.1)));
        study.variables[3].process = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
        study.shared_effects = vec![effect("Setup", 0.02, &[(0, factors[0]), (1, factors[1]), (2, factors[2])])];
        let terms = coefficients.iter().chain(&[1.0]).enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
        // Less its nominal size, so that it is about 0.
        let constant = -10.0 * (coefficients.iter().sum::<f64>() + 1.0);
        study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant });
        study.closing_dimensions[0].requirement = Some(Requirement { min: Some(-0.1), max: Some(0.1) });
        result(&study).spread.unwrap()
    };
    let (alike, cancelling) = ([1.0; 3], [0.1, 0.2, -0.3]);
    for spread in [with(cancelling, alike), with(alike, cancelling)] {
        assert_eq!(spread.effect_shares, [EffectShare { effect: 0, share: 0.0 }]);
        close(spread.range.min, -0.1);
        close(spread.range.max, 0.1);
        assert_eq!(spread.failures.unwrap().outside, 0.0);
    }
    // 0.02 of a millionth is no rounding, and has no ends.
    let left = with([1.0, -0.999_999, 0.0001], [1.0, 1.0, 0.0001]);
    assert!(left.effect_shares[0].share > 0.0 && left.failures.unwrap().outside > 0.0);
}

/// Whatever effects share, all shares are positive and make up the whole.
#[test]
fn all_shares_add_up_to_one() {
    let effects = vec![
        effect("Clamping", 0.004, &[(0, 1.0), (1, 1.5), (2, 1.0)]),
        effect("Heat", 0.003, &[(1, -1.0), (0, 2.0)]),
        effect("Elsewhere", 0.003, &[(2, 1.0)]),
    ];
    for sign in [-1.0, 1.0, 2.5] {
        let spread = result(&seats(0.01, sign, effects.clone())).spread.unwrap();
        assert_eq!(spread.effect_shares.iter().map(|s| s.effect).collect::<Vec<_>>(), [0, 1], "the third acts on neither seat");
        let shares: Vec<f64> = spread.shares.iter().map(|s| s.share).chain(spread.effect_shares.iter().map(|s| s.share)).collect();
        assert!(shares.iter().all(|s| (0.0..=1.0).contains(s)), "{shares:?}");
        close(shares.iter().sum(), 1.0);
    }
}

/// Factors and coefficients other than 1. Seats of 0.05, 0.04 and 0.03 share 0.02 by 1.5, -2 and 0.5:
/// 0.03, -0.04 and 0.01 of them. For `2 A + B - 1.5 C` the effect is `0.02 (3 - 2 - 0.75)` = 0.005 and the
/// rest `4 0.0016 + 0 + 2.25 0.0008`: 0.008225. The covariances say the same: 0.013625 on their own,
/// less 0.0048 (A B) and 0.0018 (A C), plus 0.0012 (B C).
#[test]
fn factors_scale_and_turn_an_effect() {
    let mut study = seats(0.04, 1.0, vec![effect("Setup", 0.02, &[(0, 1.5), (1, -2.0), (2, 0.5)])]);
    study.variables = vec![seat("A", 0.05), seat("B", 0.04), seat("C", 0.03)];
    let terms = [2.0, 1.0, -1.5].iter().enumerate().map(|(variable, &coefficient)| Term { variable, coefficient }).collect();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    let spread = result(&study).spread.unwrap();
    close(spread.sigma, 0.008_225_f64.sqrt());
    close(spread.effect_shares[0].share, 0.000_025 / 0.008_225);
    close(spread.shares[1].share, 0.0);
}

/// Limits given as sizes leave the rounding of the nominal size in the spread: 10.03 less 10 is not
/// quite 0.03. An effect as large as the spread on paper still fits, and leaves nothing.
#[test]
fn the_rounding_of_a_size_is_no_spread() {
    let sized =
        |name: &str, nominal: f64, lower: f64, upper: f64| Variable::new(name, nominal, Limits { lower: lower - nominal, upper: upper - nominal });
    let mut study = seats(0.01, -1.0, vec![clamping(0.01)]);
    study.variables = vec![sized("A", 10.0, 9.97, 10.03), sized("B", 10.0, 9.97, 10.03)];
    assert!(study.variables[0].spread().unwrap().unwrap().sigma < 0.01, "the case no longer tests rounding");
    assert_eq!(result(&study).spread.unwrap().sigma, 0.0);

    // Two sizes that share all of their 0.1 never differ, so none is below 0.
    study.variables = vec![sized("A", 30.0, 29.7, 30.3), sized("B", 30.0, 29.7, 30.3)];
    study.shared_effects = vec![clamping(0.1)];
    study.closing_dimensions[0].requirement = Some(Requirement { min: Some(0.0), max: None });
    let spread = result(&study).spread.unwrap();
    assert_eq!((spread.sigma, spread.failures.unwrap().below), (0.0, 0.0));

    // A millionth of a mm more is still too much.
    study.shared_effects = vec![clamping(0.100_001)];
    assert!(evaluate(&study).unwrap_err().to_string().contains("larger than its whole spread"));
}

#[test]
fn the_worst_case_reads_no_shared_effect() {
    let alone = result(&seats(0.02, -1.0, vec![]));
    let shared = result(&seats(0.02, -1.0, vec![clamping(0.015)]));
    assert_eq!((&shared.closing, &shared.violations), (&alone.closing, &alone.violations));
    assert_ne!(shared.spread, alone.spread);
    assert_eq!(alone.violations.len(), 1, "0 to -0.2 passes -0.05");
}

/// 256 plates of 0.002 of which 0.001 is shared, the most a study holds:
/// `sqrt(256 (0.002^2 - 0.001^2) + 0.256^2)`.
#[test]
fn a_full_study_still_takes_a_shared_effect() {
    let all: Vec<(usize, f64)> = (0..256).map(|i| (i, 1.0)).collect();
    let mut study = seats(0.01, 1.0, vec![effect("Batch", 0.001, &all)]);
    study.variables = (0..256).map(|i| seat(&format!("Plate {i}"), 0.002)).collect();
    let terms = all.iter().map(|&(variable, coefficient)| Term { variable, coefficient }).collect();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: 0.0 });
    close(result(&study).spread.unwrap().sigma, (256.0 * 3e-6 + 0.256 * 0.256_f64).sqrt());
}

#[test]
fn a_refused_effect_names_its_row() {
    let said = |study: &Study| evaluate(study).unwrap_err().to_string();
    let large = "is larger than its whole spread, which includes it: give the effect a smaller `std_dev` or `factor`";
    for (effects, why) in [
        (vec![clamping(0.011)], format!("shared effect `Same clamping`: row 2: the shared part of `B` {large}")),
        // 0.008 and 0.007 make 0.01063 of B's 0.01, though each alone fits.
        (vec![clamping(0.008), effect("Heat", 0.007, &[(1, 1.0)])], format!("shared effect `Heat`: row 1: the shared part of `B` {large}")),
        (vec![clamping(0.01), clamping(0.0)], "shared effect `Same clamping`: shared effect 1 has the same name".into()),
        (vec![effect(" ", 0.01, &[(0, 1.0)])], "shared effect 1: `name` must not be empty".into()),
        (vec![clamping(-0.01)], "shared effect `Same clamping`: `std_dev` must be finite and >= 0".into()),
        (vec![clamping(f64::NAN)], "shared effect `Same clamping`: `std_dev` must be finite and >= 0".into()),
        (vec![effect("E", 0.01, &[])], "shared effect `E`: `acts_on` must name at least 1 variable".into()),
        (vec![effect("E", 0.01, &[(9, 1.0)])], "shared effect `E`: row 1: the variable is not defined in this study".into()),
        (vec![effect("E", 0.01, &[(0, 1.0), (0, 1.0)])], "shared effect `E`: row 2: `A` is named twice".into()),
        (vec![effect("E", 0.01, &[(0, 0.0)])], "shared effect `E`: row 1: `factor` must be finite and non-zero".into()),
        (vec![clamping(0.0); 257], "`shared_effects` accepts at most 256 items".into()),
    ] {
        assert_eq!(said(&seats(0.01, -1.0, effects)), why);
    }
    let mut study = seats(0.01, -1.0, vec![clamping(0.005)]);
    for process in [Process::LimitsOnly, Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 }] {
        study.variables[1].process = process;
        assert_eq!(said(&study), "shared effect `Same clamping`: row 2: `B` needs a normal `process`");
    }
}

#[test]
fn a_table_requires_finite_numbers_and_keeps_unrelated_spreads() {
    let mut study = seats(0.01, -1.0, vec![]);
    let independent = result(&study);
    for rho in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0] {
        // A and C share a source. C is absent from A - B, so B stays independent.
        study.correlation = Some(super::super::CorrelationTable { variables: vec![0, 2], matrix: vec![vec![1.0, rho], vec![rho, 1.0]] });
        if rho.is_finite() {
            let prediction = result(&study).spread.unwrap();
            close(prediction.sigma, independent.spread.as_ref().unwrap().sigma);
            assert_eq!(prediction.variance_terms.len(), 2);
        } else {
            assert!(evaluate(&study).unwrap_err().to_string().contains("finite"));
        }
    }
}

/// A + B - C has signed spreads 0.1, 0.2 and -0.3 on one source. Only the uniform
/// variable D remains. A real millionth of a mm left on that source has no ends.
#[test]
fn a_cancelled_correlation_keeps_the_uniform_limits() {
    let mut study = seats(0.2, 1.0, vec![]);
    let mut d = Variable::new("D", 0.0, Limits::symmetric(0.1));
    d.process = Process::FromLimits { shape: Shape::Uniform, sigma_level: 3.0 };
    study.variables = vec![seat("A", 0.1), seat("B", 0.2), seat("C", 0.3), d];
    study.correlation = Some(super::super::CorrelationTable { variables: vec![0, 1, 2], matrix: vec![vec![1.0; 3]; 3] });
    let terms = [1.0, 1.0, -1.0, 1.0].into_iter().enumerate().map(|(variable, coefficient)| Term { variable, coefficient }).collect();
    study.closing_dimensions[0].equation = Equation::Linear(Linear { terms, constant: -10.0 });
    study.closing_dimensions[0].requirement = Some(Requirement { min: Some(-0.1), max: Some(0.1) });

    let cancelled = result(&study).spread.unwrap();
    close(cancelled.sigma, 0.1 / 3.0_f64.sqrt());
    assert_eq!((cancelled.range.min, cancelled.range.max), (-0.1, 0.1));
    assert_eq!(cancelled.failures.unwrap().outside, 0.0);
    assert_eq!(cancelled.variance_terms.len(), 7);

    study.variables[2] = seat("C", 0.299_999);
    let left = result(&study).spread.unwrap();
    close(left.sigma, (0.01_f64 / 3.0 + 1e-12).sqrt());
    close(left.range.min, -3.0 * left.sigma);
    close(left.range.max, 3.0 * left.sigma);
    assert!(left.failures.unwrap().outside > 0.0);
}

/// Both the coefficient 100 - 99.9 and the spread (10.3 - 9.7) / 6 are 0.1 on paper.
#[test]
fn a_correlation_carries_rounding_from_coefficients_and_limits() {
    let mut study = seats(0.1, -1.0, vec![]);
    study.correlation = Some(super::super::CorrelationTable { variables: vec![0, 1], matrix: vec![vec![1.0; 2]; 2] });
    study.variables[0] = Variable::new("A", 10.0, Limits { lower: 9.7 - 10.0, upper: 10.3 - 10.0 });
    assert_eq!(result(&study).spread.unwrap().sigma, 0.0);

    study.variables[0] = seat("A", 1.0);
    let Equation::Linear(eq) = &mut study.closing_dimensions[0].equation;
    eq.terms[0].coefficient = 100.0;
    eq.terms.push(Term { variable: 0, coefficient: -99.9 });
    assert_eq!(result(&study).spread.unwrap().sigma, 0.0);
}

/// A and B cancel. C has its own independent source even though all three are in
/// the table. The rounding of A and B must never absorb C's variation.
#[test]
fn an_independent_table_member_survives_correlation_rounding() {
    let mut study = seats(0.02, -1.0, vec![]);
    study.variables[2] = seat("C", 1e-18);
    study.correlation = Some(super::super::CorrelationTable {
        variables: vec![0, 1, 2],
        matrix: vec![vec![1.0, 1.0, 0.0], vec![1.0, 1.0, 0.0], vec![0.0, 0.0, 1.0]],
    });
    let Equation::Linear(eq) = &mut study.closing_dimensions[0].equation;
    eq.terms.push(Term { variable: 2, coefficient: 1.0 });
    let spread = result(&study).spread.unwrap();
    assert_eq!(spread.sigma, 1e-18);
    assert_eq!(spread.variance_terms.len(), 4);
}

/// A and B cancel exactly. Sharing part or all of their source cannot change the
/// spread of C that remains. C may be the first pivot or the last variable.
#[test]
fn a_correlated_remainder_keeps_its_whole_spread() {
    let mut study = seats(0.02, -1.0, vec![]);
    study.variables[2] = seat("C", 1e-18);
    study.variables[0].draw_number = Some(2);
    study.variables[1].draw_number = Some(3);
    let Equation::Linear(eq) = &mut study.closing_dimensions[0].equation;
    eq.terms.push(Term { variable: 2, coefficient: 1.0 });
    for rho in [0.5, -0.5, 1.0] {
        study.correlation = Some(super::super::CorrelationTable {
            variables: vec![0, 1, 2],
            matrix: vec![vec![1.0, 1.0, rho], vec![1.0, 1.0, rho], vec![rho, rho, 1.0]],
        });
        for draw in [1, 4] {
            study.variables[2].draw_number = Some(draw);
            let spread = result(&study).spread.unwrap();
            assert!((spread.sigma / 1e-18 - 1.0).abs() < 1e-14, "rho {rho}, draw {draw}: {}", spread.sigma);
            assert_eq!(spread.variance_terms.len(), 6);
        }
    }
}

#[test]
fn a_difference_reports_both_cross_terms_once_with_their_sign() {
    let mut study = seats(0.01, -1.0, vec![]);
    study.correlation = Some(super::super::CorrelationTable { variables: vec![0, 1], matrix: vec![vec![1.0, 0.5], vec![0.5, 1.0]] });
    let spread = result(&study).spread.unwrap();
    close(spread.sigma, 0.0003_f64.sqrt());
    let terms = spread.variance_terms;
    assert_eq!(terms.len(), 3);
    assert_eq!((terms[0].variable, terms[0].other), (0, None));
    assert_eq!((terms[1].variable, terms[1].other), (1, None));
    close(terms[0].contribution, 0.0004);
    close(terms[1].contribution, 0.0001);
    assert!(matches!((terms[2].variable, terms[2].other), (0, Some(1)) | (1, Some(0))));
    close(terms[2].contribution, -0.0002);
}
