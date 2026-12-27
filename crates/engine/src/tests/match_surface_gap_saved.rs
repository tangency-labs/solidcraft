use super::*;

/// The area of the one body named `name`.
fn area_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let mut found = bodies.iter().filter(|b| b["name"] == name).map(|b| b["area_mm2"].as_f64().unwrap());
    let area = found.next().unwrap_or_else(|| panic!("no body {name}: {m}"));
    assert!(found.next().is_none(), "two bodies {name}");
    area
}

/// #35723: `match-surface-across-a-gap-0.69.0.sc`, saved by SolidCraft 0.69.0, holds an imported
/// flat sheet (Plate, a STEP file) whose edge at y = 0 is two lines, the second 1e-6 further out,
/// so the vertex between them lies half way between their ends. A flat patch 20 wide whose far side
/// is at y = 15 (Skin) is matched to both lines, coloured, and patterned once 20 up. A station of
/// the match falls between the two ends. 0.69.0 read it back somewhere else along the first line,
/// which folded the matched face over itself: 366.44 mm². This build reads it at that line's end
/// so the face is the flat rectangle, `20 · 15` less the second line's `10 · 1e-6`.
///
/// The folds lie in the rectangle's own plane, inside its outline, so the sheet covers the same
/// places before and after, and only its area tells them apart: both sheets are said to have come
/// out differently and are kept as saved, and Undo shows them flat. The colour is still on the
/// matched face.
#[test]
fn a_match_folded_across_a_gap_saved_by_0_69_0_is_rebuilt_flat() {
    let (saved, flat) = (366.4415, 20.0 * 15.0 - 10.0 * 1e-6);
    let red = [0xcc, 0x33, 0x00];
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/match-surface-across-a-gap-0.69.0.sc");
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    let holds = |s: &mut Session, when: &str, want: f64| {
        for name in ["Skin", "Skin (2)"] {
            let got = area_of(s, name);
            assert!((got - want).abs() < 1e-3, "{when}, {name}: {got} against {want}");
        }
        let state = s.model.state();
        let painted: Vec<_> = s.doc.face_colors(state.body("Skin").unwrap()).into_iter().map(|(_, look)| look.color).collect();
        assert_eq!(painted, vec![red], "{when}: the colour is on the matched face");
    };
    holds(&mut opened, "shown as 0.69.0 saved it", saved);
    let said = opened.settle_recheck(true);
    for name in ["Skin", "Skin (2)"] {
        let line = said.iter().find(|line| line.starts_with(&format!("{name} came out differently"))).unwrap_or_else(|| panic!("{name}: {said:?}"));
        assert!(line.contains("366.441 mm² saved, 300.000 mm² rebuilt") && line.contains("Undo shows the rebuilt one"), "{line}");
    }
    // The saved face kept in Skin's place has no name to carry its colour: that is said too.
    assert_eq!(said.iter().filter(|line| line.contains("came out differently")).count(), 2, "{said:?}");
    run(&mut opened, "edit.undo", json!({}));
    holds(&mut opened, "rebuilt", flat);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
