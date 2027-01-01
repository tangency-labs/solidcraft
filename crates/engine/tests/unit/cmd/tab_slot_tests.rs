use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn volume(s: &Session, name: &str) -> f64 {
    let st = s.model.state();
    solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().volume
}

/// Fixture F (design 16): Bottom 160 x 100 x 6, Wall 120 x 6 x 60 standing on it.
fn fixture_f() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Bottom", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [20, 30, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall", "operation": "new"}));
    s
}

fn tab_slot(s: &mut Session, extra: Value) -> Result<Value, crate::EngineError> {
    let mut p = json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "count": 3, "tab_width": 20, "end_distance": 10, "name": "Joints"});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    s.execute("solid.tab_slot", &p)
}

#[test]
fn a_tab_slot_cuts_fixture_f() {
    let mut s = fixture_f();
    let reply = tab_slot(&mut s, json!({})).unwrap();
    assert_eq!(reply["name"], "Joints", "{reply}");
    assert!((volume(&s, "Wall") - 45_360.0).abs() < 1e-3, "{reply}");
    assert!((volume(&s, "Bottom") - 93_745.68).abs() < 1e-3, "{reply}");
    assert_eq!(reply["tabs"], 3, "{reply}");
    assert_eq!(reply["slots"], 3, "{reply}");
    assert_eq!(reply["plate_joints"][0]["tab_plate"], "Wall", "{reply}");
    assert_eq!(reply["plate_joints"][0]["slot_plate"], "Bottom", "{reply}");
    assert_eq!(reply["skipped"], json!([]), "{reply}");
    assert_eq!(reply["tool_faces"].as_array().map(Vec::len), Some(2), "{reply}");
    // The feature stores the clearance written out and keys its picks.
    let f = s.doc.features.last().unwrap();
    let solidcraft_doc::FeatureKind::TabSlot { tab_plates, slot_plates, next_plate_key, clearance, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!((tab_plates[0].key, slot_plates[0].key, *next_plate_key), (Some(1), Some(2), 3));
    assert_eq!(clearance.to_string(), "0.1 mm");
}

#[test]
fn a_width_jitter_is_seeded_and_the_slots_follow_the_tabs() {
    let vol = |extra: Value| {
        let mut s = fixture_f();
        tab_slot(&mut s, extra).unwrap();
        (volume(&s, "Wall"), volume(&s, "Bottom"))
    };
    let plain = vol(json!({}));
    let a = vol(json!({"width_jitter": 4, "seed": 5}));
    assert_eq!(a, vol(json!({"width_jitter": 4, "seed": 5})));
    assert_ne!(a, vol(json!({"width_jitter": 4, "seed": 6})));
    assert_ne!(a, plain);
    // Tabs gained and slots lost are the same widths: 6 thick tab plate x 6 deep slots, with the
    // clearance each side of the slot.
    let width_gain = (a.0 - plain.0) / 36.0;
    let slot_loss = (plain.1 - a.1) / (6.2 * 6.0);
    assert!((width_gain - slot_loss).abs() < 1e-6, "{width_gain} {slot_loss}");
    let mut s = fixture_f();
    for (extra, words) in [(json!({"seed": 1.5}), "seed"), (json!({"width_jitter": -1}), "width_jitter")] {
        let e = tab_slot(&mut s, extra).unwrap_err().to_string();
        assert!(e.contains(words), "{e}");
    }
}

/// Two identical joints in one feature (the same plate sizes, other plate keys) draw other
/// widths: the joint seed mixes in each pair's plate keys, so the twin walls' tabs differ.
#[test]
fn two_identical_joints_in_one_feature_get_different_widths() {
    let mut s = fixture_f();
    run(&mut s, "solid.box", json!({"corner": [20, 60, 6], "length": 120, "width": 6, "height": 60, "body_name": "Twin", "operation": "new"}));
    let n = (volume(&s, "Wall"), volume(&s, "Twin"));
    assert!((n.0 - n.1).abs() < 1e-6);
    tab_slot(&mut s, json!({"tab_plates": ["Wall", "Twin"], "width_jitter": 4, "seed": 5})).unwrap();
    let gain = (volume(&s, "Wall") - n.0, volume(&s, "Twin") - n.1);
    assert!(gain.0 > 0.0 && gain.1 > 0.0, "{gain:?}");
    assert!((gain.0 - gain.1).abs() > 1e-6, "the twin joints drew the same widths: {gain:?}");
}

#[test]
fn a_thickness_clearance_widens_the_slots_across_only() {
    let mut s = fixture_f();
    tab_slot(&mut s, json!({"thickness_clearance": 0.4})).unwrap();
    // Three 20 x 6 tabs: the tabs are unchanged, each slot is 20.2 x 6.8 through the 6 thick
    // Bottom (clearance 0.1 along, 0.4 across): 96000 - 3 x 20.2 x 6.8 x 6.
    assert!((volume(&s, "Wall") - 45_360.0).abs() < 1e-3);
    assert!((volume(&s, "Bottom") - 93_527.52).abs() < 1e-3, "{}", volume(&s, "Bottom"));
    let mut s = fixture_f();
    let e = tab_slot(&mut s, json!({"thickness_clearance": -0.1})).unwrap_err().to_string();
    assert!(e.contains("thickness_clearance"), "{e}");
}

#[test]
fn a_tip_chamfer_trims_the_tabs_and_not_the_slots() {
    let mut s = fixture_f();
    tab_slot(&mut s, json!({"tip_chamfer": 2})).unwrap();
    // Three 20 x 6 tabs lose two 2 x 2 triangles each over the 6 deep plate: 3 x 24.
    assert!((volume(&s, "Wall") - (45_360.0 - 72.0)).abs() < 1e-3);
    assert!((volume(&s, "Bottom") - 93_745.68).abs() < 1e-3);
    let mut s = fixture_f();
    for (extra, words) in [(json!({"tip_chamfer": -1}), "tip_chamfer"), (json!({"tip_chamfer": 10}), "half the tab width")] {
        let e = tab_slot(&mut s, extra).unwrap_err().to_string();
        assert!(e.contains(words), "{e}");
    }
}

#[test]
fn a_tab_slot_refuses_what_cannot_be_cut() {
    let mut s = fixture_f();
    let n = s.doc.features.len();
    for (extra, words) in [
        (json!({"tab_plates": []}), "Pick the plates"),
        (json!({"tab_plates": ["Wall", "Wall"]}), "Wall is picked twice as a tab plate"),
        (json!({"slot_plates": ["Bottom", "Wall"]}), "Wall is both a tab plate and a slot plate"),
        (json!({"tab_plates": ["Nothing"]}), "no body named Nothing"),
        (json!({"spacing": 30}), "not both"),
        (json!({"count": 0}), "count"),
        (json!({"count": 101}), "count"),
        (json!({"tab_width": 0}), "tab_width"),
        (json!({"clearance": -1}), "clearance"),
        (json!({"end_distance": 200000}), "end_distance"),
        (json!({"tab_plates": [[1, 2, 3]]}), "a plate is a body name"),
        (json!({"tab_plates": [{"body": "Wall", "near": "x"}]}), "near"),
    ] {
        let e = tab_slot(&mut s, extra.clone()).expect_err(&extra.to_string()).to_string();
        assert!(e.contains(words), "{extra}: {e}");
    }
    assert_eq!(s.doc.features.len(), n, "a refused command added a feature");
}

#[test]
fn a_tab_slot_with_every_pair_skipped_fails_no_plate_joint() {
    let mut s = fixture_f();
    // Far stands 4 mm above Bottom: it meets no slot plate.
    run(&mut s, "solid.box", json!({"corner": [20, 30, 10], "length": 120, "width": 6, "height": 60, "body_name": "Far", "operation": "new"}));
    let n = s.doc.features.len();
    let (wall, bottom) = (volume(&s, "Wall"), volume(&s, "Bottom"));
    let e = tab_slot(&mut s, json!({"tab_plates": ["Far"]})).expect_err("every pair skipped").to_string();
    assert!(e.contains("no_plate_joint"), "{e}");
    assert_eq!(s.doc.features.len(), n, "a failed tab and slot was added: {e}");
    assert!((volume(&s, "Wall") - wall).abs() < 1e-6 && (volume(&s, "Bottom") - bottom).abs() < 1e-6, "{e}");
}

#[test]
fn editing_optional_tab_inputs_keeps_each_parameter_on_its_dimension() {
    let mut s = fixture_f();
    run(&mut s, "solid.tab_slot", json!({"tab_plates": ["Wall"], "slot_plates": ["Bottom"], "tip_chamfer": 1, "name": "Joints"}));
    let names = |s: &Session| s.doc.find_feature("Joints").unwrap().param_names.clone();
    let original = names(&s);
    let [clearance, chamfer] = original.as_slice() else { panic!("expected clearance and tip chamfer, got {original:?}") };
    run(&mut s, "parameters.add", json!({"name": "slot_room", "expression": format!("{clearance} * 2")}));

    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"count": 2}}));
    let with_count = names(&s);
    assert_eq!(with_count.get(1..), Some(original.as_slice()));
    let count = &with_count[0];
    assert!(!count.is_empty() && !original.contains(count));
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "slot_room"}))["value"], 0.2);

    // Replace Count in the same edit. Its name must not move to the new input either.
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"count": null, "thickness_clearance": 0.2}}));
    let replaced = names(&s);
    assert_eq!((&replaced[0], &replaced[2]), (clearance, chamfer));
    assert!(!replaced[1].is_empty() && !with_count.contains(&replaced[1]));
    run(&mut s, "parameters.change", json!({"name": clearance, "expression": "0.3 mm"}));
    assert_eq!(run(&mut s, "expr.evaluate", json!({"expression": "slot_room"}))["value"], 0.6);
}

