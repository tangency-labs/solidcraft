//! Tests for `inspect.hole_stacks`: holes that line up through touching bodies. The expected
//! values are derived by hand from each fixture's geometry.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 40 x 30 plate from z0, `t` thick, as its own body, with a through hole of `d` at (x, y).
fn plate(s: &mut Session, name: &str, z0: f64, t: f64, hole: Option<(f64, f64, f64)>) {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": t, "corner": [0, 0, z0], "operation": "new", "body_name": name}));
    if let Some((x, y, d)) = hole {
        run(s, "solid.hole", json!({"position": [x, y, z0 + t], "diameter": d, "depth": t}));
    }
}

/// A plate like [`plate`] whose through hole of Ø`d` at (x, y) has a 90° countersink of Ø`cs`
/// on its top face.
fn countersunk_plate(s: &mut Session, name: &str, z0: f64, t: f64, (x, y, d): (f64, f64, f64), cs: f64) {
    run(s, "solid.box", json!({"length": 40, "width": 30, "height": t, "corner": [0, 0, z0], "operation": "new", "body_name": name}));
    run(
        s,
        "solid.hole",
        json!({"position": [x, y, z0 + t], "diameter": d, "depth": t, "type": "countersink", "cs_diameter": cs, "cs_angle": "90 deg"}),
    );
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn three_plates_with_coaxial_holes_are_one_stack() {
    let mut s = crate::session();
    plate(&mut s, "Bottom", 0.0, 2.0, Some((20.0, 15.0, 5.2)));
    plate(&mut s, "Middle", 2.0, 3.0, Some((20.0, 15.0, 5.2)));
    plate(&mut s, "Top", 5.0, 2.0, Some((20.0, 15.0, 5.2)));

    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    let stacks = r["stacks"].as_array().cloned().unwrap_or_default();
    assert_eq!(stacks.len(), 1, "{r}");
    let st = &stacks[0];
    assert!(close(st["grip_mm"].as_f64().unwrap_or(0.0), 7.0), "{st}");
    // From the top down: −z, starting on the top plate's top face at the hole's centre.
    assert_eq!(st["axis"], json!([0.0, 0.0, -1.0]), "{st}");
    let start: Vec<f64> = st["start"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    assert!(close(start[0], 20.0) && close(start[1], 15.0) && close(start[2], 7.0), "{st}");
    let layers = st["layers"].as_array().cloned().unwrap_or_default();
    let names: Vec<&str> = layers.iter().filter_map(|l| l["body"].as_str()).collect();
    assert_eq!(names, ["Top", "Middle", "Bottom"], "{st}");
    let t: Vec<(f64, f64)> = layers.iter().map(|l| (l["t"][0].as_f64().unwrap_or(-1.0), l["t"][1].as_f64().unwrap_or(-1.0))).collect();
    assert!(close(t[0].0, 0.0) && close(t[0].1, 2.0) && close(t[1].1, 5.0) && close(t[2].1, 7.0), "{t:?}");
    assert!(layers.iter().all(|l| close(l["d_mm"].as_f64().unwrap_or(0.0), 5.2)), "{st}");
    assert_eq!(r["lone"], json!([]), "{r}");
    // A diameter range that leaves the holes out finds nothing; one that takes them in finds them.
    let none = run(&mut s, "inspect.hole_stacks", json!({"diameters": [[6, 7]]}));
    assert_eq!((none["stacks"].as_array().map(Vec::len), none["lone"].as_array().map(Vec::len)), (Some(0), Some(0)), "{none}");
    let some = run(&mut s, "inspect.hole_stacks", json!({"diameters": [[5, 5.5]], "bodies": ["Top", "Middle"]}));
    let grip = some["stacks"][0]["grip_mm"].as_f64().unwrap_or(0.0);
    assert!(close(grip, 5.0), "{some}");
}

#[test]
fn a_hole_offset_by_two_tenths_is_no_stack() {
    let mut s = crate::session();
    plate(&mut s, "Lower", 0.0, 2.0, Some((20.0, 15.0, 5.0)));
    plate(&mut s, "Upper", 2.0, 2.0, Some((20.2, 15.0, 5.0)));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["stacks"], json!([]), "{r}");
    assert_eq!(r["lone"].as_array().map(Vec::len), Some(2), "{r}");
    // A looser tolerance lines them up.
    let loose = run(&mut s, "inspect.hole_stacks", json!({"axis_tolerance": 0.3}));
    assert_eq!(loose["stacks"].as_array().map(Vec::len), Some(1), "{loose}");
}

#[test]
fn a_round_hole_over_a_slot_is_a_stack() {
    let mut s = crate::session();
    plate(&mut s, "Slotted", 0.0, 3.0, None);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 3}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [14, 15], "p1": [26, 15], "width": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 3, "direction": "negative", "operation": "cut"}));
    // The round hole sits off the slot's centre, over one part of its length.
    plate(&mut s, "Plate", 3.0, 2.0, Some((22.0, 15.0, 6.0)));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    let layers = r["stacks"][0]["layers"].as_array().cloned().unwrap_or_default();
    assert_eq!(layers.len(), 2, "{r}");
    assert!(close(r["stacks"][0]["grip_mm"].as_f64().unwrap_or(0.0), 5.0), "{r}");
    let slot = &layers[1];
    assert_eq!(slot["body"], "Slotted", "{r}");
    assert!(close(slot["d_mm"].as_f64().unwrap_or(0.0), 6.0) && close(slot["slot"]["length_mm"].as_f64().unwrap_or(0.0), 12.0), "{slot}");
    assert!(close(slot["slot"]["along"][0].as_f64().unwrap_or(0.0).abs(), 1.0), "{slot}");
    // Without slots the round hole is alone.
    let r = run(&mut s, "inspect.hole_stacks", json!({"slots": false}));
    assert_eq!((r["stacks"].as_array().map(Vec::len), r["lone"].as_array().map(Vec::len)), (Some(0), Some(1)), "{r}");
}

