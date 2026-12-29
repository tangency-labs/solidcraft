use super::*;

/// The volumes of the bodies, sorted, with the name of each.
fn volumes(s: &mut Session) -> Vec<(f64, String)> {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let mut all: Vec<_> = bodies.iter().map(|b| (b["volume_mm3"].as_f64().unwrap(), b["name"].as_str().unwrap().to_string())).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}

/// #35235: `tangent-split-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a board (B) of
/// 700 x 60 x 7 with a Split Body by a circle of radius 250 that touches its top along the middle.
/// 0.69.0 refused that split, so the board was saved whole.
///
/// The circle is centred 243 below the board, so its height is `sqrt(250² - y²) - 243` and it cuts
/// off a sliver on each side of the middle: 700 times the integral of `250 - sqrt(250² - y²)` from
/// 0 to 30, which is `700 (7500 - (30 sqrt(61600) + 62500 asin(0.12)) / 2)` = 12627.3569559311.
///
/// The design opens with the board as saved, the note says B came out differently, and Undo shows
/// the three pieces.
#[test]
fn a_split_by_a_touching_circle_0_69_0_refused_is_built() {
    let whole = 700.0 * 60.0 * 7.0;
    let sliver = 12627.3569559311;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tangent-split-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shown = volumes(&mut s);
    assert!(shown.len() == 1 && shown[0].1 == "B" && rel(shown[0].0, whole) < 1e-9, "shown as saved: {shown:?}");

    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently"), "{said}");
    let kept = volumes(&mut s);
    assert!(kept.iter().any(|(volume, name)| name == "B" && rel(*volume, whole) < 1e-9), "kept as saved: {kept:?}");

    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let built = volumes(&mut s);
    let want = [sliver, sliver, whole - 2.0 * sliver];
    assert!(built.len() == 3 && built.iter().zip(want).all(|(got, want)| rel(got.0, want) < 1e-7), "rebuilt: {built:?} against {want:?}");
}

/// #38508: with the board kept as it was saved, none of the pieces of the split that builds now stays
/// beside it, which had their material there twice, and none is said to be new.
#[test]
fn a_board_kept_whole_has_none_of_the_pieces_beside_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/tangent-split-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B came out differently") && !said.contains("was not in the design"), "{said}");
    let kept = volumes(&mut s);
    assert!(kept.len() == 1 && kept[0].1 == "B" && rel(kept[0].0, 700.0 * 60.0 * 7.0) < 1e-9, "{kept:?}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(volumes(&mut s).len(), 3);
}

/// Box A, which 0.70.0 refused to split by the round face of T where that only touches its top. The
/// board joined into T is split now, so T is kept as saved too. T only cuts A: keeping T takes
/// nothing of A away, and A opens whole, with none of its pieces beside it.
#[test]
fn a_kept_cutting_tool_leaves_the_body_it_cuts() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-refused-by-a-kept-tool-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("T came out differently") && said.contains("A came out differently"), "{said}");
    let of_a = |s: &mut Session| -> Vec<f64> { volumes(s).into_iter().filter(|(_, name)| name.starts_with('A')).map(|(volume, _)| volume).collect() };
    let whole = 130.0 * 60.0 * 7.0;
    let kept = of_a(&mut s);
    assert!(kept.len() == 1 && rel(kept[0], whole) < 1e-9, "{kept:?}");
    run(&mut s, "edit.undo", json!({}));
    let pieces = of_a(&mut s);
    assert!(pieces.len() == 3 && rel(pieces.iter().sum(), whole) < 1e-7, "{pieces:?}");
}

/// Boards 0.70.0 saved with the same refused split and later steps: a second split and a mirror of
/// its pieces, which had nothing to work on then, the whole board joined into a block, the whole board
/// mirrored, and a pattern of a piece before a pattern of the board. Each opens with the bodies it was
/// saved with, and with nothing the later step makes now beside them. Undo shows the rebuild.
#[test]
fn a_design_with_a_refused_split_and_later_steps_opens_as_it_was_saved() {
    for (fixture, saved) in [
        ("split-refused-then-split-0.70.0.sc", 1),
        ("split-refused-then-mirrored-0.70.0.sc", 1),
        ("split-refused-then-joined-0.70.0.sc", 1),
        ("split-refused-then-whole-mirrored-0.70.0.sc", 2),
        ("split-refused-between-patterns-0.70.0.sc", 3),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let mut was = volumes(&mut s);
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{fixture}: {said}");
        let mut kept = volumes(&mut s);
        was.sort_by(|a, b| a.1.cmp(&b.1));
        kept.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(was.len(), saved, "{fixture}: {was:?}");
        let same = was.len() == kept.len() && was.iter().zip(&kept).all(|(a, b)| a.1 == b.1 && rel(b.0, a.0) < 1e-9);
        assert!(same, "{fixture}: saved with {was:?}, opens with {kept:?}");
        run(&mut s, "edit.undo", json!({}));
        assert!(volumes(&mut s).len() > saved, "{fixture}");
    }
}

/// APP-182, decision 247: the copies a mirror and a pattern make of the pieces of a board kept whole
/// lie clear of it, and are left out by name with that reason. Where no such copy is made, nothing is
/// said of the pieces, whose material the board has.
#[test]
fn copies_of_the_pieces_of_a_board_kept_whole_are_left_out_by_name() {
    for (fixture, copies) in [
        ("split-refused-then-split-0.70.0.sc", 0),
        ("split-refused-then-mirrored-0.70.0.sc", 2),
        ("split-refused-then-joined-0.70.0.sc", 0),
        ("split-refused-then-whole-mirrored-0.70.0.sc", 0),
        ("split-refused-between-patterns-0.70.0.sc", 2),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        let named = said.matches("It is made from a part of a body that is kept as it was saved, so it is left out").count();
        assert!(named == copies && said.matches("also builds").count() == copies, "{fixture}: {said}");
    }
}
