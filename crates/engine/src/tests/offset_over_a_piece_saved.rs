use super::*;
use solidcraft_derive::json;

/// #37378: `offset-over-a-whole-piece-0.69.0.sc`, saved by SolidCraft 0.69.0. In `P` a 20 cube's
/// side is moved 15 over a separate 5 cube beside it, one block of 35 x 20 x 20; 0.69.0 left the
/// small cube a hollow in it. In `N` a 10 cube in the 20 hollow of a 40 cube is grown 20 on every
/// side, past the outer cube, one block of 50 x 50 x 50; 0.69.0 took the outer cube's walls for a
/// hollow space in it. Opened, both are shown as saved, and the rebuild keeps them so and says it;
/// Undo shows both blocks whole, with no step failed.
#[test]
fn faces_0_69_0_moved_over_a_whole_piece_make_one_block_when_the_step_runs_again() {
    let volumes = |s: &mut Session| -> [f64; 2] {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        ["P", "N"].map(|name| bodies.iter().find(|b| b["name"] == name).and_then(|b| b["volume_mm3"].as_f64()).unwrap())
    };
    let holds = |s: &mut Session, want: [f64; 2], when: &str| {
        let got = volumes(s);
        assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "{when}: {got:?} not {want:?}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-over-a-whole-piece-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (cube, blocks) = (|side: f64| side.powi(3), [35.0 * 20.0 * 20.0, 50.0 * 50.0 * 50.0]);
    let saved = [blocks[0] - cube(5.0), blocks[1] - cube(40.0) + cube(20.0)];
    holds(&mut s, saved, "shown as 0.69.0 saved them");
    let said = s.settle_recheck(true).join(" ");
    assert!(["P came out differently", "N came out differently"].iter().all(|m| said.contains(m)), "{said}");
    holds(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, blocks, "rebuilt");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
