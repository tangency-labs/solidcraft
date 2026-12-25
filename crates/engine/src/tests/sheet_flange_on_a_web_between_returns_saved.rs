use super::*;
use std::f64::consts::{FRAC_PI_2, PI};

/// A quarter bend of inside radius 1 in 1 mm sheet, K 0.5: how long it is in the flat.
const BEND: f64 = FRAC_PI_2 * 1.5;

/// The one body's volume and number of faces.
#[track_caller]
fn holds(s: &mut Session, when: &str, want: (f64, u64)) {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 1, "{when}: {m}");
    let got = (bodies[0]["volume_mm3"].as_f64().unwrap(), bodies[0]["faces"].as_u64().unwrap());
    assert!(rel(got.0, want.0) < 1e-9 && got.1 == want.1, "{when}: {got:?} against {want:?}");
}

/// #19758's channel by hand (1 mm sheet, bends of inside radius 1, K 0.5, corners `gap` apart): side
/// walls 100 long and 50 high at y = 0 and y = 60, the web between them at x = 100, and a return 10
/// high turned in along each side wall's top. The web is cut 1 + c down beside each return and for c
/// past it, c = gap/√2.
fn channel(gap: f64) -> f64 {
    let c = gap / 2.0_f64.sqrt();
    56.0 * 50.0 - 2.0 * (8.0 + c) * (1.0 + c) + 2.0 * (98.0 * 48.0 + 48.0 * BEND + 98.0 * BEND + 8.0 * (99.0 - c))
}

/// [`channel`] with a flange 8 high on the web's top between the returns. It is as wide as the web's
/// top there, its bend starts 2 below the top, and a relief 1 wide goes 0.5 deeper at each end: of
/// that, only what the step has not already cut away is lost.
fn channel_with_a_flange(gap: f64) -> f64 {
    let c = gap / 2.0_f64.sqrt();
    channel(gap) + (56.0 - 2.0 * (8.0 + c)) * (6.0 + BEND - 2.0) - 2.0 * (2.5 - (1.0 + c)).max(0.0)
}

/// Opens the 0.69.0 design `file`, which shows `saved` and says it came out differently; Undo shows
/// `rebuilt`, with every feature built.
#[track_caller]
fn opens(file: &str, saved: (f64, u64), rebuilt: (f64, u64)) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved", saved);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("P came out differently"), "{said}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "kept as saved", saved);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt", rebuilt);
}

/// #19758: the channel saved by 0.69.0 with a flange on its web's top. There the returns cut the
/// whole top down by 1 + c, so the flange was picked on one edge, named by its two faces. Now the web
/// steps back up between the returns, and the saved name is that of several edges. The flange goes
/// on the free one, 1 + c above the saved point.
#[test]
fn a_flange_0_69_0_put_on_a_web_between_returns_stays_on_it() {
    opens("sheet-flange-on-a-web-between-returns-0.69.0.sc", (14622.344882440018, 46), (channel_with_a_flange(1.0), 46));
}

/// The same with corners 3 mm apart: the web's top is now 3.12 above the saved point, further than
/// a pick looks for a free edge (twice the thickness).
#[test]
fn a_flange_0_69_0_put_on_a_web_stays_on_it_across_a_wide_gap() {
    opens("sheet-flange-on-a-web-between-returns-wide-gap-0.69.0.sc", (14520.521505951992, 46), (channel_with_a_flange(3.0), 42));
}

/// #19758: a wall 40 high beside one 10 high on a 100 x 60 base, saved by 0.69.0 with a hem 6 long
/// on the taller wall's end. The end now steps out past the shorter wall by 1 + c, from 10 + c up,
/// and the hem goes with it: a half turn of radius 0.5, π in the flat, then 4.5 straight.
#[test]
fn a_hem_0_69_0_put_on_a_taller_walls_end_stays_on_it() {
    let c = 0.5_f64.sqrt();
    let walls = 98.0 * 58.0 + (98.0 + 58.0) * BEND + (59.0 - c) * 38.0 + 8.0 * (99.0 - c) + (1.0 + c) * (30.0 - c);
    opens("sheet-hem-on-a-taller-walls-end-0.69.0.sc", (9282.287208104008, 26), (walls + (30.0 - c) * (PI + 4.5), 26));
}

