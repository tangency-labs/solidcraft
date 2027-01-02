use serde_json::Value;
use solidcraft_derive::json;

use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Plate 100 x 60 x 8 (top at z 0) and Stem 100 x 8 x 40 on it (y -4 to 4), parts of their own,
/// both moved `y` along y, welded by an a4 fillet along the stem's front foot (y = -4): W1.
fn welded(y: i32) -> Session {
    let mut s = Session::default();
    for (name, corner, [length, width, height]) in [("Plate", [-50, y - 30, -8], [100, 60, 8]), ("Stem", [-50, y - 4, 0], [100, 8, 40])] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let world = s.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let index = world.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let y = f64::from(y);
    let line = [face("Plate", [0.0, y - 20.0, 0.0]), face("Stem", [0.0, y - 4.0, 20.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
    s
}

fn path(s: &Session, name: &str) -> Vec<u64> {
    vec![s.doc.occurrences.iter().find(|o| o.name.starts_with(name)).unwrap().id]
}

/// The middle of weld `n`'s one bead.
fn middle(s: &Session, n: usize) -> cad_values::Vec3 {
    let beads = s.built_weld_beads(s.doc.welds[n].id).unwrap();
    solidcraft_kernel::measure_mass(&beads[0].body).unwrap().centroid
}

/// Plate and stem pasted 200 along y one after the other: neither paste alone holds both parts, so
/// neither takes W1; the two together do, once.
#[test]
fn a_weld_between_two_copied_parts_goes_along_once() {
    let mut s = welded(0);
    let mut copies = Vec::new();
    for name in ["Plate", "Stem"] {
        let from = path(&s, name);
        let made = run(&mut s, "occurrence.copy", json!({"occurrence": from[0], "translate": [0, 200, 0]}));
        assert!(made.get("welds").is_none(), "{made}");
        copies.push(json!({"from": from, "to": [made["occurrence"].as_u64().unwrap()]}));
    }
    assert_eq!(s.doc.welds.len(), 1);
    let made = run(&mut s, "weld.along", json!({"copies": copies}));
    assert_eq!(made["welds"], json!(["W2"]), "{made}");
    assert!(middle(&s, 1).dist(middle(&s, 0) + cad_values::Vec3::new(0.0, 200.0, 0.0)) < 0.01);
    let again = run(&mut s, "weld.along", json!({"copies": copies}));
    assert_eq!(again["welds"], json!([]), "already there: {again}");
}

/// Whether some weld's bead lies `y` along from W1's.
fn weld_at(s: &Session, y: f64) -> bool {
    // (the beads built where an undo or a change of the pattern left them to be)
    s.with_weld_beads(s.world_state().unwrap());
    let to = middle(s, 0) + cad_values::Vec3::new(0.0, y, 0.0);
    (0..s.doc.welds.len()).any(|n| middle(s, n).dist(to) < 0.01)
}

/// Plate and stem patterned 200 apart along y, n = 3: W1 comes along to y = 200 and 400. The one
/// at 200 deleted, n = 4 adds the one at 600 and does not bring that back; n = 2 takes the ones at
/// 400 and 600 away with their parts, and leaves W1.
#[test]
fn a_pattern_of_components_takes_the_weld_along() {
    let mut s = welded(0);
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    let made = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    assert_eq!(made["occurrences"].as_array().map(Vec::len), Some(4), "{made}");
    assert_eq!(s.doc.welds.len(), 3, "{made}");
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.welds.len(), 1, "one undo step");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.welds.len(), 3);

    let second = s.doc.welds[1].id;
    run(&mut s, "weld.delete", json!({"id": second}));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    assert_eq!(s.doc.welds.len(), 3);
    assert!(!weld_at(&s, 200.0) && weld_at(&s, 400.0) && weld_at(&s, 600.0));

    run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert_eq!(s.doc.welds.len(), 1);
}

/// #46573: a row with fewer copies takes the weld on the copies it leaves out away, as a lower count does, though
/// the copies stay in the design; the row with all of them has it at 400 again.
#[test]
fn a_row_with_fewer_copies_takes_their_weld_away_and_brings_it_back() {
    let mut s = welded(0);
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    run(&mut s, "config.configure", json!({"params": ["n"]}));
    run(&mut s, "config.row", json!({"name": "Two", "values": {"param:n": "2"}}));
    run(&mut s, "config.activate", json!({"row": "Two"}));
    assert_eq!(s.doc.welds.len(), 2);
    assert!(weld_at(&s, 200.0) && !weld_at(&s, 400.0));
    run(&mut s, "config.activate", json!({"row": "Default"}));
    assert_eq!(s.doc.welds.len(), 3);
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
}

/// Both parts in one component, pasted as new 200 along y: the copy has bodies of its own names,
/// and its weld lies on those.
#[test]
fn paste_new_takes_the_welds_inside_along() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 8, "corner": [-50, -30, -8], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 8, "height": 40, "corner": [-50, -4, 0], "operation": "new", "body_name": "Stem"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let world = s.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let index = world.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let line = [face("Plate", [0.0, -20.0, 0.0]), face("Stem", [0.0, -4.0, 20.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
    let frame = s.doc.components.iter().find(|c| c.name == "Frame").unwrap().id;
    let made = run(&mut s, "component.paste_new", json!({"component": frame, "translate": [0, 200, 0]}));
    assert_eq!(made["welds"], json!(["W2"]), "{made}");
    assert!(weld_at(&s, 200.0));
    let on = |n: usize| s.doc.welds[n].settings.picks["line"].iter().filter_map(|p| p.body.clone()).collect::<Vec<_>>();
    assert!(on(1).iter().all(|name| !on(0).contains(name)), "{:?}", on(1));
}

/// Plate and stem as bodies of the root, `y` along y, with the same a4 fillet: W1.
fn bodies_welded(y: i32) -> Session {
    let mut s = Session::default();
    for (name, corner, [length, width, height]) in [("Plate", [-50, y - 30, -8], [100, 60, 8]), ("Stem", [-50, y - 4, 0], [100, 8, 40])] {
        run(
            &mut s,
            "solid.box",
            json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name}),
        );
    }
    let world = s.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let index = world.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let y = f64::from(y);
    let line = [face("Plate", [0.0, y - 20.0, 0.0]), face("Stem", [0.0, y - 4.0, 20.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
    s
}

/// Both bodies patterned 200 apart along y, n = 3: W1 comes along to y = 200 and 400, in one undo
/// step; n = 2 takes the one at 400 away with its parts, and n = 3 brings it back.
#[test]
fn a_pattern_of_bodies_takes_the_weld_along() {
    let mut s = bodies_welded(0);
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    let made = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 3, "{made}");
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.welds.len(), 1, "one undo step");
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert_eq!(s.doc.welds.len(), 2);
    assert!(weld_at(&s, 200.0));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(s.doc.welds.len(), 3);
    assert!(weld_at(&s, 400.0));
}

/// A run of steps that is evaluated once, at its last step, leaves the same welds as one step after
/// the other: the pattern deleted, or made smaller, before a parameter that has nothing to do with it.
#[test]
fn a_run_evaluated_once_takes_the_welds_of_lost_copies_away() {
    let built = || {
        let mut s = bodies_welded(0);
        run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "8 mm"}));
        let made = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
        assert_eq!(s.doc.welds.len(), 3, "{made}");
        (s, made["feature"].clone())
    };
    let (_, pattern) = built();
    let last = ("parameters.change", json!({"name": "w", "expression": "9 mm"}));
    for (first, left) in [(("timeline.delete", json!({"feature": pattern})), 1), (("parameters.change", json!({"name": "n", "expression": "2"})), 2)]
    {
        let ((mut once, _), (mut each, _)) = (built(), built());
        once.set_defer_edit_refreshes(true);
        run(&mut once, first.0, first.1.clone());
        once.set_defer_edit_refreshes(false);
        run(&mut once, last.0, last.1.clone());
        run(&mut each, first.0, first.1.clone());
        run(&mut each, last.0, last.1.clone());
        assert_eq!((once.doc.welds.len(), each.doc.welds.len()), (left, left), "{first:?}");
        assert!(*once.doc == *each.doc, "{first:?}");
        assert_eq!(weld_at(&once, 200.0), left == 2);
    }
}

