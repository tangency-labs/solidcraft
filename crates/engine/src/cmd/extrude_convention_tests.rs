#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::Session;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, ExtrudeConvention, FeatureKind};
use solidcraft_geom::MeshGeom;

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.execute(cmd, &params).unwrap_or_else(|e| panic!("{cmd}: {e}"));
}

fn fixture(settings: Value) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch":"Square","distance":"10 mm","direction":"symmetric","operation":"new","name":"Depth","body_name":"Block"});
    p.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    run(&mut s, "solid.extrude", p);
    s
}

fn check(s: &Session, lo: f64, hi: f64) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let st = s.model.state();
    let body = st.body("Block").unwrap();
    let bounds = body.mesh().bounds();
    assert!((bounds.min.z - lo).abs() < 1e-7 && (bounds.max.z - hi).abs() < 1e-7, "{bounds:?}");
    let m = solidcraft_kernel::measure(&body.body).unwrap();
    assert!((m.volume - 100.0 * (hi - lo)).abs() < 1e-7, "{m:?}");
    assert!((m.centroid.z - (lo + hi) * 0.5).abs() < 1e-7);
}

#[test]
fn symmetric_extrude_total_distance_is_centered_and_follows_parameters() {
    for distance in ["10 mm", "-10 mm"] {
        let mut s = fixture(json!({"distance":distance,"from":[0,0,2],"start_offset":"3 mm"}));
        check(&s, 0.0, 10.0);
        let FeatureKind::Extrude { extent, .. } = &s.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
        assert_eq!(extent.convention, ExtrudeConvention::TotalDistance);
        let name = s.doc.find_feature("Depth").unwrap().param_names[0].clone();
        run(&mut s, "parameters.change", json!({"name":name,"expression":"20 mm"}));
        check(&s, -5.0, 15.0);
        run(&mut s, "edit.undo", json!({}));
        check(&s, 0.0, 10.0);
        check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), 0.0, 10.0);
    }
}

#[test]
fn symmetric_extrude_switch_from_one_side_keeps_total_thickness() {
    let mut s = fixture(json!({"direction":"positive","convention":"legacy_per_side"}));
    check(&s, 0.0, 10.0);
    run(&mut s, "timeline.edit", json!({"feature":"Depth","set":{"extent":{"direction":"symmetric"}}}));
    check(&s, -5.0, 5.0);
    run(&mut s, "edit.undo", json!({}));
    check(&s, 0.0, 10.0);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Depth","command":"solid.extrude","params":{"sketch":"Square","distance":"10 mm","direction":"symmetric","body_name":"Block"}}),
    );
    check(&s, -5.0, 5.0);
}

#[test]
fn symmetric_extrude_legacy_missing_marker_preserves_geometry_and_edits() {
    let s = fixture(json!({"convention":"legacy_per_side"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/21");
    for f in saved["features"].as_array_mut().unwrap() {
        if f["type"] == "extrude" {
            f["extent"].as_object_mut().unwrap().remove("convention");
        }
    }
    let mut s = Session::new(Document::from_json(&saved.to_string()).unwrap());
    check(&s, -10.0, 10.0);
    run(&mut s, "timeline.edit", json!({"feature":"Depth","set":{"extent":{"distance":"12 mm"}}}));
    check(&s, -12.0, 12.0);
    run(&mut s, "edit.undo", json!({}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Depth","command":"solid.extrude","params":{"sketch":"Square","distance":"10 mm","direction":"symmetric","body_name":"Block"}}),
    );
    check(&s, -10.0, 10.0);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), -10.0, 10.0);
}

#[test]
fn symmetric_extrude_through_all_keeps_reach_and_two_sides_keep_independent_distances() {
    let mut s = fixture(json!({"distance2":"3 mm"}));
    check(&s, -3.0, 10.0);
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,100],"body_name":"FarAbove"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,-110],"body_name":"FarBelow"}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":"Square","direction":"symmetric","through_all":true,"operation":"cut","targets":["FarAbove","FarBelow"]}),
    );
    assert!(s.model.state().body("FarAbove").is_none());
    assert!(s.model.state().body("FarBelow").is_none());
}

#[test]
fn symmetric_extrude_invalid_convention_is_atomic() {
    let mut s = fixture(json!({}));
    let before = s.doc.to_json();
    for convention in [json!("unknown"), json!(7), Value::Null] {
        assert!(s.execute("solid.extrude", &json!({"sketch":"Square","distance":10,"direction":"symmetric","convention":convention})).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn symmetric_extrude_thin_wall_uses_total_distance() {
    let s = fixture(json!({"thin":true,"thickness":"2 mm"}));
    let st = s.model.state();
    let body = st.body("Block").unwrap();
    let b = body.mesh().bounds();
    assert!((b.min.z + 5.0).abs() < 1e-7 && (b.max.z - 5.0).abs() < 1e-7);
    // A centred 2 mm wall around a 10 mm square: (12² - 8²) × 10.
    assert!((solidcraft_kernel::measure(&body.body).unwrap().volume - 800.0).abs() < 1e-7);
}

/// Symmetric with To Object runs to the object and as far the other way from the start, whatever
/// the distance convention, above or below the sketch (#11431).
#[test]
fn symmetric_extrude_to_object_reaches_as_far_on_both_sides() {
    for convention in ["total_distance", "legacy_per_side"] {
        check(&fixture(json!({"to":[0,0,10],"convention":convention})), -10.0, 10.0);
    }
    check(&fixture(json!({"to":[0,0,-10]})), -10.0, 10.0);
    // 3 mm past the object on its side, and as far on the other.
    check(&fixture(json!({"to":[0,0,10],"to_offset":"3 mm"})), -13.0, 13.0);
    // Both sides are measured from the start, not from the sketch.
    check(&fixture(json!({"to":[0,0,10],"start_offset":"4 mm"})), -2.0, 10.0);
    check(&fixture(json!({"to":[0,0,10],"from":[0,0,4]})), -2.0, 10.0);
    // One Side still stops at the object.
    check(&fixture(json!({"to":[0,0,10],"direction":"positive"})), 0.0, 10.0);

    // A face of another body, which is followed when it moves.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":"5 mm","corner":[30,0,20],"body_name":"Target","name":"Target"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":"Square","to":[35,5,25],"direction":"symmetric","operation":"new","name":"Depth","body_name":"Block"}),
    );
    check(&s, -25.0, 25.0);
    let height = s.doc.find_feature("Target").unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"8 mm"}));
    check(&s, -28.0, 28.0);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), -28.0, 28.0);
}

/// `auto` looks both ways for a symmetric extrude To Object, as it does by distance: one half runs
/// down into the plate the sketch is on, whichever side the object is (#11431).
#[test]
fn symmetric_extrude_to_object_is_a_cut_when_either_side_enters_a_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"corner":[-15,-15,-20],"body_name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    let auto = |extra: Value| {
        let mut p = json!({"sketch":"Square","direction":"symmetric"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        crate::auto_operation(&s, &p).unwrap()
    };
    assert_eq!(auto(json!({"distance":"20 mm"})), Some("cut"));
    assert_eq!(auto(json!({"to":[0,0,10]})), Some("cut"), "object above the plate");
    assert_eq!(auto(json!({"to":[0,0,-10]})), Some("cut"), "object inside the plate");
    assert_eq!(auto(json!({"to":[0,0,10],"direction":"positive"})), Some("join"), "One Side only goes up");
}

