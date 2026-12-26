use super::*;
use solidcraft_derive::json;

/// The radius of the constant round the rounds here are as wide as.
const R: f64 = 2.5;

/// What each fillet type is asked for to be as wide as the constant round of [`R`] at a square
/// corner: a chord `R sqrt(2)` wide, or a curvature-continuous (G2) round of the same radius.
fn sizes() -> [(&'static str, f64); 2] {
    [("chord", R * 2f64.sqrt()), ("curvature", R)]
}

/// The body `name` at `x`: a block 20 x 30 x 12 with a wall 9 tall along its back, whose foot (y
/// -10, z 12) the tests round.
fn block(s: &mut Session, x: f64, name: &str) {
    run(s, "solid.box", json!({"corner": [x, -30, 0], "length": 20, "width": 30, "height": 12, "operation": "new", "body_name": name}));
    run(s, "solid.box", json!({"corner": [x, -10, 12], "length": 20, "width": 10, "height": 9, "operation": "join"}));
}

/// A pin of radius 0.5, `height` over the block's top, `off` from the wall.
fn pin(s: &mut Session, off: f64, height: f64) {
    run(
        s,
        "solid.cylinder",
        json!({"radius": 0.5, "height": height + 2.0, "base": [10.0, -10.0 - off, 10.0], "axis": [0, 0, 1], "operation": "join"}),
    );
}

/// A hole of radius 0.5, 4 deep in the block's top, `off` from the wall.
fn hole(s: &mut Session, off: f64) {
    run(s, "solid.cylinder", json!({"radius": 0.5, "height": 5, "base": [10.0, -10.0 - off, 8.0], "axis": [0, 0, 1], "operation": "cut"}));
}

/// What a round 20 long adds: the spandrel between the circle and the corner, whichever type.
fn fill() -> f64 {
    (1.0 - PI / 4.0) * R * R * 20.0
}

/// How much of a circular round's fill stands over the hole of radius 0.5 whose middle is `off`
/// from the wall: the round's height `R - sqrt(R^2 - (R - t)^2)` at `t` from the wall (none past
/// `R`), over the hole's circle, summed over its half angle.
fn over_hole(off: f64) -> f64 {
    over_pin(off, f64::MAX)
}

/// The same up to `cap` over the block's top: the piece of the round's fill that a pin of radius
/// 0.5 and that height takes up.
fn over_pin(off: f64, cap: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - 0.5 * a.det_cos();
            let height = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * 0.25 * a.det_sin() * a.det_sin() * height.min(cap) * step
        })
        .sum()
}

/// #36692: a chord or G2 round over a blind hole keeps the hole, running up through the round,
/// as the constant round of the same width does. Both filled it with no message, up to 0.69.1.
/// The chord's round is the circle's, so its volume is a formula. The G2 round's is checked
/// against the same round over a hole right through the block, which it always kept: the round
/// loses the same piece to either hole.
#[test]
fn chord_and_g2_rounds_keep_a_blind_hole_they_roll_over() {
    for off in [0.8, 1.0, 2.0] {
        for (kind, size) in sizes() {
            let added = |through: bool| {
                let mut s = Session::default();
                block(&mut s, 0.0, "B");
                if through {
                    run(
                        &mut s,
                        "solid.cylinder",
                        json!({"radius": 0.5, "height": 14, "base": [10.0, -10.0 - off, -1.0], "axis": [0, 0, 1], "operation": "cut"}),
                    );
                } else {
                    hole(&mut s, off);
                }
                let before = volume(&mut s);
                run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
                volume(&mut s) - before
            };
            let blind = added(false);
            assert!((blind - added(true)).abs() < 1e-5, "{kind}, {off} from the wall: {blind} against {}", added(true));
            if kind == "chord" {
                let want = fill() - over_hole(off);
                assert!((blind - want).abs() < 1e-5, "{off} from the wall: {blind} against {want}");
            }
        }
    }
}

