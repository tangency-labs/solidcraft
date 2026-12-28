//! `gear.insert`: the gear's size, volume and build time.

use std::f64::consts::PI;

use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    m["bodies"].as_array().map(|b| b.iter().filter_map(|x| x["volume_mm3"].as_f64()).sum()).unwrap_or(0.0)
}

#[test]
fn a_gear_is_solid_between_its_root_and_tip_circles() {
    let mut s = crate::session();
    let r = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    assert!((r["pitch_diameter"].as_f64().unwrap_or(0.0) - 40.0).abs() < 1e-9);
    let v = volume(&mut s);
    let (root, tip) = (17.5f64, 22.0f64);
    assert!(v > PI * root * root * 10.0 && v < PI * tip * tip * 10.0, "{v}");
    // The pitch circle cuts a tooth and a gap equally: the area is about that of the pitch circle.
    assert!((v / 10.0 - PI * 20.0 * 20.0).abs() < 0.06 * PI * 400.0, "{v}");
}

#[test]
fn hostile_gear_parameters_are_refused_and_leave_the_design_alone() {
    let mut s = crate::session();
    for p in [
        json!({"module": 0, "teeth": 20}),
        json!({"module": -2, "teeth": 20}),
        json!({"module": 2, "teeth": 3}),
        json!({"module": 2, "teeth": 100000}),
        json!({"module": 2, "teeth": 20, "pressure_angle": 90}),
        json!({"module": 2, "teeth": 20, "face_width": 0}),
        json!({"module": 2, "teeth": 20, "flank_points": 100000}),
        json!({"module": 2, "teeth": 20, "profile_shift": 1e9}),
        json!({"module": 1e300, "teeth": 20}),
    ] {
        assert!(s.execute("gear.insert", &p).is_err(), "{p}");
    }
    assert_eq!(volume(&mut s), 0.0);
}

#[test]
fn a_gear_above_five_hundred_teeth_has_one_face_per_flank() {
    let mut s = crate::session();
    let teeth = 501;
    run(&mut s, "gear.insert", json!({"module": 1, "teeth": teeth}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["closed"], true);
    // Two spline flanks, one tip and one root per tooth. Each side has two rim edges,
    // one upright edge and two vertices of its own. The ends add two caps (#41981).
    assert_eq!(bodies[0]["kernel"], json!({"shells":1, "faces":4*teeth+2, "edges":12*teeth, "vertices":8*teeth}));
}

#[test]
fn a_gear_with_many_teeth_builds_with_the_right_size() {
    // Four edges a tooth keep the extrude cheap (#6796): a 120-tooth gear is still solid at its pitch circle.
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 1, "teeth": 120, "face_width": 5}));
    let v = volume(&mut s);
    assert!((v / 5.0 - PI * 60.0 * 60.0).abs() < 0.03 * PI * 3600.0, "{v}");
}

fn tip_diameter(r: &Value) -> f64 {
    r["tip_diameter"].as_f64().unwrap_or(0.0)
}

#[test]
fn editing_a_gear_rebuilds_its_teeth_in_place() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let comp = g["component"].clone();
    let before = volume(&mut s);
    let e = run(&mut s, "gear.edit", json!({"component": comp, "teeth": 30}));
    // The same component and occurrence, a bigger gear: 30 teeth of module 2 is Ø60 pitch.
    assert_eq!((&e["component"], &e["occurrence"]), (&g["component"], &g["occurrence"]));
    assert!((e["pitch_diameter"].as_f64().unwrap_or(0.0) - 60.0).abs() < 1e-9);
    assert!(tip_diameter(&e) > tip_diameter(&g));
    let after = volume(&mut s);
    assert!((after / 10.0 - PI * 30.0 * 30.0).abs() < 0.06 * PI * 900.0, "{before} {after}");
    // The default name follows the values.
    assert_eq!(e["name"], "Spur Gear M2 Z30");
    // One undo takes the edit back.
    run(&mut s, "edit.undo", json!({}));
    assert!((volume(&mut s) - before).abs() < 1e-6 * before);
    assert_eq!(s.doc.gears[&comp.as_u64().unwrap_or(0)].teeth, 20);
}

#[test]
fn editing_a_gear_to_the_values_it_has_changes_nothing() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "helix_angle": 15, "bore_diameter": 6}));
    let comp = g["component"].as_u64().unwrap_or(0);
    let (undo, features, revision) = (s.undo.len(), s.doc.features.len(), s.revision);
    let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    // The form sends every value; sending the saved ones, or none, is no edit.
    for p in
        [json!({"component": comp}), json!({"component": comp, "module": 2, "teeth": 20, "face_width": 10, "helix_angle": 15, "bore_diameter": 6})]
    {
        let e = run(&mut s, "gear.edit", p);
        assert_eq!(e["component"].as_u64(), Some(comp));
        assert!((e["pitch_diameter"].as_f64().unwrap_or(0.0) - 40.0).abs() < 1e-9);
    }
    assert_eq!(s.undo.len(), undo, "no undo step");
    assert_eq!(s.doc.features.len(), features);
    assert_eq!(s.doc.features.iter().map(|f| f.id).collect::<Vec<_>>(), ids, "the features are not rebuilt");
    assert_eq!(s.revision, revision, "the document is untouched");
    // A real change still edits.
    run(&mut s, "gear.edit", json!({"component": comp, "teeth": 21}));
    assert_eq!(s.undo.len(), undo + 1);
}

#[test]
fn the_form_diameters_are_the_ones_the_command_reports() {
    let mut s = crate::session();
    for (internal, shift) in [(false, 0.3), (true, 0.0)] {
        let r = run(&mut s, "gear.insert", json!({"module": 2.5, "teeth": 24, "pressure_angle": 22, "profile_shift": shift, "internal": internal}));
        let d = crate::cmd::gear_diameters(2.5, 24, 22.0, shift, 0.25, internal).expect("diameters");
        for (got, key) in d.iter().zip(["pitch_diameter", "base_diameter", "tip_diameter", "root_diameter"]) {
            assert!((got - r[key].as_f64().unwrap_or(f64::NAN)).abs() < 1e-9, "{internal} {key}");
        }
    }
    assert!(crate::cmd::gear_diameters(f64::NAN, 20, 20.0, 0.0, 0.25, false).is_none());
}

