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

/// [`over_circle`] for the hole of radius 0.5.
fn over_hole(off: f64) -> f64 {
    over_circle(off, 0.5)
}

/// How much of a circular round's fill stands over the hole of radius `r` whose middle is `off`
/// from the wall: the round's height `R - sqrt(R^2 - (R - t)^2)` at `t` from the wall (none past
/// `R`), over the hole's circle, summed over its half angle.
fn over_circle(off: f64, r: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - r * a.det_cos();
            let height = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * r * r * a.det_sin() * a.det_sin() * height * step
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

/// #36692: a chord or G2 round over a pin taller than the round is refused, naming the pin, as
/// the constant round is, and the part stays as it was. Both removed it with no message.
#[test]
fn chord_and_g2_rounds_that_would_remove_a_pin_are_refused() {
    for off in [0.8, 1.0] {
        for (kind, size) in sizes() {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, 6.0);
            let before = volume(&mut s);
            let e = s.execute("solid.fillet", &json!({"edges": [[5, -10, 12]], "radius": size, "type": kind})).unwrap_err().to_string();
            assert!(e.contains("boss inside its band"), "{kind}, {off} from the wall: {e}");
            assert!((volume(&mut s) - before).abs() < 1e-9, "{kind}, {off} from the wall");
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
/// differently and keeps the saved ones. Undo shows the rebuild: the chord round refused, the pin
/// there, and the G2 round with the hole through it.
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
    let refused = error_of(&s, "Chord round");
    assert!(refused.as_deref().is_some_and(|e| e.contains("boss inside its band")), "{refused:?}");
    assert_eq!(error_of(&s, "G2 round"), None);
    // the pin stands 6 over the block; the hole takes 4 of its circle below the block's top and
    // its piece of the round, which is not the circle's here but within 0.05 of it
    let circle = PI * 0.25;
    let pinned = volume_of(&mut s, "Pinned");
    assert!((pinned - (9000.0 + 6.0 * circle)).abs() < 1e-5, "{pinned}");
    let drilled = volume_of(&mut s, "Drilled");
    assert!((drilled - (lost - 4.0 * circle - over_hole(1.0))).abs() < 0.05, "{drilled}");
}

/// #36825: a pin 0.5 high whose middle is 1 from the wall. The round of [`R`] is 0.5 high at the
/// pin's middle and `R - sqrt(R^2 - 1)` = 0.209 at its far side, so a piece of the pin stands out
/// of it. Every type of round removed that piece with no message: refused, naming the pin, and
/// the part stays as it was.
#[test]
fn rounds_that_would_remove_a_piece_of_a_short_pin_are_refused() {
    for (kind, size) in [("constant", R)].into_iter().chain(sizes()) {
        for (off, height) in [(1.0, 0.5), (1.0, 0.35), (1.3, 0.3), (1.6, 0.3)] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, height);
            let before = volume(&mut s);
            let e = s.execute("solid.fillet", &json!({"edges": [[5, -10, 12]], "radius": size, "type": kind})).unwrap_err().to_string();
            assert!(e.contains("boss inside its band"), "{kind}, {off} from the wall, {height} high: {e}");
            assert!((volume(&mut s) - before).abs() < 1e-9, "{kind}, {off} from the wall, {height} high");
        }
    }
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
/// differently and keeps the saved one. Undo shows the rebuild: the round refused, the pin there.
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
    assert!(matches!(&refused[..], [e] if e.contains("boss inside its band")), "{refused:?}");
    assert!((volume(&mut s) - (9000.0 + 0.5 * PI * 0.25)).abs() < 1e-5, "the pin there: {}", volume(&mut s));
}

/// #38036: a pin of radius 0.4 in a counterbore of radius 1, 2 deep, both with their middle 1.2 from
/// the wall. The round of [`R`] is 0.364 high at the pin's middle and 0.168 at its far side, so the
/// pin's top, 0.3 over the floor, stands partly out of it. The round ends at the counterbore's
/// wall and never touches the pin, but the check for lost pieces refused it. The chord's round is
/// the circle's, so its volume is a formula; the G2 round's is that of the part with the counterbore
/// and the pin made after the round.
#[test]
fn rounds_over_a_counterbore_leave_the_pin_in_it_whole() {
    let off = 1.2;
    let bore = |s: &mut Session| {
        run(s, "solid.cylinder", json!({"radius": 1.0, "height": 9, "base": [10.0, -10.0 - off, 10.0], "axis": [0, 0, 1], "operation": "cut"}));
        run(s, "solid.cylinder", json!({"radius": 0.4, "height": 3.3, "base": [10.0, -10.0 - off, 9.0], "axis": [0, 0, 1], "operation": "join"}));
    };
    for (kind, size) in [("constant", R)].into_iter().chain(sizes()) {
        let made = |round_first: bool| {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            if !round_first {
                bore(&mut s);
            }
            run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
            if round_first {
                bore(&mut s);
            }
            volume(&mut s)
        };
        let (got, after) = (made(false), made(true));
        assert!((got - after).abs() < 1e-5, "{kind}: {got} against {after}");
        if kind != "curvature" {
            let want = 9000.0 + fill() - over_circle(off, 1.0) - PI * 2.0 + PI * 0.16 * 2.3;
            assert!((got - want).abs() < 1e-5, "{kind}: {got} against {want}");
        }
    }
}

/// #38036: the same pin standing partly on the floor beside the counterbore (its middle 0.9 from the
/// counterbore's, 1.2 from the wall) is still refused: the round would remove a piece of it there.
#[test]
fn rounds_that_would_remove_a_piece_of_a_pin_on_a_counterbores_edge_are_refused() {
    for (kind, size) in [("constant", R)].into_iter().chain(sizes()) {
        let mut s = Session::default();
        block(&mut s, 0.0, "B");
        run(&mut s, "solid.cylinder", json!({"radius": 1.0, "height": 9, "base": [10.0, -11.2, 10.0], "axis": [0, 0, 1], "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 3.3, "base": [10.9, -11.2, 9.0], "axis": [0, 0, 1], "operation": "join"}));
        let before = volume(&mut s);
        let e = s.execute("solid.fillet", &json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
        assert!(e.is_err(), "{kind}: {e:?}");
        assert!((volume(&mut s) - before).abs() < 1e-9, "{kind}");
    }
}

/// #38036: the pin in the counterbore of [`rounds_over_a_counterbore_leave_the_pin_in_it_whole`],
/// with a low pin on the floor 5 along the wall that the round covers whole. The round that lets
/// the first pin be would leave a hollow over the second: still refused.
#[test]
fn a_round_over_a_counterbore_and_a_low_pin_is_not_built_with_a_hollow() {
    let build = |low: bool| {
        let mut s = Session::default();
        block(&mut s, 0.0, "B");
        run(&mut s, "solid.cylinder", json!({"radius": 1.0, "height": 9, "base": [10.0, -11.2, 10.0], "axis": [0, 0, 1], "operation": "cut"}));
        run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 3.3, "base": [10.0, -11.2, 9.0], "axis": [0, 0, 1], "operation": "join"}));
        if low {
            run(&mut s, "solid.cylinder", json!({"radius": 0.4, "height": 2.1, "base": [15.0, -10.8, 10.0], "axis": [0, 0, 1], "operation": "join"}));
        }
        s.execute("solid.fillet", &json!({"edges": [[5, -10, 12]], "radius": R})).ok().map(|_| volume(&mut s))
    };
    let whole = build(false).unwrap();
    // refused, or built as if the low pin were not there: it lies inside the round
    assert!(build(true).is_none_or(|v| (v - whole).abs() < 1e-5));
}