#[test]
fn a_slot_over_the_same_slot_is_a_stack() {
    let mut s = crate::session();
    for (name, z0) in [("Lower", 0.0), ("Upper", 2.0)] {
        plate(&mut s, name, z0, 2.0, None);
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z0 + 2.0}));
        run(&mut s, "sketch.slot.overall", json!({"p0": [16, 15], "p1": [24, 15], "width": 5}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 2, "direction": "negative", "operation": "cut", "targets": [name]}));
    }
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    let st = &r["stacks"][0];
    assert_eq!((r["stacks"].as_array().map(Vec::len), r["lone"].clone()), (Some(1), json!([])), "{r}");
    assert!(close(st["grip_mm"].as_f64().unwrap_or(0.0), 4.0), "{st}");
    // The axis through the slots' middle, each layer with its slot.
    assert!(close(st["start"][0].as_f64().unwrap_or(0.0), 20.0) && close(st["start"][1].as_f64().unwrap_or(0.0), 15.0), "{st}");
    assert!(st["layers"].as_array().into_iter().flatten().all(|l| close(l["slot"]["length_mm"].as_f64().unwrap_or(0.0), 8.0)), "{st}");
}

#[test]
fn a_hole_in_one_plate_is_lone() {
    let mut s = crate::session();
    plate(&mut s, "Plate", 0.0, 4.0, Some((10.0, 10.0, 4.2)));
    // A plate on top without a hole: no stack either.
    plate(&mut s, "Cover", 4.0, 2.0, None);
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["stacks"], json!([]), "{r}");
    let lone = r["lone"].as_array().cloned().unwrap_or_default();
    assert_eq!(lone.len(), 1, "{r}");
    assert_eq!(lone[0]["body"], "Plate");
    assert!(close(lone[0]["d_mm"].as_f64().unwrap_or(0.0), 4.2) && close(lone[0]["depth_mm"].as_f64().unwrap_or(0.0), 4.0), "{r}");
    let at: Vec<f64> = lone[0]["at"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    assert!(close(at[0], 10.0) && close(at[1], 10.0) && close(at[2], 4.0), "{r}");
}

