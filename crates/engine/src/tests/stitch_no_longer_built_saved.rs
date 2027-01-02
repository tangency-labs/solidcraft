use super::*;

/// `name` opened, checked again and computed again: the one body it was saved with stays shown and
/// has this volume, only the Stitch reports, and it says `why` and the way round.
#[track_caller]
fn keeps_its_saved_body(name: &str, saved: f64, why: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(m["body_count"].as_u64() == Some(1) && rel(got, saved) < 1e-6, "{name}, {when}: {m}");
        assert!(s.world_state().unwrap().body("Sewn").is_some(), "{name}, {when}: shown");
    };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    holds(&mut s, "kept as saved");
    assert!(said.contains("Stitch1") && said.contains(why) && said.contains("of each solid on their own"), "{name}: {said}");
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, "after Compute All");
    let wrong: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(wrong.len() <= 1, "{name}: {wrong:?}");
}

/// solidcraft#43775: two parts whose Stitch 0.77.0 built with a wrong volume, and which is refused now.
/// Each opens and keeps the body it was saved with.
///
/// A drilled block split twice, its three pieces taken apart into faces and stitched in one go: they
/// only touch, and hold 400 x 273.962 x 192 less the hole of 51.587, 19,435,121.84. 0.77.0 saved
/// 1,428,559.99. A tube with a plug and a disc on top, the plug 9.057 into the disc: 252,374.135
/// together, saved as 198,768.174.
#[test]
fn a_stitch_0_77_0_built_and_that_is_refused_now_keeps_its_saved_body() {
    keeps_its_saved_body("stitch-block-split-twice-0.77.0.sc", 1_428_559.994_276_527, "can't be told apart there");
    keeps_its_saved_body("stitch-plug-standing-into-a-disc-0.77.0.sc", 198_768.174_498_451_15, "close into solids that overlap");
}

/// `parts` made by `build`, each taken apart into its faces: all of them stitched in one go, the
/// faces from the one after the first `skipped` on and then those, are refused with `why`; each
/// stitched on its own and then joined, as the message says, hold `want`.
#[track_caller]
fn the_way_round_holds(build: &[(&str, serde_json::Value)], parts: usize, skipped: usize, why: &str, want: f64) {
    let mut s = Session::default();
    for (command, params) in build {
        run(&mut s, command, params.clone());
    }
    let names = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let pieces = names(&s);
    assert_eq!(pieces.len(), parts, "{pieces:?}");
    let mut sheets = Vec::new();
    for piece in &pieces {
        let before = names(&s);
        run(&mut s, "surface.unstitch", json!({"body": piece}));
        sheets.push(names(&s).into_iter().filter(|n| !before.contains(n)).collect::<Vec<_>>());
    }
    let holds = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let got = m["total"]["volume_mm3"].as_f64().unwrap();
        assert!(m["body_count"].as_u64() == Some(1) && rel(got, want) < 1e-6, "{got} against {want}");
    };
    let mut faces = sheets.concat();
    if skipped > 0 {
        // As Unstitch orders them they build.
        run(&mut s, "surface.stitch", json!({"bodies": faces}));
        holds(&mut s);
        run(&mut s, "edit.undo", json!({}));
        faces.rotate_left(skipped);
    }
    let said = s.execute("surface.stitch", &json!({"bodies": faces})).unwrap_err().to_string();
    assert!(said.contains(why) && said.contains("of each solid on their own"), "{said}");
    for (k, sheets) in sheets.iter().enumerate() {
        run(&mut s, "surface.stitch", json!({"bodies": sheets, "body_name": format!("One{k}")}));
    }
    let tools: Vec<_> = (1..parts).map(|k| format!("One{k}")).collect();
    run(&mut s, "solid.combine", json!({"target": "One0", "tools": tools, "operation": "join"}));
    holds(&mut s);
}

/// The way round the message names, on two blocks split twice. The first is the saved one above. The
/// second has a rounded edge and a step that cuts into its hole; split and joined again it is the
/// block before the split. Which order of the faces the Stitch gets decides whether it can tell the
/// solids apart: in these two the volume came out wrong before, 1,428,559.99 and 3,247,012.69.
#[test]
fn a_block_split_twice_is_stitched_piece_by_piece_and_joined() {
    let (length, width, height, r) = (400.0, 273.962_275_922_963_8, 192.000_433_396_939_94, 51.587_250_629_356_32);
    let split = |origin: [f64; 3], normal: [f64; 3]| ("solid.split_body", json!({"body": "P", "plane": {"origin": origin, "normal": normal}}));
    let block = |w: f64, h: f64| ("solid.box", json!({"corner": [0, 0, 0], "length": 400, "width": w, "height": h, "body_name": "P"}));
    let hole = |x: f64, y: f64, r: f64, h: f64| {
        ("solid.cylinder", json!({"base": [x, y, -1], "radius": r, "height": h + 2.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]}))
    };
    let first = [
        block(width, height),
        hole(260.797_178_742_575_34, 136.981_137_961_481_9, r, height),
        split(
            [163.664_265_870_206_63, 118.260_838_683_597_1, 84.184_846_482_832_3],
            [0.074_244_555_025_070_1, 0.120_330_897_398_037_04, -0.961_877_402_907_777_9],
        ),
        split([235.759_762_413_699_46, 156.188_612_748_964_12, 80.354_886_625_964_78], [0.0, 1.0, 0.2]),
    ];
    the_way_round_holds(&first, 3, 14, "can't be told apart there", (length * width - std::f64::consts::PI * r * r) * height);

    let (width, height) = (269.669_807_343_186_56, 298.019_954_290_839_17);
    let step = json!({"corner": [140, 80.900_942_202_955_96, 178.811_972_574_503_5], "length": 120, "width": 80.900_942_202_955_96, "height": height, "operation": "cut", "targets": ["P"]});
    let mut second = vec![
        block(width, height),
        hole(271.392_605_212_046_53, 134.834_903_671_593_28, 36.242_441_905_599_92, height),
        ("solid.fillet", json!({"edges": [[0, 0, 149.009_977_145_419_58]], "radius": 40.450_471_101_477_98, "body": "P"})),
        ("solid.box", step),
    ];
    let mut whole = Session::default();
    for (command, params) in &second {
        run(&mut whole, command, params.clone());
    }
    let want = run(&mut whole, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    second.push(split(
        [251.078_517_617_784_6, 140.206_677_349_347_1, 152.908_321_113_002_16],
        [0.351_058_764_268_398_44, -0.990_471_788_111_624_3, -0.130_372_540_368_009_38],
    ));
    second.push(split([150.427_107_352_611_64, 157.886_570_518_504_47, 136.973_098_781_607_1], [0.0, 1.0, 0.2]));
    the_way_round_holds(&second, 3, 24, "can't be told apart there", want);
}

