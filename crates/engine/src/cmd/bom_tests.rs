use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::bom::{self, Bom, Group, Mass, Request, Tree, Unknown, View};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A folder of its own for one test's files.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-bom-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A plate placed three times, and a hinge subassembly (no bodies of its own) placed twice
/// that holds one pin: the plate has 3 occurrences, the pin 2 (one in each hinge).
fn assembly() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Hinge", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Pin", "parent": "Hinge"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 30}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for x in [50, 100] {
        run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [x, 0, 0]}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Hinge", "translate": [0, 50, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "PL-100", "description": "Plate, 3 mm", "revision": "B"}));
    run(
        &mut s,
        "component.metadata.set",
        json!({"component": "Pin", "part_number": "PN-040", "description": "Pin 4 x 30", "properties": {"finish": "zinc"}}),
    );
    s
}

fn summary(r: &Value) -> Vec<(String, String, u64)> {
    r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().to_string(), r["definition"].as_str().unwrap().to_string(), r["count"].as_u64().unwrap()))
        .collect()
}

#[test]
fn flat_counts_parts_through_subassemblies_and_top_counts_children() {
    let mut s = assembly();
    let undo = s.undo.len();
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(summary(&flat), [("PL-100".into(), "Plate".into(), 3), ("PN-040".into(), "Pin".into(), 2)], "{flat}");
    assert_eq!(flat["total_occurrences"], 5);
    assert_eq!(flat["rows"][0]["item"], 1);
    assert_eq!(flat["rows"][0]["description"], "Plate, 3 mm");
    assert_eq!(flat["rows"][0]["revision"], "B");
    assert_eq!(flat["rows"][1]["properties"], json!({"finish": "zinc"}));

    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(summary(&top), [("PL-100".into(), "Plate".into(), 3), (String::new(), "Hinge".into(), 2)], "{top}");
    assert_eq!(top["total_occurrences"], 5);

    // One subassembly's own bill of materials.
    let hinge = run(&mut s, "assembly.bom", json!({"component": "Hinge"}));
    assert_eq!(summary(&hinge), [("PN-040".into(), "Pin".into(), 1)]);
    assert_eq!(s.undo.len(), undo, "the bill of materials only reads");
}

/// A plate, and a bolt of two bodies (a head and a shank) placed once: the seed placement that body
/// patterns and mirrors in the assembly repeat. The bolt's occurrence and component.
fn bolted() -> (Session, u64, u64) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 3, "corner": [0, 0, -20]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let made = run(&mut s, "component.create", json!({"name": "Bolt"}));
    let (bolt, component) = (made["occurrence"].as_u64().unwrap(), made["component"].as_u64().unwrap());
    run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 4, "base": [10, 10, 0], "operation": "new", "body_name": "Head"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 4, "height": 12, "base": [10, 10, -12], "operation": "new", "body_name": "Shank"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Bolt", "part_number": "BOLT-M4"}));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "PL-100"}));
    (s, bolt, component)
}

/// The bolts and plates a list counts.
fn bolts_and_plates(bolts: u64) -> [(String, String, u64); 2] {
    [("BOLT-M4".into(), "Bolt".into(), bolts), ("PL-100".into(), "Plate".into(), 1)]
}

/// The bodies the bolt owns: its own two and the copies that joined it.
fn bolt_bodies(s: &Session, component: u64) -> usize {
    let state = s.model.state();
    s.doc.model_body_components(&state).into_iter().filter(|c| *c == component).count()
}

/// Copies a body pattern in the assembly makes of a placed part's bodies, through its placement, are
/// more of that part (one seed bolt and its copies as bodies): every view counts them, and the
/// bolt's row still weighs one bolt.
#[test]
fn a_body_pattern_of_a_placed_part_counts_each_copy_as_a_part() {
    let (mut s, bolt, component) = bolted();
    let before = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(summary(&before), bolts_and_plates(1), "{before}");
    let one_bolt = grams(&before["rows"][0]).unwrap();
    let total = |r: &Value| r["total_mass_g"].as_f64().unwrap();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Head", "Shank"], "placements": [[bolt], [bolt]], "dir1": [1, 0, 0], "count1": 4, "spacing1": 20}),
    );
    assert_eq!(bolt_bodies(&s, component), 8, "the copies joined the bolt, placed once");
    for levels in ["flat", "top", "all"] {
        let r = run(&mut s, "assembly.bom", json!({"levels": levels, "mass": true}));
        assert_eq!(summary(&r), bolts_and_plates(4), "{levels}: {r}");
        assert_eq!(r["total_occurrences"], 5, "{levels}: {r}");
        assert_eq!(grams(&r["rows"][0]), Some(one_bolt), "{levels}: one bolt weighs one bolt: {r}");
        let more = total(&r) - total(&before);
        assert!((more - 3.0 * one_bolt).abs() <= 1e-6 * total(&r), "{levels}: the assembly weighs three bolts more: {r}");
    }
}

/// A copy given its own mass, or left out of the mass (`body.mass`), is not one more of the first
/// body: both masses count. Copies given the same mass are the same part again.
#[test]
fn a_patterned_copy_with_its_own_mass_is_not_one_more_of_the_part() {
    let (mut s, bolt, component) = bolted();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": ["Head", "Shank"], "placements": [[bolt], [bolt]], "dir1": [1, 0, 0], "count1": 2, "spacing1": 20}),
    );
    let state = s.model.state();
    let owners = s.doc.model_body_components(&state);
    let own: Vec<String> = state.bodies.iter().zip(owners).filter(|(_, c)| *c == component).map(|(b, _)| b.name.clone()).collect();
    assert_eq!(own.len(), 4, "{own:?}");
    for name in &own {
        run(&mut s, "body.mass", json!({"body": name, "mass": 1.0}));
    }
    let bolts = |s: &mut Session| {
        let r = run(s, "assembly.bom", json!({"mass": true}));
        let row = r["rows"].as_array().unwrap().iter().find(|row| row["part_number"] == "BOLT-M4").unwrap().clone();
        (row["count"].as_u64().unwrap(), grams(&row).unwrap())
    };
    assert_eq!(bolts(&mut s), (2, 2000.0), "two bolts of 2 kg");
    let copy = own.iter().find(|name| !["Head", "Shank"].contains(&name.as_str())).unwrap().clone();
    run(&mut s, "body.mass", json!({"body": copy, "mass": 2.0}));
    assert_eq!(bolts(&mut s), (1, 5000.0), "1 + 1 + 1 + 2 kg");
    run(&mut s, "body.mass", json!({"body": copy, "include": false}));
    assert_eq!(bolts(&mut s), (1, 3000.0), "the copy left out weighs nothing");
}

/// A mirror of a placed part's bodies through its placement is one more of the part, and a pattern of
/// the part's bodies and of that mirror image counts each copy of a copy for the body first copied.
#[test]
fn a_body_mirror_of_a_placed_part_counts_its_image_as_a_part() {
    let (mut s, bolt, component) = bolted();
    let mirror =
        run(&mut s, "solid.mirror", json!({"bodies": ["Head", "Shank"], "placements": [[bolt], [bolt]], "plane": "YZ"}))["feature"].as_u64().unwrap();
    assert_eq!(bolt_bodies(&s, component), 4, "the images joined the bolt, placed once");
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(summary(&r), bolts_and_plates(2), "{r}");
    assert_eq!(r["total_occurrences"], 3, "{r}");

    let images: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == mirror).map(|b| b.name.clone()).collect();
    assert_eq!(images.len(), 2, "{images:?}");
    let bodies: Vec<&str> = ["Head", "Shank"].into_iter().chain(images.iter().map(String::as_str)).collect();
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"bodies": bodies, "placements": [[bolt], [bolt], [bolt], [bolt]], "dir1": [0, 1, 0], "count1": 2, "spacing1": 30}),
    );
    assert_eq!(bolt_bodies(&s, component), 8);
    let r = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(summary(&r), bolts_and_plates(4), "{r}");
}

/// A plate, and a bracket of one body placed once: an L of two legs, and with `handed` a third leg
/// sideways, so that no plane mirrors it onto itself (a left-hand bracket). The bracket's occurrence.
fn bracketed(handed: bool) -> (Session, u64) {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 3, "corner": [0, 0, -20]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let bracket = run(&mut s, "component.create", json!({"name": "Bracket"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 40, "width": 6, "height": 6, "corner": [10, 10, 0], "body_name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 15, "corner": [10, 10, 0], "operation": "join", "targets": ["Bracket"]}));
    if handed {
        run(&mut s, "solid.box", json!({"length": 6, "width": 25, "height": 6, "corner": [10, 10, 0], "operation": "join", "targets": ["Bracket"]}));
    }
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "part_number": "BR-40"}));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "PL-100"}));
    (s, bracket)
}

/// A mirror image of a handed part is its other hand, another part (a left and a right bracket): the
/// bracket counts once, its image staying one of its bodies as before. A bracket that is its own
/// mirror image (a plain L, symmetric about its mid-width) counts its image as one more. Either way
/// the assembly weighs both.
#[test]
fn a_body_mirror_of_a_handed_part_is_not_counted_as_the_part() {
    let brackets = |n: u64| -> [(String, String, u64); 2] { [("BR-40".into(), "Bracket".into(), n), ("PL-100".into(), "Plate".into(), 1)] };
    let total = |r: &Value| r["total_mass_g"].as_f64().unwrap();
    for (handed, count) in [(true, 1), (false, 2)] {
        let (mut s, bracket) = bracketed(handed);
        let before = run(&mut s, "assembly.bom", json!({"mass": true}));
        assert_eq!(summary(&before), brackets(1), "handed {handed}: {before}");
        let one = grams(&before["rows"][0]).unwrap();
        run(&mut s, "solid.mirror", json!({"bodies": ["Bracket"], "placements": [[bracket]], "plane": "YZ"}));
        for levels in ["flat", "top", "all"] {
            let r = run(&mut s, "assembly.bom", json!({"levels": levels, "mass": true}));
            assert_eq!(summary(&r), brackets(count), "handed {handed}, {levels}: {r}");
            assert_eq!(r["total_occurrences"], count + 1, "handed {handed}, {levels}: {r}");
            let row = grams(&r["rows"][0]).unwrap();
            let expected_row = if handed { 2.0 * one } else { one };
            assert!((row - expected_row).abs() <= 1e-6 * expected_row, "handed {handed}, {levels}: row {row}, expected {expected_row}: {r}");
            let more = total(&r) - total(&before);
            assert!((more - one).abs() <= 1e-6 * total(&r), "handed {handed}, {levels}: the assembly weighs one bracket more: {r}");
        }
    }
}

