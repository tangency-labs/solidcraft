//! #41807: a Pattern with Join of several bodies. A piece that holds one of the picked bodies is still that body: it
//! keeps the name and the material, and later steps find it. In a design saved before, every piece keeps the name it had.

use super::*;

/// Each body: its name, its material, its volume and the lowest corner of its box, in mm.
fn bodies(s: &Session) -> Vec<(String, String, f64, [f64; 3])> {
    let round = |v: f64| (v * 1e3).round() / 1e3 + 0.0;
    let state = s.model.state();
    let of = |b: &solidcraft_doc::ModelBody| {
        let m = b.measure().unwrap();
        (b.name.clone(), s.doc.body_material(&b.name), round(m.volume), [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z].map(round))
    };
    let mut all: Vec<_> = state.bodies.iter().map(of).collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    all
}

/// The bodies are `want` and nothing fails, now, after Compute All, and in the design built afresh.
fn holds(s: &mut Session, want: &[(&str, &str, f64, [f64; 3])], what: &str) {
    let mut want: Vec<_> = want.iter().map(|(name, material, volume, at)| ((*name).to_string(), (*material).to_string(), *volume, *at)).collect();
    want.sort_by(|a, b| a.0.cmp(&b.0));
    let check = |s: &Session, when: &str| {
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{what}, {when}: {failed:?}");
        assert_eq!(bodies(s), want, "{what}, {when}");
    };
    check(s, "now");
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    fresh.refresh();
    check(&fresh, "built afresh");
    run(s, "timeline.compute_all", json!({}));
    check(s, "computed");
}

/// A block 20 x 20 x 10 mm at `corner`.
fn block(s: &mut Session, name: &str, corner: [i32; 3]) {
    let feature = format!("{name} box");
    let params = json!({"length": 20, "width": 20, "height": 10, "corner": corner, "body_name": name, "operation": "new", "name": feature});
    run(s, "solid.box", params);
}

fn material(s: &mut Session, body: &str, material: &str) {
    run(s, "material.assign", json!({"bodies": [body], "material": material}));
}

/// `Rail` in the default material, and `Bar` of steel 20 mm beside it.
fn rail_and_bar() -> Session {
    let mut s = Session::default();
    block(&mut s, "Rail", [0, 0, 0]);
    block(&mut s, "Bar", [40, 0, 0]);
    material(&mut s, "Bar", "Steel");
    s
}

fn row(s: &mut Session, picked: &[&str], along: [i32; 3], count: i32, spacing: i32) {
    let params = json!({"bodies": picked, "dir1": along, "count1": count, "spacing1": spacing, "join": true, "name": "Row"});
    run(s, "solid.pattern.rectangular", params);
}

fn spacing(s: &mut Session, spacing: i32) {
    run(s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.spacing1": spacing}}));
}

const ALONG_X: [i32; 3] = [1, 0, 0];
const ALONG_Y: [i32; 3] = [0, 1, 0];
const PLAIN: &str = "Default";

/// The design of the issue: each block grows into its own copy. A Move finds `Bar`, and Undo and Redo keep it.
#[test]
fn each_picked_body_that_grows_keeps_its_name_and_material() {
    let mut s = rail_and_bar();
    row(&mut s, &["Rail", "Bar"], ALONG_Y, 2, 20);
    let grown = [("Rail", PLAIN, 8000.0, [0.0, 0.0, 0.0]), ("Bar", "Steel", 8000.0, [40.0, 0.0, 0.0])];
    holds(&mut s, &grown, "grown");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, &[("Rail", PLAIN, 4000.0, [0.0, 0.0, 0.0]), ("Bar", "Steel", 4000.0, [40.0, 0.0, 0.0])], "undone");
    run(&mut s, "edit.redo", json!({}));
    holds(&mut s, &grown, "redone");
    run(&mut s, "solid.move", json!({"bodies": ["Bar"], "translate": [0, 0, 50], "name": "Lift"}));
    holds(&mut s, &[grown[0], ("Bar", "Steel", 8000.0, [40.0, 0.0, 50.0])], "Bar lifted");
}

/// Turned by 90 degrees nothing touches: both picked bodies stay, and the copies are named and made of material as before.
#[test]
fn a_circular_pattern_keeps_the_picked_bodies_too() {
    let mut s = rail_and_bar();
    let params = json!({"bodies": ["Rail", "Bar"], "axis": {"origin": [-10, -10, 0], "dir": [0, 0, 1]}, "count": 2, "angle": "90 deg", "join": true, "name": "Row"});
    run(&mut s, "solid.pattern.circular", params);
    let found = bodies(&s);
    let named = |name: &str| found.iter().find(|b| b.0 == name).map(|b| (b.1.as_str(), b.2, b.3));
    assert_eq!(found.len(), 4, "{found:?}");
    assert_eq!(named("Rail"), Some((PLAIN, 4000.0, [0.0, 0.0, 0.0])), "{found:?}");
    assert_eq!(named("Bar"), Some(("Steel", 4000.0, [40.0, 0.0, 0.0])), "{found:?}");
    assert!(["Rail (2)", "Rail (3)"].iter().all(|name| named(name).is_some_and(|(material, ..)| material == PLAIN)), "{found:?}");
}

