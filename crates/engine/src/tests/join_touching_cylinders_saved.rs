use super::*;

/// #37969: `join-touching-cylinders-0.70.0.sc`, saved by SolidCraft 0.70.0, joins two cylinders of
/// radius 450 and height 1390 that overlap by 1e-6 mm, and holds only one of them, pi * 450² * 1390
/// mm³. The design opens as saved; rechecked, the join says that it lost material, and Undo gives both
/// cylinders back.
///
/// Test change (r45): 0.000001 mm is a tenth of scx's resolution, so the two only touch along a line and stay
/// two bodies, each whole. No step fails; the note names the cylinder that the saved design lacked.
#[test]
fn a_join_that_lost_a_cylinder_in_0_70_0_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-touching-cylinders-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let one = std::f64::consts::PI * 450.0 * 450.0 * 1390.0;
    assert_eq!(bodies.len(), 1);
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), one) < 1e-9, "opened as saved: {m}");
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}, said: {said}", s.model.results);
    assert!(said.contains("A (1) (") && said.contains("was not in the design when it was saved"), "{said}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let volumes: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    assert_eq!(volumes.len(), 2, "{m}");
    assert!(volumes.iter().all(|v| rel(*v, one) < 1e-9), "{volumes:?}, each {one}");
}
