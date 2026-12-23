use super::*;

/// #37814: `trim-past-a-sharp-corner-0.70.0.sc`, saved by SolidCraft 0.70.0, is a sheet 40 x 40 (Wall)
/// trimmed by an open V from past its top edge down to (0, 24), the point to keep below the V's tip and
/// beside it, at (5, 15). 0.70.0 kept the piece inside the V: 6 wide at the top and 16 deep, 48 mm². The
/// point is on the rest, 1600 - 48 = 1552 mm².
///
/// The design opens as saved, the note says S came out differently, and Undo shows the piece the point
/// is on. An edit then builds that piece too: with the sheet 41 high the V is 17 deep and
/// 2 * 17 * 3.9375 / 21 = 6.375 wide at the top, so 1640 - 54.1875 are left. Without the Undo an edit
/// leaves the saved piece as it is, as it does any body kept as saved.
#[test]
fn a_trim_0_70_0_kept_the_wrong_piece_of_opens_as_saved_and_is_rebuilt_with_the_right_one() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/trim-past-a-sharp-corner-0.70.0.sc");
    let open = || {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s
    };
    let holds = |s: &mut Session, when: &str, area: f64| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert!(bodies.len() == 1 && bodies[0]["name"] == "S" && bodies[0]["faces"] == 1, "{when}: {m}");
        assert!((bodies[0]["area_mm2"].as_f64().unwrap() - area).abs() < 1e-6, "{when}, not {area}: {m}");
    };

    let edit = |s: &mut Session| {
        let wall = json!({"sketch": "F", "distance": "41", "body_name": "S", "curves": ["l1"]});
        run(s, "timeline.redefine", json!({"feature": "Wall", "command": "surface.extrude", "params": wall}));
    };

    let mut s = open();
    holds(&mut s, "shown as saved", 48.0);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("S came out differently"), "{said}");
    holds(&mut s, "kept as saved", 48.0);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", 1552.0);
    edit(&mut s);
    holds(&mut s, "rebuilt, then edited", 1640.0 - 54.1875);

    let mut s = open();
    s.settle_recheck(true);
    edit(&mut s);
    holds(&mut s, "kept as saved, then edited", 48.0);
}
