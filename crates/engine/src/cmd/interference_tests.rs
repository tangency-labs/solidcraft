//! `inspect.interference`: the mesh pre-filter, the bodies it must not clear, and the budget.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// Curved bodies whose boxes overlap but which stay apart are answered from their meshes: no
/// boolean runs. Two cylinders on a diagonal (centres 12.7 mm apart, radii 5), and a torus
/// beside a sphere that sits in the corner of its box.
#[test]
fn separated_curved_bodies_are_cleared_without_a_boolean() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 0, 0], "body_name": "C1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [9, 9, 0], "operation": "new", "body_name": "C2"}));
    run(&mut s, "solid.torus", json!({"major": 20, "minor": 3, "center": [60, 0, 0], "body_name": "Torus"}));
    // In the torus box's corner (the box reaches 23 out on each axis), 1.66 mm clear of the tube.
    run(&mut s, "solid.sphere", json!({"radius": 3, "center": [80, 19, 1], "operation": "new", "body_name": "Ball"}));
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["count"], 0, "{i}");
    assert_eq!(i["pairs_candidate"], 2, "{i}");
    assert_eq!(i["pairs_cleared"], 2, "{i}");
    assert_eq!(i["pairs_intersected"], 0, "{i}");
    assert_eq!(f(&i["boolean_ms"]), 0.0, "{i}");
    assert_eq!(i["unchecked"].as_array().map(Vec::len), Some(0), "{i}");
    // Moved into each other, the same pairs are intersected and overlap.
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [7, 0, 0], "operation": "new", "body_name": "C3"}));
    let i = run(&mut s, "inspect.interference", json!({"bodies": ["C1", "C3"]}));
    assert_eq!(i["count"], 1, "{i}");
    assert_eq!(i["pairs_intersected"], 1, "{i}");
    // The lens of two r5 circles 7 apart, 10 high.
    let (r, d): (f64, f64) = (5.0, 7.0);
    let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    let got = f(&i["interferences"][0]["volume_mm3"]);
    assert!((got - 10.0 * lens).abs() < 1e-3 * 10.0 * lens, "{got} against {}: {i}", 10.0 * lens);
}

/// A body wholly inside another has meshes that never meet: it is still intersected, and its
/// whole volume is the overlap.
#[test]
fn a_body_inside_another_is_still_found() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20], "body_name": "Block"}));
    run(&mut s, "solid.sphere", json!({"radius": 5, "center": [3, -2, 1], "operation": "new", "body_name": "Ball"}));
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["count"], 1, "{i}");
    assert_eq!(i["pairs_cleared"], 0, "{i}");
    let want = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
    let got = f(&i["interferences"][0]["volume_mm3"]);
    assert!((got - want).abs() < 1e-3 * want, "{got} against {want}: {i}");
}

/// A body in two pieces, one of them wholly inside a block and the other outside it: the boxes
/// are not nested and the meshes never meet, but a point of the inner piece's faces is inside
/// the block, so the pair is intersected. The whole bodies' boolean comes out empty there, so
/// the pieces are intersected one by one.
#[test]
fn a_piece_of_a_body_inside_another_is_still_found() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [5, 5, 5], "operation": "new", "body_name": "Pieces"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [30, 5, 5], "operation": "join", "targets": ["Pieces"]}));
    let st = s.world_state().unwrap();
    let pieces = st.bodies.iter().find(|b| b.name == "Pieces").map(|b| b.body.shell_count());
    assert_eq!(pieces, Some(2), "the two cubes are one body in two pieces");
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["count"], 1, "{i}");
    assert_eq!(i["pairs_cleared"], 0, "{i}");
    assert!((f(&i["interferences"][0]["volume_mm3"]) - 8.0).abs() < 1e-6, "{i}");
}

/// A budget spent before any pair could start lists every pair as not checked (and the call
/// returns); bad budgets are refused.
#[test]
fn pairs_left_when_the_budget_runs_out_are_listed_not_checked() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 0, 0], "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [12, 0, 0], "operation": "new", "body_name": "C"}));
    let i = run(&mut s, "inspect.interference", json!({"budget_s": 1e-12}));
    assert_eq!(i["count"], 0, "{i}");
    assert_eq!(i["budget_exceeded"], true, "{i}");
    assert_eq!(i["pairs_not_checked"], 2, "{i}");
    let unchecked = i["unchecked"].as_array().cloned().unwrap_or_default();
    assert_eq!(unchecked.len(), 2, "{i}");
    assert!(unchecked.iter().all(|u| u["reason"].as_str().is_some_and(|r| r.starts_with("not checked") && r.contains("time budget"))), "{i}");
    // The default budget checks both pairs: 500 and 300 mm³.
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["budget_exceeded"], false, "{i}");
    assert_eq!(i["budget_s"], 240.0, "{i}");
    assert_eq!(i["count"], 2, "{i}");
    let mut v: Vec<f64> = i["interferences"].as_array().into_iter().flatten().map(|h| f(&h["volume_mm3"])).collect();
    v.sort_by(f64::total_cmp);
    assert!((v[0] - 300.0).abs() < 1e-6 && (v[1] - 500.0).abs() < 1e-6, "{i}");
    // Answers come in pair order whatever order they finished in.
    assert_eq!((i["interferences"][0]["a"].as_str(), i["interferences"][0]["b"].as_str()), (Some("A"), Some("B")), "{i}");
    for bad in [json!(0), json!(-1), json!("soon"), json!(f64::MAX), json!(1e6)] {
        assert!(s.execute("inspect.interference", &json!({"budget_s": bad})).is_err(), "{bad}");
    }
}

