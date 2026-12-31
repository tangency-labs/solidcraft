use super::*;
use solidcraft_derive::json;

/// The first body's volume and its reach along x.
fn size(s: &mut Session) -> [f64; 2] {
    let body = run(s, "inspect.measure", json!({}))["bodies"][0].clone();
    [body["volume_mm3"].as_f64().unwrap(), body["bbox"]["max"][0].as_f64().unwrap()]
}

/// A 60 x 40 x 2.5 sheet with a flange along y = 0, set back from its ends by `setback`: a relief
/// 2.5 wide and 6.25 deep is cut beside each end.
fn sheet(setback: f64) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let first = json!({"type": "edge", "edges": [[20, 0, 2.5]], "height": 8, "start_setback": setback, "end_setback": setback});
    run(&mut s, "sheet.flange", first);
    s
}

fn cut_end(s: &mut Session, x: f64) {
    run(s, "solid.box", json!({"corner": [x, -60, -60], "length": 200, "width": 160, "height": 120, "operation": "cut"}));
}

/// The end cut off by an Extrude square through the sheet, which goes straight into its outline.
fn extrude_end(s: &mut Session, x: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": "End"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [x, -60], "p1": [200, 100]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "End", "distance": 60, "symmetric": true, "operation": "cut"}));
}

fn other_side(s: &mut Session) {
    run(s, "sheet.flange", json!({"type": "edge", "edges": [[20, 40, 2.5]], "height": 8}));
}

/// The relief beside a flange set back 3 lies at x = 57 to 59.5. The end cut off at x = 58 takes
/// 2 x 40 of the sheet less the relief's 1.5 x 6.25 there, 2.5 thick, and nothing stays past it.
#[test]
fn a_cut_through_a_bend_relief_leaves_no_strip_past_it() {
    let mut s = sheet(3.0);
    let before = size(&mut s)[0];
    cut_end(&mut s, 58.0);
    let [volume, reach] = size(&mut s);
    assert!((reach - 58.0).abs() < 1e-6, "reach {reach}");
    let took = 2.5 * (2.0 * 40.0 - 1.5 * 6.25);
    assert!((before - volume - took).abs() < 1e-6 * before, "took {}, not {took}", before - volume);
}

/// A flange on the other long side is the same part whether the end is cut off before it or after.
#[test]
fn a_flange_after_a_cut_into_a_bend_relief_stops_at_the_cut() {
    for (setback, off) in [(3.0, 0.5), (3.0, 2.0), (3.0, 12.5), (8.0, 6.0), (12.0, 12.5)] {
        let x = 60.0 - off;
        let (mut before, mut after) = (sheet(setback), sheet(setback));
        other_side(&mut before);
        cut_end(&mut before, x);
        cut_end(&mut after, x);
        other_side(&mut after);
        let (want, got) = (size(&mut before), size(&mut after));
        let what = format!("set back {setback}, cut at {x}: {got:?}, not {want:?}");
        assert!((got[1] - x).abs() < 1e-6 && (want[1] - x).abs() < 1e-6, "{what}");
        assert!((got[0] - want[0]).abs() < 1e-6 * want[0], "{what}");
    }
}

/// A 60 x 40 sheet of thickness `t`, bend radius `t`, with a flange 10 high along y = 0 set back from its
/// ends by `setback`: the relief beside each end is `t` wide.
fn sheet_of(t: f64, setback: f64) -> Session {
    let mut s = Session::default();
    base(&mut s, t, 60.0);
    long_side(&mut s, t, 0.0, setback);
    s
}

/// A flat sheet of thickness `t`, bend radius `t`, `length` along x and 40 along y.
fn base(s: &mut Session, t: f64, length: f64) {
    run(s, "sheet.manage_rules", json!({"name": "R", "thickness": format!("{t} mm"), "active": true}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [length, 40]}));
    run(s, "sketch.finish", json!({}));
    run(s, "sheet.flange", json!({"sketch": "Base"}));
}

/// A flange 10 high on the long side at `y`, set back from its ends by `setback`.
fn long_side(s: &mut Session, t: f64, y: f64, setback: f64) {
    run(s, "sheet.flange", json!({"type": "edge", "edges": [[20, y, t]], "height": 10, "start_setback": setback, "end_setback": setback}));
}

/// The square millimetres a flange 10 high adds across its bend: a quarter ring from radius `t` to 2 `t`
/// and the wall above it, less the sheet the bend replaces.
fn flange_section(t: f64) -> f64 {
    std::f64::consts::FRAC_PI_4 * 3.0 * t * t + (10.0 - 2.0 * t) * t - 2.0 * t * t
}