/// A cylinder up the z axis: where its base is, its radius, its height, and its operation.
type Cylinder = ([f64; 3], f64, f64, &'static str);

/// The parts of #38338: the round's radius, and the counterbores and pins in the floor beside the
/// wall. Each has a pin whose circle touches its counterbore's from inside. The first: the middles
/// are 0.656845 apart, and the radii differ by `1.715 - 1.058155 = 0.656845`.
const TOUCHING_PINS: [(f64, &[Cylinder]); 3] = [
    (4.0, &[([23.045, -14.199, 8.632], 1.715, 30.0, "cut"), ([23.360_943, -13.623_131, 7.632], 1.058_155, 3.787, "join")]),
    (
        3.0,
        &[
            ([22.991, -12.981, 5.463], 1.018, 30.0, "cut"),
            ([22.886_856, -12.694_989, 4.463], 0.713_618, 6.357, "join"),
            ([8.533, -12.753, 7.5], 1.454, 30.0, "cut"),
            ([8.523_315, -12.432_426, 6.5], 0.351_868, 3.607, "join"),
        ],
    ),
    (
        2.5,
        &[
            ([9.414, -13.304, 8.09], 0.821, 30.0, "cut"),
            ([9.802_362, -13.701_627, 7.09], 0.265_183, 3.833, "join"),
            ([15.999, -12.663, 7.192], 1.504, 30.0, "cut"),
            ([15.999, -12.663, 4.849], 1.353_6, 30.0, "cut"),
            ([15.999, -12.663, 0.5], 0.846_752, 11.998, "join"),
        ],
    ),
];

/// #38338: a G2 round over a counterbore whose pin touches its wall from inside. The round is
/// built with the floor carried on over the counterbore, and what it adds over the counterbore is
/// cut off again, along walls that lie on the counterbore's own. 0.70.0 built these parts. Each is
/// the part whose round is made first and the counterbore and pin after it, which asks nothing of
/// the round: the pins stand out of it, so the order changes nothing. In the first part the hole alone
/// leaves 16924.516188, and the pin adds `pi 1.058155^2 (11.419 - 8.632) = 9.803597` to that.
#[test]
fn a_g2_round_over_a_counterbore_whose_pin_touches_its_wall_builds() {
    for (part, (radius, cylinders)) in (1..).zip(TOUCHING_PINS) {
        let built = |round_first: bool| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            let round = |s: &mut Session| run(s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": radius, "type": "curvature"}));
            if round_first {
                round(&mut s);
            }
            for (base, r, height, operation) in cylinders {
                run(&mut s, "solid.cylinder", json!({"base": base, "radius": r, "height": height, "axis": "Z", "operation": operation}));
            }
            if !round_first {
                round(&mut s);
            }
            let m = run(&mut s, "inspect.measure", json!({}));
            assert_eq!(m["body_count"], 1, "part {part}: {m}");
            volume(&mut s)
        };
        let (got, want) = (built(false), built(true));
        assert!((got - want).abs() < 1e-4, "part {part}: {got}, and {want} with the round made first");
        if part == 1 {
            let by_hand = 16_924.516_188 + PI * 1.058_155 * 1.058_155 * 2.787;
            assert!((got - by_hand).abs() < 1e-4, "{got} against {by_hand}");
        }
    }
}

/// #36692: a chord or G2 round beside a pin taller than the round keeps the pin, standing out of the
/// round, as the constant round of the same width does. Both removed it with no message, up to 0.69.1.
/// The pin takes the piece of the round over its circle, as a hole there does ([`over_hole`]), so
/// what the chord round and the constant one add is a formula. The G2 round has none: it adds what
/// it adds beside a hole right through the block in the pin's place, which is less than it adds
/// with neither, by no more than the pin's circle under the straight line between the round's two
/// rims (the round is hollow, so it lies below that line).
///
/// Test change: main refused both rounds and the constant one, naming the pin. scx builds them and
/// the pin stays whole (decision 125, scx PF7468).
#[test]
fn chord_and_g2_rounds_beside_a_pin_keep_it() {
    let added = |s: &mut Session, params: &Value| {
        let before = volume(s);
        run(s, "solid.fillet", params.clone());
        volume(s) - before
    };
    let circle = PI * 0.25;
    for off in [0.8, 1.0] {
        let [chord, g2] = sizes();
        for (kind, size) in [("circular", R), chord, g2] {
            let mut params = json!({"edges": [[5, -10, 12]], "radius": size});
            if kind != "circular" {
                params["type"] = json!(kind);
            }
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, 6.0);
            assert!((volume(&mut s) - (9000.0 + 6.0 * circle)).abs() < 1e-9, "the pin before the round");
            let got = added(&mut s, &params);
            let what = format!("{kind}, {off} from the wall: {got}");
            if kind == "curvature" {
                let mut drilled = Session::default();
                block(&mut drilled, 0.0, "B");
                let through = json!({"radius": 0.5, "height": 14, "base": [10.0, -10.0 - off, -1.0], "axis": [0, 0, 1], "operation": "cut"});
                run(&mut drilled, "solid.cylinder", through);
                let beside_a_hole = added(&mut drilled, &params);
                assert!((got - beside_a_hole).abs() < 1e-5, "{what} against {beside_a_hole} beside a hole");
                let mut plain = Session::default();
                block(&mut plain, 0.0, "B");
                let taken = added(&mut plain, &params) - got;
                assert!(taken > 0.0 && taken < circle * (R - off), "{what}, the pin takes {taken}");
            } else {
                let want = fill() - over_hole(off);
                assert!((got - want).abs() < 1e-5, "{what} against {want}");
            }
            // One solid with the pin whole at the top: its end 6 over the block, its wall round it.
            let faces = run(&mut s, "model.faces", json!({"body": "B"}))["faces"].as_array().unwrap().clone();
            let area = |f: &&Value| f["area"].as_f64().unwrap();
            let ends = faces.iter().filter(|f| f["surface_type"] == "plane" && (area(f) - circle).abs() < 1e-9).count();
            assert_eq!(ends, 1, "{what}: the pin's end");
            // Its wall runs from the round to its end: at most 6 high, and past the round's 2.5.
            let walls: Vec<f64> = faces.iter().filter(|f| f["surface_type"] == "cylinder").map(|f| area(&f)).collect();
            assert!(walls.iter().any(|a| *a < PI * 6.0 && *a > PI * (6.0 - R)), "{what}: the pin's wall, {walls:?}");
            assert_eq!(s.model.state().bodies.len(), 1, "{what}");
        }
    }
}