/// Two STL copies of a cube inserted into a design. Returns the names of the two mesh bodies.
pub(super) fn insert_two_mesh_cubes(s: &mut Session, tag: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-unchecked-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = Session::default();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    for _ in 0..2 {
        run(s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    }
    let _ = std::fs::remove_dir_all(&dir);
    s.world_state().unwrap().bodies.iter().filter(|b| b.body.is_mesh()).map(|b| b.name.clone()).collect()
}

/// #3249: mesh bodies (STL, 3MF, OBJ imports) are not intersected, but they used to vanish from
/// the answer: `count: 0, unchecked: []` read as "no collision". Each is now listed in `unchecked`
/// with a reason, and the solid bodies are checked as before.
#[test]
fn mesh_bodies_are_listed_as_unchecked_not_dropped() {
    let mut s = Session::default();
    let meshes = insert_two_mesh_cubes(&mut s, "interference");
    assert_eq!(meshes.len(), 2, "{meshes:?}");
    // Only meshes: nothing is checked, and both are said to be left out.
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!((i["count"].as_u64(), i["checked"].as_u64()), (Some(0), Some(0)), "{i}");
    let unchecked = i["unchecked"].as_array().cloned().unwrap_or_default();
    assert_eq!(unchecked.len(), 2, "{i}");
    for (u, name) in unchecked.iter().zip(&meshes) {
        assert_eq!(u["a"].as_str(), Some(name.as_str()), "{i}");
        assert!(u["b"].is_null(), "{i}");
        assert_eq!(u["reason"], "mesh body: not checked", "{i}");
    }
    // With solid bodies beside them: those are checked, the meshes are still listed.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "operation": "new", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [105, 0, 0], "operation": "new", "body_name": "B"}));
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!((i["count"].as_u64(), i["checked"].as_u64()), (Some(1), Some(2)), "{i}");
    assert_eq!(i["unchecked"].as_array().map(Vec::len), Some(2), "{i}");
    // Naming only solid bodies lists no mesh; naming a mesh body lists just that one.
    let i = run(&mut s, "inspect.interference", json!({"bodies": ["A", "B"]}));
    assert_eq!(i["unchecked"].as_array().map(Vec::len), Some(0), "{i}");
    let i = run(&mut s, "inspect.interference", json!({"bodies": ["A", meshes[0]]}));
    assert_eq!(i["checked"], 1, "{i}");
    assert_eq!(i["unchecked"][0]["a"].as_str(), Some(meshes[0].as_str()), "{i}");
}

/// A name that is no body is refused, as inspect.clearance refuses it. Dropped, a misspelled or
/// wrongly cased body was never checked and two overlapping cubes read as no interference (#9740).
#[test]
fn a_body_name_that_is_no_body_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [9, 0, 0], "operation": "new_body", "body_name": "B"}));
    let i = run(&mut s, "inspect.interference", json!({"bodies": ["A", "B"]}));
    assert_eq!((&i["count"], &i["checked"]), (&json!(1), &json!(2)), "{i}");
    for (names, says) in
        [(json!(["A", "Typo"]), "no body `Typo`"), (json!(["A", "b"]), "no body `b`; did you mean `B`?"), (json!(["Typo"]), "no body `Typo`")]
    {
        let e = s.execute("inspect.interference", &json!({"bodies": names})).map(|r| r.to_string()).unwrap_or_else(|e| e.to_string());
        assert!(e.contains(says), "{names}: {e}");
    }
    assert!(
        !s.execute("inspect.interference", &json!({"bodies": ["Typo"]})).unwrap_err().to_string().contains("did you mean"),
        "nothing is near `Typo`"
    );
    // A long name a rename gives (100 CJK characters, 300 bytes) still gets its suggestion.
    let long = "中".repeat(100);
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new_body", "body_name": long}));
    let typo = format!("{}国", "中".repeat(99));
    let e = s.execute("inspect.interference", &json!({"bodies": ["A", typo]})).unwrap_err().to_string();
    assert!(e.contains(&format!("did you mean `{long}`?")), "{e}");
}

/// `exclude_pairs` leaves a pair out by body or by occurrence, and each pair reported says where
/// its bodies sit (#5963).
#[test]
fn excluded_pairs_are_left_out_and_pairs_name_their_place() {
    let mut s = Session::default();
    for (name, x) in [("Pin", 0), ("Hole", 5)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [x, 0, 0], "body_name": name}));
    }
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!((i["count"].as_u64(), i["pairs_excluded"].as_u64()), (Some(1), Some(0)), "{i}");
    let hit = &i["interferences"][0];
    for side in ["a", "b"] {
        let part = &hit[format!("{side}_part")];
        let component = part["component"].as_str().unwrap_or_default();
        assert!(["Pin", "Hole"].contains(&component), "{hit}");
        assert_eq!(part["path"], json!([format!("{component}:1")]), "{hit}");
    }
    for pair in [json!(["Pin", "Hole"]), json!(["Hole:1", "Pin:1"]), json!([hit["a"], hit["b"]])] {
        let i = run(&mut s, "inspect.interference", json!({"exclude_pairs": [pair]}));
        assert_eq!((i["count"].as_u64(), i["pairs_excluded"].as_u64()), (Some(0), Some(1)), "{pair}: {i}");
    }
    for bad in [json!("Pin"), json!([["Pin"]]), json!([["Pin", "Nope"]]), json!([["root", "Pin"]])] {
        assert!(s.execute("inspect.interference", &json!({"exclude_pairs": bad})).is_err(), "{bad}");
    }
}

/// A component's envelope is left out unless named, never meets a body inside it, and with
/// `envelopes` is intersected instead of the bodies inside it: a 10 mm housing and a 4 mm insert
/// sharing 8 mm³ in a component, and a lid that overlaps the envelope but neither part.
#[test]
fn an_envelope_stands_in_for_its_components_bodies_when_asked() {
    let mut s = Session::default();
    let cube = |s: &mut Session, name: &str, size: f64, corner: [f64; 3]| {
        run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "operation": "new", "body_name": name}));
    };
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    run(&mut s, "component.create", json!({"name": "Insert part"}));
    cube(&mut s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.bounding_solid", json!({"component": "Bought", "body_name": "Envelope"}));
    // Over the insert's end (x 10..12), above the housing: inside the envelope only.
    cube(&mut s, "Lid", 1.0, [10.5, 0.0, 0.0]);
    let names = |i: &Value| -> Vec<[String; 2]> {
        i["interferences"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|h| {
                let mut p = [h["a"].as_str().unwrap_or("").to_string(), h["b"].as_str().unwrap_or("").to_string()];
                p.sort();
                p
            })
            .collect()
    };
    let all = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(names(&all), vec![["Housing".to_string(), "Insert".to_string()]], "{all}");
    assert!((f(&all["interferences"][0]["volume_mm3"]) - 2.0 * 4.0 * 4.0).abs() < 1e-6, "{all}");
    assert_eq!(all["checked"], 3, "{all}");
    let env = run(&mut s, "inspect.interference", json!({"envelopes": true}));
    assert_eq!(names(&env), vec![["Envelope".to_string(), "Lid".to_string()]], "{env}");
    assert!((f(&env["interferences"][0]["volume_mm3"]) - 1.0).abs() < 1e-6, "{env}");
    assert_eq!(env["checked"], 2, "{env}");
    // A pair naming a body inside the envelope excludes the envelope's pair.
    let excluded = run(&mut s, "inspect.interference", json!({"envelopes": true, "exclude_pairs": [["Housing", "Lid"]]}));
    assert_eq!((excluded["count"].as_u64(), excluded["pairs_excluded"].as_u64()), (Some(0), Some(1)), "{excluded}");
    // Named, the envelope is checked, but not against the housing it encloses.
    let named = run(&mut s, "inspect.interference", json!({"bodies": ["Envelope", "Housing", "Lid"]}));
    assert_eq!(names(&named), vec![["Envelope".to_string(), "Lid".to_string()]], "{named}");
    assert_eq!(named["pairs_excluded"], 1, "{named}");
}

