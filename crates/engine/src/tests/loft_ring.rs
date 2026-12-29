//! A loft section that is a ring keeps its passage (#2435); incompatible sections
//! are refused atomically rather than silently filling the hole (#1184).

use super::*;
use solidcraft_derive::json;

/// A sketch `name` at height `z` with circles of radius 20 and 12 about the origin.
fn ring(s: &mut Session, name: &str, z: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": 12}));
    run(s, "sketch.finish", json!({}));
}

fn refused(s: &mut Session, sections: Value, message: &str) {
    let saved = s.doc.to_json();
    let err = s.execute("solid.loft", &json!({"sections": sections, "operation": "new"})).err().map(|e| e.to_string());
    assert!(err.as_deref().is_some_and(|e| e.contains(message)), "{err:?}");
    assert_eq!(s.doc.to_json(), saved);
}

#[test]
fn a_ring_section_keeps_its_hole_and_rejects_a_disc() {
    let mut s = Session::default();
    ring(&mut s, "A", 0.0);
    ring(&mut s, "B", 20.0);
    let ring_at = |n: &str| json!({"sketch": n, "profiles": [{"point": [16, 0]}]});
    let sections = json!([ring_at("A"), ring_at("B")]);
    run(&mut s, "solid.loft", json!({"sections": sections, "operation": "new"}));
    let want = PI * (400.0 - 144.0) * 20.0;
    assert!(rel(volume(&mut s), want) < 1e-3);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
    let st = reopened.model.state();
    let body = &st.bodies[0];
    assert!(body.body.validity().is_empty());
    assert_eq!(body.body.shell_count(), 1);
    for face in 0..body.body.face_count() {
        assert!(solidcraft_doc::naming::face_name_exact(body, face), "face {face} lost its sketch-curve provenance");
    }
    assert!(
        !body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.001)).unwrap().contains(solidcraft_kernel::api::record::Vec3::new(0.0, 0.0, 10.0))
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.state().bodies.is_empty());
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(volume(&mut s), want) < 1e-3);
    run(&mut s, "edit.undo", json!({}));
    // A ring and a plain disc, in either order.
    let disc_b = json!({"sketch": "B", "profiles": [{"point": [0, 0]}]});
    refused(&mut s, json!([ring_at("A"), disc_b]), "same number of holes");
    refused(&mut s, json!([disc_b, ring_at("A")]), "same number of holes");
    // The discs inside the holes still loft into a cylinder of radius 12.
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "A", "profiles": [{"point": [0, 0]}]}, disc_b], "operation": "new"}));
    let want = std::f64::consts::PI * 12.0 * 12.0 * 20.0;
    let got = volume(&mut s);
    assert!(rel(got, want) < 1e-3, "{got} vs {want}");
}

#[test]
fn a_ring_lofted_to_a_point_is_refused() {
    let mut s = Session::default();
    // Square, since lofting curved sections to a point is not supported at all yet.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-20, -20], "p1": [20, 20]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-12, -12], "p1": [12, 12]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [0, 0], "id": "apex"}));
    run(&mut s, "sketch.finish", json!({}));
    refused(
        &mut s,
        json!([{"sketch": "A", "profiles": [{"point": [16, 0]}]}, {"sketch": "Top", "point": "apex"}]),
        "lofting a section with holes to a point",
    );
}

#[test]
fn a_ring_loft_joins_cuts_and_intersects_without_filling_the_hole() {
    for operation in ["join", "cut", "intersect"] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 50, "width": 50, "height": 10, "corner": [-25, -25, -5]}));
        ring(&mut s, "A", 0.0);
        ring(&mut s, "B", 20.0);
        let sections = json!([{"sketch": "A", "profiles": [{"point": [16, 0]}]}, {"sketch": "B", "profiles": [{"point": [16, 0]}]}]);
        run(&mut s, "solid.loft", json!({"sections": sections, "operation": operation}));
        let area = PI * (400.0 - 144.0);
        let want = match operation {
            "join" => 25000.0 + area * 15.0,
            "cut" => 25000.0 - area * 5.0,
            _ => area * 5.0,
        };
        assert!(rel(volume(&mut s), want) < 1e-3, "{operation}");
        for b in &s.model.state().bodies {
            assert!(b.body.validity().is_empty(), "{operation}: {:?}", b.body.validity());
        }
    }
}

#[test]
fn tapered_ring_loft_reproduction() {
    let mut s = Session::default();
    s.run_script(&serde_json::from_str(include_str!("../../../../examples/regressions/loft_rings.json")).unwrap()).unwrap();
    let want = PI * 30.0 / 3.0 * ((400.0 + 280.0 + 196.0) - (144.0 + 96.0 + 64.0));
    assert!(rel(volume(&mut s), want) < 1e-3);
}

