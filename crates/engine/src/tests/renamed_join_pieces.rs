//! #40814: a join leaves pieces that touch only along an edge as bodies of their own, `Body1` and
//! `Body1 (1)`. Renaming one of them renames that body alone, whatever later features do to either:
//! every other body keeps its name, shape and place, and every feature still builds. #40993: nor does a
//! block's name change when the join of another one is suppressed, deleted or brought back.

use std::collections::BTreeMap;

use super::*;

type Bodies = BTreeMap<String, (f64, [f64; 3])>;

/// Each body's volume and centroid as the design shows it, by name.
fn shown(s: &Session) -> Bodies {
    let world = s.world_state().unwrap();
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        (b.name.clone(), (m.volume, [m.centroid.x, m.centroid.y, m.centroid.z]))
    };
    world.bodies.iter().map(of).collect()
}

/// The design has the bodies `want` and nothing in its timeline fails, now and built afresh.
fn holds(s: &Session, want: &Bodies, what: &str) {
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    fresh.refresh();
    for (s, when) in [(s, "now"), (&fresh, "built afresh")] {
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{what}, {when}: {failed:?}");
        let found = shown(s);
        let same = found.len() == want.len()
            && found.iter().zip(want).all(|((name, (v, p)), (other, (w, q)))| {
                name == other && (v - w).abs() < 1e-5 * w.max(1.0) && p.iter().zip(q).all(|(p, q)| (p - q).abs() < 1e-5)
            });
        assert!(same, "{what}, {when}: {found:?}, not {want:?}");
    }
}

/// `bodies` with the body `old` called `new`.
fn with_name(mut bodies: Bodies, old: &str, new: &str) -> Bodies {
    let body = bodies.remove(old).unwrap_or_else(|| panic!("no {old} in {bodies:?}"));
    assert!(bodies.insert(new.into(), body).is_none());
    bodies
}

/// Rename `old` to `new`, which changes nothing else; undone and redone too.
fn rename(s: &mut Session, old: &str, new: &str, what: &str) {
    let what = format!("{what}: {old} to {new}");
    let before = shown(s);
    let after = with_name(before.clone(), old, new);
    run(s, "body.rename", json!({"body": old, "name": new}));
    holds(s, &after, &what);
    run(s, "edit.undo", json!({}));
    holds(s, &before, &format!("{what}, undone"));
    run(s, "edit.redo", json!({}));
    holds(s, &after, &format!("{what}, redone"));
}

fn bar(s: &mut Session) {
    run(s, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Body1", "name": "Bar"}));
}

/// A block 8 x 10 x 10 joined to `target`, which it touches along an edge at its corner `at`.
fn block(s: &mut Session, target: &str, name: &str, at: [i32; 3]) {
    let block = json!({"length": 8, "width": 10, "height": 10, "corner": at, "operation": "join", "targets": [target], "name": name});
    run(s, "solid.box", block);
}

/// The bar, 2000 mm³, and the block, 800 mm³ in x 20 to 28 and y 10 to 20: `Body1` and `Body1 (1)`.
fn bar_and_block(s: &mut Session) {
    bar(s);
    block(s, "Body1", "Block", [20, 10, 0]);
}

/// The features that change or copy body `on`, a piece that lies where the block does.
fn later_features(on: &str) -> Vec<(&'static str, &'static str, Value)> {
    let cut = |size: [f64; 3], corner: [f64; 3]| {
        let [length, width, height] = size;
        json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "cut", "targets": [on], "name": "Later"})
    };
    vec![
        ("move", "solid.move", json!({"bodies": [on], "translate": [0, 0, 50], "name": "Later"})),
        ("notch", "solid.box", cut([2., 2., 2.], [26., 18., 8.])),
        ("cut in two", "solid.box", cut([400., 1., 30.], [-5., 12., -10.])),
        ("fillet", "solid.fillet", json!({"edges": [[28, 20, 5]], "radius": 2, "name": "Later"})),
        ("pattern", "solid.pattern.rectangular", json!({"bodies": [on], "dir1": [0, 0, 1], "count1": 3, "spacing1": 20, "name": "Later"})),
        ("mirror", "solid.mirror", json!({"bodies": [on], "plane": "XY", "name": "Later"})),
    ]
}