#[test]
fn a_tab_slot_edit_is_checked_against_the_model_before_it() {
    let mut s = fixture_f();
    tab_slot(&mut s, json!({})).unwrap();
    for (set, words) in [
        (json!({"count": 0}), "count"),
        (json!({"count": 2, "spacing": 30}), "not both"),
        (json!({"tab_width": 0}), "tab_width"),
        (json!({"tab_plates": [{"key": 1, "body": "Nothing"}]}), "no body named Nothing"),
        (json!({"slot_plates": [{"key": 2, "body": "Wall"}]}), "Wall is both a tab plate and a slot plate"),
    ] {
        let e = s.execute("timeline.edit", &json!({"feature": "Joints", "set": set.clone()})).expect_err(&set.to_string()).to_string();
        assert!(e.contains(words), "{set}: {e}");
        let f = s.doc.features.last().unwrap();
        let solidcraft_doc::FeatureKind::TabSlot { count, .. } = &f.kind else { panic!("{:?}", f.kind) };
        assert_eq!(count.as_ref().map(ToString::to_string).as_deref(), Some("3"), "{set}: a refused edit changed the feature");
    }
    // A good edit recomputes: two tabs of 20 x 6 x 6 on the 120 x 6 x 60 wall.
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"count": 2}}));
    assert!((volume(&s, "Wall") - 44_640.0).abs() < 1e-3, "{}", volume(&s, "Wall"));
}

