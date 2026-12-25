//! Seed ranges must not crash or wrap, including at the last representable seed.

use std::process::Command;

#[test]
fn overflowing_seed_range_is_an_error_not_a_panic() {
    let output =
        Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["fuzz", "--from", "18446744073709551615", "--count", "2"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("seed range exceeds u64::MAX"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn empty_seed_range_at_maximum_is_valid() {
    let output =
        Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["fuzz", "--from", "18446744073709551615", "--count", "0"]).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("0 seeds, 0 design steps,"));
}

#[test]
fn maximum_seed_runs_once_without_wrapping() {
    let output = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli"))
        .args(["fuzz", "--from", "18446744073709551615", "--count", "1", "--steps", "0", "--timeout", "0"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stdout).starts_with("1 seeds,"));
}

#[test]
fn a_count_or_other_number_that_is_not_a_whole_number_is_refused_instead_of_replaced_by_its_default() {
    // `--steps 0 --timeout 0` keep a run that is wrongly accepted short.
    for (flag, value) in [("--count", "1e3"), ("--count", "-1"), ("--from", "abc"), ("--jobs", "two"), ("--timeout", "1.5"), ("--steps", "x")] {
        let mut args = vec!["fuzz", "--count", "1", "--steps", "0", "--timeout", "0"];
        let at = args.iter().position(|a| *a == flag).unwrap_or(args.len());
        if at < args.len() {
            args[at + 1] = value;
        } else {
            args.extend([flag, value]);
        }
        let output = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}: {}", String::from_utf8_lossy(&output.stdout));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(&format!("fuzz: {flag} must be a whole number, 0 or more, not `{value}`")), "{args:?}: {stderr}");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_solidcraft-cli")).args(["fuzz-one", "1", "--steps", "many"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stdout));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("fuzz-one: --steps must be a whole number, 0 or more, not `many`"), "{stderr}");
}
