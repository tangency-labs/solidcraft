use super::*;

/// The area of body `name` as the design shows it.
fn area(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": [name]}));
    m["bodies"][0]["area_mm2"].as_f64().unwrap()
}

/// `surface-extend-curved-inside-corner-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run
/// --save --allow-errors`): two sheets of the cylinder of radius 20 over x −10…10, so 40 asin(1/2)
/// long a width. `Sharp`, z 10…30, has its lower side, between square corners, extended 2, which
/// 0.69.2 built: 22 high. `Step` is cut with a step up from z = `Low` to 16 over half its width and
/// has the step's side extended 2 down; with `Low` = 10 that side is at an inside corner, and
/// 0.69.2 refused it (#37051). Opened, both show as saved; the rebuild leaves `Sharp` alone, extends
/// the step to z = 14, says `Step` came out differently and keeps the saved one, and Undo shows it.
#[test]
fn a_step_0_69_2_could_not_extend_is_built_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-curved-inside-corner-0.69.2.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let width = 40.0 * std::f64::consts::FRAC_PI_6;
    let (sharp, saved, built) = (22.0 * width, 17.0 * width, 18.0 * width);
    let grow = s.doc.find_feature("Grow step").unwrap().id;
    let error = |s: &Session| s.model.results.iter().find(|r| r.id == grow).and_then(|r| r.error.clone());
    assert!(error(&s).is_some_and(|e| e.contains("never meets the moved edge")), "{:?}", error(&s));
    assert!(rel(area(&mut s, "Sharp"), sharp) < 1e-6);
    assert!(rel(area(&mut s, "Step"), saved) < 1e-6);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.contains("Step came out differently") && !said.contains("Sharp"), "{said}");
    assert_eq!(error(&s), None);
    assert!(rel(area(&mut s, "Step"), saved) < 1e-6, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(area(&mut s, "Step"), built) < 1e-6, "{} vs {built}", area(&mut s, "Step"));
    assert!(rel(area(&mut s, "Sharp"), sharp) < 1e-6);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// `surface-extend-curved-sides-0.75.0.sc`, saved by SolidCraft 0.75.0, with sides it could extend:
/// `SheetA`, a loft through three bows, both its upright sides extended 11, which 0.75.0 left with a stray
/// edge (9, not 8); `Tube`, a half cylinder cut at a slant, its slanted side extended 5; and `Floor`, a square
/// trimmed by such a half cylinder that ends 2 short of it, extended and stitched. Opened and rebuilt, each
/// comes out as saved and nothing is said. Edited, each is what 0.75.0 makes of the same edit of that
/// file: its areas and edges here are those its CLI measured.
#[test]
fn curved_sides_0_75_0_extended_rebuild_and_edit_as_it_built_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-curved-sides-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shows = |s: &mut Session, what: &str, want: &[(&str, f64, u64)]| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), want.len(), "{what}");
        for (name, area, edges) in want {
            let b = bodies.iter().find(|b| b["name"] == *name).unwrap();
            let got = b["area_mm2"].as_f64().unwrap();
            // (the stray edge of `SheetA` is worth 0.004)
            assert!((got - area).abs() < 1e-4 && b["kernel"]["edges"] == *edges, "{what}: {name} {got} {}: not {area} {edges}", b["kernel"]["edges"]);
        }
    };
    let (loft, tube, floor) = (("SheetA", 1011.37988, 9), ("Tube", 538.62689, 6), ("Floor", 748.23002, 5));
    shows(&mut s, "as saved", &[loft, tube, floor]);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    shows(&mut s, "rebuilt", &[loft, tube, floor]);

    run(&mut s, "timeline.edit", json!({"feature": "Grow tube", "set": {"distance": 7}}));
    let tube = ("Tube", 606.09102, 6);
    shows(&mut s, "the tube's distance edited", &[loft, tube, floor]);
    run(&mut s, "timeline.edit", json!({"feature": "Join", "set": {"stitch": false}}));
    shows(&mut s, "the trim edited", &[loft, tube, ("Wall", 434.07075, 4), ("Floor", 314.15927, 1)]);
    run(&mut s, "edit.undo", json!({}));
    for (distance, area) in [(10, 977.18931), (12, 1045.59008)] {
        run(&mut s, "timeline.edit", json!({"feature": "Grow loft", "set": {"distance": distance}}));
        shows(&mut s, "the loft's distance edited", &[("SheetA", area, 8), tube, floor]);
    }
}