#[test]
fn a_tab_slot_near_point_lands_in_the_plates_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 100, "height": 6, "body_name": "Bottom", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [20, 30, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall", "operation": "new"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    // The wall's foot, picked where it is shown: world (130, 33, 6).
    let reply = tab_slot(&mut s, json!({"tab_plates": [{"body": "Wall", "near": [130, 33, 6]}]})).unwrap();
    assert_eq!(reply["tabs"], 3, "{reply}");
    let f = s.doc.features.last().unwrap();
    let kind = serde_json::to_value(&f.kind).unwrap();
    let near = crate::params::vec3(&kind["tab_plates"][0]["near"]).unwrap_or_else(|| panic!("{kind}"));
    assert!((near.x - 80.0).abs() < 1e-6 && (near.y - 33.0).abs() < 1e-6 && (near.z - 6.0).abs() < 1e-6, "{kind}");
    assert!((volume(&s, "Wall") - 45_360.0).abs() < 1e-3, "{reply}");
}

#[test]
fn a_plate_added_by_timeline_edit_gets_a_fresh_key() {
    let mut s = fixture_f();
    run(&mut s, "solid.box", json!({"corner": [20, 70, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall2", "operation": "new"}));
    tab_slot(&mut s, json!({})).unwrap();
    let keys = |s: &Session| {
        let f = s.doc.features.last().unwrap();
        let solidcraft_doc::FeatureKind::TabSlot { tab_plates, slot_plates, next_plate_key, .. } = &f.kind else { panic!("{:?}", f.kind) };
        (tab_plates.iter().chain(slot_plates).map(|p| p.key).collect::<Vec<_>>(), *next_plate_key)
    };
    assert_eq!(keys(&s), (vec![Some(1), Some(2)], 3));
    let wall = json!({"key": 1, "body": "Wall"});
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"tab_plates": [wall.clone(), {"body": "Wall2"}]}}));
    assert_eq!(keys(&s), (vec![Some(1), Some(3), Some(2)], 4));
    assert!((volume(&s, "Wall2") - 45_360.0).abs() < 1e-3, "{}", volume(&s, "Wall2"));
    // A plate taken out and put back is a new pick: its old key is not handed out again.
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"tab_plates": [wall.clone()]}}));
    run(&mut s, "timeline.edit", json!({"feature": "Joints", "set": {"tab_plates": [wall, {"body": "Wall2"}]}}));
    assert_eq!(keys(&s), (vec![Some(1), Some(4), Some(2)], 5));
}

