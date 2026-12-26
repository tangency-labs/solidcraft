//! A shell that left a pad solid beside a rib, in a design SolidCraft 0.71.0 saved.

use super::*;

/// #39186: `shell-pad-beside-rib-solid-0.71.0.sc`, saved by SolidCraft 0.71.0, is a block 33 x 28 x 12
/// with a pad 1 x 5 x 7 on its side and, 4 mm from the pad, a rib 1 mm thick as tall as the block.
/// Closed and hollowed with a wall of 1, the pad stayed solid, with a note that the wall there is
/// 2 mm thick.
///
/// Every wall is flat and square to the axes, so the hollow is the block's, 31 x 26 x 10, and the
/// pad's, 1 x 3 x 5: the pad's outer wall is 1 thick, so its hollow reaches as far past the block's
/// as the pad stands out. The rib is thinner than two walls and has none. The design opens as
/// saved, the note says the part came out differently, and Undo shows the pad hollow too.
#[test]
fn a_pad_left_solid_beside_a_rib_by_0_71_0_is_hollowed_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shell-pad-beside-rib-solid-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let part = 33.0 * 28.0 * 12.0 + 5.0 * 7.0 + 4.0 * 12.0;
    let (block, pad) = (31.0 * 26.0 * 10.0, 3.0 * 5.0);
    let saved = volume(&mut s);
    assert!((saved - (part - block)).abs() < 1e-6, "shown as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    let rebuilt = volume(&mut s);
    assert!((rebuilt - (part - block - pad)).abs() < 1e-6, "{rebuilt} against {}", part - block - pad);
}
