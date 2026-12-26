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
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - 0.5 * a.det_cos();
            let height = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * 0.25 * a.det_sin() * a.det_sin() * height * step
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

/// How much of a pin of radius 0.5, `height` high and `off` from the wall, lies under a circular
/// round: the lower of the pin's height and the round's, `R - sqrt(R^2 - (R - t)^2)` at `t` from
/// the wall (none past `R`), over the pin's circle, summed over its half angle.
fn under_round(off: f64, height: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - 0.5 * a.det_cos();
            let round = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * 0.25 * a.det_sin() * a.det_sin() * height.min(round) * step
        })
        .sum()
}

/// #36825, #38335: a pin 0.5 high whose middle is 1 from the wall. The round of [`R`] is 0.5 high
/// at the pin's middle and `R - sqrt(R^2 - 1)` = 0.209 at its far side, so a piece of the pin
/// stands out of it. The piece was removed with no message. The round of a concave edge only adds
/// material, so it keeps the piece: it adds its fill less the part of the pin under it, 26.486
/// here (26.433 without the piece). A chord of `R sqrt(2)` is the same circle.
#[test]
fn rounds_keep_the_piece_of_a_short_pin_that_stands_out() {
    for (kind, size) in [("constant", R), ("chord", R * 2f64.sqrt())] {
        for (off, height) in [(1.0, 0.5), (1.0, 0.35), (1.3, 0.3)] {
            let mut s = Session::default();
            block(&mut s, 0.0, "B");
            pin(&mut s, off, height);
            let before = volume(&mut s);
            run(&mut s, "solid.fillet", json!({"edges": [[5, -10, 12]], "radius": size, "type": kind}));
            let added = volume(&mut s) - before;
            let want = fill() - under_round(off, height);
            assert!((added - want).abs() < 1e-5, "{kind}, {off} from the wall, {height} high: {added} against {want}");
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
/// its top stands clear of the round there, and it is refused by name as before.
#[test]
fn a_round_that_would_remove_the_middle_of_a_short_pin_is_refused() {
    let mut s = Session::default();
    block(&mut s, 0.0, "B");
    pin(&mut s, 1.6, 0.3);
    let before = volume(&mut s);
    let e = s.execute("solid.fillet", &json!({"edges": [[5, -10, 12]], "radius": R})).unwrap_err().to_string();
    assert!(e.contains("boss inside its band"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "the part is as it was");
}

/// The block of #39519, 40 long with a wall 14 tall along its back, `limit` standing on it by the
/// wall's foot at x 30, and `beside` in the floor in front of the foot at x 16.
fn foot_with(limit: &serde_json::Value, beside: Option<&serde_json::Value>) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 12, "operation": "new", "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, -10, 12], "length": 40, "width": 10, "height": 14, "operation": "join", "targets": ["P"]}));
    let command = if limit["radius"].is_null() { "solid.box" } else { "solid.cylinder" };
    run(&mut s, command, limit.clone());
    if let Some(cylinder) = beside {
        run(&mut s, "solid.cylinder", cylinder.clone());
    }
    s
}

/// What stands by the foot in [`foot_with`]: #39519's column, 2.223 out of the wall, and a rib
/// 3.223 out of it.
fn column_and_rib() -> [serde_json::Value; 2] {
    [
        json!({"base": [30, -9.143, 10], "radius": 3.08, "height": 16, "operation": "join", "targets": ["P"]}),
        json!({"corner": [30, -13.223, 12], "length": 3, "width": 4.223, "height": 14, "operation": "join", "targets": ["P"]}),
    ]
}

/// #39519's pin, 0.854 from the wall and 2.006 high.
fn short_pin() -> serde_json::Value {
    json!({"base": [16, -10.854, 10], "radius": 0.677, "height": 4.006, "operation": "join", "targets": ["P"]})
}

/// A hole where [`short_pin`] stands, 3 deep.
fn hole_for_pin() -> serde_json::Value {
    json!({"base": [16, -10.854, 9], "radius": 0.677, "height": 8, "operation": "cut", "targets": ["P"]})
}

/// The fillet of the foot in [`foot_with`], `kind` with `radius`.
fn foot_round(kind: &str, radius: f64) -> serde_json::Value {
    json!({"edges": [[0.8, -10, 12]], "radius": radius, "type": kind})
}

/// #39519: a round too large for what stands beside its edge named a radius that was refused too,
/// since it would remove the pin, or fill the hole, inside its band. It names none there. Without
/// the pin it names one, and that builds.
#[test]
fn a_round_refused_for_its_size_names_none_at_which_it_loses_a_pin_or_a_hole() {
    let [column, rib] = column_and_rib();
    for kind in ["constant", "curvature"] {
        for (what, limit, beside, radius) in [
            ("a pin by a column", &column, short_pin(), 2.894),
            ("a hole by a column", &column, hole_for_pin(), 2.894),
            ("a pin by a rib", &rib, short_pin(), 4.0),
        ] {
            let mut bare = foot_with(limit, None);
            let refused = bare.execute("solid.fillet", &foot_round(kind, radius)).unwrap_err();
            let Some(solidcraft_kernel::BlendFit::Radius(named)) = refused.largest_fit() else {
                panic!("{kind}, {what}: without it a radius is named: {refused}");
            };
            assert!(named > 2.2 && named < radius, "{kind}, {what}: {refused}");
            run(&mut bare, "solid.fillet", foot_round(kind, named));

            let mut s = foot_with(limit, Some(&beside));
            let before = volume(&mut s);
            let refused = s.execute("solid.fillet", &foot_round(kind, radius)).unwrap_err();
            assert_eq!(refused.largest_fit(), None, "{kind}, {what}: {refused}");
            // the radius named without it is refused with it
            let lost = s.execute("solid.fillet", &foot_round(kind, named)).unwrap_err().to_string();
            assert!(lost.contains("inside its band"), "{kind}, {what}: {lost}");
            assert!((volume(&mut s) - before).abs() < 1e-9, "{kind}, {what}: the part is as it was");
        }
    }
}

/// #39519: beside a rib the floor can be carried on over a hole inside the round's band, which the
/// round then keeps, so the radius is named as before and builds. The part is the block and wall,
/// 20000, the rib, 3 x 3.223 x 14, and the round up to the rib, `(1 - pi/4) r^2 30`, less the hole
/// below the floor and through the round: the round's height `r - sqrt(r^2 - (r - t)^2)` at `t`
/// from the wall, over the hole's circle, summed over its half angle. So it is with the foot of a
/// second wall, 40 x 4 x 14 at the front, rounded with it: the two rounds do not meet.
#[test]
fn a_round_refused_for_its_size_still_names_one_that_keeps_a_hole() {
    let [_, rib] = column_and_rib();
    for facing in [false, true] {
        let mut s = foot_with(&rib, Some(&hole_for_pin()));
        let mut edges = vec![json!([20, -10, 12])];
        if facing {
            run(&mut s, "solid.box", json!({"corner": [0, -30, 12], "length": 40, "width": 4, "height": 14, "operation": "join", "targets": ["P"]}));
            edges.push(json!([20, -26, 12]));
        }
        let round = |radius: f64| json!({"edges": edges, "radius": radius});
        let refused = s.execute("solid.fillet", &round(4.0)).unwrap_err();
        let Some(solidcraft_kernel::BlendFit::Radius(r)) = refused.largest_fit() else {
            panic!("a radius is named: {refused}");
        };
        assert!(r > 3.2 && r <= 3.223, "{refused}");
        run(&mut s, "solid.fillet", round(r));
        let (second_wall, length) = if facing { (40.0 * 4.0 * 14.0, 70.0) } else { (0.0, 30.0) };
        let want = 20_000.0 + 3.0 * 3.223 * 14.0 + second_wall + (1.0 - PI / 4.0) * r * r * length - hole_and_through(r);
        assert!((volume(&mut s) - want).abs() < 1e-5, "{facing}: {} against {want}", volume(&mut s));
    }
}

/// What the hole of [`hole_for_pin`] takes from the foot and a round of radius `r` there.
fn hole_and_through(r: f64) -> f64 {
    let (off, a) = (0.854, 0.677);
    let n = 20_000;
    let step = PI / f64::from(n);
    let through: f64 = (0..n)
        .map(|i| {
            let angle = (f64::from(i) + 0.5) * step;
            let t = off - a * angle.det_cos();
            2.0 * a * a * angle.det_sin() * angle.det_sin() * (r - (r * r - (r - t) * (r - t)).sqrt()) * step
        })
        .sum();
    PI * a * a * 3.0 + through
}

/// #39519: two rounds that meet at an inner corner are made together, and lose a hole in the band
/// of one, so no radius is named there, though each foot alone could be rounded with its hole kept.
/// Without the hole one is named, and it builds.
#[test]
fn rounds_that_meet_name_no_radius_at_which_they_lose_a_hole() {
    let [_, rib] = column_and_rib();
    let hole = hole_for_pin();
    for kind in ["constant", "curvature"] {
        let part = |beside: Option<&serde_json::Value>| {
            let mut s = foot_with(&rib, beside);
            run(&mut s, "solid.box", json!({"corner": [0, -30, 12], "length": 6, "width": 21, "height": 14, "operation": "join", "targets": ["P"]}));
            s
        };
        let round = |radius: f64| json!({"edges": [[20, -10, 12], [6, -20, 12]], "radius": radius, "type": kind});
        let mut bare = part(None);
        let refused = bare.execute("solid.fillet", &round(4.0)).unwrap_err();
        let Some(solidcraft_kernel::BlendFit::Radius(named)) = refused.largest_fit() else {
            panic!("{kind}: without the hole a radius is named: {refused}");
        };
        run(&mut bare, "solid.fillet", round(named));

        let mut s = part(Some(&hole));
        let refused = s.execute("solid.fillet", &round(4.0)).unwrap_err();
        assert_eq!(refused.largest_fit(), None, "{kind}: {refused}");
        let lost = s.execute("solid.fillet", &round(named)).unwrap_err().to_string();
        assert!(lost.contains("hole inside its band"), "{kind}: {lost}");
    }
}

/// #39519: a fillet that is reduced or tapered to fit is made as before beside a pin, though the
/// same fillet at its exact radius is refused naming no radius. Reduced, it stops where its
/// band would take in the whole pin, `0.854 + 0.677 = 1.531` from the wall, at the last step of
/// 0.001 before that.
#[test]
fn a_round_reduced_or_tapered_beside_a_pin_builds_as_before() {
    let [column, rib] = column_and_rib();
    for (limit, radius) in [(&column, 2.894), (&rib, 4.0)] {
        let mut s = foot_with(limit, Some(&short_pin()));
        let mut reduced = foot_round("constant", radius);
        reduced["fit"] = json!("reduce");
        let made = run(&mut s, "solid.fillet", reduced);
        assert!(made["radius_applied"].as_f64().is_some_and(|r| (r - 1.53).abs() < 1e-9), "{made}");
    }
    let mut s = foot_with(&rib, Some(&short_pin()));
    let before = volume(&mut s);
    let mut tapered = foot_round("constant", 4.0);
    tapered["fit"] = json!("taper");
    run(&mut s, "solid.fillet", tapered);
    assert!(volume(&mut s) > before, "{} after {before}", volume(&mut s));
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
/// --save`): the pin of the tests above, 0.5 high and 1 from the wall, and a constant round, which
/// removed its piece with no error, `9000 + (1 - pi/4) 2.5^2 20`. Opened, it is shown as saved.
/// The rebuild says it came out differently and keeps the saved one. Undo shows the rebuild, with
/// the piece: the pin's volume and what the round adds round it more.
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
    let want = 9000.0 + PI * 0.25 * 0.5 + fill() - under_round(1.0, 0.5);
    assert!((volume(&mut s) - want).abs() < 1e-5, "the piece there: {} against {want}", volume(&mut s));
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