/// Either body is renamed, twice and back to its old name, and the two names are swapped.
#[test]
fn either_body_a_join_left_apart_is_renamed_after_a_later_feature() {
    for (what, command, params) in later_features("Body1 (1)") {
        let mut s = Session::default();
        bar_and_block(&mut s);
        run(&mut s, command, params);
        let first = shown(&s);
        assert!(first.contains_key("Body1") && first.contains_key("Body1 (1)"), "{what}: {first:?}");
        for (old, new) in [("Body1 (1)", "Stopper"), ("Stopper", "Lug"), ("Lug", "Body1 (1)"), ("Body1", "Rail"), ("Rail", "Bed"), ("Bed", "Body1")] {
            rename(&mut s, old, new, what);
        }
        holds(&s, &first, what);
        for (old, new) in [("Body1", "Third"), ("Body1 (1)", "Body1"), ("Third", "Body1 (1)"), ("Body1", "Stopper")] {
            rename(&mut s, old, new, &format!("{what}, swapped"));
        }
    }
}

/// A name another body has is refused, and nothing changes.
#[test]
fn a_piece_is_not_given_the_name_of_another_body() {
    let mut s = Session::default();
    bar_and_block(&mut s);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "operation": "new", "body_name": "Stopper"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, 50], "name": "Lift"}));
    let (doc, before) = (s.doc.clone(), shown(&s));
    for (old, new) in [("Body1 (1)", "Stopper"), ("Body1 (1)", "Body1"), ("Body1", "Body1 (1)"), ("Stopper", "Body1 (1)")] {
        let refused = s.execute("body.rename", &json!({"body": old, "name": new})).unwrap_err().to_string();
        assert!(refused.contains(&format!("another body is called `{new}`")), "{refused}");
        assert_eq!(s.doc, doc);
    }
    holds(&s, &before, "refused");
}

/// Two joins, each with a piece of its own; and a join that uses up the bar and its block, after a
/// move of the block, and leaves them apart again.
#[test]
fn the_pieces_of_two_joins_are_renamed_one_at_a_time() {
    // The first rename frees a number: the pieces of the other joins keep theirs.
    for old in ["Body1", "Body1 (1)", "Body1 (2)", "Body1 (3)"] {
        for new in ["Stopper", "Body1 (7)"] {
            let mut s = Session::default();
            bar_and_block(&mut s);
            block(&mut s, "Body1", "Block2", [-8, -10, 0]);
            block(&mut s, "Body1", "Block3", [20, -10, 0]);
            run(&mut s, "solid.move", json!({"bodies": ["Body1 (2)", "Body1 (3)"], "translate": [0, 0, 50], "name": "Lift"}));
            rename(&mut s, old, new, "three joins");
            rename(&mut s, new, old, "three joins, back");
        }
    }

    let mut s = Session::default();
    bar_and_block(&mut s);
    block(&mut s, "Body1", "Block2", [-8, -10, 0]);
    let names: Vec<String> = shown(&s).into_keys().collect();
    assert_eq!(names, ["Body1", "Body1 (1)", "Body1 (2)"]);
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (2)"], "translate": [0, 0, 50], "name": "Lift2"}));
    run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, 30], "name": "Lift1"}));
    for (old, new) in [("Body1", "Rail"), ("Body1 (2)", "Lug"), ("Body1 (1)", "Stopper"), ("Lug", "Body1 (1)"), ("Rail", "Body1")] {
        rename(&mut s, old, new, "two joins");
    }

    let mut s = Session::default();
    bar_and_block(&mut s);
    for (name, z) in [("Up", 50), ("Down", -50)] {
        run(&mut s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, z], "name": name}));
    }
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Body1 (1)"], "operation": "join", "name": "Again"}));
    let piece = shown(&s).into_keys().find(|name| name != "Body1").unwrap();
    run(&mut s, "solid.move", json!({"bodies": [piece.as_str()], "translate": [0, 0, 50], "name": "Lift"}));
    for (old, new) in [("Body1", "Rail"), (piece.as_str(), "Stopper"), ("Rail", "Bed"), ("Stopper", "Lug")] {
        rename(&mut s, old, new, "joined again");
    }
}