/// `surface-extend-further-side-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`): a
/// sheet 20 wide whose section is a wall 20 high, a floor 30 long and a second wall 18 high that bows
/// out by 0.5, the top of that one between rounds of radius 4; trimmed with `Strip`, 10 wide at z = 40,
/// both to be extended to meet. 0.75.0 carried the first wall up by 20, could not extend the second,
/// and built the trim without it. Opened, rebuilt, edited and undone it stays so, though the second
/// wall alone could be extended now.
#[test]
fn a_side_0_75_0_trimmed_without_is_still_left_out() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-further-side-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shows = |s: &mut Session, what: &str| {
        for (name, want) in [("U sheet", 1753.8382725316642), ("Strip", 600.0)] {
            let got = area(s, name);
            assert!(rel(got, want) < 1e-9, "{what}: {name} is {got}, not {want}");
        }
    };
    shows(&mut s, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    shows(&mut s, "rebuilt");
    run(&mut s, "timeline.edit", json!({"feature": "Meet U sheet", "set": {"keep_with": [[45, 10, 40]]}}));
    shows(&mut s, "edited");
    run(&mut s, "edit.undo", json!({}));
    shows(&mut s, "undone");
}

/// Opens fixture `file`, rebuilds it, then for each of `edits` sets that feature's distance, undoes it
/// and rebuilds it by setting the distance it had: its bodies have the areas `saved`, and after an edit
/// the one given has that area, to a billionth. Nothing is said on the way.
fn extensions_stay_as_saved(file: &str, saved: [(&str, f64); 2], edits: &[(&str, f64, f64, f64)]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shows = |s: &mut Session, what: &str, edited: Option<(&str, f64)>| {
        for (name, was) in saved {
            let want = edited.filter(|(body, _)| *body == name).map_or(was, |(_, area)| area);
            let got = area(s, name);
            assert!(rel(got, want) < 1e-9, "{file}, {what}: {name} is {got}, not {want}");
        }
    };
    shows(&mut s, "as saved", None);
    let said = s.settle_recheck(true).join(" ");
    assert!(s.model.recomputed > 0, "the saved extensions are another build's: evaluated again");
    assert!(said.is_empty(), "{said}");
    shows(&mut s, "rebuilt", None);
    for &(body, had, distance, area) in edits {
        let set = |s: &mut Session, d: f64| run(s, "timeline.edit", json!({"feature": format!("Grow {body}"), "set": {"distance": d}}));
        set(&mut s, distance);
        shows(&mut s, "edited", Some((body, area)));
        run(&mut s, "edit.undo", json!({}));
        shows(&mut s, "undone", None);
        set(&mut s, distance);
        set(&mut s, had);
        shows(&mut s, "edited back", None);
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// Two sides extended in one feature, the second picked at its end. `Square`, 20 by 20, by 1: its right
/// side first, then its top left corner. 0.75.0 took the edge nearest that point by then, the left side,
/// so an extension by `d` is 20 (20 + 2 d); 0.76.0 follows the edge the point picks first, the top, so it
/// is (20 + d)², and saves the very same feature. Only the format of the design tells the two apart.
/// Each is opened, rebuilt, edited and undone as the release that saved it does it.
///
/// `surface-extend-picks-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`), has
/// `Trap` as well, picked on its slanted right side and at the top of that: its areas are those 0.75.0
/// measures. (0.76.0 refuses it: "no edge at [8, 50, 20]".)
#[test]
fn picks_0_75_0_saved_are_found_by_their_points_as_it_found_them() {
    let (trap, half, four) = (400.171_371_719_619_23, 346.909_240_002_863_1, 477.101_174_660_979);
    extensions_stay_as_saved(
        "surface-extend-picks-0.75.0.sc",
        [("Square", 440.0), ("Trap", trap)],
        &[("Square", 1.0, 2.0, 480.0), ("Trap", 2.0, 0.5, half), ("Trap", 2.0, 4.0, four)],
    );
}

/// The same `Square` saved by SolidCraft 0.76.0 in `surface-extend-picks-0.76.0.sc`, and `Step`, an L 20
/// wide below z = 16 and 10 above it, up to 30, on an arc 1.5 deep below z = 10. Its step is extended up by
/// `d` first, which cuts the wall above it, picked 2 above the step, to 14 − d: 10 d and d (14 − d) more.
/// By 3 the point is on the piece the step added, which 0.75.0 would have extended (it refused this one).
#[test]
fn picks_0_76_0_saved_are_followed_as_it_followed_them() {
    // the segment of the circle through (±10, 0) and (0, −1.5)
    let r = (100.0 + 2.25) / 3.0;
    let segment = r * r * cad_geom::det::asin(10.0 / r) - 10.0 * (r - 1.5);
    let step = |d: f64| 20.0 * 6.0 + 10.0 * 14.0 + segment + 10.0 * d + d * (14.0 - d);
    extensions_stay_as_saved(
        "surface-extend-picks-0.76.0.sc",
        [("Square", 441.0), ("Step", step(3.0))],
        &[("Square", 1.0, 2.0, 484.0), ("Step", 3.0, 0.5, step(0.5)), ("Step", 3.0, 4.0, step(4.0))],
    );
}

/// That design of 0.76.0 with a change named in it that this build doesn't know, as a development build may
/// save it, read whole and around a feature this build can't read: it says a newer SolidCraft saved it, and its
/// extensions are made, edited and undone as 0.76.0 made them. (`Square` is 440 as 0.75.0 made it.)
#[test]
fn picks_0_76_0_saved_are_followed_in_a_file_with_an_unknown_change() {
    use std::io::Read as _;
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-picks-0.76.0.sc");
    let mut container = zip::ZipArchive::new(std::fs::File::open(fixture).unwrap()).unwrap();
    let mut design = String::new();
    container.by_name("document.json").unwrap().read_to_string(&mut design).unwrap();
    let mut file: Value = serde_json::from_str(&design).unwrap();
    file["format_pending"] = json!(["a-later-change"]);
    let dir = std::env::temp_dir().join(format!("sc_extend_picks_unknown_change_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for unread in [false, true] {
        if unread {
            file["features"].as_array_mut().unwrap().push(json!({"id": 900, "name": "Lattice1", "type": "gyroid_lattice", "cell": 2.5}));
        }
        let path = dir.join(format!("picks-{unread}.json"));
        std::fs::write(&path, file.to_string()).unwrap();
        let mut s = Session::default();
        let opened = run(&mut s, "doc.open", json!({"path": path}));
        assert!(opened["newer_file"]["unknown_changes"].to_string().contains("a-later-change"), "{opened}");
        assert_eq!(opened["newer_file"]["not_understood"].to_string().contains("gyroid_lattice"), unread, "{opened}");
        let step = area(&mut s, "Step");
        let shows = |s: &mut Session, what: &str, want: f64| {
            let got = area(s, "Square");
            assert!(rel(got, want) < 1e-9, "{what}: {got}, not {want}");
            assert!(rel(area(s, "Step"), step) < 1e-9, "{what}");
            let failed = s.model.results.iter().filter(|r| r.error.is_some()).count();
            assert_eq!(failed, usize::from(unread), "{what}: {:?}", s.model.results);
        };
        shows(&mut s, "opened", 441.0);
        run(&mut s, "timeline.edit", json!({"feature": "Grow Square", "set": {"distance": 2}}));
        shows(&mut s, "edited", 484.0);
        run(&mut s, "edit.undo", json!({}));
        shows(&mut s, "undone", 441.0);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
