use super::*;

/// Each body's name, volume and number of faces, in any order.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64, u64)]) {
    let m = run(s, "inspect.measure", json!({}));
    let got: Vec<(&str, f64, u64)> = m["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["name"].as_str().unwrap(), b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap()))
        .collect();
    let same = got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.0 == w.0 && g.2 == w.2 && (g.1 - w.1).abs() < 1e-9 * w.1));
    assert!(same, "{when}: {got:?} against {want:?}");
}

/// `slot-under-leaning-tool-lost-0.76.0.sc`, saved by SolidCraft 0.76.0 (#43586): a 24 x 6 x 24
/// block, its side y = 6 cut by an 8 x 14 tool from x = 15 and z = 10 to the top, whose face
/// stands 0.000019 under the side at x = 15 and leans by 0.0000003 rad, so 0.0000166 at x = 23.
/// 0.76.0 did not tell that face apart from the side and gave the block back whole, 6 faces,
/// saying the cut removes nothing. Opened, the design is shown and kept as it was saved, and says
/// that it came out differently; Undo takes the rebuild, with the slot: its floor and three walls,
/// 10 faces, and 14 x 8 x (0.000019 + 0.0000166) / 2 = 0.0019936 less.
#[test]
fn slot_under_a_leaning_tool_lost_saved_by_0_76_0() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/slot-under-leaning-tool-lost-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("A", 3456.0, 6)];
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", &[("A", 3456.0 - 14.0 * 8.0 * (0.000019 + 0.0000166) / 2.0, 10)]);
}

/// #43592's own script: a 31.37 x 32.35 x 23.16 block with its top front edge rounded at 2.32,
/// cut in one step by two 8.734 x 7.718 tools whose faces lean by 0.0000003 rad about z beside
/// its side y = 32.35. `T0` starts 0.000015 inside the side and runs 19.324 into the block, so all
/// of it is taken away: a cavity behind a wall 0.000015 to 0.0000176 thick. `T1` starts 0.00002
/// inside and runs away from the block, its face 0.0000003 deeper a millimetre along: it takes a
/// slot of 7.718 (8.734 · 0.00002 + 0.0000003 · 8.734² / 2). The block less its round,
/// (1 - π / 4) 2.32² along 31.37, less both is 22164.371798, the issue's figure, in 18 faces: the
/// block's 6 and its round, the cavity's 6 and the slot's 5. Both tools' faces were not told apart
/// from the side, and the cut was refused; the result has no error in Check Body (its notes are
/// the short edges of the slot and the wall).
#[test]
fn two_tools_leaning_a_hair_inside_a_rounded_blocks_side_are_cut_in_one_step() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 31.37, "width": 32.35, "height": 23.16, "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.fillet", json!({"edges": [[15.685, 0, 23.16]], "radius": 2.32}));
    for (name, sketch, origin, distance) in
        [("T0", "S0", [2.353, 32.349985000000004, 2.666], 19.324), ("T1", "S1", [18.038, 32.34998, 2.666], -8.601)]
    {
        run(&mut s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": [1, -3e-7, 0], "y_dir": [0, 0, 1]}, "name": sketch}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [8.734, 0], [8.734, 7.718], [0, 7.718]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "distance": distance, "operation": "new", "body_name": name}));
    }
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["T0", "T1"], "operation": "cut"}));
    let round = (1.0 - PI / 4.0) * 2.32 * 2.32 * 31.37;
    let (t0, t1) = (8.734 * 7.718 * 19.324, 7.718 * (8.734 * 0.00002 + 0.0000003 * 8.734 * 8.734 / 2.0));
    let want = 31.37 * 32.35 * 23.16 - round - t0 - t1;
    assert!((want - 22164.371798).abs() < 1e-6, "{want}");
    holds(&mut s, "cut", &[("A", want, 18)]);
    let check = run(&mut s, "inspect.check_body", json!({}));
    let body = &check["bodies"][0];
    assert!(body["closed"] == true && body["errors"] == 0, "{check}");
}