/// A flange made on the stepped web names a piece of its top. With the returns suppressed the top
/// is one edge again and the flange takes all of it; with them back it is as it was.
#[test]
fn a_flange_on_a_stepped_web_stays_when_the_returns_are_suppressed() {
    let mut s = Session::default();
    let rule = json!({"name": "T1", "thickness": "1 mm", "bend_radius": "1 mm", "k_factor": "0.5", "gap": "1 mm", "active": true});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 60], [100, 60], [100, 0], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "U", "curves": ["l1", "l2", "l3"], "distance": "50", "body_name": "P"}));
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 50], [50, 60, 50]], "height": 10, "flip": true, "name": "Returns"}));
    run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 50]], "height": 8, "flip": true, "name": "Top"}));
    let built = |s: &Session| assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "made", (channel_with_a_flange(1.0), 46));
    run(&mut s, "timeline.suppress", json!({"feature": "Returns", "suppressed": true}));
    built(&s);
    // Now the flange is the shorter one at the web's corners: it runs between the side walls, c off
    // each one's inner face, and cuts each wall's top down by 1 + c beside it and for c past it.
    let c = 0.5_f64.sqrt();
    let walls = 2.0 * (98.0 * 50.0 + 48.0 * BEND - (6.0 + c) * (1.0 + c));
    holds(&mut s, "without the returns", (walls + 56.0 * (48.0 + BEND) + (58.0 - 2.0 * c) * 6.0, 34));
    run(&mut s, "timeline.suppress", json!({"feature": "Returns", "suppressed": false}));
    built(&s);
    holds(&mut s, "with them again", (channel_with_a_flange(1.0), 46));
}

/// #34134: a wall 40 high with a notch in its top, from y = 25 to 35, saved by 0.69.0 with a flange
/// 8 high on the half before the notch. The notch is made to reach from y = -5 to 35, which takes
/// that half away: the flange asks for a new pick, as on 0.69.0, and does not move to the half after
/// the notch. What is left is the base, the bend and the wall, 60 wide, less the notch's 35 x 15.
#[test]
fn a_flange_0_69_0_put_beside_a_notch_does_not_jump_over_it() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-flange-beside-a-notch-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let lip = |s: &Session| s.model.results.iter().filter_map(|r| r.error.as_ref().map(ToString::to_string)).collect::<Vec<_>>();
    assert_eq!(lip(&s), Vec::<String>::new(), "opened");
    run(&mut s, "timeline.edit", json!({"feature": "N", "set": {"corner": [90, -5, 25], "width": "40"}}));
    let errors = lip(&s);
    assert!(matches!(errors.as_slice(), [e] if e.contains("free edge") || e.contains("pick")), "{errors:?}");
    let volume = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let plain = 98.0 * 60.0 + 60.0 * BEND + 60.0 * 38.0 - 35.0 * 15.0;
    assert!(rel(volume, plain) < 1e-9, "{volume} against {plain}");
}

/// #34134: a wall 40 high beside one 10 high, saved by 0.69.0 with its end, picked 25 up, moved out
/// by an Offset Face. The end is now two faces, the upper stepped out, and that is the one moved: it
/// is 40 - 10 - c high and 1 thick.
#[test]
fn an_offset_face_0_69_0_put_on_a_taller_walls_end_moves_the_part_above_its_neighbour() {
    let c = 0.5_f64.sqrt();
    let walls = 98.0 * 58.0 + (98.0 + 58.0) * BEND + (59.0 - c) * 38.0 + 8.0 * (99.0 - c) + (1.0 + c) * (30.0 - c);
    for (file, by, saved) in [
        ("sheet-offset-face-on-a-taller-walls-end-1mm-0.69.0.sc", 1.0, 9091.039428514008),
        ("sheet-offset-face-on-a-taller-walls-end-2mm-0.69.0.sc", 2.0, 9129.039428514016),
    ] {
        opens(file, (saved, 20), (walls + by * (30.0 - c), 22));
    }
}

