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
/// mirrored, and a pattern of a piece before a pattern of the board. #39054: a pattern of a piece that
/// is then joined into a block, so the piece is gone, a join that splits the board, moved and cut
/// after it, and the board mirrored onto itself, so its pieces lie in both of the kept bodies and must be
/// taken away once. Each opens with the bodies it was saved with, and with nothing the later step makes now
/// beside them. Undo shows the rebuild.
#[test]
fn a_design_with_a_refused_split_and_later_steps_opens_as_it_was_saved() {
    for (fixture, saved) in [
        ("split-refused-then-split-0.70.0.sc", 1),
        ("split-refused-then-mirrored-0.70.0.sc", 1),
        ("split-refused-then-joined-0.70.0.sc", 1),
        ("split-refused-then-whole-mirrored-0.70.0.sc", 2),
        ("split-refused-between-patterns-0.70.0.sc", 3),
        ("split-refused-piece-copied-then-joined-0.70.0.sc", 2),
        ("split-refused-joined-then-cut-0.70.0.sc", 2),
        ("split-refused-then-mirrored-in-place-0.70.0.sc", 2),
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

/// #39054: boards 0.70.0 saved with the refused split, where every saved body comes out as it was. The
/// pieces are joined into the board again, which gives the whole board, and a block that the board cut,
/// using it up, only touches it, so its pieces cut nothing off either. One join built without the piece
/// it names, which was missing then, and separates that piece now. The pieces left over were in the
/// design twice, or had been used up with the board. They are left out, and Undo shows them.
#[test]
fn pieces_left_beside_bodies_that_came_out_as_saved_are_left_out() {
    let board = 700.0 * 60.0 * 7.0;
    let block = 50.0 * 60.0 * 9.0;
    for (fixture, name, volume) in [
        ("split-refused-pieces-joined-whole-0.70.0.sc", "B", board),
        ("split-refused-piece-joined-twice-0.70.0.sc", "B", board),
        ("split-refused-board-used-by-a-cut-0.70.0.sc", "C", block),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(
            said.contains(" is left out: Split1 did not build when the design was saved") && !said.contains("was not in the design"),
            "{fixture}: {said}"
        );
        let shown = volumes(&mut s);
        assert!(shown.len() == 1 && shown[0].1 == name && rel(shown[0].0, volume) < 1e-9, "{fixture}: {shown:?}");
        run(&mut s, "edit.undo", json!({}));
        assert!(volumes(&mut s).len() > 1, "{fixture}");
    }
}

/// #39054: the kept cutting tool's design, edited before its rebuild has ended. The board joined into T
/// is split now, and the rebuild stores in that join which piece keeps T's name, which is no edit of it:
/// the board's other pieces go with T as they do without the edit.
#[test]
fn an_early_edit_leaves_no_piece_beside_the_kept_tool() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-refused-by-a-kept-tool-0.70.0.sc");
    for (id, params, names) in [
        ("solid.box", json!({"body_name": "N", "corner": [0, 500, 0], "length": 10, "width": 10, "height": 10}), ["N", "A", "T"]),
        ("body.rename", json!({"body": "A", "name": "Plate"}), ["", "Plate", "T"]),
    ] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let tool = volumes(&mut s).last().unwrap().0;
        run(&mut s, id, params);
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("T came out differently"), "{id}: {said}");
        let shown = volumes(&mut s);
        let want: Vec<(f64, &str)> = [1000.0, 130.0 * 60.0 * 7.0, tool].into_iter().zip(names).filter(|(_, name)| !name.is_empty()).collect();
        let same = shown.len() == want.len() && shown.iter().zip(&want).all(|(got, want)| got.1 == want.1 && rel(got.0, want.0) < 1e-9);
        assert!(same, "{id}: {shown:?} against {want:?}");
    }
}