#[test]
fn a_sheet_convert_of_a_plate_before_the_tab_slot_skips_its_pairs() {
    let mut s = fixture_f();
    tab_slot(&mut s, json!({})).unwrap();
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    run(&mut s, "sheet.convert", json!({"body": "Bottom", "face": [80, 50, 0]}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    let id = s.doc.features.iter().find(|f| f.name == "Joints").map(|f| f.id).unwrap();
    let error = s.model.result(id).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("Bottom is sheet metal") && error.contains("no_plate_joint"), "{error}");
}

/// Edit Feature redefines the feature with each plate's stored key and `next_plate_key`: the keys
/// stay, a new plate gets a fresh one, and a key given twice is refused.
#[test]
fn a_tab_slot_redefined_with_its_keys_keeps_them() {
    let mut s = fixture_f();
    run(&mut s, "solid.box", json!({"corner": [20, 70, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall2", "operation": "new"}));
    tab_slot(&mut s, json!({})).unwrap();
    let keys = |s: &Session| {
        let f = s.doc.features.last().unwrap();
        let solidcraft_doc::FeatureKind::TabSlot { tab_plates, slot_plates, next_plate_key, .. } = &f.kind else { panic!("{:?}", f.kind) };
        (tab_plates.iter().chain(slot_plates).map(|p| p.key).collect::<Vec<_>>(), *next_plate_key)
    };
    let id = s.doc.features.last().unwrap().id;
    let params = json!({"tab_plates": [{"key": 2, "body": "Wall"}, "Wall2"], "slot_plates": [{"key": 1, "body": "Bottom"}], "next_plate_key": 7});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.tab_slot", "params": params}));
    assert_eq!(keys(&s), (vec![Some(2), Some(7), Some(1)], 8));
    let twice = json!({"tab_plates": [{"key": 1, "body": "Wall"}], "slot_plates": [{"key": 1, "body": "Bottom"}]});
    assert!(s.execute("solid.tab_slot", &twice).is_err());
}

/// A redefine that leaves `next_plate_key` out keeps the stored floor: after plate 3 is taken
/// out, a plate added by the redefine gets 4, not the retired 3.
#[test]
fn a_tab_slot_redefined_without_its_floor_keeps_it() {
    let mut s = fixture_f();
    run(&mut s, "solid.box", json!({"corner": [20, 70, 6], "length": 120, "width": 6, "height": 60, "body_name": "Wall2", "operation": "new"}));
    tab_slot(&mut s, json!({"tab_plates": ["Wall", "Wall2"]})).unwrap();
    let keys = |s: &Session| {
        let f = s.doc.features.last().unwrap();
        let solidcraft_doc::FeatureKind::TabSlot { tab_plates, slot_plates, next_plate_key, .. } = &f.kind else { panic!("{:?}", f.kind) };
        (tab_plates.iter().chain(slot_plates).map(|p| p.key).collect::<Vec<_>>(), *next_plate_key)
    };
    assert_eq!(keys(&s), (vec![Some(1), Some(2), Some(3)], 4));
    let id = s.doc.features.last().unwrap().id;
    let dropped = json!({"tab_plates": [{"key": 1, "body": "Wall"}], "slot_plates": [{"key": 3, "body": "Bottom"}]});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.tab_slot", "params": dropped}));
    assert_eq!(keys(&s), (vec![Some(1), Some(3)], 4));
    let back = json!({"tab_plates": [{"key": 1, "body": "Wall"}, "Wall2"], "slot_plates": [{"key": 3, "body": "Bottom"}]});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.tab_slot", "params": back}));
    assert_eq!(keys(&s), (vec![Some(1), Some(4), Some(3)], 5));
}

/// A tab plate that does not touch the slot plate is skipped `no_contact` with the distance in
/// its text (design 11, 11.6): a plate far away never fails the whole feature, and a plate 4 mm
/// above is named in the reply's `skipped` list, while Wall's joint is made.
#[test]
fn a_tab_slot_names_plates_that_do_not_meet_in_its_skipped_list() {
    let mut s = fixture_f();
    run(&mut s, "solid.box", json!({"corner": [20, 30, 10], "length": 120, "width": 6, "height": 60, "body_name": "Above", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [500, 500, 500], "length": 120, "width": 6, "height": 60, "body_name": "Far", "operation": "new"}));
    let reply = tab_slot(&mut s, json!({"tab_plates": ["Wall", "Above", "Far"]})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(reply["plate_joints"].as_array().map(Vec::len), Some(1), "{reply}");
    assert_eq!(reply["tabs"], 3, "{reply}");
    let skipped = reply["skipped"].as_array().cloned().unwrap_or_default();
    for (plate, apart) in [("Above", "4.00 mm apart"), ("Far", "mm apart")] {
        let j = skipped.iter().find(|j| j["tab_plate"] == plate).unwrap_or_else(|| panic!("{plate} not skipped: {reply}"));
        assert_eq!((j["slot_plate"].as_str(), j["reason"].as_str()), (Some("Bottom"), Some("no_contact")), "{reply}");
        assert!(j["detail"].as_str().is_some_and(|d| d.contains(apart)), "{reply}");
    }
}

/// A plate with a body offset is refused, not cut in its own geometry away from where it is
/// shown: by the command, and by the evaluation when the offset comes after the feature.
#[test]
fn a_tab_slot_refuses_a_plate_with_a_body_offset() {
    let mut shift = solidcraft_doc::IDENTITY;
    shift[3][2] = 5.0;
    let mut s = fixture_f();
    s.doc_mut().body_offsets.insert("Wall".into(), shift);
    let e = tab_slot(&mut s, json!({})).unwrap_err().to_string();
    assert!(e.contains("Wall has a body offset") && e.contains("offset_plate"), "{e}");
    let mut s = fixture_f();
    tab_slot(&mut s, json!({})).unwrap();
    s.doc_mut().body_offsets.insert("Bottom".into(), shift);
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    let id = s.doc.features.iter().find(|f| f.name == "Joints").map(|f| f.id).unwrap();
    let error = s.model.result(id).and_then(|r| r.error.clone()).unwrap_or_default();
    assert!(error.contains("Bottom has a body offset"), "{error}");
}

/// A 3 mm dogbone relief (relief design 8, fixture F): each of the 3 slots' 4 corners gains
/// r²(π/2 − 1) over Bottom's 6 mm, and each tab's 2 roots lose the same over Wall's 6 mm.
#[test]
fn a_dogbone_relief_cuts_the_slot_corners_and_the_tab_roots() {
    let mut s = fixture_f();
    let reply = tab_slot(&mut s, json!({"relief": "Dogbone", "bit_diameter": 3})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(reply["tabs"], 3, "{reply}");
    let corner = 2.25 * (std::f64::consts::FRAC_PI_2 - 1.0) * 6.0;
    assert!((volume(&s, "Bottom") - (93_745.68 - 12.0 * corner)).abs() < 1e-3, "{}", volume(&s, "Bottom"));
    assert!((volume(&s, "Wall") - (45_360.0 - 6.0 * corner)).abs() < 1e-3, "{}", volume(&s, "Wall"));
    let f = s.doc.features.last().unwrap();
    let solidcraft_doc::FeatureKind::TabSlot { relief, bit_diameter, relief_side, relief_tab_roots, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(*relief, Some(solidcraft_doc::TabSlotRelief::Dogbone));
    assert_eq!(bit_diameter.as_ref().map(ToString::to_string).as_deref(), Some("3"));
    assert_eq!((*relief_side, *relief_tab_roots), (None, None));
    // Without the roots only Bottom changes; `none` is the plain joint.
    let mut s = fixture_f();
    tab_slot(&mut s, json!({"relief": "dogbone", "bit_diameter": 3, "relief_tab_roots": false})).unwrap();
    assert!((volume(&s, "Wall") - 45_360.0).abs() < 1e-3, "{}", volume(&s, "Wall"));
    let mut s = fixture_f();
    tab_slot(&mut s, json!({"relief": "none"})).unwrap();
    assert!((volume(&s, "Bottom") - 93_745.68).abs() < 1e-3, "{}", volume(&s, "Bottom"));
}

/// A round on a face that the tab-root reliefs only notch keeps that face when a length changes
/// (#26957): the divider's round-over survives L going from 360 to 480, so the divider grows by
/// exactly its added slab, 120 x 12 x 170.
#[test]
fn a_round_on_a_relieved_tab_plate_survives_a_length_change() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "360"}));
    run(
        &mut s,
        "solid.box",
        json!({"name": "End A", "body_name": "End A", "corner": [0, 0, 0], "length": 12, "width": 230, "height": 190, "operation": "new_body"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"name": "End B", "body_name": "End B", "corner": ["L-12", 0, 0], "length": 12, "width": 230, "height": 190, "operation": "new_body"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"name": "Divider", "body_name": "Divider", "corner": [12, 109, 20], "length": "L-24", "width": 12, "height": 170, "operation": "new_body"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"name": "Hand-hole", "corner": ["L/2-43", 100, 132], "length": 86, "width": 30, "height": 34, "operation": "cut", "participants": ["Divider"]}),
    );
    run(
        &mut s,
        "solid.tab_slot",
        json!({"name": "Divider into ends", "tab_plates": ["Divider"], "slot_plates": ["End A", "End B"], "count": 1, "relief": "dogbone", "bit_diameter": 6.35}),
    );
    run(&mut s, "solid.fillet", json!({"name": "Round-over", "edges": [[180, 109, 132], [180, 121, 132]], "radius": 3}));
    let before = volume(&s, "Divider");
    let reply = run(&mut s, "parameters.change", json!({"name": "L", "expression": "480"}));
    assert_eq!(reply["errors"], json!([]), "{reply}");
    let grown = volume(&s, "Divider") - before;
    assert!((grown - 120.0 * 12.0 * 170.0).abs() < 1e-3, "{grown}");
}

/// A pasted Tab and Slot keeps its original's plate face history (#26957), so a pick on a face of
/// a copied plate survives a rebuild just as one on the original does.
#[test]
fn a_pasted_tab_slot_keeps_its_plate_face_history() {
    let mut s = fixture_f();
    tab_slot(&mut s, json!({})).unwrap_or_else(|e| panic!("{e}"));
    let original = s.doc.features.iter().find(|f| f.name == "Joints").map(|f| f.plate_face_history);
    assert_eq!(original, Some(true));
    run(&mut s, "timeline.copy", json!({"features": ["Joints"]}));
    let reply = run(&mut s, "timeline.paste", json!({}));
    let pasted = reply["pasted"][0]["name"].as_str().unwrap_or_default().to_string();
    let copy = s.doc.features.iter().find(|f| f.name == pasted).map(|f| f.plate_face_history);
    assert_eq!(copy, Some(true), "{reply}");
}

/// A bit wider than a slot leaves that slot's tab out as `bit_too_wide` (Thin's slots are 3.2 mm
/// across, the 4 mm bit fits Wall's 6.2 mm ones).
#[test]
fn a_bit_wider_than_a_slot_leaves_its_tab_out() {
    let mut s = fixture_f();
    run(&mut s, "solid.box", json!({"corner": [20, 60, 6], "length": 120, "width": 3, "height": 60, "body_name": "Thin", "operation": "new"}));
    let thin = volume(&s, "Thin");
    let reply = tab_slot(&mut s, json!({"tab_plates": ["Wall", "Thin"], "relief": "dogbone", "bit_diameter": 4})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(reply["tabs"], 3, "{reply}");
    let pairs: Vec<Value> = ["plate_joints", "skipped"].iter().flat_map(|k| reply[*k].as_array().cloned().unwrap_or_default()).collect();
    let thin_pair = pairs.iter().find(|j| j["tab_plate"] == "Thin").unwrap_or_else(|| panic!("no Thin pair: {reply}"));
    let reasons: Vec<&str> = thin_pair["left_out"].as_array().into_iter().flatten().filter_map(|l| l["reason"].as_str()).collect();
    assert!(!reasons.is_empty() && reasons.iter().all(|r| *r == "bit_too_wide"), "{reply}");
    assert!((volume(&s, "Thin") - thin).abs() < 1e-6, "{reply}");
}

#[test]
fn a_tab_slot_refuses_a_relief_that_does_not_add_up() {
    let mut s = fixture_f();
    let n = s.doc.features.len();
    for (extra, words) in [
        (json!({"bit_diameter": 3}), "`bit_diameter` needs a relief style"),
        (json!({"relief": "none", "bit_diameter": 3}), "`bit_diameter` needs a relief style"),
        (json!({"relief": "dogbone"}), "the router bit's diameter"),
        (json!({"relief": "vbone", "bit_diameter": 3}), "unknown relief `vbone`"),
        (json!({"relief": "dogbone", "bit_diameter": 0}), "bit_diameter"),
        (json!({"relief": "dogbone", "bit_diameter": "3 deg"}), "bit_diameter"),
        (json!({"relief": "dogbone", "bit_diameter": 3, "relief_side": "shorter"}), "`relief_side` is for the tbone relief"),
        (json!({"relief": "tbone", "bit_diameter": 3, "relief_side": "up"}), "unknown side `up`"),
        (json!({"relief_tab_roots": true}), "`relief_tab_roots` needs a relief style"),
        (json!({"relief": "dogbone", "bit_diameter": 3, "relief_tab_roots": "yes"}), "relief_tab_roots"),
    ] {
        let e = tab_slot(&mut s, extra.clone()).expect_err(&extra.to_string()).to_string();
        assert!(e.contains(words), "{extra}: {e}");
    }
    assert_eq!(s.doc.features.len(), n, "a refused command added a feature");
    // An edit is held to the same rules.
    tab_slot(&mut s, json!({})).unwrap();
    let e = s.execute("timeline.edit", &json!({"feature": "Joints", "set": {"bit_diameter": "3"}})).expect_err("diameter alone").to_string();
    assert!(e.contains("`bit_diameter` needs a relief style"), "{e}");
}

/// #24937: Base 80 x 40 x 4 and a 4 thick, 30 high Wall standing on it, flush with Base's edge
/// at one end or both. Each stretch runs the Wall's length L: W = 3 x 4 = 12, end distance 12,
/// U = L - 24, N = round((U + 36) / 48) = 2 for L = 80 and 70, so two 12 x 4 tabs 4 deep (192
/// each) on the Wall and two 12.2 x 4.2 slots through the 4 thick Base (204.96 each).
#[test]
fn a_wall_flush_with_the_slot_plates_edge_gets_its_tabs() {
    for (length, x) in [(80.0, 0.0), (70.0, 0.0), (70.0, 10.0)] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 40, "height": 4, "body_name": "Base", "operation": "new"}));
        run(&mut s, "solid.box", json!({"corner": [x, 18, 4], "length": length, "width": 4, "height": 30, "body_name": "Wall", "operation": "new"}));
        let reply =
            s.execute("solid.tab_slot", &json!({"tab_plates": ["Wall"], "slot_plates": ["Base"]})).unwrap_or_else(|e| panic!("{length} at {x}: {e}"));
        assert_eq!((reply["tabs"].as_u64(), reply["slots"].as_u64()), (Some(2), Some(2)), "{length} at {x}: {reply}");
        let wall = length * 4.0 * 30.0 + 2.0 * 192.0;
        assert!((volume(&s, "Wall") - wall).abs() < 1e-3, "{length} at {x}: {}", volume(&s, "Wall"));
        assert!((volume(&s, "Base") - (12_800.0 - 2.0 * 204.96)).abs() < 1e-3, "{length} at {x}: {}", volume(&s, "Base"));
    }
}

/// #24937 (cyppe's comment): an end panel as tall as the side it slots into, flush with the
/// side's top and bottom. The stretch is the 40 high contact: W = 12, U = 16, N = 1, one tab
/// 12 x 4 x 4 centred (192) and one 12.2 x 4.2 slot through the 4 thick side (204.96).
#[test]
fn a_tab_plate_as_tall_as_its_slot_plate_gets_its_tab() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 4, "height": 40, "body_name": "Side", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [40, 4, 0], "length": 4, "width": 50, "height": 40, "body_name": "End", "operation": "new"}));
    let reply = s.execute("solid.tab_slot", &json!({"tab_plates": ["End"], "slot_plates": ["Side"]})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!((reply["tabs"].as_u64(), reply["slots"].as_u64()), (Some(1), Some(1)), "{reply}");
    assert!((volume(&s, "End") - (8_000.0 + 192.0)).abs() < 1e-3, "{}", volume(&s, "End"));
    assert!((volume(&s, "Side") - (16_000.0 - 204.96)).abs() < 1e-3, "{}", volume(&s, "Side"));
}

