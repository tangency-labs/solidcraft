use super::*;
use solidcraft_derive::json;

/// How many faces of the design are cylinders, and its volume.
fn bends(s: &mut Session) -> (usize, f64) {
    let cylinders = run(s, "model.select", json!({"kind": "face", "type": "cylinder"}))["matches"].as_array().map_or(0, Vec::len);
    let m = run(s, "inspect.measure", json!({}));
    (cylinders, m["bodies"][0]["volume_mm3"].as_f64().unwrap())
}

/// `offset-face-bend-spline-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// an 80 x 50 sheet with one bent flange, its end face moved 1 mm in. The kernel extends the bend
/// as it moves the face, and the bend's two cylinders came out as splines. The section stays the
/// same over the length, so the volume is 79 / 80 of what it was. Opened, it is shown as saved
/// until the rebuild, which has the same size and faces, takes its place with its two cylinders.
#[test]
fn a_bend_beside_a_moved_face_is_a_cylinder_again() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-bend-spline-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (cylinders, saved) = bends(&mut s);
    assert_eq!(cylinders, 0, "as 0.69.0 saved it");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "nothing to say of a sheet of the same shape: {said:?}");
    let (cylinders, rebuilt) = bends(&mut s);
    assert_eq!(cylinders, 2, "rebuilt");
    assert!((rebuilt - saved).abs() < 1e-6 * saved, "{rebuilt}, not {saved}");
    let whole = saved * 80.0 / 79.0;
    for d in [-1.0, -0.1, 0.5, 2.0] {
        let mut s = end_moved(d);
        let (cylinders, volume) = bends(&mut s);
        assert_eq!(cylinders, 2, "moved {d}");
        let want = whole * (80.0 + d) / 80.0;
        assert!((volume - want).abs() < 1e-6 * want, "moved {d}: {volume}, not {want}");
    }
}

/// An 80 x 50 x 2.5 sheet with one flange, its end face at x = 80 moved by `d`.
fn end_moved(d: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40.0, 0, 2.5]], "height": 15}));
    run(&mut s, "solid.offset_face", json!({"distance": d, "faces": [[80, 25.0, 1.25]]}));
    s
}

/// What a round of `radius` takes off all edges of the end of a sheet `thickness` thick with the
/// section `area`: (1 - pi / 4) r2 along each edge. The section is a strip, bent or not `area /
/// thickness` long along its middle, so its outline is twice that and twice the thickness.
fn rounded_end(area: f64, thickness: f64, radius: f64) -> f64 {
    (1.0 - std::f64::consts::FRAC_PI_4) * radius * radius * 2.0 * (area / thickness + thickness)
}

/// `offset-face-bend-end-again-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// the end of a bent sheet moved 1 mm in, the same end moved 1.5 mm out, and all its edges rounded
/// by 0.4 mm. The later steps picked the end as one face, across the bend. Computed again, the end
/// is still one face, so both steps find it.
#[test]
fn later_steps_on_the_moved_end_of_a_bent_sheet_still_find_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-bend-end-again-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (_, saved) = bends(&mut s);
    run(&mut s, "timeline.compute_all", json!({}));
    let (cylinders, rebuilt) = bends(&mut s);
    assert!(cylinders >= 2, "the bend is round again: {cylinders}");
    assert!((rebuilt - saved).abs() < 1e-5 * saved, "{rebuilt}, not {saved}");
}

/// All edges of the moved end round, whichever way it moved, as they did while the bend was a spline.
#[test]
fn the_edges_of_the_moved_end_of_a_bent_sheet_round() {
    for d in [-1.0, -0.3, 1.0] {
        let mut s = end_moved(d);
        let (_, plain) = bends(&mut s);
        run(&mut s, "solid.fillet", json!({"faces": [[80.0 + d, 25.0, 1.25]], "radius": 0.4}));
        let (_, rounded) = bends(&mut s);
        let want = rounded_end(plain / (80.0 + d), 2.5, 0.4);
        assert!((plain - rounded - want).abs() < 0.05 * want, "moved {d}: the rounds take {}, not {want}", plain - rounded);
    }
}

/// What an 80 x 50 x 2.5 sheet with two outline corners rounded by 6 mm weighs, its end moved by `d`.
/// The rounds stay as they are, and each takes (1 - pi / 4) r2 off its corner.
fn rounded_corners(d: f64) -> f64 {
    2.5 * ((80.0 + d) * 50.0 - 2.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 36.0)
}