/// The faces, edges and vertices of the one body there is, in one shell.
fn counts(s: &mut Session) -> [u64; 3] {
    let bodies = run(s, "inspect.measure", json!({}))["bodies"].clone();
    let [body] = bodies.as_array().unwrap().as_slice() else { panic!("one body: {bodies}") };
    assert_eq!(body["kernel"]["shells"].as_u64(), Some(1));
    ["faces", "edges", "vertices"].map(|k| body[k].as_u64().unwrap())
}

/// A 60 x 40 sheet whose first flange is set back by no more than its relief is wide (the thickness): past
/// the bend's end there is no slot, the sheet's corner beside the bend is left out. With the end cut off at
/// x, a flange on the other long side stops at x, before the cut or after it: `t` x (40 x) of sheet, x and
/// x less the set-back of flange, less the corner at the start, 2 `t` deep (#42857). A channel has 12 long
/// faces and 2 ends; the set-back at the start parts the first flange's end from the sheet's, with the
/// sheet's side between them.
#[test]
fn a_flange_after_a_cut_past_a_corner_beside_a_bend_stops_at_the_cut() {
    for (t, setback) in [(1.0, 0.5), (1.0, 0.99), (1.0, 1.0), (2.5, 0.5), (2.5, 2.475), (2.5, 2.5), (2.5, 0.0)] {
        // The last takes the end of the set-back alone.
        for x in [50.0, 30.0, 60.0 - setback] {
            if x == 60.0 {
                continue;
            }
            let want = t * 40.0 * x + (2.0 * x - setback) * flange_section(t) - t * setback * 2.0 * t;
            let (mut before, mut after) = (sheet_of(t, setback), sheet_of(t, setback));
            long_side(&mut before, t, 40.0, 0.0);
            cut_end(&mut before, x);
            cut_end(&mut after, x);
            long_side(&mut after, t, 40.0, 0.0);
            for (what, s) in [("flange first", &mut before), ("cut first", &mut after)] {
                let [volume, reach] = size(s);
                assert!((reach - x).abs() < 1e-6, "{t} thick, set back {setback}, cut at {x}, {what}: reach {reach}");
                assert!((volume - want).abs() < 1e-6 * want, "{t} thick, set back {setback}, cut at {x}, {what}: {volume}, not {want}");
                let faces = if setback > 0.0 { [16, 40, 26] } else { [14, 36, 24] };
                assert_eq!(counts(s), faces, "{t} thick, set back {setback}, cut at {x}, {what}");
            }
        }
    }
}

/// The end cut off within the set-back of the first flange, or where its bend ends, then a flange on the new
/// end. Set back from the corners, it runs from corner to corner less its set-backs. Along the whole end, it
/// makes the part that a sheet drawn with that end makes, with the same corner beside the first (#42857). The
/// end is cut off by a box, read off the body, and by an Extrude, which goes straight into the outline.
#[test]
fn a_flange_on_an_end_cut_within_a_set_back_starts_from_the_corner() {
    for (t, setback, off) in [(1.0, 1.0, 0.5), (2.5, 2.5, 1.25), (2.5, 2.0, 0.5), (1.0, 1.0, 1.0), (2.5, 2.5, 2.5), (2.5, 1.25, 1.25)] {
        let x = 60.0 - off;
        let end = |back: f64| json!({"type": "edge", "edges": [[x, 20, t]], "height": 10, "start_setback": back, "end_setback": back});
        for (tool, cut_off) in [("box", cut_end as fn(&mut Session, f64)), ("extrude", extrude_end)] {
            let cut = || {
                let mut s = sheet_of(t, setback);
                cut_off(&mut s, x);
                s
            };
            let what = format!("{t} thick, set back {setback}, cut at {x} by {tool}");
            let mut s = cut();
            let before = size(&mut s)[0];
            let back = 3.0 * t;
            run(&mut s, "sheet.flange", end(back));
            // It adds its section over its length, less the reliefs beside it: `t` wide and 2.5 `t` deep.
            let want = (40.0 - 2.0 * back) * flange_section(t) - 2.0 * t * 2.5 * t * t;
            let adds = size(&mut s)[0] - before;
            assert!((adds - want).abs() < 1e-6 * before, "{what}: adds {adds}, not {want}");

            let mut s = cut();
            run(&mut s, "sheet.flange", end(0.0));
            let mut drawn = Session::default();
            base(&mut drawn, t, x);
            let first = json!({"type": "edge", "edges": [[20, 0, t]], "height": 10, "start_setback": setback, "end_setback": setback - off});
            run(&mut drawn, "sheet.flange", first);
            run(&mut drawn, "sheet.flange", end(0.0));
            let (got, want) = (size(&mut s), size(&mut drawn));
            assert!((got[0] - want[0]).abs() < 1e-6 * want[0] && (got[1] - x).abs() < 1e-6, "{what}, along the end: {got:?}, not {want:?}");
            assert_eq!(counts(&mut s), counts(&mut drawn), "{what}, along the end");
        }
    }
}