/// With Symmetric Offset, each side starts the offset away from the sketch: the first ends at the
/// object and the other mirrors it. An object back across the sketch from the start is refused.
#[test]
fn symmetric_extrude_to_object_with_symmetric_offset_leaves_the_gap_in_the_middle() {
    for (to, offset) in [(10, "4 mm"), (-10, "-4 mm")] {
        let s = fixture(json!({"to":[0,0,to],"start_offset":offset,"symmetric_offset":true}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let bounds: Vec<_> = s.model.state().bodies.iter().map(|b| b.mesh().bounds()).collect();
        let low = bounds.iter().map(|b| b.min.z).fold(f64::MAX, f64::min);
        let high = bounds.iter().map(|b| b.max.z).fold(f64::MIN, f64::max);
        assert!((low + 10.0).abs() < 1e-7 && (high - 10.0).abs() < 1e-7, "{bounds:?}");
        let volume: f64 = s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).sum();
        assert!((volume - 1200.0).abs() < 1e-7, "{volume}");
    }
    let mut s = fixture(json!({}));
    let error = s
        .execute(
            "solid.extrude",
            &json!({"sketch":"Square","to":[0,0,-10],"direction":"symmetric","start_offset":"4 mm","symmetric_offset":true,"operation":"new"}),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("must lie past the start offset"), "{error}");
}

/// A taper drafts both sides of a symmetric extrude To Object from the start plane.
#[test]
fn symmetric_extrude_to_object_tapers_both_sides() {
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap();
    let to = volume(&fixture(json!({"to":[0,0,10],"taper":"-5 deg"})));
    let distance = volume(&fixture(json!({"distance":"20 mm","taper":"-5 deg"})));
    assert!((to.volume - distance.volume).abs() < 1e-7, "{to:?} {distance:?}");
    assert!(to.centroid.z.abs() < 1e-7, "{to:?}");
}

/// A curved face or one at a slant has no one distance to repeat on the other side: refused in
/// words, not built on one side.
#[test]
fn symmetric_extrude_to_a_curved_or_slanted_face_is_refused() {
    let mut s = fixture(json!({}));
    run(&mut s, "solid.cylinder", json!({"radius":20,"height":40,"base":[5,-20,40],"axis":[0,1,0],"body_name":"Round"}));
    let request = |direction: &str| json!({"sketch":"Square","to":[5,5,20],"direction":direction,"operation":"new"});
    let error = s.execute("solid.extrude", &request("symmetric")).unwrap_err().to_string();
    assert!(error.contains("Symmetric with To Object on a curved face"), "{error}");
    run(&mut s, "solid.extrude", request("positive"));
    let sheet = |direction: &str| json!({"sketch":"Square","to":[5,5,20],"direction":direction});
    let error = s.execute("surface.extrude", &sheet("symmetric")).unwrap_err().to_string();
    assert!(error.contains("both sides (symmetric or a second side) with To Object on a curved or slanted face"), "{error}");
    run(&mut s, "surface.extrude", sheet("positive"));
}

/// Designs saved while Symmetric with To Object built one side only keep that body, as One Side.
#[test]
fn saved_symmetric_extrudes_to_an_object_keep_their_one_side() {
    let mut s = fixture(json!({"to":[0,0,10]}));
    run(&mut s, "surface.extrude", json!({"sketch":"Square","to":[0,0,10],"direction":"symmetric","name":"Sheet","body_name":"Sheet"}));
    check(&s, -10.0, 10.0);
    assert_z(&s, "Sheet", -10.0, 10.0);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/98");
    saved.as_object_mut().unwrap().remove("format_pending");
    let s = Session::new(Document::from_json(&saved.to_string()).unwrap());
    check(&s, 0.0, 10.0);
    assert_z(&s, "Sheet", 0.0, 10.0);
}

/// The z range of surface body `name`.
fn sheet_z(s: &Session, name: &str) -> (f64, f64) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let st = s.model.state();
    let bounds = st.body(name).unwrap().mesh().bounds();
    (bounds.min.z, bounds.max.z)
}

fn assert_z(s: &Session, name: &str, lo: f64, hi: f64) {
    let (z0, z1) = sheet_z(s, name);
    assert!((z0 - lo).abs() < 1e-7 && (z1 - hi).abs() < 1e-7, "{name}: {z0}..{z1}, want {lo}..{hi}");
}

/// A symmetric surface extrude reads its distance as a solid one does: the total, split evenly
/// around the start plane, through a redefine and a save.
#[test]
fn surface_extrude_symmetric_distance_is_the_total_like_solid_extrude() {
    let mut s = fixture(json!({}));
    run(&mut s, "surface.extrude", json!({"sketch":"Square","distance":"10 mm","direction":"symmetric","name":"Sheet","body_name":"Sheet"}));
    assert_z(&s, "Sheet", -5.0, 5.0);
    let FeatureKind::SurfaceExtrude { extent, .. } = &s.doc.find_feature("Sheet").unwrap().kind else { panic!("surface extrude") };
    assert_eq!(extent.convention, ExtrudeConvention::TotalDistance);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Sheet","command":"surface.extrude","params":{"sketch":"Square","distance":"10 mm","direction":"symmetric","body_name":"Sheet"}}),
    );
    assert_z(&s, "Sheet", -5.0, 5.0);
    assert_z(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), "Sheet", -5.0, 5.0);
    // A one-sided surface extrude made symmetric splits its distance too, as a solid one does.
    run(&mut s, "surface.extrude", json!({"sketch":"Square","distance":"10 mm","convention":"legacy_per_side","name":"Wall","body_name":"Wall"}));
    assert_z(&s, "Wall", 0.0, 10.0);
    run(&mut s, "timeline.edit", json!({"feature":"Wall","set":{"extent":{"direction":"symmetric"}}}));
    assert_z(&s, "Wall", -5.0, 5.0);
}