/// A flat sheet with rounded outline corners, a side beside one moved in: the rounds are no bends,
/// so the sheet takes the change. It has a flat pattern, and a flange made later on another edge
/// builds on the moved sheet. That flange stays on the straight stretch under the top round (#28979):
/// 50 − 6 = 44 long, so it weighs about 830 (it used to run onto the round and weigh over 900). Moving
/// the far side must not change that weight.
#[test]
fn a_side_moved_beside_a_rounded_corner_stays_part_of_the_sheet() {
    // what the flange weighs, from the sheet with no side moved
    let mut flange = None;
    for d in [0.0, -0.2, -1.0, -3.0] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "solid.fillet", json!({"edges": [[80, 50, 1.25], [0, 50, 1.25]], "radius": 6}));
        if d != 0.0 {
            run(&mut s, "solid.offset_face", json!({"distance": d, "faces": [[80, 12, 1.25]]}));
        }
        let (_, plain) = bends(&mut s);
        assert!((plain - rounded_corners(d)).abs() < 1e-5 * plain, "moved {d}: {plain}, not {}", rounded_corners(d));
        run(&mut s, "sheet.flat_pattern", json!({}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[0, 25, 2.5]], "height": 12}));
        let (_, bent) = bends(&mut s);
        let more = bent - plain;
        let first = *flange.get_or_insert(more);
        // ~830 on the 44 mm straight edge (#28979); same for every move of the far side.
        assert!(more > 800.0 && more < 860.0 && (more - first).abs() < 1e-3, "moved {d}: the flange weighs {more}, not {first}");
    }
}

/// `offset-face-rounded-corner-sheet-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run
/// --save`): that sheet with its end moved 1 mm in and the flange made after. 0.70.0's flange ran onto
/// the round at the top of the left edge; rebuilt, the flange stays on the straight edge (#28979) as
/// [`a_side_moved_beside_a_rounded_corner_stays_part_of_the_sheet`] does now. The end is still moved:
/// 80 − 1 mm long, not 80.
#[test]
fn a_saved_flange_after_a_side_moved_beside_a_rounded_corner_keeps_the_move() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-face-rounded-corner-sheet-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (_, saved) = bends(&mut s);
    run(&mut s, "timeline.compute_all", json!({}));
    let (_, rebuilt) = bends(&mut s);
    // Fresh build with the end moved 1 mm in: plate 79 × 50 less two R6 corners, flange 12 high on
    // the left edge of length 44 (the top round kept for bend relief).
    let mut fresh = Session::default();
    run(&mut fresh, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut fresh, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [80, 50]}));
    run(&mut fresh, "sketch.finish", json!({}));
    run(&mut fresh, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut fresh, "solid.fillet", json!({"edges": [[80, 50, 1.25], [0, 50, 1.25]], "radius": 6}));
    run(&mut fresh, "solid.offset_face", json!({"distance": -1.0, "faces": [[80, 12, 1.25]]}));
    run(&mut fresh, "sheet.flange", json!({"type": "edge", "edges": [[0, 25, 2.5]], "height": 12}));
    let (_, want) = bends(&mut fresh);
    assert!(rebuilt < saved && (rebuilt - want).abs() < 1e-6 * want, "{rebuilt}, not {want} (saved {saved})");
    run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": "-3"}}));
    let (_, shorter) = bends(&mut s);
    let less = 2.0 * 50.0 * 2.5;
    assert!((rebuilt - shorter - less).abs() < 1e-3, "2 mm shorter takes {}, not {less}", rebuilt - shorter);
    run(&mut s, "sheet.flat_pattern", json!({}));
}

/// A bent sheet with a rounded outline corner, the end across the bend moved in beside that corner.
/// The move extends the corner's round, not the bend, which only gets shorter: the sheet takes the
/// change. It has a flat pattern as long as the moved end leaves it, and the same end moves again.
/// The round goes along with the end, so each move takes its length off the whole section.
#[test]
fn an_end_moved_in_beside_a_rounded_corner_of_a_bent_sheet_stays_part_of_it() {
    let (length, radius, d) = (34.64, 3.21, 2.1221);
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [43.59, length]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[0, 17.32, 2.5]], "height": 8.2}));
    let (_, whole) = bends(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[43.59, 0, 1.25]], "radius": radius}));
    let corner = 2.5 * (1.0 - std::f64::consts::FRAC_PI_4) * radius * radius;
    let want = |d: f64| whole * (length - d) / length - corner;
    run(&mut s, "solid.offset_face", json!({"distance": -d, "faces": [[20, 0, 1.25]]}));
    let (cylinders, moved) = bends(&mut s);
    assert_eq!(cylinders, 3, "the bend's two and the corner's");
    assert!((moved - want(d)).abs() < 1e-5 * moved, "{moved}, not {}", want(d));
    let flat = run(&mut s, "sheet.flat_pattern", json!({}));
    let bend = flat["bends"][0]["length"].as_f64().unwrap();
    assert!((bend - (length - d)).abs() < 1e-6, "the bend is {bend} long, not {}", length - d);
    run(&mut s, "solid.offset_face", json!({"distance": -0.5, "faces": [[20, d, 1.25]]}));
    let (_, again) = bends(&mut s);
    assert!((again - want(d + 0.5)).abs() < 1e-5 * again, "{again}, not {}", want(d + 0.5));
}