#[test]
fn a_gear_keeps_its_values_through_save_and_reopen() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 1.5, "teeth": 24, "pressure_angle": 25, "face_width": 8, "backlash": 0.05}));
    let comp = g["component"].as_u64().unwrap_or(0);
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json().to_string()).unwrap());
    assert_eq!(reopened.doc.gears.get(&comp), s.doc.gears.get(&comp));
    // The reopened design edits the same gear.
    let e = run(&mut reopened, "gear.edit", json!({"component": comp, "face_width": 12}));
    assert_eq!(e["component"].as_u64(), Some(comp));
    assert_eq!(reopened.doc.gears[&comp].teeth, 24);
    assert_eq!(reopened.doc.gears[&comp].backlash, 0.05);
}

#[test]
fn a_bad_gear_edit_is_refused_and_leaves_the_gear_alone() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20}));
    let comp = g["component"].clone();
    let before = volume(&mut s);
    for p in [json!({"teeth": 2}), json!({"module": -1}), json!({"pressure_angle": 90}), json!({"face_width": 0}), json!({"profile_shift": 1e9})] {
        let mut p = p;
        p["component"] = comp.clone();
        assert!(s.execute("gear.edit", &p).is_err(), "{p}");
    }
    assert!(s.execute("gear.edit", &json!({"component": 999, "teeth": 30})).is_err());
    assert!(s.execute("gear.edit", &json!({"component": "nothing"})).is_err());
    assert_eq!(volume(&mut s), before);
    assert_eq!(s.doc.gears[&comp.as_u64().unwrap_or(0)].teeth, 20);
}

#[test]
fn deleting_a_gear_forgets_its_values() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20}));
    run(&mut s, "component.delete", json!({"component": g["component"]}));
    assert!(s.doc.gears.is_empty());
}

#[test]
fn an_internal_gear_is_a_ring_with_its_teeth_inside() {
    let mut s = crate::session();
    let r = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 40, "face_width": 8, "internal": true}));
    assert_eq!(r["name"], "Internal Gear M2 Z40");
    // Tips of the ring's teeth are inside the pitch circle, the roots outside it.
    assert!((r["tip_diameter"].as_f64().unwrap_or(0.0) - 76.0).abs() < 1e-9);
    assert!((r["root_diameter"].as_f64().unwrap_or(0.0) - 85.0).abs() < 1e-9);
    // The default ring is two modules thick outside the roots: outer radius 42.5 + 4. The pitch circle cuts a tooth and a gap equally.
    let v = volume(&mut s);
    assert!((v / 8.0 - PI * (46.5 * 46.5 - 40.0 * 40.0)).abs() < 0.06 * PI * 46.5 * 46.5, "{v}");
}

#[test]
fn an_external_gear_takes_an_axle_hole_and_edit_can_turn_it_into_a_ring() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let solid = volume(&mut s);
    run(&mut s, "gear.edit", json!({"component": "Spur Gear M2 Z20", "bore_diameter": 10}));
    // The axle hole takes a cylinder 10 mm across and 10 mm long out of the gear.
    assert!((solid - volume(&mut s) - PI * 5.0 * 5.0 * 10.0).abs() < 1.0, "{solid}");
    run(&mut s, "gear.edit", json!({"component": "Spur Gear M2 Z20", "bore_diameter": 0}));
    assert!((volume(&mut s) - solid).abs() < 1e-6);
    // Inside out: the saved axle hole is dropped and the name follows.
    let r = run(&mut s, "gear.edit", json!({"component": "Spur Gear M2 Z20", "internal": true, "teeth": 40}));
    assert_eq!(r["name"], "Internal Gear M2 Z40");
    // One ring: its area is the pitch-circle annulus out to the default rim (outer radius 46.5), not zero and not a disc.
    let bodies = run(&mut s, "inspect.measure", json!({}))["bodies"].as_array().map_or(0, Vec::len);
    assert_eq!(bodies, 1);
    let v = volume(&mut s);
    assert!((v / 10.0 - PI * (46.5 * 46.5 - 40.0 * 40.0)).abs() < 0.06 * PI * 46.5 * 46.5, "{v}");
}

#[test]
fn turning_a_shifted_gear_into_a_ring_drops_the_shift_and_a_fraction_of_flank_points_is_refused() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "profile_shift": 0.3}));
    run(&mut s, "gear.edit", json!({"component": "Spur Gear M2 Z20", "internal": true, "teeth": 40}));
    assert!(s.doc.gears.values().all(|g| g.internal && g.profile_shift == 0.0));
    let before = s.doc.gears.clone();
    for bad in [json!(2.5), json!(-3), json!("8")] {
        assert!(s.execute("gear.insert", &json!({"module": 2, "teeth": 20, "flank_points": bad})).is_err());
    }
    assert_eq!(s.doc.gears, before);
}

/// #33178: a hole drilled after inserting a gear belongs to the user. Rebuilding the
/// outline must leave both the hole's face pick and the feature that pick names in place.
#[test]
fn edit_gear_keeps_a_drilled_hole_and_its_references() {
    let mut s = crate::session();
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 30, "face_width": 20}));
    let comp = gear["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": comp}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": "10 mm", "name": "Axle"}));
    let ids = |s: &Session| s.doc.features.iter().map(|f| f.id).collect::<Vec<_>>();
    let before = ids(&s);
    let hole = s.doc.features.last().unwrap().clone();
    assert!(hole.face_names.iter().any(|name| !name.is_empty()));
    let drilled = volume(&mut s);
    let edited = run(&mut s, "gear.edit", json!({"component": comp, "teeth": 32}));
    assert_eq!(edited["pitch_diameter"], 64.0);
    assert_eq!(ids(&s), before);
    assert_eq!(s.doc.feature(hole.id), Some(&hole));
    assert_eq!(s.active_component, comp);
    let resized = volume(&mut s);
    assert!(resized > drilled);

    // Check the cut on reopening as well: a through hole takes π × 5² × 20 mm³.
    let mut back = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json().to_string()).unwrap());
    assert_eq!(ids(&back), before);
    assert!((volume(&mut back) - resized).abs() < 1e-6 * resized);
    run(&mut back, "timeline.suppress", json!({"feature": hole.id, "suppressed": true}));
    let removed = volume(&mut back) - resized;
    assert!((removed - PI * 25.0 * 20.0).abs() < 0.01, "{removed}");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.gears[&comp].teeth, 30);
    assert_eq!(s.doc.feature(hole.id), Some(&hole));
    assert!((volume(&mut s) - drilled).abs() < 1e-6 * drilled);
}

