use super::*;

/// The area of body `name`, where it is shown.
fn area_of(s: &Session, name: &str) -> f64 {
    solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
}

fn is(s: &Session, name: &str, want: f64, when: &str) {
    let got = area_of(s, name);
    assert!(rel(got, want) < 1e-6, "{when}: {name} {got}, not {want}");
}

fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

fn errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect()
}

/// #41906: `scaled-wall-mutual-trim-0.74.0.sc`, saved by SolidCraft 0.74.0. A square Floor 100 × 100
/// and a Wall 100 × 40 through its middle, made ten times as large and scaled by 0.1, trim each
/// other: the Floor keeps 100 × 50, the Wall 100 × 20. The Wall reached a tenth as far as a tool, so
/// 0.74.0 trimmed the Wall and left the Floor whole, saying nothing. Beside them a square Side 100 ×
/// 100 is trimmed in half by a Plate made a tenth as large and scaled by 10, which reached too far,
/// and that changes nothing.
///
/// It opens as saved, the note names the Floor alone, and Undo shows it trimmed.
#[test]
fn a_mutual_trim_with_a_scaled_wall_saved_by_0_74_0_opens_as_saved_and_undo_trims_both() {
    let mut s = opened("scaled-wall-mutual-trim-0.74.0.sc");
    let sheets = |s: &Session, floor: f64, when: &str| {
        for (name, want) in [("Floor", floor), ("Wall", 2000.0), ("Side", 5000.0), ("Plate", 80.0)] {
            is(s, name, want, when);
        }
    };
    sheets(&s, 10000.0, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Floor came out differently") && said.contains("Undo"), "{said}");
    assert!(["Wall", "Side", "Plate"].iter().all(|name| !said.contains(&format!("{name} came out differently"))), "{said}");
    sheets(&s, 10000.0, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    assert!(errors(&s).is_empty(), "{:?}", errors(&s));
    sheets(&s, 5000.0, "rebuilt");
}

/// #41906: `scaled-wall-extend-0.74.0.sc`, saved by SolidCraft 0.74.0. The square 0…2 × 0…2 is
/// extended from its side x = 2 up to a Wall from (3, 0.5) to (3.4, 0.4), made ten times as large and
/// scaled by 0.1. The Wall's plane, y = 0.5 − (x − 3) / 4, runs back through the square (y = 1 at x =
/// 1), so there is no right sheet up to it, and the same Wall drawn at its size is refused. As it
/// reached a tenth as far, 0.74.0 didn't see that and cut along the plane: the triangle (0, 0), (5, 0),
/// (0, 1.25), 3.125, which has lost 2 of the square's 4.
///
/// It opens as saved, which the note says, and Undo shows the step refused and the square as drawn.
#[test]
fn an_extension_up_to_a_scaled_wall_that_cuts_the_sheet_saved_by_0_74_0_is_kept_and_said() {
    let mut s = opened("scaled-wall-extend-0.74.0.sc");
    is(&s, "Flap", 3.125, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("as it was saved"), "{said}");
    is(&s, "Flap", 3.125, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let said = errors(&s);
    assert!(matches!(said.as_slice(), [one] if one.contains("cuts the surface itself")), "{said:?}");
    is(&s, "Flap", 4.0, "the square as drawn");
}

/// #41906: `scaled-wall-extend-past-a-leg-0.74.0.sc`, saved by SolidCraft 0.74.0. An L of 92 (a leg −4…0
/// × −20…2 and the square 0…2 × 0…2) is extended from its side x = 2 up to a wall from (2.85, 0.7) to
/// (3.15, 1.3), made 500 times as large and scaled by 0.002. The wall's plane, y = 1 + 2 (x − 3), bounds
/// the 2 added beside the square and meets the leg too, 7 away. The same wall drawn at its size is
/// refused for that; its short reach missed the leg, so 0.74.0 built 94, which is right.
///
/// The step is refused now, as for the wall drawn there. The design opens with the sheet it was saved
/// with, which the note says, and Undo shows the step refused and the L as drawn.
#[test]
fn an_extension_up_to_a_scaled_wall_whose_plane_meets_a_far_leg_saved_by_0_74_0_is_kept_and_said() {
    let mut s = opened("scaled-wall-extend-past-a-leg-0.74.0.sc");
    is(&s, "P", 94.0, "shown as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("as it was saved"), "{said}");
    is(&s, "P", 94.0, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let said = errors(&s);
    assert!(matches!(said.as_slice(), [one] if one.contains("cuts the surface itself")), "{said:?}");
    is(&s, "P", 92.0, "the L as drawn");
}

/// The issue's steps (#41906): a wall sheet x = 500, y 400…600, scaled by 0.1 about the origin, trims
/// the square 0…100 × 0…100 to half, 5000, and splits a 100 mm cube into two of 500000.
#[test]
fn a_wall_scaled_down_trims_a_sheet_and_splits_a_body() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 100], [0, 100]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.patch", json!({"sketch": "S", "body_name": "Square"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "W"}));
    run(&mut s, "sketch.line", json!({"points": [[500, 400], [500, 600]], "ids": ["w"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "W", "curves": ["w"], "distance": 40, "direction": "symmetric", "body_name": "Wall"}));
    run(&mut s, "solid.scale", json!({"bodies": ["Wall"], "factor": 0.1, "origin": [0, 0, 0]}));
    run(&mut s, "surface.trim", json!({"body": "Square", "tool": {"body": "Wall", "point": [50, 50, 0]}, "keep": [10, 50, 0]}));
    is(&s, "Square", 5000.0, "trimmed");
    run(&mut s, "solid.box", json!({"corner": [0, 0, -50], "length": 100, "width": 100, "height": 100, "operation": "new", "body_name": "Cube"}));
    run(&mut s, "solid.split_body", json!({"body": "Cube", "tool": {"body": "Wall", "point": [50, 50, 0]}}));
    let state = s.world_state().unwrap();
    let halves: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).filter(|v| *v > 1.0).collect();
    assert!(halves.len() == 2 && halves.iter().all(|v| rel(*v, 500_000.0) < 1e-9), "{halves:?}");
}