/// A hole a keyway interrupts is a lone hole, and so is one that breaks out of the plate's edge
/// but keeps more than half a turn of wall and 0.1 rad more (at x = 1.5 the edge cuts the Ø4 wall
/// where cos = -3/4, leaving 277 degrees). A half hole on the far edge is a notch, not a hole.
#[test]
fn a_keyway_hole_and_an_edge_breakout_are_lone_but_a_notch_is_not() {
    let mut s = crate::session();
    plate(&mut s, "Plate", 0.0, 4.0, None);
    for x in [20.0, 1.5, 40.0] {
        run(&mut s, "solid.cylinder", json!({"base": [x, 15, -1], "radius": 2, "height": 6, "axis": "Z", "operation": "cut", "targets": ["Plate"]}));
    }
    run(&mut s, "solid.box", json!({"corner": [19.5, 15, -1], "length": 1, "width": 4, "height": 6, "operation": "cut", "targets": ["Plate"]}));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    let lone = r["lone"].as_array().cloned().unwrap_or_default();
    assert_eq!(lone.len(), 2, "{r}");
    for x in [20.0, 1.5] {
        assert!(
            lone.iter().any(|h| close(h["at"][0].as_f64().unwrap_or(0.0), x) && close(h["d_mm"].as_f64().unwrap_or(0.0), 4.0)),
            "no Ø4 at x = {x}: {r}"
        );
    }
}

#[test]
fn a_blind_hole_is_lone_with_its_depth() {
    let mut s = crate::session();
    plate(&mut s, "Plate", 0.0, 4.0, None);
    run(&mut s, "solid.hole", json!({"position": [10.0, 10.0, 4.0], "diameter": 4.2, "depth": 2.5}));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["stacks"], json!([]), "{r}");
    let lone = r["lone"].as_array().cloned().unwrap_or_default();
    assert_eq!(lone.len(), 1, "{r}");
    assert!(close(lone[0]["depth_mm"].as_f64().unwrap_or(0.0), 2.5), "{r}");
}

#[test]
fn a_solid_cylinder_is_not_a_hole() {
    // A pin: its cylindrical wall faces the material inside it, so it is no bore.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 2.5, "height": 10, "body_name": "Pin"}));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!((r["stacks"].clone(), r["lone"].clone()), (json!([]), json!([])), "{r}");
}

#[test]
fn plates_apart_are_no_stack_and_bad_params_are_refused() {
    let mut s = crate::session();
    plate(&mut s, "A", 0.0, 2.0, Some((20.0, 15.0, 5.0)));
    plate(&mut s, "B", 2.5, 2.0, Some((20.0, 15.0, 5.0)));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["stacks"], json!([]), "{r}");
    let r = run(&mut s, "inspect.hole_stacks", json!({"touching": 0.6}));
    assert!(close(r["stacks"][0]["grip_mm"].as_f64().unwrap_or(0.0), 4.5), "{r}");
    for bad in
        [json!({"touching": -1}), json!({"diameters": [[5, 2]]}), json!({"diameters": 3}), json!({"slots": "yes"}), json!({"bodies": ["Nope"]})]
    {
        assert!(s.execute("inspect.hole_stacks", &bad).is_err(), "{bad}");
    }
}

#[test]
fn holes_on_a_nearly_diagonal_axis_are_one_stack() {
    // Two rings on a 45° axis, each drawn along its own axis a hair to either side of 45°, so
    // the two hole axes come out of the kernel pointing opposite ways.
    let mut s = crate::session();
    let k = std::f64::consts::FRAC_1_SQRT_2;
    for (name, axis, at) in [("A", [1.0, 0.0, -1.00001], 0.0), ("B", [1.00001, 0.0, -1.0], 1.5)] {
        let base = [at * k, 0.0, -at * k];
        run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 1.5, "base": base, "axis": axis, "body_name": name}));
        let tool = format!("{name}_hole");
        let hb = [base[0] - k, 0.0, base[2] + k];
        run(&mut s, "solid.cylinder", json!({"radius": 1.7, "height": 3.5, "base": hb, "axis": axis, "body_name": tool}));
        run(&mut s, "solid.combine", json!({"target": name, "tools": [tool], "operation": "cut"}));
    }
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!((r["stacks"].as_array().map(Vec::len), r["lone"].clone()), (Some(1), json!([])), "{r}");
    assert!(close(r["stacks"][0]["grip_mm"].as_f64().unwrap_or(0.0), 3.0), "{r}");
}

#[test]
fn placed_standard_parts_are_no_layers() {
    let mut s = crate::session();
    plate(&mut s, "Lower", 0.0, 2.0, Some((20.0, 15.0, 6.4)));
    plate(&mut s, "Upper", 2.0, 2.0, Some((20.0, 15.0, 6.4)));
    // A washer lying on the top plate over the hole: its hole lines up but it is a part.
    run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "point": [20, 15, 4]}));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["stacks"][0]["layers"].as_array().map(Vec::len), Some(2), "{r}");
    assert_eq!(r["lone"], json!([]), "{r}");
}

