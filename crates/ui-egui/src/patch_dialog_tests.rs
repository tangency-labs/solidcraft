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

/// Picking the four sides of a skew quad fills the quad, not the triangle that shares one side of
/// it; three of them, which close no loop, are refused, not filled with the triangle (#45598).
#[test]
fn the_picked_curves_of_a_3d_sketch_fill_their_own_loop() {
    let mut h = Harness::new();
    h.app.run("sketch.create3d", json!({"name": "S"})).unwrap();
    let quad = json!([[0, 0, 0], [30, 0, 8], [30, 30, 0], [0, 30, 8], [0, 0, 0]]);
    let made = h.app.run("sketch.line3d", json!({"points": quad})).unwrap();
    h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [15, -20, 15], [30, 0, 8]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    let sides: Vec<String> = serde_json::from_value(made["created"]["wires"].clone()).unwrap();
    h.app.start("surface.patch");
    *picks(&mut h) = sides.iter().map(|id| crate::selection::curve_pick(id, sketch, None)).collect();
    let mut sorted = sides.clone();
    sorted.sort_unstable();
    let new = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!((&new[0].1["curves_3d"], &new[0].1["profiles_3d"]), (&json!([sorted]), &Value::Null), "{new:?}");
    picks(&mut h).truncate(3);
    let refused = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(refused.contains("close no loop"), "{refused}");
    *picks(&mut h) = sides.iter().map(|id| crate::selection::curve_pick(id, sketch, None)).collect();
    ok(&mut h);
    // Taken back into the dialog, it comes with its four curves and is left as it was.
    let before = shape(&mut h);
    let made = h.app.session.doc.features.last().unwrap().name.clone();
    edit(&mut h, &made);
    assert_eq!(picks(&mut h).len(), 4);
    ok(&mut h);
    assert_eq!(shape(&mut h), before);
}

/// Picking the three sides of one half of a split square fills that half, not also the other one
/// across the diagonal they share (#45598).
#[test]
fn all_the_sides_of_a_listed_loop_fill_it_alone() {
    let mut h = Harness::new();
    h.app.run("sketch.create3d", json!({"name": "S"})).unwrap();
    let half = h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [20, 0, 0], [20, 20, 0], [0, 0, 0]]})).unwrap();
    h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [0, 20, 0], [20, 20, 0]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    let sides: Vec<String> = serde_json::from_value(half["created"]["wires"].clone()).unwrap();
    h.app.start("surface.patch");
    *picks(&mut h) = sides.iter().map(|id| crate::selection::curve_pick(id, sketch, None)).collect();
    let new = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(new[0].1["profiles_3d"].as_array().map(Vec::len), Some(1), "{new:?}");
}