/// The features that made both bodies patterned, not the bodies: as [`a_pattern_of_bodies_takes_the_weld_along`]. W1 at
/// y = 200 deleted is not made again by n = 4; n = 2 takes the ones at 400 and 600 away with their parts.
#[test]
fn a_pattern_of_features_takes_the_weld_along_w969b() {
    let mut s = bodies_welded(0);
    let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    assert_eq!(features.len(), 2, "{features:?}");
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    let made = run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 3, "{made}");
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
    let to = middle(&s, 0) + cad_values::Vec3::new(0.0, 200.0, 0.0);
    let second = (1..3).find(|n| middle(&s, *n).dist(to) < 0.01).unwrap();
    let id = s.doc.welds[second].id;
    run(&mut s, "weld.delete", json!({"id": id}));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "4"}));
    assert_eq!(s.doc.welds.len(), 3);
    assert!(!weld_at(&s, 200.0) && weld_at(&s, 600.0));
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "2"}));
    assert_eq!(s.doc.welds.len(), 1);
}

/// Both parts at y = 100 and a copy half a turn about the vertical z on: W1's beads turned are lent to it with no build, and
/// lie there. A weld with a From/To is built: its start may be the other end there. Four round z all have their weld.
#[test]
fn a_copy_turned_about_the_vertical_needs_no_build_w969k() {
    let mut s = bodies_welded(100);
    let made = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Plate", "Stem"], "axis": "Z", "count": 2}));
    assert_eq!(s.doc.welds.len(), 2, "{made}");
    s.with_weld_beads(s.world_state().unwrap());
    let (was, now) = (middle(&s, 0), middle(&s, 1));
    assert!(now.dist(cad_values::Vec3::new(-was.x, -was.y, was.z)) < 0.01, "{was:?} {now:?}");
    // the copies by their volumes, the plate's 100 x 60 x 8
    let world = s.world_state().unwrap();
    let copies = world.bodies.iter().filter(|b| b.name != "Plate" && b.name != "Stem");
    let (plates, stems): (Vec<_>, Vec<_>) = copies.partition(|b| (b.body.volume_at(1e-9).unwrap() - 48_000.0).abs() < 1.0);
    let twins = std::collections::BTreeMap::from([("Plate", plates[0].name.as_str()), ("Stem", stems[0].name.as_str())]);
    s.doc_mut().welds.truncate(1);
    let by = [[-1.0, 0.0, 0.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let weld = s.doc.welds[0].clone();
    assert!(super::upright(&by) && super::the_same_from_either_end(&weld.settings));
    assert!(s.lend_weld_beads(weld.id, &weld.settings, &by, &twins, &world));
    let part = solidcraft_doc::weld::WeldSettings { extent: Some([0.0, 20.0]), ..weld.settings };
    assert!(!super::the_same_from_either_end(&part));
    // on its side, and mirrored in x = 0
    assert!(!super::upright(&[[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]));
    assert!(!super::upright(&[[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]));
}

/// Only the stem copied, as a body, as the feature that made it and as a component: no weld goes along, as the plate it is
/// welded to stays alone, and that is said. It was silent.
#[test]
fn a_weld_with_one_of_its_parts_patterned_is_told_w969k() {
    let told = "W1 was not copied along: its part Plate was not copied with Stem";
    let bodies = || bodies_welded(0);
    let along = |what: &str, of: Value| json!({what: of, "dir1": [1, 0, 0], "count1": 3, "spacing1": 200});
    let feature = bodies().doc.features[1].name.clone();
    for (mut s, p) in [
        (bodies(), along("bodies", json!(["Stem"]))),
        (bodies(), along("features", json!([feature]))),
        (welded(0), along("components", json!(["Stem"]))),
    ] {
        let made = run(&mut s, "solid.pattern.rectangular", p.clone());
        assert_eq!(s.doc.welds.len(), 1, "{p}: {made}");
        assert_eq!(made.to_string().matches(told).count(), 1, "{p}: said once: {made}");
    }
}

/// A pattern of features that had failed, and so had no bodies, made again by a change of something else (here: the design
/// before it, with no names for its copies): its copies take the weld along, once. It was silent.
#[test]
fn a_repaired_pattern_of_features_takes_the_weld_along_w969k() {
    let mut s = bodies_welded(0);
    let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 3);
    s.doc_mut().welds.truncate(1);
    let mut before = (*s.doc).clone();
    before.features[2].body_names.clear();
    let copies = std::collections::HashMap::new();
    // (opened so: nobody saw it make copies)
    s.copies_made.clear();
    assert_eq!(super::follow_bodies(&mut s, &before, &copies).welds.len(), 2);
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
    assert_eq!(super::follow_bodies(&mut s, &before, &copies).welds.len(), 0, "they are there");
}

/// Three of each part, by their features, and the weld at y = 200 deleted. The pattern has names for more bodies than before,
/// as with one more profile in a sketch it reads: the weld came back. And it fails with two of each, is set to three while it
/// fails, and works again: only the weld at 400, new since it last worked, is made.
#[test]
fn a_weld_deleted_by_hand_stays_deleted_when_its_pattern_changes_w969l() {
    let copies = std::collections::HashMap::new();
    let mut s = bodies_welded(0);
    let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    let (two, id) = (s.doc.clone(), s.doc.features[2].id);
    run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(s.doc.welds.len(), 3);
    s.doc_mut().welds.truncate(1);

    let mut before = (*s.doc).clone();
    before.features[2].body_names.truncate(2);
    assert_eq!(super::follow_bodies(&mut s, &before, &copies).welds.len(), 0, "it made its copies all the time");

    let before = (*s.doc).clone();
    s.copies_made.insert(id, Some((two, true)));
    assert_eq!(super::follow_bodies(&mut s, &before, &copies).welds.len(), 1);
    assert!(weld_at(&s, 400.0) && !weld_at(&s, 200.0));
}

/// A pattern that joins its copies, 60 apart, failed when its design was opened and works again: its copies have no names, so
/// nothing tells whether their welds were deleted. That is said once, and no weld is made. It was silent.
#[test]
fn joined_copies_of_a_repaired_pattern_are_told_w969l() {
    let mut s = bodies_welded(0);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 60, "join": true}));
    assert_eq!(s.doc.welds.len(), 3);
    s.doc_mut().welds.truncate(1);
    let f = &mut s.doc_mut().features[2];
    f.body_names.clear();
    let id = f.id;
    let before = (*s.doc).clone();
    s.copies_made.insert(id, Some((s.doc.clone(), false)));
    let made = super::follow_bodies(&mut s, &before, &std::collections::HashMap::new());
    assert!(made.welds.is_empty(), "{:?}", made.welds);
    assert_eq!(made.notes.iter().filter(|note| note.contains("had failed and works again")).count(), 1, "{:?}", made.notes);
}

