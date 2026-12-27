use super::*;

/// #38858: `offset-flat-past-round-0.71.0.sc`, saved by SolidCraft 0.71.0, is a ball cut flat with a
/// leg on its side, the leg's foot rounded, and the flat lowered 6.138 by Offset Face until it passes
/// the round. 0.71.0 left the round standing over the flat, 13.98 mm³ more than the 106,649.127 mm³ of
/// the same part drawn with its flat there.
///
/// Such a move is refused now. The design opens with the body as it was saved, which the note says,
/// and Undo shows the step refused, with what to do instead.
#[test]
fn a_flat_moved_past_a_round_by_0_71_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-flat-past-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let saved = 106_663.105_655_199_66;
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("as it was saved"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
    assert!(matches!(errors.as_slice(), [one] if one.contains("add the round again")), "{errors:?}");
}

/// A ball of radius `r` about the origin cut flat at z = `flat`, with a leg of radius `leg` along y
/// joined to its side, the leg's top at z = `top`, and its foot rounded `round`.
fn ball_with_leg(r: f64, flat: f64, [leg, top, round]: [f64; 3]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": r, "body_name": "Ball"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [-2.0 * r, -2.0 * r, flat], "length": 4.0 * r, "width": 4.0 * r, "height": 4.0 * r, "operation": "cut", "targets": ["Ball"]}),
    );
    let (from, foot) = (0.7 * r, (r * r - top * top).sqrt());
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, from, top - leg], "axis": "Y", "radius": leg, "height": 1.2 * r, "operation": "join", "targets": ["Ball"]}),
    );
    run(&mut s, "solid.fillet", json!({"edges": [[0, foot, top]], "radius": round, "body": "Ball"}));
    s
}

/// #38858: a flat lowered until a part of the leg's round would stand over it is refused, saying what
/// to do, and the body stays as it was. 0.71.0 built these three 13.98, 0.09 and 0.005 mm³ too large.
#[test]
fn a_flat_lowered_past_a_legs_round_is_refused() {
    for (r, flat, to, leg) in [
        (38.22, 3.602, -2.536, [3.324, -3.156_624_863_934_073, 4.585]),
        (11.71, 2.192, -0.861, [2.576, -1.486_162_117_301_893, 1.304]),
        (14.25, -0.005, -1.262, [2.309, -1.591_494_934_224_009, 0.542]),
    ] {
        let mut s = ball_with_leg(r, flat, leg);
        let before = volume(&mut s);
        let e = s.execute("solid.offset_face", &json!({"faces": [[0, -0.2 * r, flat]], "distance": to - flat})).unwrap_err().to_string();
        assert!(e.contains("add the round again"), "{r}: {e}");
        assert!(rel(volume(&mut s), before) < 1e-12, "{r}: unchanged");
    }
}

/// A flat lowered past a round where nothing of the round is left over it still moves: the same body
/// as the part drawn with its flat there.
#[test]
fn a_flat_lowered_across_a_legs_round_moves_where_nothing_stands_over_it() {
    for (r, flat, to, leg) in
        [(15.23, 5.243, 2.657, [2.171, 1.375_760_958_379_443, 1.555]), (16.07, 10.514, 8.298, [2.652, 7.854_456_239_015_838, 0.921])]
    {
        let mut s = ball_with_leg(r, flat, leg);
        run(&mut s, "solid.offset_face", json!({"faces": [[0, -0.2 * r, flat]], "distance": to - flat}));
        let (got, want) = (volume(&mut s), volume(&mut ball_with_leg(r, to, leg)));
        assert!(rel(got, want) < 1e-9, "{r}: {got} against {want}");
    }
}

/// The 0.5 mm strip of a rod of radius 3 along x that stands out of a 20 mm block's side, its axis 2.5
/// inside it: a circle's segment times 20, 22.508.
fn rods_strip() -> f64 {
    20.0 * (9.0 * (2.5f64 / 3.0).det_acos() - 2.5 * 2.75f64.sqrt())
}

/// #39584: the top of a block moved in to a height inside a rod that stands out of the side from end to
/// end leaves the rod's strip whole. It was cut at the top's new height: 2002.384 instead of 2022.508.
/// The new top's edge takes a chamfer.
#[test]
fn a_top_moved_in_beside_a_rod_through_the_side_leaves_the_rod() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 2.5, 6], "axis": [1, 0, 0], "diameter": 6, "height": 20, "operation": "join"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[10, 10, 10]], "distance": -5}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let want = 2000.0 + rods_strip();
    assert!((want - 2_022.508).abs() < 1e-3);
    assert!(rel(volume(&mut s), want) < 1e-9, "{} against {want}", volume(&mut s));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, 20, 5]], "distance": 1}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert!(rel(volume(&mut s), want - 10.0) < 1e-9, "chamfered: {} against {}", volume(&mut s), want - 10.0);
}

/// `offset-rod-in-the-side-0.71.0.sc`, saved by SolidCraft 0.71.0 (`solidcraft-cli run --save`): the
/// same block, its rod cut at the new top, 2002.384, with no error. Opened, it is shown as saved; the
/// rebuild leaves the rod whole, says it came out differently and keeps the saved one, and Undo shows
/// the whole rod.
#[test]
fn a_block_0_71_0_cut_the_rod_of_has_it_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-rod-in-the-side-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - 2_002.384).abs() < 1e-3, "shown as 0.71.0 saved it: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    run(&mut s, "edit.undo", json!({}));
    let want = 2000.0 + rods_strip();
    assert!(rel(volume(&mut s), want) < 1e-9, "the rebuild: {} against {want}", volume(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #39584, review: holes in the top beside the rod that end above the new top are gone, or the move is
/// refused: a round one, and a pocket whose wall is a spline. The round one left a plug standing on the
/// new top, 2047.641. A deeper round hole stays.
#[test]
fn a_top_moved_in_past_a_rod_and_the_end_of_a_hole_leaves_no_plug() {
    let round =
        |low: f64| vec![("solid.cylinder", json!({"base": [10, 12, low], "axis": [0, 0, 1], "diameter": 4, "height": 10, "operation": "cut"}))];
    let spline = |low: f64| {
        vec![
            ("sketch.create", json!({"plane": {"origin": [0, 0, low], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "S"})),
            ("sketch.spline.fit_point", json!({"points": [[8, 9], [12, 10], [13, 14], [9, 15], [7, 12], [8, 9]]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "S", "distance": 10, "operation": "cut"})),
        ]
    };
    let whole = 2000.0 + rods_strip();
    for (what, hole, want, must) in [
        ("a round hole 3 deep", round(7.0), whole, false),
        ("a round hole 7 deep", round(3.0), whole - 8.0 * PI, true),
        ("a spline pocket 3 deep", spline(7.0), whole, false),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 2.5, 6], "axis": [1, 0, 0], "diameter": 6, "height": 20, "operation": "join"}));
        for (id, params) in hole {
            run(&mut s, id, params);
        }
        let before = volume(&mut s);
        let built = s.execute("solid.offset_face", &json!({"faces": [[3, 17, 10]], "distance": -5})).is_ok();
        assert!(built || !must, "{what}: refused");
        let (got, want) = (volume(&mut s), if built { want } else { before });
        assert!(rel(got, want) < 1e-9, "{what}, built {built}: {got} against {want}");
    }
}
