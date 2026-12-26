use super::*;

/// #39583: `flush-cut-across-a-slot-0.71.0.sc`, a turned block with an open slot cut in two by a
/// tool that ends flush with its far side, saved by the 0.71.0 release CLI, which builds it. The
/// rebuild was refused as not closed; now it comes out as saved, without a word, in the bodies of
/// `a_tool_flush_with_a_turned_blocks_far_side_across_a_slot_builds`.
#[test]
fn a_flush_cut_across_a_slot_saved_by_0_71_0_rebuilds_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/flush-cut-across-a-slot-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 2988.0).abs() < 0.01);
    assert!(s.recheck.is_some(), "rebuilt beside the saved one");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - 2988.0).abs() < 0.01);
}