#[test]
fn edit_gear_accepts_a_drilled_gear_saved_before_whole_fit_spline_walls() {
    use solidcraft_doc::FeatureKind;

    let mut s = crate::session();
    let gear = run(&mut s, "gear.insert", json!({"module":2, "teeth":20, "face_width":10}));
    let comp = gear["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":comp}));
    run(&mut s, "solid.hole", json!({"position":[0,0,10], "diameter":4, "name":"Axle"}));
    let hole = s.doc.features.last().unwrap().clone();
    let f = s.doc_mut().features.iter_mut().find(|f| matches!(f.kind, FeatureKind::Extrude { .. })).unwrap();
    let solid = f.id;
    let FeatureKind::Extrude { extent, .. } = &mut f.kind else { panic!("extruded gear") };
    assert!(extent.whole_fit_splines);
    extent.whole_fit_splines = false;
    let mut back = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    run(&mut back, "gear.edit", json!({"component":comp, "teeth":22}));
    assert_eq!(back.doc.feature(hole.id), Some(&hole));
    // The same extrusion id still has to resolve a colour on one span of a large gear.
    let FeatureKind::Extrude { extent, .. } = &back.doc.feature(solid).unwrap().kind else { panic!("extruded gear") };
    assert!(!extent.whole_fit_splines);
    let drilled = volume(&mut back);
    run(&mut back, "timeline.suppress", json!({"feature":hole.id, "suppressed":true}));
    assert!((volume(&mut back) - drilled - PI * 4.0 * 10.0).abs() < 0.01);
}

#[test]
fn edit_gear_names_a_hole_it_cannot_keep_and_changes_nothing() {
    let mut s = crate::session();
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 30, "face_width": 20}));
    let comp = gear["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": comp}));
    run(&mut s, "solid.hole", json!({"position": [20, 0, 20], "diameter": 4, "name": "Oil port"}));
    let (doc, undo, revision) = (s.doc.clone(), s.undo.len(), s.revision);
    // Twelve teeth put even the tips at radius 14 mm, short of the hole's nearest point at 18.
    // Turning the extrusion into a sweep also cannot keep the same picks.
    for p in [json!({"component": comp, "teeth": 12}), json!({"component": comp, "helix_angle": 15})] {
        let why = s.execute("gear.edit", &p).unwrap_err().to_string();
        assert!(why.contains("Oil port"), "{why}");
        assert_eq!(s.doc, doc);
        assert_eq!((s.undo.len(), s.revision), (undo, revision));
    }
}

/// A feature elsewhere can stand on the tooth outline without being built from it: a sketch that
/// projects a curve of the profile or a tooth's edge or holds a 3D point to a tooth's face, a
/// construction axis along such a curve or edge, a construction point on a point of the profile.
/// Each holds the curve's or point's id, or a name made of it. With a hole kept, the outline is
/// redrawn under the same ids: `l60`, the root that closes 30 teeth, is then the root after the
/// 30th of 32 teeth. The edit is refused with the feature named, in place of moving it there.
#[test]
fn edit_gear_refuses_to_keep_a_hole_under_a_reference_to_the_tooth_outline() {
    for what in ["projected curve", "projected edge", "point held to a face", "axis on a curve", "axis on an edge", "point on a point"] {
        let mut s = crate::session();
        let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 30, "face_width": 20}));
        let comp = gear["component"].as_u64().unwrap();
        let profile = s.doc.features.iter().find(|f| f.component == comp).unwrap().id;
        let outline = s.doc.sketch(profile).unwrap();
        let root = outline.curves.len() - 1;
        let ends = outline.polyline(root);
        let (a, b) = (ends[0], ends[1]);
        // The same root, as the profile's curve or as the edge the extrusion made of it at z = 0.
        let curve = json!({"sketch": profile, "curve": outline.curves[root].id});
        let edge = json!({"edge": [(a.x + b.x) / 2.0, (a.y + b.y) / 2.0, 0]});
        // The flat face that root makes, at half the gear's width.
        let on_face = json!([(a.x + b.x) / 2.0, (a.y + b.y) / 2.0, 10]);
        let point = json!({"sketch": profile, "point": outline.points.last().unwrap().id});
        match what {
            "projected curve" | "projected edge" => {
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Trace"}));
                let source = if what == "projected curve" { curve } else { edge };
                run(&mut s, "sketch.project", json!({"refs": [source], "projection_link": true}));
                run(&mut s, "sketch.finish", json!({}));
            }
            "point held to a face" => {
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Trace"}));
                run(&mut s, "sketch.options", json!({"sketch_3d": true}));
                let held = run(&mut s, "sketch.point3d", json!({"point": on_face}))["point"].clone();
                run(&mut s, "sketch.constraint.on_plane", json!({"point": held, "plane": {"face": on_face}}));
                run(&mut s, "sketch.finish", json!({}));
            }
            "axis on a curve" => drop(run(&mut s, "construct.axis.edge", json!({"edge": curve, "name": "Trace"}))),
            "axis on an edge" => drop(run(&mut s, "construct.axis.edge", json!({"edge": edge, "name": "Trace"}))),
            _ => drop(run(&mut s, "construct.point.vertex", json!({"point": point, "name": "Trace"}))),
        }
        run(&mut s, "component.activate", json!({"component": comp}));
        run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": "10 mm", "name": "Axle"}));
        let (doc, undo, revision) = (s.doc.clone(), s.undo.len(), s.revision);
        let why = match s.execute("gear.edit", &json!({"component": comp, "teeth": 32})) {
            Ok(done) => panic!("{what}: the edit went through: {done}"),
            Err(e) => e.to_string(),
        };
        assert!(why.contains("Trace"), "{what}: {why}");
        assert_eq!(s.doc, doc, "{what}");
        assert_eq!((s.undo.len(), s.revision), (undo, revision), "{what}");
    }
}

