//! Modelled threads: the ISO metric profile cut along a helix, inside and outside,
//! including fine pitches on large shafts and the sample flange.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
#[cfg(feature = "solidcore")]
use solidcraft_kernel::api::record::brep::Surface;

use crate::Session;
use crate::tests::run_as_saved;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// Volume from the body's mesh: exact for the faceted threaded body, and quicker than a full
/// measurement of its thousands of faces.
fn volume(s: &mut Session, b: &str) -> f64 {
    let st = s.model.state();
    st.body(b).map(|mb| mb.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().measure().volume).unwrap_or(0.0)
}

/// Inch fastener threads use the same command path as scripts/MCP, retain their callout and
/// class, and round-trip their series, which takes the place of the form. All geometry is
/// synthetic cylindrical stock.
#[test]
fn unified_shaft_threads_keep_their_series_size_and_class_after_reopen() {
    use solidcraft_doc::thread_forms::ThreadItem;
    for check in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        // The series of each size, by its key: the decimal 0.25 with 32 threads per inch is the
        // UNEF size 1/4-32, 3/8-20 a size of the 20-thread UN constant-pitch series. ASME B1.1
        // gives classes 1A and 1B to UNC and UNF only, so 3/8-20 UN is made in 2A (or 3A).
        for (text, class, series, key, major, tpi) in [
            ("1/4-20 UNC-2A", Some("2A"), ThreadItem::Unc, "unc", 6.35, 20.0),
            ("#10-32 UNF", None, ThreadItem::Unf, "unf", 4.826, 32.0),
            ("0.25-32 UNEF-3A", Some("3A"), ThreadItem::Unef, "unef", 6.35, 32.0),
            ("3/8-20 UN-2A", Some("2A"), ThreadItem::UnConstantPitch, "un_constant_pitch", 9.525, 20.0),
        ] {
            let mut s = Session { param_check: check, ..Session::default() };
            run(&mut s, "solid.cylinder", json!({"radius":major / 2.0,"height":10}));
            let reply = run(&mut s, "solid.thread", json!({"face":[major / 2.0,0,5],"designation":text}));
            assert_eq!(reply["thread"]["designation"], text);
            assert_eq!(reply["thread"]["series"], key, "{text}");
            assert_eq!(reply["thread"]["class"].as_str(), class, "{text}");
            let reported = run(&mut s, "model.threads", json!({}));
            assert_eq!(reported["threads"][0]["series"], key, "{text}");
            let assert_size = |session: &Session| {
                let state = session.model.state();
                let thread = &state.threads[0];
                assert_eq!(thread.designation, text);
                assert_eq!(thread.series, series);
                assert_eq!(thread.class.as_deref(), class);
                assert!((thread.major_diameter - major).abs() < 1e-12);
                assert_eq!(thread.pitch, 25.4 / tpi);
                assert!(!thread.internal);
            };
            assert_size(&s);
            let saved = s.doc.to_json();
            let value: Value = serde_json::from_str(&saved).unwrap();
            let feature = value["features"].as_array().unwrap().last().unwrap().clone();
            assert_eq!((&feature["series"], &feature["designation"]), (&json!(key), &json!(text)), "{text}");
            assert!(feature.get("form").is_none(), "{text}: one model, no form beside the series");
            assert_size(&Session::new(solidcraft_doc::Document::from_json(&saved).unwrap()));
        }
    }
}

/// #26387: a modelled thread is the body's groove, not a cosmetic marking, and `model.threads`
/// lists it beside the cosmetic ones, with its designation.
#[test]
fn a_modelled_thread_is_listed_by_model_threads_and_in_its_reply() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter":10,"height":30,"base":[0,0,0],"body_name":"Bolt"}));
    let reply = run(&mut s, "solid.thread", json!({"face":[5,0,15],"designation":"M10","modeled":true}));
    // The reply's `thread` field is the cosmetic annotation, which a modelled thread does not have
    // (see `modelled_external_threads_m3_to_m20`); the list below is where the thread is reported.
    assert!(reply["thread"].is_null(), "a modelled thread has no cosmetic annotation to reply with: {reply}");
    let listed = run(&mut s, "model.threads", json!({}));
    assert!(
        listed["threads"].as_array().into_iter().flatten().any(|t| t["designation"] == "M10" && t["body"] == "Bolt"),
        "model.threads lists the modelled thread: {listed}"
    );
    // The model cache keeps the record, so opening the design again still lists it.
    let saved = s.model.saved(&s.doc).expect("a checked model keeps its cache");
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("the saved model cache is adopted");
    let reopened = run(&mut s, "model.threads", json!({}));
    assert!(
        reopened["threads"].as_array().into_iter().flatten().any(|t| t["designation"] == "M10"),
        "the modelled thread is listed after the model cache is adopted: {reopened}"
    );
}

/// A modelled tapped hole keeps its thread record as a Thread feature's modelled thread does:
/// `model.threads` lists it (an internal M8 on the plate, along the hole's axis), and so does the
/// model cache a reopened design is served from.
#[test]
fn a_modelled_tapped_hole_is_listed_by_model_threads() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 20], "direction": [0, 0, -1], "thread": "M8", "modeled": true}));
    let check = |s: &mut Session, when: &str| {
        let listed = run(s, "model.threads", json!({}));
        let threads: Vec<&Value> = listed["threads"].as_array().into_iter().flatten().collect();
        assert_eq!(threads.len(), 1, "{when}: model.threads lists the tapped thread: {listed}");
        let t = threads[0];
        assert!(t["designation"] == "M8" && t["body"] == "Plate" && t["internal"] == true, "{when}: {listed}");
        assert!((t["axis"][2].as_f64().unwrap_or(0.0).abs() - 1.0).abs() < 1e-9, "{when}: along the hole's axis: {listed}");
    };
    check(&mut s, "built");
    let saved = s.model.saved(&s.doc).expect("a checked model keeps its cache");
    s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("the saved model cache is adopted");
    check(&mut s, "reopened");
    // A model cache saved before the record was kept lists none, so it is evaluated again.
    let mut old_cache = s.model.saved(&s.doc).unwrap();
    old_cache.records.as_object_mut().unwrap().remove("tapped_thread_records");
    assert!(solidcraft_doc::Model::adopt(&s.doc, &old_cache).is_err());
}

/// A Mirror or Pattern of a body copies the grooves of its modelled threads, so `model.threads`
/// lists the thread on every copy, as it lists a cosmetic one: moved with the copy, and turned
/// the other way by a mirror. The model cache keeps them.
#[test]
fn a_modelled_thread_is_listed_on_each_copy_of_its_body() {
    for (copy, want) in [
        (json!({"bodies": ["Plate"], "plane": "YZ"}), [("Plate", 15.0, 20.0, "right"), ("Plate (2)", -15.0, 20.0, "left")]),
        (
            json!({"bodies": ["Plate"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 50}),
            [("Plate", 15.0, 20.0, "right"), ("Plate (2)", 15.0, 70.0, "right")],
        ),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [15, 20, 10], "thread": "M6", "depth": 8, "modeled": true}));
        let command = if copy.get("plane").is_some() { "solid.mirror" } else { "solid.pattern.rectangular" };
        run(&mut s, command, copy);
        let check = |s: &mut Session, when: &str| {
            let listed = run(s, "model.threads", json!({}));
            let mut threads: Vec<&Value> = listed["threads"].as_array().into_iter().flatten().collect();
            threads.sort_by(|a, b| a["body"].as_str().cmp(&b["body"].as_str()));
            assert_eq!(threads.len(), 2, "{command} {when}: {listed}");
            for (t, (body, x, y, hand)) in threads.iter().zip(want) {
                assert!(t["designation"] == "M6" && t["body"] == body && t["hand"] == hand, "{command} {when}: {t}");
                let at = |k: usize| t["axis_point"][k].as_f64().unwrap_or(f64::NAN);
                assert!((at(0) - x).abs() < 1e-6 && (at(1) - y).abs() < 1e-6, "{command} {when}: on the copy's hole: {t}");
            }
        };
        check(&mut s, "built");
        let saved = s.model.saved(&s.doc).expect("a checked model keeps its cache");
        s.model = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("the saved model cache is adopted");
        check(&mut s, "reopened");
    }
}

/// Each thread `model.threads` lists: its body, designation and hand, and its axis' point and
/// direction and its two ends, in order of the bodies' names.
fn thread_places(s: &mut Session) -> Vec<(String, String, String, [f64; 8])> {
    let listed = run(s, "model.threads", json!({}));
    let text = |t: &Value, key: &str| t[key].as_str().unwrap_or_default().to_string();
    let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    let place = |t: &Value| {
        let (p, a) = (&t["axis_point"], &t["axis"]);
        [&p[0], &p[1], &p[2], &a[0], &a[1], &a[2], &t["start"], &t["end"]].map(number)
    };
    let threads = listed["threads"].as_array().cloned().unwrap_or_default();
    let mut out: Vec<_> = threads.iter().map(|t| (text(t, "body"), text(t, "designation"), text(t, "hand"), place(t))).collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A tapped M6 plate at the origin and a bar tapped M8 left-hand beside it: the two features that
/// made the bodies, and the plate's hole.
fn two_tapped_parts(s: &mut Session, modeled: bool) -> [Value; 3] {
    let plate = run(s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
    let hole = run(s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "depth": 8, "thread": "M6", "modeled": modeled}));
    let bar = run(s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [60, 0, 0], "body_name": "Bar", "operation": "new"}));
    run(s, "solid.hole", json!({"position": [70, 10, 10], "direction": [0, 0, -1], "depth": 8, "thread": "M8-LH", "modeled": modeled}));
    [plate["feature"].clone(), bar["feature"].clone(), hole["feature"].clone()]
}

/// A Move with Copy gives each copy its body's threads, cosmetic or modelled, where the copy is and
/// with the hand they had (#41594): two bodies turned a quarter about Z and lifted 50, picked as
/// bodies or as the features that made them, and a copy of a copy. They follow a later edit of the
/// hole, and a design opened again has them.
#[test]
fn a_move_with_copy_gives_each_copy_its_threads() {
    let near = |got: &[f64; 8], want: [f64; 8]| got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6);
    let turned = |[x, y, z, i, j, k, start, end]: [f64; 8]| [-y, x, z + 50.0, -j, i, k, start, end];
    for modeled in [false, true] {
        for by_feature in [false, true] {
            let what = format!("modeled {modeled}, by feature {by_feature}");
            let mut s = Session::default();
            let [plate, bar, hole] = two_tapped_parts(&mut s, modeled);
            let mut p = json!({"translate": [0, 0, 50], "axis": [0, 0, 1], "angle": 90, "copy": true});
            if by_feature {
                p["body_features"] = json!([plate, bar]);
            } else {
                p["bodies"] = json!(["Plate", "Bar"]);
            }
            run(&mut s, "solid.move", p);
            run(&mut s, "solid.move", json!({"bodies": ["Plate (2)"], "translate": [100, 0, 0], "copy": true}));
            let check = |s: &mut Session, designation: &str, x: f64, when: &str| {
                let threads = thread_places(s);
                let names: Vec<&str> = threads.iter().map(|t| t.0.as_str()).collect();
                assert_eq!(names, ["Bar", "Bar (2)", "Plate", "Plate (2)", "Plate (2) (2)"], "{what}, {when}: {threads:?}");
                let [bar, bar2, plate, plate2, plate3] = [0, 1, 2, 3, 4].map(|k| &threads[k]);
                assert!(
                    (plate.3[0] - x).abs() < 1e-6 && plate.1 == designation && plate.2 == "right" && bar.2 == "left",
                    "{what}, {when}: {threads:?}"
                );
                for (copy, of) in [(bar2, bar), (plate2, plate), (plate3, plate)] {
                    assert_eq!((&copy.1, &copy.2), (&of.1, &of.2), "{what}, {when}");
                }
                let mut further = turned(plate.3);
                further[0] += 100.0;
                let placed = near(&bar2.3, turned(bar.3)) && near(&plate2.3, turned(plate.3)) && near(&plate3.3, further);
                assert!(placed, "{what}, {when}: {threads:?}");
            };
            check(&mut s, "M6", 10.0, "made");
            let params = json!({"position": [25, 10, 10], "direction": [0, 0, -1], "depth": 8, "thread": "M5", "modeled": modeled});
            run(&mut s, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": params}));
            check(&mut s, "M5", 25.0, "after an edit of the hole");
            let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            check(&mut again, "M5", 25.0, "opened again");
        }
    }
}

/// A screw in the tapped hole of a copy made with Move and Copy, or with Copy Bodies, is an intended
/// thread engagement, as in a Pattern's copy, and the two equal holes are one group (#41594).
#[test]
fn a_screw_in_a_moved_copys_tapped_hole_is_intended() {
    for command in ["solid.move", "component.copy_bodies"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "depth": 8, "thread": "M6"}));
        if command == "solid.move" {
            run(&mut s, command, json!({"bodies": ["Plate"], "translate": [0, 60, 0], "copy": true}));
        } else {
            // Copied in place, then moved.
            let copy = run(&mut s, command, json!({"bodies": ["Plate"]}))["bodies"][0].clone();
            run(&mut s, "solid.move", json!({"bodies": [copy], "translate": [0, 60, 0]}));
        }
        let holes = run(&mut s, "inspect.holes", json!({}));
        let groups = holes["groups"].as_array().cloned().unwrap_or_default();
        assert!(groups.len() == 1 && groups[0]["quantity"] == 2 && groups[0]["thread"] == "M6", "{command}: {holes}");
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [10, 70, 2], "body_name": "Screw", "operation": "new"}));
        run(&mut s, "solid.thread", json!({"face": [13, 70, 9], "designation": "M6"}));
        let found = run(&mut s, "inspect.interference", json!({}));
        let intents: Vec<&str> = found["interferences"].as_array().into_iter().flatten().filter_map(|i| i["intent"].as_str()).collect();
        assert_eq!(intents, ["intended: thread engagement (M6)"], "{command}: {found}");
    }
}

/// A copy in a component placed twice has its thread in both placements, each on its own body.
#[test]
fn a_moved_copy_in_a_component_placed_twice_has_its_thread_in_both() {
    for modeled in [false, true] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "depth": 8, "thread": "M6", "modeled": modeled}));
        run(&mut s, "solid.move", json!({"bodies": ["Plate"], "translate": [0, 60, 0], "copy": true}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [100, 0, 0]}));
        let world = s.world_state().unwrap();
        let threads: Vec<_> = world.threads.iter().chain(world.modelled_threads.values().flatten()).collect();
        let mut at: Vec<[i64; 2]> = threads.iter().map(|t| [t.axis_point.x, t.axis_point.y].map(|v| v.round() as i64)).collect();
        at.sort_unstable();
        assert_eq!(at, [[10, 10], [10, 70], [110, 10], [110, 70]], "modeled {modeled}: {threads:?}");
        let bodies: std::collections::BTreeSet<&str> = threads.iter().map(|t| t.body.as_str()).collect();
        assert!(bodies.len() == 4 && bodies.iter().all(|b| world.body(b).is_some()), "modeled {modeled}: {threads:?}");
    }
}

/// `move-copy-tapped-0.72.1.sc` was saved by the SolidCraft 0.72.1 release CLI: a tapped plate and its
/// copy, 60 mm along Y, which had no thread there. Opened, the copy has it. No body changed, so
/// nothing is said to have come out differently.
#[test]
fn a_moved_copy_saved_by_0_72_1_has_its_thread_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/move-copy-tapped-0.72.1.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let threads = thread_places(&mut s);
    let at: Vec<(&str, i64)> = threads.iter().map(|t| (t.0.as_str(), t.3[1].round() as i64)).collect();
    assert_eq!(at, [("Plate", 10), ("Plate (2)", 70)], "{threads:?}");
}

/// #26387: the grouped modelled path cuts the bodies and returns before the per-face loop, so
/// its records must be kept before that: model.threads lists both grouped threads.
#[test]
fn a_grouped_modelled_thread_is_listed_by_model_threads() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":20,"body_name":"First"}));
    run(&mut s, "solid.cylinder", json!({"base":[20,0,0],"radius":4,"height":20,"body_name":"Second"}));
    run(
        &mut s,
        "solid.thread",
        json!({"faces":[{"body":"First","point":[4,0,10]},{"body":"Second","point":[24,0,10]}],"designation":"M8","modeled":true}),
    );
    let listed = run(&mut s, "model.threads", json!({}));
    let bodies: Vec<&str> = listed["threads"].as_array().into_iter().flatten().filter_map(|t| t["body"].as_str()).collect();
    assert_eq!(bodies.len(), 2, "both grouped modelled threads are listed: {listed}");
}

/// What a rename may change in a state: each body's name and face names, and the threads.
fn named(st: &solidcraft_doc::ModelState) -> Value {
    let bodies: Vec<Value> = st.bodies.iter().map(|b| json!([b.name, *solidcraft_doc::naming::face_names(b)])).collect();
    json!({"bodies": bodies, "cosmetic": st.threads, "modelled": st.modelled_threads})
}

/// The names of the state after every feature.
fn every_name(s: &Session) -> Vec<Value> {
    s.model.results.iter().map(|r| named(&r.state)).collect()
}

/// #30458: renaming a threaded body evaluated the whole design again. Its threads take the new
/// name instead, as in the renamed design evaluated afresh, and so do undo and redo.
#[test]
fn renaming_a_threaded_body_evaluates_nothing() {
    for modeled in [false, true] {
        let cases: [&[(&str, Value)]; 3] = [
            &[
                ("solid.cylinder", json!({"diameter":8,"height":12,"body_name":"Bolt"})),
                ("solid.thread", json!({"face":[4,0,6],"designation":"M8","modeled":modeled})),
            ],
            &[
                ("solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Bolt"})),
                ("solid.hole", json!({"position":[10,10,10],"direction":[0,0,-1],"thread":"M6","modeled":modeled})),
                ("solid.box", json!({"length":4,"width":4,"height":4,"corner":[0,0,10],"operation":"join"})),
            ],
            &[
                ("solid.cylinder", json!({"diameter":8,"height":12,"body_name":"Bolt"})),
                ("solid.thread", json!({"face":[4,0,6],"designation":"M8","modeled":modeled})),
                ("solid.pattern.rectangular", json!({"bodies":["Bolt"],"dir1":[1,0,0],"count1":3,"spacing1":20})),
            ],
        ];
        for (case, commands) in cases.into_iter().enumerate() {
            let what = format!("case {case}, modeled {modeled}");
            let mut s = Session::default();
            for (command, params) in commands {
                run(&mut s, command, params.clone());
            }
            let before = every_name(&s);
            assert!(before.last().unwrap().to_string().contains("\"body\":\"Bolt\""), "{what}: threaded: {before:?}");
            s.evaluations = 0;
            run(&mut s, "body.rename", json!({"body":"Bolt","name":"Screw"}));
            assert_eq!(s.evaluations, 0, "{what}: a rename evaluates nothing");
            let after = every_name(&s);
            assert!(!after.last().unwrap().to_string().contains("\"Bolt\""), "{what}: {after:?}");
            let mut fresh = Session::new((*s.doc).clone());
            fresh.refresh();
            assert_eq!(every_name(&fresh), after, "{what}: as evaluating the renamed design");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(every_name(&s), before, "{what}: undo");
            run(&mut s, "edit.redo", json!({}));
            assert_eq!(every_name(&s), after, "{what}: redo");
            assert_eq!(s.evaluations, 0, "{what}: nor do its undo and redo");
            s.refresh();
            assert_eq!(s.model.last_recomputed, 0, "{what}: the next evaluation reuses every result");
        }
    }
}

/// #30458: renaming several threaded bodies at once keeps every result; where the bodies' names
/// can't just change (a message quotes one), the design is evaluated once, not once per body.
#[test]
fn renaming_several_bodies_evaluates_the_design_once_at_most() {
    let mut s = Session::default();
    for (i, name) in ["P", "l", "a"].into_iter().enumerate() {
        run(&mut s, "solid.cylinder", json!({"base":[20 * i,0,0],"diameter":8,"height":12,"operation":"new","body_name":name}));
        run(&mut s, "solid.thread", json!({"face":[20 * i + 4,0,6],"designation":"M8","modeled":true}));
    }
    let rename = |s: &mut Session| {
        run(s, "body.rename", json!({"bodies":["P","l","a"],"name":"Screw"}));
        let after = every_name(s);
        for name in ["Screw", "Screw (2)", "Screw (3)"] {
            assert!(
                s.model.state().body(name).is_some_and(|_| after.last().unwrap()["modelled"].to_string().contains(&format!("\"{name}\""))),
                "{after:?}"
            );
        }
        let mut fresh = Session::new((*s.doc).clone());
        fresh.refresh();
        assert_eq!(every_name(&fresh), after, "as evaluating the renamed design");
        assert_eq!(
            s.model.results.iter().map(|r| (&r.error, &r.warning)).collect::<Vec<_>>(),
            fresh.model.results.iter().map(|r| (&r.error, &r.warning)).collect::<Vec<_>>()
        );
    };
    rename(&mut s);
    assert_eq!(s.model.last_recomputed, 0, "the renamed bodies are not built again");
    run(&mut s, "edit.undo", json!({}));
    // A later feature fails, with a message the bodies' old names are in.
    run(&mut s, "solid.box", json!({"name":"Base","corner":[0,30,0],"length":10,"width":10,"height":10,"operation":"new","body_name":"Plate"}));
    let pocket = run(&mut s, "solid.box", json!({"corner":[2,32,2],"length":3,"width":3,"height":3,"operation":"cut","targets":"Plate"}));
    run(&mut s, "timeline.edit", json!({"feature":"Base","set":{"body_names":["Renamed"]}}));
    let error = s.model.result(pocket["feature"].as_u64().unwrap()).and_then(|r| r.error.clone()).unwrap();
    assert!(["P", "l", "a"].iter().all(|n| error.contains(n)), "{error}");
    s.evaluations = 0;
    rename(&mut s);
    assert_eq!(s.evaluations, 1, "one evaluation for the three bodies");
}

/// #26387: a modelled thread in a component occurrence travels with the placement, as a cosmetic
/// one does, so the world state's model.threads lists it where the component is.
#[test]
fn a_placed_component_lists_its_modelled_thread_in_model_threads() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Stud","grounded":false}));
    run(&mut s, "solid.cylinder", json!({"diameter":8,"height":20}));
    run(&mut s, "solid.thread", json!({"face":[4,0,10],"designation":"M8x1.25","modeled":true}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[30,20,10],"axis":[1,0,0],"angle":"0 deg"}));
    let listed = run(&mut s, "model.threads", json!({}));
    let threads: Vec<&Value> = listed["threads"].as_array().into_iter().flatten().collect();
    assert_eq!(threads.len(), 1, "the placed modelled thread is listed: {listed}");
    assert!(threads[0]["designation"].as_str().is_some_and(|d| d.starts_with("M8")), "the placed thread is an M8: {listed}");
    assert!((threads[0]["axis"][2].as_f64().unwrap_or(0.0).abs() - 1.0).abs() < 1e-9, "the placed axis stays along Z: {listed}");
}

/// Before Unified support, an inch callout without a stored form was refused as metric.
/// Opening it must not opt in; creating or explicitly editing that Thread records its series, UNC,
/// which takes the place of the form.
#[test]
fn unified_threads_require_a_saved_form_but_new_and_edited_threads_record_it() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":3.175,"height":10}));
    let params = json!({"face":[3.175,0,5],"designation":"1/4-20 UNC"});
    let made = run(&mut s, "solid.thread", params.clone());
    let feature = made["feature"].as_u64().unwrap();
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(saved["features"].as_array().unwrap().last().unwrap()["series"], "unc");
    let assert_unified = |session: &Session| {
        assert!(session.model.results.last().unwrap().error.is_none());
        let state = session.model.state();
        assert_eq!(state.threads.len(), 1);
        assert_eq!(state.threads[0].series, ThreadItem::Unc);
        assert_eq!(state.threads[0].designation, "1/4-20 UNC");
        assert_eq!((state.threads[0].major_diameter, state.threads[0].pitch), (6.35, 1.27));
    };
    assert_unified(&Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap()));

    // Match the file before this change: no Thread series and no thread-series pending-format
    // marker, so the Thread is read as a design saved before it (with no form: before Unified
    // support).
    let mut legacy = saved;
    legacy["features"].as_array_mut().unwrap().last_mut().unwrap().as_object_mut().unwrap().remove("series");
    crate::format_test_util::saved_without(&mut legacy, "thread-series");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&legacy.to_string()).unwrap());
    let error = reopened.model.results.last().unwrap().error.as_deref().unwrap();
    assert!(error.contains("`1/4-20 UNC` is a unified designation, not metric"), "{error}");
    assert!(reopened.model.state().threads.is_empty());

    // Other forms keep their historical inference from a designation with no stored form. ISO 2902
    // lists no 1 mm trapezoidal pitch (its finest is 1.5 mm), so the 6.35 mm shaft takes Tr6.35x1.5.
    let mut trapezoidal = legacy;
    trapezoidal["features"].as_array_mut().unwrap().last_mut().unwrap()["designation"] = json!("Tr6.35x1.5");
    let trapezoidal = Session::new(solidcraft_doc::Document::from_json(&trapezoidal.to_string()).unwrap());
    assert!(trapezoidal.model.results.last().unwrap().error.is_none());
    assert_eq!(trapezoidal.model.state().threads[0].series, ThreadItem::Trapezoidal);

    run(&mut reopened, "timeline.redefine", json!({"feature":feature,"command":"solid.thread","params":params}));
    assert_unified(&reopened);
    let saved = reopened.doc.to_json();
    let value: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(value["features"].as_array().unwrap().last().unwrap()["series"], "unc");
    assert_unified(&Session::new(solidcraft_doc::Document::from_json(&saved).unwrap()));
}

#[test]
fn unified_thread_takes_a_drilled_hole_and_refuses_the_wrong_side_class() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    // The catalogue's #7 cutting-tap drill for 1/4-20 UNC is 0.201 in = 5.1054 mm.
    run(&mut s, "solid.hole", json!({"position":[10,10,10],"diameter":5.1054}));
    let before = s.doc.to_json();
    for modeled in [false, true] {
        let error =
            s.execute("solid.thread", &json!({"face":[12.5527,10,5],"designation":"1/4-20 UNC-2A","modeled":modeled})).unwrap_err().to_string();
        assert!(error.contains("hole needs 1B, 2B or 3B"), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }
    for designation in ["1/4-20 UNC", "1/4-20 UNC-2B"] {
        for modeled in [false, true] {
            let mut trial = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
            run(&mut trial, "solid.thread", json!({"face":[12.5527,10,5],"designation":designation,"modeled":modeled}));
            let state = trial.model.state();
            if modeled {
                assert!(state.bodies[0].body.validity().is_empty());
                // The #7 pilot is set to the thread's minor diameter first, and the internal 60°
                // groove runs from there out to its root: 10/P turns times 2π∫ r w(r) dr. With no
                // class, the basic groove from the minor radius d/2 - 5 P √3/16 to the major radius.
                // In class 2B, the thread at the middle of ASME B1.1's limits (inches: minor
                // diameter 0.196 to 0.207, pitch diameter 0.2175 to 0.2224, major diameter at least
                // 0.25): its crest at the middle of the minor diameter, the tooth half a pitch wide
                // at the middle of the pitch diameter (the flanks moved from the basic pitch diameter
                // E = d - 0.649519 P by as much), and the root, the major diameter 2B gives only its
                // smallest, moved with them.
                let pitch = 1.27;
                let (crest, removed) = if designation.ends_with("-2B") {
                    let (inch, minor, pd) = (25.4, (0.196 + 0.207) / 2.0, (0.2175 + 0.2224) / 2.0);
                    let crest = minor / 2.0 * inch;
                    let root = (0.25 + pd - (0.25 - 0.649519 * 0.05)) / 2.0 * inch;
                    let flat = pitch / 2.0 - (pd / 2.0 * inch - crest) * 2.0 * 30f64.to_radians().det_tan();
                    (crest, 10.0 / pitch * form_turn(pitch, flat, crest, 30.0, 30.0, crest, root, true))
                } else {
                    let minor = 3.175 - 5.0 * pitch * 3f64.sqrt() / 16.0;
                    (minor, 10.0 / pitch * form_turn(pitch, pitch / 4.0, minor, 30.0, 30.0, minor, 3.175, true))
                };
                let pilot_volume = 4000.0 - PI * crest * crest * 10.0;
                let actual = exact_volume(&trial, &state.bodies[0].name);
                assert!((actual - (pilot_volume - removed)).abs() < removed * 1e-4, "{designation}: {actual}, removed {removed}");
                assert!((across_crests(&trial, &state.bodies[0].name) - 2.0 * crest).abs() < 1e-6, "{designation}");
            } else {
                assert_eq!(state.threads[0].designation, designation);
                assert_eq!(state.threads[0].pitch, 1.27);
                assert!(state.threads[0].internal);
            }
        }
    }
}

#[test]
fn unified_threads_refuse_mismatched_shafts_and_suggest_a_catalogued_size() {
    for modeled in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":5,"height":10}));
        let before = s.doc.to_json();
        let error = s.execute("solid.thread", &json!({"face":[5,0,5],"designation":"1/4-20 UNC","modeled":modeled})).unwrap_err().to_string();
        assert!(error.contains("does not fit a 10.00 mm shaft") && error.contains("this shaft takes 3/8-16 UNC"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        let error = s.execute("solid.thread", &json!({"face":[5,0,5],"designation":"3/8-16 UNC-2B","modeled":modeled})).unwrap_err().to_string();
        assert!(error.contains("class 2B") && error.contains("shaft needs 1A, 2A or 3A"), "{error}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// The two places an ISO metric thread is tried with a class: an 8 mm shaft 6 mm long, and a 6.8
/// mm hole (the tap maker's M8 drill) through a 6 mm plate. The point on the face, the face's side.
fn metric_class_stock(s: &mut Session, hole: bool) -> ([f64; 3], bool) {
    if hole {
        run(s, "solid.box", json!({"length":20,"width":20,"height":6}));
        run(s, "solid.hole", json!({"position":[10,10,6],"diameter":6.8}));
        ([13.4, 10.0, 3.0], true)
    } else {
        run(s, "solid.cylinder", json!({"radius":4,"height":6}));
        ([4.0, 0.0, 3.0], false)
    }
}

/// An ISO metric designation keeps its ISO 965-1 tolerance class in the callout, through a save
/// and reopen, under either parameter check; the size is the designation's without the class.
#[test]
fn metric_shaft_and_hole_threads_keep_their_class_after_reopen() {
    for check in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        for (hole, given, shown, major, pitch) in [
            (false, "M8-6g", "M8-6g", 8.0, 1.25),
            (false, "M8x1.25-5g6g", "M8-5g6g", 8.0, 1.25),
            (false, "M8 – 4h", "M8-4h", 8.0, 1.25),
            (true, "M8-6H", "M8-6H", 8.0, 1.25),
            (true, "M8x1-5H6H", "M8x1-5H6H", 8.0, 1.0),
        ] {
            let mut s = Session { param_check: check, ..Session::default() };
            let (face, internal) = metric_class_stock(&mut s, hole);
            let reply = run(&mut s, "solid.thread", json!({"face":face,"designation":given}));
            assert_eq!(reply["thread"]["designation"], shown, "{given}");
            assert_eq!(run(&mut s, "model.threads", json!({}))["threads"][0]["designation"], shown);
            let assert_thread = |session: &Session| {
                assert!(session.model.results.iter().all(|r| r.error.is_none()), "{given}");
                let state = session.model.state();
                let thread = &state.threads[0];
                assert_eq!(thread.designation, shown);
                assert_eq!((thread.major_diameter, thread.pitch, thread.internal), (major, pitch, internal), "{given}");
            };
            assert_thread(&s);
            let saved = s.doc.to_json();
            let value: Value = serde_json::from_str(&saved).unwrap();
            assert_eq!(value["features"].as_array().unwrap().last().unwrap()["designation"], given, "saved as given");
            // The class is part of format 73 since the 0.51.1 release, so it is never pending,
            // whatever other changes are.
            if let Some(pending) = value.get("format_pending").and_then(Value::as_array) {
                assert!(!pending.iter().any(|c| c == "metric-thread-class"), "{pending:?}");
            }
            assert_thread(&Session::new(solidcraft_doc::Document::from_json(&saved).unwrap()));
        }
    }
}

/// A lowercase class is a shaft's and an uppercase one a hole's (ISO 965-1); the other side's is
/// refused, cosmetic or modelled, and the design is left as it was.
#[test]
fn a_metric_class_for_the_other_side_is_refused() {
    for (hole, given, wants) in [(false, "M8-6H", "this shaft needs e, f, g or h"), (true, "M8-6g", "this hole needs G or H")] {
        for modeled in [false, true] {
            let mut s = Session::default();
            let (face, _) = metric_class_stock(&mut s, hole);
            let before = s.doc.to_json();
            let error = s.execute("solid.thread", &json!({"face":face,"designation":given,"modeled":modeled})).unwrap_err().to_string();
            assert!(error.contains(&format!("class {}", &given[3..])) && error.contains(wants), "{error}");
            assert_eq!(s.doc.to_json(), before);
        }
    }
    // A size that doesn't fit is refused with the size that does, not with the class added.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":5,"height":10}));
    let error = s.execute("solid.thread", &json!({"face":[5,0,5],"designation":"M8-6g"})).unwrap_err().to_string();
    assert!(error.contains("an M8-6g thread does not fit a 10.00 mm shaft; this shaft takes M10"), "{error}");
}

/// The class sizes a modelled thread: with it the thread is made at the middle of the class, so
/// its body is another than without (the native B-rep encoding, compared byte for byte, two
/// sessions without a class first to show the build is repeatable), its face set to the middle of
/// the class's limits of its crest diameter, where without a class it is set to the basic one
/// (ISO 965-1, M8: 6g's major diameter 7.760 to 7.972 mm against 8 mm; 6H's minor diameter 6.647
/// to 6.912 mm against D1 = 8 - 1.082532 x 1.25 mm). On a cosmetic thread the class is an
/// annotation: the same body, and the same numbers, bit for bit.
#[test]
fn a_metric_class_changes_only_a_modelled_threads_geometry() {
    let build = |hole: bool, designation: &str, modeled: bool| {
        let mut s = Session::default();
        let (face, _) = metric_class_stock(&mut s, hole);
        run(&mut s, "solid.thread", json!({"face":face,"designation":designation,"modeled":modeled}));
        let state = s.model.state();
        let body = solidcraft_kernel::encode_native_body(&state.bodies[0].body).unwrap();
        // A modelled thread is the groove itself and leaves no cosmetic marking.
        assert_eq!(state.threads.len(), usize::from(!modeled));
        let marking = state.threads.first().map(|t| {
            let numbers =
                [t.major_diameter, t.radius, t.pitch, t.axis_point.x, t.axis_point.y, t.axis_point.z, t.axis.x, t.axis.y, t.axis.z, t.start, t.end]
                    .map(f64::to_bits);
            (numbers, t.internal, t.series, t.hand, t.starts)
        });
        // The diameter of the thread's crests: over a shaft's, across a hole's.
        let name = state.bodies[0].name.clone();
        let crests = if hole { across_crests(&s, &name) } else { over_crests(&s, &name) };
        (body, marking, crests)
    };
    for (hole, class, basic, middle) in [(false, "M8-6g", 8.0, (7.76 + 7.972) / 2.0), (true, "M8-6H", 8.0 - 1.082532 * 1.25, (6.647 + 6.912) / 2.0)] {
        for modeled in [false, true] {
            let plain = build(hole, "M8", modeled);
            assert!(build(hole, "M8", modeled) == plain, "the build repeats (hole {hole}, modelled {modeled})");
            let classed = build(hole, class, modeled);
            if modeled {
                assert!(classed.0 != plain.0, "{class}: the modelled thread was not made at the middle of the class");
                assert!((plain.2 - basic).abs() < 1e-6, "M8: {} mm at its crests, not {basic}", plain.2);
                assert!((classed.2 - middle).abs() < 1e-6, "{class}: {} mm at its crests, not {middle}", classed.2);
            } else {
                assert!(classed == plain, "{class} changed the cosmetic thread's geometry");
            }
        }
    }
}

#[test]
fn automatic_thread_sizing_stays_metric_until_unified_is_selected() {
    for (series, designation, major, pitch) in
        [(None, "M6", 6.0, 1.0), (Some("iso_metric_coarse"), "M6", 6.0, 1.0), (Some("unc"), "1/4-20 UNC", 6.35, 1.27)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":3.175,"height":10}));
        let mut params = json!({"face":[3.175,0,5]});
        if let Some(series) = series {
            params["series"] = json!(series);
        }
        run(&mut s, "solid.thread", params);
        let state = s.model.state();
        let thread = &state.threads[0];
        assert_eq!(thread.designation, designation);
        assert_eq!((thread.major_diameter, thread.pitch), (major, pitch));
    }
}

/// A Thread call names its series with `series`: `form`, the older Thread tool's name for it, is
/// gone, and a call that still gives it, whatever it gives, is refused with a note naming `series`,
/// under either parameter check, the design left as it was.
#[test]
fn a_thread_call_that_gives_form_is_refused_naming_series() {
    for check in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        let mut s = Session { param_check: check, ..Session::default() };
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 10}));
        let saved = s.doc.to_json();
        for form in [json!("metric"), json!("unc"), json!(null)] {
            let e = s.execute("solid.thread", &json!({"face": [3, 0, 5], "form": form})).unwrap_err().to_string();
            assert!(e.contains("`form` is gone: give `series`"), "{check:?} {form}: {e}");
            assert_eq!(s.doc.to_json(), saved, "{check:?} {form}");
        }
    }
}

/// A Thread named 1/4-20 UNC-2A keeps its size and its class, 6.35 mm and 25.4/20 mm. Modelled, it
/// is made at the middle of the class: the shaft is set to the middle of 2A's major diameter
/// limits (ASME B1.1: 0.2408 to 0.2489 in) and loses the ring outside it, and its ten pitches lose
/// ten turns of the groove at the middle of the class, 2π∫ r w(r) dr each from its root to the
/// crest: the tooth half a pitch wide at the middle of 2A's pitch diameter (0.2127 to 0.2164 in),
/// the root at 2A's largest minor diameter (0.1876 in), which the basic root moved with the flanks
/// would lie past.
#[test]
fn a_unified_thread_with_its_class_is_cut_at_the_middle_of_the_class() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let (d, p, len) = (6.35, 1.27, 12.7);
    for modeled in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": len, "body_name": "Shaft"}));
        let before = exact_volume(&s, "Shaft");
        run(&mut s, "solid.thread", json!({"face": [d / 2.0, 0, len / 2.0], "designation": "1/4-20 UNC-2A", "modeled": modeled}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "modeled {modeled}");
        let state = s.model.state();
        if modeled {
            assert!(state.body("Shaft").unwrap().body.validity().is_empty());
            // The middle of 2A's major diameter limits, 0.2408 and 0.2489 in; the thread service
            // writes them in mm times 25.4, rounded to four places.
            let crest = (0.2408 + 0.2489) * 25.4 / 4.0;
            let limits = solidcraft_doc::thread_forms::class_limits_mm("1/4-20 UNC", "2A", false).unwrap();
            assert!(((limits.major_min.unwrap() + limits.major_max.unwrap()) / 4.0 - crest).abs() < 1e-4, "{limits:?}");
            let g = solidcraft_doc::read_thread("1/4-20 UNC").unwrap().modelled_groove(false, Some("2A")).unwrap();
            assert!((g.crest_r - crest).abs() < 1e-9, "{g:?}");
            let pitch_diameter = (0.2127 + 0.2164) * 25.4 / 2.0;
            let flat = p / 2.0 - (crest - pitch_diameter / 2.0) * 2.0 * 30f64.to_radians().det_tan();
            let turn = form_turn(p, flat, crest, 30.0, 30.0, 0.1876 * 25.4 / 2.0, crest, false);
            let want = PI * (d * d / 4.0 - crest * crest) * len + len / p * turn;
            let got = before - exact_volume(&s, "Shaft");
            assert!((got - want).abs() < want * 1e-4, "removed {got}: the ring outside the class's middle and ten turns of its groove, {want}");
            assert!((over_crests(&s, "Shaft") - 2.0 * crest).abs() < 1e-6, "{}", over_crests(&s, "Shaft"));
        } else {
            let thread = &state.threads[0];
            assert_eq!((thread.designation.as_str(), thread.class.as_deref()), ("1/4-20 UNC-2A", Some("2A")));
            assert_eq!(thread.series, ThreadItem::Unc);
            assert!((thread.major_diameter - d).abs() < 1e-9);
            assert!((thread.pitch - 25.4 / 20.0).abs() < 1e-12);
            assert!(!thread.internal);
        }
    }
}

/// A modelled thread sets the face it is cut on to the thread's own size first: a shaft drawn at
/// 6.2 mm and threaded M6 is an M6 shaft, 6 mm over its crests with no class, and in class 6g the
/// middle of the class's major diameter limits, which the thread service gives as 5.794 and 5.974
/// mm (ISO 965-1: es -26 µm, Td 180 µm): 5.884 mm. A cosmetic M6 leaves the shaft at 6.2 mm, and
/// 6H, a hole's class, is refused on the shaft, the design left as it was.
#[test]
fn a_modelled_thread_turns_its_shaft_to_the_threads_size() {
    let shaft = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 3.1, "height": 12, "body_name": "Shaft"}));
        s
    };
    let limits = solidcraft_doc::thread_forms::class_limits_mm("M6", "6g", false).unwrap();
    let (least, most) = (limits.major_min.unwrap(), limits.major_max.unwrap());
    assert!((least - 5.794).abs() < 1e-9 && (most - 5.974).abs() < 1e-9, "{limits:?}");
    let middle = (least + most) / 2.0;
    assert!((middle - 5.884).abs() < 1e-9);
    for (class, crest) in [(None, 6.0), (Some("6g"), middle)] {
        let mut s = shaft();
        let mut ask = json!({"face": [3.1, 0, 6], "designation": "M6", "modeled": true});
        if let Some(class) = class {
            ask["class"] = json!(class);
        }
        let made = run(&mut s, "solid.thread", ask);
        assert!(made["warning"].is_null(), "{class:?}: {made}");
        assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty(), "{class:?}");
        let over = over_crests(&s, "Shaft");
        assert!((over - crest).abs() < 1e-6, "{class:?}: {over} mm over the crests, not {crest}");
    }
    // Cosmetic: listed on the shaft's own 6.2 mm, the body as it was.
    let mut s = shaft();
    let before = exact_volume(&s, "Shaft");
    run(&mut s, "solid.thread", json!({"face": [3.1, 0, 6], "designation": "M6"}));
    assert!((exact_volume(&s, "Shaft") - before).abs() < 1e-9);
    assert!((over_crests(&s, "Shaft") - 6.2).abs() < 1e-9 && (s.model.state().threads[0].radius - 3.1).abs() < 1e-9);
    for modeled in [false, true] {
        let mut s = shaft();
        let saved = s.doc.to_json();
        let ask = json!({"face": [3.1, 0, 6], "designation": "M6", "class": "6H", "modeled": modeled});
        let e = s.execute("solid.thread", &ask).unwrap_err().to_string();
        assert!(e.contains("`M6` on a shaft takes class") && e.contains("not 6H"), "modelled {modeled}: {e}");
        assert_eq!(s.doc.to_json(), saved);
    }
}

/// A modelled G hole is made at the middle of ISO 228-1's one internal tolerance in class
/// `internal`, as a G shaft is at the middle of class A or B, and at the basic size with no class;
/// another class in the hole is refused naming `internal`, the design left as it was. G 1 (ISO
/// 228-1 table 1, 11 threads per inch): D = d = 33.249 mm, D1 = 30.291 mm; the internal thread's
/// minor diameter from D1 to D1 + TD1 = 30.931 mm (TD1 0.640 mm), its pitch diameter from D2 to
/// D2 + TD2 (TD2 0.180 mm), its major diameter at least D. So in `internal` the hole is 30.611 mm
/// across its crests, and its roots are at D moved out with the flanks by TD2 / 2 = 0.090 mm, as
/// the pitch diameter goes to the middle of its limits: 33.339 mm. The external thread's major
/// diameter runs from d - 2 TD2 = 32.889 mm to d in class A and in class B, so the shaft is 33.069
/// mm over its crests in either.
#[test]
fn a_g_hole_takes_its_one_tolerance_as_class_internal() {
    let hole = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 15, "corner": [-25, -25, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 16, "height": 17, "operation": "cut"}));
        s
    };
    for (class, crest, root) in [(None, 30.291, 33.249), (Some("internal"), (30.291 + 30.931) / 2.0, 33.249 + 0.180 / 2.0)] {
        let mut s = hole();
        let mut ask = json!({"face": [16, 0, 7], "designation": "G 1", "modeled": true});
        if let Some(class) = class {
            ask["class"] = json!(class);
        }
        run(&mut s, "solid.thread", ask);
        assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty(), "{class:?}");
        let across = across_crests(&s, "Plate");
        assert!((across - crest).abs() < 1e-6, "{class:?}: {across} mm across the crests, not {crest}");
        let roots = 2.0 * cylinder_radii(&s, "Plate").into_iter().fold(0.0, f64::max);
        assert!((roots - root).abs() < 1e-6, "{class:?}: {roots} mm across the roots, not {root}");
    }
    for class in ["A", "B", "6H"] {
        let mut s = hole();
        let saved = s.doc.to_json();
        let ask = json!({"face": [16, 0, 7], "designation": "G 1", "class": class, "modeled": true});
        let e = s.execute("solid.thread", &ask).unwrap_err().to_string();
        assert!(e.contains(&format!("`G 1` in a hole takes class internal, not {class}")), "{class}: {e}");
        assert_eq!(s.doc.to_json(), saved, "{class}");
    }
    for (class, crest) in [(None, 33.249), (Some("A"), 33.249 - 0.180), (Some("B"), 33.249 - 0.180)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 16.6, "height": 15, "body_name": "Shaft"}));
        let mut ask = json!({"face": [16.6, 0, 7], "designation": "G 1", "modeled": true});
        if let Some(class) = class {
            ask["class"] = json!(class);
        }
        run(&mut s, "solid.thread", ask);
        let over = over_crests(&s, "Shaft");
        assert!((over - crest).abs() < 1e-6, "{class:?}: {over} mm over the crests, not {crest}");
    }
}

/// A modelled tapped hole sets its wall to the thread's minor diameter before the groove is cut:
/// an M6 hole, drilled with the thread service's 5 mm drill, in class 6H has its crests at the
/// middle of the class's minor diameter limits (ISO 965-1: D1 4.917 mm and TD1 236 µm, about
/// 5.035 mm), and with no class at M6's basic minor diameter, D1 = 6 - 1.082532 mm (ISO 724).
#[test]
fn a_modelled_tapped_hole_sets_its_wall_to_the_threads_minor_diameter() {
    // ISO 965-1, M6 6H: the minor diameter from D1, 4.917 mm, to D1 + TD1, 5.153 mm.
    let middle = (4.917 + 5.153) / 2.0;
    let limits = solidcraft_doc::thread_forms::class_limits_mm("M6", "6H", true).unwrap();
    assert!((limits.minor_min.unwrap() - 4.917).abs() < 1e-9 && (limits.minor_max.unwrap() - 5.153).abs() < 1e-9, "{limits:?}");
    for (class, crest) in [(Some("6H"), middle), (None, 6.0 - 1.082532)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
        let mut hole = json!({"position": [10, 10, 10], "direction": [0, 0, -1], "thread": "M6", "modeled": true});
        if let Some(class) = class {
            hole["thread_class"] = json!(class);
        }
        run(&mut s, "solid.hole", hole);
        assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty(), "{class:?}");
        let across = across_crests(&s, "Plate");
        assert!((across - crest).abs() < 1e-6, "{class:?}: {across} mm across the crests, not {crest}");
    }
}

/// #28931: tapped holes whose axes cross, each with a modelled M4 thread, are all threaded, a
/// pattern copy among them. A modelled tapped hole is drilled at the size its thread sets its wall
/// to, M4's basic minor diameter D1 = 4 - 1.082532 x 0.7 mm (ISO 724), with its drill point left
/// where the 3.3 mm tap drill's is: the hole drilled at 3.3 mm with its wall then moved to D1. That
/// move was refused where the wall came to the radius of the hole it crosses. So each hole is the
/// one drilled at D1 with its shoulder lower by the length over which the 118° point narrows from
/// 1.65 mm to D1 / 2, (1.65 - D1 / 2) / tan 59°: the block is the same design drilled at D1 less a
/// cylinder of radius D1 / 2 that long at each of the three holes' bottoms, all in the material.
#[test]
fn tapped_holes_whose_axes_cross_are_all_threaded() {
    let minor = 4.0 - 1.082532 * 0.7;
    let build = |diameter: Option<f64>| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Block"}));
        let hole = |position: [f64; 3], direction: [f64; 3], depth: f64, thread_depth: f64, name: &str| {
            let mut h = json!({"position": position, "direction": direction, "thread": "M4", "depth": depth, "thread_depth": thread_depth,
                "modeled": true, "type": "drilled", "name": name});
            if let Some(d) = diameter {
                h["diameter"] = json!(d);
            }
            h
        };
        // Along x at z = 11.5, from x = 40 to 15; down at x = 30 from z = 20 to 8.5, and its copy at
        // x = 20: both cross the first, their axes meeting it.
        run(&mut s, "solid.hole", hole([40.0, 10.0, 11.5], [-1.0, 0.0, 0.0], 25.0, 22.0, "Across"));
        run(&mut s, "solid.hole", hole([30.0, 10.0, 20.0], [0.0, 0.0, -1.0], 11.5, 8.0, "Down"));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Down"], "dir1": [-1, 0, 0], "count1": 2, "spacing1": 10, "name": "Row"}));
        let problems: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().or(r.warning.as_ref()).cloned()).collect();
        assert!(problems.is_empty(), "drilled at {diameter:?}: {problems:?}");
        let state = s.model.state();
        assert!(state.body("Block").unwrap().body.validity().is_empty(), "drilled at {diameter:?}");
        // The two holes' threads, and the copy's.
        let threaded: Vec<usize> = state.modelled_threads.values().map(Vec::len).collect();
        assert!(threaded.len() == 3 && threaded.iter().all(|&n| n > 0), "drilled at {diameter:?}: {threaded:?}");
        drop(state);
        exact_volume(&s, "Block")
    };
    let (tapped, at_minor) = (build(None), build(Some(minor)));
    let shoulder = (1.65 - minor / 2.0) / (59.0_f64).to_radians().det_tan();
    let want = at_minor - 3.0 * PI * (minor / 2.0) * (minor / 2.0) * shoulder;
    assert!((tapped - want).abs() <= 1e-7 * want, "{tapped} mm3, not {want} ({at_minor} less three hole bottoms)");
}

/// A modelled M6 6H hole is cut at its minor diameter, 5.035 mm, wider than its 5.0 mm drill. Its
/// run-on above the entry face, and past the exit face of a hole as deep as the wall, must keep
/// clear of that wider bore, not only of the drill. A cap sitting flush on the entry face and a
/// base flush under the exit face, each with its own 5.0 mm holes, keep all their material. The
/// hole and its pattern copy are both checked.
#[test]
fn a_tapped_hole_wider_than_its_drill_leaves_the_bodies_at_its_faces_alone() {
    let mut s = Session::default();
    for (name, z) in [("Cap", 20), ("Base", -10)] {
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, z], "body_name": name, "operation": "new"}));
        for x in [15, 25] {
            run(&mut s, "solid.hole", json!({"position": [x, 15, z + 10], "direction": [0, 0, -1], "diameter": 5, "targets": [name]}));
        }
    }
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block", "operation": "new"}));
    let (cap, base) = (exact_volume(&s, "Cap"), exact_volume(&s, "Base"));
    run(
        &mut s,
        "solid.hole",
        json!({"position": [15, 15, 20], "direction": [0, 0, -1], "diameter": 5, "thread": "M6", "thread_class": "6H", "depth": 20,
            "modeled": true, "name": "Tapped"}),
    );
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Tapped"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "Row"}));
    let problems: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().or(r.warning.as_ref()).cloned()).collect();
    assert!(problems.is_empty(), "{problems:?}");
    let state = s.model.state();
    let threaded: Vec<usize> = state.modelled_threads.values().map(Vec::len).collect();
    assert!(threaded.len() == 2 && threaded.iter().all(|&n| n > 0), "{threaded:?}");
    drop(state);
    let (cap_after, base_after) = (exact_volume(&s, "Cap"), exact_volume(&s, "Base"));
    assert!(
        (cap_after - cap).abs() <= 1e-9 * cap && (base_after - base).abs() <= 1e-9 * base,
        "the cap had {cap} mm3 and has {cap_after} mm3; the base had {base} mm3 and has {base_after} mm3"
    );
}

/// A modelled tapped hole of a design saved before such holes were drilled at their thread's size
/// is marked `drilled_then_sized` by the format note: it is drilled at its tap drill and its wall
/// then set to size, as it was made, and an edit keeps the mark. An M6 drilled 12 mm deep and
/// threaded its full length: its thread, planned on the drilled wall, ends where that wall meets
/// the drill point, higher than the wall at size meets it, so the older hole removes a little less
/// material than one made now. Threaded 8 mm of the 12, neither reaches the point, and the two are
/// the same solid.
#[test]
fn a_tapped_hole_of_an_older_design_is_drilled_as_it_was_made_through_an_edit() {
    let block = |s: &mut Session| {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
    };
    let params = json!({"position": [20, 15, 20], "direction": [0, 0, -1], "thread": "M6", "depth": 12, "type": "drilled", "modeled": true});
    let mut s = Session::default();
    block(&mut s);
    let hole = run(&mut s, "solid.hole", params.clone())["feature"].as_u64().unwrap();
    let new = exact_volume(&s, "Block");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(saved["features"].as_array().unwrap().iter().all(|f| f.get("drilled_then_sized").is_none()), "a hole made now has no mark");
    crate::format_test_util::saved_without(&mut saved, "hole-tapped-drilled-at-size");
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let marked = |s: &Session| matches!(s.doc.feature(hole).unwrap().kind, solidcraft_doc::FeatureKind::Hole { drilled_then_sized: true, .. });
    assert!(marked(&old));
    let older = exact_volume(&old, "Block");
    assert!(older > new && older - new < 0.5, "{older} mm3 as it was made, {new} mm3 made now");
    run(&mut old, "timeline.edit", json!({"feature": hole, "set": {"thread_depth": "10"}}));
    assert!(marked(&old), "timeline.edit keeps the mark");
    let mut short = params;
    short["thread_depth"] = json!(8);
    run(&mut old, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": short.clone()}));
    assert!(marked(&old), "timeline.redefine keeps the mark");
    let mut now = Session::default();
    block(&mut now);
    run(&mut now, "solid.hole", short);
    let (older, new) = (exact_volume(&old, "Block"), exact_volume(&now, "Block"));
    assert!((older - new).abs() <= 1e-9 * new, "threaded 8 mm: {older} mm3 as it was made, {new} mm3 made now");
}

/// #27457: a countersunk hole with a modelled thread is made at the thread's own drill size, its
/// wall set to the minor diameter beside the countersink's cone: it was refused from M3 to M8
/// ("its surface opens across its seam"). It is the solid made by the same hole drilled at the
/// basic minor diameter, d - 1.082532 P (ISO 724), whose wall needs no move.
#[test]
fn a_countersunk_hole_with_a_modelled_thread_is_made_at_its_drill_size() {
    for (size, minor, head) in [("M3", 3.0 - 0.541266, 6.5), ("M5", 5.0 - 0.8660254, 10.0), ("M8", 8.0 - 1.353165, 15.0)] {
        let made = |diameter: Option<f64>| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 34, "width": 20, "height": 12, "body_name": "Plate"}));
            let mut hole = json!({"position": [17, 10, 12], "direction": [0, 0, -1], "type": "countersink", "cs_angle": "90 deg",
                "cs_diameter": head, "depth": 10, "thread": size, "modeled": true});
            if let Some(d) = diameter {
                hole["diameter"] = json!(d);
            }
            run(&mut s, "solid.hole", hole);
            assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty(), "{size} {diameter:?}");
            let across = across_crests(&s, "Plate");
            assert!((across - minor).abs() < 1e-6, "{size} {diameter:?}: {across} mm across the crests, not {minor}");
            exact_volume(&s, "Plate")
        };
        let (drilled, sized) = (made(None), made(Some(minor)));
        assert!((drilled - sized).abs() < 1e-6 * sized, "{size}: {drilled} vs {sized} mm3");
    }
}

/// A modelled tapped hole's groove is cut with continuous flanks, as a Thread feature cuts one:
/// the flank is one face along the whole thread, not one per half turn. An M8 tapped through a
/// 20 mm plate has the faces, and the volume, of the same thread cut by the Thread command in a
/// hole drilled to M8's minor diameter.
#[test]
fn a_modelled_tapped_hole_is_cut_with_continuous_flanks() {
    let plate = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "body_name": "Plate"}));
        s
    };
    let mut tapped = plate();
    run(&mut tapped, "solid.hole", json!({"position": [15, 15, 20], "direction": [0, 0, -1], "thread": "M8", "modeled": true}));
    let mut threaded = plate();
    run(&mut threaded, "solid.hole", json!({"position": [15, 15, 20], "direction": [0, 0, -1], "diameter": 6.6468}));
    run(&mut threaded, "solid.thread", json!({"face": [18.3234, 15, 10], "designation": "M8", "modeled": true}));
    let (tapped_faces, thread_faces) =
        (tapped.model.state().body("Plate").unwrap().body.face_count(), threaded.model.state().body("Plate").unwrap().body.face_count());
    assert!(tapped_faces <= thread_faces + 4, "the tapped hole has {tapped_faces} faces, the Thread command's {thread_faces}");
    let (a, b) = (exact_volume(&tapped, "Plate"), exact_volume(&threaded, "Plate"));
    assert!((a - b).abs() < 1e-3 * b, "{a} vs {b} mm3");
}

/// A modelled tapped hole saved before they were cut with continuous flanks keeps its flank faces
/// split at every half turn (`half_turn_flanks`, set by the format note) when it rebuilds and when
/// it is edited, with the same volume as the new cut.
#[test]
fn a_tapped_hole_saved_with_half_turn_flanks_keeps_them_through_an_edit() {
    let faces = |s: &Session| s.model.state().body("Plate").unwrap().body.face_count();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 20, "body_name": "Plate"}));
    let params = json!({"position": [15, 15, 20], "direction": [0, 0, -1], "thread": "M8", "modeled": true});
    let hole = run(&mut s, "solid.hole", params.clone())["feature"].as_u64().unwrap();
    let (continuous, volume) = (faces(&s), exact_volume(&s, "Plate"));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for f in saved["features"].as_array_mut().unwrap() {
        if f["type"] == "hole" {
            f["half_turn_flanks"] = json!(true);
        }
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let half_turn = faces(&old);
    assert!(half_turn > 2 * continuous, "{half_turn} faces with half-turn flanks, {continuous} with continuous ones");
    assert!((exact_volume(&old, "Plate") - volume).abs() < 1e-3 * volume);
    let mut edited = params;
    edited["thread_depth"] = json!(15);
    run(&mut old, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": edited.clone()}));
    let mut new = Session::default();
    run(&mut new, "solid.box", json!({"length": 30, "width": 30, "height": 20, "body_name": "Plate"}));
    run(&mut new, "solid.hole", edited);
    assert!(faces(&old) > 2 * faces(&new), "the edited hole keeps its half-turn faces: {} against {}", faces(&old), faces(&new));
    run(&mut old, "timeline.edit", json!({"feature": hole, "set": {"thread_depth": "10"}}));
    let solidcraft_doc::FeatureKind::Hole { half_turn_flanks, .. } = &old.doc.feature(hole).unwrap().kind else { panic!("a hole") };
    assert!(*half_turn_flanks, "timeline.edit keeps the flag");
}

/// Modelled M4x0.7 threads with a face each turn, one Thread feature per hole through an 11 mm
/// plate, all build, to the volume the same threads have with continuous flanks. Through 11 mm
/// the first groove leaves a face SMLib finds no point inside, and setting a later hole's wall to
/// size asks for a point inside that wall alone.
#[test]
fn flat_flank_threads_on_holes_beside_each_other_all_build() {
    let build = |continuous: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 90, "width": 30, "height": 11, "body_name": "Plate"}));
        for x in [10.0, 30.0, 50.0, 70.0] {
            run(&mut s, "solid.cylinder", json!({"base": [x, 10, -1], "radius": 2, "height": 13, "operation": "cut", "targets": ["Plate"]}));
        }
        for x in [12.0, 32.0, 52.0, 72.0] {
            run(&mut s, "solid.thread", json!({"face": [x, 10, 5], "designation": "M4x0.7", "modeled": true, "continuous_flanks": continuous}));
        }
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{e:?}"))).collect();
        assert!(errors.is_empty(), "continuous flanks {continuous}: {errors:?}");
        exact_volume(&s, "Plate")
    };
    let (flat, continuous) = (build(false), build(true));
    assert!((flat - continuous).abs() < 1e-6 * continuous, "{flat} vs {continuous} mm3");
}

const SIZES: [(f64, f64); 9] = [(3.0, 0.5), (4.0, 0.7), (5.0, 0.8), (6.0, 1.0), (8.0, 1.25), (10.0, 1.5), (12.0, 1.75), (16.0, 2.0), (20.0, 2.5)];

fn assert_tapped_depth(state: &solidcraft_doc::ModelState, entry: Vec3, inward: Vec3, offset: f64, depth: f64) {
    assert_eq!(state.threads.len(), 1);
    let thread = &state.threads[0];
    assert!(thread.internal);
    let a = (thread.axis_point + thread.axis * thread.start - entry).dot(inward);
    let b = (thread.axis_point + thread.axis * thread.end - entry).dot(inward);
    assert!((a.min(b) - offset).abs() < 1e-6, "thread entry {} mm, expected {offset} mm", a.min(b));
    assert!((a.max(b) - offset - depth).abs() < 1e-6, "thread end {} mm, expected {} mm", a.max(b), offset + depth);
}

#[test]
fn tapped_thread_depth_keeps_reference_edge_placement_after_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":60,"width":60,"height":12}));
    run(
        &mut s,
        "solid.hole",
        json!({"position":[30,30,12],"thread":"M6","depth":8,"thread_depth":3,
            "references":[{"edge":[0,25,12],"distance":"10 mm"},{"edge":[25,0,12],"distance":"12 mm"}]}),
    );
    let inward = Vec3::new(0.0, 0.0, -1.0);
    let entry = Vec3::new(10.0, 12.0, 12.0);
    assert_tapped_depth(&s.model.state(), entry, inward, 0.0, 3.0);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_tapped_depth(&reopened.model.state(), entry, inward, 0.0, 3.0);
    let solidcraft_doc::FeatureKind::Hole { references, thread_depth, .. } = &reopened.doc.features.last().unwrap().kind else {
        panic!("expected a referenced tapped hole");
    };
    assert_eq!(references.len(), 2);
    assert_eq!(thread_depth.as_ref().unwrap().to_string(), "3");
    assert_eq!(reopened.model.state().bodies[0].body.classify_point(Vec3::new(10.0, 12.0, 10.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
}

#[test]
fn tapped_thread_depth_is_independent_through_preview_redefine_undo_and_reload() {
    for (height, mut params, full) in
        [(12.0, json!({"depth":8,"type":"drilled"}), 8.0), (12.0, json!({}), 12.0), (12.0, json!({"to":[30,30,5]}), 7.0)]
    {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60,"width":60,"height":height,"body_name":"Plate"}));
        params["position"] = json!([30, 30, height]);
        params["direction"] = json!([0, 0, -1]);
        params["thread"] = json!("M6");
        let hole = run(&mut s, "solid.hole", params.clone())["feature"].as_u64().unwrap();
        let entry = Vec3::new(30.0, 30.0, height);
        let inward = Vec3::new(0.0, 0.0, -1.0);
        assert_tapped_depth(&s.model.state(), entry, inward, 0.0, full);
        let before = s.doc.to_json();
        let physical_volume = volume(&mut s, "Plate");

        // Version 29 never saved this field: its default remains the full wall.
        let mut legacy: Value = serde_json::from_str(&before).unwrap();
        legacy["format"] = json!("solidcraft/29");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&legacy.to_string()).unwrap());
        assert_tapped_depth(&reopened.model.state(), entry, inward, 0.0, full);

        params["thread_depth"] = json!(4);
        let redefine = json!({"feature":hole,"command":"solid.hole","params":params});
        let preview = s.preview(&[("timeline.redefine".into(), redefine.clone())]).unwrap();
        assert_tapped_depth(&preview.after, entry, inward, 0.0, 4.0);
        assert_eq!(s.doc.to_json(), before, "preview must not change the design");
        run(&mut s, "timeline.redefine", redefine);
        assert_tapped_depth(&s.model.state(), entry, inward, 0.0, 4.0);
        assert!((volume(&mut s, "Plate") - physical_volume).abs() < 1e-6, "thread depth must not change the drill geometry");
        let saved = s.doc.to_json();
        let reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert_tapped_depth(&reopened.model.state(), entry, inward, 0.0, 4.0);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        assert_tapped_depth(&s.model.state(), entry, inward, 0.0, full);
    }
}

#[test]
fn tapped_thread_depth_uses_the_cylinder_beyond_recesses_and_in_shallow_holes() {
    for (height, mut params, offset, full) in [
        (12.0, json!({"thread":"M6","type":"counterbore","cb_diameter":12,"cb_depth":5,"depth":9}), 5.0, 4.0),
        (12.0, json!({"thread":"G 1/4","type":"counterbore","cb_diameter":20,"cb_depth":5,"depth":9}), 5.0, 4.0),
        (12.0, json!({"thread":"1/4-20 UNC","type":"counterbore","cb_diameter":12,"cb_depth":5,"depth":9}), 5.0, 4.0),
        (12.0, json!({"thread":"M6","type":"countersink","cs_diameter":11,"cs_angle":"90 deg","depth":9}), 3.0, 6.0),
        (12.0, json!({"thread":"M36","type":"drilled","depth":3}), 0.0, 3.0),
        (5.0, json!({"thread":"M36"}), 0.0, 5.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60,"width":60,"height":height,"body_name":"Plate"}));
        params["position"] = json!([30, 30, height]);
        params["direction"] = json!([0, 0, -1]);
        let hole = run(&mut s, "solid.hole", params.clone())["feature"].as_u64().unwrap();
        let entry = Vec3::new(30.0, 30.0, height);
        let inward = Vec3::new(0.0, 0.0, -1.0);
        assert_tapped_depth(&s.model.state(), entry, inward, offset, full);
        params["thread_depth"] = json!(2);
        run(&mut s, "timeline.redefine", json!({"feature":hole,"command":"solid.hole","params":params}));
        assert_tapped_depth(&s.model.state(), entry, inward, offset, 2.0);
    }
}

#[test]
fn tapped_thread_depth_starts_at_the_entry_for_both_axis_directions() {
    for (entry, inward) in [(Vec3::new(0.0, 10.0, 6.0), Vec3::new(1.0, 0.0, 0.0)), (Vec3::new(20.0, 10.0, 6.0), Vec3::new(-1.0, 0.0, 0.0))] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":12}));
        run(
            &mut s,
            "solid.hole",
            json!({"position":[entry.x,entry.y,entry.z],"direction":[inward.x,inward.y,inward.z],"thread":"M6","depth":8,"thread_depth":3}),
        );
        assert_tapped_depth(&s.model.state(), entry, inward, 0.0, 3.0);
    }
}

#[test]
fn tapped_thread_depth_rejects_invalid_or_excessive_values_atomically() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    let before = s.doc.to_json();
    for depth in [json!(0), json!(-1), json!(true), json!(""), json!("NaN mm"), json!("1e999 mm"), json!("3 deg")] {
        let result = s.execute("solid.hole", &json!({"position":[10,10,10],"thread":"M6","depth":8,"thread_depth":depth}));
        assert!(result.is_err(), "invalid thread depth {depth}: {result:?}");
        assert_eq!(s.doc.to_json(), before);
        assert!(s.model.state().threads.is_empty());
    }
    assert!(s.execute("solid.hole", &json!({"position":[10,10,10],"diameter":5,"thread_depth":3})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

/// A thread deeper than its wall still builds, cosmetic or modelled: it threads the whole wall, as
/// a thread of the wall's own length does. A through hole may be given a thread longer than the
/// plate, and that is not a lasting warning (#34136). A hole across a slot has its wall at 0..10
/// and 15..25 mm from the entry, so a depth that ends in the slot runs past the wall it reaches
/// and the hole still says so (#30844).
#[test]
fn a_thread_deeper_than_its_wall_threads_the_whole_wall_with_a_warning() {
    let plate = |depth: f64, modeled: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":40,"height":5,"body_name":"Part"}));
        let made = run(&mut s, "solid.hole", json!({"position":[20,20,5],"thread":"M8","thread_depth":depth,"modeled":modeled}));
        (s, made)
    };
    let slotted = |depth: f64, modeled: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":30,"width":30,"height":40,"body_name":"Part"}));
        run(&mut s, "solid.box", json!({"corner":[-1,-1,25],"length":32,"width":21,"height":5,"operation":"cut","targets":["Part"]}));
        let made = run(
            &mut s,
            "solid.hole",
            json!({"position":[15,10,40],"direction":[0,0,-1],"thread":"M4","depth":25,"thread_depth":depth,"modeled":modeled}),
        );
        (s, made)
    };
    for modeled in [false, true] {
        for (build, past, wall, warning) in [
            (&plate as &dyn Fn(f64, bool) -> (Session, Value), 20.0, 5.0, None),
            (&slotted, 12.0, 10.0, Some("thread depth 12 mm is longer than the 10 mm wall; threaded along the whole wall")),
        ] {
            let (mut deep, made) = build(past, modeled);
            assert_eq!(made["warning"].as_str(), warning, "modeled {modeled}: {made}");
            let (mut fits, made) = build(wall, modeled);
            assert!(made["warning"].is_null(), "modeled {modeled}: {made}");
            if modeled {
                assert_eq!(deep.model.state().modelled_threads.values().flatten().count(), 1, "{warning:?}");
                let (a, b) = (volume(&mut deep, "Part"), volume(&mut fits, "Part"));
                assert!(a > 0.0 && (a - b).abs() < a * 1e-9, "{warning:?}: {a} vs {b}");
            } else {
                let spans = |s: &Session| s.model.state().threads.iter().map(|t| (t.start, t.end)).collect::<Vec<_>>();
                let (a, b) = (spans(&deep), spans(&fits));
                assert_eq!(a.len(), 1, "{warning:?}: {a:?}");
                assert!(a.iter().zip(&b).all(|(x, y)| (x.0 - y.0).abs() < 1e-9 && (x.1 - y.1).abs() < 1e-9), "{warning:?}: {a:?} vs {b:?}");
                assert_eq!(a.len(), b.len(), "{warning:?}");
            }
        }
    }
    // A depth equal to the 5 mm plate ends on the exit face: still a through hole, so a longer
    // thread is not a lasting warning. A 5 mm blind hole in a thicker block still is.
    for modeled in [false, true] {
        let mut through = Session::default();
        run(&mut through, "solid.box", json!({"corner":[0,0,0],"length":40,"width":40,"height":5,"body_name":"Part"}));
        let made = run(&mut through, "solid.hole", json!({"position":[20,20,5],"thread":"M8","depth":5,"thread_depth":12,"modeled":modeled}));
        assert!(made["warning"].is_null(), "exact through, modeled {modeled}: {made}");
        let mut blind = Session::default();
        run(&mut blind, "solid.box", json!({"corner":[0,0,0],"length":40,"width":40,"height":20,"body_name":"Part"}));
        let made = run(&mut blind, "solid.hole", json!({"position":[20,20,20],"thread":"M8","depth":5,"thread_depth":12,"modeled":modeled}));
        assert!(made["warning"].as_str().is_some_and(|w| w.contains("threaded along the whole wall")), "blind, modeled {modeled}: {made}");
    }
}

#[cfg(feature = "solidcore")]
/// Keep the original 48-station reproduction of the shell error even though new fine
/// threads now use more stations. The same cut polygons must rebuild as a closed solid.
#[test]
fn faceted_flange_thread_preserves_thin_crest_boundaries() {
    use crate::kernel;
    use cad_values::{Plane, Vec2, Vec3};

    let mut s = Session::default();
    let sample = crate::sample::samples().into_iter().find(|s| s.name == "Bolted Flange").unwrap();
    s.run_script(&(sample.script)()).unwrap();
    let state = s.model.state();
    let body = &state.body("Flange").unwrap().body;
    let face = Vec3::new(-19.034766861657907, -11.03075929038123, 19.574640342897094);
    let cylinder = kernel::cylinder_face_at(body, face).unwrap();
    let pitch = 1.5;
    let height = pitch * 3f64.sqrt() / 2.0;
    let root = 22.0 - 5.0 * height / 8.0;
    let outer = 22.0 + 0.05 * pitch;
    let half_width = (pitch / 4.0 + 2.0 * (outer - root) * (PI / 6.0).det_tan()) / 2.0;
    let section = [Vec2::new(root, -pitch / 8.0), Vec2::new(outer, -half_width), Vec2::new(outer, half_width), Vec2::new(root, pitch / 8.0)];
    let (start, end) = (cylinder.start - pitch, cylinder.end + pitch);
    let base = cylinder.axis_point + cylinder.axis * start;
    let plane = Plane { origin: base, x: cylinder.axis.cross(Vec3::new(1.0, 0.0, 0.0)).normalized().unwrap(), y: *cylinder.axis };
    let groove = cad_geom::helix_mesh::sweep_helix_mesh(&plane, &section, base, *cylinder.axis, pitch, (end - start) / pitch, 48).unwrap();
    let cut = kernel::faceted_boolean(body, &groove, kernel::BoolOp::Cut, pitch * 0.005).unwrap().unwrap();
    assert!(cut.validity().is_empty(), "{:?}", cut.validity());
    let before = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap().measure().volume;
    let after = cut.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap().measure().volume;
    assert!(before - after > 700.0 && before - after < 1800.0, "removed {}", before - after);
}

#[test]
fn modelled_full_length_m44_flange_thread() {
    let mut s = Session::default();
    let sample = crate::sample::samples().into_iter().find(|s| s.name == "Bolted Flange").unwrap();
    s.run_script(&(sample.script)()).unwrap();
    let before = volume(&mut s, "Flange");
    run(
        &mut s,
        "solid.thread",
        json!({
            "face": [-19.034766861657907, -11.03075929038123, 19.574640342897094],
            "designation": "M44x1.5", "modeled": true
        }),
    );
    let state = s.model.state();
    let body = &state.body("Flange").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    let removed = before - volume(&mut s, "Flange");
    assert!(removed > 700.0 && removed < 1800.0, "a full-length helical cut removes material: {removed}");
}

#[test]
fn modelled_full_length_fine_threads_on_large_shafts() {
    for (d, p, len) in [(44.0, 1.0, 5.0), (44.0, 1.5, 16.0), (100.0, 1.5, 6.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":d / 2.0,"height":len,"body_name":"Shaft"}));
        let before = volume(&mut s, "Shaft");
        run(&mut s, "solid.thread", json!({"face":[d / 2.0,0,len / 2.0],"designation":format!("M{d}x{p}"),"modeled":true}));
        let state = s.model.state();
        let body = &state.body("Shaft").unwrap().body;
        assert!(body.validity().is_empty(), "M{d}x{p}: {:?}", body.validity());
        let root = d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0;
        let want = per_turn(root, d / 2.0, |r| p / 4.0 + 2.0 * (r - root) * (PI / 6.0).det_tan()) * len / p;
        let got = before - volume(&mut s, "Shaft");
        assert!((got - want).abs() < want * 0.04, "M{d}x{p}: removed {got}, ISO profile {want}");
    }
}

/// Issue 2705: an M14 over the top 10 mm of a 14.6 mm boss on a plate. A modelled thread sets its
/// face to the thread's size first: the whole boss is turned down to M14's 14 mm (the plate's top
/// following it in), and its top 10 mm then take exactly 10/P turns of the basic groove (the top a
/// free end the groove runs out of, a square stop inside the face).
#[test]
fn an_m14_thread_turns_a_14_6_mm_boss_down_to_14_mm() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 4, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"radius": 7.3, "height": 15, "base": [0, 0, 4], "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.thread", json!({"face": [7.3, 0, 17], "designation": "M14", "length": 10, "modeled": true}));
    assert!(s.model.state().body("Part").unwrap().body.validity().is_empty());
    let want = 20.0 * 20.0 * 4.0 + PI * 49.0 * 15.0 - 10.0 / 2.0 * ext_turn(14.0, 2.0, 7.0);
    let got = exact_volume(&s, "Part");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
    assert!((over_crests(&s, "Part") - 14.0).abs() < 1e-6, "{}", over_crests(&s, "Part"));
}

/// A shaft thinner than the thread's minor diameter is refused, and so is a thread on a shaft
/// far thicker than it.
#[test]
fn a_shaft_far_off_the_threads_size_is_refused() {
    let refused = |s: &mut Session, body: &str, p: Value| {
        let before = volume(s, body);
        let e = s.execute("solid.thread", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!((volume(s, body) - before).abs() < 1e-9, "{p}: {e}");
        e
    };
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 2.4, "height": 10, "body_name": "Shaft"}));
    let e = refused(&mut s, "Shaft", json!({"face": [2.4, 0, 5], "designation": "M6", "modeled": true}));
    assert!(e.contains("does not fit a 4.80 mm shaft") || e.contains("too thin"), "{e}");

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "body_name": "Shaft"}));
    let e = refused(&mut s, "Shaft", json!({"face": [4, 0, 5], "designation": "M6"}));
    assert!(e.contains("an M6 thread does not fit a 8.00 mm shaft"), "{e}");

    let e = refused(&mut s, "Shaft", json!({"face": [4, 0, 5], "designation": "M6", "modeled": true}));
    assert!(e.contains("an M6 thread does not fit a 8.00 mm shaft"), "{e}");
}

#[test]
fn a_thread_without_a_coarse_pitch_suggests_explicit_pitches() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 14, "height": 10, "body_name": "Shaft"}));
    let saved = s.doc.to_json();
    for designation in ["M28", "m28", " M28 "] {
        let e = s.execute("solid.thread", &json!({"face": [14, 0, 5], "designation": designation})).unwrap_err().to_string();
        assert!(e.contains("has no coarse ISO pitch") && e.contains("M28x2") && e.contains("M28x1.5"), "{e}");
        assert_eq!(s.doc.to_json(), saved);
    }
    for designation in ["MNaN", "Minf", "M-28", "M0", "M1e9", "M1e999", "M28x", "M28xNaN"] {
        let e = s.execute("solid.thread", &json!({"face": [14, 0, 5], "designation": designation})).unwrap_err().to_string();
        // Each thread form names itself in its refusal: `unknown metric thread`.
        assert!(e.contains("unknown metric thread"), "{designation}: {e}");
        assert_eq!(s.doc.to_json(), saved);
    }
    run(&mut s, "solid.thread", json!({"face": [14, 0, 5], "designation": "M28x2"}));
}

/// Past the ISO metric coarse series, which runs to M68 (ISO 261 gives coarse pitches up to M68 x
/// 6), automatic sizing carries on into ISO 261's listed sizes, each at the coarsest pitch ISO 261
/// lists at its diameter, the face taking the one whose major diameter is nearest: a Ø100 shaft is
/// M100x6 (ISO 261 lists 6, 4, 3 and 2 mm at 100 mm), a Ø75 one M75x4 (at 75 mm ISO 261 lists 4,
/// 3, 2 and 1.5 mm, and no 6) and a Ø150 one M150x8 (8 mm is on 125 mm and every 10 mm from 130
/// mm). Each builds, as a size typed with its pitch does (M100x2, M150x4). A face past ISO 261's
/// largest size, M300, is refused: a Ø400 shaft lies above every size's major diameter, so no
/// size fits it; the design is left as it was.
#[test]
fn automatic_sizing_past_the_coarse_range_takes_iso_261s_listed_sizes() {
    for (d, designation, pitch) in [(100.0, "M100x6", 6.0), (75.0, "M75x4", 4.0), (150.0, "M150x8", 8.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": 10, "body_name": "Shaft"}));
        let th = run(&mut s, "solid.thread", json!({"face": [d / 2.0, 0, 5]}));
        assert_eq!(th["thread"]["designation"], designation, "Ø{d}: {th}");
        let (major, p) = (th["thread"]["major_diameter"].as_f64().unwrap(), th["thread"]["pitch"].as_f64().unwrap());
        assert!((major - d).abs() < 1e-9 && (p - pitch).abs() < 1e-9, "Ø{d}: {th}");
    }
    for (d, typed) in [(100.0, "M100x2"), (150.0, "M150x4")] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": 10, "body_name": "Shaft"}));
        let th = run(&mut s, "solid.thread", json!({"face": [d / 2.0, 0, 5], "designation": typed}));
        assert_eq!(th["thread"]["designation"], typed, "{th}");
    }
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 200, "height": 10, "body_name": "Shaft"}));
    let saved = s.doc.to_json();
    let e = s.execute("solid.thread", &json!({"face": [200, 0, 5]})).unwrap_err().to_string();
    assert!(e.contains("no ISO metric coarse (M) thread fits a 400.00 mm shaft"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
}

/// Both walls pass through one point, a Ø8 shaft's (Small) and a Ø100 one's (Large): the body each
/// face names decides its size, each sized on its own: Large is M100x6, ISO 261's coarsest pitch at
/// 100 mm past the coarse series' M68 (as in
/// `automatic_sizing_past_the_coarse_range_takes_iso_261s_listed_sizes`), and Small M8.
#[test]
fn qualified_automatic_sizing_past_the_coarse_range_sizes_each_body_by_its_own_diameter() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base":[46,0,0],"radius":4,"height":10,"body_name":"Small","operation":"new"}));
    run(&mut s, "solid.cylinder", json!({"radius":50,"height":10,"body_name":"Large","operation":"new"}));
    let saved = s.doc.to_json();
    for (faces, want) in [
        (json!([{"body":"Large","point":[50,0,5]}]), vec![("Large", "M100x6")]),
        (json!([{"body":"Small","point":[50,0,5]},{"body":"Large","point":[50,0,5]}]), vec![("Small", "M8"), ("Large", "M100x6")]),
    ] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        run(&mut s, "solid.thread", json!({"faces":faces}));
        let state = s.model.state();
        assert_eq!(state.threads.iter().map(|t| (t.body.as_str(), t.designation.as_str())).collect::<Vec<_>>(), want, "{faces}");
    }
}

#[test]
fn a_threaded_hole_without_a_coarse_pitch_suggests_explicit_pitches() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10}));
    let saved = s.doc.to_json();
    let e = s.execute("solid.hole", &json!({"position": [20, 20, 10], "thread": "M28"})).unwrap_err().to_string();
    assert!(e.contains("has no coarse ISO pitch") && e.contains("M28x2") && e.contains("M28x1.5"), "{e}");
    assert_eq!(s.doc.to_json(), saved);
}

#[test]
fn non_finite_thread_designations_are_refused_without_changing_the_design() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":10}));
    let saved = s.doc.to_json();
    for designation in ["Minfx1", "M8xinf", "MNaNx1", "M8xNaN", "M1e999x1"] {
        let result = s.execute("solid.thread", &json!({"face":[4,0,2],"designation":designation}));
        assert!(result.is_err(), "{designation}: {result:?}");
        assert_eq!(s.doc.to_json(), saved);
    }
}

/// ∫ 2π r · width(r) dr over [a, b]: the volume one turn of the groove takes out (a screw
/// motion of a section in an axial plane sweeps 2π∫r dA per turn).
fn per_turn(a: f64, b: f64, width: impl Fn(f64) -> f64) -> f64 {
    let n = 400;
    (0..n).map(|i| a + (b - a) * (i as f64 + 0.5) / n as f64).map(|r| 2.0 * PI * r * width(r) * (b - a) / n as f64).sum()
}

#[test]
fn modelled_external_threads_m3_to_m20() {
    let slope = (PI / 6.0).det_tan();
    for (d, p) in SIZES {
        let mut s = Session::default();
        let len = 4.0 * p;
        run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": len + 2.0, "body_name": "Shaft"}));
        let before = exact_volume(&s, "Shaft");
        let th = run(&mut s, "solid.thread", json!({"face": [d / 2.0, 0, 1], "length": len, "modeled": true}));
        assert!(th["thread"].is_null(), "a modelled thread is real geometry, not an annotation: {th}");
        assert_eq!(s.model.state().bodies.len(), 1, "{th}");
        // ISO 68-1: depth h = 5H/8, root flat f = P/4, width w(x) = f + k*x,
        // x = r - root, k = 2*tan(30°). Integrate 2π(root+x)*w(x) exactly.
        let h = 5.0 * p * 3f64.sqrt() / 16.0;
        let root = d / 2.0 - h;
        let (f, k) = (p / 4.0, 2.0 * slope);
        let turn = 2.0 * PI * (root * f * h + (root * k + f) * h * h / 2.0 + k * h.det_powi(3) / 3.0);
        let want = turn * len / p;
        // The start runs past the free end; the other end is inside the shaft, with
        // no runout. The free-end and terminal half-sections of the symmetric sweep
        // cancel exactly, so the removed volume is the ISO integral over the length.
        let got = before - exact_volume(&s, "Shaft");
        assert!((got - want).abs() <= 1e-9 * want, "M{d}: removed {got}, ISO profile {want}");
    }
}

#[test]
fn modelled_internal_threads_m3_to_m20() {
    let h = |p: f64| p * 3f64.sqrt() / 2.0;
    let slope = (PI / 6.0).det_tan();
    for (d, p) in SIZES {
        let mut s = Session::default();
        let len = 4.0 * p;
        let d1 = d - 2.0 * 5.0 * h(p) / 8.0;
        run(&mut s, "solid.box", json!({"corner": [-d, -d, 0], "length": 2.0 * d, "width": 2.0 * d, "height": len, "body_name": "Nut"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": d1 / 2.0, "height": len + 2.0, "body_name": "Bore"}));
        run(&mut s, "solid.combine", json!({"target": "Nut", "tools": ["Bore"], "operation": "cut"}));
        let before = volume(&mut s, "Nut");
        let th = run(&mut s, "solid.thread", json!({"face": [d1 / 2.0, 0, len / 2.0], "designation": format!("M{d}"), "modeled": true}));
        assert!(th["thread"].is_null(), "{th}");
        // Bolt-shaped space: P/8 flat at the major diameter, widening towards the bore.
        let want = per_turn(d1 / 2.0, d / 2.0, |r| p / 8.0 + 2.0 * (d / 2.0 - r) * slope) * len / p;
        let got = before - volume(&mut s, "Nut");
        assert!((got - want).abs() < want * 0.03, "M{d}: removed {got}, ISO profile {want}");
    }
}

/// Issue 995: an M5 modelled thread in a 5 mm hole cut nothing (the groove lay in the hole, from
/// the minor diameter out to the 5 mm major one) and only left the wall faceted. A modelled thread
/// sets its face to the thread's size first: the hole is narrowed to M5's minor diameter, D1 = 5 -
/// 1.082532 x 0.8 mm (#11609), and the thread cut into it, with no warning; a cosmetic one is still
/// only a note. A shaft more than a pitch thinner than the thread's major is refused, saying what
/// to make it: a 17.2 mm shaft is 2.8 mm under M20's 20 mm (its pitch is 2.5 mm), and the ISO metric
/// coarse size whose major diameter is nearest it is M18.
#[test]
fn a_modelled_thread_that_would_cut_nothing_narrows_the_hole_instead() {
    let mut s = hex_nut(5.0);
    run(&mut s, "solid.thread", json!({"face": [2.5, 0, 2], "designation": "M5"}));
    let before = volume(&mut s, "Nut");
    let made = run(&mut s, "solid.thread", json!({"face": [2.5, 0, 2], "designation": "M5", "modeled": true}));
    assert!(s.model.result(made["feature"].as_u64().unwrap()).and_then(|r| r.warning.clone()).is_none(), "{made}");
    assert!(made["warning"].is_null(), "{made}");
    assert!(volume(&mut s, "Nut") > before + 1.0);
    assert!((across_crests(&s, "Nut") - (5.0 - 1.082532 * 0.8)).abs() < 1e-6, "{}", across_crests(&s, "Nut"));

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 8.6, "height": 10, "body_name": "Shaft"}));
    let e = s.execute("solid.thread", &json!({"face": [8.6, 0, 5], "designation": "M20", "modeled": true})).err().map(|e| e.to_string());
    let e = e.unwrap_or_default();
    assert!(e.contains("this 17.2 mm shaft") && e.contains("make the shaft 20 mm for M20") && e.contains("thread this shaft M18"), "{e}");
}

/// Issue 2688: an M8 modelled thread in a 6 mm hole (narrower than its 6.65 mm minor diameter)
/// was refused as "the face is too far from the thread's diameter", later as too narrow. A
/// modelled thread sets its face to the thread's size first: the hole is opened out to M8's minor
/// diameter, D1 = 8 - 1.082532 x 1.25 mm, and a 9 mm shaft, within a pitch of M8's 8 mm, is turned
/// down to it; each is cut there, with no warning.
#[test]
fn a_hole_too_narrow_or_a_shaft_too_thick_takes_the_threads_size() {
    let mut s = hex_nut(6.0);
    let made = run(&mut s, "solid.thread", json!({"face": [3.0, 0, 2], "designation": "M8", "modeled": true}));
    assert!(made["warning"].is_null(), "{made}");
    assert!(s.model.state().body("Nut").unwrap().body.validity().is_empty());
    assert!((across_crests(&s, "Nut") - (8.0 - 1.082532 * 1.25)).abs() < 1e-6, "{}", across_crests(&s, "Nut"));

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4.5, "height": 10, "body_name": "Shaft"}));
    let made = run(&mut s, "solid.thread", json!({"face": [4.5, 0, 5], "designation": "M8", "modeled": true}));
    assert!(made["warning"].is_null(), "{made}");
    assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty());
    assert!((over_crests(&s, "Shaft") - 8.0).abs() < 1e-6, "{}", over_crests(&s, "Shaft"));
}

/// #17146: an 80 x 50 x 8 plate with a Ø24 boss 14 high on it and a Ø12 bore down through both,
/// and a Ø3 hole drilled in from the plate's side along y at x = 40, z = 4, which runs into the
/// bore (y 19 … 31), so the hole's wall is open there. A modelled M3 thread in the hole's near
/// part was refused: "this 3 mm hole is too wide for a modelled M3 thread ... its wall is open
/// along the thread". It builds with no warning: the hole is set to M3's minor diameter,
/// D1 = 3 − 1.082532 · 0.5, and the thread cut into that, back out to at most the 3 mm it was. So
/// the part gains less than the ring between the two diameters over the 19 mm to the bore.
#[test]
fn a_modelled_thread_in_a_hole_that_runs_into_a_bore_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 80, "width": 50, "height": 8, "body_name": "Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius": 12, "height": 14, "base": [40, 25, 8], "operation": "join", "targets": ["Plate"]}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 22, "base": [40, 25, 0], "operation": "cut", "targets": ["Plate"]}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 1.5, "height": 50, "base": [40, 0, 4], "axis": [0, 1, 0], "operation": "cut", "targets": ["Plate"]}),
    );
    let before = exact_volume(&s, "Plate");
    let made = run(&mut s, "solid.thread", json!({"face": [38.5, 5, 4], "designation": "M3", "modeled": true}));
    assert!(made["warning"].is_null(), "{made}");
    assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty());
    let d1 = 3.0 - 1.082532 * 0.5;
    let gained = exact_volume(&s, "Plate") - before;
    let ring = PI / 4.0 * (9.0 - d1 * d1) * 19.0;
    assert!(gained > 0.0 && gained < ring, "{gained} of at most {ring}");
}

/// #15925: a modelled thread on a Ø44 x 30 shaft was refused, "this 44 mm shaft is too thick for
/// a modelled M42 thread; make the shaft 42 mm for M42". A modelled thread sets its face to the
/// thread's size first, so each builds with no warning: M42 turns the shaft down to 42 mm over
/// its crests, M44x3 and M44x2 (ISO 261 sizes at 44 mm) keep it at 44, and with no size given
/// the coarse size whose major diameter is nearest 44 is taken, M45 (M42 is 2 mm off, M45 1 mm).
#[test]
fn a_modelled_thread_on_a_44_mm_shaft_builds_at_its_size() {
    for (designation, crests) in [(Some("M42"), 42.0), (Some("M44x3"), 44.0), (Some("M44x2"), 44.0), (None, 45.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 22, "height": 30, "body_name": "Shaft"}));
        let mut ask = json!({"face": [22, 0, 15], "modeled": true});
        if let Some(designation) = designation {
            ask["designation"] = json!(designation);
        }
        let made = run(&mut s, "solid.thread", ask);
        assert!(made["warning"].is_null(), "{designation:?}: {made}");
        assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty(), "{designation:?}");
        assert!((over_crests(&s, "Shaft") - crests).abs() < 1e-6, "{designation:?}: {}", over_crests(&s, "Shaft"));
    }
}

/// A hole of any size the thread fits is set to the thread's minor diameter first, D1 = d -
/// 1.082532 P (M5: 4.134 mm; M5x0.5: 4.459 mm), whether it was drilled wider or narrower, and cut
/// there with no warning: there is no limit on the wall left to cut into any more.
#[test]
fn every_hole_is_set_to_the_threads_minor_diameter_for_coarse_and_fine_pitch() {
    for (m, p, hole) in [
        ("M5", 0.8, 4.5),
        ("M5", 0.8, 4.75),
        ("M5", 0.8, 4.8),
        ("M5x0.5", 0.5, 4.5),
        ("M5x0.5", 0.5, 4.85),
        ("M5x0.5", 0.5, 4.9),
        ("M5x0.5", 0.5, 5.0),
    ] {
        let mut s = hex_nut(hole);
        let made = run(&mut s, "solid.thread", json!({"face": [hole / 2.0, 0, 2], "designation": m, "modeled": true}));
        assert!(made["warning"].is_null(), "{m} in {hole} mm: {made}");
        assert!(s.model.state().body("Nut").unwrap().body.validity().is_empty(), "{m} in {hole} mm");
        let d1 = 5.0 - 1.082532 * p;
        assert!((across_crests(&s, "Nut") - d1).abs() < 1e-6, "{m} in {hole} mm: {} across the crests, not {d1}", across_crests(&s, "Nut"));
    }
}

/// A 4 mm hex nut (inscribed radius 5) with a plain hole of this diameter through it.
fn hex_nut(hole: f64) -> Session {
    let mut s = Session::default();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.polygon.inscribed", json!({"center": [0, 0], "radius": 5, "sides": 6})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 4, "body_name": "Nut"})),
        ("solid.hole", json!({"position": [0, 0, 4], "diameter": hole})),
    ] {
        run(&mut s, id, p);
    }
    s
}

/// Issue 602: rounding the edges of a hex boss on a threaded shaft froze the app. The thread's
/// thousands of facets were healed pair by pair, once per feature after it, and the fillet's
/// preview then compared each of them with the whole old body. With SMLib the thread is exact (a
/// few dozen faces). The 4 mm thread starts at the shaft's free bottom end: the hex's corners
/// (2.31 mm out, past the M5 root at 2.07 mm) stand in the groove's way at the top end.
#[test]
fn fillet_beside_a_modelled_thread_finishes() {
    let mut s = Session::default();
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.circle.center", json!({"center": [0, 0], "diameter": 5})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10, "body_name": "Screw"})),
        ("sketch.create", json!({"plane": {"face": [0, 0, 10]}})),
        ("sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": 2, "sides": 6})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 3, "profiles": [{"point": [0, 0]}], "operation": "join", "targets": ["Screw"]})),
        ("solid.thread", json!({"face": [2.5, 0, 5], "designation": "M5", "length": 4, "modeled": true})),
    ] {
        run(&mut s, id, p);
    }
    let volume_before = volume(&mut s, "Screw");
    let top: Vec<Value> = (0..6)
        .map(|i| {
            let a = (30.0 + 60.0 * i as f64).to_radians();
            json!([2.0 * a.det_cos(), 2.0 * a.det_sin(), 13])
        })
        .collect();
    let started = std::time::Instant::now();
    run(&mut s, "solid.fillet", json!({"edges": top, "radius": 0.3}));
    assert!(started.elapsed().as_secs() < 30, "the fillet took {:?}", started.elapsed());
    let volume_after = volume(&mut s, "Screw");
    assert!(volume_after < volume_before && volume_after > volume_before * 0.99, "{volume_before} -> {volume_after}");
}

/// The block of #12993: 30 mm, with a 10.2 mm hole through it from its top at z = 30 and,
/// when `threaded`, an M12 modelled thread on the hole's wall (which sets the wall to M12's
/// internal minor diameter D1 = 12 - 1.082532 P, P = 1.75, first).
fn holed_block(threaded: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 30, "width": 30, "height": 30, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 30], "diameter": 10.2, "depth": 40}));
    if threaded {
        run(&mut s, "solid.thread", json!({"face": [5.1, 0, 15], "designation": "M12", "modeled": true}));
    }
    s
}

/// `s`'s block cut by the cone at 45° to the z axis through the circle of radius `foot` on its
/// top face (z = 30), its apex `foot` below it on the axis: a countersink. The cone's base is 1 mm
/// above the top, in the air.
fn countersunk(s: Session, foot: f64) -> Session {
    countersunk_at(s, [0.0, 0.0, 30.0], 1.0, foot, 1.0)
}

/// `s`'s block cut by the cone at 45° to the axis along z through `centre`, whose foot on the
/// rim's face (the plane z = `centre`'s z, facing `up` = 1 or -1) is the circle of radius `foot`
/// and whose apex is `foot` into the block on the axis. The cone's base is `above` past the face,
/// in the air.
fn countersunk_at(mut s: Session, [x, y, z]: [f64; 3], up: f64, foot: f64, above: f64) -> Session {
    let base = foot + above;
    run(
        &mut s,
        "solid.cone",
        json!({"base": [x, y, z + up * above], "radius": base, "height": -up * base, "operation": "cut", "targets": ["Block"]}),
    );
    s
}

/// The chamfer of `s`'s block at the edge through `rim`, `d`, is refused, and the block is left
/// as it was. A threaded rim's chamfer is the cone's cut alone, chosen from the rim's geometry
/// before the blend runs, so its refusal is the cone's (larger than the faces allow: it runs off
/// the flat face into the material), not the blend's (the face narrows to a point beside the
/// groove). The refusal's text is returned.
fn chamfer_refused(s: &mut Session, rim: [f64; 3], d: f64, what: &str) -> String {
    let before = exact_volume(s, "Block");
    let r = s.execute("solid.chamfer", &json!({"edges": [rim], "distance": d}));
    let e = r.err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{what}: built"));
    assert!(e.contains("the blend runs off a face into the material") && !e.contains("narrows to a point"), "{what}: {e}");
    assert_eq!(exact_volume(s, "Block"), before, "{what}");
    e
}

/// `chamfered` and `oracle` have the same faces: as many of each kind but the cones, and as much
/// area. The oracle's cone (solid.cone's, turned from its seam) can be cut in two where the
/// groove crosses that seam, the chamfer's not: as many cone faces at most, and the same area.
fn same_faces(chamfered: &solidcraft_kernel::Body, oracle: &solidcraft_kernel::Body, what: &str) {
    let kinds = |b: &solidcraft_kernel::Body| {
        let (mut cones, mut others) = (0, 0);
        for f in 0..b.face_count() {
            match solidcraft_kernel::face_surface(b, f) {
                Some(solidcraft_kernel::FaceSurface::Cone { .. }) => cones += 1,
                _ => others += 1,
            }
        }
        (cones, others)
    };
    let ((c, o), (oc, oo)) = (kinds(chamfered), kinds(oracle));
    assert!(o == oo && c >= 1 && c <= oc, "{what}: {c} cones and {o} other faces, the oracle {oc} and {oo}");
    let (a, oa) = (solidcraft_kernel::measure(chamfered).unwrap().area, solidcraft_kernel::measure(oracle).unwrap().area);
    assert!((a - oa).abs() < 1e-6 * oa, "{what}: area {a}, the oracle's {oa}");
}

/// The faces of `b` that lie wholly inside the countersink of [`countersunk`] (every point of
/// their mesh more than `gap` above the cone, below the top face): a piece of thread the cut
/// left standing in its own hollow.
fn faces_inside_the_countersink(s: &Session, b: &str, foot: f64, gap: f64) -> Vec<u32> {
    let st = s.model.state();
    let mesh = st.body(b).unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap();
    let above = |p: &Vec3| p.z - (30.0 - foot + p.x.det_hypot(p.y));
    let mut faces: std::collections::BTreeMap<u32, bool> = std::collections::BTreeMap::new();
    for (t, &f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let inside = t.iter().all(|&i| {
            let p = mesh.positions[i as usize];
            above(&p) > gap && p.z < 30.0 - gap
        });
        *faces.entry(f).or_insert(true) &= inside;
    }
    faces.into_iter().filter_map(|(f, inside)| inside.then_some(f)).collect()
}

/// #12993: a chamfer on a tapped hole's rim after its modelled thread builds the clean entry a
/// machinist cuts: the countersink of the bore before it was threaded, which trims the thread's
/// first teeth. The chamfer's distance is measured, as on any rim, from the edge picked: the
/// crest's circle, the bore as the thread left it (M12's minor diameter D1 = 10.106 mm, r =
/// 5.053), so its foot on the top face is the circle of radius r + d, and on the wall the circle
/// d below the top. The same threaded block cut by that cone (solid.cone, 45°, apex r + d below
/// the top on the axis) is the oracle: the chamfer's volume, faces ([`same_faces`]) and validity are its, the
/// cut takes off no more than the ring the chamfer takes off the plain bore, π d² (r + d / 3)
/// (Pappus), and no face of the result lies inside the cone: no tooth is left standing in the
/// countersink. At d = 0.5 the foot (5.553) is inside the thread's root (6), so the groove still
/// reaches the top face past it; at 1 and 1.5 it is outside, and every tooth is trimmed.
#[test]
fn a_chamfer_on_a_threaded_holes_rim_is_the_countersink_of_the_bore_before_the_thread() {
    let r = (12.0 - 1.082532 * 1.75) / 2.0;
    let threaded = holed_block(true);
    let crest = cylinder_radii(&threaded, "Block").into_iter().fold(f64::INFINITY, f64::min);
    assert!((crest - r).abs() < 1e-6, "the crest's radius {crest}, not D1 / 2 = {r}");
    let plain = exact_volume(&threaded, "Block");
    for d in [0.5, 1.0, 1.5] {
        let mut s = holed_block(true);
        run(&mut s, "solid.chamfer", json!({"edges": [[0, 5.1, 30]], "distance": d}));
        let oracle = countersunk(holed_block(true), r + d);
        let (got, want) = (exact_volume(&s, "Block"), exact_volume(&oracle, "Block"));
        // what the chamfer takes off is what the countersink takes off, to 1e-5 of it
        assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "d {d}: the chamfer leaves {got}, the countersink {want}");
        let ring = PI * d * d * (r + d / 3.0);
        // the groove's air already fills part of the ring, so the cut takes less, but some
        assert!(plain - got > 0.0 && plain - got <= ring * (1.0 + 1e-6), "d {d}: took off {}, the ring {ring}", plain - got);
        let (st, ost) = (s.model.state(), oracle.model.state());
        let (body, cut) = (&st.body("Block").unwrap().body, &ost.body("Block").unwrap().body);
        same_faces(body, cut, &format!("d {d}"));
        assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "d {d}: the chamfered block fails the check");
        assert_eq!(faces_inside_the_countersink(&s, "Block", r + d, 1e-3), Vec::<u32>::new(), "d {d}");
    }
}

/// A modelled taper pipe thread's crests are a 1:16 cone (3.58° included), which `inspect.holes`
/// reported as a countersink of the hole. It is the thread: the hole reads as its cosmetic twin
/// does, with no countersink and no stages, through and blind. A real countersink is still listed.
#[test]
fn a_modelled_taper_threads_crests_are_no_countersink() {
    let holes = |modeled: bool, countersunk: bool, depth: Option<f64>| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20}));
        let mut hole = json!({"position": [20, 20, 20], "thread": "1/4-18 NPT", "modeled": modeled});
        if let Some(depth) = depth {
            hole["depth"] = json!(depth);
        }
        if countersunk {
            hole["type"] = json!("countersink");
            hole["cs_diameter"] = json!(16);
            hole["cs_angle"] = json!(90);
        }
        run(&mut s, "solid.hole", hole);
        run(&mut s, "inspect.holes", json!({}))["holes"].clone()
    };
    for depth in [None, Some(15.0)] {
        for modeled in [false, true] {
            let got = holes(modeled, false, depth);
            assert_eq!(got.as_array().map(Vec::len), Some(1), "{got}");
            assert!(got[0]["countersink"].is_null(), "modeled {modeled}, depth {depth:?}: {got}");
            assert!(got[0]["stages"].as_array().is_none_or(Vec::is_empty), "modeled {modeled}, depth {depth:?}: {got}");
            let want = depth.unwrap_or(20.0);
            assert!((got[0]["depth"].as_f64().unwrap() - want).abs() < 1e-3, "modeled {modeled}: {got}");
        }
        let got = holes(false, true, depth);
        assert_eq!(got[0]["countersink"]["angle_deg"].as_f64(), Some(90.0), "depth {depth:?}: {got}");
    }
}

/// #12993 on a shaft: a chamfer on the top rim of an M12 boss after its modelled thread is the
/// shaft's chamfer before it was threaded, the boss kept within the cone at 45° to the axis
/// through the circle d in from the crest's circle (the shaft as the thread left it) on its top
/// face, its apex above the top on the axis (solid.cone, intersect). Before, the blend refused it
/// as too large for the strips of top face the groove leaves beside the crest (0.95 mm at most).
#[test]
fn a_chamfer_on_a_threaded_bosss_rim_is_the_shafts_chamfer_before_the_thread() {
    let boss = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 20, "body_name": "Boss"}));
        run(&mut s, "solid.thread", json!({"face": [6, 0, 10], "designation": "M12", "modeled": true}));
        s
    };
    let threaded = boss();
    let r = cylinder_radii(&threaded, "Boss").into_iter().fold(0.0, f64::max);
    let plain = exact_volume(&threaded, "Boss");
    for d in [0.5, 1.0] {
        let mut s = boss();
        run(&mut s, "solid.chamfer", json!({"edges": [[0, 6, 20]], "distance": d}));
        // the cone's radius is r - d at the top (z = 20), r at z = 20 - d: r + 20 - d - z
        let mut oracle = boss();
        let (base, height) = (r + 21.0 - d, r + 21.0 - d);
        run(&mut oracle, "solid.cone", json!({"base": [0, 0, -1], "radius": base, "height": height, "operation": "intersect", "targets": ["Boss"]}));
        let (got, want) = (exact_volume(&s, "Boss"), exact_volume(&oracle, "Boss"));
        assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "d {d}: the chamfer leaves {got}, the cone {want}");
        let ring = PI * d * d * (r - d / 3.0);
        assert!(plain - got > 0.0 && plain - got <= ring * (1.0 + 1e-6), "d {d}: took off {}, the ring {ring}", plain - got);
        let (st, ost) = (s.model.state(), oracle.model.state());
        let (body, cut) = (&st.body("Boss").unwrap().body, &ost.body("Boss").unwrap().body);
        same_faces(body, cut, &format!("boss d {d}"));
        assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "d {d}: the chamfered boss fails the check");
    }
}

/// The chamfer of a plain hole's rim (#12993's block without its thread) is built as before, by
/// the blend: the ring π d² (r + d / 3) off the block with its 10.2 mm hole; and a chamfer before
/// the thread still builds, the thread then cut through it.
#[test]
fn a_chamfer_on_a_plain_holes_rim_or_before_the_thread_is_built_as_before() {
    let (r, d) = (5.1, 1.0);
    let mut s = holed_block(false);
    run(&mut s, "solid.chamfer", json!({"edges": [[0, r, 30]], "distance": d}));
    let want = 27000.0 - PI * r * r * 30.0 - PI * d * d * (r + d / 3.0);
    let got = exact_volume(&s, "Block");
    assert!((got - want).abs() < 1e-9 * want, "{got} vs {want}");
    run(&mut s, "solid.thread", json!({"face": [r, 0, 15], "designation": "M12", "modeled": true}));
    let threaded = exact_volume(&s, "Block");
    assert!(threaded < got, "the thread after the chamfer: {threaded} vs {got}");
}

/// #12993 off the origin: the chamfer of the top rim of an M12 tapped through hole at (4, -3)
/// is the countersink about the hole's own axis, the cone at 45° whose foot on the top face is
/// the circle of radius r + d about (4, -3): the plan's centre and its radial direction are the
/// rim's, not the origin's.
#[test]
fn a_chamfer_on_a_threaded_holes_rim_off_the_origin_is_its_own_countersink() {
    let r = (12.0 - 1.082532 * 1.75) / 2.0;
    let block = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 30, "width": 30, "height": 30, "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [4, -3, 30], "diameter": 10.2, "depth": 40}));
        run(&mut s, "solid.thread", json!({"face": [9.1, -3, 15], "designation": "M12", "modeled": true}));
        s
    };
    let plain = exact_volume(&block(), "Block");
    let d = 1.0;
    let mut s = block();
    run(&mut s, "solid.chamfer", json!({"edges": [[4, 2.1, 30]], "distance": d}));
    let oracle = countersunk_at(block(), [4.0, -3.0, 30.0], 1.0, r + d, 1.0);
    let (got, want) = (exact_volume(&s, "Block"), exact_volume(&oracle, "Block"));
    assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "the chamfer leaves {got}, the countersink {want}");
    let (st, ost) = (s.model.state(), oracle.model.state());
    let (body, cut) = (&st.body("Block").unwrap().body, &ost.body("Block").unwrap().body);
    same_faces(body, cut, "rim off the origin");
    assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "the chamfered block fails the check");
}

/// An M10 bolt 30 long threaded over its whole length, `extra` its Thread's own options: the
/// thread starts from its top (z = 30).
fn m10_bolt(extra: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Bolt"}));
    let mut ask = json!({"face": [5, 0, 15], "from": [5, 0, 30], "designation": "M10", "modeled": true});
    ask.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    run(&mut s, "solid.thread", ask);
    s
}

/// A 30 mm block with an 8.5 mm hole through it from its top (z = 30), tapped M10 over its whole
/// length from the top (the wall set to M10's minor diameter D1 = 10 - 1.082532 x 1.5 first),
/// `extra` its Thread's own options.
fn m10_tapped_block(extra: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 30, "width": 30, "height": 30, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 30], "diameter": 8.5, "depth": 40}));
    let mut ask = json!({"face": [4.25, 0, 15], "from": [4.25, 0, 30], "designation": "M10", "modeled": true});
    ask.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    run(&mut s, "solid.thread", ask);
    s
}

/// The standard lead-in chamfer of an M10 bolt, 1 x 45° on its top end, two ways: the Thread's
/// own chamfered start (`tip: start`, 1 mm deep at 45°), and a Chamfer of the top rim, 1 mm,
/// after the Thread. Both are one construction, the cut by the chamfer's cone that trims the
/// thread's last teeth (#12993's), so both leave the same valid solid as the threaded bolt kept
/// within the cone at 45° through the circle 1 mm in from the crest on the top face
/// (solid.cone, intersect: radius 4 at the top, 5 at z = 29), with the same faces.
#[test]
fn an_m10_bolts_end_chamfer_trims_its_thread_by_one_construction() {
    let plain = exact_volume(&m10_bolt(json!({})), "Bolt");
    let r = cylinder_radii(&m10_bolt(json!({})), "Bolt").into_iter().fold(0.0, f64::max);
    assert!((r - 5.0).abs() < 1e-6, "the crest's radius {r}");
    let d = 1.0;
    let own = m10_bolt(json!({"tip": "start", "chamfer_depth": d, "chamfer_angle": "45 deg"}));
    let mut after = m10_bolt(json!({}));
    // picked on the crest's arc of the top rim (at y = 0, where the groove does not reach the top)
    run(&mut after, "solid.chamfer", json!({"edges": [[5, 0, 30]], "distance": d}));
    let mut oracle = m10_bolt(json!({}));
    let reach = r + 31.0 - d;
    run(&mut oracle, "solid.cone", json!({"base": [0, 0, -1], "radius": reach, "height": reach, "operation": "intersect", "targets": ["Bolt"]}));
    let want = exact_volume(&oracle, "Bolt");
    let ring = PI * d * d * (r - d / 3.0);
    for (what, s) in [("the Thread's chamfered start", &own), ("a Chamfer after the Thread", &after)] {
        let got = exact_volume(s, "Bolt");
        assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "{what}: leaves {got}, the cone {want}");
        assert!(plain - got > 0.0 && plain - got <= ring * (1.0 + 1e-6), "{what}: took off {}, the ring {ring}", plain - got);
        let (st, ost) = (s.model.state(), oracle.model.state());
        let (body, cut) = (&st.body("Bolt").unwrap().body, &ost.body("Bolt").unwrap().body);
        same_faces(body, cut, what);
        assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "{what}: the bolt fails the check");
    }
}

/// The same for an M10 tapped through hole: the Thread's own chamfered start (`tip: start`,
/// 1 mm deep at 45°, measured from the minor diameter) and a Chamfer of the top rim, 1 mm, after
/// the Thread, are the one cut by the countersink's cone (#12993's): the block cut by the cone at
/// 45° whose foot on the top face is the circle 1 mm out from the crest (D1 / 2 = 4.188), with
/// the same faces.
#[test]
fn an_m10_tapped_holes_entry_chamfer_trims_its_thread_by_one_construction() {
    let r = (10.0 - 1.082532 * 1.5) / 2.0;
    let plain = exact_volume(&m10_tapped_block(json!({})), "Block");
    let crest = cylinder_radii(&m10_tapped_block(json!({})), "Block").into_iter().fold(f64::INFINITY, f64::min);
    assert!((crest - r).abs() < 1e-6, "the crest's radius {crest}, not D1 / 2 = {r}");
    let d = 1.0;
    let own = m10_tapped_block(json!({"tip": "start", "chamfer_depth": d, "chamfer_angle": "45 deg"}));
    let mut after = m10_tapped_block(json!({}));
    // picked on the crest's arc of the top rim (at y = 0, where the groove does not reach the top)
    run(&mut after, "solid.chamfer", json!({"edges": [[r, 0, 30]], "distance": d}));
    let oracle = countersunk(m10_tapped_block(json!({})), r + d);
    let want = exact_volume(&oracle, "Block");
    let ring = PI * d * d * (r + d / 3.0);
    for (what, s) in [("the Thread's chamfered start", &own), ("a Chamfer after the Thread", &after)] {
        let got = exact_volume(s, "Block");
        assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "{what}: leaves {got}, the countersink {want}");
        assert!(plain - got > 0.0 && plain - got <= ring * (1.0 + 1e-6), "{what}: took off {}, the ring {ring}", plain - got);
        let (st, ost) = (s.model.state(), oracle.model.state());
        let (body, cut) = (&st.body("Block").unwrap().body, &ost.body("Block").unwrap().body);
        same_faces(body, cut, what);
        assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "{what}: the block fails the check");
        assert_eq!(faces_inside_the_countersink(s, "Block", r + d, 1e-3), Vec::<u32>::new(), "{what}");
    }
}

/// An M30 tapped pocket 5 mm deep in a 40 mm lid (#25509's), chamfered 3 mm on its rim after
/// the Thread: the countersink reaches 3.375 mm down (its margin, d / 8, past the chamfer's foot
/// on the wall), past where the thread's groove stops square short of the pocket's floor, so the
/// part's material within it is bounded by the groove's square end (a plane through the axis)
/// as well as by the rim's faces. That end is the thread's own, so the chamfer is the cut by its
/// cone, as a frustum at 45° through the circle 3 mm out from the crest on the top face (D1 / 2
/// = 13.106) cuts it, its small end 0.5 inside the crest at 3.5 deep, clear of the floor at 5.
/// Before, the groove's end was taken for material the chamfer runs into, and it was refused
/// (the largest that fits 2.172 mm).
#[test]
fn a_chamfer_after_a_thread_past_its_grooves_square_end_is_the_countersink() {
    let lid = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Lid"}));
        run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 30, "depth": 5}));
        run(&mut s, "solid.thread", json!({"face": [15, 0, 17.5], "from": [15, 0, 20], "designation": "M30", "modeled": true}));
        s
    };
    let r = (30.0 - 1.082532 * 3.5) / 2.0;
    let crest = cylinder_radii(&lid(), "Lid").into_iter().fold(f64::INFINITY, f64::min);
    assert!((crest - r).abs() < 1e-6, "the crest's radius {crest}, not D1 / 2 = {r}");
    let plain = exact_volume(&lid(), "Lid");
    let d = 3.0;
    let mut s = lid();
    run(&mut s, "solid.chamfer", json!({"edges": [[r, 0, 20]], "distance": d}));
    let mut oracle = lid();
    let base = r + d + 1.0;
    run(
        &mut oracle,
        "solid.cone",
        json!({"base": [0, 0, 21], "radius": base, "top_radius": r - 0.5, "height": -(d + 1.5), "operation": "cut", "targets": ["Lid"]}),
    );
    let (got, want) = (exact_volume(&s, "Lid"), exact_volume(&oracle, "Lid"));
    assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "the chamfer leaves {got}, the countersink {want}");
    let ring = PI * d * d * (r + d / 3.0);
    assert!(plain - got > 0.0 && plain - got <= ring * (1.0 + 1e-6), "took off {}, the ring {ring}", plain - got);
    assert!(solidcraft_kernel::failing_check(&s.model.state().body("Lid").unwrap().body).unwrap().passed());
}

/// A chamfer on #12993's tapped hole too large for the top face, 10 mm (its foot r + 10 = 15.05
/// is past the block's sides at 15), is refused, and the block left as it was: the cone would
/// cut through the sides, so the material within it is not bounded by the rim's faces alone,
/// and the cut is not taken for the chamfer.
#[test]
fn a_threaded_rims_chamfer_that_runs_off_the_top_face_is_refused() {
    let _ = chamfer_refused(&mut holed_block(true), [0.0, 5.1, 30.0], 10.0, "tapped hole");
}

/// An M12 tapped hole at the bottom of a 12.4 mm counterbore 5 deep in #12993's block: the
/// chamfer of the rim on the counterbore's floor (z = 25) builds the countersink where the cut,
/// with its margin above the floor (d / 8), stays clear of the counterbore's wall (radius 6.2):
/// at d = 1 it reaches 5.053 + 1.125 = 6.178, and the result is the cone's cut. At d = 1.1 it
/// would reach 6.29 and notch the wall, so the chamfer is refused and the block left whole.
#[test]
fn a_threaded_rims_chamfer_below_a_counterbore_does_not_notch_its_wall() {
    let r = (12.0 - 1.082532 * 1.75) / 2.0;
    let block = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-15, -15, 0], "length": 30, "width": 30, "height": 30, "body_name": "Block"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [0, 0, 30], "diameter": 10.2, "depth": 40, "type": "counterbore", "cb_diameter": 12.4, "cb_depth": 5}),
        );
        run(&mut s, "solid.thread", json!({"face": [5.1, 0, 12.5], "designation": "M12", "modeled": true}));
        s
    };
    let plain = exact_volume(&block(), "Block");
    let d = 1.0;
    let mut s = block();
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 5.1, 25]], "distance": d}));
    // the oracle's base 0.1 above the floor, radius 6.153 < 6.2: in the counterbore's air
    let oracle = countersunk_at(block(), [0.0, 0.0, 25.0], 1.0, r + d, 0.1);
    let (got, want) = (exact_volume(&s, "Block"), exact_volume(&oracle, "Block"));
    assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "the chamfer leaves {got}, the countersink {want}");
    assert!(solidcraft_kernel::failing_check(&s.model.state().body("Block").unwrap().body).unwrap().passed());
    // the largest that fits is where the margin's reach r + 1.125 d meets the wall at 6.2:
    // (6.2 - 5.0528) / 1.125 = 1.0197
    let e = chamfer_refused(&mut block(), [0.0, 5.1, 25.0], 1.1, "d 1.1 below the counterbore");
    assert!(e.contains("the largest distance that fits is 1.019 mm"), "{e}");
}

/// #12993's first order on its tapped hole: the 1 mm chamfer of the drawn 10.2 mm hole's rim,
/// made before the modelled M12 thread, trims the thread's first teeth instead of leaving closed
/// loops of thread in the chamfer. The chamfer is the cone at 45° whose foot on the top face is
/// the circle r + d = 5.1 + 1 = 6.1 (its apex 6.1 below the top, at z = 23.9), and the Thread
/// leaves that cone where it is: it sets the wall to M12's minor diameter D1 = 10.106 first (the
/// cone meets that wall at z = 23.9 + 5.053 = 28.953, the wall's free top end), and its groove,
/// cut on that wall, runs out a pitch (1.75) past that end through the chamfer, to z = 30.703.
/// The turns this run-out leaves out, which the threaded block's longer wall would have, are
/// centred above z = 30.703, and the groove is widest at D1 (3P/4 = 1.3125), so their lower
/// edge is at or above 30.703 - 0.656 = 30.047, above the top face: everywhere the cone crosses
/// the groove's radii (up to its root, 6, at z = 29.9) the groove is cut as it is on the threaded
/// block. Cutting solids commutes, so the result is the threaded block cut
/// by that cone (the countersink of foot 6.1): the same volume, the same faces, and no face left
/// standing inside the cone.
#[test]
fn a_chamfer_before_the_thread_trims_the_thread_as_the_countersink_of_the_threaded_hole() {
    let (r, d) = (5.1, 1.0);
    let plain = exact_volume(&holed_block(true), "Block");
    let mut s = holed_block(false);
    run(&mut s, "solid.chamfer", json!({"edges": [[0, r, 30]], "distance": d}));
    run(&mut s, "solid.thread", json!({"face": [r, 0, 15], "designation": "M12", "modeled": true}));
    let oracle = countersunk(holed_block(true), r + d);
    let (got, want) = (exact_volume(&s, "Block"), exact_volume(&oracle, "Block"));
    assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "the chamfer and the thread leave {got}, the countersink {want}");
    let (st, ost) = (s.model.state(), oracle.model.state());
    let (body, cut) = (&st.body("Block").unwrap().body, &ost.body("Block").unwrap().body);
    same_faces(body, cut, "chamfer before the thread");
    assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "the chamfered, threaded block fails the check");
    assert_eq!(faces_inside_the_countersink(&s, "Block", r + d, 1e-3), Vec::<u32>::new(), "no closed loop of thread in the chamfer");
}

/// #12993's first order on a shaft: the 1 mm chamfer of an M12 boss's top rim (Ø12 × 20), made
/// before its modelled thread. The chamfer is the cone at 45° through the circle 6 - 1 = 5 on the
/// top face (z = 20) and the circle 6 on the side 1 mm below it; the boss's top end stays free
/// (the chamfer steps in from the thread's face), so the groove runs out a pitch past the
/// side's end at z = 19, through the chamfer, to z = 20.75. The turns this run-out leaves out
/// are centred above 20.75, and their lower edge clears the cone everywhere: at r = 6 it is at
/// 19.98 (the cone is at 19 there), at r = 5 at 20.56 (the cone is at 20). The result is the
/// threaded boss kept within that cone (solid.cone, intersect: radius 5 + 21 = 26 at z = -1, its
/// apex 26 above that, at z = 25), with the same faces.
#[test]
fn a_chamfer_before_the_thread_on_a_boss_trims_the_thread_as_the_shafts_chamfer() {
    let boss = |chamfer: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 20, "body_name": "Boss"}));
        if chamfer {
            run(&mut s, "solid.chamfer", json!({"edges": [[0, 6, 20]], "distance": 1}));
        }
        run(&mut s, "solid.thread", json!({"face": [6, 0, 10], "designation": "M12", "modeled": true}));
        s
    };
    let plain = exact_volume(&boss(false), "Boss");
    let s = boss(true);
    let mut oracle = boss(false);
    run(&mut oracle, "solid.cone", json!({"base": [0, 0, -1], "radius": 26, "height": 26, "operation": "intersect", "targets": ["Boss"]}));
    let (got, want) = (exact_volume(&s, "Boss"), exact_volume(&oracle, "Boss"));
    assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "the chamfer and the thread leave {got}, the cone {want}");
    let (st, ost) = (s.model.state(), oracle.model.state());
    let (body, cut) = (&st.body("Boss").unwrap().body, &ost.body("Boss").unwrap().body);
    same_faces(body, cut, "boss chamfer before the thread");
    assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "the chamfered, threaded boss fails the check");
}

/// #12993's block as its report built it: a 30 mm square sketched about the origin with a
/// 10.2 mm circle in it, extruded 30 (Sketch1, Extrude1), so its hole's top rim is the edge
/// `F2:side:c1|F2:top`; then, when `chamfered`, that rim chamfered 1 mm (Chamfer1), and, when
/// `threaded`, the hole threaded M12, modelled (Thread1).
fn sketched_block(chamfered: bool, threaded: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [15, 15]}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5.1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [{"point": [10, 10]}], "distance": 30, "body_name": "Block"}));
    if chamfered {
        run(&mut s, "solid.chamfer", json!({"edges": [[0, 5.1, 30]], "distance": 1}));
    }
    if threaded {
        run(&mut s, "solid.thread", json!({"face": [5.1, 0, 15], "designation": "M12", "modeled": true}));
    }
    s
}

/// #12993's second order: the Chamfer made before the Thread is moved after it, or the Thread
/// before it. The move is made, not refused for a lost reference: the chamfer's saved edge
/// `F2:side:c1|F2:top` is the hole's rim, which the thread's groove leaves in pieces, and every
/// piece is the rim. The chamfer then cuts the threaded rim as a chamfer picked there does: the
/// countersink whose foot on the top face is the circle 1 mm out from the crest (M12's minor
/// diameter D1 = 12 - 1.082532 × 1.75, r = 5.053), the same volume and faces as the threaded
/// block cut by that cone, with no face left inside it.
#[test]
fn a_chamfer_moved_after_the_thread_of_its_hole_builds_the_countersink() {
    let (r, d) = ((12.0 - 1.082532 * 1.75) / 2.0, 1.0);
    let plain = exact_volume(&sketched_block(false, true), "Block");
    let oracle = countersunk(sketched_block(false, true), r + d);
    let want = exact_volume(&oracle, "Block");
    for (moved, position) in [("Chamfer1", 3), ("Thread1", 2)] {
        let mut s = sketched_block(true, true);
        let picked = s.doc.find_feature("Chamfer1").map(|f| f.edge_names.clone()).unwrap_or_default();
        assert_eq!(picked, vec!["F2:side:c1|F2:top".to_string()], "the report's reference");
        run(&mut s, "timeline.reorder", json!({"feature": moved, "position": position}));
        let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Sketch1", "Extrude1", "Thread1", "Chamfer1"], "moving {moved}");
        let errors: Vec<&String> = s.model.results.iter().filter_map(|res| res.error.as_ref()).collect();
        assert!(errors.is_empty(), "moving {moved}: {errors:?}");
        let got = exact_volume(&s, "Block");
        assert!(((plain - got) - (plain - want)).abs() < 1e-5 * (plain - want), "moving {moved}: the chamfer leaves {got}, the countersink {want}");
        let (st, ost) = (s.model.state(), oracle.model.state());
        let (body, cut) = (&st.body("Block").unwrap().body, &ost.body("Block").unwrap().body);
        same_faces(body, cut, &format!("moving {moved}"));
        assert!(solidcraft_kernel::failing_check(body).unwrap().passed(), "moving {moved}: the block fails the check");
        assert_eq!(faces_inside_the_countersink(&s, "Block", r + d, 1e-3), Vec::<u32>::new(), "moving {moved}");
    }
}

/// Each listed thread as (body, x and y of its axis, to 1e-6), in that order.
fn listed_threads_at(s: &mut Session) -> Vec<(String, i64, i64)> {
    let listed = run(s, "model.threads", json!({}));
    let at = |v: &Value| (v.as_f64().unwrap_or(f64::NAN) * 1e6).round() as i64;
    let mut out: Vec<(String, i64, i64)> = listed["threads"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| (t["body"].as_str().unwrap_or_default().to_string(), at(&t["axis_point"][0]), at(&t["axis_point"][1])))
        .collect();
    out.sort();
    out
}

/// Two 20 x 40 x 10 blocks, A at x 0 and B at `x`, each with an M6 hole tapped in its middle.
fn two_tapped_blocks(x: f64, modeled: bool) -> Session {
    let mut s = Session::default();
    for (x, name) in [(0.0, "A"), (x, "B")] {
        let block = json!({"length": 20, "width": 40, "height": 10, "corner": [x, 0, 0], "operation": "new", "body_name": name});
        run(&mut s, "solid.box", block);
        run(&mut s, "solid.hole", json!({"position": [x + 10.0, 20, 10], "thread": "M6", "depth": 8, "modeled": modeled}));
    }
    s
}

/// A Combine that joins bodies, and a feature that joins two bodies into one, list the threads of
/// every body joined on the body that is left, also after reopening the design.
#[test]
fn threads_go_with_the_bodies_a_join_takes_in() {
    let both = |ax: i64, ay: i64| vec![("A".to_string(), 10_000_000, 20_000_000), ("A".to_string(), ax * 1_000_000, ay * 1_000_000)];
    for modeled in [false, true] {
        let combine = json!({"target": "A", "tools": ["B"], "operation": "join"});
        let bridge = json!({"corner": [15, 0, 0], "length": 20, "width": 10, "height": 10, "operation": "join"});
        for (x, command, join) in [(20.0, "solid.combine", &combine), (30.0, "solid.combine", &combine), (30.0, "solid.box", &bridge)] {
            let mut s = two_tapped_blocks(x, modeled);
            run(&mut s, command, join.clone());
            let threads = listed_threads_at(&mut s);
            assert_eq!(threads, both(x as i64 + 10, 20), "{modeled} {x} {command}");
            let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
            assert_eq!(listed_threads_at(&mut reopened), threads, "{modeled} {x} {command}: after reopening");
        }

        // The two blocks touch along one edge only: the joined pieces stay two bodies, and the
        // thread is on the one that has its hole.
        let mut s = two_tapped_blocks(100.0, modeled);
        run(&mut s, "solid.move", json!({"bodies": ["B"], "translate": [-80, 40, 0]}));
        run(&mut s, "solid.combine", combine.clone());
        let threads = listed_threads_at(&mut s);
        let other = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "A").unwrap();
        assert_eq!(threads, vec![("A".to_string(), 10_000_000, 20_000_000), (other, 30_000_000, 60_000_000)], "{modeled}: touching");

        // A tool in a component placed elsewhere: its thread is listed where the tool was shown.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
        run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "thread": "M6", "depth": 8, "modeled": modeled}));
        run(&mut s, "component.create", json!({"name": "Part"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 100, 0], "body_name": "B"}));
        run(&mut s, "solid.hole", json!({"position": [10, 120, 10], "thread": "M6", "depth": 8, "modeled": modeled}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.ground", json!({"occurrence": "Part:1", "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [20, -100, 0]}));
        run(&mut s, "component.capture_position", json!({}));
        run(&mut s, "solid.combine", combine.clone());
        assert_eq!(listed_threads_at(&mut s), both(30, 20), "{modeled}: placed component");

        // A feature that joins it, naming both bodies, carries its thread the same way.
        run(&mut s, "timeline.delete", json!({"feature": "Combine1"}));
        run(&mut s, "solid.box", json!({"corner": [15, 0, 0], "length": 20, "width": 10, "height": 10, "operation": "join", "targets": ["A", "B"]}));
        assert_eq!(listed_threads_at(&mut s), both(30, 20), "{modeled}: joined by a feature");
    }
}

/// Joined parts that touch only along a line stay two bodies, and a thread is listed on the one
/// that has its thread face, also where the other body is just as near to its axis.
#[test]
fn a_thread_stays_on_its_own_body_where_the_neighbour_is_as_near_its_axis() {
    let cylinder = |x: f64, y: f64, radius: f64, height: f64, name: &str| {
        ("solid.cylinder", json!({"base": [x, y, 0], "radius": radius, "height": height, "body_name": name, "operation": "new"}))
    };
    let block = ("solid.box", json!({"length": 10, "width": 10, "height": 40, "corner": [3, -5, 0], "operation": "new", "body_name": "Other"}));
    for (rod, other, face) in [
        (cylinder(0.0, 0.0, 3.0, 40.0, "Rod"), block, [-3.0, 0.0, 20.0]),
        (cylinder(-44.0, -9.4, 3.0, 40.0, "Rod"), cylinder(-35.0, -9.4, 6.0, 32.0, "Other"), [-47.0, -9.4, 20.0]),
    ] {
        for (target, tool) in [("Rod", "Other"), ("Other", "Rod")] {
            let mut s = Session::default();
            run(&mut s, rod.0, rod.1.clone());
            run(&mut s, "solid.thread", json!({"face": face, "designation": "M6", "modeled": false}));
            run(&mut s, other.0, other.1.clone());
            run(&mut s, "solid.combine", json!({"target": target, "tools": [tool], "operation": "join"}));
            let threads = listed_threads_at(&mut s);
            assert_eq!(threads.len(), 1, "{target}: {threads:?}");
            let (body, ..) = &threads[0];
            let measured = run(&mut s, "inspect.measure", json!({}));
            let listed_on = measured["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == body.as_str());
            let from = listed_on.and_then(|b| b["bbox"]["min"][0].as_f64());
            assert!(from.is_some_and(|x| (x - face[0]).abs() < 1e-3), "{target}: listed on {body} from x {from:?}");
        }
    }

    // A pin in a tapped bore touches its wall along a line and is nearer the axis than the wall.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "A"}));
    run(&mut s, "solid.hole", json!({"position": [10, 20, 10], "thread": "M6", "depth": 8, "modeled": false}));
    let listed = run(&mut s, "model.threads", json!({}));
    let radius = listed["threads"][0]["radius"].as_f64().unwrap_or_else(|| panic!("{listed}"));
    run(&mut s, "solid.cylinder", json!({"base": [10.0 + radius - 1.0, 20, 2], "radius": 1, "height": 8, "body_name": "Pin", "operation": "new"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["Pin"], "operation": "join"}));
    assert_eq!(listed_threads_at(&mut s), vec![("A".to_string(), 10_000_000, 20_000_000)], "the pin in the bore");
}

/// A design saved by the last release (format 76) with custom threads opens (#25449) and builds
/// them as it did. That release wrote a custom V as the `custom` form and `C<d>x<P>x<angle>`, which
/// now reads as the Custom series and `Custom <d>x<P>x<angle>`, also where a text parameter the
/// Thread names holds it. Its groove was ISO 68-1's basic profile with the fundamental triangle at
/// the included angle α: H = P / (2 tan(α/2)), the root 5H/8 below the crest, root flat P/4, so a
/// modelled thread over a whole shaft of its major diameter removes length/P turns of a section 2π∫
/// r g(r) dr wide, g = P/4 + 2 (r - root) tan(α/2) ([`ext_turn_at`]): C10x1.5x90 on a d10 shaft 15
/// long, and C12x1.75x60 (`Size`) on a d12 shaft 14 long.
#[test]
fn an_older_designs_custom_threads_open_and_build_as_they_did() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Size", "expression": "Custom 12x1.75x60", "unit": "text"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 15, "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 0, 0], "radius": 6, "height": 14, "body_name": "B", "operation": "new"}));
    run(&mut s, "solid.thread", json!({"face": [5, 0, 7.5], "designation": "Custom 10x1.5x90", "modeled": true}));
    run(&mut s, "solid.thread", json!({"face": [46, 0, 7], "designation": "Size", "modeled": true}));
    // What format 76 wrote: the `custom` form and the old designation, here and in the parameter.
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/76");
    old.as_object_mut().unwrap().remove("format_pending");
    for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "thread") {
        let f = f.as_object_mut().unwrap();
        assert_eq!(f.remove("series"), Some(json!("custom")));
        f.insert("form".into(), json!("custom"));
        if f["designation"] == json!("Custom 10x1.5x90") {
            f.insert("designation".into(), json!("C10x1.5x90"));
        }
    }
    let size = old["text_params"].as_array_mut().unwrap().iter_mut().find(|p| p["name"] == "Size").unwrap();
    size["text"] = json!("C12x1.75x60");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let errors: Vec<&String> = reopened.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    for (body, r, len, d, p, angle) in [("A", 5.0, 15.0, 10.0, 1.5, 90.0), ("B", 6.0, 14.0, 12.0, 1.75, 60.0)] {
        let want = PI * r * r * len - len / p * ext_turn_at(d, p, r, angle);
        let (got, now) = (exact_volume(&reopened, body), exact_volume(&s, body));
        assert!((got - want).abs() < want * 2e-4, "{body}: {got} vs {want}");
        assert!((got - now).abs() < want * 1e-7, "{body}: reopened {got}, made now {now}");
    }
    let saved: Value = serde_json::from_str(&reopened.doc.to_json()).unwrap();
    let designations: Vec<&str> =
        saved["features"].as_array().unwrap().iter().filter(|f| f["type"] == "thread").filter_map(|f| f["designation"].as_str()).collect();
    assert_eq!(designations, ["Custom 10x1.5x90", "Size"]);
    let series: Vec<&str> =
        saved["features"].as_array().unwrap().iter().filter(|f| f["type"] == "thread").filter_map(|f| f["series"].as_str()).collect();
    assert_eq!(series, ["custom", "custom"]);
    assert!(
        saved["text_params"].as_array().unwrap().iter().any(|p| p["name"] == "Size" && p["text"] == "Custom 12x1.75x60"),
        "{}",
        saved["text_params"]
    );
}

/// [`ext_turn`] at included angle `angle` (degrees): one turn of the ISO 68-1 basic external groove
/// with its fundamental triangle at that angle, H = P / (2 tan(α/2)), inside a shaft of radius `rs`.
fn ext_turn_at(d: f64, p: f64, rs: f64, angle: f64) -> f64 {
    let t = (angle / 2.0).to_radians().det_tan();
    let root = d / 2.0 - 5.0 * p / (2.0 * t) / 8.0;
    let (a, b) = (p / 4.0 - 2.0 * root * t, 2.0 * t);
    let f = |r: f64| a * r * r / 2.0 + b * r * r * r / 3.0;
    2.0 * PI * (f(rs) - f(root))
}

/// The SMLib volume of a body (exact surfaces), for closed-form checks.
fn exact_volume(s: &Session, b: &str) -> f64 {
    let st = s.model.state();
    st.body(b).map(|mb| solidcraft_kernel::measure(&mb.body).unwrap().volume).unwrap_or(0.0)
}

/// The radii of a body's cylindrical faces about the z axis, from their exact surfaces: after a
/// thread, its crests and its roots (and the faces it left whole).
fn cylinder_radii(s: &Session, b: &str) -> Vec<f64> {
    let st = s.model.state();
    let body = &st.body(b).unwrap().body;
    (0..body.face_count())
        .filter_map(|f| match solidcraft_kernel::face_surface(body, f) {
            Some(solidcraft_kernel::FaceSurface::Cylinder { axis, radius, .. }) if axis.z.abs() > 1.0 - 1e-9 => Some(radius),
            _ => None,
        })
        .collect()
}

/// A threaded shaft's diameter over its crests: twice its largest cylinder's radius.
fn over_crests(s: &Session, b: &str) -> f64 {
    2.0 * cylinder_radii(s, b).into_iter().fold(0.0, f64::max)
}

/// A threaded hole's diameter across its crests: twice its smallest cylinder's radius.
fn across_crests(s: &Session, b: &str) -> f64 {
    2.0 * cylinder_radii(s, b).into_iter().fold(f64::INFINITY, f64::min)
}

/// One turn of the ISO 68-1 external groove inside a shaft of radius `rs` (its section clipped at
/// the surface): 2π∫ r g(r) dr from the root, g = P/4 + 2 (r - root) tan 30°.
fn ext_turn(d: f64, p: f64, rs: f64) -> f64 {
    let root = d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    let (a, b) = (p / 4.0 - 2.0 * root * (PI / 6.0).det_tan(), 2.0 * (PI / 6.0).det_tan());
    let f = |r: f64| a * r * r / 2.0 + b * r * r * r / 3.0;
    2.0 * PI * (f(rs) - f(root))
}

/// The groove's half width at its widest: for an external thread at the tool's outer edge,
/// 0.05 P past the crest (the section reaches past the surface so the cut leaves no skin).
fn ext_half_width(d: f64, p: f64) -> f64 {
    let root = d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    (p / 4.0 + 2.0 * (d / 2.0 + 0.05 * p - root) * (PI / 6.0).det_tan()) / 2.0
}

/// A d10 shaft (z 10..35) on a d16 collar (z 0..10), as ladder 06/004.
fn shaft_on_collar() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 10, "body_name": "Part"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 10], "radius": 5, "height": 25, "operation": "join", "targets": ["Part"]}));
    s
}

/// Rig 602, ladder 06/004: a thread on a shaft ran a pitch past both ends of its face, into the
/// collar below as into the air above. It runs down to the shoulder and is trimmed at its plane
/// (#11610): the collar keeps its whole π 8² 10, and the groove takes 25/P turns, each slice of
/// the shaft along the axis losing the same.
#[test]
fn a_thread_runs_down_to_a_shoulder_and_leaves_it_whole() {
    let mut s = shaft_on_collar();
    run(&mut s, "solid.thread", json!({"face": [5, 0, 25], "designation": "M10", "modeled": true}));
    let want = PI * 64.0 * 10.0 + PI * 25.0 * 25.0 - 25.0 / 1.5 * ext_turn(10.0, 1.5, 5.0);
    let got = exact_volume(&s, "Part");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
}

/// The volume of a body's part between two heights along Z, within a quadrant of X and Y when
/// given (their signs).
fn volume_between(s: &Session, b: &str, (z0, z1): (f64, f64), quadrant: Option<(bool, bool)>) -> f64 {
    let st = s.model.state();
    let mut part = st.body(b).unwrap().body.clone();
    let on = |origin: Vec3, normal: Vec3| cad_values::Plane::from_normal(origin, normal.normalized().unwrap()).unwrap();
    let z = Vec3::new(0.0, 0.0, 1.0);
    let mut cuts = vec![(on(Vec3::new(0.0, 0.0, z0), z), true), (on(Vec3::new(0.0, 0.0, z1), z), false)];
    if let Some((x, y)) = quadrant {
        cuts.push((on(Vec3::ZERO, Vec3::new(1.0, 0.0, 0.0)), x));
        cuts.push((on(Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0)), y));
    }
    for (plane, positive) in cuts {
        part = solidcraft_kernel::half_space(&part, &plane, positive).unwrap().0.unwrap();
    }
    solidcraft_kernel::measure(&part).unwrap().volume
}

/// #11610: a boss standing on a flat plate. The groove reaches the plate at every angle of the
/// last turn, wherever the helix lands on it (each height a different gap under a pitch): a thin
/// slice on the plate has lost as much as any slice of the thread, a pitch's slice as much in each
/// quadrant (the uncut block of the old stop sat in some of them), and the plate is whole. Before,
/// the last pitch kept up to a whole turn's groove uncut.
#[test]
fn a_thread_reaches_a_flat_shoulder_at_every_angle_and_leaves_it_whole() {
    let (p, t, turn) = (1.5, 6.0, ext_turn(10.0, 1.5, 5.0));
    let per_mm = PI * 25.0 - turn / p;
    for (h, extra) in [
        (16.0, json!({})),
        (16.45, json!({})),
        (16.6, json!({})),
        (16.9, json!({})),
        (17.4, json!({})),
        (16.0, json!({"hand": "left"})),
        (16.6, json!({"tip": "both"})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": t, "body_name": "Part"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, t], "radius": 5, "height": h, "operation": "join", "targets": ["Part"]}));
        let mut ask = json!({"face": [5, 0, t + h / 2.0], "designation": "M10", "modeled": true});
        if let (Some(a), Value::Object(e)) = (ask.as_object_mut(), &extra) {
            a.extend(e.clone());
        }
        run(&mut s, "solid.thread", ask);
        let name = format!("h {h} {extra}");
        assert!(s.model.state().body("Part").unwrap().body.validity().is_empty(), "{name}");
        let plate = volume_between(&s, "Part", (-1.0, t), None);
        assert!((plate - 1600.0 * t).abs() < 1e-6 * 1600.0 * t, "{name}: the plate lost {} mm³", 1600.0 * t - plate);
        let thin = volume_between(&s, "Part", (t, t + 0.1 * p), None);
        let want = per_mm * 0.1 * p;
        assert!((thin - want).abs() < want * 2e-3, "{name}: the slice on the plate is {thin}, not {want}");
        for quadrant in [(true, true), (true, false), (false, true), (false, false)] {
            let got = volume_between(&s, "Part", (t, t + p), Some(quadrant));
            let want = per_mm * p / 4.0;
            assert!((got - want).abs() < want * 2e-3, "{name}: {quadrant:?} of the last pitch is {got}, not {want}");
        }
    }
}

/// #11610: where a shoulder is not flat. A fillet or a chamfer at the shaft's base stays whole, the
/// groove trimmed where the face ends above it. A shoulder that rises back along the face (a
/// slanted plate, a boss on a round body) would be cut by a groove running to the plane of the
/// face's lowest point, so the groove keeps its square stop there. Nothing here fails.
#[test]
fn a_thread_at_a_shoulder_that_is_not_flat_still_builds() {
    let (p, turn) = (1.5, ext_turn(10.0, 1.5, 5.0));
    let plate = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 6, "body_name": "Part"}));
        run(s, "solid.cylinder", json!({"base": [0, 0, 6], "radius": 5, "height": 16, "operation": "join", "targets": ["Part"]}));
    };
    for finish in [("solid.fillet", json!({"edges": [[5, 0, 6]], "radius": 1})), ("solid.chamfer", json!({"edges": [[5, 0, 6]], "distance": 1}))] {
        let mut s = Session::default();
        plate(&mut s);
        run(&mut s, finish.0, finish.1);
        let (base, shaft) = (volume_between(&s, "Part", (-1.0, 7.0), None), exact_volume(&s, "Part"));
        run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": "M10", "modeled": true}));
        assert!(s.model.state().body("Part").unwrap().body.validity().is_empty(), "{}", finish.0);
        let left = volume_between(&s, "Part", (-1.0, 7.0), None);
        assert!((left - base).abs() < 1e-6 * base, "{}: the base lost {} mm³", finish.0, base - left);
        let (got, want) = (exact_volume(&s, "Part"), shaft - 15.0 / p * turn);
        assert!((got - want).abs() < want * 2e-4, "{}: {got} vs {want}", finish.0);
    }
    let rising = [
        vec![("solid.cylinder", json!({"base": [0, 0, 0], "axis": [0.2, 0, 1], "radius": 20, "height": 6, "body_name": "Part"}))],
        vec![("solid.cylinder", json!({"base": [0, -20, 0], "axis": [0, 1, 0], "radius": 10, "height": 40, "body_name": "Part"}))],
    ];
    for cmds in rising {
        let mut s = Session::default();
        for (c, ask) in cmds {
            run(&mut s, c, ask);
        }
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 2], "radius": 5, "height": 26, "operation": "join", "targets": ["Part"]}));
        let before = exact_volume(&s, "Part");
        run(&mut s, "solid.thread", json!({"face": [5, 0, 20], "designation": "M10", "modeled": true}));
        assert!(s.model.state().body("Part").unwrap().body.validity().is_empty());
        assert!(exact_volume(&s, "Part") < before);
    }
}

/// #11610: the trim is for a thread that runs the whole face. A length stopping short of the
/// shoulder still stops there, however near.
#[test]
fn a_thread_of_some_length_stops_where_it_is_told_short_of_a_shoulder() {
    let (p, w) = (1.5, ext_half_width(10.0, 1.5));
    let mut s = shaft_on_collar();
    let before = exact_volume(&s, "Part");
    run(&mut s, "solid.thread", json!({"face": [5, 0, 25], "designation": "M10", "length": 24.6, "modeled": true}));
    // Its end is within half a pitch of the shoulder: the stop stays clear of it.
    let want = before - (24.6f64).min(25.0 - w) / p * ext_turn(10.0, p, 5.0);
    let got = exact_volume(&s, "Part");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
}

/// A d10 boss (z t..t+16) on a plate t thick, threaded M10: the plate's top is the shoulder.
/// The groove, with or without its runout, stays on the boss: the plate keeps all of itself
/// (what lies below z = t after the boss is cut away), and without a runout the boss loses
/// 16/P turns, as at a collar. The owner's bug: built as the app builds it (a rounded
/// plate, a circle sketched on its top face and extruded with Join), a plate thinner than 1.5 P
/// had no material where the free-end test looked (1 to 1.5 pitches past the face), so its top
/// was taken for a free end and the overrun cut a pitch into it.
#[test]
fn a_thread_on_a_boss_never_cuts_into_the_plate_below() {
    let boss = |t: f64, extra: Value| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.rectangle.rounded", json!({"p0": [-20, -20], "p1": [20, 20], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": t}));
        run(&mut s, "sketch.create", json!({"plane": {"face": [0, 0, t]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 16, "operation": "join"}));
        assert_eq!(s.model.state().bodies.len(), 1);
        let mut p = json!({"face": [5, 0, t + 8.0], "modeled": true});
        if let (Some(p), Value::Object(e)) = (p.as_object_mut(), extra) {
            p.extend(e);
        }
        run(&mut s, "solid.thread", p);
        s
    };
    let plate_left = |mut s: Session, t: f64| {
        run(
            &mut s,
            "solid.box",
            json!({"corner": [-30, -30, t], "length": 60, "width": 60, "height": 30, "body_name": "Above", "operation": "new_body"}),
        );
        run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Above"], "operation": "cut"}));
        exact_volume(&s, "Body1")
    };
    let plate = |t: f64| (40.0 * 40.0 - (4.0 - PI) * 25.0) * t;
    let p = 1.5;
    for t in [6.0, 1.0] {
        let s = boss(t, json!({}));
        let want = plate(t) + PI * 25.0 * 16.0 - 16.0 / p * ext_turn(10.0, p, 5.0);
        let got = exact_volume(&s, "Body1");
        assert!((got - want).abs() < want * 2e-4, "plate {t}: {got} vs {want}");
        let left = plate_left(s, t);
        assert!((left - plate(t)).abs() < 1e-6 * plate(t), "plate {t}: lost {} mm³", plate(t) - left);
    }
    for extra in [json!({"ease_out": "standard"}), json!({"ease_out": "short", "tip": "both"})] {
        let s = boss(1.0, extra.clone());
        assert!(s.model.state().body("Body1").unwrap().body.validity().is_empty(), "{extra}");
        let left = plate_left(s, 1.0);
        assert!((left - plate(1.0)).abs() < 1e-6 * plate(1.0), "{extra}: the plate below the boss lost {} mm³", plate(1.0) - left);
    }
}

/// #24989: a pick on a rim of a boss's cylindrical face lies on the cylinder and on the face
/// beside it (the top, the chamfer, or the body under the boss). The boss is the only cylinder
/// that touches the pick, so it is the face meant, on a body of any height. The pick was refused
/// with "no cylindrical face there to thread" when the boss stood on a bigger body.
///
/// A Ø1 × 0.5 boss on the axis stands on a Ø6 cylinder or on a cone from Ø6 to Ø1, H tall, or on
/// nothing; its top edge is plain or chamfered. Each pick at (0, −0.5, z) is on the boss's
/// cylinder: x² + y² = 0.25 = r², with z inside the face's extent H..H + h. The face's top h is
/// 0.5 when plain and 0.5 less the chamfer when chamfered. The face found there is the boss's
/// cylinder over exactly that extent, and the thread is the one a mid-face pick builds. The body
/// before the thread: π·3²·H (or the cone's π·H·(3² + 3·0.5 + 0.5²)/3), plus the boss's π·0.5²·0.5,
/// less the chamfer's ring of section c²/2 about the radius 0.5 − c/3 (Pappus).
#[test]
fn a_pick_on_a_rim_of_a_boss_threads_the_boss_at_every_size() {
    #[derive(Clone, Copy, Debug)]
    enum Base {
        None,
        Cylinder,
        Cone,
    }
    let part = |base: Base, h: f64, chamfer: f64| {
        let mut s = Session::default();
        let boss_base = match base {
            Base::None => 0.0,
            Base::Cylinder | Base::Cone => h,
        };
        match base {
            Base::None => {}
            Base::Cylinder => {
                run(
                    &mut s,
                    "solid.cylinder",
                    json!({"radius": 3, "height": h, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}),
                );
            }
            Base::Cone => {
                run(
                    &mut s,
                    "solid.cone",
                    json!({"radius": 3, "top_radius": 0.5, "height": h, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}),
                );
            }
        }
        let boss = match base {
            Base::None => json!({"radius": 0.5, "height": 0.5, "base": [0, 0, 0], "axis": "Z", "operation": "new", "body_name": "Part"}),
            Base::Cylinder | Base::Cone => {
                json!({"radius": 0.5, "height": 0.5, "base": [0, 0, h], "axis": "Z", "operation": "join", "targets": ["Part"]})
            }
        };
        run(&mut s, "solid.cylinder", boss);
        if chamfer > 0.0 {
            run(&mut s, "solid.chamfer", json!({"edges": [[0, -0.5, boss_base + 0.5]], "distance": chamfer}));
        }
        let under = match base {
            Base::None => 0.0,
            Base::Cylinder => PI * 9.0 * h,
            Base::Cone => PI * h * (9.0 + 1.5 + 0.25) / 3.0,
        };
        let want = under + PI * 0.25 * 0.5 - 2.0 * PI * (0.5 - chamfer / 3.0) * chamfer * chamfer / 2.0;
        let got = exact_volume(&s, "Part");
        assert!((got - want).abs() < want * 1e-9, "{base:?} {h} chamfer {chamfer}: {got} vs {want}");
        (s, boss_base)
    };
    // The issue's own numbers: π·3²·10 + π·0.5²·0.5 = 283.136 mm³ before the thread.
    let (base_case, _) = part(Base::Cylinder, 10.0, 0.0);
    assert!((exact_volume(&base_case, "Part") - 283.136).abs() < 5e-4);

    // (base, height, chamfer, the pick's height above the boss's base, what the pick is)
    let mut rows = vec![(Base::None, 0.0, 0.0, 0.5, "top rim"), (Base::None, 0.0, 0.25, 0.25, "chamfer rim")];
    for base in [Base::Cylinder, Base::Cone] {
        for h in [10.0, 100.0, 1000.0] {
            rows.push((base, h, 0.0, 0.5, "top rim"));
            rows.push((base, h, 0.0, 0.0, "bottom rim"));
            rows.push((base, h, 0.25, 0.25, "chamfer rim"));
            rows.push((base, h, 0.25, 0.125, "mid-face"));
        }
    }
    rows.push((Base::Cone, 10.0, 0.1, 0.25, "mid-face of a shorter chamfer"));
    let mut refused = Vec::new();
    for (base, h, chamfer, up, what) in rows {
        let row = format!("{base:?} {h} tall, chamfer {chamfer}, {what}");
        let (mut s, z0) = part(base, h, chamfer);
        let top = 0.5 - chamfer;
        let pick = Vec3::new(0.0, -0.5, z0 + up);
        let mid = Vec3::new(0.0, -0.5, z0 + top / 2.0);
        // The face at the pick is the boss's cylinder, over its whole extent z0..z0 + top.
        let found = {
            let st = s.model.state();
            solidcraft_kernel::cylinder_face_at(&st.body("Part").unwrap().body, pick)
        };
        let Some(c) = found else {
            refused.push(format!("{row}: no cylindrical face at {pick:?}"));
            continue;
        };
        let at = |t: f64| c.axis_point.z + c.axis.z * t;
        let (lo, hi) = (at(c.start).min(at(c.end)), at(c.start).max(at(c.end)));
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * (1.0 + b.abs());
        assert!(near(c.radius, 0.5) && !c.internal, "{row}: {c:?}");
        assert!(near(c.axis.z.abs(), 1.0) && near(c.axis_point.x, 0.0) && near(c.axis_point.y, 0.0), "{row}: {c:?}");
        assert!(near(lo, z0) && near(hi, z0 + top), "{row}: the face runs {lo}..{hi}, not {z0}..{}: {c:?}", z0 + top);
        // The thread from the pick is the one from the middle of the face.
        let reply = match s.execute("solid.thread", &json!({"face": [pick.x, pick.y, pick.z], "designation": "M1x0.25"})) {
            Ok(v) => v,
            Err(e) => {
                refused.push(format!("{row}: {e}"));
                continue;
            }
        };
        let (mut at_mid, _) = part(base, h, chamfer);
        let from_mid = run(&mut at_mid, "solid.thread", json!({"face": [mid.x, mid.y, mid.z], "designation": "M1x0.25"}));
        let (a, b) = (thread_z(&reply), thread_z(&from_mid));
        assert!(near(a.0, b.0) && near(a.1, b.1), "{row}: the thread runs {a:?}, from mid-face {b:?}");
        assert!(a.0 >= z0 - 1e-9 && a.1 <= z0 + 0.5 + 1e-9, "{row}: the thread {a:?} leaves the boss");
        assert_eq!(reply["thread"]["radius"], from_mid["thread"]["radius"], "{row}");
        assert_eq!(reply["thread"]["internal"], json!(false), "{row}");
    }
    assert!(refused.is_empty(), "rim picks refused:\n{}", refused.join("\n"));

    // The issue's script, modelled: the top rim (0, −0.5, 10.5) cuts the same groove as the middle
    // of the face, which lies in the boss's outer ring: less than π (0.5² − r3²) 0.5, r3 the
    // M1 × 0.25 root radius (d3 = d − 1.22687 P).
    let cut = |z: f64| {
        let (mut s, _) = part(Base::Cylinder, 10.0, 0.0);
        run(&mut s, "solid.thread", json!({"face": [0, -0.5, z], "designation": "M1x0.25", "modeled": true}));
        exact_volume(&s, "Part")
    };
    let (rim, mid) = (cut(10.5), cut(10.25));
    let before = PI * 9.0 * 10.0 + PI * 0.25 * 0.5;
    let r3 = (1.0 - 1.22687 * 0.25) / 2.0;
    assert!((rim - mid).abs() < 1e-9 * before, "rim {rim} vs mid-face {mid}");
    assert!(before - rim > 0.0 && before - rim < PI * (0.25 - r3 * r3) * 0.5, "the groove took {}", before - rim);
}

/// Rig 602: "from the end nearest the pick" took the head end for a pick a little above the
/// middle. A thread of limited length starts at the face's only free end, wherever it is picked.
#[test]
fn a_thread_of_some_length_starts_at_the_only_free_end() {
    let mut s = shaft_on_collar();
    let th = run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": "M10", "length": 6}));
    let (a, b) = (th["thread"]["start"].as_f64().unwrap(), th["thread"]["end"].as_f64().unwrap());
    // The axis points up (+z) from the shaft's own axis point; the free end is the top, z = 35.
    let k = th["thread"]["axis"][2].as_f64().unwrap();
    let z = |t: f64| th["thread"]["axis_point"][2].as_f64().unwrap() + k * t;
    let (z0, z1) = (z(a).min(z(b)), z(a).max(z(b)));
    assert!((z0 - 29.0).abs() < 1e-6 && (z1 - 35.0).abs() < 1e-6, "{th}");
}

/// #9088: a thread longer than its shaft's face runs the whole face, and the reply says so, as a
/// tapped hole's does: a new thread and a redefined one, cosmetic and modelled. The feature keeps no
/// warning. A length that fits gets no note, and nor does one longer than a plate a hole goes right
/// through (#34136).
#[test]
fn a_thread_longer_than_its_shafts_face_says_so_in_the_reply() {
    let note = |r: &Value| r["warning"].as_str().filter(|w| w.contains("thread length")).map(str::to_string);
    let shaft = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Shaft"}));
        run(&mut s, "parameters.add", json!({"name": "l", "expression": "50 mm"}));
        s
    };
    let whole = "thread length 50 mm is longer than the 20 mm face; threaded along the whole face";
    for (extra, run_mm, said) in [
        (json!({"length": 50}), 20.0, Some(whole)),
        (json!({"length": "l"}), 20.0, Some(whole)),
        (json!({"length": 50, "modeled": true}), 20.0, Some(whole)),
        // 5 mm in from the end at 0, 15 mm of the face are left.
        (
            json!({"length": 30, "offset": 5}),
            15.0,
            Some("thread length 30 mm is longer than the 15 mm face left past its offset; threaded along the whole face"),
        ),
        (json!({"length": 15, "offset": 5}), 15.0, None),
        (json!({"length": 20}), 20.0, None),
        (json!({"length": 12}), 12.0, None),
        (json!({}), 20.0, None),
    ] {
        let mut p = json!({"face": [4, 0, 10], "designation": "M8", "from": [4, 0, 0]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        let check = |s: &Session, reply: &Value, how: &str| {
            assert_eq!(note(reply).as_deref(), said, "{how} {p}");
            let id = s.doc.find_feature("T").map(|f| f.id).unwrap();
            let result = s.model.result(id).unwrap();
            assert!(result.error.is_none() && result.warning.is_none(), "{how} {p}: {:?} {:?}", result.error, result.warning);
            let of_feature = result.state.threads.iter().chain(result.state.modelled_threads.values().flatten());
            let runs: Vec<f64> = of_feature.map(|t| t.end - t.start).collect();
            assert!(runs.len() == 1 && (runs[0] - run_mm).abs() < 1e-9, "{how} {p}: {runs:?}");
        };
        let mut s = shaft();
        let mut named = p.clone();
        named["name"] = json!("T");
        let made = run(&mut s, "solid.thread", named);
        check(&s, &made, "solid.thread");

        let mut s = shaft();
        run(&mut s, "solid.thread", json!({"face": [4, 0, 10], "designation": "M8", "length": 6, "from": [4, 0, 0], "name": "T"}));
        let edited = run(&mut s, "timeline.redefine", json!({"feature": "T", "command": "solid.thread", "params": p.clone()}));
        check(&s, &edited, "timeline.redefine");
    }

    // One of two shafts is shorter than the thread.
    let mut s = shaft();
    run(&mut s, "solid.cylinder", json!({"base": [30, 0, 0], "radius": 4, "height": 60, "body_name": "Long"}));
    let both = json!([{"body": "Shaft", "point": [4, 0, 5]}, {"body": "Long", "point": [34, 0, 5]}]);
    let made = run(&mut s, "solid.thread", json!({"faces": both, "designation": "M8", "length": 50}));
    let said = note(&made).unwrap_or_default();
    assert!(said.contains("thread length 50 mm is longer than 1 of its 2 faces, the shortest 20 mm"), "{made}");

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "center": [0, 0, 5]}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "diameter": 6.8}));
    let made = run(&mut s, "solid.thread", json!({"face": [3.4, 0, 5], "designation": "M8", "length": 50, "from": [3.4, 0, 10]}));
    assert_eq!(note(&made), None, "{made}");
}

/// A 6 mm shaft's z=2 and z=4 picks lie exactly one third from their nearest end, so a 4 mm
/// thread runs from that end: 0..4 for the z=2 pick and 2..6, from the top, for the z=4 pick.
/// The reply gives the span along the axis, lower end first.
#[test]
fn a_thread_pick_at_one_third_starts_at_the_nearest_end() {
    for (pick, low, high) in [(2.0, 0.0, 4.0), (4.0, 2.0, 6.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 6}));
        let th = run(&mut s, "solid.thread", json!({"face": [3, 0, pick], "designation": "M6", "length": 4}));
        let (a, b) = (th["thread"]["start"].as_f64().unwrap(), th["thread"]["end"].as_f64().unwrap());
        let k = th["thread"]["axis"][2].as_f64().unwrap();
        let z = |t: f64| th["thread"]["axis_point"][2].as_f64().unwrap() + k * t;
        assert_eq!((z(a), z(b)), (low, high), "pick z = {pick}: {th}");
    }
}

/// Ladder 06/003: a pick in the middle of a face whose two ends are both free was a coin toss
/// (it fell to whichever end rounding favoured). It is refused, naming `from`; with `from` it runs
/// from that end, and a square stop inside the face takes exactly length / P turns.
#[test]
fn a_mid_face_pick_between_two_free_ends_needs_from() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Part"}));
    let e = s.execute("solid.thread", &json!({"face": [5, 0, 15], "designation": "M10", "length": 15, "modeled": true}));
    let e = e.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("both ends of the face are free") && e.contains("`from`"), "{e}");
    run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": "M10", "length": 15, "from": [0, 0, 30], "modeled": true}));
    let want = PI * 25.0 * 30.0 - 10.0 * ext_turn(10.0, 1.5, 5.0);
    let got = exact_volume(&s, "Part");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
    // The groove is all in the top half: just under the surface, the bottom 15 mm (less the
    // stop's half width) is whole and the top has the groove's turns.
    let st = s.model.state();
    let body = &st.body("Part").unwrap().body;
    let ring = |z: f64| (0..36).map(|i| (i as f64 * 10.0).to_radians()).map(move |a| Vec3::new(4.9 * a.det_cos(), 4.9 * a.det_sin(), z));
    let rings = |z0: f64, z1: f64| (0..=40).map(move |i| z0 + (z1 - z0) * i as f64 / 40.0).flat_map(ring);
    assert!(rings(0.5, 14.0).all(|q| body.classify_point(q).unwrap() == solidcraft_kernel::PointClass::Inside), "the bottom half is cut");
    assert!(
        rings(16.0, 29.5).filter(|q| body.classify_point(*q).unwrap() == solidcraft_kernel::PointClass::Outside).count() > 100,
        "the top half is not threaded"
    );
}

/// Up to a plane, or to a point's place along the axis, from the end given.
#[test]
fn a_thread_runs_up_to_a_plane_or_a_point() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Shaft"}));
    let z = |th: &Value| {
        let t = &th["thread"];
        let at = |u: &str| t["axis_point"][2].as_f64().unwrap() + t["axis"][2].as_f64().unwrap() * t[u].as_f64().unwrap();
        let (a, b) = (at("start"), at("end"));
        (a.min(b), a.max(b))
    };
    let th = run(&mut s, "solid.thread", json!({"face": [4, 0, 10], "up_to": {"origin": [0, 0, 12], "normal": [0, 0, 1]}, "from": [0, 0, 0]}));
    let (z0, z1) = z(&th);
    // Axis z intersects the plane z=12 at 12; the cylinder starts at z=0.
    assert_eq!((z0, z1), (0.0, 12.0), "{th}");
    let th = run(&mut s, "solid.thread", json!({"face": [4, 0, 10], "extent": "up_to", "up_to": [4, 0, 5], "from": [0, 0, 20]}));
    let (z0, z1) = z(&th);
    // Projecting (4,0,5) onto the z axis gives 5; the top rim is z=20.
    assert_eq!((z0, z1), (5.0, 20.0), "{th}");
    // An extent that contradicts the values given is refused.
    let e = s.execute("solid.thread", &json!({"face": [4, 0, 10], "extent": "full", "length": 5})).err().map(|e| e.to_string());
    assert!(e.unwrap_or_default().contains("extent: full"));
}

/// A blind tapped hole: the thread sets the 8.5 mm hole to M10's minor diameter first (the hole
/// filled in to it over its whole 12 mm wall), runs out of the entry and stops clear of the
/// bottom, the groove taking (depth - w)/P turns of 2π∫ r g(r) dr over the wall, w its widest half
/// width (at the tool's inner edge, 0.1 P inside the minor diameter).
#[test]
fn a_blind_tapped_hole_stops_clear_of_its_bottom() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 8.5, "depth": 12}));
    let before = exact_volume(&s, "Block");
    run(&mut s, "solid.thread", json!({"face": [4.25, 0, 14], "designation": "M10", "modeled": true}));
    let (d, p, rh) = (10.0, 1.5, 4.25);
    let t = (PI / 6.0).det_tan();
    let minor = d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    let w = (p / 8.0 + 2.0 * (d / 2.0 - (minor - 0.1 * p)) * t) / 2.0;
    // g(r) = P/8 + 2 (d/2 - r) tan 30°, over the wall r minor..5.
    let f = |r: f64| (p / 8.0 + d * t) * r * r / 2.0 - 2.0 * t * r * r * r / 3.0;
    let turn = 2.0 * PI * (f(d / 2.0) - f(minor));
    let fill = PI * (rh * rh - minor * minor) * 12.0;
    let want = before + fill - (12.0 - w) / p * turn;
    let got = exact_volume(&s, "Block");
    assert!((got - want).abs() < before * 1e-4, "{got} vs {want}");
}

/// The span a thread's reply gives, as world z from its axis point (low, high).
fn thread_z(th: &Value) -> (f64, f64) {
    let t = &th["thread"];
    let at = |u: &str| t["axis_point"][2].as_f64().unwrap() + t["axis"][2].as_f64().unwrap() * t[u].as_f64().unwrap();
    let (a, b) = (at("start"), at("end"));
    (a.min(b), a.max(b))
}

/// #23145: `offset` starts the thread that far in from the end it starts at, and the extent is
/// measured from there. On a d10 × 30 cylinder (z 0..30), offset 5: length 15 from the top is
/// z 25 down to 10, from the bottom 5 up to 20; Full from the top runs on to the far end (0..25);
/// up to the plane z = 12 from the top is 12..25; a length past the far end stops there (0..25).
#[test]
fn an_offset_thread_starts_that_far_in_from_its_end() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Rod"}));
    let top = json!([0, 0, 30]);
    for (extra, want) in [
        (json!({"length": 15, "from": top}), (10.0, 25.0)),
        (json!({"length": 15, "from": [0, 0, 0]}), (5.0, 20.0)),
        (json!({"from": top}), (0.0, 25.0)),
        (json!({"up_to": {"origin": [0, 0, 12], "normal": [0, 0, 1]}, "from": top}), (12.0, 25.0)),
        (json!({"length": 40, "from": top}), (0.0, 25.0)),
    ] {
        let mut p = json!({"face": [5, 0, 15], "designation": "M10", "offset": "5 mm"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let th = run(&mut s, "solid.thread", p);
        let (z0, z1) = thread_z(&th);
        assert!((z0 - want.0).abs() < 1e-9 && (z1 - want.1).abs() < 1e-9, "{extra}: {th}");
        // `model.threads` reports the same span as the reply.
        let listed = run(&mut s, "model.threads", json!({}));
        let feature = th["feature"].as_u64().unwrap();
        let mine = listed["threads"].as_array().unwrap().iter().find(|t| t["feature"].as_u64() == Some(feature)).unwrap();
        assert_eq!(mine, &th["thread"]);
    }
}

/// A modelled M10 on the d10 × 30 cylinder, offset 5 and length 15 from the top: both ends of the
/// groove are square stops inside the face (5 mm from the top, 10 mm from the bottom, each more
/// than half a pitch), so it takes exactly 15 / P = 10 turns. A turn's volume is `ext_turn`, the
/// closed form 2π∫ r g(r) dr of the ISO 68-1 groove section (a screw motion keeps volume, so one
/// lead of the sweep has the volume of the section revolved), from the standard's profile alone.
/// Just under the surface the 5 mm at the top and the 10 mm at the bottom stay whole, short of the
/// groove's widest half width w (`ext_half_width`, 0.70 mm for M10) at each stop.
#[test]
fn a_modelled_offset_thread_leaves_its_start_plain() {
    let (p, w) = (1.5, ext_half_width(10.0, 1.5));
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Rod"}));
    let before = exact_volume(&s, "Rod");
    run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": "M10", "offset": 5, "length": 15, "from": [0, 0, 30], "modeled": true}));
    let want = before - 15.0 / p * ext_turn(10.0, p, 5.0);
    let got = exact_volume(&s, "Rod");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
    let st = s.model.state();
    let body = &st.body("Rod").unwrap().body;
    assert!(body.validity().is_empty());
    let ring = |z: f64| (0..36).map(|i| (i as f64 * 10.0).to_radians()).map(move |a| Vec3::new(4.9 * a.det_cos(), 4.9 * a.det_sin(), z));
    let rings = |z0: f64, z1: f64| (0..=40).map(move |i| z0 + (z1 - z0) * i as f64 / 40.0).flat_map(ring);
    let inside = |q: Vec3| body.classify_point(q).unwrap() == solidcraft_kernel::PointClass::Inside;
    assert!(rings(25.0 + w + 0.1, 29.9).all(inside), "the offset at the top is cut");
    assert!(rings(0.1, 10.0 - w - 0.1).all(inside), "the bottom past the thread is cut");
    assert!(rings(11.0, 24.0).filter(|q| !inside(*q)).count() > 100, "the band 10..25 is not threaded");
}

/// The runout stays at the inner end, away from the offset start: the plain top stays whole and
/// the fade goes on below z = 10, where the square stop would have ended.
#[test]
fn an_offset_threads_runout_stays_at_its_inner_end() {
    let w = ext_half_width(10.0, 1.5);
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Rod"}));
    let p = json!({"face": [5, 0, 15], "designation": "M10", "offset": 5, "length": 15, "from": [0, 0, 30], "modeled": true, "ease_out": "standard"});
    run(&mut s, "solid.thread", p);
    let st = s.model.state();
    let body = &st.body("Rod").unwrap().body;
    assert!(body.validity().is_empty());
    let ring = |z: f64| (0..36).map(|i| (i as f64 * 10.0).to_radians()).map(move |a| Vec3::new(4.9 * a.det_cos(), 4.9 * a.det_sin(), z));
    let rings = |z0: f64, z1: f64| (0..=20).map(move |i| z0 + (z1 - z0) * i as f64 / 20.0).flat_map(ring);
    let inside = |q: Vec3| body.classify_point(q).unwrap() == solidcraft_kernel::PointClass::Inside;
    assert!(rings(25.0 + w + 0.1, 29.9).all(inside), "the offset at the top is cut");
    assert!(rings(8.0, 10.0 - w - 0.1).filter(|q| !inside(*q)).count() > 10, "no runout below the threaded length");
}

/// A blind tapped hole (8.5 mm, M10's tap drill, 12 deep from the top of a 20 mm block), threaded
/// Full with an offset of 3 from its mouth, its only free end. As in
/// `a_blind_tapped_hole_stops_clear_of_its_bottom`, the thread sets the hole to M10's minor
/// diameter first (the hole filled in to it over its whole 12 mm wall). The groove's start is a
/// square stop 3 mm down; at the bottom it stops with its section clear of the bottom, its centre
/// the widest half width w inside it: the section is ISO 68-1's internal groove, g(r) = P/8 + 2
/// (d/2 - r) tan 30° (the flat P/8 at the major diameter), reaching 0.1 P inside the minor radius
/// d/2 - 5 P √3 / 16 so it crosses the wall, so w = (P/8 + 2 (d/2 - (minor - 0.1 P)) tan 30°) / 2.
/// That leaves 12 - 3 - w of square-ended sweep: (12 - 3 - w) / P turns of 2π∫ r g(r) dr over the
/// wall, r minor..5.
#[test]
fn an_offset_tapped_thread_starts_below_the_holes_mouth() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 8.5, "depth": 12}));
    let before = exact_volume(&s, "Block");
    let th = run(&mut s, "solid.thread", json!({"face": [4.25, 0, 14], "designation": "M10", "offset": 3, "modeled": true}));
    assert_eq!(th.get("warning"), None, "{th}");
    let (d, p, rh) = (10.0, 1.5, 4.25);
    let t = (PI / 6.0).det_tan();
    let minor = d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    let w = (p / 8.0 + 2.0 * (d / 2.0 - (minor - 0.1 * p)) * t) / 2.0;
    let f = |r: f64| (p / 8.0 + d * t) * r * r / 2.0 - 2.0 * t * r * r * r / 3.0;
    let turn = 2.0 * PI * (f(d / 2.0) - f(minor));
    let fill = PI * (rh * rh - minor * minor) * 12.0;
    let want = before + fill - (12.0 - 3.0 - w) / p * turn;
    let got = exact_volume(&s, "Block");
    assert!((got - want).abs() < before * 1e-4, "{got} vs {want}");
    // Just outside the bore, the 3 mm below the mouth (less the stop's half width) is whole.
    let st = s.model.state();
    let body = &st.body("Block").unwrap().body;
    let ring = |z: f64| (0..36).map(|i| (i as f64 * 10.0).to_radians()).map(move |a| Vec3::new(4.4 * a.det_cos(), 4.4 * a.det_sin(), z));
    assert!(
        (0..=10)
            .map(|i| 19.9 - (2.9 - w - 0.1) * i as f64 / 10.0)
            .flat_map(ring)
            .all(|q| body.classify_point(q).unwrap() == solidcraft_kernel::PointClass::Inside)
    );
}

/// Each face of one Thread takes the offset from its own start end; a face shorter than the offset
/// refuses the feature, naming its length.
#[test]
fn an_offset_applies_to_each_face_from_its_own_end() {
    let shafts = |second_height: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "A"}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 0, 0], "radius": 5, "height": second_height, "body_name": "B"}));
        s
    };
    let params = |h: f64| {
        json!({"faces": [{"body": "A", "point": [5, 0, 15]}, {"body": "B", "point": [35, 0, h / 2.0]}],
            "designation": "M10", "offset": 5, "length": 10, "from": [0, 0, 30]})
    };
    let mut s = shafts(20.0);
    let made = run(&mut s, "solid.thread", params(20.0));
    let spans: Vec<(f64, f64)> = made["threads"].as_array().unwrap().iter().map(|t| thread_z(&json!({"thread": t}))).collect();
    assert_eq!(spans.len(), 2, "{made}");
    // A runs 25 down to 15; B (z 0..20), started from its top as `from` is nearer it, 15 down to 5.
    for (got, want) in spans.iter().zip([(15.0, 25.0), (5.0, 15.0)]) {
        assert!((got.0 - want.0).abs() < 1e-9 && (got.1 - want.1).abs() < 1e-9, "{got:?} vs {want:?}: {made}");
    }
    let mut s = shafts(4.0);
    let before = s.doc.to_json();
    let e = s.execute("solid.thread", &params(4.0)).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("leaves nothing to thread") && e.contains("(4 mm)"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

/// The refusals, each with its reason, leaving the design as it was: an offset below 0 (typed, or
/// an expression a parameter change makes negative, with one message), one as long as the face
/// or longer, one with a chamfered tip at its start, an `up_to` limit inside the offset, and an
/// offset on a taper pipe thread.
#[test]
fn an_offset_is_refused_with_its_reason() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Rod"}));
    let base = json!({"face": [5, 0, 15], "designation": "M10", "from": [0, 0, 30]});
    let with = |extra: Value| {
        let mut p = base.clone();
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        p
    };
    for (extra, reason) in [
        (json!({"offset": -1}), solidcraft_doc::THREAD_OFFSET_NEGATIVE),
        (json!({"offset": 30}), "leaves nothing to thread"),
        (json!({"offset": 31}), "leaves nothing to thread"),
        (json!({"offset": 2, "modeled": true, "tip": "start"}), solidcraft_doc::THREAD_OFFSET_WITH_TIP),
        (json!({"offset": 5, "up_to": {"origin": [0, 0, 27], "normal": [0, 0, 1]}}), "past its offset"),
    ] {
        let before = s.doc.to_json();
        let e = s.execute("solid.thread", &with(extra.clone())).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains(reason), "{extra}: {e}");
        assert_eq!(s.doc.to_json(), before, "{extra}");
    }
    // An expression: the same reason when a parameter change makes it negative.
    run(&mut s, "parameters.add", json!({"name": "lead_in", "expression": "2 mm"}));
    run(&mut s, "solid.thread", with(json!({"offset": "lead_in", "name": "Lead-in"})));
    let changed = s.execute("parameters.change", &json!({"name": "lead_in", "expression": "-1 mm"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).chain(changed.err().map(|e| e.to_string())).collect();
    assert!(errors.iter().any(|e| e.contains(solidcraft_doc::THREAD_OFFSET_NEGATIVE)), "{errors:?}");
    // A taper pipe thread's standard diameter is set at the pipe's end: no offset (cosmetic too).
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20.955 / 2.0, "height": 30, "body_name": "Pipe"}));
    let e = s.execute("solid.thread", &json!({"face": [20.955 / 2.0, 0, 15], "designation": "R 1/2", "offset": 2, "from": [0, 0, 30]}));
    let e = e.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("takes no offset"), "{e}");
}

/// An offset of 0 is no offset: the modelled body is the same to the byte, and the cosmetic thread
/// the same record. A thread saved without one has no `offset` key, as before this change.
#[test]
fn a_zero_offset_builds_exactly_what_no_offset_does() {
    let build = |modeled: bool, offset: Option<&str>| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Rod"}));
        let mut p = json!({"face": [5, 0, 15], "designation": "M10", "length": 15, "from": [0, 0, 30], "modeled": modeled});
        if let Some(o) = offset {
            p["offset"] = json!(o);
        }
        run(&mut s, "solid.thread", p);
        s
    };
    let bytes = |s: &Session| solidcraft_kernel::encode_native_body(&s.model.state().body("Rod").unwrap().body).unwrap();
    let (plain, zero) = (build(true, None), build(true, Some("0 mm")));
    assert!(bytes(&plain) == bytes(&zero), "a zero offset changed the modelled body");
    let (mut plain, mut zero) = (build(false, None), build(false, Some("0 mm")));
    assert_eq!(run(&mut plain, "model.threads", json!({})), run(&mut zero, "model.threads", json!({})));
    assert!(zero.doc.to_json().contains("\"offset\""), "the offset given is saved");
    assert!(!plain.doc.to_json().contains("\"offset\""), "a thread without an offset saves none");
}

/// A form's groove width at radius r between its root and crest: the pitch less the tooth, the
/// tooth `flat` wide at the crest radius `crest` and widening by tan a + tan b per unit of depth.
fn form_turn(p: f64, flat: f64, crest: f64, a: f64, b: f64, r0: f64, r1: f64, internal: bool) -> f64 {
    let t = a.to_radians().det_tan() + b.to_radians().det_tan();
    let n = 2000;
    let w = |r: f64| p - flat - (if internal { r - crest } else { crest - r }) * t;
    (0..n).map(|i| r0 + (r1 - r0) * (i as f64 + 0.5) / n as f64).map(|r| 2.0 * PI * r * w(r) * (r1 - r0) / n as f64).sum()
}

/// Every standard form cut into a shaft of its major diameter over six turns, right- and
/// left-handed: the groove takes 2π∫ r w(r) dr per turn (Pappus on the section, screw motion),
/// w from the standard's profile, from its external minor diameter to the shaft's surface. A
/// class makes the thread at the middle of the class: 1/4-20 UNC-2A's shaft is first set to the
/// middle of 2A's major diameter limits, the ring outside it removed too, and its groove is the
/// profile at the middle of 2A.
#[test]
fn every_form_cuts_its_standard_profile() {
    let inch = 25.4;
    // (series, designation, d, P, crest flat, flanks, external minor radius)
    let tr_ac = 0.25;
    let acme_a = 0.020 * inch;
    let t3 = 3f64.to_radians().det_tan() + 30f64.to_radians().det_tan();
    let t7 = 7f64.to_radians().det_tan() + 1.0;
    // 1/4-20 UNC-2A in ASME B1.1's 2A limits (inches: major diameter 0.2408 to 0.2489, pitch
    // diameter 0.2127 to 0.2164, minor diameter at most 0.1876): its crest at the middle of the
    // major diameter, the tooth half a pitch wide at the middle of the pitch diameter, and its root
    // at the largest minor diameter, which the basic root moved with the flanks would lie past.
    let (major_2a, pitch_2a) = ((0.2408 + 0.2489) / 2.0 * inch, (0.2127 + 0.2164) / 2.0 * inch);
    let flat_2a = 1.27 / 2.0 - (major_2a - pitch_2a) / 2.0 * 2.0 * 30f64.to_radians().det_tan();
    let cases = [
        ("unc", "1/4-20 UNC-2A", 6.35, 1.27, flat_2a, (30.0, 30.0), 0.1876 * inch / 2.0),
        ("unf", "#10-32 UNF", 4.826, inch / 32.0, inch / 256.0, (30.0, 30.0), 2.413 - 5.0 * (inch / 32.0) * 3f64.sqrt() / 16.0),
        ("trapezoidal", "Tr20x4", 20.0, 4.0, 2.0 * (1.0 - 15f64.to_radians().det_tan()), (15.0, 15.0), 10.0 - 2.0 - tr_ac),
        (
            "acme",
            "3/4-6 ACME",
            0.75 * inch,
            inch / 6.0,
            inch / 12.0 * (1.0 - 14.5f64.to_radians().det_tan()),
            (14.5, 14.5),
            0.375 * inch - inch / 12.0 - acme_a / 2.0,
        ),
        ("buttress_metric", "S20x4", 20.0, 4.0, (4.0 - 3.0 * t3) / 2.0, (3.0, 30.0), 10.0 - 0.86777 * 4.0),
        (
            "buttress_inch",
            "1.5-8 BUTT",
            1.5 * inch,
            inch / 8.0,
            (inch / 8.0 - 0.6 * inch / 8.0 * t7) / 2.0,
            (7.0, 45.0),
            // The external minor diameter Ks = D - 1.32542 p (handbook H28, figure XIV.1).
            0.75 * inch - 0.66271 * inch / 8.0,
        ),
    ];
    for (series, designation, d, p, flat, (a, b), r3) in cases {
        let mut volumes = Vec::new();
        for hand in ["right", "left"] {
            let mut s = Session::default();
            let len = 6.0 * p;
            run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": len, "body_name": "Shaft"}));
            let before = exact_volume(&s, "Shaft");
            let th = run(
                &mut s,
                "solid.thread",
                json!({"face": [d / 2.0, 0, len / 2.0], "series": series, "designation": designation, "hand": hand, "modeled": true}),
            );
            assert!(th["thread"].is_null(), "{th}");
            let st = s.model.state();
            assert!(st.body("Shaft").unwrap().body.validity().is_empty(), "{designation} {hand}");
            // The crest: the shaft's surface, or 2A's middle major diameter it is set to.
            let rc = if designation.ends_with("-2A") { major_2a / 2.0 } else { d / 2.0 };
            let want = PI * (d * d / 4.0 - rc * rc) * len + 6.0 * form_turn(p, flat, rc, a, b, r3, rc, false);
            let got = before - exact_volume(&s, "Shaft");
            assert!((got - want).abs() < want * 1e-4, "{designation} {hand}: removed {got}, the standard's profile {want}");
            volumes.push(got);
        }
        assert!((volumes[0] - volumes[1]).abs() < volumes[0] * 1e-5, "{designation}: right {} left {}", volumes[0], volumes[1]);
    }
}

/// A custom thread off the standards' lists is cut as a listed one is, its groove its profile's:
/// `Custom 10x1x90` on a 10 mm shaft six pitches long, ISO 68-1's basic profile at a 90° included
/// angle (H = P / (2 tan 45°) = 0.5 mm, the depth 5H/8 = 0.3125 mm, the root P/4 = 0.25 mm wide at
/// 4.6875 mm, the flanks 45°), takes six turns of 2π∫ r w(r) dr, w(r) = P/4 + 2 (r - 4.6875) from
/// the root to the shaft's surface (Pappus on the section, screw motion: 2π x 0.856527 mm³ =
/// 5.3817 mm³ a turn), right- or left-handed, and the shaft stays 10 mm over its crests.
#[test]
fn a_custom_v90_thread_is_cut_to_its_profile() {
    let (d, p, len) = (10.0, 1.0, 6.0);
    let root = d / 2.0 - 5.0 * 0.5 / 8.0;
    let turn = form_turn(p, p / 8.0, d / 2.0, 45.0, 45.0, root, d / 2.0, false);
    assert!((turn - 2.0 * PI * 0.8565266927).abs() < 1e-6, "{turn}");
    for hand in ["right", "left"] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": len, "body_name": "Shaft"}));
        let before = exact_volume(&s, "Shaft");
        let asked = json!({"face": [d / 2.0, 0, len / 2.0], "designation": "Custom 10x1x90", "hand": hand, "modeled": true});
        let made = run(&mut s, "solid.thread", asked);
        assert!(made["thread"].is_null() && made["warning"].is_null(), "{made}");
        assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty(), "{hand}");
        let (got, want) = (before - exact_volume(&s, "Shaft"), len / p * turn);
        assert!((got - want).abs() < want * 1e-4, "{hand}: removed {got}, the profile's {want}");
        assert!((over_crests(&s, "Shaft") - d).abs() < 1e-6, "{hand}: {}", over_crests(&s, "Shaft"));
    }
}

/// A cosmetic custom thread is listed with its designation as the thread service writes it,
/// whatever case and spacing it was given in (`custom tr 10 x 1.5`: `Custom Tr10x1.5`), of the
/// series custom, with no class, the hand and starts the command's; the design saves its series
/// and its designation as given, and reopens with the same thread. A Thread of the Custom series
/// with no designation is refused (it lists no sizes to fit the face from), and so is a custom
/// designation the service's rules reject, an angle over 90°, with the service's reason; the
/// design is left as it was.
#[test]
fn a_cosmetic_custom_thread_is_listed_with_its_designation() {
    use solidcraft_doc::thread_forms::{ThreadHand, ThreadItem};
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 12, "body_name": "Shaft"}));
    let before = s.doc.to_json();
    let asked = json!({"face": [5, 0, 6], "series": "custom", "designation": "custom tr 10 x 1.5", "hand": "left", "starts": 2});
    let reply = run(&mut s, "solid.thread", asked);
    assert_eq!((&reply["thread"]["designation"], &reply["thread"]["series"]), (&json!("Custom Tr10x1.5"), &json!("custom")), "{reply}");
    let listed = |s: &Session| {
        let state = s.model.state();
        let t = &state.threads[0];
        assert_eq!((t.designation.as_str(), t.series, t.class.as_deref()), ("Custom Tr10x1.5", ThreadItem::Custom, None));
        assert_eq!((t.major_diameter, t.pitch, t.internal, t.hand, t.starts), (10.0, 1.5, false, ThreadHand::Left, 2));
    };
    listed(&s);
    let saved = s.doc.to_json();
    let value: Value = serde_json::from_str(&saved).unwrap();
    let feature = value["features"].as_array().unwrap().last().unwrap();
    assert_eq!((&feature["series"], &feature["designation"]), (&json!("custom"), &json!("custom tr 10 x 1.5")));
    listed(&Session::new(solidcraft_doc::Document::from_json(&saved).unwrap()));
    let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
    let e = s.execute("solid.thread", &json!({"face": [5, 0, 6], "series": "custom"})).unwrap_err().to_string();
    assert!(e.contains("a custom thread needs its profile, diameter and pitch"), "{e}");
    let why = solidcraft_doc::read_thread("Custom 10x1x95").unwrap_err();
    assert!(why.contains("angle"), "{why}");
    for modeled in [false, true] {
        let asked = json!({"face": [5, 0, 6], "designation": "Custom 10x1x95", "modeled": modeled});
        let e = s.execute("solid.thread", &asked).unwrap_err().to_string();
        assert!(e.contains(&why), "modelled {modeled}: {e}");
    }
    assert_eq!(s.doc.to_json(), before);
}

/// A tapped hole takes a custom thread too, drilled to its internal thread's basic minor diameter,
/// as no drill table has it: `Custom 10x1x90`'s D1 = d - 2 x 5H/8 = 10 - 2 x 0.3125 = 9.375 mm (H
/// = P / (2 tan 45°) = 0.5 mm), the hole going through the 10 mm plate at that size. The drilled
/// hole is the internal thread's minor diameter: with no class a tapped hole takes a drill from the
/// basic minor diameter to the standard's drill, here both 9.375 mm, so that drill is accepted and
/// one either side of it (9.3 mm, 9.4 mm) refused naming the range; the hole lists the thread as the
/// service writes it, of the series custom.
#[test]
fn a_tapped_hole_takes_a_custom_thread_drilled_to_its_basic_minor_diameter() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
    let before = s.doc.to_json();
    let made = run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "thread": "Custom 10x1x90"}));
    let solidcraft_doc::FeatureKind::Hole { diameter, thread, .. } = &s.doc.feature(made["feature"].as_u64().unwrap()).unwrap().kind else {
        panic!("expected a hole");
    };
    assert_eq!(thread.as_deref(), Some("Custom 10x1x90"));
    let drill = s.doc.eval(diameter, solidcraft_doc::expr::Kind::Length).unwrap();
    assert!((drill - 9.375).abs() < 1e-9, "the basic minor diameter: {drill}");
    let through = 20.0 * 20.0 * 10.0 - PI * (9.375f64 / 2.0).det_powi(2) * 10.0;
    assert!((exact_volume(&s, "Plate") - through).abs() < 1e-3, "{}", exact_volume(&s, "Plate"));
    let state = s.model.state();
    let t = &state.threads[0];
    assert_eq!((t.designation.as_str(), t.series, t.internal), ("Custom 10x1x90", ThreadItem::Custom, true));
    assert!((t.major_diameter - 10.0).abs() < 1e-12 && (t.pitch - 1.0).abs() < 1e-12, "{t:?}");
    for (drill, accepted) in [(9.375, true), (9.4, false), (9.3, false)] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
        let asked = json!({"position": [10, 10, 10], "direction": [0, 0, -1], "thread": "Custom 10x1x90", "diameter": drill});
        match s.execute("solid.hole", &asked) {
            Ok(_) => assert!(accepted, "{drill} mm was taken"),
            Err(e) => assert!(!accepted && e.to_string().contains("from 9.375 to 9.375 mm"), "{drill} mm: {e}"),
        }
    }
}

/// A left-handed groove turns the other way: on the helix z = P θ / 2π (right-handed) the shaft
/// is cut once a turn, on z = -P θ / 2π it is cut all along. Both: a right- and a left-handed
/// groove, crossing.
#[test]
fn a_left_handed_thread_turns_the_other_way() {
    let (d, p, len) = (10.0, 1.5, 9.0);
    let r = (d / 2.0 + d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0) / 2.0;
    let on = |s: &Session, sign: f64| -> usize {
        let st = s.model.state();
        let body = &st.body("Shaft").unwrap().body;
        // Along each helix sense from every groove point on the z = 4.5 circle, count how often
        // the line stays in the groove: a groove lies on one of them.
        (0..36)
            .filter(|i| {
                let a0 = *i as f64 * 10f64.to_radians();
                let z0 = 4.5;
                let probe = |a: f64| Vec3::new(r * (a0 + a).det_cos(), r * (a0 + a).det_sin(), z0 + sign * p * a / std::f64::consts::TAU);
                body.classify_point(probe(0.0)).unwrap() == solidcraft_kernel::PointClass::Outside
                    && (1..12).all(|k| body.classify_point(probe(k as f64 * 0.5)).unwrap() == solidcraft_kernel::PointClass::Outside)
            })
            .count()
    };
    let mut volumes = Vec::new();
    for hand in ["right", "left", "both"] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": len, "body_name": "Shaft"}));
        let before = exact_volume(&s, "Shaft");
        run(&mut s, "solid.thread", json!({"face": [5, 0, 4.5], "designation": "M10", "hand": hand, "modeled": true}));
        assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty(), "{hand}");
        let (right, left) = (on(&s, 1.0), on(&s, -1.0));
        match hand {
            "right" => assert!(right > 0 && left == 0, "right: {right} {left}"),
            "left" => assert!(left > 0 && right == 0, "left: {right} {left}"),
            _ => assert!(left > 0 && right > 0, "both: {right} {left}"),
        }
        volumes.push(before - exact_volume(&s, "Shaft"));
    }
    let want = 6.0 * ext_turn(d, p, d / 2.0);
    assert!((volumes[0] - want).abs() < want * 1e-4 && (volumes[1] - want).abs() < want * 1e-4, "{volumes:?} vs {want}");
    // Crossing, the two grooves share some of their volume.
    assert!(volumes[2] > want * 1.2 && volumes[2] < 2.0 * want, "{volumes:?}");
}

/// A left-hand thread and tapped hole saved by v0.24.0 (format 39, `handedness: "left"`) open
/// left-handed; a tapped hole takes `hand` like a thread, never `both`, and only with a thread.
#[test]
fn a_format_39_left_hand_thread_and_tapped_hole_open_left_handed() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 12, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [20, 30, 12], "thread": "M6", "depth": 8, "hand": "left"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 9, "base": [80, 0, 0], "body_name": "Shaft", "operation": "new"}));
    run(&mut s, "solid.thread", json!({"face": [85, 0, 4.5], "designation": "M10", "hand": "left"}));
    let hands = |s: &Session| -> Vec<solidcraft_doc::thread_forms::ThreadHand> { s.model.state().threads.iter().map(|t| t.hand).collect() };
    let left = solidcraft_doc::thread_forms::ThreadHand::Left;
    assert_eq!(hands(&s), [left, left]);
    // What format 39 wrote: the direction as `handedness`, no pending changes.
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    v["format"] = json!("solidcraft/39");
    v.as_object_mut().unwrap().remove("format_pending");
    for f in v["features"].as_array_mut().unwrap() {
        if let Some(h) = f.as_object_mut().unwrap().remove("hand") {
            f["handedness"] = h;
        }
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    assert_eq!(hands(&reopened), [left, left]);
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 12}));
    for (params, why) in [
        (json!({"position": [20, 30, 12], "thread": "M6", "depth": 8, "hand": "both"}), "unknown hand"),
        (json!({"position": [20, 30, 12], "depth": 8, "hand": "left"}), "needs `thread`"),
    ] {
        let err = s.execute("solid.hole", &params).unwrap_err().to_string();
        assert!(err.contains(why), "{err}");
    }
}

/// A tapped hole saves its thread's tolerance class (#16336) as given, only with a thread that takes
/// it; an edit that doesn't give one keeps it while the thread still takes it, and drops it when the
/// thread changes to one that doesn't. A hole without a class saves no key, and a hand-edited class
/// the thread doesn't take fails the hole with the reason. The class changes no geometry.
#[test]
fn a_tapped_holes_class_is_saved_and_kept_through_an_edit() {
    let class_of = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Hole { thread_class, .. } => thread_class.clone(),
        _ => panic!("expected a hole"),
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 12, "body_name": "Plate"}));
    let plain = json!({"position": [20, 30, 12], "thread": "M8", "depth": 10});
    let hole = run(&mut s, "solid.hole", plain.clone())["feature"].as_u64().unwrap();
    assert!(!s.doc.to_json().contains("thread_class"), "no class, no key: older designs read the same");
    let untouched = volume(&mut s, "Plate");
    let classed = json!({"position": [20, 30, 12], "thread": "M8", "depth": 10, "thread_class": "6H"});
    run(&mut s, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": classed}));
    assert_eq!(class_of(&s, hole).as_deref(), Some("6H"));
    assert!(s.doc.to_json().contains(r#""thread_class": "6H""#), "saved as given (the design file is pretty-printed)");
    assert!((volume(&mut s, "Plate") - untouched).abs() < 1e-6, "the class changes no geometry");
    // The Hole window sends no class: an edit without one keeps it while the thread takes it.
    let deeper = json!({"position": [20, 30, 12], "thread": "M8", "depth": 11});
    run(&mut s, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": deeper}));
    assert_eq!(class_of(&s, hole).as_deref(), Some("6H"), "kept through an edit");
    let unified = json!({"position": [20, 30, 12], "thread": "1/4-20 UNC", "depth": 11});
    run(&mut s, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": unified}));
    assert_eq!(class_of(&s, hole), None, "a 1/4-20 UNC hole doesn't take 6H: dropped with the size");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    for (params, why) in [
        (json!({"position": [40, 30, 12], "depth": 10, "diameter": 6, "thread_class": "6H"}), "`thread_class` needs `thread` (a tapped hole)"),
        (json!({"position": [40, 30, 12], "depth": 10, "thread": "M8", "thread_class": "6g"}), "an ISO metric tapped hole's class is"),
        // The class goes in `thread_class`, not after the hole's thread size (as before).
        (json!({"position": [40, 30, 12], "depth": 10, "thread": "M8-6H"}), "unknown tapped thread `M8-6H`"),
        (json!({"position": [40, 30, 12], "depth": 10, "thread": "1/4-20 UNC", "thread_class": "2A"}), "class is 1B, 2B or 3B"),
        // ISO 228-1 gives a G hole one tolerance, with no class letter: `internal`.
        (json!({"position": [40, 30, 12], "depth": 10, "thread": "G 1/4", "thread_class": "2B"}), "`G 1/4` in a hole takes class internal, not 2B"),
    ] {
        let err = s.execute("solid.hole", &params).unwrap_err().to_string();
        assert!(err.contains(why), "{params}: {err}");
    }
    // A hand-edited class the thread doesn't take fails the hole, saying why.
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let saved = v["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == json!(hole)).unwrap();
    saved["thread_class"] = json!("6H");
    let edited = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    let failed: Vec<&String> = edited.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(failed.iter().any(|e| e.contains("a Unified tapped hole's class is 1B, 2B or 3B")), "{failed:?}");
}

/// An edit that gives a tapped hole no class keeps its class (#16336) by the size the hole's
/// `thread` comes to, a text parameter evaluated as the hole reads it: M8 6H edited to a parameter
/// that comes to M10 keeps 6H, and to one that comes to 1/4-20 UNC drops it. A class the edit
/// gives is the hole's, an empty one taking it off.
#[test]
fn a_tapped_holes_class_is_kept_through_an_edit_to_a_text_parameter() {
    let class_of = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Hole { thread_class, .. } => thread_class.clone(),
        _ => panic!("expected a hole"),
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "tap_size", "expression": "M10", "unit": "text"}));
    run(&mut s, "parameters.add", json!({"name": "inch_size", "expression": "1/4-20 UNC", "unit": "text"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 60, "height": 12, "body_name": "Plate"}));
    let classed = json!({"position": [20, 30, 12], "thread": "M8", "depth": 10, "thread_class": "6H"});
    let hole = run(&mut s, "solid.hole", classed)["feature"].as_u64().unwrap();
    let edit = |thread: &str, class: Option<&str>| {
        let mut params = json!({"position": [20, 30, 12], "thread": thread, "depth": 10});
        if let Some(class) = class {
            params["thread_class"] = json!(class);
        }
        json!({"feature": hole, "command": "solid.hole", "params": params})
    };
    run(&mut s, "timeline.redefine", edit("tap_size", None));
    assert_eq!(class_of(&s, hole).as_deref(), Some("6H"), "the parameter comes to M10, which takes 6H: kept");
    assert!((s.model.state().threads[0].major_diameter - 10.0).abs() < 1e-9, "tapped M10");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "M10 in 6H rebuilds");
    run(&mut s, "timeline.redefine", edit("tap_size", Some("")));
    assert_eq!(class_of(&s, hole), None, "an empty class takes it off");
    run(&mut s, "timeline.redefine", edit("tap_size", Some("6H")));
    assert_eq!(class_of(&s, hole).as_deref(), Some("6H"), "a class given is the hole's");
    run(&mut s, "timeline.redefine", edit("inch_size", None));
    assert_eq!(class_of(&s, hole), None, "the parameter comes to 1/4-20 UNC, which doesn't take 6H: dropped");
}

/// A Unified tapped hole's class is one the thread catalogue gives its size: 1/4-32 UNEF has 2B
/// and 3B but no 1B (ASME B1.1 gives classes 1A and 1B to UNC and UNF from 1/4 in only), 9/16-12
/// UNC has 1B, 2B and 3B. A class the catalogue does not give is refused naming the ones it does,
/// leaving the design as it was; one it gives is saved as given, and the design reopens cleanly.
#[test]
fn a_unified_tapped_hole_takes_the_classes_the_catalogue_gives_its_size() {
    let class_of = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Hole { thread_class, .. } => thread_class.clone(),
        k => panic!("{k:?}"),
    };
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 12, "body_name": "Plate"}));
    let before = s.doc.to_json();
    for (thread, class, offered) in [("1/4-32 UNEF", "1B", "2B or 3B"), ("1/4-32 UNEF", "2A", "2B or 3B"), ("9/16-12 UNC", "4B", "1B, 2B or 3B")] {
        let p = json!({"position": [15, 15, 12], "depth": 10, "thread": thread, "thread_class": class});
        let e = s.execute("solid.hole", &p).unwrap_err().to_string();
        assert!(e.contains(offered), "{thread} {class}: {e}");
        assert_eq!(e.contains("1B, 2B"), offered.starts_with("1B"), "{thread} {class}: only the classes the size has: {e}");
        assert_eq!(s.doc.to_json(), before, "{thread} {class}: refused, the design is unchanged");
    }
    for (x, thread, class) in [(15, "1/4-32 UNEF", "2B"), (30, "1/4-32 UNEF", "3B"), (45, "9/16-12 UNC", "1B")] {
        let p = json!({"position": [x, 15, 12], "depth": 10, "thread": thread, "thread_class": class});
        let id = run(&mut s, "solid.hole", p)["feature"].as_u64().unwrap();
        assert_eq!(class_of(&s, id).as_deref(), Some(class), "{thread}");
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(reopened.model.state().threads.len(), 3);
}

/// A trapezoidal nut: the groove from the drilled minor diameter D1 = d - P out to the
/// internal root D4 = d + 2 ac (ISO 2904), 2π∫ r w(r) dr per turn.
#[test]
fn an_internal_trapezoidal_thread_cuts_out_to_its_root() {
    let (d, p, ac) = (20.0, 4.0, 0.25);
    let d1 = d - p;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 6.0 * p, "body_name": "Nut"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": d1 / 2.0, "height": 6.0 * p + 2.0, "body_name": "Bore"}));
    run(&mut s, "solid.combine", json!({"target": "Nut", "tools": ["Bore"], "operation": "cut"}));
    let before = exact_volume(&s, "Nut");
    run(&mut s, "solid.thread", json!({"face": [d1 / 2.0, 0, 3.0 * p], "designation": "Tr20x4", "modeled": true}));
    let flat = p / 2.0 * (1.0 - 15f64.to_radians().det_tan());
    let want = 6.0 * form_turn(p, flat, d1 / 2.0, 15.0, 15.0, d1 / 2.0, d / 2.0 + ac, true);
    let got = before - exact_volume(&s, "Nut");
    assert!((got - want).abs() < want * 1e-4, "{got} vs {want}");
}

/// The square thread is a series of the thread service: the 22 sizes of one encyclopedia table,
/// 22 to 100 mm, each on ISO 2902's middle pitch for its diameter, Sq 40x7 among them. A size the
/// series has no row for (20x4, the older Thread tool's spelling) is refused as unknown.
#[test]
fn a_square_thread_is_the_square_series() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 20}));
    let e = s.execute("solid.thread", &json!({"face": [10, 0, 10], "series": "square", "designation": "20x4"})).err().map(|e| e.to_string());
    assert!(e.unwrap_or_default().contains("unknown thread `20x4`"));
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40}));
    let th = run(&mut s, "solid.thread", json!({"face": [20, 0, 20], "series": "square", "designation": "Sq 40x7"}));
    assert_eq!(th["thread"]["series"], "square", "{th}");
    assert!((th["thread"]["major_diameter"].as_f64().unwrap() - 40.0).abs() < 1e-9, "{th}");
    assert!((th["thread"]["pitch"].as_f64().unwrap() - 7.0).abs() < 1e-9, "{th}");
}

/// Ladder 06/008: n starts are n grooves of lead n P, each a turn's n-th further round: over the
/// same length they take n x L/(nP) turns, the volume of one start of that pitch, and do not
/// meet. A designation that gives the lead gives the starts.
#[test]
fn a_multi_start_thread_takes_the_volume_of_one_start() {
    let (d, p, len) = (10.0, 1.5, 30.0);
    let want = len / p * ext_turn(d, p, d / 2.0);
    for (starts, designation) in [(2, "M10"), (3, "M10"), (1, "M10xPh3P1.5")] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": len, "body_name": "Shaft"}));
        let before = exact_volume(&s, "Shaft");
        run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": designation, "starts": starts, "modeled": true}));
        let st = s.model.state();
        assert!(st.body("Shaft").unwrap().body.validity().is_empty(), "{designation} x{starts}");
        let got = before - exact_volume(&s, "Shaft");
        assert!((got - want).abs() < want * 1e-4, "{designation} x{starts}: removed {got}, one start {want}");
    }
    // The cosmetic thread says it: two starts, lead 3.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 40}));
    let th = run(&mut s, "solid.thread", json!({"face": [20, 0, 20], "designation": "Tr40x14(P7)"}));
    assert_eq!(th["thread"]["designation"], "Tr40x14(P7)", "{th}");
    assert_eq!(th["thread"]["starts"], 2, "{th}");
    let e = s.execute("solid.thread", &json!({"face": [20, 0, 20], "designation": "Tr40x14(P7)", "starts": 3})).err().map(|e| e.to_string());
    assert!(e.unwrap_or_default().contains("has 2 start(s), not 3"));
}

/// The stock's volume after a modelled M10 thread, over sections z0..z1 whose outer radius is
/// `rmax(z)`: 2π∫∫ r m(r) dr dz, m the material fraction per pitch (1 under the root, 1 - w/P
/// in the groove's band). The groove's screw motion holds every meridian half-plane alike, and
/// an axisymmetric cut after it (a chamfer) only lowers rmax.
fn m10_stock(z0: f64, z1: f64, rmax: impl Fn(f64) -> f64) -> f64 {
    let (d, p) = (10.0, 1.5);
    let root = d / 2.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    let t = (PI / 6.0).det_tan();
    // ∫_0^R r m(r) dr in closed form: R²/2 to the root, then m = a + b r (1 - (P/4 + 2 (r - root)
    // tan 30°)/P) beyond it.
    let ring = |rr: f64| {
        let inner = rr.min(root);
        let mut v = inner * inner / 2.0;
        if rr > root {
            let (a, b) = (1.0 - 0.25 + 2.0 * root * t / p, -2.0 * t / p);
            let f = |r: f64| a * r * r / 2.0 + b * r * r * r / 3.0;
            v += f(rr) - f(root);
        }
        v
    };
    let n = 20000;
    (0..n).map(|i| z0 + (z1 - z0) * (i as f64 + 0.5) / n as f64).map(|z| 2.0 * PI * ring(rmax(z)) * (z1 - z0) / n as f64).sum()
}

/// ISO 4753's chamfered end on both free ends of an M10 stud: a 45° cone down to the external
/// minor diameter d3 (ISO 724); the volume as the stock's chamfered section
/// with the thread's material fraction (as ladder 06/006). d3 lies below the modelled root, so
/// each end face is the whole disk of d3, with the cone a whole ring around it, not pinched
/// where the groove reaches the end. In a hole the tip is the entry's countersink: an M10 through
/// a plate opens at each free end in a cone 45° to its axis. A thread ISO 4753 does not cover goes
/// as far past its root in proportion to its depth as ISO 4753's default does on an ISO metric
/// shaft (ISO 724: d - d3 = 1.226869 P against d - d1 = 1.082532 P): Tr20x4's depth, 2.25 mm (ISO
/// 2904: h3 = P/2 + ac, ac 0.25 mm at a 4 mm pitch), takes 2.55 mm, so each end is the whole disk
/// of 20 - 2 x 2.55 = 14.9 mm inside its 15.5 mm root, as each is of 15 mm with 2.5 mm given.
#[test]
fn a_chamfered_tip_tapers_the_last_teeth() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Stud"}));
    run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": "M10", "tip": "both", "modeled": true}));
    let st = s.model.state();
    let stud = &st.body("Stud").unwrap().body;
    assert!(stud.validity().is_empty());
    let rf = 5.0 - 17.0 / 24.0 * 1.5 * 3f64.sqrt() / 2.0;
    let ends: Vec<f64> =
        stud.faces(1e-4).unwrap().into_iter().filter(|f| f.plane_normal.is_some_and(|n| n.z.abs() > 0.999)).map(|f| f.area).collect();
    assert_eq!(ends.len(), 2);
    for a in ends {
        assert!((a - PI * rf * rf).abs() < 1e-3 * a, "each end is a whole disk of d3: {a} vs {}", PI * rf * rf);
    }
    let want = m10_stock(0.0, 30.0, |z| 5f64.min(rf + z).min(rf + 30.0 - z));
    let got = exact_volume(&s, "Stud");
    assert!((got - want).abs() < want * 1e-4, "{got} vs {want}");
    // 30° to the axis and 0.5 mm deep, at the one free end of a shaft on a collar.
    let mut s = shaft_on_collar();
    run(
        &mut s,
        "solid.thread",
        json!({"face": [5, 0, 25], "designation": "M10", "tip": "both", "chamfer_angle": "30 deg", "chamfer_depth": 0.5, "modeled": true}),
    );
    let rf = 4.5;
    let slope = 30f64.to_radians().det_tan();
    let want = PI * 64.0 * 10.0 + m10_stock(10.0, 35.0, |z| 5f64.min(rf + (35.0 - z) * slope));
    let got = exact_volume(&s, "Part");
    assert!((got - want).abs() < want * 1e-4, "{got} vs {want}");
    // An internal thread's tip is its hole's countersunk entry: a cone about the axis at each end.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Nut"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "diameter": 8.5}));
    run(&mut s, "solid.thread", json!({"face": [4.25, 0, 5], "designation": "M10", "tip": "both", "modeled": true}));
    let st = s.model.state();
    let nut = &st.body("Nut").unwrap().body;
    assert!(nut.validity().is_empty());
    let cones: Vec<f64> = (0..nut.face_count())
        .filter_map(|f| match solidcraft_kernel::face_surface(nut, f) {
            Some(solidcraft_kernel::FaceSurface::Cone { axis, half_angle, .. }) if axis.z.abs() > 1.0 - 1e-9 => Some(half_angle),
            _ => None,
        })
        .collect();
    assert!(cones.len() >= 2 && cones.iter().all(|a| (a - PI / 4.0).abs() < 1e-9), "a 45° countersink at each end: {cones:?}");
    // ISO 4753 is for ISO metric threads: another series goes as far past its root in proportion
    // to its depth, or as deep as its chamfer depth says.
    let in_proportion = 2.25 * 1.226869 / 1.082532;
    for depth in [None, Some(2.5)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "body_name": "Screw"}));
        let mut ask = json!({"face": [10, 0, 20], "designation": "Tr20x4", "tip": "both", "modeled": true});
        if let Some(depth) = depth {
            ask["chamfer_depth"] = json!(depth);
        }
        run(&mut s, "solid.thread", ask);
        let st = s.model.state();
        let screw = &st.body("Screw").unwrap().body;
        assert!(screw.validity().is_empty(), "{depth:?}");
        let rf = 10.0 - depth.unwrap_or(in_proportion);
        let ends: Vec<f64> =
            screw.faces(1e-4).unwrap().into_iter().filter(|f| f.plane_normal.is_some_and(|n| n.z.abs() > 0.999)).map(|f| f.area).collect();
        assert_eq!(ends.len(), 2, "{depth:?}");
        for a in ends {
            assert!((a - PI * rf * rf).abs() < 1e-3 * a, "{depth:?}: each end is a whole disk of d_f: {a} vs {}", PI * rf * rf);
        }
    }
}

/// The M10 groove stays outside radius 4 mm (basic root radius 4.188 mm). A 1.5 mm
/// chamfer at 45° leaves radius 3.75 mm a quarter millimetre in from the far end.
/// Only the far probe should therefore be outside, in either direction.
#[test]
fn thread_end_chamfer_follows_the_start_side_and_survives_reopen() {
    use solidcraft_kernel::PointClass;
    for (from, start, far, modeled, offset) in [(0, 0.25, 9.75, false, 0), (10, 9.75, 0.25, false, 2), (10, 9.75, 0.25, true, 0)] {
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Stud"}));
        run(
            &mut s,
            "solid.thread",
            json!({
                "face": [5, 0, 5], "designation": "M10", "from": [5, 0, from], "offset": offset,
                "tip": "end", "chamfer_depth": 1.5, "chamfer_angle": "45 deg", "modeled": modeled
            }),
        );
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        for session in [&s, &reopened] {
            let state = session.model.state();
            let body = &state.body("Stud").unwrap().body;
            assert!(body.validity().is_empty());
            assert_eq!(body.classify_point(Vec3::new(4.0, 0.0, start)).unwrap(), PointClass::Inside);
            assert_eq!(body.classify_point(Vec3::new(4.0, 0.0, far)).unwrap(), PointClass::Outside);
        }
    }
}

/// A thread starting at the free top stops inside the shaft or at the collar.
/// Neither case may silently fall back to chamfering the start.
#[test]
fn thread_end_chamfer_requires_a_free_far_end() {
    for (length, modeled) in [(10, false), (25, true)] {
        let mut s = shaft_on_collar();
        let before = s.doc.to_json();
        let p = json!({"face": [5, 0, 25], "designation": "M10", "from": [5, 0, 35], "length": length, "modeled": modeled, "tip": "end"});
        let err = s.execute("solid.thread", &p).unwrap_err().to_string();
        assert!(err.contains("far end of the thread is not a free end"), "{err}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// `tip: start` chamfers only the end the thread starts from: on a stud started from its top, the
/// top is chamfered down to d3 and the bottom stays as cut. A start against a shoulder is no free
/// end and is refused; `both` there chamfers the one free end.
#[test]
fn a_tip_at_the_start_chamfers_only_that_end() {
    let rf = 5.0 - 17.0 / 24.0 * 1.5 * 3f64.sqrt() / 2.0;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "Stud"}));
    run(&mut s, "solid.thread", json!({"face": [5, 0, 15], "designation": "M10", "tip": "start", "from": [5, 0, 30], "modeled": true}));
    assert!(s.model.state().body("Stud").unwrap().body.validity().is_empty());
    let want = m10_stock(0.0, 30.0, |z| 5f64.min(rf + 30.0 - z));
    let got = exact_volume(&s, "Stud");
    assert!((got - want).abs() < want * 1e-4, "{got} vs {want}");
    let mut s = shaft_on_collar();
    let e = s.execute("solid.thread", &json!({"face": [5, 0, 25], "designation": "M10", "tip": "start", "from": [5, 0, 10], "modeled": true}));
    assert!(e.err().map(|e| e.to_string()).unwrap_or_default().contains("not a free end"));
    run(&mut s, "solid.thread", json!({"face": [5, 0, 25], "designation": "M10", "tip": "both", "from": [5, 0, 10], "modeled": true}));
    let e = s.execute("solid.thread", &json!({"face": [5, 0, 25], "designation": "M10", "tip": "chamfer", "modeled": true}));
    assert!(e.err().map(|e| e.to_string()).unwrap_or_default().contains("now `both`"));
}

/// #15319: a modelled M12 thread in a 12 mm hole through a plate, its start chamfered 15 deg to
/// the axis and 2 mm deep, was refused as "a chamfered tip is for an external thread". An internal
/// thread's chamfered tip is its hole's countersunk entry: one cone about the hole's axis at
/// 15 deg, at the end the thread starts from (the top), which takes material away.
#[test]
fn a_chamfered_start_of_a_thread_in_a_through_hole_countersinks_its_entry() {
    let plate = |tip: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"diameter": 12, "height": 20, "base": [20, 20, 0], "operation": "cut", "targets": ["Plate"]}));
        let mut ask = json!({"face": [26, 20, 10], "from": [26, 20, 20], "designation": "M12", "modeled": true});
        ask.as_object_mut().unwrap().extend(tip.as_object().unwrap().clone());
        run(&mut s, "solid.thread", ask);
        s
    };
    let plain = exact_volume(&plate(json!({})), "Plate");
    let s = plate(json!({"tip": "start", "chamfer_angle": "15", "chamfer_depth": "2"}));
    let st = s.model.state();
    let body = &st.body("Plate").unwrap().body;
    assert!(body.validity().is_empty(), "{:?}", body.validity());
    assert_eq!(body.shell_count(), 1);
    let faces = body.faces(1e-4).unwrap();
    let cones: Vec<(f64, f64)> = faces
        .iter()
        .filter_map(|f| match solidcraft_kernel::face_surface(body, f.index) {
            Some(solidcraft_kernel::FaceSurface::Cone { axis, half_angle, .. }) if axis.z.abs() > 1.0 - 1e-9 => Some((half_angle, f.centroid.z)),
            _ => None,
        })
        .collect();
    assert!(
        !cones.is_empty() && cones.iter().all(|&(a, z)| (a - 15f64.to_radians()).abs() < 1e-9 && z > 10.0),
        "a 15 deg entry at the top: {cones:?}"
    );
    let chamfered = exact_volume(&s, "Plate");
    // At most the whole cone: from the minor radius (D1 = 12 - 1.082532 x 1.75) out 2 mm, 2 / tan 15 deg deep.
    let (r, h) = ((12.0 - 1.082532 * 1.75) / 2.0, 2.0 / 15f64.to_radians().det_tan());
    let cone = PI * h / 3.0 * (r * r + r * (r + 2.0) + (r + 2.0) * (r + 2.0));
    assert!(chamfered < plain && plain - chamfered < cone, "the countersink takes material away: {chamfered} vs {plain}, at most {cone}");
}

/// M10's groove section moved `d` out from the axis, clipped at the shaft's radius 5: the cut per
/// radian of turn, ∫ r w(r - d) dr from its moved root out to 5 (w the section's own width at
/// its radius, P/4 + 2 (ρ - root) tan 30°). A cubic in d until the root reaches the surface.
fn m10_cut_per_radian(d: f64) -> f64 {
    let p = 1.5;
    let root = 5.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    let q1 = 2.0 * (PI / 6.0).det_tan();
    let q0 = p / 4.0 - q1 * root - q1 * d;
    let a = root + d;
    if a >= 5.0 {
        return 0.0;
    }
    let f = |r: f64| q0 * r * r / 2.0 + q1 * r * r * r / 3.0;
    f(5.0) - f(a)
}

/// The mean cut per radian over a runout whose offset runs linearly 0..h: Simpson on the cubic up
/// to where the root leaves the shaft (exact), nothing beyond.
fn m10_runout_mean(h: f64) -> f64 {
    let p = 1.5;
    let top = 5.0 * p * 3f64.sqrt() / 16.0;
    let n = 64;
    let step = top / n as f64;
    let simpson: f64 = (0..n)
        .map(|i| {
            let (a, b) = (i as f64 * step, (i + 1) as f64 * step);
            (m10_cut_per_radian(a) + 4.0 * m10_cut_per_radian((a + b) / 2.0) + m10_cut_per_radian(b)) * step / 6.0
        })
        .sum();
    simpson / h
}

/// ISO 3508 runouts on a shaft between two collars: the thread starts at the lower collar and
/// its inner end fades out over 1.25 P (short) or 2.5 P (standard) before the upper one, its
/// section moving out past the surface as it turns, reaching nothing where its section clears the
/// collar. The cut is the integral over the turn of the clipped section's 2π∫ r dA (Pappus with
/// the section moving): full turns at f(0), the runout at the mean of f over the offsets it
/// passes. It stops clear of the upper collar by the section's widest half width ([`ext_half_width`],
/// at its reach past the surface). A fade shorter than a turn is cut too; the start never fades
/// (`ease_in` is refused).
#[test]
fn a_runout_fades_the_groove_out_before_the_shoulder() {
    let (p, w) = (1.5, ext_half_width(10.0, 1.5));
    let root = 5.0 - 5.0 * p * 3f64.sqrt() / 16.0;
    let h = 5.0 - root + 0.05 * p;
    // Trimmed at the bottom collar's plane, stopped clear of the top one for its runout.
    let turns = (35.0 - 10.0 - w) / p;
    for (ease, r_out) in [(json!("short"), 1.25), (json!("standard"), 2.5), (json!("1 mm"), 1.0 / 1.5)] {
        let mut s = shaft_on_collar();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 35], "radius": 8, "height": 10, "operation": "join", "targets": ["Part"]}));
        let before = exact_volume(&s, "Part");
        run(&mut s, "solid.thread", json!({"face": [5, 0, 20], "designation": "M10", "ease_out": ease, "from": [0, 0, 10], "modeled": true}));
        assert!(s.model.state().body("Part").unwrap().body.validity().is_empty(), "{ease}");
        let want = 2.0 * PI * (m10_cut_per_radian(0.0) * (turns - r_out) + r_out * m10_runout_mean(h));
        let got = before - exact_volume(&s, "Part");
        // Where the section moves, the sweep's walls lie within its tolerance (1e-4 P) of the
        // true surfaces, not on them: up to that times the walls (about 64 mm² a turn) of the
        // runout and of a turn more. Measured: 0.018 (short), 0.012 (standard), 0.011 mm³ (1
        // mm), not growing with the runout's length; full-depth turns are exact radially.
        let bound = 1e-4 * p * 64.0 * (r_out + 1.0);
        assert!((got - want).abs() < bound, "{ease}: {got} vs {want}");
    }
    // Longer runouts than the thread are refused, and so is a runout at the start.
    let mut s = shaft_on_collar();
    let e = s.execute("solid.thread", &json!({"face": [5, 0, 20], "designation": "M10", "ease_out": 30, "modeled": true}));
    assert!(e.err().map(|e| e.to_string()).unwrap_or_default().contains("longer than the thread"));
    let e = s.execute("solid.thread", &json!({"face": [5, 0, 20], "designation": "M10", "ease_in": "standard", "modeled": true}));
    assert!(e.err().map(|e| e.to_string()).unwrap_or_default().contains("`ease_in` is gone"));
}

#[cfg(feature = "solidcore")]
#[test]
fn a_saved_segmented_thread_flank_pick_does_not_select_a_different_face() {
    // Captured from the segmented build before continuous_flanks existed, including the old
    // groove-before-chamfer construction. Picks near both chamfered ends exercise its order.
    let cases = [
        ("none", vec![("F2:face:12", Vec3::new(4.7828951862188696, -0.0057530612776590315, 1.6606274291037717))]),
        (
            "both",
            vec![
                ("F2:face:41", Vec3::new(0.09242260275006192, 4.273234209721337, 0.23586874398281996)),
                ("F2:face:7", Vec3::new(0.9625365002593353, -4.6849682261915895, 6.262443362555148)),
                ("F2:face:51", Vec3::new(-0.0924226027501412, 4.273234209721336, 11.764131256017183)),
            ],
        ),
    ];
    for (tip, picks) in cases {
        let mut thread = json!({
            "designation": "M10x1.5", "face": [5, 0, 6], "face_names": ["F1:side"],
            "id": 2, "modeled": true, "name": "Thread1", "suppressed": false, "type": "thread"
        });
        if tip != "none" {
            thread["tip"] = json!(tip);
        }
        let mut saved: Value = serde_json::from_str(&solidcraft_doc::Document::default().to_json()).unwrap();
        saved["features"] = json!([
            {
                "axis": [0, 0, 1], "base": [0, 0, 0], "body_names": ["Shaft"], "height": "12",
                "id": 1, "name": "Cylinder1", "operation": "new_body", "param_names": ["d1", "d2"],
                "radius": "5", "suppressed": false, "type": "cylinder"
            }, thread
        ]);
        saved["next_id"] = json!(3);
        saved["params"] = json!([]);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        let check_picks = |session: &Session| {
            let rebuilt = session.model.state();
            let shaft = rebuilt.body("Shaft").unwrap();
            for (name, pick) in &picks {
                let (face, point) = solidcraft_doc::naming::face_on_body(shaft, name, *pick).unwrap();
                assert!(point.dist(*pick) < 0.01, "{tip}: {name} must stay on its original flank: {point:?}");
                assert!(
                    matches!(
                        shaft.body.record().faces[face].surface,
                        Surface::Spline { .. } | Surface::RationalSpline { .. } | Surface::Sweep { .. }
                    ),
                    "{tip}: {name} must not select a cylinder"
                );
            }
        };
        check_picks(&reopened);
        run(
            &mut reopened,
            "timeline.redefine",
            json!({
                "feature": 2, "command": "solid.thread",
                "params": {"face": [5, 0, 6], "designation": "M10x1.5", "modeled": true, "tip": tip}
            }),
        );
        assert!(matches!(reopened.doc.feature(2).unwrap().kind, solidcraft_doc::FeatureKind::Thread { continuous_flanks: false, .. }));
        check_picks(&reopened);
        let saved_again = solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap();
        assert!(matches!(saved_again.feature(2).unwrap().kind, solidcraft_doc::FeatureKind::Thread { continuous_flanks: false, .. }));
    }
}

#[cfg(feature = "solidcore")]
/// A modelled M10 thread keeps each flank as one B-spline face across all turns. Cylinder seams
/// must not split either flank into separate faces for selection, meshing or STEP export.
#[test]
fn a_modelled_thread_keeps_each_flank_as_one_face() {
    // Include a partial final turn and a chamfered stock: neither may fragment the flanks.
    for (height, tip) in [(12.0, "none"), (12.345, "none"), (12.345, "both")] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5.0, "height": height, "body_name": "Shaft"}));
        run(&mut s, "solid.thread", json!({"face": [5.0, 0, height / 2.0], "designation": "M10x1.5", "modeled": true, "tip": tip}));
        let st = s.model.state();
        let shaft = st.body("Shaft").unwrap();
        let body = &shaft.body;
        let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        let record = body.record();
        let flanks: Vec<usize> = record
            .faces
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                matches!(f.surface, Surface::Sweep { .. })
                    || (f.nurbs.is_none() && matches!(f.surface, Surface::Spline { .. } | Surface::RationalSpline { .. }))
            })
            .map(|(i, _)| i)
            .collect();
        assert_eq!(flanks.len(), 2, "one selectable face per flank, independent of the turn count");
        let names = solidcraft_doc::naming::face_names(shaft);
        let picks: Vec<_> = flanks
            .iter()
            .map(|&flank| {
                assert!(mesh.tri_face.iter().any(|f| *f as usize == flank), "flank {flank} must tessellate");
                (names[flank].clone(), solidcraft_doc::naming::face_spot(shaft, flank).unwrap().point)
            })
            .collect();
        // The named picks downstream face commands store must still find the same kind of face
        // after the history is serialized and rebuilt, including the reordered chamfer cuts.
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let rebuilt = reopened.model.state();
        let shaft = rebuilt.body("Shaft").unwrap();
        for (name, point) in picks {
            let (face, found) = solidcraft_doc::naming::face_on_body(shaft, &name, point).unwrap();
            assert!(found.dist(point) < 1e-6, "the saved flank pick must remain on its named face: {name}");
            assert!(matches!(
                shaft.body.record().faces[face].surface,
                Surface::Spline { .. } | Surface::RationalSpline { .. } | Surface::Sweep { .. }
            ));
        }
    }
}

#[cfg(feature = "solidcore")]
#[test]
fn offset_face_moves_a_named_m10_flank_and_reopens() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 6, "body_name": "Rod"}));
    run(&mut s, "solid.thread", json!({"face": [5, 0, 3], "designation": "M10", "modeled": true}));

    let state = s.model.state();
    let face = solidcraft_doc::naming::locate_one(&state, Some("Rod"), "F2:face:9").unwrap().face;
    let rod = &state.body("Rod").unwrap().body;
    assert!(matches!(rod.record().faces[face].surface, Surface::Sweep { .. }), "the replay picks an exact screw flank");
    let area = rod.face_area(face).unwrap().unwrap();
    let before = exact_volume(&s, "Rod");
    drop(state);

    run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": ["F2:face:9"], "distance": "-0.05"}));
    let after = exact_volume(&s, "Rod");
    let lost = before - after;
    // The initial rate of material removal is the area of the moved face. Curvature and the
    // movement of its meeting edges make the finite 0.05 mm step differ from this first-order value.
    let swept = 0.05 * area;
    assert!(lost > 0.0 && (lost - swept).abs() <= 0.05 * swept, "lost {lost} mm³, expected about {swept} mm³");

    let check_solid = |session: &Session, stage: &str| {
        let errors: Vec<_> = session.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        let state = session.model.state();
        let rod = &state.body("Rod").unwrap().body;
        let validity = rod.validity();
        assert!(validity.is_empty(), "{validity:?}");
        assert!(
            rod.record().faces.iter().any(|face| matches!(
                &face.surface,
                Surface::Sweep { definition } if definition.normal_offset.is_some_and(|offset| offset.distance.abs() == 0.05)
            )),
            "{stage}: the moved flank keeps its exact normal-offset definition"
        );
    };
    check_solid(&s, "after offset");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check_solid(&reopened, "after reopen");
    let reopened_volume = exact_volume(&reopened, "Rod");
    assert!((reopened_volume - after).abs() <= 1e-6 * after, "volume before and after reopening: {after}, {reopened_volume}");
}

#[cfg(feature = "solidcore")]
#[test]
fn a_thread_and_its_rounded_top_offset_and_reopen_as_one_solid() {
    check_rounded_thread_offset(-0.05);
}

#[cfg(feature = "solidcore")]
#[test]
fn an_outward_thread_offset_crosses_the_round_seam_and_reopens() {
    check_rounded_thread_offset(0.05);
}

#[cfg(feature = "solidcore")]
/// Move both flanks, the lands, the circular round and the flat top as one selection.
fn check_rounded_thread_offset(distance: f64) {
    use solidcraft_kernel::api::record::brep::{Loop, Surface};

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 15, "body_name": "Rod"}));
    run(&mut s, "solid.fillet", json!({"body": "Rod", "edges": [[10, 0, 15]], "radius": 2}));
    run(&mut s, "solid.thread", json!({"face": [10, 0, 7.5], "designation": "Custom 20x2.5x60", "modeled": true}));
    let before = exact_volume(&s, "Rod");
    let (picks, model_tolerance) = {
        let state = s.model.state();
        let body = state.body("Rod").unwrap();
        let bottom = solidcraft_doc::naming::locate_one(&state, Some("Rod"), "F1:bottom").unwrap().face;
        let picks: Vec<_> =
            solidcraft_doc::naming::face_names(body).iter().enumerate().filter(|(index, _)| *index != bottom).map(|(_, name)| name.clone()).collect();
        (picks, body.body.record().tolerance)
    };
    run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": picks, "distance": distance.to_string()}));
    let after = exact_volume(&s, "Rod");
    assert!((after - before) * distance > 0.0, "offset {distance}: volume {before} to {after}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_volume = exact_volume(&reopened, "Rod");
    assert!((reopened_volume - after).abs() <= 1e-6 * after, "volume {after} after reopen {reopened_volume}");
    for session in [&s, &reopened] {
        assert!(session.model.results.iter().all(|result| result.error.is_none()));
        let state = session.model.state();
        let rod = &state.body("Rod").unwrap().body;
        assert!(rod.validity().is_empty(), "{:?}", rod.validity());
        let record = rod.record();
        assert_eq!(record.shells.len(), 1);
        let offsets: Vec<_> = record
            .faces
            .iter()
            .filter_map(|face| match &face.surface {
                Surface::Sweep { definition } => definition.normal_offset.map(|offset| offset.distance),
                _ => None,
            })
            .collect();
        assert_eq!(offsets, [distance, distance]);
        let mut caps: Vec<_> = record
            .faces
            .iter()
            .filter_map(|face| match &face.surface {
                Surface::Plane { origin, u_axis, v_axis } => {
                    assert!(u_axis[2].abs() < 1e-12 && v_axis[2].abs() < 1e-12, "cap axes {u_axis:?}, {v_axis:?}");
                    Some((origin[2], face))
                }
                _ => None,
            })
            .collect();
        caps.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(caps.len(), 2);
        let top = 15.0 + distance;
        for ((height, face), expected) in caps.into_iter().zip([0.0, top]) {
            assert!((height - expected).abs() < 1e-8, "cap plane at {height}, expected {expected}");
            for boundary in &face.loops {
                let Loop::Edges { edges } = boundary else { panic!("expected an edge loop on the cap") };
                for edge in edges {
                    for index in record.edges[edge.edge as usize].vertices {
                        let vertex = &record.vertices[index as usize];
                        assert!(
                            (vertex.point[2] - height).abs() <= model_tolerance.min(vertex.tolerance),
                            "cap vertex {index} at {:?}, cap at {height}",
                            vertex.point
                        );
                    }
                }
            }
        }
        for vertex in &record.vertices {
            let tol = model_tolerance.min(vertex.tolerance);
            assert!((-tol..=top + tol).contains(&vertex.point[2]), "vertex {:?} outside the two caps", vertex.point);
        }
    }
}

#[cfg(feature = "solidcore")]
/// A rounded, threaded tool cuts through a sleeve flush with its top. The R2 tool
/// round meets that plane on a circle of radius 5 - 2, also after both move.
#[test]
fn the_rounded_thread_meets_the_offset_sleeve_cap_on_its_contact_circle() {
    use solidcraft_kernel::api::record::brep::{Curve, Loop, Surface, blend::BlendDefinition};

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 7.5, "body_name": "Rod"}));
    run(&mut s, "solid.fillet", json!({"body": "Rod", "edges": [[5, 0, 7.5]], "radius": 2}));
    run(&mut s, "solid.thread", json!({"face": [5, 0, 2.75], "designation": "Custom 10x2.5x60", "modeled": true}));
    run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 7.5, "body_name": "Sleeve"}));
    run(&mut s, "solid.fillet", json!({"body": "Sleeve", "edges": [[8, 0, 7.5]], "radius": 1}));
    run(&mut s, "solid.combine", json!({"target": "Sleeve", "tools": ["Rod"], "operation": "cut"}));

    let picks: Vec<_> = {
        let state = s.model.state();
        let sleeve = state.body("Sleeve").unwrap();
        let names = solidcraft_doc::naming::face_names(sleeve);
        sleeve
            .body
            .record()
            .faces
            .iter()
            .zip(names.iter())
            .filter_map(|(face, name)| {
                let selected = match &face.surface {
                    Surface::Plane { origin, .. } => origin[2] > 7.0,
                    Surface::Cylinder { radius, .. } => *radius < 6.0,
                    Surface::Blend { definition } => matches!(definition.as_ref(), BlendDefinition::ExactRound(r) if r.radius == 2.0),
                    Surface::Sweep { .. } => true,
                    _ => false,
                };
                selected.then_some(name.clone())
            })
            .collect()
    };
    run(&mut s, "solid.offset_face", json!({"body": "Sleeve", "faces": picks, "distance": "-0.10"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for model in [&s, &reopened] {
        assert!(model.model.results.iter().all(|feature| feature.error.is_none()));
        let state = model.model.state();
        let body = &state.body("Sleeve").unwrap().body;
        assert!(body.validity().is_empty());
        let record = body.record();
        let within = |a: f64, b: f64| (a - b).abs() <= record.tolerance;
        let upper = record.faces.iter().find(|f| matches!(&f.surface, Surface::Plane { origin, .. } if within(origin[2], 7.4))).unwrap();
        let [_, Loop::Edges { edges }] = upper.loops.as_slice() else { panic!("the sleeve cap must have an inner boundary") };
        assert!(!edges.is_empty());
        for use_ref in edges {
            let edge = &record.edges[use_ref.edge as usize];
            for v in edge.vertices {
                let [x, y, z] = record.vertices[v as usize].point;
                assert!(within(x.det_hypot(y), 3.0) && within(z, 7.4), "cap rim vertex at {x}, {y}, {z}");
            }
            let Curve::Circle { frame, radius } = &edge.curve else { panic!("the tangent rim must retain its circular curve") };
            assert!(within(*radius, 3.0) && within(frame.origin[0].det_hypot(frame.origin[1]), 0.0) && within(frame.origin[2], 7.4));
            assert!(within(frame.x_axis[2], 0.0) && within(frame.y_axis[2], 0.0));
        }
    }
}

#[cfg(feature = "solidcore")]
/// Offset Face moves a modelled thread's flank where the pieces of the thread's root cylinder have
/// axes a few roundings apart, instead of refusing it for "no certified bound" (#30105): on an M16
/// rod along Z, and on an M10 rod turned off the world axes, whose volume is the Z rod's.
#[test]
fn offset_face_moves_a_thread_flank_beside_root_pieces_a_few_roundings_apart() {
    // The rod's volume before and after the flank `face` moves by `distance`, and the flank's area.
    let moved = |rod: Value, pick: Value, designation: &str, face: &str, distance: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", rod);
        run(&mut s, "solid.thread", json!({"face": pick, "designation": designation, "modeled": true}));
        let state = s.model.state();
        let flank = solidcraft_doc::naming::locate_one(&state, Some("Rod"), face).unwrap().face;
        let body = &state.body("Rod").unwrap().body;
        assert!(matches!(body.record().faces[flank].surface, Surface::Sweep { .. }), "{face} is a flank of the groove");
        let area = body.face_area(flank).unwrap().unwrap();
        drop(state);
        let before = exact_volume(&s, "Rod");
        run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": [face], "distance": distance}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "{designation} {face}: {errors:?}");
        let validity = s.model.state().body("Rod").unwrap().body.validity();
        assert!(validity.is_empty(), "{designation} {face}: {validity:?}");
        (before, exact_volume(&s, "Rod"), area)
    };
    let m10 = |axis: Value, pick: Value| {
        let rod = json!({"radius": 5, "height": 6, "axis": axis, "body_name": "Rod"});
        moved(rod, pick, "M10", "F2:face:9", "-0.05").1
    };
    let along_z = m10(json!([0, 0, 1]), json!([5, 0, 3]));
    let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let tilted = m10(json!([0, 1, 1]), json!([5, half, half]));
    assert!((tilted - along_z).abs() <= 1e-6 * along_z, "{tilted} tilted, {along_z} along Z");

    let rod = json!({"radius": 8, "height": 30, "body_name": "Rod"});
    let (before, after, area) = moved(rod, json!([8, 0, 15]), "M16", "F2:face:20", "-0.1");
    // Moved by a small distance into the material, the flank takes its area times the distance.
    let (lost, swept) = (before - after, 0.1 * area);
    assert!((lost - swept).abs() <= 1e-3 * swept, "M16: {before} -> {after}, {swept} expected");
}

/// A pipe thread's profile for [`pipe_material`]: (flank half angle, thread height h, flat at crest
/// and root), each per the pitch: ISO 228-1/7-1 55° h 0.640327 P of H 0.960491 P (parallel) or
/// 0.960237 P (taper), ASME B1.20.1 60° h 0.8 P of H 0.866025 P. A parallel thread's h is the one
/// ISO 228-1's table gives, to 0.001 mm: 1.162 mm at 14 threads per inch, the pitch of the threads
/// here (0.640327 P is 1.1617 mm), as are its diameters, 20.955, 19.793 and 18.631 mm for 1/2.
fn pipe_profile(form: &str) -> (f64, f64, f64) {
    let (a, big_h, h) = match form {
        "bspp" | "rp" => (27.5f64, 0.960491, 1.162 / (25.4 / 14.0)),
        "bspt" => (27.5, 0.960237, 0.640327),
        _ => (30.0, 0.866025, 0.8),
    };
    (a.to_radians(), h, (big_h - h) * a.to_radians().det_tan())
}

/// The material a pipe thread leaves, over z0..z1, as 2π∫∫ r m dr dz with m the material
/// fraction per pitch at height y over the external thread's root, 1 - (P - flat - 2 y tan a)/P
/// (the tooth's width over the pitch), its major radius `crest(z)` (a taper's grows 1/32 per mm)
/// and the stock between `inner` and `outer`. External: full material under the root, the
/// envelope's cone taking all above the crest. Internal: the nut's teeth, crest at crest(z) - h,
/// nothing inside that (the tap's minor cone).
fn pipe_material(form: &str, p: f64, internal: bool, (z0, z1): (f64, f64), inner: f64, outer: f64, crest: impl Fn(f64) -> f64) -> f64 {
    let (a, h, flat) = pipe_profile(form);
    let (h, flat) = (h * p, flat * p);
    let tooth = |y: f64| ((p - flat) * p.recip() - 2.0 * y * a.det_tan() / p).clamp(0.0, 1.0);
    let (nz, nr) = (4000, 400);
    let mut v = 0.0;
    for i in 0..nz {
        let z = z0 + (z1 - z0) * (i as f64 + 0.5) / nz as f64;
        let rc = crest(z);
        let (root, top) = if internal { (rc, rc - h) } else { (rc - h, rc) };
        let mut ring = 0.0;
        // Exactly the full annuli, the band in fine steps.
        let (b0, b1) = (root.min(top).clamp(inner, outer), root.max(top).clamp(inner, outer));
        if internal {
            ring += (outer * outer - b1 * b1) / 2.0;
        } else {
            ring += (b0 * b0 - inner * inner) / 2.0;
        }
        for j in 0..nr {
            let r = b0 + (b1 - b0) * (j as f64 + 0.5) / nr as f64;
            let y = if internal { root - r } else { r - root };
            ring += r * tooth(y) * (b1 - b0) / nr as f64;
        }
        v += 2.0 * PI * ring * (z1 - z0) / nz as f64;
    }
    v
}

/// ISO 7-1 and ASME B1.20.1 taper threads, ISO 228-1 parallel: an R 1/2 and a 1/2-14 NPT on pipe
/// stubs of their pipes' outside diameters (21.3 mm, 0.840 in), an Rc 1/2 through a plate and a
/// G 1/2, each cut from the top across the whole face (a free end past each end, so every
/// meridian half-plane averages the same profile). The taper puts the external thread's gauge
/// diameter its gauge length in from the small end (R 1/2: 20.955 at 8.2 mm; NPT: E1 + h at L1)
/// and the internal one's at its face. A parallel thread's face is set to its size first (the Rp
/// hole to its minor diameter as ISO 7-1 tabulates it, 18.631 mm). A taper thread's crests are its
/// cones', which need material to cut: a shaft thinner than the pipe the thread is cut on is set
/// to that pipe first (a 1/2-14 NPT on a 20 mm shaft is cut as on its 0.840 in pipe), and a hole
/// wider than the thread's tap drill to that drill (the Rc hole drilled 18.4 mm is set to 17.806
/// mm, ISO 7-1's minor diameter its useful thread, 13.2 mm, in from its face), so that the tap's
/// minor cone forms every crest through the plate.
#[test]
fn pipe_threads_cut_their_standard_profiles_and_tapers() {
    let inch = 25.4;
    // (designation, form, internal, stock radius, the face's radius as the modelled thread sets it,
    // crest radius at z for a 12 mm stock threaded from z = 12)
    let r_half: f64 = 20.955 / 2.0 - 8.2 / 32.0;
    let npt_half: f64 = ((0.75843 + 0.32 / 16.0) + 0.8 / 14.0) * inch / 2.0 - 0.32 * inch / 32.0;
    // ISO 7-1's Rp, parallel and internal, in a hole drilled to its minor diameter.
    let rp_minor = 20.955 / 2.0 - 0.640327 * inch / 14.0;
    let cases: [(&str, &str, bool, f64, f64, Box<dyn Fn(f64) -> f64>); 6] = [
        ("R 1/2", "bspt", false, 10.65, 10.65, Box::new(move |z| r_half + (12.0 - z) / 32.0)),
        ("1/2-14 NPT", "npt", false, 0.42 * inch, 0.42 * inch, Box::new(move |z| npt_half + (12.0 - z) / 32.0)),
        ("1/2-14 NPT", "npt", false, 10.0, 0.42 * inch, Box::new(move |z| npt_half + (12.0 - z) / 32.0)),
        ("G 1/2", "bspp", false, 20.955 / 2.0, 20.955 / 2.0, Box::new(|_| 20.955 / 2.0)),
        ("Rc 1/2", "bspt", true, 9.2, 17.806 / 2.0, Box::new(|z| 20.955 / 2.0 - (12.0 - z) / 32.0)),
        ("Rp 1/2", "rp", true, rp_minor + 1e-4, 18.631 / 2.0, Box::new(|_| 20.955 / 2.0)),
    ];
    for (designation, form, internal, rs, set, crest) in cases {
        let stock = || {
            let mut s = Session::default();
            if internal {
                run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 12, "body_name": "Part"}));
                run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": rs, "height": 14, "body_name": "Bore"}));
                run(&mut s, "solid.combine", json!({"target": "Part", "tools": ["Bore"], "operation": "cut"}));
            } else {
                run(&mut s, "solid.cylinder", json!({"radius": rs, "height": 12, "body_name": "Part"}));
            }
            s
        };
        let face = [rs, 0.0, 6.0];
        let (mut s, mut cosmetic) = (stock(), stock());
        let out = run(&mut cosmetic, "solid.thread", json!({"face": face, "designation": designation, "from": [rs, 0, 12], "length": 12}));
        assert_eq!(out["thread"]["designation"], json!(designation));
        run(&mut s, "solid.thread", json!({"face": face, "designation": designation, "modeled": true, "from": [rs, 0, 12], "length": 12}));
        let st = s.model.state();
        assert!(st.body("Part").unwrap().body.validity().is_empty(), "{designation}");
        let p = inch / 14.0;
        let got = exact_volume(&s, "Part");
        let (want, stock) = if internal {
            let plate = 40.0 * 40.0 * 12.0;
            let ring = PI * (30.0 * 30.0 - set * set) * 12.0;
            // The stock as the thread sets it, as for a shaft below.
            (plate - PI * set * set * 12.0 - (ring - pipe_material(form, p, true, (0.0, 12.0), set, 30.0, &crest)), plate - PI * set * set * 12.0)
        } else {
            // The stock as the thread sets it: what the groove and the crest cone cut from.
            (pipe_material(form, p, false, (0.0, 12.0), 0.0, set, &crest), PI * set * set * 12.0)
        };
        // A parallel thread's meridians are alike exactly. A taper's section moves off the axis
        // as it turns, so the meridians differ; the averaged profile met the cut within 0.12 % of
        // the removed volume here (R 1/2 0.06 %, NPT 0.12 %).
        let tol = if matches!(form, "bspp" | "rp") { 1e-5 } else { 2e-3 };
        assert!((got - want).abs() < (stock - want).abs() * tol, "{designation}: {got} vs {want} (stock {stock})");
    }
}

/// A taper pipe thread's rules: it starts at a free end (not at a shoulder), ISO 7-1 names the
/// internal taper Rc and the external R (and Rp is internal only), a pipe thread has one start and
/// turns one way, and its chamfered tip is cut from the small end's major diameter, as deep as its
/// chamfer depth says or, given none, as far past its root in proportion to its depth as ISO
/// 4753's default goes on an ISO metric shaft.
#[test]
fn a_taper_pipe_thread_starts_at_a_free_end_and_is_named_for_its_side() {
    let part = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 16, "height": 10, "body_name": "Part"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 10], "radius": 10.65, "height": 25, "operation": "join", "targets": ["Part"]}));
        s
    };
    let mut s = part();
    let err = |s: &mut Session, p: Value| s.execute("solid.thread", &p).err().map(|e| e.to_string()).unwrap_or_default();
    let e = err(&mut s, json!({"face": [10.65, 0, 20], "designation": "R 1/2", "modeled": true, "from": [10.65, 0, 10]}));
    assert!(e.contains("starts at a free end"), "{e}");
    let e = err(&mut s, json!({"face": [10.65, 0, 20], "designation": "Rc 1/2", "modeled": true, "from": [10.65, 0, 35]}));
    assert!(e.contains("an external taper thread is R"), "{e}");
    let e = err(&mut s, json!({"face": [10.65, 0, 20], "designation": "R 1/2", "starts": 2, "modeled": true}));
    assert!(e.contains("one start"), "{e}");
    let e = err(&mut s, json!({"face": [10.65, 0, 20], "designation": "R 1/2", "hand": "both", "modeled": true, "from": [10.65, 0, 35]}));
    assert!(e.contains("turns one way"), "{e}");
    let e = err(&mut s, json!({"face": [10.65, 0, 20], "designation": "Rp 1/2", "modeled": true, "from": [10.65, 0, 35]}));
    assert!(e.contains("Rp is an internal thread"), "{e}");
    // ISO 4753's chamfered end is metric: a pipe thread's tip given no depth takes one in proportion
    // to its thread's depth.
    let mut tipped = part();
    run(
        &mut tipped,
        "solid.thread",
        json!({"face": [10.65, 0, 20], "designation": "R 1/2", "tip": "start", "modeled": true, "from": [10.65, 0, 35]}),
    );
    assert!(tipped.model.state().body("Part").unwrap().body.validity().is_empty());
    // From the free end it runs ISO 7-1's useful thread, 13.2 mm for R 1/2.
    let out = run(&mut s, "solid.thread", json!({"face": [10.65, 0, 20], "designation": "R 1/2", "from": [10.65, 0, 35]}));
    let t = &out["thread"];
    assert!((t["end"].as_f64().unwrap() - t["start"].as_f64().unwrap() - 13.2).abs() < 1e-9, "{t}");
    let mut plain = part();
    run(&mut plain, "solid.thread", json!({"face": [10.65, 0, 20], "designation": "R 1/2", "modeled": true, "from": [10.65, 0, 35]}));
    assert!(plain.model.state().body("Part").unwrap().body.validity().is_empty());
    // The chamfered tip of a taper thread: the cone reaches the small end's major diameter less
    // the depth, and cuts the first teeth.
    let p = 25.4 / 14.0;
    run(
        &mut s,
        "solid.thread",
        json!({"face": [10.65, 0, 20], "designation": "R 1/2", "modeled": true, "from": [10.65, 0, 35], "tip": "start", "chamfer_depth": 0.640327 * p}),
    );
    assert!(s.model.state().body("Part").unwrap().body.validity().is_empty());
    let (chamfered, threaded) = (exact_volume(&s, "Part"), exact_volume(&plain, "Part"));
    assert!(chamfered < threaded - 1e-3, "the tip cuts the first teeth: {chamfered} vs {threaded}");
    let by_default = exact_volume(&tipped, "Part");
    assert!(by_default < threaded - 1e-3, "given no depth too: {by_default} vs {threaded}");
}

/// A tapped hole's thread cut into its wall (`modeled`), as the thread feature cuts one: an M8
/// blind hole whose groove stops clear of the drill point's bottom, or fades out before it
/// (`ease_out`, ISO 3508), which leaves more of the wall than the full form there; an Rc 1/2
/// through a plate, drilled with the thread service's drill (the minor diameter at the taper's
/// small end) and cut to its taper; each a valid body that reopens the same.
#[test]
fn a_modelled_tapped_hole_stops_clear_of_its_bottom_or_fades_out_before_it() {
    let blind = |extra: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":30,"width":30,"height":20,"body_name":"Plate"}));
        let mut p = json!({"position":[15,15,20],"direction":[0,0,-1],"thread":"M8","depth":14,"type":"drilled"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        run(&mut s, "solid.hole", p);
        assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty(), "{extra}");
        s
    };
    let (drilled, square, fade) = (blind(json!({})), blind(json!({"modeled":true})), blind(json!({"modeled":true,"ease_out":"standard"})));
    let (v0, v1, v2) = (exact_volume(&drilled, "Plate"), exact_volume(&square, "Plate"), exact_volume(&fade, "Plate"));
    assert!(v1 < v2 && v2 < v0, "drilled {v0}, square {v1}, fade {v2}");
    // The groove never reaches the drill point: the bottom's cone is the drilled one.
    assert!(square.model.state().threads.is_empty(), "a modelled thread is cut, not listed");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&fade.doc.to_json()).unwrap());
    assert!((exact_volume(&reopened, "Plate") - v2).abs() < 1e-6);

    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":12,"body_name":"Plate"}));
    let out = run(&mut s, "solid.hole", json!({"position":[20,20,12],"direction":[0,0,-1],"thread":"Rc 1/2"}));
    let drilled = exact_volume(&s, "Plate");
    // The drill for a straight Rc 1/2 hole: the internal thread's minor diameter at its small end,
    // as deep as the external thread screws in. ISO 7-1 for 1/2: the minor diameter at the gauge
    // plane d1 = 18.631 mm, less the 1 in 16 taper over the useful thread's 13.2 mm, 17.806 mm.
    let drill: f64 = 18.631 - 13.2 / 16.0;
    assert!((drilled - (40.0 * 40.0 * 12.0 - PI * (drill / 2.0).det_powi(2) * 12.0)).abs() < 1e-3, "{drilled}");
    let id = out["feature"].as_u64().unwrap();
    let redefine = json!({"position":[20,20,12],"direction":[0,0,-1],"thread":"Rc 1/2","modeled":true});
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"solid.hole","params":redefine}));
    assert!(s.model.state().body("Plate").unwrap().body.validity().is_empty());
    assert!(exact_volume(&s, "Plate") < drilled - 1.0);

    let err = |p: Value| Session::default().execute("solid.hole", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err(json!({"position":[0,0,0],"diameter":5,"modeled":true})).contains("`modeled` needs `thread`"));
    assert!(err(json!({"position":[0,0,0],"thread":"M8","ease_out":"standard"})).contains("modelled thread"));
    // Another drill than the thread service's (M8: ISO 2306's 6.8 mm): the drilled hole is the
    // internal thread's minor diameter, so with no class from the basic minor diameter, D1 = 8 -
    // 1.082532 x 1.25 = 6.647 mm (ISO 724), to that drill, and in class 6H within its minor diameter
    // limits, 6.647 to 6.912 mm (ISO 965-1).
    let drill = |d: f64, class: Option<&str>| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":30,"width":30,"height":20,"body_name":"Plate"}));
        let mut hole = json!({"position":[15,15,20],"thread":"M8","diameter":d});
        if let Some(class) = class {
            hole["thread_class"] = json!(class);
        }
        s.execute("solid.hole", &hole).err().map(|e| e.to_string()).unwrap_or_default()
    };
    for d in [7.5, 7.1] {
        let e = drill(d, None);
        assert!(e.contains("from 6.647 to 6.8 mm") && e.contains("too little of the thread"), "{d} mm: {e}");
    }
    assert!(drill(6.5, None).contains("the tap cannot cut"));
    assert!(drill(6.7, None).is_empty() && drill(6.8, None).is_empty(), "inside the range");
    assert!(drill(6.7, Some("6H")).is_empty() && drill(6.9, Some("6H")).is_empty(), "inside 6H's minor diameter limits");
    let e = drill(7.0, Some("6H"));
    assert!(e.contains("from 6.647 to 6.912 mm"), "{e}");
}

/// A tapped hole given no `diameter` drills the thread service's drill for its size (M8: ISO
/// 2306's 6.8 mm; 1/4-20 UNC: the federal handbook H28's #7, 0.201 in = 5.1054 mm, 75% of thread);
/// a given diameter the thread takes is kept (M8 with no class: from its basic minor diameter, 6.647
/// mm, to that drill).
#[test]
fn a_tapped_hole_given_no_diameter_drills_the_tap_makers_drill() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"body_name":"Plate"}));
    let mut drilled = |p: Value| {
        let id = run(&mut s, "solid.hole", p)["feature"].as_u64().unwrap();
        match &s.doc.feature(id).unwrap().kind {
            solidcraft_doc::FeatureKind::Hole { diameter, .. } => diameter.to_string(),
            k => panic!("{k:?}"),
        }
    };
    assert_eq!(drilled(json!({"position":[10,10,10],"thread":"M8"})), "6.8 mm");
    assert_eq!(drilled(json!({"position":[25,10,10],"thread":"1/4-20 UNC"})), "5.1054 mm");
    assert_eq!(drilled(json!({"position":[33,10,10],"thread":"M8","diameter":"6.7 mm"})), "6.7 mm");
}

/// A tapped hole takes only a drill its thread takes, whichever input chose it: a bolt's
/// `clearance` hole given with the thread is held to the drills a given `diameter` is (M8 with no
/// class: 6.647 to 6.8 mm), so M8 with an M8 clearance, ISO 273's normal 9 mm, is refused as a 9 mm
/// diameter is, the design left as it was. A clearance hole alone and a tapped hole alone are
/// drilled as before: the table's 9 mm and the thread service's 6.8 mm.
#[test]
fn a_tapped_hole_given_a_clearance_size_takes_only_a_drill_the_thread_takes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"body_name":"Plate"}));
    let before = s.doc.to_json();
    let mut refusal = |p: Value| s.execute("solid.hole", &p).err().map(|e| e.to_string()).unwrap_or_default();
    let by_clearance = refusal(json!({"position":[10,10,10],"thread":"M8","clearance":"M8"}));
    assert!(by_clearance.contains("from 6.647 to 6.8 mm") && by_clearance.contains("9 mm is larger than the standard drill"), "{by_clearance}");
    assert_eq!(by_clearance, refusal(json!({"position":[10,10,10],"thread":"M8","diameter":9})));
    assert_eq!(s.doc.to_json(), before, "a refused hole leaves the design as it was");
    let mut drilled = |p: Value| {
        let id = run(&mut s, "solid.hole", p)["feature"].as_u64().unwrap();
        match &s.doc.feature(id).unwrap().kind {
            solidcraft_doc::FeatureKind::Hole { diameter, .. } => diameter.to_string(),
            k => panic!("{k:?}"),
        }
    };
    assert_eq!(drilled(json!({"position":[10,10,10],"clearance":"M8"})), "9 mm");
    assert_eq!(drilled(json!({"position":[25,10,10],"thread":"M8"})), "6.8 mm");
}

/// A Unified size is drilled with the thread service's drill: the federal handbook H28's for
/// classes 1B and 2B that leaves nearest 75% of thread. 1/4-32 UNEF: 7/32 (0.2188 in, 77%) before
/// 0.221 (71%), 5.5575 mm; 9/16-12 UNC: 31/64 (0.4844 in, 72%) before 15/32 (87%), 12.3038 mm.
/// The hole goes through at that size, lists its thread with the catalogue's pitch, and reopens
/// the same.
#[test]
fn a_tapped_hole_of_a_size_only_the_catalogue_lists_drills_the_handbooks_drill() {
    use solidcraft_kernel::threads::{DrillClass, DrillTable, TapDrillFrom};
    // The kernel's handbook drill for classes 1B and 2B that leaves nearest 75% of thread (mm).
    let handbook = |designation: &str| -> f64 {
        let table = TapDrillFrom::Table { table: DrillTable::Handbook };
        solidcraft_kernel::threads::tap_drills(designation)
            .unwrap()
            .iter()
            .filter(|d| d.from == table)
            .filter_map(|d| {
                let drill = d.drill.as_ref().filter(|t| t.class == DrillClass::B1And2B)?;
                Some(((drill.percent_of_thread? - 75).abs(), d.diameter_mm))
            })
            .min_by_key(|(off, _)| *off)
            .map(|(_, mm)| mm)
            .unwrap()
    };
    for (designation, tpi, drill) in [("1/4-32 UNEF", 32.0, 5.5575), ("9/16-12 UNC", 12.0, 12.3038)] {
        let kernel = handbook(designation);
        assert!((kernel - drill).abs() < 1e-9, "{designation}: the handbook's drill is {kernel} mm");
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "body_name": "Plate"}));
        let made = run(&mut s, "solid.hole", json!({"position": [20, 20, 10], "direction": [0, 0, -1], "thread": designation}));
        let solidcraft_doc::FeatureKind::Hole { diameter, .. } = &s.doc.feature(made["feature"].as_u64().unwrap()).unwrap().kind else {
            panic!("expected a hole");
        };
        assert_eq!(diameter.to_string(), format!("{kernel} mm"), "{designation}");
        let through = 40.0 * 40.0 * 10.0 - PI * (drill / 2.0).det_powi(2) * 10.0;
        assert!((exact_volume(&s, "Plate") - through).abs() < 1e-3, "{designation}: {}", exact_volume(&s, "Plate"));
        let state = s.model.state();
        let thread = &state.threads[0];
        assert_eq!(thread.designation, designation);
        assert!(thread.internal);
        assert!((thread.pitch - 25.4 / tpi).abs() < 1e-9, "{designation}: pitch {}", thread.pitch);
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{designation}");
        assert!((exact_volume(&reopened, "Plate") - through).abs() < 1e-3, "{designation}");
    }
}

/// A block with a bore of `dia` cut through it by a sketch circle.
fn block_with_bore(dia: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "Blk"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "H"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": dia}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "H", "through_all": true, "direction": "positive", "operation": "cut"}));
    s
}

/// #11609: a 12 mm hole took M14 (the size whose tap drill is 12 mm) and a modelled M12 in it was
/// refused. Automatic sizing now takes the size with the hole's nominal diameter first, from the
/// thread service's ISO metric coarse sizes (M11, ISO 261's 11 x 1.5, among them); a hole drawn at
/// no nominal diameter is matched by tap drill, the size whose ISO 2306 drill is nearest: 12.1 mm is
/// M14's (its drill 12 mm, M12's 10.2 mm), 10.2 mm M12's.
#[test]
fn a_hole_takes_the_size_of_its_nominal_diameter_first() {
    for (dia, want) in [(12.0, "M12"), (12.1, "M14"), (10.0, "M10"), (8.0, "M8"), (14.0, "M14"), (10.2, "M12"), (13.0, "M14"), (11.0, "M11")] {
        let mut s = block_with_bore(dia);
        let th = run(&mut s, "solid.thread", json!({"face": [dia / 2.0, 0, 10]}));
        assert_eq!(th["thread"]["designation"], json!(want), "a {dia} mm hole");
    }
    // A shaft is still its major diameter.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 30, "body_name": "Sh"}));
    let th = run(&mut s, "solid.thread", json!({"face": [6, 0, 15]}));
    assert_eq!(th["thread"]["designation"], json!("M12"));
}

/// #11609: M12 modelled in a 12 mm hole narrows the bore to the thread's minor diameter and cuts
/// the thread there, as a modelled thread sets any face to its size, with no warning; the cosmetic
/// M12 is the same size on the same bore. A hole within a pitch of the thread's diameters takes it
/// (12.2 and 13 mm are within 1.75 mm of M12's 12 mm major) and is narrowed the same way.
#[test]
fn a_modelled_thread_in_a_hole_as_wide_as_it_narrows_the_bore() {
    for (dia, d, p) in [(12.0, 12.0, 1.75), (14.0, 14.0, 2.0), (12.2, 12.0, 1.75), (13.0, 12.0, 1.75)] {
        let mut s = block_with_bore(dia);
        let before = volume(&mut s, "Blk");
        let made = run(&mut s, "solid.thread", json!({"face": [dia / 2.0, 0, 10], "designation": format!("M{d}"), "modeled": true}));
        assert!(made["warning"].is_null(), "M{d} in {dia}: {made}");
        // The bore is now the minor diameter's, so there is material where there was air, but
        // less than a full sleeve (the groove cut into it).
        let h = p * 3f64.sqrt() / 2.0;
        let minor = d - 2.0 * 5.0 * h / 8.0;
        assert!((across_crests(&s, "Blk") - minor).abs() < 1e-6, "M{d} in {dia}: {}", across_crests(&s, "Blk"));
        let sleeve = PI * ((dia / 2.0).det_powi(2) - (minor / 2.0).det_powi(2)) * 20.0;
        let added = volume(&mut s, "Blk") - before;
        assert!(added > 0.2 * sleeve && added < sleeve, "M{d} in {dia}: added {added}, a full sleeve is {sleeve}");
    }
    // Automatic and modelled, and cosmetic, on the 12 mm bore.
    let mut s = block_with_bore(12.0);
    let th = run(&mut s, "solid.thread", json!({"face": [6, 0, 10], "designation": "M12"}));
    assert_eq!(th["thread"]["designation"], json!("M12"));
    let mut s = block_with_bore(12.0);
    let made = run(&mut s, "solid.thread", json!({"face": [6, 0, 10], "modeled": true}));
    assert!(made["warning"].is_null(), "{made}");
    assert!((across_crests(&s, "Blk") - (12.0 - 1.082532 * 1.75)).abs() < 1e-6, "{}", across_crests(&s, "Blk"));
}

/// A hole that already has the wall for the groove (10.2 mm, M12's drill) is set to the thread's
/// minor diameter as any face is, with no warning, and a size nowhere near the hole is refused with
/// the size it does take.
#[test]
fn a_hole_with_wall_for_the_groove_is_set_to_the_minor_diameter_with_no_warning() {
    let mut s = block_with_bore(10.2);
    let made = run(&mut s, "solid.thread", json!({"face": [5.1, 0, 10], "designation": "M12", "modeled": true}));
    assert!(s.model.result(made["feature"].as_u64().unwrap()).and_then(|r| r.warning.clone()).is_none());
    assert!((across_crests(&s, "Blk") - (12.0 - 1.082532 * 1.75)).abs() < 1e-6, "{}", across_crests(&s, "Blk"));
    let mut s = block_with_bore(20.0);
    let e = s.execute("solid.thread", &json!({"face": [10, 0, 10], "designation": "M12", "modeled": true})).unwrap_err().to_string();
    assert!(e.contains("does not fit a 20.00 mm hole") && e.contains("takes M20"), "{e}");
}

/// #14191: a hole whose wall is open along the thread (one that breaks out of the side of the part,
/// one a cross hole meets, one drilled into a slanted face) is not filled in all the way round,
/// which would close the opening and stand out of the part: the modelled thread sets the hole to
/// its minor diameter by moving its face, which carries the opening's walls with it. Each builds,
/// open where a fill would have closed it, at 5.5 mm from the axis (between M12's minor radius and
/// the hole's 6 mm). A blind hole, a chamfered one, a counterbored one and a cross-drilled one where
/// the thread stops short of the counterbore and the cross hole are set to it too, with no warning.
#[test]
fn a_hole_open_along_the_thread_is_not_filled_in() {
    let block = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "Blk"}));
        s
    };
    let cut = |s: &mut Session, dia: f64, height: f64, base: [f64; 3], axis: &str| {
        run(s, "solid.cylinder", json!({"diameter": dia, "height": height, "base": base, "axis": axis, "operation": "cut"}));
    };
    let m12 = |face: [f64; 3]| json!({"face": face, "designation": "M12", "modeled": true});

    let mut side = block();
    cut(&mut side, 12.0, 20.0, [0.0, 16.0, 0.0], "Z");
    let mut cross = block_with_bore(12.0);
    cut(&mut cross, 4.0, 20.0, [-20.0, 0.0, 10.0], "X");
    let mut slanted = Session::default();
    run(&mut slanted, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    // On XZ the sketch's second coordinate runs down: the top falls from z = 25 to z = 15.
    run(&mut slanted, "sketch.line", json!({"points": [[-20, 0], [20, 0], [20, -15], [-20, -25]], "closed": true}));
    run(&mut slanted, "sketch.finish", json!({}));
    run(&mut slanted, "solid.extrude", json!({"sketch": "P", "distance": 40, "direction": "symmetric", "body_name": "Blk"}));
    cut(&mut slanted, 12.0, 30.0, [0.0, 0.0, 0.0], "Z");
    let minor = 12.0 - 1.082532 * 1.75;
    // Past the part's side, in the cross hole, above the slanted top (z = 20 - x/4).
    for (what, mut s, face, open) in [
        ("side", side, [-6.0, 16.0, 10.0], Vec3::new(0.0, 21.5, 10.0)),
        ("cross hole", cross, [0.0, 6.0, 15.0], Vec3::new(-5.5, 0.0, 10.0)),
        ("slanted", slanted, [0.0, 6.0, 8.0], Vec3::new(5.5, 0.0, 20.5)),
    ] {
        let made = s.execute("solid.thread", &m12(face)).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(made["warning"].is_null(), "{what}: {made}");
        let st = s.model.state();
        let body = &st.body("Blk").unwrap().body;
        assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
        assert_eq!(body.classify_point(open).unwrap(), solidcraft_kernel::PointClass::Outside, "{what}: the opening is closed at {open:?}");
        assert!((across_crests(&s, "Blk") - minor).abs() < 1e-6, "{what}: {}", across_crests(&s, "Blk"));
    }

    let mut blind = block();
    cut(&mut blind, 12.0, 10.0, [0.0, 0.0, 10.0], "Z");
    let mut counterbored = block_with_bore(12.0);
    cut(&mut counterbored, 20.0, 5.0, [0.0, 0.0, 15.0], "Z");
    let mut chamfered = block_with_bore(12.0);
    run(&mut chamfered, "solid.chamfer", json!({"edges": [[6, 0, 20]], "distance": 1}));
    let mut cross_drilled = block_with_bore(12.0);
    cut(&mut cross_drilled, 4.0, 20.0, [-20.0, 0.0, 4.0], "X");
    // 10 mm of thread from the end at `from`.
    let part_way = |face: [f64; 3], from: [f64; 3]| {
        let mut p = m12(face);
        p["from"] = json!(from);
        p["length"] = json!(10);
        p
    };
    for (what, mut s, p) in [
        ("blind", blind, m12([6.0, 0.0, 15.0])),
        ("chamfered", chamfered, m12([6.0, 0.0, 10.0])),
        ("counterbored", counterbored, part_way([6.0, 0.0, 5.0], [6.0, 0.0, 0.0])),
        ("cross-drilled", cross_drilled, part_way([6.0, 0.0, 15.0], [6.0, 0.0, 20.0])),
    ] {
        let before = exact_volume(&s, "Blk");
        let made = s.execute("solid.thread", &p).unwrap_or_else(|e| panic!("{what}: {e}"));
        let warning = made["feature"].as_u64().and_then(|f| s.model.result(f)).and_then(|r| r.warning.clone());
        assert!(warning.is_none(), "{what}: {warning:?}");
        if what == "chamfered" {
            // The 1 mm, 45° chamfer joins r=6 at z=19 to r=7 at z=20.
            // At z=19.5 its exact radius is 6.5: r=6.25 is strictly in air.
            // Narrowing the cylindrical wall must preserve this opening.
            let state = s.model.state();
            assert_eq!(state.body("Blk").unwrap().body.classify_point(Vec3::new(6.25, 0.0, 19.5)).unwrap(), solidcraft_kernel::PointClass::Outside);
        }
        assert!(exact_volume(&s, "Blk") > before + 1.0, "{what}: the hole was not filled in");
        assert!((across_crests(&s, "Blk") - minor).abs() < 1e-6, "{what}: {}", across_crests(&s, "Blk"));
    }
}

/// Rig 4149: an M10x1.5 modelled over the whole 8.5 mm bore below an 18 x 5 mm counterbore, in a
/// 40 mm cylinder whose top rim is rounded R3, sets the bore to M10's minor diameter, D1 = 10 -
/// 1.082532 P (ISO 724), and cuts the thread there, with no warning. It was refused as though the
/// face move had missed the bore.
#[test]
fn a_thread_below_a_counterbore_in_a_part_with_a_rounded_rim_sets_its_bore_to_size() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 30, "body_name": "Part"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 30], "diameter": 8.5, "type": "counterbore", "cb_diameter": 18, "cb_depth": 5}));
    run(&mut s, "solid.fillet", json!({"edges": [[20, 0, 30]], "radius": 3}));
    let made = run(&mut s, "solid.thread", json!({"face": [0, -4.25, 12.5], "designation": "M10x1.5", "length": 25, "modeled": true}));
    assert!(made["warning"].is_null(), "{made}");
    assert!(s.model.state().body("Part").unwrap().body.validity().is_empty());
    assert!((across_crests(&s, "Part") - (10.0 - 1.082532 * 1.5)).abs() < 1e-6, "{}", across_crests(&s, "Part"));
}

/// #11609: a design saved with an automatic thread keeps the size it had (a 12 mm hole stays
/// M14), while the same thread made now takes M12.
#[test]
fn a_saved_automatic_thread_keeps_its_old_size() {
    let mut s = block_with_bore(12.0);
    run(&mut s, "solid.thread", json!({"face": [6, 0, 10]}));
    let designations = |s: &Session| -> Vec<String> { s.model.state().threads.iter().map(|t| t.designation.clone()).collect() };
    assert_eq!(designations(&s), ["M12"]);
    // As the release before saved it: the last folded format, none of today's pending changes.
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    v["format"] = json!("solidcraft/49");
    v.as_object_mut().unwrap().remove("format_pending");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    assert_eq!(designations(&reopened), ["M14"]);
    let saved: Value = serde_json::from_str(&reopened.doc.to_json()).unwrap();
    let thread = saved["features"].as_array().unwrap().iter().find(|f| f["type"] == json!("thread")).unwrap();
    assert_eq!(thread["old_auto_size"], json!(true));
}

/// Before format 77 the automatic metric sizes skipped M9. A 9 mm bore took M10
/// by its tap drill. Reopening the design must keep that bore and thread (#27778).
#[test]
fn reopening_an_older_automatic_metric_thread_keeps_its_size_and_bore() {
    let mut s = block_with_bore(9.0);
    run(&mut s, "solid.thread", json!({"face": [4.5, 0, 10], "modeled": true}));
    let size = |s: &mut Session| run(s, "model.threads", json!({}))["threads"][0]["designation"].clone();
    assert_eq!(size(&mut s), "M9");

    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/65");
    old.as_object_mut().unwrap().remove("format_pending");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(size(&mut reopened), "M10");
    assert!((across_crests(&reopened, "Blk") - 9.0).abs() < 1e-6);
    assert!(reopened.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
}

/// Editing a saved automatic thread (which keeps its old size) does not change its size.
#[test]
fn editing_a_saved_automatic_thread_keeps_its_old_size() {
    let mut s = block_with_bore(12.0);
    let made = run(&mut s, "solid.thread", json!({"face": [6, 0, 10]}));
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    v["format"] = json!("solidcraft/49");
    v.as_object_mut().unwrap().remove("format_pending");
    let mut s = Session::new(solidcraft_doc::Document::from_json(&v.to_string()).unwrap());
    let designations = |s: &Session| -> Vec<String> { s.model.state().threads.iter().map(|t| t.designation.clone()).collect() };
    assert_eq!(designations(&s), ["M14"]);
    run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.thread", "params": {"face": [6, 0, 10], "hand": "left"}}));
    assert_eq!(designations(&s), ["M14"]);
}

/// #11367: a modelled thread on one hole must not stop the next hole's wall from being found
/// as a cylinder to thread. The cut the modelled thread makes must not take the body's other
/// cylinders with it: the second hole still takes a thread, modelled or cosmetic.
#[test]
fn a_modelled_thread_leaves_the_next_hole_a_cylinder_to_thread() {
    for gap in [40.0, 20.0, 12.0, 8.0] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 80, "height": 20, "body_name": "Blk"}));
        run(&mut s, "solid.hole", json!({"position": [20, 40, 20], "diameter": 5, "direction": [0, 0, -1]}));
        run(&mut s, "solid.hole", json!({"position": [20.0 + gap, 40.0, 20.0], "diameter": 5, "direction": [0, 0, -1]}));
        // The first hole takes a modelled M6 thread.
        let t1 = s.execute("solid.thread", &json!({"face": [22.5, 40.0, 10.0], "designation": "M6", "modeled": true}));
        assert!(t1.is_ok(), "gap {gap}: the first hole takes its thread: {t1:?}");
        // The second hole's wall is still a cylinder: it takes a cosmetic thread...
        let t2 = s.execute("solid.thread", &json!({"face": [22.5 + gap, 40.0, 10.0], "designation": "M6"}));
        assert!(t2.is_ok(), "gap {gap}: the second hole still has a cylinder to thread: {t2:?}");
        // ...and a modelled one.
        let t3 = s.execute("solid.thread", &json!({"face": [22.5 + gap, 40.0, 10.0], "designation": "M6", "modeled": true}));
        assert!(t3.is_ok(), "gap {gap}: the second hole takes a modelled thread: {t3:?}");
    }
}

/// Refs #4537: threading one hole must leave another hole available for a modelled
/// thread, including holes drawn together in the plate's original sketch.
#[test]
fn two_sketched_holes_accept_successive_modelled_threads() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    for x in [8, 22] {
        run(&mut s, "sketch.circle.center", json!({"center": [x, 10], "radius": 3}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 5}));
    for x in [11, 25] {
        run(&mut s, "solid.thread", json!({"face": [x, 10, 2.5], "designation": "M6x1", "modeled": true}));
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["body_count"], 1);
    let body = &measured["bodies"][0];
    assert_eq!(body["closed"], true);
    assert_eq!(body["kernel"]["shells"], 1);
    let actual = body["volume_mm3"].as_f64().unwrap();
    // A 30 x 20 x 5 plate minus two through holes. The M6x1 profile fits
    // between coaxial cylinders of radii 2 and 3.5 mm (allowing for its
    // crests, roots and end runout). These enclose the answer independently
    // of the helical faces' integration and exclude a filled or lost plate.
    let lower = 3000.0 - 2.0 * PI * 3.5 * 3.5 * 5.0;
    let upper = 3000.0 - 2.0 * PI * 2.0 * 2.0 * 5.0;
    assert!(actual > lower && actual < upper, "two threaded holes: {actual}, bounds {lower}..{upper}");
}

#[test]
fn grouped_thread_faces_keep_automatic_sizes_in_one_feature_through_reopen_and_undo() {
    for level in [crate::schema::ParamCheck::Off, crate::schema::ParamCheck::Strict] {
        let mut s = Session { param_check: level, ..Session::default() };
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"Small"}));
        run(&mut s, "solid.cylinder", json!({"base":[30,0,0],"radius":10,"height":8,"body_name":"Large"}));
        let before = s.doc.to_json();
        let feature_count = s.doc.features.len();
        let made = run(&mut s, "solid.thread", json!({"faces":[{"body":"Small","point":[4,0,2]},{"body":"Large","point":[40,0,2]}]}));
        let feature = made["feature"].as_u64().unwrap();
        assert_eq!(s.doc.features.len(), feature_count + 1);
        assert_eq!(made["threads"].as_array().unwrap().len(), 2);
        assert_eq!(made["thread"], made["threads"][0]);
        let check = |session: &Session| {
            let st = session.model.state();
            assert_eq!(st.threads.len(), 2);
            assert_eq!(st.threads.iter().map(|t| (t.body.as_str(), t.designation.as_str())).collect::<Vec<_>>(), [("Small", "M8"), ("Large", "M20")]);
            assert!(st.threads.iter().all(|t| t.feature == feature));
            let solidcraft_doc::FeatureKind::Thread { face, additional_faces, target_bodies, .. } = &session.doc.feature(feature).unwrap().kind
            else {
                panic!("expected one grouped Thread feature");
            };
            assert_eq!(face.0, Vec3::new(4.0, 0.0, 2.0));
            assert_eq!(additional_faces, &[Vec3::new(40.0, 0.0, 2.0).into()]);
            assert_eq!(target_bodies.iter().map(|n| n.as_ref()).collect::<Vec<&str>>(), ["Small", "Large"]);
        };
        check(&s);
        check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        assert!(s.model.state().threads.is_empty());
        run(&mut s, "edit.redo", json!({}));
        check(&s);
        run(&mut s, "timeline.redefine", json!({"feature":feature,"command":"solid.thread","params":{"faces":[{"body":"Large","point":[40,0,2]}]}}));
        assert_eq!(s.doc.features.len(), feature_count + 1);
        assert_eq!(s.model.state().threads.len(), 1);
        assert_eq!(s.model.state().threads[0].designation, "M20");
        run(&mut s, "edit.undo", json!({}));
        check(&s);
    }
}

#[test]
fn grouped_thread_faces_reject_invalid_plural_input_atomically() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"Shaft"}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let mut invalid = vec![
        json!({"face":[4,0,2],"faces":[[4,0,2]]}),
        json!({"faces":[]}),
        json!({"faces":null}),
        json!({"faces":true}),
        json!({"faces":"all"}),
        json!({"faces":[4,0,2]}),
        json!({"faces":[{"body":"Shaft","point":[4,0,2]},{"body":"Shaft","point":[0,0]}]}),
        json!({"faces":[{"body":"Shaft","point":[4,0,2]},{"body":"Shaft","point":[1e300,0,0]}]}),
        json!({"faces":[{"body":"Shaft","point":[4,0,2]},{"body":"Shaft","point":[null,0,0]}]}),
        json!({"faces":[{"body":"Shaft","point":[4,0,2]},{"body":"Shaft","point":[300,0,0]}],"designation":"M8"}),
        json!({"faces":[[4,0,2]]}),
        json!({"faces":[{"point":[4,0,2]}]}),
        json!({"faces":[{"body":"missing","point":[4,0,2]}]}),
        json!({"faces":[{"body":false,"point":[4,0,2]}]}),
        json!({"faces":[{"body":"Shaft","point":[4,0,2]}],"single_face_selection":"true"}),
        json!({"face":[4,0,2],"single_face_selection":true}),
        json!({"faces":[{"body":"Shaft","point":[4,0,2]},{"body":"Shaft","point":[4,0,2]}],"single_face_selection":true}),
    ];
    invalid.push(json!({"faces":vec![[4,0,2];1025]}));
    for params in invalid {
        let err = s.execute("solid.thread", &params).unwrap_err();
        assert!(!matches!(err, crate::EngineError::Internal(..)), "{params}: {err}");
        assert_eq!(s.doc.to_json(), before, "{params}: {err}");
        assert_eq!(s.undo.len(), undo);
        assert!(s.model.state().threads.is_empty());
    }
}

#[test]
fn a_single_thread_keeps_the_legacy_command_and_serialized_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8}));
    let made = run(&mut s, "solid.thread", json!({"face":{"point":[4,0,2]},"designation":"M8"}));
    assert_eq!(made["thread"]["designation"], "M8");
    assert!(made.get("threads").is_none());
    let value: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let thread = value["features"].as_array().unwrap().last().unwrap();
    assert_eq!(thread["face"], json!([4.0, 0.0, 2.0]));
    assert!(thread.get("additional_faces").is_none());
    assert!(thread.get("target_bodies").is_none());
    assert!(thread.get("single_face_selection").is_none());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&value.to_string()).unwrap());
    assert_eq!(reopened.model.state().threads.len(), 1);
}

#[test]
fn grouped_thread_faces_map_all_picks_in_a_placed_component() {
    for active_part in [false, true] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name":"Shafts","grounded":false}));
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":20,"body_name":"First"}));
        run(&mut s, "solid.cylinder", json!({"base":[20,0,0],"radius":4,"height":20,"body_name":"Second"}));
        run(&mut s, "component.activate", json!({"component":0}));
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence":part["occurrence"],"translate":[30,20,10],"axis":[1,0,0],"angle":"90 deg","capture":true}),
        );
        if active_part {
            run(&mut s, "component.activate", json!({"component":part["component"]}));
        }
        let made = run(
            &mut s,
            "solid.thread",
            json!({"faces":[{"body":"First","point":[34,10,10]},{"body":"Second","point":[54,10,10]}],"designation":"M8"}),
        );
        let feature = made["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::Thread { face, additional_faces, .. } = &s.doc.feature(feature).unwrap().kind else {
            panic!("expected grouped Thread");
        };
        assert!(face.0.dist(Vec3::new(4.0, 0.0, 10.0)) < 1e-8);
        assert_eq!(additional_faces.len(), 1);
        assert!(additional_faces[0].0.dist(Vec3::new(24.0, 0.0, 10.0)) < 1e-8);
        let world = s.world_state().unwrap();
        assert_eq!(world.threads.len(), 2);
        for t in &world.threads {
            assert!(t.axis.dist(Vec3::new(0.0, -1.0, 0.0)) < 1e-8, "{:?}", t.axis);
        }
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let after = reopened.world_state().unwrap();
        assert_eq!(after.threads.len(), 2);
        for (a, b) in world.threads.iter().zip(&after.threads) {
            assert!(a.axis_point.dist(b.axis_point) < 1e-8);
            assert!(a.axis.dist(*b.axis) < 1e-8);
        }
    }
}

#[test]
fn grouped_thread_faces_refuse_mixed_component_owners_before_mapping() {
    for placed in [false, true] {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name":"First part","grounded":false}));
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"First shaft"}));
        run(&mut s, "component.activate", json!({"component":0}));
        let second = run(&mut s, "component.create", json!({"name":"Second part","grounded":false}));
        let base = if placed { 0 } else { 30 };
        run(&mut s, "solid.cylinder", json!({"base":[base,0,0],"radius":4,"height":8,"body_name":"Second shaft"}));
        run(&mut s, "component.activate", json!({"component":0}));
        if placed {
            run(&mut s, "occurrence.move", json!({"occurrence":second["occurrence"],"translate":[30,0,0],"capture":true}));
        }
        assert_eq!(crate::frames::placed(&s), placed);
        let params = json!({"faces":[{"body":"First shaft","point":[4,0,2]},{"body":"Second shaft","point":[34,0,2]}],"designation":"M8"});
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let error = s.execute("solid.thread", &params).unwrap_err().to_string();
        assert!(error.contains("same component"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
        assert!(s.model.state().threads.is_empty());
        // The single-face API remains available; an attempted grouped edit is also atomic.
        let one = run(&mut s, "solid.thread", json!({"face":[4,0,2],"designation":"M8"}));
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let error =
            s.execute("timeline.redefine", &json!({"feature":one["feature"],"command":"solid.thread","params":params})).unwrap_err().to_string();
        assert!(error.contains("same component"), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
        assert_eq!(s.model.state().threads.len(), 1);
    }
}

/// A direct edit checks owners in the Thread's input, even after later features removed its bodies.
#[test]
fn grouped_thread_redefinition_checks_owners_before_later_body_removals() {
    for placed in [false, true] {
        for same_component in [false, true] {
            let mut s = Session::default();
            let first = run(&mut s, "component.create", json!({"name":"First part","grounded":false}));
            run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"First shaft"}));
            let second = if same_component {
                first.clone()
            } else {
                run(&mut s, "component.activate", json!({"component":0}));
                run(&mut s, "component.create", json!({"name":"Second part","grounded":false}))
            };
            run(&mut s, "solid.cylinder", json!({"base":[30,0,0],"radius":4,"height":8,"body_name":"Second shaft"}));
            run(&mut s, "component.activate", json!({"component":0}));
            if placed {
                run(&mut s, "occurrence.move", json!({"occurrence":first["occurrence"],"translate":[10,20,0],"capture":true}));
                if !same_component {
                    run(&mut s, "occurrence.move", json!({"occurrence":second["occurrence"],"translate":[10,20,0],"capture":true}));
                }
            }
            assert_eq!(crate::frames::placed(&s), placed);
            let faces = if placed { json!([[14, 20, 2], [44, 20, 2]]) } else { json!([[4, 0, 2], [34, 0, 2]]) };
            run(&mut s, "component.activate", json!({"component":first["component"]}));
            let made = run(&mut s, "solid.thread", json!({"face":faces[0],"designation":"M8"}));
            let id = made["feature"].as_u64().unwrap();
            run(&mut s, "component.activate", json!({"component":0}));
            let removed = run(&mut s, "solid.remove", json!({"bodies":["First shaft","Second shaft"]}))["feature"].as_u64().unwrap();
            assert!(s.model.state().bodies.is_empty(), "the final state cannot identify either picked owner");
            assert_eq!(s.model.state_before(id).bodies.len(), 2, "both bodies exist at the Thread input");
            let before = s.doc.to_json();
            let undo = s.undo.len();
            let features = s.doc.features.len();
            let reply = s.execute("timeline.redefine", &json!({"feature":id,"command":"solid.thread","params":{"faces":[{"body":"First shaft","point":faces[0]},{"body":"Second shaft","point":faces[1]}],"designation":"M8"}}));
            if same_component {
                reply.unwrap();
                assert_eq!(s.doc.features.len(), features);
                let solidcraft_doc::FeatureKind::Thread { additional_faces, .. } = &s.doc.feature(id).unwrap().kind else { panic!("Thread") };
                assert_eq!(additional_faces.len(), 1);
                let input_to_removal = s.model.state_before(removed);
                assert_eq!(input_to_removal.threads.len(), 2);
                assert!(input_to_removal.threads.iter().all(|thread| thread.feature == id));
                run(&mut s, "edit.undo", json!({}));
            } else {
                let error = reply.unwrap_err().to_string();
                assert!(error.contains("same component"), "{error}");
            }
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), undo);
        }
    }
}

/// #29622: a Thread is redefined by its body and face with the history marker anywhere before it, also
/// before its body, and in a part that was moved. It keeps its face and builds once the marker is past it.
#[test]
fn a_thread_is_redefined_with_the_marker_before_its_body() {
    for placed in [false, true] {
        for marker in [0, 1] {
            for named in [true, false] {
                let case = format!("placed {placed}, marker {marker}, body named {named}");
                let mut s = Session::default();
                let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
                run(&mut s, "solid.cylinder", json!({"radius":4,"height":20,"body_name":"Shaft"}));
                run(&mut s, "component.activate", json!({"component":0}));
                if placed {
                    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[10,20,0],"capture":true}));
                }
                assert_eq!(crate::frames::placed(&s), placed);
                let point = if placed { json!([14, 20, 2]) } else { json!([4, 0, 2]) };
                let id = run(&mut s, "solid.thread", json!({"face":point,"designation":"M8"}))["feature"].as_u64().unwrap();
                run(&mut s, "timeline.roll_to", json!({"position":marker}));
                assert_eq!(s.model.state().bodies.len(), marker, "{case}");

                let with = |body: &str| {
                    let mut params = if named { json!({"faces":[{"body":body,"point":point}]}) } else { json!({"face":point}) };
                    params["designation"] = json!("M8x1");
                    json!({"feature":id,"command":"solid.thread","params":params})
                };
                let reply = run(&mut s, "timeline.redefine", with("Shaft"));
                assert!(reply["note"].as_str().is_some_and(|note| note.contains("is after the history marker")), "{case}: {reply}");
                assert_eq!(s.doc.marker, Some(marker), "{case}");
                if named {
                    // A body the thread's own place in the history does not have is still refused.
                    let before = s.doc.to_json();
                    let error = s.execute("timeline.redefine", &with("Nope")).unwrap_err().to_string();
                    assert!(error.contains("`Nope` is missing or ambiguous"), "{case}: {error}");
                    assert_eq!(s.doc.to_json(), before, "{case}");
                }

                let end = s.doc.features.len();
                run(&mut s, "timeline.roll_to", json!({"position": end}));
                let solidcraft_doc::FeatureKind::Thread { face, designation, .. } = &s.doc.feature(id).unwrap().kind else { panic!("Thread") };
                assert!(face.0.dist(Vec3::new(4.0, 0.0, 2.0)) < 1e-8, "{case}: {face:?}");
                assert_eq!(designation.as_deref(), Some("M8x1"), "{case}");
                assert_eq!(s.model.state().threads.len(), 1, "{case}");
            }
        }
    }
}

/// Explicit identities distinguish coincident bodies and follow a body rename and a copied reference.
#[test]
fn grouped_thread_keeps_ordered_body_identities_on_coincident_shafts() {
    let mut s = Session::default();
    for body in ["A", "B"] {
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":body,"operation":"new"}));
    }
    let made = run(&mut s, "solid.thread", json!({"faces":[{"body":"B","point":[4,0,2]},{"body":"A","point":[4,0,2]}],"designation":"M8"}));
    let id = made["feature"].as_u64().unwrap();
    assert_eq!(s.model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["B", "A"]);
    assert_eq!(s.doc.feature(id).unwrap().kind.input_bodies(), ["B", "A"]);
    let mut copied = s.doc.feature(id).unwrap().kind.clone();
    copied.remap_bodies(&std::collections::BTreeMap::from([("A".into(), "A2".into()), ("B".into(), "B2".into())]));
    assert_eq!(copied.input_bodies(), ["B2", "A2"]);
    run(&mut s, "body.rename", json!({"body":"B","name":"Renamed"}));
    assert_eq!(s.doc.feature(id).unwrap().kind.input_bodies(), ["Renamed", "A"]);
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(reopened.model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["Renamed", "A"]);
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature":id,"command":"solid.thread","params":{"faces":[{"body":"A","point":[4,0,2]},{"body":"Renamed","point":[4,0,2]}],"designation":"M8"}}),
    );
    assert_eq!(reopened.doc.feature(id).unwrap().kind.input_bodies(), ["A", "Renamed"]);
    run(&mut reopened, "edit.undo", json!({}));
    assert_eq!(reopened.doc.to_json(), saved);
}

/// A forged hint cannot broaden one target's domain to another component, including nested construction.
#[test]
fn grouped_thread_body_qualifiers_cannot_escape_their_component() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"Allowed"}));
    run(&mut s, "component.create", json!({"name":"Foreign"}));
    run(&mut s, "solid.cylinder", json!({"base":[30,0,0],"radius":4,"height":8,"body_name":"Foreign shaft"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let wrong =
        json!({"faces":[{"body":"Allowed","point":[34,0,2]}],"designation":"M8","participants":["Foreign shaft"],"target_bodies":["Foreign shaft"]});
    assert!(s.execute("solid.thread", &wrong).is_err());
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    let mixed = json!({"faces":[{"body":"Allowed","point":[4,0,2]},{"body":"Foreign shaft","point":[34,0,2]}],"designation":"M8"});
    assert!(crate::cmd::find_command("solid.thread").unwrap().run_nested(&mut s, &mixed).is_err());
    assert_eq!(s.doc.to_json(), before);
    let made = run(
        &mut s,
        "solid.thread",
        json!({"faces":[{"body":"Allowed","point":[4,0,2]}],"designation":"M8","participants":["Foreign shaft"],"target_bodies":["Foreign shaft"]}),
    );
    assert_eq!(made["thread"]["body"], "Allowed");
    assert_eq!(s.doc.features.last().unwrap().kind.input_bodies(), ["Allowed"]);
}

/// Old grouped files, including their formerly ignored participants, retain their empty-domain behavior.
#[test]
fn grouped_thread_without_saved_body_identities_keeps_legacy_behavior() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"A"}));
    run(&mut s, "solid.cylinder", json!({"base":[30,0,0],"radius":4,"height":8,"body_name":"B"}));
    run(&mut s, "solid.thread", json!({"faces":[{"body":"A","point":[4,0,2]},{"body":"B","point":[34,0,2]}],"designation":"M8"}));
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let thread = old["features"].as_array_mut().unwrap().last_mut().unwrap().as_object_mut().unwrap();
    thread.remove("target_bodies");
    thread.insert("participants".into(), json!(["A"]));
    let old = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(old.model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert!(old.doc.features.last().unwrap().kind.input_bodies().is_empty());
    let saved: Value = serde_json::from_str(&old.doc.to_json()).unwrap();
    assert!(saved["features"].as_array().unwrap().last().unwrap().get("target_bodies").is_none());
}

#[test]
fn saved_grouped_thread_rejects_missing_or_misaligned_body_identities() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"A"}));
    run(&mut s, "solid.thread", json!({"faces":[{"body":"A","point":[4,0,2]},{"body":"A","point":[4,0,5]}],"designation":"M8"}));
    let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for targets in [json!(["A"]), json!(["A", "missing"])] {
        let mut broken = saved.clone();
        broken["features"].as_array_mut().unwrap().last_mut().unwrap()["target_bodies"] = targets;
        let broken = Session::new(solidcraft_doc::Document::from_json(&broken.to_string()).unwrap());
        assert!(broken.model.results.last().unwrap().error.is_some());
        assert!(broken.model.state().threads.is_empty());
    }
}

/// Explicit viewport instance names map to definition identities while another component is active.
#[test]
fn grouped_thread_world_body_names_keep_definition_identities() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"A"}));
    run(&mut s, "solid.cylinder", json!({"base":[20,0,0],"radius":4,"height":8,"body_name":"B"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let copy = run(&mut s, "occurrence.copy", json!({"occurrence":part["occurrence"],"translate":[60,0,0]}));
    let occurrence = copy["occurrence"].as_u64().unwrap();
    let records = s.doc.body_frames_with_source(&s.model.state());
    let name =
        |definition: &str| records.iter().find(|(_, body, _, path, _)| body == definition && path.last() == Some(&occurrence)).unwrap().0.clone();
    let made =
        run(&mut s, "solid.thread", json!({"faces":[{"body":name("A"),"point":[64,0,2]},{"body":name("B"),"point":[84,0,2]}],"designation":"M8"}));
    let id = made["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(id).unwrap().kind.input_bodies(), ["A", "B"]);
    assert_eq!(s.model.state().threads.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert_eq!(s.world_state().unwrap().threads.len(), 4, "the shared definition is threaded in both placements");
}

/// #13505: a tapped hole drilled across two slots has its wall in three pieces (z 30..40, 15..25
/// and 5..10). The thread runs along every piece the hole reaches, cosmetic or modelled, and a
/// thread depth runs on through the pieces from the first one's start.
#[test]
fn a_tapped_hole_across_slots_is_threaded_along_every_piece_of_its_wall() {
    let slotted = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 30, "height": 40, "body_name": "Part"}));
        for z in [25, 10] {
            run(&mut s, "solid.box", json!({"corner": [-1, -1, z], "length": 32, "width": 21, "height": 5, "operation": "cut", "targets": ["Part"]}));
        }
        s
    };
    let hole = |s: &mut Session, extra: Value| {
        let mut ask = json!({"position": [15, 10, 40], "direction": [0, 0, -1], "thread": "M4", "depth": 35});
        ask.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(s, "solid.hole", ask);
    };
    let spans = |s: &Session| {
        let mut v: Vec<(f64, f64)> = s
            .model
            .state()
            .threads
            .iter()
            .map(|t| {
                let (a, b) = ((t.axis_point + t.axis * t.start).z, (t.axis_point + t.axis * t.end).z);
                (a.min(b), a.max(b))
            })
            .collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        v
    };
    let near = |got: Vec<(f64, f64)>, want: &[(f64, f64)]| {
        assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
        for (g, w) in got.iter().zip(want) {
            assert!((g.0 - w.0).abs() < 1e-6 && (g.1 - w.1).abs() < 1e-6, "{got:?} vs {want:?}");
        }
    };
    let mut s = slotted();
    hole(&mut s, json!({}));
    near(spans(&s), &[(30.0, 40.0), (15.0, 25.0), (5.0, 10.0)]);
    // 22 mm from the entry: on through the first slot, stopping in the second piece.
    let mut s = slotted();
    hole(&mut s, json!({"thread_depth": 22}));
    near(spans(&s), &[(30.0, 40.0), (18.0, 25.0)]);
    // Modelled, every piece of the wall is grooved: each loses material the cosmetic one keeps.
    let mut s = slotted();
    hole(&mut s, json!({"modeled": true}));
    assert!(s.model.state().body("Part").unwrap().body.validity().is_empty());
    let mut plain = slotted();
    hole(&mut plain, json!({}));
    for (z0, z1) in [(30.0, 40.0), (15.0, 25.0), (5.0, 10.0)] {
        let (cut, drilled) = (volume_between(&s, "Part", (z0, z1), None), volume_between(&plain, "Part", (z0, z1), None));
        assert!(cut < drilled - 1.0, "z {z0}..{z1}: {cut} vs {drilled}");
    }
}

/// #16668: two components built alike each have a cylinder at the same place in their own
/// coordinates. A thread made in the second one is on the second one's body: cut into it when
/// modelled, and recorded on it when cosmetic. It went on the first component's body.
#[test]
fn a_thread_goes_on_a_body_of_its_own_component() {
    let studs = |modeled: bool| {
        let mut s = Session::default();
        for name in ["Stud A", "Stud B"] {
            run(&mut s, "component.activate", json!({"component": 0}));
            run(&mut s, "component.create", json!({"name": name}));
            run(&mut s, "solid.cylinder", json!({"diameter": 8, "height": 20}));
        }
        // Stud B is the active component.
        run(&mut s, "solid.thread", json!({"face": [4, 0, 10], "designation": "M8x1.25", "modeled": modeled}));
        s
    };
    let body_of = |s: &Session, name: &str| {
        let comp = s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
        s.model.state().bodies.iter().find(|b| b.component == comp).map(|b| b.name.clone()).unwrap()
    };
    let plain = PI * 16.0 * 20.0;
    let mut s = studs(true);
    let (a, b) = (body_of(&s, "Stud A"), body_of(&s, "Stud B"));
    assert_ne!(a, b);
    let (va, vb) = (volume(&mut s, &a), volume(&mut s, &b));
    assert!((va - plain).abs() < 0.5, "Stud A is left as it was: {va} against {plain}");
    assert!(vb < plain - 20.0, "Stud B is threaded: {vb} against {plain}");
    let s = studs(false);
    let on: Vec<String> = s.model.state().threads.iter().map(|t| t.body.clone()).collect();
    assert_eq!(on, [body_of(&s, "Stud B")]);
}

/// Issue #20445: A modelled internal M83x3 thread in an 80 mm hole failed in the boolean
/// with "no radial edge use classifies the face's edge use". 80 mm is the standard tap drill
/// for M83x3 (83 - 3 = 80 mm).
#[test]
fn modelled_m83x3_thread_in_standard_80mm_tap_drill_hole_builds() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 60, "height": 40, "base": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 40, "base": [0, 0, 0], "operation": "cut"}));
    let res = s.execute("solid.thread", &json!({"face": [40, 0, 20], "designation": "M83x3", "modeled": true, "ease_out": "standard"}));
    assert!(res.is_ok(), "M83x3 in 80mm hole failed: {:?}", res.err());
}

#[test]
fn thread_designation_follows_text_parameters_and_configuration_rows() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"size_name", "expression":"M5", "unit":"text"}));
    run(&mut s, "parameters.add", json!({"name":"stock_radius", "expression":"2.5 mm"}));
    run(&mut s, "solid.cylinder", json!({"radius":"stock_radius", "height":10}));
    run(&mut s, "solid.thread", json!({"face":[2.5,0,5], "designation":"size_name + ''"}));
    let check = |s: &Session, designation: &str, major: f64, pitch: f64| {
        let state = s.model.state();
        let t = &state.threads[0];
        assert_eq!(t.designation, designation);
        assert!((t.major_diameter - major).abs() < 1e-9);
        assert!((t.pitch - pitch).abs() < 1e-9);
    };
    check(&s, "M5", 5.0, 0.8);
    run(&mut s, "parameters.change", json!({"name":"size_name", "expression":"M5x0.5"}));
    check(&s, "M5x0.5", 5.0, 0.5);
    // Configure both the stock and designation so the thread continues to fit its face.
    run(&mut s, "config.configure", json!({"params":["size_name", "stock_radius"]}));
    run(&mut s, "config.row", json!({"name":"Six", "values":{"size_name":"M6", "stock_radius":"3 mm"}}));
    run(&mut s, "config.activate", json!({"row":"Six"}));
    check(&s, "M6", 6.0, 1.0);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, "M6", 6.0, 1.0);
}

#[test]
fn thread_designation_evaluates_text_and_preserves_literal_sizes() {
    for designation in ["M5", "size_name", "'M' + '5'"] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"size_name", "expression":"M5", "unit":"text"}));
        run(&mut s, "solid.cylinder", json!({"radius":2.5, "height":10}));
        run(&mut s, "solid.thread", json!({"face":[2.5,0,5], "designation":designation}));
        assert_eq!(s.model.state().threads[0].designation, "M5");
    }
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"size_name", "expression":"unknown_size", "unit":"text"}));
    run(&mut s, "solid.cylinder", json!({"radius":2.5, "height":10}));
    let error = s.execute("solid.thread", &json!({"face":[2.5,0,5], "designation":"size_name"})).unwrap_err().to_string();
    // The thread service's refusal of the size the parameter comes to.
    assert!(error.contains("unknown thread"), "{error}");
    assert!(error.contains("unknown_size"), "{error}");
}

#[test]
fn tapped_hole_designation_follows_text_parameter_and_drill_size() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"size_name", "expression":"M5", "unit":"text"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut s, "solid.hole", json!({"position":[10,10,10],"thread":"size_name","depth":8}));
    let check = |s: &Session, major: f64, pitch: f64| {
        let state = s.model.state();
        assert_eq!(state.threads.len(), 1);
        assert!((state.threads[0].major_diameter - major).abs() < 1e-9);
        assert!((state.threads[0].pitch - pitch).abs() < 1e-9);
    };
    check(&s, 5.0, 0.8);
    run(&mut s, "parameters.change", json!({"name":"size_name", "expression":"M6"}));
    check(&s, 6.0, 1.0);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened, 6.0, 1.0);
    run(&mut s, "config.configure", json!({"params":["size_name"]}));
    run(&mut s, "config.row", json!({"name":"Small", "values":{"size_name":"M5"}}));
    run(&mut s, "config.activate", json!({"row":"Small"}));
    check(&s, 5.0, 0.8);
}
#[test]
fn tapped_hole_designation_follows_a_text_expression() {
    let thread = "'M' + number(max(m_left, 2 mm) / (1 mm), 0)";
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"m_left", "expression":"5 mm"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut s, "solid.hole", json!({"position":[10,10,10],"thread":thread,"depth":8}));
    let major = |s: &Session| {
        let state = s.model.state();
        assert_eq!(state.threads.len(), 1);
        state.threads[0].major_diameter
    };
    assert!((major(&s) - 5.0).abs() < 1e-9);
    run(&mut s, "parameters.change", json!({"name":"m_left", "expression":"4 mm"}));
    assert!((major(&s) - 4.0).abs() < 1e-9);
    run(&mut s, "parameters.change", json!({"name":"m_left", "expression":"1 mm"}));
    assert!((major(&s) - 2.0).abs() < 1e-9, "max() clamps to M2");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((major(&reopened) - 2.0).abs() < 1e-9);

    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"m_left", "expression":"5 mm"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    let error =
        s.execute("solid.hole", &json!({"position":[10,10,10],"thread":"'X' + number(m_left / (1 mm), 0)","depth":8})).unwrap_err().to_string();
    assert!(error.contains("unknown thread `X5`"), "{error}");
}

/// A plain `solid.move` (no copy) must carry the body's thread record with the body.
/// The record keeps the thread feature's id and its hand; a rigid turn does not flip that hand,
/// and a body left out of the move keeps the record it had. A copied move is covered above.
#[test]
fn a_plain_move_carries_the_bodys_thread_record() {
    // A modelled thread is cut into the body and moves with it; only a cosmetic one has a record to carry.
    {
        let modeled = false;
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"Shaft"}));
        let shaft_feature =
            run(&mut s, "solid.thread", json!({"face":[4,0,4],"designation":"M8-6g","hand":"left","modeled":modeled}))["feature"].clone();
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"base":[40,0,0],"body_name":"Peg","operation":"new"}));
        let peg_feature = run(&mut s, "solid.thread", json!({"face":[44,0,4],"designation":"M8-6g","modeled":modeled}))["feature"].clone();
        assert_ne!(shaft_feature, peg_feature, "modeled {modeled}, before the move: the two threads are different features");

        let (shaft_start, shaft_end, peg_start, peg_end) = {
            let listed = run(&mut s, "model.threads", json!({}));
            let threads = listed["threads"].as_array().unwrap_or_else(|| panic!("modeled {modeled}, before the move: {listed}"));
            let pick = |body: &str| {
                let found: Vec<_> = threads.iter().filter(|t| t["body"] == body).collect();
                assert_eq!(found.len(), 1, "modeled {modeled}, before the move: expected one {body} record, got {listed}");
                found[0]
            };
            let num = |t: &Value, body: &str, key: &str| {
                t[key].as_f64().unwrap_or_else(|| panic!("modeled {modeled}, before the move: {body} {key} is {t}"))
            };
            let shaft = pick("Shaft");
            let peg = pick("Peg");
            (num(shaft, "Shaft", "start"), num(shaft, "Shaft", "end"), num(peg, "Peg", "start"), num(peg, "Peg", "end"))
        };

        let coords_near = |got: &Value, want: [f64; 3], step: &str, what: &str| {
            for (i, want_i) in want.into_iter().enumerate() {
                let g = got.get(i).and_then(Value::as_f64);
                assert!(g.is_some_and(|g| (g - want_i).abs() < 1e-6), "modeled {modeled}, {step}: {what}[{i}] is {got}, expected {want:?}");
            }
        };
        let scalar_near = |got: &Value, want: f64, step: &str, what: &str| {
            let g = got.as_f64();
            assert!(g.is_some_and(|g| (g - want).abs() < 1e-6), "modeled {modeled}, {step}: {what} is {got}, expected {want}");
        };
        let expect = |s: &mut Session, step: &str, shaft_point: [f64; 3], shaft_axis: [f64; 3]| {
            let listed = run(s, "model.threads", json!({}));
            let threads = listed["threads"].as_array().unwrap_or_else(|| panic!("modeled {modeled}, {step}: {listed}"));
            assert_eq!(threads.len(), 2, "modeled {modeled}, {step}: expected one record each for Shaft and Peg, got {listed}");
            for (body, feature, point, axis, hand, start, end) in [
                ("Shaft", &shaft_feature, shaft_point, shaft_axis, "left", shaft_start, shaft_end),
                ("Peg", &peg_feature, [40.0, 0.0, 0.0], [0.0, 0.0, 1.0], "right", peg_start, peg_end),
            ] {
                let found: Vec<_> = threads.iter().filter(|t| t["body"] == body).collect();
                assert_eq!(found.len(), 1, "modeled {modeled}, {step}: expected one {body} record, got {listed}");
                let t = found[0];
                coords_near(&t["axis_point"], point, step, &format!("{body} axis_point"));
                coords_near(&t["axis"], axis, step, &format!("{body} axis"));
                assert_eq!(t["feature"], *feature, "modeled {modeled}, {step}: {body} feature id, got {t}");
                assert_eq!(t["body"], body, "modeled {modeled}, {step}: body, got {t}");
                assert_eq!(t["hand"], hand, "modeled {modeled}, {step}: {body} hand, got {t}");
                assert_eq!(t["designation"], "M8-6g", "modeled {modeled}, {step}: {body} designation, got {t}");
                scalar_near(&t["start"], start, step, &format!("{body} start"));
                scalar_near(&t["end"], end, step, &format!("{body} end"));
            }
        };
        let body_names = |s: &Session| {
            let mut names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
            names.sort();
            names
        };
        let at_origin = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let translated = ([30.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        // Right-hand quarter turn about +X: (x, y, z) relative to the pivot maps to (x, -z, y).
        let turned = ([30.0, 0.0, 0.0], [0.0, -1.0, 0.0]);

        expect(&mut s, "before the move", at_origin.0, at_origin.1);

        let moved = run(&mut s, "solid.move", json!({"bodies":["Shaft"],"translate":[30,0,0]}));
        assert_eq!(moved["created_bodies"], json!([]), "modeled {modeled}, after the 30 mm move: a plain move must not create a copy: {moved}");
        assert_eq!(
            body_names(&s),
            ["Peg".to_string(), "Shaft".to_string()],
            "modeled {modeled}, after the 30 mm move: Shaft stays the moved body and Peg stays"
        );
        expect(&mut s, "after the 30 mm move", translated.0, translated.1);
        let contains = |at: [f64; 3]| {
            let state = s.model.state();
            let shaft = state.body("Shaft").unwrap_or_else(|| panic!("modeled {modeled}, after the 30 mm move: Shaft is gone"));
            shaft.body.classify_point(Vec3::new(at[0], at[1], at[2])).unwrap() == solidcraft_kernel::PointClass::Inside
        };
        assert!(contains([30.0, 0.0, 4.0]), "modeled {modeled}, after the 30 mm move: the shaft should contain [30, 0, 4]");
        assert!(!contains([0.0, 0.0, 4.0]), "modeled {modeled}, after the 30 mm move: the shaft should not contain [0, 0, 4]");

        let turned_reply = run(&mut s, "solid.move", json!({"bodies":["Shaft"],"axis":[1,0,0],"angle":"90 deg","origin":[30,0,0]}));
        assert_eq!(
            turned_reply["created_bodies"],
            json!([]),
            "modeled {modeled}, after the 90 deg turn: a plain move must not create a copy: {turned_reply}"
        );
        assert_eq!(body_names(&s), ["Peg".to_string(), "Shaft".to_string()], "modeled {modeled}, after the 90 deg turn: Shaft and Peg only");
        expect(&mut s, "after the 90 deg turn", turned.0, turned.1);

        run(&mut s, "edit.undo", json!({}));
        expect(&mut s, "after undoing the turn", translated.0, translated.1);
        run(&mut s, "edit.undo", json!({}));
        expect(&mut s, "after undoing the move", at_origin.0, at_origin.1);
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "edit.redo", json!({}));
        expect(&mut s, "after redoing both", turned.0, turned.1);

        let folder = crate::tests::Folder::new(&format!("plain-move-thread-record-{modeled}"));
        let path = folder.path("move.sc");
        run(&mut s, "file.save_as", json!({"path":path,"format":"container","cache":true}));
        let mut reopened = Session::default();
        run(&mut reopened, "doc.open", json!({"path":path,"read_only":true}));
        assert_eq!(reopened.model.last_recomputed, 0, "modeled {modeled}, reopened: reopen should reuse the saved model");
        expect(&mut reopened, "reopened", turned.0, turned.1);
        let mut rebuilt = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        expect(&mut rebuilt, "rebuilt", turned.0, turned.1);
        std::fs::remove_dir_all(&folder.0).unwrap();
    }
}

/// #16875: a modelled thread starts its groove where the face's own cylinder starts, round its axis
/// and along it, so the groove turns with the part. A shaft threaded and then turned, and the same
/// shaft turned and then threaded (its pick turned with it), are one solid: the same volume, and
/// the same centre of mass, which the groove moves off the axis. That holds turned 90° about its
/// own axis, and turned 180° about x, end over end, its axis then read the other way round
/// (`kernel::CylinderStart::reversed`). A thread saved without
/// `start_on_face` (an older design's) keeps its groove on the world axes, as it was made: turned
/// and then threaded, the shaft's groove lands where an unturned shaft's does.
#[test]
fn a_modelled_threads_groove_turns_with_the_part() {
    // The `start_on_face` the design's one Thread is saved with, if any.
    fn saved_start_on_face(saved: &str) -> Option<bool> {
        fn find(v: &Value) -> Option<bool> {
            match v {
                Value::Object(m) => m.get("start_on_face").and_then(Value::as_bool).or_else(|| m.values().find_map(find)),
                Value::Array(a) => a.iter().find_map(find),
                _ => None,
            }
        }
        find(&serde_json::from_str(saved).unwrap())
    }
    // A turn of the shaft about an axis through the origin, and its pick (5, 0, 4) turned with it
    // (`from`, the origin, stays).
    let about_z = (json!([0, 0, 1]), "90 deg", json!([0, 5, 4]));
    let about_x = (json!([1, 0, 0]), "180 deg", json!([5, 0, -4]));
    // Volume and centre of mass of the M10 shaft (radius 5, 8 long on z), turned before the
    // thread (`(true, turn)`), after it (`(false, turn)`), or not at all.
    let thread = |turn: Option<(bool, &(Value, &str, Value))>, start_on_face: Option<bool>, clearance: Option<f64>| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 8, "operation": "new", "body_name": "T"}));
        let turn_shaft = |s: &mut Session, (axis, angle, _): &(Value, &str, Value)| {
            run(s, "solid.move", json!({"bodies": ["T"], "axis": axis, "angle": angle}));
        };
        let mut p = json!({"face": [5, 0, 4], "designation": "M10", "modeled": true, "from": [0, 0, 0]});
        if let Some((true, turn)) = turn {
            turn_shaft(&mut s, turn);
            p["face"] = turn.2.clone();
        }
        if let Some(on) = start_on_face {
            p["start_on_face"] = json!(on);
        }
        if let Some(c) = clearance {
            p["clearance"] = json!(c);
        }
        run(&mut s, "solid.thread", p);
        if let Some((false, turn)) = turn {
            turn_shaft(&mut s, turn);
        }
        let saved = s.doc.to_json();
        let m = run(&mut s, "inspect.measure", json!({}));
        let b = &m["bodies"][0];
        let c = |i: usize| b["center_of_mass"][i].as_f64().unwrap();
        (b["volume_mm3"].as_f64().unwrap(), Vec3::new(c(0), c(1), c(2)), saved)
    };
    let same = |a: &(f64, Vec3, String), b: &(f64, Vec3, String), what: &str| {
        assert!((a.0 - b.0).abs() <= 1e-9 * a.0 && a.1.dist(b.1) <= 1e-8, "{what}: {} {:?} vs {} {:?}", a.0, a.1, b.0, b.1);
    };
    for (turn, what) in [(&about_z, "90° about z"), (&about_x, "180° about x")] {
        let after = thread(Some((false, turn)), None, None);
        let before = thread(Some((true, turn)), None, None);
        // The groove moves the centre of mass off the axis, so equal centres say where it lies.
        assert!(after.1.x.det_hypot(after.1.y) > 1e-3, "{what}: {:?}", after.1);
        same(&after, &before, &format!("{what}: threaded then turned, and turned then threaded"));
        assert_eq!(saved_start_on_face(&after.2), Some(true), "{what}: a new thread saves start_on_face");
    }
    // A clearance (#4087) moves the groove's profile in, not where it starts.
    let after = thread(Some((false, &about_z)), None, None);
    let loose = [false, true].map(|first| thread(Some((first, &about_z)), None, Some(0.1)));
    assert!(loose[0].0 < after.0 - 1.0, "the clearance takes material: {} vs {}", loose[0].0, after.0);
    same(&loose[0], &loose[1], "with a clearance, threaded then turned, and turned then threaded");
    // An older design's thread: its groove stays on the world axes, whichever way the shaft was turned.
    let old_turned = thread(Some((true, &about_z)), Some(false), None);
    let old_unturned = thread(None, Some(false), None);
    same(&old_turned, &old_unturned, "an older thread on a turned shaft and on an unturned one");
    assert_eq!(saved_start_on_face(&old_turned.2), None, "an older thread saves no start_on_face");
}

/// #16875: a new thread starts on its face's own frame only where the document knows how far round
/// that frame's circle starts (`face_seam`): on a Cylinder's side, and on an extruded sketch
/// circle's, whose circle starts on its sketch's x axis. An M10 rod 8 long on Z, made as a sketch
/// circle on XY extruded, as a Cylinder written to STEP and read back, and as the extruded circle
/// written to STEP and read back. On each, unturned, a new thread is the solid an older one is
/// (`start_on_face: false`, on the world axes): the same volume and centre of mass. Offset Face
/// then moves its first flank exactly, as a sweep, with no approximate-flank warning (#14683). The
/// extruded circle's thread turns with it too: threaded and then turned 90° about Z, it is the rod
/// turned and then threaded. An imported rod's thread starts on the world axes, as an older one.
#[cfg(feature = "solidcore")]
#[test]
fn a_thread_on_an_extruded_circle_or_an_imported_rod_starts_where_it_did_and_offsets_exactly() {
    const NOTE: &str = "such as a thread's flank, was moved approximately";
    fn sketch_rod(s: &mut Session) {
        run(s, "sketch.create", json!({"plane": "XY"}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 5}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": 8, "body_name": "T"}));
    }
    fn imported(source: &Session) -> Session {
        let step = solidcraft_io::export(&source.model.state(), &[], solidcraft_io::Format::STEP, "T").unwrap();
        let imported = solidcraft_io::step_import_feature(&step, "rod.step").unwrap();
        let mut doc = solidcraft_doc::Document::new("Imported rod");
        let import = doc.add_feature(imported.kind, None).unwrap();
        doc.feature_mut(import).unwrap().body_names = imported.body_names;
        Session::new(doc)
    }
    let make = |what: &str| {
        let mut s = Session::default();
        match what {
            "a sketch circle extruded" => sketch_rod(&mut s),
            "a Cylinder read back from STEP" => {
                run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 8, "body_name": "T"}));
                s = imported(&s);
            }
            _ => {
                sketch_rod(&mut s);
                s = imported(&s);
            }
        }
        s
    };
    let measured = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        let b = &m["bodies"][0];
        let c = |i: usize| b["center_of_mass"][i].as_f64().unwrap();
        (b["volume_mm3"].as_f64().unwrap(), Vec3::new(c(0), c(1), c(2)))
    };
    let same = |a: (f64, Vec3), b: (f64, Vec3), what: &str| {
        assert!((a.0 - b.0).abs() <= 1e-9 * a.0 && a.1.dist(b.1) <= 1e-8, "{what}: {} {:?} vs {} {:?}", a.0, a.1, b.0, b.1);
    };
    let thread = |s: &mut Session, face: Value, start_on_face: Option<bool>| {
        let mut p = json!({"face": face, "designation": "M10", "modeled": true, "from": [0, 0, 0]});
        if let Some(on) = start_on_face {
            p["start_on_face"] = json!(on);
        }
        run(s, "solid.thread", p);
    };
    for what in ["a sketch circle extruded", "a Cylinder read back from STEP", "a sketch circle read back from STEP"] {
        let mut new = make(what);
        thread(&mut new, json!([5, 0, 4]), None);
        let mut old = make(what);
        thread(&mut old, json!([5, 0, 4]), Some(false));
        let made = measured(&mut new);
        assert!(made.1.x.det_hypot(made.1.y) > 1e-3, "{what}: {:?}", made.1);
        same(made, measured(&mut old), &format!("{what}: a new thread and an older one"));
        let body = new.model.state().bodies[0].name.clone();
        let flank = {
            let state = new.model.state();
            let b = state.body(&body).unwrap();
            let i = b.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
            solidcraft_doc::naming::face_names(b)[i].clone()
        };
        run(&mut new, "solid.offset_face", json!({"faces": [flank], "distance": "-0.05"}));
        let warned = new.model.results.last().and_then(|r| r.warning.as_deref()).is_some_and(|w| w.contains(NOTE));
        assert!(!warned, "{what}: Offset Face moved the flank approximately");
        let state = new.model.state();
        let exact = state
            .body(&body)
            .unwrap()
            .body
            .record()
            .faces
            .iter()
            .any(|f| matches!(&f.surface, Surface::Sweep { definition } if definition.normal_offset.is_some()));
        assert!(exact, "{what}: the moved flank keeps its exact definition");
    }
    // The extruded circle's thread turns with the rod.
    let turned = |first: bool| {
        let mut s = make("a sketch circle extruded");
        let turn = |s: &mut Session| {
            run(s, "solid.move", json!({"bodies": ["T"], "axis": [0, 0, 1], "angle": "90 deg"}));
        };
        if first {
            turn(&mut s);
            thread(&mut s, json!([0, 5, 4]), None);
        } else {
            thread(&mut s, json!([5, 0, 4]), None);
            turn(&mut s);
        }
        measured(&mut s)
    };
    same(turned(false), turned(true), "a sketch circle extruded: threaded then turned, and turned then threaded");
}

/// #16875: on a rod built as a primitive along a world axis, a new thread's groove starts on the y
/// axis of the plane the rod was built on (its record frame, turned by the seam's angle, turned
/// back with the same sine and cosine, with no rounding across that axis), at the rod's base. Along
/// Z and X that is where an older thread (no `start_on_face`) starts, the thread's axis crossed
/// with world X (world Y along X), from the lower end of the axis, so the two are one solid, to the
/// last bit of their volume and centre of mass. Along Y it is half a turn round from there: the
/// same volume, and the centre of mass turned half a turn about the axis. Along -Z, -X and -Y the
/// rod is the one along Z, X or Y turned end over end (about X, Z and Z), its frame with it, and
/// its new thread is that rod's thread turned with it.
#[test]
fn a_new_thread_on_a_world_axis_rod_starts_where_an_older_one_does_or_turns_with_the_rod() {
    // Volume and centre of mass of the M10 rod (radius 5, 8 long) along `axis` from the origin,
    // threaded, then turned half a turn about `turn`.
    let thread = |axis: Vec3, start_on_face: Option<bool>, turn: Option<[i32; 3]>| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 8, "axis": [axis.x, axis.y, axis.z], "body_name": "T"}));
        let across = if axis.z == 0.0 { Vec3::new(0.0, 0.0, 1.0) } else { Vec3::new(1.0, 0.0, 0.0) };
        let face = across * 5.0 + axis * 4.0;
        let mut p = json!({"face": [face.x, face.y, face.z], "designation": "M10", "modeled": true, "from": [0, 0, 0]});
        if let Some(on) = start_on_face {
            p["start_on_face"] = json!(on);
        }
        run(&mut s, "solid.thread", p);
        if let Some(about) = turn {
            run(&mut s, "solid.move", json!({"bodies": ["T"], "axis": about, "angle": "180 deg"}));
        }
        let m = run(&mut s, "inspect.measure", json!({}));
        let b = &m["bodies"][0];
        let c = |i: usize| b["center_of_mass"][i].as_f64().unwrap();
        (b["volume_mm3"].as_f64().unwrap(), Vec3::new(c(0), c(1), c(2)))
    };
    let (x, y, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
    for axis in [z, x] {
        let (new, old) = (thread(axis, None, None), thread(axis, Some(false), None));
        assert_eq!(new, old, "along {axis:?}: a new thread and an older one");
    }
    let (new, old) = (thread(y, None, None), thread(y, Some(false), None));
    assert!((new.0 - old.0).abs() <= 1e-9 * old.0, "along y: volume {} vs {}", new.0, old.0);
    let off = |c: Vec3| c - y * c.dot(y);
    assert!(off(old.1).len() > 1e-3, "along y: the groove moves the centre of mass off the axis: {:?}", old.1);
    assert!((new.1.dot(y) - old.1.dot(y)).abs() <= 1e-8, "along y: {:?} vs {:?}", new.1, old.1);
    assert!((off(new.1) + off(old.1)).len() <= 1e-8, "along y: {:?} is not {:?} turned half a turn", new.1, old.1);
    for (axis, about) in [(z, [1, 0, 0]), (x, [0, 0, 1]), (y, [0, 0, 1])] {
        let (new, turned) = (thread(-axis, None, None), thread(axis, None, Some(about)));
        assert!(
            (new.0 - turned.0).abs() <= 1e-9 * turned.0 && new.1.dist(turned.1) <= 1e-8,
            "along {:?}: {} {:?}, the rod along {axis:?} threaded and turned about {about:?}: {} {:?}",
            -axis,
            new.0,
            new.1,
            turned.0,
            turned.1
        );
    }
}

/// #310: a saved plain `solid.move` (no copy) that lists the same body more than once applies
/// that one rigid motion once per listing, to the body and to each of that body's thread records.
/// The record ends where the body ends. Hand, feature id, designation, class, start and end
/// stay. A body left out of the move does not move.
#[test]
fn a_plain_move_that_names_a_body_more_than_once_carries_its_thread_record() {
    // A modelled thread is cut into the body and moves with it; only a cosmetic one has a record to carry.
    {
        let modeled = false;
        let prepare = || {
            let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
            run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"body_name":"Shaft"}));
            let shaft_feature =
                run(&mut s, "solid.thread", json!({"face":[4,0,4],"designation":"M8-6g","hand":"left","modeled":modeled}))["feature"].clone();
            run(&mut s, "solid.cylinder", json!({"radius":4,"height":8,"base":[40,0,0],"body_name":"Peg","operation":"new"}));
            let peg_feature = run(&mut s, "solid.thread", json!({"face":[44,0,4],"designation":"M8-6g","modeled":modeled}))["feature"].clone();
            assert_ne!(shaft_feature, peg_feature, "modeled {modeled}, before the move: the two threads are different features");
            let (shaft_start, shaft_end, peg_start, peg_end) = {
                let listed = run(&mut s, "model.threads", json!({}));
                let threads = listed["threads"].as_array().unwrap_or_else(|| panic!("modeled {modeled}, before the move: {listed}"));
                let pick = |body: &str| {
                    let found: Vec<_> = threads.iter().filter(|t| t["body"] == body).collect();
                    assert_eq!(found.len(), 1, "modeled {modeled}, before the move: expected one {body} record, got {listed}");
                    found[0]
                };
                let num = |t: &Value, body: &str, key: &str| {
                    t[key].as_f64().unwrap_or_else(|| panic!("modeled {modeled}, before the move: {body} {key} is {t}"))
                };
                let shaft = pick("Shaft");
                let peg = pick("Peg");
                (num(shaft, "Shaft", "start"), num(shaft, "Shaft", "end"), num(peg, "Peg", "start"), num(peg, "Peg", "end"))
            };
            (s, shaft_feature, peg_feature, shaft_start, shaft_end, peg_start, peg_end)
        };
        let coords_near = |got: &Value, want: [f64; 3], step: &str, what: &str| {
            for (i, want_i) in want.into_iter().enumerate() {
                let g = got.get(i).and_then(Value::as_f64);
                assert!(g.is_some_and(|g| (g - want_i).abs() < 1e-6), "modeled {modeled}, {step}: {what}[{i}] is {got}, expected {want:?}");
            }
        };
        let scalar_near = |got: &Value, want: f64, step: &str, what: &str| {
            let g = got.as_f64();
            assert!(g.is_some_and(|g| (g - want).abs() < 1e-6), "modeled {modeled}, {step}: {what} is {got}, expected {want}");
        };
        let expect = |s: &mut Session,
                      step: &str,
                      shaft_feature: &Value,
                      peg_feature: &Value,
                      shaft_start: f64,
                      shaft_end: f64,
                      peg_start: f64,
                      peg_end: f64,
                      shaft_point: [f64; 3],
                      shaft_axis: [f64; 3]| {
            let listed = run(s, "model.threads", json!({}));
            let threads = listed["threads"].as_array().unwrap_or_else(|| panic!("modeled {modeled}, {step}: {listed}"));
            assert_eq!(threads.len(), 2, "modeled {modeled}, {step}: expected one record each for Shaft and Peg, got {listed}");
            for (body, feature, point, axis, hand, start, end) in [
                ("Shaft", shaft_feature, shaft_point, shaft_axis, "left", shaft_start, shaft_end),
                ("Peg", peg_feature, [40.0, 0.0, 0.0], [0.0, 0.0, 1.0], "right", peg_start, peg_end),
            ] {
                let found: Vec<_> = threads.iter().filter(|t| t["body"] == body).collect();
                assert_eq!(found.len(), 1, "modeled {modeled}, {step}: expected one {body} record, got {listed}");
                let t = found[0];
                coords_near(&t["axis_point"], point, step, &format!("{body} axis_point"));
                coords_near(&t["axis"], axis, step, &format!("{body} axis"));
                assert_eq!(t["feature"], *feature, "modeled {modeled}, {step}: {body} feature id, got {t}");
                assert_eq!(t["body"], body, "modeled {modeled}, {step}: body, got {t}");
                assert_eq!(t["hand"], hand, "modeled {modeled}, {step}: {body} hand, got {t}");
                assert_eq!(t["designation"], "M8-6g", "modeled {modeled}, {step}: {body} designation, got {t}");
                scalar_near(&t["start"], start, step, &format!("{body} start"));
                scalar_near(&t["end"], end, step, &format!("{body} end"));
            }
        };
        let class_at = |s: &Session, at: [f64; 3], step: &str| {
            let state = s.model.state();
            let shaft = state.body("Shaft").unwrap_or_else(|| panic!("modeled {modeled}, {step}: Shaft is gone"));
            shaft
                .body
                .classify_point(Vec3::new(at[0], at[1], at[2]))
                .unwrap_or_else(|err| panic!("modeled {modeled}, {step}: classify_point {at:?} failed: {err}"))
        };
        let at_origin = ([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);

        // Two listings of +30 mm: the body and its record both end at x = 60.
        {
            let (mut s, shaft_feature, peg_feature, shaft_start, shaft_end, peg_start, peg_end) = prepare();
            expect(&mut s, "before the move", &shaft_feature, &peg_feature, shaft_start, shaft_end, peg_start, peg_end, at_origin.0, at_origin.1);
            let moved = run_as_saved(&mut s, "solid.move", json!({"bodies":["Shaft"],"translate":[30,0,0]}), &["Shaft", "Shaft"]);
            assert_eq!(
                moved["created_bodies"],
                json!([]),
                "modeled {modeled}, after naming Shaft twice: a plain move must not create a copy: {moved}"
            );
            let step = "after naming Shaft twice";
            assert_eq!(
                class_at(&s, [60.0, 0.0, 4.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should contain [60, 0, 4]"
            );
            assert_ne!(
                class_at(&s, [30.0, 0.0, 4.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should not contain [30, 0, 4]"
            );
            assert_ne!(
                class_at(&s, [0.0, 0.0, 4.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should not contain [0, 0, 4]"
            );
            expect(&mut s, step, &shaft_feature, &peg_feature, shaft_start, shaft_end, peg_start, peg_end, [60.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
            run(&mut s, "edit.undo", json!({}));
            expect(&mut s, "after one undo", &shaft_feature, &peg_feature, shaft_start, shaft_end, peg_start, peg_end, at_origin.0, at_origin.1);
        }

        // Three listings of +30 mm land at x = 90.
        {
            let (mut s, shaft_feature, peg_feature, shaft_start, shaft_end, peg_start, peg_end) = prepare();
            expect(
                &mut s,
                "before the three-name move",
                &shaft_feature,
                &peg_feature,
                shaft_start,
                shaft_end,
                peg_start,
                peg_end,
                at_origin.0,
                at_origin.1,
            );
            let moved = run_as_saved(&mut s, "solid.move", json!({"bodies":["Shaft"],"translate":[30,0,0]}), &["Shaft", "Shaft", "Shaft"]);
            assert_eq!(
                moved["created_bodies"],
                json!([]),
                "modeled {modeled}, after naming Shaft three times: a plain move must not create a copy: {moved}"
            );
            let step = "after naming Shaft three times";
            assert_eq!(
                class_at(&s, [90.0, 0.0, 4.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should contain [90, 0, 4]"
            );
            assert_ne!(
                class_at(&s, [30.0, 0.0, 4.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should not contain [30, 0, 4]"
            );
            expect(&mut s, step, &shaft_feature, &peg_feature, shaft_start, shaft_end, peg_start, peg_end, [90.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        }

        // Two right-hand quarter turns about +X: (x, y, z) -> (x, -z, y) each time,
        // so the axis [0, 0, 1] becomes [0, 0, -1] and the axis point stays at the origin.
        {
            let (mut s, shaft_feature, peg_feature, shaft_start, shaft_end, peg_start, peg_end) = prepare();
            expect(
                &mut s,
                "before the two turns",
                &shaft_feature,
                &peg_feature,
                shaft_start,
                shaft_end,
                peg_start,
                peg_end,
                at_origin.0,
                at_origin.1,
            );
            let moved =
                run_as_saved(&mut s, "solid.move", json!({"bodies":["Shaft"],"axis":[1,0,0],"angle":"90 deg","origin":[0,0,0]}), &["Shaft", "Shaft"]);
            assert_eq!(moved["created_bodies"], json!([]), "modeled {modeled}, after two 90 deg turns: a plain move must not create a copy: {moved}");
            let step = "after two 90 deg turns about +X";
            // (0, 0, 4) -> (0, -4, 0) -> (0, 0, -4). One turn would still contain (0, -4, 0).
            assert_eq!(
                class_at(&s, [0.0, 0.0, -4.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should contain [0, 0, -4]"
            );
            assert_ne!(
                class_at(&s, [0.0, -4.0, 0.0], step),
                solidcraft_kernel::PointClass::Inside,
                "modeled {modeled}, {step}: the shaft should not contain [0, -4, 0]"
            );
            expect(&mut s, step, &shaft_feature, &peg_feature, shaft_start, shaft_end, peg_start, peg_end, [0.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        }
    }
}

/// Ungrounded "Part" with Shaft local z 0..12, translated to world z 100..112, root active.
fn placed_shaft() -> Session {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 12, "body_name": "Shaft"}));
    run(&mut s, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [0, 0, 100]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let bounds = s.world_state().unwrap().body("Shaft").expect("Shaft in the world").mesh().bounds();
    assert!(
        (bounds.min.z - 100.0).abs() < 1e-6 && (bounds.max.z - 112.0).abs() < 1e-6,
        "Shaft should sit at world z 100..112, got {:?}..{:?}",
        bounds.min,
        bounds.max
    );
    s
}

/// `up_to` as `{x, y, z}` on a placed component stops where the array form does.
/// World z 108 is local z 8 on a shaft whose axis parameter runs 0..12.
#[test]
fn placed_thread_up_to_xyz_object_maps_like_an_array() {
    let mut array_session = placed_shaft();
    let array = run(&mut array_session, "solid.thread", json!({"face": [4, 0, 102], "up_to": [4, 0, 108]}));
    let array_end = array["thread"]["end"].as_f64().unwrap();
    // Translation puts local z=0 at world z=100: 108 - 100 = 8 exactly.
    assert_eq!(array_end, 8.0, "{array}");

    let mut s = placed_shaft();
    let reply = run(&mut s, "solid.thread", json!({"face": [4, 0, 102], "up_to": {"x": 4, "y": 0, "z": 108}}));
    let end = reply["thread"]["end"].as_f64().unwrap();
    assert_eq!(end, 8.0, "same as array {array_end}, reply {reply}");
}

/// `face: {point: [x, y, z]}` on a placed component finds the cylinder, as `face: [x, y, z]` does.
#[test]
fn placed_thread_face_point_wrapper_finds_the_cylinder() {
    let mut s = placed_shaft();
    let reply = s.execute("solid.thread", &json!({"face": {"point": [4, 0, 102]}}));
    assert!(reply.is_ok(), "{reply:?}");
}

/// How a shaft's component is placed for the placed-frame tests.
#[derive(Clone, Copy, Debug)]
enum Place {
    Translated,
    Rotated,
    Nested,
}

const PLACES: [Place; 3] = [Place::Translated, Place::Rotated, Place::Nested];

/// A shaft (radius 4, local z 0..12) in a component placed as `place`, root active.
fn shaft_placed(place: Place) -> Session {
    let mut s = Session::default();
    let shaft = |s: &mut Session| {
        run(s, "solid.cylinder", json!({"radius": 4, "height": 12, "body_name": "Shaft"}));
    };
    match place {
        Place::Translated | Place::Rotated => {
            let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
            shaft(&mut s);
            let turn = if matches!(place, Place::Rotated) { json!({"axis": [1, 0, 0], "angle": "90 deg"}) } else { json!({}) };
            let mut p = json!({"occurrence": part["occurrence"], "translate": [30, 40, 100]});
            for (k, v) in turn.as_object().into_iter().flatten() {
                p[k] = v.clone();
            }
            run(&mut s, "occurrence.move", p);
        }
        Place::Nested => {
            let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}));
            let inner = run(&mut s, "component.create", json!({"name": "Inner", "grounded": false}));
            shaft(&mut s);
            run(&mut s, "occurrence.move", json!({"occurrence": inner["occurrence"], "translate": [5, 0, 30], "axis": [0, 1, 0], "angle": "90 deg"}));
            run(&mut s, "occurrence.move", json!({"occurrence": outer["occurrence"], "translate": [20, 10, 70]}));
        }
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// The world point and direction of the shaft's local ones.
fn shaft_world(s: &Session, local: [f64; 3]) -> Value {
    let frames = s.body_frames();
    let (_, _, m) = frames.iter().find(|(w, _, _)| w == "Shaft").expect("Shaft is placed");
    let p = solidcraft_doc::apply_point(m, Vec3::new(local[0], local[1], local[2]));
    json!([p.x, p.y, p.z])
}

fn shaft_world_dir(s: &Session, local: [f64; 3]) -> Value {
    let frames = s.body_frames();
    let (_, _, m) = frames.iter().find(|(w, _, _)| w == "Shaft").expect("Shaft is placed");
    let d = solidcraft_doc::apply_vector(m, Vec3::new(local[0], local[1], local[2]));
    json!([d.x, d.y, d.z])
}

fn thread_end_with(place: Place, limit: impl Fn(&Session) -> Value, what: &str) {
    let mut s = shaft_placed(place);
    let face = shaft_world(&s, [4.0, 0.0, 2.0]);
    let up_to = limit(&s);
    let reply = s.execute("solid.thread", &json!({"face": face, "up_to": up_to}));
    let reply = reply.unwrap_or_else(|e| panic!("{place:?} {what}: {e} (up_to {up_to})"));
    let end = reply["thread"]["end"].as_f64().expect("a thread end");
    // Rigid placement preserves projection: every supplied local point has axial coordinate 8.
    assert_eq!(end, 8.0, "{place:?} {what} (up_to {up_to})");
}

/// an `up_to` point on the axis or off the surface of a placed shaft, in every form.
#[test]
fn placed_thread_up_to_point_off_the_surface_maps_into_the_faces_frame() {
    for place in PLACES {
        let xyz = |v: &Value| json!({"x": v[0], "y": v[1], "z": v[2]});
        thread_end_with(place, |s| shaft_world(s, [4.0, 0.0, 8.0]), "on the surface, array");
        thread_end_with(place, |s| shaft_world(s, [0.0, 0.0, 8.0]), "on the axis, array");
        thread_end_with(place, |s| xyz(&shaft_world(s, [0.0, 0.0, 8.0])), "on the axis, xyz");
        thread_end_with(place, |s| shaft_world(s, [9.0, 0.0, 8.0]), "in the air, array");
        thread_end_with(place, |s| xyz(&shaft_world(s, [9.0, 0.0, 8.0])), "in the air, xyz");
        thread_end_with(place, |s| json!({"point": shaft_world(s, [0.0, 0.0, 8.0])}), "on the axis, point wrapper");
    }
}

/// a plane limit of a placed shaft with its origin off the surface, in every plane form.
#[test]
fn placed_thread_plane_limit_maps_an_origin_off_the_surface() {
    for place in PLACES {
        let normal_form = |s: &Session, origin: Value| json!({"origin": origin, "normal": shaft_world_dir(s, [0.0, 0.0, 1.0])});
        thread_end_with(place, |s| normal_form(s, shaft_world(s, [0.0, 0.0, 8.0])), "plane origin on the axis");
        thread_end_with(place, |s| normal_form(s, shaft_world(s, [9.0, 0.0, 8.0])), "plane origin in the air");
        thread_end_with(place, |s| normal_form(s, shaft_world(s, [4.0, 0.0, 8.0])), "plane origin on the surface");
        thread_end_with(
            place,
            |s| {
                json!({"origin": shaft_world(s, [0.0, 0.0, 8.0]),
                    "x_dir": shaft_world_dir(s, [1.0, 0.0, 0.0]), "y_dir": shaft_world_dir(s, [0.0, 1.0, 0.0])})
            },
            "plane from x_dir and y_dir",
        );
        thread_end_with(
            place,
            |s| {
                let o = shaft_world(s, [0.0, 0.0, 8.0]);
                normal_form(s, json!([o[0].as_f64().unwrap().to_string(), o[1].as_f64().unwrap().to_string(), o[2].as_f64().unwrap().to_string()]))
            },
            "plane origin as expressions",
        );
    }
}

/// an `up_to` named as a root construction plane, on a placed shaft.
#[test]
fn placed_thread_up_to_a_root_construction_plane_maps_into_the_faces_frame() {
    for place in PLACES {
        let mut s = shaft_placed(place);
        let origin = shaft_world(&s, [0.0, 0.0, 4.0]);
        let normal = shaft_world_dir(&s, [0.0, 0.0, 1.0]);
        run(&mut s, "construct.plane.offset", json!({"base": {"origin": origin, "normal": normal}, "offset": 0, "name": "Lim"}));
        let face = shaft_world(&s, [4.0, 0.0, 2.0]);
        let reply = run(&mut s, "solid.thread", json!({"face": face, "up_to": "Lim"}));
        let end = reply["thread"]["end"].as_f64().expect("a thread end");
        assert!((end - 4.0).abs() < 1e-6, "{place:?}: thread end {end}, want 4");
    }
    // The reported case: the root plane XY offset 104 over a shaft translated 100.
    let mut s = placed_shaft();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 104, "name": "Lim"}));
    let reply = run(&mut s, "solid.thread", json!({"face": [4, 0, 102], "up_to": "Lim"}));
    assert!((reply["thread"]["end"].as_f64().unwrap() - 4.0).abs() < 1e-6, "{reply}");
}

/// a malformed `up_to` is refused with the forms it takes, and `{point}` is read as the point.
#[test]
fn thread_up_to_refusals_name_the_forms_it_takes() {
    let mut s = placed_shaft();
    for bad in [json!({"x": 4, "z": 108}), json!({}), json!({"x": "a", "y": 0, "z": 1})] {
        let e = s.execute("solid.thread", &json!({"face": [4, 0, 102], "up_to": bad})).expect_err("refused").to_string();
        assert!(e.contains("[x, y, z]") && !e.contains("plane needs"), "{bad}: {e}");
    }
}

/// a `face` object naming a body that does not exist is refused.
#[test]
fn thread_face_point_with_an_unknown_body_is_refused() {
    let mut s = placed_shaft();
    let e = s.execute("solid.thread", &json!({"face": {"point": [4, 0, 102], "body": "Nope"}})).expect_err("refused").to_string();
    assert!(e.contains("Nope"), "{e}");
    assert!(s.execute("solid.thread", &json!({"face": {"point": [4, 0, 102], "body": "Shaft"}})).is_ok());
}

/// A component's origin plane key names a plane of that part, so from the root it is already in
/// the placed shaft's frame: the thread runs up to the part's XY plane, as an explicit plane does.
#[test]
fn placed_thread_up_to_the_parts_origin_plane_key_ends_on_that_plane() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -4], "radius": 4, "height": 12, "body_name": "Shaft"}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 100]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let key = format!("o:{occurrence}/origin/XY");
    let reply = run(&mut s, "solid.thread", json!({"face": [4, 0, 102], "from": [4, 0, 108], "up_to": key}));
    // The shaft spans local z -4 to 8 (world 96 to 108); from the top end down to the part's XY
    // plane (local z 0) the thread is 8 mm long. Had the key been read in the root frame it would
    // be world z 0, 108 mm away, and the limit would be refused.
    let (a, b) = (reply["thread"]["start"].as_f64().unwrap(), reply["thread"]["end"].as_f64().unwrap());
    assert!(((b - a).abs() - 8.0).abs() < 1e-6, "ends on the part's XY plane, reply {reply}");
}

/// A plane key that names no plane of any part is refused with a reason, never passed through to
/// be read in the wrong frame.
#[test]
fn placed_thread_up_to_an_unmappable_plane_name_is_refused() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 12, "body_name": "Shaft"}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [0, 0, 100]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let e = s.execute("solid.thread", &json!({"face": [4, 0, 102], "up_to": "o:9999/origin/XY"})).expect_err("refused").to_string();
    assert!(e.contains("cannot be mapped") && e.contains("explicit"), "{e}");
}

/// A 1/4-20 BSW tapped hole (Whitworth): no drill table has the series, so the thread service
/// drills its internal minor diameter to 0.001 mm, the handbook H28 (1944)'s basic K = D - 2h with
/// h = 0.640327 P to four places of an inch: 0.25 - 2 x 0.0320 = 0.1860 in, 4.7244 mm, 4.724 mm.
/// The hole goes through at that size, keeps its designation as given, lists its thread inside as
/// Whitworth BSW, 6.35 mm by 25.4/20 mm, and reopens the same; a series named with it must be the
/// designation's.
#[test]
fn a_quarter_inch_bsw_tapped_hole_drills_its_minor_diameter() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let drill: f64 = 4.724;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
    let made =
        run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "thread": "1/4-20 BSW", "series": "whitworth_bsw"}));
    let solidcraft_doc::FeatureKind::Hole { diameter, thread, .. } = &s.doc.feature(made["feature"].as_u64().unwrap()).unwrap().kind else {
        panic!("expected a hole");
    };
    assert_eq!((diameter.to_string(), thread.as_deref()), (format!("{drill} mm"), Some("1/4-20 BSW")));
    let through = 20.0 * 20.0 * 10.0 - PI * (drill / 2.0).det_powi(2) * 10.0;
    assert!((exact_volume(&s, "Plate") - through).abs() < 1e-3, "{}", exact_volume(&s, "Plate"));
    let state = s.model.state();
    let t = &state.threads[0];
    assert_eq!(t.series, ThreadItem::WhitworthBsw);
    assert!(t.internal && (t.major_diameter - 6.35).abs() < 1e-9 && (t.pitch - 25.4 / 20.0).abs() < 1e-12, "{t:?}");
    let before = s.doc.to_json();
    let e = s.execute("solid.hole", &json!({"position": [5, 5, 10], "thread": "1/4-20 BSW", "series": "unc"})).unwrap_err().to_string();
    assert!(e.contains("`1/4-20 BSW` is a Whitworth BSW thread, not UNC"), "{e}");
    assert_eq!(s.doc.to_json(), before);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert!((exact_volume(&reopened, "Plate") - through).abs() < 1e-3);
}

/// A Pg 9 thread (DIN 40430's conduit thread, from publishers' tables: 15.2 mm, 18 threads per
/// inch) on a 15.2 mm gland, cosmetic: listed as the Pg series with its diameter and pitch, the
/// body as it was. Named by its designation, or by the series alone (its key or the catalogue's
/// name), the face is Pg 9, the series' size of its diameter.
#[test]
fn a_pg_thread_is_cosmetic_on_its_conduit_diameter() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let (d, p) = (15.2, 25.4 / 18.0);
    for asked in [json!({"designation": "Pg 9"}), json!({"series": "pg"}), json!({"series": "Pg"}), json!({"designation": "PG9", "series": "pg"})] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"diameter": d, "height": 20, "body_name": "Gland"}));
        let before = exact_volume(&s, "Gland");
        let mut params = asked.clone();
        params["face"] = json!([d / 2.0, 0, 10]);
        let th = run(&mut s, "solid.thread", params);
        let listed = &th["thread"];
        assert_eq!((listed["designation"].as_str(), listed["series"].as_str()), (Some("Pg 9"), Some("pg")), "{asked}: {th}");
        assert!((listed["major_diameter"].as_f64().unwrap() - d).abs() < 1e-9, "{th}");
        assert!((listed["pitch"].as_f64().unwrap() - p).abs() < 1e-9, "{th}");
        assert_eq!(listed["internal"], false, "{th}");
        assert!((exact_volume(&s, "Gland") - before).abs() < 1e-9, "a cosmetic thread leaves the body as it was");
        assert_eq!(s.model.state().threads[0].series, ThreadItem::Pg);
    }
}

/// A Stub Acme thread modelled (the federal handbook H28, part III section XIII): 1/2-10, 29°
/// (14.5° a flank), the basic height h = 0.3 P, the tooth P/2 wide at the pitch diameter d - h and
/// so P/2 - h tan 14.5° (0.4224 P) at its crest on the 12.7 mm major diameter; the groove's root
/// lies the handbook's allowance at the external minor diameter, 0.020 in for 10 threads per inch
/// and coarser (table XII.4), under the basic minor d - 2h. On a shaft of the major diameter over
/// six pitches the groove takes six turns, 2π∫ r w(r) dr each.
#[test]
fn a_stub_acme_thread_cuts_its_basic_groove() {
    let (d, p) = (12.7, 2.54);
    let (h, flank) = (0.3 * p, 14.5f64.to_radians());
    let flat = p / 2.0 - h * flank.det_tan();
    let root = d / 2.0 - h - 0.020 * 25.4 / 2.0;
    let g = solidcraft_doc::thread_forms::groove("1/2-10 Stub ACME", false).unwrap();
    for (got, want, what) in [
        (g.flank_lo, flank, "the -z flank"),
        (g.flank_hi, flank, "the +z flank"),
        (g.crest_r, d / 2.0, "the crest radius"),
        (g.crest_flat, flat, "the crest flat"),
        (g.root_r, root, "the root radius"),
        (g.basic_depth, h, "the basic depth"),
    ] {
        assert!((got - want).abs() < 1e-9, "{what}: {got}, the handbook's {want}");
    }
    let len = 6.0 * p;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": d / 2.0, "height": len, "body_name": "Screw"}));
    let before = exact_volume(&s, "Screw");
    let th = run(&mut s, "solid.thread", json!({"face": [d / 2.0, 0, len / 2.0], "designation": "1/2-10 STUB ACME", "modeled": true}));
    assert!(th["thread"].is_null(), "{th}");
    assert!(s.model.state().body("Screw").unwrap().body.validity().is_empty());
    let want = 6.0 * form_turn(p, flat, d / 2.0, 14.5, 14.5, root, d / 2.0, false);
    let got = before - exact_volume(&s, "Screw");
    assert!((got - want).abs() < want * 1e-4, "removed {got}, six turns of the basic groove {want}");
    assert!(s.doc.to_json().contains(r#""series": "stub_acme""#), "the series is saved");
}

/// The knuckle thread (Rd, DIN 405) has a round form, arcs at crest and root, which the thread
/// service gives no groove: a round form is no polygon to sweep. Modelled, it is refused saying so
/// and the design is left as it was; cosmetic, it is listed: Rd 40 x 1/6, 40 mm with 6 threads per
/// inch (25.4/6 mm), of the knuckle series, and the design reopens with it.
#[test]
fn a_knuckle_thread_is_refused_modelled_and_made_cosmetic() {
    let (d, p) = (40.0, 25.4 / 6.0);
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": d, "height": 30, "body_name": "Spindle"}));
    let before = s.doc.to_json();
    for designation in ["Rd 40 x 1/6", "Rd40"] {
        let e = s.execute("solid.thread", &json!({"face": [20, 0, 15], "designation": designation, "modeled": true})).unwrap_err().to_string();
        assert!(e.contains("round form is not a polygon") && e.contains("can only be cosmetic"), "{designation}: {e}");
        assert_eq!(s.doc.to_json(), before, "{designation}: refused, the design is unchanged");
    }
    let th = run(&mut s, "solid.thread", json!({"face": [20, 0, 15], "designation": "Rd 40 x 1/6"}));
    assert_eq!(th["thread"]["series"], "knuckle", "{th}");
    assert!((th["thread"]["major_diameter"].as_f64().unwrap() - d).abs() < 1e-9, "{th}");
    assert!((th["thread"]["pitch"].as_f64().unwrap() - p).abs() < 1e-9, "{th}");
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    assert_eq!(reopened.model.state().threads.len(), 1);
}

/// 1/4-28 UNF tapped: the thread service's drill is the federal handbook H28's for classes 1B and
/// 2B that leaves nearest 75% of thread, #3 (0.2130 in, 80%) before 7/32 (0.2188 in, 67%), 5.4102
/// mm. The hole goes through at it, takes class 2B, which the service gives the size inside, and
/// lists the thread inside, 25.4/28 mm pitch. The drilled hole is the internal thread's minor
/// diameter: with no class another drill is held from the basic minor diameter, 1/4 in less
/// 1.082532 P = 5.368 mm, to the service's drill, 5.4102 mm.
#[test]
fn a_quarter_28_unf_tapped_hole_drills_the_handbooks_drill() {
    let drill: f64 = 5.4102;
    let plate = || {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
        s
    };
    let mut s = plate();
    let made = run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "direction": [0, 0, -1], "thread": "1/4-28 UNF", "thread_class": "2B"}));
    let solidcraft_doc::FeatureKind::Hole { diameter, thread_class, .. } = &s.doc.feature(made["feature"].as_u64().unwrap()).unwrap().kind else {
        panic!("expected a hole");
    };
    assert_eq!((diameter.to_string(), thread_class.as_deref()), ("5.4102 mm".to_string(), Some("2B")));
    let through = 20.0 * 20.0 * 10.0 - PI * (drill / 2.0).det_powi(2) * 10.0;
    assert!((exact_volume(&s, "Plate") - through).abs() < 1e-3, "{}", exact_volume(&s, "Plate"));
    let state = s.model.state();
    let t = &state.threads[0];
    assert!(t.internal && t.designation == "1/4-28 UNF" && (t.pitch - 25.4 / 28.0).abs() < 1e-12, "{t:?}");
    assert_eq!(t.class.as_deref(), Some("2B"));
    let drilled = |d: f64| {
        let p = json!({"position": [10, 10, 10], "thread": "1/4-28 UNF", "diameter": d});
        plate().execute("solid.hole", &p).err().map(|e| e.to_string())
    };
    assert_eq!((drilled(5.4), drilled(5.41)), (None, None), "inside the range");
    for d in [5.6, 5.8] {
        let e = drilled(d).unwrap_or_default();
        assert!(e.contains("from 5.368 to 5.41 mm") && e.contains("too little of the thread"), "{d} mm: {e}");
    }
    assert!(drilled(5.3).unwrap_or_default().contains("the tap cannot cut"));
}

/// Threads and a tapped hole saved by the last release (format 72: a Thread's `form` beside its
/// designation, a Unified callout with its class in it, ISO metric's form left out) reopen as their
/// series, built as before: 1/4-20 UNC-2A as UNC in class 2A, Tr20x4 as trapezoidal, M10x1 as ISO
/// metric fine, an automatic Unified size as UNC's 1/2-13 on a 12 mm shaft, and the 1/4-20 UNC
/// hole in class 2B. Saved again, they keep their series and no form.
#[test]
fn an_older_designs_threads_reopen_as_their_series() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 3.175, "height": 10, "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 0, 0], "radius": 10, "height": 10, "body_name": "B", "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"base": [80, 0, 0], "radius": 5, "height": 10, "body_name": "C", "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"base": [120, 0, 0], "radius": 6, "height": 10, "body_name": "D", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [160, -20, 0], "length": 40, "width": 40, "height": 10, "body_name": "Plate", "operation": "new"}));
    run(&mut s, "solid.thread", json!({"face": [3.175, 0, 5], "designation": "1/4-20 UNC-2A"}));
    run(&mut s, "solid.thread", json!({"face": [50, 0, 5], "designation": "Tr20x4"}));
    run(&mut s, "solid.thread", json!({"face": [85, 0, 5], "designation": "M10x1"}));
    run(&mut s, "solid.thread", json!({"face": [126, 0, 5], "series": "unc"}));
    run(&mut s, "solid.hole", json!({"position": [180, 0, 10], "direction": [0, 0, -1], "thread": "1/4-20 UNC", "thread_class": "2B"}));
    let listed = |s: &Session| -> Vec<(String, ThreadItem, Option<String>, bool)> {
        let errors: Vec<&String> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        s.model.state().threads.iter().map(|t| (t.designation.clone(), t.series, t.class.clone(), t.internal)).collect()
    };
    let now = listed(&s);
    // A Unified callout is kept as written; Tr20x4 as the thread service spells the size, ISO
    // 2904's Tr 20x4.
    let want = vec![
        ("1/4-20 UNC-2A".to_string(), ThreadItem::Unc, Some("2A".to_string()), false),
        ("Tr 20x4".to_string(), ThreadItem::Trapezoidal, None, false),
        ("M10x1".to_string(), ThreadItem::IsoMetricFine, None, false),
        ("1/2-13 UNC".to_string(), ThreadItem::Unc, None, false),
        ("1/4-20 UNC".to_string(), ThreadItem::Unc, Some("2B".to_string()), true),
    ];
    assert_eq!(now, want);
    // What format 72 wrote: the form beside the designation as given, metric's left out.
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/72");
    old.as_object_mut().unwrap().remove("format_pending");
    for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "thread") {
        let f = f.as_object_mut().unwrap();
        let form = match f.remove("series").as_ref().and_then(Value::as_str) {
            Some("unc") => Some("unified"),
            Some("trapezoidal") => Some("trapezoidal"),
            _ => None,
        };
        if let Some(form) = form {
            f.insert("form".into(), json!(form));
        }
        assert!(f.get("class").is_none(), "a class the callout writes stays in it");
    }
    let reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(listed(&reopened), want);
    let saved: Value = serde_json::from_str(&reopened.doc.to_json()).unwrap();
    let series: Vec<Option<&str>> =
        saved["features"].as_array().unwrap().iter().filter(|f| f["type"] == "thread").map(|f| f.get("series").and_then(Value::as_str)).collect();
    assert_eq!(series, [Some("unc"), Some("trapezoidal"), Some("iso_metric_fine"), Some("unc")]);
    assert!(saved["features"].as_array().unwrap().iter().all(|f| f.get("form").is_none()));
}

/// A design saved before modelled threads set their face to the thread's size opens with the shape
/// it was saved with: as it opens, each of its modelled threads (a Thread's, a tapped Hole's) is
/// marked `face_as_drawn` and cut into its face as drawn, with the basic groove, as the last release
/// cut it. A 9.8 mm shaft threaded M10 stays 9.8 mm over its crests and loses 15/P turns of ISO
/// 68-1's basic external groove clipped at its surface; an 8.5 mm hole tapped M10 is cut from its
/// drill, 8.5 mm across its crests; a 12 mm hole threaded M12, as wide as the thread, is filled in to
/// M12's minor diameter, D1 = 12 - 1.082532 P (ISO 724), and says so. Edited, a thread is made as
/// one made now and loses its mark: the shaft is built up to M10's 10 mm and loses 15/P turns of
/// the whole groove, the tapped hole is set to M10's minor diameter, 10 - 1.082532 P. A thread left
/// as it was keeps its mark, and a design made now carries none.
#[test]
fn an_older_designs_modelled_threads_keep_their_faces_as_drawn_until_edited() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4.9, "height": 15, "body_name": "Shaft"}));
    let shaft_thread = json!({"face": [4.9, 0, 7.5], "designation": "M10", "modeled": true});
    let shaft = run(&mut s, "solid.thread", shaft_thread.clone())["feature"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [20, -10, 0], "length": 20, "width": 20, "height": 10, "body_name": "Plate", "operation": "new"}));
    let tapped = json!({"position": [30, 0, 10], "direction": [0, 0, -1], "diameter": 8.5, "thread": "M10", "modeled": true, "targets": ["Plate"]});
    let hole = run(&mut s, "solid.hole", tapped.clone())["feature"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"corner": [50, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "Blk", "operation": "new"}));
    run(&mut s, "solid.hole", json!({"position": [70, 0, 20], "direction": [0, 0, -1], "diameter": 12, "targets": ["Blk"]}));
    let wide = run(&mut s, "solid.thread", json!({"face": [76, 0, 10], "designation": "M12", "modeled": true}))["feature"].as_u64().unwrap();
    assert!(!s.doc.to_json().contains("face_as_drawn"), "a design made now carries no mark");
    assert!((over_crests(&s, "Shaft") - 10.0).abs() < 1e-6, "made now, the shaft is M10's: {}", over_crests(&s, "Shaft"));
    // What format 72 wrote: no pending changes.
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/72");
    old.as_object_mut().unwrap().remove("format_pending");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let errors: Vec<&String> = reopened.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let as_drawn = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Thread { face_as_drawn, .. } | solidcraft_doc::FeatureKind::Hole { face_as_drawn, .. } => *face_as_drawn,
        kind => panic!("{kind:?}"),
    };
    assert!(as_drawn(&reopened, shaft) && as_drawn(&reopened, hole) && as_drawn(&reopened, wide));
    assert!((over_crests(&reopened, "Shaft") - 9.8).abs() < 1e-6, "{}", over_crests(&reopened, "Shaft"));
    let want = PI * 4.9 * 4.9 * 15.0 - 15.0 / 1.5 * ext_turn(10.0, 1.5, 4.9);
    let got = exact_volume(&reopened, "Shaft");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
    assert!((across_crests(&reopened, "Plate") - 8.5).abs() < 1e-6, "{}", across_crests(&reopened, "Plate"));
    let narrowed = reopened.model.result(wide).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(narrowed.contains("narrowed the 12 mm hole to") && narrowed.contains("M12"), "{narrowed}");
    assert!((across_crests(&reopened, "Blk") - (12.0 - 1.082532 * 1.75)).abs() < 1e-6, "{}", across_crests(&reopened, "Blk"));
    // Edited, the shaft's thread and the tapped hole are made as they would be now.
    run(&mut reopened, "timeline.redefine", json!({"feature": shaft, "command": "solid.thread", "params": shaft_thread}));
    run(&mut reopened, "timeline.redefine", json!({"feature": hole, "command": "solid.hole", "params": tapped}));
    assert!(!as_drawn(&reopened, shaft) && !as_drawn(&reopened, hole) && as_drawn(&reopened, wide));
    assert!((over_crests(&reopened, "Shaft") - 10.0).abs() < 1e-6, "{}", over_crests(&reopened, "Shaft"));
    let want = PI * 25.0 * 15.0 - 15.0 / 1.5 * ext_turn(10.0, 1.5, 5.0);
    let got = exact_volume(&reopened, "Shaft");
    assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
    assert!((across_crests(&reopened, "Plate") - (10.0 - 1.082532 * 1.5)).abs() < 1e-6, "{}", across_crests(&reopened, "Plate"));
    // Saved again, only the thread left as it was carries the mark.
    let marked = |s: &Session| -> Vec<u64> {
        let saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        saved["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f.get("face_as_drawn") == Some(&json!(true)))
            .filter_map(|f| f["id"].as_u64())
            .collect()
    };
    assert_eq!(marked(&reopened), [wide]);
    // An edit of a field does as much: the M12 thread given its length is set to the minor diameter
    // as one made now is, with no warning.
    run(&mut reopened, "timeline.edit", json!({"feature": wide, "set": {"length": "20"}}));
    assert!(!as_drawn(&reopened, wide) && marked(&reopened).is_empty());
    assert!(reopened.model.result(wide).and_then(|r| r.warning.clone()).is_none());
    assert!((across_crests(&reopened, "Blk") - (12.0 - 1.082532 * 1.75)).abs() < 1e-6, "{}", across_crests(&reopened, "Blk"));
}

/// A Thread of a design saved before threads saved their series, with no form and a designation that
/// is a text parameter or expression, takes its series on each rebuild from the words its designation
/// comes to then, as the last release worked its thread out: `'Tr' + number(Lead) + 'x4'` with the
/// number parameter Lead at 20 is Tr20x4, trapezoidal, 20 mm across with a 4 mm pitch; `Size` at
/// Tr20x4 is trapezoidal, and with Size changed to M20 it is ISO metric coarse M20 (ISO 261's
/// 2.5 mm pitch); an inch callout is refused as metric, as before. Edited, a Thread saves the series
/// it is built in and loses its mark (the Tr20x4 made left-handed is saved trapezoidal, the M20 made
/// again ISO metric coarse, so with Size back at Tr20x4 it is refused as a thread made now is). A
/// Thread left as it was keeps its mark, and a design made now carries none.
#[test]
fn an_older_designs_designation_expressions_take_their_series_on_each_rebuild_until_edited() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Lead", "expression": "20", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "Size", "expression": "Tr20x4", "unit": "text"}));
    run(&mut s, "parameters.add", json!({"name": "InchSize", "expression": "1/4-20 UNC", "unit": "text"}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 30, "body_name": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [40, 0, 0], "radius": 10, "height": 30, "body_name": "B", "operation": "new"}));
    run(&mut s, "solid.cylinder", json!({"base": [80, 0, 0], "radius": 3.175, "height": 10, "body_name": "C", "operation": "new"}));
    let lead = run(&mut s, "solid.thread", json!({"face": [10, 0, 15], "designation": "'Tr' + number(Lead) + 'x4'"}))["feature"].as_u64().unwrap();
    let size = run(&mut s, "solid.thread", json!({"face": [50, 0, 15], "designation": "Size"}))["feature"].as_u64().unwrap();
    let inch = run(&mut s, "solid.thread", json!({"face": [83.175, 0, 5], "designation": "InchSize"}))["feature"].as_u64().unwrap();
    assert!(!s.doc.to_json().contains("series_from_designation"), "a design made now carries no mark");
    // What the last release, format 75, wrote: no pending changes, and a Thread with no form names no
    // series.
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/75");
    old.as_object_mut().unwrap().remove("format_pending");
    for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "thread") {
        f.as_object_mut().unwrap().remove("series");
    }
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let takes = |s: &Session, id: u64| {
        matches!(s.doc.feature(id).map(|f| &f.kind), Some(solidcraft_doc::FeatureKind::Thread { series_from_designation: true, .. }))
    };
    let built = |s: &Session, id: u64| s.model.state().threads.iter().find(|t| t.feature == id).map(|t| (t.series, t.major_diameter, t.pitch));
    let is = |got: Option<(ThreadItem, f64, f64)>, series: ThreadItem, major: f64, pitch: f64| matches!(got, Some((was, d, p)) if was == series && (d - major).abs() < 1e-9 && (p - pitch).abs() < 1e-9);
    let error = |s: &Session, id: u64| s.model.result(id).and_then(|r| r.error.clone());
    assert!(takes(&reopened, lead) && takes(&reopened, size) && takes(&reopened, inch));
    assert_eq!((error(&reopened, lead), error(&reopened, size)), (None, None));
    let (tr, sized) = (built(&reopened, lead), built(&reopened, size));
    assert!(is(tr, ThreadItem::Trapezoidal, 20.0, 4.0), "{tr:?}");
    assert!(is(sized, ThreadItem::Trapezoidal, 20.0, 4.0), "{sized:?}");
    let refused = error(&reopened, inch).unwrap_or_default();
    assert!(refused.contains("not metric"), "an inch callout with no form is refused as metric: {refused}");
    // Size changed: the Thread follows it, and keeps its mark.
    run(&mut reopened, "parameters.change", json!({"name": "Size", "expression": "M20"}));
    let m20 = built(&reopened, size);
    assert!(is(m20, ThreadItem::IsoMetricCoarse, 20.0, 2.5), "{m20:?} {:?}", error(&reopened, size));
    assert!(takes(&reopened, size), "a parameter change is no edit of the thread");
    // Edited, each saves the series it is built in and loses its mark.
    run(&mut reopened, "timeline.edit", json!({"feature": lead, "set": {"hand": "left"}}));
    let made_again = json!({"feature": size, "command": "solid.thread", "params": {"face": [50, 0, 15], "designation": "Size"}});
    run(&mut reopened, "timeline.redefine", made_again);
    assert!(!takes(&reopened, lead) && !takes(&reopened, size) && takes(&reopened, inch));
    let tr = built(&reopened, lead);
    assert!(is(tr, ThreadItem::Trapezoidal, 20.0, 4.0), "{tr:?} {:?}", error(&reopened, lead));
    let m20 = built(&reopened, size);
    assert!(is(m20, ThreadItem::IsoMetricCoarse, 20.0, 2.5), "{m20:?} {:?}", error(&reopened, size));
    let saved: Value = serde_json::from_str(&reopened.doc.to_json()).unwrap();
    let field = |id: u64, key: &str| {
        let feature = saved["features"].as_array().unwrap().iter().find(|f| f["id"].as_u64() == Some(id)).cloned();
        feature.and_then(|f| f.get(key).cloned())
    };
    assert_eq!(field(lead, "series"), Some(json!("trapezoidal")));
    assert_eq!(field(size, "series"), None, "ISO metric coarse, the default, is left out");
    let marked: Vec<u64> = saved["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f.get("series_from_designation") == Some(&json!(true)))
        .filter_map(|f| f["id"].as_u64())
        .collect();
    assert_eq!(marked, [inch]);
    // The edited M20 thread's series is checked as a thread made now is.
    run(&mut reopened, "parameters.change", json!({"name": "Size", "expression": "Tr20x4"}));
    let refused = error(&reopened, size).unwrap_or_default();
    assert!(refused.contains("Tr20x4") && built(&reopened, size).is_none(), "{refused}");
}

/// A design saved by 0.52.0 (format 75) keeps the drills its tapped holes were saved with. That
/// release drilled 1/4-28 UNF 5.45 mm from its own table; the thread service drills it 5.4102 mm,
/// the handbook's #3, and with no class takes no drill over that. A hole tapped `1/4-28 UNF` and
/// one tapped `Size`, a text parameter at 1/4-28 UNF, whose drill was left to the thread, both saved
/// at 5.45 mm, open with bores 5.45 mm across. With Size at 5/16-24 UNF the second takes the
/// service's drill for that size, as a newly picked size does, and back at 1/4-28 UNF its saved
/// 5.45 mm again. An edit that keeps the size and gives the saved drill, as the Hole window sends
/// it, keeps the drill and the mark, as does an edit of another field; an edit that gives another
/// drill, picks another size or gives no drill is drilled as the command decides and drops the
/// mark. A design made now carries none, and a hole made now is refused 5.45 mm.
#[test]
fn a_0_52_designs_tapped_holes_keep_the_drills_they_were_saved_with() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "Size", "expression": "1/4-28 UNF", "unit": "text"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Driven", "operation": "new"}));
    let tapped = json!({"position": [10, 10, 10], "direction": [0, 0, -1], "thread": "1/4-28 UNF", "targets": ["Plate"]});
    let literal = run(&mut s, "solid.hole", tapped.clone())["feature"].as_u64().unwrap();
    let by_size = json!({"position": [50, 10, 10], "direction": [0, 0, -1], "thread": "Size", "targets": ["Driven"]});
    let driven = run(&mut s, "solid.hole", by_size.clone())["feature"].as_u64().unwrap();
    assert!(!s.doc.to_json().contains("saved_drill_for"), "a design made now carries no mark");
    // What 0.52.0, format 75, wrote: no pending changes, and its own table's drill for 1/4-28 UNF.
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    old["format"] = json!("solidcraft/75");
    old.as_object_mut().unwrap().remove("format_pending");
    for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "hole") {
        f["diameter"] = json!("5.45 mm");
    }
    let open = || Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let mut reopened = open();
    let errors: Vec<&String> = reopened.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mark = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        solidcraft_doc::FeatureKind::Hole { saved_drill_for, .. } => saved_drill_for.clone(),
        kind => panic!("{kind:?}"),
    };
    let drill = |size: &str| solidcraft_doc::read_thread(size).unwrap().tap_drill().unwrap();
    let drilled = |s: &Session, body: &str, want: f64| {
        let bore = across_crests(s, body);
        assert!((bore - want).abs() < 1e-6, "{body}: a bore {bore} mm across, not {want} mm");
    };
    assert_eq!((mark(&reopened, literal).as_deref(), mark(&reopened, driven).as_deref()), (Some("1/4-28 UNF"), Some("1/4-28 UNF")));
    drilled(&reopened, "Plate", 5.45);
    drilled(&reopened, "Driven", 5.45);
    // Another size through the parameter takes the service's drill for it; back at the size it was
    // saved for, the hole takes its saved drill again. A parameter change is no edit of the hole.
    run(&mut reopened, "parameters.change", json!({"name": "Size", "expression": "5/16-24 UNF"}));
    drilled(&reopened, "Driven", drill("5/16-24 UNF"));
    run(&mut reopened, "parameters.change", json!({"name": "Size", "expression": "1/4-28 UNF"}));
    drilled(&reopened, "Driven", 5.45);
    assert_eq!(mark(&reopened, driven).as_deref(), Some("1/4-28 UNF"));
    // Edited at their size and given the saved drill, as the Hole window sends it, and deeper: both
    // keep 5.45 mm and their marks, and the second goes on following its parameter.
    for (id, params) in [(literal, &tapped), (driven, &by_size)] {
        let mut params = params.clone();
        params["diameter"] = json!("5.45 mm");
        params["depth"] = json!(8);
        run(&mut reopened, "timeline.redefine", json!({"feature": id, "command": "solid.hole", "params": params}));
        assert_eq!(mark(&reopened, id).as_deref(), Some("1/4-28 UNF"));
    }
    drilled(&reopened, "Plate", 5.45);
    drilled(&reopened, "Driven", 5.45);
    run(&mut reopened, "parameters.change", json!({"name": "Size", "expression": "5/16-24 UNF"}));
    drilled(&reopened, "Driven", drill("5/16-24 UNF"));
    run(&mut reopened, "parameters.change", json!({"name": "Size", "expression": "1/4-28 UNF"}));
    // A hole made now is drilled as the thread service accepts: 5.45 mm is refused.
    let new_hole = json!({"position": [4, 4, 10], "direction": [0, 0, -1], "thread": "1/4-28 UNF", "diameter": "5.45 mm", "targets": ["Plate"]});
    let refused = reopened.execute("solid.hole", &new_hole).unwrap_err().to_string();
    assert!(refused.contains("from 5.368 to 5.41 mm"), "{refused}");
    // An edit of another field keeps the mark; one of the drill drops it, and the drill left to
    // the thread is the service's.
    run(&mut reopened, "timeline.edit", json!({"feature": driven, "set": {"depth": "9"}}));
    assert_eq!(mark(&reopened, driven).as_deref(), Some("1/4-28 UNF"));
    drilled(&reopened, "Driven", 5.45);
    run(&mut reopened, "timeline.edit", json!({"feature": driven, "set": {"diameter": "5.4 mm"}}));
    assert_eq!(mark(&reopened, driven), None);
    drilled(&reopened, "Driven", drill("1/4-28 UNF"));
    // Made at another size, with no drill as the Hole window sends a new size, the hole takes that
    // size's drill and drops its mark.
    let mut unc = tapped.clone();
    unc["thread"] = json!("1/4-20 UNC");
    run(&mut reopened, "timeline.redefine", json!({"feature": literal, "command": "solid.hole", "params": unc}));
    assert_eq!(mark(&reopened, literal), None);
    drilled(&reopened, "Plate", drill("1/4-20 UNC"));
    let saved: Value = serde_json::from_str(&reopened.doc.to_json()).unwrap();
    assert!(saved["features"].as_array().unwrap().iter().all(|f| f.get("saved_drill_for").is_none()), "no mark is left");
    // Made again at its own size with no drill, the hole is drilled as one made now.
    let mut again = open();
    run(&mut again, "timeline.redefine", json!({"feature": literal, "command": "solid.hole", "params": tapped}));
    assert_eq!(mark(&again, literal), None);
    drilled(&again, "Plate", drill("1/4-28 UNF"));
    drilled(&again, "Driven", 5.45);
}

/// A cosmetic thread's chamfered ends are cut as a modelled thread's are, the thread itself only
/// listed: on a d10 x 20 shaft an M10 with `tip: both` loses the ISO 4753 ring at each free end, the
/// material outside a 45 degree cone down to the root diameter d3 = d - 17H/12 (ISO 724, H = √3/2
/// P) at the end, a depth c = 17H/24. Its radius falls one for one along the axis, so one ring is
/// the integral of pi (R^2 - r^2) over r from R - c to R, pi c^2 (R - c / 3). With an offset the
/// thread starts inside the face, so only the far end is chamfered (#23317).
#[test]
fn a_cosmetic_threads_chamfered_ends_are_cut() {
    let cut = |extra: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Shaft"}));
        let exact = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Shaft").unwrap().body).unwrap().volume;
        let before = exact(&s);
        let mut p = json!({"face": [5, 0, 10], "designation": "M10", "tip": "both"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "solid.thread", p);
        let state = s.model.state();
        assert_eq!(state.threads.len(), 1, "{extra}: the thread is listed");
        let body = &state.body("Shaft").unwrap().body;
        assert!(body.validity().is_empty(), "{extra}: {:?}", body.validity());
        before - exact(&s)
    };
    let c = 17.0 / 24.0 * 1.5 * 3f64.sqrt() / 2.0;
    let ring = PI * c * c * (5.0 - c / 3.0);
    let both = cut(json!({}));
    assert!((both - 2.0 * ring).abs() < 1e-6 * ring, "both ends: {both} mm3 cut, two rings {}", 2.0 * ring);
    let far = cut(json!({"offset": 3, "from": [0, 0, 20]}));
    assert!((far - ring).abs() < 1e-6 * ring, "the far end only: {far} mm3 cut, one ring {ring}");
}

#[test]
fn literal_thread_size_ignores_an_errored_parameter_with_the_same_name() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":10}));
    // Insert an invalid expression directly: parameter commands reject it at entry.
    s.doc_mut().params.push(solidcraft_doc::Param {
        name: "M8".into(),
        expr: "missing_parameter".into(),
        unit: String::new(),
        comment: String::new(),
        model: false,
    });
    run(&mut s, "solid.thread", json!({"face":[4,0,5],"designation":"M8"}));
    assert!(s.model.param_errors.contains_key("M8"));
    assert_eq!(s.model.state().threads[0].designation, "M8");
}

/// Modelling the lower thread splits the cylinder into crests and an untouched upper wall.
/// The saved pick at z = 50 still lies on that wall, 10 mm from the top of the shaft.
#[test]
fn modelling_one_end_of_a_shaft_keeps_the_thread_at_the_other_end() {
    // A script picks the exact radius. A viewport pick on a chord can be 0.02 mm inside the wall.
    for pick_x in [5.0, 4.98] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":5,"height":60,"body_name":"Rod","name":"Shaft"}));
        for (name, pick, from) in [("Low", 10, 0), ("High", 50, 60)] {
            run(&mut s, "solid.thread", json!({"face":[pick_x,0,pick],"from":[5,0,from],"designation":"M10","length":20,"name":name}));
        }
        let edit = run(&mut s, "timeline.edit", json!({"feature":"Low","set":{"modeled":true}}));
        assert!(edit.get("failing").is_none(), "pick x={pick_x}: {edit}");
        let state = s.model.state();
        assert_eq!(state.threads.len(), 1, "{edit}");
        let high = &state.threads[0];
        assert_eq!(high.body, "Rod");
        assert!((high.start - 40.0).abs() < 1e-8 && (high.end - 60.0).abs() < 1e-8, "{high:?}");

        let edit = run(&mut s, "timeline.edit", json!({"feature":"High","set":{"modeled":true}}));
        assert!(edit.get("failing").is_none(), "pick x={pick_x}: {edit}");
        let state = s.model.state();
        assert_eq!(state.modelled_threads.len(), 2, "{edit}");
        assert!(state.threads.is_empty());

        // The same name cannot carry a thread to a piece that no longer contains the pick.
        let edit = run(&mut s, "timeline.edit", json!({"feature":"Shaft","set":{"height":45}}));
        assert_eq!(edit["failing"][0]["feature"], "High", "{edit}");
        assert!(edit["failing"][0]["error"].as_str().unwrap().contains("reselect"), "{edit}");
    }
}

/// A pick on the shared rim cannot tell two pieces apart. A split 0.02 mm above it
/// leaves only one piece under the pick, even though both are within display tolerance.
#[test]
fn a_thread_pick_on_a_chord_must_project_onto_just_one_piece() {
    for split in [50.0, 50.02] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":5,"height":60,"body_name":"Rod"}));
        run(&mut s, "solid.split_face", json!({"body":"Rod","faces":[[5,0,35]],"plane":{"origin":[0,0,split],"normal":[0,0,1]},"name":"Divide"}));
        run(&mut s, "timeline.suppress", json!({"feature":"Divide","suppressed":true}));
        run(&mut s, "solid.thread", json!({"face":[4.98,0,50],"from":[5,0,60],"designation":"M10","length":20,"name":"High"}));
        let edit = run(&mut s, "timeline.suppress", json!({"feature":"Divide","suppressed":false}));
        if split == 50.0 {
            assert_eq!(edit["failing"][0]["feature"], "High", "{edit}");
            assert!(edit["failing"][0]["error"].as_str().unwrap().contains("reselect"), "{edit}");
        } else {
            assert!(edit.get("failing").is_none(), "{edit}");
            assert_eq!(s.model.state().threads.len(), 1, "{edit}");
        }
    }
}

/// A cosmetic thread in a bore that a cross hole cut before it runs its asked length across the
/// cross hole, as it does when the thread comes first (#23507): the cut splits the bore's wall
/// into two coaxial faces, 0 to 10 - sqrt(3.675^2 - 2.1^2) = 6.984 mm and from 13.016 mm on.
#[test]
fn a_thread_through_an_earlier_cross_hole_keeps_its_length() {
    let block = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "YZ", "name": "Section"}));
        run(s, "sketch.line", json!({"points": [[-10, -10], [10, -10], [10, 10], [-10, 10]], "closed": true}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 4.2}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"distance": 30, "name": "Block", "body_name": "Block"}));
    };
    let cross = json!({"diameter": 7.35, "height": 100, "base": [10, -50, 0], "axis": "Y", "operation": "cut", "name": "CrossCut"});
    for (extent, want) in [(json!({"extent": "length", "length": 15}), (0.0, 15.0)), (json!({}), (0.0, 30.0))] {
        let mut thread = json!({"face": [0.5, 2.1, 0], "designation": "M5", "from": [0, 2.1, 0], "name": "Thread"});
        thread.as_object_mut().unwrap().extend(extent.as_object().unwrap().clone());
        let mut spans = Vec::new();
        for cut_first in [false, true] {
            let mut s = Session::default();
            block(&mut s);
            if cut_first {
                run(&mut s, "solid.cylinder", cross.clone());
            }
            run(&mut s, "solid.thread", thread.clone());
            if !cut_first {
                run(&mut s, "solid.cylinder", cross.clone());
            }
            let st = s.model.state();
            let t = &st.threads[0];
            let (a, b) = (t.start.min(t.end), t.start.max(t.end));
            let along = |v: f64| (t.axis_point + t.axis * v).x;
            spans.push((along(a).min(along(b)), along(a).max(along(b))));
        }
        for (lo, hi) in spans {
            assert!((lo - want.0).abs() < 1e-6 && (hi - want.1).abs() < 1e-6, "{thread}: thread spans x {lo}..{hi}, not {want:?}");
        }
    }
    // Both pieces picked: one thread, the whole bore.
    let mut s = Session::default();
    block(&mut s);
    run(&mut s, "solid.cylinder", cross);
    let faces = json!([{"body": "Block", "point": [0.5, 2.1, 0]}, {"body": "Block", "point": [20, 2.1, 0]}]);
    run(&mut s, "solid.thread", json!({"faces": faces, "designation": "M5"}));
    let st = s.model.state();
    assert_eq!(st.threads.len(), 1, "{:?}", st.threads);
    let length = (st.threads[0].end - st.threads[0].start).abs();
    assert!((length - 30.0).abs() < 1e-6, "{length}");
}

fn assert_scale_warning(reply: &Value, s: &Session, scale_id: u64, expected_tokens: &[&str]) -> String {
    let reply_warn = reply["warning"].as_str().unwrap_or_else(|| panic!("expected reply warning, got: {reply}"));
    let result_warn =
        s.model.result(scale_id).and_then(|r| r.warning.as_deref()).unwrap_or_else(|| panic!("expected model.result({scale_id}).warning"));
    assert_eq!(reply_warn, result_warn, "reply warning must match timeline result warning");
    for token in expected_tokens {
        assert!(reply_warn.contains(token), "warning `{reply_warn}` should mention `{token}`");
    }
    reply_warn.to_string()
}

fn assert_no_scale_warning(reply: &Value, s: &Session, scale_id: u64) {
    assert!(reply["warning"].is_null(), "expected no reply warning, got: {reply}");
    assert_eq!(s.model.result(scale_id).and_then(|r| r.warning.as_deref()), None, "expected no timeline warning for feature {scale_id}");
}

#[test]
fn scale_threads_uniform_scale_drops_cosmetic_thread_with_warning_and_keeps_other_bodies() {
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, 0], "radius": 4, "height": 30, "body_name": "Pin"}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 20, 0], "radius": 3, "height": 20, "body_name": "Other"}));
    run(&mut s, "solid.thread", json!({"face": [24, 20, 5], "designation": "M8"}));
    run(&mut s, "solid.thread", json!({"face": [53, 20, 5], "designation": "M6"}));
    {
        let st = s.model.state();
        assert_eq!(st.threads.len(), 2);
        let pin = st.body("Pin").unwrap();
        assert!(!crate::cosmetic_threads::segments(pin, &pin.mesh(), &st.threads).is_empty());
    }

    // A failing scale (missing body) is atomic and leaves Pin's thread untouched.
    let before_doc = s.doc.to_json();
    assert!(s.execute("solid.scale", &json!({"bodies": ["Pin", "Missing"], "factor": 2.0})).is_err());
    assert_eq!(s.doc.to_json(), before_doc);
    assert_eq!(s.model.state().threads.len(), 2);

    let scaled = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factor": 2.0}));
    let scale_id = scaled["feature"].as_u64().unwrap();
    assert_scale_warning(&scaled, &s, scale_id, &["Pin", "M8"]);

    {
        let st = s.model.state();
        assert_eq!(st.threads.len(), 1, "expected only Other's thread to remain: {:?}", st.threads);
        assert_eq!(st.threads[0].body, "Other");
        assert_eq!(st.threads[0].designation, "M6");
        let pin = st.body("Pin").unwrap();
        assert!(crate::cosmetic_threads::segments(pin, &pin.mesh(), &st.threads).is_empty(), "scaled Pin should have no cosmetic thread segments");
    }
    let listed = run(&mut s, "model.threads", json!({}));
    let threads = listed["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 1, "{listed}");
    assert_eq!(threads[0]["body"], "Other");
    assert_eq!(threads[0]["designation"], "M6");

    run(&mut s, "solid.thread", json!({"face": [28, 20, 5], "designation": "M16"}));
    {
        let st = s.model.state();
        assert_eq!(st.threads.len(), 2, "expected Other M6 + Pin M16: {:?}", st.threads);
        assert!(st.threads.iter().any(|t| t.body == "Other" && t.designation == "M6"));
        assert!(st.threads.iter().any(|t| t.body == "Pin" && t.designation == "M16"));
    }

    // Scaling down (factor < 1) and small shrinkage scale (1.001) both drop the thread with a warning.
    for factor in [0.5, 1.001] {
        let mut s2 = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
        run(&mut s2, "solid.cylinder", json!({"base": [20, 20, 0], "radius": 4, "height": 30, "body_name": "Pin"}));
        run(&mut s2, "solid.thread", json!({"face": [24, 20, 5], "designation": "M8"}));
        let reply = run(&mut s2, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factor": factor}));
        let id = reply["feature"].as_u64().unwrap();
        assert_scale_warning(&reply, &s2, id, &["Pin", "M8"]);
        assert!(s2.model.state().threads.is_empty(), "factor {factor} should drop Pin's thread: {:?}", s2.model.state().threads);
    }
}

#[test]
fn scale_threads_non_uniform_and_tapped_hole_and_taper_drop_with_warning() {
    for factors in [[2.0, 1.0, 1.0], [1.0, 1.0, 2.0], [2.0, 2.0, 1.0]] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Pin"}));
        run(&mut s, "solid.thread", json!({"face": [4, 0, 5], "designation": "M8"}));
        let scaled = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "factors": factors}));
        let id = scaled["feature"].as_u64().unwrap();
        assert_scale_warning(&scaled, &s, id, &["Pin", "M8"]);
        assert!(s.model.state().threads.is_empty(), "factors {factors:?} should drop thread");
    }

    // Tapped hole.
    let mut hole = Session::default();
    run(&mut hole, "solid.box", json!({"corner": [0, 0, 0], "length": 30, "width": 30, "height": 10, "body_name": "Block"}));
    run(&mut hole, "solid.hole", json!({"position": [15, 15, 10], "thread": "M8", "depth": 8}));
    assert_eq!(hole.model.state().threads.len(), 1);
    let scaled = run(&mut hole, "solid.scale", json!({"bodies": ["Block"], "factor": 2.0}));
    let id = scaled["feature"].as_u64().unwrap();
    assert_scale_warning(&scaled, &hole, id, &["Block", "M8"]);
    assert!(hole.model.state().threads.is_empty(), "scaled tapped hole thread should be dropped");

    // Taper pipe thread (1/4-18 NPT, pipe OD 0.540 in).
    let r_npt = 0.270 * 25.4;
    let mut taper = Session::default();
    run(&mut taper, "solid.cylinder", json!({"radius": r_npt, "height": 15, "body_name": "Pipe"}));
    run(&mut taper, "solid.thread", json!({"face": [r_npt, 0.0, 12.0], "from": [r_npt, 0.0, 15.0], "designation": "1/4-18 NPT"}));
    assert_eq!(taper.model.state().threads.len(), 1);
    let scaled = run(&mut taper, "solid.scale", json!({"bodies": ["Pipe"], "factor": 2.0}));
    let id = scaled["feature"].as_u64().unwrap();
    assert_scale_warning(&scaled, &taper, id, &["Pipe", "1/4-18 NPT"]);
    assert!(taper.model.state().threads.is_empty(), "scaled taper pipe thread should be dropped");
}

#[test]
fn scale_threads_identity_scale_and_unthreaded_body_keep_records_without_warning() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, 0], "radius": 4, "height": 20, "body_name": "Pin"}));
    run(&mut s, "solid.thread", json!({"face": [24, 20, 5], "designation": "M8"}));
    let before = s.model.state().threads[0].clone();

    let r1 = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factor": 1}));
    let id1 = r1["feature"].as_u64().unwrap();
    assert_no_scale_warning(&r1, &s, id1);
    assert_eq!(s.model.state().threads, vec![before.clone()]);

    let r2 = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factors": [1, 1, 1]}));
    let id2 = r2["feature"].as_u64().unwrap();
    assert_no_scale_warning(&r2, &s, id2);
    let st = s.model.state();
    assert_eq!(st.threads, vec![before]);
    let t = &st.threads[0];
    assert!((t.radius - 4.0).abs() < 1e-9);
    assert!((t.major_diameter - 8.0).abs() < 1e-9);
    assert!((t.pitch - 1.25).abs() < 1e-9);

    // Near-1 scale at large coordinates (|k - 1| <= 1e-12): a shift larger than tolerance drops the
    // thread, while scaling about the body's own position keeps it without warning.
    let mut far_drop = Session::default();
    run(&mut far_drop, "solid.cylinder", json!({"base": [1e7, 0, 0], "radius": 4, "height": 20, "body_name": "FarPin"}));
    run(&mut far_drop, "solid.thread", json!({"face": [10_000_004.0, 0, 5], "designation": "M8"}));
    let r_far = run(&mut far_drop, "solid.scale", json!({"bodies": ["FarPin"], "origin": [0, 0, 0], "factor": "1 + 5e-13"}));
    let id_far = r_far["feature"].as_u64().unwrap();
    assert_scale_warning(&r_far, &far_drop, id_far, &["FarPin", "M8"]);
    assert!(far_drop.model.state().threads.is_empty(), "body shifted by 5e-6 mm must drop stale thread");

    let mut far_keep = Session::default();
    run(&mut far_keep, "solid.cylinder", json!({"base": [1e6, 0, 0], "radius": 4, "height": 20, "body_name": "LocalPin"}));
    run(&mut far_keep, "solid.thread", json!({"face": [1_000_004.0, 0, 5], "designation": "M8"}));
    let r_local = run(&mut far_keep, "solid.scale", json!({"bodies": ["LocalPin"], "origin": [1e6, 0, 0], "factor": "1 + 5e-13"}));
    let id_local = r_local["feature"].as_u64().unwrap();
    assert_no_scale_warning(&r_local, &far_keep, id_local);
    assert_eq!(far_keep.model.state().threads.len(), 1);

    // Turned a quarter turn about Z, the first factor acts along Y, and the thread is judged by
    // that direction: 10000 mm out along Y its axis shifts by 5e-9 mm and it is dropped, the same
    // distance out along X it does not move and is kept.
    for (base, face, kept) in [([0.0, 1e4, 0.0], [4.0, 10_000.0, 5.0], false), ([1e4, 0.0, 0.0], [10_004.0, 0.0, 5.0], true)] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": base, "radius": 4, "height": 20, "body_name": "Pin"}));
        run(&mut s, "solid.thread", json!({"face": face, "designation": "M8"}));
        run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [0, 0, 0], "factors": ["1 + 5e-13", "1", "1"], "name": "Stretch"}));
        let quarter = json!([[0, 1, 0, 0], [-1, 0, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]);
        run(&mut s, "timeline.edit", json!({"feature": "Stretch", "set": {"turn": quarter}}));
        assert_eq!(s.model.state().threads.len(), usize::from(kept), "pin at {base:?}");
    }

    // Scaling an unthreaded body emits no warning.
    let mut plain = Session::default();
    run(&mut plain, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
    let r3 = run(&mut plain, "solid.scale", json!({"bodies": ["Block"], "factor": 2.0}));
    let id3 = r3["feature"].as_u64().unwrap();
    assert_no_scale_warning(&r3, &plain, id3);
}

#[test]
fn scale_threads_multiple_threads_duplicate_body_and_component_occurrence() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 50, "width": 30, "height": 10, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [15, 15, 10], "thread": "M6", "depth": 8}));
    run(&mut s, "solid.hole", json!({"position": [35, 15, 10], "thread": "M8", "depth": 8}));
    run(&mut s, "solid.cylinder", json!({"base": [80, 15, 0], "radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "solid.thread", json!({"face": [85, 15, 4], "designation": "M10"}));
    assert_eq!(s.model.state().threads.len(), 3);

    let scaled = run_as_saved(&mut s, "solid.scale", json!({"bodies": ["Plate", "Pin"], "factor": 1.5}), &["Plate", "Pin", "Plate"]);
    let id = scaled["feature"].as_u64().unwrap();
    let w = assert_scale_warning(&scaled, &s, id, &["Plate", "M6", "M8", "Pin", "M10"]);
    assert_eq!(w.matches("Plate").count(), 1, "duplicate body in `bodies` must not duplicate warning: `{w}`");
    assert!(s.model.state().threads.is_empty(), "all 3 threads should be dropped: {:?}", s.model.state().threads);

    // Component with a threaded cylinder whose occurrence is moved and copied.
    let mut asm = Session::default();
    let part = run(&mut asm, "component.create", json!({"name": "Sub", "grounded": false}));
    run(&mut asm, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "SubPin"}));
    run(&mut asm, "solid.thread", json!({"face": [4, 0, 4], "designation": "M8"}));
    run(&mut asm, "component.activate", json!({"component": 0}));
    run(&mut asm, "occurrence.move", json!({"occurrence": part["occurrence"], "translate": [30, 0, 0], "capture": true}));
    run(&mut asm, "occurrence.copy", json!({"occurrence": part["occurrence"], "translate": [60, 0, 0]}));
    assert_eq!(asm.world_state().unwrap().threads.len(), 2);
    run(&mut asm, "component.activate", json!({"component": part["component"]}));
    let comp_scaled = run(&mut asm, "solid.scale", json!({"bodies": ["SubPin"], "factor": 2.0}));
    let comp_id = comp_scaled["feature"].as_u64().unwrap();
    assert_scale_warning(&comp_scaled, &asm, comp_id, &["SubPin", "M8"]);
    assert!(asm.model.state().threads.is_empty());
    assert!(asm.world_state().unwrap().threads.is_empty(), "world_state threads should be dropped across all occurrences");
}

#[test]
fn scale_threads_undo_redo_param_edit_and_cached_reopen() {
    // Parameter edit toggling k = 1 -> 2 -> 1.
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "k", "expression": "1", "unit": ""}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Pin"}));
    run(&mut s, "solid.thread", json!({"face": [4, 0, 4], "designation": "M8"}));
    let scaled = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "factor": "k"}));
    let scale_id = scaled["feature"].as_u64().unwrap();
    assert_no_scale_warning(&scaled, &s, scale_id);
    assert_eq!(s.model.state().threads.len(), 1);

    run(&mut s, "parameters.change", json!({"name": "k", "expression": "2"}));
    assert!(s.model.state().threads.is_empty(), "k=2 should drop M8");
    let warn_k2 = s.model.result(scale_id).and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(warn_k2.contains("Pin") && warn_k2.contains("M8"), "expected Pin/M8 warning for k=2, got `{warn_k2}`");

    run(&mut s, "parameters.change", json!({"name": "k", "expression": "1"}));
    assert_eq!(s.model.state().threads.len(), 1, "k=1 should restore M8");
    assert_eq!(s.model.result(scale_id).and_then(|r| r.warning.as_deref()), None, "k=1 should clear warning");

    // timeline.redefine toggling between non-identity and identity.
    run(&mut s, "timeline.redefine", json!({"feature": scale_id, "command": "solid.scale", "params": {"bodies": ["Pin"], "factor": 2}}));
    assert!(s.model.state().threads.is_empty(), "redefine to factor=2 should drop M8");
    let redef_warn = s.model.result(scale_id).and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(redef_warn.contains("Pin") && redef_warn.contains("M8"), "redefine warning `{redef_warn}`");
    run(&mut s, "timeline.redefine", json!({"feature": scale_id, "command": "solid.scale", "params": {"bodies": ["Pin"], "factor": 1}}));
    assert_eq!(s.model.state().threads.len(), 1, "redefine to factor=1 should restore M8");
    assert_eq!(s.model.result(scale_id).and_then(|r| r.warning.as_deref()), None, "redefine to factor=1 should clear warning");

    // Undo / redo of solid.scale.
    let mut ur = Session::default();
    run(&mut ur, "solid.cylinder", json!({"radius": 4, "height": 20, "body_name": "Pin"}));
    run(&mut ur, "solid.thread", json!({"face": [4, 0, 4], "designation": "M8"}));
    let ur_scaled = run(&mut ur, "solid.scale", json!({"bodies": ["Pin"], "factor": 2}));
    let ur_id = ur_scaled["feature"].as_u64().unwrap();
    assert_scale_warning(&ur_scaled, &ur, ur_id, &["Pin", "M8"]);
    assert!(ur.model.state().threads.is_empty());

    run(&mut ur, "edit.undo", json!({}));
    assert_eq!(ur.model.state().threads.len(), 1, "undo should restore M8");
    run(&mut ur, "edit.redo", json!({}));
    assert!(ur.model.state().threads.is_empty(), "redo should drop M8 again");
    let redo_warn = ur.model.result(ur_id).and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(redo_warn.contains("Pin") && redo_warn.contains("M8"), "redo warning `{redo_warn}`");

    // Cached container save/reopen.
    let dir = std::env::temp_dir().join(format!("solidcraft-scale-threads-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("scaled.sc");
    run(&mut ur, "file.save_as", json!({"path": path, "format": "container", "cache": true}));
    let mut reopened = Session::default();
    let open_res = reopened.execute("doc.open", &json!({"path": path, "read_only": true}));
    let _ = std::fs::remove_dir_all(&dir);
    open_res.unwrap();
    assert_eq!(reopened.model.last_recomputed, 0, "reopen should adopt the cached model");
    assert!(reopened.model.state().threads.is_empty(), "reopened cached model should have no stale threads");
    let reopened_warn = reopened.model.result(ur_id).and_then(|r| r.warning.as_deref()).unwrap_or_default();
    assert!(reopened_warn.contains("Pin") && reopened_warn.contains("M8"), "reopened warning `{reopened_warn}`");
}

/// The design JSON as a build from before scaled bodies dropped their thread records saved it: no
/// per-Scale mark and the change not listed among the format's pending changes.
fn saved_before_scale_dropped_threads(s: &Session) -> String {
    let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    for f in v["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("keeps_thread_records");
    }
    crate::format_test_util::saved_without(&mut v, "scale-drops-thread-records");
    v.to_string()
}

#[test]
fn scale_threads_old_designs_keep_their_records_and_new_designs_drop_them() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, 0], "radius": 4, "height": 30, "body_name": "Pin"}));
    run(&mut s, "solid.thread", json!({"face": [24, 20, 5], "designation": "M8"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factor": 2.0}));
    assert!(s.model.state().threads.is_empty(), "a Scale made now drops the record");
    let saved_now = s.doc.to_json();

    // An old design (threaded body, then a Scale) replays as it did: the record survives reopen
    // and rebuild, exactly as the build that saved it kept it.
    let old = saved_before_scale_dropped_threads(&s);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old).unwrap());
    let kept: Vec<_> = reopened.model.state().threads.iter().map(|t| (t.body.clone(), t.designation.clone())).collect();
    assert_eq!(kept, [("Pin".to_string(), "M8".to_string())], "old design lost its thread record on open");
    let scale = reopened.model.results.iter().find(|r| r.warning.is_some());
    assert!(scale.is_none(), "old design gained a warning: {:?}", scale.map(|r| &r.warning));
    run(&mut reopened, "solid.cylinder", json!({"base": [80, 20, 0], "radius": 2, "height": 5, "body_name": "Later"}));
    assert_eq!(reopened.model.state().threads.len(), 1, "record lost on a later edit");
    // Saving it again keeps the old meaning.
    let resaved = Session::new(solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap());
    assert_eq!(resaved.model.state().threads.len(), 1, "record lost after save and reopen");

    // A new design keeps the drop across save and reopen.
    let again = Session::new(solidcraft_doc::Document::from_json(&saved_now).unwrap());
    assert!(again.model.state().threads.is_empty(), "a new design's scaled thread came back");
    let warned = again.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("Pin") && w.contains("M8"));
    assert!(warned, "a new design's warning is gone after reopen");
}

/// An edit never sets or clears a Scale's thread-record marker: a current Scale still drops its
/// records when an edit supplies the marker, and a legacy one keeps them when an edit clears it.
#[test]
fn scale_threads_an_edit_cannot_set_or_clear_the_keep_marker() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, 0], "radius": 4, "height": 30, "body_name": "Pin"}));
    run(&mut s, "solid.thread", json!({"face": [24, 20, 5], "designation": "M8"}));
    let scaled = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factor": 1.5}));
    let scale_id = scaled["feature"].as_u64().unwrap();
    assert!(s.model.state().threads.is_empty());
    let _ = s.execute("timeline.edit", &json!({"feature": scale_id, "set": {"keeps_thread_records": true}}));
    run(&mut s, "timeline.edit", json!({"feature": scale_id, "set": {"factor": 2.0}}));
    assert!(s.model.state().threads.is_empty(), "an edit made a current Scale keep the records");

    let old = saved_before_scale_dropped_threads(&s);
    let mut legacy = Session::new(solidcraft_doc::Document::from_json(&old).unwrap());
    assert_eq!(legacy.model.state().threads.len(), 1);
    let _ = legacy.execute("timeline.edit", &json!({"feature": scale_id, "set": {"keeps_thread_records": false}}));
    run(&mut legacy, "timeline.edit", json!({"feature": scale_id, "set": {"factor": 2.0}}));
    assert_eq!(legacy.model.state().threads.len(), 1, "an edit made a legacy Scale drop the records");
}

/// Redefining a legacy Scale behind the history marker reports no thread-drop warning, since the
/// Scale keeps its records; a current Scale redefined the same way still reports the drop.
#[test]
fn scale_threads_redefine_behind_the_marker_warns_only_for_current_scales() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"base": [20, 20, 0], "radius": 4, "height": 30, "body_name": "Pin"}));
    run(&mut s, "solid.thread", json!({"face": [24, 20, 5], "designation": "M8"}));
    let scaled = run(&mut s, "solid.scale", json!({"bodies": ["Pin"], "origin": [20, 20, 5], "factor": 1.5}));
    let scale_id = scaled["feature"].as_u64().unwrap();
    let redefine = json!({"feature": scale_id, "command": "solid.scale", "params": {"bodies": ["Pin"], "origin": [20, 20, 5], "factor": 2}});

    let old = saved_before_scale_dropped_threads(&s);
    let mut legacy = Session::new(solidcraft_doc::Document::from_json(&old).unwrap());
    run(&mut legacy, "timeline.rollback", json!({"position": 2}));
    let reply = run(&mut legacy, "timeline.redefine", redefine.clone());
    assert!(reply["warning"].is_null(), "a legacy Scale's redefine warned: {reply}");

    run(&mut s, "timeline.rollback", json!({"position": 2}));
    let reply = run(&mut s, "timeline.redefine", redefine);
    let warning = reply["warning"].as_str().unwrap_or_default();
    assert!(warning.contains("Pin") && warning.contains("M8"), "a current Scale's redefine lost its drop warning: {reply}");
}

/// A tolerance class is text: a number, a flag or an object is refused by name, and a hole made
/// with a text class still keeps it.
#[test]
fn a_hole_thread_class_that_is_not_text_is_refused() {
    for class in [json!(6), json!(true), json!({"a": 1})] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
        let before = s.doc.to_json();
        for params in [
            json!({"position":[10,10,10],"thread":"M8","depth":8,"thread_class":class}),
            json!({"position":[10,10,10],"diameter":6,"depth":8,"thread_class":class}),
        ] {
            let error = s.execute("solid.hole", &params).expect_err("a non-text thread_class is refused");
            assert!(
                matches!(&error, crate::EngineError::BadParams { cmd, msg } if cmd == "solid.hole" && msg.contains("thread_class")),
                "{params}: {error:?}"
            );
            assert_eq!(s.doc.to_json(), before);
        }
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut s, "solid.hole", json!({"position":[10,10,10],"thread":"M8","depth":8,"thread_class":"6H","name":"H"}));
}

/// Editing a hole's class to something that is not text is refused too.
#[test]
fn editing_a_hole_thread_class_to_a_non_text_value_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10}));
    run(&mut s, "solid.hole", json!({"position":[10,10,10],"thread":"M8","depth":8,"thread_class":"6H","name":"H"}));
    let before = s.doc.to_json();
    for class in [json!(6), json!(true), json!([1]), json!({"a": 1})] {
        let error = s.execute("timeline.edit", &json!({"feature":"H","set":{"thread_class":class}})).expect_err("refused");
        assert!(matches!(&error, crate::EngineError::BadParams { .. }), "{class}: {error:?}");
        assert_eq!(s.doc.to_json(), before);
    }
}

/// A sketch on the tube's end at height `z` (pick by point), a circle of radius 2 about the world
/// point (`x`, `y`, `z`) on it, extruded `distance` along the sketch's normal as `operation`.
fn circle_on_end(s: &mut Session, x: f64, y: f64, z: f64, distance: f64, operation: &str) {
    let id = run(s, "sketch.create", json!({"plane": {"face": [x, y, z]}, "project_edges": false}))["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(id).unwrap().plane;
    let at = Vec3::new(x, y, z) - plane.origin;
    run(s, "sketch.circle.center", json!({"center": [at.dot(plane.x), at.dot(plane.y)], "radius": 2}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": id, "distance": distance, "operation": operation}));
}

/// #8219: in a tube with a modeled internal thread, a sketch on the tube's end face could not be
/// extruded either way ("boolean operation error"; the triage's rebuild had the cut into the end
/// face of the fully threaded tube running for minutes). A Ø40 tube with a Ø28 bore, 20 mm long,
/// threaded M30x2 its whole length: a Ø4 circle on each end, centred at r = 17.5 in the wall
/// (r 15.5 to 19.5, clear of the thread, whose grooves reach r = 15, half its major diameter),
/// joined 5 mm out of the end and cut 5 mm into it. Each extrude builds and changes the body by
/// exactly the circle's prism, π 2² 5 = 20π mm³, added or removed.
#[test]
fn the_end_face_of_a_tube_with_a_modeled_internal_thread_extrudes_both_ways() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Tube"}));
    run(&mut s, "solid.cylinder", json!({"radius": 14, "height": 20, "operation": "cut", "targets": ["Tube"]}));
    run(&mut s, "solid.thread", json!({"face": [14, 0, 10], "designation": "M30x2", "modeled": true}));
    let mut expected = exact_volume(&s, "Tube");
    let prism = 20.0 * PI;
    for (x, y, z, operation) in [(17.5, 0.0, 20.0, "join"), (-17.5, 0.0, 20.0, "cut"), (0.0, 17.5, 0.0, "join"), (0.0, -17.5, 0.0, "cut")] {
        let distance = if operation == "join" { 5.0 } else { -5.0 };
        circle_on_end(&mut s, x, y, z, distance, operation);
        expected += if operation == "join" { prism } else { -prism };
        let got = exact_volume(&s, "Tube");
        assert!((got - expected).abs() < 1e-6 * expected, "{operation} at ({x}, {y}, {z}): {got} vs {expected}");
        let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{operation} at ({x}, {y}, {z}): {errors:?}");
    }
}

/// #29912: an M6 modelled thread in a sleeve 5.8 mm across with a 4.92 mm bore (M6's minor) was
/// built with no warning, its groove (out to the 6 mm major) cutting through the wall on every turn
/// and leaving a 38 mm³ coil of the 74.09 mm³ sleeve. The Thread command now refuses it, naming the
/// wall and the M5 its bore takes, and leaves the sleeve as it was.
#[test]
fn a_modelled_thread_through_a_sleeves_wall_is_refused_and_leaves_the_sleeve() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 2.9, "height": 10, "body_name": "Nut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.46, "height": 10, "body_name": "Core"}));
    run(&mut s, "solid.combine", json!({"target": "Nut", "tools": ["Core"], "operation": "cut"}));
    let sleeve = PI * (2.9_f64 * 2.9 - 2.46 * 2.46) * 10.0;
    assert!((exact_volume(&s, "Nut") - sleeve).abs() < 1e-6 * sleeve);
    let e = s.execute("solid.thread", &json!({"face": [2.46, 0, 5], "designation": "M6", "modeled": true})).err().map(|e| e.to_string());
    let e = e.unwrap_or_default();
    assert!(e.contains("past this body's outer surface at 5.8 mm") && e.contains("or thread the hole M5"), "{e}");
    assert!((exact_volume(&s, "Nut") - sleeve).abs() < 1e-6 * sleeve, "the refused thread left the sleeve as it was");
    // The same hole in a sleeve 8 mm across takes the thread: its groove cuts into the wall (the
    // hole set to M6's 4.917 mm minor first adds under 0.2 mm³, the groove takes far more).
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 10, "body_name": "Nut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 2.46, "height": 10, "operation": "cut", "targets": ["Nut"]}));
    let before = exact_volume(&s, "Nut");
    let made = run(&mut s, "solid.thread", json!({"face": [2.46, 0, 5], "designation": "M6", "modeled": true}));
    assert!(made["warning"].is_null(), "{made}");
    assert!(exact_volume(&s, "Nut") < before - 1.0, "the groove is cut into the 8 mm sleeve");
}

/// #8448: a bushing (Ø20, 15 mm long, Ø8.5 bore) with a modeled M10 internal thread, and a sketch
/// on its end face with the face's edges projected. The thread came out as 3419 flat facets, and
/// the end face projected as 443 short lines (an "array of points") instead of a circle. The
/// thread is exact helical faces now: the body has tens of faces, not thousands, and the
/// projection is the end's outer circle (radius 10) plus the few curves of the thread's mouth,
/// not hundreds of lines (the bounds below are a tenth of what the facets gave, and more).
#[test]
fn the_end_of_a_bushing_with_a_modeled_internal_thread_projects_as_a_few_curves() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 15, "body_name": "Bushing"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4.25, "height": 15, "operation": "cut", "targets": ["Bushing"]}));
    run(&mut s, "solid.thread", json!({"face": [4.25, 0, 7.5], "designation": "M10", "modeled": true}));
    let faces = s.model.state().body("Bushing").unwrap().body.face_count();
    assert!(faces < 100, "the thread is exact faces, not facets: {faces} faces");
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": [7, 0, 15]}}))["sketch"].as_u64().unwrap();
    let sk = s.model.state().sketch(id).unwrap().sketch.clone();
    assert!(sk.curves.len() < 40, "{} projected curves", sk.curves.len());
    let circle = sk.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Circle { r, .. } if (r - 10.0).abs() < 1e-6));
    assert!(circle, "the end's outer edge projects as one circle of radius 10: {:?}", sk.curves.iter().map(|c| &c.kind).collect::<Vec<_>>());
    assert!(!sk.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Line { .. })), "no facet lines");
}

/// #25509: a chamfered internal thread in a shallow flat-bottomed blind hole (Ø30 × 5 mm in a
/// Ø40 × 20 mm cylinder) must not carve a groove into the flat bottom face at z = 15. Before,
/// `tip_cones` extended the countersink cone to half the bore radius (`r_in = 0.5 * minor`),
/// plunging ~8.7 mm below the mouth and cutting through the 5 mm hole's bottom.
#[test]
fn a_chamfered_internal_thread_in_a_shallow_blind_hole_does_not_cut_the_bottom() {
    let make_lid = |extra: Value| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 20, "height": 20, "body_name": "Lid"}));
        run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 30, "depth": 5}));
        let mut p = json!({"face": [15, 0, 17.5], "from": [15, 0, 20], "designation": "M30", "modeled": true, "tip": "start"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "solid.thread", p);
        s
    };

    for (label, extra, want_cone) in [
        ("M30 default 45 deg", json!({}), true),
        ("M30 tip both", json!({"tip": "both"}), true),
        ("M30x1 fine pitch", json!({"designation": "M30x1", "tip": "both"}), true),
        // At 25 deg, h_chamfer = 2.147 / tan(25 deg) ≈ 4.604 mm < 5 mm, while a full `reach`
        // overrun would reach 5.355 mm and stab the bottom unless bounded by axial room.
        ("M30 shallow 25 deg angle", json!({"chamfer_angle": "25 deg"}), true),
        // Cosmetic thread on a 30 mm hole with chamfer_depth = 1 mm: r_f ≈ 14.11 < radius 15.0,
        // so the countersink never reaches the bore wall and must not cut into the bottom either.
        ("M30 cosmetic smaller than bore", json!({"modeled": false, "chamfer_depth": 1}), false),
    ] {
        let s = make_lid(extra);
        let st = s.model.state();
        let lid = &st.body("Lid").unwrap().body;
        assert!(lid.validity().is_empty(), "{label}: {:?}", lid.validity());
        let faces = lid.faces(1e-4).unwrap();
        // The flat hole bottom at z = 15 must stay a single unbroken plane (no annular groove
        // splitting it into a central disk and outer ring).
        let bottom_planes: Vec<_> =
            faces.iter().filter(|f| f.plane_normal.is_some_and(|n| n.z > 0.999) && (f.centroid.z - 15.0).abs() < 1e-3).collect();
        assert_eq!(bottom_planes.len(), 1, "{label}: flat bottom at z=15 should be one unbroken plane, got {bottom_planes:?}");
        // No chamfer cone or inner cylinder may extend below the hole bottom (z < 15).
        let below_bottom: Vec<_> = faces
            .iter()
            .filter(|f| f.centroid.z > 0.1 && f.centroid.z < 14.99 && f.plane_normal.is_none())
            .filter(|f| {
                !matches!(
                    solidcraft_kernel::face_surface(lid, f.index),
                    Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 20.0).abs() < 1e-3
                )
            })
            .collect();
        assert!(below_bottom.is_empty(), "{label}: unexpected faces below hole bottom z=15: {below_bottom:?}");
        // The entry countersink cone above z = 15 is present when the chamfer reaches the bore.
        let entry_cones = faces
            .iter()
            .filter(|f| {
                f.centroid.z > 15.0
                    && matches!(
                        solidcraft_kernel::face_surface(lid, f.index),
                        Some(solidcraft_kernel::FaceSurface::Cone { axis, .. }) if axis.z.abs() > 1.0 - 1e-9
                    )
            })
            .count();
        assert_eq!(entry_cones > 0, want_cone, "{label}: expected entry cone={want_cone}, got {entry_cones}");
    }
}

/// A point that is given but is not numbers used to be read as 0, 0, 0 (#26808, #26809).
#[test]
fn scale_and_sketch_inserts_refuse_a_point_that_is_not_numbers() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": "A"}));
    let before = s.doc.to_json();
    for origin in [json!(["10 mm", 0, 0]), json!([10, "0", 0]), json!({"x": "10 mm", "y": 0, "z": 0}), json!([1, 2])] {
        let e = s.execute("solid.scale", &json!({"bodies": ["A"], "factor": 2, "origin": origin})).unwrap_err().to_string();
        assert!(e.contains("`origin` must be a point [x, y, z] of numbers"), "{origin}: {e}");
    }
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>"#;
    for (command, mut params) in [
        ("sketch.insert_svg", json!({"text": svg})),
        ("sketch.insert_airfoil", json!({"text": "F\n1 0\n0.5 0.05\n0 0\n0.5 -0.05\n1 0\n", "chord": 10})),
    ] {
        params["at"] = json!(["5 mm", 0]);
        let e = s.execute(command, &params).unwrap_err().to_string();
        assert!(e.contains("`at` must be a point [x, y] of numbers"), "{command}: {e}");
    }
    assert_eq!(s.doc.to_json(), before);
    // Left out and null still mean zero.
    run(&mut s, "solid.scale", json!({"bodies": ["A"], "factor": 2, "origin": null}));
    run(&mut s, "sketch.insert_svg", json!({"text": svg, "at": null}));
}

/// A modelled thread's clearance (#4087) moves its whole profile away from the material, radially:
/// an M6 shaft's crests and roots both move in by it, a tapped M6 hole's crests and roots both move
/// out by it, so the thread keeps its depth, pitch and flanks and only its fit changes. A clearance
/// of 0 is the thread itself, the same faces and volume as a thread without one. A cosmetic thread
/// (nothing cut to move), a negative clearance and one as deep as the teeth are refused, the
/// document unchanged. Before, the clearance did not exist: the shaft and hole came out at the
/// thread's own size.
#[test]
fn a_clearance_moves_a_modelled_threads_whole_profile_away_from_the_material() {
    let c = 0.2;
    let part = |hole: bool| {
        let mut s = Session::default();
        if hole {
            run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "Part"}));
            run(&mut s, "solid.cylinder", json!({"base": [10, 10, 0], "radius": 2.5, "height": 10, "operation": "cut", "targets": ["Part"]}));
        } else {
            run(&mut s, "solid.cylinder", json!({"radius": 3.1, "height": 12, "body_name": "Part"}));
        }
        s
    };
    let face = |hole: bool| if hole { json!([12.5, 10, 5]) } else { json!([3.1, 0, 6]) };
    // (smallest cylinder radius, largest, exact volume) after an M6 thread with `clearance`
    let threaded = |hole: bool, clearance: Option<f64>| {
        let mut s = part(hole);
        let mut ask = json!({"face": face(hole), "designation": "M6", "modeled": true});
        if let Some(c) = clearance {
            ask["clearance"] = json!(c);
        }
        let made = run(&mut s, "solid.thread", ask);
        assert!(s.model.state().body("Part").unwrap().body.validity().is_empty(), "hole {hole}, {clearance:?}: {made}");
        let radii = cylinder_radii(&s, "Part");
        let lo = radii.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = radii.iter().copied().fold(0.0, f64::max);
        (lo, hi, exact_volume(&s, "Part"))
    };
    for hole in [false, true] {
        let own = threaded(hole, None);
        assert_eq!(threaded(hole, Some(0.0)), own, "hole {hole}: a clearance of 0 changes nothing");
        let (lo, hi, volume) = threaded(hole, Some(c));
        // away from the material: in on a shaft, out in a hole; crests and roots alike
        let away = if hole { c } else { -c };
        assert!((lo - (own.0 + away)).abs() < 1e-6, "hole {hole}: smallest radius {lo}, not {} + {away}", own.0);
        assert!((hi - (own.1 + away)).abs() < 1e-6, "hole {hole}: largest radius {hi}, not {} + {away}", own.1);
        // either way the part loses material to the clearance
        assert!(volume < own.2, "hole {hole}: {volume} against {}", own.2);
    }
    for (ask, says) in [
        (json!({"face": face(false), "designation": "M6", "clearance": c}), "modeled: true"),
        (json!({"face": face(false), "designation": "M6", "modeled": true, "clearance": -0.1}), "0 or more"),
        (json!({"face": face(false), "designation": "M6", "modeled": true, "clearance": 1.0}), "as deep as"),
    ] {
        let mut s = part(false);
        let saved = s.doc.to_json();
        let e = s.execute("solid.thread", &ask).unwrap_err().to_string();
        assert!(e.contains(says), "{ask}: {e}");
        assert_eq!(s.doc.to_json(), saved);
    }
}

/// A modelled shaft thread's chamfered ends follow its clearance (#4087): an M6 shaft with a 0.2 mm
/// clearance has its crest at 2.8 mm, so a 0.1 mm deep chamfer's foot is 2.7 mm, measured from that
/// crest. Before, the foot was taken from the nominal crest (2.9 mm), above the moved crest, so the
/// chamfer met nothing and was left out without a word: the threaded shaft with `tip: both` had the
/// same volume as the one without. Now both ends are cut: the part is smaller by the two cones.
#[test]
fn a_shaft_threads_chamfer_is_measured_from_the_crest_its_clearance_moved() {
    let volume = |tip: &str| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 3.1, "height": 12, "body_name": "Part"}));
        let mut ask = json!({"face": [3.1, 0, 6], "designation": "M6", "modeled": true, "clearance": 0.2, "tip": tip});
        if tip != "none" {
            ask["chamfer_depth"] = json!("0.1 mm");
        }
        let made = run(&mut s, "solid.thread", ask);
        assert!(s.model.state().body("Part").unwrap().body.validity().is_empty(), "tip {tip}: {made}");
        exact_volume(&s, "Part")
    };
    let (plain, chamfered) = (volume("none"), volume("both"));
    assert!(chamfered < plain - 1e-3, "the chamfers took nothing: {chamfered} against {plain}");
}

/// A clearance is checked as the thread evaluates it (#4087): a bare number in an expression in an
/// inch design is inches.
#[test]
fn a_clearance_in_an_inch_design_reads_a_bare_number_in_inches() {
    // A clearance is checked as the thread evaluates it: a bare number beside a parameter in an
    // inch design is inches. With gap = 0.1 mm, `0.005 - gap` is 0.127 - 0.1 = 0.027 mm and is
    // kept; read in millimetres it was 0.005 - 0.1 = -0.095 mm and refused as negative. The
    // explicit `0.005 in - gap` means the same.
    for clearance in ["0.005 - gap", "0.005 in - gap"] {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "gap", "expression": "0.1 mm"}));
        run(&mut s, "solid.cylinder", json!({"radius": "3.1 mm", "height": "12 mm", "body_name": "Part"}));
        let ask = json!({"face": [3.1, 0, 6], "designation": "M6", "modeled": true, "clearance": clearance});
        if let Err(e) = s.execute("solid.thread", &ask) {
            panic!("{clearance}: a clearance of 0.027 mm in an inch design was refused: {e}");
        }
    }
}

/// A clearance that is neither a length nor an expression (`true`, a list) is refused with the
/// reason, the document unchanged, as a strict schema check refuses it; leaving it out or giving
/// null is no clearance. Before, such a value was read as no clearance and the thread was cut at
/// its own size without a word.
#[test]
fn a_clearance_that_is_no_length_is_refused_not_read_as_none() {
    let part = || {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 3.1, "height": 12, "body_name": "Part"}));
        s
    };
    for bad in [json!(true), json!([]), json!({})] {
        let mut s = part();
        let saved = s.doc.to_json();
        let ask = json!({"face": [3.1, 0, 6], "designation": "M6", "modeled": true, "clearance": bad});
        let e = s.execute("solid.thread", &ask).expect_err("a clearance of no length was taken").to_string();
        assert!(e.contains("`clearance` must be a number or an expression"), "{ask}: {e}");
        assert_eq!(s.doc.to_json(), saved);
    }
    let mut s = part();
    run(&mut s, "solid.thread", json!({"face": [3.1, 0, 6], "designation": "M6", "modeled": true, "clearance": null}));
}

#[test]
fn camera_filter_series_auto_sizes_and_models_thread() {
    use solidcraft_doc::thread_forms::ThreadItem;

    // Auto-size 52 mm shaft under camera_filter picks M52x0.75 and keeps series through save/reload.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 52, "height": 12}));
    let reply = run(&mut s, "solid.thread", json!({"face": [26, 0, 6], "series": "camera_filter"}));
    assert_eq!(reply["thread"]["designation"], "M52x0.75");
    assert_eq!(reply["thread"]["series"], "camera_filter");
    let st = s.model.state();
    assert_eq!(st.threads[0].series, ThreadItem::CameraFilter);
    assert!((st.threads[0].major_diameter - 52.0).abs() < 1e-12);
    assert!((st.threads[0].pitch - 0.75).abs() < 1e-12);
    let saved = s.doc.to_json();
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(reopened.model.state().threads[0].series, ThreadItem::CameraFilter);
    assert_eq!(reopened.model.state().threads[0].designation, "M52x0.75");

    // Explicit JIS B 7111 Annex JA / ISO 1948 filter thread with class (M40.5x0.5-6g) and modelled M52x0.75.
    let mut m = Session::default();
    run(&mut m, "solid.cylinder", json!({"diameter": 40.5, "height": 10}));
    let r_40 = run(&mut m, "solid.thread", json!({"face": [20.25, 0, 5], "designation": "M40.5x0.5-6g"}));
    assert_eq!(r_40["thread"]["series"], "camera_filter");
    assert_eq!(r_40["thread"]["class"], "6g");

    let mut cut = Session::default();
    run(&mut cut, "solid.cylinder", json!({"diameter": 52, "height": 8, "body_name": "Ring"}));
    run(&mut cut, "solid.thread", json!({"face": [26, 0, 4], "series": "camera_filter", "designation": "M52x0.75", "modeled": true}));
    let cut_state = cut.model.state();
    let body = &cut_state.body("Ring").unwrap().body;
    assert!(body.validity().is_empty(), "modelled M52x0.75 invalid: {:?}", body.validity());

    // Tapped hole drills ISO 2306 drill (51.2 mm) and saves ThreadItem::CameraFilter.
    let mut hole = Session::default();
    run(&mut hole, "solid.box", json!({"length": 120, "width": 120, "height": 15}));
    run(&mut hole, "solid.hole", json!({"position": [60, 60, 15], "direction": [0, 0, -1], "series": "camera_filter", "thread": "M52x0.75"}));
    let hole_thread = &hole.model.state().threads[0];
    assert_eq!(hole_thread.series, ThreadItem::CameraFilter);
    assert_eq!(hole_thread.designation, "M52x0.75");

    // Auto-sizing ISO metric coarse past M68 still avoids camera filter pitches (e.g. 77 mm).
    let mut coarse = Session::default();
    run(&mut coarse, "solid.cylinder", json!({"diameter": 77, "height": 20}));
    let r_coarse = run(&mut coarse, "solid.thread", json!({"face": [38.5, 0, 10], "series": "iso_metric_coarse"}));
    assert_ne!(r_coarse["thread"]["series"], "camera_filter");
    assert_ne!(r_coarse["thread"]["designation"], "M77x0.75");
}

#[test]
fn saved_iso_metric_design_with_filter_designation_rebuilds() {
    use solidcraft_doc::thread_forms::ThreadItem;
    let mut base = Session::default();
    run(&mut base, "solid.cylinder", json!({"diameter": 52, "height": 10}));
    let mismatch = base.execute("solid.thread", &json!({"face": [26, 0, 5], "series": "iso_metric_coarse", "designation": "M52x0.75"}));
    assert!(mismatch.is_err(), "new command enforces exact series match");

    run(&mut base, "solid.thread", json!({"face": [26, 0, 5], "designation": "M52x0.75"}));
    let saved: Value = serde_json::from_str(&base.doc.to_json()).unwrap();
    for legacy_series in ["iso_metric_coarse", "iso_metric_fine"] {
        let mut legacy = saved.clone();
        let feature = legacy["features"].as_array_mut().unwrap().last_mut().unwrap();
        feature["series"] = json!(legacy_series);
        let doc = solidcraft_doc::Document::from_json(&serde_json::to_string(&legacy).unwrap()).unwrap();
        let reopened = Session::new(doc);
        let st = reopened.model.state();
        assert_eq!(st.threads.len(), 1, "legacy {legacy_series} should rebuild cleanly");
        assert_eq!(st.threads[0].designation, "M52x0.75");
        assert_eq!(st.threads[0].series, ThreadItem::CameraFilter);
    }
}

/// Refs #3311: tap-drill sizing, several full-length modelled threads in one body,
/// and retention of the other bores as cylinders rather than planar facets.
#[test]
fn three_m5_tapped_holes_keep_their_bores_after_full_length_threads() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[30,15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":20}));
    for x in [-20, 0, 20] {
        run(&mut s, "solid.hole", json!({"position":[x,0,20],"thread":"M5","depth":8}));
    }
    let drilled = run(&mut s, "inspect.measure", json!({}));
    let expected = 60.0 * 30.0 * 20.0 - 3.0 * PI * cad_geom::det::powi(2.1_f64, 2) * 8.0;
    assert!((drilled["total"]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6, "{drilled}");
    for x in [-20.0, 0.0, 20.0] {
        // Omit length: the reported failure included the default full bore length.
        run(&mut s, "solid.thread", json!({"face":[x+2.1,0,18],"designation":"M5","modeled":true}));
    }
    let threaded = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(threaded["body_count"], 1);
    let body = &threaded["bodies"][0];
    assert_eq!(body["closed"], true);
    assert!(body["face_types"]["cylinder"].as_u64().unwrap_or(0) >= 3, "{threaded}");
    assert!(body["faces"].as_u64().unwrap() < 100, "the stock must not become planar facets: {threaded}");
    // A groove removes material, but cannot remove more than three whole major-diameter bores.
    let v = body["volume_mm3"].as_f64().unwrap();
    let lower = 36000.0 - 3.0 * PI * cad_geom::det::powi(2.5_f64, 2) * 8.0;
    assert!(v > lower && v < expected, "{threaded}");
}

/// Refs #4693: threading one hole must leave the other cylindrical and pickable.
/// The comment's 60 × 30 × 20 plate has M12 and M10 through holes, 30 mm apart.
#[test]
fn modelling_one_hole_thread_preserves_the_next_hole_for_threading() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 20, "center": [0, 0, 10]}));
    run(&mut s, "solid.hole", json!({"position": [-15, 0, 20], "diameter": 12}));
    run(&mut s, "solid.hole", json!({"position": [15, 0, 20], "diameter": 10}));
    run(&mut s, "solid.thread", json!({"face": [-9, 0, 10], "designation": "M12", "modeled": true}));
    // A faceted replacement of the whole body used to destroy this exact cylinder.
    assert!(cylinder_radii(&s, "Body1").iter().any(|r| (*r - 5.0).abs() < 1e-6));
    run(&mut s, "solid.thread", json!({"face": [20, 0, 10], "designation": "M10", "modeled": true}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    assert!(state.body("Body1").unwrap().body.validity().is_empty());
    // Each internal ISO groove lies between its basic minor and major cylinders.
    // D1 = D - 5 sqrt(3) P / 8; the pitches are 1.75 and 1.5 mm.
    let minor12 = 6.0 - 5.0 * cad_geom::det::sqrt(3.0) * 1.75 / 16.0;
    let minor10 = 5.0 - 5.0 * cad_geom::det::sqrt(3.0) * 1.5 / 16.0;
    let lower = 60.0 * 30.0 * 20.0 - PI * (36.0 + 25.0) * 20.0;
    let upper = 60.0 * 30.0 * 20.0 - PI * (minor12 * minor12 + minor10 * minor10) * 20.0;
    let actual = exact_volume(&s, "Body1");
    assert!(actual > lower && actual < upper, "{actual} outside {lower}..{upper} mm3");
}

/// Refs #8305: the M8 groove must stop at the head, including when the head is above
/// the shaft. Removing the shaft leaves the whole cylindrical head: π * 6.5² * 8.
#[test]
fn m8_thread_below_a_screw_head_keeps_the_head_whole() {
    for length in [None, Some("12 mm")] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":4,"height":30,"body_name":"Screw","operation":"new"}));
        run(&mut s, "solid.cylinder", json!({"radius":6.5,"height":8,"base":[0,0,30],"operation":"join","targets":["Screw"]}));
        let mut params = json!({"face":[4,0,15],"designation":"M8x1.25","modeled":true});
        if let Some(length) = length {
            params["length"] = json!(length);
        }
        run(&mut s, "solid.thread", params);
        assert!(s.model.state().body("Screw").unwrap().body.validity().is_empty());
        let threaded = exact_volume(&s, "Screw");
        let stock = PI * (4.0 * 4.0 * 30.0 + 6.5 * 6.5 * 8.0);
        assert!(threaded < stock, "the thread must remove material");
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":31,"corner":[-20,-20,-1],"operation":"cut","targets":["Screw"]}));
        assert!(s.model.state().body("Screw").unwrap().body.validity().is_empty());
        let want = PI * 6.5 * 6.5 * 8.0;
        assert!((exact_volume(&s, "Screw") - want).abs() < 1e-6, "the head must remain whole: {length:?}");
    }
}

/// #3130: an M5 tapped hole (its Ø4.2 drill) in the middle of the top of a 1 or 2 mm cube, whose
/// corners lie 0.71 and 1.41 from the hole's axis, inside the drill's radius 2.1, would remove the
/// whole block and leave no wall to thread. It is
/// refused with that, not with "no cylindrical face there to thread" at a point nobody picked,
/// for a modelled and a cosmetic thread alike, and the block is left as it was. In a block wide
/// enough for the drill the same hole is threaded.
#[test]
fn a_tapped_hole_wider_than_the_part_is_refused_for_leaving_no_wall() {
    for modeled in [true, false] {
        for (side, fits) in [(1.0_f64, false), (2.0, false), (10.0, true)] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": side, "width": side, "height": side, "base": [0, 0, 0], "body_name": "Body1"}));
            let hole =
                json!({"diameter": "4.2 mm", "position": [side / 2.0, side / 2.0, side], "thread": "M5", "type": "drilled", "modeled": modeled});
            let result = s.execute("solid.hole", &hole);
            let what = format!("a {side} mm block, modelled {modeled}");
            if fits {
                assert!(result.is_ok(), "{what}: {result:?}");
                continue;
            }
            let error = result.expect_err(&what).to_string();
            assert!(error.contains("the hole leaves no wall to thread: no ⌀4.2 mm cylindrical wall is left around it"), "{what}: {error}");
            let block = s.model.state().body("Body1").map(|b| b.body.validity().is_empty());
            assert_eq!(block, Some(true), "{what}: the block is kept");
            let cube = side * side * side;
            assert!((volume(&mut s, "Body1") - cube).abs() < 1e-6 * cube, "{what}");
        }
    }
}

/// #16875 and #14683: Offset Face moves a thread's flank exactly, as a sweep, however the thread
/// lies: an M10 rod unturned, turned 30° about its axis and then threaded (its groove started on
/// the rod's own frame, or with the older start, `start_on_face: false`), threaded and then turned,
/// or threaded and then tilted off the world axes. Each loses the volume the unturned one loses,
/// within 1e-4 of it, and no warning says the flank was moved approximately.
#[cfg(feature = "solidcore")]
#[test]
fn offset_face_moves_a_turned_or_tilted_threads_flank_exactly() {
    use solidcraft_kernel::api::record::brep::Surface;
    // (what, turned before the thread, the axis it is turned about after it, start_on_face)
    let cases = [
        ("unturned", false, None, None),
        ("turned 30° and then threaded", true, None, None),
        ("turned 30° and then threaded with the older start", true, None, Some(false)),
        ("threaded and then turned 30°", false, Some([0.0, 0.0, 1.0]), None),
        ("threaded and then tilted 30° about X", false, Some([1.0, 0.0, 0.0]), None),
        ("threaded and then tilted 30° about a skew axis", false, Some([1.0, 2.0, 0.5]), None),
    ];
    let mut exact_lost = None;
    for (what, before, after, start_on_face) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 6, "body_name": "Rod"}));
        let turn = |s: &mut Session, axis: [f64; 3]| {
            run(s, "solid.move", json!({"bodies": ["Rod"], "axis": axis, "angle": "30 deg"}));
        };
        let mut p = json!({"face": [5, 0, 3], "designation": "M10", "modeled": true});
        if before {
            turn(&mut s, [0.0, 0.0, 1.0]);
            let a = 30f64.to_radians();
            p["face"] = json!([5.0 * a.det_cos(), 5.0 * a.det_sin(), 3.0]);
        }
        if let Some(on) = start_on_face {
            p["start_on_face"] = json!(on);
        }
        run(&mut s, "solid.thread", p);
        if let Some(axis) = after {
            turn(&mut s, axis);
        }
        // The rod's first flank, by its name.
        let flank = {
            let state = s.model.state();
            let rod = state.body("Rod").unwrap();
            let i = rod.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
            solidcraft_doc::naming::face_names(rod)[i].clone()
        };
        let volume = exact_volume(&s, "Rod");
        run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": [flank], "distance": "-0.05"}));
        let lost = volume - exact_volume(&s, "Rod");
        let warned =
            s.model.results.iter().filter_map(|r| r.warning.as_deref()).any(|w| w.contains("such as a thread's flank, was moved approximately"));
        assert!(!warned, "{what}: warned");
        let state = s.model.state();
        let kept = state
            .body("Rod")
            .unwrap()
            .body
            .record()
            .faces
            .iter()
            .any(|f| matches!(&f.surface, Surface::Sweep { definition } if definition.normal_offset.is_some()));
        assert!(kept, "{what}: the moved flank lost its exact definition");
        let exact_lost = *exact_lost.get_or_insert(lost);
        assert!((lost - exact_lost).abs() <= 1e-4 * exact_lost, "{what}: lost {lost} mm³, exactly {exact_lost} mm³");
    }
}

/// The flanks of a thread move a second time, on the surfaces the first move left: out and part of the
/// way back, as when the first clearance was too much. The second move was refused with
/// "no room could be shown inside the body behind it", as those surfaces have more patches than a
/// distance bound was allowed to make (8480 on the M100).
///
/// The volumes are by hand. A thread's axial profile turns about the axis, so a rod of length `h` has
/// `h / P` times one pitch's `pi r^2 dz`: the crest `P / 8` wide at the radius `R`, the root at
/// `R1 = R - 5 sqrt(3) / 16 P` and two flanks of slope `k = tan(30°)`. A flank moved by `d` along its normal
/// moves `d sqrt(1 + k^2 + (c / r)^2)` along the axis at the radius `r`, `c = P / (2 pi)`, so both flanks add
/// `2 (h / P) 2 pi d` times the integral of `sqrt((1 + k^2) r^2 + c^2) dr` from `R1` to `R`. What that leaves
/// out grows with `d^3` and is under 1e-8 of the volume here.
#[test]
fn offset_face_moves_a_threads_flanks_a_second_time() {
    for (what, radius, height, designation, before, moves) in [
        ("M100x6", 50.0, 26.998, "M100x6", 196_957.715_353, [(0.223, 199_245.533_938), (-0.1727, 197_473.756_944)]),
        ("M30x3.5", 15.0, 14.0, "M30x3.5", 8_562.314_463, [(0.04, 8_624.158_301), (-0.0127, 8_604.522_882)]),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": radius, "height": height, "body_name": "Rod"}));
        run(&mut s, "solid.thread", json!({"face": [radius, 0, height / 2.0], "designation": designation, "modeled": true}));
        let made = exact_volume(&s, "Rod");
        assert!((made - before).abs() < 1e-8 * before, "{what}: {made} for {before}");
        for (distance, want) in moves {
            let flanks: Vec<String> = {
                let state = s.model.state();
                let rod = state.body("Rod").unwrap();
                let names = solidcraft_doc::naming::face_names(rod);
                let faces = &rod.body.record().faces;
                (0..faces.len()).filter(|&i| matches!(faces[i].surface, Surface::Sweep { .. })).map(|i| names[i].clone()).collect()
            };
            assert_eq!(flanks.len(), 2, "{what}: {flanks:?}");
            run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": flanks, "distance": distance}));
            let got = exact_volume(&s, "Rod");
            assert!((got - want).abs() < 1e-8 * want, "{what}, moved by {distance}: {got} for {want}");
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{what}: {:?}", s.model.results);
    }
}

/// One flank of a threaded M12x1.75 hole, 8.841 deep, moves into the hole by 0.0191. The hole's end is so
/// near a split of its rim that the flank's corner slides past it, which the explicit ends of a moved
/// thread don't follow: the move was refused, though the marched ends build it.
///
/// By hand, as in [`offset_face_moves_a_threads_flanks_a_second_time`], for one flank: the 28 x 28 block less the hole's
/// thread is 6097.612 732 6, and the flank adds 3.668 180 0.
#[test]
fn offset_face_moves_a_flank_whose_corner_passes_a_split_of_the_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 28, "width": 28, "height": 8.841, "corner": [-14, -14, 0], "body_name": "Nut"}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 8.841], "diameter": 10.1056}));
    run(&mut s, "solid.thread", json!({"face": [5.0528, 0, 4.4205], "designation": "M12x1.75", "modeled": true}));
    let made = exact_volume(&s, "Nut");
    assert!((made - 6_097.612_732_6).abs() < 1e-8 * made, "{made}");
    // the flank whose corner slides past the split is one of the two, so each is moved on its own
    let flanks: Vec<String> = {
        let state = s.model.state();
        let nut = state.body("Nut").unwrap();
        let names = solidcraft_doc::naming::face_names(nut);
        let faces = &nut.body.record().faces;
        (0..faces.len()).filter(|&i| matches!(faces[i].surface, Surface::Sweep { .. })).map(|i| names[i].clone()).collect()
    };
    assert_eq!(flanks.len(), 2, "{flanks:?}");
    for flank in flanks {
        run(&mut s, "solid.offset_face", json!({"body": "Nut", "faces": [flank], "distance": 0.0191}));
        let got = exact_volume(&s, "Nut");
        assert!((got - 6_101.280_912_6).abs() < 1e-8 * got, "{flank}: {got}");
        run(&mut s, "edit.undo", json!({}));
    }
}

/// The nut of [`offset_face_moves_a_flank_whose_corner_passes_a_split_of_the_rim`] as high as leaves
/// its thread's last edge half a turn long: counted from the bottom at 8.702, from the top at 8.889.
/// The other half turn of the same helix runs the opposite way in its middle, so which of the two is
/// the edge moved is not told by comparing the middles.
///
/// By hand: every level section of the nut is the same one turned, before the move and after it, so
/// both volumes go with the height: 6097.612 732 6 and 6101.280 912 6 at 8.841.
#[test]
fn offset_face_moves_a_flank_whose_last_edge_is_half_a_turn() {
    for height in [8.702, 8.889] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 28, "width": 28, "height": height, "corner": [-14, -14, 0], "body_name": "Nut"}));
        run(&mut s, "solid.hole", json!({"position": [0, 0, height], "diameter": 10.1056}));
        run(&mut s, "solid.thread", json!({"face": [5.0528, 0, height / 2.0], "designation": "M12x1.75", "modeled": true}));
        let [made, moved] = [6_097.612_732_6, 6_101.280_912_6].map(|v| v * height / 8.841);
        let got = exact_volume(&s, "Nut");
        assert!((got - made).abs() < 1e-8 * made, "{height}: {got} for {made}");
        let flanks: Vec<String> = {
            let state = s.model.state();
            let nut = state.body("Nut").unwrap();
            let names = solidcraft_doc::naming::face_names(nut);
            let faces = &nut.body.record().faces;
            (0..faces.len()).filter(|&i| matches!(faces[i].surface, Surface::Sweep { .. })).map(|i| names[i].clone()).collect()
        };
        assert_eq!(flanks.len(), 2, "{height}: {flanks:?}");
        for flank in flanks {
            run(&mut s, "solid.offset_face", json!({"body": "Nut", "faces": [flank], "distance": 0.0191}));
            let got = exact_volume(&s, "Nut");
            assert!((got - moved).abs() < 1e-8 * moved, "{height}, {flank}: {got} for {moved}");
            run(&mut s, "edit.undo", json!({}));
        }
    }
}

/// A flank of a threaded M6x1 hole, 5.805 deep, offset and then carried along the axis, where its corner
/// slides past a point that only splits the rim of the hole's end. The move was refused, as the corner has no
/// place on the piece of the rim it bounds; the pieces are joined first now, as Offset Face joins them.
///
/// By hand, as in [`offset_face_moves_a_threads_flanks_a_second_time`] for one flank and
/// [`move_face_carries_a_flank_that_offset_face_moved`] for the move: the 11.6 x 11.6 block less the hole's thread is
/// 647.854 231, the offset of 0.0314 adds 1.956 178, and a millimetre along the axis is worth
/// `pi (R^2 - R1^2) h / P = 53.883 362`.
#[test]
fn move_face_carries_an_offset_flank_past_a_split_of_the_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 11.6, "width": 11.6, "height": 5.805, "corner": [-5.8, -5.8, 0], "body_name": "Nut"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [0, 0, -1], "radius": 2.458_734_122_634_726, "height": 7.805, "axis": [0, 0, 1], "operation": "cut", "targets": ["Nut"]}),
    );
    run(&mut s, "solid.thread", json!({"face": [2.458_734_122_634_726, 0, 2.9025], "designation": "M6x1", "modeled": true}));
    let made = exact_volume(&s, "Nut");
    assert!((made - 647.854_231).abs() < 1e-8 * made, "{made}");
    let flank = |s: &Session| {
        let state = s.model.state();
        let nut = state.body("Nut").unwrap();
        let i = nut.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
        solidcraft_doc::naming::face_names(nut)[i].clone()
    };
    let picked = flank(&s);
    run(&mut s, "solid.offset_face", json!({"body": "Nut", "faces": [&picked], "distance": 0.0314}));
    let got = exact_volume(&s, "Nut");
    assert!((got - 649.810_409).abs() < 1e-7 * got, "offset: {got}");
    run(&mut s, "solid.transform_face", json!({"body": "Nut", "face": picked, "translate": [0, 0, 0.0416]}));
    let got = exact_volume(&s, "Nut");
    assert!((got - 652.051_957).abs() < 1e-7 * got, "moved: {got}");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
}

/// Each flank of a rod's thread of few turns, M64x6 and 31.306 long, offset and then carried along the
/// axis twice, there and part of the way back. A flank winds several turns and meets the rod's end on
/// each; the second move was refused, for the one flank at once and for the other after nine minutes, as the
/// search for its edge there went from one turn to another. The same on the left-hand thread, which is its
/// mirror image and so has the same volumes. As the application does, without "Certify geometry".
///
/// By hand, as in [`offset_face_moves_a_threads_flanks_a_second_time`] for one flank and, for the moves,
/// as in [`move_face_carries_a_flank_that_offset_face_moved`]: 89688.024 563 as made, 267.482 276 less
/// offset by -0.0716, then `pi (R^2 - R1^2) h / P = 3234.086 085` for each millimetre along the axis, more
/// where the flank moves out of the ridge and less where it moves into it.
#[test]
fn move_face_carries_an_offset_flank_of_a_rod_there_and_back() {
    solidcraft_kernel::rigor::following_designs(|| {
        for (designation, second) in [("M64x6", false), ("M64x6", true), ("M64x6 LH", false)] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": 32, "height": 31.306, "body_name": "Rod"}));
            run(&mut s, "solid.thread", json!({"face": [32, 0, 15.653], "designation": designation, "modeled": true}));
            let made = exact_volume(&s, "Rod");
            assert!((made - 89_688.024_563).abs() < 1e-8 * made, "{designation}: {made}");
            let picked = {
                let state = s.model.state();
                let rod = state.body("Rod").unwrap();
                let mut flanks = rod.body.record().faces.iter().enumerate().filter(|(_, f)| matches!(f.surface, Surface::Sweep { .. }));
                let (i, _) = flanks.nth(usize::from(second)).unwrap();
                solidcraft_doc::naming::face_names(rod)[i].clone()
            };
            run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": [&picked], "distance": -0.0716}));
            let offset = exact_volume(&s, "Rod");
            assert!((offset - 89_420.542_286).abs() < 1e-8 * offset, "{designation}, offset: {offset}");
            let out = if second { -3_234.086_085 } else { 3_234.086_085 };
            let mut carried = 0.0;
            for rise in [-0.1815, 0.0629] {
                run(&mut s, "solid.transform_face", json!({"body": "Rod", "face": picked, "translate": [0, 0, rise]}));
                carried += rise;
                let (got, want) = (exact_volume(&s, "Rod"), 89_420.542_286 + out * carried);
                assert!((got - want).abs() < 1e-7 * want, "{designation}, moved by {rise}: {got} for {want}");
            }
            assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{designation}: {:?}", s.model.results);
        }
    });
}

/// A flank that Offset Face has moved is carried along the axis up to where the flat beside it closes: 1 %
/// short of that it is built, and 1 % past it the move is refused and the rod stays as it was. Such moves were
/// refused only after all the rod's faces had been intersected, half a minute and more.
///
/// By hand, for M6x1: an offset by `d` moves the flank at radius `r` by `d sqrt(1 + tan^2 30 + (P / 2 pi r)^2)`
/// along the axis, out of the ridge. With `d` 0.0063 mm the crest's flat, P/8 at 3 mm, is then 0.132282 mm
/// wide, and the root's, P/4 at 2.458734 mm, 0.242714 mm. The offset rod holds 256.381 315 mm3, and a
/// millimetre along the axis is worth `pi (R^2 - R1^2) h / P = 103.357 664`.
#[test]
fn move_face_carries_an_offset_flank_until_the_flat_beside_it_closes() {
    solidcraft_kernel::rigor::following_designs(|| {
        for (rise, room) in [(0.2403, 0.242_714), (0.2451, 0.242_714), (-0.1309, 0.132_282), (-0.1336, 0.132_282_f64)] {
            let mut s = Session::default();
            run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 11.135, "body_name": "Rod"}));
            run(&mut s, "solid.thread", json!({"face": [3, 0, 5.5675], "designation": "M6x1", "modeled": true}));
            let face = {
                let state = s.model.state();
                let rod = state.body("Rod").unwrap();
                let i = rod.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
                solidcraft_doc::naming::face_names(rod)[i].clone()
            };
            run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": [&face], "distance": 0.0063}));
            let offset = exact_volume(&s, "Rod");
            assert!((offset - 256.381_315).abs() < 1e-7 * offset, "{offset}");
            let moved = s.execute("solid.transform_face", &json!({"body": "Rod", "face": face, "translate": [0, 0, rise]}));
            if f64::abs(rise) < room {
                moved.unwrap();
                let (got, want) = (exact_volume(&s, "Rod"), 256.381_315 + 103.357_664 * rise);
                assert!((got - want).abs() < 2e-7 * want, "{rise}: {got} for {want}");
            } else {
                let error = moved.unwrap_err().to_string();
                assert!(error.contains("the flat of the thread beside it would close on the way"), "{rise}: {error}");
                assert_eq!(exact_volume(&s, "Rod"), offset, "{rise}");
            }
        }
    });
}

/// Move Face takes a thread's flank along the axis after Offset Face has moved it. The offset flank
/// keeps its exact definition, and the move was refused with "the screw offset's adjacent supports do
/// not have a certified reach", as the thread's two flanks then turn about origins that differ.
///
/// By hand, for the block less the hole: the offset as in [`offset_face_moves_a_threads_flanks_a_second_time`],
/// for one flank. A flank carried by `z` along the axis then takes or gives `pi (R^2 - R1^2) z` in each
/// of the `h / P` turns; here the first flank gives it. The nut with chamfered ends is summed over the
/// chamfers' height instead, with the thread's profile cut off at the cone's radius. Each volume is over
/// 5e-4 of itself away from the one before the move.
///
/// A second Offset Face of the carried flank comes last. An offset and a move along the axis commute, so
/// the volume is that of one flank offset by both distances and carried by the same `z`. Then both
/// flanks are offset at once, by one more distance each. On the M20 nut the second offset takes the flank's
/// foot past the middle the thread's root flat had, and the flank's whole length counts there too.
#[test]
fn move_face_carries_a_flank_that_offset_face_moved() {
    for (designation, width, height, radius, chamfer, distance, rise, want, again, last, both, end) in [
        ("M20x2.5", 34.0, 15.28, 8.646_835, 0.0, 0.0274, 0.0792, 13_607.514_30, 0.05, 13_635.505_75, -0.02, 13_613.112_52),
        ("M64x6", 104.4, 40.744, 28.752_405, 0.0, -0.0564, 0.2553, 328_157.094_80, 0.12, 328_740.538_96, -0.05, 328_254.335_42),
        ("M16x2", 27.6, 8.377, 6.917_468, 1.642, -0.0145, 0.0136, 4_865.438_82, 0.04, 4_872.709_77, -0.02, 4_865.438_82),
    ] {
        let mut s = Session::default();
        let half = width / 2.0;
        run(&mut s, "solid.box", json!({"length": width, "width": width, "height": height, "corner": [-half, -half, 0], "body_name": "Nut"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, -1], "radius": radius, "height": height + 2.0, "axis": [0, 0, 1], "operation": "cut", "targets": ["Nut"]}),
        );
        if chamfer > 0.0 {
            run(&mut s, "solid.chamfer", json!({"edges": [[radius, 0, 0], [radius, 0, height]], "distance": chamfer}));
        }
        run(&mut s, "solid.thread", json!({"face": [radius, 0, height / 2.0], "designation": designation, "modeled": true}));
        let flank = |s: &Session| {
            let state = s.model.state();
            let nut = state.body("Nut").unwrap();
            let i = nut.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
            solidcraft_doc::naming::face_names(nut)[i].clone()
        };
        // the same flank both times, by its name: the first swept face may be the other one by then
        let face = flank(&s);
        run(&mut s, "solid.offset_face", json!({"body": "Nut", "faces": [face], "distance": distance}));
        run(&mut s, "solid.transform_face", json!({"body": "Nut", "face": face, "translate": [0, 0, rise]}));
        let got = exact_volume(&s, "Nut");
        assert!((got - want).abs() < 5e-7 * want, "{designation}: {got} for {want}");
        run(&mut s, "solid.offset_face", json!({"body": "Nut", "faces": [face], "distance": again}));
        let got = exact_volume(&s, "Nut");
        assert!((got - last).abs() < 5e-7 * last, "{designation}, offset again: {got} for {last}");
        let flanks: Vec<String> = {
            let state = s.model.state();
            let nut = state.body("Nut").unwrap();
            let names = solidcraft_doc::naming::face_names(nut);
            let faces = &nut.body.record().faces;
            (0..faces.len()).filter(|&i| matches!(faces[i].surface, Surface::Sweep { .. })).map(|i| names[i].clone()).collect()
        };
        assert_eq!(flanks.len(), 2, "{designation}: {flanks:?}");
        run(&mut s, "solid.offset_face", json!({"body": "Nut", "faces": flanks, "distance": both}));
        let got = exact_volume(&s, "Nut");
        assert!((got - end).abs() < 5e-7 * end, "{designation}, both flanks: {got} for {end}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{designation}: {:?}", s.model.results);
    }
}

/// The corner of a carried flank on a chamfered end slides past the end of the land's piece it bounds: the
/// pieces are joined first. The move was refused, though it is a 25th of the pitch.
///
/// By hand, summed over the height as in [`move_face_carries_a_flank_that_offset_face_moved`]: 429.522 55 mm3
/// for the rod, 424.513 78 with one flank offset. That flank carried by 0.0596 along the axis gives
/// 419.439 81 one way and 429.587 75 the other, so the same move of the two flanks gives one each.
#[cfg(feature = "solidcore")]
#[test]
fn a_carried_flanks_corner_slides_past_the_end_of_its_piece() {
    let mut got = Vec::new();
    for pick in 0..2 {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0, 0, 0], "radius": 5, "height": 6.797, "axis": [0, 0, 1], "operation": "new", "body_name": "Rod"}),
        );
        run(&mut s, "solid.chamfer", json!({"edges": [[5, 0, 0], [5, 0, 6.797]], "distance": 1.068}));
        run(&mut s, "solid.thread", json!({"face": [5, 0, 3.3985], "designation": "M10x1.5", "modeled": true}));
        let face = {
            let state = s.model.state();
            let rod = state.body("Rod").unwrap();
            let faces = &rod.body.record().faces;
            let i = (0..faces.len()).filter(|&i| matches!(faces[i].surface, Surface::Sweep { .. })).nth(pick).unwrap();
            solidcraft_doc::naming::face_names(rod)[i].clone()
        };
        run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": [face], "distance": -0.0509}));
        run(&mut s, "solid.transform_face", json!({"body": "Rod", "face": face, "translate": [0, 0, -0.0596]}));
        got.push(exact_volume(&s, "Rod"));
    }
    got.sort_by(f64::total_cmp);
    for (got, want) in got.iter().zip([419.439_81, 429.587_75]) {
        assert!((got - want).abs() < 1e-6 * want, "{got} for {want}");
    }
}

/// A flank that Offset Face has moved, carried 3/8 of the pitch and so past where the flat beside it closes, is
/// refused with little work and the rod left as it was. The end's plane meets the flank's surface, continued,
/// 137 m away there, and bounding that took over 400 s, some 75 checks for a stop in each. The refusal takes
/// fewer than 1,000 checks. A carry of 0.15 mm is built, and cancelled in the middle of its work it ends there:
/// it is not tried in another way, and the rod is left as it was then too. As the application does, without
/// "Certify geometry".
///
/// By hand, as in [`move_face_carries_an_offset_flank_until_the_flat_beside_it_closes`]: the offset rod holds
/// 4369.455 157 mm3, and a millimetre along the axis is worth 518.073 203.
#[cfg(feature = "solidcore")]
#[test]
fn a_flank_carried_past_the_rods_end_is_refused_with_little_work() {
    solidcraft_kernel::rigor::following_designs(|| {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 16.339, "body_name": "Rod"}));
        run(&mut s, "solid.thread", json!({"face": [10, 0, 8.1695], "designation": "M20x2.5", "modeled": true}));
        let face = {
            let state = s.model.state();
            let rod = state.body("Rod").unwrap();
            let i = rod.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
            solidcraft_doc::naming::face_names(rod)[i].clone()
        };
        run(&mut s, "solid.offset_face", json!({"body": "Rod", "faces": [face], "distance": -0.0422}));
        let before = exact_volume(&s, "Rod");
        assert!((before - 4_369.455_157).abs() < 1e-7 * before, "{before}");
        let carry = |rise: f64| json!({"body": "Rod", "face": face, "translate": [0, 0, rise]});
        let (carried, stopped) = solidcraft_kernel::within_polls(1_000, || s.execute("solid.transform_face", &carry(0.9375)));
        assert!(!stopped, "far more work than a refusal takes");
        assert!(carried.is_err(), "{carried:?}");
        assert_eq!(exact_volume(&s, "Rod"), before);
        let (cancelled, stopped) = solidcraft_kernel::within_polls(500, || s.execute("solid.transform_face", &carry(0.15)));
        assert!(stopped && cancelled.is_err(), "{cancelled:?}");
        assert_eq!(exact_volume(&s, "Rod"), before);
        run(&mut s, "solid.transform_face", carry(0.15));
        let got = exact_volume(&s, "Rod");
        assert!((got - 4_447.166_138).abs() < 1e-7 * got, "{got}");
    });
}

/// #16875: a pattern that repeats an Offset Face moves the copied faces as Offset Face does, and
/// says so in the same way when a copy's flank is moved approximately. An M10 rod threaded along
/// Z is copied as a body by a first pattern. An Offset Face moves the rod's first flank exactly,
/// and a second pattern, the same as the first, repeats the Offset Face on the copy's flank. Turned
/// 30° about an axis beside the rod, the copy's groove starts off the world planes, and its flank
/// is moved exactly all the same. Whatever the copy, the second pattern warns
/// exactly when the copy's flank lost its sweep, and takes the copy the volume the first took.
#[cfg(feature = "solidcore")]
#[test]
fn a_pattern_of_an_offset_face_warns_when_it_moves_a_copied_flank_approximately() {
    use solidcraft_kernel::api::record::brep::Surface;
    const NOTE: &str = "such as a thread's flank, was moved approximately";
    let cases = [
        (
            "turned 30° about an axis beside the rod",
            "solid.pattern.circular",
            json!({"axis": {"origin": [30, 0, 0], "dir": [0, 0, 1]}, "count": 2, "angle": "30 deg"}),
            Some(false),
        ),
        ("moved 20 mm along x", "solid.pattern.rectangular", json!({"dir1": [1, 0, 0], "count1": 2, "spacing1": 20}), None),
    ];
    for (what, command, copies, approximate) in cases {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 6, "body_name": "Rod"}));
        run(&mut s, "solid.thread", json!({"face": [5, 0, 3], "designation": "M10", "modeled": true}));
        let flank = {
            let state = s.model.state();
            let rod = state.body("Rod").unwrap();
            let i = rod.body.record().faces.iter().position(|f| matches!(f.surface, Surface::Sweep { .. })).unwrap();
            solidcraft_doc::naming::face_names(rod)[i].clone()
        };
        let mut bodies = copies.clone();
        bodies["bodies"] = json!(["Rod"]);
        run(&mut s, command, bodies);
        let copy = s.model.state().bodies.iter().map(|b| b.name.clone()).find(|n| n != "Rod").unwrap();
        let sweeps = |s: &Session| {
            let state = s.model.state();
            state.body(&copy).unwrap().body.record().faces.iter().filter(|f| matches!(f.surface, Surface::Sweep { .. })).count()
        };
        let warned = |s: &Session| s.model.results.last().and_then(|r| r.warning.as_deref()).is_some_and(|w| w.contains(NOTE));
        // Named by its face, the Offset Face holds to no one body: its copy moves the copy's flank.
        let rod = exact_volume(&s, "Rod");
        run(&mut s, "solid.offset_face", json!({"faces": [flank], "distance": "-0.05", "name": "Offset"}));
        assert!(!warned(&s), "{what}: the rod's own flank is moved exactly");
        let taken = rod - exact_volume(&s, "Rod");
        let (before, volume) = (sweeps(&s), exact_volume(&s, &copy));
        let mut offsets = copies.clone();
        offsets["features"] = json!(["Offset"]);
        run(&mut s, command, offsets);
        let lost = sweeps(&s) < before;
        assert_eq!(warned(&s), lost, "{what}: the copy's flank lost its sweep: {lost}");
        if let Some(approximate) = approximate {
            assert_eq!(lost, approximate, "{what}: the copy's flank moved approximately");
        }
        let copy_taken = volume - exact_volume(&s, &copy);
        assert!((copy_taken - taken).abs() <= 1e-4 * taken, "{what}: the copy lost {copy_taken} mm³, the rod {taken} mm³");
    }
}

/// A stable whole side follows the sketch diameter, including a pre-SMLib piece name.
/// Cosmetic stock is π 6² 40; modelled stock loses 40/P identical groove sections.
#[test]
fn a_thread_follows_an_edited_sketch_diameter_with_a_numbered_whole_side() {
    for modeled in [false, true] {
        for radius in [4.97, 5.0] {
            for numbered in [false, true] {
                let mut s = Session::default();
                run(&mut s, "parameters.add", json!({"name": "D", "expression": "10 mm"}));
                run(&mut s, "sketch.create", json!({"plane": "XY"}));
                run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": "D"}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "solid.extrude", json!({"distance": 40}));
                run(&mut s, "solid.thread", json!({"face": [radius, 0, 20], "modeled": modeled}));
                let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
                let thread = saved["features"].as_array_mut().unwrap().last_mut().unwrap();
                thread["face"] = json!([radius, 0, 20]);
                thread["face_names"] = json!([if numbered { "F2:side:c1#1" } else { "F2:side:c1" }]);
                let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
                run(&mut reopened, "parameters.change", json!({"name": "D", "expression": "12 mm"}));
                assert!(reopened.model.results.iter().all(|r| r.error.is_none()), "{:?}", reopened.model.results);
                let state = reopened.model.state();
                // Modelled threads record their selected exact face separately from cosmetic threads.
                let records: Vec<_> = if modeled { state.modelled_threads.values().flatten().collect() } else { state.threads.iter().collect() };
                assert_eq!(records.len(), 1, "one thread must follow Body1 after the diameter edit");
                assert_eq!(records[0].body, "Body1");
                assert_eq!(records[0].major_diameter, 12.0);
                let want = PI * 36.0 * 40.0 - if modeled { 40.0 / 1.75 * ext_turn(12.0, 1.75, 6.0) } else { 0.0 };
                let got = exact_volume(&reopened, "Body1");
                assert!((got - want).abs() < want * 2e-4, "{got} vs {want}");
                assert!((over_crests(&reopened, "Body1") - 12.0).abs() < 1e-6);
            }
        }
    }
}

#[test]
fn a_numbered_thread_side_with_several_pieces_refuses_an_off_surface_pick() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 40}));
    // Opposite full-height keyways split the side, while the central core joins the body.
    run(&mut s, "solid.box", json!({"corner": [4, -1, -1], "length": 6, "width": 2, "height": 42, "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [-10, -1, -1], "length": 6, "width": 2, "height": 42, "operation": "cut"}));
    let names = solidcraft_doc::naming::face_names(s.model.state().body("Body1").unwrap());
    let sides: Vec<_> = names.iter().filter(|n| n.starts_with("F1:side")).collect();
    assert!(sides.len() > 1, "the slot must split the named side: {names:?}");
    run(&mut s, "solid.thread", json!({"face": [0, 5, 10], "modeled": false}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let thread = saved["features"].as_array_mut().unwrap().last_mut().unwrap();
    thread["face_names"] = json!(["F1:side#99"]);
    thread["face"] = json!([4, 0, 10]);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert!(reopened.model.results.iter().any(|r| r.error.as_ref().is_some_and(|e| e.contains("no longer exists"))));
}

/// The fallback wall pick is r/2 below the entry. A 1.7 mm post above the slab
/// puts that pick on the slab for a cosmetic M8 bore (r = 3.4 mm), even though
/// the blind 1 mm cut removes only the post's top and leaves no bore wall.
#[test]
fn a_blind_tapped_hole_over_a_narrow_post_reports_no_wall() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,0],"body_name":"Stock"}));
    run(&mut s, "solid.cylinder", json!({"radius":1,"height":1.7,"base":[0,0,10],"operation":"join","targets":["Stock"]}));
    let before = s.doc.to_json();
    let error = s
        .execute(
            "solid.hole",
            &json!({
                "position":[0,0,11.7],"direction":[0,0,-1],"diameter":6.8,"depth":1,"thread":"M8","modeled":false
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("the hole leaves no wall to thread: no ⌀6.8 mm cylindrical wall is left around it"), "{error}");
    assert!(!error.contains("use Hole with a thread"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.state().threads.is_empty());
}

/// #7596: Thread adds to an existing round wall; Hole makes a tapped opening in a flat face.
#[test]
fn flat_face_thread_refusal_points_to_a_working_threaded_hole() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}));
    run(&mut s, "solid.extrude", json!({"distance":"40 mm"}));
    let face = [-1.1509736206004817, -0.8292473403024019, 40.0];
    let before = s.doc.to_json();
    let stock_volume = volume(&mut s, "Body1");
    for modeled in [false, true] {
        let error = s.execute("solid.thread", &json!({"face":face,"modeled":modeled})).unwrap_err().to_string();
        assert!(
            error.contains("Thread needs the round wall of a hole or shaft; for a threaded hole in this face, use Hole with a thread."),
            "{error}"
        );
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(volume(&mut s, "Body1"), stock_volume);
        assert!(s.model.state().threads.is_empty());
    }
    // A pick away from any face retains the original refusal.
    let error = s.execute("solid.thread", &json!({"face":[100,100,100]})).unwrap_err().to_string();
    assert!(error.contains("no cylindrical face there to thread"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "solid.hole", json!({"position":face,"direction":[0,0,-1],"thread":"M8","modeled":true}));
    let threads = run(&mut s, "model.threads", json!({}));
    assert_eq!(threads["threads"].as_array().unwrap().len(), 1);
    assert_eq!(threads["threads"][0]["designation"], "M8");
    assert_eq!(threads["threads"][0]["internal"], true);
    // ISO metric M8 coarse has P=1.25 mm. Its basic internal minor diameter is
    // D1 = D - 5H/4, H = sqrt(3)*P/2. A through thread removes more than the
    // minor bore, less than the major bore: pi*r_stock²*L - pi*(D/2)²*L.
    let major = 8.0;
    let minor = major - 5.0 * 3.0_f64.sqrt() * 1.25 / 8.0;
    let stock = PI * 10.0 * 10.0 * 40.0;
    let lower = stock - PI * major * major * 40.0 / 4.0;
    let upper = stock - PI * minor * minor * 40.0 / 4.0;
    let actual = volume(&mut s, "Body1");
    assert!(actual > lower && actual < upper, "{lower} < {actual} < {upper}");
}

/// Refs #6129: the triage's Ø20 x 20 cylinder stays curved and accepts a chamfer
/// after a 10 mm modelled thread, rather than turning the whole body into facets.
#[test]
fn a_partly_threaded_cylinder_keeps_curved_faces_and_takes_a_chamfer() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":20}));
    run(&mut s, "solid.thread", json!({"face":[10,0,15],"length":"10 mm","modeled":true}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let body = &measured["bodies"][0];
    assert_eq!(body["closed"], true);
    assert!(body["face_types"]["cylinder"].as_u64().unwrap_or(0) > 0, "{measured}");
    let before = body["volume_mm3"].as_f64().unwrap();
    // The M20 coarse groove (pitch 2.5) cannot reach below radius 8 mm:
    // ISO 724 root radius = 10 - 1.226869 * 2.5 / 2 > 8.
    assert!(before > PI * 8.0 * 8.0 * 20.0 && before < PI * 10.0 * 10.0 * 20.0, "{measured}");
    run(&mut s, "solid.chamfer", json!({"edges":[[10,0,0]],"distance":0.5}));
    let after = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(after["body_count"], 1);
    assert_eq!(after["bodies"][0]["closed"], true);
    // A 45-degree rim chamfer removes integral_0^d pi*(R²-(R-d+z)²) dz.
    let removed = PI * (10.0 * 0.5 * 0.5 - 0.5 * 0.5 * 0.5 / 3.0);
    assert!((before - after["bodies"][0]["volume_mm3"].as_f64().unwrap() - removed).abs() < 1e-6, "{after}");
}

/// Refs #4085: an automatic modelled thread on a 7 mm shaft used to choose M6
/// and then refuse the shaft. ISO M7 has a 1 mm pitch. Its threaded solid must
/// fit inside the original cylinder and contain the cylinder at its minor radius.
#[test]
fn automatic_modelled_thread_on_seven_mm_shaft_selects_m7() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter":7,"height":10,"body_name":"Shaft"}));
    run(&mut s, "solid.thread", json!({"face":[3.5,0,5],"modeled":true}));
    let threads = run(&mut s, "model.threads", json!({}));
    let listed = threads["threads"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{threads}");
    assert_eq!(listed[0]["designation"], "M7", "{threads}");
    assert_eq!(listed[0]["body"], "Shaft", "{threads}");
    let state = s.model.state();
    // A modelled groove has its own record, with no cosmetic annotation.
    assert!(state.threads.is_empty());
    let records: Vec<_> = state.modelled_threads.values().flatten().collect();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].major_diameter, 7.0);
    assert_eq!(records[0].pitch, 1.0);
    assert!(s.model.state().body("Shaft").unwrap().body.validity().is_empty());
    // ISO external minor diameter d3 = d - 17H/12, H = sqrt(3) P / 2.
    let minor_radius = (7.0 - 17.0 * 3f64.sqrt() / 24.0) / 2.0;
    let got = exact_volume(&s, "Shaft");
    assert!(got > PI * minor_radius * minor_radius * 10.0 && got < PI * 3.5 * 3.5 * 10.0, "{got}");
}

/// The radius about the axis through `at` (a point on the axis) of a threaded hole's void
/// (`internal`) or of a shaft, `depth` along `inward` from `at`, along the ray at `angle`: from
/// point classification, the first material going out from the hole's axis, or the first
/// material going in from `max` on a shaft.
fn end_radius(b: &solidcraft_kernel::Body, at: Vec3, inward: Vec3, depth: f64, angle: f64, internal: bool, max: f64) -> f64 {
    let ray = Vec3::new(1.0, 0.0, 0.0) * angle.det_cos() + Vec3::new(0.0, 1.0, 0.0) * angle.det_sin();
    let inside = |r: f64| matches!(b.classify_point(at + inward * depth + ray * r), Ok(solidcraft_kernel::PointClass::Inside));
    let step = 0.05;
    let (mut lo, mut hi) = if internal { (0.0, 0.2) } else { (max + step, max) };
    while !inside(hi) {
        lo = hi;
        hi += if internal { step } else { -step };
        assert!(hi > 0.0 && hi <= max + 1.0, "no material along the ray at depth {depth}");
    }
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        if inside(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// The radii at four angles about the axis of body `B`, `depth` in from `at`.
pub(crate) fn end_radii(s: &Session, at: Vec3, inward: Vec3, depth: f64, internal: bool, max: f64) -> [f64; 4] {
    let state = s.model.state();
    let body = &state.body("B").unwrap().body;
    [0.3, 1.7, 3.5, 5.0].map(|angle| end_radius(body, at, inward, depth, angle, internal, max))
}

/// `solid.thread` with the parameters `extra` on the face at `face`.
fn thread_with(s: &mut Session, face: [f64; 3], extra: Value) -> Value {
    let mut p = json!({"face": [face[0], face[1], face[2]]});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    run(s, "solid.thread", p)
}

/// A 20 x 20 x 12 mm block "B" with a 5 mm hole at its middle (10, 10), through it along z, with
/// a 90 degree countersink `cs` mm across at the top face when given.
fn drilled_block(cs: Option<f64>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 12, "body_name": "B"}));
    let hole = match cs {
        Some(cs) => json!({"position": [10, 10, 12], "diameter": 5, "type": "countersink", "cs_diameter": cs, "cs_angle": 90}),
        None => json!({"position": [10, 10, 12], "diameter": 5}),
    };
    run(&mut s, "solid.hole", hole);
    s
}

const TOP: [f64; 3] = [10.0, 10.0, 12.0];
const BOTTOM: [f64; 3] = [10.0, 10.0, 0.0];

/// M5 threaded through the 5 mm hole with both ends chamfered 1 mm deep.
fn thread_both_ends(s: &mut Session, modelled: bool, tip: &str) {
    let tip = json!({"designation": "M5", "chamfer_depth": 1, "tip": tip, "cone_tip": true, "continuous_flanks": true, "modeled": modelled});
    let tip = if tip["tip"] == "none" {
        let mut t = tip;
        t.as_object_mut().unwrap().remove("chamfer_depth");
        t
    } else {
        tip
    };
    thread_with(s, [12.5, 10.0, 6.0], tip);
}

/// An end of a hole already opened by a countersink takes no second cone from the thread's
/// chamfered end, through the commands that make it (#33713): the radius is the countersink's
/// own, 5 mm across at the face and 45 degrees in, down to the bore, with a cosmetic thread; with
/// a modelled one (whose face is first sized to the thread) it is what the same thread makes with
/// no chamfered ends. At the top end, the bottom end (a cone cut from below), and both.
#[test]
fn a_chamfered_thread_runs_out_of_a_countersink_at_either_end_without_a_step() {
    let depths = [0.5, 2.0, 2.4, 2.55, 2.8, 3.1, 4.0];
    let up = Vec3::new(0.0, 0.0, -1.0);
    let down = Vec3::new(0.0, 0.0, 1.0);
    let from_below = |s: &mut Session| {
        run(s, "solid.cone", json!({"base": [10, 10, -1], "radius": 6, "height": 6, "operation": "cut", "targets": ["B"]}));
    };
    for (what, top, bottom) in [("top", true, false), ("bottom", false, true), ("both", true, true)] {
        let build = |modelled: bool, tip: &str| {
            let mut s = drilled_block(top.then_some(10.0));
            if bottom {
                from_below(&mut s);
            }
            thread_both_ends(&mut s, modelled, tip);
            s
        };
        let cosmetic = build(false, "both");
        let (with, without) = (build(true, "both"), build(true, "none"));
        assert!(with.model.state().body("B").unwrap().body.validity().is_empty(), "{what}");
        for depth in depths {
            let want = (5.0_f64 - depth).max(2.5);
            for (end, countersunk, at, inward) in [("top", top, TOP, up), ("bottom", bottom, BOTTOM, down)] {
                if !countersunk {
                    continue;
                }
                let at = Vec3::new(at[0], at[1], at[2]);
                for r in end_radii(&cosmetic, at, inward, depth, true, 9.0) {
                    assert!((r - want).abs() < 3e-3, "{what}, {end} end, cosmetic, depth {depth}: radius {r}, the countersink alone {want}");
                }
                let (a, b) = (end_radii(&with, at, inward, depth, true, 9.0), end_radii(&without, at, inward, depth, true, 9.0));
                for (r, base) in a.into_iter().zip(b) {
                    assert!((r - base).abs() < 3e-3, "{what}, {end} end, modelled, depth {depth}: radius {r}, without chamfered ends {base}");
                }
            }
        }
    }
    // an end with no countersink keeps its chamfer: 1 mm deep from M5's minor radius
    let s = {
        let mut s = drilled_block(None);
        from_below(&mut s);
        thread_both_ends(&mut s, false, "both");
        s
    };
    for r in end_radii(&s, Vec3::new(TOP[0], TOP[1], TOP[2]), up, 0.05, true, 9.0) {
        assert!((r - 3.017).abs() < 3e-3, "plain top end: radius {r}, the chamfer's cone 3.017");
    }
    for r in end_radii(&s, Vec3::new(BOTTOM[0], BOTTOM[1], BOTTOM[2]), down, 2.55, true, 9.0) {
        assert!((r - 2.5).abs() < 3e-3, "countersunk bottom end: radius {r}");
    }
}

/// An edge break does not swallow the chamfer asked for: a 5.4 or 5.6 mm countersink on the hole,
/// on a short block and on a bar 4000 mm long, leaves the chamfer's own foot (1 mm deep from M5's
/// minor radius, 3.067 mm) at the face.
#[test]
fn an_edge_break_countersink_leaves_the_requested_chamfer_on_a_short_block_and_a_long_bar() {
    for (length, cs) in [(20.0, 5.4), (20.0, 5.6), (4000.0, 5.6)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": length, "width": 20, "height": 12, "body_name": "B"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "diameter": 5, "type": "countersink", "cs_diameter": cs, "cs_angle": 90}));
        thread_with(&mut s, [12.5, 10.0, 6.0], json!({"designation": "M5", "chamfer_depth": 1, "tip": "both", "cone_tip": true, "modeled": false}));
        for depth in [0.1, 0.25, 0.5, 0.6, 3.0] {
            let want = (3.067_f64 - depth).max(2.5);
            for r in end_radii(&s, Vec3::new(10.0, 10.0, 12.0), Vec3::new(0.0, 0.0, -1.0), depth, true, 9.0) {
                assert!((r - want).abs() < 4e-3, "{length} mm bar, {cs} mm countersink: radius {r} at depth {depth}, the requested chamfer {want}");
            }
        }
    }
}

/// A shaft's chamfer made by another feature, the mirror case: a 0.2 mm edge break leaves the
/// thread's chamfer as asked (radius 4 mm at the end, 45 degrees out to the crest), and a 2 mm
/// chamfer, wider than the thread's, is left as it is.
#[test]
fn a_chamfered_thread_on_a_shaft_with_a_chamfered_end_makes_the_wider_profile() {
    for (chamfer, expected) in
        [(0.2, vec![(0.05, 4.05), (0.45, 4.45), (0.8, 4.8), (1.2, 5.0)]), (2.0, vec![(0.05, 3.05), (0.5, 3.5), (1.0, 4.0), (1.9, 4.9)])]
    {
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 30, "body_name": "B"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[5, 0, 30]], "distance": chamfer}));
        thread_with(&mut s, [5.0, 0.0, 15.0], json!({"designation": "M10", "chamfer_depth": 1, "tip": "both", "cone_tip": true, "modeled": false}));
        for (depth, want) in expected {
            for r in end_radii(&s, Vec3::new(0.0, 0.0, 30.0), Vec3::new(0.0, 0.0, -1.0), depth, false, 7.0) {
                assert!((r - want).abs() < 4e-3, "{chamfer} mm chamfer: radius {r} at depth {depth}, {want}");
            }
        }
    }
}

/// A taper thread on a bore whose countersink already holds its chamfer: the same as no
/// chamfered ends, cosmetic and modelled.
#[test]
fn a_taper_threads_chamfered_end_adds_nothing_inside_a_countersink_that_holds_it() {
    for modelled in [false, true] {
        let build = |tip: &str| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-20, -20, 0], "length": 40, "width": 40, "height": 20, "body_name": "B"}));
            run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": 18, "depth": 40}));
            run(&mut s, "solid.cone", json!({"base": [0, 0, 21], "radius": 12, "height": -12, "operation": "cut", "targets": ["B"]}));
            let mut p = json!({"designation": "1/2-14 NPT", "chamfer_depth": 1.5, "tip": tip, "modeled": modelled, "from": [9, 0, 20]});
            if tip == "none" {
                p.as_object_mut().unwrap().remove("chamfer_depth");
            }
            thread_with(&mut s, [9.0, 0.0, 10.0], p);
            s
        };
        let (with, without) = (build("both"), build("none"));
        for depth in [0.5, 1.5, 1.9] {
            let at = Vec3::new(0.0, 0.0, 20.0);
            let (a, b) = (
                end_radii(&with, at, Vec3::new(0.0, 0.0, -1.0), depth, true, 14.0),
                end_radii(&without, at, Vec3::new(0.0, 0.0, -1.0), depth, true, 14.0),
            );
            for (r, base) in a.into_iter().zip(b) {
                assert!((r - base).abs() < 4e-3, "modelled {modelled}, depth {depth}: radius {r}, without chamfered ends {base}");
            }
        }
    }
}

/// Where the countersink covers only part of the rim (half of it milled flat down to the cone's
/// lower rim) the rule does not apply, and the thread builds a valid body as it did. A thread
/// saved without `cone_tip` cuts its chamfered end as it did: the ring the issue describes stays
/// (3.017 mm at 2.55 mm depth, the chamfer's cone 0.05 mm below the bore's end).
#[test]
fn a_partly_covered_rim_still_builds_and_an_older_design_cuts_its_chamfer_as_before() {
    let at = Vec3::new(10.0, 10.0, 12.0);
    let down = Vec3::new(0.0, 0.0, -1.0);
    let mut partial = drilled_block(Some(10.0));
    run(&mut partial, "solid.box", json!({"corner": [10, 0, 9.5], "length": 10, "width": 20, "height": 5, "operation": "cut", "targets": ["B"]}));
    thread_with(&mut partial, [12.5, 10.0, 5.0], json!({"designation": "M5", "chamfer_depth": 1, "tip": "both", "cone_tip": true, "modeled": false}));
    assert!(partial.model.state().body("B").unwrap().body.validity().is_empty());
    let mut legacy = drilled_block(Some(10.0));
    thread_with(&mut legacy, [12.5, 10.0, 6.0], json!({"designation": "M5", "chamfer_depth": 1, "tip": "both", "cone_tip": false, "modeled": false}));
    for r in end_radii(&legacy, at, down, 2.55, true, 9.0) {
        assert!((r - 3.017).abs() < 4e-3, "cone_tip false: radius {r} at 2.55 mm depth, the chamfer cut as before 3.017");
    }
}

/// A spline rim may exhaust the extent budget without losing its cylindrical support.
#[cfg(feature = "solidcore")]
#[test]
fn thread_on_cylinder_face_with_capped_rim_still_builds() {
    use solidcraft_kernel::api::record::brep::Curve;

    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":10,"height":10,"body_name":"Rod"}));
    let mut record = s.model.state().body("Rod").unwrap().body.record().clone();
    let top = record.edges.iter_mut().find(|e| matches!(&e.curve, Curve::Circle { frame, .. } if frame.origin[2] == 10.0)).unwrap();
    // As in the kernel extent cap test, 4000 asymmetric arches require more
    // halvings than MAX_PIECES. Rational circle arcs keep the rim on r=10.
    let spans = 4000usize;
    // Preserve the edge parameter shared by every face use. The original
    // circle is stored on its NURBS interval, not necessarily [0, 2*pi].
    let [start, finish] = top.interval;
    let mut knots = vec![start; 3];
    let mut homogeneous = vec![[10.0, 0.0, 10.0, 1.0]];
    let step = 2.0 * PI / spans as f64;
    let w = (step / 2.0).det_cos();
    for i in 0..spans {
        let mid = (i as f64 + 0.5) * step;
        let end = (i + 1) as f64 * step;
        let (sm, cm) = mid.det_sin_cos();
        let (se, ce) = end.det_sin_cos();
        homogeneous.push([10.0 * cm, 10.0 * sm, 12.0 * w, w]);
        homogeneous.push([10.0 * ce, 10.0 * se, if i % 2 == 0 { 10.5 } else { 10.0 }, 1.0]);
        let parameter = start + (finish - start) * (i + 1) as f64 / spans as f64;
        knots.extend([parameter, parameter]);
    }
    knots.push(finish);
    // The stored NURBS takes precedence over `curve` in exact queries. Clear
    // the original flat circle so the query reads the corrugated rim below.
    top.nurbs = None;
    top.curve = Curve::RationalSpline { knots, homogeneous };
    let cylinder = record.faces.iter().position(|f| matches!(f.surface, Surface::Cylinder { .. })).unwrap();
    let extent = solidcraft_kernel::query::Query::new(&record).cylinder_axial_extent(cylinder, record.tolerance).unwrap();
    assert!(!extent.within_tolerance, "the rim must exhaust the subdivision budget: {extent:?}");
    let body = solidcraft_kernel::Body::from_record(record).unwrap();
    let face = solidcraft_kernel::cylinder_face_at(&body, Vec3::new(10.0, 0.0, 5.0)).expect("capped rim remains a thread target");
    let a = face.axis_point.z + face.axis.z * face.start;
    let b = face.axis_point.z + face.axis.z * face.end;
    // Each polynomial arch [10,12,10.5] peaks at 78/7 mm. The
    // rational weight cos(pi/4000) differs from 1 by less than 3.1e-7;
    // its height differs by less than 4e-6 mm. Allow the capped sampling
    // range 0.01 mm, while excluding either endpoint or the control hull.
    assert!(a.min(b).abs() < 1e-8, "{face:?}");
    assert!((a.max(b) - 78.0 / 7.0).abs() < 0.01, "{face:?}");
    // Keep the cylinder's coarse display mesh for the named pick. The exact
    // extent must still come from the replacement B-rep, above that mesh's rim.
    let _display = s.model.state().body("Rod").unwrap().mesh();
    let state = std::sync::Arc::make_mut(&mut s.model.results.last_mut().unwrap().state);
    state.bodies[0].body = body;
    let reply = run(&mut s, "solid.thread", json!({"face":[10,0,5],"from":[10,0,0],"designation":"M20","length":5}));
    assert_eq!(reply["thread"]["designation"], "M20");
    assert_eq!(s.model.state().threads.len(), 1);
}

/// The exact volume and the face count of every body, each closed.
fn exact_size(s: &mut Session) -> (f64, u64) {
    let measured = run(s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert!(bodies.iter().all(|b| b["closed"] == json!(true)), "{measured}");
    (bodies.iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum(), bodies.iter().map(|b| b["faces"].as_u64().unwrap()).sum())
}

/// A block with `cuts` made in it in their order.
fn block_cut(size: [f64; 3], cuts: &[&Value]) -> (f64, u64) {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": [0, 0, 0], "body_name": "A"}));
    for cut in cuts {
        let made = run(&mut s, "solid.hole", (*cut).clone());
        assert!(made["warning"].is_null(), "{made}");
    }
    exact_size(&mut s)
}

/// #40892: a modelled thread that breaks into a counterbore or a countersink made before it has
/// all its turns, from the top face down, as when the thread is made first.
///
/// The counterbore's part by calculation: the block with the thread alone, 14304.4460 mm³, and with
/// the counterbored hole alone, 14154.9558 mm³, less the block's 14400 mm³, and the volume both
/// cuts take away, 15.640 mm³ (integrated over the thread alone in the block), is 14075.042 mm³,
/// within 0.02 mm³. Without the turns above the counterbore's floor it is 3.78 mm³ more.
#[test]
fn a_modelled_thread_that_breaks_into_a_counterbore_or_countersink_keeps_every_turn() {
    let counterbore = json!({"position": [51.3, 22.8, 8], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": 2});
    let thread = json!({"position": [48.9, 19, 8], "direction": [0, 0, -1], "thread": "M5x0.8", "modeled": true, "depth": 6});
    let block = [60.0, 30.0, 8.0];
    let (volume, faces) = block_cut(block, &[&counterbore, &thread]);
    assert!((volume - 14075.042).abs() < 0.02, "{volume}");
    assert_eq!(faces, 42);

    let countersink = json!({"position": [40, 25, 16], "diameter": 5, "type": "countersink", "cs_diameter": 9});
    let thread =
        json!({"position": [37.81855717713672, 20.924041681938064, 16], "direction": [0, 0, -1], "thread": "M6x1", "modeled": true, "depth": 5});
    let block = [80.0, 50.0, 16.0];
    let (volume, faces) = block_cut(block, &[&countersink, &thread]);
    let (other_order, _) = block_cut(block, &[&thread, &countersink]);
    assert!((volume - other_order).abs() < 2e-3, "{volume} with the countersink first, {other_order} with the thread first");
    assert_eq!(faces, 30);
}

/// #40892: a through hole between two counterbores, one from the top on one side of it and one from
/// the bottom on the other, has a wall whose faces overlap along the hole without one holding the
/// other. Its thread, modelled or cosmetic, runs along the whole wall whichever way the
/// counterbores lie, and so does a pattern's copy.
#[test]
fn a_thread_between_two_counterbores_runs_along_the_whole_wall() {
    for turn in 0..6 {
        let angle = 0.2 + f64::from(turn) * PI / 3.0;
        let away = [4.6 * angle.det_cos(), 4.6 * angle.det_sin()];
        let bore = |side: f64, z: f64, down: f64| {
            json!({"position": [20.0 + side * away[0], 20.0 + side * away[1], z], "direction": [0, 0, down], "diameter": 3,
                "depth": 3, "type": "counterbore", "cb_diameter": 9, "cb_depth": 2})
        };
        let (top, bottom) = (bore(1.0, 8.0, -1.0), bore(-1.0, 0.0, 1.0));
        let thread = |modeled: bool| json!({"position": [20, 20, 8], "direction": [0, 0, -1], "thread": "M5x0.8", "modeled": modeled, "name": "Tap"});
        let block = [70.0, 40.0, 8.0];
        let (volume, _) = block_cut(block, &[&top, &bottom, &thread(true)]);
        let (other_order, _) = block_cut(block, &[&thread(true), &top, &bottom]);
        assert!((volume - other_order).abs() < 2e-3, "turn {turn}: {volume} with the counterbores first, {other_order} with the thread first");

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 70, "width": 40, "height": 8, "corner": [0, 0, 0], "body_name": "A"}));
        run(&mut s, "solid.hole", top);
        run(&mut s, "solid.hole", bottom);
        run(&mut s, "solid.hole", thread(false));
        run(&mut s, "solid.pattern.rectangular", json!({"features": ["Tap"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
        let state = s.model.state();
        assert_eq!(state.threads.len(), 2, "turn {turn}: the hole's thread and its copy's");
        for t in &state.threads {
            assert!((t.end - t.start - 8.0).abs() < 1e-6, "turn {turn}: {} to {}", t.start, t.end);
        }
    }
}

/// #40892: a pattern of modelled tapped holes, cut together, keeps every turn of each where its
/// copies break into counterbores made before them.
#[test]
fn a_pattern_of_modelled_threads_that_break_into_counterbores_keeps_every_turn() {
    let counterbores = [21.3, 51.3].map(|x| json!({"position": [x, 22.8, 8], "diameter": 5, "type": "counterbore", "cb_diameter": 9, "cb_depth": 2}));
    let thread = json!({"position": [18.9, 19, 8], "direction": [0, 0, -1], "thread": "M5x0.8", "modeled": true, "depth": 6, "name": "Tap"});
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 8, "corner": [0, 0, 0], "body_name": "A"}));
    for cut in counterbores {
        run(&mut s, "solid.hole", cut);
    }
    run(&mut s, "solid.hole", thread);
    run(&mut s, "solid.pattern.rectangular", json!({"features": ["Tap"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 30}));
    // The block less what each of the two alike pairs takes from it (the test above): 14400 - 14075.042.
    let (volume, _) = exact_size(&mut s);
    assert!((volume - (14400.0 - 2.0 * (14400.0 - 14075.042))).abs() < 0.04, "{volume}");
}

/// #40893: two modelled threads that cross: the second hole's wall is in pieces where the first
/// one's grooves open into it, and its thread has every turn, whichever is made first.
#[test]
fn two_modelled_threads_that_cross_come_out_alike_in_either_order() {
    let block = [60.0, 30.0, 12.0];
    let m5 = json!({"position": [27.9, 14.78, 12], "direction": [0, 0, -1], "thread": "M5x0.8", "modeled": true, "depth": 5});
    let m6 = json!({"position": [24.562, 15.154, 12], "direction": [0, 0, -1], "thread": "M6x1", "modeled": true, "depth": 6});
    let ((first, _), (second, _)) = (block_cut(block, &[&m5, &m6]), block_cut(block, &[&m6, &m5]));
    assert!((first - second).abs() < 2e-3, "{first} with the M5 first, {second} with the M6 first");
}

/// #40892: recesses from both ends that just reach past each other leave a tapped hole no wall
/// over a short stretch (0.5 mm in the first part, 0.33 mm in the second, by their depths), less
/// than the 1.5 pitches within which the wall going on closes a thread's end. The thread runs on
/// across it, as when it is made first.
#[test]
fn a_modelled_thread_runs_on_across_a_short_gap_in_its_wall() {
    let bore = |at: [f64; 3], down: f64, diameter: f64, wide: f64, deep: f64| json!({"position": at, "direction": [0, 0, down], "diameter": diameter, "type": "counterbore", "cb_diameter": wide, "cb_depth": deep});
    let mut top = bore([31.4907, 25.6973, 15.139], -1.0, 4.525, 18.099, 8.7);
    top["depth"] = json!(9.442);
    let two = [top, bore([18.2435, 21.6217, 0.0], 1.0, 4.782, 19.1275, 6.938)];
    let three = [
        bore([29.5809, 22.8936, 0.0], 1.0, 4.37, 17.4785, 6.794),
        bore([17.1505, 28.9023, 12.409], -1.0, 3.93, 15.719, 5.943),
        bore([29.9685, 33.0173, 0.0], 1.0, 3.609, 14.4355, 1.437),
    ];
    for (height, recesses, thread_depth) in [(15.139, &two[..], None), (12.409, &three[..], Some(10.46))] {
        let mut thread = json!({"position": [25, 25, height], "direction": [0, 0, -1], "thread": "M10x1.5", "modeled": true});
        if let Some(depth) = thread_depth {
            thread["thread_depth"] = json!(depth);
        }
        let block = [50.0, 50.0, height];
        let last: Vec<&Value> = recesses.iter().chain([&thread]).collect();
        let first: Vec<&Value> = [&thread].into_iter().chain(recesses).collect();
        let ((volume, _), (other_order, _)) = (block_cut(block, &last), block_cut(block, &first));
        assert!((volume - other_order).abs() < 2e-3, "{volume} with the recesses first, {other_order} with the thread first");
    }
}

/// The lengths along z of the threads listed on `body`, from the top.
fn thread_spans(s: &Session, body: &str) -> Vec<(f64, f64)> {
    let state = s.model.state();
    let along = |t: &solidcraft_doc::ThreadInfo, at: f64| (t.axis_point + t.axis * at).z;
    let mut spans: Vec<(f64, f64)> =
        state.threads.iter().filter(|t| t.body == body).map(|t| (along(t, t.start), along(t, t.end))).map(|(a, b)| (a.min(b), a.max(b))).collect();
    spans.sort_by(|a, b| b.1.total_cmp(&a.1));
    spans
}

/// #40892: a tapped hole across a slot narrower than 1.5 pitches (1.2 mm for M5x0.8) has one
/// thread from end to end, across a wider one a thread each side. At 1.1 mm 0.72.0 left 1.84 mm³
/// beside the slot uncut; the volumes are its own with the thread made before the slot.
#[test]
fn a_thread_runs_across_a_slot_under_one_and_a_half_pitches_only() {
    for (wide, volume, spans) in [(1.1, 4294.739426800569, vec![(0.0, 12.0)]), (1.3, 4237.955217134504, vec![(7.3, 12.0), (0.0, 6.0)])] {
        for modeled in [true, false] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 12, "body_name": "Part"}));
            let slot = json!({"corner": [-1, -1, 6], "length": 22, "width": 16, "height": wide, "operation": "cut", "targets": ["Part"]});
            run(&mut s, "solid.box", slot);
            run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "direction": [0, 0, -1], "thread": "M5x0.8", "modeled": modeled}));
            if modeled {
                let (made, _) = exact_size(&mut s);
                assert!((made - volume).abs() < 2e-3, "{wide} mm: {made}");
                continue;
            }
            let got = thread_spans(&s, "Part");
            assert_eq!(got.len(), spans.len(), "{wide} mm: {got:?}");
            for (g, w) in got.iter().zip(&spans) {
                assert!((g.0 - w.0).abs() < 1e-6 && (g.1 - w.1).abs() < 1e-6, "{wide} mm: {got:?}");
            }
        }
    }
}

/// #40892: across a gap the thread does not run over, the threads on its two sides lie on one
/// helix, as a tap makes them. Two recesses from opposite ends of the hole, a gap apart, each leave
/// one side of its wall, so a thread out of step there has another volume: the hole made last and
/// the hole made first must come out alike. Out of step, the first part had 1.45 mm³ too much.
#[test]
fn threads_on_both_sides_of_a_gap_are_in_step() {
    let (m5, m6, m8) = (("M5x0.8", 0.8, 1.25), ("M6x1", 1.0, 1.5), ("M8x1.25", 1.25, 2.0));
    for ((thread, pitch, off), gap, how) in [
        (m8, 1.65, json!({})),
        (m8, 2.25, json!({"hand": "left"})),
        (m8, 4.0, json!({"depth": 17})),
        (m5, 1.53, json!({})),
        (m5, 2.25, json!({"thread_depth": 13.3})),
        (m5, 3.3, json!({"hand": "left", "depth": 17})),
        (m6, 1.53, json!({"thread_depth": 13.3})),
        (m6, 1.575, json!({})),
        (m6, 2.6, json!({"hand": "left"})),
    ] {
        let make = |hole_first: bool| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [0, 0, 0], "body_name": "A"}));
            let mut hole = json!({"position": [20.0 + off, 20, 20], "direction": [0, 0, -1], "thread": thread, "modeled": true});
            hole.as_object_mut().unwrap().extend(how.as_object().unwrap().clone());
            if hole_first {
                run(&mut s, "solid.hole", hole.clone());
            }
            let upper = json!({"length": 21, "width": 12, "height": 10, "corner": [-1, 14, 11.227], "operation": "cut", "targets": ["A"]});
            let lower =
                json!({"length": 21, "width": 12, "height": 12.227 + gap * pitch, "corner": [20, 14, -1], "operation": "cut", "targets": ["A"]});
            run(&mut s, "solid.box", upper);
            run(&mut s, "solid.box", lower);
            if !hole_first {
                run(&mut s, "solid.hole", hole);
            }
            exact_size(&mut s).0
        };
        let (last, first) = (make(false), make(true));
        assert!((last - first).abs() < 2e-3, "{thread}, {gap} pitches, {how}: {last} against {first}");
    }
}

/// #40892: a slot whose edge lies halfway down the hole, where the walls of the plate in it and of
/// the slotted body share an edge. Each body still gets its own thread, whichever was made first:
/// the slotted one is the part with the thread made before the slot, and the plate loses as much of
/// its bore as it does alone. With the plate made first the M8 hole was refused, the M5 one left the
/// slotted body uncut, and a cosmetic thread was listed on the plate for both.
#[test]
fn a_plate_whose_edge_is_halfway_down_the_hole_leaves_the_slotted_body_its_thread() {
    for (thread, wide) in [("M8x1.25", 1.7188), ("M5x0.8", 1.1)] {
        for hand in ["right", "left"] {
            let make = |steps: &[&str], modeled: bool| {
                let mut s = Session::default();
                let top = if steps.contains(&"part") { 12.0 } else { 6.0 + wide };
                for step in steps {
                    let (command, params) = match *step {
                        "plate" => (
                            "solid.box",
                            json!({"corner": [-1, 1, 6], "length": 62, "width": 14, "height": wide, "operation": "new", "body_name": "Plate"}),
                        ),
                        "part" => (
                            "solid.box",
                            json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 12, "operation": "new", "body_name": "Part"}),
                        ),
                        "slot" => (
                            "solid.box",
                            json!({"corner": [-1, -1, 6], "length": 62, "width": 16, "height": wide, "operation": "cut", "targets": ["Part"]}),
                        ),
                        _ => (
                            "solid.hole",
                            json!({"position": [10, 10, top], "direction": [0, 0, -1], "thread": thread, "hand": hand, "modeled": modeled}),
                        ),
                    };
                    let made = run(&mut s, command, params);
                    assert!(made["warning"].is_null(), "{thread} {hand}, {steps:?}: {made}");
                }
                s
            };
            let size = |s: &Session, body: &str| solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap().volume;
            let part = size(&make(&["part", "hole", "slot"], true), "Part");
            let plate = size(&make(&["plate", "hole"], true), "Plate");
            for order in [["plate", "part", "slot", "hole"], ["part", "slot", "plate", "hole"]] {
                let s = make(&order, true);
                let got = (size(&s, "Part"), size(&s, "Plate"));
                assert!((got.0 - part).abs() < 2e-3 && (got.1 - plate).abs() < 2e-3, "{thread} {hand}, {order:?}: {got:?} against {part}, {plate}");
                let listed = make(&order, false);
                for (body, want) in [("Part", (0.0, 12.0)), ("Plate", (6.0, 6.0 + wide))] {
                    let got = thread_spans(&listed, body);
                    assert!(
                        got.len() == 1 && (got[0].0 - want.0).abs() < 1e-6 && (got[0].1 - want.1).abs() < 1e-6,
                        "{thread} {hand}, {order:?}, {body}: {got:?}"
                    );
                }
            }
        }
    }
}

/// #40892: another body in that slot has a wall of its own there and gets its own thread, whichever
/// body was made first, and the slotted body's thread is the same as without it. A thread depth
/// stops each of them, though the inner one ends before the one round it.
#[test]
fn a_plate_in_a_slot_the_thread_runs_across_is_threaded_too() {
    let make = |order: &[&str], thread: Value| {
        let mut s = Session::default();
        for body in order {
            if *body == "Plate" {
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": [0, 0, 6], "length": 20, "width": 14, "height": 1.5, "operation": "new", "body_name": "Plate"}),
                );
            } else {
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 14, "operation": "new", "body_name": "Part"}),
                );
                let slot = json!({"corner": [-1, -1, 6], "length": 22, "width": 15, "height": 1.5, "operation": "cut", "targets": ["Part"]});
                run(&mut s, "solid.box", slot);
            }
        }
        let mut hole = json!({"position": [10, 7, 14], "direction": [0, 0, -1], "thread": "M8x1.25"});
        hole.as_object_mut().unwrap().extend(thread.as_object().unwrap().clone());
        let made = run(&mut s, "solid.hole", hole);
        assert!(made["warning"].is_null(), "{order:?}: {made}");
        s
    };
    let size = |s: &Session, body: &str| solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap().volume;
    let alone = size(&make(&["Part"], json!({"modeled": true})), "Part");
    let mut plates = Vec::new();
    for order in [["Part", "Plate"], ["Plate", "Part"]] {
        let modelled = make(&order, json!({"modeled": true}));
        assert!((size(&modelled, "Part") - alone).abs() < 2e-3, "{order:?}: {} against {alone}", size(&modelled, "Part"));
        plates.push(size(&modelled, "Plate"));
        // The plate's own bore at the thread's minor diameter, 6.75 mm at most, leaves this much.
        let bored = 1.5 * (20.0 * 14.0 - PI * 3.375 * 3.375);
        assert!(plates.iter().all(|plate| *plate < bored - 1.0), "{order:?}: {plates:?} against {bored}");
        for (depth, part, plate) in [(None, (0.0, 14.0), (6.0, 7.5)), (Some(10.0), (4.0, 14.0), (6.0, 7.5)), (Some(7.0), (7.0, 14.0), (7.0, 7.5))] {
            let listed = make(&order, depth.map_or(json!({}), |d| json!({"thread_depth": d})));
            for (body, want) in [("Part", part), ("Plate", plate)] {
                let got = thread_spans(&listed, body);
                assert!(
                    got.len() == 1 && (got[0].0 - want.0).abs() < 1e-6 && (got[0].1 - want.1).abs() < 1e-6,
                    "{order:?}, {body}, depth {depth:?}: {got:?}"
                );
            }
        }
    }
    assert!((plates[0] - plates[1]).abs() < 1e-6, "{plates:?}");
}

/// The same with a plate in each of two such slots: each body has its own thread, and the block's
/// runs on across both slots.
#[test]
fn a_plate_in_each_of_two_slots_is_threaded_too() {
    let slots = [("Low", 5.0), ("High", 11.0)];
    let make = |plates: bool, modeled: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 18, "operation": "new", "body_name": "Part"}));
        for (name, z) in slots {
            let slot = json!({"corner": [-1, -1, z], "length": 22, "width": 15, "height": 1.5, "operation": "cut", "targets": ["Part"]});
            run(&mut s, "solid.box", slot);
            if plates {
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": [0, 0, z], "length": 20, "width": 14, "height": 1.5, "operation": "new", "body_name": name}),
                );
            }
        }
        run(&mut s, "solid.hole", json!({"position": [10, 7, 18], "direction": [0, 0, -1], "thread": "M8x1.25", "modeled": modeled}));
        s
    };
    let size = |s: &Session, body: &str| solidcraft_kernel::measure(&s.model.state().body(body).unwrap().body).unwrap().volume;
    let (alone, both, listed) = (make(false, true), make(true, true), make(true, false));
    assert!((size(&alone, "Part") - size(&both, "Part")).abs() < 2e-3, "{} and {}", size(&alone, "Part"), size(&both, "Part"));
    assert!((size(&both, "Low") - size(&both, "High")).abs() < 0.5, "{} and {}", size(&both, "Low"), size(&both, "High"));
    assert!(slots.iter().all(|(name, _)| size(&both, name) < 1.5 * (20.0 * 14.0 - PI * 3.375 * 3.375) - 1.0));
    for (body, lo, hi) in [("Part", 0.0, 18.0), ("Low", 5.0, 6.5), ("High", 11.0, 12.5)] {
        let got = thread_spans(&listed, body);
        assert!(got.len() == 1 && (got[0].0 - lo).abs() < 1e-6 && (got[0].1 - hi).abs() < 1e-6, "{body}: {got:?}");
    }
}

/// Tapped holes saved by 0.72.0 rebuild once when they are opened. Across a slot of 1.1 mm the
/// design opens as it was saved, says that it came out differently, and Undo shows the thread that
/// runs across the slot. So does one of 1.3 mm, where the threads on its two sides were out of
/// step. Rebuilt, both lie on one helix. With no slot, and with a pattern, it comes out as saved
/// and nothing is said.
#[test]
fn tapped_holes_saved_by_0_72_0_open_as_saved() {
    for (file, saved, now) in [
        ("tapped-slot-1.1-0.72.0.sc", 4296.578859842009, Some((1.1, 4294.739426800569))),
        ("tapped-slot-1.3-0.72.0.sc", 4237.955217134503, Some((1.3, 4237.955217134503))),
        ("tapped-plain-0.72.0.sc", 14049.972947284434, None),
        ("tapped-pattern-0.72.0.sc", 13821.157739891774, None),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        // As the window opens it: shown as saved, and rebuilt beside it.
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        let (volume, _) = exact_size(&mut s);
        assert!((volume - saved).abs() < 1e-6, "{file}: {volume}");
        let Some((wide, now)) = now else {
            assert!(said.is_empty() && !s.is_dirty(), "{file}: {said}");
            continue;
        };
        assert!(said.contains("came out differently") && said.contains("Undo"), "{file}: {said}");
        run(&mut s, "edit.undo", json!({}));
        let (volume, _) = exact_size(&mut s);
        assert!((volume - now).abs() < 2e-3, "{file}: {volume}");
        // One helix up both sides of the slot: the groove's middle, rising 0.8 mm a turn from
        // the hole's y side at a pitch below its lower end, is open, and half a pitch on is tooth.
        let state = s.model.state();
        let body = &state.bodies.first().unwrap().body;
        for z in [1.1, 3.0, 5.3, 6.3 + wide, 9.6, 11.2] {
            let turned = (z + 0.8) / 0.8 * std::f64::consts::TAU;
            let at = |angle: f64| Vec3::new(10.0 - 2.35 * angle.det_sin(), 10.0 + 2.35 * angle.det_cos(), z);
            assert!(!body.contains(at(turned)), "{file}: the groove at {z} mm");
            assert!(body.contains(at(turned + PI)), "{file}: the tooth at {z} mm");
        }
    }
}

/// #40892: the thread of a tapped hole goes on the body the hole is drilled in. Two parts built alike
/// in two components have their holes at the same place, each in its own coordinates: the second
/// one's thread, and its pattern copy's, is its own part's, which comes out like the first.
#[test]
fn a_tapped_hole_in_the_second_of_two_like_components_threads_its_own_part() {
    for thread in ["M5x0.8", "M6x1", "M8x1.25"] {
        for modeled in [true, false] {
            let mut s = Session::default();
            for (component, body) in [("One", "A"), ("Two", "B")] {
                run(&mut s, "component.create", json!({"name": component}));
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": [0, 0, 0], "length": 50, "width": 20, "height": 12, "operation": "new", "body_name": body}),
                );
                let name = format!("Tap {body}");
                run(
                    &mut s,
                    "solid.hole",
                    json!({"position": [10, 10, 12], "direction": [0, 0, -1], "thread": thread, "modeled": modeled, "name": name}),
                );
                run(&mut s, "solid.pattern.rectangular", json!({"features": [name], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25}));
            }
            let volume = |body: &str| s.model.state().body(body).unwrap().body.volume_at(0.0).unwrap();
            assert!((volume("A") - volume("B")).abs() < 1e-6, "{thread}, modelled {modeled}: {} and {}", volume("A"), volume("B"));
            let listed = run(&mut s, "model.threads", json!({}));
            let on = |body: &str| listed["threads"].as_array().unwrap().iter().filter(|t| t["body"] == body).count();
            assert_eq!((on("A"), on("B")), (2, 2), "{thread}, modelled {modeled}: {listed}");
        }
    }
}

/// #40892: a tapped hole that names its body threads that one, not another body in the same place
/// that has a plain hole of the drill's size there.
#[test]
fn a_tapped_hole_that_names_its_body_leaves_a_plain_hole_in_the_same_place_plain() {
    for (thread, drill) in [("M4x0.7", 3.3), ("M5x0.8", 4.2), ("M6x1", 5.0), ("M8x1.25", 6.8), ("M10x1.5", 8.5)] {
        let mut s = Session::default();
        for (body, length, hole) in [("A", 20, json!({"diameter": drill})), ("B", 30, json!({"thread": thread}))] {
            run(
                &mut s,
                "solid.box",
                json!({"corner": [0, 0, 0], "length": length, "width": 20, "height": 12, "operation": "new", "body_name": body}),
            );
            let mut asked = json!({"position": [10, 10, 12], "direction": [0, 0, -1], "body": body});
            asked.as_object_mut().unwrap().extend(hole.as_object().unwrap().clone());
            run(&mut s, "solid.hole", asked);
        }
        assert_eq!((thread_spans(&s, "A").len(), thread_spans(&s, "B").len()), (0, 1), "{thread}");
    }
}

/// #40892: a tapped hole through two plates in line, the lower with a bore of the thread's size
/// already, threads both, as in 0.72.0: whether it names the upper one, no body, or the lower one is
/// in another component. A thin named plate in the same place as a thicker one with such a bore leaves
/// that one plain.
#[test]
fn a_tapped_hole_threads_a_bored_plate_in_line_with_it_but_none_in_the_same_place() {
    let plate = |z: f64, height: f64, name: &str| json!({"corner": [0, 0, z], "length": 20, "width": 20, "height": height, "operation": "new", "body_name": name});
    let bore = json!({"position": [10, 10, 12], "direction": [0, 0, -1], "diameter": 6.8});
    let tap = |z: f64, named: bool| {
        let mut hole = json!({"position": [10, 10, z], "direction": [0, 0, -1], "thread": "M8x1.25"});
        if named {
            hole["body"] = json!("Top");
        }
        hole
    };
    for (named, apart) in [(true, false), (false, false), (false, true)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", plate(0.0, 12.0, "Low"));
        run(&mut s, "solid.hole", bore.clone());
        if apart {
            run(&mut s, "component.create", json!({"name": "Two"}));
        }
        run(&mut s, "solid.box", plate(12.0, 10.0, "Top"));
        run(&mut s, "solid.hole", tap(22.0, named));
        assert_eq!((thread_spans(&s, "Low").len(), thread_spans(&s, "Top").len()), (1, 1), "named {named}, apart {apart}");
    }
    let mut s = Session::default();
    run(&mut s, "solid.box", plate(0.0, 12.0, "Low"));
    run(&mut s, "solid.hole", bore);
    run(&mut s, "solid.box", plate(8.0, 4.0, "Top"));
    run(&mut s, "solid.hole", tap(12.0, true));
    assert_eq!((thread_spans(&s, "Low").len(), thread_spans(&s, "Top").len()), (0, 1), "a thin plate in the same place");
}

/// #40892: a block with a slot under one and a half pitches and a plate in the slot, either or both
/// bored to the thread's size before the tapped hole: both are threaded as when neither was, whether
/// the plate lies halfway down the hole or not. The slot in the block's bore is no part of its wall,
/// so it does not stand in the way of the plate's thread, nor the plate's in the way of the block's.
#[test]
fn a_bored_block_and_the_bored_plate_in_its_slot_are_both_threaded() {
    // the block's wall is 12 deep: its middle is the slot's lower lip, its upper one, and clear of it
    for z in [6.0, 5.265, 3.0] {
        for block_first in [true, false] {
            let make = |bored: [bool; 2], modeled: bool| {
                let mut s = Session::default();
                let bore = |top: f64, body: &str| json!({"position": [10, 10, top], "direction": [0, 0, -1], "diameter": 3.242228, "body": body});
                for block in [block_first, !block_first] {
                    if block {
                        run(
                            &mut s,
                            "solid.box",
                            json!({"corner": [0, 0, 0], "length": 30, "width": 20, "height": 12, "operation": "new", "body_name": "Block"}),
                        );
                        if bored[0] {
                            run(&mut s, "solid.hole", bore(12.0, "Block"));
                        }
                        run(
                            &mut s,
                            "solid.box",
                            json!({"corner": [-1, -1, z], "length": 21, "width": 22, "height": 0.735, "operation": "cut", "targets": ["Block"]}),
                        );
                    } else {
                        run(
                            &mut s,
                            "solid.box",
                            json!({"corner": [-1, 1, z], "length": 20, "width": 14, "height": 0.735, "operation": "new", "body_name": "Plate"}),
                        );
                        if bored[1] {
                            run(&mut s, "solid.hole", bore(z + 0.735, "Plate"));
                        }
                    }
                }
                run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "direction": [0, 0, -1], "thread": "M4x0.7", "modeled": modeled}));
                s
            };
            let size = |s: &Session, body: &str| s.model.state().body(body).unwrap().body.volume_at(0.0).unwrap();
            let plain = make([false, false], true);
            for bored in [[true, true], [true, false], [false, true]] {
                let what = format!("slot at {z}, block first {block_first}, bored {bored:?}");
                let listed = make(bored, false);
                for (body, lo, hi) in [("Block", 0.0, 12.0), ("Plate", z, z + 0.735)] {
                    let got = thread_spans(&listed, body);
                    assert!(got.len() == 1 && (got[0].0 - lo).abs() < 1e-6 && (got[0].1 - hi).abs() < 1e-6, "{what}, {body}: {got:?}");
                }
                let modelled = make(bored, true);
                for body in ["Block", "Plate"] {
                    let (got, want) = (size(&modelled, body), size(&plain, body));
                    assert!((got - want).abs() < 2e-3, "{what}, {body}: {got} against {want}");
                }
            }
        }
    }
}

/// #40892: a tapped hole that names no body threads the one it is drilled in. Another body that
/// overlaps it, with a plain bore of the thread's size already where the hole goes, loses nothing to
/// the hole and stays plain, whichever of the two was made first. The modelled volumes are 0.72.0's.
#[test]
fn a_tapped_hole_threads_the_body_it_is_drilled_in_not_a_bored_one_that_overlaps_it() {
    for modeled in [true, false] {
        // the size the hole itself is drilled at, for a modelled and a cosmetic thread
        let drill = if modeled { 6.646835 } else { 6.8 };
        for b_first in [true, false] {
            let mut s = Session::default();
            let a = json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 12, "operation": "new", "body_name": "A"});
            let b = json!({"corner": [0, 0, -3], "length": 30, "width": 20, "height": 10, "operation": "new", "body_name": "B"});
            let bore = json!({"position": [10, 10, 7], "direction": [0, 0, -1], "body": "B", "diameter": drill});
            if !b_first {
                run(&mut s, "solid.box", a.clone());
            }
            run(&mut s, "solid.box", b);
            run(&mut s, "solid.hole", bore);
            if b_first {
                run(&mut s, "solid.box", a);
            }
            run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "direction": [0, 0, -1], "thread": "M8x1.25", "modeled": modeled}));
            let listed = run(&mut s, "model.threads", json!({}));
            let on = |body: &str| listed["threads"].as_array().unwrap().iter().filter(|t| t["body"] == body).count();
            assert_eq!((on("A"), on("B")), (1, 0), "modelled {modeled}, B first {b_first}: {listed}");
            if modeled {
                let volume = |body: &str| s.model.state().body(body).unwrap().body.volume_at(0.0).unwrap();
                let made = (volume("A"), volume("B"));
                assert!((made.0 - 4303.6841).abs() < 1e-3 && (made.1 - 5653.0078).abs() < 1e-3, "B first {b_first}: {made:?}");
            }
        }
    }
}

/// #40892: the same where the other body's bore already has a modelled thread, which 0.72.0 refused:
/// the hole threads its own body and leaves that thread as it is, or, where most of that bore runs on
/// past the drilled body, goes along it once more in the same turns. Either way both come out as when
/// each is tapped alone.
#[test]
fn a_tapped_hole_beside_a_body_threaded_already_leaves_that_thread_as_it_was() {
    let block = |z: f64, length: f64, height: f64, name: &str| json!({"corner": [0, 0, z], "length": length, "width": 20, "height": height, "operation": "new", "body_name": name});
    let tap = |z: f64| json!({"position": [10, 10, z], "direction": [0, 0, -1], "thread": "M8x1.25", "modeled": true});
    let volume = |s: &Session, body: &str| s.model.state().body(body).unwrap().body.volume_at(0.0).unwrap();
    for low in [-3.0, -6.0] {
        let alone = |z: f64, length: f64, height: f64| {
            let mut s = Session::default();
            run(&mut s, "solid.box", block(z, length, height, "One"));
            run(&mut s, "solid.hole", tap(z + height));
            volume(&s, "One")
        };
        let want = (alone(0.0, 20.0, 12.0), alone(low, 30.0, 10.0));
        let mut s = Session::default();
        run(&mut s, "solid.box", block(low, 30.0, 10.0, "B"));
        run(&mut s, "solid.hole", tap(low + 10.0));
        run(&mut s, "solid.box", block(0.0, 20.0, 12.0, "A"));
        run(&mut s, "solid.hole", tap(12.0));
        let made = (volume(&s, "A"), volume(&s, "B"));
        assert!((made.0 - want.0).abs() < 1e-3 && (made.1 - want.1).abs() < 1e-3, "{low}: {made:?} against {want:?}");
    }
}