/// Surface extrudes saved before they matched solid ones stored `legacy_per_side` (or, older
/// still, no marker): they rebuild the distance on each side, and keep it through edits.
#[test]
fn older_symmetric_surface_extrudes_keep_the_distance_on_each_side() {
    let mut s = fixture(json!({}));
    run(
        &mut s,
        "surface.extrude",
        json!({"sketch":"Square","distance":"10 mm","direction":"symmetric","convention":"legacy_per_side","name":"Sheet","body_name":"Sheet"}),
    );
    assert_z(&s, "Sheet", -10.0, 10.0);
    let marked: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let mut unmarked = marked.clone();
    unmarked["format"] = json!("solidcraft/21");
    unmarked.as_object_mut().unwrap().remove("format_pending");
    for f in unmarked["features"].as_array_mut().unwrap() {
        if let Some(extent) = f.get_mut("extent").and_then(Value::as_object_mut) {
            extent.remove("convention");
        }
    }
    for saved in [marked, unmarked] {
        let mut s = Session::new(Document::from_json(&saved.to_string()).unwrap());
        assert_z(&s, "Sheet", -10.0, 10.0);
        run(&mut s, "timeline.edit", json!({"feature":"Sheet","set":{"extent":{"distance":"12 mm"}}}));
        assert_z(&s, "Sheet", -12.0, 12.0);
        run(
            &mut s,
            "timeline.redefine",
            json!({"feature":"Sheet","command":"surface.extrude","params":{"sketch":"Square","distance":"10 mm","direction":"symmetric","body_name":"Sheet"}}),
        );
        assert_z(&s, "Sheet", -10.0, 10.0);
    }
}

/// A second distance goes the other way from the first side (#2700): along the normal when the
/// first side goes against it, whether by `direction: negative` or by a negative distance.
#[test]
fn a_second_distance_goes_the_other_way_from_the_first_side() {
    for (settings, lo, hi) in [
        (json!({"direction":"positive","distance":"10 mm","distance2":"4 mm"}), -4.0, 10.0),
        (json!({"direction":"negative","distance":"10 mm","distance2":"4 mm"}), -10.0, 4.0),
        // A sign only turns its own side over: Distance 2 stays where Direction puts it, so a
        // negative Distance 1 leaves the span between the two ends.
        (json!({"direction":"positive","distance":"-10 mm","distance2":"4 mm"}), -10.0, -4.0),
        (json!({"direction":"negative","distance":"-10 mm","distance2":"4 mm"}), 4.0, 10.0),
    ] {
        let s = fixture(settings.clone());
        check(&s, lo, hi);
        // Saved and opened again, it keeps its sides.
        check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()), lo, hi);
    }
}

