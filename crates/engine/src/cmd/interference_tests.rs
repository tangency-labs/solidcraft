//! `inspect.interference`: the contact pre-filter, the bodies it must not clear, the budget, and
//! the pairs it keeps from one call to the next.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Aabb3;
use solidcraft_kernel::api::FacePlay;
use solidcraft_kernel::profile::KernelTimes;

use super::{
    Answer, DEFAULT_BUDGET_S, DeclaredOverlap, Intents, Job, MAX_BUDGET_S, MAX_CACHED, MAX_INTERFERENCE_PAIRS, MESH_NOT_CHECKED, MassSlot,
    OPEN_BODY_NOT_CHECKED, Outcome, SLOWEST, Side, excluded_pairs, intent_text, round_ms, run_jobs,
};
use crate::params::{bad, num, string_list};
use crate::schema::clearance::Unchecked;
use crate::schema::interference::{InterferenceResult, PairTime, PlacedOverlap, PlacedUnchecked};
use crate::{Result, Session};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// Curved bodies whose boxes overlap but which stay apart are cleared by their exact contact
/// test: no boolean runs. Two cylinders on a diagonal (centres 12.7 mm apart, radii 5), and a torus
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
    let lens = 2.0 * r * r * (d / (2.0 * r)).det_acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    let got = f(&i["interferences"][0]["volume_mm3"]);
    assert!((got - 10.0 * lens).abs() < 1e-3 * 10.0 * lens, "{got} against {}: {i}", 10.0 * lens);
}

/// A body wholly inside another has a boundary that never meets the other's: it is still
/// intersected, and its whole volume is the overlap.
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
/// are not nested and the boundaries never meet, but a point of the inner piece's faces is inside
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

/// #31930: a 30 m rod cuts 0.01 mm into the top of a 60 m plate. The small
/// circular segment along the rod shares about 4,000 mm³ with the plate,
/// below the plate's volume threshold of about 440,000 mm³.
#[test]
fn the_rod_sunk_into_a_large_plate_is_counted_below_threshold() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.box",
        json!({
            "length": 60000, "width": 40000, "height": 25000, "corner": [0, 0, 0],
            "operation": "new", "name": "A", "body_name": "A"
        }),
    );
    run(
        &mut s,
        "solid.cylinder",
        json!({
            "radius": 5000, "height": 30000, "base": [15000, 20000, 29999.99], "axis": [1, 0, 0],
            "operation": "new", "name": "B", "body_name": "B"
        }),
    );
    let result = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(result["count"], 0, "{result}");
    assert_eq!(result["unchecked"], json!([]), "{result}");
    assert_eq!(result["pairs_below_threshold"], 1, "{result}");
}

/// #31930: for a 2000 mm cube the volume threshold is 1e-9 × (2000√3)³ ≈ 41.6 mm³.
/// A shared corner of side 0.5 mm (0.125 mm³) falls below it, one of side 5 mm (125 mm³)
/// counts as interference, and touching or separated cubes share no volume at all.
#[test]
fn positive_overlaps_below_the_threshold_are_counted_separately_even_when_cached() {
    for (corner, small, hits) in [([1999.5; 3], 1, 0), ([1995.0; 3], 0, 1), ([2000.0, 0.0, 0.0], 0, 0), ([2001.0; 3], 0, 0)] {
        let mut s = Session::default();
        cube(&mut s, "A", 2000.0, [0.0; 3]);
        cube(&mut s, "B", 2000.0, corner);
        let first = run(&mut s, "inspect.interference", json!({}));
        assert_eq!(first["count"], hits, "{corner:?}: {first}");
        assert_eq!(first["unchecked"], json!([]), "{corner:?}: {first}");
        assert_eq!(first["pairs_below_threshold"], small, "{corner:?}: {first}");
        let (again, work) = cost(&mut s, &json!({}));
        assert_eq!(work, (0, 0), "{corner:?}");
        assert_eq!(answer(&again), answer(&first), "{corner:?}");
    }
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
    assert_eq!(env["pairs_below_threshold"], 0, "{env}");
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
    let whole = super::overlap_out_of_bounds(599_000.0, &plate_box, plate, pin, FacePlay::default()).unwrap_or_default();
    assert!(whole.contains("more than the smaller body"), "{whole}");
    let outside =
        super::overlap_out_of_bounds(500.0, &bounds([90.0, 46.0, 10.0], [104.0, 54.0, 30.0]), plate, pin, FacePlay::default()).unwrap_or_default();
    assert!(outside.contains("reaches outside"), "{outside}");
    assert_eq!(super::overlap_out_of_bounds(200.0, &bounds([96.0, 46.0, 25.0], [104.0, 54.0, 30.0]), plate, pin, FacePlay::default()), None);
    // The pin entirely inside the plate shares all of itself: that is the smaller body, not more.
    assert_eq!(super::overlap_out_of_bounds(1005.3, &pin_box, plate, pin, FacePlay::default()), None);
}

/// `[length, width, height, corner]` of a block, as a STEP file that states an accuracy of 0.01 mm
/// gives it: written by the app and read back, only the accuracy in the text changed.
fn insert_block_accurate_to_a_hundredth(s: &mut Session, dir: &std::path::Path, name: &str, (size, corner): ([f64; 3], [f64; 3])) {
    let path = dir.join(format!("{name}.step"));
    let mut made = Session::default();
    let block = json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner, "body_name": name});
    run(&mut made, "solid.box", block);
    run(&mut made, "file.export_step", json!({"path": path.to_str().unwrap()}));
    let text = std::fs::read_to_string(&path).unwrap();
    let (before, rest) = text.split_once("UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(").unwrap();
    let (_, after) = rest.split_once(')').unwrap();
    std::fs::write(&path, format!("{before}UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.01){after}")).unwrap();
    run(s, "file.insert_step", json!({"path": path.to_str().unwrap(), "flatten": true, "link": false}));
}

