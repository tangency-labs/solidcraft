use super::*;
use solidcraft_derive::json;

/// The volume of the design's only body.
fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// Opens `file`, which SolidCraft 0.73.0 or 0.75.0 saved with the volume `saved`: it is shown so, and the
/// recheck says that `body` came out differently. Undo shows the rebuild, which has to have no
/// failed step and the volume `right`.
#[track_caller]
fn opens_as_saved_and_rebuilds(file: &str, body: &str, saved: f64, right: f64) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    let got = volume(&mut s);
    assert!((got - saved).abs() < 1e-3, "{file} as saved: {got}, want {saved}; said: {said}");
    assert!(said.contains(&format!("{body} came out differently")), "{file}: {said}");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", s.model.results);
    let got = volume(&mut s);
    assert!((got - right).abs() < 1e-3, "{file} rebuilt: {got}, want {right}");
}

/// #40560: a 40 mm block joined with a bar of radius 10 and length 60 that crosses its edge, the
/// bar's axis 6√2 off the edge, shelled by 2 mm and saved by SolidCraft 0.73.0, which left the bar
/// solid.
///
/// The block is 40³, the bar π·10²·60. They share a wedge that opens at 90 degrees from the edge:
/// `∫ 4 (v - a) √(100 - v²) dv` from `a = 6√2` to 10, 13.249221. The two hollows are the block less
/// its walls, 36³, and the bar less its walls, π·8²·56, and do not meet: the edge of the first is
/// 8√2 off the bar's axis. So 24920.838630 is left, and 11259.467 more with the bar's hollow
/// missing.
#[test]
fn a_shell_0_73_0_left_the_bar_solid_in_says_so_when_opened_and_rebuilds_hollow() {
    opens_as_saved_and_rebuilds("shell-bar-across-edge-0.73.0.sc", "P", 36_180.306_700, 24_920.838_630);
}

/// The same with an Offset Face after the Shell, which moves the wall of the block's hollow at
/// x = 38 in by 0.6 mm. In the rebuilt Shell, which has more faces, it has to find that wall again:
/// 36² · 0.6 = 777.6 more than above.
#[test]
fn an_offset_face_after_that_shell_finds_its_wall_in_the_rebuilt_one() {
    opens_as_saved_and_rebuilds("shell-bar-across-edge-then-offset-face-0.73.0.sc", "P", 36_957.906_700, 25_698.438_630);
}

/// #42125: a 60 × 40 × 20 mm block with a pocket 20 × 10 × 12 mm in its top, joined with a boss of
/// radius 2.5 from z = 19 to 23 that stands over the pocket's edge y = 25, its axis at y = 23,
/// shelled by 1.5 mm open at y = 0 and saved by SolidCraft 0.73.0, which left the boss solid.
///
/// The boss's own hollow is a cylinder of radius 1 from z = 20.5 to 21.5, π = 3.141593 mm³ (the rest
/// by hand in `check_boss_over_a_pocket`, solidcore-ops).
#[test]
fn a_shell_0_73_0_left_a_boss_over_a_pocket_solid_in_says_so_and_rebuilds_hollow() {
    opens_as_saved_and_rebuilds("shell-boss-over-pocket-edge-0.73.0.sc", "B", 11_959.017_934, 11_955.876_342);
}

/// The same with an Offset Face after the Shell, which moves the wall of the hollow at x = 1.5 in by
/// 0.6 mm. In the rebuilt Shell, which has more faces, it has to find that wall again: 38.5 · 17 · 0.6 =
/// 392.7 more than above.
#[test]
fn an_offset_face_after_the_shell_of_a_boss_over_a_pocket_finds_its_wall_again() {
    opens_as_saved_and_rebuilds("shell-boss-over-pocket-edge-then-offset-face-0.73.0.sc", "B", 12_351.717_934, 12_348.576_342);
}

/// #43175: the block of #42125 with the boss flush on its top, from z = 20 to 24, saved by SolidCraft
/// 0.75.0, which left the boss solid. 0.76.0 refused the Shell, and the body came back unshelled.
///
/// By hand: the block less its pocket is 45600 and the boss π·2.5²·4 = 78.539816. The block's hollow
/// is 57 · 38.5 · 17 - 23 · 13 · 12 = 33718.5, which leaves 11960.039816, and the boss's own is
/// π·1²·1.
#[test]
fn a_shell_0_75_0_left_a_flush_boss_solid_in_says_so_and_rebuilds_hollow() {
    opens_as_saved_and_rebuilds("shell-flush-boss-over-pocket-edge-0.75.0.sc", "B", 11_960.039_816, 11_956.898_224);
}

/// The same with an Offset Face after the Shell, which moves the wall of the hollow at x = 1.5 in by
/// 0.6 mm: 38.5 · 17 · 0.6 = 392.7 more than above.
#[test]
fn an_offset_face_after_the_shell_of_a_flush_boss_finds_its_wall_again() {
    opens_as_saved_and_rebuilds("shell-flush-boss-over-pocket-edge-then-offset-face-0.75.0.sc", "B", 12_352.739_816, 12_349.598_224);
}