/// Apart, then touching, then apart again; and with the first body out of the model for a while.
#[test]
fn the_picked_bodies_keep_their_names_through_edits_of_the_pattern() {
    let mut s = rail_and_bar();
    row(&mut s, &["Rail", "Bar"], ALONG_Y, 2, 30);
    let [rail, bar] = [("Rail", PLAIN, 4000.0, [0.0, 0.0, 0.0]), ("Bar", "Steel", 4000.0, [40.0, 0.0, 0.0])];
    let apart = [rail, bar, ("Rail (2)", PLAIN, 4000.0, [0.0, 30.0, 0.0]), ("Rail (3)", PLAIN, 4000.0, [40.0, 30.0, 0.0])];
    holds(&mut s, &apart, "apart");
    spacing(&mut s, 20);
    holds(&mut s, &[("Rail", PLAIN, 8000.0, [0.0, 0.0, 0.0]), ("Bar", "Steel", 8000.0, [40.0, 0.0, 0.0])], "touching");
    spacing(&mut s, 30);
    holds(&mut s, &apart, "apart again");
    run(&mut s, "timeline.suppress", json!({"feature": "Rail box", "suppressed": true}));
    let found = bodies(&s);
    assert!(found.len() == 2 && found.iter().any(|b| b.0 == "Bar" && b.1 == "Steel"), "Rail out: {found:?}");
    run(&mut s, "timeline.suppress", json!({"feature": "Rail box", "suppressed": false}));
    holds(&mut s, &apart, "Rail back");
}

/// Three bodies: the first two grow into one, which is the first; the third stays the third. Copies that bridge the
/// gap between two bodies make them one as well. The first is the one made first, in whatever order they are picked.
#[test]
fn picked_bodies_that_grow_together_are_the_first_of_them() {
    let mut s = rail_and_bar();
    block(&mut s, "Cap", [80, 0, 0]);
    material(&mut s, "Cap", "Copper");
    run(
        &mut s,
        "solid.box",
        json!({"length": 20, "width": 20, "height": 10, "corner": [20, 0, 0], "operation": "join", "targets": ["Rail"], "name": "Bridge"}),
    );
    row(&mut s, &["Rail", "Bar", "Cap"], ALONG_Y, 2, 20);
    holds(&mut s, &[("Rail", PLAIN, 24000.0, [0.0, 0.0, 0.0]), ("Cap", "Copper", 8000.0, [80.0, 0.0, 0.0])], "the first two meet");

    let mut s = rail_and_bar();
    block(&mut s, "Cap", [120, 0, 0]);
    material(&mut s, "Cap", "Copper");
    row(&mut s, &["Bar", "Rail", "Cap"], ALONG_X, 2, 20);
    // The copy of `Rail` reaches `Bar`: they are `Rail`, which was made first, though `Bar` was picked first.
    holds(&mut s, &[("Rail", PLAIN, 16000.0, [0.0, 0.0, 0.0]), ("Cap", "Copper", 8000.0, [120.0, 0.0, 0.0])], "bridged");
}

/// A name given before the pattern, and names given to a kept body and to a copy after it.
#[test]
fn renamed_bodies_keep_their_new_names() {
    let mut s = rail_and_bar();
    run(&mut s, "body.rename", json!({"body": "Bar", "name": "Rod"}));
    row(&mut s, &["Rail", "Rod"], ALONG_Y, 2, 30);
    let mut want = [
        ("Rail", PLAIN, 4000.0, [0.0, 0.0, 0.0]),
        ("Rod", "Steel", 4000.0, [40.0, 0.0, 0.0]),
        ("Rail (2)", PLAIN, 4000.0, [0.0, 30.0, 0.0]),
        ("Rail (3)", PLAIN, 4000.0, [40.0, 30.0, 0.0]),
    ];
    holds(&mut s, &want, "renamed before");
    for (at, name) in [(1, "Pole"), (3, "Mine"), (0, "Track")] {
        run(&mut s, "body.rename", json!({"body": want[at].0, "name": name}));
        want[at].0 = name;
        holds(&mut s, &want, &format!("{name} named after"));
    }
}