/// A pick of the gear's flat end names no tooth, so it does not stand in the way: a plane 5 mm
/// off the top of a 20 mm wide gear stays at z = 25, facing up, through the change of teeth.
#[test]
fn edit_gear_keeps_a_hole_under_a_plane_picked_on_the_flat_end() {
    let mut s = crate::session();
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 30, "face_width": 20}));
    let comp = gear["component"].as_u64().unwrap();
    let lid = run(&mut s, "construct.plane.offset", json!({"base": {"face": [5, 0, 20]}, "offset": 5, "name": "Lid"}))["feature"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": comp}));
    run(&mut s, "solid.hole", json!({"position": [0, 0, 20], "diameter": "10 mm", "name": "Axle"}));
    let edited = run(&mut s, "gear.edit", json!({"component": comp, "teeth": 32}));
    assert_eq!(edited["pitch_diameter"], 64.0);
    let state = s.model.state();
    let plane = state.construct.iter().find(|c| c.feature == lid).map(|c| c.geom.clone());
    let Some(solidcraft_doc::construct::ConstructGeom::Plane(plane)) = plane else { panic!("{plane:?}") };
    // Its x along +X and its y along +Y: the normal is +Z.
    assert!((plane.origin.z - 25.0).abs() < 1e-9 && (plane.x.x - 1.0).abs() < 1e-9 && (plane.y.y - 1.0).abs() < 1e-9, "{plane:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()));
}

#[test]
fn edit_gear_refuses_when_the_component_holds_features_that_are_not_the_gears() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    run(&mut s, "component.activate", json!({"component": g["component"]}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    assert!(s.execute("gear.edit", &json!({"component": g["component"], "teeth": 24})).is_err());
    assert_eq!(s.doc.features.len(), features);
    assert_eq!(s.doc.gears[&g["component"].as_u64().unwrap_or(0)].teeth, 20);
}

#[test]
fn edit_gear_refuses_a_swapped_feature_though_the_count_still_matches() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let comp = g["component"].as_u64().unwrap_or(0);
    // Take the gear's last feature out and put a user's sketch in its place: same count.
    let last = s.doc.features.iter().rev().find(|f| f.component == comp).map(|f| f.id).unwrap_or(0);
    assert!(s.doc_mut().delete_feature(last).is_ok());
    run(&mut s, "component.activate", json!({"component": comp}));
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.finish", json!({}));
    let features = s.doc.features.len();
    assert!(s.execute("gear.edit", &json!({"component": comp, "teeth": 24})).is_err());
    assert_eq!(s.doc.features.len(), features);
}

#[test]
fn turning_a_double_helical_gear_into_a_ring_drops_the_flag_but_an_explicit_true_is_refused() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "helix_angle": 20, "double_helical": true}));
    run(&mut s, "gear.edit", json!({"component": "Spur Gear M2 Z20", "internal": true, "teeth": 40}));
    assert!(s.doc.gears.values().all(|g| g.internal && !g.double_helical));
    let before = s.doc.gears.clone();
    assert!(s.execute("gear.edit", &json!({"component": "Internal Gear M2 Z40", "double_helical": true})).is_err());
    assert_eq!(s.doc.gears, before);
}

#[test]
fn an_internal_or_bored_gear_keeps_its_values_through_save_and_reopen() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 30, "internal": true, "rim_thickness": 5}));
    run(&mut s, "gear.insert", json!({"module": 1, "teeth": 24, "bore_diameter": 6}));
    let saved = s.doc.gears.clone();
    let text = serde_json::to_string(&saved).unwrap_or_default();
    let back: std::collections::BTreeMap<u64, solidcraft_doc::SpurGear> = serde_json::from_str(&text).unwrap_or_default();
    assert_eq!(back, saved);
    assert!(saved.values().any(|g| g.internal && g.rim_thickness == 5.0));
    assert!(saved.values().any(|g| !g.internal && g.bore_diameter == 6.0));
}

#[test]
fn hostile_internal_and_bore_values_are_refused_and_leave_the_design_alone() {
    let mut s = crate::session();
    for p in [
        json!({"module": 2, "teeth": 40, "internal": true, "profile_shift": 0.5}),
        json!({"module": 2, "teeth": 40, "internal": true, "bore_diameter": 5}),
        json!({"module": 2, "teeth": 40, "internal": true, "rim_thickness": -1}),
        json!({"module": 2, "teeth": 40, "rim_thickness": 3}),
        json!({"module": 2, "teeth": 40, "bore_diameter": -1}),
        json!({"module": 2, "teeth": 40, "bore_diameter": 1e9}),
        json!({"module": 2, "teeth": 40, "bore_diameter": 80}),
        json!({"module": 2, "teeth": 40, "internal": "yes"}),
        json!({"module": 2, "teeth": 40, "backlash": -1}),
    ] {
        assert!(s.execute("gear.insert", &p).is_err(), "{p}");
    }
    assert_eq!(volume(&mut s), 0.0);
}

fn bodies(s: &mut Session) -> Vec<Value> {
    run(s, "inspect.measure", json!({}))["bodies"].as_array().cloned().unwrap_or_default()
}