/// Through all on one side and a distance on the other, either way round (#2700). A 40 mm cube
/// round the origin, and an r5 hole sketched 10 mm above its middle: through all goes 10 mm up
/// or 30 mm down to the cube's faces, and the 5 mm goes the other way.
#[test]
fn through_all_on_either_side_with_a_distance_on_the_other() {
    let hole = std::f64::consts::PI * 25.0;
    for (direction, depth) in [("positive", 15.0), ("negative", 35.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":40,"corner":[-20,-20,-20],"body_name":"Box"}));
        run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":10,"name":"Above"}));
        run(&mut s, "sketch.create", json!({"plane":"Above","name":"Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch":"Hole","through_all":true,"distance2":"5 mm","direction":direction,"operation":"cut","targets":["Box"]}),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let st = s.model.state();
        let m = solidcraft_kernel::measure(&st.body("Box").unwrap().body).unwrap();
        // The hole's depth from the volume removed (within the circle's measuring precision).
        let deep = (64000.0 - m.volume) / hole;
        assert!((deep - depth).abs() < 0.05, "{direction}: {deep} deep, want {depth}");
    }
}

/// The second side takes the extent types of the first (#18691): Through All, or To Object with
/// its own offset. A 40 mm cube round the origin, and an r5 hole sketched 10 mm above its
/// middle: the first side goes up and the second down, so the removed depth is how far each
/// reaches added together.
#[test]
fn the_second_side_takes_through_all_and_to_object() {
    let hole = std::f64::consts::PI * 25.0;
    for (settings, depth) in [
        // Both sides through all: 10 mm up to the top face and 30 mm down to the bottom one.
        (json!({"through_all":true,"through_all2":true}), 40.0),
        // A distance up and through all down.
        (json!({"distance":"5 mm","through_all2":true}), 35.0),
        // To the bottom face, picked at a point on it; the offset carries the end 5 mm short.
        (json!({"distance":"5 mm","to2":[0,0,-20]}), 35.0),
        (json!({"distance":"5 mm","to2":[0,0,-20],"to_offset2":"-5 mm"}), 30.0),
        // Through all up, to an object down.
        (json!({"through_all":true,"to2":[0,0,-20]}), 40.0),
        // To an object up and through all down.
        (json!({"to":[0,0,20],"through_all2":true}), 40.0),
        // To an object on both sides.
        (json!({"to":[0,0,20],"to2":[0,0,-20]}), 40.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":40,"corner":[-20,-20,-20],"body_name":"Box"}));
        run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":10,"name":"Above"}));
        run(&mut s, "sketch.create", json!({"plane":"Above","name":"Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch":"Hole","operation":"cut","targets":["Box"],"name":"Bore"});
        p.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
        run(&mut s, "solid.extrude", p);
        let removed = |s: &Session| {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{settings}: {:?}", s.model.results);
            let st = s.model.state();
            (64000.0 - solidcraft_kernel::measure(&st.body("Box").unwrap().body).unwrap().volume) / hole
        };
        let deep = removed(&s);
        assert!((deep - depth).abs() < 0.05, "{settings}: {deep} deep, want {depth}");
        // Saved and opened again, it keeps both extents.
        let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        let deep = removed(&reopened);
        assert!((deep - depth).abs() < 0.05, "{settings} reopened: {deep} deep, want {depth}");
    }
}

/// A Join whose two To Object sides end on different bodies joins both of them, and the second
/// side is for Two Sides: a symmetric extrude refuses it (#18691).
#[test]
fn a_join_to_objects_on_both_sides_joins_both_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":5,"corner":[-10,-10,5],"body_name":"Up"}));
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":5,"corner":[-10,-10,-10],"body_name":"Down"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Pin"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Pin","to":[0,0,5],"to2":[0,0,-5],"operation":"join","name":"Pin"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "the pin, Up and Down are one body: {:?}", st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>());
    let volume = solidcraft_kernel::measure(&st.bodies[0].body).unwrap().volume;
    let want = 2.0 * 20.0 * 20.0 * 5.0 + std::f64::consts::PI * 4.0 * 10.0;
    assert!((volume - want).abs() < 0.5, "{volume} mm3, want {want}");
    for second in [json!({"through_all2":true}), json!({"to2":[0,0,-5]})] {
        let mut p = json!({"sketch":"Pin","distance":"3 mm","direction":"symmetric","operation":"new","name":"Sym"});
        p.as_object_mut().unwrap().extend(second.as_object().unwrap().clone());
        assert!(s.execute("solid.extrude", &p).is_err(), "{second}: a symmetric extrude has no second extent");
    }
}

/// The second side's To Object ends on a level, so it takes a plane parallel to the sketch, a vertex
/// or a point; a curved or slanted face is refused, not flattened (#18691). A pin 10 mm above a
/// plate's middle goes down: the flank of a horizontal cylinder and the slope of a wedge are
/// refused with the reason, the plate's top face is not.
#[test]
fn the_second_side_refuses_a_to_object_that_is_curved_or_slanted() {
    let cases: Vec<(&str, Box<dyn Fn(&mut Session)>, serde_json::Value)> = vec![
        (
            "a cylinder's flank",
            Box::new(|s: &mut Session| {
                run(s, "sketch.create", json!({"plane":"YZ","name":"Round"}));
                run(s, "sketch.circle.center", json!({"center":[0,-30],"radius":10}));
                run(s, "sketch.finish", json!({}));
                run(s, "solid.extrude", json!({"sketch":"Round","distance":40,"direction":"symmetric","name":"Target","body_name":"Target"}));
            }),
            json!([0, 0, -20]),
        ),
        (
            "a slanted plane",
            Box::new(|s: &mut Session| {
                // An XZ sketch's y runs along -Z: the wedge is at Z -40 up to a slope from -30 to -20.
                run(s, "sketch.create", json!({"plane":"XZ","name":"Wedge"}));
                run(s, "sketch.line", json!({"points": [[-20,40],[20,40],[20,20],[-20,30]], "closed": true}));
                run(s, "sketch.finish", json!({}));
                run(s, "solid.extrude", json!({"sketch":"Wedge","distance":30,"direction":"symmetric","name":"Target","body_name":"Target"}));
            }),
            json!([0, 0, -25]),
        ),
    ];
    for (what, build, pick) in cases {
        let mut s = Session::default();
        build(&mut s);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what} target: {:?}", s.model.results);
        run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":10,"name":"Above"}));
        run(&mut s, "sketch.create", json!({"plane":"Above","name":"Pin"}));
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":2}));
        run(&mut s, "sketch.finish", json!({}));
        let refused = s.execute("solid.extrude", &json!({"sketch":"Pin","distance":"5 mm","to2":pick,"operation":"new","name":"Pin"}));
        let mut errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        errors.extend(refused.err().map(|e| e.to_string()));
        assert!(
            errors.iter().any(|e| e.contains("not supported yet") && e.contains("second side")),
            "{what}: want a typed refusal naming the second side, got {errors:?}"
        );
    }
}

/// Through all keeps the side a saved negative distance points to (#10415): switching an inward
/// cut to Through All must not turn it to the plane's positive side. A 40 mm cube round the
/// origin, and an r5 hole sketched 10 mm above its middle: positive reaches 10 mm up to the
/// cube's top face, negative reaches 30 mm down to its bottom face.
#[test]
fn through_all_follows_the_sign_of_the_saved_distance() {
    let hole = std::f64::consts::PI * 25.0;
    for (distance, depth) in [("5 mm", 10.0), ("-5 mm", 30.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":40,"corner":[-20,-20,-20],"body_name":"Box"}));
        run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":10,"name":"Above"}));
        run(&mut s, "sketch.create", json!({"plane":"Above","name":"Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5}));
        run(&mut s, "sketch.finish", json!({}));
        run(
            &mut s,
            "solid.extrude",
            json!({"sketch":"Hole","through_all":true,"distance":distance,"direction":"positive","operation":"cut","targets":["Box"]}),
        );
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let st = s.model.state();
        let m = solidcraft_kernel::measure(&st.body("Box").unwrap().body).unwrap();
        let deep = (64000.0 - m.volume) / hole;
        assert!((deep - depth).abs() < 0.05, "{distance}: {deep} deep, want {depth}");
    }
}

/// Designs saved before a negative distance turned Through All over (format 51 and older) took
/// the side from Direction alone; opening one keeps that side, and saving it again too (#13198).
/// The cube and hole of the test above, with a negative saved distance: 10 mm deep is the side
/// above the sketch, 30 mm the side below it.
#[test]
fn an_older_through_all_with_a_negative_distance_keeps_its_side() {
    let hole = std::f64::consts::PI * 25.0;
    let deep = |s: &Session| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let st = s.model.state();
        (64000.0 - solidcraft_kernel::measure(&st.body("Box").unwrap().body).unwrap().volume) / hole
    };
    for (direction, today, older) in [("negative", 10.0, 30.0), ("positive", 30.0, 10.0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":40,"corner":[-20,-20,-20],"body_name":"Box"}));
        run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":10,"name":"Above"}));
        run(&mut s, "sketch.create", json!({"plane":"Above","name":"Hole"}));
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":5}));
        run(&mut s, "sketch.finish", json!({}));
        let cut = json!({"sketch":"Hole","through_all":true,"distance":"-5 mm","direction":direction,"operation":"cut","targets":["Box"]});
        run(&mut s, "solid.extrude", cut);
        assert!((deep(&s) - today).abs() < 0.05, "{direction}: {} deep, want {today}", deep(&s));
        let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
        assert!((deep(&reopened) - today).abs() < 0.05, "{direction} reopened: {} deep, want {today}", deep(&reopened));
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        saved["format"] = json!("solidcraft/51");
        saved.as_object_mut().unwrap().remove("format_pending");
        let old = Session::new(Document::from_json(&saved.to_string()).unwrap());
        assert!((deep(&old) - older).abs() < 0.05, "{direction} format 51: {} deep, want {older}", deep(&old));
        let again = Session::new(Document::from_json(&old.doc.to_json()).unwrap());
        assert!((deep(&again) - older).abs() < 0.05, "{direction} saved again: {} deep, want {older}", deep(&again));
    }
}

/// Designs saved before #2700 ignored `direction` on a two-sided extrude; opening one keeps its
/// shape: its first distance still goes along the normal.
#[test]
fn an_older_reversed_two_sided_extrude_keeps_its_shape() {
    let s = fixture(json!({"direction":"negative","distance":"10 mm","distance2":"4 mm"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/27");
    saved.as_object_mut().unwrap().remove("format_pending");
    let s = Session::new(Document::from_json(&saved.to_string()).unwrap());
    check(&s, -4.0, 10.0);
    let FeatureKind::Extrude { extent, .. } = &s.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
    assert_eq!(extent.direction, solidcraft_doc::Direction::Positive);
}

/// Designs saved before entered distances kept their sides sent Distance 2 to the other side of
/// a negative first distance. Opening one keeps that, for an expression too and after its
/// parameter changes, and leaves the distance and its named input as they were.
#[test]
fn an_older_two_sided_extrude_with_a_negative_distance_keeps_its_sides() {
    let mut base = fixture(json!({"direction":"positive","distance":"10 mm","distance2":"10 mm"}));
    run(&mut base, "parameters.add", json!({"name":"width","expression":"20 mm"}));
    let mut saved: Value = serde_json::from_str(&base.doc.to_json()).unwrap();
    // Format 50 predates the v51 second-side migration. A moving current-1 tag
    // can already include that migration after unrelated format changes.
    saved["format"] = json!("solidcraft/50");
    saved.as_object_mut().unwrap().remove("format_pending");
    for (distance, lo, hi) in [("-width", -20.0, 10.0), ("-0 mm", -10.0, 0.0), ("-10 mm", -10.0, 10.0)] {
        let mut file = saved.clone();
        for f in file["features"].as_array_mut().unwrap() {
            if f["type"] == "extrude" {
                f["extent"]["distance"] = json!(distance);
            }
        }
        let mut opened = Session::new(Document::from_json(&file.to_string()).unwrap());
        check(&opened, lo, hi);
        let FeatureKind::Extrude { extent, .. } = &opened.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
        assert_eq!(extent.distance, distance);
        if distance == "-width" {
            run(&mut opened, "parameters.change", json!({"name":"width","expression":"15 mm"}));
            check(&opened, -15.0, 10.0);
        }
        check(&Session::new(Document::from_json(&opened.doc.to_json()).unwrap()), if distance == "-width" { -15.0 } else { lo }, hi);
    }
}

#[test]
fn through_all_reach_uses_exact_body_bounds() {
    let s = fixture(json!({"direction": "positive", "distance": "10 mm"}));
    let st = s.model.state();
    let reach = super::through_all_reach(&st, &json!({"through_all": true}), cad_values::Vec3::ZERO);
    assert!(reach.is_some());
    let reach = reach.unwrap();
    assert!(reach > 10.0);
}

#[test]
fn symmetric_extrude_with_symmetric_offset_leaves_clearance_gap_and_follows_parameters() {
    let mut s = fixture(json!({
        "distance": "10 mm",
        "direction": "symmetric",
        "start_offset": "3 mm",
        "symmetric_offset": true,
    }));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 2);
    let b0 = &st.bodies[0];
    let b1 = &st.bodies[1];
    let bounds0 = b0.mesh().bounds();
    let bounds1 = b1.mesh().bounds();
    let (neg, pos) = if bounds0.min.z < bounds1.min.z { (bounds0, bounds1) } else { (bounds1, bounds0) };
    assert!((neg.min.z - (-8.0)).abs() < 1e-7 && (neg.max.z - (-3.0)).abs() < 1e-7, "{neg:?}");
    assert!((pos.min.z - 3.0).abs() < 1e-7 && (pos.max.z - 8.0).abs() < 1e-7, "{pos:?}");
    let m0 = solidcraft_kernel::measure(&b0.body).unwrap();
    let m1 = solidcraft_kernel::measure(&b1.body).unwrap();
    assert!((m0.volume - 500.0).abs() < 1e-7 && (m1.volume - 500.0).abs() < 1e-7);

    // Changing the distance expression stretches both wings outward, leaving the clearance gap intact.
    let name = s.doc.find_feature("Depth").unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name": name, "expression": "20 mm"}));
    let st = s.model.state();
    let bounds0 = st.bodies[0].mesh().bounds();
    let bounds1 = st.bodies[1].mesh().bounds();
    let (neg, pos) = if bounds0.min.z < bounds1.min.z { (bounds0, bounds1) } else { (bounds1, bounds0) };
    assert!((neg.min.z - (-13.0)).abs() < 1e-7 && (neg.max.z - (-3.0)).abs() < 1e-7, "{neg:?}");
    assert!((pos.min.z - 3.0).abs() < 1e-7 && (pos.max.z - 13.0).abs() < 1e-7, "{pos:?}");

    // Undo returns to original bounds.
    run(&mut s, "edit.undo", json!({}));
    let st = s.model.state();
    let bounds0 = st.bodies[0].mesh().bounds();
    let bounds1 = st.bodies[1].mesh().bounds();
    let (neg, pos) = if bounds0.min.z < bounds1.min.z { (bounds0, bounds1) } else { (bounds1, bounds0) };
    assert!((neg.min.z - (-8.0)).abs() < 1e-7 && (neg.max.z - (-3.0)).abs() < 1e-7);
    assert!((pos.min.z - 3.0).abs() < 1e-7 && (pos.max.z - 8.0).abs() < 1e-7);

    // Sketch attached to a wing cap keeps its attachment across parameter edits.
    let on_cap = s.execute("sketch.create", &json!({"plane": {"face": [5, 5, 8]}, "name": "OnPosCap", "project_edges": false})).unwrap()["sketch"]
        .as_u64()
        .unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "parameters.change", json!({"name": name, "expression": "20 mm"}));
    assert!((s.model.state().sketch(on_cap).unwrap().plane.origin.z - 13.0).abs() < 1e-7);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));

    // Serialization roundtrip preserves symmetric_offset and geometry.
    let reloaded = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reloaded.model.results.iter().all(|r| r.error.is_none()));
    let st = reloaded.model.state();
    assert_eq!(st.bodies.len(), 2);
    let FeatureKind::Extrude { extent, .. } = &reloaded.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
    assert!(extent.symmetric_offset);

    // Extrude Cut with symmetric offset leaves the central web untouched.
    let mut sc = Session::default();
    run(&mut sc, "solid.box", json!({"length": 40, "width": 40, "height": 40, "corner": [-20, -20, -20], "body_name": "Target"}));
    run(&mut sc, "sketch.create", json!({"plane": "XY", "name": "CutSquare"}));
    run(&mut sc, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [5, 5]}));
    run(&mut sc, "sketch.finish", json!({}));
    run(
        &mut sc,
        "solid.extrude",
        json!({
            "sketch": "CutSquare",
            "distance": "10 mm",
            "direction": "symmetric",
            "start_offset": "3 mm",
            "symmetric_offset": true,
            "operation": "cut",
            "targets": ["Target"],
        }),
    );
    assert!(sc.model.results.iter().all(|r| r.error.is_none()));
    let st_c = sc.model.state();
    let tb = st_c.body("Target").unwrap();
    let m_cut = solidcraft_kernel::measure(&tb.body).unwrap();
    // 64000 - 2 * (10 * 10 * 5) = 63000
    assert!((m_cut.volume - 63000.0).abs() < 1e-5, "volume {}", m_cut.volume);
}

#[test]
fn symmetric_offset_with_second_distance_is_rejected() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute(
            "solid.extrude",
            &json!({
                "sketch": "Square",
                "distance": "10 mm",
                "distance2": "4 mm",
                "direction": "symmetric",
                "start_offset": "3 mm",
                "symmetric_offset": true,
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(err.contains("symmetric offset with a second distance"), "unexpected error: {err}");

    let err_from = s
        .execute(
            "solid.extrude",
            &json!({
                "sketch": "Square",
                "distance": "10 mm",
                "direction": "symmetric",
                "from": [0, 0, 3],
                "symmetric_offset": true,
            }),
        )
        .unwrap_err()
        .to_string();
    assert!(err_from.contains("symmetric offset with From Object"), "unexpected error: {err_from}");
}

/// A body's exact volume.
fn volume_of(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume
}

/// A sketch on the plane parallel to XY at height `z`, holding `rect`'s rectangle.
fn rect_at(s: &mut Session, name: &str, z: f64, rect: [[f64; 2]; 2]) {
    run(s, "sketch.create", json!({"plane":{"origin":[0,0,z],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":name}));
    run(s, "sketch.rectangle.two_point", json!({"p0":rect[0],"p1":rect[1]}));
    run(s, "sketch.finish", json!({}));
}

fn project_rectangle(s: &mut Session) {
    run(
        s,
        "sketch.project",
        json!({"refs":[
            {"sketch":"BaseSketch","curve":"l1"},{"sketch":"BaseSketch","curve":"l2"},
            {"sketch":"BaseSketch","curve":"l3"},{"sketch":"BaseSketch","curve":"l4"}
        ]}),
    );
}

/// The default join still fills the centre, but tells the caller how to pick the rim (#32645).
#[test]
fn a_default_join_explains_the_offset_inside_a_projected_outline() {
    for (project, pick_rim, expected) in [(true, false, 49_072.0), (true, true, 42_928.0), (false, false, 42_928.0)] {
        let mut s = Session::default();
        let rectangle = json!({"center":[0,0],"corner":[40,25]});
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"BaseSketch"}));
        run(&mut s, "sketch.rectangle.center", rectangle.clone());
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance":"10 mm","body_name":"Bracket"}));
        run(&mut s, "sketch.create", json!({"plane":"XY","offset":"10 mm","name":"RimSketch"}));
        if project {
            project_rectangle(&mut s);
        } else {
            run(&mut s, "sketch.rectangle.center", rectangle);
        }
        run(&mut s, "sketch.offset", json!({"curves":["l1","l2","l3","l4"],"distance":"4 mm","side":[0,0]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params = json!({"sketch":"RimSketch","distance":"3 mm","operation":"join"});
        if pick_rim {
            params["profiles"] = json!([{"point":[38,0]}]);
        }
        let reply = s.execute("solid.extrude", &params).unwrap();
        let actual = volume_of(&s, "Bracket");
        assert!((actual - expected).abs() < 1e-6, "project={project}, pick_rim={pick_rim}: {actual}");
        if project && !pick_rim {
            let warning = reply["warning"].as_str().unwrap();
            assert!(warning.contains("projected outline") && warning.contains("profiles") && warning.contains("point"), "{warning}");
        } else {
            assert!(reply["warning"].is_null(), "{reply}");
        }
        if pick_rim {
            let mut edit =
                json!({"feature":reply["feature"],"command":"solid.extrude","params":{"sketch":"RimSketch","distance":"3 mm","operation":"join"}});
            let centre = s.execute("timeline.redefine", &edit).unwrap();
            assert!(centre["warning"].as_str().is_some_and(|w| w.contains("projected outline")), "{centre}");
            assert!((volume_of(&s, "Bracket") - 49_072.0).abs() < 1e-6);
            edit["params"] = params;
            let rim = s.execute("timeline.redefine", &edit).unwrap();
            assert!(rim["warning"].is_null(), "{rim}");
            assert!((volume_of(&s, "Bracket") - 42_928.0).abs() < 1e-6);
        }
    }
}

#[test]
fn a_default_join_ignores_a_disjoint_projected_outline() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":80,"width":50,"height":10,"corner":[-40,-25,0],"body_name":"Bracket"}));
    rect_at(&mut s, "BaseSketch", 0.0, [[-30.0, -10.0], [-10.0, 10.0]]);
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":"10 mm","name":"Pad"}));
    project_rectangle(&mut s);
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,-10],"p1":[30,10]}));
    run(&mut s, "sketch.finish", json!({}));
    let reply = s.execute("solid.extrude", &json!({"sketch":"Pad","distance":3,"operation":"join"})).unwrap();
    assert!(reply["warning"].is_null(), "{reply}");
    assert!((volume_of(&s, "Bracket") - 41_200.0).abs() < 1e-6);
}

#[test]
fn extrude_to_next_ends_at_the_first_face_in_its_way() {
    let mut s = Session::default();
    // A 20 x 20 slab from z = 20 to 22.
    rect_at(&mut s, "Under", 20.0, [[-5.0, -5.0], [15.0, 15.0]]);
    run(&mut s, "solid.extrude", json!({"sketch":"Under","distance":2,"operation":"new","body_name":"Slab"}));
    // A 10 x 10 post up from z = 0 runs to the slab's underside: 10 x 10 x 20.
    rect_at(&mut s, "Base", 0.0, [[0.0, 0.0], [10.0, 10.0]]);
    run(&mut s, "solid.extrude", json!({"sketch":"Base","to_next":true,"operation":"new","name":"Up","body_name":"Post"}));
    assert!((volume_of(&s, "Post") - 2000.0).abs() < 1e-6, "{}", volume_of(&s, "Post"));
    let FeatureKind::Extrude { extent, .. } = &s.doc.find_feature("Up").unwrap().kind else { panic!("extrude") };
    assert!(extent.to_next && !extent.through_all);
    // It saves `to_next`, and a design read back builds the same post.
    let saved = serde_json::to_value(&*s.doc).unwrap();
    let text = saved.to_string();
    assert!(text.contains("\"to_next\":true"));
    let read: Document = serde_json::from_value(saved).unwrap();
    assert_eq!(read, *s.doc);
    // `extent: to_next` says the same; started inside the slab, a cut runs on to where it leaves:
    // 4 x 4 x 1 out of the slab's 800.
    rect_at(&mut s, "Inside", 21.0, [[0.0, 0.0], [4.0, 4.0]]);
    run(&mut s, "solid.extrude", json!({"sketch":"Inside","extent":"to_next","operation":"cut","targets":["Slab"]}));
    assert!((volume_of(&s, "Slab") - 784.0).abs() < 1e-6, "{}", volume_of(&s, "Slab"));
    // Refused: a cut that starts in air (it would end on the first face and cut nothing), a
    // profile beside every body, and To Next with an extent it does not go with.
    let refused = |s: &mut Session, p: Value| s.execute("solid.extrude", &p).unwrap_err().to_string();
    rect_at(&mut s, "Air", 10.0, [[-4.0, -4.0], [-1.0, -1.0]]);
    let e = refused(&mut s, json!({"sketch":"Air","to_next":true,"operation":"cut","targets":["Slab"]}));
    assert!(e.contains("cuts nothing"), "{e}");
    rect_at(&mut s, "Aside", 0.0, [[30.0, 0.0], [40.0, 10.0]]);
    let e = refused(&mut s, json!({"sketch":"Aside","to_next":true,"operation":"new"}));
    assert!(e.contains("meets no body"), "{e}");
    let e = refused(&mut s, json!({"sketch":"Base","to_next":true,"through_all":true,"operation":"new"}));
    assert!(e.contains("does not go with `to_next`"), "{e}");
    let e = refused(&mut s, json!({"sketch":"Base","to_next":true,"direction":"symmetric","operation":"new"}));
    assert!(e.contains("does not go with `to_next`"), "{e}");
    let e = refused(&mut s, json!({"sketch":"Base","to_next":true,"extent":"through_all","operation":"new"}));
    assert!(e.contains("does not go with `to_next`"), "{e}");
}

/// A Cut To Next whose profile runs past the edge of the body cuts the part that starts inside it
/// and nothing with the rest (#42468). A channel with 2 mm walls 40 mm high, 7040 mm3, and a
/// 20 mm wide notch from z = 20 up, sketched on the front wall's outer face: 20 x 20 x 2 = 800 mm3
/// come off the front wall alone, wherever the profile ends above it.
#[test]
fn a_cut_to_next_past_the_edge_of_the_body_cuts_what_starts_inside() {
    for top in [35, 40, 45] {
        let mut s = Session::default();
        let block = |s: &mut Session, corner: [f64; 3], size: [f64; 3], operation: &str| {
            run(s, "solid.box", json!({"corner":corner,"length":size[0],"width":size[1],"height":size[2],"body_name":"Part","operation":operation}));
        };
        block(&mut s, [0.0, 0.0, 0.0], [2.0, 40.0, 40.0], "new");
        block(&mut s, [0.0, 0.0, 0.0], [12.0, 40.0, 2.0], "join");
        block(&mut s, [10.0, 0.0, 0.0], [2.0, 40.0, 40.0], "join");
        run(&mut s, "sketch.create", json!({"name":"S","plane":{"origin":[0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]}}));
        run(&mut s, "sketch.line", json!({"points":[[10,20],[30,20],[30,top],[10,top]],"closed":true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":"S","operation":"cut","to_next":true}));
        let want = 7040.0 - 40.0 * f64::from(top.min(40) - 20);
        let got = volume_of(&s, "Part");
        assert!((got - want).abs() < 1e-6, "top {top}: {got}, want {want}");
        assert_eq!(s.model.state().bodies.len(), 1);
    }
}

/// A post up to the next body, and its copy, follow that body when it moves: their results are not
/// taken from the cache, though the slab is none of the bodies they operate on.
#[test]
fn extrude_to_next_follows_the_body_it_ends_on() {
    let built = |z: f64| {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"Z","expression":format!("{z} mm"),"unit":"mm"}));
        run(&mut s, "solid.box", json!({"length":60,"width":40,"height":5,"corner":[0,0,"Z"],"operation":"new","body_name":"Slab"}));
        rect_at(&mut s, "Base", 0.0, [[10.0, 10.0], [20.0, 20.0]]);
        run(&mut s, "solid.extrude", json!({"sketch":"Base","to_next":true,"operation":"new","name":"Up","body_name":"Post"}));
        run(&mut s, "solid.pattern.rectangular", json!({"features":["Up"],"dir1":[1,0,0],"count1":2,"spacing1":20}));
        s
    };
    let posts = |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().filter(|b| b.name != "Slab").map(|b| volume_of(s, &b.name)).collect() };
    let mut s = built(50.0);
    for (z, undone) in [(50.0, false), (60.0, false), (70.0, false), (60.0, true)] {
        if undone {
            run(&mut s, "edit.undo", json!({}));
        } else if z != 50.0 {
            run(&mut s, "parameters.change", json!({"name":"Z","expression":format!("{z} mm")}));
        }
        let (now, afresh) = (posts(&s), posts(&built(z)));
        assert!((volume_of(&s, "Post") - 100.0 * z).abs() < 1e-6, "slab at {z}: {now:?}");
        assert!(now.len() == 2 && now.iter().zip(&afresh).all(|(a, b)| (a - b).abs() < 1e-6), "slab at {z}: {now:?}, built afresh {afresh:?}");
    }
}

/// Extrude To Next stops on a vase, a spline revolved about its axis. Its wall is the quadratic
/// with control points (10, 0), (14, 10) and (10, 20): at height `z = 20 t` its radius is
/// `r = 10 + 8 t (1 - t)`, so the vase holds `20 pi (100 + 80/3 + 32/15)`. A circle of radius 4 at
/// height 10 runs from x = -20 to the wall at `x = -sqrt(r^2 - y^2)`: `20 - sqrt(r^2 - y^2)`
/// integrated over the circle is 414.682135.
#[test]
fn extrude_to_next_stops_on_a_revolved_spline() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"VaseProfile"}));
    run(&mut s, "sketch.line", json!({"points":[[0,20],[0,0],[10,0]]}));
    run(&mut s, "sketch.spline.control_point", json!({"points":[[10,0],[14,10],[10,20]],"degree":2}));
    run(&mut s, "sketch.line", json!({"points":[[10,20],[0,20]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"VaseProfile","axis":"y","angle":"360 deg","operation":"new","body_name":"Vase"}));
    let vase = 20.0 * PI * (100.0 + 80.0 / 3.0 + 32.0 / 15.0);
    assert!((volume_of(&s, "Vase") - vase).abs() < 1e-6 * vase, "{} vs {vase}", volume_of(&s, "Vase"));

    run(&mut s, "sketch.create", json!({"plane":{"origin":[-20,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"SideSketch"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,10],"radius":4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"SideSketch","to_next":true,"direction":"positive","operation":"new","body_name":"Boss"}));
    let boss = 414.682_134_6;
    assert!((volume_of(&s, "Boss") - boss).abs() < 1e-6 * boss, "{} vs {boss}", volume_of(&s, "Boss"));
}

/// A narrow rectangle over the top of a ball runs down onto it (#40855): the ball lies under all of
/// it, so the extrude holds the distance from the sketch to the ball over the rectangle, 6.551 +
/// 15.093 - sqrt(15.093^2 - x^2 - y^2) integrated over it, 229.694696.
#[test]
fn extrude_to_next_stops_on_a_ball_under_the_whole_profile() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"center":[0,0,-15.093],"radius":15.093,"operation":"new","body_name":"Ball"}));
    let (from, to) = ([-3.427_f64, 0.286], [8.757, 3.228]);
    let along = [to[0] - from[0], to[1] - from[1]];
    let half = 1.24 / (along[0] * along[0] + along[1] * along[1]).sqrt();
    let corner = |p: [f64; 2], side: f64| [p[0] - side * half * along[1], p[1] + side * half * along[0]];
    let corners = [corner(from, -1.0), corner(to, -1.0), corner(to, 1.0), corner(from, 1.0), corner(from, -1.0)];
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,6.551],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":"Rib"}));
    run(&mut s, "sketch.line", json!({"points":corners}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Rib","to_next":true,"direction":"negative","operation":"new","body_name":"Wall"}));
    let wall = 229.694_696_5;
    assert!((volume_of(&s, "Wall") - wall).abs() < 1e-6 * wall, "{} against {wall}", volume_of(&s, "Wall"));
}

/// A boss from the top of the body its sketch lies on runs up to the first lid over it: the body
/// it starts on, one behind the sketch and a lid beyond the first stop nothing. Base 20 x 20 x 10
/// (4000), the boss 4 x 4 from z = 10 to the near lid's underside at z = 30: 4 x 4 x 20 = 320.
/// A Join takes the body it ends on, as To Object does, so the near lid (800) joins Base: 5120.
#[test]
fn extrude_to_next_from_its_own_body_ends_at_the_nearest_lid() {
    let mut s = Session::default();
    let block = |s: &mut Session, name: &str, corner: [f64; 3], size: [f64; 3]| {
        run(s, "solid.box", json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"body_name":name}));
    };
    block(&mut s, "Base", [0.0, 0.0, 0.0], [20.0, 20.0, 10.0]);
    block(&mut s, "Below", [0.0, 0.0, -20.0], [20.0, 20.0, 5.0]);
    block(&mut s, "Near", [0.0, 0.0, 30.0], [20.0, 20.0, 2.0]);
    block(&mut s, "Far", [0.0, 0.0, 40.0], [20.0, 20.0, 2.0]);
    rect_at(&mut s, "Boss", 10.0, [[8.0, 8.0], [12.0, 12.0]]);
    run(&mut s, "solid.extrude", json!({"sketch":"Boss","to_next":true,"operation":"join","targets":["Base"]}));
    let base = volume_of(&s, "Base");
    assert!((base - 5120.0).abs() < 1e-6, "{base}");
    assert!(s.model.state().body("Near").is_none(), "the near lid joined Base");
    for (name, v) in [("Below", 2000.0), ("Far", 800.0)] {
        assert!((volume_of(&s, name) - v).abs() < 1e-6, "{name} {}", volume_of(&s, name));
    }
}