/// A body added to an enveloped component after its envelope, outside the box, is checked on its
/// own with `envelopes`: the envelope doesn't stand in for what it doesn't hold.
#[test]
fn a_body_outside_its_components_envelope_is_checked_on_its_own() {
    let mut s = Session::default();
    let cube = |s: &mut Session, name: &str, size: f64, corner: [f64; 3]| {
        run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "operation": "new", "body_name": name}));
    };
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.bounding_solid", json!({"component": "Bought", "body_name": "Envelope"}));
    run(&mut s, "component.activate", json!({"component": "Bought"}));
    cube(&mut s, "Late", 10.0, [100.0, 0.0, 0.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    cube(&mut s, "Other", 10.0, [105.0, 0.0, 0.0]);
    let env = run(&mut s, "inspect.interference", json!({"envelopes": true}));
    let hits: Vec<_> = env["interferences"].as_array().unwrap().iter().map(|h| (h["a"].as_str().unwrap(), h["b"].as_str().unwrap())).collect();
    assert!(hits.iter().any(|&(a, b)| [a, b].contains(&"Late") && [a, b].contains(&"Other")), "{env}");
}

/// A small overlap with a large envelope is a finding, whichever order the pair comes in: the
/// shared volume is measured against the smaller body, not the envelope's span.
#[test]
fn a_small_overlap_with_a_large_envelope_is_found() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Big"}));
    run(&mut s, "solid.box", json!({"length": 2000, "width": 2000, "height": 2000, "corner": [0, 0, 0], "body_name": "Frame"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.bounding_solid", json!({"component": "Big", "body_name": "Envelope"}));
    // 2 x 4 x 4 = 32 mm³ inside the envelope, under the 41.6 mm³ a 2 m box's span allows.
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [1998, 0, 0], "operation": "new", "body_name": "Small"}));
    let env = run(&mut s, "inspect.interference", json!({"envelopes": true}));
    assert_eq!(env["count"], 1, "{env}");
    assert!((f(&env["interferences"][0]["volume_mm3"]) - 32.0).abs() < 1e-6, "{env}");
}

/// Two large envelopes sharing a sliver too small to count at their size are not passed as clear:
/// the parts inside can be far smaller than the envelopes, so the pair is listed as not checked.
#[test]
fn a_sliver_shared_by_two_large_envelopes_is_listed_not_cleared() {
    let mut s = Session::default();
    for (name, corner) in [("A", [0.0, 0.0, 0.0]), ("B", [1999.5, 1999.5, 1999.5])] {
        run(&mut s, "component.create", json!({"name": name}));
        run(
            &mut s,
            "solid.box",
            json!({"length": 2000, "width": 2000, "height": 2000, "corner": corner, "operation": "new", "body_name": format!("{name} Frame")}),
        );
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "solid.bounding_solid", json!({"component": name, "body_name": format!("{name} Envelope")}));
    }
    // 0.5 mm cubed: 0.125 mm³, under the about 41.6 mm³ a 2 m box's span allows (1e-9 times
    // the cube of its 3464 mm diagonal).
    let env = run(&mut s, "inspect.interference", json!({"envelopes": true}));
    assert_eq!(env["count"], 0, "{env}");
    let unchecked = env["unchecked"].as_array().unwrap();
    assert!(
        unchecked.iter().any(|u| {
            let pair = [u["a"].as_str().unwrap_or(""), u["b"].as_str().unwrap_or("")];
            pair.contains(&"A Envelope") && pair.contains(&"B Envelope")
        }),
        "{env}"
    );
}

/// A shared part bigger than the smaller body, or reaching outside where the two bodies' boxes
/// overlap, can't be theirs (#21553): a plate of 200 x 100 x 30 mm and a pin of 8 x 20 mm seated
/// in it, whose intersection came back as the whole plate. A real overlap inside the pin passes.
#[test]
fn a_shared_part_bigger_than_the_smaller_body_is_not_an_overlap() {
    use solidcraft_geom::Aabb3;
    use solidcraft_kernel::api::record::Vec3;
    let bounds = |min: [f64; 3], max: [f64; 3]| Aabb3 { min: Vec3::new(min[0], min[1], min[2]), max: Vec3::new(max[0], max[1], max[2]) };
    let plate_box = bounds([0.0, 0.0, 0.0], [200.0, 100.0, 30.0]);
    let pin_box = bounds([96.0, 46.0, 10.0], [104.0, 54.0, 30.0]);
    let (plate, pin) = ((599_000.0, &plate_box), (1005.3, &pin_box));
    let whole = super::overlap_out_of_bounds(599_000.0, &plate_box, plate, pin).unwrap_or_default();
    assert!(whole.contains("more than the smaller body"), "{whole}");
    let outside = super::overlap_out_of_bounds(500.0, &bounds([90.0, 46.0, 10.0], [104.0, 54.0, 30.0]), plate, pin).unwrap_or_default();
    assert!(outside.contains("reaches outside"), "{outside}");
    assert_eq!(super::overlap_out_of_bounds(200.0, &bounds([96.0, 46.0, 25.0], [104.0, 54.0, 30.0]), plate, pin), None);
    // The pin entirely inside the plate shares all of itself: that is the smaller body, not more.
    assert_eq!(super::overlap_out_of_bounds(1005.3, &pin_box, plate, pin), None);
}

/// Per-body `OnceLock` mass caching in `impossible_overlap_cached` matches `impossible_overlap`
/// identically across valid and bogus overlaps and reuses the cached mass when a body overlaps
/// multiple neighbours.
#[test]
fn cached_impossible_overlap_matches_uncached_and_reuses_body_mass() {
    use std::sync::OnceLock;

    use solidcraft_geom::Aabb3;
    use solidcraft_kernel::MassMeasure;
    use solidcraft_kernel::api::record::Vec3;

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 6, "width": 6, "height": 10, "corner": [10, 10, 5], "operation": "new", "body_name": "PinA"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [40, 10, 5], "operation": "new", "body_name": "PinB"}));
    let st = s.world_state().unwrap();
    let plate = &st.body("Plate").unwrap().body;
    let pin_a = &st.body("PinA").unwrap().body;
    let pin_b = &st.body("PinB").unwrap().body;

    let masses: Vec<super::MassSlot> = (0..3).map(|_| OnceLock::new()).collect();
    let bounds = |min: [f64; 3], max: [f64; 3]| Aabb3 { min: Vec3::new(min[0], min[1], min[2]), max: Vec3::new(max[0], max[1], max[2]) };
    let meas = |volume: f64, bbox: Aabb3| MassMeasure { volume, area: 100.0, centroid: bbox.center(), bbox, measured_by: "smlib", notes: Vec::new() };

    // Valid overlap of Plate (0) and PinA (1): 6 x 6 x 5 = 180 mm³ inside [10..16, 10..16, 5..10].
    let valid_a = meas(180.0, bounds([10.0, 10.0, 5.0], [16.0, 16.0, 10.0]));
    assert_eq!(super::impossible_overlap_cached(&valid_a, (0, plate), (1, pin_a), &masses), super::impossible_overlap(&valid_a, plate, pin_a));
    assert_eq!(super::impossible_overlap_cached(&valid_a, (0, plate), (1, pin_a), &masses), None);
    assert!(masses[0].get().is_some() && masses[1].get().is_some() && masses[2].get().is_none());

    // Bogus volume larger than PinB (160 mm³) reusing Plate's cached mass slot (0).
    let valid_b = meas(50_000.0, bounds([40.0, 10.0, 5.0], [44.0, 14.0, 10.0]));
    let cached_too_big = super::impossible_overlap_cached(&valid_b, (0, plate), (2, pin_b), &masses);
    let uncached_too_big = super::impossible_overlap(&valid_b, plate, pin_b);
    assert_eq!(cached_too_big, uncached_too_big);
    assert!(cached_too_big.as_deref().is_some_and(|w| w.contains("more than the smaller body")));
    assert!(masses[2].get().is_some());

    // Bogus bbox reaching outside Plate ∩ PinB.
    let outside_b = meas(80.0, bounds([35.0, 10.0, 5.0], [44.0, 14.0, 10.0]));
    let cached_out = super::impossible_overlap_cached(&outside_b, (0, plate), (2, pin_b), &masses);
    let uncached_out = super::impossible_overlap(&outside_b, plate, pin_b);
    assert_eq!(cached_out, uncached_out);
    assert!(cached_out.as_deref().is_some_and(|w| w.contains("reaches outside")));
}