/// #25109: a tool caddy whose divider (with a rounded-over hand-hole) is tabbed into ends that
/// already carry tip-chamfered tabs. The issue's script, step for step.
#[test]
fn a_divider_with_a_rounded_hole_tabs_into_chamfer_tabbed_ends() {
    let mut s = crate::session();
    for (name, corner, size) in [
        ("Side A", [10, 10, 12], [280, 12, 120]),
        ("Side B", [10, 178, 12], [280, 12, 120]),
        ("End A", [25, 22, 12], [12, 156, 110]),
        ("End B", [263, 22, 12], [12, 156, 110]),
        ("Divider", [37, 94, 12], [226, 12, 180]),
    ] {
        run(
            &mut s,
            "solid.box",
            json!({"name": name, "body_name": name, "corner": corner, "length": size[0], "width": size[1], "height": size[2], "operation": "new_body"}),
        );
    }
    run(
        &mut s,
        "solid.box",
        json!({"name": "Hole middle", "corner": [111, 93, 140], "length": 78, "width": 14, "height": 32, "operation": "cut", "participants": ["Divider"]}),
    );
    for (name, x) in [("Hole end A", 111), ("Hole end B", 189)] {
        run(
            &mut s,
            "solid.cylinder",
            json!({"name": name, "radius": 16, "height": 14, "axis": "Y", "base": [x, 93, 156], "operation": "cut", "participants": ["Divider"]}),
        );
    }
    run(&mut s, "solid.fillet", json!({"name": "Round-over", "body": "Divider", "edges": [[150, 94, 140], [150, 106, 140]], "radius": 3}));
    run(
        &mut s,
        "solid.tab_slot",
        json!({"name": "Ends into sides", "tab_plates": ["End A", "End B"], "slot_plates": ["Side A", "Side B"], "count": 2, "tab_width": 18, "end_distance": 12, "clearance": 0.1, "tip_chamfer": 1}),
    );
    let reply = run(
        &mut s,
        "solid.tab_slot",
        json!({"name": "Divider into ends", "tab_plates": ["Divider"], "slot_plates": ["End A", "End B"], "count": 1, "tab_width": 24, "clearance": 0.1, "tip_chamfer": 1}),
    );
    assert_eq!((reply["tabs"].as_u64(), reply["slots"].as_u64()), (Some(2), Some(2)), "{reply}");
}

