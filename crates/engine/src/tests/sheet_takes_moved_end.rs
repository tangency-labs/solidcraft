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

/// A sheet with a flange on both long sides and one on its end, set back from the corners, the end
/// moved or cut in between the first two or drawn there: the part is the same, in one piece in the
/// flat. The first of the later flanges has the sheet's outline take the cut in, and the cut still
/// took the strip up to the old end from the last one's bend, which left that flange loose. Along
/// the whole end, that flange lies flat where the cut took the first one's bend, and is refused.
#[test]
fn a_flange_on_the_moved_end_after_one_on_each_long_side_is_joined_to_the_sheet() {
    for ([x, y], d) in [([120.0, 60.0], 2.0), ([80.0, 50.0], 0.1), ([120.0, 60.0], 12.5)] {
        let end = x - d;
        let sides = |drawn: f64, by_cut: bool| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [drawn, y]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[x / 2.0, 0, 2.5]], "height": 15}));
            if drawn > end && by_cut {
                run(&mut s, "solid.box", json!({"corner": [end, -50, -50], "length": 50, "width": 200, "height": 100, "operation": "cut"}));
            } else if drawn > end {
                run(&mut s, "solid.offset_face", json!({"distance": -d, "faces": [[drawn, y / 2.0, 1.25]]}));
            }
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[x / 2.0, y, 2.5]], "height": 15}));
            s
        };
        let last =
            |setback: f64| json!({"type": "edge", "edges": [[end, y / 2.0, 2.5]], "height": 10, "start_setback": setback, "end_setback": setback});
        let part = |drawn: f64, by_cut: bool| {
            let mut s = sides(drawn, by_cut);
            run(&mut s, "sheet.flange", last(8.0));
            let sizes = sizes(&mut s);
            (sizes, s.model.state().surface_sheets.first().unwrap().regions.len())
        };
        let (want, one) = part(end, false);
        assert_eq!(one, 1);
        for by_cut in [false, true] {
            let what = format!("{x} x {y} less {d}, by a cut: {by_cut}");
            let (got, pieces) = part(x, by_cut);
            assert_eq!(pieces, 1, "{what}: {got:?}, not {want:?}");
            for (g, w) in got.into_iter().zip(want) {
                near(g, w, &what);
            }
            let refused = sides(x, by_cut).execute("sheet.flange", &last(0.0)).unwrap_err().to_string();
            assert!(refused.contains("set its ends back from the corners"), "{what}: {refused}");
        }
    }
}

/// Moved out, the end asks for material the sheet can't take on yet: said, and refused as before.
#[test]
fn an_end_moved_out_is_still_refused_by_the_flat_pattern() {
    let (mut p, said) = moved(2.0);
    assert!(said["warning"].as_str().unwrap_or_default().contains("is sheet metal: its flat pattern"), "{said}");
    near(volume(&mut p.s), p.volume * 82.0 / 80.0, "volume");
    assert!(p.s.execute("sheet.flat_pattern", &json!({})).is_err());
}

/// The first body's volume, its reach along x and its flat's area.
fn sizes(s: &mut Session) -> [f64; 3] {
    let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
    [body["volume_mm3"].as_f64().unwrap(), body["bbox"]["max"][0].as_f64().unwrap(), flat_area(s)]
}

/// A 100 x 60 x 2.5 sheet with a flange on one long side, its end moved in by `d` or drawn there, the
/// corner at that end rounded, and a flange on the other long side: the part is the same.
#[test]
fn a_flange_past_a_rounded_corner_of_the_moved_end_stops_at_the_end() {
    for d in [2.0, 12.5] {
        let x = 100.0 - d;
        let part = |drawn: f64| {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [drawn, 60]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40, 0, 2.5]], "height": 15}));
            if drawn > x {
                run(&mut s, "solid.offset_face", json!({"distance": x - drawn, "faces": [[drawn, 30, 1.25]]}));
            }
            run(&mut s, "solid.fillet", json!({"edges": [[x, 60, 1.25]], "radius": 3}));
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40, 60, 2.5]], "height": 15}));
            sizes(&mut s)
        };
        let (moved, drawn) = (part(100.0), part(x));
        for (what, (got, want)) in ["volume", "reach", "flat"].into_iter().zip(moved.into_iter().zip(drawn)) {
            near(got, want, &format!("{what}, moved {d}"));
        }
        near(moved[1], x, "reach");
    }
}