#[test]
fn a_helical_gear_has_the_volume_of_its_straight_twin_and_the_same_height() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "name": "Straight"}));
    let straight = volume(&mut s);
    run(&mut s, "gear.edit", json!({"component": "Straight", "helix_angle": 20}));
    let b = bodies(&mut s);
    assert_eq!(b.len(), 1);
    // Turning the outline as it goes up keeps every slice's area.
    assert!((volume(&mut s) - straight).abs() < 0.005 * straight, "{straight}");
    assert!((b[0]["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 10.0).abs() < 1e-6);
    // And back to straight teeth.
    run(&mut s, "gear.edit", json!({"component": "Straight", "helix_angle": 0}));
    assert!((volume(&mut s) - straight).abs() < 1e-6);
}

#[test]
fn a_double_helical_gear_is_one_body_of_two_mirrored_halves() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "name": "Straight"}));
    let straight = volume(&mut s);
    run(&mut s, "gear.edit", json!({"component": "Straight", "helix_angle": 25, "double_helical": true}));
    let b = bodies(&mut s);
    assert_eq!(b.len(), 1, "{b:?}");
    assert!((volume(&mut s) - straight).abs() < 0.005 * straight);
    assert!((b[0]["bbox"]["max"][2].as_f64().unwrap_or(0.0) - 10.0).abs() < 1e-6);
    assert!(b[0]["bbox"]["min"][2].as_f64().unwrap_or(1.0).abs() < 1e-6);
}

/// The volume and z extent of the body named `name`.
fn body_volume_and_height(s: &mut Session, name: &str) -> (f64, f64, f64) {
    let b = bodies(s).into_iter().find(|b| b["name"] == name).unwrap_or_default();
    let z = |end: &str| b["bbox"][end][2].as_f64().unwrap_or(f64::NAN);
    (b["volume_mm3"].as_f64().unwrap_or(0.0), z("min"), z("max"))
}

/// Each body's volume and z extent, in the design's order.
fn volumes_and_heights(s: &mut Session) -> Vec<(f64, f64, f64)> {
    let z = |b: &Value, end: &str| b["bbox"][end][2].as_f64().unwrap_or(f64::NAN);
    bodies(s).iter().map(|b| (b["volume_mm3"].as_f64().unwrap_or(0.0), z(b, "min"), z(b, "max"))).collect()
}

#[test]
fn a_double_helical_gear_mirrors_its_own_half_not_a_body_already_in_the_design() {
    // The mirror once named the first body in the design: here the box, mirrored onto itself,
    // leaving the gear one half high.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "center": [100, 0, 5], "body_name": "Box"}));
    let (box_volume, _, _) = body_volume_and_height(&mut s, "Box");
    let mut twin = crate::session();
    run(&mut twin, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let straight = volume(&mut twin);
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "helix_angle": 25, "double_helical": true}));
    let b = bodies(&mut s);
    assert_eq!(b.len(), 2, "{b:?}");
    let (v, _, top) = body_volume_and_height(&mut s, "Box");
    assert!((v - box_volume).abs() < 1e-9 * box_volume && (top - 10.0).abs() < 1e-9, "{v} {top}");
    let gear = b.iter().find(|x| x["name"] != "Box").and_then(|x| x["name"].as_str()).unwrap_or_default().to_string();
    let (v, low, top) = body_volume_and_height(&mut s, &gear);
    // Both halves: the straight twin's volume over the whole face width.
    assert!((v - straight).abs() < 0.005 * straight, "{v} vs {straight}");
    assert!(low.abs() < 1e-6 && (top - 10.0).abs() < 1e-6, "{low}..{top}");
}

#[test]
fn editing_a_double_helical_gear_mirrors_the_new_half_not_the_old_gear() {
    // An edit first builds the saved gear in a throwaway copy of the design, which still holds the
    // old gear, to learn its feature kinds. A mirror naming the first body in the design united the
    // old whole gear with its own mirror image there, and left the copy's new gear one half high.
    let mut twin = crate::session();
    run(&mut twin, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let straight = volume(&mut twin);
    let mut s = crate::session();
    let gear = json!({"module": 2, "teeth": 20, "face_width": 10, "helix_angle": 20, "double_helical": true, "name": "G"});
    run(&mut s, "gear.insert", gear.clone());
    // What the edit's probe builds: the same gear again beside the whole old one. Each is both
    // halves, the straight twin's volume over the whole face width.
    let mut probe = s.scratch();
    run(&mut probe, "gear.insert", gear);
    let both = volumes_and_heights(&mut probe);
    assert_eq!(both.len(), 2, "{both:?}");
    for (v, low, top) in both {
        assert!((v - straight).abs() < 0.005 * straight && low.abs() < 1e-6 && (top - 10.0).abs() < 1e-6, "{v} {low}..{top} vs {straight}");
    }
    // And the edit itself: 22 teeth, both halves, the old teeth gone.
    let mut twin = crate::session();
    run(&mut twin, "gear.insert", json!({"module": 2, "teeth": 22, "face_width": 10}));
    let straight = volume(&mut twin);
    run(&mut s, "gear.edit", json!({"component": "G", "teeth": 22}));
    let edited = volumes_and_heights(&mut s);
    assert_eq!(edited.len(), 1, "{edited:?}");
    let (v, low, top) = edited[0];
    assert!((v - straight).abs() < 0.005 * straight && low.abs() < 1e-6 && (top - 10.0).abs() < 1e-6, "{v} {low}..{top} vs {straight}");
}

#[test]
fn an_internal_gear_can_be_helical_and_an_axle_hole_can_sit_off_centre() {
    let mut s = crate::session();
    let flat = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 40, "face_width": 8, "internal": true, "name": "Ring"}));
    assert!(flat["component"].is_u64());
    let ring = volume(&mut s);
    run(&mut s, "gear.edit", json!({"component": "Ring", "helix_angle": 15}));
    assert!((volume(&mut s) - ring).abs() < 0.01 * ring, "{ring}");

    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let solid = volume(&mut s);
    run(&mut s, "gear.edit", json!({"component": "Spur Gear M2 Z20", "bore_diameter": 6, "bore_offset": 6}));
    assert!((solid - volume(&mut s) - PI * 3.0 * 3.0 * 10.0).abs() < 1.0);
    // The hole is on +X, so what is left is heavier on -X.
    let b = bodies(&mut s);
    assert!(b[0]["center_of_mass"][0].as_f64().unwrap_or(0.0) < -0.1, "{b:?}");
}

