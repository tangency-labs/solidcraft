use super::*;
use solidcraft_derive::json;

/// The radius of the round at the foot of the wall.
const R: f64 = 2.0;
/// The radius of the pins and holes.
const PIN: f64 = 0.4;
/// How far their middles stand from the wall before it moves: clear of the round.
const OFF: f64 = 2.45;

/// The body `name` at `x`: a block 20 x 30 x 12 with a wall 9 tall and 10 thick along its back,
/// `feature` made on the block's top in front of it (its middle at `x + 10`, [`OFF`] from the
/// wall), and the wall's foot (y -10, z 12) rounded [`R`].
fn walled(s: &mut Session, x: f64, name: &str, feature: Feature) {
    run(s, "solid.box", json!({"corner": [x, -30, 0], "length": 20, "width": 30, "height": 12, "operation": "new", "body_name": name}));
    run(s, "solid.box", json!({"corner": [x, -10, 12], "length": 20, "width": 10, "height": 9, "operation": "join"}));
    let (from, height, operation) = match feature {
        Feature::Pin(h) => (10.0, h + 2.0, "join"),
        Feature::Hole(h) => (12.0 - h, h + 1.0, "cut"),
        Feature::Through => (-1.0, 14.0, "cut"),
    };
    run(
        s,
        "solid.cylinder",
        json!({"radius": PIN, "height": height, "base": [x + 10.0, -10.0 - OFF, from], "axis": [0, 0, 1], "operation": operation}),
    );
    run(s, "solid.fillet", json!({"edges": [[x + 1.0, -10, 12]], "radius": R}));
}

/// What stands on, or is cut in, the block's top.
#[derive(Clone, Copy, Debug)]
enum Feature {
    /// A pin this tall.
    Pin(f64),
    /// A blind hole this deep.
    Hole(f64),
    /// A hole right through the block.
    Through,
}

/// The part of the round over the circle of radius [`PIN`] whose middle is `off` from the wall,
/// up to `cap` above the block's top: the round is `R - sqrt(R^2 - (R - t)^2)` high at `t` from
/// the wall (0 past `R`), over the circle's chord there, summed over its half angle.
fn under_round(off: f64, cap: f64) -> f64 {
    let n = 20_000;
    let step = PI / f64::from(n);
    (0..n)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * step;
            let t = off - PIN * a.det_cos();
            let height = if t < R { R - (R * R - (R - t) * (R - t)).sqrt() } else { 0.0 };
            2.0 * PIN * PIN * a.det_sin() * a.det_sin() * height.min(cap) * step
        })
        .sum()
}

/// The block and its wall moved out by `d`, its foot rounded, and nothing on it: the wall's
/// `20 (10 + d) 9` and the round's spandrel.
fn bare(d: f64) -> f64 {
    7200.0 + 180.0 * (10.0 + d) + (1.0 - PI / 4.0) * R * R * 20.0
}

/// [`bare`] with `feature`: a pin adds what of it stands clear of the round, a hole takes its own
/// depth and its way up through the round.
fn with(feature: Feature, d: f64) -> f64 {
    let circle = PI * PIN * PIN;
    let off = OFF - d;
    bare(d)
        + match feature {
            Feature::Pin(h) => circle * h - under_round(off, h),
            Feature::Hole(h) => -circle * h - under_round(off, f64::MAX),
            Feature::Through => -circle * 12.0 - under_round(off, f64::MAX),
        }
}