/// The design of `s` as it was when its last feature, a pattern, did not copy the feature `id` or the body `name` yet.
fn copying_less(s: &Session, id: u64, name: &str) -> solidcraft_doc::Document {
    let mut before = (*s.doc).clone();
    let last = before.features.len() - 1;
    let solidcraft_doc::FeatureKind::Pattern { features, bodies, .. } = &mut before.features[last].kind else { panic!("no pattern") };
    features.retain(|f| f.0 != id);
    bodies.retain(|b| b.0 != name);
    before
}

/// Three of each part, 200 apart, by their features, with a rib beside them (a body of its own) and a boss joined to the
/// plate; the welds on the copies are deleted. Copying the rib too brings none of them back: they all came back. Copying the
/// boss too makes none either, but it is said once: a weld on the boss had no place before. Copying the stem too makes both.
#[test]
fn one_more_feature_in_a_pattern_brings_no_deleted_weld_back_w969m() {
    let copies = std::collections::HashMap::new();
    let mut s = bodies_welded(0);
    let block = |corner: [i32; 3], operation: &str| json!({"length": 10, "width": 10, "height": 5, "corner": corner, "operation": operation});
    run(&mut s, "solid.box", block([80, 0, 0], "new"));
    run(&mut s, "solid.box", block([30, 12, 0], "join"));
    let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    let [_, stem, rib, boss] = s.doc.features.iter().map(|f| f.id).collect::<Vec<_>>()[..] else { panic!("{features:?}") };
    run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": 3, "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 3);
    s.doc_mut().welds.truncate(1);
    let mut more = |id: u64| {
        let before = copying_less(&s, id, "");
        super::follow_bodies(&mut s, &before, &copies)
    };
    let made = more(rib);
    assert!(made.welds.is_empty() && made.notes.is_empty(), "{:?} {:?}", made.welds, made.notes);
    let made = more(boss);
    assert!(made.welds.is_empty(), "{:?}", made.welds);
    assert_eq!(made.notes.iter().filter(|note| note.contains("copied its parts before too")).count(), 1, "{:?}", made.notes);
    let made = more(stem);
    assert_eq!(made.welds.len(), 2, "{:?}", made.notes);
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
}

/// A pattern of the plate that copies the stem too now, joined or not: the weld between them goes along. Where the copies are
/// bodies of their own it did not, and the plate was said not to be copied.
#[test]
fn one_more_body_in_a_pattern_takes_its_weld_along_w969m() {
    for (join, spacing) in [(false, 200), (true, 60)] {
        let mut s = bodies_welded(0);
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": 3, "spacing1": spacing, "join": join}),
        );
        assert_eq!(s.doc.welds.len(), 3, "join {join}");
        s.doc_mut().welds.truncate(1);
        let (before, id) = (copying_less(&s, 0, "Stem"), s.doc.features[2].id);
        let mut copies = super::CopiesBefore::new();
        if !join {
            let pairs = super::super::copy_pairs_for(&s, id, &["Plate".into(), "Stem".into()]).unwrap();
            copies.insert(id, (Some(pairs.into_iter().filter(|(_, of)| of == "Plate").collect()), Vec::new()));
        }
        let made = super::follow_bodies(&mut s, &before, &copies);
        assert_eq!(made.welds.len(), 2, "join {join}: {:?}", made.notes);
        assert!(made.notes.iter().all(|note| !note.contains("not copied")), "join {join}: {:?}", made.notes);
        assert!(weld_at(&s, f64::from(spacing)) && weld_at(&s, f64::from(2 * spacing)), "join {join}");
    }
}

/// As with bodies: a pattern of the component Plate that places Stem too now takes the weld along.
#[test]
fn one_more_component_in_a_pattern_takes_its_weld_along_w969m() {
    let mut s = welded(0);
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 3);
    s.doc_mut().welds.truncate(1);
    let stem = *path(&s, "Stem").last().unwrap();
    let seeds = s.doc.pattern_occurrence_seeds();
    let mut before = (*s.doc).clone();
    before.occurrences.retain(|o| seeds.get(&o.id) != Some(&stem));
    assert_eq!(before.occurrences.len() + 2, s.doc.occurrences.len());
    let made = super::follow_patterns(&mut s, &before);
    assert_eq!(made.welds.len(), 2, "{:?}", made.notes);
    assert!(weld_at(&s, 200.0) && weld_at(&s, 400.0));
}

