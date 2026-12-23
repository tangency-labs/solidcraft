use super::*;

/// Each body's name, volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-9);
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// The error the step `name` was left with.
fn refusal(s: &Session, name: &str) -> Option<String> {
    s.model.results.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no {name}")).error.clone()
}

/// #34026: `ball-trimmed-block-hollow-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a
/// 60 x 40 x 25 block with its corners trimmed by a ball of radius 35.75 about its middle, made
/// hollow (Hollow) with a wall of 2 that was then changed to 4. 0.69.0 refused 4, where the trimmed
/// corners vanish from the inside, and saved the block solid.
///
/// Inside a wall of `t` past 3.9 is the plain box `(60 - 2t)(40 - 2t)(25 - 2t)`, 52 x 32 x 17 here,
/// with 6 faces beside the 10 outside. The design opens as saved, the note says the block came out
/// differently, and Undo shows it hollow.
#[test]
fn a_hollow_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-trimmed-block-hollow-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("B", 59826.97615228724, 10)];
    holds(&mut s, "shown as saved", &saved);
    assert!(refusal(&s, "Hollow").is_some(), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    assert_eq!(refusal(&s, "Hollow"), None, "it builds now");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("B", saved[0].1 - 52.0 * 32.0 * 17.0, 16)]);
}
