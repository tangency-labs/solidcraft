use super::*;

/// #39608: `offset-crease-at-a-corner-0.71.0.sc`, saved by SolidCraft 0.71.0. Its walls y = 0 (x < 20)
/// and y = -(x - 20) / 2 meet in an inside corner at x = 20, where both end faces change slope: the
/// lower one from 0.4 to -0.2 about z = 0, the upper one from -0.2 to 0.7 about z = 40; its back is
/// y = 30. The first wall is moved out 1.5 by Offset Face, which takes the corner to x = 23.
///
/// At `t = x - 20` the part is `40 - 0.6 t` high before the creases and `40 + 0.9 t` after them.
/// - Before the move: 30 deep over t -20..0 is `30 * 20 * 46 = 27600`; `30 + t / 2` deep over 0..20 is
///   `24000 + (20 + 27) * 200 + 0.45 * 8000 / 3 = 34600`. Together 62200.
/// - The move adds 1.5 over -20..0, `1.5 * 20 * 46 = 1380`, and `1.5 - t / 2` over 0..3,
///   `40 * 2.25 + 0.9 * 2.25 = 92.025`. Together 63672.025.
///
/// 0.71.0 let one sloped face run on past its crease, 2.025 mm³ too little, with no message. The
/// design opens with the body as it was saved, says that it came out differently, and Undo shows it.
#[test]
fn a_wall_moved_beside_a_crease_by_0_71_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-crease-at-a-corner-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), 63_670.0) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!(rel(volume(&mut s), 63_670.0) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), 63_672.025) < 1e-9, "rebuilt: {}", volume(&mut s));
}
