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