/// The other message's way round, on the saved plug and disc: the tube and its plug fill a cylinder,
/// and the disc stands on it with the plug's end inside.
#[test]
fn a_plug_standing_into_a_disc_is_stitched_solid_by_solid_and_joined() {
    let (r, bore, disc) = (49.965_179_957_927_46, 20.834_791_307_390_503, 27.395_853_595_423_393);
    let (h, plug, top) = (27.973_251_966_667_316, 37.030_242_350_276_716, 13.986_625_983_333_658);
    let cylinder = |name: &str, z: f64, r: f64, h: f64| {
        ("solid.cylinder", json!({"base": [0, 0, z], "radius": r, "height": h, "axis": [0, 0, 1], "operation": "new", "body_name": name}))
    };
    let cut = json!({"base": [0, 0, -1], "radius": bore, "height": h + 2.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]});
    let build = [cylinder("P", 0.0, r, h), ("solid.cylinder", cut), cylinder("Q", 0.0, bore, plug), cylinder("T", h, disc, top)];
    the_way_round_holds(&build, 3, 0, "close into solids that overlap", std::f64::consts::PI * (r * r * h + disc * disc * top));
}

/// A ring of 15 round a post of 5 twice as high, stitched by 0.73.0, and the post's upper rim rounded
/// by 1. 0.73.0 named the post's wall by its place among the faces of the Stitch, which sewed ring and
/// post in one go. Each solid sewn alone comes in another order, and the saved name still means the
/// post's wall: the round is on its rim when the height changes, and in the file saved then.
/// With h = 10: 200 pi h + 25 pi 2h less 2 pi (4 (1 - pi/4) + 1/6), 7847.541, as 0.73.0 saved it.
#[test]
fn a_wall_named_by_its_place_in_a_stitch_of_0_73_0_is_the_same_wall() {
    use std::f64::consts::PI;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/stitch-ring-and-post-rim-rounded-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let holds = |s: &mut Session, h: f64, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let (got, want) = (m["total"]["volume_mm3"].as_f64().unwrap(), 250.0 * PI * h - 2.0 * PI * (4.0 * (1.0 - PI / 4.0) + 1.0 / 6.0));
        assert!(m["body_count"].as_u64() == Some(1) && rel(got, want) < 1e-8, "{when}: {got} against {want}");
    };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, 10.0, "shown as saved");
    s.settle_recheck(true);
    holds(&mut s, 10.0, "checked");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
    holds(&mut s, 12.0, "higher");
    let dir = tempfile::tempdir().unwrap();
    let again = dir.path().join("again.sc");
    run(&mut s, "file.save_as", json!({"path": again}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": again}));
    holds(&mut s, 12.0, "saved and opened again");
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "10 mm"}));
    holds(&mut s, 10.0, "and changed back");
}

/// Two blocks that share a wall, 30 x 20 x h and beside it 20 x 20 x 2h, stitched by 0.73.0 with h = 10.
/// In one design both tops are then opened by a Shell of 1, in the other the higher top is moved out
/// by 2. Each still finds its faces when the height changes.
/// Shell: (600 h - 28 * 18 (h - 1)) + (800 h - 18 * 18 (2h - 1)), 3308 with h = 10. Moved: 1400 h + 800.
#[test]
fn a_shell_and_a_moved_face_on_a_stitch_of_0_73_0_follow_a_changed_height() {
    let shelled = |h: f64| 600.0 * h - 504.0 * (h - 1.0) + 800.0 * h - 324.0 * (2.0 * h - 1.0);
    let moved = |h: f64| 1400.0 * h + 800.0;
    for (file, want) in [("shelled", &shelled as &dyn Fn(f64) -> f64), ("top-moved", &moved)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/stitched-step-{file}-0.73.0.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s.settle_recheck(true);
        for h in [10.0, 10.5, 14.0] {
            run(&mut s, "parameters.change", json!({"name": "h", "expression": format!("{h} mm")}));
            let m = run(&mut s, "inspect.measure", json!({}));
            let got = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!(m["body_count"].as_u64() == Some(1) && rel(got, want(h)) < 1e-9, "{file}, {h}: {got} against {}", want(h));
        }
    }
}
