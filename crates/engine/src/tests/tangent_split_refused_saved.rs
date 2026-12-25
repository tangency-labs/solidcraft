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

/// #39054: a linked board B, which 0.70.0 refused to split into three, and its mirror image, saved as
/// B (2). The linked board is shown as rebuilt, in three pieces, and the third is called B (2) too. The
/// mirror image is kept as saved under its name, and no piece is missing: it gets another name.
/// The volumes are those of [`a_split_by_a_touching_circle_0_69_0_refused_is_built`].
#[test]
fn a_piece_of_a_linked_board_is_there_beside_a_kept_copy_of_its_name() {
    let (whole, sliver) = (700.0 * 60.0 * 7.0, 12627.3569559311);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/linked-split-refused-mirrored-0.70.0.sc");
    let is = |got: &[(f64, String)], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(got, want)| rel(got.0, *want) < 1e-7);
    // Rebuilt beside the window, and before the design opens.
    for beside in [true, false] {
        let mut s = Session::default();
        if beside {
            s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        }
        let reply = run(&mut s, "doc.open", json!({"path": path}));
        let said = format!("{} {}", reply["warnings"], s.settle_recheck(true).join(" "));
        assert!(said.contains("B (3) (268745.286 mm³) was not in the design"), "{said}");
        let shown = volumes(&mut s);
        assert!(is(&shown, &[sliver, sliver, whole - 2.0 * sliver, whole]), "beside {beside}: {shown:?}");
        assert_eq!((shown[2].1.as_str(), shown[3].1.as_str()), ("B (3)", "B (2)"), "beside {beside}");
        run(&mut s, "edit.undo", json!({}));
        let rebuilt = volumes(&mut s);
        assert!(is(&rebuilt, &[sliver, sliver, sliver, whole - 2.0 * sliver]), "beside {beside}: {rebuilt:?}");
    }
}

/// #39054: the same linked board, with one of the pieces joined into a block C of 50 x 60 x 9. The board
/// is shown as rebuilt, so C is too: kept as saved, it would leave the design without that piece.
#[test]
fn a_body_that_used_up_a_piece_of_a_linked_board_is_shown_as_rebuilt() {
    let (whole, sliver, block) = (700.0 * 60.0 * 7.0, 12627.3569559311, 50.0 * 60.0 * 9.0);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/linked-split-refused-joined-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("uses up a piece of B, which is shown as rebuilt too"), "{said}");
    let shown = volumes(&mut s);
    let want = [sliver, block + sliver, whole - 2.0 * sliver];
    assert!(shown.len() == 3 && shown.iter().zip(want).all(|(got, want)| rel(got.0, want) < 1e-7), "{shown:?} against {want:?}");
}

/// #39054: the same linked board, whose piece B (2), the middle, was moved up by 50 before 0.70.0 refused
/// the split, and its mirror image made since, saved as B (2) too. The piece gets another name beside the
/// kept mirror image, and the Move, which is before the mirror and so means the piece, still moves it.
#[test]
fn a_piece_that_gets_another_name_is_still_moved() {
    let whole = 700.0 * 60.0 * 7.0;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/linked-split-refused-piece-moved-then-mirrored-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B (3) (268745.286 mm³) was not in the design"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 4, "{bodies:?}");
    let is = |name: &str, volume: f64, bottom: f64| {
        let body = bodies.iter().find(|body| body["name"] == name).unwrap();
        let (got, at) = (body["volume_mm3"].as_f64().unwrap(), body["bbox"]["min"][2].as_f64().unwrap());
        assert!(rel(got, volume) < 1e-7 && (at - bottom).abs() < 1e-6, "{name}: {body}");
    };
    is("B (3)", whole - 2.0 * 12627.3569559311, 50.0);
    is("B (2)", whole, -7.0);
}

/// #39054: the linked board mirrored onto itself. Its pieces lie wholly in the kept mirror image, B (2),
/// and are still shown: they are the linked board's, which is shown as rebuilt.
#[test]
fn pieces_of_a_linked_board_inside_a_kept_copy_are_shown() {
    let (whole, sliver) = (700.0 * 60.0 * 7.0, 12627.3569559311);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/linked-split-refused-mirrored-in-place-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("B (3) (268745.286 mm³) was not in the design"), "{said}");
    let shown = volumes(&mut s);
    let want = [sliver, sliver, whole - 2.0 * sliver, whole];
    assert!(shown.len() == 4 && shown.iter().zip(want).all(|(got, want)| rel(got.0, want) < 1e-7), "{shown:?} against {want:?}");
    assert_eq!((shown[2].1.as_str(), shown[3].1.as_str()), ("B (3)", "B (2)"));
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
