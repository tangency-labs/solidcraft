use super::*;

/// `surface-extend-up-to-bodies-0.75.0.sc`, saved by SolidCraft 0.75.0, with extensions it could build:
/// `Wide`, a flat square whose side goes up to the plane of `Stop`, a block narrower than it; `Half`, a half
/// cylinder cut at a slant, up to the block `Lid`; `Flat`, a quarter cylinder run off tangent up to a plane;
/// `Strip`, the same with an Angle strip at 20° up to the block `Post`; and `Floor`, a square trimmed by a half
/// cylinder that ends 2 short of it, extended and stitched. Opened and rebuilt, each comes out as saved:
/// every result is this build's then, where those of the extensions and the stitched trim, whose numbers
/// have gone up since, were the file's.
/// Edited, each is what 0.75.0 makes of the same edit of that file: the areas and edges here are those
/// its CLI measured.
#[test]
fn extensions_up_to_bodies_0_75_0_built_rebuild_and_edit_as_it_built_them() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-up-to-bodies-0.75.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let shows = |s: &mut Session, what: &str, want: &[(&str, f64, u64)]| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        // (the three blocks besides)
        assert_eq!(bodies.len(), want.len() + 3, "{what}");
        for (name, area, edges) in want {
            let b = bodies.iter().find(|b| b["name"] == *name).unwrap();
            let got = b["area_mm2"].as_f64().unwrap();
            assert!(rel(got, *area) < 1e-6 && b["kernel"]["edges"] == *edges, "{what}: {name} {got} {}: not {area} {edges}", b["kernel"]["edges"]);
        }
    };
    let [wide, half, flat, strip, floor] =
        [("Wide", 600.0, 4), ("Half", 785.398163, 4), ("Flat", 614.159265, 4), ("Strip", 633.412597, 7), ("Floor", 748.230016, 5)];
    shows(&mut s, "as saved", &[wide, half, flat, strip, floor]);
    // The features whose results are another build's: one this build made has this build's numbers.
    let theirs = |s: &Session| -> Vec<String> { s.model.results.iter().filter(|r| r.result_tag().is_none()).map(|r| r.name.clone()).collect() };
    let saved = theirs(&s);
    assert!(["Grow wide", "Grow half", "Grow flat", "Grow strip", "Join"].iter().all(|n| saved.iter().any(|t| t == n)), "{saved:?}");
    assert!(s.model.recomputed == 0 && s.rechecking(), "shown as saved at once");
    let said = s.settle_recheck(true).join(" ");
    assert_eq!(theirs(&s), Vec::<String>::new(), "the rebuild was not made, or not taken");
    assert!(!said.contains("came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    shows(&mut s, "rebuilt", &[wide, half, flat, strip, floor]);

    let mut edit = |feature: &str, set: Value, want: &[(&str, f64, u64)]| {
        run(&mut s, "timeline.edit", json!({"feature": feature, "set": set}));
        shows(&mut s, feature, want);
    };
    let wide = ("Wide", 700.0, 4);
    edit("Stop box", json!({"corner": [35, 5, -2]}), &[wide, half, flat, strip, floor]);
    let half = ("Half", 691.150384, 4);
    edit("Lid box", json!({"corner": [85, -5, 22]}), &[wide, half, flat, strip, floor]);
    let strip = ("Strip", 618.787249, 7);
    edit("Grow strip", json!({"angle": 10}), &[wide, half, flat, strip, floor]);
    edit("Join", json!({"stitch": false}), &[wide, half, flat, strip, ("Floor", 314.159265, 1), ("Wall", 434.070751, 4)]);
}
