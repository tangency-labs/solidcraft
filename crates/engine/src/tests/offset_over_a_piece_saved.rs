use super::*;
use solidcraft_derive::json;

/// The areas of the bodies `P` and `N`: two pieces that only touch have the wall between them twice.
fn assert_areas(s: &mut Session, want: [f64; 2]) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    let got = ["P", "N"].map(|name| bodies.iter().find(|b| b["name"] == name).and_then(|b| b["area_mm2"].as_f64()).unwrap());
    assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "areas {got:?} not {want:?}");
}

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
    let (cube, blocks) = (|side: f64| side * side * side, [35.0 * 20.0 * 20.0, 50.0 * 50.0 * 50.0]);
    let saved = [blocks[0] - cube(5.0), blocks[1] - cube(40.0) + cube(20.0)];
    holds(&mut s, saved, "shown as 0.69.0 saved them");
    let said = s.settle_recheck(true).join(" ");
    assert!(["P came out differently", "N came out differently"].iter().all(|m| said.contains(m)), "{said}");
    holds(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, blocks, "rebuilt");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #38145: `offset-onto-a-piece-0.70.0.sc`, saved by SolidCraft 0.70.0. Beside a 20 cube lie two
/// 2 x 5 x 5 pieces, from 22 to 24 and from 25 to 27. In `P` the cube's side is moved 5, onto the
/// second one's near face, in `N` 7, onto its far face; 0.70.0 left what was moved over as hollows.
/// Opened, both are shown as saved, and the rebuild keeps them so and says it; Undo shows a block of
/// 25 with the second piece on it, and one of 27, with no step failed.
#[test]
fn faces_0_70_0_moved_exactly_onto_a_piece_leave_no_hollow_when_the_step_runs_again() {
    let holds = |s: &mut Session, want: [f64; 2], when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        let got = ["P", "N"].map(|name| bodies.iter().find(|b| b["name"] == name).and_then(|b| b["volume_mm3"].as_f64()).unwrap());
        assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "{when}: {got:?} not {want:?}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-onto-a-piece-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (piece, saved) = (50.0, [10_000.0, 10_700.0]);
    holds(&mut s, saved, "shown as 0.70.0 saved them");
    let said = s.settle_recheck(true).join(" ");
    assert!(["P came out differently", "N came out differently"].iter().all(|m| said.contains(m)), "{said}");
    holds(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, [25.0 * 400.0 + piece, 27.0 * 400.0], "rebuilt");
    // the second piece is part of the block: its sides add to the area, its end stands for what it covers
    assert_areas(&mut s, [2.0 * 400.0 + 4.0 * 500.0 + 40.0, 2.0 * 400.0 + 4.0 * 540.0]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #38490: `offset-across-a-piece-0.70.0.sc`, saved by SolidCraft 0.70.0. In `P` a plate's underside
/// comes 30 down along the side of a 20 x 15 x 20 block, a third piece beside it; in `N` a block's
/// side goes 35 over a bar that sticks out of its wall by 5. 0.70.0 took the plate and the bar away
/// from the volume. Opened, both are shown as saved, and the rebuild keeps them so and says it; Undo
/// shows them with all their pieces, with no step failed.
#[test]
fn faces_0_70_0_moved_across_a_piece_keep_it_when_the_step_runs_again() {
    let holds = |s: &mut Session, want: [f64; 2], when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        let got = ["P", "N"].map(|name| bodies.iter().find(|b| b["name"] == name).and_then(|b| b["volume_mm3"].as_f64()).unwrap());
        assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "{when}: {got:?} not {want:?}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-across-a-piece-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (block, plate, small) = (6000.0, 5000.0, 500.0);
    let (grown, bar) = (65.0 * 625.0, 1250.0);
    let saved = [block - plate + small, grown - bar];
    holds(&mut s, saved, "shown as 0.70.0 saved them");
    let said = s.settle_recheck(true).join(" ");
    assert!(["P came out differently", "N came out differently"].iter().all(|m| said.contains(m)), "{said}");
    holds(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, [block + plate + small, grown + bar / 5.0], "rebuilt");
    // the plate lies on 15 x 20 of the block's side; the bar's stub is 5 long and 5 x 10 thick
    assert_areas(&mut s, [2000.0 + 2700.0 - 2.0 * 300.0 + 450.0, 7750.0 + 5.0 * 30.0]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #39274: `offset-beside-a-touching-piece-0.71.0.sc`, saved by SolidCraft 0.71.0. `P` and `N` are
/// each two 10 cubes that share an edge, joined as one body. In `P` the upper one's top is moved 1
/// out, in `N` the lower one's end 1 in; 0.71.0 made the lower cube a hollow of the upper one, so
/// 1100 less 1000 and 1000 less 900. Opened, both are shown as saved, and the rebuild keeps them so and says it;
/// Undo shows both with their two cubes, with no step failed.
#[test]
fn faces_0_71_0_moved_beside_a_touching_piece_keep_it_when_the_step_runs_again() {
    let holds = |s: &mut Session, want: [f64; 2], when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        let got = ["P", "N"].map(|name| bodies.iter().find(|b| b["name"] == name).and_then(|b| b["volume_mm3"].as_f64()).unwrap());
        assert!(got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-9), "{when}: {got:?} not {want:?}");
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-beside-a-touching-piece-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [100.0, 100.0];
    holds(&mut s, saved, "shown as 0.71.0 saved them");
    let said = s.settle_recheck(true).join(" ");
    assert!(["P came out differently", "N came out differently"].iter().all(|m| said.contains(m)), "{said}");
    holds(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, [2100.0, 1900.0], "rebuilt");
    assert_areas(&mut s, [1200.0 + 40.0, 1200.0 - 40.0]);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #39274: Offset Face with the default settings on two cubes that share an edge, one body: the top
/// of the upper one moved out keeps the lower one, and a hole made after it in the moved top goes
/// down through the upper cube only.
#[test]
fn a_top_moved_beside_a_piece_that_shares_an_edge_keeps_the_piece() {
    for d in [0.2, 1.0, 1.5, 3.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [10, 0, -10], "length": 10, "width": 10, "height": 10, "operation": "join", "touching": "one_body"}),
        );
        run(&mut s, "solid.offset_face", json!({"faces": [[5, 5, 10]], "distance": d}));
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let (got, want) = (volume(&mut s), 2000.0 + 100.0 * d);
        assert!(rel(got, want) < 1e-9, "{d}: {got} not {want}");
        run(&mut s, "solid.box", json!({"corner": [3, 3, -1], "length": 4, "width": 4, "height": 20, "operation": "cut"}));
        let (got, want) = (volume(&mut s), want - 16.0 * (10.0 + d));
        assert!(rel(got, want) < 1e-9, "{d}, cut: {got} not {want}");
    }
}

/// Two pieces that end up crossing are not one inside the other, and neither is dropped. In `N`
/// the inner 10 cube's underside goes 25 down, out through the outer cube's floor: the walls
/// (64000 - 8000), the bar in the hollow (100 x 15) and the bar below the cube (100 x 10). In `P`
/// the small cube's near side goes 8, over the 5 between them and 3 into the big one: one body, the
/// big cube with a 10 x 5 x 5 bar on it.
#[test]
fn a_piece_moved_part_way_into_another_is_not_dropped() {
    let new = |s: &mut Session, name: &str, at: [f64; 3], side: f64| {
        run(s, "solid.box", json!({"corner": at, "length": side, "width": side, "height": side, "operation": "new", "body_name": name}));
    };
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let mut s = Session::default();
    new(&mut s, "N", [0.0; 3], 40.0);
    run(&mut s, "solid.box", json!({"corner": [10, 10, 10], "length": 20, "width": 20, "height": 20, "operation": "cut", "targets": ["N"]}));
    new(&mut s, "I", [15.0; 3], 10.0);
    run(&mut s, "solid.combine", json!({"target": "N", "tools": ["I"], "operation": "join"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[18, 18, 15]], "distance": 25, "body": "N"}));
    let (got, want) = (volume(&mut s), 56_000.0 + 1500.0 + 1000.0);
    assert!(rel(got, want) < 1e-9, "{got} not {want}");
    let mut s = Session::default();
    new(&mut s, "P", [0.0; 3], 20.0);
    new(&mut s, "Q", [25.0, 5.0, 5.0], 5.0);
    run(&mut s, "solid.combine", json!({"target": "P", "tools": ["Q"], "operation": "join"}));
    run(&mut s, "solid.offset_face", json!({"faces": [[25, 7, 7]], "distance": 8, "body": "P"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let [volume, area] = ["volume_mm3", "area_mm2"].map(|k| m["bodies"][0][k].as_f64().unwrap());
    assert!(rel(volume, 8000.0 + 10.0 * 25.0) < 1e-9 && rel(area, 2400.0 + 10.0 * 20.0) < 1e-9, "{volume} {area}");
}

/// A 60 x 50 x 20 block with a pocket and a closed hollow lies in the hollow of a box around it.
/// Its side is moved 36 in, past both. The pocket's walls would come out turned over, so the
/// block does not count as swallowed: the move is refused and the block stays.
#[test]
fn a_block_turned_over_by_its_move_is_not_dropped() {
    let mut s = Session::default();
    let mut cuboid = |at: [f64; 3], size: [f64; 3], more: serde_json::Value| {
        let mut p = json!({"corner": at, "length": size[0], "width": size[1], "height": size[2]});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        run(&mut s, "solid.box", p);
    };
    cuboid([0.0; 3], [60.0, 50.0, 20.0], json!({"operation": "new", "body_name": "P"}));
    cuboid([16.0, 10.0, 14.0], [14.0, 18.0, 30.0], json!({"operation": "cut", "targets": ["P"]}));
    cuboid([20.0, 15.0, 5.0], [3.0; 3], json!({"operation": "cut", "targets": ["P"]}));
    cuboid([-30.0; 3], [120.0, 110.0, 80.0], json!({"operation": "new", "body_name": "Out"}));
    cuboid([-10.0; 3], [80.0, 70.0, 40.0], json!({"operation": "cut", "targets": ["Out"]}));
    run(&mut s, "solid.combine", json!({"target": "P", "tools": ["Out"], "operation": "join"}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let want = 120.0 * 110.0 * 80.0 - 80.0 * 70.0 * 40.0 + 60_000.0 - 14.0 * 18.0 * 6.0 - 27.0;
    assert!(rel(volume(&mut s), want) < 1e-9);
    let moved = s.execute("solid.offset_face", &json!({"faces": [[1, 0, 1]], "distance": -36, "body": "P"}));
    assert!(moved.is_err(), "{moved:?}");
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-9, "{got} not {want}");
}

/// A block with a closed hollow of its own is grown on every side, from the hollow of a box around
/// it, exactly onto the hollow's walls (4) or onto the box's outside (10). The skins lie on each
/// other, so neither counts as inside the other: the move is refused, or gives the whole box less
/// the block's hollow.
#[test]
fn a_piece_grown_exactly_onto_another_skin_is_not_a_wrong_block() {
    for by in [4.0, 10.0] {
        let mut s = Session::default();
        let mut cuboid = |at: [f64; 3], size: [f64; 3], more: serde_json::Value| {
            let mut p = json!({"corner": at, "length": size[0], "width": size[1], "height": size[2]});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            run(&mut s, "solid.box", p);
        };
        cuboid([0.0; 3], [60.0, 50.0, 20.0], json!({"operation": "new", "body_name": "P"}));
        cuboid([40.0, 34.0, 4.0], [12.0; 3], json!({"operation": "cut", "targets": ["P"]}));
        cuboid([-10.0; 3], [80.0, 70.0, 40.0], json!({"operation": "new", "body_name": "Out"}));
        cuboid([-4.0; 3], [68.0, 58.0, 28.0], json!({"operation": "cut", "targets": ["Out"]}));
        run(&mut s, "solid.combine", json!({"target": "P", "tools": ["Out"], "operation": "join"}));
        let sides = json!([[2, 2, 20], [2, 2, 0], [0, 2, 2], [60, 2, 2], [2, 0, 2], [2, 50, 2]]);
        if s.execute("solid.offset_face", &json!({"faces": sides, "distance": by, "body": "P"})).is_ok() {
            let got = run(&mut s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
            let want = 80.0 * 70.0 * 40.0 - 12.0 * 12.0 * 12.0;
            assert!(rel(got, want) < 1e-9, "{by}: {got} not {want}");
        }
    }
}

/// #39494: `combine-cut-shrunk-past-its-middle-0.71.0.sc`, saved by SolidCraft 0.71.0
/// (`solidcraft-cli run --save`): a 60 x 50 x 30 `Block` cut by a 24 x 14 x 3 `Tool` (kept) shrunk
/// 1.8 with round edges, of which nothing is left; 0.71.0 cut a 20.4 x 10.4 x 0.6 pocket. Opened,
/// the block is shown as saved, and the rebuild keeps it so and says it; Undo shows it whole, the
/// step refused. Shrunk 0.5 instead, the step cuts the 23 x 13 x 2 that is left.
#[test]
fn a_cut_0_71_0_made_with_a_tool_shrunk_past_its_middle_is_kept_and_refused_when_it_runs_again() {
    let block = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Block").and_then(|b| b["volume_mm3"].as_f64()).unwrap()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/combine-cut-shrunk-past-its-middle-0.71.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = 90_000.0 - 20.4 * 10.4 * 0.6;
    assert!(rel(block(&mut s), saved) < 1e-9, "shown as 0.71.0 saved it: {}", block(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block came out differently"), "{said}");
    assert!(rel(block(&mut s), saved) < 1e-9, "kept as saved: {}", block(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(block(&mut s), 90_000.0) < 1e-9, "not cut: {}", block(&mut s));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_deref()).collect();
    assert!(matches!(refused[..], [e] if e.contains("nothing is left of the body")), "{refused:?}");
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "-0.5 mm"}));
    assert!(rel(block(&mut s), 90_000.0 - 23.0 * 13.0 * 2.0) < 1e-9, "{}", block(&mut s));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}
