//! Offset Face on a plate where two bosses stand close together, rounded at their feet (#36575).

use super::*;
use cad_geom::det::DetMath;
use std::f64::consts::PI;

/// The Plate's volume and the names of its faces, sorted.
fn plate(s: &mut Session) -> (f64, Vec<String>) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let faces = run(s, "model.faces", json!({"body": "Plate"}));
    let mut names: Vec<String> = faces["faces"].as_array().unwrap().iter().map(|f| f["name"].as_str().unwrap().to_owned()).collect();
    names.sort();
    (m["bodies"][0]["volume_mm3"].as_f64().unwrap(), names)
}

/// The area two circles of radius `a` and `b` cover, `d` apart and crossing: both discs less
/// their lens.
fn two_discs(a: f64, b: f64, d: f64) -> f64 {
    let half = |r: f64, q: f64| ((d * d + r * r - q * q) / (2.0 * d * r)).det_acos();
    let (u, v) = (half(a, b), half(b, a));
    PI * (a * a + b * b) - a * a * (u - u.det_sin() * u.det_cos()) - b * b * (v - v.det_sin() * v.det_cos())
}

/// The 80 x 80 x 20 plate's top moved `d` with the two rounds of 0.9 following. Each round keeps
/// its shape and goes up or down with the top, and the bosses' tops stay, so the plate gains the
/// top's area outside the two bosses times `d`. No face comes, goes or changes its name.
///
/// Before, moved out with the small boss along Y it was refused; the other cases came out with
/// split or renamed rounds.
#[test]
fn a_plates_top_beside_two_close_bosses_moves_with_both_rounds() {
    for at in [[0.0, 6.0], [6.0, 0.0]] {
        for d in [0.5, -0.5, 2.0] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [-40, -40, 0], "length": 80, "width": 80, "height": 20, "body_name": "Plate"}));
            run(&mut s, "solid.cylinder", json!({"base": [0, 0, 20], "radius": 8, "height": 10, "operation": "join", "targets": ["Plate"]}));
            run(&mut s, "solid.cylinder", json!({"base": [at[0], at[1], 20], "radius": 3, "height": 10, "operation": "join", "targets": ["Plate"]}));
            run(&mut s, "solid.fillet", json!({"edges": [[-8.0 * at[0] / 6.0, -8.0 * at[1] / 6.0, 20]], "radius": 0.9, "body": "Plate"}));
            let before = plate(&mut s);
            run(&mut s, "solid.offset_face", json!({"faces": [[-39, -39, 20]], "distance": d}));
            let after = plate(&mut s);
            let want = before.0 + d * (6400.0 - two_discs(8.0, 3.0, 6.0));
            assert!(rel(after.0, want) < 1e-7, "{at:?} by {d}: {} against {want}", after.0);
            assert_eq!(after.1, before.1, "{at:?} by {d}");
        }
    }
}

/// `offset-plate-two-bosses-rounds-0.69.0.sc`, saved by SolidCraft 0.69.0: the plate above with the
/// small boss along Y, its top moved out 0.5, and then the bosses' top rims chamfered 0.5. The
/// rebuild is the same body, face names included, with nothing to say or save. Before, the Offset
/// Face was refused.
#[test]
fn two_close_bosses_offset_by_0_69_0_rebuild_the_same() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-plate-two-bosses-rounds-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = plate(&mut s);
    let said = s.settle_recheck(true);
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(said.is_empty() && !s.is_dirty(), "the same body: {said:?}");
    let rebuilt = plate(&mut s);
    assert!(rel(rebuilt.0, saved.0) < 1e-9, "{} against {}", rebuilt.0, saved.0);
    assert_eq!(rebuilt.1, saved.1);
}

/// #11377: `spring-outer-wall-offset-refused-0.69.0.sc`, saved by SolidCraft 0.69.0, is a spring
/// (`Spring`) of a 2 x 2 section between radii 9 and 11, pitch 8, its outer wall moved out 1 (`Move
/// wall`). The parameter Turns took it from 0.4 of a turn to a whole one, whose walls are each two
/// faces that meet at the half turn; 0.69.0 then refused the move and saved the spring as swept.
///
/// A 2 high section between radii r and R sweeps `2 pi (R² - r²)` in one turn, whatever the pitch:
/// `80 pi` as saved and `126 pi` with R = 12. The moved walls lie within 8e-4 mm of the exact ones, over
/// less than 2000 mm² of boundary: 1.6 mm³. The design opens as saved, the note says the spring came
/// out differently, and Undo shows its whole outer wall moved.
#[test]
fn a_springs_wall_offset_refused_by_0_69_0_builds_when_its_design_is_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/spring-outer-wall-offset-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let refused = |s: &Session| s.model.results.iter().find(|r| r.name == "Move wall").unwrap().error.is_some();
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = volume(&mut s);
    assert!(rel(saved, 80.0 * PI) < 1e-6, "shown as saved: {saved}");
    assert!(refused(&s), "0.69.0 refused it");
    let said = s.settle_recheck(true).join(" ");
    assert!(!refused(&s), "it builds now: {:?}", s.model.results);
    assert!(said.contains("Spring came out differently"), "{said}");
    assert!(rel(volume(&mut s), saved) < 1e-9, "kept as saved: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(s.model.state().bodies.len(), 1, "one body");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - 126.0 * PI).abs() < 1.6, "rebuilt: {rebuilt} against {}", 126.0 * PI);
}
