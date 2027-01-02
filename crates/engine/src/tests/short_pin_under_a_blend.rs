use super::*;
use solidcraft_derive::json;

/// The body `name` at `x`: a step 40 long, its floor 20 deep at z 10 and its wall 12 up, with a pin
/// of radius 0.5 on the floor, 1.1 from the wall and `height` high, and, with `hole`, a
/// hole 3 wide and 2.7 deep through the floor whose near side is 3.8 from the wall: across the far
/// side of a band 4 wide, so the blend is built with the floor carried on past the hole.
fn step(s: &mut Session, x: f64, name: &str, height: f64, hole: bool) {
    run(s, "solid.box", json!({"corner": [x, -30, 0], "length": 40, "width": 30, "height": 10, "operation": "new", "body_name": name}));
    run(s, "solid.box", json!({"corner": [x, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
    run(s, "solid.cylinder", json!({"radius": 0.5, "height": height + 1.0, "base": [x + 10.0, -11.1, 9], "axis": [0, 0, 1], "operation": "join"}));
    if hole {
        run(s, "solid.box", json!({"corner": [x + 25.0, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
    }
}

/// The step with its pin and hole, before its blend.
fn before(height: f64) -> f64 {
    40.0 * 30.0 * 10.0 + 40.0 * 10.0 * 12.0 + PI * 0.25 * height - 3.0 * 2.7 * 4.0
}

/// What a round of 4 along the step stands over the hole's 0.2 inside its band, 3 wide: it is
/// `4 - sqrt(16 - u^2)` high at `u` in from the band's far side, summed.
fn round_over_hole() -> f64 {
    let n = 1000;
    let step = 0.2 / f64::from(n);
    (0..n)
        .map(|i| {
            let u = (f64::from(i) + 0.5) * step;
            3.0 * (4.0 - (16.0 - u * u).sqrt()) * step
        })
        .sum()
}

/// A chamfer or a round over a pin it covers all over fills the space above the pin, beside a hole
/// that crosses the far side of its band too. The chamfer of 4 adds `4^2 / 2 * 40` and the round
/// of 4 `(1 - pi/4) 4^2 * 40` (a chord of `4 sqrt 2` is the same round), each less the pin and what
/// stands over the hole. All left a shaft as wide as the pin above it, with no message, up to
/// 0.70.0; without the hole they were right. The G2 round's section is not the circle's: it is
/// checked against the same round made first and the pin and hole after it.
#[test]
fn a_blend_beside_a_hole_fills_the_space_above_a_short_pin() {
    let chamfer = json!({"edges": [[3, -10, 10]], "distance": 4});
    for (what, command, params, height, fill) in [
        ("chamfer", "solid.chamfer", chamfer, 1.5, 320.0 - 3.0 * 0.2 * 0.2 / 2.0),
        ("round", "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4}), 0.5, (1.0 - PI / 4.0) * 640.0 - round_over_hole()),
        (
            "chord",
            "solid.fillet",
            json!({"edges": [[3, -10, 10]], "radius": 4.0 * 2f64.sqrt(), "type": "chord"}),
            0.5,
            (1.0 - PI / 4.0) * 640.0 - round_over_hole(),
        ),
        ("G2", "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4, "type": "curvature"}), 0.4, f64::NAN),
    ] {
        let mut s = Session::default();
        step(&mut s, 0.0, "B", height, true);
        run(&mut s, command, params.clone());
        let want = if fill.is_nan() {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            run(&mut s, command, params);
            run(&mut s, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
            volume(&mut s)
        } else {
            before(height) + fill - PI * 0.25 * height
        };
        let made = volume(&mut s);
        assert!((made - want).abs() < 1e-5, "{what}: {made} against {want}");
    }
}

/// A chamfer whose band has a hole all inside it, beside the hole across its far side and with no
/// pin, still leaves that hole open: only what stands up on the floor is filled over.
#[test]
fn a_blend_beside_a_hole_leaves_another_hole_open() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10}));
    run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"radius": 0.5, "height": 12, "base": [10, -11.1, -1], "axis": [0, 0, 1], "operation": "cut"}));
    run(&mut s, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
    let start = volume(&mut s);
    run(&mut s, "solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 4}));
    let (added, want) = (volume(&mut s) - start, 320.0 - 3.0 * 0.2 * 0.2 / 2.0 - PI * 0.25 * (4.0 - 1.1));
    assert!((added - want).abs() < 1e-5, "{added} against {want}");
}

/// A tube in the pin's place. Its bore runs down through the floor, so it stays open up through the
/// chamfer or round, as another hole in the floor does. A bore that ends inside the tube is covered
/// with it, but stays open where the tube stands out of the chamfer. A pin with a rounded foot is
/// covered as one with a sharp foot.
#[test]
fn a_blend_beside_a_hole_keeps_a_tube_s_bore_open() {
    let bore = |s: &mut Session, from: f64| {
        run(s, "solid.cylinder", json!({"radius": 0.25, "height": 40.0 - from, "base": [10, -11.1, from], "axis": [0, 0, 1], "operation": "cut"}));
    };
    let chamfer = ("solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 4}));
    let round = ("solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 4}));
    // the step with its hole and its whole chamfer, and nothing left of what stood on the floor
    let covered = before(0.0) + 320.0 - 3.0 * 0.2 * 0.2 / 2.0;
    // the chamfer's flat stands 4 - 1.1 over the floor at the bore's axis
    let open = covered - PI * 0.0625 * (10.0 + 4.0 - 1.1);
    for (what, from, want) in [("a bore through the part", -1.0, open), ("a bore that ends in the tube", 10.5, covered)] {
        let mut s = Session::default();
        step(&mut s, 0.0, "S", 1.5, true);
        bore(&mut s, from);
        run(&mut s, chamfer.0, chamfer.1.clone());
        let made = volume(&mut s);
        assert!((made - want).abs() < 1e-5, "{what}: {made} against {want}");
    }
    // a tube 3.5 high stands out of the chamfer (3.4 at its near side) with its blind bore as it was
    let mut s = Session::default();
    step(&mut s, 0.0, "S", 3.5, true);
    bore(&mut s, 10.5);
    let start = volume(&mut s);
    run(&mut s, chamfer.0, chamfer.1.clone());
    let (added, want) = (volume(&mut s) - start, 320.0 - 3.0 * 0.2 * 0.2 / 2.0 - PI * 0.25 * (4.0 - 1.1));
    assert!((added - want).abs() < 1e-5, "a tube that stands out: {added} against {want}");
    // the round against itself made first, with the tube and its bore after it
    let made = [false, true].map(|round_first| {
        let mut s = Session::default();
        if round_first {
            step(&mut s, 0.0, "S", 0.5, false);
            run(&mut s, round.0, round.1.clone());
            run(&mut s, "solid.box", json!({"corner": [25, -16.5, 6], "length": 3, "width": 2.7, "height": 40, "operation": "cut"}));
        } else {
            step(&mut s, 0.0, "S", 0.5, true);
        }
        bore(&mut s, -1.0);
        if !round_first {
            run(&mut s, round.0, round.1.clone());
        }
        volume(&mut s)
    });
    assert!((made[0] - made[1]).abs() < 1e-5, "{made:?}");
    let mut s = Session::default();
    step(&mut s, 0.0, "S", 1.5, true);
    run(&mut s, "solid.fillet", json!({"edges": [[10.5, -11.1, 10]], "radius": 0.2}));
    run(&mut s, chamfer.0, chamfer.1);
    let made = volume(&mut s);
    assert!((made - covered).abs() < 1e-5, "a pin with a rounded foot: {made} against {covered}");
}

/// `blends-over-a-short-pin-0.70.0.sc`, saved by SolidCraft 0.70.0 (`solidcraft-cli run --save`):
/// "Chamfered" and "Rounded", the steps of the test above with their chamfer of 4 and round of 4,
/// each saved with a shaft above its pin and no error. Opened, both are shown as saved. The rebuild
/// says they came out differently and keeps the saved ones. Undo shows the rebuild: no shaft.
#[test]
fn blends_0_70_0_left_a_shaft_above_a_pin_in_say_so_when_opened() {
    let whole = [
        ("Chamfered", before(1.5) + 320.0 - 3.0 * 0.2 * 0.2 / 2.0 - PI * 0.25 * 1.5),
        ("Rounded", before(0.5) + (1.0 - PI / 4.0) * 640.0 - round_over_hole() - PI * 0.25 * 0.5),
    ];
    let volume_of = |s: &mut Session, name: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
        body["volume_mm3"].as_f64().unwrap()
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/blends-over-a-short-pin-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let saved = whole.map(|(name, _)| volume_of(&mut s, name));
    for ((name, whole), saved) in whole.iter().zip(saved) {
        assert!(whole - saved > 0.5, "{name} as saved has the shaft: {saved} against {whole}");
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(whole.iter().all(|(name, _)| said.contains(name)) && said.contains("came out differently"), "{said}");
    for ((name, _), saved) in whole.iter().zip(saved) {
        assert!((volume_of(&mut s, name) - saved).abs() < 1e-9, "{name} is kept as saved");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>());
    for (name, whole) in whole {
        assert!((volume_of(&mut s, name) - whole).abs() < 1e-5, "{name} rebuilt: {} against {whole}", volume_of(&mut s, name));
    }
}

/// A tube on the floor whose tip runs into a wall that leans over it, its bore open at the top and
/// cut on up through the wall, and a chamfer beside a hole that crosses its outer edge. The bore runs
/// at an angle to the wall. Built with the wall carried on past the foot, the opening left for it was
/// square to the wall and took 0.35 mm³ too much out of the chamfer, with no message. Refused, as
/// before the space above pins was filled, or right: the chamfer first, the tube and holes after it.
#[test]
fn a_bore_at_an_angle_to_the_wall_takes_nothing_out_of_the_chamfer() {
    let block = |s: &mut Session| {
        run(s, "sketch.create", json!({"plane": "YZ", "name": "S"}));
        run(s, "sketch.line", json!({"points": [[-30, 0], [0, 0], [0, 22], [-14.2, 22], [-10, 10], [-30, 10]], "closed": true}));
        run(s, "solid.extrude", json!({"sketch": "S", "distance": 40, "body_name": "B"}));
    };
    let tube = |s: &mut Session| {
        for (radius, height, base, operation) in [
            (0.306, 1.6272, [13.8278, -10.4703, 9.0], "join"),
            (0.153, 49.74912, [13.8278, -10.4703, 10.25088], "cut"),
            (0.933, 60.0, [29.8551, -13.6731, -5.0], "cut"),
        ] {
            run(s, "solid.cylinder", json!({"radius": radius, "height": height, "base": base, "axis": [0, 0, 1], "operation": operation}));
        }
    };
    let chamfer = json!({"edges": [[3, -10, 10]], "distance": 2.793});
    let (mut s, mut after) = (Session::default(), Session::default());
    block(&mut after);
    run(&mut after, "solid.chamfer", chamfer.clone());
    tube(&mut after);
    block(&mut s);
    tube(&mut s);
    let before = volume(&mut s);
    match s.execute("solid.chamfer", &chamfer) {
        Ok(_) => {
            let (built, expected) = (volume(&mut s), volume(&mut after));
            assert!((built - expected).abs() < 1e-5, "{built} against {expected}");
        }
        Err(_) => assert!((volume(&mut s) - before).abs() < 1e-9),
    }
}

/// The step of the tests above, `length` long, with a hole 3 wide and 2.5 deep across the far side of
/// a blend of 5 along its wall's foot, and a tube of radius 0.5 whose top is 0.4 over the floor, 2 from
/// the wall. `bores`: the radius of each cut down the tube's axis and how far below the floor it ends.
fn step_with_a_tube(length: f64, bores: &[(f64, f64)]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": length, "width": 30, "height": 10, "body_name": "P"}));
    run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": length, "width": 10, "height": 12, "operation": "join"}));
    run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9], "axis": "Z", "radius": 0.5, "height": 1.4, "operation": "join"}));
    for &(radius, below) in bores {
        run(&mut s, "solid.cylinder", json!({"base": [10, -12, 10.0 - below], "axis": "Z", "radius": radius, "height": 30, "operation": "cut"}));
    }
    run(&mut s, "solid.box", json!({"corner": [24, -17, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
    s
}

/// How high a round (or else a chamfer) of 5 stands over the floor, `y` from the wall.
fn height_of_5(round: bool, y: f64) -> f64 {
    if y >= 5.0 {
        0.0
    } else if round {
        5.0 - (25.0 - (5.0 - y) * (5.0 - y)).sqrt()
    } else {
        5.0 - y
    }
}

/// The volume of [`step_with_a_tube`] blended by 5 over its tube, by hand: the step with the whole
/// blend, less the hole 3 wide, from its bottom up to the blend, less the tube's bore, `wide` where
/// it leaves the floor, up through the blend from there, and less `under`, the bore below the floor.
fn covered_tube(length: f64, round: bool, wide: f64, under: f64) -> f64 {
    let strips = 20_000_u32;
    let middle = |i: u32| (f64::from(i) + 0.5) / f64::from(strips);
    // the hole's near side is 4.5 from the wall, and the blend ends 5 from it
    let over_hole: f64 = (0..strips).map(|i| 3.0 * height_of_5(round, 4.5 + 0.5 * middle(i)) * 0.5 / f64::from(strips)).sum();
    let over_bore: f64 = (0..strips)
        .map(|i| {
            let across = wide * (2.0 * middle(i) - 1.0);
            height_of_5(round, 2.0 + across) * 2.0 * (wide * wide - across * across).sqrt() * 2.0 * wide / f64::from(strips)
        })
        .sum();
    let section = if round { (1.0 - PI / 4.0) * 25.0 } else { 12.5 };
    length * (300.0 + 120.0 + section) - 3.0 * 2.5 * 4.0 - over_hole - over_bore - under
}

/// #39830: a tube covered by the blend, whose bore ends a little below the floor. The bore goes on up
/// through the blend, however little of it lies below the floor and however long the part is. The
/// blend was kept over a bore that ended less than a share of the part's size below the floor, which
/// left the rest of it as a closed space in the part, with no message. A bore that is wider down to
/// just below the floor goes on up as wide as it is there.
#[test]
fn a_covered_tube_s_bore_that_ends_just_below_the_floor_stays_open() {
    let disc = |radius: f64| PI * radius * radius;
    let cases: [(f64, &[(f64, f64)], f64, f64); 6] = [
        (40.0, &[(0.25, 0.002)], 0.25, disc(0.25) * 0.002),
        (40.0, &[(0.25, 0.02)], 0.25, disc(0.25) * 0.02),
        (40.0, &[(0.25, 0.2)], 0.25, disc(0.25) * 0.2),
        (40.0, &[(0.25, 0.5)], 0.25, disc(0.25) * 0.5),
        (200.0, &[(0.25, 0.5)], 0.25, disc(0.25) * 0.5),
        (40.0, &[(0.35, 0.1), (0.15, 2.0)], 0.35, disc(0.35) * 0.1 + disc(0.15) * 1.9),
    ];
    for (length, bores, wide, under) in cases {
        for round in [true, false] {
            let mut s = step_with_a_tube(length, bores);
            if round {
                run(&mut s, "solid.fillet", json!({"edges": [[3, -10, 10]], "radius": 5}));
            } else {
                run(&mut s, "solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 5}));
            }
            let (made, want) = (volume(&mut s), covered_tube(length, round, wide, under));
            assert!((made - want).abs() < 1e-5, "length {length}, bores {bores:?}, round {round}: {made} against {want}");
        }
    }
}

/// A bore that steps aside a little below the floor, and one that runs into a hole of radius `R`
/// across it whose top is `top` below the floor: each goes on up through the blend as it leaves the
/// floor. The first left a pit over the whole tube, as a slanted bore does. The second was filled
/// above the floor, and closed there, with no message. The bore and the hole share a curved edge,
/// whose highest places are nearer to the floor than its vertex may be.
#[test]
fn a_covered_tube_s_bore_that_steps_aside_or_meets_a_hole_across_it_stays_open() {
    let disc = |radius: f64| PI * radius * radius;
    // What a bore of 0.25 takes out below the floor above a hole of radius `r`, its top `top` below
    // the floor, and that hole, 30 long: the hole's top falls away by r - sqrt(r^2 - x^2) at x aside.
    let into_a_hole = |r: f64, top: f64| -> f64 {
        let strips = 20_000_u32;
        let over: f64 = (0..strips)
            .map(|i| {
                let x = 0.25 * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                (top + r - (r * r - x * x).sqrt()) * 2.0 * (0.0625 - x * x).sqrt() * 0.5 / f64::from(strips)
            })
            .sum();
        over + disc(r) * 30.0
    };
    // every case is run, so that one run shows all that fail
    let mut wrong = Vec::new();
    // the hole's radius and how far below the floor its top is; none for the bore that steps aside
    for across in [None, Some((1.0, 0.1)), Some((1.0, 0.02)), Some((0.4, 0.05))] {
        for round in [true, false] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9], "axis": "Z", "radius": 0.5, "height": 1.4, "operation": "join"}));
            let (wide, under) = if let Some((r, top)) = across {
                run(
                    &mut s,
                    "solid.cylinder",
                    json!({"base": [10, -12, 10.0 - top - r], "axis": "Z", "radius": 0.25, "height": 30, "operation": "cut"}),
                );
                run(
                    &mut s,
                    "solid.cylinder",
                    json!({"base": [10, -40, 10.0 - top - r], "axis": [0, 1, 0], "radius": r, "height": 60, "operation": "cut"}),
                );
                (0.25, into_a_hole(r, top))
            } else {
                run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9.85], "axis": "Z", "radius": 0.35, "height": 30, "operation": "cut"}));
                run(&mut s, "solid.cylinder", json!({"base": [10.15, -12, 7], "axis": "Z", "radius": 0.1, "height": 30, "operation": "cut"}));
                (0.35, disc(0.35) * 0.15 + disc(0.1) * 2.85)
            };
            run(&mut s, "solid.box", json!({"corner": [24, -17, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
            let blended = if round {
                s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 5}))
            } else {
                s.execute("solid.chamfer", &json!({"edges": [[3, -10, 10]], "distance": 5}))
            };
            if let Err(e) = blended {
                wrong.push(format!("across {across:?}, round {round}: {e}"));
                continue;
            }
            let (made, want) = (volume(&mut s), covered_tube(40.0, round, wide, under));
            if (made - want).abs() >= 1e-5 || made.is_nan() {
                wrong.push(format!("across {across:?}, round {round}: {made} against {want}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A block 2 long and 1 wide whose top is 0.4 over the floor, 1.5 to 2.5 from the wall, under a blend
/// of 5 that covers it, with a U-shaped bore right through it and the part: a base 1.5 long, 2.1 to 2.3
/// from the wall, and two arms 0.3 wide from it to 1.7 from the wall, 0.8 apart. The middle of the
/// bore's box lies between the arms, in the block, so a round took the bore above the floor and the
/// one below it for two different holes and kept neither open; the chamfer reads the same bore above
/// the floor only. By hand: the step with its whole blend, less the hole
/// across its far side, and less the bore, 0.54 in section, through the 10 below the floor and up to
/// the blend over the base and over the arms.
#[test]
fn a_covered_block_s_u_shaped_bore_stays_open() {
    // every case is run, so that one run shows all that fail
    let mut wrong = Vec::new();
    for round in [true, false] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": [9, -12.5, 9], "length": 2, "width": 1, "height": 1.4, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": [9.25, -12.3, -1], "length": 1.5, "width": 0.2, "height": 41, "operation": "cut"}));
        for x in [9.3, 10.4] {
            run(&mut s, "solid.box", json!({"corner": [x, -12.2, -1], "length": 0.3, "width": 0.5, "height": 41, "operation": "cut"}));
        }
        run(&mut s, "solid.box", json!({"corner": [24, -17, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
        let blended = if round {
            s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 5}))
        } else {
            s.execute("solid.chamfer", &json!({"edges": [[3, -10, 10]], "distance": 5}))
        };
        if let Err(e) = blended {
            wrong.push(format!("round {round}: {e}"));
            continue;
        }
        // the blend's height over the floor, summed from `from` to `to` off the wall
        let strips = 20_000_u32;
        let under_blend = |from: f64, to: f64| -> f64 {
            let step = (to - from) / f64::from(strips);
            (0..strips).map(|i| height_of_5(round, from + (f64::from(i) + 0.5) * step) * step).sum()
        };
        let bore = 0.54 * 10.0 + 1.5 * under_blend(2.1, 2.3) + 2.0 * 0.3 * under_blend(1.7, 2.1);
        let (made, want) = (volume(&mut s), covered_tube(40.0, round, 0.0, bore));
        if (made - want).abs() >= 1e-5 || made.is_nan() {
            wrong.push(format!("round {round}: {made} against {want}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #40740: a boss 3 square whose top is 0.5 over the floor, 1.5 to 4.5 from the wall, under a round of
/// 8 that covers it, with a bore from 1 below the part right up through it: a square 1.2 wide in the
/// boss's middle, an L of two slots 2 long and 0.4 wide, and a U of three. The middle of the L's box
/// and of the U's lies in the boss, not in the bore, so the bore above the floor and the one below it
/// were taken for two holes and the round closed it above the floor, as it had not done before.
/// By hand, for the L: the plate and the step are 12000 + 4800, and the round adds
/// `40 * 8^2 * (1 - pi/4)` = 549.381. The hole beside the boss, 3 wide and 6 to 10 from the wall, takes
/// 48 from the plate and 0.505 from the round, 8 from the wall at its end: 17300.876. The L has an area
/// of 1.44, so it takes 14.4 from the plate, and from the round above it, `8 - sqrt(64 - (8 - y)^2)`
/// high at `y` from the wall, 2 wide from 3.6 to 4 and 0.4 wide from 2 to 3.6, 2.203: 17284.273. The
/// U's third slot takes 0.64 more in area and its 0.4 from 2 to 3.6 under the round again; the
/// square, 2.4 to 3.6 from the wall, has the L's area.
#[test]
fn a_covered_boss_s_square_l_and_u_shaped_bores_stay_open_with_their_volumes() {
    /// A cut's corner and its length and width.
    type Cut = ([f64; 2], [f64; 2]);
    // the round's height over the floor, summed from `from` to `to` off the wall
    let strips = 20_000_u32;
    let under_round = |from: f64, to: f64| -> f64 {
        let step = (to - from) / f64::from(strips);
        (0..strips)
            .map(|i| {
                let in_from_end = 8.0 - (from + (f64::from(i) + 0.5) * step);
                (8.0 - (64.0 - in_from_end * in_from_end).sqrt()) * step
            })
            .sum()
    };
    let no_bore = 12_000.0 + 4_800.0 + 40.0 * 64.0 * (1.0 - PI / 4.0) - 48.0 - 3.0 * under_round(6.0, 8.0);
    let slot_to_the_wall = 0.4 * under_round(2.0, 3.6);
    let l = 14.4 + 2.0 * under_round(3.6, 4.0) + slot_to_the_wall;
    // each bore: its cuts, what it takes by hand, and the volume it is to leave
    let along: Cut = ([9.0, -14.0], [2.0, 0.4]);
    let (first, second): (Cut, Cut) = (([9.0, -14.0], [0.4, 2.0]), ([10.6, -14.0], [0.4, 2.0]));
    let cases: [(&str, &[Cut], f64, f64); 3] = [
        ("square", &[([9.4, -13.6], [1.2, 1.2])], 14.4 + 1.2 * under_round(2.4, 3.6), 17_283.926),
        ("L", &[along, first], l, 17_284.273),
        ("U", &[along, first, second], l + 6.4 + slot_to_the_wall, 17_276.624),
    ];
    // every case is run, so that one run shows all that fail
    let mut wrong = Vec::new();
    for (what, cuts, bore, listed) in cases {
        let want = no_bore - bore;
        if (want - listed).abs() >= 1e-3 {
            wrong.push(format!("{what}: {want} by hand against {listed}"));
        }
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": [8.5, -14.5, 9], "length": 3, "width": 3, "height": 1.5, "operation": "join"}));
        for &([x, y], [length, width]) in cuts {
            run(&mut s, "solid.box", json!({"corner": [x, y, -1], "length": length, "width": width, "height": 40, "operation": "cut"}));
        }
        run(&mut s, "solid.box", json!({"corner": [24, -20, 6], "length": 3, "width": 4, "height": 40, "operation": "cut"}));
        if let Err(e) = s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 8})) {
            wrong.push(format!("{what}: {e}"));
            continue;
        }
        let made = volume(&mut s);
        if (made - want).abs() >= 1e-5 || made.is_nan() {
            wrong.push(format!("{what}: {made} against {want} ({listed})"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The 16 chamfers of #39830: 4 and 5, over a tube 0.1 and 0.4 high whose bore ends from 0 to 3 below
/// the floor. By hand: the step with its whole chamfer, `d^2 / 2` in section, less the hole 3 wide and
/// 2.5 deep that crosses its far side (the chamfer stands up to 0.5 over it), and less the bore, up to
/// the chamfer `d - 2` over the floor at its axis. The volumes in the comments are the same parts with
/// the chamfer made first, as measured by the project. A bore that ended on the floor was filled, and
/// one up to 0.2 below left a closed space there.
#[test]
fn a_chamfer_over_a_tube_keeps_its_bore_open_however_little_reaches_the_floor() {
    let below = [0.0, 0.002, 0.02, 0.1, 0.2, 0.5, 1.0, 3.0];
    // from 17089.23230 down to 17088.64325, and from 17269.03595 down to 17268.44690
    for (d, tube, whole) in [(4.0, 0.1, 17_089.625), (5.0, 0.4, 17_269.625)] {
        let step: f64 = 40.0 * (300.0 + 120.0 + d * d / 2.0) - 3.0 * 2.5 * 4.0 - 3.0 * 0.5 * 0.5 / 2.0;
        assert!((step - whole).abs() < 1e-9, "{step}");
        for below in below {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
            run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
            run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9], "axis": "Z", "radius": 0.5, "height": 1.0 + tube, "operation": "join"}));
            run(&mut s, "solid.cylinder", json!({"base": [10, -12, 10.0 - below], "axis": "Z", "radius": 0.25, "height": 30, "operation": "cut"}));
            run(&mut s, "solid.box", json!({"corner": [24, -12.0 - d, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
            run(&mut s, "solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": d}));
            let (made, want) = (volume(&mut s), step - PI * 0.0625 * (below + d - 2.0));
            assert!((made - want).abs() < 1e-5, "chamfer {d}, {below} below the floor: {made} against {want}");
        }
    }
}

/// A space the part has on purpose stays closed under a chamfer: a hollow boss of 0.4 with a lid of 0.1,
/// hollow down to the floor or below it. Taken for a bore, it would be cut open up through the chamfer.
/// Nor is the chamfer cut open over a hole drilled from below that ends just under the floor.
#[test]
fn a_chamfer_over_a_closed_boss_cuts_nothing_open() {
    for (from, to, lid) in [(10.0, 10.3, true), (9.998, 10.3, true), (9.8, 10.3, true), (9.5, 10.3, true), (-1.0, 9.9, false)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        let top = if lid { 10.3 } else { 10.4 };
        run(&mut s, "solid.cylinder", json!({"base": [10, -12, 9], "axis": "Z", "radius": 0.5, "height": top - 9.0, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"base": [10, -12, from], "axis": "Z", "radius": 0.25, "height": to - from, "operation": "cut"}));
        if lid {
            run(&mut s, "solid.cylinder", json!({"base": [10, -12, 10.3], "axis": "Z", "radius": 0.5, "height": 0.1, "operation": "join"}));
        }
        run(&mut s, "solid.box", json!({"corner": [24, -17, 6], "length": 3, "width": 2.5, "height": 40, "operation": "cut"}));
        run(&mut s, "solid.chamfer", json!({"edges": [[3, -10, 10]], "distance": 5}));
        // the part starts at z = 0
        let (made, want) = (volume(&mut s), covered_tube(40.0, false, 0.0, PI * 0.0625 * (to - f64::max(from, 0.0))));
        assert!((made - want).abs() < 1e-5, "from {from} to {to}: {made} against {want}");
    }
}

/// A step 40 long with its wall's foot blended by 8, over a boss 3 from the wall whose top is 1 over the
/// floor at z = 10, and a hole 3 wide and 4 deep across the blend's far side.
mod under_a_blend_of_8 {
    use super::*;

    /// A cylinder of the boss: whether it is joined or cut, its x on the boss's middle line, the z it starts
    /// at, its height and its radius.
    pub(super) type Cylinder = (bool, f64, f64, f64, f64);

    /// How high the round (or else the chamfer) stands over the floor, `y` from the wall.
    fn height(round: bool, y: f64) -> f64 {
        if y >= 8.0 {
            0.0
        } else if round {
            8.0 - (64.0 - (8.0 - y) * (8.0 - y)).sqrt()
        } else {
            8.0 - y
        }
    }

    /// The part's volume with the boss covered, by hand: the step with the whole blend, less the hole
    /// across it, from its bottom up to the blend.
    pub(super) fn covered(round: bool) -> f64 {
        let strips = 20_000_u32;
        // the hole runs from 6 to 10 from the wall, and the blend ends 8 from it
        let over_hole: f64 =
            (0..strips).map(|i| 3.0 * height(round, 6.0 + 2.0 * (f64::from(i) + 0.5) / f64::from(strips)) * 2.0 / f64::from(strips)).sum();
        let section = if round { (1.0 - PI / 4.0) * 64.0 } else { 32.0 };
        40.0 * (300.0 + 120.0 + section) - 3.0 * 4.0 * 4.0 - over_hole
    }

    /// What a bore of `radius` straight over the boss's middle line takes out of the blend, from the floor up.
    pub(super) fn bore(round: bool, radius: f64) -> f64 {
        let strips = 20_000_u32;
        (0..strips)
            .map(|i| {
                let across = radius * (2.0 * (f64::from(i) + 0.5) / f64::from(strips) - 1.0);
                height(round, 3.0 + across) * 2.0 * (radius * radius - across * across).sqrt() * 2.0 * radius / f64::from(strips)
            })
            .sum()
    }

    /// The part before the blend, the cuts of its `boss` along `axis`.
    pub(super) fn step(boss: &[Cylinder], axis: [f64; 3]) -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, -30, 0], "length": 40, "width": 30, "height": 10, "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": [0, -10, 10], "length": 40, "width": 10, "height": 12, "operation": "join"}));
        for &(join, x, from, height, radius) in boss {
            let (operation, axis) = if join { ("join", [0.0, 0.0, 1.0]) } else { ("cut", axis) };
            run(&mut s, "solid.cylinder", json!({"base": [x, -13, from], "axis": axis, "radius": radius, "height": height, "operation": operation}));
        }
        run(&mut s, "solid.box", json!({"corner": [24, -20, 6], "length": 3, "width": 4, "height": 40, "operation": "cut"}));
        s
    }

    pub(super) fn blend(s: &mut Session, round: bool) -> std::result::Result<(), String> {
        let made = if round {
            s.execute("solid.fillet", &json!({"edges": [[3, -10, 10]], "radius": 8}))
        } else {
            s.execute("solid.chamfer", &json!({"edges": [[3, -10, 10]], "distance": 8}))
        };
        made.map(|_| ()).map_err(|e| e.to_string())
    }
}

/// #40740: a boss that is closed on top is covered whole, whatever is hollow in it or under it: a hole
/// from below that ends inside it, a closed space, or a hole that goes on up out of a wider one. The
/// blend was left open in a shaft down to the boss's top, with no message. A bore that comes out of the
/// boss still goes on up, also beside one that does not.
#[test]
fn a_boss_that_is_closed_on_top_is_covered_whole() {
    use under_a_blend_of_8::{Cylinder, blend, bore, covered, step};
    let disc = |radius: f64| PI * radius * radius;
    let boss = (true, 10.0, 9.0, 2.0, 1.0);
    // the cylinders, how much of the part they leave hollow up to the floor and inside the boss, and the
    // radius of the bore that goes on up through the blend from the floor
    let cases: [(&str, &[Cylinder], f64, f64); 7] = [
        ("a hole from below", &[boss, (false, 10.0, 0.0, 10.5, 0.5)], disc(0.5) * 10.5, 0.0),
        ("a closed space", &[(true, 10.0, 9.0, 1.5, 1.0), (false, 10.0, 9.5, 1.0, 0.5), (true, 10.0, 10.5, 0.5, 1.0)], disc(0.5), 0.0),
        ("a hole from below to the boss's top", &[boss, (false, 10.0, 0.0, 11.0, 0.5)], disc(0.5) * 10.0, 0.5),
        ("a bore beside a hole from below", &[boss, (false, 10.4, 0.0, 30.0, 0.25), (false, 9.6, 0.0, 10.5, 0.25)], disc(0.25) * 20.5, 0.25),
        (
            "a bore beside a closed space",
            &[(true, 10.0, 9.0, 1.5, 1.0), (false, 9.6, 9.5, 1.0, 0.25), (true, 10.0, 10.5, 0.5, 1.0), (false, 10.4, 9.5, 30.0, 0.25)],
            disc(0.25) * 1.5,
            0.25,
        ),
        ("over a wider hole from below", &[boss, (false, 10.0, 0.0, 9.0, 3.0), (false, 10.0, 8.0, 2.5, 0.5)], disc(3.0) * 9.0 + disc(0.5) * 1.5, 0.0),
        (
            "over a wider hole that ends just under the floor",
            &[boss, (false, 10.0, 0.0, 9.9, 3.0), (false, 10.0, 8.0, 2.5, 0.5)],
            disc(3.0) * 9.9 + disc(0.5) * 0.6,
            0.0,
        ),
    ];
    for (what, cylinders, hollow, open) in cases {
        for round in [false, true] {
            let mut s = step(cylinders, [0.0, 0.0, 1.0]);
            blend(&mut s, round).unwrap_or_else(|e| panic!("{what}, round {round}: {e}"));
            let through = if open > 0.0 { bore(round, open) } else { 0.0 };
            let (made, want) = (volume(&mut s), covered(round) - hollow - through);
            assert!((made - want).abs() < 1e-5, "{what}, round {round}: {made} against {want}");
        }
    }
}

/// #40740: the same where the hole from below runs at an angle, which left a pit over the whole boss, and
/// where it ends 1e-5 under the boss's top. The slanted one adds to the part what the blend adds over a solid
/// boss. The other ends within the kernel's tolerance of the top, so the cut comes out of it: the hole's rim
/// is an edge of the boss's top. A blend there is refused, as it was, or covers the boss, or keeps that hole
/// open as it keeps any bore that comes out of its boss; it never takes anything else.
#[test]
fn a_boss_over_a_slanted_or_nearly_open_hole_from_below_is_covered_whole() {
    use under_a_blend_of_8::{blend, bore, covered, step};
    let boss = (true, 10.0, 9.0, 2.0, 1.0);
    let solid = 40.0 * 420.0 - 48.0 + PI;
    // every case is run, so that one run shows all that fail
    let mut wrong = Vec::new();
    for round in [false, true] {
        let mut s = step(&[boss, (false, 7.4, 0.0, 10.7, 0.4)], [0.25, 0.0, 1.0]);
        let before = volume(&mut s);
        match blend(&mut s, round) {
            Err(e) => wrong.push(format!("slanted, round {round}: {e}")),
            Ok(()) => {
                let (made, want) = (volume(&mut s), before + covered(round) - solid);
                if (made - want).abs() >= 1e-5 || made.is_nan() {
                    wrong.push(format!("slanted, round {round}: {made} against {want}"));
                }
            }
        }

        let mut s = step(&[boss, (false, 10.0, 0.0, 10.99999, 0.5)], [0.0, 0.0, 1.0]);
        let before = volume(&mut s);
        let blended = blend(&mut s, round).is_ok();
        let (made, want) = (volume(&mut s), if blended { before + covered(round) - solid } else { before });
        // the hole kept open: what its bore takes out of the blend over the boss's top, a millimetre up
        let open = want - (bore(round, 0.5) - PI * 0.25);
        if ((made - want).abs() >= 1e-4 && !(blended && (made - open).abs() < 1e-4)) || made.is_nan() {
            wrong.push(format!("nearly open, round {round}, blended {blended}: {made} against {want} or {open}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `chamfer-cut-open-over-a-closed-boss-0.72.0.sc`, saved by SolidCraft 0.72.0 (`solidcraft-cli run
/// --save`): a chamfer of 8 over a boss with a hole from below that ends inside it, left open in a shaft
/// of radius 0.5 from the boss's top at z = 11 up to 15. Opened, it is shown as saved. The rebuild says
/// it came out differently and keeps the saved one. Undo shows the rebuild, with the boss covered whole.
#[test]
fn a_chamfer_0_72_0_cut_open_over_a_closed_boss_says_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/chamfer-cut-open-over-a-closed-boss-0.72.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let whole = under_a_blend_of_8::covered(false) - PI * 0.25 * 10.5;
    let saved = volume(&mut s);
    assert!((saved - (whole - PI * 0.25 * 4.0)).abs() < 1e-5, "as saved: {saved}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    assert!((volume(&mut s) - saved).abs() < 1e-9, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(failed.is_empty(), "{failed:?}");
    let rebuilt = volume(&mut s);
    assert!((rebuilt - whole).abs() < 1e-5, "rebuilt: {rebuilt} against {whole}");
}

/// `fillet-closed-space-under-a-tube-0.72.0.sc` and `chamfer-closed-space-under-a-tube-0.72.0.sc`, saved
/// by SolidCraft 0.72.0 (`solidcraft-cli run --save`): the part of the tests above with a bore that ends
/// 0.2 below the floor and a round or a chamfer of 5, which left that 0.2 as a closed space and filled
/// the bore above it. Opened, each is shown as saved. The rebuild says it came out differently and
/// keeps the saved one. Undo shows the rebuild: the bore open up through the round or chamfer.
#[test]
fn a_closed_space_0_72_0_left_under_a_tube_says_so_when_opened() {
    for (file, round) in [("fillet-closed-space-under-a-tube-0.72.0.sc", true), ("chamfer-closed-space-under-a-tube-0.72.0.sc", false)] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let under = PI * 0.0625 * 0.2;
        let (saved, closed) = (volume(&mut s), covered_tube(40.0, round, 0.0, under));
        assert!((saved - closed).abs() < 1e-5, "{file} as saved: {saved} against {closed}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{file}: {said}");
        assert!((volume(&mut s) - saved).abs() < 1e-9, "{file}: kept as saved");
        run(&mut s, "edit.undo", json!({}));
        let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(failed.is_empty(), "{file}: {failed:?}");
        let (rebuilt, open) = (volume(&mut s), covered_tube(40.0, round, 0.25, under));
        assert!((rebuilt - open).abs() < 1e-5, "{file} rebuilt: {rebuilt} against {open}");
    }
}

/// #43467: a concave chamfer filling an inside corner keeps the protruding part of a low post
/// standing on the floor, for two-distance, equal-distance, and distance-angle chamfers.
#[test]
fn a_concave_chamfer_keeps_a_post_that_pokes_through_it() {
    let build = |len: f64, y0: f64, r: f64, h: f64, chamfer: serde_json::Value| {
        let half = 0.5 * len;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-half, -8, -8], "length": len, "width": 32, "height": 8}));
        run(&mut s, "solid.box", json!({"corner": [-half, -8, -8], "length": len, "width": 8, "height": 24, "operation": "join"}));
        run(&mut s, "solid.cylinder", json!({"radius": r, "height": h, "base": [10, y0, 0], "axis": [0, 0, 1], "operation": "join"}));
        let start = volume(&mut s);
        run(&mut s, "solid.chamfer", chamfer);
        volume(&mut s) - start
    };

    // #43467 report: 10 up the wall and 8 along the floor, post at (10, 4) R=3 h=4
    // (the floor faces +z so it is the first face by default; flip: true makes the wall first)
    let two_dist = build(40.0, 4.0, 3.0, 4.0, json!({"edges": [[0, 0, 0]], "distance": 8, "distance2": 10}));
    assert!((two_dist - 1_497.651_134).abs() < 1e-3, "two-distance 8x10: {two_dist}");

    let two_dist_flip = build(40.0, 4.0, 3.0, 4.0, json!({"edges": [[0, 0, 0]], "distance": 10, "distance2": 8, "flip": true}));
    assert!((two_dist_flip - 1_497.651_134).abs() < 1e-3, "two-distance 10x8 flipped: {two_dist_flip}");

    let dist_angle = build(40.0, 4.0, 3.0, 4.0, json!({"edges": [[0, 0, 0]], "distance": 8, "angle": 10.0_f64.det_atan2(8.0).to_degrees()}));
    assert!((dist_angle - 1_497.651_134).abs() < 1e-3, "distance-angle 8x10: {dist_angle}");

    // Equal-distance protruding posts (far rim poking out, and whole center poking above chamfer)
    let rim_pokes = build(50.0, 6.0, 4.0, 3.0, json!({"edges": [[0, 0, 0]], "distance": 12}));
    assert!((rim_pokes - 3_450.674_19).abs() < 1e-2, "equal 12 rim pokes: {rim_pokes}");

    let center_pokes = build(50.0, 8.0, 3.0, 6.0, json!({"edges": [[0, 0, 0]], "distance": 12}));
    assert!((center_pokes - 3_488.161_77).abs() < 1e-2, "equal 12 center pokes: {center_pokes}");
}
