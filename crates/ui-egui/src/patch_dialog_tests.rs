//! Edit Feature on a Patch keeps the loops it was made on: the edge of a hole bounds both the plate and the plug
//! that fits it, and a sketch can hold profiles the patch left alone.
use crate::scenario::Harness;
use crate::selection::SelectionExt as _;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::FeatureKind;

/// Every feature's definition, and each body's name and area. The curves a patch saves of its loops are left out:
/// a design saved by 0.69.0 has none until the patch is confirmed.
fn shape(h: &mut Harness) -> (Vec<FeatureKind>, Vec<(Value, Value)>) {
    let mut kinds: Vec<FeatureKind> = h.app.session.doc.features.iter().map(|f| f.kind.clone()).collect();
    for kind in &mut kinds {
        if let FeatureKind::Patch { loops_3d, .. } = kind {
            loops_3d.clear();
        }
    }
    let bodies = h.app.run("inspect.measure", json!({})).unwrap()["bodies"].clone();
    (kinds, bodies.as_array().unwrap().iter().map(|b| (b["name"].clone(), b["area_mm2"].clone())).collect())
}

fn edit(h: &mut Harness, feature: &str) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
    h.frames(8);
}

fn ok(h: &mut Harness) {
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?} {:?}", h.app.dialog.as_ref().map(|d| &d.error), h.app.session.log);
}

fn picks(h: &mut Harness) -> &mut Vec<Sel> {
    &mut h.app.dialog.as_mut().unwrap().inputs[0].items
}

fn sent(h: &Harness) -> Value {
    crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["params"].clone()
}

/// `patch-loops-0.69.0.sc` was saved by the 0.69.0 release: a 3D sketch with a 40 mm square (loop 0, with the hole)
/// and a 10 mm square in it (loop 1), and a patch on each: `Plate`, 40² − 10² mm², and `Plug`, 10² mm².
fn plate_and_plug() -> Harness {
    let mut h = Harness::new();
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/patch-loops-0.69.0.sc");
    h.app.run("doc.open", json!({"path": file})).unwrap();
    let areas: Vec<f64> = shape(&mut h).1.iter().map(|b| b.1.as_f64().unwrap()).collect();
    assert!(areas.len() == 2 && (areas[0] - 1500.0).abs() < 1e-6 && (areas[1] - 100.0).abs() < 1e-6, "{areas:?}");
    h
}

#[test]
fn editing_a_patch_saved_by_0_69_keeps_the_plate_and_the_plug() {
    let mut h = plate_and_plug();
    let before = shape(&mut h);
    for feature in ["PlatePatch", "PlugPatch", "PlatePatch"] {
        edit(&mut h, feature);
        assert_eq!(picks(&mut h).len(), 4, "{feature}: the four lines of its own loop");
        ok(&mut h);
        assert_eq!(shape(&mut h), before, "{feature}");
    }
}

/// Changed picks change only what they name: the loop the patch was made on stays while a curve of it is picked.
#[test]
fn a_changed_pick_leaves_the_other_loops_of_a_patch_alone() {
    let mut h = plate_and_plug();
    let sketch = h.app.session.doc.find_feature("A").unwrap().id;
    edit(&mut h, "PlatePatch");
    let plate = picks(&mut h).clone();
    h.app.dialog = None;
    edit(&mut h, "PlugPatch");
    let plug = picks(&mut h).clone();
    picks(&mut h).truncate(1);
    assert_eq!(sent(&h), json!({"sketch": sketch, "profiles_3d": [1]}));
    picks(&mut h).extend(plate.iter().cloned());
    assert_eq!(sent(&h), json!({"sketch": sketch, "profiles_3d": [1, 0]}));
    *picks(&mut h) = plate;
    assert_eq!(sent(&h), json!({"sketch": sketch, "profiles_3d": [0]}));
    // In a new patch the edge of the hole still means both loops it bounds.
    h.app.dialog = None;
    h.app.session.selection = Vec::new();
    h.app.start("surface.patch");
    *picks(&mut h) = plug;
    let new = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(new[0].1["profiles_3d"], json!([0, 1]));
}