/// Unchecked measurement-only overlaps must satisfy strict geometric bounds (positive finite
/// volume and area, bounded by both operands' boxes and volumes, no larger than their own
/// bounding box, and centroid inside their own bounding box).
#[test]
fn unchecked_overlap_sanity_accepts_bounded_overlap_and_rejects_corrupted_results() {
    use solidcraft_geom::Aabb3;
    use solidcraft_kernel::MassMeasure;
    use solidcraft_kernel::api::record::Vec3;

    let bounds = |min: [f64; 3], max: [f64; 3]| Aabb3 { min: Vec3::new(min[0], min[1], min[2]), max: Vec3::new(max[0], max[1], max[2]) };
    let meas = |volume: f64, area: f64, centroid: [f64; 3], bbox: Aabb3| MassMeasure {
        volume,
        area,
        centroid: Vec3::new(centroid[0], centroid[1], centroid[2]),
        bbox,
        measured_by: "smlib",
        notes: Vec::new(),
    };

    let box_a = bounds([0.0, 0.0, 0.0], [100.0, 100.0, 100.0]);
    let box_b = bounds([80.0, 0.0, 0.0], [180.0, 100.0, 100.0]);
    let (op_a, op_b) = ((1_000_000.0, &box_a), (1_000_000.0, &box_b));
    let shared_box = bounds([80.0, 10.0, 10.0], [90.0, 20.0, 20.0]);

    // Valid overlap inside both operands and inside its own 10 x 10 x 10 = 1000 mm³ box.
    let good = meas(650.0, 420.0, [85.0, 15.0, 15.0], shared_box);
    assert_eq!(super::unchecked_overlap_out_of_bounds(&good, op_a, op_b), None);

    // Corrupted / inverted / non-finite / out-of-bounds results are all rejected.
    let bad_cases = [
        ("zero volume", meas(0.0, 420.0, [85.0, 15.0, 15.0], shared_box)),
        ("negative volume", meas(-650.0, 420.0, [85.0, 15.0, 15.0], shared_box)),
        ("nan volume", meas(f64::NAN, 420.0, [85.0, 15.0, 15.0], shared_box)),
        ("zero area", meas(650.0, 0.0, [85.0, 15.0, 15.0], shared_box)),
        ("empty bbox", meas(650.0, 420.0, [85.0, 15.0, 15.0], Aabb3::EMPTY)),
        ("nan centroid", meas(650.0, 420.0, [f64::NAN, 15.0, 15.0], shared_box)),
        ("volume exceeds own bbox", meas(5_000.0, 420.0, [85.0, 15.0, 15.0], shared_box)),
        ("centroid outside own bbox", meas(650.0, 420.0, [75.0, 15.0, 15.0], shared_box)),
        ("bbox outside operand intersection", meas(650.0, 420.0, [85.0, 15.0, 15.0], bounds([70.0, 10.0, 10.0], [90.0, 20.0, 20.0]))),
        ("volume exceeds smaller operand", meas(1_500_000.0, 420.0, [90.0, 50.0, 50.0], bounds([80.0, 0.0, 0.0], [100.0, 100.0, 100.0]))),
    ];
    for (label, m) in bad_cases {
        assert!(super::unchecked_overlap_out_of_bounds(&m, op_a, op_b).is_some(), "{label} must be rejected");
    }

    // Invalid operand measurements also reject the unchecked overlap.
    assert!(super::unchecked_overlap_out_of_bounds(&good, (0.0, &box_a), op_b).is_some());
    assert!(super::unchecked_overlap_out_of_bounds(&good, op_a, (-10.0, &box_b)).is_some());
    assert!(super::unchecked_overlap_out_of_bounds(&good, (1_000_000.0, &Aabb3::EMPTY), op_b).is_some());

    // A small operand paired with a huge operand must scale volume, AABB, and centroid slack to
    // the small operand / overlap box rather than the huge operand's diagonal.
    let huge_box = bounds([0.0, 0.0, 0.0], [1_000.0, 1_000.0, 1_000.0]);
    let tiny_box = bounds([500.0, 500.0, 500.0], [501.0, 501.0, 501.0]);
    let (huge, tiny) = ((1_000_000_000.0, &huge_box), (1.0, &tiny_box));
    assert_eq!(super::unchecked_overlap_out_of_bounds(&meas(0.5, 4.0, [500.5, 500.5, 500.5], tiny_box), huge, tiny), None);
    assert_eq!(super::unchecked_overlap_out_of_bounds(&meas(1.0, 6.0, [500.5, 500.5, 500.5], tiny_box), huge, tiny), None);
    for (label, m) in [
        ("2 mm³ against 1 mm³ tiny operand", meas(2.0, 6.0, [500.5, 500.5, 500.5], tiny_box)),
        ("0.5 mm³ inside 0.125 mm³ overlap box", meas(0.5, 1.5, [500.25, 500.25, 500.25], bounds([500.0, 500.0, 500.0], [500.5, 500.5, 500.5]))),
        ("bbox 0.001 mm outside tiny overlap", meas(0.5, 4.0, [500.5, 500.5, 500.5], bounds([499.999, 500.0, 500.0], [501.0, 501.0, 501.0]))),
        ("centroid 0.001 mm outside tiny overlap box", meas(0.5, 4.0, [501.001, 500.5, 500.5], tiny_box)),
    ] {
        assert!(super::unchecked_overlap_out_of_bounds(&m, huge, tiny).is_some(), "{label} must be rejected");
    }
    let far_box = bounds([2_000.0, 0.0, 0.0], [2_001.0, 1.0, 1.0]);
    assert!(
        super::unchecked_overlap_out_of_bounds(&meas(0.5, 4.0, [500.5, 500.5, 500.5], tiny_box), huge, (1.0, &far_box)).is_some(),
        "disjoint operand boxes must be rejected"
    );
}

