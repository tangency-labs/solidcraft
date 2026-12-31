//! Two leaning walls joined, of which 0.70.0 kept only one, in a design it saved.

use super::*;

/// The volume and the number of faces of every body together.
fn whole(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    (bodies.iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum(), bodies.iter().map(|b| b["faces"].as_u64().unwrap()).sum())
}

/// `leaning-walls-joined-0.70.0.sc`, saved by SolidCraft 0.70.0: a wall 1 x 12 x 80 (`A`) and a wall
/// 12 x 20 x 1 (`B`), both leaning, about 100 apart, then Combine > Join. 0.70.0 took `B` for lying
/// inside `A` and dropped it without a word: it saved 960 mm³ in 6 faces.
///
/// Walls that stand apart keep all they have: 960 + 240 = 1200 mm³ in 12 faces. The design opens as
/// it was saved, the note says A came out differently, and Undo shows both walls.
#[test]
fn a_wall_lost_in_a_join_saved_by_0_70_0_is_back_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/leaning-walls-joined-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (volume, faces) = whole(&mut s);
    assert!(rel(volume, 960.0) < 1e-9 && faces == 6, "shown as saved: {volume}, {faces} faces");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("A came out differently"), "{said}");
    let (volume, faces) = whole(&mut s);
    assert!(rel(volume, 960.0) < 1e-9 && faces == 6, "kept as saved: {volume}, {faces} faces");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let (volume, faces) = whole(&mut s);
    assert!(rel(volume, 1200.0) < 1e-9 && faces == 12, "rebuilt: {volume}, {faces} faces");
}