/// Copies a part's own features make of its bodies are part of its design (a part of several bodies),
/// not more of it: the bill of materials counts the part as placed, as with no copy at all.
#[test]
fn a_parts_own_body_pattern_leaves_its_count() {
    let (mut s, _, component) = bolted();
    run(&mut s, "component.activate", json!({"component": "Bolt"}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Head", "Shank"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20}));
    run(&mut s, "component.activate", json!({"component": 0}));
    assert_eq!(bolt_bodies(&s, component), 6);
    for levels in ["flat", "top", "all"] {
        let r = run(&mut s, "assembly.bom", json!({"levels": levels}));
        assert_eq!(summary(&r), bolts_and_plates(1), "{levels}: {r}");
        assert_eq!(r["total_occurrences"], 2, "{levels}: {r}");
    }
}

/// A mirrored copy given a different material from its seed is not physically the same part: the
/// copies stay as bodies so the bill of materials and `total_mass_g` report every body's real mass.
#[test]
fn a_mirrored_copy_with_another_material_keeps_its_own_mass() {
    let (mut s, bolt, component) = bolted();
    let total = |r: &Value| r["total_mass_g"].as_f64().unwrap();
    let real_mass = |s: &Session| -> f64 { s.model.state().bodies.iter().map(|b| b.volume().unwrap() * s.doc.density(&b.name) / 1000.0).sum() };
    let bolt_real_mass = |s: &Session| -> f64 {
        let state = s.model.state();
        state
            .bodies
            .iter()
            .zip(s.doc.model_body_components(&state))
            .filter(|(_, owner)| *owner == component)
            .map(|(b, _)| b.volume().unwrap() * s.doc.density(&b.name) / 1000.0)
            .sum()
    };
    let mirror =
        run(&mut s, "solid.mirror", json!({"bodies": ["Head", "Shank"], "placements": [[bolt], [bolt]], "plane": "YZ"}))["feature"].as_u64().unwrap();
    let images: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == mirror).map(|b| b.name.clone()).collect();
    assert_eq!(images.len(), 2, "{images:?}");

    let same = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(summary(&same), bolts_and_plates(2), "{same}");
    let two_same_mass = total(&same);

    // Give one mirror image another material: the copies are no longer identical to the seed.
    run(&mut s, "material.assign", json!({"bodies": [images[0].as_str()], "material": "Aluminum"}));
    let expected_total = real_mass(&s);
    let expected_bolt = bolt_real_mass(&s);
    assert!((expected_total - two_same_mass).abs() > 1e-3, "aluminum must change the real mass");
    for levels in ["flat", "top", "all"] {
        let r = run(&mut s, "assembly.bom", json!({"levels": levels, "mass": true}));
        assert_eq!(summary(&r), bolts_and_plates(1), "{levels}: {r}");
        assert_eq!(r["total_occurrences"], 2, "{levels}: {r}");
        assert!((total(&r) - expected_total).abs() <= 1e-6 * expected_total, "{levels}: expected {expected_total}, got {r}");
        let row_mass = r["rows"][0]["mass_g"].as_f64().unwrap();
        assert!((row_mass - expected_bolt).abs() <= 1e-6 * expected_bolt, "{levels}: expected bolt {expected_bolt}, got {r}");
        let material = r["rows"][0]["material"].as_str().unwrap();
        assert!(material.contains("Aluminum") && material.contains("Default"), "{levels}: {r}");
    }

    // Matching the seed's material to the mirror images makes them identical parts again.
    run(&mut s, "material.assign", json!({"bodies": ["Head", "Shank", images[0].as_str(), images[1].as_str()], "material": "Aluminum"}));
    let matched_total = real_mass(&s);
    let matched = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(summary(&matched), bolts_and_plates(2), "{matched}");
    assert_eq!(matched["total_occurrences"], 3, "{matched}");
    assert!((total(&matched) - matched_total).abs() <= 1e-6 * matched_total, "expected {matched_total}, got {matched}");
}

/// A mirrored copy given its own body appearance is no longer identical to its seed and stays as a
/// body; clearing the override or giving the same appearance to seed and copy counts them again.
#[test]
fn a_mirrored_copy_with_another_appearance_stays_as_bodies() {
    let (mut s, bolt, _) = bolted();
    let mirror =
        run(&mut s, "solid.mirror", json!({"bodies": ["Head", "Shank"], "placements": [[bolt], [bolt]], "plane": "YZ"}))["feature"].as_u64().unwrap();
    let images: Vec<String> = s.model.state().bodies.iter().filter(|b| b.feature == mirror).map(|b| b.name.clone()).collect();
    assert_eq!(images.len(), 2, "{images:?}");
    assert_eq!(summary(&run(&mut s, "assembly.bom", json!({}))), bolts_and_plates(2));

    run(&mut s, "appearance.assign", json!({"bodies": [images[0].as_str()], "color": "#cc3300"}));
    let overridden = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(summary(&overridden), bolts_and_plates(1), "{overridden}");
    assert_eq!(overridden["total_occurrences"], 2, "{overridden}");

    run(&mut s, "appearance.assign", json!({"bodies": [images[0].as_str()]}));
    assert_eq!(summary(&run(&mut s, "assembly.bom", json!({}))), bolts_and_plates(2));

    // Painting the seed propagates to its mirror image, so both still match.
    run(&mut s, "appearance.assign", json!({"bodies": ["Head"], "color": "#2255aa"}));
    assert_eq!(summary(&run(&mut s, "assembly.bom", json!({}))), bolts_and_plates(2));
}

/// Steel plates of 60 x 40 x 8 mm: one placed part, and `P (2)` and `P (3)` made of its body by a
/// pattern in the assembly, 100 mm apart. (#42549)
fn three_plates() -> Session {
    let mut s = Session::default();
    let plate = run(&mut s, "component.create", json!({"name": "Plate"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "corner": [0, 0, 0], "body_name": "P", "operation": "new"}));
    run(&mut s, "material.assign", json!({"bodies": ["P"], "material": "Steel"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["P"], "placements": [[plate]], "dir1": [1, 0, 0], "count1": 3, "spacing1": 100}));
    s
}

/// A hole through `body` at `x`, `y`.
fn drill(s: &mut Session, body: &str, x: f64, y: f64, radius: f64) {
    run(s, "solid.cylinder", json!({"radius": radius, "height": 40, "base": [x, y, -10], "operation": "cut", "targets": [body]}));
}

/// How many of the design's one part a list counts, once the list weighs what the bodies do.
fn counted(s: &mut Session, case: &str) -> u64 {
    let r = run(s, "assembly.bom", json!({"mass": true}));
    let real: f64 = s.model.state().bodies.iter().map(|b| b.volume().unwrap() * s.doc.density(&b.name) / 1000.0).sum();
    let listed = r["total_mass_g"].as_f64().unwrap();
    assert!((listed - real).abs() <= 1e-6 * real, "{case}: the list weighs {listed} g, the bodies {real} g: {r}");
    assert_eq!(r["rows"].as_array().unwrap().len(), 1, "{case}: {r}");
    r["rows"][0]["count"].as_u64().unwrap()
}

/// A copy changed after the pattern counts as one more of the part only while it has the shape of the
/// first body, wherever it is and however it is turned; the list weighs what the bodies do. (#42549)
#[test]
fn a_patterned_copy_counts_while_it_has_the_shape_of_the_first() {
    type Change = fn(&mut Session);
    let cases: [(&str, Change, u64); 12] = [
        ("no change", |_| {}, 3),
        ("a hole in the second", |s| drill(s, "P (2)", 130.0, 20.0, 10.0), 1),
        ("a hole in the first", |s| drill(s, "P", 30.0, 20.0, 10.0), 1),
        (
            "a round on the third",
            |s| {
                run(s, "solid.fillet", json!({"edges": [[200, 0, 4]], "radius": 5, "body": "P (3)"}));
            },
            1,
        ),
        ("the same hole in all", |s| [("P", 30.0), ("P (2)", 130.0), ("P (3)", 230.0)].iter().for_each(|(b, x)| drill(s, b, *x, 20.0, 10.0)), 3),
        (
            "a hole in all, 2 mm off in the second",
            |s| [("P", 30.0), ("P (2)", 132.0), ("P (3)", 230.0)].iter().for_each(|(b, x)| drill(s, b, *x, 20.0, 10.0)),
            1,
        ),
        (
            "a hole of 2 mm in all, 0.1 mm off in the second",
            |s| [("P", 10.0), ("P (2)", 110.1), ("P (3)", 210.0)].iter().for_each(|(b, x)| drill(s, b, *x, 20.0, 1.0)),
            1,
        ),
        ("a cut that misses the second", |s| drill(s, "P (2)", 130.0, 60.0, 10.0), 3),
        // The same part, turned half round.
        (
            "a hole at the other end of the second",
            |s| [("P", 10.0), ("P (2)", 150.0), ("P (3)", 210.0)].iter().for_each(|(b, x)| drill(s, b, *x, 20.0, 5.0)),
            3,
        ),
        (
            "the second moved",
            |s| {
                run(s, "solid.move", json!({"bodies": ["P (2)"], "translate": [7, 300, 11]}));
            },
            3,
        ),
        (
            "the second drilled as the others, then turned and moved",
            |s| {
                [("P", 10.0), ("P (2)", 110.0), ("P (3)", 210.0)].iter().for_each(|(b, x)| drill(s, b, *x, 12.0, 5.0));
                run(
                    s,
                    "solid.move",
                    json!({"bodies": ["P (2)"], "origin": [130, 20, 0], "axis": [0.3, 0.5, 0.8], "angle": 37, "translate": [0, 500, 90]}),
                );
            },
            3,
        ),
        (
            "the second moved and drilled",
            |s| {
                run(s, "solid.move", json!({"bodies": ["P (2)"], "translate": [0, 300, 0]}));
                drill(s, "P (2)", 130.0, 320.0, 10.0);
            },
            1,
        ),
    ];
    for (case, change, count) in cases {
        let mut s = three_plates();
        change(&mut s);
        assert_eq!(s.model.state().bodies.len(), 3, "{case}");
        assert_eq!(counted(&mut s, case), count, "{case}");
    }
}

/// A design opened again counts its changed copies as it did before it was saved. (#42549)
#[test]
fn changed_copies_count_the_same_after_opening_the_design_again() {
    let dir = scratch("changed-copies");
    for (name, alike) in [("alike", true), ("one", false)] {
        let mut s = three_plates();
        drill(&mut s, "P (2)", 130.0, 20.0, 10.0);
        if alike {
            drill(&mut s, "P", 30.0, 20.0, 10.0);
            drill(&mut s, "P (3)", 230.0, 20.0, 10.0);
        }
        let path = dir.join(format!("{name}.solidcraft")).display().to_string();
        run(&mut s, "file.save", json!({"path": path}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        let count = if alike { 3 } else { 1 };
        assert_eq!((counted(&mut s, name), counted(&mut back, name)), (count, count), "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Copies nothing changed since the pattern are the first body moved: a list counts them without
/// measuring one, however many there are. A changed one is measured, and its first body. (#42549)
#[test]
fn copies_left_as_they_were_made_are_not_measured() {
    // Which of the three have been measured, in their order: P, P (2) and P (3).
    let measured = |s: &Session| -> Vec<bool> { s.model.state().bodies.iter().map(|b| b.body.cached_measure_bits().0.is_some()).collect() };
    let mut s = three_plates();
    let before = measured(&s);
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["rows"][0]["count"], 3);
    assert_eq!(measured(&s), before);
    drill(&mut s, "P (2)", 130.0, 20.0, 10.0);
    let before = measured(&s);
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["rows"][0]["count"], 1);
    assert_eq!(measured(&s), [true, true, before[2]]);
}

/// A mirror image that got its own hole is not one more of the part; one drilled as the part is, is.
/// (#42549)
#[test]
fn a_mirror_image_counts_while_it_has_the_shape_of_the_part() {
    for (both, count) in [(false, 1), (true, 2)] {
        let (mut s, bracket) = bracketed(false);
        let mirror =
            run(&mut s, "solid.mirror", json!({"bodies": ["Bracket"], "placements": [[bracket]], "plane": "YZ"}))["feature"].as_u64().unwrap();
        let image = s.model.state().bodies.iter().find(|b| b.feature == mirror).unwrap().name.clone();
        // Through the long leg at its mid-width, so the drilled bracket is still its own mirror image.
        for (body, x) in [(image.as_str(), -40), ("Bracket", 40)].into_iter().take(if both { 2 } else { 1 }) {
            run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 20, "base": [x, 13, -5], "operation": "cut", "targets": [body]}));
        }
        let r = run(&mut s, "assembly.bom", json!({"mass": true}));
        assert_eq!(summary(&r), [("BR-40".into(), "Bracket".into(), count), ("PL-100".into(), "Plate".into(), 1)], "both {both}: {r}");
        let real: f64 = s.model.state().bodies.iter().map(|b| b.volume().unwrap() * s.doc.density(&b.name) / 1000.0).sum();
        assert!((r["total_mass_g"].as_f64().unwrap() - real).abs() <= 1e-6 * real, "both {both}: {real} g in all: {r}");
    }
}

#[test]
fn equal_part_numbers_share_a_row_unless_grouped_by_definition() {
    let mut s = assembly();
    // An independent copy keeps the part properties, so it is the same part.
    run(&mut s, "component.paste_new", json!({"component": "Plate", "translate": [0, -60, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let plate = &r["rows"][0];
    assert_eq!((plate["part_number"].as_str(), plate["count"].as_u64()), (Some("PL-100"), Some(4)), "{r}");
    assert_eq!(plate["components"].as_array().map(Vec::len), Some(2));
    let by_def = run(&mut s, "assembly.bom", json!({"group_by": ["definition"]}));
    let counts: Vec<u64> =
        by_def["rows"].as_array().unwrap().iter().filter(|r| r["part_number"] == "PL-100").map(|r| r["count"].as_u64().unwrap()).collect();
    assert_eq!(counts, [3, 1], "{by_def}");
    // Without a part number every definition is its own row, after the numbered ones.
    run(&mut s, "component.create", json!({"name": "Spacer"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let last = r["rows"].as_array().unwrap().last().cloned().unwrap();
    assert_eq!((last["part_number"].as_str(), last["definition"].as_str()), (Some(""), Some("Spacer")));
}

#[test]
fn part_properties_survive_save_and_open_and_undo_in_one_step() {
    let dir = scratch("roundtrip");
    let mut s = assembly();
    let undo = s.undo.len();
    let r = run(&mut s, "component.metadata.set", json!({"component": "Pin", "revision": "C", "properties": {"finish": null, "material": "1.4301"}}));
    assert_eq!(r["changed"], json!(["revision", "properties.finish", "properties.material"]));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    // Setting the same values again changes nothing.
    let r = run(&mut s, "component.metadata.set", json!({"component": "Pin", "revision": "C"}));
    assert_eq!(r["changed"], json!([]));
    assert_eq!(s.undo.len(), undo + 1);
    for (file, format) in [("bom.json", "json"), ("bom.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        let pin = run(&mut back, "component.metadata", json!({"component": "Pin"}));
        assert_eq!((pin["part_number"].as_str(), pin["revision"].as_str()), (Some("PN-040"), Some("C")), "{format}: {pin}");
        assert_eq!(pin["properties"], json!({"material": "1.4301"}), "{format}");
        assert_eq!(summary(&run(&mut back, "assembly.bom", json!({}))), summary(&run(&mut s, "assembly.bom", json!({}))), "{format}");
    }
    run(&mut s, "edit.undo", json!({}));
    let pin = run(&mut s, "component.metadata", json!({"component": "Pin"}));
    assert_eq!((pin["revision"].as_str(), &pin["properties"]), (None, &json!({"finish": "zinc"})));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inserted_design_carries_its_part_properties_into_the_bom() {
    let dir = scratch("insert-design");
    let source = dir.join("plate.solidcraft");
    let metadata = json!({
        "part_number": "PL-6624", "description": "Mounting plate", "revision": "B",
        "material": "CRS, 16 ga", "finish": "Zinc plate, clear",
        "author": "Example author", "license": "CC0-1.0", "com.example.catalog": {"stock": 12}
    });
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut part, "document.metadata.set", json!({"values": metadata}));
    run(&mut part, "file.save", json!({"path": source}));

    for reuse in [false, true] {
        let mut s = Session::default();
        run(&mut s, "document.metadata.set", json!({"values": {"part_number": "ASM-1", "description": "Assembly"}}));
        let own_metadata = s.doc.metadata.clone();
        let undo = s.undo.len();
        let inserted = run(&mut s, "component.insert_design", json!({"path": source, "name": "Plate", "reuse": reuse}));
        let component = inserted["component"].as_u64().unwrap();
        assert_eq!(run(&mut s, "component.metadata", json!({"component": component}))["metadata"], metadata);
        assert_eq!(s.doc.metadata, own_metadata, "the assembly keeps its own properties");
        let bom = run(&mut s, "assembly.bom", json!({}));
        assert_eq!(bom["rows"][0]["part_number"], "PL-6624");
        assert_eq!(bom["rows"][0]["description"], "Mounting plate");
        assert_eq!(bom["rows"][0]["revision"], "B");
        assert_eq!(bom["rows"][0]["finish"], "Zinc plate, clear", "a single part's own finish is its component's once inserted");
        assert_eq!(bom["rows"][0]["count"], 1);
        assert_eq!(s.undo.len(), undo + 1, "insertion including properties is one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.components.is_empty());
        assert!(s.doc.links.is_empty());
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(run(&mut s, "component.metadata", json!({"component": component}))["metadata"], metadata);

        for (file, format) in [("assembly.json", "json"), ("assembly.solidcraft", "container")] {
            let path = dir.join(file);
            run(&mut s, "file.save_as", json!({"path": path, "format": format}));
            let mut back = Session::default();
            run(&mut back, "doc.open", json!({"path": path}));
            assert_eq!(run(&mut back, "component.metadata", json!({"component": component}))["metadata"], metadata, "{format}");
            assert_eq!(run(&mut back, "assembly.bom", json!({}))["rows"], bom["rows"], "{format}");
        }

        // Reusing the link shares its definition, including locally edited part properties.
        run(&mut s, "component.metadata.set", json!({"component": component, "description": "Assembly-specific description"}));
        run(&mut s, "component.insert_design", json!({"path": source, "reuse": true, "translate": [50, 0, 0]}));
        let bom = run(&mut s, "assembly.bom", json!({}));
        assert_eq!(bom["rows"].as_array().unwrap().len(), 1);
        assert_eq!(bom["rows"][0]["count"], 2);
        assert_eq!(bom["rows"][0]["part_number"], "PL-6624");
        assert_eq!(bom["rows"][0]["description"], "Assembly-specific description");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn insert_design_copies_root_properties() {
    let dir = scratch("insert-design-properties");
    let source = dir.join("plate.solidcraft");
    let mut part = Session::default();
    run(&mut part, "component.create", json!({"name": "Plate"}));
    run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut part, "component.metadata.set", json!({"component": "Plate", "properties": {"drawing_number": "R-77", "supplier": "ACME"}}));
    run(&mut part, "file.save", json!({"path": source}));

    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": source, "name": "Plate"}));
    let component = inserted["component"].as_u64().unwrap();
    let props = run(&mut s, "component.metadata", json!({"component": component}));
    assert_eq!(props["properties"], json!({"drawing_number": "R-77", "supplier": "ACME"}), "{props}");
    let bom = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(bom["rows"][0]["properties"]["drawing_number"], "R-77", "{bom}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_links_copies_root_properties() {
    let dir = scratch("update-links-properties");
    let source = dir.join("plate.solidcraft");
    let mut part = Session::default();
    run(&mut part, "component.create", json!({"name": "Plate"}));
    run(&mut part, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut part, "component.metadata.set", json!({"component": "Plate", "properties": {"drawing_number": "R-77"}}));
    run(&mut part, "file.save", json!({"path": source}));

    let mut s = Session::default();
    let inserted = run(&mut s, "component.insert_design", json!({"path": source, "name": "Plate"}));
    let component = inserted["component"].as_u64().unwrap();
    assert_eq!(run(&mut s, "component.metadata", json!({"component": component}))["properties"]["drawing_number"], "R-77");

    run(&mut part, "component.metadata.set", json!({"component": "Plate", "properties": {"drawing_number": "R-78", "supplier": "ACME"}}));
    run(&mut part, "file.save", json!({"path": source}));
    let updated = run(&mut s, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["Plate"]), "{updated}");
    let props = run(&mut s, "component.metadata", json!({"component": component}));
    assert_eq!(props["properties"], json!({"drawing_number": "R-77", "supplier": "ACME"}), "{props}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn csv_quotes_every_field_and_json_writes_the_rows() {
    let dir = scratch("export");
    let mut s = assembly();
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "description": "Pin \"short\", 4 mm"}));
    let csv = dir.join("bom.csv");
    let r = run(&mut s, "assembly.bom", json!({"path": csv}));
    assert_eq!(r["format"], "csv");
    let text = std::fs::read_to_string(&csv).unwrap();
    assert_eq!(
        text,
        "\"item\",\"part_number\",\"description\",\"revision\",\"count\",\"definition\",\"material\",\"quantity\",\"finish\"\n\
         \"1\",\"PL-100\",\"Plate, 3 mm\",\"B\",\"3\",\"Plate\",\"Default\",\"\",\"\"\n\
         \"2\",\"PN-040\",\"Pin \"\"short\"\", 4 mm\",\"\",\"2\",\"Pin\",\"Default\",\"\",\"zinc\"\n"
    );
    let json_path = dir.join("bom.json");
    run(&mut s, "assembly.bom", json!({"path": json_path, "levels": "top"}));
    let back: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(back["total_occurrences"], 5);
    assert_eq!(back["rows"][1]["definition"], "Hinge");
    assert!(s.execute("assembly.bom", &json!({"path": dir.join("bom.txt")})).is_err(), "unknown extension");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A part's finish is a part property beside its material: set by `component.metadata.set` (a
/// parameter or in `values`), read by `component.metadata`, listed by `assembly.bom` (rows, JSON and
/// CSV, where a part with only a free `finish` property shows that), one undo step, no geometry,
/// saved with the part.
#[test]
fn a_finish_is_a_part_property_every_list_and_file_shows() {
    let mut s = assembly();
    let undo = s.undo.len();
    s.evaluations = 0;
    let r = run(&mut s, "component.metadata.set", json!({"component": "Plate", "finish": "Powder coat, RAL 9005, matt"}));
    assert_eq!(r["changed"], json!(["finish"]));
    assert_eq!((s.undo.len(), s.evaluations), (undo + 1, 0), "one undo step, no geometry");
    let r = run(&mut s, "component.metadata.set", json!({"component": "Plate", "values": {"finish": "Passiv\u{e9}, #4 brushed"}}));
    assert_eq!(r["changed"], json!(["finish"]));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "finish": "Powder coat, RAL 9005, matt"}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Plate"}))["finish"], "Powder coat, RAL 9005, matt");
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Pin"}))["finish"], Value::Null);
    let finishes = |r: &Value| r["rows"].as_array().unwrap().iter().map(|r| r["finish"].clone()).collect::<Vec<_>>();
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(finishes(&flat), [json!("Powder coat, RAL 9005, matt"), json!("zinc")], "the Pin has the free property only: {flat}");
    let dir = scratch("finish");
    let csv = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"path": csv}));
    let text = std::fs::read_to_string(&csv).unwrap();
    let column: Vec<&str> = text.lines().map(|l| l.rsplit("\",\"").next().unwrap_or("")).collect();
    assert_eq!(column, ["finish\"", "Powder coat, RAL 9005, matt\"", "zinc\""], "the last column: {text}");
    let path = dir.join("part.solidcraft");
    run(&mut s, "file.save_as", json!({"path": path, "format": "container"}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path}));
    assert_eq!(finishes(&run(&mut back, "assembly.bom", json!({}))), finishes(&flat));
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "finish": null}));
    assert_eq!(finishes(&run(&mut s, "assembly.bom", json!({})))[0], json!(""), "cleared");
    for hostile in [json!("a\u{7}b"), json!("x".repeat(solidcraft_doc::metadata::MAX_TEXT_BYTES + 1)), json!(5), json!({"a": 1}), json!(["x"])] {
        let before = s.doc.components.clone();
        assert!(s.execute("component.metadata.set", &json!({"component": "Plate", "finish": hostile})).is_err(), "{hostile}");
        assert_eq!(s.doc.components, before);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A design of one part lists itself (#19883), over its own material and finish properties.
#[test]
fn a_single_part_design_lists_its_own_material_and_finish() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "document.metadata.set", json!({"values": {"material": "CRS, 16 ga", "finish": "Zinc plate, clear"}}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let row = &r["rows"][0];
    assert_eq!((&row["material"], &row["finish"], &row["static"]), (&json!("CRS, 16 ga"), &json!("Zinc plate, clear"), &json!(["material"])), "{r}");
}

/// A field that a spreadsheet would run as a formula gets a `'` first, so it opens as text
/// (#12728). A count stays a number.
#[test]
fn a_csv_field_a_spreadsheet_would_run_opens_as_text() {
    let dir = scratch("formula");
    let mut s = assembly();
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "=1+1", "description": "-5 mm shim", "revision": "@A"}));
    let csv = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"path": csv}));
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.contains("\n\"1\",\"'=1+1\",\"'-5 mm shim\",\"'@A\",\"3\",\"Plate\",\"Default\",\"\",\"\"\n"), "{text}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A configuration row that suppresses the pin's only feature switches the pin off: it leaves the
/// rows and the CSV, `show_suppressed_parts` lists it as placed, and the other row brings it back.
#[test]
fn a_part_a_configuration_switches_off_leaves_the_bill_of_materials() {
    let dir = scratch("switched-off");
    let mut s = assembly();
    let pin = s.doc.find_component("Pin").unwrap();
    let cylinder = s.doc.features.iter().find(|f| f.component == pin).map(|f| f.name.clone()).unwrap();
    run(&mut s, "config.configure", json!({"features": [cylinder]}));
    run(&mut s, "config.row", json!({"name": "No pins", "values": {format!("suppress:{cylinder}"): true}}));
    let plate = ("PL-100".to_string(), "Plate".to_string(), 3);
    let pins = ("PN-040".to_string(), "Pin".to_string(), 2);
    let csv = dir.join("bom.csv");
    let header = "\"item\",\"part_number\",\"description\",\"revision\",\"count\",\"definition\",\"material\",\"quantity\",\"finish\"\n\
                  \"1\",\"PL-100\",\"Plate, 3 mm\",\"B\",\"3\",\"Plate\",\"Default\",\"\",\"\"\n";
    let pin_line = "\"2\",\"PN-040\",\"Pin 4 x 30\",\"\",\"2\",\"Pin\",\"Default\",\"\",\"zinc\"\n";
    for (row, listed) in [("No pins", false), ("Default", true)] {
        run(&mut s, "config.activate", json!({"row": row}));
        let r = run(&mut s, "assembly.bom", json!({"path": csv}));
        let want = if listed { vec![plate.clone(), pins.clone()] } else { vec![plate.clone()] };
        assert_eq!((summary(&r), &r["show_suppressed_parts"]), (want, &json!(false)), "{row}: {r}");
        let text = std::fs::read_to_string(&csv).unwrap();
        assert_eq!(text, if listed { format!("{header}{pin_line}") } else { header.to_string() }, "{row}");
        let shown = run(&mut s, "assembly.bom", json!({"show_suppressed_parts": true}));
        assert_eq!((summary(&shown), &shown["show_suppressed_parts"]), (vec![plate.clone(), pins.clone()], &json!(true)), "{row}: {shown}");
        // The hinge places the pin, so it is a row of its own in the first level either way.
        assert_eq!(summary(&run(&mut s, "assembly.bom", json!({"levels": "top"})))[1], (String::new(), "Hinge".into(), 2), "{row}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #41614: a part made from a body drawn outside it leaves the lists when a row suppresses the
/// feature that makes the body: the transfer passes with a note instead of failing, the other
/// bodies it moves are still moved, and the other row, or the saved file, brings the part back.
#[test]
fn a_part_made_from_a_switched_off_body_leaves_the_bill_of_materials() {
    let dir = scratch("switched-off-moved");
    for command in ["component.from_bodies", "component.move_bodies"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Cover", "name": "Cover box", "operation": "new"}),
        );
        if command == "component.from_bodies" {
            run(&mut s, command, json!({"bodies": ["Base", "Cover"]}));
        } else {
            run(&mut s, "component.create", json!({"name": "Base", "activate": false}));
            run(&mut s, "component.create", json!({"name": "Cover", "activate": false}));
            run(&mut s, command, json!({"bodies": ["Base"], "component": "Base"}));
            run(&mut s, command, json!({"bodies": ["Cover"], "component": "Cover"}));
        }
        run(&mut s, "config.configure", json!({"features": ["Cover box"]}));
        run(&mut s, "config.row", json!({"name": "Open", "values": {"suppress:Cover box": true}}));
        let listed = |s: &mut Session, show: bool| -> Vec<String> {
            summary(&run(s, "assembly.bom", json!({"show_suppressed_parts": show}))).into_iter().map(|(_, part, _)| part).collect()
        };
        let problems = |s: &mut Session| -> Vec<(bool, String)> {
            s.model.results.iter().flat_map(|r| [r.error.clone().map(|e| (true, e)), r.warning.clone().map(|w| (false, w))]).flatten().collect()
        };

        run(&mut s, "config.activate", json!({"row": "Open"}));
        assert_eq!(listed(&mut s, false), ["Base"], "{command}");
        assert_eq!(listed(&mut s, true), ["Base", "Cover"], "{command}");
        assert_eq!(problems(&mut s), [(false, "`Cover` is left out: the feature that makes it is suppressed".to_string())], "{command}");

        let path = dir.join("open.sc");
        run(&mut s, "file.save", json!({"path": path}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        assert_eq!(listed(&mut back, false), ["Base"], "{command}");

        run(&mut back, "config.activate", json!({"row": "Default"}));
        assert_eq!(listed(&mut back, false), ["Base", "Cover"], "{command}");
        assert_eq!(problems(&mut back), [], "{command}");
    }

    // Two bodies moved by one feature into one part: the one that is left stays, and so does the part.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "Lid", "name": "Lid box", "operation": "new"}),
    );
    run(&mut s, "component.create", json!({"name": "Both", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Lid", "Base"], "component": "Both"}));
    run(&mut s, "timeline.suppress", json!({"features": ["Lid box"], "suppressed": true}));
    assert_eq!(summary(&run(&mut s, "assembly.bom", json!({}))), [(String::new(), "Both".to_string(), 1)]);
    let state = s.model.state();
    let both = s.doc.find_component("Both").unwrap();
    assert_eq!(state.bodies.iter().zip(s.doc.model_body_components(&state)).map(|(b, c)| (b.name.as_str(), c)).collect::<Vec<_>>(), [("Base", both)]);

    // The material a cut keeps and a renamed piece of a join are named apart from a feature's own bodies.
    let slot = json!({"length": 1, "width": 30, "height": 30, "corner": [6, -10, -10], "operation": "cut", "targets": ["Bar"], "name": "Second", "keep_removed": true});
    let block = json!({"length": 8, "width": 10, "height": 10, "corner": [20, 10, 0], "operation": "join", "targets": ["Bar"], "name": "Second"});
    for (second, body) in [(slot, "Body1"), (block, "Bar (1)")] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "Bar"}));
        run(&mut s, "solid.box", second);
        run(&mut s, "component.create", json!({"name": "Lug", "activate": false}));
        run(&mut s, "body.rename", json!({"body": body, "name": "Piece"}));
        run(&mut s, "component.move_bodies", json!({"bodies": ["Piece"], "component": "Lug"}));
        let parts = |s: &mut Session| summary(&run(s, "assembly.bom", json!({}))).into_iter().map(|(_, part, _)| part).collect::<Vec<_>>();
        assert!(parts(&mut s).contains(&"Lug".to_string()), "{body}: {:?}", parts(&mut s));
        run(&mut s, "timeline.suppress", json!({"features": ["Second"], "suppressed": true}));
        let said: Vec<_> = s.model.results.iter().flat_map(|r| [r.error.clone(), r.warning.clone()]).flatten().collect();
        assert_eq!(said, ["`Piece` is left out: the feature that makes it is suppressed"], "{body}");
        assert!(!parts(&mut s).contains(&"Lug".to_string()), "{body}: {:?}", parts(&mut s));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #32620: the linked design's active row switches the pin off in every placement of the link.
/// A genuinely empty component is still a part, even though neither it nor the pin has a body.
#[test]
fn a_linked_assembly_counts_only_the_parts_its_configuration_leaves_on() {
    let dir = scratch("linked-suppression");
    let (unit, parent) = (dir.join("unit.sc"), dir.join("parent.sc"));
    let mut source = assembly();
    run(&mut source, "component.create", json!({"name": "Empty", "activate": false}));
    run(&mut source, "component.metadata.set", json!({"component": "Empty", "part_number": "EM-1"}));
    let pin = source.doc.find_component("Pin").unwrap();
    let cylinder = source.doc.features.iter().find(|f| f.component == pin).map(|f| f.name.clone()).unwrap();
    run(&mut source, "config.configure", json!({"features": [cylinder]}));
    run(&mut source, "config.row", json!({"name": "No pins", "values": {format!("suppress:{cylinder}"): true}}));
    run(&mut source, "config.activate", json!({"row": "No pins"}));
    run(&mut source, "file.save", json!({"path": unit}));

    let counts = |s: &mut Session, levels: &str, show: bool| {
        let bom = run(s, "assembly.bom", json!({"levels": levels, "show_suppressed_parts": show}));
        summary(&bom).into_iter().map(|(part, _, count)| (part, count)).collect::<std::collections::BTreeMap<_, _>>()
    };
    assert!(!counts(&mut source, "all", false).contains_key("PN-040"));
    let mut host = Session::default();
    let link = run(&mut host, "component.insert_design", json!({"path": unit, "structure": true}));
    for x in [200, 400, 600] {
        run(&mut host, "occurrence.copy", json!({"component": link["component"], "translate": [x, 0, 0]}));
    }
    let all = counts(&mut host, "all", false);
    assert!(!all.contains_key("PN-040"), "{all:?}");
    assert!(all.contains_key("EM-1"));
    assert!(counts(&mut host, "all", true).contains_key("PN-040"));
    // Four units, with three plates, two hinges holding one pin each and one empty part per unit.
    let flat = counts(&mut host, "flat", false);
    assert_eq!((flat["PL-100"], flat["EM-1"]), (12, 4));
    assert!(!flat.contains_key("PN-040"));
    assert_eq!(counts(&mut host, "flat", true)["PN-040"], 8);

    // Reopening, and linking the parent one level deeper, both preserve the choice.
    run(&mut host, "file.save", json!({"path": parent}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": parent}));
    assert_eq!(counts(&mut back, "flat", false), flat);
    let mut outer = Session::default();
    run(&mut outer, "component.insert_design", json!({"path": parent, "structure": true}));
    assert_eq!(counts(&mut outer, "flat", false), flat);
    assert_eq!(counts(&mut outer, "flat", true)["PN-040"], 8);

    run(&mut source, "config.activate", json!({"row": "Default"}));
    run(&mut source, "file.save", json!({}));
    run(&mut back, "component.update_links", json!({}));
    assert_eq!(counts(&mut back, "flat", false)["PN-040"], 8);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #33720: suppressing a linked subassembly takes it and every part in it out of each list and the
/// weight, by hand or by a configuration row; a part this design put into it still counts.
#[test]
fn a_suppressed_linked_subassembly_leaves_the_bill_of_materials_with_its_parts() {
    let dir = scratch("suppressed-link");
    let (unit, part, parent) = (dir.join("unit.sc"), dir.join("part.sc"), dir.join("parent.sc"));
    run(&mut assembly(), "file.save", json!({"path": unit}));
    let mut single = Session::default();
    run(&mut single, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut single, "file.save", json!({"path": part}));

    let mut host = Session::default();
    let sub = run(&mut host, "component.insert_design", json!({"path": unit, "structure": true, "name": "SUB"}));
    run(&mut host, "component.insert_design", json!({"path": part, "name": "PB", "translate": [300, 0, 0]}));
    let list = |s: &mut Session, levels: &str, show: bool| summary(&run(s, "assembly.bom", json!({"levels": levels, "show_suppressed_parts": show})));
    let every = ["top", "flat", "all"];
    let before = every.map(|levels| list(&mut host, levels, false));
    let pb = vec![(String::new(), "PB".to_string(), 1)];
    assert_eq!(before[0], [pb[0].clone(), (String::new(), "SUB".into(), 1)]);
    assert_eq!(before[1], [("PL-100".into(), "Plate".into(), 3), ("PN-040".into(), "Pin".into(), 2), pb[0].clone()]);

    run(&mut host, "timeline.suppress", json!({"features": ["SUB"], "suppressed": true}));
    assert_eq!(every.map(|levels| list(&mut host, levels, false)), [pb.clone(), pb.clone(), pb.clone()]);
    assert_eq!(every.map(|levels| list(&mut host, levels, true)), before, "shown as placed");
    let weighed = run(&mut host, "assembly.bom", json!({"levels": "top", "mass": true}));
    assert_eq!(weighed["rows"][0]["mass_g"], weighed["total_mass_g"], "{weighed}");

    // Saved and opened again, and switched back on.
    run(&mut host, "file.save", json!({"path": parent}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": parent}));
    assert_eq!(list(&mut back, "flat", false), pb);
    run(&mut back, "timeline.suppress", json!({"features": ["SUB"], "suppressed": false}));
    assert_eq!(every.map(|levels| list(&mut back, levels, false)), before);

    // A configuration row that suppresses both inserts leaves nothing.
    run(&mut back, "config.configure", json!({"features": ["SUB", "PB"]}));
    run(&mut back, "config.row", json!({"name": "Bare", "values": {"suppress:SUB": true, "suppress:PB": true}}));
    run(&mut back, "config.activate", json!({"row": "Bare"}));
    assert_eq!(every.map(|levels| list(&mut back, levels, false)), [vec![], vec![], vec![]]);
    run(&mut back, "config.activate", json!({"row": "Default"}));
    assert_eq!(every.map(|levels| list(&mut back, levels, false)), before);

    // A part of this design's own inside the suppressed subassembly is still there.
    run(&mut host, "component.create", json!({"name": "Extra", "parent": sub["component"]}));
    run(&mut host, "solid.box", json!({"length": 5, "width": 5, "height": 5, "component": "Extra"}));
    let extra = (String::new(), "Extra".to_string(), 1);
    assert_eq!(list(&mut host, "flat", false), [extra.clone(), pb[0].clone()]);
    assert_eq!(list(&mut host, "top", false), [pb[0].clone(), (String::new(), "SUB".into(), 1)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #32620: a parent saved before links recorded suppressions has the placements but cannot
/// tell which parts the source switched off until Update Links reads it, even with no file change.
#[test]
fn an_old_link_warns_about_missing_suppressions_until_update_links_reads_the_same_source() {
    let dir = scratch("old-linked-suppression");
    let (unit, parent) = (dir.join("unit.sc"), dir.join("parent.json"));
    let mut source = assembly();
    let pin = source.doc.find_component("Pin").unwrap();
    let cylinder = source.doc.features.iter().find(|f| f.component == pin).unwrap().id;
    run(&mut source, "timeline.suppress", json!({"feature": cylinder, "suppressed": true}));
    run(&mut source, "file.save", json!({"path": unit}));

    let mut host = Session::default();
    let top = run(&mut host, "component.insert_design", json!({"path": unit, "structure": true}))["component"].as_u64().unwrap();
    let mut design = serde_json::to_value(&*host.doc).unwrap();
    let tree = &mut design["links"][top.to_string()]["tree"];
    assert!(tree.as_object_mut().unwrap().remove("suppressing").is_some());
    std::fs::write(&parent, serde_json::to_vec(&design).unwrap()).unwrap();

    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": parent}));
    let before = run(&mut back, "assembly.bom", json!({"levels": "all"}));
    assert!(summary(&before).iter().any(|(number, _, count)| number == "PN-040" && *count == 2), "{before}");
    let note = before["warnings"][0].as_str().unwrap_or_default();
    assert!(note.contains("unit") && note.contains("not recorded") && note.contains("Update Links"), "{before}");
    let updated = run(&mut back, "component.update_links", json!({}));
    assert_eq!(updated["updated"], json!(["unit"]), "{updated}");
    let after = run(&mut back, "assembly.bom", json!({"levels": "all"}));
    assert!(after.get("warnings").is_none(), "{after}");
    assert!(!summary(&after).iter().any(|(number, _, _)| number == "PN-040"), "{after}");

    // A recorded empty set is different from no record, including after saving and reopening.
    run(&mut source, "timeline.suppress", json!({"feature": cylinder, "suppressed": false}));
    run(&mut source, "file.save", json!({}));
    run(&mut back, "component.update_links", json!({}));
    run(&mut back, "file.save_as", json!({"path": parent, "format": "json"}));
    let mut current = Session::default();
    run(&mut current, "doc.open", json!({"path": parent}));
    let known = run(&mut current, "assembly.bom", json!({}));
    assert!(known.get("warnings").is_none(), "{known}");
    assert!(summary(&known).iter().any(|(number, _, count)| number == "PN-040" && *count == 2), "{known}");
    assert_eq!(run(&mut current, "component.update_links", json!({}))["unchanged"], json!(["unit"]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn standard_parts_carry_a_part_number_that_follows_a_resize() {
    let mut s = Session::default();
    let a = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20}));
    run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "point": [30, 0, 0]}));
    run(&mut s, "parts.insert", json!({"family": "bearing", "size": "608", "point": [60, 0, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let rows: Vec<(String, String, u64)> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().into(), r["description"].as_str().unwrap().into(), r["count"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        rows,
        [("608".into(), "Deep groove ball bearing (envelope) 608".into(), 1), ("ISO 4762 M6x20".into(), "Socket head cap screw M6x20".into(), 2)]
    );
    let screws = r["rows"].as_array().unwrap().iter().find(|r| r["count"] == 2).cloned().unwrap();
    assert_eq!(screws["definition"], "SHCS M6x20", "equal names are named once");
    assert_eq!(screws["components"].as_array().map(Vec::len), Some(2));
    // A resize renumbers the part; a description someone wrote stays theirs.
    let comp = a["component"].as_u64().unwrap();
    run(&mut s, "component.metadata.set", json!({"component": comp, "description": "Cap screw, A2"}));
    run(&mut s, "parts.resize", json!({"component": comp, "size": "M8", "length": 25}));
    let m = run(&mut s, "component.metadata", json!({"component": comp}));
    assert_eq!((m["part_number"].as_str(), m["description"].as_str()), (Some("ISO 4762 M8x25"), Some("Cap screw, A2")));
}

/// A pan head screw is listed by its standard and size, a shielded miniature bearing by its
/// designation, as the other standard parts are.
#[test]
fn pan_head_screws_and_shielded_bearings_have_their_own_rows() {
    let mut s = Session::default();
    run(&mut s, "parts.insert", json!({"family": "pan_head_screw", "size": "M2", "length": 6}));
    run(&mut s, "parts.insert", json!({"family": "pan_head_screw", "size": "M2", "length": 6, "point": [20, 0, 0]}));
    run(&mut s, "parts.insert", json!({"family": "bearing", "size": "683ZZ", "point": [40, 0, 0]}));
    run(&mut s, "parts.insert", json!({"family": "bearing", "size": "683", "point": [60, 0, 0]}));
    let r = run(&mut s, "assembly.bom", json!({}));
    let rows: Vec<(String, String, u64)> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().into(), r["description"].as_str().unwrap().into(), r["count"].as_u64().unwrap()))
        .collect();
    assert_eq!(
        rows,
        [
            ("683".into(), "Deep groove ball bearing (envelope) 683".into(), 1),
            ("683ZZ".into(), "Deep groove ball bearing (envelope) 683ZZ".into(), 1),
            ("ISO 7045 M2x6".into(), "Pan head screw, cross recess M2x6".into(), 2)
        ]
    );
    let screws = r["rows"].as_array().unwrap().iter().find(|r| r["count"] == 2).cloned().unwrap();
    assert_eq!(screws["definition"], "Pan Head M2x6");
}

#[test]
fn hostile_part_properties_are_refused_without_a_change() {
    let mut s = assembly();
    let undo = s.undo.len();
    for p in [
        json!({"component": "Pin"}),
        json!({"component": 0, "part_number": "X"}),
        json!({"component": "Nope", "part_number": "X"}),
        json!({"component": "Pin", "part_number": 7}),
        json!({"component": "Pin", "part_number": "ok", "description": "bell\u{7}"}),
        json!({"component": "Pin", "properties": {"": "x"}}),
        json!({"component": "Pin", "properties": {"finish": ["x"]}}),
        json!({"component": "Pin", "properties": {"finish": "x".repeat(5000)}}),
        json!({"component": "Pin", "values": {"bogus": "x"}}),
        json!({"component": "Pin", "values": "x"}),
    ] {
        assert!(s.execute("component.metadata.set", &p).is_err(), "{p}");
    }
    assert_eq!(s.undo.len(), undo);
    let pin = run(&mut s, "component.metadata", json!({"component": "Pin"}));
    assert_eq!(pin["part_number"], "PN-040", "all or nothing");
    for p in [
        json!({"levels": "deep"}),
        json!({"group_by": ["colour"]}),
        json!({"group_by": 3}),
        json!({"component": "Nope"}),
        json!({"mass": "yes"}),
        json!({"mass": 1}),
    ] {
        assert!(s.execute("assembly.bom", &p).is_err(), "{p}");
    }
    // The root reads as the design's own properties.
    run(&mut s, "document.metadata.set", json!({"key": "part_number", "value": "ASM-1"}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": 0}))["part_number"], "ASM-1");
}

#[test]
fn a_components_refusals_speak_of_part_properties() {
    let mut s = assembly();
    let undo = s.undo.len();
    let refusal = |s: &mut Session, p: Value| s.execute("component.metadata.set", &p).unwrap_err().to_string();
    let bogus = refusal(&mut s, json!({"component": "Pin", "values": {"bogus": "x"}}));
    assert!(
        bogus.ends_with(
            "`bogus` is not a part property: SolidCraft's are project, part_number, revision, author, organization, description, \
             material, finish, license, bom_type, bom_quantity, virtual; another tool's data goes under a reverse-DNS key such as \
             `com.example.tool`"
        ),
        "{bogus}"
    );
    assert!(!bogus.contains("design property"), "{bogus}");
    assert!(refusal(&mut s, json!({"component": "Pin", "values": {"": "x"}})).contains("`` is not a part property"));
    // Nothing to change: the same list as before the table.
    assert!(refusal(&mut s, json!({"component": "Pin"})).ends_with(
        "give part_number, description, revision, material, finish, bom_type, bom_quantity, virtual, values or properties (project, \
         part_number, revision, author, organization, description, material, finish, license, bom_type, bom_quantity, virtual)"
    ));
    // Only the bill of materials' keys are parameters of their own; the others go in `values`.
    assert!(refusal(&mut s, json!({"component": "Pin", "author": "Jane"})).contains("give part_number, description, revision"));
    let long = refusal(&mut s, json!({"component": "Pin", "properties": {"finish": "x".repeat(5000)}}));
    assert!(long.ends_with("property `finish` is longer than 4096 bytes"), "{long}");
    let bell = refusal(&mut s, json!({"component": "Pin", "properties": {"finish": "a\u{7}"}}));
    assert!(bell.ends_with("property `finish` has a control character"), "{bell}");
    assert_eq!(s.undo.len(), undo, "nothing changed");
    // The design keeps its own words.
    let design = s.execute("document.metadata.set", &json!({"key": "bogus", "value": "x"})).unwrap_err().to_string();
    assert!(design.contains("`bogus` is not a design property"), "{design}");
}

#[test]
fn every_key_a_component_took_before_is_still_taken() {
    let mut s = assembly();
    let keys = ["project", "part_number", "revision", "author", "organization", "description", "license"];
    let mut values: serde_json::Map<String, Value> = keys.iter().map(|k| (k.to_string(), json!(format!("{k} text")))).collect();
    values.insert("com.acme.shop".into(), json!({"id": 7}));
    let r = run(&mut s, "component.metadata.set", json!({"component": "Plate", "values": values}));
    assert_eq!(r["changed"].as_array().map(Vec::len), Some(keys.len() + 1), "{r}");
    let plate = run(&mut s, "component.metadata", json!({"component": "Plate"}));
    for k in keys {
        assert_eq!(plate["metadata"][k], format!("{k} text"), "{k}");
    }
    for k in ["part_number", "description", "revision"] {
        assert_eq!(plate[k], format!("{k} text"), "the bill of materials' field {k}: {plate}");
    }
    assert!(plate.get("author").is_none(), "the others stay in metadata: {plate}");
    // The shortcuts and the root read the same fields.
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "part_number": "", "description": "Pin", "revision": "D"}));
    let pin = run(&mut s, "component.metadata", json!({"component": "Pin"}));
    assert_eq!((&pin["part_number"], &pin["description"], &pin["revision"]), (&Value::Null, &json!("Pin"), &json!("D")), "{pin}");
    let root = run(&mut s, "component.metadata", json!({"component": 0}));
    assert_eq!((&root["component"], &root["part_number"], &root["properties"]), (&json!(0), &Value::Null, &json!({})), "{root}");
}

#[test]
fn a_component_refused_past_its_limits_says_part_properties() {
    let mut s = assembly();
    // The pin holds a part number and a description: room for this many more keys.
    let room = solidcraft_doc::metadata::MAX_KEYS - 2;
    let values: serde_json::Map<String, Value> = (0..room).map(|i| (format!("org.k{i}"), json!({}))).collect();
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "values": values}));
    let over = s.execute("component.metadata.set", &json!({"component": "Pin", "values": {"org.one_more": {}}})).unwrap_err().to_string();
    assert!(over.ends_with("part properties are limited to 256 keys and 256 KiB"), "{over}");
}

/// Two hex bolts, each with a washer and a nut placed inside it, and a third bolt alone.
fn bolts() -> Session {
    let mut s = Session::default();
    for x in [0, 30] {
        let bolt = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "point": [x, 0, 0], "direction": [0, 0, 1]}));
        run(&mut s, "component.activate", json!({"component": bolt["component"]}));
        run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [x, 0, -2], "direction": [0, 0, -1]}));
        run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", "point": [x, 0, -4], "direction": [0, 0, -1]}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "point": [60, 0, 0], "direction": [0, 0, 1]}));
    s
}

#[test]
fn group_children_keeps_a_bolts_washer_and_nut_in_its_row() {
    let mut s = bolts();
    let plain = run(&mut s, "assembly.bom", json!({}));
    let numbers: Vec<(String, u64)> = summary(&plain).into_iter().map(|(pn, _, n)| (pn, n)).collect();
    assert_eq!(numbers, [("ISO 4017 M6x30".into(), 3), ("ISO 4032 M6".into(), 2), ("ISO 7089 M6".into(), 2)], "{plain}");

    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "the bolts with a nut and the bolt alone: {r}");
    let kit = &rows[0];
    assert_eq!((kit["part_number"].as_str(), kit["count"].as_u64()), (Some("ISO 4017 M6x30"), Some(2)), "{r}");
    let children: Vec<(&str, &str, u64, u64)> = kit["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["item"].as_str().unwrap(), c["part_number"].as_str().unwrap(), c["each"].as_u64().unwrap(), c["count"].as_u64().unwrap()))
        .collect();
    assert_eq!(children, [("1.1", "ISO 4032 M6", 1, 2), ("1.2", "ISO 7089 M6", 1, 2)]);
    assert_eq!((rows[1]["count"].as_u64(), rows[1].get("children")), (Some(1), None));
    assert_eq!(r["total_occurrences"], plain["total_occurrences"], "the same parts, folded");

    let dir = scratch("kit");
    let path = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"group_children": true, "path": path.to_str().unwrap()}));
    let text = std::fs::read_to_string(&path).unwrap();
    let items: Vec<&str> = text.lines().skip(1).map(|l| l.split(',').next().unwrap()).collect();
    assert_eq!(items, ["\"1\"", "\"1.1\"", "\"1.2\"", "\"2\""], "{text}");
    assert!(s.execute("assembly.bom", &json!({"group_children": "yes"})).is_err());
}