/// H114: Plate and Stem components in Frame, which is placed twice, 500 apart along x, and welded in each place. A pattern of the two
/// inside Frame, 200 along y, takes both welds along.
#[test]
fn a_component_pattern_inside_a_component_placed_twice_takes_the_welds_of_both_along_w979u() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": false}));
    for (name, corner, [length, width, height]) in [("Plate", [-50, -30, -8], [100, 60, 8]), ("Stem", [-50, -4, 0], [100, 8, 40])] {
        run(&mut s, "component.activate", json!({"component": "Frame"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": name}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let world = s.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let index = world.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let line = [face("Plate", [0.0, -20.0, 0.0]), face("Stem", [0.0, -4.0, 20.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
    let from = path(&s, "Frame");
    run(&mut s, "occurrence.copy", json!({"occurrence": from[0], "translate": [500, 0, 0]}));
    assert_eq!(s.doc.welds.len(), 2);
    run(&mut s, "component.activate", json!({"component": "Frame"}));
    let made = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 4, "{made}");
    s.with_weld_beads(s.world_state().unwrap());
    for x in [0.0, 500.0] {
        let to = middle(&s, 0) + cad_values::Vec3::new(x, 200.0, 0.0);
        assert!((0..4).any(|n| middle(&s, n).dist(to) < 0.01), "at x {x}");
    }
}

/// The one step of the pattern or mirror that is feature 2, or each: its bodies as [`super::body_steps`] finds them.
fn steps_of(s: &Session) -> Vec<Vec<super::CopiedBody>> {
    let pairs = super::super::copy_pairs_for(s, s.doc.features[2].id, &["Plate".into(), "Stem".into()]).unwrap();
    super::body_steps(s, &s.doc.features[2], &pairs, &Default::default()).0
}

/// A fillet mirrored with its bodies, or patterned about the level x axis, is lent its beads: no build. A bevel's arrow side
/// may hang on which way is up, so it is built.
#[test]
fn a_fillet_mirrored_or_turned_about_a_level_axis_needs_no_build_w969l() {
    for (command, p) in [
        ("solid.mirror", json!({"bodies": ["Plate", "Stem"], "plane": "XZ"})),
        ("solid.pattern.circular", json!({"bodies": ["Plate", "Stem"], "axis": "X", "count": 2})),
    ] {
        let mut s = bodies_welded(100);
        let made = run(&mut s, command, p);
        assert_eq!(s.doc.welds.len(), 2, "{made}");
        s.with_weld_beads(s.world_state().unwrap());
        let (was, now) = (middle(&s, 0), middle(&s, 1));
        // mirrored in y = 0; half a turn about x puts z at -z too
        let z = if command == "solid.mirror" { was.z } else { -was.z };
        assert!(now.dist(cad_values::Vec3::new(was.x, -was.y, z)) < 0.01, "{command}: {was:?} {now:?}");
        let steps = steps_of(&s);
        let [step] = &steps[..] else { panic!("{command}: {} steps", steps.len()) };
        assert!(step.iter().all(|c| c.same), "{command}");
        let (by, world) = (step[0].by, s.world_state().unwrap());
        s.doc_mut().welds.truncate(1);
        let weld = s.doc.welds[0].clone();
        let twins = super::twins(&super::images(&[step.as_slice()]), &by);
        assert!(super::only_fillets(&weld.settings) && !super::upright(&by), "{command}");
        assert!(s.lend_weld_beads(weld.id, &weld.settings, &by, &twins, &world), "{command}");
        assert!(!super::only_fillets(&solidcraft_doc::weld::WeldSettings { weld_type: "butt".into(), ..weld.settings }));
    }
}

/// Two plates 10 thick, 2 apart, lying at x 50 to 250, with a V weld open to the top, mirrored in the upright plane x = 0 and
/// turned half about the vertical; and with an X weld alike on both sides, turned half about the level x axis. Each copy is
/// lent its beads, and a weld laid there with nothing lent has them in the same places: the side does not change.
#[test]
fn a_groove_weld_whose_side_stays_needs_no_build_w969n() {
    for (groove, both, command, p) in [
        ("v", false, "solid.mirror", json!({"bodies": ["Plate", "Stem"], "plane": "YZ"})),
        ("v", false, "solid.pattern.circular", json!({"bodies": ["Plate", "Stem"], "axis": "Z", "count": 2})),
        ("x", true, "solid.pattern.circular", json!({"bodies": ["Plate", "Stem"], "axis": "X", "count": 2})),
    ] {
        let mut s = lying_plates(json!({"weld_type": "butt", "groove": groove, "both_sides": both}), [200, 100, 10], [0, 102, 0]);
        let made = run(&mut s, command, p);
        assert_eq!(s.doc.welds.len(), 2, "{groove} {command}: {made}");
        s.with_weld_beads(s.world_state().unwrap());
        let steps = steps_of(&s);
        let (by, world) = (steps[0][0].by, s.world_state().unwrap());
        let (first, copy) = (s.doc.welds[0].clone(), s.doc.welds[1].clone());
        s.doc_mut().welds.truncate(1);
        assert!(super::side_stays(&s, first.id, &first.settings, &by, &world), "{groove} {command}");
        let image: Vec<_> = super::centres(&s, first.id).unwrap().into_iter().map(|p| solidcraft_doc::apply_point(&by, p)).collect();
        // laid with nothing lent
        super::laid(&mut s, copy.settings, copy.symbol, None).unwrap();
        s.with_weld_beads(s.world_state().unwrap());
        let id = s.doc.welds[1].id;
        assert!(super::centres(&s, id).is_some() && !super::off(&s, id, &image), "{groove} {command}: {image:?}");
        let twins = super::twins(&super::images(&[steps[0].as_slice()]), &by);
        s.doc_mut().welds.truncate(1);
        assert!(s.lend_weld_beads(first.id, &first.settings, &by, &twins, &world), "{groove} {command}");
    }
}

/// The V weld between lying plates is built where they are turned over, about the level x axis; and a square one between
/// plates standing upright where they are turned about the vertical: its arrow side is the one farther along y there.
#[test]
fn a_groove_weld_whose_side_may_change_is_built_w969n() {
    let half = |axis: usize| {
        let turn = |i: usize, j: usize| {
            if i != j {
                0.0
            } else if i == axis || i == 3 {
                1.0
            } else {
                -1.0
            }
        };
        [0, 1, 2, 3].map(|i| [0, 1, 2, 3].map(|j| turn(i, j)))
    };
    let stays = |s: &Session, axis: usize| {
        let weld = &s.doc.welds[0];
        s.with_weld_beads(s.world_state().unwrap());
        super::side_stays(s, weld.id, &weld.settings, &half(axis), &s.world_state().unwrap())
    };
    let lying = lying_plates(json!({"weld_type": "butt", "groove": "v"}), [200, 100, 10], [0, 102, 0]);
    assert!(stays(&lying, 2) && !stays(&lying, 0));
    let upright = lying_plates(json!({"weld_type": "butt", "groove": "square"}), [200, 10, 100], [0, 0, 101]);
    assert!(!stays(&upright, 2) && !stays(&upright, 0));
}

/// Plate, of `size` with its corner at (50, 0, 20), and Stem, the same `apart` from it, with the weld `weld` between them, picked
/// on the face of Plate that looks at Stem.
fn lying_plates(mut weld: Value, size: [i32; 3], apart: [i32; 3]) -> Session {
    let mut s = Session::default();
    let [length, width, height] = size;
    for (name, by) in [("Plate", [0; 3]), ("Stem", apart)] {
        let corner = [50 + by[0], by[1], 20 + by[2]];
        run(
            &mut s,
            "solid.box",
            json!({"length": length, "width": width, "height": height, "corner": corner, "operation": "new", "body_name": name}),
        );
    }
    let middle = |k: usize| f64::from([50, 0, 20][k]) + f64::from(size[k]) / 2.0;
    let at = [0, 1, 2].map(|k| if apart[k] > 0 { f64::from([50, 0, 20][k] + size[k]) } else { middle(k) });
    let index = s.world_state().unwrap().body("Plate").unwrap().body.face_within(at.into(), 1e-6).unwrap().unwrap();
    weld["picks"] = json!({"groove": [{"body": "Plate", "index": index, "face": at}]});
    run(&mut s, "weld.create", weld);
    s
}

/// Plate and Stem, parts of their own at y = 100, mirrored about y = 0; and as bodies, their features patterned 200 along y.
/// Nothing says which body is whose copy; their faces do, two parts and their two copies, so the weld is lent its beads.
#[test]
fn a_mirrored_component_and_a_pattern_of_features_need_no_build_w969o() {
    let moved = |y: f64, by: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, by, 0.0, 1.0]];
    let mirrored = {
        let mut s = welded(100);
        run(&mut s, "component.mirror", json!({"components": ["Plate", "Stem"], "plane": "XZ"}));
        s
    };
    let patterned = {
        let mut s = bodies_welded(0);
        let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        run(&mut s, "solid.pattern.rectangular", json!({"features": features, "dir1": [0, 1, 0], "count1": 2, "spacing1": 200}));
        s
    };
    for (what, mut s, by) in [("mirrored", mirrored, moved(-1.0, 0.0)), ("patterned", patterned, moved(1.0, 200.0))] {
        assert_eq!(s.doc.welds.len(), 2, "{what}");
        let world = s.world_state().unwrap();
        s.with_weld_beads(world.clone());
        s.doc_mut().welds.truncate(1);
        let weld = s.doc.welds[0].clone();
        let none = std::collections::BTreeMap::new();
        assert!(!s.lend_weld_beads(weld.id, &weld.settings, &by, &none, &world), "{what}: nothing is known of its parts");
        let twins = super::all_twins(&s, weld.id, &by, &none, &world).unwrap_or_else(|| panic!("{what}: a part has no copy"));
        assert_eq!(twins.len(), 2, "{what}: {twins:?}");
        assert!(s.lend_weld_beads(weld.id, &weld.settings, &by, &twins, &world), "{what}");
    }
}

