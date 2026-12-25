use super::*;

/// Body A's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, volume: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = matches!(got[..], [(name, v, f)] if name == "A" && f == faces && rel(v, volume) < 1e-9);
    assert!(same, "{when}: {got:?} against A {volume} with {faces} faces");
}

/// #35332: `draft-hair-hole-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a 60000 x 40000 x
/// 25000 block A with a hole of radius 5000 through it, its axis at x = 50000 + d, with the face at
/// x = 60000 drafted about z = 0 by atan(1/5). The draft pulls the top of that face in by 5000, to
/// x = 55000, so with d = 0.0001 it cuts a hair into the hole. 0.69.0 refused that draft and saved
/// the block with its hole, undrafted.
///
/// Rebuilt, the draft builds: the block less the wedge of 5000 x 25000 x 40000 / 2 and the hole.
/// The sliver of the hole beyond the drafted face is under 1e-3 mm³, far below the check.
///
/// The design opens as saved, the note says A came out differently, and Undo shows the drafted A.
#[test]
fn a_draft_0_69_0_refused_for_cutting_a_hair_into_a_hole_builds() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-hair-hole-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let hole = PI * 5000.0 * 5000.0 * 25000.0;
    let block = 60000.0 * 40000.0 * 25000.0;
    let saved = block - hole;
    holds(&mut s, "shown as saved", saved, 7);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    holds(&mut s, "kept as saved", saved, 7);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", block - 5000.0 * 25000.0 * 40000.0 / 2.0 - hole, 7);
}