/// A sheet whose long sides have flanges set back 5, its end cut off at a slant from x = 62 to 58,
/// then a flange set back 8 on that end. The set-back there would count from the bend beside it, not
/// from the corner (#42768): the flange is refused, or it is the one of the sheet drawn with that end.
#[test]
fn a_flange_on_an_end_cut_at_a_slant_through_reliefs_is_as_drawn_or_refused() {
    let (low, high) = (62.0, 58.0);
    let part = |ends: [f64; 2]| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [ends[0], 0], [ends[1], 40], [0, 40]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        s
    };
    let sides = |s: &mut Session| {
        for y in [0.0, 40.0] {
            let side = json!({"type": "edge", "edges": [[20, y, 2.5]], "height": 10, "start_setback": 5, "end_setback": 5});
            run(s, "sheet.flange", side);
        }
    };
    let last = json!({"type": "edge", "edges": [[(low + high) / 2.0, 20, 2.5]], "height": 10, "start_setback": 8, "end_setback": 8});
    let mut drawn = part([low, high]);
    sides(&mut drawn);
    let plain = size(&mut drawn)[0];
    run(&mut drawn, "sheet.flange", last.clone());
    let adds = size(&mut drawn)[0] - plain;

    let mut s = part([72.0, 72.0]);
    sides(&mut s);
    // The slanted line carried on past both long sides.
    let at = |y: f64| low + (high - low) * y / 40.0;
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, -90], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "K"}));
    run(&mut s, "sketch.line", json!({"points": [[at(-60.0), -60], [200, -60], [200, 100], [at(100.0), 100]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "K", "distance": 180, "operation": "cut"}));
    let cut = size(&mut s)[0];
    if s.execute("sheet.flange", &last).is_ok() {
        let got = size(&mut s)[0] - cut;
        assert!((got - adds).abs() < 1e-6 * plain, "the last flange adds {got}, not {adds}");
    }
}

/// The relief of a flange on the end, set back 3, runs into the bend of the flange beside it, which
/// has its material there. The end cut off just before the relief's bottom takes what the cutting
/// box and the sheet share, no more and no less, with that flange on either side and on both.
#[test]
fn a_cut_through_a_relief_that_runs_into_another_bend_takes_what_it_shares_with_the_sheet() {
    for sides in [&[][..], &[0.0], &[40.0], &[0.0, 40.0]] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
        for y in sides {
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[30, y, 2.5]], "height": 15}));
        }
        run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[60, 20, 2.5]], "height": 15, "start_setback": 3, "end_setback": 3}));
        let before = size(&mut s)[0];
        run(&mut s, "solid.box", json!({"corner": [54, -60, -60], "length": 200, "width": 160, "height": 120, "operation": "new"}));
        let shared = run(&mut s, "inspect.interference", json!({}));
        let shared: f64 = shared["interferences"].as_array().unwrap().iter().map(|p| p["volume_mm3"].as_f64().unwrap()).sum();
        run(&mut s, "edit.undo", json!({}));
        cut_end(&mut s, 54.0);
        let [volume, reach] = size(&mut s);
        assert!((reach - 54.0).abs() < 1e-6, "{sides:?}: reach {reach}");
        assert!(shared > 0.0 && (before - volume - shared).abs() < 1e-3, "{sides:?}: took {}, not {shared}", before - volume);
    }
}