/// A plate 100 x 60 x 8 about the origin with a square hole about (30, 20). Mirrored in x = 0 the hole lies about (-30, 20);
/// the plate turned half about z has it about (-30, -20), and is in the same box: not the mirrored plate, but the turned one.
#[test]
fn a_plate_turned_is_not_its_mirror_image_w969o() {
    let block = |lo: [f64; 3], hi: [f64; 3]| solidcraft_kernel::box_solid(lo.into(), hi.into()).unwrap();
    let hole = block([25.0, 15.0, -5.0], [35.0, 25.0, 5.0]);
    let whole = block([-50.0, -30.0, -4.0], [50.0, 30.0, 4.0]);
    let plate = solidcraft_kernel::boolean(&whole, &hole, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    let flip = |x: f64, y: f64| [[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let [mirror, half] = [flip(-1.0, 1.0), flip(-1.0, -1.0)];
    let [mirrored, turned] = [mirror, half].map(|by| solidcraft_kernel::place_matrix(&plate, by).unwrap());
    assert!(super::is_moved(&plate, &mirror, &mirrored) && super::is_moved(&plate, &half, &turned));
    assert!(!super::is_moved(&plate, &mirror, &turned) && !super::is_moved(&plate, &half, &mirrored));
}

/// Five of each part 65 apart: the plates, 60 wide, are 5 mm apart, within the 10 mm that count as a weld's surroundings. The
/// first has a neighbour on one side only and lends nothing; the second lends to the third, which lies between two as it does.
#[test]
fn a_copy_between_two_others_is_lent_the_beads_of_the_one_before_w969l() {
    let mut s = bodies_welded(0);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": 5, "spacing1": 65}));
    assert_eq!(s.doc.welds.len(), 5);
    s.with_weld_beads(s.world_state().unwrap());
    let at = middle(&s, 0);
    for n in 1..5 {
        assert!(middle(&s, n).dist(at + cad_values::Vec3::new(0.0, 65.0 * n as f64, 0.0)) < 0.01, "{n}");
    }
    let steps = steps_of(&s);
    let all: Vec<&[super::CopiedBody]> = steps.iter().map(Vec::as_slice).collect();
    let images = super::images(&all);
    assert_eq!(images.len(), 10, "two parts and four copies of each");
    let by = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 65.0, 0.0, 1.0]];
    let twins = super::twins(&images, &by);
    // (the last of each has no next)
    assert_eq!(twins.len(), 8);
    let world = s.world_state().unwrap();
    let lends = |n: usize| s.lend_weld_beads(s.doc.welds[n].id, &s.doc.welds[n].settings, &by, &twins, &world);
    assert!(!lends(0) && lends(1) && !lends(3));
}

/// Both features at y = 100 mirrored about y = 0.
#[test]
fn a_mirror_of_features_takes_the_weld_along_w969b() {
    let mut s = bodies_welded(100);
    let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
    let made = run(&mut s, "solid.mirror", json!({"features": features, "plane": "XZ"}));
    assert_eq!(s.doc.welds.len(), 2, "{made}");
    s.with_weld_beads(s.world_state().unwrap());
    let (was, now) = (middle(&s, 0), middle(&s, 1));
    assert!(now.dist(cad_values::Vec3::new(was.x, -was.y, was.z)) < 0.01, "{was:?} {now:?}");
}

/// Copies 60 apart joined to what they are of: the plates, 60 wide, are one of 180, and the stems on it are one body with it.
/// The foot of each stem has its weld.
#[test]
fn a_pattern_that_joins_its_copies_takes_the_weld_along_w969b() {
    let mut s = bodies_welded(0);
    let made =
        run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 60, "join": true}));
    assert_eq!(s.doc.welds.len(), 3, "{made}");
    assert!(weld_at(&s, 60.0) && weld_at(&s, 120.0));
}