#[test]
fn a_folded_part_drilled_through_both_flanges_makes_a_stack_at_each() {
    // A channel whose two upright flanges are drilled together, one hole through both, with a
    // plate outside each flange: two stacks, one at each flange, none across the channel.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 25, "corner": [0, 0, 0], "operation": "new", "body_name": "Channel"}));
    run(&mut s, "solid.box", json!({"length": 57, "width": 30, "height": 23.5, "corner": [1.5, 0, 1.5], "operation": "cut", "targets": ["Channel"]}));
    run(&mut s, "solid.box", json!({"length": 1.5, "width": 30, "height": 25, "corner": [-1.5, 0, 0], "operation": "new", "body_name": "Left"}));
    run(&mut s, "solid.box", json!({"length": 1.5, "width": 30, "height": 25, "corner": [60, 0, 0], "operation": "new", "body_name": "Right"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius": 2.1, "height": 80, "base": [-10, 15, 15], "axis": [1, 0, 0], "operation": "cut", "targets": ["Channel", "Left", "Right"]}),
    );
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    let mut stacks: Vec<(f64, Vec<String>)> = r["stacks"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|st| {
                    let names = st["layers"]
                        .as_array()
                        .map(|l| l.iter().filter_map(|x| x["body"].as_str().map(str::to_string)).collect())
                        .unwrap_or_default();
                    (st["grip_mm"].as_f64().unwrap_or(0.0), names)
                })
                .collect()
        })
        .unwrap_or_default();
    for st in &mut stacks {
        st.1.sort();
    }
    stacks.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(stacks, [(3.0, vec!["Channel".to_string(), "Left".to_string()]), (3.0, vec!["Channel".to_string(), "Right".to_string()])], "{r}");
}

#[test]
fn two_components_placed_as_occurrences_form_a_stack_across_components() {
    // The assembly case: the two plates are one component placed twice, and the holes line up
    // through the two placements.
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Plate"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 2}));
    run(&mut s, "solid.hole", json!({"position": [20, 15, 2], "diameter": 5, "depth": 2}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [0, 0, 2]}));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!((r["stacks"].as_array().map(Vec::len), r["lone"].clone()), (Some(1), json!([])), "{r}");
    let st = &r["stacks"][0];
    assert!(close(st["grip_mm"].as_f64().unwrap_or(0.0), 4.0), "{st}");
    assert_eq!(st["layers"].as_array().map(Vec::len), Some(2), "{st}");
}

#[test]
fn a_countersunk_top_plate_counts_its_whole_thickness_in_the_grip() {
    // 2 + 2 mm, Ø5 through both, a Ø8 x 90° countersink (1.5 mm deep) on top: the grip runs
    // from the top plate's top face, not from where its cylinder starts.
    let mut s = crate::session();
    plate(&mut s, "Bottom", 0.0, 2.0, Some((20.0, 15.0, 5.0)));
    countersunk_plate(&mut s, "Top", 2.0, 2.0, (20.0, 15.0, 5.0), 8.0);
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!((r["stacks"].as_array().map(Vec::len), r["lone"].clone()), (Some(1), json!([])), "{r}");
    let st = &r["stacks"][0];
    assert!(close(st["grip_mm"].as_f64().unwrap_or(0.0), 4.0), "{st}");
    assert!(close(st["start"][2].as_f64().unwrap_or(0.0), 4.0), "{st}");
    let top = &st["layers"][0];
    assert_eq!(top["body"], "Top", "{st}");
    assert!(close(top["t"][0].as_f64().unwrap_or(-1.0), 0.0) && close(top["t"][1].as_f64().unwrap_or(-1.0), 2.0), "{st}");
    assert!(close(top["d_mm"].as_f64().unwrap_or(0.0), 5.0), "the narrowest opening, not the countersink: {st}");
}

#[test]
fn a_countersink_on_a_mating_face_does_not_split_the_stack() {
    // 2 / 3 / 2 mm, the middle hole countersunk on top (under the top plate): the countersink's
    // cone closes the gap it would otherwise leave between the top and middle walls.
    let mut s = crate::session();
    plate(&mut s, "Bottom", 0.0, 2.0, Some((20.0, 15.0, 5.0)));
    countersunk_plate(&mut s, "Middle", 2.0, 3.0, (20.0, 15.0, 5.0), 8.0);
    plate(&mut s, "Top", 5.0, 2.0, Some((20.0, 15.0, 5.0)));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!((r["stacks"].as_array().map(Vec::len), r["lone"].clone()), (Some(1), json!([])), "{r}");
    let st = &r["stacks"][0];
    assert!(close(st["grip_mm"].as_f64().unwrap_or(0.0), 7.0), "{st}");
    let names: Vec<&str> = st["layers"].as_array().into_iter().flatten().filter_map(|l| l["body"].as_str()).collect();
    assert_eq!(names, ["Top", "Middle", "Bottom"], "{st}");
}