/// `cut-into-bend-relief-0.72.0.sc` was saved by SolidCraft 0.72.0: the sheet above with its first flange set back
/// 3, its end cut off at x = 58, and a flange on the other long side, which reached x = 59.5. It opens as saved
/// and says so; built again, it stops at the cut.
#[test]
fn a_cut_into_a_bend_relief_saved_by_0_72_0_opens_as_saved_and_stops_at_the_cut_when_rebuilt() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/cut-into-bend-relief-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = size(&mut s);
    assert!((saved[0] - 6842.461143005386).abs() < 1e-3 && (saved[1] - 59.5).abs() < 1e-6, "as saved: {saved:?}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    assert_eq!(size(&mut s), saved, "kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    let mut drawn = sheet(3.0);
    other_side(&mut drawn);
    cut_end(&mut drawn, 58.0);
    let (got, want) = (size(&mut s), size(&mut drawn));
    assert!((got[0] - want[0]).abs() < 1e-6 * want[0] && (got[1] - 58.0).abs() < 1e-6, "rebuilt: {got:?}, not {want:?}");
}

/// A cut that takes nothing beside the corner leaves the corner in the outline: on a sheet whose end slants,
/// from x = 60 at the first flange to 50, a square hole in the middle and then a flange on that end give the
/// part they give the other way round. So do a first cut within the set-back, a second one past the bend's
/// end and a flange on the other long side.
#[test]
fn a_cut_away_from_a_corner_beside_a_bend_leaves_it_to_the_next_flange() {
    let hole = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [20, 15, -60], "length": 6, "width": 7, "height": 120, "operation": "cut"}));
    };
    for t in [1.0, 2.5] {
        let end = json!({"type": "edge", "edges": [[55, 20, t]], "height": 10});
        let slanted = || {
            let mut s = Session::default();
            run(&mut s, "sheet.manage_rules", json!({"name": "R", "thickness": format!("{t} mm"), "active": true}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [50, 40], [0, 40]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
            long_side(&mut s, t, 0.0, t);
            s
        };
        let (mut hole_first, mut end_first) = (slanted(), slanted());
        hole(&mut hole_first);
        run(&mut hole_first, "sheet.flange", end.clone());
        run(&mut end_first, "sheet.flange", end);
        hole(&mut end_first);
        let (got, want) = (size(&mut hole_first), size(&mut end_first));
        assert!((got[0] - want[0]).abs() < 1e-6 * want[0], "{t} thick, slanted end: {got:?}, not {want:?}");
        assert_eq!(counts(&mut hole_first), counts(&mut end_first), "{t} thick, slanted end");

        let mut twice = sheet_of(t, t);
        cut_end(&mut twice, 60.0 - t / 2.0);
        cut_end(&mut twice, 50.0);
        long_side(&mut twice, t, 40.0, 0.0);
        let want = t * 40.0 * 50.0 + (100.0 - t) * flange_section(t) - 2.0 * t * t * t;
        let [volume, reach] = size(&mut twice);
        assert!((volume - want).abs() < 1e-6 * want && (reach - 50.0).abs() < 1e-6, "{t} thick, cut twice: {volume} to {reach}, not {want}");
        assert_eq!(counts(&mut twice), [16, 40, 26], "{t} thick, cut twice");
    }
}

/// Two designs saved by SolidCraft 0.77.0: the 2.5 thick sheet above with its first flange set back 2.5, its end
/// cut off at x = 50 by a box or by Combine, and a flange on the other long side, which reached the old end at
/// x = 60. Each opens as saved and says so; built again, it stops at the cut.
#[test]
fn a_cut_past_a_corner_beside_a_bend_saved_by_0_77_0_opens_as_saved_and_stops_at_the_cut_when_rebuilt() {
    let want = 2.5 * 40.0 * 50.0 + (50.0 + 47.5) * flange_section(2.5) - 2.5 * 2.5 * 5.0;
    for name in ["cut-past-a-corner-beside-a-bend", "combine-cut-past-a-corner-beside-a-bend"] {
        let path = format!("{}/src/tests/fixtures/{name}-0.77.0.sc", env!("CARGO_MANIFEST_DIR"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let saved = size(&mut s);
        assert!((saved[0] - 6546.609839640585).abs() < 1e-3 && (saved[1] - 60.0).abs() < 1e-6, "{name}, as saved: {saved:?}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{name}: {said:?}");
        assert_eq!(size(&mut s), saved, "{name}: kept as saved");
        run(&mut s, "timeline.use_rebuilt", json!({}));
        let [volume, reach] = size(&mut s);
        assert!((volume - want).abs() < 1e-6 * want && (reach - 50.0).abs() < 1e-6, "{name}, rebuilt: {volume} to {reach}, not {want}");
        assert_eq!(counts(&mut s), [16, 40, 26], "{name}, rebuilt");
    }
}

/// A slot, a bore or a notch that runs into a relief, from the bend's side of it, from its other side or
/// past its bottom, leaves the sheet running on past the relief: a flange on the end beside it then gives
/// the part it gives when it is made first. The relief is 2.5 wide and 6.25 deep and ends where the
/// first flange, set back 6 or 12, starts; at 12 the cuts are clear of the second flange's bend.
#[test]
fn a_flange_after_a_cut_that_joins_a_bend_relief_is_as_if_made_before_it() {
    let slot = |x: f64, width: f64, y: f64, depth: f64| {
        ("solid.box", json!({"corner": [x, y, -60], "length": width, "width": depth, "height": 120, "operation": "cut"}))
    };
    let bore = |x: f64, y: f64| ("solid.cylinder", json!({"radius": 1.5, "height": 120, "base": [x, y, -60], "axis": "Z", "operation": "cut"}));
    let from_outside = |x: f64| slot(x, 2.0, -10.0, 12.928);
    let cuts =
        [(6, from_outside(5.868)), (6, from_outside(6.0)), (6, bore(7.344, 2.34)), (12, slot(9.0, 1.5, 2.0, 2.0)), (12, slot(10.0, 1.0, 5.0, 8.0))];
    for (relief_at, (what, params)) in cuts {
        for setback in [0.0, 3.0] {
            let end = json!({"type": "edge", "edges": [[0, 25, 2.5]], "height": 8, "start_setback": setback, "end_setback": setback});
            let part = |cut_first: bool| {
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
                run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
                run(&mut s, "sketch.finish", json!({}));
                run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
                let first = json!({"type": "edge", "edges": [[20, 0, 2.5]], "height": 15, "start_setback": relief_at, "end_setback": relief_at});
                run(&mut s, "sheet.flange", first);
                if cut_first {
                    run(&mut s, what, params.clone());
                    run(&mut s, "sheet.flange", end.clone());
                } else {
                    run(&mut s, "sheet.flange", end.clone());
                    run(&mut s, what, params.clone());
                }
                volume_of_all(&mut s)
            };
            let (after, before) = (part(true), part(false));
            assert!((after - before).abs() < 1e-3, "{what} {params}, set back {setback}: {after}, not {before}");
        }
    }
}

/// Holes through a bend beside its relief, and the end cut off square through that relief: the end's cut
/// takes what the cutting box shares with the sheet, nothing stays past it, and every order gives the
/// same part. The holes are one through the bend, one that also opens into the relief, and three of which
/// the last parts the flange.
#[test]
fn holes_through_a_bend_and_a_cut_through_its_relief_give_one_part_in_any_order() {
    for holes in [&[[45.0, 5.0, 3.0]][..], &[[55.5, 5.0, 3.0]], &[[33.7, 5.0, 3.5], [38.7, 6.0, 3.7], [34.1, 3.2, 5.473]]] {
        let mut volumes = Vec::new();
        for first in 0..=holes.len() {
            let mut s = sheet(3.0);
            let drill = |s: &mut Session, holes: &[[f64; 3]]| {
                for [x, y, r] in holes {
                    run(s, "solid.cylinder", json!({"radius": r, "height": 90, "base": [x, y, -30], "axis": "Z", "operation": "cut"}));
                }
            };
            drill(&mut s, &holes[..first]);
            let before = volume_of_all(&mut s);
            run(&mut s, "solid.box", json!({"corner": [58, -60, -60], "length": 200, "width": 160, "height": 120, "operation": "new"}));
            let shared = run(&mut s, "inspect.interference", json!({}));
            let shared: f64 = shared["interferences"].as_array().unwrap().iter().map(|p| p["volume_mm3"].as_f64().unwrap()).sum();
            run(&mut s, "edit.undo", json!({}));
            cut_end(&mut s, 58.0);
            let took = before - volume_of_all(&mut s);
            assert!(shared > 0.0 && (took - shared).abs() < 1e-2, "{holes:?}, end cut after {first}: took {took}, not {shared}");
            drill(&mut s, &holes[first..]);
            assert!((size(&mut s)[1] - 58.0).abs() < 1e-6, "{holes:?}, end cut after {first}: reach {}", size(&mut s)[1]);
            volumes.push(volume_of_all(&mut s));
        }
        assert!(volumes.iter().all(|v| (v - volumes[0]).abs() < 0.05), "{holes:?}: {volumes:?}");
    }
}

/// The volume of every body.
fn volume_of_all(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum()
}
