use super::*;

/// Each body's name, volume and number of faces, in any order (a body kept as saved goes last).
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `cone-round-offset-slit-0.70.0.sc`, saved by SolidCraft 0.70.0 (#13802, #16349): a cone of radius
/// 20 to 16, 120 high, less all of it past x = 8 and y = 0, its top edge rounded 1 and the round
/// offset 0.05 inwards. Taking the round off left an edge with the wall on both its sides, and
/// 0.70.0 put the round back beside it with a piece of its own, 6.76 mm³ too much. Opened, the
/// design is shown and kept as it was saved, and says that it came out differently; Undo takes the
/// rebuild.
///
/// The rebuilt volume is that of the same cone rounded 1.05: the section at each height, a disc less
/// half its segment past x = 8, integrated over the wall and the round.
#[test]
fn cone_round_offset_slit_saved_by_0_70_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-round-offset-slit-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("C", 108664.54254538473, 8)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("C came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("C", 108657.78394162931, 7)]);
}
