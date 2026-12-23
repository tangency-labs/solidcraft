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
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #9267: `copied-hole-wall-piece-0.69.0.sc`, saved by SolidCraft 0.69.0, is a plate of 60 by 20 by 10 with a
/// hole of radius 5, a pattern that makes a second one, and a chamfer of 1 on the second hole's lower rim.
/// The chamfer's edge name was changed to the one an older kernel gave it, with the hole's wall split at a
/// blend that is gone (`F2:side@F3.1#[F9:blend(...)]`), as in the reporter's design. 0.69.0 didn't find that
/// edge, so the design holds the plate without the chamfer: `60 * 20 * 10 - 2 * 250 pi`.
///
/// Rebuilt, the chamfer is there. It takes a ring of `pi ((6 - z)^2 - 5^2)` at each height `z` up to 1,
/// `16 pi / 3` in all.
#[test]
fn a_chamfer_0_69_0_lost_on_a_copied_holes_rim_is_made() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/copied-hole-wall-piece-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Plate", 12000.0 - 500.0 * PI, 8)];
    holds(&mut s, "shown as saved", &saved);
    let error = |s: &Session| s.model.results.iter().find(|r| r.name == "Chamfer1").unwrap().error.clone();
    assert!(error(&s).is_some(), "0.69.0 refused Chamfer1: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Plate came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("Plate", 12000.0 - 500.0 * PI - 16.0 / 3.0 * PI, 9)]);
}

/// #35622: `merged-side-round-38e-9-0.69.0.sc` and its two neighbours, saved by SolidCraft 0.69.0,
/// are an outline 90 by 68.45 with a line up its middle, extruded whole to a height `H` of 6, with a
/// round of 1 on its bottom side's lower edge. The bottom side is two lines whose shared point is
/// 3.8e-8, 1e-6 or 1e-5 off straight, and 0.69.0 named the one side made of them after the
/// middle line (`F2:side:l7`), which is on no side. The side has the name of its own lines now, and
/// the saved edge still finds it when the height changes. In `merged-side-round-both-0.69.0.sc` the top side is
/// two such lines too (both 3.8e-8 off): 0.69.0 named both sides after the middle line and numbered them, and the
/// round is on `F2:side:l7#1`.
#[test]
fn a_round_on_a_side_0_69_0_named_after_the_line_between_its_two_lines_is_rebuilt() {
    for off in ["38e-9", "1e-6", "1e-5", "both"] {
        let file = format!("src/tests/fixtures/merged-side-round-{off}-0.69.0.sc");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(file);
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let volume = |height: f64| 90.0 * 68.45 * height - (1.0 - PI / 4.0) * 90.0;
        holds(&mut s, off, &[("Body1", volume(6.0), 7)]);
        run(&mut s, "parameters.change", json!({"name": "H", "expression": "5.5 mm"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{off}: {:?}", s.model.results);
        holds(&mut s, off, &[("Body1", volume(5.5), 7)]);
    }
}