/// When SMLib's `CheckLevel::All` alone refuses a temporary intersection solid (both operands
/// valid), `resolve_overlap_with` recovers a sanity-checked overlap via `Validation::Off`, while
/// keeping operand-invalid refusals, boolean operation errors, corrupted unchecked volumes, and
/// below-threshold unchecked results safely in `unchecked`.
#[test]
fn result_only_check_refusal_falls_back_when_sane_and_stays_unchecked_otherwise() {
    use std::cell::Cell;

    use solidcraft_geom::Aabb3;
    use solidcraft_kernel::api::record::Vec3;
    use solidcraft_kernel::{KernelError, MassMeasure};

    let result_only_err = || KernelError::Failed("SMLib boolean: SMLib's check refuses the result: 9 failed tests:\nSmFace::Test #33".into());
    let operand_bad_err =
        || KernelError::Failed("SMLib boolean: SMLib's check refuses the result (the first operand already fails it): 1 failed test".into());
    let op_err = || KernelError::Failed("SMLib boolean: operation: relate conflict".into());

    let sane_measure = |volume: f64| MassMeasure {
        volume,
        area: 1200.0,
        centroid: Vec3::new(85.0, 15.0, 15.0),
        bbox: Aabb3 { min: Vec3::new(80.0, 10.0, 10.0), max: Vec3::new(90.0, 20.0, 20.0) },
        measured_by: "smlib",
        notes: Vec::new(),
    };

    // 1. Both checked orders fail with result-only check refusal -> unchecked fallback succeeds.
    let unchecked_calls = Cell::new(0usize);
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| Err::<Option<f64>, _>(result_only_err()),
        run_unchecked: |swapped: bool| {
            unchecked_calls.set(unchecked_calls.get() + 1);
            assert!(!swapped, "first recoverable order (a, b) is tried first");
            Ok(Some(6_000.0))
        },
        measure: |&v: &f64| Ok(sane_measure(v)),
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v >= 0.001,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert_eq!(unchecked_calls.get(), 1);
    assert!(matches!(&got, super::OverlapOutcome::Measured(m) if (m.volume - 6_000.0).abs() < 1e-9), "{got:?}");

    // 2. First order fails as operation error, swapped order fails result-only check -> recovers swapped order.
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| Err::<Option<f64>, _>(if swapped { result_only_err() } else { op_err() }),
        run_unchecked: |swapped: bool| {
            assert!(swapped, "only the swapped order had a result-only check refusal");
            Ok(Some(5_478.0))
        },
        measure: |&v: &f64| Ok(sane_measure(v)),
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v >= 0.001,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(matches!(&got, super::OverlapOutcome::Measured(m) if (m.volume - 5_478.0).abs() < 1e-9), "{got:?}");

    // 3. Result-only check refusal, but unchecked result fails sanity bounds -> stays Unchecked.
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| Err::<Option<f64>, _>(result_only_err()),
        run_unchecked: |_| Ok(Some(999_999.0)),
        measure: |&v: &f64| Ok(sane_measure(v)),
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| Some("more than the smaller body".into()),
        accept_unchecked_volume: |v| v >= 0.001,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(
        matches!(&got, super::OverlapOutcome::Unchecked { reason, measure_distance: true } if reason.contains("SMLib's check refuses the result:")),
        "{got:?}"
    );

    // 4. Result-only check refusal, but unchecked result has zero/negative/below-threshold volume ->
    //    stays Unchecked (never falsely clears a failed check as Empty or contact).
    for bad_vol in [0.0, -50.0, 1e-6] {
        let got = super::resolve_overlap_with(super::OverlapOps {
            run_checked: |_| Err::<Option<f64>, _>(result_only_err()),
            run_unchecked: |_| Ok(Some(bad_vol)),
            measure: |&v: &f64| Ok(sane_measure(v)),
            check_checked_bounds: |_: &MassMeasure| None,
            check_unchecked_bounds: |_: &MassMeasure| None,
            accept_unchecked_volume: |v| v >= 0.001,
            is_disjoint: || false,
            is_cancelled: || false,
        });
        assert!(matches!(got, super::OverlapOutcome::Unchecked { measure_distance: true, .. }), "vol {bad_vol}: {got:?}");
    }

    // 5. Operand-invalid check refusal and boolean operation errors NEVER invoke unchecked fallback.
    for err_fn in [operand_bad_err as fn() -> KernelError, op_err as fn() -> KernelError] {
        let unchecked_calls = Cell::new(0usize);
        let got = super::resolve_overlap_with(super::OverlapOps {
            run_checked: |_| Err::<Option<f64>, _>(err_fn()),
            run_unchecked: |_| {
                unchecked_calls.set(unchecked_calls.get() + 1);
                Ok(Some(500.0))
            },
            measure: |&v: &f64| Ok(sane_measure(v)),
            check_checked_bounds: |_: &MassMeasure| None,
            check_unchecked_bounds: |_: &MassMeasure| None,
            accept_unchecked_volume: |v| v > 0.0,
            is_disjoint: || false,
            is_cancelled: || false,
        });
        assert_eq!(unchecked_calls.get(), 0, "must not bypass operand-invalid or operation errors");
        assert!(matches!(got, super::OverlapOutcome::Unchecked { measure_distance: true, .. }), "{got:?}");
    }

    // 6. When checked (b, a) succeeds cleanly, unchecked fallback is never invoked.
    let unchecked_calls = Cell::new(0usize);
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| if swapped { Ok(Some(123.0)) } else { Err(result_only_err()) },
        run_unchecked: |_| {
            unchecked_calls.set(unchecked_calls.get() + 1);
            Ok(Some(999.0))
        },
        measure: |&v: &f64| Ok(sane_measure(v)),
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert_eq!(unchecked_calls.get(), 0);
    assert!(matches!(&got, super::OverlapOutcome::Measured(m) if (m.volume - 123.0).abs() < 1e-9), "{got:?}");

    // 7. Certified disjoint interiors take precedence over unchecked fallback.
    let unchecked_calls = Cell::new(0usize);
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| Err::<Option<f64>, _>(result_only_err()),
        run_unchecked: |_| {
            unchecked_calls.set(unchecked_calls.get() + 1);
            Ok(Some(500.0))
        },
        measure: |&v: &f64| Ok(sane_measure(v)),
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || true,
        is_cancelled: || false,
    });
    assert_eq!(unchecked_calls.get(), 0);
    assert!(matches!(got, super::OverlapOutcome::Empty), "{got:?}");

    // 8. Pre-existing cancellation stops before starting any checked or unchecked overlap attempt.
    let checked_calls = Cell::new(0usize);
    let unchecked_calls = Cell::new(0usize);
    let measure_calls = Cell::new(0usize);
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| {
            checked_calls.set(checked_calls.get() + 1);
            Err::<Option<f64>, _>(result_only_err())
        },
        run_unchecked: |_| {
            unchecked_calls.set(unchecked_calls.get() + 1);
            Ok(Some(500.0))
        },
        measure: |&v: &f64| {
            measure_calls.set(measure_calls.get() + 1);
            Ok(sane_measure(v))
        },
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || true,
    });
    assert_eq!((checked_calls.get(), unchecked_calls.get(), measure_calls.get()), (0, 0, 0));
    assert!(matches!(got, super::OverlapOutcome::Unchecked { measure_distance: false, .. }), "{got:?}");

    // 9. Cancellation occurring during an unchecked overlap stops before measuring that body.
    let cancelled = Cell::new(false);
    let unchecked_calls = Cell::new(0usize);
    let measure_calls = Cell::new(0usize);
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| Err::<Option<f64>, _>(result_only_err()),
        run_unchecked: |_| {
            unchecked_calls.set(unchecked_calls.get() + 1);
            cancelled.set(true);
            Ok(Some(500.0))
        },
        measure: |&v: &f64| {
            measure_calls.set(measure_calls.get() + 1);
            Ok(sane_measure(v))
        },
        check_checked_bounds: |_: &MassMeasure| None,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || cancelled.get(),
    });
    assert_eq!(unchecked_calls.get(), 1);
    assert_eq!(measure_calls.get(), 0, "must not measure an unchecked overlap after cancellation");
    assert!(matches!(got, super::OverlapOutcome::Unchecked { measure_distance: false, .. }), "{got:?}");
}

