use super::*;
use solidcraft_derive::json;

/// The volumes of the design's bodies.
fn volumes(s: &mut Session) -> Vec<f64> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
}

/// tangency-labs/solidcraft#38848: the common part of a cylinder of radius 7.006 and one 0.000005
/// thinner that crosses it at a right angle, its axis 0.000005 off. It is 1834.039415 mm3
/// (4 times the integral of the product of the two half widths); the kernel missed that the walls
/// cross and gave the first cylinder whole, 9259.521, without a message. The operation gives the
/// common part or is refused, and leaves the design as it was.
#[test]
fn the_common_part_of_crossing_cylinders_is_never_the_whole_first_one() {
    let height = 60.04798011656453;
    let mut s = Session::default();
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -30.023990058282266], "axis": [0, 0, 1], "radius": 7.006, "height": height, "body_name": "A"}),
    );
    let base = [-4.9708588704679664e-6, -30.023990058282266, 0.0];
    run(&mut s, "solid.cylinder", json!({"base": base, "axis": [0, 1, 0], "radius": 7.005995029141132, "height": height, "body_name": "B"}));
    let before = volumes(&mut s);
    let done = s.execute("solid.combine", &json!({"target": "A", "tools": ["B"], "operation": "intersect"}));
    let after = volumes(&mut s);
    match done {
        Ok(_) => assert!(after.len() == 1 && (after[0] - 1834.039415).abs() < 1e-3, "{after:?}"),
        Err(e) => assert_eq!(after, before, "the design is as it was: {e}"),
    }
}

/// `crossing-cylinders-common-part-0.71.0.sc`: the common part above, saved by the 0.71.0 release
/// CLI as the whole first cylinder. Opened, that is shown and kept, and the rebuild says the step
/// does not give it any more.
#[test]
fn a_common_part_0_71_0_saved_as_the_whole_first_cylinder_is_shown_as_saved_and_reported() {
    let saved = 9259.521446553263;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/crossing-cylinders-common-part-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({ "path": path }));
    let shown = volumes(&mut s);
    assert!(shown.len() == 1 && (shown[0] - saved).abs() < 1e-6, "shown as 0.71.0 saved it: {shown:?}");
    let said = s.settle_recheck(true).join(" ");
    let kept = volumes(&mut s);
    assert!(kept.iter().any(|v| (v - saved).abs() < 1e-6), "the saved body is kept: {kept:?}, {said}");
    assert!(said.contains("no longer builds"), "{said} | {kept:?}");
}
