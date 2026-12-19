//! STEP export regressions found by round-tripping the robustness designs: a body the app built
//! must export, and read back as the same solid.
#![cfg(feature = "solidcore")]

use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_kernel::{measure, step_export, step_import};

// Sessions with every command family installed: `crate::session()` and the like.
include!("support/session.rs");

fn run(s: &mut Session, script: Value) {
    for c in script.as_array().into_iter().flatten() {
        let (id, p) = (c["command"].as_str().unwrap_or_default(), &c["params"]);
        if let Err(e) = s.execute(id, p) {
            panic!("{id} {p}: {e}");
        }
    }
}

/// The design's one body exports, and reads back closed with the same volume and area, with no
/// notes.
fn round_trips(s: &Session) {
    let notes = round_trip_notes(s);
    assert!(notes.is_empty(), "{notes:?}");
}

/// The design's one body exports, and reads back as one closed body with the same volume and
/// area: the read-back's notes.
fn round_trip_notes(s: &Session) -> Vec<String> {
    let st = s.model.state();
    assert_eq!(st.bodies.len(), 1);
    let body = &st.bodies[0].body;
    let text = step_export(&[body], "test").unwrap_or_else(|e| panic!("export: {e}"));
    let imp = step_import(&text).unwrap_or_else(|e| panic!("import: {e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
    let (a, b) = (measure(body).unwrap(), measure(&imp.bodies[0].body).unwrap());
    assert!((a.volume - b.volume).abs() < 1e-3 * a.volume, "volume {} -> {}", a.volume, b.volume);
    assert!((a.area - b.area).abs() < 1e-3 * a.area, "area {} -> {}", a.area, b.area);
    imp.warnings
}

/// A cylinder of radius 10 and height 100 at x = 50, mirrored in the YZ plane, the source
/// removed: the mirrored body's two end edges are written as STEP `CIRCLE`s, as the source's are,
/// not as rational B-splines (WR-21139), and they read back as circles of radius 10 on a solid
/// of volume pi * 10^2 * 100. A reader could not get the hole's diameter from the B-spline.
#[test]
fn a_mirrored_cylinder_exports_its_circles_as_circles() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"solid.cylinder","params":{"radius":10,"height":100,"base":[50,0,0],"operation":"new","name":"Cyl","body_name":"Cyl"}},
            {"command":"solid.mirror","params":{"bodies":["Cyl"],"plane":"YZ","name":"Mirror"}},
            {"command":"solid.remove","params":{"bodies":["Cyl"],"name":"RemoveOriginal"}}
        ]),
    );
    round_trips(&s);
    let st = s.model.state();
    let body = &st.bodies[0].body;
    let text = step_export(&[body], "test").unwrap_or_else(|e| panic!("export: {e}"));
    assert_eq!(text.matches("=CIRCLE(").count(), 2, "{text}");
    let imp = step_import(&text).unwrap_or_else(|e| panic!("import: {e}"));
    let circles: Vec<f64> = imp.bodies[0]
        .body
        .record()
        .edges
        .iter()
        .filter_map(|e| match e.curve {
            solidcraft_kernel::api::record::brep::Curve::Circle { radius, .. } => Some(radius),
            _ => None,
        })
        .collect();
    assert_eq!(circles.len(), 2, "{circles:?}");
    assert!(circles.iter().all(|r| (r - 10.0).abs() < 1e-9), "{circles:?}");
    let want = std::f64::consts::PI * 100.0 * 100.0;
    let got = measure(&imp.bodies[0].body).unwrap().volume;
    assert!((got - want).abs() < 1e-6 * want, "volume {got}, expected {want}");
}