/// Two faces closer together than the bodies' tolerance are one to the boolean, which keeps the one
/// or the other (#26678). Blocks 0.1 mm into each other whose ends lie 0.0004 mm apart, and a
/// plate that ends 0.0004 mm inside a block, from files accurate to 0.01 mm: what they share stands
/// that much proud of a body's box, or is that much larger than the plate, and is still theirs.
#[test]
fn blocks_whose_faces_lie_within_their_files_accuracy_are_checked() {
    let dir = std::env::temp_dir().join(format!("solidcraft-interference-accuracy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let block = ([5.0, 20.0, 5.0], [-5.0, 0.0, 0.0]);
    let apart = 0.0004;
    let beside = ([3.0, 20.0, 5.0], [-0.1, -apart, 0.0]);
    let within = ([0.1, 20.0 - 2.0 * apart, 5.0 - 2.0 * apart], [-1.0, apart, apart]);
    for other in [beside, within] {
        for order in [["Block", "Other"], ["Other", "Block"]] {
            let mut s = Session::default();
            for name in order {
                insert_block_accurate_to_a_hundredth(&mut s, &dir, name, if name == "Block" { block } else { other });
            }
            let i = run(&mut s, "inspect.interference", json!({}));
            assert_eq!(i["unchecked"], json!([]), "{other:?} {order:?}: {i}");
            assert_eq!(i["count"], 1, "{other:?} {order:?}: {i}");
            // 0.1 x 20 x 5 mm, less at most the 0.0004 mm on each of four sides.
            let got = f(&i["interferences"][0]["volume_mm3"]);
            assert!((got - 10.0).abs() < 0.1 * 50.0 * apart + 1e-9, "{other:?} {order:?}: {got}");

            // What can't be theirs is still said to be a misreading, whatever the files' accuracy.
            let st = s.world_state().unwrap();
            let (a, b) = (&st.body(order[0]).unwrap().body, &st.body(order[1]).unwrap().body);
            assert!(a.tolerance().max(b.tolerance()) >= apart, "the files' accuracy is not read: {} {}", a.tolerance(), b.tolerance());
            let whole = solidcraft_kernel::measure_mass(&st.body("Block").unwrap().body).unwrap();
            let why = super::impossible_overlap(&whole, a, b).unwrap_or_default();
            assert!(why.contains("the boolean misread this pair"), "{other:?} {order:?}: {why}");
            let mut past = solidcraft_kernel::measure_mass(&st.body("Other").unwrap().body).unwrap();
            past.volume = 5.0;
            past.bbox = a.exact_bounds().unwrap().intersection(&b.exact_bounds().unwrap());
            assert_eq!(super::impossible_overlap(&past, a, b), None);
            past.bbox.max.y += 0.03;
            for why in [super::impossible_overlap(&past, a, b), super::unchecked_overlap_invalid(&past, a, b)] {
                assert!(why.as_deref().is_some_and(|w| w.contains("reaches outside")), "{other:?} {order:?}: {why:?}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A body so loose that its tolerance is as large as the overlap does not excuse a part that is not
/// theirs: at most a tenth of what the bodies share is taken for play, and none without a tolerance.
#[test]
fn a_loose_body_excuses_no_more_than_a_tenth_of_the_overlap() {
    use solidcraft_kernel::api::record::Vec3;
    let bounds = |x: f64| Aabb3 { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(x, 10.0, 10.0) };
    let (block, pin) = ((1000.0, &bounds(10.0)), (100.0, &bounds(1.0)));
    let refused = |volume: f64, x: f64, play: FacePlay| super::overlap_out_of_bounds(volume, &bounds(x), block, pin, play).is_some();
    let loose = FacePlay::new(220.0, [1.0, 0.00008]);
    assert!(!refused(100.0, 1.09, loose) && !refused(109.0, 1.0, loose));
    assert!(refused(100.0, 1.11, loose) && refused(111.0, 1.0, loose));
    for none in [FacePlay::new(220.0, [f64::NAN, f64::INFINITY]), FacePlay::new(220.0, [0.0, -1.0]), FacePlay::default()] {
        assert!(refused(100.0, 1.001, none) && refused(100.1, 1.0, none) && !refused(100.0, 1.0, none));
    }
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
    let meas = |volume: f64, bbox: Aabb3| MassMeasure {
        volume,
        area: 100.0,
        centroid: bbox.center(),
        bbox,
        inertia: None,
        measured_by: "smlib",
        notes: Vec::new(),
    };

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
        inertia: None,
        measured_by: "smlib",
        notes: Vec::new(),
    };

    let box_a = bounds([0.0, 0.0, 0.0], [100.0, 100.0, 100.0]);
    let box_b = bounds([80.0, 0.0, 0.0], [180.0, 100.0, 100.0]);
    let (op_a, op_b) = ((1_000_000.0, &box_a), (1_000_000.0, &box_b));
    let shared_box = bounds([80.0, 10.0, 10.0], [90.0, 20.0, 20.0]);

    // Valid overlap inside both operands and inside its own 10 x 10 x 10 = 1000 mm³ box.
    let good = meas(650.0, 420.0, [85.0, 15.0, 15.0], shared_box);
    assert_eq!(super::unchecked_overlap_out_of_bounds(&good, op_a, op_b, FacePlay::default()), None);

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
        assert!(super::unchecked_overlap_out_of_bounds(&m, op_a, op_b, FacePlay::default()).is_some(), "{label} must be rejected");
    }

    // Invalid operand measurements also reject the unchecked overlap.
    assert!(super::unchecked_overlap_out_of_bounds(&good, (0.0, &box_a), op_b, FacePlay::default()).is_some());
    assert!(super::unchecked_overlap_out_of_bounds(&good, op_a, (-10.0, &box_b), FacePlay::default()).is_some());
    assert!(super::unchecked_overlap_out_of_bounds(&good, (1_000_000.0, &Aabb3::EMPTY), op_b, FacePlay::default()).is_some());

    // A small operand paired with a huge operand must scale volume, AABB, and centroid slack to
    // the small operand / overlap box rather than the huge operand's diagonal.
    let huge_box = bounds([0.0, 0.0, 0.0], [1_000.0, 1_000.0, 1_000.0]);
    let tiny_box = bounds([500.0, 500.0, 500.0], [501.0, 501.0, 501.0]);
    let (huge, tiny) = ((1_000_000_000.0, &huge_box), (1.0, &tiny_box));
    assert_eq!(super::unchecked_overlap_out_of_bounds(&meas(0.5, 4.0, [500.5, 500.5, 500.5], tiny_box), huge, tiny, FacePlay::default()), None);
    assert_eq!(super::unchecked_overlap_out_of_bounds(&meas(1.0, 6.0, [500.5, 500.5, 500.5], tiny_box), huge, tiny, FacePlay::default()), None);
    for (label, m) in [
        ("2 mm³ against 1 mm³ tiny operand", meas(2.0, 6.0, [500.5, 500.5, 500.5], tiny_box)),
        ("0.5 mm³ inside 0.125 mm³ overlap box", meas(0.5, 1.5, [500.25, 500.25, 500.25], bounds([500.0, 500.0, 500.0], [500.5, 500.5, 500.5]))),
        ("bbox 0.001 mm outside tiny overlap", meas(0.5, 4.0, [500.5, 500.5, 500.5], bounds([499.999, 500.0, 500.0], [501.0, 501.0, 501.0]))),
        ("centroid 0.001 mm outside tiny overlap box", meas(0.5, 4.0, [501.001, 500.5, 500.5], tiny_box)),
    ] {
        assert!(super::unchecked_overlap_out_of_bounds(&m, huge, tiny, FacePlay::default()).is_some(), "{label} must be rejected");
    }
    let far_box = bounds([2_000.0, 0.0, 0.0], [2_001.0, 1.0, 1.0]);
    assert!(
        super::unchecked_overlap_out_of_bounds(&meas(0.5, 4.0, [500.5, 500.5, 500.5], tiny_box), huge, (1.0, &far_box), FacePlay::default())
            .is_some(),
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
        inertia: None,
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

/// A nut seated in its hole: the checked boolean in one order hands back a shared part of
/// 2 155 723.881 mm³ for a 244.652 mm³ nut (a misread), the other order reads the 0.005 mm³ fit.
/// The misread no longer ends the pair as not checked: the other order is tried, and its sound
/// answer is the pair's. A pair no order reads soundly stays not checked, with the misread named.
#[test]
fn a_misread_order_falls_through_to_the_other_order() {
    use std::cell::Cell;

    use solidcraft_geom::Aabb3;
    use solidcraft_kernel::api::record::Vec3;
    use solidcraft_kernel::{KernelError, MassMeasure};

    const NUT: f64 = 244.652;
    const MISREAD: f64 = 2_155_723.881;
    const FIT: f64 = 0.005;
    let measure = |&v: &f64| -> solidcraft_kernel::Result<MassMeasure> {
        Ok(MassMeasure {
            volume: v,
            area: 1.0,
            centroid: Vec3::new(5.0, 5.0, 5.0),
            bbox: Aabb3 { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(10.0, 10.0, 10.0) },
            inertia: None,
            measured_by: "smlib",
            notes: Vec::new(),
        })
    };
    let bounds = |m: &MassMeasure| -> Option<String> {
        (m.volume > NUT).then(|| format!("not checked: the shared part measured {:.3} mm³, more than the smaller body's {NUT:.3} mm³", m.volume))
    };
    let result_only_err = || KernelError::Failed("SMLib boolean: SMLib's check refuses the result: 9 failed tests:\nSmFace::Test #33".into());
    let op_err = || KernelError::Failed("SMLib boolean: operation: relate conflict".into());

    // 1. (a, b) misreads, (b, a) reads the fit: the fit is measured.
    let calls = Cell::new(0usize);
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| {
            calls.set(calls.get() + 1);
            Ok::<_, KernelError>(Some(if swapped { FIT } else { MISREAD }))
        },
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert_eq!(calls.get(), 2, "the other order must be tried after a misread: {got:?}");
    assert!(matches!(&got, super::OverlapOutcome::Measured(m) if (m.volume - FIT).abs() < 1e-12), "{got:?}");

    // 2. Both orders misread: not checked, with the misread named, never an overlap.
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| Ok::<_, KernelError>(Some(MISREAD)),
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(matches!(&got, super::OverlapOutcome::Unchecked { reason, measure_distance: false } if reason.contains("244.652 mm³")), "{got:?}");

    // 3. A misread, then an empty answer: one opinion against another, still not checked...
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| Ok::<_, KernelError>((!swapped).then_some(MISREAD)),
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(matches!(&got, super::OverlapOutcome::Unchecked { reason, .. } if reason.contains("more than the smaller body")), "{got:?}");
    // ...unless the interiors are certified disjoint.
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| Ok::<_, KernelError>((!swapped).then_some(MISREAD)),
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || true,
        is_cancelled: || false,
    });
    assert!(matches!(got, super::OverlapOutcome::Empty), "{got:?}");

    // 4. A misread, then SMLib's check alone refuses the other order's part: that order's
    //    sanity-checked measurement is taken; the misread order is never re-run unchecked.
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| if swapped { Err(result_only_err()) } else { Ok(Some(MISREAD)) },
        run_unchecked: |swapped: bool| {
            assert!(swapped, "only the refused order is re-run unchecked");
            Ok(Some(FIT))
        },
        measure,
        check_checked_bounds: bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(matches!(&got, super::OverlapOutcome::Measured(m) if (m.volume - FIT).abs() < 1e-12), "{got:?}");

    // 5. A failed order, then a misread: not checked, the misread named.
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| if swapped { Ok(Some(MISREAD)) } else { Err(op_err()) },
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > 0.0,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(
        matches!(&got, super::OverlapOutcome::Unchecked { reason, measure_distance: false } if reason.contains("more than the smaller body")),
        "{got:?}"
    );

    // 6. As `inspect.interference` runs it, the bounds check skips parts under the pair's noise
    //    floor. A misread, then a part under that floor (never checked): not checked, the misread
    //    named, never clear. With no misread, such a part is measured as before.
    const FLOOR: f64 = 0.01;
    let floored_bounds = |m: &MassMeasure| (m.volume > FLOOR).then(|| bounds(m)).flatten();
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |swapped: bool| Ok::<_, KernelError>(Some(if swapped { FIT } else { MISREAD })),
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: floored_bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > FLOOR,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(
        matches!(&got, super::OverlapOutcome::Unchecked { reason, measure_distance: false } if reason.contains("more than the smaller body")),
        "{got:?}"
    );
    let got = super::resolve_overlap_with(super::OverlapOps {
        run_checked: |_| Ok::<_, KernelError>(Some(FIT)),
        run_unchecked: |_| Ok(None),
        measure,
        check_checked_bounds: floored_bounds,
        check_unchecked_bounds: |_: &MassMeasure| None,
        accept_unchecked_volume: |v| v > FLOOR,
        is_disjoint: || false,
        is_cancelled: || false,
    });
    assert!(matches!(&got, super::OverlapOutcome::Measured(m) if (m.volume - FIT).abs() < 1e-12), "{got:?}");

    // 7. The same from the re-framed retries: after a misread and an empty answer, a re-framed
    //    part under the floor is no answer either.
    let got = super::resolve_overlap_with_reframed(
        super::OverlapOps {
            run_checked: |swapped: bool| Ok::<_, KernelError>((!swapped).then_some(MISREAD)),
            run_unchecked: |_| Ok(None),
            measure,
            check_checked_bounds: floored_bounds,
            check_unchecked_bounds: |_: &MassMeasure| None,
            accept_unchecked_volume: |v| v > FLOOR,
            is_disjoint: || false,
            is_cancelled: || false,
        },
        || super::super::clearance::ReframedIntersect::Overlap(measure(&FIT).unwrap()),
    );
    assert!(
        matches!(&got, super::OverlapOutcome::Unchecked { reason, measure_distance: false } if reason.contains("more than the smaller body")),
        "{got:?}"
    );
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
        "pairs_below_threshold",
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

/// A hollow tube (Ø20 / Ø16, 40 long) seated in an annular groove of a
/// housing, around the housing's pin (0.2 mm clear on both sides), its box inside the housing's.
/// A shared part claimed equal to the whole tube is refused: the tube's centre and box quarter
/// points all lie in its own hole, so they can't tell; points in its walls classify outside the
/// housing. The same tube embedded in a solid block is a genuine whole-tube overlap and stands.
#[test]
fn whole_body_overlap_of_a_hollow_tube_is_checked_in_its_walls() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 50, "corner": [-20, -20, 0], "operation": "new", "body_name": "Housing"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10.2, "height": 46, "base": [0, 0, 5], "operation": "cut", "targets": ["Housing"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 7.8, "height": 45, "base": [0, 0, 5], "operation": "join", "targets": ["Housing"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 8], "operation": "new", "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 42, "base": [0, 0, 7], "operation": "cut", "targets": ["Tube"]}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 50, "corner": [-20, -20, 0], "operation": "new", "body_name": "Solid"}));

    let i = run(&mut s, "inspect.interference", json!({"bodies": ["Tube", "Housing"]}));
    assert_eq!(i["count"], 0, "{i}");
    let embedded = run(&mut s, "inspect.interference", json!({"bodies": ["Tube", "Solid"]}));
    assert_eq!(embedded["count"], 1, "{embedded}");

    let st = s.world_state().unwrap();
    let housing = &st.body("Housing").unwrap().body;
    let solid = &st.body("Solid").unwrap().body;
    let tube = &st.body("Tube").unwrap().body;
    let tube_mass = solidcraft_kernel::measure_mass(tube).unwrap();
    let want = std::f64::consts::PI * (100.0 - 64.0) * 40.0;
    assert!((tube_mass.volume - want).abs() < 1e-3 * want, "{}", tube_mass.volume);

    let refused = |r: &Option<String>| r.as_deref().is_some_and(|r| r.contains("interior points classify outside"));
    let rejected = super::impossible_overlap(&tube_mass, tube, housing);
    assert!(refused(&rejected), "{rejected:?}");
    let rejected_swapped = super::impossible_overlap(&tube_mass, housing, tube);
    assert!(refused(&rejected_swapped), "{rejected_swapped:?}");
    let rejected_unchecked = super::unchecked_overlap_invalid(&tube_mass, tube, housing);
    assert!(refused(&rejected_unchecked), "{rejected_unchecked:?}");

    assert_eq!(super::impossible_overlap(&tube_mass, tube, solid), None);
    assert_eq!(super::unchecked_overlap_invalid(&tube_mass, tube, solid), None);
    assert!((f(&embedded["interferences"][0]["volume_mm3"]) - tube_mass.volume).abs() < 1e-4 * want, "{embedded}");
}

/// A genuine near-whole overlap (>= 99.99% of the smaller body) with a tiny protrusion poking out
/// of the other body must be measured normally, not refused as a boolean misread: a 10 mm cube
/// with a 1 x 0.1 x 0.1 mm stem inside a box covering the cube and not the stem shares 1000 of
/// 1000.01 mm³. Even though the stem's input-body material probes classify outside the box, they
/// do not contradict the genuine 1000 mm³ overlap.
#[test]
fn near_whole_overlap_with_protruding_stem_is_measured_not_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "StemCube"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 1, "width": 0.1, "height": 0.1, "corner": [10, 4.95, 4.95], "operation": "join", "targets": ["StemCube"]}),
    );
    run(&mut s, "solid.box", json!({"length": 11, "width": 12, "height": 12, "corner": [-1, -1, -1], "operation": "new", "body_name": "Cover"}));

    let i = run(&mut s, "inspect.interference", json!({"bodies": ["StemCube", "Cover"]}));
    assert_eq!(i["count"], 1, "{i}");
    assert_eq!(i["unchecked"], json!([]), "{i}");
    let got = f(&i["interferences"][0]["volume_mm3"]);
    assert!((got - 1000.0).abs() < 1e-3, "expected ~1000 mm³ overlap, got {got}: {i}");

    let st = s.world_state().unwrap();
    let stem_cube = &st.body("StemCube").unwrap().body;
    let cover = &st.body("Cover").unwrap().body;
    let probes = stem_cube.material_points(super::WHOLE_BODY_PROBE_FACES).unwrap();
    let classes = cover.classify_points(&probes).unwrap();
    assert!(classes.contains(&solidcraft_kernel::PointClass::Outside), "stem probes should classify outside Cover: {classes:?}");

    let shared = solidcraft_kernel::boolean(stem_cube, cover, solidcraft_kernel::BoolOp::Intersect).unwrap().unwrap();
    let shared_mass = solidcraft_kernel::measure_mass(&shared).unwrap();
    assert_eq!(super::impossible_overlap(&shared_mass, stem_cube, cover), None);
    assert_eq!(super::impossible_overlap(&shared_mass, cover, stem_cube), None);
    assert_eq!(super::unchecked_overlap_invalid(&shared_mass, stem_cube, cover), None);
}

#[cfg(feature = "solidcore")]
/// A small body with a large tolerance (box diagonal under `1e4 * tol`) must never be silently
/// accepted when a whole-body overlap is claimed: when a tolerance-sized step still finds material
/// points, a false whole-body claim against a pocketed housing is refused; when the body is
/// smaller than its own tolerance so no material point can be taken, both gates report "not
/// checked" instead of `None`.
#[test]
fn whole_body_overlap_with_high_tolerance_small_body_is_never_silently_accepted() {
    use solidcraft_kernel::api::record::Vec3;

    // 1) 1 mm cube with tolerance 1e-2 (diag ~1.73 < 1e4 * tol = 100) inside a pocket of Housing.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -5], "operation": "new", "body_name": "Housing"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [-1, -1, -1], "operation": "cut", "targets": ["Housing"]}));
    let st = s.world_state().unwrap();
    let housing = &st.body("Housing").unwrap().body;

    let with_tolerance = |body: &solidcraft_kernel::Body, tol: f64| {
        let mut rec = body.record().clone();
        rec.tolerance = tol;
        for e in &mut rec.edges {
            e.tolerance = tol;
        }
        for v in &mut rec.vertices {
            v.tolerance = tol;
        }
        solidcraft_kernel::Body::from_record(rec).unwrap()
    };

    let base_small = solidcraft_kernel::box_solid(Vec3::new(-0.5, -0.5, -0.5), Vec3::new(0.5, 0.5, 0.5)).unwrap();
    let small = with_tolerance(&base_small, 1e-2);
    let small_mass = solidcraft_kernel::measure_mass(&small).unwrap();
    assert!(!small.material_points(super::WHOLE_BODY_PROBE_FACES).unwrap().is_empty());

    let refused_checked = super::impossible_overlap(&small_mass, &small, housing);
    assert!(refused_checked.as_deref().is_some_and(|r| r.starts_with("not checked:")), "{refused_checked:?}");
    let refused_unchecked = super::unchecked_overlap_invalid(&small_mass, &small, housing);
    assert!(refused_unchecked.as_deref().is_some_and(|r| r.starts_with("not checked:")), "{refused_unchecked:?}");

    // 2) Sub-tolerance 0.005 mm cube with tolerance 1e-2: no material point can be sampled, so a
    //    claimed whole-body overlap must report "not checked", never `None`.
    let base_tiny = solidcraft_kernel::box_solid(Vec3::new(-0.0025, -0.0025, -0.0025), Vec3::new(0.0025, 0.0025, 0.0025)).unwrap();
    let tiny = with_tolerance(&base_tiny, 1e-2);
    let tiny_mass = solidcraft_kernel::measure_mass(&tiny).unwrap();
    assert!(tiny.material_points(super::WHOLE_BODY_PROBE_FACES).unwrap().is_empty());

    let unchecked_checked = super::impossible_overlap(&tiny_mass, &tiny, housing);
    assert!(unchecked_checked.as_deref().is_some_and(|r| r.starts_with("not checked:") && r.contains("no material point")), "{unchecked_checked:?}");
    let unchecked_fallback = super::unchecked_overlap_invalid(&tiny_mass, &tiny, housing);
    assert!(
        unchecked_fallback.as_deref().is_some_and(|r| r.starts_with("not checked:") && r.contains("no material point")),
        "{unchecked_fallback:?}"
    );
}

#[test]
fn a_surface_pair_left_by_the_budget_is_listed_not_checked() {
    let mut s = Session::default();
    cube(&mut s, "Box", 10.0, [0.0, 0.0, 0.0]);
    run(&mut s, "surface.patch", json!({"edges": [[5, 0, 10], [10, 5, 10], [5, 10, 10], [0, 5, 10]], "body": "Box", "body_name": "Lid"}));
    let st = s.world_state().unwrap();
    assert_eq!(st.body("Box").unwrap().body.face_count(), 6);
    assert_eq!(st.body("Lid").unwrap().body.face_count(), 1);

    // The positive limit rounds to a zero Duration, so the pair cannot start contact work.
    let i = run(&mut s, "inspect.interference", json!({"budget_s": 1e-12}));
    assert_eq!(i["pairs_candidate"], 1, "{i}");
    assert_eq!(i["pairs_not_checked"], 1, "{i}");
    assert_eq!(i["budget_exceeded"], true, "{i}");
    let unchecked = i["unchecked"].as_array().unwrap();
    assert_eq!(unchecked.len(), 1, "{i}");
    assert_eq!((&unchecked[0]["a"], &unchecked[0]["b"]), (&json!("Box"), &json!("Lid")), "{i}");
    assert!(unchecked[0]["reason"].as_str().is_some_and(|r| r.contains("time budget")), "{i}");
    assert_eq!(kept(&s), 0, "the timed-out contact cannot be reused");

    // A later call can finish the contact test and report its open-body result.
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["pairs_not_checked"], 0, "{i}");
    assert_eq!(i["budget_exceeded"], false, "{i}");
    assert_eq!(i["unchecked"][0]["reason"], OPEN_BODY_NOT_CHECKED, "{i}");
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

// `inspect.interference` lets go of the kernel forms it makes, as `inspect.clearance` does: the
// exact box of a body placed with a turn is measured on its SMLib form, which the body kept until
// the scene changed.
//
// Bench: `cargo test -p solidcraft-engine --lib cmd::interference::tests::turned_bodies_kernel_forms_bench -- --ignored --nocapture`.

/// A 20 x 20 x 6 mm plate with four holes as the part `Plate`, placed `cols` x `rows` times turned
/// 30 degrees about Z: 21 mm apart along X, where neighbours overlap, and 24 mm apart along Y,
/// where only their boxes meet.
fn turned_plates(cols: usize, rows: usize) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 6, "corner": [0, 0, 0], "body_name": "Plate"}));
    for at in [[5, 5], [15, 5], [5, 15], [15, 15]] {
        run(&mut s, "solid.cylinder", json!({"radius": 2.5, "height": 8, "base": [at[0], at[1], -1], "operation": "cut", "targets": ["Plate"]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    for _ in 1..cols * rows {
        run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [0, 0, 0]}));
    }
    // The cosine and sine of 30 degrees.
    let (c, n) = (0.866_025_403_784_438_6, 0.5);
    let mut doc = (*s.doc).clone();
    assert_eq!(doc.occurrences.len(), cols * rows);
    for (k, o) in doc.occurrences.iter_mut().enumerate() {
        let (x, y) = ((k % cols) as f64 * 21.0, (k / cols) as f64 * 24.0);
        o.transform = [[c, n, 0.0, 0.0], [-n, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, 0.0, 1.0]];
    }
    Session::new(solidcraft_doc::format::read(&doc.to_json()).unwrap())
}