#[test]
fn helical_and_offset_values_are_kept_through_save_and_refused_when_hostile() {
    let mut s = crate::session();
    run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "helix_angle": -15, "double_helical": true, "bore_diameter": 5, "bore_offset": 2}));
    let saved = s.doc.gears.clone();
    let text = serde_json::to_string(&saved).unwrap_or_default();
    let back: std::collections::BTreeMap<u64, solidcraft_doc::SpurGear> = serde_json::from_str(&text).unwrap_or_default();
    assert_eq!(back, saved);
    assert!(saved.values().any(|g| g.helix_angle == -15.0 && g.double_helical && g.bore_offset == 2.0));

    let mut s = crate::session();
    for p in [
        json!({"module": 2, "teeth": 20, "helix_angle": 60}),
        json!({"module": 2, "teeth": 20, "helix_angle": "x"}),
        json!({"module": 2, "teeth": 20, "double_helical": true}),
        json!({"module": 2, "teeth": 20, "double_helical": 1, "helix_angle": 10}),
        json!({"module": 2, "teeth": 40, "internal": true, "helix_angle": 10, "double_helical": true}),
        json!({"module": 2, "teeth": 20, "bore_offset": 3}),
        json!({"module": 2, "teeth": 20, "bore_diameter": 4, "bore_offset": 20}),
        json!({"module": 2, "teeth": 20, "face_width": 1e6, "helix_angle": 45}),
    ] {
        assert!(s.execute("gear.insert", &p).is_err(), "{p}");
    }
    assert_eq!(volume(&mut s), 0.0);
}

fn root_diameter(r: &Value) -> f64 {
    r["root_diameter"].as_f64().unwrap_or(0.0)
}

#[test]
fn clearance_sets_how_deep_the_roots_lie_and_defaults_to_the_standard() {
    let mut s = crate::session();
    let std = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let deep = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "clearance": 0.4}));
    // Root radius is pitch radius minus module times (1 + clearance): 20 - 2.5 and 20 - 2.8.
    assert!((root_diameter(&std) - 35.0).abs() < 1e-9, "{}", root_diameter(&std));
    assert!((root_diameter(&deep) - 34.4).abs() < 1e-9, "{}", root_diameter(&deep));
    let comp = deep["component"].as_u64().unwrap_or(0);
    assert_eq!(s.doc.gears[&comp].clearance, 0.4);
    // An edit can change it back, and a gear saved before clearance existed reads as 0.25.
    let back = run(&mut s, "gear.edit", json!({"component": comp, "clearance": 0.25}));
    assert!((root_diameter(&back) - 35.0).abs() < 1e-9);
    let old: solidcraft_doc::SpurGear =
        serde_json::from_value(json!({"module": 2.0, "teeth": 20, "pressure_angle": 20.0, "face_width": 10.0, "flank_points": 8}))
            .expect("an older gear reads");
    assert_eq!((old.clearance, old.backlash_thicker), (0.25, false));
    let saved = serde_json::to_value(&s.doc.gears[&comp]).expect("saves");
    assert!(saved.get("clearance").is_none(), "defaults are not written: {saved}");
}

#[test]
fn the_backlash_direction_thins_or_thickens_the_teeth() {
    let mut s = crate::session();
    let v = |s: &mut Session, extra: Value| {
        let mut p = json!({"module": 2, "teeth": 24, "face_width": 10});
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        run(s, "gear.insert", p);
        let x = volume(s);
        run(s, "edit.undo", json!({}));
        x
    };
    let none = v(&mut s, json!({}));
    let thin = v(&mut s, json!({"backlash": 0.2}));
    let explicit = v(&mut s, json!({"backlash": 0.2, "backlash_direction": "thinner"}));
    let thick = v(&mut s, json!({"backlash": 0.2, "backlash_direction": "thicker"}));
    assert!(thin < none && none < thick, "{thin} {none} {thick}");
    assert!((thin - explicit).abs() < 1e-9);
    // Equal and opposite on the pitch circle: the two are as far from the plain gear as each other.
    assert!(((none - thin) - (thick - none)).abs() < 0.05 * (none - thin), "{thin} {none} {thick}");
}