/// A patch on one of a sketch's profiles lists that one, not all of them.
#[test]
fn editing_a_patch_on_one_profile_keeps_that_profile() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    for index in [0, 1] {
        h.app.run("surface.patch", json!({"sketch": "S", "profiles": [index], "name": format!("P{index}")})).unwrap();
    }
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    let before = shape(&mut h);
    for index in [0, 1] {
        edit(&mut h, &format!("P{index}"));
        assert_eq!(*picks(&mut h), [Sel::Profile { sketch, index }]);
        ok(&mut h);
        assert_eq!(shape(&mut h), before, "P{index}");
    }
}

/// A patch on a flat profile and a 3D loop whose loop was deleted from the sketch is not saved as a patch on the
/// profile alone until its boundary is picked again.
#[test]
fn a_patch_whose_loop_was_deleted_asks_for_its_boundary() {
    let mut h = Harness::new();
    h.app.run("sketch.create3d", json!({"name": "S"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    let made = h.app.run("sketch.line3d", json!({"points": [[20, 0, 0], [30, 0, 0], [30, 0, 10], [20, 0, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch": "S", "profiles": [0], "profiles_3d": [0], "name": "P"})).unwrap();
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    let profile = Sel::Profile { sketch, index: 0 };
    edit(&mut h, "P");
    let boundary = |h: &Harness| (sent(h)["profiles"].clone(), sent(h)["profiles_3d"].clone());
    assert_eq!(boundary(&h), (json!([0]), json!([0])));
    h.app.dialog = None;

    h.app.run("sketch.edit", json!({"sketch": "S"})).unwrap();
    h.app.run("sketch.delete", json!({"entities": made["created"]["wires"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let before: Vec<FeatureKind> = h.app.session.doc.features.iter().map(|f| f.kind.clone()).collect();
    edit(&mut h, "P");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert!(h.app.dialog.is_none());
    let after: Vec<FeatureKind> = h.app.session.doc.features.iter().map(|f| f.kind.clone()).collect();
    assert_eq!(after, before, "Cancel leaves the patch as it was, with the loop it asks for");
    edit(&mut h, "P");
    assert_eq!(*picks(&mut h), std::slice::from_ref(&profile));
    let refused = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(refused.contains("no longer in sketch `S`: clear Boundary"), "{refused}");
    // Picked again, the profile alone is what is wanted.
    picks(&mut h).clear();
    h.frames(2);
    picks(&mut h).push(profile);
    h.frames(2);
    assert_eq!(boundary(&h), (json!([0]), Value::Null));
}

/// A patch on a flat profile and a 3D loop: with a curve of another sketch picked too it can't be made, and says so
/// rather than leaving the loop out.
#[test]
fn a_curve_of_another_sketch_does_not_drop_the_loops_of_a_patch() {
    let mut h = Harness::new();
    let triangle = |h: &mut Harness, x: i32| {
        h.app.run("sketch.line3d", json!({"points": [[x, 0, 0], [x + 10, 0, 0], [x + 10, 0, 10], [x, 0, 0]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    };
    h.app.run("sketch.create3d", json!({"name": "S"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 5})).unwrap();
    triangle(&mut h, 20);
    h.app.run("sketch.create3d", json!({"name": "Other"})).unwrap();
    triangle(&mut h, 40);
    h.app.run("surface.patch", json!({"sketch": "Other", "profiles_3d": [0], "name": "O"})).unwrap();
    h.app.run("surface.patch", json!({"sketch": "S", "profiles": [0], "profiles_3d": [0], "name": "P"})).unwrap();
    edit(&mut h, "O");
    let other = picks(&mut h)[0].clone();
    h.app.dialog = None;
    edit(&mut h, "P");
    let own = picks(&mut h).clone();
    let refused = |h: &Harness| crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    picks(&mut h).push(other.clone());
    assert_eq!(refused(&h), "the curves must be in one sketch");
    *picks(&mut h) = vec![own[0].clone(), other];
    assert_eq!(refused(&h), "the profiles and the 3D curves must be in one sketch");
    *picks(&mut h) = own;
    assert_eq!((sent(&h)["profiles"].clone(), sent(&h)["profiles_3d"].clone()), (json!([0]), json!([0])));
}

/// Three sides of a pyramid patched as front, back, right: the right side shares a line with each of the others, and
/// an OK with nothing changed keeps the order.
#[test]
fn an_unchanged_edit_keeps_the_order_of_loops_that_share_a_line() {
    let mut h = Harness::new();
    h.app.run("sketch.create3d", json!({"name": "S"})).unwrap();
    let (base, top) = ([[-10, -10, 0], [10, -10, 0], [10, 10, 0], [-10, 10, 0]], [0, 0, 15]);
    for k in 0..4 {
        for to in [base[(k + 1) % 4], top] {
            h.app.run("sketch.line3d", json!({"points": [base[k], to]})).unwrap();
        }
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    let sides: Vec<(usize, Vec<String>)> = {
        let world = crate::open_meshing::session_world(&h.app.session);
        let loops = world.sketch(sketch).unwrap().profiles_3d.iter().map(|p| p.outer_curves.clone()).enumerate();
        loops.filter(|(_, curves)| curves.len() == 3).collect()
    };
    assert_eq!(sides.len(), 4, "{sides:?}");
    let meets = |i: usize| sides[i].1.iter().any(|c| sides[0].1.contains(c));
    let (back, right) = ((1..4).find(|&i| !meets(i)).unwrap(), (1..4).find(|&i| meets(i)).unwrap());
    let order = json!([sides[0].0, sides[back].0, sides[right].0]);
    h.app.run("surface.patch", json!({"sketch": "S", "profiles_3d": order, "name": "P"})).unwrap();
    let before = shape(&mut h);
    edit(&mut h, "P");
    assert_eq!(sent(&h)["profiles_3d"], order);
    ok(&mut h);
    assert_eq!(shape(&mut h), before);
}

/// Edit Feature on a patch whose loop is listed elsewhere now, a loop before it deleted, opens with its own loop (#36913).
#[test]
fn editing_a_patch_after_another_loop_was_deleted_keeps_its_loop() {
    let mut h = Harness::new();
    h.app.run("sketch.create3d", json!({"name": "S"})).unwrap();
    let mut square = |x: f64, a: f64| {
        h.app.run("sketch.line3d", json!({"points": [[x, 0, 0], [x + a, 0, 0], [x + a, a, 0], [x, a, 0], [x, 0, 0]]})).unwrap()["created"]["wires"]
            .clone()
    };
    let (first, own, _) = (square(0.0, 40.0), square(100.0, 10.0), square(200.0, 20.0));
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch": "S", "profiles_3d": [1], "name": "P"})).unwrap();
    h.app.run("sketch.edit", json!({"sketch": "S"})).unwrap();
    h.app.run("sketch.delete", json!({"entities": first})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    edit(&mut h, "P");
    assert_eq!(json!(picks(&mut h).curve_ids()), own);
    assert_eq!(sent(&h)["profiles_3d"], json!([0]), "where its loop is listed now");
    ok(&mut h);
    let area = shape(&mut h).1[0].1.as_f64().unwrap();
    assert!((area - 100.0).abs() < 1e-9, "{area}");
}

/// Sheet, 20 by 10, in Part, with the root active.
fn sheet_in_a_part() -> Harness {
    let mut h = Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch": "S", "body_name": "Sheet"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h
}

fn move_part(h: &mut Harness, mut to: Value) {
    to["occurrence"] = json!("Part:1");
    to["space"] = json!("world");
    h.app.run("occurrence.move", to).unwrap();
}

/// The sheet's four edges, picked where it stands with its corner at `x`; the last with a continuity of its own.
fn fill_at(x: f64) -> Value {
    let edges = [[x + 10.0, 0.0, 0.0], [x + 20.0, 5.0, 0.0], [x + 10.0, 10.0, 0.0], [x, 5.0, 0.0]];
    let own = json!({"all": "g0", "edges": [{"edge": edges[3], "g": "g0"}]});
    json!({"edges": edges, "body": "Sheet", "continuity": own, "body_name": "Fill", "name": "Fill"})
}

fn saved(h: &Harness, id: u64) -> FeatureKind {
    h.app.session.doc.feature(id).unwrap().kind.clone()
}

fn fill_lies(h: &Harness, low: [f64; 2], high: [f64; 2], what: &str) {
    let bounds = h.app.session.model.state().body("Fill").unwrap().body.exact_bounds().unwrap();
    let off = [bounds.min.x - low[0], bounds.min.y - low[1], bounds.max.x - high[0], bounds.max.y - high[1]];
    assert!(off.iter().all(|d| d.abs() < 1e-6), "{what}: {bounds:?}, not {low:?} to {high:?}");
}

/// OK on the form of feature `id` as it opens, after `change`.
fn edit_and_confirm(h: &mut Harness, id: u64, what: &str, change: impl FnOnce(&mut Vec<Sel>)) {
    h.app.edit_feature(id);
    let mut d = h.app.dialog.take().unwrap_or_else(|| panic!("{what}: no dialog"));
    assert_eq!(d.inputs[0].items.len(), 4, "{what}");
    change(&mut d.inputs[0].items);
    crate::dialogs::run_dialog(&mut h.app, &d).unwrap_or_else(|e| panic!("{what}: {e}"));
}

/// Edit Feature of a patch made in the root on the edges of a sheet in a moved part, OK without a
/// change: the form placed the saved picks by the part a second time, and the patch was refused.
/// The part is where the patch was made, then moved on and turned; the patch goes on following it.
#[test]
fn editing_a_patch_on_a_moved_parts_sheet_keeps_it_on_the_sheet() {
    let mut h = sheet_in_a_part();
    move_part(&mut h, json!({"translate": [100, 0, 0]}));
    let id = h.app.run("surface.patch", fill_at(100.0)).unwrap()["feature"].as_u64().unwrap();
    let made = saved(&h, id);
    edit_and_confirm(&mut h, id, "not moved since", |_| {});
    assert_eq!(saved(&h, id), made);
    fill_lies(&h, [100.0, 0.0], [120.0, 10.0], "not moved since");
    let turn = json!({"axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]});
    for (to, low, high) in [
        (json!({"translate": [-70, 7, 0]}), [30.0, 7.0], [50.0, 17.0]),
        (json!({"translate": [-30, -7, 0]}), [0.0, 0.0], [20.0, 10.0]),
        (turn, [-10.0, 0.0], [0.0, 20.0]),
    ] {
        let what = to.to_string();
        move_part(&mut h, to);
        fill_lies(&h, low, high, &what);
        edit_and_confirm(&mut h, id, &what, |_| {});
        fill_lies(&h, low, high, &what);
        assert_eq!(saved(&h, id), made, "{what}");
    }
}

/// The same for a patch made before the part moved, which stays where the sheet is modelled: OK
/// without a change leaves it there. Its edges show on the sheet; picked anew, it goes there.
#[test]
fn editing_a_patch_made_before_the_part_moved_leaves_it_in_place() {
    let mut h = sheet_in_a_part();
    let id = h.app.run("surface.patch", fill_at(0.0)).unwrap()["feature"].as_u64().unwrap();
    let made = saved(&h, id);
    move_part(&mut h, json!({"translate": [100, 0, 0]}));
    fill_lies(&h, [0.0, 0.0], [20.0, 10.0], "moved");
    edit_and_confirm(&mut h, id, "no change", |picks| {
        assert!(picks.iter().all(|x| matches!(x, Sel::Edge { point, .. } if point.x >= 100.0)), "{picks:?}");
    });
    assert_eq!(saved(&h, id), made);
    fill_lies(&h, [0.0, 0.0], [20.0, 10.0], "no change");
    edit_and_confirm(&mut h, id, "picked anew", |picks| picks.rotate_left(1));
    fill_lies(&h, [100.0, 0.0], [120.0, 10.0], "picked anew");
}

/// The same for a patch in a component of its own that has moved with the sheet left behind: its
/// saved points are in that component, and the form sends them where they are shown.
#[test]
fn editing_a_patch_in_a_moved_component_leaves_it_in_place() {
    let mut h = sheet_in_a_part();
    h.app.run("component.create", json!({"name": "Cover", "grounded": false})).unwrap();
    let id = h.app.run("surface.patch", fill_at(0.0)).unwrap()["feature"].as_u64().unwrap();
    let made = saved(&h, id);
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Cover:1", "space": "world", "translate": [100, 0, 0]})).unwrap();
    edit_and_confirm(&mut h, id, "no change", |_| {});
    assert_eq!(saved(&h, id), made);
    // The body is in its component's frame, which has moved.
    fill_lies(&h, [0.0, 0.0], [20.0, 10.0], "no change");
}

/// An edge whose own continuity was given at another point of it than the loop's pick, after a
/// parameter has moved both: OK without a change keeps the patch, on the edges where they are.
#[test]
fn editing_a_patch_after_a_parameter_change_keeps_an_edges_own_continuity() {
    for all in ["g0", "g1"] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "C", "expression": "3 mm"})).unwrap();
        // A flat sheet at height C with a hole, which the patch fills.
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": "C", "name": "Level"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "Level", "name": "R"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.patch", json!({"sketch": "R", "profiles": [{"point": [2, 2]}], "body_name": "Sheet"})).unwrap();
        let edges = json!([[20, 10, 3], [30, 15, 3], [20, 20, 3], [10, 15, 3]]);
        let own = json!({"all": all, "edges": [{"edge": [30, 12, 3], "g": "g0"}]});
        let params = json!({"edges": edges, "body": "Sheet", "continuity": own, "body_name": "Fill", "name": "Fill"});
        let id = h.app.run("surface.patch", params).unwrap()["feature"].as_u64().unwrap();
        let made = saved(&h, id);
        h.app.run("parameters.change", json!({"name": "C", "expression": "8 mm"})).unwrap();
        edit_and_confirm(&mut h, id, all, |_| {});
        assert_eq!(saved(&h, id), made, "{all}");
        let low = h.app.session.model.state().body("Fill").unwrap().body.exact_bounds().unwrap().min.z;
        assert!((low - 8.0).abs() < 1e-6, "{all}: {low}");
    }
}

/// A patch on Second, which a Stitch put in before the patch has joined into First: the form finds
/// its edges on First, and OK puts it there.
#[test]
fn editing_a_patch_whose_body_was_stitched_into_another_moves_it_there() {
    let mut h = Harness::new();
    for (body, x) in [("First", 0), ("Second", 20)] {
        h.app.run("sketch.create", json!({"plane": "XY", "name": body})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 20, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.patch", json!({"sketch": body, "body_name": body})).unwrap();
    }
    let edges = json!([[30, 0, 0], [40, 5, 0], [30, 10, 0], [20, 5, 0]]);
    let id = h.app.run("surface.patch", json!({"edges": edges, "body": "Second", "body_name": "Fill"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("timeline.roll_to", json!({"position": 4})).unwrap();
    h.app.run("surface.stitch", json!({"bodies": ["First", "Second"], "allow_open": true})).unwrap();
    h.app.run("timeline.roll_to", json!({})).unwrap();
    edit_and_confirm(&mut h, id, "stitched", |_| {});
    let FeatureKind::Patch { body, .. } = saved(&h, id) else { panic!("a patch") };
    assert_eq!(body.map(|b| b.0), Some("First".to_string()));
    fill_lies(&h, [20.0, 0.0], [40.0, 10.0], "stitched");
}