#[test]
fn changing_part_properties_does_not_evaluate_the_model_again() {
    let mut s = bolts();
    s.evaluations = 0;
    run(&mut s, "component.metadata.set", json!({"component": 1, "description": "Bolt", "properties": {"finish": "zinc"}}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.evaluations, 0, "part properties change no geometry");
    assert_eq!(run(&mut s, "component.metadata", json!({"component": 1}))["description"], "Bolt");
    // A geometric edit after it finds every other feature's earlier result.
    let first = run(&mut s, "assembly.bom", json!({}))["rows"][1]["components"][0].clone();
    run(&mut s, "parts.resize", json!({"component": first, "size": "M8"}));
    run(&mut s, "parts.resize", json!({"component": first, "size": "M6"}));
    // A geometry edit still evaluates.
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [0, 60, 0], "body_name": "Extra"}));
    assert!(s.evaluations > 0);
}

#[test]
fn body_owners_match_each_bodys_component() {
    // A body made in the design and moved into a component belongs to it.
    let mut moved = assembly();
    let target = run(&mut moved, "component.create", json!({"name": "Target"}))["component"].as_u64().unwrap();
    run(&mut moved, "component.activate", json!({"component": 0}));
    run(&mut moved, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, -30, 0], "body_name": "Moved"}));
    run(&mut moved, "component.move_bodies", json!({"bodies": ["Moved"], "component": target}));
    let st = moved.model.state();
    let owner = st.bodies.iter().position(|b| b.name == "Moved").map(|i| moved.doc.model_body_components(&st)[i]);
    assert_eq!(owner, Some(target));
    for s in [assembly(), bolts(), moved] {
        let st = s.model.state();
        let each: std::collections::HashSet<u64> = st.bodies.iter().map(|b| s.doc.model_body_component(b)).collect();
        assert_eq!(s.doc.body_owners(&st), each);
        assert!(each.len() > 1);
        // The same answers body by body, in the state's order.
        let in_order: Vec<u64> = st.bodies.iter().map(|b| s.doc.model_body_component(b)).collect();
        assert_eq!(s.doc.model_body_components(&st), in_order);
    }
}

/// A machine: a plate, and a gearbox (no bodies of its own) that holds a shaft and a bearing.
/// Each is placed once.
fn machine() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Gearbox", "activate": false}));
    for (name, diameter, height) in [("Shaft", 10, 80), ("Bearing", 22, 7)] {
        run(&mut s, "component.create", json!({"name": name, "parent": "Gearbox"}));
        run(&mut s, "solid.cylinder", json!({"diameter": diameter, "height": height}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    for (c, pn) in [("Plate", "PL-1"), ("Gearbox", "GB-1"), ("Shaft", "SH-1"), ("Bearing", "BR-1")] {
        run(&mut s, "component.metadata.set", json!({"component": c, "part_number": pn}));
    }
    s
}

/// Each row's part number, bill of materials type and count.
fn typed(r: &Value) -> Vec<(String, String, u64)> {
    r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["part_number"].as_str().unwrap().to_string(), r["bom_type"].as_str().unwrap().to_string(), r["count"].as_u64().unwrap()))
        .collect()
}

fn row(part_number: &str, bom_type: &str, count: u64) -> (String, String, u64) {
    (part_number.to_string(), bom_type.to_string(), count)
}

fn set_type(s: &mut Session, component: &str, bom_type: &str) {
    run(s, "component.metadata.set", json!({"component": component, "bom_type": bom_type}));
}