#[cfg(feature = "solidcore")]
/// The bodies of the scene that keep a kernel form.
fn holding_forms(s: &Session) -> Vec<String> {
    s.world_state().unwrap().bodies.iter().filter(|b| b.body.holds_kernel_form()).map(|b| b.name.clone()).collect()
}

#[cfg(feature = "solidcore")]
/// A call keeps none of the kernel forms it makes, but a form a body held before stays; its reply
/// is the one of the handler that kept them, to the bit, and so is the reply of a call that makes
/// the forms again.
#[test]
fn turned_bodies_keep_no_kernel_form_and_answer_the_same() {
    let p = json!({});
    let mut s = turned_plates(3, 2);
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 6);
    let warm = world.bodies[0].name.clone();
    assert_eq!(holding_forms(&s), Vec::<String>::new(), "the bodies start without a kernel form");
    // (A measure of a placed copy keeps none, #26513; the check of the form does.)
    world.bodies[0].body.native_form_check().unwrap();
    assert_eq!(holding_forms(&s), vec![warm.clone()]);

    let first = now(&mut s, &p);
    let reference = old(&mut turned_plates(3, 2), &p);
    assert_eq!(answer(&first), answer(&reference));
    assert_eq!(first["count"].as_u64(), Some(4), "{first}");
    assert_eq!(holding_forms(&s), vec![warm], "only the form held before the call is kept");

    // Without the pairs it kept, the call checks them again on forms made afresh.
    if let Ok(mut cache) = s.interference_cache.lock() {
        cache.clear();
    }
    assert_eq!(answer(&now(&mut s, &p)), answer(&reference));
}

/// The resident memory of this process (KiB), 0 where it cannot be read.
fn rss_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status.lines().find_map(|l| l.strip_prefix("VmRSS:")).and_then(|v| v.split_whitespace().next()?.parse().ok()).unwrap_or(0)
}

/// FNV-1a of `text`, to compare replies to the bit across runs.
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(feature = "solidcore")]
/// The kernel forms 48 turned plates keep after a call, and what such forms weigh: once the call
/// is over every form is let go, then made again on this thread, and the resident memory that
/// takes is read (indicative: the allocator does not hand freed memory back, so the release
/// itself shows nothing). The times: `cold_ms` a first call on a scene of its own, kept to the
/// end; `ms` the measured call, on a second scene; `release_ms` letting go after it of the forms
/// the call kept; `remake_ms` making them all again. Run with `-- --ignored --nocapture`.
#[test]
#[ignore]
fn turned_bodies_kernel_forms_bench() {
    let elapsed_ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mut first = turned_plates(8, 6);
    let t = std::time::Instant::now();
    now(&mut first, &json!({}));
    let cold_ms = elapsed_ms(t);
    let mut s = turned_plates(8, 6);
    let bodies = s.world_state().unwrap().bodies.len();
    let held_before = holding_forms(&s).len();
    let rss_before = rss_kib();
    let t = std::time::Instant::now();
    let r = now(&mut s, &json!({}));
    let ms = elapsed_ms(t);
    let held_after = holding_forms(&s).len();
    let rss_after = rss_kib();
    let world = s.world_state().unwrap();
    let t = std::time::Instant::now();
    for b in &world.bodies {
        b.body.release_kernel_form();
    }
    let release_ms = elapsed_ms(t);
    let rss_released = rss_kib();
    let t = std::time::Instant::now();
    for b in &world.bodies {
        assert!(b.body.smlib_refusal().is_none(), "{}", b.name);
    }
    let remake_ms = elapsed_ms(t);
    let forms_kib = rss_kib().saturating_sub(rss_released);
    println!(
        "INTERFERENCE_KERNEL_FORMS bodies={bodies} held_before={held_before} held_after={held_after} overlaps={} intersected={} answer_fnv={:016x} forms_kib={forms_kib} kept_kib={} rss_growth_kib={} cold_ms={cold_ms:.1} ms={ms:.1} release_ms={release_ms:.2} remake_ms={remake_ms:.1}",
        r["count"],
        r["pairs_intersected"],
        fnv(&answer(&r)),
        forms_kib * held_after as u64 / bodies.max(1) as u64,
        rss_after.saturating_sub(rss_before),
    );
    drop(first);
}

// `inspect.interference` keeps the pairs it answered ([`super::PairCache`], #28209): a call after
// one that answered a pair answers it as checking it again would, without the pair's contact
// test or boolean. The handler as it was before the cache is kept here as the reference, and
// every reply is compared with its reply, timings aside.
//
// Bench: `cargo test -p solidcraft-engine --lib cmd::interference::tests::pair_cache_bench -- --ignored --nocapture`.