/// In a component placed elsewhere, and where the block is joined to the body of a linked design.
#[test]
fn a_piece_in_a_component_or_on_a_linked_body_is_renamed_alone() {
    let lift = |s: &mut Session, body: &str| run(s, "solid.move", json!({"bodies": [body], "translate": [0, 0, 50], "name": "Lift"}));
    let mut s = Session::default();
    let occurrence = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    bar_and_block(&mut s);
    lift(&mut s, "Body1 (1)");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0], "capture": true}));
    for (old, new) in [("Body1 (1)", "Stopper"), ("Body1", "Rail"), ("Stopper", "Body1")] {
        rename(&mut s, old, new, "component");
    }

    let dir = std::env::temp_dir().join(format!("solidcraft-rename-linked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for joined_there in [false, true] {
        let path = dir.join(format!("plate-{joined_there}.sc"));
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Plate", "name": "Bar"}));
        if joined_there {
            block(&mut part, "Plate", "Block", [20, 10, 0]);
        }
        run(&mut part, "file.save", json!({"path": path}));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": path, "name": "Part"}));
        if !joined_there {
            block(&mut s, "Plate", "Block", [20, 10, 0]);
        }
        lift(&mut s, "Plate (1)");
        for (old, new) in [("Plate", "Rail"), ("Plate (1)", "Stopper"), ("Rail", "Plate")] {
            rename(&mut s, old, new, &format!("linked, joined there: {joined_there}"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Renamed while the later features are suppressed or the history marker stands before them. With
/// the join itself out, the block is no body, but the features on it still find it afterwards.
#[test]
fn a_rename_while_later_features_are_out_leaves_them_their_body() {
    let all = |s: &mut Session| {
        bar_and_block(s);
        run(s, "solid.move", json!({"bodies": ["Body1 (1)"], "translate": [0, 0, 50], "name": "Lift"}));
        run(s, "material.assign", json!({"bodies": ["Body1 (1)"], "material": "Steel"}));
    };
    for position in [Some(1), Some(2), None] {
        for join_out in [true, false] {
            if position.is_some_and(|at| (at == 1) != join_out) {
                continue;
            }
            let what = format!("marker {position:?}, join out: {join_out}");
            let suppress = |s: &mut Session, suppressed: bool| {
                let features = if join_out { json!(["Block", "Lift"]) } else { json!(["Lift"]) };
                run(s, "timeline.suppress", json!({"features": features, "suppressed": suppressed}));
            };
            for (old, new) in [("Body1", "Rail"), ("Body1 (1)", "Stopper")] {
                if join_out && old == "Body1 (1)" {
                    continue;
                }
                let mut s = Session::default();
                all(&mut s);
                let after = with_name(shown(&s), old, new);
                match position {
                    Some(at) => _ = run(&mut s, "timeline.rollback", json!({"position": at})),
                    None => suppress(&mut s, true),
                }
                rename(&mut s, old, new, &what);
                match position {
                    Some(_) => _ = run(&mut s, "timeline.rollback", json!({"position": "end"})),
                    None => suppress(&mut s, false),
                }
                holds(&s, &after, &format!("{what}: {old} to {new}, back"));
                let block = if old == "Body1" { "Body1 (1)" } else { "Stopper" };
                assert_eq!(s.doc.materials.get(block).map(String::as_str), Some("Steel"), "{what}: {old} to {new}");
            }
        }
    }
}

/// What is set for the other body stays on it: its material, and that it is hidden. So it does where
/// the bar is given its name in the window of its own feature.
#[test]
fn the_other_piece_keeps_its_material_and_stays_hidden() {
    for redefined in [false, true] {
        let mut s = Session::default();
        bar_and_block(&mut s);
        run(&mut s, "material.assign", json!({"bodies": ["Body1 (1)"], "material": "Steel"}));
        s.visibility.hidden_bodies.push("Body1 (1)".into());
        let after = with_name(shown(&s), "Body1", "Rail");
        if redefined {
            let params = json!({"length": 20, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Rail"});
            run(&mut s, "timeline.redefine", json!({"feature": "Bar", "command": "solid.box", "params": params}));
        } else {
            run(&mut s, "body.rename", json!({"body": "Body1", "name": "Rail"}));
        }
        holds(&s, &after, &format!("redefined: {redefined}"));
        assert_eq!(s.doc.materials.get("Body1 (1)").map(String::as_str), Some("Steel"), "redefined: {redefined}");
        assert!(s.visibility.hidden_bodies.iter().any(|b| b == "Body1 (1)"), "redefined: {redefined}");
    }
}

/// SolidCraft 0.72.0 saved `join-piece-renamed-then-moved-0.72.0.sc`: the bar and the block, renamed
/// `Stopper` and then moved up. It opens as it was saved, and both are renamed again.
#[test]
fn a_piece_renamed_and_moved_in_0_72_0_is_renamed_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/join-piece-renamed-then-moved-0.72.0.sc");
    for order in [[("Stopper", "Lug"), ("Body1", "Rail")], [("Body1", "Rail"), ("Stopper", "Body1 (1)")]] {
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        let opened = s.doc.features.clone();
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && s.doc.features == opened, "{said}");
        for (old, new) in order {
            rename(&mut s, old, new, "saved by 0.72.0");
        }
    }
}

/// With nothing on a block or set for it, it keeps its name too when another body is renamed, as the
/// second body of a cut does.
#[test]
fn a_piece_nothing_names_keeps_its_name_through_a_rename_of_another_body() {
    for cut in [false, true] {
        let mut s = Session::default();
        bar(&mut s);
        for (join_at, x, name) in [([20, 10, 0], 12, "Block"), ([-8, -10, 0], 5, "Block2")] {
            if cut {
                let slot =
                    json!({"length": 1, "width": 30, "height": 30, "corner": [x, -10, -10], "operation": "cut", "targets": ["Body1"], "name": name});
                run(&mut s, "solid.box", slot);
            } else {
                block(&mut s, "Body1", name, join_at);
            }
        }
        let names: Vec<String> = shown(&s).into_keys().collect();
        assert_eq!(names, ["Body1", "Body1 (1)", "Body1 (2)"], "cut: {cut}");
        for (old, new) in [("Body1", "Rail"), ("Body1 (1)", "Stopper"), ("Rail", "Bed")] {
            rename(&mut s, old, new, &format!("cut: {cut}"));
        }
        // Also where a rename evaluates nothing, the pieces say which body they were split off.
        let from: Vec<Option<String>> = s.model.state().bodies.iter().map(|b| b.split_from.clone()).collect();
        assert_eq!(from.iter().flatten().collect::<Vec<_>>(), ["Bed", "Bed"], "cut: {cut}");
    }
}

/// Whatever is set for the block alone keeps the block's name when the bar is renamed, and stays on it.
#[test]
fn what_is_set_for_a_piece_stays_on_it_when_the_other_is_renamed() {
    let block = "Body1 (1)";
    let settings = [
        ("assembly.intended_contact.add", json!({"a": "Body1", "b": block, "reason": "glued"})),
        ("body.collision", json!({"body": block, "shape": "box"})),
        ("body.mass", json!({"body": block, "include": false})),
        ("appearance.assign", json!({"bodies": [block], "color": "#ff0000"})),
        ("browser.opacity", json!({"bodies": [block], "percent": 40})),
        ("browser.visibility", json!({"items": [block], "visible": false})),
        ("config.configure", json!({"materials": [block], "appearances": [block]})),
        ("named_selection.save", json!({"name": "Picked", "items": [{"type": "body", "name": block}]})),
    ];
    // The block has no name of its own yet, or one it was given and then given back.
    for own_name in [false, true] {
        for (command, params) in &settings {
            let what = format!("{command}, own name: {own_name}");
            let mut s = Session::default();
            bar_and_block(&mut s);
            if own_name {
                run(&mut s, "body.rename", json!({"body": block, "name": "Stopper"}));
                run(&mut s, "body.rename", json!({"body": "Stopper", "name": block}));
            }
            run(&mut s, command, params.clone());
            rename(&mut s, "Body1", "Rail", &what);
            let kept = format!("{}{}", s.doc.to_json(), serde_json::to_string(&s.visibility).unwrap());
            assert!(!kept.contains("Rail (1)"), "{what}: something names a body that is not there");
            if *command == "assembly.intended_contact.add" {
                let contacts = run(&mut s, "assembly.intended_contact.list", json!({}));
                let sides = &contacts["contacts"][0];
                assert_eq!((&sides["a"]["found"], &sides["b"]["found"]), (&json!(true), &json!(true)), "{what}: {contacts}");
                assert_eq!((&sides["a"]["body"], &sides["b"]["body"]), (&json!("Rail"), &json!(block)), "{what}: {contacts}");
            }
        }
    }
}

/// The bar and three blocks, `Body1 (1)` to `Body1 (3)`.
fn bar_and_three_blocks(s: &mut Session) {
    bar_and_block(s);
    block(s, "Body1", "Block2", [-8, -10, 0]);
    block(s, "Body1", "Block3", [20, -10, 0]);
}

fn suppress(s: &mut Session, features: &[&str], suppressed: bool) {
    run(s, "timeline.suppress", json!({"features": features, "suppressed": suppressed}));
}

fn without(mut bodies: Bodies, body: &str) -> Bodies {
    assert!(bodies.remove(body).is_some(), "no {body} in {bodies:?}");
    bodies
}

/// #40993: a Move lifted the next block when the join of an earlier one was suppressed or deleted.
#[test]
fn a_later_feature_stays_on_its_piece_when_an_earlier_join_goes() {
    for (gone, its_block, lifted) in [("Block", "Body1 (1)", "Body1 (2)"), ("Block", "Body1 (1)", "Body1 (3)"), ("Block2", "Body1 (2)", "Body1 (3)")]
    {
        let what = format!("{gone} out, {lifted} lifted");
        let mut s = Session::default();
        bar_and_three_blocks(&mut s);
        run(&mut s, "solid.move", json!({"bodies": [lifted], "translate": [0, 0, 50], "name": "Lift"}));
        run(&mut s, "material.assign", json!({"bodies": [lifted], "material": "Steel"}));
        let all = shown(&s);
        assert!((all[lifted].1[2] - 55.0).abs() < 1e-6, "{what}: {all:?}");
        let rest = without(all.clone(), its_block);
        suppress(&mut s, &[gone], true);
        holds(&s, &rest, &format!("{what}, suppressed"));
        suppress(&mut s, &[gone], false);
        holds(&s, &all, &format!("{what}, brought back"));
        run(&mut s, "timeline.delete", json!({"feature": gone}));
        holds(&s, &rest, &format!("{what}, deleted"));
        assert_eq!(s.doc.materials.get(lifted).map(String::as_str), Some("Steel"), "{what}");
        run(&mut s, "edit.undo", json!({}));
        holds(&s, &all, &format!("{what}, undone"));
        run(&mut s, "edit.redo", json!({}));
        holds(&s, &rest, &format!("{what}, redone"));
    }
}

/// SolidCraft 0.72.0 saved the bar and three blocks, the second one lifted, without the names of the
/// blocks: once as they are, and once with the first join suppressed, where the names had moved down by
/// one. Opening stores the names and changes nothing else.
#[test]
fn designs_saved_by_0_72_0_without_the_names_of_the_pieces_store_them() {
    let fixture = |name: &str| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let block = |x: f64, y: f64, z: f64| (800.0, [x, y, z]);
    let all: Bodies = [
        ("Body1", (2000.0, [10.0, 5.0, 5.0])),
        ("Body1 (1)", block(24.0, 15.0, 5.0)),
        ("Body1 (2)", block(-4.0, -5.0, 55.0)),
        ("Body1 (3)", block(24.0, -5.0, 5.0)),
    ]
    .into_iter()
    .map(|(name, body)| (name.to_string(), body))
    .collect();
    let rest = without(all.clone(), "Body1 (1)");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved-again.sc");

    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": fixture("three-joins-then-moved-0.72.0.sc")}));
    s.settle_recheck(true);
    holds(&s, &all, "opened");
    assert!(!s.document_differs(), "opening is no change");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = Session::default();
    run(&mut again, "doc.open", json!({"path": path}));
    again.settle_recheck(true);
    for (s, what) in [(&mut s, "opened"), (&mut again, "saved again")] {
        let stored: Vec<&[String]> = s.doc.features.iter().map(|f| f.split_names.as_slice()).filter(|names| !names.is_empty()).collect();
        assert_eq!(stored, [["Body1 (1)"], ["Body1 (2)"], ["Body1 (3)"]], "{what}");
        run(s, "timeline.delete", json!({"feature": "Block"}));
        holds(s, &rest, &format!("{what}, first join deleted"));
    }

    // With the first join out, the lift is on the third block. It is on the second again when that join
    // is back, and stays there from then on.
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": fixture("three-joins-first-suppressed-0.72.0.sc")}));
    s.settle_recheck(true);
    let names: Vec<String> = shown(&s).into_keys().collect();
    assert_eq!(names, ["Body1", "Body1 (1)", "Body1 (2)"], "as 0.72.0 showed them");
    suppress(&mut s, &["Block"], false);
    holds(&s, &all, "first join back");
    suppress(&mut s, &["Block"], true);
    holds(&s, &rest, "first join out again");
}

/// A name given to a block stays stored for it while another body has that name, and the block takes it
/// again when it is free.
#[test]
fn a_name_given_to_a_piece_is_never_replaced() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "body_name": "Other", "name": "Small"}));
    bar_and_block(&mut s);
    run(&mut s, "body.rename", json!({"body": "Body1 (1)", "name": "Lug"}));
    let named = without(shown(&s), "Other");
    suppress(&mut s, &["Block"], true);
    run(&mut s, "body.rename", json!({"body": "Other", "name": "Lug"}));
    suppress(&mut s, &["Block"], false);
    let names: Vec<String> = shown(&s).into_keys().collect();
    assert_eq!(names, ["Body1", "Body1 (1)", "Lug"]);
    assert_eq!(s.doc.features[2].split_names, ["Lug"]);
    run(&mut s, "timeline.delete", json!({"feature": "Small"}));
    holds(&s, &named, "the other body deleted");
}

/// A sketch on the top of a post joined to a slab, and a pin on it. When the post gets thinner it touches
/// the slab along a line alone and is a body of its own, `Body1 (1)`. The sketch, made on `Body1`,
/// is on it there, whichever of the two is renamed.
#[test]
fn a_sketch_on_a_piece_stays_on_it_when_either_body_is_renamed() {
    let mut s = Session::default();
    for (command, params) in [
        ("parameters.add", json!({"name": "d", "expression": "60 mm"})),
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [-50, -50], "p1": [50, 50]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10})),
        ("construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"})),
        ("sketch.create", json!({"plane": "Mid"})),
        ("sketch.circle.center", json!({"center": [70, 0], "radius": "d/2"})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 30, "direction": "symmetric", "operation": "join"})),
        ("sketch.create", json!({"plane": {"face": [70, 0, 20]}, "name": "Top"})),
        ("sketch.circle.center", json!({"center": [0, 0], "radius": 2})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Top", "distance": 5, "operation": "new", "body_name": "Pin"})),
        ("parameters.change", json!({"name": "d", "expression": "40 mm"})),
    ] {
        run(&mut s, command, params);
    }
    let names: Vec<String> = shown(&s).into_keys().collect();
    assert_eq!(names, ["Body1", "Body1 (1)", "Pin"]);
    for (old, new) in [("Body1", "Board"), ("Board", "Slab"), ("Body1 (1)", "Post"), ("Slab", "Body1"), ("Post", "Body1 (1)")] {
        rename(&mut s, old, new, "sketch on the post");
    }
}