#[test]
fn bom_types_decide_what_is_a_row_and_what_counts_inside_it() {
    let mut s = machine();
    let top = |s: &mut Session| typed(&run(s, "assembly.bom", json!({"levels": "top"})));
    let flat = |s: &mut Session| typed(&run(s, "assembly.bom", json!({})));
    let own = |s: &mut Session| typed(&run(s, "assembly.bom", json!({"component": "Gearbox"})));
    // Normal: the gearbox is a row at the top and is listed through its parts in parts only.
    assert_eq!(top(&mut s), [row("GB-1", "normal", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);

    // Purchased: one row, with nothing inside it listed; its own bill of materials still lists it.
    set_type(&mut s, "Gearbox", "purchased");
    assert_eq!(top(&mut s), [row("GB-1", "purchased", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("GB-1", "purchased", 1), row("PL-1", "normal", 1)]);
    assert_eq!(own(&mut s), [row("BR-1", "normal", 1), row("SH-1", "normal", 1)]);

    // Inseparable: one row; of what it holds only purchased parts reach the parts-only list.
    set_type(&mut s, "Gearbox", "inseparable");
    assert_eq!(flat(&mut s), [row("GB-1", "inseparable", 1), row("PL-1", "normal", 1)]);
    set_type(&mut s, "Bearing", "purchased");
    assert_eq!(top(&mut s), [row("GB-1", "inseparable", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "purchased", 1), row("GB-1", "inseparable", 1), row("PL-1", "normal", 1)]);
    assert_eq!(own(&mut s), [row("BR-1", "purchased", 1), row("SH-1", "normal", 1)], "in its own context an ordinary assembly");

    // Reference: counted nowhere, and nothing inside it is counted, purchased parts included.
    set_type(&mut s, "Gearbox", "reference");
    assert_eq!(top(&mut s), [row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("PL-1", "normal", 1)]);
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["total_occurrences"], 1);

    // Phantom: no row; what it holds counts where it is placed, at the top level too.
    set_type(&mut s, "Gearbox", "phantom");
    assert_eq!(top(&mut s), [row("BR-1", "purchased", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "purchased", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);

    // Back to normal (empty text removes the key) gives the first lists again.
    set_type(&mut s, "Gearbox", "");
    set_type(&mut s, "Bearing", "normal");
    assert_eq!(top(&mut s), [row("GB-1", "normal", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "normal");
}

#[test]
fn group_children_keeps_an_inseparable_parts_purchased_children_in_its_row() {
    let mut s = Session::default();
    for (name, parent, part_number, bom_type) in
        [("Sub", "root", "SUB-1", "inseparable"), ("Screw", "Sub", "M2x10", "purchased"), ("Pin", "Sub", "PIN-1", "normal")]
    {
        run(&mut s, "component.create", json!({"name": name, "parent": parent, "activate": false}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": part_number, "bom_type": bom_type}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Screw", "parent": "Sub"}));
    run(&mut s, "occurrence.copy", json!({"component": "Sub"}));
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&plain), [row("M2x10", "purchased", 4), row("SUB-1", "inseparable", 2)]);
    for levels in ["flat", "top"] {
        for group in ["part_number", "definition"] {
            let r = run(&mut s, "assembly.bom", json!({"levels": levels, "group_by": [group], "group_children": true}));
            assert_eq!(typed(&r), [row("SUB-1", "inseparable", 2)], "{r}");
            assert_eq!(r["total_occurrences"], plain["total_occurrences"]);
            let children = r["rows"][0]["children"].as_array().unwrap();
            assert_eq!(children.len(), 1, "the made Pin stays inside the inseparable part: {r}");
            assert_eq!(children[0]["item"], "1.1");
            assert_eq!(children[0]["part_number"], "M2x10");
            assert_eq!(children[0]["bom_type"], "purchased");
            assert_eq!(children[0]["each"], 2);
            assert_eq!(children[0]["count"], 4);
        }
    }
    let path = scratch("inseparable-kit").join("bom.csv");
    run(&mut s, "assembly.bom", json!({"group_children": true, "path": path}));
    let text = std::fs::read_to_string(path).unwrap();
    let rows: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(rows, ["\"1\",\"SUB-1\",\"\",\"\",\"2\",\"Sub\",\"\",\"\",\"\"", "\"1.1\",\"M2x10\",\"\",\"\",\"4\",\"Screw\",\"\",\"\",\"\""]);

    // In its own context the component still lists all its parts, regardless of its type.
    let own = run(&mut s, "assembly.bom", json!({"component": "Sub", "group_children": true}));
    assert_eq!(typed(&own), [row("M2x10", "purchased", 2), row("PIN-1", "normal", 1)]);
    // Only numbered parts fold; turning the option off or removing the number keeps the flat list.
    run(&mut s, "component.metadata.set", json!({"component": "Sub", "part_number": ""}));
    assert_eq!(run(&mut s, "assembly.bom", json!({"group_children": true}))["rows"], run(&mut s, "assembly.bom", json!({}))["rows"]);
}

#[test]
fn an_inseparable_kit_finds_nested_purchased_parts_without_opening_purchased_or_reference_parts() {
    let mut s = Session::default();
    for (name, parent, bom_type) in [
        ("Sub", "root", "inseparable"),
        ("Carrier", "Sub", "normal"),
        ("Nested", "Carrier", "inseparable"),
        ("Bolt", "Nested", "purchased"),
        ("Phantom", "Sub", "phantom"),
        ("Reference", "Sub", "reference"),
        ("Bought", "Sub", "purchased"),
    ] {
        run(&mut s, "component.create", json!({"name": name, "parent": parent, "activate": false}));
        run(&mut s, "component.metadata.set", json!({"component": name, "part_number": name, "bom_type": bom_type}));
    }
    for parent in ["Phantom", "Reference", "Bought"] {
        run(&mut s, "occurrence.copy", json!({"component": "Bolt", "parent": parent}));
    }
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&plain), [row("Bolt", "purchased", 2), row("Bought", "purchased", 1), row("Sub", "inseparable", 1)]);
    let folded = run(&mut s, "assembly.bom", json!({"group_children": true}));
    assert_eq!(typed(&folded), [row("Sub", "inseparable", 1)]);
    assert_eq!(folded["total_occurrences"], plain["total_occurrences"]);
    let children = &folded["rows"][0]["children"];
    assert_eq!(children.as_array().unwrap().len(), 2, "{folded}");
    assert_eq!(children[0]["part_number"], "Bolt");
    assert_eq!(children[0]["each"], 2);
    assert_eq!(children[1]["part_number"], "Bought");
    assert_eq!(children[1]["each"], 1);

    // Two definitions with the same number but different purchased contents stay separate kits.
    run(&mut s, "component.create", json!({"name": "Other", "activate": false}));
    run(&mut s, "component.metadata.set", json!({"component": "Other", "part_number": "Sub", "bom_type": "inseparable"}));
    run(&mut s, "occurrence.copy", json!({"component": "Bolt", "parent": "Other"}));
    let different = run(&mut s, "assembly.bom", json!({"group_children": true}));
    assert_eq!(typed(&different), [row("Sub", "inseparable", 1), row("Sub", "inseparable", 1)]);
    assert_eq!(different["total_occurrences"], 6);
    // Buying the whole parent makes one purchased row, with no children listed.
    set_type(&mut s, "Sub", "purchased");
    let bought = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let sub = bought["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Sub").unwrap();
    assert!(sub.get("children").is_none(), "{bought}");
}

#[test]
fn a_phantom_counts_what_it_holds_in_its_parent_merged_with_the_same_parts() {
    // A fastener set (no bodies) of two screws, placed three times, and one more screw placed directly.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Set", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Screw", "parent": "Set"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Screw", "parent": "Set", "translate": [10, 0, 0]}));
    for y in [50, 100] {
        run(&mut s, "occurrence.copy", json!({"component": "Set", "translate": [0, y, 0]}));
    }
    run(&mut s, "occurrence.copy", json!({"component": "Screw", "parent": 0, "translate": [0, -50, 0]}));
    run(&mut s, "component.metadata.set", json!({"component": "Screw", "part_number": "SC-6"}));
    run(&mut s, "component.metadata.set", json!({"component": "Set", "part_number": "SET-1"}));
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("SC-6", "normal", 1), row("SET-1", "normal", 3)]);
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({}))), [row("SC-6", "normal", 7)], "2 x 3 + 1");

    set_type(&mut s, "Set", "phantom");
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("SC-6", "normal", 7)], "promoted and merged");
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&flat), [row("SC-6", "normal", 7)]);
    assert_eq!(flat["total_occurrences"], 7);

    // A phantom inside a phantom promotes through both.
    run(&mut s, "component.create", json!({"name": "Kit", "activate": false}));
    run(&mut s, "occurrence.copy", json!({"component": "Set", "parent": "Kit"}));
    run(&mut s, "occurrence.copy", json!({"component": "Kit", "translate": [0, 200, 0]}));
    set_type(&mut s, "Kit", "phantom");
    // The Kit created at the root holds one Set; its copy holds the same: 2 kits x 2 screws more.
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("SC-6", "normal", 11)]);
}

/// Kits with one part number fold into one row only when what they hold is the same, its bill of
/// materials types included: a kit holding a bought bolt isn't the kit holding a made one.
#[test]
fn kits_with_one_part_number_fold_together_only_when_their_contents_types_match() {
    let mut s = Session::default();
    for (kit, bolt) in [("KitA", "BoltA"), ("KitB", "BoltB")] {
        run(&mut s, "component.create", json!({"name": kit, "activate": false}));
        run(&mut s, "component.create", json!({"name": bolt, "parent": kit}));
        run(&mut s, "solid.cylinder", json!({"diameter": 6, "height": 20}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.metadata.set", json!({"component": kit, "part_number": "KIT"}));
        run(&mut s, "component.metadata.set", json!({"component": bolt, "part_number": "BOLT"}));
    }
    // Each kit row: its count, and each child's definition, count in one kit and count in all.
    let kits = |s: &mut Session| -> Vec<(u64, Vec<(String, u64, u64)>)> {
        let r = run(s, "assembly.bom", json!({"group_children": true}));
        let child = |c: &Value| (c["definition"].as_str().unwrap().to_string(), c["each"].as_u64().unwrap(), c["count"].as_u64().unwrap());
        r["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| (k["count"].as_u64().unwrap(), k["children"].as_array().unwrap().iter().map(child).collect()))
            .collect()
    };
    let same = kits(&mut s);
    assert_eq!((same.len(), same[0].0, same[0].1.len(), same[0].1[0].1, same[0].1[0].2), (1, 2, 1, 1, 2), "{same:?}");
    set_type(&mut s, "BoltB", "purchased");
    assert_eq!(kits(&mut s), [(1, vec![("BoltA".into(), 1, 1)]), (1, vec![("BoltB".into(), 1, 1)])]);
}

#[test]
fn a_purchased_part_keeps_what_is_placed_inside_it_out_of_the_list() {
    let mut s = bolts();
    // Each inserted bolt is a definition of its own; buy them all.
    let bolts = run(&mut s, "assembly.bom", json!({}))["rows"][0]["components"].clone();
    assert_eq!(bolts.as_array().map(Vec::len), Some(3));
    for bolt in bolts.as_array().unwrap() {
        run(&mut s, "component.metadata.set", json!({"component": bolt, "bom_type": "purchased"}));
    }
    // The washers and nuts placed inside two of them are no longer listed.
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&plain), [row("ISO 4017 M6x30", "purchased", 3)], "{plain}");
    assert_eq!(plain["total_occurrences"], 3);
    // Folding has nothing to fold: a purchased part is one row already.
    let folded = run(&mut s, "assembly.bom", json!({"group_children": true}));
    assert_eq!(typed(&folded), [row("ISO 4017 M6x30", "purchased", 3)]);
    assert!(folded["rows"][0].get("children").is_none(), "{folded}");
    // One bolt bought and two made gives two rows for the one part number.
    run(&mut s, "component.metadata.set", json!({"component": bolts[0], "bom_type": null}));
    run(&mut s, "component.metadata.set", json!({"component": bolts[1], "bom_type": null}));
    let mixed = typed(&run(&mut s, "assembly.bom", json!({})));
    assert!(mixed.contains(&row("ISO 4017 M6x30", "normal", 2)) && mixed.contains(&row("ISO 4017 M6x30", "purchased", 1)), "{mixed:?}");
}

#[test]
fn a_bom_type_is_one_undo_step_survives_save_and_open_and_evaluates_nothing() {
    let dir = scratch("bom-type");
    let mut s = machine();
    let undo = s.undo.len();
    s.evaluations = 0;
    let r = run(&mut s, "component.metadata.set", json!({"component": "Gearbox", "bom_type": "inseparable"}));
    assert_eq!(r["changed"], json!(["bom_type"]));
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(s.evaluations, 0, "a part property changes no geometry");
    for (file, format) in [("machine.json", "json"), ("machine.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        assert_eq!(run(&mut back, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "inseparable", "{format}");
        assert_eq!(typed(&run(&mut back, "assembly.bom", json!({}))), typed(&run(&mut s, "assembly.bom", json!({}))), "{format}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "normal");
    // Through `values` too, and the same word again changes nothing.
    run(&mut s, "component.metadata.set", json!({"component": "Gearbox", "values": {"bom_type": "phantom"}}));
    let again = run(&mut s, "component.metadata.set", json!({"component": "Gearbox", "bom_type": "phantom"}));
    assert_eq!(again["changed"], json!([]));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_bom_types_are_refused_without_a_change() {
    let mut s = machine();
    let undo = s.undo.len();
    for p in [
        json!({"component": "Gearbox", "bom_type": "virtual"}),
        json!({"component": "Gearbox", "bom_type": "Phantom"}),
        json!({"component": "Gearbox", "bom_type": 3}),
        json!({"component": "Gearbox", "bom_type": ["phantom"]}),
        json!({"component": "Gearbox", "bom_type": "x".repeat(5000)}),
        json!({"component": "Gearbox", "values": {"bom_type": "phantom\u{7}"}}),
        json!({"component": 0, "bom_type": "phantom"}),
        json!({"component": "Gearbox", "part_number": "GB-2", "bom_type": "nope"}),
    ] {
        assert!(s.execute("component.metadata.set", &p).is_err(), "{p}");
    }
    assert!(s.execute("document.metadata.set", &json!({"key": "bom_type", "value": "phantom"})).is_err(), "not a design property");
    assert!(s.execute("document.metadata.set", &json!({"values": {"bom_type": "purchased"}})).is_err());
    assert_eq!(s.undo.len(), undo, "nothing changed");
    let gb = run(&mut s, "component.metadata", json!({"component": "Gearbox"}));
    assert_eq!((gb["part_number"].as_str(), gb["bom_type"].as_str()), (Some("GB-1"), Some("normal")), "all or nothing");
    // A word another build wrote is kept and reads as normal.
    let id = s.doc.find_component("Gearbox").unwrap();
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) {
        c.metadata.0.insert("bom_type".into(), json!("kit"));
    }
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Gearbox"}))["bom_type"], "normal");
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("GB-1", "normal", 1), row("PL-1", "normal", 1)]);
}

/// Four brackets, BR-10, placed in the design: Bracket:1 … Bracket:4.
fn brackets() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for x in [50, 100, 150] {
        run(&mut s, "occurrence.copy", json!({"component": "Bracket", "translate": [x, 0, 0]}));
    }
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "part_number": "BR-10"}));
    s
}

fn set_occurrence(s: &mut Session, occurrence: &str, bom_type: Value) -> Value {
    run(s, "occurrence.bom_type", json!({"occurrence": occurrence, "bom_type": bom_type}))
}

fn occurrence_type(s: &Session, name: &str) -> Option<solidcraft_doc::BomType> {
    s.doc.occurrences.iter().find(|o| o.name == name).and_then(|o| o.bom_type)
}

#[test]
fn one_occurrence_counts_as_its_own_type_in_rows_of_its_own() {
    let mut s = brackets();
    let flat = |s: &mut Session| typed(&run(s, "assembly.bom", json!({})));
    assert_eq!(flat(&mut s), [row("BR-10", "normal", 4)]);
    // One bracket kept only for context: three are counted.
    let r = set_occurrence(&mut s, "Bracket:2", json!("reference"));
    assert_eq!((r["bom_type"].as_str(), r["effective"].as_str(), r["changed"].as_bool()), (Some("reference"), Some("reference"), Some(true)));
    assert_eq!(flat(&mut s), [row("BR-10", "normal", 3)]);
    assert_eq!(run(&mut s, "assembly.bom", json!({}))["total_occurrences"], 3);
    // One bought instead of made: a row of its own, in both views.
    set_occurrence(&mut s, "Bracket:3", json!("purchased"));
    assert_eq!(flat(&mut s), [row("BR-10", "normal", 2), row("BR-10", "purchased", 1)]);
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"}))), [row("BR-10", "normal", 2), row("BR-10", "purchased", 1)]);
    // The component bought: occurrences without a type of their own follow it, the others keep theirs.
    set_type(&mut s, "Bracket", "purchased");
    assert_eq!(flat(&mut s), [row("BR-10", "purchased", 3)]);
    assert_eq!(set_occurrence(&mut s, "Bracket:4", json!("normal"))["effective"], "normal");
    assert_eq!(flat(&mut s), [row("BR-10", "normal", 1), row("BR-10", "purchased", 2)]);
    // As its component again, by the word or by null.
    let r = set_occurrence(&mut s, "Bracket:4", json!("same_as_component"));
    assert_eq!((r["bom_type"].as_str(), r["effective"].as_str()), (Some("same_as_component"), Some("purchased")));
    set_occurrence(&mut s, "Bracket:2", Value::Null);
    assert_eq!(flat(&mut s), [row("BR-10", "purchased", 4)]);
    assert_eq!(set_occurrence(&mut s, "Bracket:1", Value::Null)["changed"], false, "nothing to clear");
}

#[test]
fn an_occurrence_type_inside_a_subassembly_holds_wherever_it_is_placed() {
    let mut s = machine();
    run(&mut s, "occurrence.copy", json!({"component": "Gearbox", "translate": [0, 100, 0]}));
    let top = |s: &mut Session| typed(&run(s, "assembly.bom", json!({"levels": "top"})));
    let flat = |s: &mut Session| typed(&run(s, "assembly.bom", json!({})));
    assert_eq!(top(&mut s), [row("GB-1", "normal", 2), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 2), row("PL-1", "normal", 1), row("SH-1", "normal", 2)]);
    // The second gearbox only groups its parts: they count at the top level, the first stays a row.
    set_occurrence(&mut s, "Gearbox:2", json!("phantom"));
    assert_eq!(top(&mut s), [row("BR-1", "normal", 1), row("GB-1", "normal", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 2), row("PL-1", "normal", 1), row("SH-1", "normal", 2)], "parts only is the same");
    // Bought whole instead: its own row, with nothing inside it listed.
    set_occurrence(&mut s, "Gearbox:2", json!("purchased"));
    assert_eq!(top(&mut s), [row("GB-1", "normal", 1), row("GB-1", "purchased", 1), row("PL-1", "normal", 1)]);
    assert_eq!(flat(&mut s), [row("BR-1", "normal", 1), row("GB-1", "purchased", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    // The bearing's occurrence belongs to the gearbox's definition: kept for reference, it leaves every
    // gearbox, and the gearbox's own list.
    set_occurrence(&mut s, "Bearing:1", json!("reference"));
    assert_eq!(flat(&mut s), [row("GB-1", "purchased", 1), row("PL-1", "normal", 1), row("SH-1", "normal", 1)]);
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"component": "Gearbox"}))), [row("SH-1", "normal", 1)]);
}

#[test]
fn an_occurrence_type_is_one_undo_step_is_saved_and_evaluates_nothing() {
    let dir = scratch("occurrence-type");
    let mut s = machine();
    let undo = s.undo.len();
    s.evaluations = 0;
    assert_eq!(set_occurrence(&mut s, "Gearbox:1", json!("purchased"))["changed"], true);
    assert_eq!(s.undo.len(), undo + 1);
    assert_eq!(set_occurrence(&mut s, "Gearbox:1", json!("purchased"))["changed"], false);
    assert_eq!(s.undo.len(), undo + 1, "the same type again is no step");
    assert_eq!(s.evaluations, 0, "a bill of materials type changes no geometry");
    let list = run(&mut s, "component.list", json!({"compact": true}));
    assert!(list.to_string().contains(r#""bom_type":"purchased""#), "{list}");
    for (file, format) in [("machine.json", "json"), ("machine.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        assert_eq!(occurrence_type(&back, "Gearbox:1"), Some(solidcraft_doc::BomType::Purchased), "{format}");
        assert_eq!(typed(&run(&mut back, "assembly.bom", json!({}))), typed(&run(&mut s, "assembly.bom", json!({}))), "{format}");
    }
    // In the file: on that occurrence only. The change is part of design format 59 (folded for
    // 0.45.0-rc.1), so the file is written at 59 or later and no longer lists it as pending.
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("machine.json")).unwrap()).unwrap();
    let occurrences = saved["occurrences"].as_array().unwrap();
    let with_type: Vec<&str> = occurrences.iter().filter(|o| o.get("bom_type").is_some()).map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(with_type, ["Gearbox:1"]);
    let format = saved["format"].as_str().and_then(solidcraft_doc::format::version_of);
    assert!(format.is_some_and(|n| n >= 59), "{}", saved["format"]);
    assert!(!saved["format_pending"].as_array().is_some_and(|names| names.contains(&json!("occurrence-bom-type"))), "{}", saved["format_pending"]);
    // A damaged word is refused as the design opens, never read as another type.
    let mut damaged = saved.clone();
    let i = occurrences.iter().position(|o| o.get("bom_type").is_some()).unwrap();
    damaged["occurrences"][i]["bom_type"] = json!("kit");
    let path = dir.join("damaged.json");
    std::fs::write(&path, damaged.to_string()).unwrap();
    assert!(Session::default().execute("doc.open", &json!({"path": path})).is_err());
    // Saving evaluates once, whatever changed; undo and redo of the type evaluate nothing.
    s.evaluations = 0;
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(occurrence_type(&s, "Gearbox:1"), None);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(occurrence_type(&s, "Gearbox:1"), Some(solidcraft_doc::BomType::Purchased));
    assert_eq!(s.evaluations, 0, "nor do undo and redo");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_purchased_occurrence_of_a_kit_part_is_listed_without_its_kit() {
    let mut s = bolts();
    // The first bolt (with its washer and nut) placed twice; the second placement bought whole.
    let first = run(&mut s, "assembly.bom", json!({"group_children": true}))["rows"][0]["components"][0].as_u64().unwrap();
    let copy = run(&mut s, "occurrence.copy", json!({"component": first, "translate": [0, 50, 0]}));
    run(&mut s, "occurrence.bom_type", json!({"occurrence": copy["occurrence"], "bom_type": "purchased"}));
    let r = run(&mut s, "assembly.bom", json!({"group_children": true}));
    let rows: Vec<(&str, &str, u64, usize)> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let kit = r.get("children").and_then(Value::as_array).map_or(0, Vec::len);
            (r["part_number"].as_str().unwrap(), r["bom_type"].as_str().unwrap(), r["count"].as_u64().unwrap(), kit)
        })
        .collect();
    assert!(rows.contains(&("ISO 4017 M6x30", "normal", 2, 2)), "the two made bolts with their nut and washer: {rows:?}");
    assert!(rows.contains(&("ISO 4017 M6x30", "purchased", 1, 0)), "the bought one alone: {rows:?}");
}

#[test]
fn paste_new_keeps_occurrence_types_and_paste_instance_counts_as_the_component() {
    let mut s = machine();
    set_occurrence(&mut s, "Gearbox:1", json!("purchased"));
    set_occurrence(&mut s, "Bearing:1", json!("reference"));
    // Another placement of the same gearbox counts as its component.
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence": "Gearbox:1", "translate": [0, 100, 0]}));
    let placed = s.doc.occurrences.iter().find(|o| Some(o.id) == copy["occurrence"].as_u64()).unwrap();
    assert_eq!(placed.bom_type, None);
    // An independent copy keeps its source occurrence's type, and the types inside it.
    let before: std::collections::HashSet<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    run(&mut s, "component.paste_new", json!({"component": "Gearbox", "occurrence": "Gearbox:1", "translate": [0, -100, 0]}));
    let mut added: Vec<Option<solidcraft_doc::BomType>> = s.doc.occurrences.iter().filter(|o| !before.contains(&o.id)).map(|o| o.bom_type).collect();
    added.sort();
    use solidcraft_doc::BomType::{Purchased, Reference};
    assert_eq!(added, [None, Some(Reference), Some(Purchased)], "the shaft, the bearing and the gearbox copied");
}

#[test]
fn hostile_occurrence_types_are_refused_without_a_change() {
    let mut s = machine();
    let undo = s.undo.len();
    for p in [
        json!({"occurrence": "Gearbox:1", "bom_type": "virtual"}),
        json!({"occurrence": "Gearbox:1", "bom_type": "Purchased"}),
        json!({"occurrence": "Gearbox:1", "bom_type": "Same_As_Component"}),
        json!({"occurrence": "Gearbox:1", "bom_type": ""}),
        json!({"occurrence": "Gearbox:1", "bom_type": 3}),
        json!({"occurrence": "Gearbox:1", "bom_type": ["purchased"]}),
        json!({"occurrence": "Gearbox:1", "bom_type": {"type": "purchased"}}),
        json!({"occurrence": "Gearbox:1"}),
        json!({"occurrence": "Gearbox:9", "bom_type": "purchased"}),
        json!({"occurrence": 999_999, "bom_type": "purchased"}),
        json!({"occurrence": -1, "bom_type": "purchased"}),
        json!({"occurrence": true, "bom_type": "purchased"}),
        json!({"bom_type": "purchased"}),
        json!({"occurrence": "Gearbox:1", "path": [], "bom_type": "purchased"}),
        json!({"occurrence": "Gearbox:1", "path": "x", "bom_type": "purchased"}),
        json!({"occurrence": "Gearbox:1", "path": [1.5], "bom_type": "purchased"}),
        json!({"occurrence": "Gearbox:1", "path": [999_999], "bom_type": "purchased"}),
    ] {
        assert!(s.execute("occurrence.bom_type", &p).is_err(), "{p}");
    }
    let long = s.execute("occurrence.bom_type", &json!({"occurrence": "Gearbox:1", "bom_type": "x".repeat(5000)}));
    let message = long.unwrap_err().to_string();
    assert!(message.len() < 300, "the word isn't echoed back: {} bytes", message.len());
    assert_eq!(s.undo.len(), undo, "nothing changed");
    assert!(s.doc.occurrences.iter().all(|o| o.bom_type.is_none()));
    // The exact placement, when given, is accepted.
    let id = s.doc.occurrences.iter().find(|o| o.name == "Gearbox:1").unwrap().id;
    run(&mut s, "occurrence.bom_type", json!({"occurrence": id, "path": [id], "bom_type": "inseparable"}));
    assert_eq!(occurrence_type(&s, "Gearbox:1"), Some(solidcraft_doc::BomType::Inseparable));
}