/// An expired deadline stops `measure_overlap` and `check_pair` from starting new overlap
/// attempts or measurements.
#[test]
fn measure_overlap_stops_when_deadline_expires() {
    use std::cell::Cell;

    use solidcraft_kernel::api::record::Vec3;

    let a = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let b = solidcraft_kernel::box_solid(Vec3::new(5.0, 0.0, 0.0), Vec3::new(15.0, 10.0, 10.0)).unwrap();
    let expired = web_time::Instant::now();
    let measure_calls = Cell::new(0usize);
    let got = super::measure_overlap(
        &a,
        &b,
        |body| {
            measure_calls.set(measure_calls.get() + 1);
            solidcraft_kernel::measure_mass(body)
        },
        |_| None,
        |v| v > 0.0,
        false,
        || web_time::Instant::now() >= expired,
    );
    assert_eq!(measure_calls.get(), 0, "expired deadline must stop before measuring");
    assert!(matches!(got, super::OverlapOutcome::Unchecked { measure_distance: false, .. }), "{got:?}");

    let names = ("A".to_string(), "B".to_string());
    let stopped = super::check_pair((0, &a), (1, &b), &names, a.size(), false, &[], || web_time::Instant::now() >= expired);
    assert!(matches!(stopped, super::Outcome::Unchecked(_)), "expired deadline must leave pair unchecked");
    let active = super::check_pair((0, &a), (1, &b), &names, a.size(), false, &[], || false);
    assert!(matches!(active, super::Outcome::Hit(h) if (h.volume_mm3 - 500.0).abs() < 1e-6), "active deadline must find the 500 mm³ overlap");
}

/// #2665: the overlap of an eccentric pin and its bore is a circular crescent.
/// Opening the bore with a slot removes the entire crescent, even though the bodies'
/// bounding boxes still overlap. The pin must not be reported as interfering.
#[test]
fn a_slot_through_the_bore_clears_an_eccentric_pin() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [-10, -10, 0], "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 9, "base": [0, 0, -2], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 9, "base": [0.1, 0, -2], "operation": "new", "body_name": "Pin"}));
    let r = run(&mut s, "inspect.interference", json!({"bodies": ["Plate", "Pin"]}));
    // Independent reference: the crescent area is 2R² asin(d / (2R)) + (d/2) sqrt(4R² - d²).
    // R = 3 mm, d = 0.1 mm, overlap height = 5 mm.
    let want = 2.999_861_105_323_5;
    assert_eq!(r["count"], 1, "{r}");
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(0), "{r}");
    assert!((f(&r["interferences"][0]["volume_mm3"]) - want).abs() < 1e-4, "{r}: expected {want}");
    // Every point in the crescent has x > d/2, so the slot covers it completely.
    run(&mut s, "solid.box", json!({"length": 4, "width": 8, "height": 7, "corner": [0, -4, -1], "operation": "cut", "targets": ["Plate"]}));
    let r = run(&mut s, "inspect.interference", json!({"bodies": ["Plate", "Pin"]}));
    assert_eq!(r["count"], 0, "{r}");
    assert_eq!(r["unchecked"].as_array().map(Vec::len), Some(0), "{r}");
}

/// Whole-body overlap verification rejects a fabricated 100%-volume overlap for a Ø12 x 2 disk
/// sitting inside a Ø12.4 x 4.2 pocket (all interior points of the disk classify strictly outside
/// the pocketed housing), while accepting a genuine 100%-volume overlap when the same disk is
/// embedded inside a solid block without a pocket.
#[test]
fn whole_body_overlap_contradicted_rejects_pocket_seated_disk_and_accepts_embedded_disk() {
    let (cx, cy) = (688.2, 656.8);
    let mut s = Session::default();
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 50, "height": 5, "corner": [cx - 25.0, cy - 25.0, 0.0], "operation": "new", "body_name": "Housing"}),
    );
    run(&mut s, "solid.cylinder", json!({"radius": 6.2, "height": 5.2, "base": [cx, cy, 0.8], "operation": "cut", "targets": ["Housing"]}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 100, "width": 50, "height": 5, "corner": [cx - 25.0, cy - 25.0, 0.0], "operation": "new", "body_name": "SolidBlock"}),
    );
    run(&mut s, "solid.cylinder", json!({"radius": 6.0, "height": 2.0, "base": [cx, cy, 3.0], "operation": "new", "body_name": "Disk"}));

    // End-to-end interference check: pocket-seated disk has zero interference with Housing.
    let i = run(&mut s, "inspect.interference", json!({"bodies": ["Disk", "Housing"]}));
    assert_eq!(i["count"], 0, "{i}");
    assert_eq!(i["unchecked"], json!([]), "{i}");

    // Direct sanity-gate unit check: even if a boolean returned a phantom overlap equal to 100% of
    // Disk, both `impossible_overlap` and `unchecked_overlap_invalid` reject it against Housing
    // and accept it against SolidBlock.
    let st = s.world_state().unwrap();
    let housing = &st.body("Housing").unwrap().body;
    let solid_block = &st.body("SolidBlock").unwrap().body;
    let disk = &st.body("Disk").unwrap().body;
    let disk_mass = solidcraft_kernel::measure_mass(disk).unwrap();

    let rejected_checked = super::impossible_overlap(&disk_mass, disk, housing);
    assert!(rejected_checked.as_deref().is_some_and(|r| r.contains("interior points classify outside")), "{rejected_checked:?}");
    let rejected_swapped = super::impossible_overlap(&disk_mass, housing, disk);
    assert!(rejected_swapped.as_deref().is_some_and(|r| r.contains("interior points classify outside")), "{rejected_swapped:?}");
    let rejected_unchecked = super::unchecked_overlap_invalid(&disk_mass, disk, housing);
    assert!(rejected_unchecked.as_deref().is_some_and(|r| r.contains("interior points classify outside")), "{rejected_unchecked:?}");

    assert_eq!(super::impossible_overlap(&disk_mass, disk, solid_block), None);
    assert_eq!(super::unchecked_overlap_invalid(&disk_mass, disk, solid_block), None);
}