/// A hole at a slant opens the flat wider than the body the move left: the hole builds, and the flat pattern names it.
#[test]
fn a_slanted_hole_after_the_move_is_named_by_the_flat_pattern() {
    let (mut p, _) = moved(-1.0);
    let before = volume(&mut p.s);
    let said = run(&mut p.s, "solid.hole", json!({"position": [40, 25, 2.5], "direction": [0.5, 0, -1], "diameter": 6}));
    assert!(said["warning"].as_str().unwrap_or_default().contains("is sheet metal: its flat pattern"), "{said}");
    // A slanted drill takes its section over the cosine of its slant from the sheet.
    let taken = std::f64::consts::PI * 9.0 * 1.25f64.sqrt() * 2.5;
    near(volume(&mut p.s), before - taken, "volume");
    let e = p.s.execute("sheet.flat_pattern", &json!({})).unwrap_err().to_string();
    assert!(e.contains("Hole") && !e.contains("Offset"), "{e}");
}

/// A cut in one sheet is read as it is without a moved end in the sheet before it: the cut one's
/// sheet comes out the same to the last digit, and the moved one keeps its end.
#[test]
fn a_cut_in_another_sheet_is_read_as_without_the_move() {
    let part = |square: bool, moves: bool| {
        let (mut p, _) = moved(-1.0);
        let s = &mut p.s;
        if !moves {
            run(s, "edit.undo", json!({}));
        }
        run(s, "sketch.create", json!({"plane": "XY", "name": "Second"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 200], "p1": [80, 250]}));
        run(s, "sketch.finish", json!({}));
        run(s, "sheet.flange", json!({"sketch": "Second"}));
        run(s, "sheet.flange", json!({"type": "edge", "edges": [[40, 200, 2.5]], "height": 15}));
        if square {
            run(s, "sketch.create", json!({"plane": "XY", "name": "Square"}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [30, 220], "p1": [40, 230]}));
            run(s, "sketch.finish", json!({}));
            run(s, "solid.extrude", json!({"sketch": "Square", "distance": 10, "direction": "symmetric", "operation": "cut"}));
        } else {
            run(s, "solid.hole", json!({"position": [40, 225, 2.5], "diameter": 6}));
        }
        let state = s.model.state();
        let sheets: Vec<_> = state.surface_sheets.iter().collect();
        assert_eq!(sheets.len(), 2);
        assert_eq!((sheets[0].own_faces, sheets[1].own_faces), (moves, false));
        serde_json::to_string(sheets[1]).unwrap()
    };
    for square in [false, true] {
        assert_eq!(part(square, true), part(square, false), "square: {square}");
    }
}

/// `flange-past-rounded-end-0.72.0.sc` was saved by SolidCraft 0.72.0: a 100 x 60 x 2.5 sheet with a flange, its
/// end cut off at x = 98 across the bend, the corner there rounded, and a second flange that ran on to the old end at
/// x = 100. It opens as saved and says so; built again, the flange stops at the end as on a sheet drawn 98 long
/// (20036.324 mm³, see `a_flange_past_a_rounded_corner_of_the_moved_end_stops_at_the_end`).
#[test]
fn a_flange_past_a_rounded_end_saved_by_0_72_0_opens_as_saved_and_stops_at_the_end_when_rebuilt() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/flange-past-rounded-end-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let size = |s: &mut Session| {
        let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
        [body["volume_mm3"].as_f64().unwrap(), body["bbox"]["max"][0].as_f64().unwrap()]
    };
    let saved = size(&mut s);
    near(saved[0], 20089.749014717858, "volume as saved");
    near(saved[1], 100.0, "reach as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    assert_eq!(size(&mut s), saved, "kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    let rebuilt = size(&mut s);
    near(rebuilt[0], 20036.324490942938, "volume rebuilt");
    near(rebuilt[1], 98.0, "reach rebuilt");
}
