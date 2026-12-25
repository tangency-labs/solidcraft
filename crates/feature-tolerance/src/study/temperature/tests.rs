use super::*;
use crate::study::Term;

fn sized(name: &str, nominal: f64, tolerance: f64, expansion: f64) -> Variable {
    let mut v = Variable::new(name, nominal, Limits::symmetric(tolerance));
    v.thermal = Thermal { part: Some(format!("{name} part")), expansion: Some(expansion) };
    v
}

/// The bore and shaft of #36599, both given at 20 °C.
fn bore_and_shaft(tolerance: f64, requirement: Option<Requirement>) -> Study {
    let terms = vec![Term { variable: 0, coefficient: 1.0 }, Term { variable: 1, coefficient: -1.0 }];
    Study {
        variables: vec![sized("Bore", 100.0, tolerance, 12.0), sized("Shaft", 99.95, tolerance, 23.0)],
        closing_dimensions: vec![ClosingDimension { name: "Gap".into(), equation: Equation::Linear(Linear { terms }), requirement }],
    }
}

fn case(shared: Temperatures, parts: &[(&str, f64, f64)]) -> TemperatureCase {
    let parts = parts.iter().map(|&(part, min, max)| PartTemperature { part: part.into(), temperatures: Temperatures { min, max } }).collect();
    TemperatureCase { reference: DEFAULT_REFERENCE, shared, parts }
}

fn gap(study: &Study, case: &TemperatureCase) -> ClosingAt {
    evaluate_at(study, case).unwrap().closing_dimensions.remove(0)
}

const NOT_NEGATIVE: Option<Requirement> = Some(Requirement { min: Some(0.0), max: None });

/// With tolerances the limits grow too: at 70 °C the least gap is
/// 99.99 x 1.0006 - 99.96 x 1.00115 = -0.024960 and the largest 100.01 x 1.0006 - 99.94 x 1.00115 = 0.015075.
#[test]
fn limits_grow_with_the_dimension() {
    let r = gap(&bore_and_shaft(0.01, NOT_NEGATIVE), &case(Temperatures::fixed(70.0), &[]));
    assert!((r.min.value - (99.99 * 1.0006 - 99.96 * 1.00115)).abs() < 1e-12);
    assert!((r.max.value - (100.01 * 1.0006 - 99.94 * 1.00115)).abs() < 1e-12);
    let v = r.min.violation.unwrap();
    assert!(v.nominal_outside);
    // The hot shaft at its upper limit is the larger of two nearly equal causes.
    assert_eq!(v.causes.iter().map(|c| (c.variable, c.at)).collect::<Vec<_>>(), [(1, Limit::Upper), (0, Limit::Lower)]);
    assert!((r.min.variables[1].at(Limit::Upper) - 99.96 * 1.00115).abs() < 1e-12);
    // The least gap is 0.03 at 20 °C and falls by 99.96 x 23e-6 - 99.99 x 12e-6 a degree.
    let [crossing] = r.crossings.as_slice() else { panic!("{:?}", r.crossings) };
    assert!((crossing.temperature - (20.0 + 0.03 / (99.96 * 23e-6 - 99.99 * 12e-6))).abs() < 1e-8);
    assert!(crossing.violated_above);
}

/// At the crossing the limit is met; a hundredth of a degree further it is not.
#[test]
fn the_crossing_is_where_the_verdict_changes() {
    let study = bore_and_shaft(0.01, Some(Requirement { min: Some(0.0), max: Some(0.09) }));
    let r = gap(&study, &case(Temperatures::fixed(20.0), &[]));
    let [low, high] = r.crossings.as_slice() else { panic!("{:?}", r.crossings) };
    assert_eq!((low.limit, low.violated_above, high.limit, high.violated_above), (Limit::Lower, true, Limit::Upper, false));
    for (crossing, sign) in [(low, 1.0), (high, -1.0)] {
        let violated = |t: f64| {
            let r = gap(&study, &case(Temperatures::fixed(t), &[]));
            if crossing.limit == Limit::Lower { r.min.violation.is_some() } else { r.max.violation.is_some() }
        };
        assert!(!violated(crossing.temperature - sign * 0.01) && violated(crossing.temperature + sign * 0.01), "{crossing:?}");
    }
}