#[test]
fn a_hole_near_a_sheet_metal_bend_is_still_a_bore() {
    // The assembly case the command is for: a sheet part, a hole near its bend.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[50, 0, 2.5]], "height": 15}));
    // One hole 10 mm from the bend line, one far from it; nearer than that, the sheet
    // model itself refuses the hole (its wall would cross the bend).
    run(&mut s, "solid.hole", json!({"position": [50, 10, 2.5], "diameter": 5, "depth": 2.5}));
    run(&mut s, "solid.hole", json!({"position": [50, 45, 2.5], "diameter": 5, "depth": 2.5}));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    let lone = r["lone"].as_array().cloned().unwrap_or_default();
    assert_eq!(lone.len(), 2, "{r}");
    assert!(lone.iter().all(|h| close(h["d_mm"].as_f64().unwrap_or(0.0), 5.0)), "{r}");
    assert!(lone.iter().all(|h| h["slot"].is_null()), "two round holes, not one long slot: {r}");
}

/// A mesh body has no exact faces to read holes from. It was left out of the answer without a
/// word, so a plate imported as a mesh read as a plate without holes; it is listed under
/// `unchecked` with why, as Hole Table's `inspect.holes` lists it, and the other bodies' holes
/// are found as before.
#[test]
fn a_mesh_body_is_listed_as_not_checked() {
    let dir = std::env::temp_dir().join(format!("solidcraft-hole-stacks-mesh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("plate.stl");
    let mut part = crate::session();
    plate(&mut part, "Holed", 0.0, 3.0, Some((20.0, 15.0, 5.0)));
    run(&mut part, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");
    plate(&mut s, "Solid", 10.0, 3.0, Some((20.0, 15.0, 5.0)));
    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["unchecked"], json!([{"body": mesh, "reason": "mesh body: not checked"}]), "{r}");
    let lone = r["lone"].as_array().cloned().unwrap_or_default();
    assert_eq!(lone.len(), 1, "{r}");
    assert_eq!(lone[0]["body"], "Solid", "{r}");
    let named = run(&mut s, "inspect.hole_stacks", json!({"bodies": [mesh]}));
    assert_eq!(named["unchecked"][0]["body"], json!(mesh), "{named}");
    let solid = run(&mut s, "inspect.hole_stacks", json!({"bodies": ["Solid"]}));
    assert_eq!(solid["unchecked"], json!([]), "{solid}");
}

/// A modelled thread's groove leaves the tapped hole's faces only strips of its wall; the hole is
/// still one bore of its whole depth, under the plate it lines up with.
#[test]
fn a_plate_over_a_modelled_tapped_hole_is_one_stack() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "solid.hole", json!({"position": [15, 10, 20], "diameter": 6.8, "depth": 12, "thread": "M8", "modeled": true}));
    run(&mut s, "solid.box", json!({"length": 30, "width": 20, "height": 5, "corner": [0, 0, 20], "operation": "new", "body_name": "Cover"}));
    run(&mut s, "solid.hole", json!({"position": [15, 10, 25], "diameter": 9, "participants": ["Cover"]}));

    let r = run(&mut s, "inspect.hole_stacks", json!({}));
    assert_eq!(r["lone"], json!([]), "{r}");
    let st = &r["stacks"][0];
    assert!(close(st["grip_mm"].as_f64().unwrap_or(0.0), 17.0), "{r}");
    let layers = st["layers"].as_array().cloned().unwrap_or_default();
    assert_eq!(layers.len(), 2, "{r}");
    assert_eq!((&layers[0]["body"], &layers[1]["body"]), (&json!("Cover"), &json!("Block")), "{r}");
    assert!(close(layers[1]["t"][0].as_f64().unwrap_or(0.0), 5.0) && close(layers[1]["t"][1].as_f64().unwrap_or(0.0), 17.0), "{r}");
}