/// #36692: pins and holes the round doesn't reach, or touches at its very end (0.5 and more past
/// the round's 2.5), and a pin
/// lower than the round all over it (0.25 high, 0.8 from the wall, where the round is at least
/// 0.307), which is inside it, build as before.
#[test]
fn chord_and_g2_rounds_beside_pins_and_holes_build_as_before() {
    for (kind, size) in sizes() {
        for off in [3.0, 3.2, 5.0] {
            for is_pin in [true, false] {
                let mut s = Session::default();
                block(&mut s, 0.0, "B");
                if is_pin {
                    pin(&mut s, off, 6.0);
                } else {
                    hole(&mut s, off);
                }
                let before = volume(&mut s);
                run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
                let added = volume(&mut s) - before;
                assert!((added - fill()).abs() < 1e-5, "{kind}, {off} from the wall, pin {is_pin}: {added}");
            }
        }
        let mut s = Session::default();
        block(&mut s, 0.0, "B");
        pin(&mut s, 0.8, 0.25);
        let before = volume(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
        let added = volume(&mut s) - before;
        assert!((added - (fill() - PI * 0.25 * 0.25)).abs() < 1e-5, "{kind}, the low pin: {added}");
    }
}

/// The volume of the body called `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
    body["volume_mm3"].as_f64().unwrap()
}

/// The error of the feature `name`, if it failed.
fn error_of(s: &Session, name: &str) -> Option<String> {
    let id = s.doc.find_feature(name)?.id;
    s.model.results.iter().find(|r| r.id == id).and_then(|r| r.error.clone())
}

/// `chord-and-g2-rounds-lost-pin-and-hole-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --save`): "Pinned", whose chord round removed its pin, and "Drilled",
/// whose G2 round filled its hole, both saved with no error as the block with its round alone,
/// `9000 + (1 - pi/4) 2.5^2 20`. Opened, both are shown as saved. The rebuild says both came out
/// differently and keeps the saved ones. Undo shows the rebuild: the chord round with the pin
/// standing out of it, and the G2 round with the hole through it.
///
/// Test change: main's rebuild refuses the chord round and leaves the pin on the bare block; scx
/// builds the round and keeps the pin (decision 125, scx PF7468).
#[test]
fn rounds_0_69_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
    let lost = 9000.0 + fill();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chord-and-g2-rounds-lost-pin-and-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    for name in ["Pinned", "Drilled"] {
        assert!((volume_of(&mut s, name) - lost).abs() < 1e-5, "{name} as saved: {}", volume_of(&mut s, name));
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pinned") && said.contains("Drilled") && said.contains("came out differently"), "{said}");
    for name in ["Pinned", "Drilled"] {
        assert!((volume_of(&mut s, name) - lost).abs() < 1e-5, "{name} kept: {}", volume_of(&mut s, name));
    }
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error_of(&s, "Chord round"), None);
    assert_eq!(error_of(&s, "G2 round"), None);
    // the pin, 1 from the wall, stands 6 over the block and takes its piece of the round, which is
    // the circle's; the hole takes 4 of its circle below the block's top and
    // its piece of the round, which is not the circle's here but within 0.05 of it
    let circle = PI * 0.25;
    let pinned = volume_of(&mut s, "Pinned");
    assert!((pinned - (lost + 6.0 * circle - over_hole(1.0))).abs() < 1e-5, "{pinned}");
    let drilled = volume_of(&mut s, "Drilled");
    assert!((drilled - (lost - 4.0 * circle - over_hole(1.0))).abs() < 0.05, "{drilled}");
}

