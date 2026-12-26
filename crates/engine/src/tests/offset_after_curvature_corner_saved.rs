use super::*;

/// `curvature-corner-offset-0.69.0.sc`, saved by SolidCraft 0.69.0: a block of 60 x 40 x 20 with a
/// pocket of 30 x 20 x 10, curvature rounds of 2 mm on the three edges at one bottom corner of the
/// pocket, and the outer wall at x 0 moved out by 2 mm with Offset Face. The corner is far from
/// the wall and is no longer read by the move (#34784): the design opens as saved, the rebuild
/// finds nothing to say, and the wall still adds exactly its slab, 2 x 40 x 20 (42048.4526 before it).
#[test]
fn an_offset_after_a_curvature_corner_saved_by_0_69_0_rebuilds_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/curvature-corner-offset-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, 43_648.452_578_687_21) < 1e-9, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), saved) < 1e-9, "rebuilt: {} not {saved}", volume(&mut s));
}
