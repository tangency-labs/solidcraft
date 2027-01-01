use super::*;

fn record() -> solidcore_record::brep::Brep {
    crate::box_solid(solidcore_record::Vec3::ZERO, solidcore_record::Vec3::new(1.0, 2.0, 3.0)).unwrap().record().clone()
}

fn call(op: &'static str, inputs: &[u64], outputs: Result<Vec<u64>, String>) -> Event {
    Event::Call { op, inputs: inputs.to_vec(), params: json!({}), outputs, code: None }
}

/// The case keeps the failing call and the calls that made its operands, back to the records
/// they started from, and leaves out what the failing call does not need.
#[test]
fn a_case_keeps_the_failing_call_and_what_made_its_operands() {
    let events = vec![
        Event::Import { id: 0, record: Box::new(record()), trusted: true, keeping_splines: false },
        Event::Import { id: 9, record: Box::new(record()), trusted: true, keeping_splines: false },
        call("copy", &[0], Ok(vec![1])),
        call("shell", &[9], Ok(vec![10])),
        call("fillet", &[1], Err("refused".into())),
    ];
    let case = of_failure(&events, "solid.fillet", "refused", "abc").unwrap();
    let entry: Value = serde_json::from_slice(&case.entry).unwrap();
    let ops: Vec<&str> = entry["calls"].as_array().unwrap().iter().map(|c| c["op"].as_str().unwrap()).collect();
    assert_eq!(ops, ["copy", "fillet"]);
    assert_eq!(entry["bodies"].as_object().unwrap().keys().collect::<Vec<_>>(), ["b0"]);
    assert_eq!(entry["records"], json!(case.bodies_name()));
}

/// A run that builds, or a failure that is no kernel call's, has no case.
#[test]
fn a_build_or_a_failure_outside_the_kernel_has_no_case() {
    assert_eq!(traced_case("solid.fillet", "abc", || Ok::<(), String>(())).unwrap_err(), "the operation builds now");
    assert!(traced_case("solid.fillet", "abc", || Err::<(), _>("bad input")).unwrap_err().contains("not a kernel operation's"));
}

/// The application's error names the design's feature and body; the case holds the kernel's own
/// error and none of the application's words (#19546: a report sends the case as written).
#[test]
fn a_case_holds_no_name_from_the_applications_error() {
    let events = vec![
        Event::Import { id: 0, record: Box::new(record()), trusted: true, keeping_splines: false },
        call("fillet", &[0], Err("the blend does not fit".into())),
    ];
    let error = "feature `Customer bracket` failed on body `Secret wall`: the blend does not fit";
    let case = of_failure(&events, "solid.fillet", error, "abc").unwrap();
    let entry: Value = serde_json::from_slice(&case.entry).unwrap();
    assert_eq!(entry["outcome"], json!({"ran": false, "kernel_error": "the blend does not fit"}));
    let mut records = String::new();
    std::io::Read::read_to_string(&mut flate2::read::GzDecoder::new(&case.bodies[..]), &mut records).unwrap();
    let text = format!("{}{records}", String::from_utf8_lossy(&case.entry));
    assert!(!text.contains("Customer bracket") && !text.contains("Secret wall"), "{text}");
}