/// A frame (no bodies of its own) holding two steel blocks, 100 x 50 x 10 (50,000 mm³ at
/// 7.85 g/cm³: 392.5 g each), and a bracket: an aluminium plate, 40 x 20 x 3 (2,400 mm³ at
/// 2.70: 6.48 g), and a steel cube of 10 (7.85 g), 14.33 g in all; 799.33 g together. A second
/// bracket, a spacer with no material assigned (a cube of 10 at the default 1.29: 1.29 g) and
/// grease (no bodies) are placed in the design.
fn frame() -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Block", "parent": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Block", "parent": "Frame", "translate": [0, 60, 0]}));
    run(&mut s, "component.create", json!({"name": "Bracket", "parent": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Bracket", "parent": 0, "translate": [0, -60, 0]}));
    run(&mut s, "component.create", json!({"name": "Spacer"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Spacer"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.create", json!({"name": "Grease", "activate": false}));
    for (body, material) in [("Block", "Steel"), ("Plate", "Aluminum"), ("Cube", "Steel")] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    s
}

/// A row's mass, to the microgram (`None`: null).
fn grams(row: &Value) -> Option<f64> {
    row["mass_g"].as_f64().map(|g| (g * 1e6).round() / 1e6)
}

/// Each row's definition, material and mass.
fn weights(r: &Value) -> Vec<(String, String, Option<f64>)> {
    let rows = r["rows"].as_array().or_else(|| r.as_array()).unwrap();
    rows.iter().map(|r| (r["definition"].as_str().unwrap().into(), r["material"].as_str().unwrap().into(), grams(r))).collect()
}

fn weight(definition: &str, material: &str, grams: Option<f64>) -> (String, String, Option<f64>) {
    (definition.into(), material.into(), grams)
}

#[test]
fn rows_name_their_materials_and_with_mass_weigh_one_part() {
    let mut s = frame();
    let flat = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(
        weights(&flat),
        [
            weight("Block", "Steel", Some(392.5)),
            weight("Bracket", "Aluminum; Steel", Some(14.33)),
            weight("Grease", "", None),
            weight("Spacer", "Default", Some(1.29)),
        ],
        "one of each, whatever the count: {flat}"
    );
    // The frame as one row stands for its steel and aluminium parts: no one material.
    let top = run(&mut s, "assembly.bom", json!({"levels": "top", "mass": true}));
    assert_eq!(weights(&top)[1], weight("Frame", "", Some(799.33)), "{top}");
    // The assembly as a whole: the frame, the second bracket and the spacer, weighed from the design.
    let total = |r: &Value| r["total_mass_g"].as_f64().map(|g| (g * 1e6).round() / 1e6);
    assert_eq!((total(&flat), total(&top)), (Some(814.95), Some(814.95)), "{top}");
    // Weighing measures every part, so it is asked for; materials come without it.
    let plain = run(&mut s, "assembly.bom", json!({}));
    assert_eq!((&plain["mass"], &plain["rows"][1]["material"]), (&json!(false), &json!("Aluminum; Steel")));
    assert!(plain.get("total_mass_g").is_none(), "{plain}");
    assert!(plain["rows"].as_array().unwrap().iter().all(|r| r.get("mass_g").is_none()), "{plain}");
    // Parts folded into a numbered frame's row carry theirs too.
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "part_number": "FR-1"}));
    let kit = run(&mut s, "assembly.bom", json!({"group_children": true, "mass": true}));
    let frame = &kit["rows"][0];
    assert_eq!((frame["part_number"].as_str(), grams(frame)), (Some("FR-1"), Some(799.33)), "{kit}");
    assert_eq!(weights(&frame["children"]), [weight("Block", "Steel", Some(392.5)), weight("Bracket", "Aluminum; Steel", Some(14.33))]);
}

/// A body without a usable material is weighed at the default density, and a drawing prints no mass for
/// it. The list keeps its number and names the body, in the words Check Drawing uses (#44557): also with a
/// material typed for the part, which is text, and with one the design hasn't got. Nothing is said without
/// masses, about a body left out of the mass, given a mass, or that weighs nothing (a surface), or once
/// each body has a material. Of many the first three are named.
#[test]
fn a_mass_at_the_default_density_names_the_bodies_without_a_material() {
    let mut s = frame();
    let warnings = |s: &mut Session, p: Value| run(s, "assembly.bom", p).get("warnings").cloned();
    let said = |why: &str| {
        let text = "weighed at the default density, 1.29 g/cm³. A new drawing prints no mass where a body has no material (material.assign).";
        Some(json!([format!("no usable material on {why}: {text}")]))
    };
    for levels in ["flat", "top", "all"] {
        assert_eq!(warnings(&mut s, json!({"levels": levels, "mass": true})), said("Spacer"), "{levels}");
        assert_eq!(warnings(&mut s, json!({"levels": levels})), None, "{levels}");
    }
    assert_eq!(warnings(&mut s, json!({"component": "Frame", "mass": true})), None, "the spacer is outside the frame");

    run(&mut s, "component.metadata.set", json!({"component": "Spacer", "material": "Example material"}));
    let typed = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(weights(&typed)[3], weight("Spacer", "Example material", Some(1.29)), "{typed}");
    assert_eq!(typed.get("warnings").cloned(), said("Spacer"));
    // The drawing leaves that mass out for the same reason.
    run(&mut s, "drawing.create", json!({}));
    let sheet = solidcraft_doc::ids::encode(s.drawing("test").unwrap().sheets[0].id);
    run(&mut s, "drawing.table.add", json!({"sheet": sheet, "kind": "parts_list"}));
    let check = run(&mut s, "drawing.check", json!({})).to_string();
    assert!(check.contains("a row's mass has no value: no usable material on Spacer\""), "{check}");
    run(&mut s, "drawing.close", json!({}));

    s.doc_mut().materials.insert("Spacer".into(), "Gone alloy".into());
    assert_eq!(warnings(&mut s, json!({"mass": true})), said("Spacer (its Gone alloy isn't in the design or has no density)"));
    s.doc_mut().materials.remove("Spacer");
    run(&mut s, "body.mass", json!({"body": "Spacer", "include": false}));
    assert_eq!(warnings(&mut s, json!({"mass": true})), None);
    run(&mut s, "body.mass", json!({"body": "Spacer", "include": true}));
    run(&mut s, "body.mass", json!({"body": "Spacer", "mass": 0.25}));
    let given = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!((grams(&given["rows"][3]), given.get("warnings")), (Some(250.0), None), "{given}");
    run(&mut s, "body.mass", json!({"body": "Spacer", "mass": null}));
    assert_eq!(warnings(&mut s, json!({"mass": true})), said("Spacer"));
    run(&mut s, "material.assign", json!({"bodies": ["Spacer"], "material": "Steel"}));
    assert_eq!(warnings(&mut s, json!({"mass": true})), None);

    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [10, 50]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Sketch1", "curves": ["l1"], "distance": 10}));
    assert_eq!((s.model.state().bodies.len(), warnings(&mut s, json!({"mass": true}))), (1, None), "an open surface has no mass");
    for (at, name) in ["A", "B", "C", "D", "E"].into_iter().enumerate() {
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [at * 20, 0, 0], "body_name": name, "operation": "new"}));
    }
    assert_eq!(warnings(&mut s, json!({"mass": true})), said("A, B, C and 2 more"));
}

#[test]
fn a_reference_placement_adds_nothing_to_what_its_assembly_weighs() {
    let mut s = frame();
    let frame = |s: &mut Session| {
        let top = run(s, "assembly.bom", json!({"levels": "top", "mass": true}));
        top["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Frame").and_then(grams)
    };
    assert_eq!(frame(&mut s), Some(799.33));
    // One block kept only for context.
    set_occurrence(&mut s, "Block:2", json!("reference"));
    assert_eq!(frame(&mut s), Some(406.83));
    // Phantom, purchased and inseparable parts weigh what they weigh, wherever they are listed.
    for bom_type in ["phantom", "purchased", "inseparable"] {
        set_type(&mut s, "Bracket", bom_type);
        assert_eq!(frame(&mut s), Some(406.83), "{bom_type}");
    }
    set_type(&mut s, "Bracket", "reference");
    assert_eq!(frame(&mut s), Some(392.5));
    // Holding only reference parts, it has nothing to weigh.
    set_occurrence(&mut s, "Block:1", json!("reference"));
    assert_eq!(frame(&mut s), None);
}

/// Every list's rows add up to the assembly once: in parts only, what a part holds is listed
/// beside it, so it isn't weighed again with the part.
#[test]
fn the_rows_of_every_list_add_up_to_the_assembly() {
    let (flat, top, folded) = (json!({"mass": true}), json!({"levels": "top", "mass": true}), json!({"group_children": true, "mass": true}));
    let check = |s: &mut Session, what: &str, lists: &[&Value]| {
        let assembly = run(s, "component.properties", json!({"component": "root"}))["total"]["mass_g"].as_f64().unwrap();
        for &p in lists {
            let r = run(s, "assembly.bom", p.clone());
            let rows = r["rows"].as_array().unwrap();
            let listed: f64 = rows.iter().map(|row| row["count"].as_f64().unwrap() * row["mass_g"].as_f64().unwrap_or(0.0)).sum();
            assert!((listed - assembly).abs() < 1e-6 * assembly, "{what} {p}: {listed} g listed, {assembly} g in all: {r}");
        }
    };
    // Bolts with a washer and a nut placed inside them, and one alone. In parts only the bolts'
    // row weighs one bolt, and both kinds agree; folded, a bolt's row weighs the kit.
    let mut s = bolts();
    check(&mut s, "bolts", &[&flat, &folded]);
    let bolt = run(&mut s, "assembly.bom", flat.clone())["rows"][0]["mass_g"].as_f64().unwrap();
    let kit = run(&mut s, "assembly.bom", folded.clone())["rows"][0]["mass_g"].as_f64().unwrap();
    assert!(kit > bolt, "a bolt with its washer and nut ({kit} g) weighs more than the bolt ({bolt} g)");
    // At the top level one row holds the bolts with and without a washer and nut: they weigh
    // differently, so the row has no one mass.
    assert!(run(&mut s, "assembly.bom", top.clone())["rows"][0]["mass_g"].is_null());
    // An inseparable frame holding purchased brackets: in parts only, the frame weighs all but
    // the brackets, which are listed beside it.
    let mut s = frame();
    check(&mut s, "frame", &[&flat, &top, &folded]);
    set_type(&mut s, "Frame", "inseparable");
    set_type(&mut s, "Bracket", "purchased");
    check(&mut s, "an inseparable frame with purchased brackets", &[&flat, &top, &folded]);
    let frame = run(&mut s, "assembly.bom", json!({"mass": true}));
    // Its steel blocks: the aluminium brackets are rows beside it.
    assert_eq!(weights(&frame)[1], weight("Frame", "Steel", Some(785.0)), "{frame}");
    // A placement kept for reference adds nothing to the assembly either.
    set_occurrence(&mut s, "Block:2", json!("reference"));
    check(&mut s, "a block kept for reference", &[&flat, &top, &folded]);
}

/// A phantom's own bodies are a row of their own, its type's, as a subassembly's are in parts
/// only: they are counted in no other row, so without it the rows wouldn't add up.
#[test]
fn a_phantoms_own_bodies_are_a_row_of_their_own() {
    let mut s = phantom_kit("");
    let assembly = run(&mut s, "component.properties", json!({"component": "root"}))["total"]["mass_g"].as_f64().unwrap();
    for levels in ["flat", "top", "all"] {
        let r = run(&mut s, "assembly.bom", json!({"levels": levels, "mass": true}));
        assert_eq!(typed(&r), [row("", "phantom", 1), row("", "normal", 1)], "{levels}: {r}");
        assert_eq!(weights(&r), [weight("Kit", "Steel", Some(7.85)), weight("Part", "Aluminum", Some(6.48))], "{levels}");
        let listed: f64 = r["rows"].as_array().unwrap().iter().map(|row| row["mass_g"].as_f64().unwrap()).sum();
        assert!((listed - assembly).abs() < 1e-6 * assembly, "{levels}: {listed} g listed, {assembly} g in all");
    }
}

/// A phantom kit with a steel cube of 10 of its own (7.85 g), holding a part: an aluminium plate,
/// 40 x 20 x 3 (6.48 g). Placed in `parent`, an assembly made for it, or the design when empty.
fn phantom_kit(parent: &str) -> Session {
    let mut s = Session::default();
    let mut kit = json!({"name": "Kit"});
    if !parent.is_empty() {
        run(&mut s, "component.create", json!({"name": parent, "activate": false}));
        kit["parent"] = json!(parent);
    }
    run(&mut s, "component.create", kit);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut s, "component.create", json!({"name": "Part", "parent": "Kit"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 3, "body_name": "Plate"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for (body, material) in [("Cube", "Steel"), ("Plate", "Aluminum")] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    set_type(&mut s, "Kit", "phantom");
    s
}

/// Each row's definition, material, mass and static values, the rows under it next.
fn statics(r: &Value) -> Vec<(String, String, Option<f64>, Value)> {
    let rows = r["rows"].as_array().unwrap().iter().flat_map(|r| std::iter::once(r).chain(r["children"].as_array().into_iter().flatten()));
    rows.map(|r| {
        (r["definition"].as_str().unwrap().into(), r["material"].as_str().unwrap().into(), grams(r), r.get("static").cloned().unwrap_or_default())
    })
    .collect()
}

fn typed_in(definition: &str, material: &str, grams: Option<f64>) -> (String, String, Option<f64>, Value) {
    (definition.into(), material.into(), grams, json!(["material"]))
}

fn worked_out(definition: &str, material: &str, grams: Option<f64>) -> (String, String, Option<f64>, Value) {
    (definition.into(), material.into(), grams, Value::Null)
}

/// A static material is what a component's rows say in every view and at every level, over its
/// bodies' materials or an assembly's blank; it doesn't change what anything weighs, and clearing it
/// brings the worked-out material back.
#[test]
fn a_static_material_is_what_every_list_says_until_it_is_cleared() {
    let mut s = frame();
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "part_number": "FR-1"}));
    let undo = s.undo.len();
    s.evaluations = 0;
    let r = run(&mut s, "component.metadata.set", json!({"component": "Block", "material": "S355 flat bar"}));
    assert_eq!(r["changed"], json!(["material"]));
    assert_eq!((s.undo.len(), s.evaluations), (undo + 1, 0), "one undo step, no geometry");
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "values": {"material": "Welded frame"}}));
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Frame"}))["material"], "Welded frame");
    let bom = |s: &mut Session, p: Value| statics(&run(s, "assembly.bom", p));
    // Parts only: the block over its own steel; the frame isn't a row.
    let block = typed_in("Block", "S355 flat bar", Some(392.5));
    let bracket = worked_out("Bracket", "Aluminum; Steel", Some(14.33));
    let spacer = worked_out("Spacer", "Default", Some(1.29));
    let grease = worked_out("Grease", "", None);
    assert_eq!(bom(&mut s, json!({"mass": true})), [block.clone(), bracket.clone(), grease.clone(), spacer.clone()]);
    // Structured: over the frame's blank (steel and aluminium); folded, the block under it too.
    let frame = typed_in("Frame", "Welded frame", Some(799.33));
    assert_eq!(bom(&mut s, json!({"levels": "top", "mass": true})), [frame.clone(), bracket.clone(), grease.clone(), spacer.clone()]);
    let folded = bom(&mut s, json!({"group_children": true, "mass": true}));
    assert_eq!(folded, [frame.clone(), block.clone(), bracket.clone(), bracket.clone(), grease.clone(), spacer.clone()]);
    // All levels: the frame, and under it the block.
    let all = bom(&mut s, json!({"levels": "all", "mass": true}));
    assert_eq!(all, [frame.clone(), block.clone(), bracket.clone(), bracket.clone(), grease.clone(), spacer.clone()]);
    // The JSON and CSV files show what the rows show.
    let dir = scratch("static-material");
    let path = dir.join("bom.json");
    run(&mut s, "assembly.bom", json!({"levels": "all", "mass": true, "path": path}));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(statics(&file), all);
    let path = dir.join("bom.csv");
    run(&mut s, "assembly.bom", json!({"levels": "all", "path": path}));
    let csv = std::fs::read_to_string(&path).unwrap();
    // The material column, the seventh.
    let column: Vec<&str> = csv.lines().skip(1).filter_map(|l| l.split("\",\"").nth(6)).collect();
    assert_eq!(column, ["Welded frame", "S355 flat bar", "Aluminum; Steel", "Aluminum; Steel", "", "Default"], "{csv}");
    // Saved with the component and read back.
    let path = dir.join("frame.solidcraft");
    run(&mut s, "file.save_as", json!({"path": path, "format": "container"}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path}));
    assert_eq!(bom(&mut back, json!({"levels": "all", "mass": true})), all);
    // A part saved before finishes existed reads back as it did: its typed material, and no finish.
    let rows = run(&mut back, "assembly.bom", json!({"levels": "all"}));
    assert!(rows["rows"].as_array().unwrap().iter().all(|r| r["finish"] == ""), "{rows}");
    assert_eq!(back.doc.metadata.text("material"), None, "and the design holds none");
    // Cleared, by empty text or null: the worked-out materials again.
    run(&mut s, "component.metadata.set", json!({"component": "Block", "material": ""}));
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "material": null}));
    assert_eq!(bom(&mut s, json!({"levels": "top"}))[0], worked_out("Frame", "", None));
    assert_eq!(bom(&mut s, json!({}))[0], worked_out("Block", "Steel", None));
    // A static material of the longest text a property takes.
    let longest = "m".repeat(solidcraft_doc::metadata::MAX_TEXT_BYTES);
    run(&mut s, "component.metadata.set", json!({"component": "Spacer", "material": longest}));
    assert_eq!(bom(&mut s, json!({}))[3], typed_in("Spacer", &longest, None));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A phantom's static material is its own bodies' row's (it has no other); what it holds keeps its
/// own. A mesh part takes one too, and still weighs (or can't be weighed) as its mesh does.
#[test]
fn a_static_material_names_a_phantoms_own_row_and_a_mesh_part() {
    let mut s = phantom_kit("");
    run(&mut s, "component.metadata.set", json!({"component": "Kit", "material": "Cast iron"}));
    for levels in ["flat", "top", "all"] {
        let r = run(&mut s, "assembly.bom", json!({"levels": levels, "mass": true}));
        assert_eq!(statics(&r), [typed_in("Kit", "Cast iron", Some(7.85)), worked_out("Part", "Aluminum", Some(6.48))], "{levels}");
    }
    run(&mut s, "component.metadata.set", json!({"component": "Part", "material": "6082-T6"}));
    assert_eq!(statics(&run(&mut s, "assembly.bom", json!({"mass": true})))[1], typed_in("Part", "6082-T6", Some(6.48)));

    let dir = scratch("static-mesh");
    // A 10 mm square at z = 10 facing down: open, it measures inside out, so its mass is unknown.
    let facet = |t: [[i32; 2]; 3]| {
        let v: String = t.iter().map(|[x, y]| format!("vertex {x} {y} 10\n")).collect();
        format!("facet normal 0 0 0\nouter loop\n{v}endloop\nendfacet\n")
    };
    let stl = format!("solid square\n{}{}endsolid square\n", facet([[0, 0], [0, 10], [10, 10]]), facet([[0, 0], [10, 10], [10, 0]]));
    let path = dir.join("Mesh.stl");
    std::fs::write(&path, stl).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_mesh", json!({"path": path}));
    run(&mut s, "component.metadata.set", json!({"component": "Mesh", "material": "PA12"}));
    assert_eq!(statics(&run(&mut s, "assembly.bom", json!({"mass": true}))), [typed_in("Mesh", "PA12", None)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A static material stands for its part in what an assembly around it shares, so the bill of
/// materials says one thing about the part everywhere; a phantom's names its own bodies only.
#[test]
fn a_static_material_stands_for_its_part_in_what_an_assembly_shares() {
    let top = |s: &mut Session, definition: &str| -> String {
        let r = run(s, "assembly.bom", json!({"levels": "top"}));
        let row = r["rows"].as_array().unwrap().iter().find(|r| r["definition"] == definition).cloned();
        row.and_then(|r| r["material"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("no {definition} row: {r}"))
    };
    let mut s = frame();
    // Steel blocks and a bracket of aluminium and steel: no one material.
    assert_eq!(top(&mut s, "Frame"), "");
    for part in ["Block", "Bracket"] {
        run(&mut s, "component.metadata.set", json!({"component": part, "material": "S355"}));
    }
    assert_eq!(top(&mut s, "Frame"), "S355", "both parts say S355");
    // A bracket of plain steel beside S355 blocks: two materials.
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "material": null}));
    run(&mut s, "material.assign", json!({"bodies": ["Plate"], "material": "Steel"}));
    assert_eq!(top(&mut s, "Frame"), "");
    run(&mut s, "component.metadata.set", json!({"component": "Block", "material": null}));
    assert_eq!(top(&mut s, "Frame"), "Steel", "the worked-out materials again");

    // A crate holding a phantom kit (its own steel cube, holding an aluminium plate).
    let mut s = phantom_kit("Crate");
    run(&mut s, "component.metadata.set", json!({"component": "Kit", "material": "Cast iron"}));
    assert_eq!(top(&mut s, "Crate"), "", "the kit's cube is cast iron, its plate still aluminium");
    run(&mut s, "component.metadata.set", json!({"component": "Part", "material": "Cast iron"}));
    assert_eq!(top(&mut s, "Crate"), "Cast iron");

    // A frame of a steel block and an aluminium plate, inside a pallet: its static material stands
    // for all it holds.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Pallet", "activate": false}));
    run(&mut s, "component.create", json!({"name": "Frame", "parent": "Pallet", "activate": false}));
    for (part, length) in [("Block", 100), ("Plate", 40)] {
        run(&mut s, "component.create", json!({"name": part, "parent": "Frame"}));
        run(&mut s, "solid.box", json!({"length": length, "width": 20, "height": 3, "body_name": part}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    for (body, material) in [("Block", "Steel"), ("Plate", "Aluminum")] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": material}));
    }
    assert_eq!(top(&mut s, "Pallet"), "");
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "material": "Welded frame"}));
    assert_eq!(top(&mut s, "Pallet"), "Welded frame");
}

#[test]
fn hostile_static_materials_are_refused_without_a_change() {
    let mut s = frame();
    run(&mut s, "component.metadata.set", json!({"component": "Block", "material": "Steel bar"}));
    let undo = s.undo.len();
    let control = format!("Steel{}", char::from(7));
    for p in [
        json!({"component": "Block", "material": "x".repeat(solidcraft_doc::metadata::MAX_TEXT_BYTES + 1)}),
        json!({"component": "Block", "material": 7.85}),
        json!({"component": "Block", "material": {"name": "Steel"}}),
        json!({"component": "Block", "material": ["Steel"]}),
        json!({"component": "Block", "material": true}),
        json!({"component": "Block", "values": {"material": control}}),
        json!({"component": 0, "material": "Steel"}),
        json!({"component": "Block", "part_number": "BL-1", "material": 1}),
    ] {
        assert!(s.execute("component.metadata.set", &p).is_err(), "{p}");
    }
    // A design that is one part holds its own material (#20114), with the same checks.
    for hostile in [json!("a\u{7}b"), json!(7.85), json!({"name": "Steel"}), json!("x".repeat(solidcraft_doc::metadata::MAX_TEXT_BYTES + 1))] {
        assert!(s.execute("document.metadata.set", &json!({"key": "material", "value": hostile})).is_err(), "{hostile}");
    }
    assert_eq!(s.undo.len(), undo, "nothing changed");
    let block = run(&mut s, "component.metadata", json!({"component": "Block"}));
    assert_eq!((block["part_number"].as_str(), block["material"].as_str()), (None, Some("Steel bar")), "all or nothing");
    // Another tool's number is kept, and the row reads its bodies' material.
    let id = s.doc.find_component("Block").unwrap();
    if let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id) {
        c.metadata.0.insert("material".into(), json!(42));
    }
    assert_eq!(run(&mut s, "component.metadata", json!({"component": "Block"}))["material"], Value::Null);
    assert_eq!(statics(&run(&mut s, "assembly.bom", json!({})))[0], worked_out("Block", "Steel", None));
}

