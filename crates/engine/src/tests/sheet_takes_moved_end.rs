use super::*;
use solidcraft_derive::json;

/// A bent sheet and what it was before its end face moved.
struct Part {
    s: Session,
    /// The flat's area and the body's volume, before.
    flat: f64,
    volume: f64,
}

/// An 80 x 50 x 2.5 sheet with a flange along y = 0, its end face at x = 80 moved by `d`, and what the move said.
fn moved(d: f64) -> (Part, Value) {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40.0, 0, 2.5]], "height": 15}));
    let (flat, volume) = (flat_area(&mut s), volume(&mut s));
    let said = run(&mut s, "solid.offset_face", json!({"distance": d, "faces": [[80, 25.0, 1.25]]}));
    (Part { s, flat, volume }, said)
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

fn flat_area(s: &mut Session) -> f64 {
    run(s, "sheet.flat_pattern", json!({}));
    s.model.state().surface_sheets.first().unwrap().regions.iter().map(|r| r.area()).sum()
}

/// How many faces of the body lie flat in the plane x = `x`.
fn faces_at(s: &mut Session, x: f64) -> usize {
    let state = s.model.state();
    let body = &state.bodies.first().unwrap().body;
    let end = |f: &usize| match solidcraft_kernel::face_surface_kind(body, *f) {
        solidcraft_kernel::FaceSurfaceKind::Analytic(solidcraft_kernel::FaceSurface::Plane { normal, point }) => {
            normal.x.abs() > 1.0 - 1e-9 && (point.x - x).abs() < 1e-6
        }
        _ => false,
    };
    (0..body.face_count()).filter(end).count()
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6 * want.abs(), "{what}: {got}, not {want}");
}

#[test]
fn the_flat_pattern_takes_in_an_end_moved_in_across_a_bend() {
    for d in [-1.0, -0.1, -12.5] {
        let (mut p, said) = moved(d);
        assert_eq!(said["warning"], json!(null), "moved {d}: {said}");
        let k = (80.0 + d) / 80.0;
        near(flat_area(&mut p.s), p.flat * k, "flat");
        near(volume(&mut p.s), p.volume * k, "volume");
        assert_eq!(faces_at(&mut p.s, 80.0 + d), 1, "moved {d}: the end is one face");
    }
}

#[test]
fn a_hole_and_a_second_move_after_it_are_in_the_flat_too() {
    let (mut p, _) = moved(-1.0);
    run(&mut p.s, "solid.hole", json!({"position": [40, 25, 2.5], "diameter": 6}));
    let hole = std::f64::consts::PI * 9.0;
    near(flat_area(&mut p.s), p.flat * 79.0 / 80.0 - hole, "flat with a hole");
    near(volume(&mut p.s), p.volume * 79.0 / 80.0 - hole * 2.5, "volume with a hole");
    assert_eq!(faces_at(&mut p.s, 79.0), 1, "the hole leaves the end one face");
    run(&mut p.s, "solid.offset_face", json!({"distance": -2, "faces": [[79, 25.0, 1.25]]}));
    near(flat_area(&mut p.s), p.flat * 77.0 / 80.0 - hole, "flat moved twice");
    assert_eq!(faces_at(&mut p.s, 77.0), 1, "the end is one face again");
}

/// The end's edges round as before; the sheet can't hold that, so the flat pattern names the fillet.
#[test]
fn a_fillet_on_the_moved_end_builds_and_the_flat_pattern_names_it() {
    let (mut p, _) = moved(-1.0);
    let said = run(&mut p.s, "solid.fillet", json!({"faces": [[79, 25.0, 1.25]], "radius": 0.4}));
    assert!(said["warning"].as_str().unwrap_or_default().contains("is sheet metal: its flat pattern"), "{said}");
    let e = p.s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
    assert!(e.contains("Fillet") && !e.contains("Offset"), "{e}");
}

/// A flange added after the move builds the body from the sheet, which now has the move.
#[test]
fn a_flange_after_the_move_keeps_it() {
    let (mut p, _) = moved(-1.0);
    let said = run(&mut p.s, "sheet.flange", json!({"type": "edge", "edges": [[40.0, 50, 2.5]], "height": 15}));
    assert_eq!(said["warning"], json!(null), "{said}");
    // The second flange is the first one's mirror: each adds the same strip to the flat.
    let base = 80.0 * 50.0;
    let size = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    assert!(size(&mut p.s)["max"][0].as_f64().is_some_and(|x| (x - 79.0).abs() < 1e-6), "{}", size(&mut p.s));
    let twice = (base + 2.0 * (p.flat - base)) * 79.0 / 80.0;
    near(flat_area(&mut p.s), twice, "flat with both flanges");
}

/// Moved out, the end asks for material the sheet can't take on yet: said, and refused as before.
#[test]
fn an_end_moved_out_is_still_refused_by_the_flat_pattern() {
    let (mut p, said) = moved(2.0);
    assert!(said["warning"].as_str().unwrap_or_default().contains("is sheet metal: its flat pattern"), "{said}");
    near(volume(&mut p.s), p.volume * 82.0 / 80.0, "volume");
    assert!(p.s.execute("sheet.flat_pattern", &json!({})).is_err());
}