/// `inspect.interference` as it was before [`super::PairCache`] (the reference): every pair's
/// contact test and boolean on every call.
fn old_interference(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.interference";
    let started = web_time::Instant::now();
    let budget_s = match p.get("budget_s") {
        None | Some(Value::Null) => DEFAULT_BUDGET_S,
        Some(_) => match num(p, "budget_s") {
            Some(v) if v > 0.0 && v <= MAX_BUDGET_S => v,
            _ => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {MAX_BUDGET_S}"))),
        },
    };
    let budget = std::time::Duration::from_secs_f64(budget_s);
    let want = string_list(cmd, p, "bodies")?;
    // `against`, as in inspect.clearance: only pairs with one body in `bodies` and the other
    // here. Absent or `null`: every pair of `bodies`. An empty list pairs nothing.
    let against_all = p.get("against").and_then(Value::as_str) == Some(super::AGAINST_ALL);
    let against = if against_all || p.get("against").is_none_or(Value::is_null) { None } else { Some(string_list(cmd, p, "against")?) };
    let skip = crate::cmd::clearance::read_skip_within(p, cmd)?;
    let use_envelopes = crate::cmd::envelopes::use_envelopes(p, cmd)?;
    let ignore_engaged = crate::cmd::thread_engagement::ignore_requested(p, cmd)?;
    let st = s.world_state()?;
    // A name that is no body is refused, as inspect.clearance refuses it. Dropped, a misspelled
    // body was never checked and the answer read as no interference (#9740).
    if let Some(n) = want.iter().chain(against.iter().flatten()).find(|n| st.body(n).is_none()) {
        return Err(bad(cmd, crate::cmd::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    // Component envelopes are left out unless named; with `envelopes`, each stands in for the
    // bodies inside it, a body named inside one meaning it.
    let envelopes = crate::cmd::envelopes::Envelopes::of(s, &st);
    let stand = |names: Vec<String>| -> Vec<String> {
        if use_envelopes { names.iter().map(|n| envelopes.standing_in(n).to_string()).collect() } else { names }
    };
    let want: Vec<String> = stand(want);
    let against: Option<Vec<String>> = if against_all && !want.is_empty() {
        Some(st.bodies.iter().map(|b| b.name.clone()).filter(|n| envelopes.by_default(n, use_envelopes)).collect())
    } else {
        against.map(stand)
    };
    let in_against = |name: &String| against.as_ref().is_some_and(|a| a.contains(name));
    // Without `bodies`, every body but those in `against`; a body named in both is in both.
    let is_subject = |name: &String| {
        if want.is_empty() { envelopes.by_default(name, use_envelopes) && !in_against(name) } else { want.contains(name) }
    };
    let taken = |name: &String| is_subject(name) || in_against(name);
    let (meshes_left, bodies): (Vec<&solidcraft_doc::ModelBody>, Vec<&solidcraft_doc::ModelBody>) =
        st.bodies.iter().filter(|b| taken(&b.name)).partition(|b| b.body.is_mesh());
    // Each body's roles, for `against`.
    let roles: Vec<(bool, bool)> = bodies.iter().map(|b| (is_subject(&b.name), in_against(&b.name))).collect();

    // Prune by bounding boxes first (sort and sweep), so the cost follows the pairs that can
    // touch rather than the square of the body count.
    let body_box = |b: &&solidcraft_doc::ModelBody| b.body.exact_bounds().map(|bb| bb.inflated(2.0 * b.body.tolerance())).unwrap_or(Aabb3::EMPTY);
    let boxes: Vec<Aabb3> = if bodies.len() > 1 {
        solidcraft_kernel::map_on_threads(&bodies, 16, body_box).into_iter().map(|r| r.unwrap_or(Aabb3::EMPTY)).collect()
    } else {
        bodies.iter().map(body_box).collect()
    };
    // Where each body sits (#5963): its occurrence path, for `exclude_pairs` and the reply.
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let path_of = |name: &str| paths.get(name).map_or(&[][..], Vec::as_slice);
    // `against` and `skip_within` as inspect.clearance applies them: with `against`, a pair has
    // one body in `bodies` and the other in `against` (a body in both pairs with either); each
    // unordered pair is listed once, never a body with itself. `skip_within` drops the pairs
    // inside one occurrence or one placed component. Neither given: every pair stays.
    let in_scope = |&(i, j): &(usize, usize)| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return true };
        let paired = against.is_none() || {
            let (ri, rj) = (roles.get(i).copied().unwrap_or_default(), roles.get(j).copied().unwrap_or_default());
            (ri.0 && rj.1) || (rj.0 && ri.1)
        };
        paired && crate::cmd::clearance::skip_keeps_pair(skip, path_of(&a.name), path_of(&b.name))
    };
    // The cap counts only the pairs in scope.
    let (pairs, skipped) = crate::cmd::joints::overlapping_pairs_where(&boxes, MAX_INTERFERENCE_PAIRS, |i, j| in_scope(&(i, j)));
    let excluded = excluded_pairs(s, p, &st, cmd)?;
    // With `envelopes`, a body named in a pair means the envelope standing in for it.
    let matches = |side: &Side, name: &str| match side {
        Side::Body(n) => n == name || (use_envelopes && envelopes.standing_in(n) == name),
        Side::Occurrence(o) => path_of(name).contains(o),
        Side::GoneBody(_) => false,
    };
    let left_out = |i: usize, j: usize| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return false };
        // An envelope around the other body is no finding.
        envelopes.encloses(&a.name, &b.name)
            || excluded.iter().any(|e| (matches(&e.a, &a.name) && matches(&e.b, &b.name)) || (matches(&e.a, &b.name) && matches(&e.b, &a.name)))
    };
    let before = pairs.len();
    let pairs: Vec<(usize, usize)> = pairs.into_iter().filter(|&(i, j)| !left_out(i, j)).collect();
    let pairs_excluded = before - pairs.len();
    let place = |name: &str| crate::cmd::motion::part_place(&s.doc, path_of(name));
    let placed = |u: Unchecked| PlacedUnchecked { a_part: place(&u.a), b_part: u.b.as_deref().map(place), unchecked: u };

    // Then prune by contact: pairs whose boundaries stay apart and neither encloses the other
    // are clear without a boolean.
    // Solids whose faces come near go to the boolean, as the handler sends them.
    let near = super::NearFaces::new(bodies.len());
    let need_exact = solidcraft_kernel::map_with_local_pools(&pairs, usize::MAX, |&(i, j)| match near.contact(&bodies, i, j) {
        super::Contact::Apart => Ok(false),
        super::Contact::Meets | super::Contact::Near => Ok(true),
        super::Contact::Undecided | super::Contact::TimedOut => Err(solidcraft_kernel::KernelError::ContactUndecided("contact undecided".into())),
    });
    let mut jobs = Vec::new();
    let mut cleared = 0usize;
    // Pairs with an open body (a surface body, an open shell): the intersection of solids
    // measures a volume, which such a body does not enclose, so an empty result proves nothing.
    let mut open_pairs: Vec<(String, String)> = Vec::new();
    for (k, (&(i, j), exact)) in pairs.iter().zip(need_exact).enumerate() {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { continue };
        if a.is_surface() || b.is_surface() {
            // Only a pair the exact contact test says does not meet (no triangle contact, no
            // containment either way) is clear.
            if matches!(exact, Ok(false)) {
                cleared += 1;
            } else {
                open_pairs.push((a.name.clone(), b.name.clone()));
            }
            continue;
        }
        if !exact.unwrap_or(true) {
            cleared += 1;
            continue;
        }
        let envelope = envelopes.is_envelope(&a.name) || envelopes.is_envelope(&b.name);
        jobs.push(Job {
            pair: k,
            a_idx: i,
            b_idx: j,
            a: a.body.clone(),
            b: b.body.clone(),
            names: (a.name.clone(), b.name.clone()),
            cost: a.body.face_count().saturating_mul(b.body.face_count()),
            size: if envelope { a.body.size().min(b.body.size()) } else { a.body.size() },
            envelope,
        });
    }
    let intersected = jobs.len();
    jobs.sort_by(|x, y| y.cost.cmp(&x.cost).then(x.pair.cmp(&y.pair)));

    let masses: Arc<[MassSlot]> = (0..bodies.len()).map(|_| OnceLock::new()).collect();
    let left = budget.saturating_sub(started.elapsed());
    let waited = web_time::Instant::now();
    let (done, threads) = run_jobs(jobs, masses, left);
    let waited_ms = waited.elapsed().as_secs_f64() * 1000.0;

    // Mesh bodies are not intersected: say so, rather than let `count: 0` read as "no overlap".
    let mut unchecked: Vec<PlacedUnchecked> = meshes_left
        .iter()
        .map(|b| placed(Unchecked { a: b.name.clone(), b: None, reason: MESH_NOT_CHECKED.to_string(), distance_mm: None, exact: None }))
        .collect();
    for (a, b) in open_pairs {
        unchecked.push(placed(Unchecked { a, b: Some(b), reason: OPEN_BODY_NOT_CHECKED.to_string(), distance_mm: None, exact: None }));
    }
    let (mut hits, mut timed) = (Vec::new(), Vec::new());
    let mut pairs_below_threshold = 0;
    let (mut not_checked, mut boolean_ms, mut tessellate_ms) = (0usize, 0.0, 0.0);
    for ((a, b), d) in done {
        let Some(d) = d else {
            not_checked += 1;
            unchecked.push(placed(Unchecked {
                a,
                b: Some(b),
                reason: format!("not checked: the time budget of {budget_s} s ran out (budget_s)"),
                distance_mm: None,
                exact: None,
            }));
            continue;
        };
        boolean_ms += d.kernel.boolean_ms;
        tessellate_ms += d.kernel.tessellate_ms;
        let time = PairTime {
            a: a.clone(),
            b: b.clone(),
            ms: round_ms(d.ms),
            boolean_ms: round_ms(d.kernel.boolean_ms),
            tessellate_ms: round_ms(d.kernel.tessellate_ms),
        };
        timed.push((d.ms, time));
        match d.outcome {
            Outcome::Hit(overlap) => {
                hits.push(PlacedOverlap { a_part: place(&overlap.a), b_part: place(&overlap.b), overlap, intent: String::new() })
            }
            Outcome::BelowThreshold => pairs_below_threshold += 1,
            Outcome::Clear => {}
            Outcome::Unchecked(reason) => unchecked.push(placed(Unchecked { a, b: Some(b), reason, distance_mm: None, exact: None })),
        }
    }
    // A timing profile of the command (`--profile`) counts the kernel time the workers spent,
    // shared out over the time this thread waited for them (on the calling thread it is counted
    // already).
    if threads > 0 && boolean_ms + tessellate_ms > 0.0 {
        let share = (waited_ms / (boolean_ms + tessellate_ms)).min(1.0);
        solidcraft_kernel::profile::credit(KernelTimes { boolean_ms: boolean_ms * share, tessellate_ms: tessellate_ms * share });
    }
    timed.sort_by(|x, y| y.0.total_cmp(&x.0));
    let slowest: Vec<PairTime> = timed.into_iter().take(SLOWEST).map(|t| t.1).collect();
    // A threaded part in a tapped hole of its own thread is told apart (and left out when asked).
    let mut thread_engagements = Vec::new();
    let thread_index = crate::cmd::thread_engagement::ThreadIndex::new(&st);
    let hits = thread_index.sift(hits, |h| (h.overlap.a.as_str(), h.overlap.b.as_str()), ignore_engaged, &mut thread_engagements);
    let thread_hand_mismatches = thread_index.hand_mismatches(hits.iter().map(|h| (h.overlap.a.as_str(), h.overlap.b.as_str())));
    let declared: Vec<DeclaredOverlap> = excluded.into_iter().filter(|e| e.reason.is_some()).collect();
    let mut hits = hits;
    {
        let intents = Intents::new(s, &st);
        for h in &mut hits {
            h.intent = intent_text(intents.why(&h.overlap.a, &h.overlap.b).as_deref());
        }
    }
    s.declare_overlaps(declared);
    let reply = InterferenceResult {
        count: hits.len(),
        total_volume_mm3: None,
        omitted: None,
        thread_engagements,
        assumed_thread_engagements: Vec::new(),
        thread_hand_mismatches,
        interferences: hits,
        // With `against`, the bodies of `bodies` that were solid, as inspect.clearance counts.
        checked: if against.is_some() { roles.iter().filter(|r| r.0).count() } else { bodies.len() },
        unchecked,
        truncated: skipped > 0,
        skipped_pairs: skipped,
        pairs_candidate: pairs.len(),
        pairs_cleared: cleared,
        pairs_intersected: intersected,
        pairs_below_threshold,
        pairs_not_checked: not_checked,
        pairs_excluded,
        budget_s,
        budget_exceeded: not_checked > 0,
        threads,
        boolean_ms: round_ms(boolean_ms),
        tessellate_ms: round_ms(tessellate_ms),
        slowest,
        ms: round_ms(started.elapsed().as_secs_f64() * 1000.0),
        note: None,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The handler with the cache.
fn now(s: &mut Session, p: &Value) -> Value {
    match super::interference(s, p) {
        Ok(v) => v,
        Err(e) => panic!("{p}: {e}"),
    }
}

/// The handler before the cache.
fn old(s: &mut Session, p: &Value) -> Value {
    match old_interference(s, p) {
        Ok(v) => v,
        Err(e) => panic!("{p}: {e}"),
    }
}

/// The reply without what timing decides (how long things took and the threads the checks ran
/// on), as text, so numbers compare to the bit. `note` goes too: the reference handler is kept
/// as it was before the note, which the handler under test adds when no pair is left to check.
fn answer(v: &Value) -> String {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["ms", "boolean_ms", "tessellate_ms", "slowest", "threads", "note"] {
            o.remove(k);
        }
    }
    v.to_string()
}

