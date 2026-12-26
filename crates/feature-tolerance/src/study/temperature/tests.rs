use super::*;
use crate::study::Term;

fn sized(name: &str, nominal: f64, tolerance: f64, per_kelvin: f64) -> Variable {
    let mut v = Variable::new(name, nominal, Limits::symmetric(tolerance));
    v.expansion = Some(Expansion::PerKelvin(per_kelvin));
    v
}

/// The bore and shaft of #36599, both given at 20 °C.
fn bore_and_shaft(tolerance: f64, requirement: Option<Requirement>) -> Study {
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    Study {
        variables: vec![sized("Bore", 100.0, tolerance, 12e-6), sized("Shaft", 99.95, tolerance, 23e-6)],
        closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation: Equation::Linear(Linear { terms, constant: 0.0 }), requirement }],
    }
}

fn case(shared: Temperatures, others: &[(&[usize], f64, f64)]) -> TemperatureCase {
    let others = others.iter().map(|&(v, min, max)| OtherTemperature { variables: v.to_vec(), temperatures: Temperatures { min, max } }).collect();
    TemperatureCase { reference: DEFAULT_REFERENCE, shared, others }
}

fn gap(study: &Study, case: &TemperatureCase) -> ClosingAt {
    evaluate_at(study, case).unwrap().closing_dimensions.remove(0)
}

const COLD: Temperatures = Temperatures { min: 20.0, max: 20.0 };
const NOT_NEGATIVE: Option<Requirement> = Some(Requirement { min: Some(0.0), max: None });

/// With tolerances the limits grow too: at 70 °C the least gap is
/// 99.99 x 1.0006 - 99.96 x 1.00115 = -0.024960 and the largest 100.01 x 1.0006 - 99.94 x 1.00115 = 0.015075.
#[test]
fn limits_grow_with_the_dimension() {
    let r = gap(&bore_and_shaft(0.01, NOT_NEGATIVE), &case(Temperatures::fixed(70.0), &[]));
    assert!((r.min.value - (99.99 * 1.0006 - 99.96 * 1.00115)).abs() < 1e-12);
    assert!((r.max.value - (100.01 * 1.0006 - 99.94 * 1.00115)).abs() < 1e-12);
    // The bore grows by 0.06, the shaft by 0.1149425.
    let [(0, bore), (1, shaft)] = r.min.growth.as_slice() else { panic!("{:?}", r.min.growth) };
    assert!((bore - 0.06).abs() < 1e-12 && (shaft + 0.114_942_5).abs() < 1e-12);
    let v = r.min.violation.unwrap();
    assert!(v.nominal_outside);
    // The hot shaft at its upper limit is the larger of two nearly equal causes.
    assert_eq!(v.causes.iter().map(|c| (c.variable, c.at)).collect::<Vec<_>>(), [(1, Limit::Upper), (0, Limit::Lower)]);
    assert!((r.min.variables[1].at(Limit::Upper) - 99.96 * 1.00115).abs() < 1e-12);
    // The least gap is 0.03 at 20 °C and falls by 99.96 x 23e-6 - 99.99 x 12e-6 a degree, the
    // nominal one 0.05 and falls by 0.00109885.
    let [worst, nominal] = r.crossings.as_slice() else { panic!("{:?}", r.crossings) };
    assert_eq!((worst.nominal, worst.violated_above, nominal.nominal, nominal.violated_above), (false, true, true, true));
    assert!((worst.temperature - (20.0 + 0.03 / (99.96 * 23e-6 - 99.99 * 12e-6))).abs() < 1e-8);
    assert!((nominal.temperature - (20.0 + 0.05 / 0.001_098_85)).abs() < 1e-8);
}