/// A wall moved out until its round rolls over a pin or a hole keeps it: a tall pin and a hole
/// go right through the round, and a pin 0.3 high stands clear of it only on its far side (at 1.4:
/// where the round is lower than 0.3, from 0.946 of the wall on). Up to 0.69.0 the pins and the
/// blind holes went without a word from 1.0 on, and the through hole was refused.
#[test]
fn a_round_that_follows_a_wall_over_a_pin_or_a_hole_keeps_it() {
    for feature in [Feature::Pin(6.0), Feature::Pin(0.3), Feature::Hole(4.0), Feature::Through] {
        for d in [0.6, 1.0, 1.4, 1.8] {
            let mut s = Session::default();
            walled(&mut s, 0.0, "B", feature);
            run(&mut s, "solid.offset_face", json!({"faces": [[1, -10, 18]], "distance": d}));
            let (got, want) = (volume(&mut s), with(feature, d));
            assert!((got - want).abs() < 1e-4, "{feature:?} at {d}: {got} against {want}");
        }
    }
}

/// A pin the round covers whole (0.3 high, all of it under the round once the wall has moved 2)
/// is inside the round: nothing of it is lost, and it does not stop the move.
#[test]
fn a_low_pin_the_round_covers_whole_is_inside_it() {
    let mut s = Session::default();
    walled(&mut s, 0.0, "B", Feature::Pin(0.3));
    run(&mut s, "solid.offset_face", json!({"faces": [[1, -10, 18]], "distance": 2.0}));
    let got = volume(&mut s);
    assert!((got - bare(2.0)).abs() < 1e-5, "{got}");
}

