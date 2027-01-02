use super::*;

/// The value found and whether it will do, and how many values it took, for a result that is `f` of
/// the value (none where it fails), between `ends` in steps of `step`.
fn search(ends: [f64; 2], step: Option<f64>, target: f64, f: impl Fn(f64) -> Option<f64>) -> (Option<f64>, bool, usize) {
    let size = step.unwrap_or(FINEST);
    let mut tried = Vec::new();
    let nearest = step.map_or(target.abs() * 1e-3, |_| f64::INFINITY);
    let search = Search { ends: ends.map(|end| (end / size).round() as i64), tolerance: target.abs() * 1e-5, nearest };
    let found = search.run(|k| {
        tried.push(k as f64 * size);
        Ok(f(k as f64 * size).map(|result| result - target))
    });
    let found = found.unwrap_or_else(|e| panic!("{e}"));
    (found.best.map(|at| tried[at]), found.reached, tried.len())
}

fn near(value: Option<f64>, wanted: f64, by: f64) -> bool {
    value.is_some_and(|value| (value - wanted).abs() <= by)
}

#[test]
fn a_few_tries_find_the_value() {
    // In a straight line, cubed, one over it, and falling.
    let (value, reached, tries) = search([0.5, 5.0], None, 900.0, |x| Some(100.0 + 600.0 * x));
    assert!(reached && tries == 3 && near(value, 800.0 / 600.0, 1e-5), "{value:?} in {tries}");
    let (value, reached, tries) = search([1.0, 100.0], None, 27_000.0, |x| Some(x * x * x));
    assert!(reached && tries <= 15 && near(value, 30.0, 1e-3), "{value:?} in {tries}");
    let (value, reached, tries) = search([0.1, 50.0], None, 4.0, |x| Some(1.0 / x));
    assert!(reached && tries <= 20 && near(value, 0.25, 1e-4), "{value:?} in {tries}");
    let (value, reached, tries) = search([0.0, 10.0], None, 40.0, |x| Some(100.0 - x * x));
    assert!(reached && tries <= 10 && near(value, 60.0_f64.sqrt(), 1e-3), "{value:?} in {tries}");
    // Too small a value for its last digits to come within the tolerance.
    let (value, reached, tries) = search([0.001, 0.01], None, 100.0 / 3.0, |x| Some(1e4 * x));
    assert!(reached && tries <= 20 && near(value, 0.003333, 1e-9), "{value:?} in {tries}");
    // An end that gives the target is the answer.
    assert_eq!(search([2.0, 5.0], None, 4.0, |x| Some(2.0 * x)), (Some(2.0), true, 1));
}

#[test]
fn a_step_gives_the_nearest_multiple() {
    // 1.34 gives it: 1.3 is nearer than 1.4, and 1.36 is nearer to 1.4.
    let (value, reached, _) = search([0.0, 5.0], Some(0.1), 134.0, |x| Some(100.0 * x));
    assert!(reached && near(value, 1.3, 1e-9), "{value:?}");
    let (value, reached, _) = search([0.0, 5.0], Some(0.1), 136.0, |x| Some(100.0 * x));
    assert!(reached && near(value, 1.4, 1e-9), "{value:?}");
}

#[test]
fn a_target_out_of_reach_gives_the_nearest_value() {
    let (value, reached, tries) = search([1.0, 5.0], None, 9000.0, |x| Some(100.0 * x));
    assert!(!reached && tries == 9 && near(value, 5.0, 1e-9), "{value:?} in {tries}");
    assert!(!search([1.0, 5.0], Some(0.5), 9000.0, |x| Some(100.0 * x)).1);
    // The results jump over the target, and 190 is nearer than 100.
    let (value, reached, tries) = search([0.0, 8.0], None, 150.0, |x| Some(if x < 3.0 { 100.0 } else { 190.0 }));
    assert!(!reached && tries < MAX_TRIES && value.is_some_and(|value| value >= 3.0), "{value:?} in {tries}");
}

#[test]
fn values_that_fail_are_worked_around() {
    let fails_above = |limit: f64| move |x: f64| (x < limit).then_some(100.0 * x);
    // The target is just below where it starts to fail, and the first values above it all fail.
    let (value, reached, tries) = search([1.0, 10.0], None, 420.0, fails_above(4.4));
    assert!(reached && tries <= 15 && near(value, 4.2, 1e-3), "{value:?} in {tries}");
    // It fails before the target: the last value that holds.
    let (value, reached, _) = search([1.0, 10.0], None, 500.0, fails_above(4.4));
    assert!(!reached && near(value, 4.4, 0.02), "{value:?}");
    assert_eq!(search([1.0, 10.0], None, 500.0, |_| None), (None, false, 9));
}

#[test]
fn a_target_between_two_equal_ends_is_found() {
    let (value, reached, _) = search([0.0, 10.0], None, 20.0, |x| Some(x * (10.0 - x)));
    let value = value.unwrap_or_default();
    assert!(reached && (value * (10.0 - value) - 20.0).abs() < 1e-3, "{value}");
    // 24.9 is only reached close to the highest result, 25 at 5.
    let (value, reached, tries) = search([0.0, 12.0], None, 24.9, |x| Some(x * (10.0 - x)));
    let value = value.unwrap_or_default();
    assert!(reached && tries <= 20 && (value * (10.0 - value) - 24.9).abs() < 1e-3, "{value} in {tries}");
    let (value, reached, tries) = search([0.0, 12.0], None, 26.0, |x| Some(x * (10.0 - x)));
    assert!(!reached && tries <= 30 && near(value, 5.0, 0.05), "{value:?} in {tries}");
}