/// At the crossing the limit is met; a hundredth of a degree further it is not.
#[test]
fn the_crossing_is_where_the_verdict_changes() {
    let study = bore_and_shaft(0.01, Some(Requirement { min: Some(0.0), max: Some(0.09) }));
    let r = gap(&study, &case(COLD, &[]));
    let worst: Vec<_> = r.crossings.iter().filter(|c| !c.nominal).collect();
    let [low, high] = worst.as_slice() else { panic!("{:?}", r.crossings) };
    assert_eq!((low.limit, low.violated_above, high.limit, high.violated_above), (Limit::Lower, true, Limit::Upper, false));
    for (crossing, sign) in [(low, 1.0), (high, -1.0)] {
        let violated = |t: f64| {
            let r = gap(&study, &case(Temperatures::fixed(t), &[]));
            if crossing.limit == Limit::Lower { r.min.violation.is_some() } else { r.max.violation.is_some() }
        };
        assert!(!violated(crossing.temperature - sign * 0.01) && violated(crossing.temperature + sign * 0.01), "{crossing:?}");
    }
}

/// One range warms both together: 0.05 at 20 °C, -0.0049425 at 70 °C. With a range each the shaft
/// may be hot in a cold bore (100 - 100.0649425) and the other way round (100.06 - 99.95).
#[test]
fn a_shared_range_and_separate_ranges_differ() {
    let study = bore_and_shaft(0.0, NOT_NEGATIVE);
    let shared = gap(&study, &case(Temperatures { min: 20.0, max: 70.0 }, &[]));
    assert!((shared.min.value + 0.004_942_5).abs() < 1e-12 && (shared.max.value - 0.05).abs() < 1e-12);
    assert_eq!((&shared.min.temperatures, &shared.max.temperatures), (&vec![(Group::Shared, 70.0)], &vec![(Group::Shared, 20.0)]));

    let apart = gap(&study, &case(COLD, &[(&[0], 20.0, 70.0), (&[1], 20.0, 70.0)]));
    assert!((apart.min.value + 0.064_942_5).abs() < 1e-12 && (apart.max.value - 0.11).abs() < 1e-12);
    assert_eq!(apart.min.temperatures, [(Group::Other(0), 20.0), (Group::Other(1), 70.0)]);
    assert_eq!(apart.max.temperatures, [(Group::Other(0), 70.0), (Group::Other(1), 20.0)]);
    // From there a warmer bore helps, a cooler shaft too.
    let sides: Vec<_> = apart.crossings.iter().filter(|c| !c.nominal).map(|c| (c.group, c.violated_above)).collect();
    assert_eq!(sides, [(Group::Other(0), false), (Group::Other(1), true)]);
}

/// A fixed length stands for no part: 1 + 100.06 - 100.0649425.
#[test]
fn a_fixed_length_does_not_grow() {
    let mut study = bore_and_shaft(0.0, NOT_NEGATIVE);
    let Equation::Linear(linear) = &mut study.closing_dimensions[0].equation;
    linear.constant = 1.0;
    assert!((gap(&study, &case(Temperatures::fixed(70.0), &[])).min.value - 0.995_057_5).abs() < 1e-12);
}

/// Two variables of one entry move together, so one of the same size and material cancels out.
#[test]
fn variables_of_one_entry_share_its_temperature() {
    let mut study = bore_and_shaft(0.0, NOT_NEGATIVE);
    study.variables[1] = sized("Shaft", 100.0, 0.0, 12e-6);
    let r = gap(&study, &case(COLD, &[(&[0, 1], -40.0, 90.0)]));
    assert!(r.min.value.abs() < 1e-12 && r.max.value.abs() < 1e-12);
    assert_eq!((r.min.violation, r.crossings), (None, vec![]));
}

/// A size that just meets its limit at 77 °F or 298.15 K meets it as at 25 °C.
#[test]
fn units_convert_and_their_rounding_is_no_violation() {
    let at = |unit: TemperatureUnit, value| Temperatures::fixed(unit.to_celsius(value));
    assert_eq!((at(TemperatureUnit::Celsius, 25.0), at(TemperatureUnit::Fahrenheit, 77.0)), (Temperatures::fixed(25.0), Temperatures::fixed(25.0)));
    let study = bore_and_shaft(0.0, Some(Requirement { min: Some(100.0 * 1.00006 - 99.95 * 1.000115), max: None }));
    for temperatures in [at(TemperatureUnit::Kelvin, 298.15), at(TemperatureUnit::Fahrenheit, 77.0)] {
        assert!((temperatures.min - 25.0).abs() < 1e-12);
        assert_eq!(gap(&study, &case(temperatures, &[])).min.violation, None);
    }
    for (unit, zero) in [(TemperatureUnit::Kelvin, 0.0), (TemperatureUnit::Fahrenheit, -459.67)] {
        assert_eq!(check(at(unit, zero)), Ok(()));
        assert_eq!(check(at(unit, zero - 0.01)), Err(TemperaturesRefusal::OutOfBounds));
    }
}