/// #24937 (cyppe): two 12 mm walls overlapping at a corner, each ending inside the other's
/// thickness (A along X, B along Y, sharing the 12 x 12 corner column). A slot would open the
/// slot plate's edge either way, so Tab and Slot says so and points to Finger Joint, both ways.
#[test]
fn two_walls_overlapping_at_a_corner_point_to_finger_joint() {
    for (t, sl) in [("B", "A"), ("A", "B")] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 200, "width": 12, "height": 100, "body_name": "A", "operation": "new"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 12, "width": 150, "height": 100, "body_name": "B", "operation": "new"}));
        let n = s.doc.features.len();
        let e = s.execute("solid.tab_slot", &json!({"tab_plates": [t], "slot_plates": [sl]})).expect_err(&format!("{t} → {sl}")).to_string();
        assert!(e.contains("edge to edge at a corner") && e.contains("Finger Joint"), "{t} → {sl}: {e}");
        assert!(!e.contains("face to face"), "{t} → {sl}: {e}");
        assert_eq!(s.doc.features.len(), n, "{t} → {sl}: a refused tab and slot was added");
    }
}

/// #33756: a 30 thick wall, 120 x 80 x 30 in a part of its own, turned upright about y and moved
/// to stand on a 100 x 100 x 30 floor in another part, as the box 30 x 80 x 120 at (12, 10, 30)
/// stands on it built in place. Its plates are judged where the assembly shows them, so it gets
/// the same 2 tabs and both plates lose and gain what the plates built in place do; the plates
/// used to be compared each in its own part's frame (the wall lying on the floor) and refused.
#[test]
fn a_wall_turned_and_moved_into_place_by_its_part_gets_the_tabs_it_gets_in_place() {
    let params = json!({"tab_plates": ["Body2"], "slot_plates": ["Body1"], "tab_width": "20 mm", "end_distance": "10 mm"});
    let mut built = crate::session();
    run(&mut built, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 30, "operation": "new"}));
    run(&mut built, "solid.box", json!({"corner": [12, 10, 30], "length": 30, "width": 80, "height": 120, "operation": "new"}));
    let in_place = run(&mut built, "solid.tab_slot", params.clone());
    assert_eq!(in_place["tabs"], 2, "{in_place}");
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 30, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 120, "width": 80, "height": 30, "operation": "new"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Body1"]}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Body2"]}));
    let wall = s.doc.occurrence_of(made["components"][0]["component"].as_u64().unwrap()).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence": wall, "axis": [0, 1, 0], "angle": "-90 deg"}));
    run(&mut s, "occurrence.move", json!({"occurrence": wall, "space": "world", "translate": ["42 mm", "10 mm", "30 mm"]}));
    run(&mut s, "component.capture_position", json!({}));
    let reply = run(&mut s, "solid.tab_slot", params);
    assert_eq!((reply["tabs"].as_u64(), reply["slots"].as_u64()), (Some(2), Some(2)), "{reply}");
    for name in ["Body1", "Body2"] {
        let (a, b) = (volume(&s, name), volume(&built, name));
        assert!((a - b).abs() < 1e-3, "{name}: {a} moved, {b} in place");
    }
    // The tabs end level with the floor they go through, and those ends are named after it in both.
    let (ends, want) = (faces_after_the_floor(&mut s), faces_after_the_floor(&mut built));
    assert!(!want.is_empty() && ends == want, "{ends:?} moved, {want:?} in place");
}

