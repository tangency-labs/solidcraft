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

/// The way round the message of the first names: each piece's faces stitched on their own, then joined.
#[test]
fn a_block_split_twice_is_stitched_piece_by_piece_and_joined() {
    let mut s = Session::default();
    let (length, width, height, r) = (400.0, 273.962_275_922_963_8, 192.000_433_396_939_94, 51.587_250_629_356_32);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": length, "width": width, "height": height, "body_name": "P"}));
    let hole = json!({"base": [260.797_178_742_575_34, 136.981_137_961_481_9, -1], "radius": r, "height": height + 2.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["P"]});
    run(&mut s, "solid.cylinder", hole);
    for (origin, normal) in [
        (
            [163.664_265_870_206_63, 118.260_838_683_597_1, 84.184_846_482_832_3],
            [0.074_244_555_025_070_1, 0.120_330_897_398_037_04, -0.961_877_402_907_777_9],
        ),
        ([235.759_762_413_699_46, 156.188_612_748_964_12, 80.354_886_625_964_78], [0.0, 1.0, 0.2]),
    ] {
        run(&mut s, "solid.split_body", json!({"body": "P", "plane": {"origin": origin, "normal": normal}}));
    }
    let names = |s: &Session| s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let pieces = names(&s);
    assert_eq!(pieces.len(), 3, "{pieces:?}");
    let mut sheets = Vec::new();
    for piece in &pieces {
        let before = names(&s);
        run(&mut s, "surface.unstitch", json!({"body": piece}));
        sheets.push(names(&s).into_iter().filter(|n| !before.contains(n)).collect::<Vec<_>>());
    }
    let said = s.execute("surface.stitch", &json!({"bodies": sheets.concat()})).unwrap_err().to_string();
    assert!(said.contains("two solids meet at (") && said.contains("can't be told apart there"), "{said}");
    assert!(!said.contains("overlap"), "{said}");
    for (k, sheets) in sheets.iter().enumerate() {
        run(&mut s, "surface.stitch", json!({"bodies": sheets, "body_name": format!("One{k}")}));
    }
    run(&mut s, "solid.combine", json!({"target": "One0", "tools": ["One1", "One2"], "operation": "join"}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let (got, want) = (m["total"]["volume_mm3"].as_f64().unwrap(), (length * width - std::f64::consts::PI * r * r) * height);
    assert!(m["body_count"].as_u64() == Some(1) && rel(got, want) < 1e-6, "{got} against {want}");
}