/// Two profile regions run down onto a body stepped from one cone to another, each ending on its
/// own cone. The revolve's profile, (r, z): (0, 0), (20, 0), (20, 5), (10, 10), (0, 20), so the
/// lower cone's surface is z = 15 - r / 2 and the upper one's z = 20 - r; its volume is 3500 pi.
/// Down from z = 30, the disc r <= 4 adds the integral of (10 + r) 2 pi r dr, 608 pi / 3, and
/// the ring 13 <= r <= 17 that of (15 + r / 2) 2 pi r dr, 8116 pi / 3.
#[test]
fn extrude_to_next_ends_each_region_on_its_own_cone() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,0,1]},"name":"Profile"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[20,0],[20,5],[10,10],[0,20],[0,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":"y","angle":"360 deg","operation":"new","body_name":"Steps"}));
    assert!((volume_of(&s, "Steps") - 3500.0 * PI).abs() < 1e-6 * 3500.0 * PI);
    run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,30],"x_dir":[1,0,0],"y_dir":[0,1,0]},"name":"Rings"}));
    for r in [4, 13, 17] {
        run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":r}));
    }
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":"Rings","profiles":[{"point":[0,0]},{"point":[15,0]}],"to_next":true,"direction":"negative","operation":"join","targets":["Steps"]}),
    );
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let want = (3500.0 + 608.0 / 3.0 + 8116.0 / 3.0) * PI;
    assert!((volume_of(&s, "Steps") - want).abs() < 1e-6 * want, "{} {want}", volume_of(&s, "Steps"));
}