/// Missing data stops a case that differs from the reference temperature and no other. `none` is
/// a decision: the bore stays at 100 and the hot shaft is 100.0649425.
#[test]
fn missing_data_is_not_zero_growth() {
    let mut study = bore_and_shaft(0.0, NOT_NEGATIVE);
    study.variables[0].expansion = None;
    let cold = gap(&study, &case(COLD, &[]));
    assert!((cold.min.value - 0.05).abs() < 1e-12);
    assert_eq!(cold.crossings, [], "nothing is known of other temperatures");
    // The bore stays at the reference temperature here, but the case does not.
    for case in [case(Temperatures::fixed(70.0), &[]), case(COLD, &[(&[1], 20.0, 70.0)])] {
        let refused = evaluate_at(&study, &case).unwrap_err().to_string();
        assert_eq!(refused, "row 1 `Bore`: no expansion data. Enter a value or set it to `none`");
    }
    study.variables[0].expansion = Some(Expansion::None);
    let hot = gap(&study, &case(Temperatures::fixed(70.0), &[]));
    assert!((hot.min.value + 0.064_942_5).abs() < 1e-12);
}

#[test]
fn a_refusal_names_the_row() {
    let hot = Temperatures::fixed(70.0);
    let said = |study: &Study, case: &TemperatureCase| evaluate_at(study, case).unwrap_err().to_string();
    let base = bore_and_shaft(0.0, None);
    for bad in [f64::NAN, 23.0, -0.0011] {
        let mut study = base.clone();
        study.variables[1].expansion = Some(Expansion::PerKelvin(bad));
        let why = "row 2 `Shaft`: `per_k` must be between -0.001 and 0.001 per kelvin (12 µm/(m·K) is 0.000012)";
        assert_eq!(said(&study, &case(hot, &[])), why);
    }
    let mut shrinking = base.clone();
    shrinking.variables[0].expansion = Some(Expansion::PerKelvin(-0.001));
    assert!(said(&shrinking, &case(Temperatures::fixed(1500.0), &[])).starts_with("row 1 `Bore`: at the case's temperatures"));

    let bounds = "a temperature must be between -273.15 °C (absolute zero) and 2000 °C";
    assert_eq!(said(&base, &case(Temperatures::fixed(-274.0), &[])), format!("`temperature`: {bounds}"));
    assert_eq!(said(&base, &case(Temperatures { min: 1.0, max: 0.0 }, &[])), "`temperature`: `from` must be <= `to`");
    assert_eq!(said(&base, &case(hot, &[(&[0], 0.0, f64::INFINITY)])), format!("`other_temperatures`, entry 1: {bounds}"));
    assert_eq!(said(&base, &case(hot, &[(&[], 0.0, 1.0)])), "`other_temperatures`, entry 1: `variables` must name at least 1 variable");
    assert_eq!(said(&base, &case(hot, &[(&[2], 0.0, 1.0)])), "`other_temperatures`, entry 1: the study has no such variable");
    let twice = "`other_temperatures`, entry 2: entry 1 already gives a temperature for `Bore`";
    assert_eq!(said(&base, &case(hot, &[(&[0], 0.0, 1.0), (&[1, 0], 0.0, 1.0)])), twice);
    let reference = TemperatureCase { reference: f64::NAN, ..case(hot, &[]) };
    assert_eq!(said(&base, &reference), format!("`reference_temperature`: {bounds}"));
}