/// The names of the wall's (`Body2`) faces that are after a face of the floor (`F1`).
fn faces_after_the_floor(s: &mut Session) -> Vec<String> {
    let v = run(s, "model.faces", json!({"body": "Body2"}));
    let names = v["faces"].as_array().unwrap().iter().filter_map(|f| f["name"].as_str());
    let mut after: Vec<String> = names.filter(|name| name.starts_with("F1:")).map(str::to_string).collect();
    after.sort();
    after
}

/// #33756 review: a wall standing on a floor, each made a part where it stands, joined by Tab and
/// Slot (2 tabs), and then the wall's part moved 300 mm aside (say, to lay the parts out for
/// cutting) and its position captured. The plates are no longer where the joint was found, so
/// the joint is found again in the parts' own frames, as 0.69.0 did: the feature keeps building
/// and both plates keep their tabs and slots (0.69.0: 263397.6 and 324000 mm³).
#[test]
fn a_joint_keeps_its_tabs_when_its_wall_is_moved_aside_afterwards() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 30, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [12, 10, 30], "length": 30, "width": 80, "height": 120, "operation": "new"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Body1"]}));
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Body2"]}));
    let wall = s.doc.occurrence_of(made["components"][0]["component"].as_u64().unwrap()).unwrap().id;
    let params = json!({"tab_plates": ["Body2"], "slot_plates": ["Body1"], "tab_width": "20 mm", "end_distance": "10 mm"});
    let reply = run(&mut s, "solid.tab_slot", params);
    assert_eq!((reply["tabs"].as_u64(), reply["slots"].as_u64()), (Some(2), Some(2)), "{reply}");
    let joined = [volume(&s, "Body1"), volume(&s, "Body2")];
    assert!((joined[0] - 263_397.6).abs() < 0.1 && (joined[1] - 324_000.0).abs() < 0.1, "{joined:?}");
    let ends = faces_after_the_floor(&mut s);
    assert!(!ends.is_empty());
    run(&mut s, "occurrence.move", json!({"occurrence": wall, "space": "world", "translate": ["300 mm", "0 mm", "0 mm"]}));
    run(&mut s, "component.capture_position", json!({}));
    let errors: Vec<(&str, &str)> = s.model.results.iter().filter_map(|r| Some((r.name.as_str(), r.error.as_deref()?))).collect();
    assert!(errors.is_empty(), "{errors:?}");
    for (name, was) in ["Body1", "Body2"].into_iter().zip(joined) {
        let now = volume(&s, name);
        assert!((now - was).abs() <= 1e-9 * was, "{name}: {now} after the move, {was} before");
    }
    // Cut where the plates are stored, the tabs' ends are named there, too.
    assert_eq!(faces_after_the_floor(&mut s), ends);
}