/// The contact tests and exact checks the session's calls started so far.
fn work(s: &Session) -> (usize, usize) {
    s.interference_cache.lock().map(|c| c.work).unwrap_or_default()
}

/// The answers the session keeps.
fn kept(s: &Session) -> usize {
    s.interference_cache.lock().map(|c| c.answers.len()).unwrap_or_default()
}

/// What `p` costs on a call: the contact tests and exact checks it starts.
fn cost(s: &mut Session, p: &Value) -> (Value, (usize, usize)) {
    let before = work(s);
    let v = now(s, p);
    let after = work(s);
    (v, (after.0 - before.0, after.1 - before.1))
}

/// The cached handler answers `p` twice as the old one answers it once; the work of each call.
fn same_twice(s: &mut Session, p: &Value) -> ((usize, usize), (usize, usize)) {
    let (first, cold) = cost(s, p);
    let reference = old(s, p);
    let (again, warm) = cost(s, p);
    assert_eq!(answer(&first), answer(&reference), "{p}: first call");
    assert_eq!(answer(&again), answer(&reference), "{p}: repeated call");
    (cold, warm)
}

/// Two pairs that share volume (A and B 500 mm³, B and C 300 mm³) and two cylinders whose boxes
/// overlap but which stay apart (cleared by their contact test).
fn three_cubes_and_two_cylinders() -> Session {
    let mut s = Session::default();
    cube(&mut s, "A", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [5.0, 0.0, 0.0]);
    cube(&mut s, "C", 10.0, [12.0, 0.0, 0.0]);
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [100, 0, 0], "operation": "new", "body_name": "C1"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [109, 9, 0], "operation": "new", "body_name": "C2"}));
    s
}

/// A fixed-seed generator (xorshift64*): every run builds the same scenes.
struct Rng(u64);

impl Rng {
    fn draw(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Whole millimetres in `lo..=hi`, so faces of different bodies meet exactly now and then.
    fn mm(&mut self, lo: u64, hi: u64) -> f64 {
        (lo + self.draw() % (hi - lo + 1)) as f64
    }
}

/// `n` boxes, cylinders and spheres `B0`, `B1`… placed at random in a `span` × `span` × `span / 2`
/// region: pairs that overlap, touch, nest, or only have boxes that meet.
fn scene(seed: u64, n: usize, span: u64) -> Session {
    let mut rng = Rng(seed);
    let mut s = Session::default();
    for k in 0..n {
        let name = format!("B{k}");
        let at = [rng.mm(0, span), rng.mm(0, span), rng.mm(0, span / 2)];
        let (a, b, c) = (rng.mm(3, 14), rng.mm(3, 14), rng.mm(3, 14));
        match rng.draw() % 3 {
            0 => run(&mut s, "solid.box", json!({"length": a, "width": b, "height": c, "corner": at, "operation": "new", "body_name": name})),
            1 => run(&mut s, "solid.cylinder", json!({"radius": a / 2.0, "height": c, "base": at, "operation": "new", "body_name": name})),
            _ => run(&mut s, "solid.sphere", json!({"radius": a / 2.0, "center": at, "operation": "new", "body_name": name})),
        };
    }
    s
}

/// On random scenes, every call, first or repeated, with or without `bodies`, `against` and
/// `exclude_pairs`, answers as the old handler does; a repeated call starts no exact check it
/// answered before. A body moved or renamed is answered afresh where it stands, by its name.
#[test]
fn random_scenes_answer_as_the_old_handler_does() {
    for seed in [0x5EED_0001_u64, 0x5EED_0002] {
        let mut s = scene(seed, 10, 36);
        let calls = [
            json!({}),
            json!({"bodies": ["B0", "B1", "B2", "B3", "B4", "B5"]}),
            json!({"bodies": ["B0", "B1", "B2"], "against": ["B3", "B4", "B5", "B6", "B7"]}),
            json!({"exclude_pairs": [["B0", "B1"], ["B2", "B3"]], "against": []}),
        ];
        for p in &calls {
            let ((_, checks), (_, again)) = same_twice(&mut s, p);
            assert!(again <= checks, "{seed:x} {p}: {again} checks on a repeated call, {checks} on the first");
        }
        run(&mut s, "solid.move", json!({"bodies": ["B3"], "translate": [1.5, -2, 0.5]}));
        same_twice(&mut s, &json!({}));
        run(&mut s, "body.rename", json!({"body": "B0", "name": "Renamed"}));
        same_twice(&mut s, &json!({}));
        same_twice(&mut s, &json!({"bodies": ["Renamed", "B1", "B2", "B3"]}));
    }
}

/// The plain case: the first call tests 3 pairs' contact and intersects 2; the next starts
/// neither a contact test nor a boolean, and says the same, `pairs_intersected` included.
#[test]
fn a_repeated_call_runs_no_contact_test_and_no_boolean() {
    let mut s = three_cubes_and_two_cylinders();
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(cold, (3, 2));
    assert_eq!(warm, (0, 0));
    let v = now(&mut s, &json!({}));
    assert_eq!(
        (&v["count"], &v["pairs_candidate"], &v["pairs_cleared"], &v["pairs_intersected"]),
        (&json!(2), &json!(3), &json!(1), &json!(2)),
        "{v}"
    );
    assert_eq!(kept(&s), 3);
    // `slowest` lists the pairs taken from the cache as the old handler lists them, with the time
    // their check took.
    let names = |v: &Value| {
        let mut n: Vec<String> = v["slowest"].as_array().into_iter().flatten().map(|t| format!("{} {}", t["a"], t["b"])).collect();
        n.sort();
        n
    };
    assert_eq!(names(&v), names(&old(&mut s, &json!({}))), "{v}");
    assert_eq!(names(&v).len(), 2, "{v}");
}

/// A 4 × 4 grid of 10 mm cubes 8 mm apart, each overlapping its eight neighbours: 42 pairs. A
/// repeated call starts none of their 42 contact tests and none of their 42 booleans.
#[test]
fn the_work_of_a_repeated_call_falls_by_a_large_factor() {
    let mut s = Session::default();
    for k in 0u32..16 {
        cube(&mut s, &format!("G{k}"), 10.0, [8.0 * f64::from(k % 4), 8.0 * f64::from(k / 4), 0.0]);
    }
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(cold, (42, 42));
    assert_eq!(warm, (0, 0));
}

/// A spent budget leaves all cold pairs unchecked. A completed contact answer can still be reused
/// when a later call has no time to check the other pairs.
#[test]
fn pairs_the_budget_left_are_checked_next_time() {
    let mut s = three_cubes_and_two_cylinders();
    let budget = json!({"budget_s": 1e-12});
    let cut = now(&mut s, &budget);
    assert_eq!((&cut["pairs_not_checked"], &cut["budget_exceeded"]), (&json!(3), &json!(true)), "{cut}");
    assert_eq!(cut["pairs_intersected"], 0, "{cut}");
    assert_eq!(kept(&s), 0, "no contact finished");

    // The cylinders' boxes overlap, but the center distance sqrt(9² + 9²) exceeds their combined radii of 10 mm.
    let clear = now(&mut s, &json!({"bodies": ["C1", "C2"]}));
    assert_eq!(clear["pairs_cleared"], 1, "{clear}");
    assert_eq!(kept(&s), 1, "only the cleared pair");
    let (cut, spent) = cost(&mut s, &budget);
    assert_eq!((&cut["pairs_not_checked"], &cut["budget_exceeded"]), (&json!(2), &json!(true)), "{cut}");
    assert_eq!(cut["pairs_cleared"], 1, "{cut}");
    assert_eq!(spent, (2, 0));
    assert_eq!(kept(&s), 1, "only the cleared pair");
    // The two pairs the budget left are tested and intersected, the cleared one is not.
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((2, 2), (0, 0)));
}

/// Nothing a cancelled call worked out is kept, by the kernel's stop or by a watch.
#[test]
fn a_cancelled_call_keeps_nothing() {
    struct Cancelled;
    impl solidcraft_kernel::watch::Watch for Cancelled {
        fn cancelled(&self) -> bool {
            true
        }
        fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
    }
    let mut s = three_cubes_and_two_cylinders();
    // The old handler first, so what the bodies keep of their own is worked out unstopped.
    old(&mut s, &json!({}));
    let stop = solidcraft_kernel::Stop::new();
    stop.stop();
    let _ = stop.within(|| super::interference(&mut s, &json!({})));
    assert_eq!(kept(&s), 0);
    let _ = solidcraft_kernel::watch::watching(Arc::new(Cancelled), || super::interference(&mut s, &json!({})));
    assert_eq!(kept(&s), 0);
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((3, 2), (0, 0)));
}

/// A pair a boolean could not tell is never kept: two large envelopes sharing a sliver too small
/// to count at their size are listed as not checked, and checked again on every call.
#[test]
fn an_unchecked_pair_is_checked_again() {
    let mut s = Session::default();
    for (name, corner) in [("A", [0.0, 0.0, 0.0]), ("B", [1999.5, 1999.5, 1999.5])] {
        run(&mut s, "component.create", json!({"name": name}));
        cube(&mut s, &format!("{name} Frame"), 2000.0, corner);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "solid.bounding_solid", json!({"component": name, "body_name": format!("{name} Envelope")}));
    }
    let p = json!({"envelopes": true});
    let (cold, warm) = same_twice(&mut s, &p);
    assert_eq!((cold, warm), ((1, 1), (1, 1)));
    let v = now(&mut s, &p);
    assert_eq!((&v["count"], &v["pairs_intersected"]), (&json!(0), &json!(1)), "{v}");
    assert_eq!(v["unchecked"].as_array().map(Vec::len), Some(1), "{v}");
    // Without `envelopes`, the frames (corner to corner) are a pair of their own.
    same_twice(&mut s, &json!({}));
}