fn cube(s: &mut Session, name: &str, size: f64, corner: [f64; 3]) {
    run(s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": corner, "operation": "new", "body_name": name}));
}

/// The sorted pairs `{a, b}` of the interferences listed, sorted by name.
fn hit_pairs(i: &Value) -> Vec<[String; 2]> {
    let mut v: Vec<[String; 2]> = i["interferences"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| {
            let mut p = [h["a"].as_str().unwrap_or("").to_string(), h["b"].as_str().unwrap_or("").to_string()];
            p.sort();
            p
        })
        .collect();
    v.sort();
    v
}

fn pair_of(a: &str, b: &str) -> [String; 2] {
    [a.to_string(), b.to_string()]
}

/// `against` keeps the pairs with one body in `bodies` and the other in `against`, each pair once
/// and never a body with itself, as `inspect.clearance` does: A and B share 200 mm³, B and C
/// share 200 mm³, A and C are apart, and Far touches nothing.
#[test]
fn against_limits_the_pairs_to_bodies_and_against() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [8.0, 0.0, 0.0]);
    cube(&mut s, "C", 10.0, [16.0, 0.0, 0.0]);
    cube(&mut s, "Far", 10.0, [100.0, 0.0, 0.0]);
    let all = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(hit_pairs(&all), vec![pair_of("A", "B"), pair_of("B", "C")], "{all}");
    for (p, want) in [
        (json!({"bodies": ["A"], "against": ["B", "C"]}), vec![pair_of("A", "B")]),
        (json!({"bodies": ["B"], "against": ["A", "C"]}), vec![pair_of("A", "B"), pair_of("B", "C")]),
        (json!({"bodies": ["A"], "against": ["C"]}), vec![]),
        (json!({"bodies": ["A"], "against": "B"}), vec![pair_of("A", "B")]),
        // Without `bodies`: every body but those in `against`.
        (json!({"against": ["B"]}), vec![pair_of("A", "B"), pair_of("B", "C")]),
        (json!({"against": ["A"]}), vec![pair_of("A", "B")]),
        // A body in both lists pairs with either, and the pair A-B is listed once.
        (json!({"bodies": ["A", "B"], "against": ["B", "C"]}), vec![pair_of("A", "B"), pair_of("B", "C")]),
        (json!({"bodies": ["A", "B"], "against": ["A", "B"]}), vec![pair_of("A", "B")]),
        // An empty `against` pairs nothing; `null` is left out.
        (json!({"against": []}), vec![]),
        (json!({"against": null}), vec![pair_of("A", "B"), pair_of("B", "C")]),
    ] {
        let r = run(&mut s, "inspect.interference", p.clone());
        assert_eq!(hit_pairs(&r), want, "{p}: {r}");
        assert_eq!(r["count"].as_u64(), Some(want.len() as u64), "{p}: {r}");
    }
    // `checked` counts the bodies of `bodies` with `against`.
    let r = run(&mut s, "inspect.interference", json!({"bodies": ["A", "B"], "against": ["C"]}));
    assert_eq!(r["checked"], 2, "{r}");
    // Only the pairs between the two lists are candidates: A-B is left out, B-C stays.
    assert_eq!(r["pairs_candidate"], 1, "{r}");
    // A name that is no body, in `against`, is refused as in `bodies`.
    let e = s.execute("inspect.interference", &json!({"against": ["Nope"]})).unwrap_err().to_string();
    assert!(e.contains("Nope"), "{e}");
    assert!(s.execute("inspect.interference", &json!({"against": 5})).is_err());
}

/// Without `against` and `skip_within` (or with them `null`) the reply is what it was: the same
/// hits in the same order and the same counts.
#[test]
fn without_against_and_skip_within_the_reply_is_unchanged() {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [8.0, 0.0, 0.0]);
    cube(&mut s, "C", 10.0, [16.0, 0.0, 0.0]);
    let plain = run(&mut s, "inspect.interference", json!({}));
    let nulls = run(&mut s, "inspect.interference", json!({"against": null, "skip_within": null}));
    for k in [
        "interferences",
        "count",
        "checked",
        "unchecked",
        "truncated",
        "skipped_pairs",
        "pairs_candidate",
        "pairs_cleared",
        "pairs_intersected",
        "pairs_not_checked",
        "pairs_excluded",
        "budget_exceeded",
    ] {
        assert_eq!(plain[k], nulls[k], "{k}: {plain} against {nulls}");
    }
    assert_eq!(plain["checked"], 3, "{plain}");
    assert_eq!(plain["pairs_candidate"], 2, "{plain}");
}

/// `skip_within` leaves out the pairs inside one component (two bodies made to touch, as the
/// parts of a bought component do) and keeps those between components, as in `inspect.clearance`,
/// also together with `against`.
#[test]
fn skip_within_leaves_out_a_components_own_pairs() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    cube(&mut s, "Plate", 10.0, [-9.5, 0.0, 0.0]);
    let all = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(hit_pairs(&all), vec![pair_of("Housing", "Insert"), pair_of("Housing", "Plate")], "{all}");
    for mode in ["component", "occurrence"] {
        let r = run(&mut s, "inspect.interference", json!({"skip_within": mode}));
        assert_eq!(hit_pairs(&r), vec![pair_of("Housing", "Plate")], "{mode}: {r}");
        assert!((f(&r["interferences"][0]["volume_mm3"]) - 50.0).abs() < 1e-6, "{r}");
        let r = run(&mut s, "inspect.interference", json!({"skip_within": mode, "bodies": ["Housing"], "against": ["Insert", "Plate"]}));
        assert_eq!(hit_pairs(&r), vec![pair_of("Housing", "Plate")], "{mode}: {r}");
    }
    let r = run(&mut s, "inspect.interference", json!({"skip_within": null}));
    assert_eq!(hit_pairs(&r), hit_pairs(&all), "{r}");
    for bad in [json!({"skip_within": "body"}), json!({"skip_within": 1})] {
        assert!(s.execute("inspect.interference", &bad).is_err(), "{bad}");
    }
}

