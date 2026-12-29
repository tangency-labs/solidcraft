use super::*;
use solidcraft_derive::json;

fn flat_area(s: &mut Session) -> f64 {
    run(s, "sheet.flat_pattern", json!({}));
    s.model.state().surface_sheets.first().unwrap().regions.iter().map(|r| r.area()).sum()
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-6 * want.abs(), "{what}: {got}, not {want}");
}

/// The first body's volume, its reach along x and its flat's area.
fn sizes(s: &mut Session) -> [f64; 3] {
    let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
    [body["volume_mm3"].as_f64().unwrap(), body["bbox"]["max"][0].as_f64().unwrap(), flat_area(s)]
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

/// The first body's volume and its reach along x.
fn size(s: &mut Session) -> [f64; 2] {
    let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
    [body["volume_mm3"].as_f64().unwrap(), body["bbox"]["max"][0].as_f64().unwrap()]
}

/// Designs saved by SolidCraft 0.72.0 with a wrong last flange open as saved and say so; built again they
/// are the part drawn at the length the end was cut to, from the two tests above. The rounded-end file's
/// second flange stays on the straight edge beside the round (#28979), as
/// [`a_flange_past_a_rounded_corner_of_the_moved_end_stops_at_the_end`] does now.
///
/// `flange-past-rounded-end-0.72.0.sc`: a 100 x 60 x 2.5 sheet with a flange, its end cut off at x = 98 across
/// the bend, the corner there rounded, and a second flange that ran on to the old end at x = 100.
///
/// `flange-on-cut-end-0.72.0.sc`: a 120 x 60 x 2.5 sheet with a flange, its end cut off at x = 118, a flange on
/// the other long side, and one 10 high on the cut end, set back 8 mm from the corners, that was apart from the
/// sheet.
#[test]
fn flanges_at_a_cut_end_saved_by_0_72_0_open_as_saved_and_are_right_when_rebuilt() {
    // Same construction as `a_flange_past_a_rounded_corner_of_the_moved_end_stops_at_the_end` with d = 2.
    let rounded_end_want = {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40, 0, 2.5]], "height": 15}));
        run(&mut s, "solid.offset_face", json!({"distance": -2.0, "faces": [[100, 30, 1.25]]}));
        run(&mut s, "solid.fillet", json!({"edges": [[98, 60, 1.25]], "radius": 3}));
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[40, 60, 2.5]], "height": 15}));
        size(&mut s)
    };
    for (file, saved, rebuilt) in
        [("flange-past-rounded-end-0.72.0.sc", 20089.749014717858, rounded_end_want), ("flange-on-cut-end-0.72.0.sc", 24449.297, [24695.215, 118.0])]
    {
        let path = format!("{}/src/tests/fixtures/{file}", env!("CARGO_MANIFEST_DIR"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let opened = size(&mut s);
        near(opened[0], saved, &format!("{file}: volume as saved"));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{file}: {said:?}");
        assert_eq!(size(&mut s), opened, "{file}: kept as saved");
        run(&mut s, "timeline.use_rebuilt", json!({}));
        for (got, want) in size(&mut s).into_iter().zip(rebuilt) {
            near(got, want, &format!("{file}: rebuilt"));
        }
    }
}