/// #36825: a pin 0.5 high whose middle is 1 from the wall. The round of [`R`] is 0.5 high at the
/// pin's middle and `R - sqrt(R^2 - 1)` = 0.209 at its far side, so a piece of the pin stands out
/// of it. Every type of round removed that piece with no message, up to 0.69.0. The round keeps the
/// pin: it adds its fill less what the pin takes up of it, and the part is one piece.
///
/// Main builds the constant and the chord round so too since #38335.
///
/// Test change: main refuses the curvature rounds and the pin 1.6 from the wall; scx builds them round the
/// pin (decision 125, scx PF7468), so the volume is the test. A curvature round's fill is not the circle's: within 0.05 of
/// it, as in [`rounds_0_69_0_lost_a_pin_and_a_hole_to_say_so_when_opened`].
#[test]
fn rounds_keep_the_piece_of_a_short_pin_that_stands_out() {
    for (kind, size) in [("constant", R)].into_iter().chain(sizes()) {
        for (off, height) in [(1.0, 0.5), (1.0, 0.35), (1.3, 0.3), (1.6, 0.3)] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, height);
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
            let (added, want) = (volume(&mut s) - before, fill() - over_pin(off, height));
            let slack = if kind == "curvature" { 0.05 } else { volume_slack(&mut s) };
            assert!((added - want).abs() <= slack, "{kind}, {off} from the wall, {height} high: {added} against {want}");
            assert_eq!(solid_pieces(&s), 1, "{kind}, {off} from the wall, {height} high");
        }
    }
}

/// #38335: the same on a part 400 long, whose curvature-continuous rounds came back up to 4200 mm³
/// too small, with no message: the space between the pin's top and the round was left open. The
/// round is refused, or the part is the one made with the round first and the pin joined after.
#[test]
fn a_wide_round_that_gets_a_pins_piece_back_loses_nothing_of_itself() {
    let part = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [0, -300, 0], "length": 400, "width": 300, "height": 120, "operation": "new", "body_name": "P"}));
        run(s, "solid.box", json!({"corner": [0, -100, 120], "length": 400, "width": 100, "height": 140, "operation": "join", "targets": ["P"]}));
    };
    // the pin's radius, how far its middle is from the wall, its height over the step, the round
    for (radius, off, height, size) in [(14.8153, 39.5536, 0.50655, 57.9), (12.3618, 21.9595, 9.59292, 56.5), (15.3808, 19.0833, 12.78538, 58.2)] {
        let pin = json!({"base": [200, -100.0 - off, 100], "radius": radius, "height": 20.0 + height, "axis": [0, 0, 1], "operation": "join", "targets": ["P"]});
        let round = json!({"edges": [[70, -100, 120]], "radius": size, "type": "curvature"});
        let mut first = Session::default();
        part(&mut first);
        run(&mut first, "solid.fillet", round.clone());
        run(&mut first, "solid.cylinder", pin.clone());
        let want = volume(&mut first);
        let mut s = Session::default();
        part(&mut s);
        run(&mut s, "solid.cylinder", pin);
        let before = volume(&mut s);
        match s.execute("solid.fillet", &round) {
            Ok(_) => assert!((volume(&mut s) - want).abs() < 1e-7 * want, "a pin of {radius}: {} against {want}", volume(&mut s)),
            Err(e) => {
                assert!(e.to_string().contains("boss inside its band"), "a pin of {radius}: {e}");
                assert!((volume(&mut s) - before).abs() < 1e-9 * before, "the part is as it was");
            }
        }
    }
}

