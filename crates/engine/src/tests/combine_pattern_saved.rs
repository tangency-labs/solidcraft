use super::*;

/// The bodies' names and volumes, in the order the model holds them.
fn volumes(s: &mut Session) -> Vec<(String, f64)> {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().unwrap().iter().map(|b| (b["name"].as_str().unwrap().to_owned(), b["volume_mm3"].as_f64().unwrap())).collect()
}

#[track_caller]
fn holds(s: &mut Session, when: &str, want: &[(&str, f64)]) {
    let got = volumes(s);
    let same = got.len() == want.len() && want.iter().all(|(name, v)| got.iter().any(|(n, g)| n == name && (g - v).abs() < 1e-3));
    assert!(same, "{when}: {got:?} against {want:?}");
}

fn opened(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The stored names of the pattern `Row`'s copies, and whether they are read in order.
fn row_names(s: &Session) -> (Vec<String>, bool) {
    let row = s.doc.features.iter().find(|f| f.name == "Row").unwrap();
    (row.body_names.clone(), row.pattern_names_in_order)
}

/// #31067: `pattern-of-a-cut-plate-skipping-a-copy-0.69.0.sc`, saved by SolidCraft 0.69.0, holds a
/// 40 x 40 x 5 plate, a peg of radius 5 through it kept as a tool, the Combine that cuts the plate
/// with it, and a pattern (Row) of the plate and the Combine: four copies 100 apart, copy 2
/// skipped. 0.69.0 cut neither copy, `40 · 40 · 5`, and a rebuild there renamed them. A later step
/// raises the top of Plate (3) by 1. This build cuts each copy, `40 · 40 · 5 - π · 5² · 5`, and
/// the raised one is `40 · 40 · 6 - π · 5² · 6`.
///
/// Opened, both copies are kept as saved, the rebuild says each came out differently, and Undo
/// shows them rebuilt, under the same names, the later step still on its copy. The names stay
/// through a later edit.
#[test]
fn copies_of_a_cut_plate_left_uncut_by_0_69_0_say_so_and_keep_their_names() {
    let hole = PI * 25.0;
    let (plate, peg) = (("Plate", 8000.0 - 5.0 * hole), ("Peg", 20.0 * hole));
    let saved = [plate, peg, ("Plate (2)", 8000.0), ("Plate (3)", 9600.0)];
    let mut s = opened("pattern-of-a-cut-plate-skipping-a-copy-0.69.0.sc");
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true);
    for name in ["Plate (2)", "Plate (3)"] {
        let line = said.iter().find(|line| line.starts_with(&format!("{name} came out differently"))).unwrap_or_else(|| panic!("{name}: {said:?}"));
        assert!(line.contains("mm³ rebuilt") && line.contains("Undo shows the rebuilt one"), "{name}: {line}");
    }
    assert_eq!(said.len(), 2, "{said:?}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    let rebuilt = [plate, peg, ("Plate (2)", 8000.0 - 5.0 * hole), ("Plate (3)", 9600.0 - 6.0 * hole)];
    holds(&mut s, "rebuilt", &rebuilt);
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // Stored by place now: copies 2 to 4, the skipped one's place empty.
    run(&mut s, "timeline.edit", json!({"feature": "PlateBox", "set": {"height": "4"}}));
    assert_eq!(row_names(&s), (vec![String::new(), "Plate (2)".into(), "Plate (3)".into()], false));
    let thinner = [("Plate", 6400.0 - 4.0 * hole), peg, ("Plate (2)", 6400.0 - 4.0 * hole), ("Plate (3)", 8000.0 - 5.0 * hole)];
    holds(&mut s, "after an edit", &thinner);
}

/// The same plate, peg and Combine in a pattern of three with no copy skipped, its copies named
/// `Plate {i}`: 0.69.0 cut none of the named copies. They open the same way, under their names.
#[test]
fn named_copies_of_a_cut_plate_left_uncut_by_0_69_0_say_so_and_keep_their_names() {
    let hole = PI * 25.0;
    let (cut, peg) = (8000.0 - 5.0 * hole, ("Peg", 20.0 * hole));
    let saved = [("Plate", cut), peg, ("Plate 1", 8000.0), ("Plate 2", 8000.0)];
    let mut s = opened("pattern-of-a-cut-plate-with-named-copies-0.69.0.sc");
    holds(&mut s, "shown as saved", &saved);
    let said = s.settle_recheck(true);
    for name in ["Plate 1", "Plate 2"] {
        assert!(said.iter().any(|line| line.starts_with(&format!("{name} came out differently")) && line.contains("Undo")), "{name}: {said:?}");
    }
    assert_eq!(said.len(), 2, "{said:?}");
    holds(&mut s, "kept as saved", &saved);
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, "rebuilt", &[("Plate", cut), peg, ("Plate 1", cut), ("Plate 2", cut)]);
}