/// A copy somebody renamed, gave a material and moved stays that copy while either picked body is out of the model, and
/// is back with its name, material and place when its body is. The other copies keep their names too. With one and
/// two copies of each body, and a copy of either renamed.
#[test]
fn copies_get_their_names_back_when_their_body_does() {
    for (count, own, x) in [(2, "Bar box", 40.0), (3, "Bar box", 40.0), (2, "Rail box", 0.0), (3, "Rail box", 0.0)] {
        let mut s = rail_and_bar();
        row(&mut s, &["Rail", "Bar"], ALONG_Y, count, 30);
        let place = [x, 30.0 * f64::from(count - 1), 0.0];
        let copy = bodies(&s).into_iter().find(|b| b.3 == place).unwrap().0;
        run(&mut s, "body.rename", json!({"body": copy, "name": "Mine"}));
        material(&mut s, "Mine", "Copper");
        run(&mut s, "solid.move", json!({"bodies": ["Mine"], "translate": [0, 0, 50], "name": "Lift"}));
        let mine = ("Mine".to_string(), "Copper".to_string(), 4000.0, [place[0], place[1], 50.0]);
        let named = bodies(&s);
        assert!(named.len() == 2 * count as usize && named.contains(&mine), "{count}, {own}: {named:?}");
        let want: Vec<_> = named.iter().map(|b| (b.0.as_str(), b.1.as_str(), b.2, b.3)).collect();
        for gone in ["Rail box", "Bar box", "Rail box"] {
            let what = format!("{count} in a row, a copy of {own} is Mine, {gone}");
            run(&mut s, "timeline.suppress", json!({"feature": gone, "suppressed": true}));
            let left = bodies(&s);
            assert!(left.len() == count as usize && left.iter().all(|b| named.contains(b)), "{what} out: {left:?}");
            assert_eq!(left.contains(&mine), gone != own, "{what} out: {left:?}");
            run(&mut s, "timeline.suppress", json!({"feature": gone, "suppressed": false}));
            holds(&mut s, &want, &format!("{what} back"));
        }
    }
}

/// While the copies touch their originals their names wait, and are theirs again once they are apart.
#[test]
fn copies_that_touched_their_bodies_get_their_names_back() {
    let mut s = rail_and_bar();
    row(&mut s, &["Rail", "Bar"], ALONG_Y, 3, 30);
    let copy = bodies(&s).into_iter().find(|b| b.3 == [40.0, 30.0, 0.0]).unwrap().0;
    run(&mut s, "body.rename", json!({"body": copy, "name": "Mine"}));
    let named = bodies(&s);
    let want: Vec<_> = named.iter().map(|b| (b.0.as_str(), b.1.as_str(), b.2, b.3)).collect();
    spacing(&mut s, 20);
    holds(&mut s, &[("Rail", PLAIN, 12000.0, [0.0, 0.0, 0.0]), ("Bar", "Steel", 12000.0, [40.0, 0.0, 0.0])], "touching");
    spacing(&mut s, 30);
    holds(&mut s, &want, "apart again");
}

/// A design saved by 0.74.0, whose Move and material name the piece with `Bar` `Rail (2)`: it opens so, keeps so
/// through edits of the pattern and in a copy of the steps, and only a pattern made now has the new names.
#[test]
fn a_design_saved_by_0_74_0_keeps_the_names_of_its_pieces() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/joined-pattern-of-two-bodies-0.74.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = [("Rail", PLAIN, 8000.0, [0.0, 0.0, 0.0]), ("Rail (2)", "Copper", 8000.0, [40.0, 0.0, 50.0])];
    holds(&mut s, &saved, "opened");
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": 3}}));
    holds(&mut s, &[("Rail", PLAIN, 12000.0, saved[0].3), ("Rail (2)", "Copper", 12000.0, saved[1].3)], "three each");
    run(&mut s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": 2}}));
    holds(&mut s, &saved, "two each");
    let marked = |s: &Session, name: &str| {
        let row = s.doc.features.iter().find(|f| f.name == name).unwrap();
        serde_json::to_value(row).unwrap()["join_named_after_first"] == json!(true)
    };
    assert!(marked(&s, "Row"));

    run(&mut s, "timeline.copy", json!({"features": ["Rail box", "Bar box", "Row", "Lift"]}));
    run(&mut s, "timeline.paste", json!({"translate": [200, 0, 0]}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    let lifted: Vec<_> = bodies(&s).into_iter().filter(|b| b.3[2] > 0.0).map(|b| b.3).collect();
    assert_eq!(lifted.len(), 2, "the copy of the Move finds the copied piece: {:?}", bodies(&s));

    block(&mut s, "Foot", [0, 100, 0]);
    block(&mut s, "Head", [40, 100, 0]);
    material(&mut s, "Head", "Steel");
    let params = json!({"bodies": ["Foot", "Head"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20, "join": true, "name": "Later"});
    run(&mut s, "solid.pattern.rectangular", params);
    assert!(!marked(&s, "Later"));
    let head = bodies(&s).into_iter().find(|b| b.0 == "Head").map(|b| (b.1, b.2, b.3));
    assert_eq!(head, Some(("Steel".to_string(), 8000.0, [40.0, 100.0, 0.0])));
}