/// A horizontal boss extruded To Next stops on a ring-torus fillet blend perpendicular to the
/// torus axis, including at an exact 90-degree tangent crest on a shelled wall, while a boss
/// shifted above the crest is refused.
#[test]
fn extrude_to_next_stops_on_a_filleted_wall_at_a_tangent_crest() {
    use std::f64::consts::PI;
    let mut s = Session::default();
    // Vertical cylinder R = 20, H = 20 with its top edge rounded at R = 6 (ring torus major 14,
    // minor 6, centred at z = 14): volume = 6920 pi + 252 pi^2.
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Base","distance":20,"operation":"new","body_name":"Drum"}));
    run(&mut s, "solid.fillet", json!({"edges":[[20,0,20]],"radius":6}));
    let drum_vol = 6920.0 * PI + 252.0 * PI * PI;
    assert!((volume_of(&s, "Drum") - drum_vol).abs() < 1e-4 * drum_vol, "{}", volume_of(&s, "Drum"));
    // Shell from the bottom face (3 mm wall) so To Next must stop on the outer wall + R6 torus
    // fillet without entering the hollow interior.
    run(&mut s, "solid.shell", json!({"faces":[[0,0,0]],"thickness":3,"target":"Drum"}));
    let shelled_vol = volume_of(&s, "Drum");
    // Shifted up by 2 mm (top at z = 22 > 20), the boss runs past the crest and is refused as
    // missing the target body. Tested before joining `Boss` so `HighBoss` starts in free space.
    run(&mut s, "sketch.create", json!({"plane":{"origin":[-30,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"HighBoss"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,16],"radius":6}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s.execute("solid.extrude", &json!({"sketch":"HighBoss","to_next":true,"operation":"join","targets":["Drum"]})).unwrap_err().to_string();
    assert!(err.contains("meets no body"), "{err}");
    // Boss of radius 6 centred at (y = 0, z = 14), extruded +X from x = -30 To Next: grazes the
    // torus crest at (-14, 0, 20) where the outward normal is +Z (exact 90 degrees to +X).
    // Added volume = integral over y^2 + (z - 14)^2 <= 36 of 30 - sqrt(r(z)^2 - y^2) = 1208.407224.
    run(&mut s, "sketch.create", json!({"plane":{"origin":[-30,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"Boss"}));
    run(&mut s, "sketch.circle.center", json!({"center":[0,14],"radius":6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"Boss","to_next":true,"operation":"join","targets":["Drum"]}));
    let added = volume_of(&s, "Drum") - shelled_vol;
    assert!((added - 1_208.407_224_228).abs() < 1e-4 * 1_208.407_224_228, "{added}");
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// Refs #6750: replay the reported command workflow with hand-checkable dimensions.
#[test]
fn negative_distance_cut_from_cube_face_makes_a_through_hole() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":5}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[5,5,5]},"project_edges":false}));
    run(&mut s, "sketch.circle.center", json!({"center":[5,5],"radius":1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":2,"distance":"-5mm","direction":"positive","operation":"cut"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    let measured = s.execute("inspect.measure", &json!({})).unwrap();
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["closed"], json!(true));
    // A 10 × 10 × 5 block minus a radius-1 cylinder through its thickness.
    let expected = 500.0 - 5.0 * std::f64::consts::PI;
    assert!((bodies[0]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-5);
    assert_eq!(bodies[0]["face_types"]["cylinder"], json!(1));
}

#[test]
fn an_extent_that_is_not_a_keyword_is_refused_not_dropped() {
    // The shape `timeline.inspect` shows, and a stray word: both used to be ignored (#31759).
    use crate::schema::ParamCheck;
    for mode in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
        for extent in [json!({"distance":8,"taper":"5 deg"}), json!("bogus")] {
            for distance in [json!(8), Value::Null] {
                let mut s = Session { param_check: mode, ..Session::default() };
                run(&mut s, "sketch.create", json!({"plane":"XY","name":"Square"}));
                run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]}));
                run(&mut s, "sketch.finish", json!({}));
                let mut p = json!({"sketch":"Square","extent":extent});
                if !distance.is_null() {
                    p["distance"] = distance;
                }
                let err = s.execute("solid.extrude", &p).unwrap_err().to_string();
                assert!(err.contains("`extent`") && err.contains("through_all or to_next") && err.contains("at the top level"), "{err}");
            }
        }
    }
}
