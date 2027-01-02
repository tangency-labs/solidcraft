use super::*;

/// Each body's name, volume and number of shells, by name.
fn bodies(s: &mut Session) -> Vec<(String, f64, u64)> {
    let m = run(s, "inspect.measure", json!({}));
    let mut all: Vec<_> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap().to_string(), b["volume_mm3"].as_f64().unwrap(), b["kernel"]["shells"].as_u64().unwrap()))
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// #38986: `stitch-overlapping-solids-0.70.0.sc`, saved by SolidCraft 0.70.0, is a 30 x 20 x 10 block and
/// a 30 x 10 x 6 bar that sticks out of it by 20, sewn by Stitch (Sew). 0.70.0 made one body of both
/// skins, 6000 + 1800 = 7800 mm³, the 10 x 10 x 6 they share counted twice.
///
/// Stitch refuses solids that overlap now. The design still opens as saved: the note says Block came out
/// differently, the saved body is kept, and Bar, which the Stitch had used up, stays out. Undo shows
/// the two solids apart, with the refusal on the Stitch.
#[test]
fn a_stitch_of_overlapping_solids_saved_by_0_70_0_keeps_its_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-overlapping-solids-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let as_saved = |s: &mut Session, when: &str| {
        let got = bodies(s);
        assert!(got.len() == 1 && got[0].0 == "Block" && got[0].2 == 2 && rel(got[0].1, 7800.0) < 1e-9, "{when}: {got:?}");
    };
    as_saved(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently") && said.contains("Bar is left out"), "{said}");
    as_saved(&mut s, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let refused = s.model.results.iter().find(|r| r.name == "Sew").and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(refused.contains("`Block` and `Bar` are solids that overlap"), "{refused}");
    let got = bodies(&mut s);
    assert!(got.len() == 2 && got[0].0 == "Bar" && rel(got[0].1, 1800.0) < 1e-9 && rel(got[1].1, 6000.0) < 1e-9, "rebuilt: {got:?}");
}

/// #26678: `stitch-overlap-coarse-files-0.78.0.sc`, saved by SolidCraft 0.78.0, sews a 10 x 20 x 5 block
/// and a rod of radius 3 that stands 0.1 mm into it, both from STEP files that state an accuracy of
/// 0.01 mm, and cuts a hole of radius 1 after it. 0.78.0 couldn't tell that these two overlap and
/// made one body of both skins.
///
/// Stitch refuses them now. The design opens as saved, as the one above does. Undo shows the block,
/// with the hole, and the rod apart.
#[test]
fn a_stitch_of_overlapping_solids_from_coarse_files_saved_by_0_78_0_keeps_its_body() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-overlap-coarse-files-0.78.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (block, rod) = (1000.0 - 5.0 * PI, 45.0 * PI);
    let as_saved = |s: &mut Session, when: &str| {
        let got = bodies(s);
        assert!(got.len() == 1 && got[0].0 == "A" && rel(got[0].1, block + rod) < 1e-9, "{when}: {got:?}");
    };
    as_saved(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently") && said.contains("B is left out"), "{said}");
    as_saved(&mut s, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (r.name.as_str(), e.as_str()))).collect();
    assert!(matches!(failed[..], [("Stitch1", why)] if why.contains("`A` and `B` are solids that overlap")), "{failed:?}");
    let got = bodies(&mut s);
    assert!(got.len() == 2 && got[0].0 == "A" && rel(got[0].1, block) < 1e-9 && rel(got[1].1, rod) < 1e-9, "rebuilt: {got:?}");
}