/// #34134: the same end moved out by 1 in 0.70.0, whose Offset Face keeps a name for all the parts a
/// face is split into: here the end's two, 38 high together, which move as the one face did.
#[test]
fn an_offset_face_0_70_0_put_on_a_taller_walls_end_moves_all_of_it() {
    let c = 0.5_f64.sqrt();
    let walls = 98.0 * 58.0 + (98.0 + 58.0) * BEND + (59.0 - c) * 38.0 + 8.0 * (99.0 - c) + (1.0 + c) * (30.0 - c);
    opens("sheet-offset-face-on-a-whole-taller-walls-end-0.70.0.sc", (9091.039428514006, 20), (walls + 38.0, 22));
}

/// #34134: a wall 40 high beside one 10 high has its end in two faces, 8 + c high beside the shorter
/// wall and 30 - c above it, each 1 thick. An Offset Face moves the ones picked, also where only the
/// lower one is, which goes by the whole end's name: made, edited, picked again, saved and opened, and
/// with the shorter wall changed to 5, which leaves the lower part's saved point beside the upper one.
#[test]
fn an_offset_face_moves_the_part_of_a_taller_walls_end_it_was_picked_on() {
    let c = 0.5_f64.sqrt();
    let walls = 98.0 * 58.0 + (98.0 + 58.0) * BEND + (59.0 - c) * 38.0 + 8.0 * (99.0 - c) + (1.0 + c) * (30.0 - c);
    let (low, high) = (json!([99.5, 1.0 + c, 6]), json!([99.5, 0, 25]));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    for (what, faces, high_by) in [
        ("the lower", json!([low]), 8.0 + c),
        ("the upper", json!([high]), 30.0 - c),
        ("both", json!([low, high]), 38.0),
        ("both, the upper first", json!([high, low]), 38.0),
    ] {
        let mut s = Session::default();
        let rule = json!({"name": "T1", "thickness": "1 mm", "bend_radius": "1 mm", "k_factor": "0.5", "gap": "1 mm", "active": true});
        run(&mut s, "sheet.manage_rules", rule);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "P"}));
        run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 1]], "height": 10, "name": "Short"}));
        run(&mut s, "sheet.flange", json!({"edges": [[100, 30, 1]], "height": 40}));
        run(&mut s, "solid.offset_face", json!({"faces": faces, "distance": 1, "name": "Out"}));
        let check = |s: &mut Session, when: &str, by: f64| {
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{what}, {when}: {:?}", s.model.results);
            let (got, want) = (volume(s), walls + by * high_by);
            assert!(rel(got, want) < 1e-9, "{what}, {when}: {got} against {want}");
        };
        check(&mut s, "made", 1.0);
        run(&mut s, "timeline.edit", json!({"feature": "Out", "set": {"distance": "0.5"}}));
        check(&mut s, "at half the distance", 0.5);
        run(&mut s, "timeline.edit", json!({"feature": "Out", "set": {"faces": faces}}));
        check(&mut s, "picked again", 0.5);
        let mut opened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        check(&mut opened, "opened", 0.5);
        // The shorter wall h high: its flat is h - 2 high and the step starts at h + c.
        let walls_at = |h: f64| walls + (h - 10.0) * (99.0 - c) - (h - 10.0) * (1.0 + c);
        for (h, high_by) in [(5.0, [3.0 + c, 35.0 - c]), (20.0, [18.0 + c, 20.0 - c])] {
            run(&mut opened, "timeline.edit", json!({"feature": "Short", "set": {"height": h.to_string()}}));
            assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{what}, {h}: {:?}", opened.model.results);
            let moved = match what {
                "the lower" => high_by[0],
                "the upper" => high_by[1],
                _ => 38.0,
            };
            let (got, want) = (volume(&mut opened), walls_at(h) + 0.5 * moved);
            assert!(rel(got, want) < 1e-9, "{what}, shorter wall {h}: {got} against {want}");
        }
    }
}