/// A pin that ends up touching the round's edge exactly (its far side 2 from the wall) isn't
/// built yet: refused, naming it, and the part stays as it was.
#[test]
fn a_move_that_would_lose_a_pin_is_refused_and_names_it() {
    let mut s = Session::default();
    walled(&mut s, 0.0, "B", Feature::Pin(6.0));
    let before = volume(&mut s);
    let d = OFF + PIN - R;
    let e = s.execute("solid.offset_face", &json!({"faces": [[1, -10, 18]], "distance": d})).unwrap_err().to_string();
    assert!(e.contains("would remove the boss at (10.000, -12.450, 12.000)"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
}

/// The volume of the body called `name`.
fn volume_of(s: &mut Session, name: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{name}: {m}"));
    body["volume_mm3"].as_f64().unwrap()
}

/// `offset-lost-pin-and-hole-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run --save`):
/// "Pinned" and "Drilled" of [`walled`] with a pin 6 tall and a hole 4 deep, each wall moved out
/// by 1, saved with no error as [`bare`], the pin gone and the hole filled. Opened, both are
/// shown as saved; the rebuild says both came out differently and keeps the saved ones. Undo
/// shows the rebuild, with the pin and the hole.
#[test]
fn offsets_0_69_0_lost_a_pin_and_a_hole_to_say_so_when_opened() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-lost-pin-and-hole-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    for name in ["Pinned", "Drilled"] {
        let got = volume_of(&mut s, name);
        assert!((got - bare(1.0)).abs() < 1e-5, "{name} as saved: {got}");
    }
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Pinned") && said.contains("Drilled") && said.contains("came out differently"), "{said}");
    for name in ["Pinned", "Drilled"] {
        let got = volume_of(&mut s, name);
        assert!((got - bare(1.0)).abs() < 1e-5, "{name} kept: {got}");
    }
    run(&mut s, "edit.undo", json!({}));
    for (name, feature) in [("Pinned", Feature::Pin(6.0)), ("Drilled", Feature::Hole(4.0))] {
        let got = volume_of(&mut s, name);
        assert!((got - with(feature, 1.0)).abs() < 1e-4, "{name} rebuilt: {got}");
    }
}

/// #37515: a boss of radius 1.2915 on a disc of radius 1.9644, its top edge rounded by 0.31453 and its
/// foot by 0.65187, and the ledge round it raised by 0.88. The boss is then 0.4347 high, less than the
/// foot's round. The move may be refused; it must not lose the ledge: 25.977 mm³ was left, closed
/// and with no message.
///
/// The raised disc alone, 2.2837 high, is pi 1.9644² 2.2837 = 27.685.
#[test]
fn raising_a_ledge_past_its_foot_round_never_loses_the_ledge() {
    let mut s = Session::default();
    for (command, params) in [
        (
            "solid.cylinder",
            json!({"radius": 1.9644, "height": 1.4037, "base": [0, 0, -2.2837], "axis": [0, 0, 1], "operation": "new", "body_name": "B"}),
        ),
        (
            "solid.cylinder",
            json!({"radius": 1.2915, "height": 1.3147, "base": [0, 0, -0.88], "axis": [0, 0, 1], "operation": "new", "body_name": "P0"}),
        ),
        ("solid.combine", json!({"target": "B", "tools": ["P0"], "operation": "join"})),
        ("solid.fillet", json!({"edges": [[-1.228_289_490_795_191, 0.399_095_448_235_244_73, 0.4347]], "radius": 0.314_53})),
        ("solid.fillet", json!({"edges": [[-1.228_289_490_795_191, 0.399_095_448_235_244_73, -0.88]], "radius": 0.651_87})),
    ] {
        run(&mut s, command, params);
    }
    let before = volume(&mut s);
    let moved = s.execute("solid.offset_face", &json!({"faces": [[0, -1.874_177_276_877_761_1, -0.88]], "distance": 0.88}));
    let after = volume(&mut s);
    match moved {
        Ok(_) => assert!(after > 27.685, "{after}"),
        Err(e) => assert!(rel(after, before) < 1e-9, "refused ({e}), yet {before} became {after}"),
    }
}

/// The same pins and holes beside the bend of a sheet 3 thick and 20 wide: its upright leg's inner
/// face moves in, and the bend's inner round [`R`] rolls over them. The leg gains `17 x 20 d`,
/// the round over the pin or in the hole as in [`with`], and the outer round of 5 stays.
#[test]
fn a_bend_that_follows_its_leg_over_a_pin_or_a_hole_keeps_it() {
    let circle = PI * PIN * PIN;
    let sheet = 20.0 * (15.0 * 3.0 + 25.0 * 3.0 + PI * (25.0 - R * R) / 4.0);
    for feature in [Feature::Pin(6.0), Feature::Pin(0.3), Feature::Hole(2.0), Feature::Through] {
        for d in [-0.6, 0.6, 1.0, 1.4, 1.8] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
            let at = |r: f64| 5.0 - r * 0.5_f64.sqrt();
            // The plane's second axis points down.
            run(&mut s, "sketch.line", json!({"points": [[0, -5], [0, -20], [3, -20], [3, -5]]}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [3, -5], "through": [at(R), -at(R)], "end": [5, -3]}));
            run(&mut s, "sketch.line", json!({"points": [[5, -3], [30, -3], [30, 0], [5, 0]]}));
            run(&mut s, "sketch.arc.three_point", json!({"start": [5, 0], "through": [at(5.0), -at(5.0)], "end": [0, -5]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 20, "body_name": "B"}));
            let (from, height, operation, adds) = match feature {
                Feature::Pin(h) => (2.0, h + 1.0, "join", circle * h - under_round(OFF - d, h)),
                Feature::Hole(h) => (3.0 - h, h + 1.0, "cut", -circle * h - under_round(OFF - d, f64::MAX)),
                Feature::Through => (-1.0, 5.0, "cut", -circle * 3.0 - under_round(OFF - d, f64::MAX)),
            };
            let cylinder = json!({"radius": PIN, "height": height, "base": [3.0 + OFF, 10, from], "axis": [0, 0, 1], "operation": operation});
            run(&mut s, "solid.cylinder", cylinder);
            run(&mut s, "solid.offset_face", json!({"faces": [[3, 5, 15]], "distance": d}));
            let (got, want) = (volume(&mut s), sheet + 340.0 * d + adds);
            assert!((got - want).abs() < 1e-4, "{feature:?} at {d}: {got} against {want}");
        }
    }
}