/// A hole drilled in the plate after the pattern: the copies have none, so no copy is the plate moved any more. One copy
/// more takes the weld along all the same.
#[test]
fn a_part_changed_after_its_pattern_takes_the_weld_along_w969b() {
    let mut s = bodies_welded(0);
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "base": [40, 20, -14], "operation": "cut", "targets": ["Plate"]}));
    assert_eq!(s.doc.welds.len(), 2);
    let made = run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(s.doc.welds.len(), 3, "{made}");
    assert!(weld_at(&s, 400.0));
}

/// Both parts in one component, welded and patterned inside it, then the component placed twice: the pattern is in both places,
/// and so is the weld of one copy more.
#[test]
fn a_pattern_in_a_component_placed_twice_takes_the_welds_of_both_along_w969b() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 8, "corner": [-50, -30, -8], "operation": "new", "body_name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 8, "height": 40, "corner": [-50, -4, 0], "operation": "new", "body_name": "Stem"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let world = s.world_state().unwrap();
    let face = |name: &str, p: [f64; 3]| {
        let index = world.body(name).unwrap().body.face_within(p.into(), 1e-6).unwrap().unwrap();
        json!({"face": p, "body": name, "index": index})
    };
    let line = [face("Plate", [0.0, -20.0, 0.0]), face("Stem", [0.0, -4.0, 20.0])];
    run(&mut s, "weld.create", json!({"weld_type": "fillet", "size": {"a": 4}, "picks": {"line": line}}));
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "2", "unit": ""}));
    run(&mut s, "component.activate", json!({"component": "Frame"}));
    let made = run(&mut s, "solid.pattern.rectangular", json!({"bodies": ["Plate", "Stem"], "dir1": [0, 1, 0], "count1": "n", "spacing1": 200}));
    assert_eq!(s.doc.welds.len(), 2, "{made}");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let from = path(&s, "Frame");
    run(&mut s, "occurrence.copy", json!({"occurrence": from[0], "translate": [500, 0, 0]}));
    assert_eq!(s.doc.welds.len(), 4);
    let made = run(&mut s, "parameters.change", json!({"name": "n", "expression": "3"}));
    assert_eq!(s.doc.welds.len(), 6, "{made}");
    assert!(weld_at(&s, 400.0));
    let to = middle(&s, 0) + cad_values::Vec3::new(500.0, 400.0, 0.0);
    assert!((0..6).any(|n| middle(&s, n).dist(to) < 0.01));
}

/// Both bodies at y = 100 mirrored about y = 0, as [`a_weld_is_mirrored_with_its_parts`].
#[test]
fn a_mirror_of_bodies_takes_the_weld_along() {
    let mut s = bodies_welded(100);
    let made = run(&mut s, "solid.mirror", json!({"bodies": ["Plate", "Stem"], "plane": "XZ"}));
    assert_eq!(s.doc.welds.len(), 2, "{made}");
    s.with_weld_beads(s.world_state().unwrap());
    let (was, now) = (middle(&s, 0), middle(&s, 1));
    assert!(now.dist(cad_values::Vec3::new(was.x, -was.y, was.z)) < 0.01, "{was:?} {now:?}");
}

/// A copy 200 along y takes W1's beads moved, with no build. Its plate ends at y = 230: a block from
/// y = 235 on, 5 mm off it and so within the 10 mm a weld's surroundings count, has it built.
#[test]
fn a_copy_with_the_same_surroundings_needs_no_build() {
    let mut s = welded(0);
    let mut names = Vec::new();
    for name in ["Plate", "Stem"] {
        let before: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        let from = path(&s, name);
        run(&mut s, "occurrence.copy", json!({"occurrence": from[0], "translate": [0, 200, 0]}));
        let world = s.world_state().unwrap();
        names.push(world.bodies.iter().map(|b| b.name.clone()).find(|n| !before.contains(n)).unwrap());
    }
    let twins = std::collections::BTreeMap::from([("Plate", names[0].as_str()), ("Stem", names[1].as_str())]);
    let by = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 200.0, 0.0, 1.0]];
    let weld = s.doc.welds[0].clone();
    assert!(s.lend_weld_beads(weld.id, &weld.settings, &by, &twins, &s.world_state().unwrap()));
    run(&mut s, "solid.box", json!({"length": 100, "width": 10, "height": 10, "corner": [-50, 235, 0], "operation": "new", "body_name": "Block"}));
    assert!(!s.lend_weld_beads(weld.id, &weld.settings, &by, &twins, &s.world_state().unwrap()));
}

/// Three welds left out in a row are one message: the first by name, the two others counted.
#[test]
fn welds_not_copied_are_told_in_one_message() {
    let s = welded(0);
    s.take_weld_news();
    for why in ["a", "b", "c"] {
        s.tell_not_copied("W1".into(), why.into());
    }
    assert_eq!(s.take_weld_news(), [crate::weld_beads::WeldNews::NotCopied("W1".into(), "a".into(), 2)]);
}

/// Two plates 10 thick (z 20 to 30), 2 apart, the tops bevelled 8 deep (of a bevel the right one alone), with a
/// groove weld open to the top, mirrored in the
/// level plane z = 0: the copy opens downward, so its bead is the image and not the same bead moved.
/// Both grooves put more metal above the middle, z = 25: a copy left on the upper side would have
/// its centre above -25, where the image's is below.
#[test]
fn a_groove_weld_is_turned_over_with_its_plates() {
    for groove in ["v", "bevel"] {
        let mut s = Session::default();
        for (name, y) in [("Left", 0), ("Right", 102)] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name, "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 200, "width": 100, "height": 10, "corner": [0, y, 20], "body_name": name}));
            if groove == "v" || name == "Right" {
                let edge = if y == 0 { 100 } else { y };
                run(&mut s, "solid.chamfer", json!({"edges": [[100, edge, 30]], "distance": 8}));
            }
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        let at = [100.0, 100.0, 21.0];
        let index = s.world_state().unwrap().body("Left").unwrap().body.face_within(at.into(), 1e-6).unwrap().unwrap();
        let pick = json!([{"body": "Left", "index": index, "face": at}]);
        run(&mut s, "weld.create", json!({"weld_type": "butt", "groove": groove, "picks": {"groove": pick}}));
        let made = run(&mut s, "component.mirror", json!({"components": ["Left", "Right"], "plane": "XY"}));
        assert_eq!(made["welds"], json!(["W2"]), "{groove}: {made}");
        let (was, now) = (middle(&s, 0), middle(&s, 1));
        assert!(was.z > 25.0, "{groove}: opens to the top: {was:?}");
        assert!(now.dist(cad_values::Vec3::new(was.x, was.y, -was.z)) < 0.01, "{groove}: {was:?} {now:?}");
    }
}