/// Whole-body overlap verification also rejects a fabricated 100%-volume overlap when the smaller
/// body lies inside the larger body's bounding box and partially overlaps it (e.g. a screw whose
/// shank overlaps a tapped hole while its head sits in an empty counterbore pocket): some interior
/// points are `Inside` and others are strictly `Outside`, proving the shared part cannot equal
/// 100% of the screw.
#[test]
fn whole_body_overlap_contradicted_rejects_partial_overlap_claiming_entire_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 16, "corner": [-20, -20, 0], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.1, "height": 16, "base": [0, 0, 0], "operation": "cut", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 6.0, "height": 6, "base": [0, 0, 10], "operation": "cut", "targets": ["Plate"]}));
    // Screw inside Plate's bbox: shank Ø5 (overlaps Ø4.2 tap inside z = 2..10) + head Ø8.5 in empty counterbore (z = 10..15).
    run(&mut s, "solid.cylinder", json!({"radius": 2.5, "height": 8, "base": [0, 0, 2], "operation": "new", "body_name": "Screw"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4.25, "height": 5, "base": [0, 0, 10], "operation": "join", "targets": ["Screw"]}));

    let st = s.world_state().unwrap();
    let plate = &st.body("Plate").unwrap().body;
    let screw = &st.body("Screw").unwrap().body;
    let screw_mass = solidcraft_kernel::measure_mass(screw).unwrap();

    // Fabricated 100% whole-screw overlap is caught by interior-point verification (bbox fits inside Plate).
    let rejected = super::impossible_overlap(&screw_mass, screw, plate);
    assert!(rejected.as_deref().is_some_and(|r| r.contains("interior points classify outside")), "{rejected:?}");
    let rejected_swapped = super::impossible_overlap(&screw_mass, plate, screw);
    assert!(rejected_swapped.as_deref().is_some_and(|r| r.contains("interior points classify outside")), "{rejected_swapped:?}");

    // Genuine partial thread overlap (~15% of screw volume) is accepted untouched.
    let mut partial_mass = screw_mass.clone();
    partial_mass.volume = screw_mass.volume * 0.15;
    assert_eq!(super::impossible_overlap(&partial_mass, screw, plate), None);
}

/// A surface body cutting through a solid is never passed as clear: its pair is listed under
/// `unchecked` as an open body. A closed pair beside it is still intersected.
#[test]
fn a_surface_body_through_a_solid_is_unchecked_not_clear() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [3, -5, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let line = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
    // A closed pair: a second box sharing 5 x 10 x 5 mm with the block, away from the strip.
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [18, -5, 5], "operation": "new", "body_name": "Cube"}));
    let i = run(&mut s, "inspect.interference", json!({}));
    let unchecked = i["unchecked"].as_array().cloned().unwrap_or_default();
    assert!(
        unchecked.iter().any(|u| u["reason"].as_str().is_some_and(|r| r.starts_with("open body")) && u["b"].is_string()),
        "the strip through the block must be reported, not cleared: {i}"
    );
    assert_eq!(i["count"], 1, "{i}");
    assert!(i["pairs_intersected"].as_u64().unwrap_or(0) >= 1, "{i}");
    let got = f(&i["interferences"][0]["volume_mm3"]);
    assert!((got - 250.0).abs() < 1e-3 * 250.0, "{got}: {i}");
}

/// A box moved into another (#overlap check): the step's delta hints the check of the moved box
/// against the rest, and the check names both boxes with the shared 5 mm cube, where it is and
/// that nothing says it is meant to be there. Declared with a reason it is intended from then on,
/// and so is a pair a Combine takes, wherever the Combine stands.
#[test]
fn a_box_moved_into_another_is_hinted_named_and_told_unintended() {
    use crate::step_delta::StepState;
    let mut s = Session::default();
    cube(&mut s, "Box1", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Box2", 10.0, [20.0, 0.0, 0.0]);
    let before = StepState::take(&s, None);
    run(&mut s, "solid.move", json!({"bodies": ["Box2"], "translate": [-15, 5, 5]}));
    let delta = before.delta(&StepState::take(&s, Some(&before)));
    assert_eq!(
        delta["hint"],
        r#"Box2 was added or moved; pictures cannot show whether parts overlap: check fit with inspect.interference {"against":"*","bodies":["Box2"]}"#,
        "{delta}"
    );

    let i = run(&mut s, "inspect.interference", json!({"bodies": ["Box2"], "against": "*"}));
    assert_eq!(hit_pairs(&i), vec![pair_of("Box1", "Box2")], "{i}");
    let hit = &i["interferences"][0];
    assert!((f(&hit["volume_mm3"]) - 125.0).abs() < 1e-6, "5 x 5 x 5 mm: {hit}");
    for (k, want) in [7.5, 7.5, 7.5].into_iter().enumerate() {
        assert!((f(&hit["center"][k]) - want).abs() < 1e-6, "{hit}");
    }
    assert_eq!(hit["intent"], "unintended", "{hit}");
    // The whole design says the same.
    assert_eq!(run(&mut s, "inspect.interference", json!({}))["interferences"][0]["intent"], "unintended");

    // Declared with a reason: left out of this call as any excluded pair, intended from then on.
    let declared = run(&mut s, "inspect.interference", json!({"exclude_pairs": [["Box2", "Box1", "press fit of the bush"]]}));
    assert_eq!((declared["count"].as_u64(), declared["pairs_excluded"].as_u64()), (Some(0), Some(1)), "{declared}");
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["interferences"][0]["intent"], "intended: declared (press fit of the bush)", "{i}");
    for bad in [json!([["Box1", "Box2", ""]]), json!([["Box1", "Box2", 3]]), json!([["Box1", "Box2", "x", "y"]])] {
        assert!(s.execute("inspect.interference", &json!({"exclude_pairs": bad})).is_err(), "{bad}");
    }

    // A Combine that keeps its tool takes both boxes: their overlap is the one it joins.
    let mut s = Session::default();
    cube(&mut s, "Box1", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Box2", 10.0, [5.0, 5.0, 5.0]);
    cube(&mut s, "Box3", 10.0, [12.0, 12.0, 12.0]);
    run(&mut s, "solid.combine", json!({"operation": "join", "target": "Box1", "tools": ["Box2"], "keep_tools": true}));
    let i = run(&mut s, "inspect.interference", json!({}));
    let intents: Vec<(String, String)> = i["interferences"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|h| {
            let mut p = [h["a"].as_str().unwrap_or("").to_string(), h["b"].as_str().unwrap_or("").to_string()];
            p.sort();
            (p.join("+"), h["intent"].as_str().unwrap_or("").to_string())
        })
        .collect();
    assert!(intents.contains(&("Box1+Box2".into(), "intended: combined by Combine1".into())), "{i}");
    assert!(intents.contains(&("Box2+Box3".into(), "unintended".into())), "{i}");
}
