use super::*;

/// Each body's name, volume and number of faces in the kernel, in any order (a body kept as saved goes
/// last). Not the count Measure shows: that joins faces that look like one, within a tolerance.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && rel(g.1, w.1) < 1e-7));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// #35134: `thin-lofts-join-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is two very thin lofts between
/// outlines of 99 corners, A 0.004 and B 0.0804 long, that share a section; A is joined to B. A's first
/// section was moved to -30.5344 after the Join was made, and 0.69.0 then refused the Join, so the
/// design holds two bodies.
///
/// Rebuilt, they are one body. They touch in the section they share and overlap nowhere, so its volume
/// is the sum of theirs: `3.493669300 + 75.115561540 = 78.609230840`. (A's own is `d / 6 (a0 + 4 am +
/// a1)`, from its length and the areas of its ends and middle section.) The shared section, 920.9927 by
/// its corners, is inside now, so the surface is theirs less that section twice, `1842.357217347 +
/// 1903.524776686 - 2 * 920.9927 = 1903.896594033`: a wall left inside would add to it.
#[test]
fn two_thin_lofts_0_69_0_refused_to_join_are_joined() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/thin-lofts-join-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("A", 3.493669300, 93), ("B", 75.115561540, 98)];
    holds(&mut s, "shown as saved", &saved);
    let error = |s: &Session| s.model.results.iter().find(|r| r.name == "Join").unwrap().error.clone();
    assert!(error(&s).is_some(), "0.69.0 refused Join: {:?}", s.model.results);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(&mut s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["bodies"].as_array().unwrap().len() == 1 && b["name"] == "B" && b["closed"] == true, "rebuilt: {m}");
    assert!(rel(b["volume_mm3"].as_f64().unwrap(), 78.609230840) < 1e-7, "rebuilt: {m}");
    assert!(rel(b["area_mm2"].as_f64().unwrap(), 1903.896594033) < 1e-7 && b["kernel"]["shells"] == 1, "no wall inside: {m}");
    assert!(s.model.state().body("B").unwrap().body.validity().is_empty(), "rebuilt: {m}");
}
