use super::*;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert!(bodies.len() == 1 && bodies[0]["name"] == "A" && bodies[0]["faces"] == faces, "{when}: {m}");
    assert!(rel(bodies[0]["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {m}");
}

/// The warning of the feature `name`, empty where it has none.
fn warning(s: &Session, name: &str) -> String {
    let fillet = s.model.results.iter().find(|r| r.name == name).expect("the fillet");
    assert!(fillet.error.is_none(), "{:?}", fillet.error);
    fillet.warning.clone().unwrap_or_default()
}

/// #37198: `fillet-leaves-narrow-round-sharp-0.69.0.sc`, saved by SolidCraft 0.69.0, is a bar with a
/// fillet of radius 2.4 (Fillet1) on two edges of its end: the leaning side's and the arc's over it.
/// The leaning side's round takes the arc's edge whole, and a round of both does not build at that
/// size: the volume is the one 0.69.0 gave for the leaning side's edge alone.
///
/// The design opens as saved with nothing to say. Built again, it is the same part, and the fillet
/// says that the arc's edge is not rounded.
#[test]
fn a_fillet_0_69_0_built_without_one_of_its_edges_opens_and_builds_as_saved() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-leaves-narrow-round-sharp-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let one_edge_rounded = 24587.698588929587;
    holds(&mut s, "shown as saved", one_edge_rounded, 11);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    holds(&mut s, "built again", one_edge_rounded, 11);
    let why = warning(&s, "Fillet1");
    assert!(why.contains("was removed by the larger round, so it is not rounded"), "{why}");
}

/// #37198: `fillet-leaves-narrow-round-sharp-0.70.0.sc`, saved by SolidCraft 0.70.0, is a bar of the
/// same kind with a fillet of radius 3.521 on the same two edges. 0.69.0 refused that fillet; 0.70.0
/// rounds only the leaning side's edge and leaves the arc's sharp.
///
/// The design opens as saved, the note says A came out differently, and Undo shows both edges rounded:
/// 60409.920090704465 mm³, the volume of the bar whose end was rounded all along that side before its
/// upper corner was cut off. The fillet no longer warns that an edge is not rounded.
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
    assert!(s.model.results.iter().all(|r| r.warning.is_none()), "{:?}", s.model.results);
}