/// Robustness seed 19, shrunk: a three-quarter turn of a rectangle, a sphere cut, a 1 mm shell.
/// The shell moves revolved faces by a scale across their axis; export refused them and the
/// refusal surfaced as a panic ("a Display implementation returned an error").
#[test]
fn shelled_revolve_with_a_sphere_cut_exports() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[5.0,0],"p1":[25.0,5.0]}},
            {"command":"sketch.finish","params":{}},
            {"command":"solid.revolve","params":{"angle":"270 deg","axis":"Z"}},
            {"command":"solid.sphere","params":{"center":[-2.5,5.0,-2.5],"operation":"cut","radius":10.0}},
            {"command":"solid.shell","params":{"faces":[[-2.7554552980815448e-15,-15.0,-2.5000000000000004]],"thickness":1.0}}
        ]),
    );
    // One edge of the shell lies 8.4e-5 mm off one of its faces (20 000 samples see 8.376e-5),
    // past the 3.9e-5 mm the body states (#32903). The reader proves that gap and gives the edge
    // twice the bound as its tolerance, and says so in one note: at least twice what the samples
    // see, at most twice that plus the proof's floor (1 % of the edge's tolerance, under 4e-7),
    // less the note's three digits. The note goes when #32903 fixes the shell.
    let notes = round_trip_notes(&s);
    let most = match notes.as_slice() {
        [note] => note
            .strip_prefix("solid 'Body1': 1 edges lie off their faces' surfaces by more than ")
            .and_then(|rest| rest.rsplit_once("(up to "))
            .and_then(|(_, v)| v.strip_suffix(" mm)"))
            .and_then(|v| v.parse::<f64>().ok()),
        _ => None,
    };
    assert!(most.is_some_and(|m| (1.675e-4..1.69e-4).contains(&m)), "{notes:?}");
}

/// Robustness seed 24, shrunk: a three-quarter turn of a rectangle, a chamfer of two edges, a
/// 1.5 mm shell. The same refusal as seed 19's, reached through a chamfer.
#[test]
fn shelled_chamfered_revolve_exports() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[10.0,0],"p1":[27.5,22.5]}},
            {"command":"sketch.finish","params":{}},
            {"command":"solid.revolve","params":{"angle":"270 deg","axis":"Z"}},
            {"command":"solid.chamfer","params":{"distance":2.0,"edges":[[7.0710678118654755,7.0710678118654755,0.0],[-19.445436482630054,19.44543648263006,0.0]]}},
            {"command":"solid.shell","params":{"faces":[[18.75,0.0,-11.358616634594824]],"thickness":1.5}}
        ]),
    );
    round_trips(&s);
}

/// A full-turn Surface Revolve of a half circle is a closed surface (`stays_surface`, the
/// default): exported, it is a SHELL_BASED_SURFACE_MODEL of a CLOSED_SHELL, and it reads back as
/// a surface of the sphere's area 4 pi 10^2, not as a ball of 4/3 pi 10^3 (#35269).
#[test]
fn a_closed_surface_revolve_exports_and_reads_back_as_a_surface() {
    let mut s = crate::session();
    run(
        &mut s,
        json!([
            {"command":"sketch.create","params":{"plane":"XZ","name":"S"}},
            {"command":"sketch.arc.three_point","params":{"start":[0,-10],"through":[10,0],"end":[0,10]}},
            {"command":"sketch.finish","params":{}},
            {"command":"surface.revolve","params":{"sketch":"S","curves":["a1"],"axis":"Z","body_name":"Ball"}}
        ]),
    );
    assert!(s.model.state().bodies[0].is_surface(), "the design's body is a surface");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ball.step");
    if let Err(e) = s.execute("file.export", &json!({"path": path.to_string_lossy()})) {
        panic!("export: {e}");
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 0, "{text}");
    assert_eq!(text.matches("SHELL_BASED_SURFACE_MODEL(").count(), 1, "{text}");
    assert_eq!(text.matches("CLOSED_SHELL(").count(), 1, "{text}");
    let imp = step_import(&text).unwrap_or_else(|e| panic!("import: {e}"));
    assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
    assert!(imp.bodies[0].body.is_surface(), "read back as a solid: {:?}", imp.warnings);
    let want = 4.0 * std::f64::consts::PI * 100.0;
    let area = measure(&imp.bodies[0].body).unwrap().area;
    assert!((area - want).abs() < 1e-4 * want, "area {area}, want {want}");
}