/// A boss whose sharp sides the moved edge crosses keeps its whole length and the round on its top
/// edge, though the edge passes the round too (#38858): a square boss 10 x 10 x 8 on the side of a
/// block 40 x 40 x 20, that edge rounded 2, the block's top moved in; and one on the top, the edge
/// facing the side rounded 1.5, that side moved in. A round adds 10 r^2 (1 - pi/4), the move takes
/// the block's 40 x 40 or 40 x 20 by its distance.
#[test]
fn a_square_boss_keeps_its_rounded_edge_past_the_moved_face() {
    for (corner, edge, r, face, d, area) in [
        ([40, 15, 8], [40, 20, 16], 2.0, [5, 5, 20], -3.0, 1600.0),
        ([40, 15, 8], [40, 20, 16], 2.0, [5, 5, 20], -7.0, 1600.0),
        ([27, 15, 20], [37, 20, 20], 1.5, [40, 5, 5], -4.0, 800.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 40, "height": 20, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.box", json!({"corner": corner, "length": 10, "width": 10, "height": 8, "operation": "join"}));
        run(&mut s, "solid.fillet", json!({"edges": [edge], "radius": r}));
        run(&mut s, "solid.offset_face", json!({"faces": [face], "distance": d}));
        let want = 32000.0 + 800.0 + 10.0 * r * r * (1.0 - PI / 4.0) + area * d;
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-5, "{face:?} by {d}: {got} against {want}");
    }
}

/// #38858: a ball of radius 38.22 cut flat at z = 3.602, a leg of radius 3.324 joined to its side,
/// the leg's foot rounded 4.585 or left sharp, the flat moved by `d`. While the round stays below the
/// flat's edge, or with no round, the move adds or takes the ball's slice between the two heights,
/// the integral of pi (38.22^2 - z^2): a sharp leg the flat's edge passes keeps its whole length
/// outside the ball. A round whose rail the edge would cross is tangent to the ball there: left whole
/// over a sliver of the ball, it thinned to nothing along the rail. The flat has to cut it, which isn't
/// built, so the move is refused, says what to do, and the part stays as it was.
#[test]
fn a_flat_moved_past_the_round_of_a_leg_beside_it_is_refused() {
    let (ball, flat) = (38.22, 3.602);
    let slice = |d: f64| {
        let under = |z: f64| PI * (ball * ball * z - z * z * z / 3.0);
        under(flat + d) - under(flat)
    };
    for (rounded, d, builds) in [
        (true, 1.0, true),
        (true, -2.0, true),
        (true, -3.6, false),
        (true, -5.0, false),
        (true, -6.138, false),
        (false, -6.138, true),
        (false, -8.0, true),
        (false, -13.0, true),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"center": [0, 0, 0], "radius": ball, "operation": "new", "body_name": "A"}));
        let corner = [-76.44, -76.44, flat];
        run(&mut s, "solid.box", json!({"corner": corner, "length": 152.88, "width": 152.88, "height": 152.88, "operation": "cut"}));
        let base = [0.0, 33.661178523596234, -6.480624863934073];
        run(&mut s, "solid.cylinder", json!({"base": base, "axis": "Y", "radius": 3.324, "height": 40.483, "operation": "join"}));
        if rounded {
            run(&mut s, "solid.fillet", json!({"edges": [[0, 38.08942267176536, -3.1566248639340735]], "radius": 4.585}));
        }
        let before = volume(&mut s);
        let moved = s.execute("solid.offset_face", &json!({"faces": [[0, -7.644, flat]], "distance": d}));
        let want = if builds {
            moved.unwrap_or_else(|e| panic!("rounded {rounded} by {d}: {e}"));
            before + slice(d)
        } else {
            let e = moved.unwrap_err().to_string();
            assert!(e.contains("a round beside the moved face would run on past its edge"), "by {d}: {e}");
            before
        };
        let got = volume(&mut s);
        assert!((got - want).abs() < 1e-4, "rounded {rounded} by {d}: {got} against {want}");
    }
}
