use super::*;

/// #37969: `join-touching-cylinders-0.70.0.sc`, saved by SolidCraft 0.70.0, joins two cylinders of
/// radius 450 and height 1390 that overlap by 1e-6 mm, and holds only one of them, pi * 450² * 1390
/// mm³. The design opens as saved; rechecked, the join says that it lost material, and Undo gives both
/// cylinders back.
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
    let refused = s.model.results.iter().find_map(|r| r.error.clone());
    assert!(refused.as_deref().is_some_and(|e| e.contains("the union lost material")), "{refused:?}, said: {said}");
    // the body stays as it was saved, and one Undo gives the two cylinders back, each whole
    for count in [1, 2] {
        let m = run(&mut s, "inspect.measure", json!({}));
        let volumes: Vec<f64> = m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
        assert_eq!(volumes.len(), count, "{m}");
        assert!(volumes.iter().all(|v| rel(*v, one) < 1e-9), "{volumes:?}, each {one}");
        if count == 1 {
            assert!(said.contains("no longer builds"), "{said}");
            run(&mut s, "edit.undo", json!({}));
        }
    }
}
