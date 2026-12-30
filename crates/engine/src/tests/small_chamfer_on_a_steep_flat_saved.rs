use super::*;

/// The part before its chamfer: the disc of radius 20.64 left of `x = 2.618 - 10.508 z / 35.36`,
/// integrated over `z` from 0 to 35.36.
const WHOLE: f64 = 19867.151301140;

/// What the chamfer takes off the one body.
#[track_caller]
fn taken(s: &mut Session, when: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "B" && bodies[0]["faces"] == 5, "{when}: {m}");
    WHOLE - bodies[0]["volume_mm3"].as_f64().unwrap()
}

/// #37468: `small-chamfer-on-a-steep-flat-0.69.0.sc`, saved by SolidCraft 0.69.0, is a cylinder of
/// radius 20.64 and height 35.36 cut off past a steep plane, its seam in the part cut away, and a
/// chamfer of 0.147 on the slanted edge. To first order the chamfer takes `0.147^2 / 2` times the
/// sine of the angle between the faces, along the edge: 0.3921. 0.69.0 took 0.4100.
///
/// The design opens as saved, the note says B came out differently, and Undo shows the chamfer at
/// its size.
#[test]
fn a_small_chamfer_0_69_0_made_too_wide_on_a_steep_flat_gets_its_size() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/small-chamfer-on-a-steep-flat-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = taken(&mut s, "shown as saved");
    assert!((saved - 0.409989).abs() < 1e-5, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    let kept = taken(&mut s, "kept as saved");
    assert!((kept - 0.409989).abs() < 1e-5, "kept as saved: {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let rebuilt = taken(&mut s, "rebuilt");
    assert!((rebuilt - 0.3921).abs() < 0.002, "rebuilt: {rebuilt}");
}