/// An envelope's pairs are answered as an envelope's whether `envelopes` is given or the
/// envelope is named; the key tells them from the same bodies' pairs without it.
#[test]
fn envelopes_named_or_standing_in_answer_as_the_old_handler_does() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Bought"}));
    cube(&mut s, "Housing", 10.0, [0.0, 0.0, 0.0]);
    run(&mut s, "component.create", json!({"name": "Insert part"}));
    cube(&mut s, "Insert", 4.0, [8.0, 3.0, 3.0]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.bounding_solid", json!({"component": "Bought", "body_name": "Envelope"}));
    cube(&mut s, "Lid", 1.0, [10.5, 0.0, 0.0]);
    for p in [
        json!({}),
        json!({"envelopes": true}),
        json!({"envelopes": true, "exclude_pairs": [["Housing", "Lid"]]}),
        json!({"bodies": ["Envelope", "Housing", "Lid"]}),
        json!({"skip_within": "component"}),
        json!({"envelopes": true}),
    ] {
        same_twice(&mut s, &p);
    }
}

/// A pair with an open body (a surface strip through a block) is listed as not checked on a
/// repeated call too, and a closed pair beside it is not intersected again.
#[test]
fn an_open_bodys_pair_stays_listed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [3, -5, 5], "operation": "new", "body_name": "Block"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let line = line["created"]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Line", "curves": [line], "distance": 20, "body_name": "Strip"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [18, -5, 5], "operation": "new", "body_name": "Cube"}));
    let (_, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(warm.1, 0, "the block and the cube are not intersected again");
    let v = now(&mut s, &json!({}));
    assert!(v["unchecked"].as_array().into_iter().flatten().any(|u| u["reason"].as_str().is_some_and(|r| r.starts_with("open body"))), "{v}");
}

/// Mesh bodies are listed as before beside the solid pairs taken from the cache.
#[test]
fn mesh_bodies_stay_listed_beside_kept_pairs() {
    let mut s = Session::default();
    let meshes = insert_two_mesh_cubes(&mut s, "pair-cache");
    assert_eq!(meshes.len(), 2, "{meshes:?}");
    cube(&mut s, "A", 10.0, [100.0, 0.0, 0.0]);
    cube(&mut s, "B", 10.0, [105.0, 0.0, 0.0]);
    let (_, warm) = same_twice(&mut s, &json!({}));
    assert_eq!(warm, (0, 0));
    same_twice(&mut s, &json!({"bodies": ["A", meshes[0].as_str()]}));
}

/// Two bodies of the same geometry at the same place, each paired with a third: both pairs are
/// answered, under their own names.
#[test]
fn twin_bodies_are_answered_under_their_own_names() {
    let mut s = Session::default();
    cube(&mut s, "Twin 1", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Twin 2", 10.0, [0.0, 0.0, 0.0]);
    cube(&mut s, "Third", 10.0, [6.0, 2.0, 1.0]);
    same_twice(&mut s, &json!({}));
    same_twice(&mut s, &json!({"bodies": ["Third"], "against": ["Twin 2", "Twin 1"]}));
}

/// `timeline.compute_all` forgets every pair, as it forgets `inspect.clearance`'s.
#[test]
fn timeline_compute_all_forgets_the_pairs() {
    let mut s = three_cubes_and_two_cylinders();
    same_twice(&mut s, &json!({}));
    assert_eq!(kept(&s), 3);
    run(&mut s, "timeline.compute_all", json!({}));
    assert_eq!(kept(&s), 0);
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((3, 2), (0, 0)));
}

/// A full cache starts over: it never holds more than [`MAX_CACHED`] pairs, and its answers stay
/// right.
#[test]
fn a_full_cache_starts_over() {
    let mut s = three_cubes_and_two_cylinders();
    if let Ok(mut cache) = s.interference_cache.lock() {
        for k in 0..MAX_CACHED as u64 {
            cache.answers.insert((k, k, [true; 3]), Answer::Apart);
        }
    }
    assert_eq!(kept(&s), MAX_CACHED);
    let (cold, warm) = same_twice(&mut s, &json!({}));
    assert_eq!((cold, warm), ((3, 2), (0, 0)));
    assert_eq!(kept(&s), 3);
}

/// The counts behind the cache on a random scene of 40 bodies, the old handler against the first
/// and a repeated call. Run with `-- --ignored --nocapture`; the counts are what prove the gain.
#[test]
#[ignore]
fn pair_cache_bench() {
    let mut s = scene(0x9E37_79B9_7F4A_7C15, 40, 90);
    let p = json!({});
    s.world_state().unwrap();
    let t = std::time::Instant::now();
    let reference = old(&mut s, &p);
    let old_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let (first, cold) = cost(&mut s, &p);
    let first_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = std::time::Instant::now();
    let (again, warm) = cost(&mut s, &p);
    let again_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(answer(&first), answer(&reference));
    assert_eq!(answer(&again), answer(&reference));
    let speedup = |before: f64, after: f64| if after > 0.0 { format!("{:.1}x", before / after) } else { "all reused".to_string() };
    println!("pairs: {} candidates, {} intersected; first call {first_ms:.1} ms", reference["pairs_candidate"], reference["pairs_intersected"]);
    println!("| Scenario | Before | After | Speedup |");
    println!("|---|---|---|---|");
    println!("| contact tests, repeated call | {} | {} | {} |", cold.0, warm.0, speedup(cold.0 as f64, warm.0 as f64));
    println!("| exact checks (booleans), repeated call | {} | {} | {} |", cold.1, warm.1, speedup(cold.1 as f64, warm.1 as f64));
    println!("| time in ms, repeated call (indicative) | {old_ms:.1} | {again_ms:.1} | {} |", speedup(old_ms, again_ms));
}

/// Two 8 mm plates 2 mm apart with `n` Ø6.6 holes on a 20 mm grid six wide, and a Ø6 pin through
/// each hole pair: `2 n` pairs whose boxes meet, every one clear by its contact test.
fn pinned_plates(n: u32) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 120, "width": 100, "height": 8, "corner": [0, 0, 0], "operation": "new", "body_name": "P1"}));
    run(&mut s, "solid.box", json!({"length": 120, "width": 100, "height": 8, "corner": [0, 0, 10], "operation": "new", "body_name": "P2"}));
    for k in 0..n {
        let (x, y) = (10.0 + 20.0 * f64::from(k % 6), 10.0 + 20.0 * f64::from(k / 6));
        run(&mut s, "solid.cylinder", json!({"radius": 3.3, "height": 22, "base": [x, y, -2], "operation": "cut", "targets": ["P1", "P2"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [x, y, -6], "operation": "new", "body_name": format!("Pin{k}")}));
    }
    s
}

/// Pins through two plates, each plate in a pair with every pin: answered as the old handler
/// answers. A pin 0.3 mm clear of its bore is near on the exact faces, so each pair goes to the
/// boolean, which finds nothing shared, rather than to the exact contact test.
#[test]
fn pins_through_plates_answer_as_the_old_handler_does() {
    let mut s = pinned_plates(6);
    let (cold, _) = same_twice(&mut s, &json!({}));
    assert_eq!(cold, (12, 12));
    let v = now(&mut s, &json!({}));
    assert_eq!(
        (&v["count"], &v["pairs_candidate"], &v["pairs_cleared"], &v["pairs_intersected"]),
        (&json!(0), &json!(12), &json!(0), &json!(12)),
        "{v}"
    );
}

/// The same pins with bores of Ø12 (3 mm clear, about a tenth of a pin's size): their face boxes
/// meet, but the exact faces stay further apart than the near reach, so the exact contact test
/// clears every pair without a boolean.
#[test]
fn pins_well_clear_of_their_bores_are_cleared_by_the_contact_test() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "corner": [0, 0, 0], "operation": "new", "body_name": "P1"}));
    for k in 0..2u32 {
        let x = 15.0 + 30.0 * f64::from(k);
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 12, "base": [x, 20, -2], "operation": "cut", "targets": ["P1"]}));
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 30, "base": [x, 20, -10], "operation": "new", "body_name": format!("Pin{k}")}));
    }
    let (cold, _) = same_twice(&mut s, &json!({}));
    assert_eq!(cold, (2, 0));
    let v = now(&mut s, &json!({}));
    assert_eq!((&v["count"], &v["pairs_candidate"], &v["pairs_cleared"]), (&json!(0), &json!(2), &json!(2)), "{v}");
}

/// What the contact phase of one call costs on 30 pins through two plates (32 bodies), each pin
/// 0.3 mm clear of its bores: the bodies meshed for it (kernel `mesh` calls and the plans that
/// made a mesh afresh), the booleans the near pairs go to, and the time. Run with
/// `-- --ignored --nocapture`.
#[test]
#[ignore]
fn contact_meshes_bench() {
    let mut s = pinned_plates(30);
    s.world_state().unwrap();
    solidcraft_profile::set_enabled(true);
    let mark = solidcraft_profile::mark();
    let t = std::time::Instant::now();
    let (v, (contacts, checks)) = cost(&mut s, &json!({}));
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let rep = mark.report();
    let count = |name: &str| rep.rows.iter().filter(|r| r.category == "kernel" && r.name == name).map(|r| r.count).sum::<u64>();
    assert_eq!((&v["count"], &v["pairs_candidate"], &v["pairs_intersected"]), (&json!(0), &json!(60), &json!(60)), "{v}");
    println!(
        "INTERFERENCE_CONTACT_MESHES bodies=32 pairs={} contact_tests={contacts} checks={checks} mesh_calls={} mesh_plans={} ms={ms:.0}",
        v["pairs_candidate"],
        count("mesh"),
        count("mesh_plan")
    );
}

/// #32248: a pair saved as an intended contact counts in every session. `inspect.interference`
/// gives its overlap the intent `intended: declared (reason)` and `inspect.clearance` lists it
/// under `intended` instead of `overlaps`; the design keeps it through a save and an open, one
/// undo step takes it away, and a side the design no longer has matches nothing.
#[test]
fn a_saved_intended_contact_counts_in_every_session_and_in_clearance() {
    let mut s = Session::default();
    for (name, base, radius, height) in [("Board", [0, 0, 0], 20, 2), ("Wire", [0, 0, 1], 1, 10)] {
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": radius, "height": height, "body_name": format!("{name}Body")}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["interferences"][0]["intent"], "unintended", "{i}");

    let saved = run(&mut s, "assembly.intended_contact.add", json!({"a": "Wire", "b": "BoardBody", "reason": " soldered to its pad "}));
    assert_eq!(saved["count"], 1, "{saved}");
    assert_eq!(saved["replaced"], false, "{saved}");
    assert_eq!(saved["contact"]["reason"], "soldered to its pad", "{saved}");
    assert_eq!(saved["contact"]["a"]["name"], "Wire:1", "{saved}");
    assert_eq!(saved["contact"]["b"]["body"], "BoardBody", "{saved}");
    let again = run(&mut s, "assembly.intended_contact.add", json!({"a": "BoardBody", "b": "Wire", "reason": "soldered to its pad"}));
    assert_eq!((again["count"].as_u64(), again["replaced"].as_bool()), (Some(1), Some(true)), "the same pair in the other order: {again}");

    let i = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(i["interferences"][0]["intent"], "intended: declared (soldered to its pad)", "{i}");
    let c = run(&mut s, "inspect.clearance", json!({"clearance": 1}));
    assert_eq!(c["overlaps"], json!([]), "{c}");
    assert_eq!(c["intended"][0]["reason"], "soldered to its pad", "{c}");
    assert!(f(&c["intended"][0]["volume_mm3"]) > 0.0, "{c}");

    // Saved with the design: another session opening it reads the pair.
    let dir = std::env::temp_dir().join(format!("solidcraft-intended-contacts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("board.sc");
    run(&mut s, "file.save", json!({"path": path}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path": path}));
    let c = run(&mut opened, "inspect.clearance", json!({}));
    assert_eq!((c["overlaps"].as_array().map(Vec::len), c["intended"].as_array().map(Vec::len)), (Some(0), Some(1)), "{c}");
    let _ = std::fs::remove_dir_all(&dir);

    // Removed, the overlap is a clash again; undo saves the pair again.
    let removed = run(&mut s, "assembly.intended_contact.remove", json!({"a": "BoardBody", "b": "Wire"}));
    assert_eq!(removed["count"], 0, "{removed}");
    assert_eq!(run(&mut s, "inspect.interference", json!({}))["interferences"][0]["intent"], "unintended");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "assembly.intended_contact.list", json!({}))["contacts"][0]["a"]["found"], true);

    // The wire deleted: the saved pair stays, says its side is gone, and matches nothing.
    run(&mut s, "component.delete", json!({"component": "Wire"}));
    let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
    assert_eq!(listed["contacts"][0]["a"]["found"], false, "{listed}");
}

/// Bad calls change nothing: a missing or blank reason, one too long, the same part twice, a
/// part the design does not have, and removing a pair not saved.
#[test]
fn intended_contact_calls_refuse_what_they_cannot_save() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "B"}));
    let before = s.doc.clone();
    for (cmd, params, says) in [
        ("assembly.intended_contact.add", json!({"a": "A", "b": "B"}), "reason"),
        ("assembly.intended_contact.add", json!({"a": "A", "b": "B", "reason": "  "}), "reason"),
        ("assembly.intended_contact.add", json!({"a": "A", "b": "B", "reason": "x".repeat(501)}), "500"),
        ("assembly.intended_contact.add", json!({"a": "A", "b": "A", "reason": "same"}), "same part"),
        ("assembly.intended_contact.add", json!({"a": "A", "b": "Nope", "reason": "why"}), "Nope"),
        ("assembly.intended_contact.add", json!({"a": "A", "reason": "why"}), "`b`"),
        ("assembly.intended_contact.remove", json!({"a": "A", "b": "B"}), "not saved"),
    ] {
        let e = s.execute(cmd, &params).expect_err(&params.to_string()).to_string();
        assert!(e.contains(says), "{cmd} {params}: {e}");
        assert_eq!(s.doc, before, "{params}");
    }
    run(&mut s, "assembly.intended_contact.add", json!({"a": "A", "b": "B", "reason": "joined later"}));
    let c = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(c["intended"][0]["a"], "A", "two loose bodies by name: {c}");
}

