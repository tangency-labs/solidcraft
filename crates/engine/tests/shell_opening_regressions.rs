//! A shell whose open face meets a concave edge must not cut into the wall past that edge.
//!
//! Lower box `[0, 25] × [0, 17.5] × [0, 35]`, top box `[7.5, 22.5] × [0, w] × [35, 42.5]` with
//! `w ≤ 17.5`, and the shell opens the top box's left face (x = 7.5). That face's bottom edge is
//! concave: the lower box's top runs on from it. With walls `t` thick, the cavity is
//!
//! - in the lower box: `[t, 25 − t] × [t, 17.5 − t] × [t, 35 − t]`
//! - in the top box, out to the open face: `[7.5, 22.5 − t] × [t, w − t] × [35 − t, 42.5 − t]`
//!
//! The shell's volume is the solid's volume less those two boxes. The open face used to be
//! pushed out past the lower box's top, cutting a strip through that wall.
use serde_json::json;
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

fn shell_volume(w: f64, t: f64) -> f64 {
    let solid = 25.0 * 17.5 * 35.0 + 15.0 * w * 7.5;
    let lower = (25.0 - 2.0 * t) * (17.5 - 2.0 * t) * (35.0 - 2.0 * t);
    let upper = (15.0 - t) * (w - 2.0 * t) * 7.5;
    solid - lower - upper
}

fn shelled(w: f64, t: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"height": 35.0, "length": 25.0, "width": 17.5}));
    run(&mut s, "solid.box", json!({"corner": [7.5, 0.0, 35.0], "height": 7.5, "length": 15.0, "operation": "join", "width": w}));
    run(&mut s, "solid.shell", json!({"faces": [[7.5, w / 2.0, 38.75]], "thickness": t}));
    s
}

fn check(s: &Session, want: f64) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1, "one body");
    let b = &st.bodies[0].body;
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    assert_eq!(b.shell_count(), 1, "one shell");
    let got = solidcraft_kernel::measure(b).map(|m| m.volume).unwrap_or(f64::NAN);
    assert!((got - want).abs() < 1e-6 * want, "shell volume {got}, want {want}");
}

#[test]
fn open_face_flush_with_the_back_keeps_the_wall_past_its_concave_edge() {
    for t in [1.0, 1.5] {
        check(&shelled(17.5, t), shell_volume(17.5, t));
    }
}

#[test]
fn open_face_inside_the_footprint_keeps_the_wall_past_its_concave_edge() {
    check(&shelled(15.0, 1.5), shell_volume(15.0, 1.5));
}

// XZ sketch y points toward -Z. A quarter circle closed along its two radii,
// revolved through 360 degrees, makes the upper hemisphere (not a full sphere).
fn revolved_hemisphere() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [50, 0], "end": [0, -50], "through": [30, -40]}));
    run(&mut s, "sketch.line", json!({"points": [[0, -50], [0, 0], [50, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "Z"}));
    assert_eq!(s.model.state().bodies[0].body.face_count(), 2, "one spherical dome and one flat disc, without a split at the seam");
    s
}

#[test]
fn hemisphere_shell_opening_flat_face_leaves_a_bowl() {
    for tangent_chain in [false, true] {
        let mut s = revolved_hemisphere();
        run(&mut s, "solid.shell", json!({"faces": [[10, 0, 0]], "thickness": 10, "tangent_chain": tangent_chain}));
        // Difference of concentric hemispheres, radii 50 and 40.
        check(&s, 2.0 / 3.0 * std::f64::consts::PI * (50.0 * 50.0 * 50.0 - 40.0 * 40.0 * 40.0));
    }
}

#[test]
fn hemisphere_shell_opening_dome_leaves_a_spherical_sided_plate() {
    for tangent_chain in [false, true] {
        let mut s = revolved_hemisphere();
        run(&mut s, "solid.shell", json!({"faces": [[30, 0, 40]], "thickness": 10, "tangent_chain": tangent_chain}));
        // Only the retained plane is offset, from z=0 to z=10. The rim stays on
        // the original R50 sphere: integrate pi*(50^2-z^2) from 0 to 10.
        check(&s, std::f64::consts::PI * (50.0 * 50.0 * 10.0 - 10.0 * 10.0 * 10.0 / 3.0));
    }
}

fn revolved_sphere() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Section"}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [0, -50], "end": [0, 50], "through": [50, 0]}));
    run(&mut s, "sketch.line", json!({"points": [[0, 50], [0, -50]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Section", "axis": "Z"}));
    assert_eq!(s.model.state().bodies[0].body.face_count(), 1);
    s
}

#[test]
fn revolved_semicircle_is_a_full_sphere_whose_only_face_cannot_be_opened() {
    let mut s = revolved_sphere();
    let before = s.doc.to_json();
    let error = s.execute("solid.shell", &json!({"faces": [[50, 0, 0]], "thickness": 10})).unwrap_err().to_string();
    assert!(error.contains("Removing every face leaves no walls"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn revolved_sphere_shell_without_openings_leaves_a_closed_hollow_sphere() {
    let mut s = revolved_sphere();
    // What the message suggests, and what #5848 wanted: the body with no faces
    // removed gives a closed hollow sphere, radii 50 and 40, as two shells.
    run(&mut s, "solid.shell", json!({"body": "Body1", "faces": [], "thickness": "10 mm"}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "one hollow body");
    let hollow = &state.bodies[0].body;
    assert!(hollow.validity().is_empty(), "{:?}", hollow.validity());
    let measured = s.execute("inspect.measure", &json!({})).expect("measure the hollow sphere");
    let body = &measured["bodies"][0];
    assert_eq!(body["closed"], true, "{body}");
    assert_eq!(body["kernel"]["shells"], 2, "{body}");
    let want = 4.0 / 3.0 * std::f64::consts::PI * (50.0 * 50.0 * 50.0 - 40.0 * 40.0 * 40.0);
    assert!((body["volume_mm3"].as_f64().unwrap() - want).abs() < 1e-6 * want, "{body}");
}

// Refs #3105: Shell on a box must accept two opposite removed faces.
#[test]
fn box_shell_opens_two_opposite_faces() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 30, "width": 40, "height": 50}));
    run(&mut s, "solid.shell", json!({"faces": [[0, 20, 25], [30, 20, 25]], "thickness": 2, "tangent_chain": true}));
    // The cavity runs through x, leaving a 2 mm wall on each y and z side.
    check(&s, 30.0 * (40.0 * 50.0 - 36.0 * 46.0));
}