/// One range warms both parts together: 0.05 at 20 °C, -0.0049425 at 70 °C. With a range each the
/// shaft may be hot in a cold bore (100 - 100.0649425) and the other way round (100.06 - 99.95).
#[test]
fn a_shared_range_and_separate_ranges_differ() {
    let study = bore_and_shaft(0.0, NOT_NEGATIVE);
    let shared = gap(&study, &case(Temperatures { min: 20.0, max: 70.0 }, &[]));
    assert!((shared.min.value + 0.004_942_5).abs() < 1e-12 && (shared.max.value - 0.05).abs() < 1e-12);
    assert_eq!((&shared.min.temperatures, &shared.max.temperatures), (&vec![(Group::Shared, 70.0)], &vec![(Group::Shared, 20.0)]));

    let apart = gap(&study, &case(Temperatures::fixed(20.0), &[("Bore part", 20.0, 70.0), ("Shaft part", 20.0, 70.0)]));
    assert!((apart.min.value + 0.064_942_5).abs() < 1e-12 && (apart.max.value - 0.11).abs() < 1e-12);
    assert_eq!(apart.min.temperatures, [(Group::Part(0), 20.0), (Group::Part(1), 70.0)]);
    assert_eq!(apart.max.temperatures, [(Group::Part(0), 70.0), (Group::Part(1), 20.0)]);
    // From there a warmer bore helps, a cooler shaft too.
    let sides: Vec<_> = apart.crossings.iter().map(|c| (c.group, c.violated_above)).collect();
    assert_eq!(sides, [(Group::Part(0), false), (Group::Part(1), true)]);
}

/// Two variables of one part move together, so one of the same material cancels out.
#[test]
fn variables_of_one_part_share_its_temperature() {
    let mut study = bore_and_shaft(0.0, NOT_NEGATIVE);
    study.variables[1] = sized("Shaft", 100.0, 0.0, 12.0);
    study.variables[1].thermal.part = Some("Bore part".into());
    let r = gap(&study, &case(Temperatures::fixed(20.0), &[("Bore part", -40.0, 90.0)]));
    assert!(r.min.value.abs() < 1e-12 && r.max.value.abs() < 1e-12);
    assert_eq!((r.min.violation, r.crossings), (None, vec![]));
}

#[test]
fn a_refusal_names_the_row() {
    let hot = Temperatures::fixed(70.0);
    let said = |study: &Study, case: &TemperatureCase| evaluate_at(study, case).unwrap_err().to_string();
    let base = bore_and_shaft(0.0, None);
    let with = |change: &dyn Fn(&mut Variable)| {
        let mut study = base.clone();
        change(&mut study.variables[1]);
        said(&study, &case(hot, &[]))
    };
    assert_eq!(
        with(&|v| v.thermal.expansion = None),
        "variables[1] (`Shaft`): `expansion` is missing: give its coefficient of expansion in µm/(m·K)"
    );
    for bad in [f64::NAN, 1000.1, -1000.1] {
        assert_eq!(with(&|v| v.thermal.expansion = Some(bad)), "variables[1] (`Shaft`): `expansion` must be between -1000 and 1000 µm/(m·K)");
    }
    assert_eq!(with(&|v| v.thermal.part = Some(" ".into())), "variables[1] (`Shaft`): `part` must have 1 to 200 characters");
    assert_eq!(with(&|v| v.nominal = f64::NAN), "variables[1] (`Shaft`): `nominal` must be finite");

    let mut shrinking = base.clone();
    shrinking.variables[0].thermal.expansion = Some(-1000.0);
    assert!(said(&shrinking, &case(Temperatures::fixed(1500.0), &[])).starts_with("variables[0] (`Bore`): at the case's temperatures"));

    let bounds = "a temperature must be between -273.15 and 2000 °C";
    assert_eq!(said(&base, &case(Temperatures::fixed(-274.0), &[])), format!("`temperature`: {bounds}"));
    assert_eq!(said(&base, &case(Temperatures { min: 1.0, max: 0.0 }, &[])), "`temperature`: `min` must be <= `max`");
    assert_eq!(said(&base, &case(hot, &[("Bore part", 0.0, f64::INFINITY)])), format!("part_temperatures[0] (`Bore part`): {bounds}"));
    let twice = [("Bore part", 0.0, 1.0), ("Bore part", 0.0, 1.0)];
    assert_eq!(said(&base, &case(hot, &twice)), "part_temperatures[1] (`Bore part`): part_temperatures[0] gives the same part");
    assert_eq!(said(&base, &case(hot, &[("Lid", 0.0, 1.0)])), "part_temperatures[0] (`Lid`): no variable belongs to this part");
    let reference = TemperatureCase { reference: f64::NAN, ..case(hot, &[]) };
    assert_eq!(said(&base, &reference), "`reference_temperature` must be between -273.15 and 2000 °C");
}