/// W933c: a tack at a sketch point of a design inserted where it was drawn, or 40 along x, comes with the history when its link
/// is broken: tied to that sketch as it is numbered here, at the point's place here. It kept the number it had in its own
/// design where it was not moved, and lost the sketch where it was.
#[test]
fn a_tack_at_a_sketch_point_goes_with_its_own_sketch_after_break_link_w933c() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("part.sc");
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 80, "width": 40, "height": 2, "corner": [0, 0, -2], "body_name": "Plate"}));
    let sketch = run(&mut part, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut part, "sketch.point", json!({"point": [10, 20], "id": "tack"}));
    run(&mut part, "sketch.finish", json!({}));
    let picks = json!({"point": [{"point": [10, 20, 0]}]});
    let tack = json!({"weld_type": "tack", "tack_mode": "points", "size": {"l": 10}, "path": {"sketch": sketch}, "picks": picks});
    run(&mut part, "weld.create", tack);
    run(&mut part, "file.save", json!({"path": file.to_str().unwrap()}));
    for x in [0.0, 40.0] {
        let mut s = Session::default();
        // (so that the sketches are numbered otherwise here)
        for n in 0..3 {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [200 + 10 * n, 0, 0], "operation": "new"}));
        }
        run(&mut s, "component.insert_design", json!({"path": file.to_str().unwrap(), "name": "Part", "translate": [x, 0, 0]}));
        let told = run(&mut s, "component.break_link", json!({"component": "Part"}));
        let [weld] = &s.doc.welds[..] else { panic!("{x}: {} welds, {told}", s.doc.welds.len()) };
        let own = weld.settings.path.as_ref().unwrap().sketch;
        let pick = &weld.settings.picks["point"][0];
        let tie = pick.from_edges.as_ref().and_then(|from| from.sketch.clone()).unwrap_or_else(|| panic!("{x}: {pick:?}"));
        assert_eq!((tie.sketch, tie.point.as_str()), (own, "tack"), "{x}: {pick:?}");
        let at = pick.point.unwrap();
        assert!((at[0] - 10.0 - x).abs() < 1e-6 && (at[1] - 20.0).abs() < 1e-6 && tie.at == at, "{x}: {pick:?}");
    }
}

/// A plate 100 x 50 x 5 placed twice, touching at y = 50, saved as a design of its own.
fn plate_placed_twice(file: &std::path::Path, weld: impl FnOnce(&mut Session)) {
    let mut rig = Session::default();
    run(&mut rig, "component.create", json!({"name": "Plate", "grounded": false}));
    run(&mut rig, "solid.box", json!({"length": 100, "width": 50, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    run(&mut rig, "component.activate", json!({"component": "root"}));
    run(&mut rig, "occurrence.copy", json!({"component": "Plate", "translate": [0, 50, 0]}));
    weld(&mut rig);
    run(&mut rig, "file.save", json!({"path": file.to_str().unwrap()}));
}

/// A V along the joint at y = 50 of the two plates that start at `x`, picked on the plates that start at y = `order`.
fn butt_between(s: &mut Session, x: f64, order: [f64; 2]) {
    let world = s.world_state().unwrap();
    let at = [x + 50.0, 50.0, 2.5];
    let pick = |y: f64| {
        let plate = world.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.y - y).abs() < 1e-6).unwrap();
        json!({"body": plate.name, "index": plate.body.face_within(at.into(), 1e-6).unwrap().unwrap(), "face": at})
    };
    run(s, "weld.create", json!({"weld_type": "butt", "groove": "v", "picks": {"groove": order.map(pick)}}));
}

/// Where the plates start in y that the one weld's picks are on, once its beads are there: two, as the plates touch and no
/// groove is cut in them, so nothing is there to fill. One strip along the joint over the plates and one under them,
/// 100 long, 5 wide and 0.2 high: 100 mm3 each.
fn plates_picked(s: &Session) -> Vec<f64> {
    let world = s.world_state().unwrap();
    s.with_weld_beads(world.clone());
    assert_eq!(s.doc.welds.len(), 1);
    let beads: Vec<f64> = s.built_weld_beads(s.doc.welds[0].id).unwrap().iter().map(|b| b.body.volume_at(1e-9).unwrap()).collect();
    assert!(beads.len() == 2 && beads.iter().all(|v| (v - 100.0).abs() < 1e-6), "{beads:?}");
    let picks = &s.doc.welds[0].settings.picks["groove"];
    picks.iter().map(|p| world.body(p.body.as_deref().unwrap()).unwrap().body.exact_bounds().unwrap().min.y.round()).collect()
}

/// A linked design places a plate twice, edge to edge, and the two are welded here. The link broken, the plates are one body
/// placed twice, with other names, and both have a face at the joint: each pick stays on its own plate.
#[test]
fn a_butt_between_two_places_of_one_plate_keeps_both_after_break_link() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rig.sc");
    plate_placed_twice(&file, |_| ());
    for order in [[0.0, 50.0], [50.0, 0.0]] {
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": file.to_str().unwrap(), "name": "Rig"}));
        butt_between(&mut s, 0.0, order);
        assert_eq!(plates_picked(&s), order, "linked");
        let told = run(&mut s, "component.break_link", json!({"component": "Rig"}));
        assert_eq!((told["history"].as_bool(), s.model.state().bodies.len()), (Some(true), 1), "{told}");
        assert_eq!(plates_picked(&s), order, "link broken: {told}");
    }
}