/// #32155: two linked tori touching along two circles (where B's seam meets the contact circle)
/// share no volume: `inspect.interference` must report no overlaps and nothing unchecked, and
/// `inspect.clearance` must report the pair as touching (`distance_mm == 0`) with no overlaps
/// and nothing unchecked.
#[test]
fn issue_32155_linked_tori_interference_and_clearance_are_zero_and_checked() {
    let mut s = Session::default();
    run(&mut s, "solid.torus", json!({"center": [0.0, 0.0, 0.0], "major": 30.0, "minor": 15.0, "operation": "new", "name": "A", "body_name": "A"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0.0, 0.0, 0.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, -1.0, 0.0]}, "name": "sk1"}));
    run(&mut s, "sketch.circle.center", json!({"center": [60.0, 0.0], "radius": 15.0}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "sk1", "axis": {"origin": [30.0, 0.0, 0.0], "dir": [0.0, 1.0, 0.0]}, "angle": "360.0 deg", "operation": "new", "name": "B", "body_name": "B"}),
    );

    let interf = run(&mut s, "inspect.interference", json!({}));
    assert_eq!(interf["interferences"].as_array().map(Vec::len), Some(0), "expected no interference: {interf}");
    assert_eq!(interf["unchecked"].as_array().map(Vec::len), Some(0), "expected nothing unchecked: {interf}");

    let clear = run(&mut s, "inspect.clearance", json!({"clearance": 1_000_000}));
    assert_eq!(clear["overlaps"].as_array().map(Vec::len), Some(0), "expected no clearance overlaps: {clear}");
    assert_eq!(clear["unchecked"].as_array().map(Vec::len), Some(0), "expected nothing unchecked: {clear}");
    let near = clear["near"].as_array().unwrap();
    assert_eq!(near.len(), 1, "expected the linked pair in near: {clear}");
    let pair = [near[0]["a"].as_str().unwrap_or(""), near[0]["b"].as_str().unwrap_or("")];
    assert!(pair.contains(&"A") && pair.contains(&"B"), "expected pair (A, B): {clear}");
    assert!(near[0]["distance_mm"].as_f64().is_some_and(|d| d.abs() <= 1e-6), "expected touching distance 0: {clear}");
}

/// #32248 review: a saved body side follows its body through a rename, so a body that later takes
/// the old name is not paired in its place.
#[test]
fn a_saved_contact_follows_its_body_through_a_rename() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"corner": [0, 5, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "D"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": "A", "b": "B", "reason": "joined"}));
    run(&mut s, "body.rename", json!({"body": "A", "name": "C"}));
    run(&mut s, "body.rename", json!({"body": "D", "name": "A"}));
    let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
    assert_eq!(listed["contacts"][0]["a"]["body"], "C", "{listed}");
    let c = run(&mut s, "inspect.clearance", json!({}));
    let intended: Vec<(String, String)> =
        c["intended"].as_array().unwrap().iter().map(|p| (p["a"].as_str().unwrap().to_string(), p["b"].as_str().unwrap().to_string())).collect();
    assert!(intended.iter().any(|(a, b)| [a.as_str(), b.as_str()] == ["B", "C"] || [a.as_str(), b.as_str()] == ["C", "B"]), "{c}");
    assert!(!intended.iter().any(|(a, b)| (a == "A" && b == "B") || (a == "B" && b == "A")), "the renamed D is not paired: {c}");
}

/// #32248 review: a saved side whose body was deleted is not taken by a body later renamed to its
/// name: the side is kept as gone (listed `found: false`, removable by the name), and the renamed
/// body's overlap is a clash.
#[test]
fn a_saved_side_whose_body_is_gone_is_not_taken_by_a_body_renamed_to_its_name() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "BoxA", "body_name": "A"}));
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"corner": [0, 5, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "D"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": "A", "b": "B", "reason": "joined"}));
    run(&mut s, "timeline.delete", json!({"feature": "BoxA"}));
    run(&mut s, "body.rename", json!({"body": "D", "name": "A"}));
    assert_eq!(s.doc.assembly.intended_contacts[0].a, solidcraft_doc::motion::ContactSide::GoneBody("A".into()));
    let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
    assert_eq!((&listed["contacts"][0]["a"]["body"], &listed["contacts"][0]["a"]["found"]), (&json!("A"), &json!(false)), "{listed}");
    let c = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(c["intended"], Value::Null, "the renamed D is not paired: {c}");
    assert!(c["overlaps"].as_array().unwrap().iter().any(|o| [&o["a"], &o["b"]].contains(&&json!("A"))), "its overlap is a clash: {c}");
    let removed = run(&mut s, "assembly.intended_contact.remove", json!({"a": "A", "b": "B"}));
    assert_eq!(removed["count"], 0, "removed by the name it had: {removed}");
}

/// #32248 review: a saved side naming a placed body (`KB (K:2)`) follows its body through a
/// rename to `KC (K:2)`: the same placement, not every placement of the body.
#[test]
fn a_saved_contact_follows_a_placed_body_through_a_rename() {
    let mut s = Session::default();
    let k1 = run(&mut s, "component.create", json!({"name": "K"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "KB"}));
    let k2 = run(&mut s, "occurrence.copy", json!({"occurrence": k1}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": k2, "translate": [100, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "solid.box", json!({"corner": [105, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Pad"}));
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Pad2"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": "KB (K:2)", "b": "Pad", "reason": "seated"}));
    run(&mut s, "body.rename", json!({"body": "KB", "name": "KC"}));
    let listed = run(&mut s, "assembly.intended_contact.list", json!({}));
    assert_eq!((&listed["contacts"][0]["a"]["body"], &listed["contacts"][0]["a"]["found"]), (&json!("KC (K:2)"), &json!(true)), "{listed}");
    let c = run(&mut s, "inspect.clearance", json!({}));
    assert_eq!(c["intended"].as_array().map(Vec::len), Some(1), "{c}");
    assert!(c["overlaps"].as_array().unwrap().iter().any(|o| [&o["a"], &o["b"]].contains(&&json!("KC"))), "the first placement is not saved: {c}");
}

