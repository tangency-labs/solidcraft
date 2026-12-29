use super::*;

/// Each body's name, volume and number of faces, in any order.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && (g.1 - w.1).abs() < 1e-9 * w.1));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `slot-under-leaning-tool-lost-0.76.0.sc`, saved by SolidCraft 0.76.0 (#43586): a 24 x 6 x 24
/// block, its side y = 6 cut by an 8 x 14 tool from x = 15 and z = 10 to the top, whose face
/// stands 0.000019 under the side at x = 15 and leans by 0.0000003 rad, so 0.0000166 at x = 23.
/// 0.76.0 did not tell that face apart from the side and gave the block back whole, 6 faces,
/// saying the cut removes nothing. Opened, the design is shown and kept as it was saved, and says
/// that it came out differently; Undo takes the rebuild, with the slot: its floor and three walls,
/// 10 faces, and 14 x 8 x (0.000019 + 0.0000166) / 2 = 0.0019936 less.
#[test]
fn slot_under_a_leaning_tool_lost_saved_by_0_76_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/slot-under-leaning-tool-lost-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("A", 3456.0, 6)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("A", 3456.0 - 14.0 * 8.0 * (0.000019 + 0.0000166) / 2.0, 10)]);
}