/// #43175: the part of the issue, the same with the boss over the pocket's corner, and others beside
/// it. Each is hollow, with the volume by hand as above.
#[test]
fn a_flush_boss_over_a_pocket_is_shelled_hollow() {
    let pi = std::f64::consts::PI;
    for (x, y, r, h, t) in [
        (30.0, 23.0, 2.5, 4.0, 1.5),
        (39.0, 24.0, 2.5, 4.0, 1.5),
        (30.0, 24.0, 2.5, 8.0, 1.5),
        (30.0, 25.0, 2.0, 6.0, 1.2),
        (22.0, 20.0, 3.2, 8.0, 1.3),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.box", json!({"corner": [20, 15, 8], "length": 20, "width": 10, "height": 22, "operation": "cut", "targets": ["B"]}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [x, y, 20], "axis": [0, 0, 1], "radius": r, "height": h, "operation": "join", "targets": ["B"]}),
        );
        run(&mut s, "solid.shell", json!({"body": "B", "faces": [[3, 0, 10]], "thickness": t}));
        let hollow = (60.0 - 2.0 * t) * (40.0 - t) * (20.0 - 2.0 * t) - (20.0 + 2.0 * t) * (10.0 + 2.0 * t) * 12.0;
        let right = 45_600.0 + pi * r * r * h - hollow - pi * (r - t) * (r - t) * (h - 2.0 * t);
        let got = volume(&mut s);
        assert!((got - right).abs() < 1e-5, "boss at {x}, {y}, radius {r}, height {h}, wall {t}: {got}, want {right}");
    }
}

/// #42125: the boss over either long edge of the pocket is hollowed. Over the one on the side of
/// -Y the shell was refused: the boss's rim there is one arc, and no point was found in the patch
/// it bounds.
///
/// A 60 × 40 × 20 mm block with a pocket 20 × 16 × 12 mm in its top, and a boss of radius 1.9 from
/// z = 19 to 25 whose axis is 0.42 inside the pocket, shelled by 1.2 mm. By hand: the block less its
/// pocket is 44160; the boss adds π·1.9²·6 less the 1 mm high segment it shares with the block,
/// 1.9² · acos(0.42 / 1.9) - 0.42 · √(1.9² - 0.42²) = 4.087670. The hollows are the block's,
/// 57.6 · 38.8 · 17.6 - 22.4 · 18.4 · 12, and the boss's, π·0.7²·3.6.
#[test]
fn a_boss_over_either_edge_of_a_pocket_is_shelled_hollow() {
    let hollow = 57.6 * 38.8 * 17.6 - 22.4 * 18.4 * 12.0;
    let boss = std::f64::consts::PI * (1.9 * 1.9 * 6.0 - 0.7 * 0.7 * 3.6) - 4.087_670;
    let right = 44_160.0 + boss - hollow;
    for (y, open) in [(12.42, 40), (27.58, 0)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "B"}));
        run(&mut s, "solid.box", json!({"corner": [20, 12, 8], "length": 20, "width": 16, "height": 22, "operation": "cut", "targets": ["B"]}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [30, y, 19], "axis": [0, 0, 1], "radius": 1.9, "height": 6, "operation": "join", "targets": ["B"]}),
        );
        run(&mut s, "solid.shell", json!({"body": "B", "faces": [[30, open, 10]], "thickness": 1.2}));
        let got = volume(&mut s);
        assert!((got - right).abs() < 1e-5, "boss at y = {y}: {got}, want {right}");
    }
}

/// Beside a boss over the pocket's edge, one that only touches the pocket's wall along a line. The
/// join keeps the touching one as a body of its own, so the shell of `B` hollows the first boss and
/// leaves the other body as it was.
///
/// `B` by hand: the block less its pocket is 45600; the boss of radius 2.5 from z = 19 to 27, its
/// axis 2 inside the pocket, adds π·2.5²·8 less the 1 mm high segment it shares with the block,
/// 2.5² · acos(0.8) - 2 · 1.5. The hollows are 57 · 38.5 · 17 - 23 · 13 · 12 and the boss's, π·1²·5.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form
fn a_boss_that_only_touches_the_wall_is_a_body_of_its_own_beside_a_shelled_one() {
    let pi = std::f64::consts::PI;
    let segment = 6.25 * 0.8_f64.acos() - 3.0;
    let right = 45_600.0 + pi * 50.0 - segment - (57.0 * 38.5 * 17.0 - 23.0 * 13.0 * 12.0) - pi * 5.0;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 40, "height": 20, "operation": "new", "body_name": "B"}));
    run(&mut s, "solid.box", json!({"corner": [20, 15, 8], "length": 20, "width": 10, "height": 22, "operation": "cut", "targets": ["B"]}));
    for at in [[24.0, 23.0, 19.0], [36.0, 22.5, 19.0]] {
        run(&mut s, "solid.cylinder", json!({"base": at, "axis": [0, 0, 1], "radius": 2.5, "height": 8, "operation": "join", "targets": ["B"]}));
    }
    run(&mut s, "solid.shell", json!({"body": "B", "faces": [[30, 0, 10]], "thickness": 1.5}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let bodies = measured["bodies"].as_array().unwrap();
    assert_eq!(bodies.len(), 2, "{measured}");
    for (body, name, want) in [(&bodies[0], "B", right), (&bodies[1], "B (1)", pi * 50.0)] {
        assert_eq!(body["name"], name);
        let got = body["volume_mm3"].as_f64().unwrap();
        assert!((got - want).abs() < 1e-5, "{name}: {got}, want {want}");
    }
}