/// #32248 review: `remove` reads each side as `add` does, a live body's name before an
/// occurrence's id, so it removes the contact that text added and not another one.
#[test]
fn removing_an_intended_contact_reads_its_sides_as_adding_does() {
    let mut s = Session::default();
    let occ = run(&mut s, "component.create", json!({"name": "Wire", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "WireBody"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let named = occ.to_string();
    run(&mut s, "solid.box", json!({"corner": [5, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": named}));
    run(&mut s, "solid.box", json!({"corner": [0, 5, 0], "length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "C"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": occ, "b": "C", "reason": "by occurrence"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": named, "b": "C", "reason": "by body"}));
    assert_eq!(s.doc.assembly.intended_contacts.len(), 2);
    run(&mut s, "assembly.intended_contact.remove", json!({"a": named, "b": "C"}));
    let left: Vec<&str> = s.doc.assembly.intended_contacts.iter().map(|c| c.reason.as_str()).collect();
    assert_eq!(left, ["by occurrence"], "the body's contact is removed, as the text added it");
}

/// #32248 review: a saved pair whose part is gone can still be removed by what was saved, and
/// clearance says which intended pairs are saved (with their sides) and which were declared for
/// the session only.
#[test]
fn intended_pairs_say_where_they_were_declared_and_a_broken_one_can_be_removed() {
    let mut s = Session::default();
    for (name, corner) in [("Board", [0, 0, 0]), ("Wire", [5, 0, 0]), ("Cap", [0, 5, 0])] {
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 10, "body_name": format!("{name}Body")}));
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    let wire = s.doc.occurrences.iter().find(|o| o.name == "Wire:1").unwrap().id;
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Wire:1", "b": "BoardBody", "reason": "soldered"}));
    run(&mut s, "inspect.interference", json!({"exclude_pairs": [["CapBody", "BoardBody", "clipped on"]]}));
    let c = run(&mut s, "inspect.clearance", json!({}));
    let by = |b: &str| c["intended"].as_array().unwrap().iter().find(|p| p["a"] == b || p["b"] == b).cloned().unwrap_or(Value::Null);
    assert_eq!(by("WireBody")["saved"], json!({"a": {"occurrence": wire}, "b": {"body": "BoardBody"}}), "{c}");
    assert!(by("CapBody")["saved"].is_null(), "declared for the session only: {c}");
    assert_eq!((by("CapBody")["session"].as_bool(), by("WireBody")["session"].as_bool()), (Some(true), None), "{c}");

    // Saved and declared for the session too: the session's reason counts, and the saved sides
    // are still given, so the saved contact can be removed.
    run(&mut s, "inspect.interference", json!({"exclude_pairs": [["WireBody", "BoardBody", "held for now"]]}));
    let c = run(&mut s, "inspect.clearance", json!({}));
    let by = |b: &str| c["intended"].as_array().unwrap().iter().find(|p| p["a"] == b || p["b"] == b).cloned().unwrap_or(Value::Null);
    let wire_pair = by("WireBody");
    assert_eq!(wire_pair["reason"], "held for now", "{c}");
    assert_eq!(wire_pair["session"], true, "{c}");
    assert_eq!(wire_pair["saved"], json!({"a": {"occurrence": wire}, "b": {"body": "BoardBody"}}), "both saved and for the session: {c}");

    run(&mut s, "component.delete", json!({"component": "Wire"}));
    let e = s.execute("assembly.intended_contact.remove", &json!({"a": "Nope", "b": "BoardBody"})).unwrap_err().to_string();
    assert!(e.contains("not saved"), "{e}");
    let removed = run(&mut s, "assembly.intended_contact.remove", json!({"a": wire, "b": "BoardBody"}));
    assert_eq!(removed["count"], 0, "a broken contact is removed by its saved id: {removed}");
}

/// A base with a pin pressed into it (an overlap meant to be there), and a block that slides
/// clear of both on a joint, driven by the study "Move".
fn pressed_pin() -> Session {
    let mut s = Session::default();
    for (name, corner, size) in [("Base", [0, 0, 0], [40, 40, 10]), ("Pin", [5, 5, 5], [2, 2, 10]), ("Slide", [30, 30, 20], [5, 5, 5])] {
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": corner, "length": size[0], "width": size[1], "height": size[2], "body_name": format!("{name}Body")}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));
    }
    for o in ["Base:1", "Pin:1"] {
        run(&mut s, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
    }
    run(
        &mut s,
        "joint.create",
        json!({"type": "slider", "a": {"occurrence": "Base:1", "point": [30, 30, 20], "z": [1, 0, 0]}, "b": {"occurrence": "Slide:1", "point": [30, 30, 20], "z": [1, 0, 0]}, "name": "Rail", "flip": true}),
    );
    run(&mut s, "motion.study", json!({"name": "Move", "steps": 4, "keys": [{"joint": "Rail", "points": [[0, 0], [4, 5]]}]}));
    s
}

/// #32248 review: `motion.interference` does not report a pair saved as intended: it lists it
/// under `intended`, and a study whose only overlap is that pair is clear.
#[test]
fn motion_interference_lists_a_saved_intended_pair_apart() {
    let mut s = pressed_pin();
    let r = run(&mut s, "motion.interference", json!({"study": "Move"}));
    assert_eq!(r["clear"], false, "{r}");
    assert!(r["collisions"].as_array().unwrap().iter().any(|c| [&c["a"], &c["b"]].contains(&&json!("Pin:1"))), "{r}");

    run(&mut s, "assembly.intended_contact.add", json!({"a": "Pin:1", "b": "Base:1", "reason": "pressed in"}));
    let r = run(&mut s, "motion.interference", json!({"study": "Move"}));
    assert_eq!(r["clear"], true, "{r}");
    assert_eq!(r["collisions"], json!([]), "{r}");
    let intended = r["intended"].as_array().unwrap();
    assert_eq!(intended.len(), 1, "{r}");
    assert_eq!(intended[0]["reason"], "pressed in", "{r}");
}

/// A study checked at fewer poses than its steps says so: a `clear` answer says nothing of the
/// steps between them.
#[test]
fn motion_interference_says_when_it_does_not_check_every_step() {
    let mut s = pressed_pin();
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Pin:1", "b": "Base:1", "reason": "pressed in"}));
    // Every step has its pose: nothing to say.
    let r = run(&mut s, "motion.interference", json!({"study": "Move"}));
    assert!(r.get("note").is_none(), "{r}");

    let r = run(&mut s, "motion.interference", json!({"study": "Move", "samples": 3}));
    assert_eq!(r["clear"], true, "{r}");
    assert!(r["note"].as_str().is_some_and(|n| n.contains("4 steps") && n.contains("only 3 poses")), "{r}");

    // The most poses a check takes is 1000: 999 steps have one each, 1000 steps do not.
    for (steps, sampled) in [(999, false), (1000, true)] {
        run(
            &mut s,
            "motion.study",
            json!({"name": format!("Long{steps}"), "steps": steps, "keys": [{"joint": "Rail", "points": [[0, 0], [steps, 5]]}]}),
        );
        let r = run(&mut s, "motion.interference", json!({"study": format!("Long{steps}")}));
        assert_eq!(r["samples"], 1000, "{r}");
        assert_eq!(r.get("note").is_some(), sampled, "{r}");
    }
}

/// #32248 review: a pair that a study's configuration brings in (a body suppressed in the base
/// design) and that is saved as intended is listed under `intended` too, once.
#[test]
fn motion_interference_lists_an_intended_pair_a_configuration_brings_in() {
    let mut s = pressed_pin();
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, 5], "length": 4, "width": 4, "height": 10, "operation": "new", "name": "PegBox", "body_name": "Peg"}),
    );
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Peg", "b": "BaseBody", "reason": "glued"}));
    run(&mut s, "assembly.intended_contact.add", json!({"a": "Pin:1", "b": "Base:1", "reason": "pressed in"}));
    run(&mut s, "config.configure", json!({"features": ["PegBox"]}));
    run(&mut s, "config.row", json!({"name": "On", "values": {"suppress:PegBox": false}}));
    run(&mut s, "config.row", json!({"name": "Off", "values": {"suppress:PegBox": true}}));
    run(&mut s, "config.activate", json!({"row": "Off"}));
    run(
        &mut s,
        "motion.study",
        json!({"name": "WithPeg", "steps": 4, "keys": [{"joint": "Rail", "points": [[0, 0], [4, 5]]}], "configs": [{"step": 0, "config": "On"}]}),
    );
    let r = run(&mut s, "motion.interference", json!({"study": "WithPeg"}));
    assert_eq!(r["collisions"], json!([]), "{r}");
    let reasons: Vec<&str> = r["intended"].as_array().unwrap().iter().filter_map(|p| p["reason"].as_str()).collect();
    assert_eq!(reasons.iter().filter(|x| **x == "glued").count(), 1, "the peg's pair, once: {r}");
    assert_eq!(reasons.iter().filter(|x| **x == "pressed in").count(), 1, "the pin's pair, once: {r}");
}

/// #32248 review: `inspect.sweep_clearance` does not test a pair saved as intended: it lists it
/// under `intended` instead of reporting its overlap.
#[test]
fn sweep_clearance_lists_a_saved_intended_pair_apart() {
    let mut s = pressed_pin();
    let sweep = json!({"occurrence": "Pin:1", "direction": [0, 0, -1], "from": 0, "to": 2, "step": 1, "against": ["Base:1"]});
    let r = run(&mut s, "inspect.sweep_clearance", sweep.clone());
    assert_eq!(r["pairs"][0]["min_clearance"], 0.0, "the pin overlaps the base all the way: {r}");

    run(&mut s, "assembly.intended_contact.add", json!({"a": "PinBody", "b": "BaseBody", "reason": "pressed in"}));
    let r = run(&mut s, "inspect.sweep_clearance", sweep);
    assert_eq!(r["pairs"], json!([]), "{r}");
    assert_eq!(r["intended"], json!([{"a": "PinBody", "b": "BaseBody", "reason": "pressed in"}]), "{r}");
}

/// A panel with a blind hole along X of radius `hole`, 12.7 deep from `base`, and a pin of radius
/// `pin` as long as the hole, in it: the `inspect.interference` answer, and whether the pair's
/// boolean stayed within 10,000 of the kernel's checks (a count of work, not of time).
fn pin_in_a_hole(base: [f64; 3], hole: f64, pin: f64) -> (Value, bool) {
    let mut s = Session::default();
    let [x, y, z] = base;
    run(
        &mut s,
        "solid.box",
        json!({"length": 19.05, "width": 60, "height": 60, "corner": [x, y - 30.0, z - 30.0], "operation": "new", "body_name": "Panel"}),
    );
    run(&mut s, "solid.cylinder", json!({"radius": hole, "height": 12.7, "base": base, "axis": "X", "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": pin, "height": 12.7, "base": base, "axis": "X", "operation": "new", "body_name": "Pin"}));
    let st = s.model.state();
    let body = |name: &str| st.bodies.iter().find(|b| b.name == name).map(|b| b.body.clone()).unwrap();
    // Its answer is not read here: the check retries an order the boolean refuses, and is asked below.
    let (_, spent) = solidcraft_kernel::within_polls(10_000, || {
        solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || {
            solidcraft_kernel::boolean(&body("Panel"), &body("Pin"), solidcraft_kernel::BoolOp::Intersect)
        })
        .0
    });
    (run(&mut s, "inspect.interference", json!({})), !spent)
}

/// #36208: a pin that fills its hole up to the rounding of its place 3 m from the origin is
/// answered in the work any other pin takes (a few hundred checks). It took 204,000: the
/// boolean tried to prove both bodies at a zone finer than their coordinates.
/// A pin wider than the hole is still found, by the ring it shares with the panel.
#[test]
fn a_pin_that_fills_its_hole_far_from_the_origin_is_checked_in_little_work() {
    for base in [[3028.95, 3251.2, 2392.8749999999995], [0.0; 3]] {
        // The hole's radius over the pin's 2.5: none, the issue's, a few on either side of the
        // 9.3e-10 two evaluations of a point can differ by at the far place, and a clear fit.
        for gap in [0.0, 1.0716e-12, 1.2e-11, 1e-10, 9e-10, 1e-9, 1.2e-9, 3e-9, 1e-8, 1e-6, 0.1] {
            let (i, in_little) = pin_in_a_hole(base, 2.5 + gap, 2.5);
            assert!(in_little, "{base:?}, gap {gap:e}");
            assert_eq!(i["count"], 0, "{base:?}, gap {gap:e}: {i}");
            assert_eq!(i["unchecked"], json!([]), "{base:?}, gap {gap:e}: {i}");
        }
        for wider in [1e-3, 0.1] {
            let (i, in_little) = pin_in_a_hole(base, 2.5, 2.5 + wider);
            assert!(in_little, "{base:?}, wider by {wider}");
            assert_eq!(i["count"], 1, "{base:?}, wider by {wider}: {i}");
            let ring = std::f64::consts::PI * wider * (5.0 + wider) * 12.7;
            let got = f(&i["interferences"][0]["volume_mm3"]);
            assert!((got - ring).abs() < 1e-6 * ring, "{base:?}, wider by {wider}: {got} against {ring}");
        }
    }
}

/// #43183: the exact query tells a pair far apart from a near one and from one body inside
/// another, whose boxes overlap either way.
#[cfg(feature = "solidcore")]
#[test]
fn apart_by_tells_far_bodies_from_near_and_enclosed_ones() {
    let mut s = Session::default();
    for (name, size, x) in [("A", 10.0, 0.0), ("Near", 10.0, 10.1), ("Far", 10.0, 40.0), ("Inside", 2.0, 4.0)] {
        run(&mut s, "solid.box", json!({"length": size, "width": size, "height": size, "corner": [x, 4, 4], "operation": "new", "body_name": name}));
    }
    let st = s.world_state().unwrap();
    let a = &st.body("A").unwrap().body;
    let apart = |other: &str| a.apart_by(&st.body(other).unwrap().body, 0.5).unwrap();
    assert!(apart("Far"));
    assert!(!apart("Near"));
    assert!(!apart("Inside"));
}

/// A coil in the groove it was cut with, 0.2 mm clear all along its three turns: the contact
/// phase finds the two near in a few of the kernel's checks (a count of work, not of time). It
/// looked for their nearest distance, thousands of checks here and over 25 minutes on a longer
/// pair, where every place along the turns is about as near as the next. None of that work was
/// counted either, so a call's time budget could not stop it: a limit of one check does now.
#[test]
fn a_coil_along_its_groove_is_found_near_in_little_work() {
    let mut s = Session::default();
    let coil = |section: f64| json!({"diameter": 40, "revolutions": 3, "height": 24, "section": "circular", "section_size": section});
    let with = |mut p: Value, more: Value| {
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        p
    };
    run(&mut s, "solid.cylinder", json!({"radius": 30, "height": 60, "base": [0, 0, -15], "operation": "new", "body_name": "Grooved"}));
    run(&mut s, "solid.coil", with(coil(4.4), json!({"operation": "cut", "targets": ["Grooved"]})));
    run(&mut s, "solid.coil", with(coil(4.0), json!({"operation": "new", "body_name": "Coil"})));
    let st = s.model.state();
    let bodies: Vec<_> = ["Grooved", "Coil"].iter().map(|n| st.bodies.iter().find(|b| b.name == *n).unwrap()).collect();
    let contact = |polls: u64| solidcraft_kernel::within_polls(polls, || super::NearFaces::new(2).contact(&bodies, 0, 1));
    let (found, spent) = contact(500);
    assert!(!spent && matches!(found, super::Contact::Near), "stopped: {spent}");
    let (found, spent) = contact(1);
    assert!(spent && matches!(found, super::Contact::Undecided), "stopped: {spent}");
}