/// A row gathering several definitions (one part number) says the static material of the first
/// that has one, as it does their description.
#[test]
fn a_row_of_several_definitions_takes_the_first_static_material() {
    let mut s = frame();
    run(&mut s, "component.metadata.set", json!({"component": "Spacer", "part_number": "SP-1"}));
    run(&mut s, "component.paste_new", json!({"component": "Spacer", "translate": [0, -30, 0]}));
    let copy = s.doc.components.iter().map(|c| c.id).max().unwrap();
    let spacer = |s: &mut Session| {
        let r = run(s, "assembly.bom", json!({}));
        let row = r["rows"].as_array().unwrap().iter().find(|r| r["part_number"] == "SP-1").cloned().unwrap();
        assert_eq!(row["components"].as_array().map(Vec::len), Some(2), "{row}");
        (row["material"].as_str().unwrap().to_string(), row.get("static").cloned())
    };
    run(&mut s, "component.metadata.set", json!({"component": copy, "material": "Nylon"}));
    assert_eq!(spacer(&mut s), ("Nylon".into(), Some(json!(["material"]))), "the copy's, the only one");
    run(&mut s, "component.metadata.set", json!({"component": "Spacer", "material": "PTFE"}));
    assert_eq!(spacer(&mut s), ("PTFE".into(), Some(json!(["material"]))), "the first definition's");
}

/// The bill of materials and the physical properties weigh a body from one measurement, kept with
/// the evaluated model: the same grams to the bit, and asking again measures nothing new.
#[test]
fn the_bill_of_materials_and_the_physical_properties_weigh_one_measurement() {
    let mut s = frame();
    let bom = run(&mut s, "assembly.bom", json!({"mass": true}));
    let block = bom["rows"][0]["mass_g"].as_f64().unwrap();
    let properties = run(&mut s, "component.properties", json!({"component": "Block"}))["total"]["mass_g"].as_f64().unwrap();
    assert_eq!(block.to_bits(), properties.to_bits(), "{block} g listed, {properties} g measured");
    // A pin placed far from the origin, where measuring the placed body again would move the
    // last bits: its placement weighs what its row does.
    run(&mut s, "component.create", json!({"name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"diameter": 7, "height": 31, "body_name": "Pin"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let far = run(&mut s, "occurrence.copy", json!({"component": "Pin", "parent": 0, "translate": [1000, 700, 300]}))["occurrence"].clone();
    let bom = run(&mut s, "assembly.bom", json!({"mass": true}));
    let pin = bom["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Pin").and_then(|r| r["mass_g"].as_f64()).unwrap();
    let placed = run(&mut s, "occurrence.properties", json!({"occurrence": far}))["total"]["mass_g"].as_f64().unwrap();
    assert_eq!(pin.to_bits(), placed.to_bits(), "{pin} g listed, {placed} g measured where it is placed");
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.name == "Block").unwrap();
    assert_eq!(body.volume().map(f64::to_bits), body.clone().volume().map(f64::to_bits), "a clone shares the measurement");
}

/// A perforated sheet's holes are not in its body: the bill of materials takes them off what it
/// weighs, as the physical properties and Measure take them off.
#[test]
fn a_perforated_sheet_weighs_without_its_holes() {
    let mut s = Session::default();
    run(&mut s, "sheet.manage_rules", json!({"name": "Panel 0.8", "thickness": "0.8", "active": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Blank"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Blank", "body_name": "Panel"}));
    run(&mut s, "sheet.perforate", json!({"diameter": "2", "pitch": "10", "margin": "1", "pattern": "square"}));
    run(&mut s, "material.assign", json!({"bodies": ["Panel"], "material": "Steel"}));
    // A 20 x 10 x 0.8 blank with two holes of diameter 2 through it.
    let grams = (160.0 - 2.0 * std::f64::consts::PI * 0.8) * s.doc.density("Panel") / 1000.0;
    let properties = run(&mut s, "component.properties", json!({"component": "root"}))["total"]["mass_g"].as_f64().unwrap();
    let bom = run(&mut s, "assembly.bom", json!({"mass": true}));
    let (row, total) = (bom["rows"][0]["mass_g"].as_f64().unwrap(), bom["total_mass_g"].as_f64().unwrap());
    for (what, weighed) in [("component.properties", properties), ("the row", row), ("the total", total)] {
        assert!((weighed - grams).abs() < 1e-9 * grams, "{what}: {weighed} g, not {grams} g: {bom}");
    }
}

/// One pin modelled two ways, as a cylinder and as a revolved rectangle: one part with one mass.
/// The kernel measures a body on its exact surfaces (`smlib::measure`), so both have the mass of the
/// cylinder they are, but for the last digits: their circles run over other parameters (0 to 1, and
/// 0 to 22), and the sums over them round differently. A pin 0.1% wider is another part.
#[test]
fn equal_parts_modelled_apart_have_one_mass() {
    let mut s = Session::default();
    let pin = |s: &mut Session, name: &str, revolved: bool, diameter: f64| {
        run(s, "component.create", json!({"name": name}));
        if revolved {
            let profile = format!("{name} profile");
            run(s, "sketch.create", json!({"plane": "XZ", "name": profile}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [diameter / 2.0, 31]}));
            run(s, "sketch.finish", json!({}));
            run(s, "solid.revolve", json!({"sketch": profile, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "body_name": name}));
        } else {
            run(s, "solid.cylinder", json!({"diameter": diameter, "height": 31, "body_name": name}));
        }
        run(s, "component.activate", json!({"component": 0}));
        run(s, "component.metadata.set", json!({"component": name, "part_number": "PIN"}));
        run(s, "component.properties", json!({"component": name}))["total"]["mass_g"].as_f64().unwrap()
    };
    let (cylinder, revolved) = (pin(&mut s, "Pin A", false, 7.0), pin(&mut s, "Pin B", true, 7.0));
    let want = std::f64::consts::PI * 3.5 * 3.5 * 31.0 * s.doc.density("Pin A") / 1000.0;
    for (what, grams) in [("as a cylinder", cylinder), ("revolved", revolved)] {
        assert!((grams - want).abs() <= 1e-12 * want, "{grams} g {what}, not {want}");
    }
    assert!((cylinder - revolved).abs() <= 1e-14 * want, "{cylinder} g as a cylinder, {revolved} g revolved");
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(r["rows"].as_array().map(Vec::len), Some(1), "{r}");
    assert!(r["rows"][0]["mass_g"].as_f64().is_some(), "one mass for both: {r}");
    // 0.2% heavier under the same part number: the row's definitions differ.
    pin(&mut s, "Pin C", false, 7.007);
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert!(r["rows"][0]["mass_g"].is_null(), "{r}");
}

#[test]
fn one_part_number_has_one_mass_only_when_its_definitions_agree() {
    let mut s = frame();
    run(&mut s, "component.metadata.set", json!({"component": "Block", "part_number": "BL-1"}));
    // An independent copy keeps the part properties and the material: the same part, the same mass.
    run(&mut s, "component.paste_new", json!({"component": "Block", "translate": [0, 200, 0]}));
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    let block = &r["rows"][0];
    assert_eq!((block["components"].as_array().map(Vec::len), grams(block)), (Some(2), Some(392.5)), "{r}");
    // The spacer given the same number weighs differently: no one mass for the row.
    run(&mut s, "component.metadata.set", json!({"component": "Spacer", "part_number": "BL-1"}));
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    let block = &r["rows"][0];
    assert_eq!((block["components"].as_array().map(Vec::len), grams(block)), (Some(3), None), "{r}");
    assert_eq!(block["material"], "Steel; Default");
}

/// A row that stands for an assembly names a material only when everything it stands for shares it
/// (Cameron, 2026-10-23), whatever kind of row it is; a part lists its own bodies' materials.
#[test]
fn an_assembly_row_names_the_one_material_all_it_stands_for_shares() {
    let mut s = frame();
    let material = |s: &mut Session, p: Value, definition: &str| -> String {
        let r = run(s, "assembly.bom", p);
        let row = r["rows"].as_array().unwrap().iter().find(|r| r["definition"] == definition).cloned();
        row.and_then(|r| r["material"].as_str().map(str::to_string)).unwrap_or_else(|| panic!("no {definition} row: {r}"))
    };
    let (flat, top, folded) = (json!({}), json!({"levels": "top"}), json!({"group_children": true}));
    // Steel blocks and a bracket of aluminium and steel; the bracket, a part, lists both.
    assert_eq!(material(&mut s, top.clone(), "Frame"), "");
    assert_eq!(material(&mut s, flat.clone(), "Bracket"), "Aluminum; Steel");
    // Kept for reference, the brackets aren't part of it: the frame is its steel blocks.
    set_type(&mut s, "Bracket", "reference");
    assert_eq!(material(&mut s, top.clone(), "Frame"), "Steel");
    // Bought as one: the same rule.
    set_type(&mut s, "Bracket", "normal");
    set_type(&mut s, "Frame", "purchased");
    assert_eq!(material(&mut s, flat.clone(), "Frame"), "");
    // Made as one, in parts only: its purchased brackets are listed beside it, each with its own.
    set_type(&mut s, "Frame", "inseparable");
    set_type(&mut s, "Bracket", "purchased");
    assert_eq!(material(&mut s, flat.clone(), "Frame"), "Steel");
    assert_eq!(material(&mut s, flat.clone(), "Bracket"), "Aluminum; Steel", "a bought part with nothing inside lists its own");
    assert_eq!(material(&mut s, top.clone(), "Frame"), "", "at the top level it stands for its brackets too");
    // Folded with a part number: the same rule, and its children list their own.
    set_type(&mut s, "Frame", "normal");
    set_type(&mut s, "Bracket", "normal");
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "part_number": "FR-1"}));
    assert_eq!(material(&mut s, folded.clone(), "Frame"), "");
    // A physical material given to the whole frame is every body's in it, so the row shows it.
    run(&mut s, "material.assign", json!({"bodies": ["Block", "Plate", "Cube"], "material": "Aluminum"}));
    for p in [top, folded] {
        assert_eq!(material(&mut s, p.clone(), "Frame"), "Aluminum", "{p}");
    }
}

/// A row names the material its mass is worked out with, as the library or the design spells it:
/// a damaged file's material that doesn't exist, or whose density can't be used, weighs and reads
/// as the default, and a hand-edited spelling reads as the material's own.
#[test]
fn a_row_names_the_material_its_mass_is_worked_out_with() {
    let mut s = frame();
    let row = |s: &mut Session, definition: &str| {
        let r = run(s, "assembly.bom", json!({"mass": true}));
        weights(&r).into_iter().find(|(d, ..)| d == definition)
    };
    // The spacer, a cube of 10 (1000 mm³), in a design's own material.
    run(&mut s, "material.create", json!({"name": "Walnut", "density_g_cm3": 0.65}));
    run(&mut s, "material.assign", json!({"bodies": ["Spacer"], "material": "Walnut"}));
    assert_eq!(row(&mut s, "Spacer"), Some(weight("Spacer", "Walnut", Some(0.65))));
    s.doc_mut().materials.insert("Spacer".into(), "Unobtainium".into());
    assert_eq!(row(&mut s, "Spacer"), Some(weight("Spacer", "Default", Some(1.29))), "a material the design doesn't have");
    s.doc_mut().user_materials.push(solidcraft_doc::UserMaterial {
        name: "Broken".into(),
        origin: None,
        density: -3.0,
        appearance: None,
        physical_card: None,
    });
    s.doc_mut().materials.insert("Spacer".into(), "Broken".into());
    assert_eq!(row(&mut s, "Spacer"), Some(weight("Spacer", "Default", Some(1.29))), "a design material with an unusable density");
    // The bracket's plate stored as "steel" beside its cube in "Steel": one material, and both
    // weigh as steel (2,400 + 1,000 mm³ at 7.85 g/cm³).
    s.doc_mut().materials.insert("Plate".into(), "steel".into());
    assert_eq!(row(&mut s, "Bracket"), Some(weight("Bracket", "Steel", Some(26.69))));
}

/// A mesh's measured volume is signed: an open one facing the origin measures less than nothing,
/// and that is unknown, never a negative mass. A flat one through the origin measures exactly
/// nothing, and weighs 0 g.
#[test]
fn a_body_that_measures_inside_out_has_no_mass() {
    let dir = scratch("inside-out");
    // A 10 mm square at z = 10 facing down (the cone to the origin: -333.3 mm³), and one at z = 0.
    let square = |z: i32, corners: [[i32; 2]; 4]| {
        let facet = |t: [usize; 3]| {
            let v: String = t.iter().map(|&i| format!("vertex {} {} {z}\n", corners[i][0], corners[i][1])).collect();
            format!("facet normal 0 0 0\nouter loop\n{v}endloop\nendfacet\n")
        };
        format!("solid square\n{}{}endsolid square\n", facet([0, 1, 2]), facet([0, 2, 3]))
    };
    let mut s = Session::default();
    for (name, z, corners) in [("Facing down", 10, [[0, 0], [0, 10], [10, 10], [10, 0]]), ("Flat", 0, [[0, 0], [10, 0], [10, 10], [0, 10]])] {
        let path = dir.join(format!("{name}.stl"));
        std::fs::write(&path, square(z, corners)).unwrap();
        run(&mut s, "file.insert_mesh", json!({"path": path}));
    }
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    assert_eq!(weights(&r), [weight("Facing down", "Default", None), weight("Flat", "Default", Some(0.0))], "{r}");
    // The flat one beside a definition with nothing to weigh, under one part number: weighing
    // nothing and having nothing to weigh aren't one mass.
    run(&mut s, "component.create", json!({"name": "Empty", "activate": false}));
    for c in ["Flat", "Empty"] {
        run(&mut s, "component.metadata.set", json!({"component": c, "part_number": "FL-1"}));
    }
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    let row = r["rows"].as_array().unwrap().iter().find(|r| r["part_number"] == "FL-1").cloned().unwrap();
    assert_eq!((row["components"].as_array().map(Vec::len), &row["mass_g"]), (Some(2), &Value::Null), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An open mesh encloses nothing: its facets add up to a figure that changes with where it lies
/// (here 667, -2,667 and 4,000 mm³), so it has no mass anywhere, as Measure and the mass
/// properties say. The closed one beside it still weighs its 1,000 mm³.
#[test]
fn an_open_mesh_has_no_mass_wherever_it_lies() {
    let dir = scratch("open-mesh");
    // A 10 mm cube from (o, o, o), its facets wound outward; the last two are its top.
    let cube = |name: &str, o: f64, facets: usize| {
        let c = [[0., 0., 0.], [10., 0., 0.], [10., 10., 0.], [0., 10., 0.], [0., 0., 10.], [10., 0., 10.], [10., 10., 10.], [0., 10., 10.]];
        let t: [[usize; 3]; 12] =
            [[0, 2, 1], [0, 3, 2], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7], [4, 5, 6], [4, 6, 7]];
        let body: String = t
            .iter()
            .take(facets)
            .map(|t| {
                let v: String = t.iter().map(|&i| format!("vertex {} {} {}\n", c[i][0] + o, c[i][1] + o, c[i][2] + o)).collect();
                format!("facet normal 0 0 0\nouter loop\n{v}endloop\nendfacet\n")
            })
            .collect();
        let path = dir.join(format!("{name}.stl"));
        std::fs::write(&path, format!("solid cube\n{body}endsolid cube\n")).unwrap();
        path
    };
    for o in [0.0, 100.0, -100.0] {
        let mut s = Session::default();
        run(&mut s, "file.insert_mesh", json!({"path": cube("Open", o, 10)}));
        run(&mut s, "file.insert_mesh", json!({"path": cube("Closed", o, 12)}));
        let r = run(&mut s, "assembly.bom", json!({"mass": true}));
        assert_eq!(weights(&r), [weight("Closed", "Default", Some(1.29)), weight("Open", "Default", None)], "at {o}: {r}");
        assert_eq!(r["total_mass_g"], Value::Null, "at {o}: {r}");
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["total"]["open_bodies_skipped"], 1, "at {o}: {m}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A full turn of Surface Revolve is a closed surface body, no solid until it is stitched: it
/// adds no mass, as Measure and the mass properties say. Stitched, it weighs its 21,991 mm³.
#[test]
fn a_closed_surface_body_weighs_nothing_until_stitched() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Ring"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, 0], "p1": [40, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.revolve", json!({"sketch": "Ring", "axis": "y", "body_name": "Skin"}));
    assert!(s.model.state().body("Skin").is_some_and(|b| b.is_closed_sheet()));
    let total = |s: &mut Session| run(s, "assembly.bom", json!({"mass": true}))["total_mass_g"].as_f64().unwrap();
    // The block alone: 1,000 mm³ at 1.29 g/cm³.
    let surface = total(&mut s);
    assert!((surface - 1.29).abs() < 1e-6, "{surface}");
    let p = run(&mut s, "component.properties", json!({}));
    assert!((p["total"]["mass_g"].as_f64().unwrap() - surface).abs() < 1e-6, "{p}");
    run(&mut s, "surface.stitch", json!({"bodies": ["Skin"]}));
    let stitched = total(&mut s);
    // And the ring: pi (40² - 30²) 10 mm³.
    assert!((stitched - 29.658581).abs() < 1e-3, "{stitched}");
}

/// The bill of materials `request` lists for the design `s` holds, as typed rows.
fn list(s: &Session, request: Request) -> Bom {
    let state = s.model.state();
    bom::list(&mut Tree::new(&s.doc, &state), &request).unwrap()
}

/// Three levels (A holds B, B holds C and a purchased gearbox with a gear inside): all levels
/// lists rows two and three deep, and the gearbox's gear when purchased contents are shown.
fn three_levels() -> Session {
    let mut s = Session::default();
    subassembly(&mut s, "A", "A-1", "");
    subassembly(&mut s, "B", "B-1", "A");
    part(&mut s, "C", "C-1", "B");
    place(&mut s, "C", "B", 1);
    subassembly(&mut s, "Gearbox", "GB-1", "B");
    part(&mut s, "Gear", "G-1", "Gearbox");
    set_type(&mut s, "Gearbox", "purchased");
    place(&mut s, "B", "A", 1);
    s
}

/// `assembly.bom`'s JSON presents the typed rows: every field of every row and child, for every
/// option, at every depth all levels lists (its rows one after another).
#[test]
fn assembly_bom_presents_the_typed_rows() {
    let base = Request::default();
    let all = Request { view: View::AllLevels, ..base };
    let options = [
        (json!({}), base),
        (json!({"levels": "top"}), Request { view: View::FirstLevel, ..base }),
        (json!({"group_children": true}), Request { fold: true, ..base }),
        (json!({"levels": "top", "group_children": true}), Request { view: View::FirstLevel, fold: true, ..base }),
        (json!({"group_by": ["definition"], "group_children": true}), Request { group: Group::Definition, fold: true, ..base }),
        (json!({"mass": true}), Request { mass: true, ..base }),
        (json!({"levels": "top", "mass": true}), Request { view: View::FirstLevel, mass: true, ..base }),
        (json!({"group_children": true, "mass": true}), Request { fold: true, mass: true, ..base }),
        (json!({"levels": "all"}), all),
        (json!({"levels": "all", "mass": true}), Request { mass: true, ..all }),
        (json!({"levels": "all", "show_purchased_contents": true}), Request { purchased_contents: true, ..all }),
        (json!({"levels": "all", "show_purchased_contents": true, "mass": true}), Request { purchased_contents: true, mass: true, ..all }),
        (json!({"levels": "all", "group_by": ["definition"]}), Request { group: Group::Definition, ..all }),
        (json!({"levels": "all", "show_suppressed_parts": true}), Request { suppressed_parts: true, ..all }),
    ];
    let mut numbered_frame = frame();
    run(&mut numbered_frame, "component.metadata.set", json!({"component": "Frame", "part_number": "FR-1"}));
    let mut typed_in = three_levels();
    for c in ["B", "Gear"] {
        run(&mut typed_in, "component.metadata.set", json!({"component": c, "material": "Typed in"}));
    }
    let mut deepest = 0;
    for (name, mut s) in [
        ("assembly", assembly()),
        ("bolts", bolts()),
        ("machine", machine()),
        ("frame", numbered_frame),
        ("three levels", three_levels()),
        ("static materials", typed_in),
    ] {
        for (params, request) in &options {
            let shown = run(&mut s, "assembly.bom", params.clone());
            let listed = list(&s, *request);
            assert_eq!(shown["total_occurrences"], listed.total.occurrences, "{name} {params}");
            match listed.total.mass {
                Mass::NotAsked => assert!(shown.get("total_mass_g").is_none(), "{name} {params}"),
                Mass::Grams(grams) => assert_eq!(shown["total_mass_g"], json!(grams), "{name} {params}"),
                Mass::Unknown(_) => assert!(shown["total_mass_g"].is_null(), "{name} {params}"),
            }
            let lines: Vec<&Value> = shown["rows"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|r| std::iter::once(r).chain(r["children"].as_array().into_iter().flatten()))
                .collect();
            let deep = listed.rows_deep();
            assert_eq!(lines.len(), deep.len(), "{name} {params}");
            for (line, (item, row)) in lines.into_iter().zip(deep) {
                deepest = deepest.max(item.len());
                let top = item.len() == 1;
                assert_eq!(line["item"], if top { json!(row.item) } else { json!(bom::item_text(&item)) }, "{name} {params}");
                let fields = [
                    &line["part_number"],
                    &line["description"],
                    &line["revision"],
                    &line["bom_type"],
                    &line["count"],
                    &line["definition"],
                    &line["material"],
                ];
                let want = [
                    json!(row.part_number),
                    json!(row.description),
                    json!(row.revision),
                    json!(row.bom_type.as_str()),
                    json!(row.count),
                    json!(row.names.join("; ")),
                    json!(row.materials.join("; ")),
                ];
                assert_eq!(fields, want.each_ref(), "{name} {params}");
                let statics: Vec<&str> = row.statics.iter().map(|s| s.key()).collect();
                assert_eq!(line.get("static"), (!statics.is_empty()).then(|| json!(statics)).as_ref(), "{name} {params}");
                if top {
                    assert_eq!((&line["components"], &line["properties"]), (&json!(row.components), &json!(row.properties)), "{name} {params}");
                } else {
                    assert_eq!(line["each"], row.each, "{name} {params}");
                }
                match row.mass {
                    Mass::NotAsked => assert!(line.get("mass_g").is_none(), "{name} {params}"),
                    Mass::Grams(grams) => assert_eq!(line["mass_g"], json!(grams), "{name} {params}"),
                    Mass::Unknown(_) => assert!(line["mass_g"].is_null(), "{name} {params}"),
                }
            }
        }
    }
    assert!(deepest >= 4, "rows as deep as 1.1.1.1 compared: {deepest}");
}

/// A row's mass is known, or says why not; it is weighed only when asked.
#[test]
fn a_rows_mass_says_why_it_is_unknown() {
    let s = frame();
    let flat = list(&s, Request { mass: true, ..Request::default() });
    let masses: Vec<(&str, Option<f64>)> = flat
        .rows
        .iter()
        .map(|r| {
            let grams = match r.mass {
                Mass::Grams(g) => Some((g * 1e6).round() / 1e6),
                Mass::NotAsked | Mass::Unknown(_) => None,
            };
            (r.names[0].as_str(), grams)
        })
        .collect();
    assert_eq!(masses, [("Block", Some(392.5)), ("Bracket", Some(14.33)), ("Grease", None), ("Spacer", Some(1.29))]);
    assert_eq!(flat.rows[2].mass, Mass::Unknown(Unknown::NothingToWeigh), "the grease has no bodies");
    let plain = list(&s, Request::default());
    assert!(plain.rows.iter().all(|r| r.mass == Mass::NotAsked) && plain.total.mass == Mass::NotAsked);
    // At the top level the bolts with and without a washer and nut share a row, and weigh differently.
    let top = list(&bolts(), Request { view: View::FirstLevel, mass: true, ..Request::default() });
    assert_eq!(top.rows[0].mass, Mass::Unknown(Unknown::Differs));
}

/// The assembly's mass is weighed from the design, never added up from rows: a row whose
/// definitions weigh differently has none, and the assembly still has one. When every row is
/// known, the rows of every list add up to it.
#[test]
fn the_total_is_weighed_from_the_assembly_not_added_up_from_rows() {
    let properties = |s: &mut Session| run(s, "component.properties", json!({"component": "root"}))["total"]["mass_g"].as_f64().unwrap();
    let close = |a: f64, b: f64| (a - b).abs() <= 1e-6 * b.abs();
    let mut s = bolts();
    let top = list(&s, Request { view: View::FirstLevel, mass: true, ..Request::default() });
    let Mass::Grams(total) = top.total.mass else { panic!("{:?}", top.total) };
    assert!(close(total, properties(&mut s)), "{total} g");
    let mut s = frame();
    run(&mut s, "component.metadata.set", json!({"component": "Frame", "part_number": "FR-1"}));
    for reference in [false, true] {
        if reference {
            set_occurrence(&mut s, "Block:2", json!("reference"));
        }
        let assembly = properties(&mut s);
        for view in View::ALL {
            for fold in [false, true] {
                let b = list(&s, Request { view, fold, mass: true, ..Request::default() });
                let Mass::Grams(total) = b.total.mass else { panic!("{:?}", b.total) };
                let listed: f64 = b.rows.iter().map(|r| if let Mass::Grams(g) = r.mass { r.count as f64 * g } else { 0.0 }).sum();
                assert!(
                    close(total, assembly) && close(listed, assembly),
                    "{view:?} {fold} {reference}: {listed} g listed, {total} g, {assembly} g in all"
                );
            }
        }
    }
}

/// A compact assembly that places one block 2^64 times (a level placed once, each level below it
/// placed twice in the one above, 64 deep): one of its rows holds more bodies than a count does.
/// Weighing it must never overflow; parts only, which walks every placement, refuses it.
#[test]
fn a_compact_assembly_of_more_bodies_than_a_count_holds_is_weighed() {
    let mut s = Session::default();
    let block = run(&mut s, "component.create", json!({"name": "Block"}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let doc = s.doc_mut();
    let mut parent = doc.add_component(Some("Level 1"), 0).unwrap();
    for level in 2..=64 {
        let below = doc.add_component(Some(format!("Level {level}").as_str()), parent).unwrap();
        doc.add_occurrence(below, parent, solidcraft_doc::IDENTITY).unwrap();
        parent = below;
    }
    for _ in 0..2 {
        doc.add_occurrence(block, parent, solidcraft_doc::IDENTITY).unwrap();
    }
    doc.occurrences.retain(|o| !(o.component == block && o.parent == 0));
    let top = run(&mut s, "assembly.bom", json!({"levels": "top", "mass": true}));
    assert!(top["rows"][0]["mass_g"].as_f64().is_some_and(f64::is_finite), "{top}");
    assert!(s.execute("assembly.bom", &json!({})).is_err(), "more placements than a list walks");
}

/// A part with a body, its part number `pn`, placed once in `parent` (0 for the design).
fn part(s: &mut Session, name: &str, pn: &str, parent: &str) {
    let mut p = json!({"name": name});
    if !parent.is_empty() {
        p["parent"] = json!(parent);
    }
    run(s, "component.create", p);
    run(s, "solid.cylinder", json!({"diameter": 6, "height": 20}));
    run(s, "component.activate", json!({"component": 0}));
    run(s, "component.metadata.set", json!({"component": name, "part_number": pn}));
}

/// An assembly placed once in `parent`, its part number `pn`, empty until something is placed in it.
fn subassembly(s: &mut Session, name: &str, pn: &str, parent: &str) {
    let mut p = json!({"name": name, "activate": false});
    if !parent.is_empty() {
        p["parent"] = json!(parent);
    }
    run(s, "component.create", p);
    run(s, "component.metadata.set", json!({"component": name, "part_number": pn}));
}

/// `n` more placements of `component` in `parent`.
fn place(s: &mut Session, component: &str, parent: &str, n: usize) {
    let parent = if parent.is_empty() { json!(0) } else { json!(parent) };
    for i in 0..n {
        run(s, "occurrence.copy", json!({"component": component, "parent": parent, "translate": [10 * (i + 1), 0, 0]}));
    }
}

/// Every row, children included, as (item, part number, bill of materials type, each, count).
fn deep(r: &Value) -> Vec<(String, String, String, u64, u64)> {
    fn walk(rows: &Value, out: &mut Vec<(String, String, String, u64, u64)>) {
        for r in rows.as_array().into_iter().flatten() {
            let item = r["item"].as_str().map_or_else(|| r["item"].to_string(), str::to_string);
            let each = r["each"].as_u64().unwrap_or(r["count"].as_u64().unwrap());
            out.push((item, r["part_number"].as_str().unwrap().into(), r["bom_type"].as_str().unwrap().into(), each, r["count"].as_u64().unwrap()));
            walk(&r["children"], out);
        }
    }
    let mut out = Vec::new();
    walk(&r["rows"], &mut out);
    out
}

fn deep_row(item: &str, pn: &str, bom_type: &str, each: u64, count: u64) -> (String, String, String, u64, u64) {
    (item.into(), pn.into(), bom_type.into(), each, count)
}

/// Four bolts and a two-bolt subassembly placed twice (the study's case, 0xlillith on #3874): parts
/// only counts 8 bolts; all levels lists the subassembly twice with its bolts under it, 2 in each
/// and 4 in all, beside the 4 bolts of the top.
fn bolts_and_subassemblies() -> Session {
    let mut s = Session::default();
    part(&mut s, "Bolt", "BOLT", "");
    place(&mut s, "Bolt", "", 3);
    subassembly(&mut s, "Sub", "SUB", "");
    place(&mut s, "Bolt", "Sub", 2);
    place(&mut s, "Sub", "", 1);
    s
}

#[test]
fn all_levels_lists_each_subassembly_with_its_own_rows_under_it() {
    let mut s = bolts_and_subassemblies();
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({}))), [row("BOLT", "normal", 8)]);
    let all = run(&mut s, "assembly.bom", json!({"levels": "all"}));
    assert_eq!(deep(&all), [deep_row("1", "BOLT", "normal", 4, 4), deep_row("2", "SUB", "normal", 2, 2), deep_row("2.1", "BOLT", "normal", 2, 4)]);
    assert_eq!(all["total_occurrences"], 10, "4 + 2 + 4 placements");
    assert_eq!(all["levels"], "all");
    // Folding changes nothing here: every row of all levels holds what it holds.
    let folded = run(&mut s, "assembly.bom", json!({"levels": "all", "group_children": true}));
    assert_eq!(deep(&folded), deep(&all));
}