/// #33756, three plates: a base and two walls, each its own part, both joints made, then one wall
/// moved aside. Where the assembly shows them only the other wall meets the base; in the parts'
/// own frames both do, and both joints stay, as 0.69.0 keeps them.
#[test]
fn both_joints_stay_when_one_of_two_walls_is_moved_aside_afterwards() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 100, "height": 30, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [12, 10, 30], "length": 30, "width": 80, "height": 120, "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [58, 10, 30], "length": 30, "width": 80, "height": 120, "operation": "new"}));
    for body in ["Body1", "Body2"] {
        run(&mut s, "component.from_bodies", json!({"bodies": [body]}));
    }
    let made = run(&mut s, "component.from_bodies", json!({"bodies": ["Body3"]}));
    let wall = s.doc.occurrence_of(made["components"][0]["component"].as_u64().unwrap()).unwrap().id;
    let params = json!({"tab_plates": ["Body2", "Body3"], "slot_plates": ["Body1"], "tab_width": "20 mm", "end_distance": "10 mm"});
    run(&mut s, "solid.tab_slot", params);
    let joined = [volume(&s, "Body1"), volume(&s, "Body2"), volume(&s, "Body3")];
    // Both joints made: the base lost both walls' slots, each wall gained its tabs (from the
    // plain 300 000 and 288 000 mm³); 0.69.0 makes the same volumes.
    for (now, want) in joined.iter().zip([226_795.2, 324_000.0, 324_000.0]) {
        assert!((now - want).abs() < 0.1, "{joined:?}");
    }
    run(&mut s, "occurrence.move", json!({"occurrence": wall, "space": "world", "translate": ["300 mm", "0 mm", "0 mm"]}));
    run(&mut s, "component.capture_position", json!({}));
    let errors: Vec<(&str, &str)> = s.model.results.iter().filter_map(|r| Some((r.name.as_str(), r.error.as_deref()?))).collect();
    assert!(errors.is_empty(), "{errors:?}");
    for (name, was) in ["Body1", "Body2", "Body3"].into_iter().zip(joined) {
        let now = volume(&s, name);
        assert!((now - was).abs() <= 1e-9 * was, "{name}: {now} after the move, {was} before");
    }
}
