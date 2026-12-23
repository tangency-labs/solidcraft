use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "A" && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m}");
}

/// The bar of `fillet-leaves-narrow-round-sharp-0.69.0.sc` before its fillet: at each height its side is
/// at `y` and its end at `x`, and it starts at y = -4 and x = -15. The side leans from (y, z) =
/// (-0.85, 9) to (19.15, 30), follows an arc of radius 4.35 about (16, 33) to (20.35, 33) and goes on
/// upright to 56. The end is at 15 up to 32, leans back by 5 up to 37 and is at 10 above.
fn bar() -> f64 {
    let arc = |z: f64| (20.0 + (4.35_f64 * 4.35 - (z - 33.0) * (z - 33.0)).sqrt()) * if z <= 32.0 { 30.0 } else { 62.0 - z };
    // Simpson's rule on each stretch of the arc
    let simpson = |a: f64, b: f64| {
        let n = 2000;
        let step = (b - a) / f64::from(n);
        let weight = |i: i32| if i == 0 || i == n { 1.0 } else { f64::from(2 + 2 * (i % 2)) };
        (0..=n).map(|i| weight(i) * arc(a + step * f64::from(i))).sum::<f64>() * step / 3.0
    };
    let leaning = 30.0 * 21.0 * (3.15 + 23.15) / 2.0;
    let upright = 24.35 * (4.0 * (29.0 + 25.0) / 2.0 + 19.0 * 25.0);
    leaning + simpson(30.0, 32.0) + simpson(32.0, 33.0) + upright
}

/// #37198: `fillet-leaves-narrow-round-sharp-0.69.0.sc`, saved by SolidCraft 0.69.0, is a bar with a
/// fillet of radius 2.4 (Fillet1) on two edges of its end: the leaning side's and the arc's over it.
/// 0.69.0 made it without a word, but rounded only the leaning side's edge and left the arc's sharp:
/// the volume is the one it gave for the leaning side's edge alone.
///
/// The design opens as saved, the note says A came out differently, and Undo shows the bar without
/// the fillet, which is refused and names the arc's edge.
#[test]
fn a_fillet_0_69_0_left_an_edge_of_sharp_is_refused_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-leaves-narrow-round-sharp-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let one_edge_rounded = 24587.698588929587;
    holds(&mut s, "shown as saved", one_edge_rounded, 11);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    holds(&mut s, "kept as saved", one_edge_rounded, 11);
    run(&mut s, "edit.undo", json!({}));
    let fillet = s.model.results.iter().find(|r| r.name == "Fillet1").expect("the fillet");
    let why = fillet.error.clone().unwrap_or_default();
    assert!(why.contains("larger than the faces beside its edges allow, at the edge at (15.000, 19.825, 30.928)"), "{why}");
    holds(&mut s, "rebuilt", bar(), 10);
}

/// #37198: `fillet-leaves-narrow-round-sharp-0.70.0.sc`, saved by SolidCraft 0.70.0, is a bar of the
/// same kind with a fillet of radius 3.521 on the same two edges. 0.69.0 refused that fillet; 0.70.0
/// rounds only the leaning side's edge and leaves the arc's sharp.
///
/// The design opens as saved, the note says A came out differently, and Undo shows both edges rounded:
/// 60409.920090704465 mm³, the volume of the bar whose end was rounded all along that side before its
/// upper corner was cut off.
#[test]
fn a_fillet_0_70_0_left_an_edge_of_sharp_rounds_both_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-leaves-narrow-round-sharp-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let one_edge_rounded = 60417.61143438853;
    holds(&mut s, "shown as saved", one_edge_rounded, 11);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    holds(&mut s, "kept as saved", one_edge_rounded, 11);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 60409.920090704465, 12);
}