/// Three levels: items 1, 1.1, 1.1.1, the counts multiplied through (2 x 3 x 2), and the CSV in
/// that order.
#[test]
fn all_levels_numbers_and_counts_three_levels_deep() {
    let mut s = Session::default();
    subassembly(&mut s, "A", "A-1", "");
    subassembly(&mut s, "B", "B-1", "A");
    part(&mut s, "C", "C-1", "B");
    place(&mut s, "C", "B", 1);
    place(&mut s, "B", "A", 2);
    place(&mut s, "A", "", 1);
    let all = run(&mut s, "assembly.bom", json!({"levels": "all"}));
    assert_eq!(deep(&all), [deep_row("1", "A-1", "normal", 2, 2), deep_row("1.1", "B-1", "normal", 3, 6), deep_row("1.1.1", "C-1", "normal", 2, 12)]);
    assert_eq!(all["total_occurrences"], 20);
    let dir = std::env::temp_dir().join(format!("solidcraft-bom-all-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("all.csv");
    run(&mut s, "assembly.bom", json!({"levels": "all", "path": path.to_str().unwrap()}));
    let csv = std::fs::read_to_string(&path).unwrap();
    let items: Vec<&str> = csv.lines().skip(1).map(|l| l.split(',').next().unwrap()).collect();
    assert_eq!(items, ["\"1\"", "\"1.1\"", "\"1.1.1\""]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Each type in all levels: a phantom's contents join the level it sits in, merged with the same
/// part there; a purchased part is a row with nothing under it unless its contents are asked for;
/// an inseparable part is a row with nothing under it; a reference is in no row, nor anything in it.
#[test]
fn all_levels_follows_each_bill_of_materials_type() {
    let mut s = bolts_and_subassemblies();
    subassembly(&mut s, "Group", "", "Sub");
    place(&mut s, "Bolt", "Group", 1);
    set_type(&mut s, "Group", "phantom");
    let all = |s: &mut Session, p: Value| deep(&run(s, "assembly.bom", p));
    assert_eq!(
        all(&mut s, json!({"levels": "all"})),
        [deep_row("1", "BOLT", "normal", 4, 4), deep_row("2", "SUB", "normal", 2, 2), deep_row("2.1", "BOLT", "normal", 3, 6)],
        "the phantom's bolt joins the subassembly's two"
    );
    set_type(&mut s, "Sub", "purchased");
    assert_eq!(all(&mut s, json!({"levels": "all"})), [deep_row("1", "BOLT", "normal", 4, 4), deep_row("2", "SUB", "purchased", 2, 2)]);
    let opened = run(&mut s, "assembly.bom", json!({"levels": "all", "show_purchased_contents": true}));
    assert_eq!(
        deep(&opened),
        [deep_row("1", "BOLT", "normal", 4, 4), deep_row("2", "SUB", "purchased", 2, 2), deep_row("2.1", "BOLT", "normal", 3, 6)]
    );
    assert_eq!(opened["total_occurrences"], 12);
    assert_eq!(
        all(&mut s, json!({"levels": "top", "show_purchased_contents": true})),
        [deep_row("1", "BOLT", "normal", 4, 4), deep_row("2", "SUB", "purchased", 2, 2)]
    );
    set_type(&mut s, "Sub", "inseparable");
    assert_eq!(
        all(&mut s, json!({"levels": "all", "show_purchased_contents": true})),
        [deep_row("1", "BOLT", "normal", 4, 4), deep_row("2", "SUB", "inseparable", 2, 2)]
    );
    set_type(&mut s, "Sub", "reference");
    assert_eq!(all(&mut s, json!({"levels": "all"})), [deep_row("1", "BOLT", "normal", 4, 4)]);
}

/// Two subassemblies with one part number and different contents are two rows, each with its own
/// (one part number's rows by name: Three before Two).
#[test]
fn all_levels_keeps_subassemblies_with_different_contents_apart() {
    let mut s = Session::default();
    part(&mut s, "Bolt", "BOLT", "");
    subassembly(&mut s, "Two", "SUB", "");
    place(&mut s, "Bolt", "Two", 2);
    subassembly(&mut s, "Three", "SUB", "");
    place(&mut s, "Bolt", "Three", 3);
    let all = deep(&run(&mut s, "assembly.bom", json!({"levels": "all"})));
    assert_eq!(
        all,
        [
            deep_row("1", "BOLT", "normal", 1, 1),
            deep_row("2", "SUB", "normal", 1, 1),
            deep_row("2.1", "BOLT", "normal", 3, 3),
            deep_row("3", "SUB", "normal", 1, 1),
            deep_row("3.1", "BOLT", "normal", 2, 2),
        ]
    );
}

/// What all levels refuses: a word it doesn't know, a flag that isn't one, and an assembly larger
/// than the walk's budget (17 definitions placed twice each: over 100,000 placements).
#[test]
fn all_levels_refuses_what_it_cant_list() {
    let mut s = bolts_and_subassemblies();
    for (p, says) in
        [(json!({"levels": "deep"}), "`levels` is flat or top or all"), (json!({"levels": "all", "show_purchased_contents": "yes"}), "true or false")]
    {
        let e = s.execute("assembly.bom", &p).unwrap_err().to_string();
        assert!(e.contains(says), "{p}: {e}");
    }
    let mut s = Session::default();
    for _ in 0..17 {
        let parent = s.active_component;
        let component = s.doc_mut().add_component(None, parent).unwrap();
        s.doc_mut().add_occurrence(component, parent, solidcraft_doc::IDENTITY).unwrap();
        s.active_component = component;
    }
    s.active_component = 0;
    let e = s.execute("assembly.bom", &json!({"levels": "all"})).unwrap_err().to_string();
    assert!(e.contains("more than 100000 placements"), "{e}");
}

/// 64 levels in all levels: the rows come one after another, so a JSON reader takes the list back
/// (nested, it would be 129 containers deep, past serde_json's 128).
#[test]
fn all_levels_64_deep_reads_back_as_json() {
    let mut s = Session::default();
    let mut parent = 0;
    for _ in 0..64 {
        parent = s.doc_mut().add_component(None, parent).unwrap();
    }
    let r = run(&mut s, "assembly.bom", json!({"levels": "all"}));
    let rows = r["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 64);
    assert!(rows.iter().all(|row| row.get("children").is_none()));
    assert_eq!(rows.last().unwrap()["item"], vec!["1"; 64].join("."));
    let back: Value = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
    assert_eq!(back, r);
    let dir = scratch("deep");
    let path = dir.join("deep.json");
    run(&mut s, "assembly.bom", json!({"levels": "all", "path": path.to_str().unwrap()}));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(file["rows"].as_array().map(Vec::len), Some(64));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// All levels gathers the rows under a row as it gathers the top: by part number two definitions
/// of one part number under a subassembly are one row, by definition two.
#[test]
fn all_levels_gathers_every_level_as_the_first() {
    let mut s = Session::default();
    subassembly(&mut s, "Sub", "SUB", "");
    part(&mut s, "BoltA", "BOLT", "Sub");
    part(&mut s, "BoltB", "BOLT", "Sub");
    let by_number = deep(&run(&mut s, "assembly.bom", json!({"levels": "all"})));
    assert_eq!(by_number, [deep_row("1", "SUB", "normal", 1, 1), deep_row("1.1", "BOLT", "normal", 2, 2)]);
    let by_definition = deep(&run(&mut s, "assembly.bom", json!({"levels": "all", "group_by": ["definition"]})));
    assert_eq!(
        by_definition,
        [deep_row("1", "SUB", "normal", 1, 1), deep_row("1.1", "BOLT", "normal", 1, 1), deep_row("1.2", "BOLT", "normal", 1, 1)]
    );
}

/// Each row of a reply as `assembly.bom` gives it: item, part number, and its numbering flags.
fn numbers(r: &Value) -> Vec<(String, String, String)> {
    r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let flags: String =
                [("provisional", 'p'), ("locked", 'l'), ("duplicate", 'd')].iter().filter(|(k, _)| row[*k] == true).map(|(_, c)| *c).collect();
            (row["item"].to_string().trim_matches('"').to_string(), row["part_number"].as_str().unwrap().to_string(), flags)
        })
        .collect()
}

fn numbered_row(item: &str, part_number: &str, flags: &str) -> (String, String, String) {
    (item.into(), part_number.into(), flags.into())
}

#[test]
fn a_new_rows_item_number_is_saved_in_the_changes_undo_step() {
    let dir = scratch("numbers");
    let mut s = assembly();
    let unnumbered = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(unnumbered["numbered"], false);
    assert!(unnumbered["rows"].as_array().unwrap().iter().all(|r| r.get("provisional").is_none()), "a view never numbered reads as before");
    let undo = s.undo.len();
    let r = run(&mut s, "assembly.bom.renumber", json!({"start": 10, "step": 10}));
    assert_eq!((r["numbered"].as_bool(), numbers(&r)), (Some(true), vec![numbered_row("10", "PL-100", ""), numbered_row("20", "PN-040", "")]));
    assert_eq!(s.undo.len(), undo + 1, "one undo step");
    // A new part: its number is saved with it, in its own undo step.
    run(&mut s, "component.create", json!({"name": "Bracket", "activate": false}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "part_number": "BR-001"}));
    assert_eq!(s.undo.len(), undo + 3);
    let after = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(after["numbered"], true);
    assert_eq!(numbers(&after), [numbered_row("10", "PL-100", ""), numbered_row("20", "PN-040", ""), numbered_row("21", "BR-001", "")]);
    assert_eq!(s.doc.assembly.item_numbers[0].items.len(), 3);
    // Undone, the part and its number go together; redone, both come back.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((s.doc.assembly.item_numbers[0].items.len(), numbers(&run(&mut s, "assembly.bom", json!({}))).len()), (2, 2));
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(numbers(&run(&mut s, "assembly.bom", json!({}))), numbers(&after));
    // Saved and opened again, in both formats; the CSV lists by item number.
    for (file, format) in [("numbers.json", "json"), ("numbers.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        assert_eq!(numbers(&run(&mut back, "assembly.bom", json!({}))), numbers(&after), "{format}");
        assert_eq!(back.doc.assembly.item_numbers, s.doc.assembly.item_numbers, "{format}");
    }
    let csv = dir.join("numbers.csv");
    run(&mut s, "assembly.bom", json!({"path": csv}));
    let items: Vec<String> =
        std::fs::read_to_string(&csv).unwrap().lines().skip(1).map(|l| l.split(',').take(2).collect::<Vec<_>>().join(",")).collect();
    assert_eq!(items, ["\"10\",\"PL-100\"", "\"20\",\"PN-040\"", "\"21\",\"BR-001\""]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn item_set_marks_duplicates_and_locks_and_a_renumber_keeps_locks() {
    let mut s = assembly();
    run(&mut s, "component.create", json!({"name": "Bracket", "activate": false}));
    run(&mut s, "component.metadata.set", json!({"component": "Bracket", "part_number": "BR-001"}));
    let undo = s.undo.len();
    // The view isn't numbered yet: the others keep the numbers they show.
    let r = run(&mut s, "assembly.bom.item.set", json!({"row": "3", "item": 1, "locked": true}));
    assert_eq!(numbers(&r), [numbered_row("1", "BR-001", "d"), numbered_row("1", "PN-040", "ld"), numbered_row("2", "PL-100", "")]);
    assert_eq!(r["duplicates"], json!([1]));
    assert_eq!(s.undo.len(), undo + 1);
    let r = run(&mut s, "assembly.bom.renumber", json!({}));
    assert_eq!(numbers(&r), [numbered_row("1", "PN-040", "l"), numbered_row("2", "BR-001", ""), numbered_row("3", "PL-100", "")]);
    // A row under another, by its item as shown: the pin in the hinge.
    let r = run(&mut s, "assembly.bom.item.set", json!({"levels": "all", "row": "3.1", "locked": true}));
    let pin = r["rows"].as_array().unwrap().iter().find(|row| row["part_number"] == "PN-040").unwrap();
    assert_eq!((&pin["item"], &pin["locked"]), (&json!("3.1"), &json!(true)), "{r}");
    assert_eq!(r["duplicates"], json!([]));
    assert_eq!(s.doc.assembly.item_numbers.len(), 2, "each view numbered on its own");
}

#[test]
fn numbering_evaluates_nothing() {
    let mut s = bolts();
    s.evaluations = 0;
    run(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
    run(&mut s, "assembly.bom.item.set", json!({"levels": "top", "row": 1, "item": 5}));
    run(&mut s, "component.metadata.set", json!({"component": 1, "description": "Bolt"}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.evaluations, 0, "item numbers change no geometry");
    // A placement and a new part added to a numbered design are evaluated as in one never
    // numbered; the new part's row takes its number without another evaluation.
    let mut plain = bolts();
    plain.evaluations = 0;
    s.evaluations = 0;
    for session in [&mut s, &mut plain] {
        run(session, "occurrence.copy", json!({"component": 1, "translate": [0, 40, 0]}));
        run(session, "parts.insert", json!({"family": "hex_nut", "size": "M6", "point": [90, 0, 0], "direction": [0, 0, 1]}));
    }
    assert_eq!(s.evaluations, plain.evaluations);
    assert!(run(&mut s, "assembly.bom", json!({"levels": "top"}))["rows"].as_array().unwrap().iter().all(|r| r.get("provisional").is_none()));
}

#[test]
fn hostile_numbering_is_refused_without_a_change() {
    let mut s = assembly();
    let undo = s.undo.len();
    for p in [
        json!({"start": 0}),
        json!({"start": -1}),
        json!({"start": 1.5}),
        json!({"start": "1"}),
        json!({"start": 1_000_000}),
        json!({"step": 0}),
        json!({"start": 999_999, "step": 1}),
        json!({"order": "up"}),
        json!({"order": 1}),
        json!({"levels": "deep"}),
        json!({"component": "Nope"}),
    ] {
        assert!(s.execute("assembly.bom.renumber", &p).is_err(), "{p}");
    }
    for p in [
        json!({}),
        json!({"item": 1}),
        json!({"row": "1"}),
        json!({"row": "x", "item": 1}),
        json!({"row": "1..2", "item": 1}),
        json!({"row": "", "item": 1}),
        json!({"row": -1, "item": 1}),
        json!({"row": [1], "item": 1}),
        json!({"row": "9", "item": 1}),
        json!({"row": "1.1", "item": 1}),
        json!({"row": "1".repeat(2000), "item": 1}),
        json!({"row": "1", "item": 0}),
        json!({"row": "1", "item": "2"}),
        json!({"row": "1", "locked": "yes"}),
    ] {
        assert!(s.execute("assembly.bom.item.set", &p).is_err(), "{p}");
    }
    assert_eq!(s.undo.len(), undo);
    assert!(s.doc.assembly.item_numbers.is_empty());
}

/// The assembly with a cable: a virtual component of length `2 * span` (span 1 m), placed twice.
fn cabled() -> Session {
    let mut s = assembly();
    run(&mut s, "parameters.add", json!({"name": "span", "expression": "1", "unit": "m"}));
    let r = run(&mut s, "component.create", json!({"name": "Cable", "virtual": true, "bom_quantity": "2 * span"}));
    assert_eq!(s.active_component, 0, "a virtual component isn't activated");
    run(&mut s, "occurrence.copy", json!({"component": r["component"], "translate": [0, 0, 10]}));
    s
}

fn cable_row(r: &Value) -> Value {
    r["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Cable").cloned().unwrap()
}

#[test]
fn a_virtual_component_is_listed_with_its_quantity_and_weighs_nothing() {
    let mut s = cabled();
    for levels in ["flat", "top", "all"] {
        let cable = cable_row(&run(&mut s, "assembly.bom", json!({"levels": levels})));
        assert_eq!((&cable["count"], &cable["quantity"], &cable["quantity_unit"]), (&json!(2), &json!(4000.0), &json!("mm")), "{levels}");
    }
    let r = run(&mut s, "assembly.bom", json!({"mass": true}));
    let mut plain = assembly();
    let before = run(&mut plain, "assembly.bom", json!({"mass": true}));
    assert_eq!(cable_row(&r)["mass_g"], Value::Null, "nothing to weigh");
    assert_eq!(r["total_mass_g"], before["total_mass_g"], "the assembly's mass stays known");
    assert!(r["rows"].as_array().unwrap().iter().filter(|r| r["definition"] != "Cable").all(|r| r.get("quantity").is_none()), "{r}");
    let csv = scratch("quantity").join("bom.csv");
    run(&mut s, "assembly.bom", json!({"path": csv}));
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.lines().next().unwrap().contains(",\"quantity\","), "{text}");
    assert!(text.lines().any(|l| l.contains("\"Cable\"") && l.contains(",\"4000 mm\",")), "{text}");
    // A parameter edit changes the quantity; renaming it keeps it working.
    run(&mut s, "parameters.change", json!({"name": "span", "expression": "1.5"}));
    assert_eq!(cable_row(&run(&mut s, "assembly.bom", json!({})))["quantity"], 6000.0);
    run(&mut s, "parameters.rename", json!({"name": "span", "new_name": "reach"}));
    assert_eq!(cable_row(&run(&mut s, "assembly.bom", json!({})))["quantity"], 6000.0);
    assert!(s.execute("parameters.delete", &json!({"name": "reach"})).is_err(), "the quantity uses it");
    // Pieces beside a length can't be added.
    run(&mut s, "component.metadata.set", json!({"component": "Plate", "part_number": "C-1"}));
    run(&mut s, "component.metadata.set", json!({"component": "Cable", "part_number": "C-1"}));
    let rows = run(&mut s, "assembly.bom", json!({}));
    let row = rows["rows"].as_array().unwrap().iter().find(|r| r["part_number"] == "C-1").unwrap();
    assert_eq!((&row["quantity"], &row["quantity_unknown"]), (&Value::Null, &json!("mixed")));
}

#[test]
fn a_virtual_component_survives_save_open_and_undo() {
    let dir = scratch("virtual");
    let mut s = cabled();
    let cable = run(&mut s, "component.metadata", json!({"component": "Cable"}));
    assert_eq!((&cable["virtual"], &cable["bom_quantity"]), (&json!(true), &json!("2 * span")));
    for (file, format) in [("cable.json", "json"), ("cable.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path": path}));
        assert_eq!(cable_row(&run(&mut back, "assembly.bom", json!({}))), cable_row(&run(&mut s, "assembly.bom", json!({}))), "{format}");
        assert!(back.execute("component.activate", &json!({"component": "Cable"})).is_err(), "{format}");
    }
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.find_component("Cable").is_none(), "making it is one undo step");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_can_be_put_into_a_virtual_component() {
    let mut s = cabled();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, -30, 0], "body_name": "Loose"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S9"}));
    run(&mut s, "sketch.finish", json!({}));
    // Placed once, so moving bodies into it is refused for being virtual, not for its placements.
    run(&mut s, "component.create", json!({"name": "Tape", "virtual": true}));
    let design = s.doc.to_json();
    let undo = s.undo.len();
    for (id, p) in [
        ("component.activate", json!({"component": "Cable"})),
        ("component.create", json!({"name": "Inner", "parent": "Cable"})),
        ("component.create", json!({"name": "Glue", "virtual": true, "activate": true})),
        ("component.move_bodies", json!({"bodies": ["Loose"], "component": "Tape"})),
        ("component.move_sketches", json!({"sketches": ["S9"], "component": "Cable"})),
        ("component.metadata.set", json!({"component": "Plate", "virtual": true})),
        ("component.metadata.set", json!({"component": "Hinge", "virtual": true})),
    ] {
        let e = s.execute(id, &p).unwrap_err().to_string();
        assert!(e.contains("virtual"), "{id} {p}: {e}");
        assert_eq!(s.doc.to_json(), design, "{id} {p}");
    }
    assert_eq!(s.undo.len(), undo);
    // The active component can't be made virtual; an empty one can, and back.
    run(&mut s, "component.create", json!({"name": "Paint"}));
    assert!(s.execute("component.metadata.set", &json!({"component": "Paint", "virtual": true})).is_err());
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "component.metadata.set", json!({"component": "Paint", "virtual": true, "bom_quantity": "3"}));
    let rows = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(rows["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Paint").unwrap()["quantity"], 3.0);
    run(&mut s, "component.metadata.set", json!({"component": "Paint", "virtual": false}));
    run(&mut s, "component.activate", json!({"component": "Paint"}));
    // A virtual component a damaged file already filled stays as it is, and other changes go on.
    run(&mut s, "component.activate", json!({"component": 0}));
    let hinge = s.doc.find_component("Hinge").unwrap();
    s.doc_mut().components.iter_mut().find(|c| c.id == hinge).unwrap().metadata.0.insert("virtual".into(), json!(true));
    run(&mut s, "component.metadata.set", json!({"component": "Pin", "description": "Pin"}));
    assert!(s.execute("component.create", &json!({"name": "More", "parent": "Cable"})).is_err(), "a new one is still refused");
    // Such a file opens, and changes to it go on.
    let dir = scratch("damaged");
    let path = dir.join("damaged.json");
    run(&mut s, "file.save_as", json!({"path": path, "format": "json"}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path}));
    run(&mut back, "component.metadata.set", json!({"component": "Pin", "description": "Pin 2"}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_quantities_are_refused_without_a_change() {
    let mut s = cabled();
    let design = s.doc.to_json();
    let undo = s.undo.len();
    for p in [
        json!({"component": "Pin", "bom_quantity": 2.5}),
        json!({"component": "Pin", "bom_quantity": "90 deg"}),
        json!({"component": "Pin", "bom_quantity": "0"}),
        json!({"component": "Pin", "bom_quantity": "-1 m"}),
        json!({"component": "Pin", "bom_quantity": "1e300"}),
        json!({"component": "Pin", "bom_quantity": "nope"}),
        json!({"component": "Pin", "bom_quantity": "50 g"}),
        json!({"component": "Pin", "bom_quantity": "span * span"}),
        json!({"component": "Pin", "bom_quantity": "(".repeat(5000)}),
        json!({"component": "Pin", "virtual": "yes"}),
        json!({"component": "Pin", "virtual": 1}),
        json!({"component": "Pin", "values": {"virtual": [true]}}),
    ] {
        assert!(s.execute("component.metadata.set", &p).is_err(), "{p}");
    }
    for p in [json!({"bom_quantity": 5}), json!({"bom_quantity": "x"}), json!({"virtual": true, "bom_quantity": "0"})] {
        assert!(s.execute("component.create", &p).is_err(), "{p}");
    }
    assert_eq!(s.doc.to_json(), design);
    assert_eq!(s.undo.len(), undo);
}

/// Each row of a reply as `assembly.bom` gives it: item, definition, and its numbering flags.
fn items(r: &Value) -> Vec<(String, String, String)> {
    let named = |row: &Value| row["definition"].as_str().unwrap().to_string();
    numbers(r).into_iter().zip(r["rows"].as_array().unwrap()).map(|((item, _, flags), row)| (item, named(row), flags)).collect()
}

fn item_row(item: &str, definition: &str) -> (String, String, String) {
    (item.into(), definition.into(), String::new())
}

/// Parts and a virtual component added to a numbered view, with no row removed, number it 1 to n with no gap (#3874).
#[test]
fn rows_added_to_a_numbered_view_with_none_removed_leave_no_gap() {
    for (levels, first) in [("top", ["Plate", "Hinge"]), ("flat", ["Plate", "Pin"])] {
        let mut s = assembly();
        run(&mut s, "assembly.bom.renumber", json!({"levels": levels}));
        // Partway through, as @sshwarts did: a part, then a virtual component, then another part.
        part(&mut s, "Bracket", "BR-001", "");
        run(&mut s, "component.create", json!({"name": "Grease", "virtual": true}));
        part(&mut s, "Clip", "CL-001", "");
        let r = run(&mut s, "assembly.bom", json!({"levels": levels}));
        let want = [item_row("1", first[0]), item_row("2", first[1]), item_row("3", "Bracket"), item_row("4", "Grease"), item_row("5", "Clip")];
        assert_eq!(items(&r), want, "{levels}: {r}");
    }
}

/// A row removed from a numbered view leaves a gap a later row doesn't fill (1, 2, 4, 5), by design, until a renumber closes it.
#[test]
fn a_removed_row_leaves_a_gap_until_a_renumber() {
    let mut s = assembly();
    part(&mut s, "Bracket", "BR-001", "");
    part(&mut s, "Clip", "CL-001", "");
    let r = run(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
    assert_eq!(items(&r), [item_row("1", "Bracket"), item_row("2", "Clip"), item_row("3", "Plate"), item_row("4", "Hinge")]);
    run(&mut s, "component.delete", json!({"component": "Plate"}));
    run(&mut s, "component.create", json!({"name": "Grease", "virtual": true}));
    let r = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(items(&r), [item_row("1", "Bracket"), item_row("2", "Clip"), item_row("4", "Hinge"), item_row("5", "Grease")], "{r}");
    let r = run(&mut s, "assembly.bom.renumber", json!({"levels": "top", "order": "item"}));
    assert_eq!(items(&r), [item_row("1", "Bracket"), item_row("2", "Clip"), item_row("3", "Hinge"), item_row("4", "Grease")], "the same order");
}

/// With `mass`, the CSV ends in a `mass_g` column carrying each row's mass as JSON gives it, an
/// empty field where JSON has null; without it the columns are unchanged.
#[test]
fn csv_with_mass_ends_in_each_rows_mass_in_grams() {
    let dir = scratch("csv-mass");
    let mut s = frame();
    let csv = dir.join("bom.csv");
    let read = |s: &mut Session, p: Value| {
        run(s, "assembly.bom", p);
        let text = std::fs::read_to_string(&csv).unwrap();
        let field = |l: &str| l.strip_prefix('"').and_then(|l| l.strip_suffix('"')).unwrap().split("\",\"").map(String::from).collect::<Vec<_>>();
        text.lines().map(field).collect::<Vec<_>>()
    };
    let lines = read(&mut s, json!({"path": csv, "mass": true}));
    let header = ["item", "part_number", "description", "revision", "count", "definition", "material", "quantity", "finish", "mass_g"];
    assert_eq!(lines[0], header);
    let listed = run(&mut s, "assembly.bom", json!({"mass": true}));
    let rows = listed["rows"].as_array().unwrap();
    assert_eq!(lines.len(), rows.len() + 1, "{lines:?}");
    let mut by_definition = std::collections::BTreeMap::new();
    for (line, row) in lines[1..].iter().zip(rows) {
        assert_eq!((line.len(), line[5].as_str()), (header.len(), row["definition"].as_str().unwrap()), "{line:?}");
        let mass = (!line[9].is_empty()).then(|| line[9].parse::<f64>().unwrap());
        assert_eq!(mass, row["mass_g"].as_f64(), "the CSV's mass is the JSON's: {line:?} {row}");
        by_definition.insert(line[5].clone(), mass.map(|g| (g * 1e6).round() / 1e6));
    }
    // A steel block 100 x 50 x 10 (50 cm³ at 7.85 g/cm³) and a cube of 10 (1 cm³) at the default
    // 1.29 g/cm³; grease has no bodies, so no mass.
    let closed = |cm3: f64, density: f64| Some(Some((cm3 * density * 1e6).round() / 1e6));
    assert_eq!(by_definition.get("Block").copied(), closed(100.0 * 50.0 * 10.0 / 1000.0, 7.85), "{by_definition:?}");
    assert_eq!(by_definition.get("Spacer").copied(), closed(10.0 * 10.0 * 10.0 / 1000.0, 1.29), "{by_definition:?}");
    assert_eq!(by_definition.get("Grease"), Some(&None));
    // Without mass the columns stay as they were.
    let plain = read(&mut s, json!({"path": csv}));
    assert_eq!(plain[0], header[..9]);
    assert!(plain.iter().all(|l| l.len() == 9), "{plain:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The CSV writes a mass in the very text the JSON file writes it: a whole number keeps its `.0`,
/// and a tiny mass takes JSON's exponent.
#[test]
fn csv_writes_each_mass_as_the_json_file_writes_it() {
    let dir = scratch("csv-mass-text");
    let (csv, json_path) = (dir.join("bom.csv"), dir.join("bom.json"));
    // Cubes at the default 1.29 g/cm³: 1,000 cm³ is 1,290 g; 1e-9 cm³
    // needs an exponent.
    for (side, want) in [(100.0, Some("1290.0")), (0.01, None)] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Cube"}));
        run(&mut s, "solid.box", json!({"length": side, "width": side, "height": side}));
        run(&mut s, "assembly.bom", json!({"path": csv, "mass": true}));
        run(&mut s, "assembly.bom", json!({"path": json_path, "mass": true}));
        let text = std::fs::read_to_string(&csv).unwrap();
        let field = text.lines().nth(1).and_then(|l| l.rsplit(",\"").next()).unwrap().trim_end_matches('"').to_string();
        let file = std::fs::read_to_string(&json_path).unwrap();
        let number = file.split("\"mass_g\": ").nth(1).unwrap().split([',', '\n']).next().unwrap().to_string();
        assert_eq!(field, number, "cube of {side} mm: CSV {text} JSON {file}");
        if let Some(want) = want {
            assert_eq!(number, want, "cube of {side} mm");
        } else {
            assert!(number.contains('e'), "cube of {side} mm: {number}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #26038: a part number built from an expression follows the parameters it reads, in the change's
/// own undo step; a bad one is refused, and a part number typed as text ends it.
#[test]
fn a_part_number_follows_the_count_it_is_built_from() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "code", "expression": "STRIP", "unit": "text"}));
    run(&mut s, "component.create", json!({"name": "Strip"}));
    let set = run(&mut s, "component.metadata.set", json!({"component": "Strip", "part_number_expression": "code + '-' + number(k, 0)"}));
    assert_eq!(set["metadata"]["part_number"], "STRIP-4", "{set}");
    run(&mut s, "document.metadata.set", json!({"key": "part_number_expression", "value": "'KIT-' + number(k * 2, 0)"}));
    let part_number = |s: &mut Session| run(s, "component.metadata", json!({"component": "Strip"}))["part_number"].clone();
    let design_number = |s: &mut Session| run(s, "document.metadata", json!({}))["properties"]["part_number"].clone();
    assert_eq!((part_number(&mut s), design_number(&mut s)), (json!("STRIP-4"), json!("KIT-8")));

    run(&mut s, "parameters.change", json!({"name": "k", "expression": "12"}));
    assert_eq!((part_number(&mut s), design_number(&mut s)), (json!("STRIP-12"), json!("KIT-24")));
    let bom = run(&mut s, "assembly.bom", json!({}));
    assert!(bom.to_string().contains("STRIP-12"), "{bom}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((part_number(&mut s), design_number(&mut s)), (json!("STRIP-4"), json!("KIT-8")), "one undo step");

    let refused = s.execute("component.metadata.set", &json!({"component": "Strip", "part_number_expression": "'A' + nope"}));
    assert!(refused.is_err_and(|e| e.to_string().contains("nope")));
    let typed = run(&mut s, "component.metadata.set", json!({"component": "Strip", "part_number": "MANUAL-1"}));
    assert!(typed["metadata"].get("part_number_expression").is_none(), "{typed}");
    run(&mut s, "parameters.change", json!({"name": "k", "expression": "5"}));
    assert_eq!(part_number(&mut s), json!("MANUAL-1"));
}

/// The W23 assembly sheet's test assembly (#11773), from its command script: a base plate placed
/// once, a screw placed four times on it, and a holder placed twice, each holding one block and two
/// of the screws. Returns the session and the two holders.
fn assembly_sheet() -> (Session, [u64; 2]) {
    let (session, named) = crate::tests::w23_assembly_sheet();
    (session, [named["first_holder"], named["second_holder"]])
}

/// The assembly sheet's parts list against the hand counts: parts only, the first level, all levels
/// and one holder's own list. Reading them changes nothing.
#[test]
fn the_assembly_sheets_parts_list_matches_the_hand_counts() {
    let (mut s, _) = assembly_sheet();
    let undo = s.undo.len();
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&flat), [row("BL-200", "normal", 2), row("BP-100", "normal", 1), row("SC-M6", "normal", 8)], "4 + 2 x 2 screws: {flat}");
    assert_eq!((flat["total_occurrences"].as_u64(), flat["numbered"].as_bool()), (Some(11), Some(false)));
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(typed(&top), [row("BP-100", "normal", 1), row("HL-300", "normal", 2), row("SC-M6", "normal", 4)], "{top}");
    assert_eq!(top["total_occurrences"], 7, "1 + 2 + 4");
    let all = run(&mut s, "assembly.bom", json!({"levels": "all"}));
    assert_eq!(
        deep(&all),
        [
            deep_row("1", "BP-100", "normal", 1, 1),
            deep_row("2", "HL-300", "normal", 2, 2),
            deep_row("2.1", "BL-200", "normal", 1, 2),
            deep_row("2.2", "SC-M6", "normal", 2, 4),
            deep_row("3", "SC-M6", "normal", 4, 4),
        ],
        "{all}"
    );
    assert_eq!(all["total_occurrences"], 13, "1 + 2 + 2 + 4 + 4");
    let holder = run(&mut s, "assembly.bom", json!({"component": "Holder"}));
    assert_eq!(typed(&holder), [row("BL-200", "normal", 1), row("SC-M6", "normal", 2)], "{holder}");
    assert_eq!(s.undo.len(), undo, "a parts list only reads");
}

/// The assembly sheet's item numbers: renumbered from 10 in tens in one undo step; a new part takes
/// 31 and keeps it through undo and redo; the second holder deleted keeps every number and leaves 1
/// block and 6 screws; the first level is numbered on its own; all of it is the same after save and
/// open, in both formats.
#[test]
fn the_assembly_sheets_item_numbers_hold_through_edits_undo_and_reopening() {
    let dir = scratch("assembly-sheet");
    let (mut s, holders) = assembly_sheet();
    let undo = s.undo.len();
    let numbered = run(&mut s, "assembly.bom.renumber", json!({"start": 10, "step": 10}));
    let three = [numbered_row("10", "BL-200", ""), numbered_row("20", "BP-100", ""), numbered_row("30", "SC-M6", "")];
    assert_eq!((numbered["numbered"].as_bool(), numbers(&numbered)), (Some(true), three.to_vec()), "{numbered}");
    assert_eq!(s.undo.len(), undo + 1, "one undo step");

    // A new part takes the highest number + 1. Undone, it goes with its number; redone, both come back.
    run(&mut s, "component.create", json!({"name": "Washer", "activate": false}));
    run(&mut s, "component.metadata.set", json!({"component": "Washer", "part_number": "WS-010", "description": "Washer M6"}));
    let four =
        [numbered_row("10", "BL-200", ""), numbered_row("20", "BP-100", ""), numbered_row("30", "SC-M6", ""), numbered_row("31", "WS-010", "")];
    assert_eq!(numbers(&run(&mut s, "assembly.bom", json!({}))), four);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(numbers(&run(&mut s, "assembly.bom", json!({}))), three);
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(numbers(&run(&mut s, "assembly.bom", json!({}))), four, "the washer is 31 again");

    // The second holder deleted: 1 block and 6 screws, every number kept. Undone: 2 and 8 again.
    run(&mut s, "selection.delete", json!({"occurrences": [holders[1]]}));
    let fewer = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(
        typed(&fewer),
        [row("BL-200", "normal", 1), row("BP-100", "normal", 1), row("SC-M6", "normal", 6), row("WS-010", "normal", 1)],
        "{fewer}"
    );
    assert_eq!(numbers(&fewer), four, "a model edit keeps the numbers");
    run(&mut s, "edit.undo", json!({}));
    let back = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&back)[2], row("SC-M6", "normal", 8), "{back}");
    assert_eq!(numbers(&back), four);

    // The first level numbered on its own, 1 to 4; parts only keeps its numbers.
    let top = run(&mut s, "assembly.bom.renumber", json!({"levels": "top"}));
    assert_eq!(
        numbers(&top),
        [numbered_row("1", "BP-100", ""), numbered_row("2", "HL-300", ""), numbered_row("3", "SC-M6", ""), numbered_row("4", "WS-010", "")],
        "{top}"
    );
    assert_eq!(numbers(&run(&mut s, "assembly.bom", json!({}))), four, "each view keeps its own numbers");
    assert_eq!(s.doc.assembly.item_numbers.len(), 2);

    // Saved and opened again, in both formats: the same rows, counts and numbers in every view.
    for (file, format) in [("assembly.json", "json"), ("assembly.solidcraft", "container")] {
        let path = dir.join(file);
        run(&mut s, "file.save_as", json!({"path": path, "format": format}));
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        for view in [json!({}), json!({"levels": "top"}), json!({"levels": "all"})] {
            let (was, is) = (run(&mut s, "assembly.bom", view.clone()), run(&mut opened, "assembly.bom", view.clone()));
            assert_eq!((numbers(&is), deep(&is)), (numbers(&was), deep(&was)), "{format} {view}");
        }
        assert_eq!(opened.doc.assembly.item_numbers, s.doc.assembly.item_numbers, "{format}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The assembly sheet with the screw bought: every count stays as counted by hand, and the screw's
/// rows say purchased. Undone, the rows are normal again.
#[test]
fn a_purchased_screw_keeps_the_assembly_sheets_counts() {
    let (mut s, _) = assembly_sheet();
    set_type(&mut s, "Screw", "purchased");
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&flat), [row("BL-200", "normal", 2), row("BP-100", "normal", 1), row("SC-M6", "purchased", 8)], "{flat}");
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(typed(&top), [row("BP-100", "normal", 1), row("HL-300", "normal", 2), row("SC-M6", "purchased", 4)], "{top}");
    let all = run(&mut s, "assembly.bom", json!({"levels": "all"}));
    assert_eq!(
        deep(&all),
        [
            deep_row("1", "BP-100", "normal", 1, 1),
            deep_row("2", "HL-300", "normal", 2, 2),
            deep_row("2.1", "BL-200", "normal", 1, 2),
            deep_row("2.2", "SC-M6", "purchased", 2, 4),
            deep_row("3", "SC-M6", "purchased", 4, 4),
        ],
        "{all}"
    );
    let holder = run(&mut s, "assembly.bom", json!({"component": "Holder"}));
    assert_eq!(typed(&holder), [row("BL-200", "normal", 1), row("SC-M6", "purchased", 2)], "{holder}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({})))[2], row("SC-M6", "normal", 8));
}

/// The assembly sheet with the holder a phantom: it has no row of its own, and what it holds counts
/// where it is placed, so the first level lists 2 blocks, 1 plate and 8 screws (4 + 2 x 2). Parts
/// only doesn't change. Undone, the holder is a row again.
#[test]
fn a_phantom_holder_puts_what_it_holds_on_the_assembly_sheets_first_level() {
    let (mut s, _) = assembly_sheet();
    set_type(&mut s, "Holder", "phantom");
    let top = run(&mut s, "assembly.bom", json!({"levels": "top"}));
    assert_eq!(typed(&top), [row("BL-200", "normal", 2), row("BP-100", "normal", 1), row("SC-M6", "normal", 8)], "{top}");
    assert_eq!(top["total_occurrences"], 11, "2 + 1 + 8");
    let flat = run(&mut s, "assembly.bom", json!({}));
    assert_eq!(typed(&flat), [row("BL-200", "normal", 2), row("BP-100", "normal", 1), row("SC-M6", "normal", 8)], "{flat}");
    let all = run(&mut s, "assembly.bom", json!({"levels": "all"}));
    assert_eq!(
        deep(&all),
        [deep_row("1", "BL-200", "normal", 2, 2), deep_row("2", "BP-100", "normal", 1, 1), deep_row("3", "SC-M6", "normal", 8, 8)],
        "{all}"
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(typed(&run(&mut s, "assembly.bom", json!({"levels": "top"})))[1], row("HL-300", "normal", 2));
}