/// #36825: a pin 0.3 high and 1.6 from the wall, where the round is only 0.168 high at its middle:
/// its top stands clear of the round there, and the round goes round it all the same.
///
/// Test change: main refuses this round, naming the pin; scx builds it with the pin whole (decision 125,
/// scx PF7468), so the volume is the test.
#[test]
fn a_round_that_would_remove_the_middle_of_a_short_pin_is_refused() {
    let mut s = Session::default();
    block(&mut s, 0.0, "B");
    pin(&mut s, 1.6, 0.3);
    let before = volume(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": R}));
    let (added, want) = (volume(&mut s) - before, fill() - over_pin(1.6, 0.3));
    assert!((added - want).abs() <= volume_slack(&mut s), "{added} against {want}");
    assert_eq!(solid_pieces(&s), 1);
}

/// #36825: a pin the round covers all over builds as before with every type, however little the
/// round clears its far side by: 0.18 high under 0.209 there, and 0.39 under 0.429. The round adds
/// its fill less the pin.
#[test]
fn rounds_over_a_pin_they_cover_all_over_build_as_before() {
    for (kind, size) in [("constant", R)].into_iter().chain(sizes()) {
        for (off, height) in [(1.0, 0.18), (0.6, 0.39)] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, height);
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
            let added = volume(&mut s) - before;
            let want = fill() - PI * 0.25 * height;
            assert!((added - want).abs() < 1e-5, "{kind}, {off} from the wall, {height} high: {added} against {want}");
        }
    }
}

/// `fillet-short-pin-piece-lost-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the pin of the test above and a constant round, which removed its piece with no
/// error, `9000 + (1 - pi/4) 2.5^2 20`. Opened, it is shown as saved. The rebuild says it came out
/// differently and keeps the saved one. Undo shows the rebuild: the round, and the pin in it.
///
/// Main's rebuild has the pin in the round too since #38335.
#[test]
fn a_round_0_69_0_lost_a_piece_of_a_pin_to_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-short-pin-piece-lost-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!((volume(&mut s) - (9000.0 + fill())).abs() < 1e-5, "as saved: {}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pinned") && said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - (9000.0 + fill())).abs() < 1e-5, "kept: {}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    let refused: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(refused.is_empty(), "{refused:?}");
    let (got, want) = (volume(&mut s), 9000.0 + 0.5 * PI * 0.25 + fill() - over_pin(1.0, 0.5));
    assert!((got - want).abs() <= volume_slack(&mut s), "the pin there: {got} against {want}");
    assert_eq!(solid_pieces(&s), 1);
}

/// `fillet-pin-touches-counterbore-refused-0.69.0.sc`, saved by SolidCraft 0.69.0
/// (`solidcraft-cli run --allow-errors --save`): the first part of [`TOUCHING_PINS`], its G2 round
/// made at 0.5, short of the counterbore, and changed to 4 (`r`), which 0.69.0 refused. The part
/// was saved with no round: the block and its wall `12000 + 4800`, less the counterbore
/// `pi 1.715^2 1.368`, and the pin above its floor `pi 1.058155^2 2.787`. Opened, it is shown as
/// saved, with the refusal. The rebuild says it came out differently and keeps the saved one. Undo
/// shows the rebuild, with the round.
#[test]
fn a_g2_round_over_a_touching_pin_refused_by_0_69_0_builds_when_opened() {
    let pin = PI * 1.058_155 * 1.058_155 * 2.787;
    let sharp = 16_800.0 - PI * 1.715 * 1.715 * 1.368 + pin;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/fillet-pin-touches-counterbore-refused-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(error_of(&s, "Fillet1").is_some_and(|e| e.contains("carried on")), "0.69.0 refused it: {:?}", error_of(&s, "Fillet1"));
    assert!((volume(&mut s) - sharp).abs() < 1e-5, "as saved: {} against {sharp}", volume(&mut s));
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - sharp).abs() < 1e-5, "kept: {} against {sharp}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(error_of(&s, "Fillet1"), None);
    // as in the test of the three parts: the part with its hole and round alone, and the pin
    let round = 16_924.516_188 + pin;
    assert!((volume(&mut s) - round).abs() < 1e-4, "the rebuild: {} against {round}", volume(&mut s));
}