/// A sketch `name` at height `z` with `circles` (centre, radius), drawn in that order.
fn circles(s: &mut Session, name: &str, z: f64, circles: &[([f64; 2], f64)]) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
    for (center, radius) in circles {
        run(s, "sketch.circle.center", json!({"center": center, "radius": radius}));
    }
    run(s, "sketch.finish", json!({}));
}

/// The bodies' volumes, smallest first.
fn volumes(s: &mut Session) -> Vec<f64> {
    let measured = run(s, "inspect.measure", json!({}));
    let mut all: Vec<f64> = measured["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect();
    all.sort_by(f64::total_cmp);
    all
}

/// Sections of several separate profiles loft each one on to the one that lies alike in the next
/// section, however they are numbered (#5766): here a rod, a ring and a cone 20 mm apart whose end
/// section is drawn in another order, moved by 13 mm and followed by a third.
#[test]
fn sections_of_several_profiles_loft_each_on_to_its_like() {
    let mut s = Session::default();
    circles(&mut s, "A", 0.0, &[([0.0, 0.0], 2.0), ([20.0, 0.0], 8.0), ([20.0, 0.0], 4.0), ([40.0, 0.0], 5.0)]);
    circles(&mut s, "B", 10.0, &[([53.0, 0.0], 3.0), ([33.0, 0.0], 8.0), ([13.0, 0.0], 2.0), ([33.0, 0.0], 4.0)]);
    let all = |x: f64| json!([{"point": [x, 0]}, {"point": [x + 26.0, 0]}, {"point": [x + 40.0, 0]}]);
    let two = json!([{"sketch": "A", "profiles": all(0.0)}, {"sketch": "B", "profiles": all(13.0)}]);
    run(&mut s, "solid.loft", json!({"sections": two, "operation": "new"}));
    // Leaning sideways does not change a section's area at any height.
    let want = [PI * 4.0 * 10.0, PI * 10.0 / 3.0 * (25.0 + 15.0 + 9.0), PI * (64.0 - 16.0) * 10.0];
    let got = volumes(&mut s);
    assert!(got.len() == 3 && got.iter().zip(want).all(|(g, w)| rel(*g, w) < 1e-6), "{got:?}, wanted {want:?}");
    for b in &s.model.state().bodies {
        assert!(b.body.validity().is_empty(), "{:?}", b.body.validity());
        for face in 0..b.body.face_count() {
            assert!(solidcraft_doc::naming::face_name_exact(b, face), "face {face} of {} lost its sketch curve", b.name);
        }
    }
    // Opened again it is the same.
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(volumes(&mut reopened).len(), 3);
    run(&mut s, "edit.undo", json!({}));

    // Joined to a plate under them, one body.
    run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 5, "corner": [-20, -20, -5]}));
    run(&mut s, "solid.loft", json!({"sections": two, "operation": "join"}));
    let got = volumes(&mut s);
    assert!(got.len() == 1 && rel(got[0], 16000.0 + want.iter().sum::<f64>()) < 1e-6, "{got:?}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));

    // As many profiles are needed in every section, and nothing else shapes such a loft yet.
    let fewer = json!([{"sketch": "A", "profiles": all(0.0)}, {"sketch": "B", "profiles": [{"point": [13, 0]}, {"point": [53, 0]}]}]);
    refused(&mut s, fewer, "3, 2 separate profiles");
    refused(&mut s, json!([{"sketch": "A", "profiles": all(0.0)}, {"sketch": "B", "profiles": [{"point": [13, 0]}]}]), "3, 1 separate profiles");
    let shaped = json!({"sections": two, "operation": "new", "leave": [{"angle": 10}, null]});
    let why = s.execute("solid.loft", &shaped).unwrap_err().to_string();
    assert!(why.contains("loft them one by one"), "{why}");
}

/// The report of #5766: the same text on two planes, its letters lofted all at once.
#[test]
fn a_text_lofts_to_the_same_text() {
    let mut s = Session::default();
    for (name, z) in [("A", 0.0), ("B", 20.0)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.text", json!({"text": "Text", "at": [0, 0], "height": 10}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.extrude", json!({"sketch": "A", "distance": 20, "operation": "new"}));
    let want = volumes(&mut s);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "A"}, {"sketch": "B"}], "operation": "new"}));
    let got = volumes(&mut s);
    assert!(want.len() == 4 && got.len() == 4, "{got:?}, wanted {want:?}");
    assert!(got.iter().zip(&want).all(|(g, w)| rel(*g, *w) < 1e-6), "{got:?}, wanted {want:?}");
}