#[test]
fn hostile_clearance_and_direction_values_are_refused() {
    let mut s = crate::session();
    let ok = json!({"module": 2, "teeth": 20, "face_width": 10});
    for extra in [
        json!({"clearance": -0.1}),
        json!({"clearance": 0.7}),
        json!({"clearance": 1e300}),
        json!({"backlash_direction": "sideways"}),
        json!({"backlash_direction": 3}),
        json!({"backlash": 3.1, "backlash_direction": "thicker"}),
    ] {
        let mut p = ok.clone();
        if let (Some(p), Some(e)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        assert!(s.execute("gear.insert", &p).is_err(), "{extra}");
    }
    assert!(s.doc.gears.is_empty(), "a refused gear leaves nothing behind");
}

/// `gear.edit` builds the teeth again under new feature ids. Joints on the gear's faces (its bore,
/// its end) and a gear link's radius picked on the bore follow to the new faces, instead of every
/// one of them reporting that its face no longer exists.
#[test]
fn joints_on_a_gear_stay_on_it_when_its_values_change() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "bore_diameter": 8}));
    let w = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 40, "face_width": 10, "name": "Wheel"}));
    run(&mut s, "occurrence.move", json!({"occurrence": w["occurrence"], "translate": [60, 0, 0]}));
    let base = run(&mut s, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].clone();
    run(&mut s, "component.activate", json!({"component": "root"}));
    // At the height of the gears' top faces, so the joints leave them where they are.
    let on_base = |x: f64| json!({"occurrence": base, "point": [x, 0, 10], "z": [0, 0, 1]});
    let pin = |s: &mut Session, name: &str, a: Value, b: Value| {
        run(s, "joint.create", json!({"type": "revolute", "name": name, "a": a, "b": b, "flip": true}));
    };
    pin(&mut s, "Bore", on_base(0.0), json!({"occurrence": g["occurrence"], "circle": [4, 0, 10]}));
    pin(&mut s, "End", on_base(60.0), json!({"occurrence": w["occurrence"], "face": [70, 0, 10]}));
    run(&mut s, "joint.gear", json!({"a": "Bore", "b": "End", "ra": {"occurrence": g["occurrence"], "circle": [4, 0, 10]}, "rb": 16}));
    let ratio = |s: &mut Session| run(s, "joint.list", json!({}))["links"][0]["ratio"].as_f64().unwrap_or(f64::NAN);
    assert!((ratio(&mut s) + 0.25).abs() < 1e-9);

    // A wider bore and more teeth: the ratio follows the bore's radius, 5 / 16.
    run(&mut s, "gear.edit", json!({"component": g["component"], "teeth": 24, "bore_diameter": 10}));
    run(&mut s, "gear.edit", json!({"component": w["component"], "face_width": 12}));
    let list = run(&mut s, "joint.list", json!({}));
    assert_eq!(list["errors"], json!([]), "{list}");
    assert!(list["links"][0]["error"].is_null(), "{list}");
    assert!((ratio(&mut s) + 0.3125).abs() < 1e-9, "{list}");
    let r = run(&mut s, "joint.drive", json!({"joint": "Bore", "value": 90}));
    assert_eq!((r["moved"].clone(), r["errors"].clone()), (json!(true), json!([])), "{r}");
    // Saved and opened again, the joints are still on their faces.
    let mut back = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json().to_string()).unwrap());
    let list = run(&mut back, "joint.list", json!({}));
    assert_eq!(list["errors"], json!([]), "{list}");
    // One undo of the last edit and the drive, and the faces are the old ones again.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "joint.list", json!({}))["errors"], json!([]));
}

/// An interior strip of an old flank has its own edge. Rebuilding under new feature ids must
/// keep that edge for a joint, even though a newly inserted gear has a single face per flank.
#[test]
fn a_joint_on_an_older_gear_flank_strip_survives_a_width_edit() {
    let mut s = crate::session();
    // Five points give two numbered interior strips. 501 teeth exceed 2,000 curves.
    let gear = run(&mut s, "gear.insert", json!({"module": 1, "teeth": 501, "flank_points": 5}));
    let mut saved = serde_json::to_value(s.doc.as_ref()).unwrap();
    let extent = saved["features"][1]["extent"].as_object_mut().unwrap();
    assert_eq!(extent.remove("whole_fit_splines"), Some(json!(true)));
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    // Midpoint of the second strip's lower edge on the first flank, from model.edges.
    let mid = [250.09218940278316, -0.9308180840080336, 0.0];
    let base = run(&mut s, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].clone();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = json!({"occurrence": base, "point": mid, "z": [0, 0, 1]});
    let b = json!({"occurrence": gear["occurrence"], "edge": mid});
    run(&mut s, "joint.create", json!({"type": "rigid", "a": a, "b": b}));
    let strip = |s: &Session| {
        let names = s.doc.assembly.joints[0].b.snap.face_names();
        names.into_iter().find(|name| name.contains(":side:s1#1|") && name.ends_with(":start")).unwrap().clone()
    };
    assert_eq!(run(&mut s, "joint.list", json!({}))["errors"], json!([]));
    let old = strip(&s);
    run(&mut s, "gear.edit", json!({"component": gear["component"], "face_width": 12}));
    assert_eq!(run(&mut s, "joint.list", json!({}))["errors"], json!([]));
    assert_ne!(strip(&s), old);
}

/// The sides of the teeth are numbered in the order they are drawn: with another number of teeth
/// a name would be another tooth's, so a joint on one is reported as lost instead of moving there.
#[test]
fn a_joint_on_a_tooth_flank_is_reported_lost_when_the_tooth_count_changes() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    // The tip land of the tooth on +x: a flat face at the tip radius, 22 mm.
    let r = run(&mut s, "joint.origin", json!({"name": "Tip", "occurrence": g["occurrence"], "face": [21.999, 0, 5]}));
    assert!(r.is_object(), "{r}");
    let face = |s: &Session| s.doc.assembly.origins.first().map(|o| format!("{:?}", o.origin.snap)).unwrap_or_default();
    let before = face(&s);
    assert!(before.contains(":side"), "{before}");
    run(&mut s, "gear.edit", json!({"component": g["component"], "teeth": 30}));
    assert_eq!(face(&s), before, "left on the face that is gone");
    // With the same teeth a flank's name stays its own.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "gear.edit", json!({"component": g["component"], "face_width": 12}));
    assert_ne!(face(&s), before);
}

/// A point of the tooth outline is numbered along it: with more flank points the same id is
/// another point, so an origin on it is left to be reported as lost.
#[test]
fn an_origin_on_a_tooth_outline_point_is_not_moved_to_another_outline() {
    let mut s = crate::session();
    let g = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    let comp = g["component"].as_u64().unwrap();
    let (sketch, point) = s
        .doc
        .features
        .iter()
        .filter(|f| f.component == comp)
        .find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => sketch.points.last().map(|p| (f.id, p.id.clone())),
            _ => None,
        })
        .unwrap();
    run(&mut s, "joint.origin", json!({"name": "On", "occurrence": g["occurrence"], "sketch": sketch, "point": point}));
    let snap = |s: &Session| s.doc.assembly.origins.first().map(|o| format!("{:?}", o.origin.snap)).unwrap_or_default();
    let before = snap(&s);
    run(&mut s, "gear.edit", json!({"component": g["component"], "flank_points": 16}));
    assert_eq!(snap(&s), before, "left on the outline that is gone");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "gear.edit", json!({"component": g["component"], "face_width": 12}));
    assert_ne!(snap(&s), before);
}