/// `pattern-of-a-peg-cutting-one-plate-skipping-a-copy-0.69.0.sc`, saved by SolidCraft 0.69.0, holds
/// a 700 x 40 x 5 plate, a peg of radius 5 and height 20 through it kept as a tool, the Combine that
/// cuts the plate with it, and a pattern (Row) of the peg and the Combine: four copies 100 apart,
/// copy 2 skipped. The plate is not copied, so it has three holes, `700 · 40 · 5 - 3 · π · 5² · 5`.
/// A later step cuts a 2 x 2 hole through Peg (2), the copy at x = 220: `π · 5² · 20 - 2 · 2 · 20`.
///
/// 0.69.0 stored these names by place, the skipped copy's empty, so they are read by place: the
/// copies keep their names and the later cut stays in its peg when the design is rebuilt.
#[test]
fn copies_of_a_peg_0_69_0_named_by_place_keep_their_names_and_the_later_cut() {
    let hole = PI * 25.0;
    let bodies = |plate: f64| [("Plate", plate - 15.0 * hole), ("Peg", 20.0 * hole), ("Peg (2)", 20.0 * hole - 80.0), ("Peg (3)", 20.0 * hole)];
    let by_place = (vec![String::new(), "Peg (2)".into(), "Peg (3)".into()], false);
    let file = "pattern-of-a-peg-cutting-one-plate-skipping-a-copy-0.69.0.sc";
    // In a window the saved model is shown at first and rebuilt beside it; without one, as the
    // command line opens it, the design is rebuilt from the stored names alone.
    for window in [false, true] {
        let mut s = if window {
            opened(file)
        } else {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file)}));
            s
        };
        holds(&mut s, "opened", &bodies(140_000.0));
        assert_eq!(s.settle_recheck(true), Vec::<String>::new());
        assert_eq!(row_names(&s), by_place, "window {window}");
        // Rebuilt 41 wide: `700 · 41 · 5` before the holes.
        run(&mut s, "timeline.edit", json!({"feature": "PlateBox", "set": {"width": "41"}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        holds(&mut s, "after an edit", &bodies(143_500.0));
        assert_eq!(row_names(&s), by_place, "window {window}, after an edit");
        let m = run(&mut s, "inspect.measure", json!({}));
        for (name, x) in [("Peg (2)", 215.0), ("Peg (3)", 315.0)] {
            let left = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap()["bbox"]["min"][0].as_f64().unwrap();
            assert!((left - x).abs() < 1e-3, "{name} starts at {left}");
        }
    }
}

/// A design 0.69.0 saved with such a pattern opens however large it is, and its names are read in
/// order as in a small one: 18 sketches of 5,000 lines take more memory as JSON values than an older
/// design may.
#[test]
fn a_large_design_with_a_patterned_combine_saved_by_0_69_0_opens() {
    use super::patch_half_discs_saved::{fixture_text, with_large_sketches};
    use solidcraft_doc::{format::read, json_budget};
    let text = fixture_text("pattern-of-a-cut-plate-skipping-a-copy-0.69.0.sc");
    let large = with_large_sketches(&text);
    assert!(json_budget::from_str_bounded(&large, json_budget::MAX_VALUE_MEMORY_BYTES).is_err(), "larger than an older design may be");
    let (small, opened) = (read(&text).unwrap(), read(&large).unwrap());
    let own = small.features.len();
    assert_eq!(opened.features.len(), own + 18);
    assert_eq!(opened.features[..own], small.features[..]);
    let marked: Vec<&str> = opened.features.iter().filter(|f| f.pattern_names_in_order).map(|f| f.name.as_str()).collect();
    assert_eq!(marked, ["Row"]);
}
