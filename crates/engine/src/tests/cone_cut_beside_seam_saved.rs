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

/// `cone-cut-beside-seam-0.69.0.sc`, saved by SolidCraft 0.69.0 (#16349): a cone of radius 5 to 4,
/// 20 high, less all of it past a plane 0.0001 from its axis and a hair off parallel to it. The
/// cone's seam lies 0.0001 from the plane, and 0.69.0 kept the strip between them, 0.0019 mm², as a
/// face of its own. Opened, the design is shown and kept as it was saved, and says that it came out
/// differently; Undo takes the rebuild, with the wall in one face.
///
/// The volume is the half cone's, its section below the plane integrated over the height.
#[test]
fn cone_cut_beside_seam_saved_by_0_69_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/cone-cut-beside-seam-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let listed = |s: &mut Session| run(s, "model.faces", json!({"body": "C"}))["faces"].as_array().unwrap().len();
    let half = [("C", 638.8076718299158, 4)];
    holds(&mut s, "shown as saved", &half);
    assert_eq!(listed(&mut s), 5, "the wall and its strip");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("C came out differently") && said.contains("5 faces saved, 4 rebuilt"), "{said}");
    holds(&mut s, "kept as saved", &half);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &half);
    assert_eq!(listed(&mut s), 4, "the wall in one");
}