/// The reply names the component the gear made as the design holds it: a name is trimmed, and a
/// blank one is numbered like any new component.
#[test]
fn the_reply_names_the_gears_component_as_the_design_holds_it() {
    let mut s = crate::session();
    let padded = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "name": "  Drive  "}));
    assert_eq!(padded["name"], json!("Drive"), "{padded}");
    let blank = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10, "name": "   "}));
    let held = s.doc.components.iter().find(|c| Some(c.id) == blank["component"].as_u64()).map(|c| c.name.clone());
    assert_eq!(blank["name"].as_str(), held.as_deref(), "{blank}");
    assert_ne!(blank["name"], json!("   "), "{blank}");
    // The name the reply gives finds the gear again.
    let found = run(&mut s, "component.activate", json!({"component": padded["name"]}));
    assert_eq!(found["active"], padded["component"], "{found}");
}

/// #42639: a gear's material, colour and name are its body's, and Edit Gear builds a new body. In
/// every kind of gear, and from one kind to another, it is the same body to the user.
#[test]
fn edit_gear_keeps_the_bodys_name_material_and_colour() {
    let kinds = [
        ("spur", json!({}), json!({"backlash": 0.1})),
        ("axle hole", json!({"bore_diameter": 6}), json!({"teeth": 24})),
        ("helical", json!({"helix_angle": 20}), json!({"face_width": 12})),
        ("double helical", json!({"helix_angle": 20, "double_helical": true}), json!({"backlash": 0.1})),
        ("internal", json!({"internal": true}), json!({"rim_thickness": 6})),
        ("spur to double helical", json!({}), json!({"helix_angle": 20, "double_helical": true})),
        ("spur to internal", json!({}), json!({"internal": true})),
    ];
    for (kind, extra, change) in kinds {
        let mut s = crate::session();
        let mut p = json!({"module": 2, "teeth": 20, "face_width": 10});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let gear = run(&mut s, "gear.insert", p);
        run(&mut s, "body.rename", json!({"body": "Body1", "name": "Pinion"}));
        run(&mut s, "material.assign", json!({"bodies": ["Pinion"], "material": "Brass"}));
        run(&mut s, "appearance.assign", json!({"bodies": ["Pinion"], "color": "#112233"}));
        let look = s.doc.appearances.bodies.get("Pinion").cloned();
        assert!(look.is_some(), "{kind}");
        // The mass of a cubic millimetre: brass before and after.
        let density = |s: &mut Session| {
            let b = bodies(s);
            assert_eq!((b.len(), b[0]["name"].as_str()), (1, Some("Pinion")), "{kind}: {b:?}");
            b[0]["mass_g"].as_f64().unwrap() / b[0]["volume_mm3"].as_f64().unwrap()
        };
        let (brass, before) = (density(&mut s), volume(&mut s));
        let mut edit = change;
        edit["component"] = gear["component"].clone();
        let undo = s.undo.len();
        run(&mut s, "gear.edit", edit);
        assert_eq!(s.undo.len(), undo + 1, "{kind}: one undo step");
        assert!((density(&mut s) - brass).abs() < 1e-9 && brass > 0.008, "{kind}: {brass}");
        assert_eq!(s.doc.body_material("Pinion"), "Brass", "{kind}");
        assert_eq!(s.doc.appearances.bodies.get("Pinion").cloned(), look, "{kind}");
        run(&mut s, "edit.undo", json!({}));
        assert!((volume(&mut s) - before).abs() < 1e-6 && density(&mut s) > 0.008, "{kind}: undone");
    }
}

/// What else is saved under the body's name stays with a gear that was never renamed, placed
/// twice, between other bodies: left out of the mass, its collision shape, hidden. The other
/// bodies keep their names.
#[test]
fn edit_gear_keeps_what_is_saved_under_a_default_body_name() {
    let mut s = crate::session();
    let block = |x: f64| json!({"corner": [x, 0, 0], "length": 5, "width": 5, "height": 5});
    run(&mut s, "solid.box", block(60.0));
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", block(80.0));
    run(&mut s, "occurrence.copy", json!({"component": gear["component"], "translate": [0, 60, 0]}));
    run(&mut s, "body.mass", json!({"body": "Body2", "include": false}));
    run(&mut s, "body.collision", json!({"body": "Body2", "shape": "cylinder"}));
    run(&mut s, "browser.visibility", json!({"items": ["Body2"], "visible": false}));
    let names = |s: &Session| {
        let mut names: Vec<_> = s.model.state().bodies.iter().map(|b| (b.name.clone(), s.doc.model_body_component(b))).collect();
        names.sort();
        names
    };
    let held = |s: &Session| (s.doc.massless_bodies.clone(), s.doc.collision_shapes.clone(), s.visibility.hidden_bodies.clone());
    let (names_before, before) = (names(&s), held(&s));
    assert!(before.0.contains("Body2") && before.1.contains_key("Body2") && before.2.iter().any(|n| n == "Body2"));
    run(&mut s, "gear.edit", json!({"component": gear["component"], "teeth": 24}));
    assert_eq!(names(&s), names_before);
    assert_eq!(held(&s), before);
    assert_eq!(s.doc.occurrences.iter().filter(|o| Some(o.component) == gear["component"].as_u64()).count(), 2);
}

/// The teeth are built again at the end of the timeline. A later cut that names the gear's body
/// has none to cut then: the edit is refused as before, with the design as it was.
#[test]
fn edit_gear_under_a_later_cut_of_its_body_is_still_refused() {
    let mut s = crate::session();
    let gear = run(&mut s, "gear.insert", json!({"module": 2, "teeth": 20, "face_width": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let cut = json!({"radius": 1, "height": 30, "base": [5, 0, -5], "axis": [0, 0, 1], "operation": "cut", "targets": ["Body1"], "name": "Later"});
    run(&mut s, "solid.cylinder", cut);
    let (doc, undo) = (s.doc.clone(), s.undo.len());
    let why = s.execute("gear.edit", &json!({"component": gear["component"], "teeth": 24})).unwrap_err().to_string();
    assert!(why.contains("Later"), "{why}");
    assert_eq!(s.doc, doc);
    assert_eq!(s.undo.len(), undo);
}