/// The same weld made in the linked design comes with its history, here 200 along x, on both plates.
#[test]
fn a_butt_between_two_places_of_one_plate_comes_with_the_history() {
    let dir = tempfile::tempdir().unwrap();
    for order in [[0.0, 50.0], [50.0, 0.0]] {
        let file = dir.path().join(format!("rig{}.sc", order[0]));
        plate_placed_twice(&file, |rig| butt_between(rig, 0.0, order));
        let mut s = Session::default();
        run(&mut s, "component.insert_design", json!({"path": file.to_str().unwrap(), "name": "Rig", "translate": [200, 0, 0]}));
        assert!(s.doc.welds.is_empty());
        let told = run(&mut s, "component.break_link", json!({"component": "Rig"}));
        assert_eq!(told["history"], true, "{told}");
        assert_eq!(plates_picked(&s), order, "{told}");
        assert!((middle(&s, 0).x - 250.0).abs() < 0.01, "{:?}", middle(&s, 0));
    }
}

/// A spot at a sketch's point x 60 of a linked part of two sheets, placed twice, 100 apart along y, comes along with the
/// history in both places. The point dragged to x 70: both spots go there.
#[test]
fn a_spot_in_each_place_of_a_component_goes_with_its_sketch_point_w969i() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("part.sc");
    let mut part = Session::default();
    for (name, z) in [("Low", -2), ("Top", -1)] {
        run(&mut part, "solid.box", json!({"length": 80, "width": 40, "height": 1, "corner": [0, 0, z], "operation": "new", "body_name": name}));
    }
    run(&mut part, "sketch.create", json!({"plane": "XY"}));
    run(&mut part, "sketch.point", json!({"point": [60, 20], "id": "spot"}));
    run(&mut part, "sketch.finish", json!({}));
    run(&mut part, "weld.create", json!({"weld_type": "spot", "size": {"d": 5}, "picks": {"point": [{"point": [60, 20, 0]}]}}));
    run(&mut part, "file.save", json!({"path": file.to_str().unwrap()}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": file.to_str().unwrap(), "name": "Part"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 100, 0]}));
    let told = run(&mut s, "component.break_link", json!({"component": "Part"}));
    assert_eq!(s.doc.welds.len(), 2, "{told}");
    let ties: Vec<_> =
        s.doc.welds.iter().map(|w| w.settings.picks["point"][0].from_edges.as_ref().and_then(|from| from.sketch.clone()).expect("tied")).collect();
    assert_eq!([ties[0].placed, ties[1].placed], [false, true], "{ties:?}");
    assert_eq!((ties[0].sketch, ties[0].point.as_str()), (ties[1].sketch, ties[1].point.as_str()));
    run(&mut s, "sketch.edit", json!({"sketch": ties[0].sketch}));
    run(&mut s, "sketch.drag", json!({"entity": "spot", "from": [60, 20], "to": [70, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    for (weld, y) in s.doc.welds.iter().zip([20.0, 120.0]) {
        let at = s.weld_to_edit(weld.id).unwrap().0.picks["point"][0].point.unwrap();
        assert!((at[0] - 70.0).abs() < 1e-3 && (at[1] - y).abs() < 1e-3, "{at:?}, not at y {y}");
    }
}

/// A spot clicked on the sheet's face exactly at a sketch's point: the design is saved and opens again, and the spot still
/// goes with the point, dragged from x 60 to x 70.
#[test]
fn a_spot_clicked_on_a_face_at_a_sketch_point_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("spot.sc");
    let mut s = Session::default();
    for (name, z) in [("Low", -2), ("Top", -1)] {
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 1, "corner": [0, 0, z], "operation": "new", "body_name": name}));
    }
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.point", json!({"point": [60, 20], "id": "spot"}));
    run(&mut s, "sketch.finish", json!({}));
    let at = [60.0, 20.0, 0.0];
    let index = s.world_state().unwrap().body("Top").unwrap().body.face_within(at.into(), 1e-6).unwrap().unwrap();
    let pick = json!([{"body": "Top", "index": index, "face": at}]);
    run(&mut s, "weld.create", json!({"weld_type": "spot", "size": {"d": 5}, "picks": {"point": pick}}));
    run(&mut s, "file.save", json!({"path": file.to_str().unwrap()}));
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": file.to_str().unwrap()}));
    let pick = &s.doc.welds[0].settings.picks["point"][0];
    let tie = pick.from_edges.as_ref().and_then(|from| from.sketch.clone()).unwrap_or_else(|| panic!("{pick:?}"));
    run(&mut s, "sketch.edit", json!({"sketch": tie.sketch}));
    run(&mut s, "sketch.drag", json!({"entity": "spot", "from": [60, 20], "to": [70, 20]}));
    run(&mut s, "sketch.finish", json!({}));
    let at = s.weld_to_edit(s.doc.welds[0].id).unwrap().0.picks["point"][0].face.unwrap();
    assert!((at[0] - 70.0).abs() < 1e-3 && (at[1] - 20.0).abs() < 1e-3, "{at:?}");
}

/// ST21: a stud's weld picks its plate a little beside the stud. Another sketch point just there is not the stud's: its pick is not tied to it.
#[test]
fn a_stud_is_not_tied_to_a_sketch_point_beside_it_st21() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 200, "width": 100, "height": 10, "corner": [-100, -50, -10], "body_name": "Plate"}));
    let stud = json!({"kind": "stud_pt", "size": "M8", "length": 20, "at": [[10, 5, 0]], "layout": "single"});
    run(&mut s, "weld.part.place", stud.clone());
    let beside = s.doc.welds[0].settings.picks["area"][0].face.unwrap();
    assert!(cad_geom::det::hypot(beside[0] - 10.0, beside[1] - 5.0) > 1.0, "{beside:?}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.welds.is_empty());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.point", json!({"point": [beside[0], beside[1]], "id": "other"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "weld.part.place", stud);
    let pick = &s.doc.welds[0].settings.picks["area"][0];
    assert_eq!(pick.face, Some(beside));
    assert!(pick.from_edges.as_ref().is_none_or(|from| from.sketch.is_none()), "{pick:?}");
}

/// Plate and stem at y = 100 mirrored about y = 0: the bead in front of the stem's face at y = 96
/// comes out behind its copy's face at y = -96, between that and the plate's edge.
#[test]
fn a_weld_is_mirrored_with_its_parts() {
    let mut s = welded(100);
    let made: Value = run(&mut s, "component.mirror", json!({"components": ["Plate", "Stem"], "plane": "XZ"}));
    assert_eq!(made["welds"], json!(["W2"]), "{made}");
    let (was, now) = (middle(&s, 0), middle(&s, 1));
    assert!(now.dist(cad_values::Vec3::new(was.x, -was.y, was.z)) < 0.01, "{was:?} {now:?}");
    assert!(now.y > -96.0 && was.y < 96.0, "{was:?} {now:?}");
}
