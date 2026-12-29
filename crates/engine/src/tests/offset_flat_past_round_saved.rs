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

/// #39445: `offset-past-a-square-boss-round-0.71.0.sc`, saved by SolidCraft 0.71.0: a block 40 x 40 x 20
/// with a boss 10 x 10 x 8 on it, the boss's foot rounded 1.5 out to x = 38.5, and the block's side
/// moved in to x = 37.5 under the round, which 0.71.0 left whole: 30000 + 800 + 10 (1.5^2) (1 - pi/4).
/// The design opens with that body, which the note says, and Undo shows the step refused.
#[test]
fn a_side_moved_under_a_square_boss_round_by_0_71_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-past-a-square-boss-round-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let saved = 30_800.0 + 22.5 * (1.0 - PI / 4.0);
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut s), saved) < 1e-9, "shown as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("as it was saved"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect();
    assert!(matches!(errors.as_slice(), [one] if one.contains("add the round again")), "{errors:?}");
}

/// #41279: `transform-past-a-boss-round-0.73.0.sc`, saved by SolidCraft 0.73.0: a block 40.3 x 37 x 20
/// with a boss 6 x 10 x 12 on it, the boss's foot rounded 4 out to x = 38.1, and the block's side moved
/// in to x = 36.3 under the round by Transform Face, which 0.73.0 left whole:
/// 36.3 x 740 + 720 + 10 (4^2) (1 - pi/4). It opens with that body, which the note says, and Undo
/// shows the step refused.
#[test]
fn a_side_moved_under_a_boss_round_by_transform_face_in_0_73_0_is_kept_and_said() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/transform-past-a-boss-round-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let saved = 36.3 * 740.0 + 720.0 + 160.0 * (1.0 - PI / 4.0);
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