/// #39054, #41275: a linked board B, which 0.70.0 refused to split into three, with its mirror image, and
/// with one of the pieces joined into a block C of 50 x 60 x 9. The board follows its file, so all that the
/// split does is shown as rebuilt, the mirror image of what is still called B and the block with its piece
/// among it: no piece of the linked board counts as left over, and none is taken away.
/// The volumes are those of [`a_split_by_a_touching_circle_0_69_0_refused_is_built`].
#[test]
fn no_piece_of_a_linked_board_is_left_out() {
    let (sliver, block) = (12627.3569559311, 50.0 * 60.0 * 9.0);
    let middle = 700.0 * 60.0 * 7.0 - 2.0 * sliver;
    for (fixture, want) in [
        ("linked-split-refused-mirrored-0.70.0.sc", vec![sliver, sliver, sliver, middle]),
        ("linked-split-refused-joined-0.70.0.sc", vec![sliver, block + sliver, middle]),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("Split1 failed when this design was saved and builds in this version"), "{fixture}: {said}");
        assert!(!said.contains("is left out"), "{fixture}: {said}");
        let shown = volumes(&mut s);
        let same = shown.len() == want.len() && shown.iter().zip(&want).all(|(got, want)| rel(got.0, *want) < 1e-7);
        assert!(same, "{fixture}: {shown:?} against {want:?}");
    }
}

/// #39054: a board B, which 0.70.0 refused to split into three, mirrored onto itself as M and then moved
/// up by 50. The Move is edited to 80 before the rebuild has ended: B is shown as rebuilt, a sliver, and M
/// is kept as saved. The other two pieces of B lie wholly in M and are still shown, and said: M must not
/// take them away, since no saved B is there to hold them.
#[test]
fn pieces_of_an_edited_board_inside_a_kept_copy_are_shown() {
    let (whole, sliver) = (700.0 * 60.0 * 7.0, 12627.3569559311);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-refused-then-mirrored-and-moved-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.rechecking(), "the rebuild has not ended");
    run(&mut s, "timeline.edit", json!({"feature": "Move1", "set": {"translate": ["0", "0", "80"]}}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("so B is shown as rebuilt") && said.contains("M came out differently"), "{said}");
    assert!(said.contains("B (1) (12627.357 mm³) was not in the design") && said.contains("B (2) (268745.286 mm³) was not in the design"), "{said}");
    let shown = volumes(&mut s);
    let want = [sliver, sliver, whole - 2.0 * sliver, whole];
    assert!(shown.len() == 4 && shown.iter().zip(want).all(|(got, want)| rel(got.0, want) < 1e-7), "{shown:?} against {want:?}");
    assert_eq!((shown[2].1.as_str(), shown[3].1.as_str()), ("B (2)", "M"));
}

/// #39054: two boards, B of 700 and E of 200 x 60 x 7, that 0.70.0 refused to split, each by its own Split
/// Body with the circle of [`a_split_by_a_touching_circle_0_69_0_refused_is_built`]. One is made shorter
/// before the rebuild has ended: it is shown in its three pieces, at the new length. The other is kept as
/// saved and has none of its own pieces beside it. A board's pieces are as long as it is, so their volumes
/// go with its length.
#[test]
fn an_edited_board_leaves_no_pieces_beside_another_board() {
    let of = |length: f64| (12627.3569559311 * length / 700.0, length * 60.0 * 7.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/split-refused-on-two-boards-0.70.0.sc");
    for (step, length, cut, whole, saved) in [("Box1", 350.0, "B", "E", 200.0), ("Box2", 100.0, "E", "B", 700.0)] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert!(s.rechecking(), "the rebuild has not ended");
        run(&mut s, "timeline.edit", json!({"feature": step, "set": {"length": length.to_string()}}));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains(&format!("so {cut} is shown as rebuilt")) && said.contains(&format!("{whole} came out differently")), "{said}");
        let shown = volumes(&mut s);
        let (sliver, all) = of(length);
        let mut want = [(sliver, cut), (sliver, cut), (all - 2.0 * sliver, cut), (of(saved).1, whole)];
        want.sort_by(|a, b| a.0.total_cmp(&b.0));
        let same = shown.len() == want.len() && shown.iter().zip(want).all(|(got, want)| got.1.starts_with(want.1) && rel(got.0, want.0) < 1e-7);
        assert!(same, "{step}: {shown:?} against {want:?}");
        assert!(!said.contains(&format!("{whole} (1)")) && !said.contains(&format!("{whole} (2)")), "{step}: {said}");
    }
}
